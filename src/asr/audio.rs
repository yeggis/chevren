//! Audio source and windowing for Whisper.
//!
//! An [`AudioInput`] is turned into a 16 kHz mono f32 PCM stream by ffmpeg
//! (URLs are resolved with `yt-dlp -g` first). A [`Windower`] cuts that stream
//! into fixed windows on an absolute grid (`index * window_ms`), each carrying
//! context margins on both sides. Ownership of a segment is decided by
//! [`owned_segments`], so overlapping context never yields duplicates or gaps.
//! If the stream breaks mid-way, the windower re-resolves the URL and resumes
//! from the last fully read sample.

use std::path::PathBuf;
use std::process::Stdio;

use async_trait::async_trait;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, ChildStdout, Command};

use super::Segment;
use crate::source::auth::YoutubeAuth;

pub const SAMPLE_RATE: u64 = 16_000;
pub const SAMPLES_PER_MS: u64 = SAMPLE_RATE / 1000;
pub const DEFAULT_WINDOW_MS: u64 = 30_000;
pub const DEFAULT_CONTEXT_MS: u64 = 3_000;
/// Maximum consecutive resume attempts that make no progress.
pub const MAX_RETRIES: u32 = 3;
const NO_SPEECH_MAX: f32 = 0.6;
const REPEAT_MAX: usize = 2;
/// Phrases (lowercase) Whisper tends to invent over silence or music.
const HALLUCINATION_PHRASES: &[&str] = &[
    "thanks for watching",
    "thank you for watching",
    "thank you for listening",
    "thanks for listening",
    "please subscribe",
    "like and subscribe",
    "abone ol",
    "izlediğiniz için teşekkür",
    "subtitles by",
    "amara.org",
];
/// A phrase only drops a segment that is not much longer than the phrase itself.
const PHRASE_EXTRA_CHARS: usize = 30;

#[derive(Debug, Clone)]
pub enum AudioInput {
    Url(String),
    File(PathBuf),
}

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("could not start `{0}`: {1}")]
    Spawn(&'static str, String),
    #[error("could not resolve audio URL: {0}")]
    Resolve(String),
    /// YouTube asks for a signed-in session.
    #[error("YouTube asks for sign-in")]
    SignInRequired,
    #[error("audio stream failed: {0}")]
    Stream(String),
    #[error("audio stream kept failing after {0} retries")]
    RetriesExhausted(u32),
}

/// A running PCM byte stream (f32 little-endian).
#[async_trait]
pub trait PcmStream: Send {
    async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize>;
    /// Called after EOF: report whether the producer exited cleanly.
    async fn finish(&mut self) -> Result<(), AudioError>;
}

/// Process spawner, injectable so tests can fake failures.
#[async_trait]
pub trait Spawner: Send + Sync {
    /// Turn the input into something ffmpeg can open (URL: `yt-dlp -g`).
    async fn resolve(&self, input: &AudioInput) -> Result<String, AudioError>;
    /// Start decoding `src` from `start_ms`.
    async fn open(&self, src: &str, start_ms: u64) -> Result<Box<dyn PcmStream>, AudioError>;
}

pub struct RealSpawner;

struct FfmpegStream {
    child: Child,
    stdout: ChildStdout,
    /// ffmpeg's stderr, collected only under `CHEVREN_DEBUG`.
    stderr: Option<tokio::task::JoinHandle<String>>,
}

fn debug_on() -> bool {
    std::env::var_os("CHEVREN_DEBUG").is_some()
}

