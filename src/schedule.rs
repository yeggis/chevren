//! Playhead-driven look-ahead scheduler: hands out work items nearest the
//! viewer's position first and holds back items too far ahead of it.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use crate::asr::audio::Grid;

/// Default look-ahead: how far past the playhead work may start (ms).
pub const DEFAULT_LOOKAHEAD_MS: u64 = 120_000;
/// An item that started this long before the playhead still counts as
/// "on screen" and is served first (ms).
pub const GRACE_MS: u64 = 2_000;
/// How often a waiting scheduler re-checks the playhead if the sender is gone.
const IDLE_POLL: Duration = Duration::from_millis(250);

/// Cheap clonable cancel flag (no extra dependency).
#[derive(Clone)]
pub struct CancelToken(Arc<watch::Sender<bool>>);

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(watch::channel(false).0))
    }

    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    pub async fn cancelled(&self) {
        let mut rx = self.0.subscribe();
        // The sender lives in `self`, so this only returns once cancelled.
        let _ = rx.wait_for(|c| *c).await;
    }
}

/// A seek reported by the player: `n` counts seeks, `to_ms` is the new position.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeekSignal {
    pub n: u64,
    pub to_ms: u64,
}

/// What a [`WindowPlan`] wants done next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Transcribe this window now.
    Process(u64),
    /// Work remains but lies beyond the look-ahead.
    Wait,
    /// Every window is done.
    Finished,
}

/// Which Whisper windows still need work, in what order, across seeks.
/// `cursor` is where the audio reader goes on; windows a forward seek jumped
/// over become `gaps`, filled once the look-ahead of the new position is full.
/// A window counts as done only once it was fully transcribed and handed on.
pub struct WindowPlan {
    grid: Grid,
    cursor: u64,
    done: BTreeSet<u64>,
    gaps: BTreeSet<u64>,
    /// Number of windows once the audio's end was seen.
    total: Option<u64>,
}

impl WindowPlan {
    pub fn new(grid: Grid) -> Self {
        Self {
            grid,
            cursor: 0,
            done: BTreeSet::new(),
            gaps: BTreeSet::new(),
            total: None,
        }
    }

    pub fn total(&self) -> Option<u64> {
        self.total
    }

    pub fn is_done(&self, idx: u64) -> bool {
        self.done.contains(&idx)
    }

    /// The player jumped to `to_ms`: reading continues there; the windows
    /// between the old and the new cursor that are not done become gaps.
    pub fn seek(&mut self, to_ms: u64) {
        let target = self.grid.index_at(to_ms);
        if self.total.is_some_and(|t| target >= t) {
            return;
        }
        if target > self.cursor {
            for i in self.cursor..target {
                if !self.done.contains(&i) {
                    self.gaps.insert(i);
                }
            }
        }
        self.cursor = target;
    }

    /// Window `idx` was fully handled.
    pub fn mark_done(&mut self, idx: u64) {
        self.done.insert(idx);
        self.gaps.remove(&idx);
        if idx >= self.cursor {
            self.cursor = idx + 1;
        }
    }

    /// Starts from an earlier run's progress: `done` windows are not redone,
    /// windows below the last done one that are missing become gaps, and a
    /// known window count (`total`) lets the plan finish without reading audio.
    pub fn resume(&mut self, done: &[usize], total: Option<usize>) {
        self.done = done.iter().map(|&i| i as u64).collect();
        if let Some(&last) = self.done.last() {
            self.gaps = (0..last).filter(|i| !self.done.contains(i)).collect();
            self.cursor = last + 1;
        }
        if let Some(t) = total {
            self.set_eof(t as u64);
        }
    }

    /// The audio has no window `idx`: `idx` is the window count.
    pub fn set_eof(&mut self, idx: u64) {
        self.total = Some(idx);
        self.gaps.retain(|&g| g < idx);
    }

