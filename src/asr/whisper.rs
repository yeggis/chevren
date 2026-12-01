//! Whisper backend (whisper.cpp through `whisper-rs`).
//!
//! The model is loaded once; inference runs on the blocking thread pool.

use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use super::{AsrError, Segment, Transcriber, onset};

pub struct WhisperTranscriber {
    // Keeps the model alive for as long as `state` (whisper-rs holds an Arc too).
    _ctx: Arc<WhisperContext>,
    /// One state for the whole run: its GPU compute buffers are allocated here,
    /// once. Creating a state per window re-allocated them while other programs
    /// (a local LLM) took the VRAM, and ggml segfaults when that allocation fails.
    /// Windows are transcribed one after another, so the lock is never contended.
    state: Arc<Mutex<WhisperState>>,
}

impl WhisperTranscriber {
    /// Load a ggml model. `use_gpu` only has an effect when built with `cuda` or `vulkan`.
    pub fn new(model_path: &Path, use_gpu: bool) -> Result<Self, AsrError> {
        let path = model_path
            .to_str()
            .ok_or_else(|| AsrError::ModelLoad("model path is not valid UTF-8".into()))?;
        quiet_native_logs();
        let mut params = WhisperContextParameters::default();
        params.use_gpu(use_gpu);
        let ctx = WhisperContext::new_with_params(path, params)
            .map_err(|e| AsrError::ModelLoad(e.to_string()))?;
        let ctx = Arc::new(ctx);
        let state = ctx
            .create_state()
            .map_err(|e| AsrError::ModelLoad(crate::messages::err_whisper_state(&e.to_string())))?;
        Ok(Self {
            _ctx: ctx,
            state: Arc::new(Mutex::new(state)),
        })
    }
}

/// whisper.cpp and ggml print ~50 model-load lines to stderr. Without a `log`/`tracing`
/// backend the whisper-rs hooks swallow them; with `CHEVREN_DEBUG` set we leave the
/// default stderr output alone. Runs once, before the first model load.
fn quiet_native_logs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var_os("CHEVREN_DEBUG").is_none() {
            whisper_rs::install_logging_hooks();
        }
    });
}

/// whisper.cpp reports times in 10 ms units; turn them into absolute milliseconds.
fn abs_ms(centis: i64, offset_ms: u64) -> u64 {
    offset_ms + centis.max(0) as u64 * 10
}

/// Longest segment (characters) before whisper.cpp splits it at a word.
const MAX_SEGMENT_CHARS: i32 = 84;

/// Whisper input is always 16 kHz mono.
const SAMPLE_RATE: u32 = 16_000;

fn run(
    state: &mut WhisperState,
    pcm: &[f32],
    offset_ms: u64,
    lang: &str,
) -> Result<Vec<Segment>, AsrError> {
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_language(Some(lang));
    params.set_detect_language(false);
    params.set_translate(false);
    // The state is reused: no text of the previous window may leak in as a prompt.
    params.set_no_context(true);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    // Without this large models often return one segment for the whole
    // window (a 23 s cue). Token timestamps plus a length cap make
    // whisper.cpp split at word boundaries with per-token times.
    params.set_token_timestamps(true);
    params.set_max_len(MAX_SEGMENT_CHARS);
    params.set_split_on_word(true);
    state
        .full(params, pcm)
        .map_err(|e| AsrError::Inference(e.to_string()))?;

    let floor = onset::noise_floor(pcm, SAMPLE_RATE);
    let mut out = Vec::new();
    for seg in state.as_iter() {
        let text = seg
            .to_str_lossy()
            .map_err(|e| AsrError::Inference(e.to_string()))?
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }
        // The segment start is often the window start even after leading
        // silence; spoken tokens know better (the first may repeat the start).
        let t0s: Vec<i64> = (0..seg.n_tokens())
            .filter_map(|i| seg.get_token(i))
            .filter(|t| {
                t.to_str()
                    .is_ok_and(|s| !s.trim().is_empty() && !s.starts_with(['[', '<']))
            })
            .take(2)
            .map(|t| t.token_data().t0)
            .collect();
        let seg_start = onset::token_start(&t0s, seg.start_timestamp(), seg.end_timestamp());
        let start = abs_ms(seg_start, offset_ms);
        let end = abs_ms(seg.end_timestamp(), offset_ms);
        let (start, end) = onset::trim_to_voiced(start, end, pcm, offset_ms, SAMPLE_RATE, floor);
        let start = onset::reading_speed_start(start, end, &text);
        out.push(Segment {
            start_ms: start,
            end_ms: end,
            text,
            no_speech_prob: seg.no_speech_probability(),
        });
    }
    Ok(out)
}