/// `yt-dlp` arguments that resolve `url` to a direct audio URL. The `--`
/// keeps a URL that starts with `-` from being read as an option.
pub(crate) fn yt_dlp_resolve_args(url: &str, auth: &YoutubeAuth) -> Vec<String> {
    let mut a: Vec<String> = ["-f", "bestaudio", "-g"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.extend(auth.ytdlp_args());
    a.push("--".into());
    a.push(url.into());
    a
}

/// `CHEVREN_DEBUG` line for a stream that was re-resolved and resumed at `start_ms`.
pub(crate) fn reconnect_note(start_ms: u64) -> String {
    format!(
        "[chevren debug] audio stream reconnected: -ss {}.{:03}",
        start_ms / 1000,
        start_ms % 1000
    )
}

/// `ffmpeg` arguments that decode `src` (from `start_ms`) to 16 kHz mono f32.
pub(crate) fn ffmpeg_args(src: &str, start_ms: u64) -> Vec<String> {
    let mut a: Vec<String> = ["-nostdin", "-loglevel", "error"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if start_ms > 0 {
        a.push("-ss".into());
        a.push(format!("{}.{:03}", start_ms / 1000, start_ms % 1000));
    }
    for x in ["-i", src, "-f", "f32le", "-ac", "1", "-ar", "16000", "-"] {
        a.push(x.to_string());
    }
    a
}

#[async_trait]
impl PcmStream for FfmpegStream {
    async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.stdout.read(buf).await
    }
    async fn finish(&mut self) -> Result<(), AudioError> {
        let status = self
            .child
            .wait()
            .await
            .map_err(|e| AudioError::Stream(e.to_string()))?;
        if let Some(h) = self.stderr.take() {
            let text = h.await.unwrap_or_default();
            if !text.trim().is_empty() {
                eprintln!("[chevren debug] ffmpeg ({status}): {}", text.trim());
            }
        }
        if status.success() {
            Ok(())
        } else {
            Err(AudioError::Stream(format!("ffmpeg exited with {status}")))
        }
    }
}

#[async_trait]
impl Spawner for RealSpawner {
    async fn resolve(&self, input: &AudioInput) -> Result<String, AudioError> {
        match input {
            AudioInput::File(p) => Ok(crate::source::local::media_arg(p)),
            AudioInput::Url(url) => {
                let auth = crate::source::auth::current();
                let out = Command::new("yt-dlp")
                    .args(yt_dlp_resolve_args(url, &auth))
                    .stdin(Stdio::null())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true)
                    .output()
                    .await
                    .map_err(|e| AudioError::Spawn("yt-dlp", e.to_string()))?;
                if !out.status.success() {
                    let err = String::from_utf8_lossy(&out.stderr);
                    if crate::source::auth::is_sign_in_block(&err) {
                        return Err(AudioError::SignInRequired);
                    }
                    return Err(AudioError::Resolve(crate::source::auth::scrub(&err, &auth)));
                }
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().to_string())
                    .ok_or_else(|| AudioError::Resolve("yt-dlp printed no URL".into()))
            }
        }
    }

    async fn open(&self, src: &str, start_ms: u64) -> Result<Box<dyn PcmStream>, AudioError> {
        let debug = debug_on();
        let mut cmd = Command::new("ffmpeg");
        cmd.args(ffmpeg_args(src, start_ms))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(if debug { Stdio::piped() } else { Stdio::null() })
            .kill_on_drop(true);
        crate::child::die_with_parent(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| AudioError::Spawn("ffmpeg", e.to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AudioError::Stream("no ffmpeg stdout".into()))?;
        let stderr = child.stderr.take().map(|mut e| {
            tokio::spawn(async move {
                let mut buf = Vec::new();
                // Bounded: a chatty ffmpeg must not grow memory.
                let _ = (&mut e).take(16 * 1024).read_to_end(&mut buf).await;
                // Keep draining so ffmpeg never blocks on a full pipe.
                let _ = tokio::io::copy(&mut e, &mut tokio::io::sink()).await;
                String::from_utf8_lossy(&buf).into_owned()
            })
        });
        Ok(Box::new(FfmpegStream {
            child,
            stdout,
            stderr,
        }))
    }
}

/// Adapter so an `AsyncRead` can serve as a stream (used by tests/fakes).
pub struct ReaderStream<R: AsyncRead + Unpin + Send>(pub R);

#[async_trait]
impl<R: AsyncRead + Unpin + Send> PcmStream for ReaderStream<R> {
    async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf).await
    }
    async fn finish(&mut self) -> Result<(), AudioError> {
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Window {
    pub index: u64,
    /// Owned range `[start_ms, end_ms)`; the last window is clamped to the audio end.
    pub start_ms: u64,
    pub end_ms: u64,
    /// PCM including the context margins.
    pub pcm: Vec<f32>,
    /// Absolute time where `pcm` starts.
    pub pcm_offset_ms: u64,
}

/// The window grid: window 0 is `first_ms` long, the rest `window_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub first_ms: u64,
    pub window_ms: u64,
}

impl Grid {
    /// Owned range of window `idx`.
    pub fn bounds(&self, idx: u64) -> (u64, u64) {
        if idx == 0 {
            (0, self.first_ms)
        } else {
            let ws = self.first_ms + (idx - 1) * self.window_ms;
            (ws, ws + self.window_ms)
        }
    }

    /// Index of the window that owns time `ms`.
    pub fn index_at(&self, ms: u64) -> u64 {
        if ms < self.first_ms {
            0
        } else {
            1 + (ms - self.first_ms) / self.window_ms.max(1)
        }
    }
}

pub struct Windower {
    spawner: Box<dyn Spawner>,
    input: AudioInput,
    window_ms: u64,
    /// Length of window 0 when it differs from `window_ms` (fast first subtitle).
    first_ms: u64,
    context_ms: u64,
    next_index: u64,
    /// Absolute sample index of `buf[0]`.
    buf_start: u64,
    buf: Vec<f32>,
    stream: Option<Box<dyn PcmStream>>,
    src: Option<String>,
    /// Leftover bytes of an incomplete f32.
    partial: Vec<u8>,
    /// Samples to discard from the freshly opened stream (resume alignment).
    skip: u64,
    eof: bool,
    retries: u32,
    /// The next open follows a failed stream (the URL was re-resolved).
    reconnecting: bool,
    /// Streams re-opened after a failure.
    reconnects: u32,
}

