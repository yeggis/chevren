//! Shared state and stages of a run: subtitle publishing (SRT, cue cache,
//! player reload) and the Whisper pipeline (ASR stage -> translation stage).

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};

use crate::app::AppError;
use crate::asr::audio::{Window, Windower, filter_hallucinations, owned_segments};
use crate::asr::{Segment, Transcriber};
use crate::cache::{Cache, CuesFile};
use crate::config::Config;
use crate::cue::{Cue, Origin};
use crate::merge::merge_window;
use crate::messages;
use crate::pipeline::translate_cues_ctx;
use crate::player::{PlayerError, SubPlayer};
use crate::schedule::{CancelToken, Scheduler, Timed};
use crate::subtitle::srt::write_srt_atomic;
use crate::translate::EngineChain;

/// The first Whisper window is this short so the first subtitle comes quickly.
pub const FIRST_WINDOW_MS: u64 = 10_000;
/// Trailing raw segments of the previous window shown to the repeat filter.
const REPEAT_TAIL: usize = 2;

/// Aborts the task when dropped (no task outlives the run).
pub struct AbortOnDrop(pub tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Whether Whisper cues are all there is, or refine auto captions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    WhisperOnly,
    AutoThenWhisper,
}

struct Merged {
    cues: Vec<Cue>,
    /// Window ranges already replaced by Whisper cues.
    ranges: Vec<(u64, u64)>,
    windows_done: Vec<usize>,
    total_windows: Option<usize>,
}

pub type SharedPlayer = tokio::sync::Mutex<Option<Box<dyn SubPlayer>>>;

/// Owns the running cue list and pushes every change to disk and the player.
pub struct Publisher {
    pub srt: PathBuf,
    pub cache: Cache,
    pub video_id: String,
    pub lang: String,
    /// Also write `.cues.json` (Whisper runs).
    pub persist_cues: bool,
    pub player: SharedPlayer,
    pub started: Instant,
    /// Cancelled when the player closed or a write failed: every stage stops.
    pub cancel: CancelToken,
    pub first_sub: Mutex<Option<Duration>>,
    pub failure: Mutex<Option<AppError>>,
    /// Set while the newest write is not yet loaded by the player.
    pub stale: Mutex<bool>,
    state: Mutex<Merged>,
}

