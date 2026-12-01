//! Shared state and stages of a run: subtitle publishing (SRT, cue cache,
//! player reload) and the Whisper pipeline (ASR stage -> translation stage).

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};

use crate::app::AppError;
use crate::asr::audio::{
    Window, Windower, filter_hallucinations, is_confident_silence, owned_segments,
};
use crate::asr::{Segment, Transcriber};
use crate::cache::{Cache, CuesFile, ResumeKey};
use crate::config::Config;
use crate::cue::{Cue, Origin};
use crate::merge::merge_window;
use crate::messages;
use crate::pipeline::{PipelineOutput, translate_cues, translate_cues_ctx};
use crate::player::{PlayerError, SubPlayer};
use crate::resume::{Restored, pending_whisper_runs};
use crate::schedule::{CancelToken, SeekSignal, Step, WindowPlan};
use crate::subtitle::srt::write_srt_atomic;
use crate::translate::EngineChain;

/// The first Whisper window is this short so the first subtitle comes quickly.
pub const FIRST_WINDOW_MS: u64 = 10_000;
/// How often a waiting stage re-checks when a feed's sender is gone.
const IDLE_POLL: Duration = Duration::from_millis(250);
/// Trailing raw segments of the previous window shown to the repeat filter.
const REPEAT_TAIL: usize = 2;
/// Windows starting more than this far past the playhead are not urgent:
/// they wait for company so several go out in one translation request.
const LOOKAHEAD_BUDGET_MS: u64 = 60_000;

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
    /// Translated caption cues of an earlier run, kept as they are.
    base: Vec<Cue>,
    key: Option<ResumeKey>,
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
    /// Progress listener (the GUI); none in the CLI.
    events: Mutex<Option<crate::events::EventTx>>,
    /// `FirstSub` goes out once.
    first_event_sent: std::sync::atomic::AtomicBool,
    /// Serialises the SRT and cue-cache writes, so a slower writer holding an
    /// older snapshot can never land after (and over) a newer one.
    write_lock: tokio::sync::Mutex<()>,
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
                base: Vec::new(),
                key: None,
            }),
            write_lock: tokio::sync::Mutex::new(()),
            events: Mutex::new(None),
            first_event_sent: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Reports `FirstSub` and `Translated` after successful publishes.
    pub fn set_events(&self, tx: crate::events::EventTx) {
        *self.events.lock().unwrap() = Some(tx);
    }

    /// Tells the listener that a publish succeeded.
    fn announce(&self) {
        use crate::events::{RunEvent, merge_ranges, send};
        let tx = self.events.lock().unwrap().clone();
        if tx.is_none() {
            return;
        }
        if !self
            .first_event_sent
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            send(&tx, RunEvent::FirstSub);
        }
        let st = self.state.lock().unwrap();
        let ranges: Vec<(u64, u64)> = st
            .cues
            .iter()
            .filter(|c| !c.untranslated)
            .map(|c| (c.start_ms, c.end_ms))
            .collect();
        let done = ranges.len();
        let total = st.cues.len();
        // Sent while `state` is still held so concurrent publishers cannot
        // deliver an older snapshot after a newer one (channel is unbounded).
        send(
            &tx,
            RunEvent::Translated {
                ranges: merge_ranges(&ranges),
                done,
                total,
            },
        );
        drop(st);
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
        out.extend(
            st.base
                .iter()
                .chain(new)
                .filter(|c| !inside(&st.ranges, c))
                .cloned(),
        );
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

    /// Whether a Whisper window already replaced what shows at `ms`.
    pub fn whisper_covers(&self, ms: u64) -> bool {
        self.state
            .lock()
            .unwrap()
            .ranges
            .iter()
            .any(|(a, b)| ms >= *a && ms < *b)
    }

    /// Names what this run's merge state is made with (saved in `.cues.json`).
    pub fn set_key(&self, key: ResumeKey) {
        self.state.lock().unwrap().key = Some(key);
    }

    /// Starts from an earlier run's state: its cues show at once, its
    /// Whisper windows count as merged and its translated caption cues stay.
    pub fn restore(&self, r: &Restored) {
        let mut st = self.state.lock().unwrap();
        st.cues = r.cues.clone();
        st.ranges = r.ranges.clone();
        st.windows_done = r.windows_done.clone();
        st.total_windows = r.total_windows;
        st.base = r.base.clone();
    }

    /// The running list as it is now.
    pub fn cues_snapshot(&self) -> Vec<Cue> {
        self.state.lock().unwrap().cues.clone()
    }

    /// Cues still in the source language because no engine translated them.
    pub fn untranslated_cues(&self) -> usize {
        let st = self.state.lock().unwrap();
        st.cues.iter().filter(|c| c.untranslated).count()
    }

    /// Replaces the cues starting in `[start_ms, end_ms)` with `new`
    /// (a re-translated run: no playhead rules apply to it).
    pub fn replace_range(&self, start_ms: u64, end_ms: u64, new: &[Cue]) {
        let mut st = self.state.lock().unwrap();
        let mut out: Vec<Cue> = st
            .cues
            .iter()
            .filter(|c| c.start_ms < start_ms || c.start_ms >= end_ms)
            .cloned()
            .collect();
        out.extend(new.iter().cloned());
        out.sort_by_key(|c| (c.start_ms, c.end_ms));
        for i in 1..out.len() {
            let next_start = out[i].start_ms;
            if out[i - 1].end_ms > next_start {
                out[i - 1].end_ms = next_start;
            }
        }
        out.retain(|c| c.start_ms < c.end_ms);
        st.cues = out;
    }

    /// Merges one translated Whisper window into the running list.
    /// Merges translated cues into `[start_ms, end_ms)`; `window` is the
    /// finished window's index (none for a held sentence finished later).
    ///
    /// `clear` replaces the range even with nothing to put in it: a window
    /// Whisper is sure holds no speech wipes wrong auto captions there.
    pub fn merge_range(
        &self,
        start_ms: u64,
        end_ms: u64,
        translated: &[Cue],
        now_ms: u64,
        window: Option<usize>,
        clear: bool,
    ) -> Vec<Cue> {
        let mut st = self.state.lock().unwrap();
        if !translated.is_empty() || clear {
            st.cues = merge_window(&st.cues, translated, start_ms, end_ms, now_ms);
            st.ranges.push((start_ms, end_ms));
        }
        if let Some(i) = window {
            st.windows_done.push(i);
        }
        st.cues.clone()
    }

    /// Counts windows translated together with another one as done.
    pub fn mark_windows_done(&self, windows: &[usize]) {
        self.state
            .lock()
            .unwrap()
            .windows_done
            .extend_from_slice(windows);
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
        done.dedup();
        self.cache.write_cues_atomic(
            &self.video_id,
            &self.lang,
            &CuesFile {
                cues: st.cues.clone(),
                windows_done: done,
                whisper_total_windows: st.total_windows,
                key: st.key.clone(),
            },
        )
    }

    fn fail(&self, e: AppError) -> ControlFlow<()> {
        *self.failure.lock().unwrap() = Some(e);
        self.cancel.cancel();
        ControlFlow::Break(())
    }

    /// Writes the current cue list (SRT and cue cache) and shows it in the
    /// player. `Break` means the run must stop (player closed or a hard
    /// failure).
    ///
    /// The list is read after the write lock is taken, not passed in: with two
    /// tasks publishing (auto captions, Whisper) the one that waited writes
    /// the newest state instead of overwriting it with its older snapshot.
    pub async fn publish(&self) -> ControlFlow<()> {
        if self.cancel.is_cancelled() {
            return ControlFlow::Break(());
        }
        {
            let _w = self.write_lock.lock().await;
            let cues = self.state.lock().unwrap().cues.clone();
            if let Err(e) = write_srt_atomic(&self.srt, &cues) {
                return self.fail(e.into());
            }
            if let Err(e) = self.write_cues() {
                return self.fail(e.into());
            }
        }
        crate::app::stage(self.started, "batch translated");
        let mut guard = self.player.lock().await;
        let Some(p) = guard.as_mut() else {
            drop(guard);
            self.announce();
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
                drop(guard);
                self.announce();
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
                drop(guard);
                self.announce();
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
    /// Whisper returned speech-less segments only (all above the no-speech
    /// threshold). Zero segments is *not* silence: that carries no
    /// confidence value, so auto captions stay (a wrong caption beats losing
    /// real speech Whisper merely missed).
    pub silent: bool,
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
    /// Windows an earlier run already transcribed and merged: not redone.
    pub done: Vec<usize>,
    /// The earlier run's window count, when it reached the audio's end.
    pub known_total: Option<usize>,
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
            untranslated: false,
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
    let resuming = !params.done.is_empty() || params.known_total.is_some();
    // A resumed run does not read ahead: the first window it needs is only
    // known once the plan has skipped the finished ones.
    let (loaded, first) = if resuming {
        tokio::select! {
            r = load => (r, None),
            _ = cancel.cancelled() => return out,
        }
    } else {
        tokio::select! {
            r = async { tokio::join!(load, windower.next_window()) } => (r.0, Some(r.1)),
            _ = cancel.cancelled() => return out,
        }
    };
    let transcriber = match loaded {
        Ok(t) => t,
        Err(e) => {
            out.error = Some(e);
            out.unavailable = true;
            return out;
        }
    };
    let mut plan = WindowPlan::new(windower.grid());
    if resuming {
        if debug {
            eprintln!(
                "[chevren debug] resume: {} window(s) already done, total {:?}",
                params.done.len(),
                params.known_total
            );
        }
        plan.resume(&params.done, params.known_total);
        // A start time still counts: the part before it is filled in later.
        if windower.next_index() > 0 {
            plan.seek(windower.next_start_ms());
        }
    }
    // The windower may begin past window 0 (start time): treat that as a seek
    // so the skipped windows become gaps and are filled in later.
    if let Some(Ok(Some(w))) = &first {
        if w.index > 0 {
            plan.seek(w.start_ms);
        }
    }
    let (mut playhead, mut seek) = (playhead, seek);
    let mut prefetched = first;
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
        let silent = is_confident_silence(&owned);
        let kept = filter_with_tail(&tail, owned.clone());
        tail.extend(owned);
        let keep_from = tail.len().saturating_sub(REPEAT_TAIL);
        tail.drain(..keep_from);
        let item = WindowOut {
            index: win.index as usize,
            start_ms: win.start_ms,
            end_ms: win.end_ms,
            cues: to_cues(kept),
            silent,
        };
        out.windows += 1;
        // A full channel must not hold a cancelled run.
        let sent = tokio::select! {
            r = tx.send(item) => r,
            _ = cancel.cancelled() => break,
        };
        if sent.is_err() {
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
    /// Whisper windows merged (a batched merge counts every window in it).
    pub merged: usize,
    /// A translation request was already made (only the very first one is
    /// kept small for a fast first subtitle).
    pub first_sent: bool,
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
    let small_first = !out.first_sent;
    out.first_sent = true;
    let o = translate_cues_ctx(source, prefix, hold_tail, small_first, chain, cfg, |_| {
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

/// Sends the Whisper cues an earlier run left in the source language back
/// through translation (same grouping and layout, times kept) and puts the
/// result in their place. Returns how many lines are still untranslated.
pub async fn retranslate_pending(
    publisher: &Publisher,
    chain: &EngineChain,
    cfg: &Config,
) -> usize {
    // A resumed run has no first subtitle to hurry: regular batches only.
    let mut out = StageOutcome {
        first_sent: true,
        ..StageOutcome::default()
    };
    for run in pending_whisper_runs(&publisher.cues_snapshot()) {
        let (Some(first), Some(last)) = (run.first(), run.last()) else {
            continue;
        };
        let (start, end) = (first.start_ms, last.end_ms.max(first.start_ms + 1));
        let before = out.untranslated;
        let mut prefix = Vec::new();
        let (_, translated) = tokio::select! {
            r = translate_source(&run, &mut prefix, false, chain, cfg, &mut out) => r,
            _ = publisher.cancel.cancelled() => return out.untranslated,
        };
        if publisher.cancel.is_cancelled() {
            break;
        }
        // Nothing translated this time: leave the lines as they were.
        if out.untranslated - before >= run.len() {
            continue;
        }
        publisher.replace_range(start, end, &translated);
        if publisher.publish().await.is_break() {
            break;
        }
    }
    out.untranslated
}

/// Translates the caption lines an earlier run did not get to, one run of
/// neighbours at a time. The publisher keeps the earlier translated cues.
pub async fn translate_auto_runs(
    runs: &[Vec<Cue>],
    chain: &EngineChain,
    cfg: &Config,
    publisher: &Publisher,
) -> PipelineOutput {
    let mut total = PipelineOutput {
        cues: Vec::new(),
        untranslated: 0,
        stopped: false,
        held: 0,
    };
    for run in runs {
        let so_far = total.cues.clone();
        let o = translate_cues(run, chain, cfg, |cues| {
            let mut all = so_far.clone();
            all.extend_from_slice(cues);
            publisher.apply_auto(&all);
            async move { publisher.publish().await }
        })
        .await;
        total.cues.extend(o.cues);
        total.untranslated += o.untranslated;
        if o.stopped {
            total.stopped = true;
            break;
        }
    }
    total
}

/// How far past the playhead an uncovered caption line may start and still
/// be translated now: a request takes a few seconds, so the line is ready
/// when the playhead gets there.
const AUTO_LEAD_MS: u64 = 5_000;

/// A request starting this far after the previous one's last line follows a
/// seek (playing on starts about at that line): it is small again, someone
/// waits for it.
const SEEK_GAP_MS: u64 = 10_000;

/// Auto captions in a run that has Whisper too: they only fill the time until
/// Whisper's translated windows replace them, so a line is translated only
/// when it is about to show and no Whisper window covers it yet (one small
/// batch at the playhead, again after a seek or when the playhead runs out
/// of translated lines). Once Whisper has finished (`whisper_done`), lines
/// still uncovered (Whisper stopped early or heard nothing there) are
/// translated in regular batches, so the captions stay complete.
pub async fn translate_auto_lazy(
    runs: &[Vec<Cue>],
    chain: &EngineChain,
    cfg: &Config,
    publisher: &Publisher,
    playhead: Option<watch::Receiver<u64>>,
    whisper_done: &CancelToken,
) -> PipelineOutput {
    let mut total = PipelineOutput {
        cues: Vec::new(),
        untranslated: 0,
        stopped: false,
        held: 0,
    };
    // Request sizes of the primary engine (a smaller fallback gets chunks).
    let (first_lines, batch_lines) = chain.batch_plan(cfg);
    // Lines already sent (translated or not): never sent twice.
    let mut sent: Vec<Vec<bool>> = runs.iter().map(|r| vec![false; r.len()]).collect();
    // The next request's first line `(run, index)` and its length, if any.
    let next = |sent: &[Vec<bool>], from: Option<(u64, u64)>, max: usize| {
        let open =
            |r: usize, i: usize| !sent[r][i] && !publisher.whisper_covers(runs[r][i].start_ms);
        for (r, run) in runs.iter().enumerate() {
            for (i, cue) in run.iter().enumerate() {
                if !open(r, i) {
                    continue;
                }
                if let Some((ph, lead)) = from {
                    if cue.end_ms <= ph {
                        continue;
                    }
                    if cue.start_ms > ph.saturating_add(lead) {
                        return None;
                    }
                }
                let mut n = 1;
                while n < max && i + n < runs[r].len() && open(r, i + n) {
                    n += 1;
                }
                return Some((r, i, n));
            }
        }
        None
    };
    let mut ph_rx = playhead;
    let mut tail = false;
    // The first request, and the first one after a seek (it starts before the
    // last one sent or well after its end), are small: someone waits
    // for that subtitle. Every other one is a regular batch, which stops at the
    // first line Whisper already covers.
    let mut any_sent = false;
    let mut last_span: Option<(u64, u64)> = None;
    loop {
        if publisher.cancel.is_cancelled() {
            return total;
        }
        if !tail && whisper_done.is_cancelled() {
            tail = true;
        }
        let pick = if tail {
            next(&sent, None, batch_lines)
        } else {
            let ph = ph_rx.as_mut().map(|r| *r.borrow_and_update());
            ph.and_then(|ph| next(&sent, Some((ph, AUTO_LEAD_MS)), batch_lines))
        };
        let Some((r, i, n)) = pick else {
            if tail {
                return total;
            }
            tokio::select! {
                _ = publisher.cancel.cancelled() => {}
                _ = whisper_done.cancelled() => {}
                _ = async {
                    match &mut ph_rx {
                        Some(rx) => {
                            if rx.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                        None => std::future::pending().await,
                    }
                } => {}
            }
            continue;
        };
        let at = runs[r][i].start_ms;
        let seeked = last_span.is_none_or(|(a, b)| at < a || at > b.saturating_add(SEEK_GAP_MS));
        let n = if !tail && seeked {
            n.min(first_lines)
        } else {
            n
        };
        last_span = Some((at, runs[r][i + n - 1].end_ms));
        sent[r][i..i + n].iter_mut().for_each(|s| *s = true);
        let run = &runs[r];
        let keep = cfg.context_lines;
        let prefix: Vec<String> = run[i.saturating_sub(keep)..i]
            .iter()
            .map(|c| c.text.clone())
            .collect();
        let so_far = total.cues.clone();
        let small_first = !any_sent;
        any_sent = true;
        let o = translate_cues_ctx(
            &run[i..i + n],
            &prefix,
            false,
            small_first,
            chain,
            cfg,
            |cues| {
                let mut all = so_far.clone();
                all.extend_from_slice(cues);
                publisher.apply_auto(&all);
                async move { publisher.publish().await }
            },
        )
        .await;
        total.cues.extend(o.cues);
        total.untranslated += o.untranslated;
        if o.stopped {
            total.stopped = true;
            return total;
        }
    }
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
    let (_, translated) = tokio::select! {
        r = translate_source(&tail, prefix, false, chain, cfg, out) => r,
        _ = publisher.cancel.cancelled() => return ControlFlow::Break(()),
    };
    if publisher.cancel.is_cancelled() {
        return ControlFlow::Break(());
    }
    publisher.merge_range(start, end, &translated, now_ms, None, false);
    if !translated.is_empty() {
        return publisher.publish().await;
    }
    ControlFlow::Continue(())
}

/// Queue positions of the window at `at` and the windows that directly
/// follow it by index (as far as they are queued), in order.
fn consecutive_from(queue: &[WindowOut], at: usize) -> Vec<usize> {
    let mut run = vec![at];
    let mut next = queue[at].index + 1;
    while let Some(p) = queue.iter().position(|q| q.index == next) {
        run.push(p);
        next += 1;
    }
    run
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
    let batch = chain.batch_plan(cfg).1;
    let mut ph_wait = playhead.clone();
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
        let run = consecutive_from(&queue, at);
        let run_lines: usize = run.iter().map(|&i| queue[i].cues.len()).sum();
        // Far ahead of the playhead nobody waits for it: hold the window
        // until more arrive (one request instead of several), the playhead
        // closes in, or the audio ends.
        if !closed
            && queue[at].start_ms > ph.saturating_add(LOOKAHEAD_BUDGET_MS)
            && run_lines < batch
        {
            tokio::select! {
                w = rx.recv() => match w {
                    Some(w) => queue.push(w),
                    None => closed = true,
                },
                _ = async {
                    match &mut ph_wait {
                        Some(r) => {
                            if r.changed().await.is_err() {
                                tokio::time::sleep(IDLE_POLL).await;
                            }
                        }
                        None => std::future::pending().await,
                    }
                } => {}
                _ = publisher.cancel.cancelled() => {}
            }
            continue;
        }
        // The window at the playhead goes at once, never waiting for more;
        // it takes the following windows that are already queued along (up
        // to one batch), like a window ahead of the playhead does.
        let mut take = vec![at];
        let mut lines = queue[at].cues.len();
        for &i in run.iter().skip(1) {
            if lines + queue[i].cues.len() > batch {
                break;
            }
            lines += queue[i].cues.len();
            take.push(i);
        }
        let mut parts: Vec<WindowOut> = Vec::with_capacity(take.len());
        let mut order = take.clone();
        order.sort_unstable_by(|a, b| b.cmp(a));
        for i in order {
            parts.push(queue.swap_remove(i));
        }
        parts.sort_by_key(|p| p.index);
        let extra: Vec<usize> = parts.iter().skip(1).map(|p| p.index).collect();
        let tail_idx = parts.last().map_or(0, |p| p.index);
        let mut parts = parts.into_iter();
        let mut w = parts
            .next()
            .unwrap_or_else(|| unreachable!("one window taken"));
        for p in parts {
            w.end_ms = p.end_ms;
            w.silent &= p.silent;
            w.cues.extend(p.cues);
        }
        let contiguous = last_idx.is_some_and(|l| w.index == l + 1);
        last_idx = Some(tail_idx);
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
            tokio::select! {
                r = translate_source(&source, &mut prefix, true, chain, cfg, &mut out) => r,
                _ = publisher.cancel.cancelled() => break,
            }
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
        // A confidently silent window with nothing carried over wipes the
        // auto captions of its range (only when auto captions exist).
        let clear = w.silent && source.is_empty() && n_held == 0 && mode == Mode::AutoThenWhisper;
        publisher.merge_range(start, end, &translated, now_of(), Some(w.index), clear);
        publisher.mark_windows_done(&extra);
        out.merged += 1 + extra.len();
        if (!translated.is_empty() || clear) && publisher.publish().await.is_break() {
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
            untranslated: false,
        }
    }

    fn win(index: usize, start: u64, end: u64, cues: Vec<Cue>) -> WindowOut {
        WindowOut {
            index,
            start_ms: start,
            end_ms: end,
            cues,
            silent: false,
        }
    }

    async fn run_stage(
        wins: Vec<WindowOut>,
        chain: &EngineChain,
        publisher: &Publisher,
    ) -> StageOutcome {
        run_stage_mode(wins, chain, publisher, Mode::WhisperOnly).await
    }

    async fn run_stage_mode(
        wins: Vec<WindowOut>,
        chain: &EngineChain,
        publisher: &Publisher,
        mode: Mode,
    ) -> StageOutcome {
        let (tx, rx) = mpsc::channel(8);
        for w in wins {
            tx.send(w).await.unwrap();
        }
        drop(tx);
        let cfg = Config::default();
        translate_stage(rx, chain, &cfg, mode, publisher, None).await
    }

    /// Windows arrive one at a time, each after the previous one is merged
    /// (nothing is queued, so nothing is translated together).
    async fn run_stage_seq(
        wins: Vec<WindowOut>,
        chain: &EngineChain,
        publisher: &Publisher,
    ) -> StageOutcome {
        let (tx, rx) = mpsc::channel(1);
        let cfg = Config::default();
        let feed = async {
            for (n, w) in wins.into_iter().enumerate() {
                tx.send(w).await.unwrap();
                while publisher.windows_done() <= n {
                    tokio::task::yield_now().await;
                }
            }
            drop(tx);
        };
        let (out, ()) = tokio::join!(
            translate_stage(rx, chain, &cfg, Mode::WhisperOnly, publisher, None),
            feed
        );
        out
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

    /// One group per line; reports a cut sentence when the last line does not
    /// end in sentence punctuation (like a real engine would).
    struct PerLine;

    #[async_trait::async_trait]
    impl Engine for PerLine {
        async fn complete(&self, _m: &str, _k: &str, p: &str) -> Result<String, EngineError> {
            let v: serde_json::Value =
                serde_json::from_str(p.rsplit("Input:\n").next().unwrap()).unwrap();
            let lines: Vec<String> = v["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["text"].as_str().unwrap().to_string())
                .collect();
            let groups: Vec<_> = lines
                .iter()
                .enumerate()
                .map(|(i, l)| serde_json::json!({"ids": [i + 1], "text": format!("tr:{l}")}))
                .collect();
            let open = !lines
                .last()
                .is_some_and(|l| l.ends_with('.') || l.ends_with('?') || l.ends_with('"'));
            Ok(serde_json::json!({"groups": groups, "open_tail": open}).to_string())
        }
    }

    /// Windows shaped like the live run of dh0pJdgY6Lc (the segments each
    /// window owns after `owned_segments`).
    fn live_windows() -> Vec<WindowOut> {
        vec![
            win(
                0,
                0,
                10_000,
                vec![
                    cue(
                        3980,
                        8000,
                        "Our third finalist is Emily Johnston from the School of Pharmacy and Medical",
                    ),
                    cue(8520, 8880, "Sciences."),
                ],
            ),
            win(
                1,
                10_000,
                40_000,
                vec![
                    cue(11_990, 12_160, "Lives with"),
                    cue(12_210, 14_070, "Pantyhose and Paperclips."),
                    cue(
                        22_434,
                        29_100,
                        "I came to Australia to study the deadliest animal in the world. Now there may be",
                    ),
                    cue(29_100, 29_320, "some"),
                    cue(
                        29_330,
                        34_100,
                        "Australian audience members thinking, \"Struce, science has finally recognised the",
                    ),
                    cue(34_100, 34_520, "importance"),
                    cue(
                        34_530,
                        40_160,
                        "of the drop bears.\" But I'm not studying drop bears because around the world by",
                    ),
                ],
            ),
            win(
                2,
                40_000,
                70_000,
                vec![
                    cue(
                        40_450,
                        42_760,
                        "by transmitting diseases like malaria and dengue fever,",
                    ),
                    cue(
                        43_190,
                        45_500,
                        "mosquitoes kill more than a million people every year,",
                    ),
                    cue(
                        45_930,
                        47_390,
                        "making them the deadliest animal on the planet.",
                    ),
                    cue(
                        48_570,
                        52_020,
                        "Now, in Australia, the most common mosquito-borne disease is Ross River virus,",
                    ),
                    cue(
                        52_280,
                        54_920,
                        "and it occurs at high rates in some areas but not others.",
                    ),
                    cue(55_470, 56_500, "My question is why."),
                ],
            ),
        ]
    }

    async fn run_live(ph: Option<u64>) -> Vec<(u64, u64, String)> {
        let dir = tempfile::tempdir().unwrap();
        let chain = EngineChain::new(vec![Slot {
            engine: Arc::new(PerLine),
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
        let (tx, rx) = mpsc::channel(8);
        for w in live_windows() {
            tx.send(w).await.unwrap();
        }
        drop(tx);
        let cfg = Config::default();
        let (_ph_tx, ph_rx) = watch::channel(ph.unwrap_or(0));
        translate_stage(
            rx,
            &chain,
            &cfg,
            Mode::WhisperOnly,
            &publisher,
            ph.map(|_| ph_rx),
        )
        .await;
        texts(&publisher)
    }

    /// Window 1 was passed by the playhead while window 0 translated (slow
    /// local engine): it waits behind the playhead's windows but is never
    /// dropped; once the stream ends it is translated and merged in order.
    #[tokio::test]
    async fn a_window_the_playhead_passed_is_translated_last_not_dropped() {
        for ph in [None, Some(0), Some(50_000)] {
            let t = run_live(ph).await;
            let all: String = t.iter().map(|c| c.2.as_str()).collect::<Vec<_>>().join(" ");
            for needle in [
                "Lives with",
                "Pantyhose",
                "Australia",
                "importance",
                "drop bears",
            ] {
                assert!(all.contains(needle), "ph {ph:?} lost {needle}: {t:?}");
            }
            assert!(t.windows(2).all(|p| p[0].1 <= p[1].0), "{t:?}");
        }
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
        let out = run_stage_seq(wins, &chain, &publisher).await;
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
        run_stage_seq(wins, &chain, &publisher).await;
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
        // The playhead window goes first; the older ones queued behind each
        // other share one request.
        assert_eq!(first_lines, ["a3", "a0"]);
        assert_eq!(seen_sizes(&j), vec![1, 3]);
        assert_eq!(out.merged, 4);
        // Out-of-order arrival still yields a time-ordered list, nothing lost.
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["tr:a0+a1+a2", "tr:a3"]);
        assert_eq!(publisher.windows_done(), 4);
    }

    fn lines_win(index: usize, per_window: usize) -> WindowOut {
        let start = index as u64 * 30_000;
        let cues = (0..per_window)
            .map(|k| {
                cue(
                    start + k as u64 * 1000,
                    start + k as u64 * 1000 + 900,
                    &format!("w{index}l{k}"),
                )
            })
            .collect();
        win(index, start, start + 30_000, cues)
    }

    fn seen_sizes(j: &Arc<Joiner>) -> Vec<usize> {
        j.seen.lock().unwrap().iter().map(Vec::len).collect()
    }

    #[tokio::test]
    async fn queued_windows_ahead_of_the_playhead_go_out_in_one_request() {
        let (j, chain, publisher, _d) = setup(0);
        let wins: Vec<WindowOut> = (0..5).map(|i| lines_win(i, 3)).collect();
        let (tx, rx) = mpsc::channel(8);
        for w in wins {
            tx.send(w).await.unwrap();
        }
        drop(tx);
        let (_ph_tx, ph_rx) = watch::channel(0u64);
        let cfg = Config {
            max_group_lines: 20,
            ..Config::default()
        };
        let out =
            translate_stage(rx, &chain, &cfg, Mode::WhisperOnly, &publisher, Some(ph_rx)).await;
        // Window 0 holds the playhead and takes the queued windows after it
        // along (one batch). Only the very first request is cut to the small
        // first batch (8 lines, for a fast first subtitle): 15 lines, 2 requests.
        assert_eq!(seen_sizes(&j), vec![8, 7]);
        assert_eq!(publisher.windows_done(), 5);
        assert_eq!((out.merged, out.untranslated), (5, 0));
        assert_eq!(texts(&publisher).len(), 2);
    }

    #[tokio::test]
    async fn far_windows_wait_for_company_and_go_when_the_playhead_closes_in() {
        let (j, chain, publisher, _d) = setup(0);
        let (tx, rx) = mpsc::channel(8);
        let (ph_tx, ph_rx) = watch::channel(0u64);
        let publisher = Arc::new(publisher);
        let chain = Arc::new(chain);
        let (p2, c2) = (publisher.clone(), chain.clone());
        let task = tokio::spawn(async move {
            let cfg = Config {
                max_group_lines: 20,
                ..Config::default()
            };
            translate_stage(rx, &c2, &cfg, Mode::WhisperOnly, &p2, Some(ph_rx)).await
        });
        // Both windows start well over 60 s ahead of the playhead.
        tx.send(lines_win(10, 3)).await.unwrap();
        tx.send(lines_win(11, 3)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(seen_sizes(&j).is_empty(), "far windows must wait");
        // The playhead gets within the look-ahead budget of window 10.
        ph_tx.send(260_000).unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(seen_sizes(&j), vec![6], "one request for both");
        drop(tx);
        let out = task.await.unwrap();
        assert_eq!(out.merged, 2, "one merge, but both windows count");
        assert_eq!(publisher.windows_done(), 2);
    }

    #[tokio::test]
    async fn far_windows_go_out_once_a_batch_of_lines_is_waiting() {
        let (j, chain, publisher, _d) = setup(0);
        let (tx, rx) = mpsc::channel(8);
        let (_ph_tx, ph_rx) = watch::channel(0u64);
        let publisher = Arc::new(publisher);
        let chain = Arc::new(chain);
        let (p2, c2) = (publisher.clone(), chain.clone());
        let cfg = Config {
            batch_lines: 6,
            max_group_lines: 20,
            ..Config::default()
        };
        let task = tokio::spawn(async move {
            translate_stage(rx, &c2, &cfg, Mode::WhisperOnly, &p2, Some(ph_rx)).await
        });
        tx.send(lines_win(10, 3)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(seen_sizes(&j).is_empty());
        tx.send(lines_win(11, 3)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(seen_sizes(&j), vec![6]);
        drop(tx);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn the_window_at_the_playhead_is_not_held_for_far_ones() {
        let (j, chain, publisher, _d) = setup(0);
        let (tx, rx) = mpsc::channel(8);
        let (_ph_tx, ph_rx) = watch::channel(100_000u64);
        let publisher = Arc::new(publisher);
        let chain = Arc::new(chain);
        let (p2, c2) = (publisher.clone(), chain.clone());
        let task = tokio::spawn(async move {
            let cfg = Config {
                max_group_lines: 20,
                ..Config::default()
            };
            translate_stage(rx, &c2, &cfg, Mode::WhisperOnly, &p2, Some(ph_rx)).await
        });
        // Window 3 spans 90-120 s: the playhead is inside it.
        tx.send(lines_win(3, 3)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(seen_sizes(&j), vec![3], "translated at once, alone");
        drop(tx);
        task.await.unwrap();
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

    // ---- window edges ----

    /// Window cues the way `asr_stage` hands them on: owned, start-clipped.
    fn owned_out(index: usize, ws: u64, we: u64, raw: Vec<Segment>) -> WindowOut {
        let w = Window {
            index: index as u64,
            start_ms: ws,
            end_ms: we,
            pcm: vec![],
            pcm_offset_ms: ws.saturating_sub(3_000),
        };
        WindowOut {
            index,
            start_ms: ws,
            end_ms: we,
            cues: to_cues(owned_segments(&w, raw)),
            silent: false,
        }
    }

    fn rawseg(s: u64, e: u64, t: &str) -> Segment {
        Segment {
            start_ms: s,
            end_ms: e,
            text: t.into(),
            no_speech_prob: 0.0,
        }
    }

    #[tokio::test]
    async fn a_gap_filled_after_a_seek_keeps_the_neighbours_edge_cue() {
        // Window 1 [10 s, 40 s) owns a segment that starts in its left
        // context (9.5 s); window 0 [0, 10 s) is processed afterwards.
        let (_j, chain, publisher, _d) = setup(0);
        let w1 = owned_out(1, 10_000, 40_000, vec![rawseg(9_500, 11_000, "edge")]);
        let w0 = owned_out(0, 0, 10_000, vec![rawseg(2_000, 3_000, "start")]);
        run_stage(vec![w1], &chain, &publisher).await;
        run_stage(vec![w0], &chain, &publisher).await;
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["tr:start", "tr:edge"], "{:?}", texts(&publisher));
    }

    #[tokio::test]
    async fn in_order_windows_keep_the_edge_cue_too() {
        let (_j, chain, publisher, _d) = setup(0);
        let w0 = owned_out(0, 0, 10_000, vec![rawseg(2_000, 9_900, "start")]);
        let w1 = owned_out(1, 10_000, 40_000, vec![rawseg(9_500, 11_000, "edge")]);
        run_stage(vec![w0], &chain, &publisher).await;
        run_stage(vec![w1], &chain, &publisher).await;
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["tr:start", "tr:edge"], "{:?}", texts(&publisher));
    }

    // ---- silent windows ----

    fn auto(s: u64, e: u64, t: &str) -> Cue {
        Cue {
            start_ms: s,
            end_ms: e,
            text: t.into(),
            origin: Origin::Auto,
            untranslated: false,
        }
    }

    #[tokio::test]
    async fn a_confidently_silent_window_clears_wrong_auto_captions() {
        let (_j, chain, publisher, _d) = setup(0);
        publisher.apply_auto(&[auto(1_000, 2_000, "wrong"), auto(12_000, 13_000, "keep")]);
        let mut w = win(0, 0, 10_000, vec![]);
        w.silent = true;
        run_stage_mode(vec![w], &chain, &publisher, Mode::AutoThenWhisper).await;
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["keep"]);
        // A later auto refresh must not bring the wiped caption back.
        publisher.apply_auto(&[auto(1_000, 2_000, "wrong"), auto(12_000, 13_000, "keep")]);
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["keep"]);
    }

    #[tokio::test]
    async fn whisper_replaces_auto_captions_the_playhead_already_jumped_past() {
        // The user seeked ahead at once; window 0 finishes with the playhead
        // at 20 s. The auto captions of 0-10 s were never on screen, so they
        // must not survive as "past" (they were wrong: [Music] over speech).
        let (_j, chain, publisher, _d) = setup(0);
        publisher.apply_auto(&[auto(400, 7_400, "wrong"), auto(8_000, 12_870, "wrong2")]);
        let (_tx, ph) = watch::channel(20_000u64);
        let (tx, rx) = mpsc::channel(8);
        tx.send(win(0, 0, 10_000, vec![cue(520, 1_860, "Hello")]))
            .await
            .unwrap();
        drop(tx);
        let cfg = Config::default();
        translate_stage(
            rx,
            &chain,
            &cfg,
            Mode::AutoThenWhisper,
            &publisher,
            Some(ph),
        )
        .await;
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["tr:Hello"], "{:?}", texts(&publisher));
    }

    #[tokio::test]
    async fn a_window_without_segments_leaves_auto_captions_alone() {
        let (_j, chain, publisher, _d) = setup(0);
        publisher.apply_auto(&[auto(1_000, 2_000, "auto")]);
        run_stage_mode(
            vec![win(0, 0, 10_000, vec![])],
            &chain,
            &publisher,
            Mode::AutoThenWhisper,
        )
        .await;
        assert_eq!(texts(&publisher).len(), 1);
    }

    // ---- cancellation ----

    struct Silence;

    #[async_trait::async_trait]
    impl crate::asr::audio::Spawner for Silence {
        async fn resolve(
            &self,
            _i: &crate::asr::audio::AudioInput,
        ) -> Result<String, crate::asr::audio::AudioError> {
            Ok("s".into())
        }
        async fn open(
            &self,
            _s: &str,
            start_ms: u64,
        ) -> Result<Box<dyn crate::asr::audio::PcmStream>, crate::asr::audio::AudioError> {
            use tokio::io::AsyncReadExt;
            let bytes = 120_000u64.saturating_sub(start_ms) * 16 * 4;
            Ok(Box::new(crate::asr::audio::ReaderStream(
                tokio::io::repeat(0).take(bytes),
            )))
        }
    }

    struct OneSeg(bool);

    #[async_trait::async_trait]
    impl Transcriber for OneSeg {
        async fn transcribe(
            &self,
            pcm: &[f32],
            offset_ms: u64,
            _l: &str,
        ) -> Result<Vec<Segment>, crate::asr::AsrError> {
            if self.0 {
                std::future::pending::<()>().await;
            }
            let mid = offset_ms + pcm.len() as u64 / 32;
            Ok(vec![rawseg(mid, mid + 500, "x")])
        }
    }

    fn windower() -> Windower {
        Windower::new(
            crate::asr::audio::AudioInput::File("x".into()),
            Box::new(Silence),
            10_000,
            1_000,
            0,
            None,
        )
    }

    type LoadResult = Result<std::sync::Arc<dyn Transcriber>, AppError>;

    /// Runs `asr_stage`, cancels after 100 ms and returns how long it took to stop.
    async fn cancel_asr<L>(load: L, cap: usize, read: bool) -> Duration
    where
        L: std::future::Future<Output = LoadResult> + Send + 'static,
    {
        let cancel = CancelToken::new();
        let (tx, mut rx) = mpsc::channel(cap);
        let c = cancel.clone();
        let h = tokio::spawn(async move {
            asr_stage(
                load,
                windower(),
                None,
                None,
                CancelToken::new(),
                c,
                AsrParams {
                    lookahead_ms: 0,
                    lang: "en".into(),
                    done: Vec::new(),
                    known_total: None,
                },
                tx,
            )
            .await
        });
        if read {
            tokio::spawn(async move { while rx.recv().await.is_some() {} });
        } else {
            std::mem::forget(rx); // never read: the channel stays full
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let t = Instant::now();
        cancel.cancel();
        tokio::time::timeout(Duration::from_secs(2), h)
            .await
            .expect("asr_stage did not stop after cancel")
            .unwrap();
        t.elapsed()
    }

    #[tokio::test]
    async fn cancel_stops_asr_while_the_model_loads() {
        let load = async {
            std::future::pending::<()>().await;
            unreachable!()
        };
        assert!(cancel_asr(load, 4, true).await < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn cancel_stops_asr_while_transcribing() {
        let load =
            async { Ok(std::sync::Arc::new(OneSeg(true)) as std::sync::Arc<dyn Transcriber>) };
        assert!(cancel_asr(load, 4, true).await < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn cancel_stops_asr_while_the_channel_is_full() {
        let load =
            async { Ok(std::sync::Arc::new(OneSeg(false)) as std::sync::Arc<dyn Transcriber>) };
        assert!(cancel_asr(load, 1, false).await < Duration::from_secs(1));
    }

    struct Hang;

    #[async_trait::async_trait]
    impl Engine for Hang {
        async fn complete(&self, _m: &str, _k: &str, _p: &str) -> Result<String, EngineError> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn cancel_stops_the_translation_stage_mid_request() {
        let dir = tempfile::tempdir().unwrap();
        let chain = EngineChain::new(vec![Slot {
            engine: Arc::new(Hang),
            model: "m".into(),
            key: "k".into(),
        }]);
        let cancel = CancelToken::new();
        let publisher = Arc::new(Publisher::new(
            dir.path().join("x.srt"),
            Cache::new(dir.path().join("cache")),
            "v".into(),
            "tr".into(),
            false,
            None,
            Instant::now(),
            cancel.clone(),
        ));
        let (tx, rx) = mpsc::channel(4);
        tx.send(win(0, 0, 10_000, vec![cue(1000, 2000, "hi")]))
            .await
            .unwrap();
        let p = publisher.clone();
        let h = tokio::spawn(async move {
            let cfg = Config::default();
            translate_stage(rx, &chain, &cfg, Mode::WhisperOnly, &p, None).await
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.cancel();
        tokio::time::timeout(Duration::from_secs(2), h)
            .await
            .expect("translate_stage did not stop after cancel")
            .unwrap();
        drop(tx);
    }

    #[tokio::test]
    async fn concurrent_publishes_end_with_the_newest_state_on_disk() {
        let (_j, _chain, publisher, dir) = setup(0);
        let publisher = Arc::new(publisher);
        let mut hs = Vec::new();
        for i in 0..16u64 {
            let p = publisher.clone();
            hs.push(tokio::spawn(async move {
                p.merge_range(
                    i * 1_000,
                    i * 1_000 + 1_000,
                    &[cue(i * 1_000, i * 1_000 + 500, &format!("c{i}"))],
                    0,
                    None,
                    false,
                );
                p.publish().await
            }));
        }
        for h in hs {
            assert!(h.await.unwrap().is_continue());
        }
        let on_disk = crate::subtitle::srt::parse_srt(
            &std::fs::read_to_string(dir.path().join("x.srt")).unwrap(),
            Origin::Whisper,
        )
        .unwrap();
        assert_eq!(on_disk.len(), 16);
        assert_eq!(on_disk.len(), texts(&publisher).len());
    }

    // ---- resuming an earlier run ----

    fn fl(s: u64, e: u64, t: &str) -> Cue {
        Cue {
            untranslated: true,
            ..cue(s, e, t)
        }
    }

    fn restored(cues: Vec<Cue>, base: Vec<Cue>, done: Vec<usize>) -> crate::resume::Restored {
        crate::resume::Restored {
            cues,
            ranges: done
                .iter()
                .map(|&i| (i as u64 * 10_000, i as u64 * 10_000 + 10_000))
                .collect(),
            windows_done: done,
            total_windows: None,
            base,
        }
    }

    fn five_cues() -> Vec<Cue> {
        vec![
            cue(0, 1000, "tr:a"),
            fl(1000, 2000, "b\nx"),
            fl(2000, 3000, "c"),
            cue(3000, 4000, "tr:d"),
            fl(5000, 6000, "e"),
        ]
    }

    #[tokio::test]
    async fn retranslate_pending_sends_only_the_untranslated_runs() {
        let (j, chain, publisher, _d) = setup(0);
        publisher.restore(&restored(five_cues(), vec![], vec![0]));
        let left = retranslate_pending(&publisher, &chain, &Config::default()).await;
        assert_eq!(left, 0);
        let seen = j.seen.lock().unwrap().clone();
        assert_eq!(
            seen,
            vec![vec!["b x", "c"], vec!["e"]],
            "translated cues are not re-sent"
        );
        let t: Vec<(u64, u64, String)> = texts(&publisher);
        assert_eq!(
            t,
            vec![
                (0, 1000, "tr:a".to_string()),
                (1000, 3000, "tr:b x+c".to_string()),
                (3000, 4000, "tr:d".to_string()),
                (5000, 6000, "tr:e".to_string()),
            ]
        );
        assert_eq!(publisher.untranslated_cues(), 0);
    }

    struct Quota;

    #[async_trait::async_trait]
    impl Engine for Quota {
        async fn complete(&self, _m: &str, _k: &str, _p: &str) -> Result<String, EngineError> {
            Err(EngineError::RateLimitedDay)
        }
    }

    #[tokio::test]
    async fn retranslate_pending_keeps_the_flags_when_no_engine_answers() {
        let (_j, _chain, publisher, _d) = setup(0);
        let chain = EngineChain::new(vec![Slot {
            engine: Arc::new(Quota),
            model: "m".into(),
            key: "k".into(),
        }]);
        publisher.restore(&restored(five_cues(), vec![], vec![0]));
        let left = retranslate_pending(&publisher, &chain, &Config::default()).await;
        assert_eq!(left, 3, "b, c and e stay in the source language");
        assert_eq!(publisher.untranslated_cues(), 3);
        assert_eq!(texts(&publisher).len(), 5);
    }

    #[test]
    fn apply_auto_keeps_the_restored_translated_captions() {
        let (_j, _chain, publisher, _d) = setup(0);
        let base = vec![auto(0, 1000, "base")];
        publisher.restore(&restored(base.clone(), base, vec![]));
        publisher.apply_auto(&[auto(2000, 3000, "new")]);
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["base", "new"]);
    }

    #[tokio::test]
    async fn auto_runs_translate_only_the_pending_lines() {
        let (j, chain, publisher, _d) = setup(0);
        let base = vec![auto(0, 1000, "t0")];
        publisher.restore(&restored(base.clone(), base, vec![]));
        let runs = vec![
            vec![auto(5000, 6000, "b")],
            vec![auto(30_000, 31_000, "d"), auto(32_000, 33_000, "e")],
        ];
        let out = translate_auto_runs(&runs, &chain, &Config::default(), &publisher).await;
        assert_eq!((out.untranslated, out.stopped), (0, false));
        let seen = j.seen.lock().unwrap().clone();
        assert_eq!(seen, vec![vec!["b"], vec!["d", "e"]]);
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t, ["t0", "tr:b", "tr:d+e"]);
    }

    /// 30 auto lines, 2 s apart.
    fn auto_run() -> Vec<Cue> {
        (0..30)
            .map(|i| auto(i * 2000, i * 2000 + 1500, &format!("l{i}")))
            .collect()
    }

    async fn settle() {
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn lazy_auto_translates_a_small_batch_at_the_playhead_and_then_waits() {
        let (j, chain, publisher, _d) = setup(0);
        let (ph_tx, ph_rx) = watch::channel(0u64);
        let done = CancelToken::new();
        let runs = vec![auto_run()];
        let cfg = Config {
            max_group_lines: 20,
            ..Config::default()
        };
        let stage = translate_auto_lazy(&runs, &chain, &cfg, &publisher, Some(ph_rx), &done);
        let drive = async {
            settle().await;
            assert_eq!(seen_sizes(&j), vec![8], "one small batch, nothing more");
            // Still inside the translated lines: no request.
            ph_tx.send_replace(10_000);
            settle().await;
            assert_eq!(seen_sizes(&j), vec![8]);
            // Whisper took over the playhead region: no request for it.
            publisher.merge_range(0, 40_000, &[auto(1_000, 2_000, "w")], 0, Some(0), false);
            ph_tx.send_replace(20_000);
            settle().await;
            assert_eq!(seen_sizes(&j), vec![8], "covered by Whisper");
            done.cancel();
        };
        let (out, ()) = tokio::join!(stage, drive);
        // Whisper is over: the lines nobody covers (40 s on) are filled in, in
        // one regular batch.
        assert_eq!(seen_sizes(&j), vec![8, 10]);
        assert_eq!((out.untranslated, out.stopped), (0, false));
    }

    #[tokio::test]
    async fn lazy_auto_follows_a_seek_and_skips_the_lines_before_the_playhead() {
        let (j, chain, publisher, _d) = setup(0);
        let (ph_tx, ph_rx) = watch::channel(0u64);
        let done = CancelToken::new();
        let runs = vec![auto_run()];
        let cfg = Config {
            max_group_lines: 20,
            ..Config::default()
        };
        let stage = translate_auto_lazy(&runs, &chain, &cfg, &publisher, Some(ph_rx), &done);
        let drive = async {
            settle().await;
            ph_tx.send_replace(40_000);
            settle().await;
            let seen = j.seen.lock().unwrap().clone();
            assert_eq!(seen.len(), 2);
            assert_eq!(seen[1][0], "l20", "from the line at the playhead");
            assert_eq!(seen[1].len(), 8);
            // Whisper stopped for good before it covered anything: the lines
            // never sent (before the playhead, after the batches) follow, each
            // stretch of neighbours in one request.
            done.cancel();
        };
        tokio::join!(stage, drive).1;
        assert_eq!(seen_sizes(&j), vec![8, 8, 12, 2]);
        let t: Vec<String> = texts(&publisher).into_iter().map(|c| c.2).collect();
        assert_eq!(t.len(), 4, "{t:?}");
    }

    #[tokio::test]
    async fn lazy_auto_without_a_player_waits_for_whisper_and_fills_only_gaps() {
        let (j, chain, publisher, _d) = setup(0);
        let done = CancelToken::new();
        let runs = vec![auto_run()];
        let cfg = Config {
            max_group_lines: 20,
            ..Config::default()
        };
        let stage = translate_auto_lazy(&runs, &chain, &cfg, &publisher, None, &done);
        let drive = async {
            settle().await;
            assert!(seen_sizes(&j).is_empty(), "nothing is shown, nothing to do");
            // Whisper covered the whole video.
            publisher.merge_range(0, 100_000, &[auto(1_000, 2_000, "w")], 0, Some(0), false);
            done.cancel();
        };
        tokio::join!(stage, drive).1;
        assert!(seen_sizes(&j).is_empty(), "Whisper covered everything");
    }

    #[tokio::test]
    async fn lazy_auto_keeps_to_the_pending_runs_of_a_resumed_run() {
        let (j, chain, publisher, _d) = setup(0);
        let done = CancelToken::new();
        let all = auto_run();
        // A resumed run: lines 10..14 are left, nothing else.
        let runs = vec![all[10..14].to_vec()];
        let cfg = Config {
            max_group_lines: 20,
            ..Config::default()
        };
        let (_ph_tx, ph_rx) = watch::channel(0u64);
        let stage = translate_auto_lazy(&runs, &chain, &cfg, &publisher, Some(ph_rx), &done);
        let drive = async {
            settle().await;
            done.cancel();
        };
        tokio::join!(stage, drive).1;
        let seen = j.seen.lock().unwrap().clone();
        assert_eq!(seen, vec![vec!["l10", "l11", "l12", "l13"]]);
    }

    #[tokio::test]
    async fn publishing_saves_flags_key_and_windows() {
        let dir = tempfile::tempdir().unwrap();
        let publisher = Publisher::new(
            dir.path().join("x.srt"),
            Cache::new(dir.path().join("cache")),
            "v".into(),
            "tr".into(),
            true,
            None,
            Instant::now(),
            CancelToken::new(),
        );
        let key = ResumeKey {
            source_lang: "en".into(),
            first_ms: 10_000,
            window_ms: 10_000,
        };
        publisher.set_key(key.clone());
        publisher.restore(&restored(five_cues(), vec![], vec![0, 1]));
        assert!(publisher.publish().await.is_continue());
        let f = publisher.cache.read_cues("v", "tr").unwrap().unwrap();
        assert_eq!(f.key, Some(key));
        assert_eq!(f.windows_done, vec![0, 1]);
        let flags: Vec<bool> = f.cues.iter().map(|c| c.untranslated).collect();
        assert_eq!(flags, [false, true, true, false, true]);
    }

    // ---- asr resume ----

    /// 120 s of silence; records where each stream was opened.
    struct Counting(Arc<Mutex<Vec<u64>>>);

    #[async_trait::async_trait]
    impl crate::asr::audio::Spawner for Counting {
        async fn resolve(
            &self,
            _i: &crate::asr::audio::AudioInput,
        ) -> Result<String, crate::asr::audio::AudioError> {
            Ok("s".into())
        }
        async fn open(
            &self,
            s: &str,
            start_ms: u64,
        ) -> Result<Box<dyn crate::asr::audio::PcmStream>, crate::asr::audio::AudioError> {
            self.0.lock().unwrap().push(start_ms);
            Silence.open(s, start_ms).await
        }
    }

    async fn resumed_asr(
        done: Vec<usize>,
        known_total: Option<usize>,
    ) -> (Vec<usize>, AsrOutcome, Vec<u64>) {
        let opens = Arc::new(Mutex::new(Vec::new()));
        let w = Windower::new(
            crate::asr::audio::AudioInput::File("x".into()),
            Box::new(Counting(opens.clone())),
            10_000,
            1_000,
            0,
            None,
        );
        let (tx, mut rx) = mpsc::channel(32);
        let load =
            async { Ok(std::sync::Arc::new(OneSeg(false)) as std::sync::Arc<dyn Transcriber>) };
        let out = asr_stage(
            load,
            w,
            None,
            None,
            CancelToken::new(),
            CancelToken::new(),
            AsrParams {
                lookahead_ms: 0,
                lang: "en".into(),
                done,
                known_total,
            },
            tx,
        )
        .await;
        let mut idx = Vec::new();
        while let Ok(w) = rx.try_recv() {
            idx.push(w.index);
        }
        let opened = opens.lock().unwrap().clone();
        (idx, out, opened)
    }

    #[tokio::test]
    async fn asr_resume_skips_done_windows_and_reads_from_the_first_open_one() {
        let (idx, out, opens) = resumed_asr((0..6).collect(), None).await;
        assert_eq!(idx, (6..12).collect::<Vec<_>>());
        assert!(out.eof);
        assert_eq!((out.windows, out.total_windows), (6, 12));
        // Window 6 starts at 60 s; its 1 s left context is read too.
        assert_eq!(opens, vec![59_000]);
    }

    #[tokio::test]
    async fn asr_resume_with_everything_done_reads_no_audio() {
        let (idx, out, opens) = resumed_asr((0..12).collect(), Some(12)).await;
        assert!(idx.is_empty());
        assert!(out.eof);
        assert_eq!((out.windows, out.total_windows), (0, 12));
        assert!(opens.is_empty(), "no stream for a finished transcription");
    }

    #[tokio::test]
    async fn asr_resume_fills_holes_after_the_forward_windows() {
        let (idx, out, _) = resumed_asr(vec![0, 1, 4, 5], None).await;
        assert_eq!(idx, vec![6, 7, 8, 9, 10, 11, 2, 3]);
        assert!(out.eof);
    }
}