impl Windower {
    /// `start_ms` is aligned down to the window grid. `_duration_ms` is
    /// accepted for callers that know it but is not used: a clean decoder exit
    /// is the end of the audio even when it is shorter than the container
    /// claims (audio tracks often are); only a failing exit is retried.
    pub fn new(
        input: AudioInput,
        spawner: Box<dyn Spawner>,
        window_ms: u64,
        context_ms: u64,
        start_ms: u64,
        _duration_ms: Option<u64>,
    ) -> Self {
        let window_ms = window_ms.max(1);
        let index = start_ms / window_ms;
        let stream_start = (index * window_ms).saturating_sub(context_ms);
        Self {
            spawner,
            input,
            window_ms,
            first_ms: window_ms,
            context_ms,
            next_index: index,
            buf_start: stream_start * SAMPLES_PER_MS,
            buf: Vec::new(),
            stream: None,
            src: None,
            partial: Vec::new(),
            skip: 0,
            eof: false,
            retries: 0,
            reconnecting: false,
            reconnects: 0,
        }
    }

    /// Makes window 0 `first_ms` long; later windows follow on the regular grid
    /// shifted by the difference. Only valid on a fresh windower starting at 0.
    pub fn with_first_window(mut self, first_ms: u64) -> Self {
        if self.next_index == 0 && first_ms > 0 {
            self.first_ms = first_ms;
        }
        self
    }

    /// Owned range of window `idx`.
    fn bounds(&self, idx: u64) -> (u64, u64) {
        self.grid().bounds(idx)
    }

    pub fn grid(&self) -> Grid {
        Grid {
            first_ms: self.first_ms,
            window_ms: self.window_ms,
        }
    }

    /// Restarts reading at window `idx` (a seek): drops the buffer and the
    /// running decoder; the next read decodes from that window's context start.
    pub fn seek_window(&mut self, idx: u64) {
        let (ws, _) = self.bounds(idx);
        self.next_index = idx;
        self.buf.clear();
        self.buf_start = ws.saturating_sub(self.context_ms) * SAMPLES_PER_MS;
        self.stream = None;
        self.partial.clear();
        self.skip = 0;
        self.eof = false;
        self.retries = 0;
        self.reconnecting = false;
    }

    pub fn with_defaults(input: AudioInput, start_ms: u64, duration_ms: Option<u64>) -> Self {
        Self::new(
            input,
            Box::new(RealSpawner),
            DEFAULT_WINDOW_MS,
            DEFAULT_CONTEXT_MS,
            start_ms,
            duration_ms,
        )
    }

    /// How many times the audio stream was re-opened after a failure.
    pub fn reconnects(&self) -> u32 {
        self.reconnects
    }

    /// Index of the window `next_window` will return.
    pub fn next_index(&self) -> u64 {
        self.next_index
    }

    /// Start time of the window `next_window` will return.
    pub fn next_start_ms(&self) -> u64 {
        self.bounds(self.next_index).0
    }

    fn read_pos(&self) -> u64 {
        self.buf_start + self.buf.len() as u64
    }

    /// Next window, or `None` when the audio is exhausted.
    pub async fn next_window(&mut self) -> Result<Option<Window>, AudioError> {
        let idx = self.next_index;
        let (ws, we) = self.bounds(idx);
        let pcm_start = ws.saturating_sub(self.context_ms);
        self.fill_to((we + self.context_ms) * SAMPLES_PER_MS)
            .await?;

        let avail_end = self.read_pos();
        let end_ms = we.min(avail_end / SAMPLES_PER_MS);
        // Less than one whole millisecond past `ws` is no window (it would be
        // empty and reach Whisper as a zero-length call).
        if end_ms <= ws {
            return Ok(None);
        }
        let pcm_end = ((we + self.context_ms) * SAMPLES_PER_MS).min(avail_end);
        let from = (pcm_start * SAMPLES_PER_MS - self.buf_start) as usize;
        let to = (pcm_end - self.buf_start) as usize;
        let pcm = self.buf[from..to].to_vec();

        // Keep only what the next window's leading context needs.
        let keep_from = (we.saturating_sub(self.context_ms)) * SAMPLES_PER_MS;
        if keep_from > self.buf_start {
            let drop = ((keep_from - self.buf_start) as usize).min(self.buf.len());
            self.buf.drain(..drop);
            self.buf_start += drop as u64;
        }
        self.next_index += 1;
        Ok(Some(Window {
            index: idx,
            start_ms: ws,
            end_ms,
            pcm,
            pcm_offset_ms: pcm_start,
        }))
    }