    /// Next window for `playhead`; `lookahead_ms = None` ignores the playhead
    /// (no player: strict order, never waits).
    pub fn next(&self, playhead: u64, lookahead_ms: Option<u64>) -> Step {
        let mut forward = self.cursor;
        while self.done.contains(&forward) {
            forward += 1;
        }
        let forward = (self.total.is_none_or(|t| forward < t)).then_some(forward);
        let Some(look) = lookahead_ms else {
            return forward
                .or_else(|| self.gaps.first().copied())
                .map_or(Step::Finished, Step::Process);
        };
        let limit = playhead.saturating_add(look);
        let start = |i: u64| self.grid.bounds(i).0;
        // Behind the playhead = already played past (the window holding it
        // is not behind).
        let behind = |i: u64| self.grid.bounds(i).1 <= playhead;
        let cands: Vec<u64> = forward
            .into_iter()
            .chain(self.gaps.iter().copied())
            .collect();
        if cands.is_empty() {
            return Step::Finished;
        }
        cands
            .into_iter()
            .filter(|&i| start(i) <= limit)
            .min_by_key(|&i| (behind(i), start(i)))
            .map_or(Step::Wait, Step::Process)
    }
}

/// A unit of work the scheduler orders.
pub trait Timed {
    fn start_ms(&self) -> u64;
    fn index(&self) -> usize;
}

enum Mode {
    /// Strict index order, no look-ahead (`--no-play`).
    Sequential,
    Playhead(watch::Receiver<u64>),
}

pub struct Scheduler<T: Timed> {
    pending: Vec<T>,
    done: BTreeSet<usize>,
    mode: Mode,
    /// Playhead override set by `reprioritize`; replaced when the watch moves.
    manual: Option<u64>,
    lookahead_ms: u64,
    cancel: CancelToken,
}

impl<T: Timed> Scheduler<T> {
    pub fn new(
        items: Vec<T>,
        playhead: watch::Receiver<u64>,
        lookahead_ms: u64,
        cancel: CancelToken,
    ) -> Self {
        Self {
            pending: items,
            done: BTreeSet::new(),
            mode: Mode::Playhead(playhead),
            manual: None,
            lookahead_ms,
            cancel,
        }
    }

    /// No playhead: items come in index order and never wait.
    pub fn sequential(items: Vec<T>, cancel: CancelToken) -> Self {
        Self {
            pending: items,
            done: BTreeSet::new(),
            mode: Mode::Sequential,
            manual: None,
            lookahead_ms: u64::MAX,
            cancel,
        }
    }

    /// Jump the playhead (seek). Order changes immediately.
    pub fn reprioritize(&mut self, new_playhead: u64) {
        self.manual = Some(new_playhead);
    }

    /// Marks an item finished without it having been returned (e.g. cached).
    pub fn mark_done(&mut self, index: usize) {
        self.done.insert(index);
        self.pending.retain(|t| t.index() != index);
    }

    pub fn remaining(&self) -> usize {
        self.pending.len()
    }

    fn playhead(&mut self) -> u64 {
        match &mut self.mode {
            Mode::Sequential => 0,
            Mode::Playhead(rx) => {
                if rx.has_changed().unwrap_or(false) {
                    self.manual = None;
                }
                self.manual.unwrap_or(*rx.borrow_and_update())
            }
        }
    }

    /// Position in `pending` of the best item for `playhead`, if any.
    fn pick(&self, playhead: u64) -> Option<usize> {
        if matches!(self.mode, Mode::Sequential) {
            return (0..self.pending.len()).min_by_key(|&i| self.pending[i].index());
        }
        let floor = playhead.saturating_sub(GRACE_MS);
        let key = |i: &usize| (self.pending[*i].start_ms(), self.pending[*i].index());
        let all = 0..self.pending.len();
        all.clone()
            .filter(|&i| self.pending[i].start_ms() >= floor)
            .min_by_key(key)
            .or_else(|| all.min_by_key(key))
    }