#[async_trait]
impl Transcriber for WhisperTranscriber {
    async fn transcribe(
        &self,
        pcm: &[f32],
        offset_ms: u64,
        lang: &str,
    ) -> Result<Vec<Segment>, AsrError> {
        let state = Arc::clone(&self.state);
        let pcm = pcm.to_vec();
        let lang = lang.to_string();
        tokio::task::spawn_blocking(move || {
            let mut state = state
                .lock()
                .map_err(|_| AsrError::Inference("whisper state lock poisoned".into()))?;
            run(&mut state, &pcm, offset_ms, &lang)
        })
        .await
        .map_err(|e| AsrError::Inference(format!("inference task failed: {e}")))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centiseconds_become_absolute_milliseconds() {
        assert_eq!(abs_ms(0, 30_000), 30_000);
        assert_eq!(abs_ms(150, 30_000), 31_500);
        assert_eq!(abs_ms(-5, 1_000), 1_000);
    }

    #[test]
    fn state_failure_message_is_turkish_and_keeps_detail() {
        let m = crate::messages::err_whisper_state("boom");
        assert!(m.contains("boom") && m.contains("use_gpu = false"));
    }

    #[test]
    fn missing_model_is_a_load_error() {
        let err = WhisperTranscriber::new(Path::new("/nonexistent/model.bin"), false)
            .err()
            .expect("must fail");
        assert!(matches!(err, AsrError::ModelLoad(_)));
    }

    /// Needs `CHEVREN_WHISPER_MODEL=<ggml model>` and `ffmpeg`, plus `espeak-ng` or
    /// `CHEVREN_WHISPER_WAV=<speech file>` (any ffmpeg-readable audio).
    /// Run: `cargo test -- --ignored whisper_real`
    #[tokio::test]
    #[ignore]
    async fn whisper_real_model_transcribes_speech() {
        let Ok(model) = std::env::var("CHEVREN_WHISPER_MODEL") else {
            eprintln!("skipped: CHEVREN_WHISPER_MODEL is not set");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let wav = if let Ok(w) = std::env::var("CHEVREN_WHISPER_WAV") {
            std::path::PathBuf::from(w)
        } else {
            let wav = dir.path().join("speech.wav");
            let made = std::process::Command::new("espeak-ng")
                .args(["-v", "en", "-w"])
                .arg(&wav)
                .arg("Hello world, this is a short test.")
                .status();
            if !matches!(made, Ok(s) if s.success()) {
                eprintln!("skipped: espeak-ng is not installed");
                return;
            }
            wav
        };
        let raw = dir.path().join("speech.f32");
        let ok = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(&wav)
            .args(["-ar", "16000", "-ac", "1", "-f", "f32le"])
            .arg(&raw)
            .status()
            .unwrap()
            .success();
        assert!(ok, "ffmpeg conversion failed");
        let pcm: Vec<f32> = std::fs::read(&raw)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();

        let custom = std::env::var("CHEVREN_WHISPER_WAV").is_ok();
        let t = WhisperTranscriber::new(Path::new(&model), true).unwrap();
        let started = std::time::Instant::now();
        let segs = t.transcribe(&pcm, 10_000, "en").await.unwrap();
        eprintln!(
            "inference: {:?} for {:.1} s of audio",
            started.elapsed(),
            pcm.len() as f32 / 16_000.0
        );
        for s in &segs {
            eprintln!("[{} -> {} ms] {}", s.start_ms, s.end_ms, s.text);
        }
        assert!(!segs.is_empty(), "no segments");
        assert!(segs[0].start_ms >= 10_000, "timestamps must be absolute");
        // The state is reused: a second window gives the same text, no leaked context.
        let again = t.transcribe(&pcm, 0, "en").await.unwrap();
        let text = |v: &[Segment]| v.iter().map(|s| s.text.clone()).collect::<String>();
        assert_eq!(text(&segs), text(&again), "state reuse changed the result");
        let all = segs
            .iter()
            .map(|s| s.text.to_lowercase())
            .collect::<String>();
        assert!(custom || all.contains("hello"), "got: {all}");
    }
}