    /// Read until `read_pos >= target` samples or the stream truly ends.
    async fn fill_to(&mut self, target: u64) -> Result<(), AudioError> {
        let mut chunk = vec![0u8; 64 * 1024];
        while self.read_pos() < target && !self.eof {
            if self.stream.is_none() {
                self.open_stream().await?;
            }
            let res = self.stream.as_mut().unwrap().read(&mut chunk).await;
            match res {
                Ok(0) => {
                    let fin = self.stream.as_mut().unwrap().finish().await;
                    self.stream = None;
                    if fin.is_err() {
                        self.schedule_retry()?;
                    } else {
                        self.eof = true;
                    }
                }
                Ok(n) => {
                    let before = self.read_pos();
                    self.ingest(&chunk[..n]);
                    if self.read_pos() > before {
                        self.retries = 0;
                    }
                }
                Err(_) => {
                    self.stream = None;
                    self.schedule_retry()?;
                }
            }
        }
        Ok(())
    }

    fn schedule_retry(&mut self) -> Result<(), AudioError> {
        if self.retries >= MAX_RETRIES {
            return Err(AudioError::RetriesExhausted(MAX_RETRIES));
        }
        self.retries += 1;
        // Expired URLs must be re-resolved on resume.
        self.src = None;
        self.reconnecting = true;
        Ok(())
    }

    async fn open_stream(&mut self) -> Result<(), AudioError> {
        let src = match &self.src {
            Some(s) => s.clone(),
            None => {
                let s = self.spawner.resolve(&self.input).await?;
                self.src = Some(s.clone());
                s
            }
        };
        let pos = self.read_pos();
        let start_ms = pos / SAMPLES_PER_MS;
        self.skip = pos - start_ms * SAMPLES_PER_MS;
        self.partial.clear();
        self.stream = Some(self.spawner.open(&src, start_ms).await?);
        if std::mem::take(&mut self.reconnecting) {
            self.reconnects += 1;
            if debug_on() {
                eprintln!("{}", reconnect_note(start_ms));
            }
        }
        Ok(())
    }

    fn ingest(&mut self, bytes: &[u8]) {
        self.partial.extend_from_slice(bytes);
        let whole = self.partial.len() / 4 * 4;
        for c in self.partial[..whole].as_chunks::<4>().0 {
            if self.skip > 0 {
                self.skip -= 1;
                continue;
            }
            self.buf.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        }
        self.partial.drain(..whole);
    }
}

/// Keep segments whose midpoint lies in `[window.start_ms, window.end_ms)`.
///
/// A kept segment may begin in the left context (before `start_ms`). Its start
/// is clipped to `start_ms`, so every cue of window k *starts* inside window
/// k's own range. Merging replaces cues by start time inside that range; an
/// earlier start would let window k-1's merge (or k's own) delete cues the
/// neighbour owns.
pub fn owned_segments(window: &Window, segments: Vec<Segment>) -> Vec<Segment> {
    segments
        .into_iter()
        .filter(|s| {
            let mid = (s.start_ms + s.end_ms) / 2;
            mid >= window.start_ms && mid < window.end_ms
        })
        .map(|mut s| {
            s.start_ms = s.start_ms.max(window.start_ms);
            s
        })
        .collect()
}

/// Whisper returned segments and every one is above the no-speech threshold:
/// the window is confidently speech-free. No segments at all is not enough
/// (there is no probability to trust).
pub fn is_confident_silence(segments: &[Segment]) -> bool {
    !segments.is_empty() && segments.iter().all(|s| s.no_speech_prob > NO_SPEECH_MAX)
}