impl Publisher {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        srt: PathBuf,
        cache: Cache,
        video_id: String,
        lang: String,
        persist_cues: bool,
        player: Option<Box<dyn SubPlayer>>,
        started: Instant,
        cancel: CancelToken,
    ) -> Self {
        Publisher {
            srt,
            cache,
            video_id,
            lang,
            persist_cues,
            player: tokio::sync::Mutex::new(player),
            started,
            cancel,
            first_sub: Mutex::new(None),
            failure: Mutex::new(None),
            stale: Mutex::new(false),
            state: Mutex::new(Merged {
                cues: Vec::new(),
                ranges: Vec::new(),
                windows_done: Vec::new(),
                total_windows: None,
            }),
        }
    }

    /// Takes a newer cumulative auto-caption translation: Whisper-owned
    /// ranges keep their cues, everything else comes from `new`.
    pub fn apply_auto(&self, new: &[Cue]) -> Vec<Cue> {
        let mut st = self.state.lock().unwrap();
        let inside = |ranges: &[(u64, u64)], c: &Cue| {
            ranges
                .iter()
                .any(|(a, b)| c.start_ms >= *a && c.start_ms < *b)
        };
        let mut out: Vec<Cue> = st
            .cues
            .iter()
            .filter(|c| inside(&st.ranges, c))
            .cloned()
            .collect();
        out.extend(new.iter().filter(|c| !inside(&st.ranges, c)).cloned());
        out.sort_by_key(|c| (c.start_ms, c.end_ms));
        // An auto cue may run into the first Whisper cue after it.
        for i in 1..out.len() {
            let next_start = out[i].start_ms;
            if out[i - 1].end_ms > next_start {
                out[i - 1].end_ms = next_start;
            }
        }
        out.retain(|c| c.start_ms < c.end_ms);
        st.cues = out.clone();
        out
    }

    /// Merges one translated Whisper window into the running list.
    pub fn merge_whisper(&self, w: &WindowOut, translated: &[Cue], now_ms: u64) -> Vec<Cue> {
        let mut st = self.state.lock().unwrap();
        if !translated.is_empty() {
            st.cues = merge_window(&st.cues, translated, w.start_ms, w.end_ms, now_ms);
            st.ranges.push((w.start_ms, w.end_ms));
        }
        st.windows_done.push(w.index);
        st.cues.clone()
    }

    /// Records the window count once the audio ended and saves the state.
    pub fn finish_windows(&self, total: usize) -> std::io::Result<()> {
        self.state.lock().unwrap().total_windows = Some(total);
        self.write_cues()
    }

    pub fn windows_done(&self) -> usize {
        self.state.lock().unwrap().windows_done.len()
    }

    fn write_cues(&self) -> std::io::Result<()> {
        if !self.persist_cues {
            return Ok(());
        }
        let st = self.state.lock().unwrap();
        let mut done = st.windows_done.clone();
        done.sort_unstable();
        self.cache.write_cues_atomic(
            &self.video_id,
            &self.lang,
            &CuesFile {
                cues: st.cues.clone(),
                windows_done: done,
                whisper_total_windows: st.total_windows,
            },
        )
    }

    fn fail(&self, e: AppError) -> ControlFlow<()> {
        *self.failure.lock().unwrap() = Some(e);
        self.cancel.cancel();
        ControlFlow::Break(())
    }

    /// Writes the SRT (and cue cache) and shows it in the player.
    /// `Break` means the run must stop (player closed or a hard failure).
    pub async fn publish(&self, cues: &[Cue]) -> ControlFlow<()> {
        if self.cancel.is_cancelled() {
            return ControlFlow::Break(());
        }
        if let Err(e) = write_srt_atomic(&self.srt, cues) {
            return self.fail(e.into());
        }
        if let Err(e) = self.write_cues() {
            return self.fail(e.into());
        }
        crate::app::stage(self.started, "batch translated");
        let mut guard = self.player.lock().await;
        let Some(p) = guard.as_mut() else {
            return ControlFlow::Continue(());
        };
        let first = self.first_sub.lock().unwrap().is_none();
        let res = if first {
            p.add_sub(&self.srt).await
        } else {
            p.reload_sub().await
        };
        match res {
            Ok(()) => {
                *self.stale.lock().unwrap() = false;
                if first {
                    let d = self.started.elapsed();
                    *self.first_sub.lock().unwrap() = Some(d);
                    eprintln!("{}: {:.1} sn", messages::INFO_FIRST_SUB, d.as_secs_f64());
                }
                ControlFlow::Continue(())
            }
            Err(PlayerError::Closed) => {
                *guard = None;
                self.cancel.cancel();
                ControlFlow::Break(())
            }
            // A later reload may fail while mpv is busy; the first subtitle
            // works and the next write reloads again (the last one is
            // retried in `retry_stale`).
            Err(e) if !first => {
                *self.stale.lock().unwrap() = true;
                if std::env::var_os("CHEVREN_DEBUG").is_some() {
                    eprintln!("chevren: sub-reload skipped: {e}");
                }
                ControlFlow::Continue(())
            }
            Err(e) => {
                drop(guard);
                self.fail(e.into())
            }
        }
    }

    /// If the newest write never reached the player, tries once more.
    /// Returns whether everything is loaded (or the player is gone).
    pub async fn retry_stale(&self) -> bool {
        if !*self.stale.lock().unwrap() {
            return true;
        }
        let loaded = match self.player.lock().await.as_mut() {
            Some(p) => match p.reload_sub().await {
                Ok(()) | Err(PlayerError::Closed) => true,
                Err(_) => false,
            },
            None => true,
        };
        if !loaded {
            eprintln!("{}", messages::WARN_LAST_RELOAD_FAILED);
        }
        loaded
    }
}

/// One transcribed (not yet translated) window.
#[derive(Debug, Clone)]
pub struct WindowOut {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub cues: Vec<Cue>,
}

struct WinItem {
    index: usize,
    start_ms: u64,
}

impl Timed for WinItem {
    fn start_ms(&self) -> u64 {
        self.start_ms
    }
    fn index(&self) -> usize {
        self.index
    }
}

#[derive(Default)]
pub struct AsrOutcome {
    /// The audio ended normally.
    pub eof: bool,
    /// Windows handed to the translation stage.
    pub windows: usize,
    pub error: Option<AppError>,
    /// The model could not be loaded (nothing was transcribed).
    pub unavailable: bool,
}

pub struct AsrParams {
    pub lookahead_ms: u64,
    pub lang: String,
}

/// Waits until `windower`'s next window is within the look-ahead of the
/// playhead (or immediately in sequential mode). `false` = cancelled.
async fn gate(
    windower: &Windower,
    playhead: &Option<watch::Receiver<u64>>,
    lost: &CancelToken,
    cancel: &CancelToken,
    lookahead_ms: u64,
) -> bool {
    let item = WinItem {
        index: windower.next_index() as usize,
        start_ms: windower.next_start_ms(),
    };
    match playhead {
        Some(rx) if !lost.is_cancelled() => {
            let mut sched = Scheduler::new(vec![item], rx.clone(), lookahead_ms, cancel.clone());
            tokio::select! {
                r = sched.next() => r.is_some(),
                // The playhead feed died: stop throttling.
                _ = lost.cancelled() => !cancel.is_cancelled(),
            }
        }
        _ => {
            let mut sched = Scheduler::sequential(vec![item], cancel.clone());
            sched.next().await.is_some()
        }
    }
}

/// Drops hallucinated segments of `owned`, letting the repeat filter see the
/// previous window's trailing segments.
fn filter_with_tail(tail: &[Segment], owned: Vec<Segment>) -> Vec<Segment> {
    let skip = filter_hallucinations(tail.to_vec()).len();
    let mut all = tail.to_vec();
    all.extend(owned);
    filter_hallucinations(all).split_off(skip)
}