    /// Next item to work on, waiting while it lies beyond the look-ahead.
    /// `None` when everything is done or the scheduler was cancelled.
    pub async fn next(&mut self) -> Option<T> {
        loop {
            if self.cancel.is_cancelled() {
                return None;
            }
            let playhead = self.playhead();
            let i = self.pick(playhead)?;
            let start = self.pending[i].start_ms();
            let ahead_limit = playhead.saturating_add(self.lookahead_ms);
            if matches!(self.mode, Mode::Sequential) || start <= ahead_limit {
                let item = self.pending.swap_remove(i);
                self.done.insert(item.index());
                return Some(item);
            }
            // Too far ahead: wait for the playhead to move or for cancel.
            let cancel = self.cancel.clone();
            let mut clear_manual = false;
            match &mut self.mode {
                Mode::Playhead(rx) if self.manual.is_none() => {
                    tokio::select! {
                        _ = cancel.cancelled() => return None,
                        r = rx.changed() => {
                            if r.is_err() {
                                // Sender gone: nothing will move; poll cancel.
                                tokio::select! {
                                    _ = cancel.cancelled() => return None,
                                    _ = tokio::time::sleep(IDLE_POLL) => {}
                                }
                            }
                        }
                    }
                }
                Mode::Playhead(rx) => {
                    // A manual jump holds until the real playhead moves again.
                    tokio::select! {
                        _ = cancel.cancelled() => return None,
                        r = rx.changed() => {
                            if r.is_err() {
                                return None;
                            }
                            // `changed()` marks the value as seen, so the
                            // `has_changed` check in `playhead()` would never
                            // fire: drop the override here or it sticks.
                            clear_manual = true;
                        }
                    }
                }
                Mode::Sequential => unreachable!("sequential never waits"),
            }
            if clear_manual {
                self.manual = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct Item(usize, u64);
    impl Timed for Item {
        fn start_ms(&self) -> u64 {
            self.1
        }
        fn index(&self) -> usize {
            self.0
        }
    }

    fn items(starts: &[u64]) -> Vec<Item> {
        starts
            .iter()
            .enumerate()
            .map(|(i, s)| Item(i, *s))
            .collect()
    }

    fn sched(starts: &[u64], at: u64) -> (Scheduler<Item>, watch::Sender<u64>, CancelToken) {
        let (tx, rx) = watch::channel(at);
        let c = CancelToken::new();
        (Scheduler::new(items(starts), rx, 120_000, c.clone()), tx, c)
    }

    async fn drain(s: &mut Scheduler<Item>) -> Vec<usize> {
        let mut out = vec![];
        while let Some(i) = s.next().await {
            out.push(i.0);
        }
        out
    }

    #[tokio::test]
    async fn orders_by_start_with_playhead_at_zero() {
        let (mut s, _tx, _c) = sched(&[30_000, 0, 60_000, 10_000], 0);
        assert_eq!(drain(&mut s).await, vec![1, 3, 0, 2]);
    }

    #[tokio::test]
    async fn on_screen_item_comes_first() {
        // Playhead 41 s: item at 40 s is on screen (within grace); earlier
        // ones are behind and go last.
        let (mut s, _tx, _c) = sched(&[0, 20_000, 40_000, 50_000], 41_000);
        assert_eq!(drain(&mut s).await, vec![2, 3, 0, 1]);
    }

    #[tokio::test]
    async fn lookahead_waits_until_playhead_advances() {
        let (mut s, tx, _c) = sched(&[0, 200_000], 0);
        assert_eq!(s.next().await.unwrap().0, 0);
        let h = tokio::spawn(async move { (s.next().await, s) });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!h.is_finished(), "must wait beyond the look-ahead");
        tx.send(79_000).unwrap(); // 200 s - 79 s > 120 s: still waiting
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!h.is_finished());
        tx.send(80_000).unwrap(); // exactly at the limit: released
        let (item, _s) = h.await.unwrap();
        assert_eq!(item.unwrap().0, 1);
    }

    #[tokio::test]
    async fn reprioritize_forward_and_backward() {
        let (mut s, _tx, _c) = sched(&[0, 30_000, 60_000, 90_000], 0);
        assert_eq!(s.next().await.unwrap().0, 0);
        s.reprioritize(90_000); // forward seek
        assert_eq!(s.next().await.unwrap().0, 3);
        s.reprioritize(0); // back: earliest remaining wins
        assert_eq!(s.next().await.unwrap().0, 1);
        s.reprioritize(61_000);
        assert_eq!(s.next().await.unwrap().0, 2);
        assert!(s.next().await.is_none());
    }

    #[tokio::test]
    async fn manual_override_clears_when_the_real_playhead_moves() {
        let (mut s, tx, _c) = sched(&[0, 500_000], 0);
        assert_eq!(s.next().await.unwrap().0, 0);
        s.reprioritize(10_000); // 500 s is beyond 10 s + look-ahead
        let h = tokio::spawn(async move { s.next().await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!h.is_finished());
        tx.send(400_000).unwrap(); // real playhead takes over
        let r = tokio::time::timeout(Duration::from_secs(2), h)
            .await
            .expect("override stuck after the playhead moved")
            .unwrap();
        assert_eq!(r.unwrap().0, 1);
    }

    #[tokio::test]
    async fn mark_done_removes_item() {
        let (mut s, _tx, _c) = sched(&[0, 1_000, 2_000], 0);
        s.mark_done(1);
        assert_eq!(drain(&mut s).await, vec![0, 2]);
    }

    #[tokio::test]
    async fn cancel_ends_waiting_and_future_calls() {
        let (mut s, _tx, c) = sched(&[500_000], 0);
        let h = tokio::spawn(async move { s.next().await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        c.cancel();
        assert!(h.await.unwrap().is_none());
        let (mut s2, _tx2, c2) = sched(&[0], 0);
        c2.cancel();
        assert!(s2.next().await.is_none());
    }

    #[tokio::test]
    async fn no_play_is_index_order_without_waiting() {
        let mut s = Scheduler::sequential(items(&[900_000, 0, 500_000]), CancelToken::new());
        assert_eq!(drain(&mut s).await, vec![0, 1, 2]);
    }

    #[tokio::test]
    async fn never_returns_an_item_twice() {
        let (mut s, _tx, _c) = sched(&[0, 1, 2, 3, 4], 0);
        let mut seen = BTreeSet::new();
        while let Some(i) = s.next().await {
            assert!(seen.insert(i.0), "item {} returned twice", i.0);
            s.reprioritize(0);
        }
        assert_eq!(seen.len(), 5);
    }

    #[tokio::test]
    async fn two_instances_run_concurrently() {
        let (mut a, _ta, _ca) = sched(&[0, 1_000, 2_000], 0);
        let (mut b, _tb, _cb) = sched(&[0, 1_000], 0);
        let (ra, rb) = tokio::join!(drain(&mut a), drain(&mut b));
        assert_eq!((ra, rb), (vec![0, 1, 2], vec![0, 1]));
    }

    // ---- WindowPlan ----

    fn plan() -> WindowPlan {
        // Windows of 10 s, window 0 included: 0..10, 10..20, ...
        WindowPlan::new(Grid {
            first_ms: 10_000,
            window_ms: 10_000,
        })
    }

    /// Runs the plan to the end for a fixed playhead; 12 windows of audio.
    fn run_plan(p: &mut WindowPlan, playhead: u64, look: Option<u64>) -> Vec<u64> {
        let mut order = Vec::new();
        loop {
            match p.next(playhead, look) {
                Step::Process(i) => {
                    if i >= 12 {
                        p.set_eof(i);
                        continue;
                    }
                    order.push(i);
                    p.mark_done(i);
                }
                Step::Wait | Step::Finished => return order,
            }
        }
    }

    #[test]
    fn plan_resumed_skips_done_windows_and_keeps_holes_as_gaps() {
        let mut p = plan();
        // Windows 0-3 and 6-7 were done; 4-5 were jumped over by a seek.
        p.resume(&[0, 1, 2, 3, 6, 7], None);
        let order = run_plan(&mut p, 0, None);
        assert_eq!(order, vec![8, 9, 10, 11, 4, 5], "{order:?}");
    }

    #[test]
    fn plan_resumed_with_known_total_and_all_done_is_finished() {
        let mut p = plan();
        let done: Vec<usize> = (0..12).collect();
        p.resume(&done, Some(12));
        assert_eq!(p.next(0, None), Step::Finished);
        assert_eq!(p.next(0, Some(20_000)), Step::Finished);
        assert_eq!(p.total(), Some(12));
    }

    #[test]
    fn plan_without_playhead_is_strictly_sequential() {
        let mut p = plan();
        assert_eq!(run_plan(&mut p, 0, None), (0..12).collect::<Vec<_>>());
        assert_eq!(p.next(0, None), Step::Finished);
        assert_eq!(p.total(), Some(12));
    }

    #[test]
    fn plan_forward_seek_takes_the_target_first_and_fills_gaps_later() {
        let mut p = plan();
        for i in 0..2 {
            p.mark_done(i);
        }
        // Seek to 80 s: window 8. Look-ahead 20 s covers windows 8..=10.
        p.seek(80_000);
        let order = run_plan(&mut p, 80_000, Some(20_000));
        assert_eq!(&order[..3], [8, 9, 10], "{order:?}");
        // Then the jumped-over windows 2..8, oldest first, each once.
        assert_eq!(&order[3..], [2, 3, 4, 5, 6, 7]);
        // The playhead moves on: the rest follows and the plan completes.
        let rest = run_plan(&mut p, 120_000, Some(20_000));
        assert_eq!(rest, [11]);
        assert_eq!(p.next(120_000, Some(20_000)), Step::Finished);
        let mut all: Vec<u64> = order.into_iter().chain(rest).collect();
        all.sort_unstable();
        assert_eq!(all, (2..12).collect::<Vec<_>>());
    }

    #[test]
    fn plan_backward_seek_into_a_done_region_reprocesses_nothing() {
        let mut p = plan();
        for i in 0..6 {
            p.mark_done(i);
        }
        p.seek(15_000); // window 1, done
        assert_eq!(p.next(15_000, Some(60_000)), Step::Process(6));
        let order = run_plan(&mut p, 15_000, Some(300_000));
        assert_eq!(order, (6..12).collect::<Vec<_>>());
    }

    #[test]
    fn plan_backward_seek_into_an_undone_gap_resumes_there() {
        let mut p = plan();
        p.mark_done(0);
        p.seek(70_000); // gaps 1..7, cursor 7
        p.mark_done(7);
        p.seek(25_000); // window 2, a gap: cursor 2
        assert_eq!(p.next(25_000, Some(30_000)), Step::Process(2));
        let order = run_plan(&mut p, 25_000, Some(300_000));
        assert_eq!(order, [2, 3, 4, 5, 6, 8, 9, 10, 11, 1]);
    }

    #[test]
    fn plan_waits_when_everything_is_beyond_the_lookahead() {
        let mut p = plan();
        p.mark_done(0);
        assert_eq!(p.next(0, Some(5_000)), Step::Wait);
        assert_eq!(p.next(6_000, Some(5_000)), Step::Process(1));
    }

    #[test]
    fn plan_seek_past_the_end_is_ignored() {
        let mut p = plan();
        p.mark_done(0);
        p.set_eof(3);
        p.seek(900_000);
        assert_eq!(p.next(0, None), Step::Process(1));
    }
}