fn normalize(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Words of `norm` without punctuation, lowercase, space-joined.
fn plain_words(norm: &str) -> Vec<&str> {
    norm.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect()
}

fn is_known_phrase(norm: &str) -> bool {
    // A bare word is only boilerplate when it is (nearly) all the segment
    // says: "Subscribe!" and "Altyazı M.K." go, "I subscribe to that idea"
    // and "Altyazı dosyasını indir" stay.
    let words = plain_words(norm);
    if words == ["subscribe"] || words == ["altyazı"] {
        return true;
    }
    if words.first() == Some(&"altyazı") && words.len() <= 3 {
        return true;
    }
    HALLUCINATION_PHRASES
        .iter()
        .any(|p| norm.contains(p) && norm.chars().count() <= p.chars().count() + PHRASE_EXTRA_CHARS)
}

/// Drop likely Whisper hallucinations: high no-speech probability, known
/// boilerplate phrases, and the same text repeated more than twice in a row.
pub fn filter_hallucinations(segments: Vec<Segment>) -> Vec<Segment> {
    let mut out = Vec::with_capacity(segments.len());
    let mut prev: Option<String> = None;
    let mut run = 0usize;
    for s in segments {
        let norm = normalize(&s.text);
        if prev.as_deref() == Some(norm.as_str()) {
            run += 1;
        } else {
            prev = Some(norm.clone());
            run = 1;
        }
        if s.no_speech_prob > NO_SPEECH_MAX || is_known_phrase(&norm) || run > REPEAT_MAX {
            continue;
        }
        out.push(s);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// In-memory source: sample i has value i. `cut_after` truncates the first
    /// open (fail = non-zero exit, else clean-but-short EOF).
    struct Fake {
        total: u64,
        first_cut: Option<(u64, bool)>,
        always_fail: bool,
        opens: Arc<Mutex<Vec<u64>>>,
        resolves: Arc<Mutex<u32>>,
    }

    type Opens = Arc<Mutex<Vec<u64>>>;
    type Resolves = Arc<Mutex<u32>>;

    struct FakeStream {
        data: Vec<u8>,
        pos: usize,
        fail: bool,
    }

    #[async_trait]
    impl PcmStream for FakeStream {
        async fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            // Small odd-sized reads exercise partial-f32 handling.
            let n = buf.len().min(self.data.len() - self.pos).min(1001);
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
        async fn finish(&mut self) -> Result<(), AudioError> {
            if self.fail {
                Err(AudioError::Stream("ffmpeg exited with 1".into()))
            } else {
                Ok(())
            }
        }
    }

    #[async_trait]
    impl Spawner for Fake {
        async fn resolve(&self, _: &AudioInput) -> Result<String, AudioError> {
            *self.resolves.lock().unwrap() += 1;
            Ok("fake://audio".into())
        }
        async fn open(&self, _: &str, start_ms: u64) -> Result<Box<dyn PcmStream>, AudioError> {
            let mut opens = self.opens.lock().unwrap();
            let first = opens.is_empty();
            opens.push(start_ms);
            let from = start_ms * SAMPLES_PER_MS;
            let mut to = self.total;
            let mut fail = false;
            if self.always_fail {
                to = from;
                fail = true;
            } else if let (true, Some((cut, f))) = (first, self.first_cut) {
                to = cut;
                fail = f;
            }
            let data = (from..to).flat_map(|i| (i as f32).to_le_bytes()).collect();
            Ok(Box::new(FakeStream { data, pos: 0, fail }))
        }
    }

    fn fake(
        total: u64,
        first_cut: Option<(u64, bool)>,
        always_fail: bool,
    ) -> (Fake, Opens, Resolves) {
        let opens = Arc::new(Mutex::new(Vec::new()));
        let resolves = Arc::new(Mutex::new(0));
        (
            Fake {
                total,
                first_cut,
                always_fail,
                opens: opens.clone(),
                resolves: resolves.clone(),
            },
            opens,
            resolves,
        )
    }

    fn seg(start: u64, end: u64, text: &str, nsp: f32) -> Segment {
        Segment {
            start_ms: start,
            end_ms: end,
            text: text.into(),
            no_speech_prob: nsp,
        }
    }

    async fn collect(w: &mut Windower) -> Result<Vec<Window>, AudioError> {
        let mut v = Vec::new();
        while let Some(x) = w.next_window().await? {
            v.push(x);
        }
        Ok(v)
    }

    /// Owned (non-context) parts of all windows must tile 0..total exactly.
    fn assert_tiles(windows: &[Window], total_samples: u64, first_ms: u64) {
        let mut next = first_ms * SAMPLES_PER_MS;
        for w in windows {
            let pcm_from = w.pcm_offset_ms * SAMPLES_PER_MS;
            let a = (w.start_ms * SAMPLES_PER_MS - pcm_from) as usize;
            let b = (w.end_ms * SAMPLES_PER_MS - pcm_from) as usize;
            for (k, v) in w.pcm[a..b].iter().enumerate() {
                assert_eq!(*v as u64, next + k as u64, "window {}", w.index);
            }
            next += (b - a) as u64;
        }
        assert_eq!(next, total_samples);
    }

    #[tokio::test]
    async fn short_first_window_then_regular_grid() {
        let total = 9 * 16_000;
        let (f, _, _) = fake(total, None, false);
        let mut w = Windower::new(
            AudioInput::File("x".into()),
            Box::new(f),
            3_000,
            500,
            0,
            None,
        )
        .with_first_window(1_000);
        let ws = collect(&mut w).await.unwrap();
        let spans: Vec<_> = ws.iter().map(|x| (x.start_ms, x.end_ms)).collect();
        assert_eq!(
            spans,
            [(0, 1_000), (1_000, 4_000), (4_000, 7_000), (7_000, 9_000)]
        );
        assert_eq!(ws[0].pcm.len(), 1_500 * 16);
        assert_eq!(ws[1].pcm_offset_ms, 500);
        assert_tiles(&ws, total, 0);
    }

    #[tokio::test]
    async fn seek_window_restarts_at_the_window_and_back() {
        let total = 12 * 16_000;
        let (f, opens, _) = fake(total, None, false);
        let mut w = Windower::new(
            AudioInput::File("x".into()),
            Box::new(f),
            3_000,
            500,
            0,
            None,
        )
        .with_first_window(1_000);
        let g = w.grid();
        assert_eq!(g.index_at(0), 0);
        assert_eq!(g.index_at(999), 0);
        assert_eq!(g.index_at(1_000), 1);
        assert_eq!(g.index_at(7_000), 3);
        assert_eq!(g.bounds(3), (7_000, 10_000));
        assert_eq!(w.next_window().await.unwrap().unwrap().index, 0);
        w.seek_window(3);
        assert_eq!((w.next_index(), w.next_start_ms()), (3, 7_000));
        let win = w.next_window().await.unwrap().unwrap();
        assert_eq!(
            (win.index, win.start_ms, win.pcm_offset_ms),
            (3, 7_000, 6_500)
        );
        // The samples are the file's own (value = absolute sample index).
        assert_eq!(win.pcm[0], (6_500 * 16) as f32);
        w.seek_window(1);
        let win = w.next_window().await.unwrap().unwrap();
        assert_eq!((win.index, win.start_ms), (1, 1_000));
        assert_eq!(win.pcm[0], (500 * 16) as f32);
        assert_eq!(*opens.lock().unwrap(), vec![0, 6_500, 500]);
    }

    #[tokio::test]
    async fn boundaries_and_context() {
        let total = 7 * 16_000 + 8_000; // 7.5 s
        let (f, _, _) = fake(total, None, false);
        let mut w = Windower::new(
            AudioInput::File("x".into()),
            Box::new(f),
            2_000,
            500,
            0,
            None,
        );
        let ws = collect(&mut w).await.unwrap();
        assert_eq!(ws.len(), 4);
        // first: no left context, 500 ms right context
        assert_eq!(
            (ws[0].start_ms, ws[0].end_ms, ws[0].pcm_offset_ms),
            (0, 2_000, 0)
        );
        assert_eq!(ws[0].pcm.len(), 2_500 * 16);
        // middle: context on both sides
        assert_eq!(
            (ws[1].start_ms, ws[1].end_ms, ws[1].pcm_offset_ms),
            (2_000, 4_000, 1_500)
        );
        assert_eq!(ws[1].pcm.len(), 3_000 * 16);
        // last: clamped to audio end, no right context available
        assert_eq!(
            (ws[3].start_ms, ws[3].end_ms, ws[3].pcm_offset_ms),
            (6_000, 7_500, 5_500)
        );
        assert_eq!(ws[3].pcm.len(), 2_000 * 16);
        assert_tiles(&ws, total, 0);
    }

    #[tokio::test]
    async fn start_is_aligned_to_grid_and_streams_from_context() {
        let total = 10 * 16_000;
        let (f, opens, _) = fake(total, None, false);
        let mut w = Windower::new(
            AudioInput::File("x".into()),
            Box::new(f),
            2_000,
            500,
            5_300,
            None,
        );
        let ws = collect(&mut w).await.unwrap();
        assert_eq!(ws[0].index, 2);
        assert_eq!(ws[0].start_ms, 4_000);
        assert_eq!(ws[0].pcm_offset_ms, 3_500);
        assert_eq!(*opens.lock().unwrap(), vec![3_500]);
        assert_tiles(&ws, total, 4_000);
    }

    #[tokio::test]
    async fn ownership_has_no_duplicates_or_gaps() {
        let total = 9 * 16_000;
        let (f, _, _) = fake(total, None, false);
        let mut w = Windower::new(
            AudioInput::File("x".into()),
            Box::new(f),
            2_000,
            500,
            0,
            None,
        );
        let ws = collect(&mut w).await.unwrap();
        // Segments every 300 ms (some straddling boundaries), each window sees
        // every segment overlapping its pcm range.
        let all: Vec<Segment> = (0..30u64)
            .map(|i| seg(i * 300 + 40, i * 300 + 420, &format!("s{i}"), 0.0))
            .collect();
        let mut seen = Vec::new();
        for win in &ws {
            let lo = win.pcm_offset_ms;
            let hi = lo + win.pcm.len() as u64 / SAMPLES_PER_MS;
            let visible: Vec<_> = all
                .iter()
                .filter(|s| s.end_ms > lo && s.start_ms < hi)
                .cloned()
                .collect();
            seen.extend(owned_segments(win, visible));
        }
        let texts: Vec<_> = seen.iter().map(|s| s.text.clone()).collect();
        let want: Vec<_> = all.iter().map(|s| s.text.clone()).collect();
        assert_eq!(texts, want);
    }

    #[tokio::test]
    async fn resume_after_midstream_failure_continues_at_right_sample() {
        let total = 8 * 16_000;
        // cut at an odd, non-ms-aligned sample so skip alignment is exercised
        let (f, opens, resolves) = fake(total, Some((40_005, true)), false);
        let mut w = Windower::new(
            AudioInput::Url("u".into()),
            Box::new(f),
            2_000,
            500,
            0,
            Some(8_000),
        );
        let ws = collect(&mut w).await.unwrap();
        assert_tiles(&ws, total, 0);
        // restarted from floor(40005/16)=2500 ms
        assert_eq!(*opens.lock().unwrap(), vec![0, 2_500]);
        assert_eq!(*resolves.lock().unwrap(), 2, "URL must be re-resolved");
    }

    #[tokio::test]
    async fn clean_short_stream_is_the_end_not_an_error() {
        // The audio track is 3 s but the container claimed 8 s.
        let (f, opens, _) = fake(8 * 16_000, Some((3 * 16_000, false)), false);
        let mut w = Windower::new(
            AudioInput::Url("u".into()),
            Box::new(f),
            2_000,
            500,
            0,
            Some(8_000),
        );
        let ws = collect(&mut w).await.unwrap();
        assert_eq!(ws.last().unwrap().end_ms, 3_000);
        assert_eq!(
            opens.lock().unwrap().len(),
            1,
            "no resume after a clean exit"
        );
    }

    #[tokio::test]
    async fn a_sub_millisecond_tail_makes_no_window() {
        // 2000 ms plus 5 samples: the tail is under 1 ms.
        let (f, _, _) = fake(2_000 * 16 + 5, None, false);
        let mut w = Windower::new(
            AudioInput::File("x".into()),
            Box::new(f),
            2_000,
            500,
            0,
            None,
        );
        let ws = collect(&mut w).await.unwrap();
        assert_eq!(ws.len(), 1);
        assert!(ws.iter().all(|x| x.end_ms > x.start_ms));
    }

    #[test]
    fn boundary_segment_start_is_clipped_into_its_window() {
        let win = Window {
            index: 1,
            start_ms: 10_000,
            end_ms: 40_000,
            pcm: vec![],
            pcm_offset_ms: 7_000,
        };
        let kept = owned_segments(
            &win,
            vec![
                seg(9_500, 11_000, "straddles", 0.0), // mid 10 250: ours
                seg(8_000, 9_900, "previous", 0.0),   // mid 8 950: not ours
            ],
        );
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].start_ms, kept[0].end_ms), (10_000, 11_000));
    }

    #[test]
    fn confident_silence_needs_segments_that_are_all_no_speech() {
        assert!(!is_confident_silence(&[]));
        assert!(is_confident_silence(&[seg(0, 1, "x", 0.9)]));
        assert!(!is_confident_silence(&[
            seg(0, 1, "x", 0.9),
            seg(1, 2, "y", 0.1)
        ]));
    }

    #[test]
    fn yt_dlp_gets_double_dash_before_the_url() {
        let a = yt_dlp_resolve_args("--exec=evil", &YoutubeAuth::Off);
        assert_eq!(a[a.len() - 2], "--");
        assert_eq!(a.last().unwrap(), "--exec=evil");
    }

    #[test]
    fn resolve_cookie_args_go_before_double_dash() {
        let auth = YoutubeAuth::Browser {
            browser: "firefox".into(),
            profile: Some("/h/.config/zen/a.Default".into()),
            label: "Zen".into(),
        };
        assert_eq!(
            yt_dlp_resolve_args("--exec=x", &auth),
            [
                "-f",
                "bestaudio",
                "-g",
                "--cookies-from-browser",
                "firefox:/h/.config/zen/a.Default",
                "--",
                "--exec=x"
            ]
        );
    }

    #[test]
    fn ffmpeg_args_keep_the_input_after_dash_i() {
        let a = ffmpeg_args("/x/a.wav", 61_005);
        let i = a.iter().position(|x| x == "-i").unwrap();
        assert_eq!(a[i + 1], "/x/a.wav");
        let ss = a.iter().position(|x| x == "-ss").unwrap();
        assert_eq!(a[ss + 1], "61.005");
        assert!(ss < i, "-ss before -i seeks the input");
        assert!(!ffmpeg_args("/x", 0).contains(&"-ss".to_string()));
    }

    #[tokio::test]
    async fn real_spawner_file_input_is_protected_from_option_names() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("-weird.wav");
        std::fs::write(&p, b"x").unwrap();
        let r = RealSpawner.resolve(&AudioInput::File(p)).await.unwrap();
        assert!(std::path::Path::new(&r).is_absolute(), "{r}");
    }

    #[test]
    fn reconnect_note_names_the_resume_position() {
        assert_eq!(
            reconnect_note(61_005),
            "[chevren debug] audio stream reconnected: -ss 61.005"
        );
    }

    #[tokio::test]
    async fn a_failed_stream_is_counted_as_one_reconnect() {
        // The first open dies with a failing exit after 3 s; the retry
        // re-resolves the URL and resumes at the read position.
        let (f, opens, resolves) = fake(8 * 16_000, Some((3 * 16_000, true)), false);
        let mut w = Windower::new(
            AudioInput::Url("u".into()),
            Box::new(f),
            2_000,
            500,
            0,
            Some(8_000),
        );
        assert_eq!(w.reconnects(), 0);
        collect(&mut w).await.unwrap();
        assert_eq!(w.reconnects(), 1);
        assert_eq!(*resolves.lock().unwrap(), 2);
        assert_eq!(opens.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn retries_are_capped() {
        let (f, opens, _) = fake(8 * 16_000, None, true);
        let mut w = Windower::new(
            AudioInput::Url("u".into()),
            Box::new(f),
            2_000,
            500,
            0,
            Some(8_000),
        );
        let err = loop {
            match w.next_window().await {
                Ok(Some(_)) => continue,
                Ok(None) => panic!("should not finish"),
                Err(e) => break e,
            }
        };
        assert!(matches!(err, AudioError::RetriesExhausted(3)));
        assert!(opens.lock().unwrap().len() >= 4);
    }

    #[test]
    fn filter_drops_hallucinations() {
        let segs = vec![
            seg(0, 1000, "Hello there", 0.1),
            seg(1000, 2000, "Maybe speech", 0.7),
            seg(2000, 3000, "  Thanks for watching!  ", 0.0),
            seg(3000, 4000, "Altyazı M.K.", 0.0),
            seg(4000, 5000, "Abone ol", 0.0),
            seg(5000, 6000, "Please subscribe to my channel", 0.0),
            seg(6000, 7000, "Okay", 0.0),
            seg(7000, 8000, "okay", 0.0),
            seg(8000, 9000, "OKAY", 0.0),
            seg(9000, 10000, "Okay", 0.0),
            seg(10000, 11000, "Fine", 0.0),
            seg(
                11000,
                12000,
                "I will subscribe to the newsletter that arrives every week, honestly",
                0.0,
            ),
            seg(12000, 13000, "Subscribe!", 0.0),
            seg(13000, 14000, "I subscribe to that idea.", 0.0),
            seg(14000, 15000, "Altyazı dosyasını indirmeyi unutma", 0.0),
            seg(15000, 16000, "Like and subscribe", 0.0),
        ];
        let kept: Vec<_> = filter_hallucinations(segs)
            .into_iter()
            .map(|s| s.text)
            .collect();
        assert_eq!(
            kept,
            vec![
                "Hello there",
                "Okay",
                "okay",
                "Fine",
                "I will subscribe to the newsletter that arrives every week, honestly",
                "I subscribe to that idea.",
                "Altyazı dosyasını indirmeyi unutma"
            ]
        );
    }

    // ---- real ffmpeg ----

    fn ffmpeg_ok() -> bool {
        std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    fn make_wav(dir: &std::path::Path, secs: u32) -> PathBuf {
        let p = dir.join("t.wav");
        let st = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!(
                "sine=frequency=440:sample_rate=16000:duration={secs}"
            ))
            .args(["-ac", "1"])
            .arg(&p)
            .status()
            .unwrap();
        assert!(st.success());
        p
    }

    #[tokio::test]
    async fn real_ffmpeg_file_windows() {
        if !ffmpeg_ok() {
            eprintln!("skipping: ffmpeg not installed");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let wav = make_wav(dir.path(), 7);
        let mut w = Windower::new(
            AudioInput::File(wav.clone()),
            Box::new(RealSpawner),
            3_000,
            1_000,
            0,
            Some(7_000),
        );
        let ws = collect(&mut w).await.unwrap();
        assert_eq!(ws.len(), 3);
        assert_eq!((ws[0].start_ms, ws[0].end_ms), (0, 3_000));
        assert_eq!(ws[0].pcm.len(), 4_000 * 16);
        assert_eq!(
            (ws[1].start_ms, ws[1].end_ms, ws[1].pcm_offset_ms),
            (3_000, 6_000, 2_000)
        );
        assert_eq!(ws[1].pcm.len(), 5_000 * 16);
        assert_eq!((ws[2].start_ms, ws[2].end_ms), (6_000, 7_000));
        assert!(
            ws[1].pcm.iter().any(|v| v.abs() > 0.1),
            "sine should be audible"
        );

        // seek/resume start in the middle of the file
        let mut w = Windower::new(
            AudioInput::File(wav),
            Box::new(RealSpawner),
            3_000,
            1_000,
            4_000,
            None,
        );
        let ws = collect(&mut w).await.unwrap();
        assert_eq!(ws[0].index, 1);
        assert_eq!(ws[0].start_ms, 3_000);
        assert_eq!(ws[0].pcm_offset_ms, 2_000);
        assert_eq!(ws.last().unwrap().end_ms, 7_000);
    }

    #[tokio::test]
    async fn real_ffmpeg_missing_file_is_error_after_retries_not_hang() {
        if !ffmpeg_ok() {
            eprintln!("skipping: ffmpeg not installed");
            return;
        }
        let mut w = Windower::new(
            AudioInput::File("/nonexistent/x.wav".into()),
            Box::new(RealSpawner),
            3_000,
            1_000,
            0,
            None,
        );
        assert!(w.next_window().await.is_err());
    }
}