fn to_cues(segs: Vec<Segment>) -> Vec<Cue> {
    segs.into_iter()
        .map(|s| Cue {
            start_ms: s.start_ms,
            end_ms: s.end_ms.max(s.start_ms + 1),
            text: s.text,
            origin: Origin::Whisper,
        })
        .collect()
}

/// Reads windows in order, transcribes them and sends the cues on `tx`.
/// Window 0 is read while the model loads. Stops on cancel, on a dropped
/// receiver or at the end of the audio.
pub async fn asr_stage<L>(
    load: L,
    mut windower: Windower,
    playhead: Option<watch::Receiver<u64>>,
    lost: CancelToken,
    cancel: CancelToken,
    params: AsrParams,
    tx: mpsc::Sender<WindowOut>,
) -> AsrOutcome
where
    L: std::future::Future<Output = Result<std::sync::Arc<dyn Transcriber>, AppError>>,
{
    let mut out = AsrOutcome::default();
    let (loaded, first) = tokio::join!(load, windower.next_window());
    let transcriber = match loaded {
        Ok(t) => t,
        Err(e) => {
            out.error = Some(e);
            out.unavailable = true;
            return out;
        }
    };
    let mut prefetched = Some(first);
    let mut tail: Vec<Segment> = Vec::new();
    loop {
        if cancel.is_cancelled() {
            break;
        }
        let res = match prefetched.take() {
            Some(r) => r,
            None => {
                if !gate(&windower, &playhead, &lost, &cancel, params.lookahead_ms).await {
                    break;
                }
                tokio::select! {
                    r = windower.next_window() => r,
                    _ = cancel.cancelled() => break,
                }
            }
        };
        let win: Window = match res {
            Ok(Some(w)) => w,
            Ok(None) => {
                out.eof = true;
                break;
            }
            Err(e) => {
                out.error = Some(AppError::Audio(e));
                break;
            }
        };
        let segs = tokio::select! {
            r = transcriber.transcribe(&win.pcm, win.pcm_offset_ms, &params.lang) => r,
            _ = cancel.cancelled() => break,
        };
        let segs = match segs {
            Ok(s) => s,
            Err(e) => {
                out.error = Some(AppError::Asr(e));
                break;
            }
        };
        if std::env::var_os("CHEVREN_DEBUG").is_some() {
            eprintln!(
                "[chevren debug] asr window {} [{}..{} ms] pcm@{}: {} segment(s)",
                win.index,
                win.start_ms,
                win.end_ms,
                win.pcm_offset_ms,
                segs.len()
            );
            for s in &segs {
                eprintln!(
                    "[chevren debug]   {}..{} ms nsp={:.2} {:?}",
                    s.start_ms, s.end_ms, s.no_speech_prob, s.text
                );
            }
        }
        let owned = owned_segments(&win, segs);
        let kept = filter_with_tail(&tail, owned.clone());
        tail.extend(owned);
        let keep_from = tail.len().saturating_sub(REPEAT_TAIL);
        tail.drain(..keep_from);
        let item = WindowOut {
            index: win.index as usize,
            start_ms: win.start_ms,
            end_ms: win.end_ms,
            cues: to_cues(kept),
        };
        out.windows += 1;
        if tx.send(item).await.is_err() {
            break;
        }
    }
    out
}

#[derive(Default)]
pub struct StageOutcome {
    pub untranslated: usize,
    pub merged: usize,
}

/// Translates each window as it arrives (previous window's last lines as
/// context), merges it into the running list and publishes.
pub async fn translate_stage(
    mut rx: mpsc::Receiver<WindowOut>,
    chain: &EngineChain,
    cfg: &Config,
    mode: Mode,
    publisher: &Publisher,
    playhead: Option<watch::Receiver<u64>>,
) -> StageOutcome {
    let mut out = StageOutcome::default();
    let mut prefix: Vec<String> = Vec::new();
    loop {
        let w = tokio::select! {
            w = rx.recv() => w,
            _ = publisher.cancel.cancelled() => None,
        };
        let Some(w) = w else { break };
        let translated = if w.cues.is_empty() {
            Vec::new()
        } else {
            let o = translate_cues_ctx(&w.cues, &prefix, chain, cfg, |_| {
                std::future::ready(ControlFlow::Continue(()))
            })
            .await;
            out.untranslated += o.untranslated;
            let keep = cfg.context_lines.max(1);
            prefix = w.cues[w.cues.len().saturating_sub(keep)..]
                .iter()
                .map(|c| c.text.clone())
                .collect();
            o.cues
        };
        if publisher.cancel.is_cancelled() {
            break;
        }
        let now = match (mode, &playhead) {
            (Mode::AutoThenWhisper, Some(rx)) => *rx.borrow(),
            _ => 0,
        };
        let had = !translated.is_empty();
        let all = publisher.merge_whisper(&w, &translated, now);
        out.merged += 1;
        if had && publisher.publish(&all).await.is_break() {
            break;
        }
    }
    out
}
