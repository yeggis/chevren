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
use crate::schedule::{CancelToken, SeekSignal, Step, WindowPlan};
use crate::subtitle::srt::write_srt_atomic;
use crate::translate::EngineChain;

/// The first Whisper window is this short so the first subtitle comes quickly.
pub const FIRST_WINDOW_MS: u64 = 10_000;
/// How often a waiting stage re-checks when a feed's sender is gone.
const IDLE_POLL: Duration = Duration::from_millis(250);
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
    /// Merges translated cues into `[start_ms, end_ms)`; `window` is the
    /// finished window's index (none for a held sentence finished later).
    pub fn merge_range(
        &self,
        start_ms: u64,
        end_ms: u64,
        translated: &[Cue],
        now_ms: u64,
        window: Option<usize>,
    ) -> Vec<Cue> {
        let mut st = self.state.lock().unwrap();
        if !translated.is_empty() {
            st.cues = merge_window(&st.cues, translated, start_ms, end_ms, now_ms);
            st.ranges.push((start_ms, end_ms));
        }
        if let Some(i) = window {
            st.windows_done.push(i);
        }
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

#[derive(Default)]
pub struct AsrOutcome {
    /// Every window of the audio was transcribed (also those a seek jumped over).
    pub eof: bool,
    /// Windows handed to the translation stage.
    pub windows: usize,
    /// Number of windows in the whole audio (known once `eof`).
    pub total_windows: usize,
    pub error: Option<AppError>,
    /// The model could not be loaded (nothing was transcribed).
    pub unavailable: bool,
}

pub struct AsrParams {
    pub lookahead_ms: u64,
    pub lang: String,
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

/// Reads windows, transcribes them and sends the cues on `tx`. Window 0 is
/// read while the model loads. Order follows a [`WindowPlan`]: the playhead's
/// look-ahead first; after a seek the reader restarts at the new position and
/// the windows it jumped over are filled once that region is covered.
/// Stops on cancel, on a dropped receiver or when every window is done.
#[allow(clippy::too_many_arguments)]
pub async fn asr_stage<L>(
    load: L,
    mut windower: Windower,
    playhead: Option<watch::Receiver<u64>>,
    seek: Option<watch::Receiver<SeekSignal>>,
    lost: CancelToken,
    cancel: CancelToken,
    params: AsrParams,
    tx: mpsc::Sender<WindowOut>,
) -> AsrOutcome
where
    L: std::future::Future<Output = Result<std::sync::Arc<dyn Transcriber>, AppError>>,
{
    let debug = std::env::var_os("CHEVREN_DEBUG").is_some();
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
    let mut plan = WindowPlan::new(windower.grid());
    let (mut playhead, mut seek) = (playhead, seek);
    let mut prefetched = Some(first);
    let mut tail: Vec<Segment> = Vec::new();
    let mut last_idx: Option<u64> = None;
    let mut seen_seeks = 0u64;
    loop {
        if cancel.is_cancelled() {
            break;
        }
        // Compare the seek counter, not the watch's "changed" flag: waiting
        // for a change marks it seen, which would lose a seek that woke us.
        if let Some(rx) = seek.as_ref() {
            let s = *rx.borrow();
            if s.n != seen_seeks {
                seen_seeks = s.n;
                if debug {
                    eprintln!("[chevren debug] seek to {} ms", s.to_ms);
                }
                plan.seek(s.to_ms);
            }
        }
        let res = match prefetched.take() {
            Some(r) => r,
            None => {
                let ph = playhead.as_mut().map_or(0, |r| *r.borrow_and_update());
                let look =
                    (playhead.is_some() && !lost.is_cancelled()).then_some(params.lookahead_ms);
                match plan.next(ph, look) {
                    Step::Finished => {
                        out.eof = true;
                        out.total_windows = plan.total().unwrap_or(0) as usize;
                        break;
                    }
                    Step::Wait => {
                        wait_for_change(&mut playhead, &mut seek, &lost, &cancel).await;
                        continue;
                    }
                    Step::Process(idx) => {
                        if idx != windower.next_index() {
                            windower.seek_window(idx);
                        }
                        tokio::select! {
                            r = windower.next_window() => r,
                            _ = cancel.cancelled() => break,
                        }
                    }
                }
            }
        };
        let win: Window = match res {
            Ok(Some(w)) => w,
            Ok(None) => {
                // The audio has no window here: that many windows exist.
                plan.set_eof(windower.next_index());
                continue;
            }
            Err(e) => {
                out.error = Some(AppError::Audio(e));
                break;
            }
        };
        // A window processed out of order breaks the repeat-filter context.
        if last_idx.is_none_or(|l| win.index != l + 1) {
            tail.clear();
        }
        last_idx = Some(win.index);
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
        if debug {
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
        // Handed on whole (transcribed): only now does it count as done, so a
        // window cut short by a stop is never skipped later.
        plan.mark_done(win.index);
    }
    out
}

/// Waits until the playhead or a seek moved, the feed died or the run stopped.
async fn wait_for_change(
    playhead: &mut Option<watch::Receiver<u64>>,
    seek: &mut Option<watch::Receiver<SeekSignal>>,
    lost: &CancelToken,
    cancel: &CancelToken,
) {
    async fn changed<T>(rx: &mut Option<watch::Receiver<T>>) {
        match rx {
            Some(r) => {
                if r.changed().await.is_err() {
                    // Sender gone: nothing will move; poll for cancel.
                    tokio::time::sleep(IDLE_POLL).await;
                }
            }
            None => std::future::pending().await,
        }
    }
    tokio::select! {
        _ = cancel.cancelled() => {}
        _ = lost.cancelled() => {}
        _ = changed(playhead) => {}
        _ = changed(seek) => {}
    }
}

#[derive(Default)]
pub struct StageOutcome {
    pub untranslated: usize,
    pub merged: usize,
}

/// A silence longer than this between a held tail and the next window's
/// first cue means the sentence did end: the tail is translated on its own.
const TAIL_JOIN_MAX_GAP_MS: u64 = 3_000;

/// Translates `source` (context: `prefix`) and refreshes `prefix` from the
/// lines that were actually output. Returns how many trailing cues were held
/// back (sentence cut at the end) and the translated cues.
async fn translate_source(
    source: &[Cue],
    prefix: &mut Vec<String>,
    hold_tail: bool,
    chain: &EngineChain,
    cfg: &Config,
    out: &mut StageOutcome,
) -> (usize, Vec<Cue>) {
    let o = translate_cues_ctx(source, prefix, hold_tail, chain, cfg, |_| {
        std::future::ready(ControlFlow::Continue(()))
    })
    .await;
    out.untranslated += o.untranslated;
    let upto = source.len() - o.held;
    if upto > 0 {
        let keep = cfg.context_lines.max(1);
        *prefix = source[upto.saturating_sub(keep)..upto]
            .iter()
            .map(|c| c.text.clone())
            .collect();
    }
    (o.held, o.cues)
}

/// Translates and publishes a held sentence that no later window continues.
async fn flush_held(
    held: &mut Vec<Cue>,
    prefix: &mut Vec<String>,
    chain: &EngineChain,
    cfg: &Config,
    publisher: &Publisher,
    now_ms: u64,
    out: &mut StageOutcome,
) -> ControlFlow<()> {
    let tail = std::mem::take(held);
    let (Some(first), Some(last)) = (tail.first(), tail.last()) else {
        return ControlFlow::Continue(());
    };
    let (start, end) = (first.start_ms, last.end_ms.max(first.start_ms + 1));
    let (_, translated) = translate_source(&tail, prefix, false, chain, cfg, out).await;
    if publisher.cancel.is_cancelled() {
        return ControlFlow::Break(());
    }
    let all = publisher.merge_range(start, end, &translated, now_ms, None);
    if !translated.is_empty() {
        return publisher.publish(&all).await;
    }
    ControlFlow::Continue(())
}

/// Translates each window as it arrives (previous window's last lines as
/// context), merges it into the running list and publishes. A sentence the
/// engine reports as cut at the window's end (`open_tail`) is held back and
/// translated together with the next window's first lines.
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
    // Source cues of a sentence cut at the end of the previous window.
    let mut held: Vec<Cue> = Vec::new();
    let now_of = || match (mode, &playhead) {
        (Mode::AutoThenWhisper, Some(rx)) => *rx.borrow(),
        _ => 0,
    };
    // Windows that arrived but are not translated yet: after a seek the one
    // at the playhead goes first, not the oldest.
    let mut queue: Vec<WindowOut> = Vec::new();
    let mut closed = false;
    // The window whose lines are the translation context / held tail.
    let mut last_idx: Option<usize> = None;
    loop {
        if publisher.cancel.is_cancelled() {
            break;
        }
        if queue.is_empty() {
            let w = tokio::select! {
                w = rx.recv() => w,
                _ = publisher.cancel.cancelled() => None,
            };
            match w {
                Some(w) => queue.push(w),
                None => break,
            }
        }
        while !closed {
            match rx.try_recv() {
                Ok(w) => queue.push(w),
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => closed = true,
            }
        }
        let ph = playhead.as_ref().map_or(0, |r| *r.borrow());
        let at = (0..queue.len())
            .min_by_key(|&i| (queue[i].end_ms <= ph, queue[i].start_ms))
            .unwrap_or(0);
        let w = queue.swap_remove(at);
        let contiguous = last_idx.is_some_and(|l| w.index == l + 1);
        last_idx = Some(w.index);
        let joins = contiguous
            && match (held.last(), w.cues.first()) {
                (Some(t), Some(f)) => f.start_ms.saturating_sub(t.end_ms) <= TAIL_JOIN_MAX_GAP_MS,
                _ => false,
            };
        if !joins
            && flush_held(
                &mut held,
                &mut prefix,
                chain,
                cfg,
                publisher,
                now_of(),
                &mut out,
            )
            .await
            .is_break()
        {
            return out;
        }
        if !contiguous {
            // Another part of the video: its lines are no context here.
            prefix.clear();
        }
        let mut source = std::mem::take(&mut held);
        source.extend(w.cues.iter().cloned());
        let (n_held, translated) = if source.is_empty() {
            (0, Vec::new())
        } else {
            translate_source(&source, &mut prefix, true, chain, cfg, &mut out).await
        };
        if publisher.cancel.is_cancelled() {
            break;
        }
        // The merge range covers the carried cues (they lie in the previous
        // window) and stops short of a newly held sentence, which keeps
        // whatever shows there until the next window finishes it.
        let start = source
            .first()
            .map_or(w.start_ms, |c| c.start_ms.min(w.start_ms));
        let end = if n_held > 0 {
            source[source.len() - n_held].start_ms
        } else {
            w.end_ms
        };
        held = source.split_off(source.len() - n_held);
        let all = publisher.merge_range(start, end, &translated, now_of(), Some(w.index));
        out.merged += 1;
        if !translated.is_empty() && publisher.publish(&all).await.is_break() {
            return out;
        }
    }
    // The audio ended with a sentence still open: translate it as it is.
    if !publisher.cancel.is_cancelled() {
        let _ = flush_held(
            &mut held,
            &mut prefix,
            chain,
            cfg,
            publisher,
            now_of(),
            &mut out,
        )
        .await;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translate::{Engine, EngineError, Slot};
    use std::sync::Arc;

    /// Joins each request's lines into one group. The reply is `open_tail`
    /// when the request has at most `open_up_to` lines, so tests choose which
    /// calls report a cut sentence. Records every request's lines.
    struct Joiner {
        open_up_to: usize,
        seen: Mutex<Vec<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl Engine for Joiner {
        async fn complete(&self, _m: &str, _k: &str, p: &str) -> Result<String, EngineError> {
            let v: serde_json::Value =
                serde_json::from_str(p.rsplit("Input:\n").next().unwrap()).unwrap();
            let lines: Vec<String> = v["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["text"].as_str().unwrap().to_string())
                .collect();
            let ids: Vec<usize> = (1..=lines.len()).collect();
            let text = format!("tr:{}", lines.join("+"));
            let open = lines.len() <= self.open_up_to;
            self.seen.lock().unwrap().push(lines);
            Ok(serde_json::json!({
                "groups": [{"ids": ids, "text": text}],
                "open_tail": open
            })
            .to_string())
        }
    }

    fn setup(open_up_to: usize) -> (Arc<Joiner>, EngineChain, Publisher, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let j = Arc::new(Joiner {
            open_up_to,
            seen: Mutex::new(Vec::new()),
        });
        let chain = EngineChain::new(vec![Slot {
            engine: j.clone(),
            model: "m".into(),
            key: "k".into(),
        }]);
        let publisher = Publisher::new(
            dir.path().join("x.srt"),
            Cache::new(dir.path().join("cache")),
            "v".into(),
            "tr".into(),
            false,
            None,
            Instant::now(),
            CancelToken::new(),
        );
        (j, chain, publisher, dir)
    }

    fn cue(s: u64, e: u64, t: &str) -> Cue {
        Cue {
            start_ms: s,
            end_ms: e,
            text: t.into(),
            origin: Origin::Whisper,
        }
    }

    fn win(index: usize, start: u64, end: u64, cues: Vec<Cue>) -> WindowOut {
        WindowOut {
            index,
            start_ms: start,
            end_ms: end,
            cues,
        }
    }

    async fn run_stage(
        wins: Vec<WindowOut>,
        chain: &EngineChain,
        publisher: &Publisher,
    ) -> StageOutcome {
        let (tx, rx) = mpsc::channel(8);
        for w in wins {
            tx.send(w).await.unwrap();
        }
        drop(tx);
        let cfg = Config::default();
        translate_stage(rx, chain, &cfg, Mode::WhisperOnly, publisher, None).await
    }

    fn texts(p: &Publisher) -> Vec<(u64, u64, String)> {
        p.state
            .lock()
            .unwrap()
            .cues
            .iter()
            .map(|c| (c.start_ms, c.end_ms, c.text.clone()))
            .collect()
    }

    #[tokio::test]
    async fn sentence_cut_at_a_window_edge_is_translated_whole() {
        // Only the 2-line request (window 0 alone) reports a cut sentence.
        let (j, chain, publisher, _d) = setup(2);
        let wins = vec![
            win(
                0,
                0,
                10_000,
                vec![cue(5000, 7000, "went to the"), cue(8000, 9500, "big store")],
            ),
            win(1, 10_000, 40_000, vec![cue(10_200, 11_000, "and left.")]),
        ];
        let out = run_stage(wins, &chain, &publisher).await;
        let seen = j.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        // The cut sentence goes out again with the next window, never alone.
        assert_eq!(seen[1], ["went to the", "big store", "and left."]);
        let cues = texts(&publisher);
        assert_eq!(cues.len(), 1, "{cues:?}");
        assert_eq!(cues[0].2, "tr:went to the+big store+and left.");
        assert_eq!((cues[0].0, cues[0].1), (5000, 11_000));
        assert_eq!((out.merged, out.untranslated), (2, 0));
        assert_eq!(publisher.windows_done(), 2);
    }

    #[tokio::test]
    async fn held_sentence_is_translated_alone_when_the_audio_ends() {
        // Every reply says "open", but nothing follows: still output at the end.
        let (j, chain, publisher, _d) = setup(usize::MAX);
        let wins = vec![win(0, 0, 10_000, vec![cue(8000, 9500, "and then")])];
        run_stage(wins, &chain, &publisher).await;
        assert_eq!(j.seen.lock().unwrap().len(), 2, "held, then flushed");
        let cues = texts(&publisher);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].2, "tr:and then");
    }

    #[tokio::test]
    async fn held_sentence_is_not_joined_across_a_long_silence() {
        let (j, chain, publisher, _d) = setup(1);
        let wins = vec![
            win(0, 0, 10_000, vec![cue(8000, 9500, "first")]),
            win(1, 10_000, 40_000, vec![cue(30_000, 31_000, "second one")]),
        ];
        run_stage(wins, &chain, &publisher).await;
        let seen = j.seen.lock().unwrap().clone();
        assert_eq!(seen[0], ["first"]);
        assert_eq!(seen[1], ["first"], "flushed on its own");
        assert_eq!(seen[2], ["second one"]);
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["tr:first", "tr:second one"]);
    }

    #[tokio::test]
    async fn queued_windows_are_translated_playhead_first_then_oldest() {
        let (j, chain, publisher, _d) = setup(0);
        let wins = vec![
            win(0, 0, 10_000, vec![cue(1000, 2000, "a0")]),
            win(1, 10_000, 40_000, vec![cue(11_000, 12_000, "a1")]),
            win(2, 40_000, 70_000, vec![cue(41_000, 42_000, "a2")]),
            win(3, 70_000, 100_000, vec![cue(71_000, 72_000, "a3")]),
        ];
        let (tx, rx) = mpsc::channel(8);
        for w in wins {
            tx.send(w).await.unwrap();
        }
        drop(tx);
        let (_ph_tx, ph_rx) = watch::channel(75_000u64);
        let cfg = Config::default();
        let out =
            translate_stage(rx, &chain, &cfg, Mode::WhisperOnly, &publisher, Some(ph_rx)).await;
        let first_lines: Vec<String> = j
            .seen
            .lock()
            .unwrap()
            .iter()
            .map(|l| l[0].clone())
            .collect();
        assert_eq!(first_lines, ["a3", "a0", "a1", "a2"]);
        assert_eq!(out.merged, 4);
        // Out-of-order arrival still yields a time-ordered list, nothing lost.
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["tr:a0", "tr:a1", "tr:a2", "tr:a3"]);
        assert_eq!(publisher.windows_done(), 4);
    }

    #[tokio::test]
    async fn a_held_sentence_is_not_joined_across_a_seek() {
        // Window 0 ends open; the next window is 5 (a jump), 1 s later in time
        // terms would otherwise look like a continuation.
        let (j, chain, publisher, _d) = setup(1);
        let wins = vec![
            win(0, 0, 10_000, vec![cue(8000, 9500, "cut off")]),
            win(5, 10_000, 40_000, vec![cue(10_500, 11_000, "new place")]),
        ];
        run_stage(wins, &chain, &publisher).await;
        let seen = j.seen.lock().unwrap().clone();
        assert_eq!(seen[0], ["cut off"]);
        assert_eq!(seen[1], ["cut off"], "flushed alone");
        assert!(!seen[2].contains(&"cut off".to_string()), "{seen:?}");
    }
}
