//! Playhead-driven look-ahead scheduler: hands out work items nearest the
//! viewer's position first and holds back items too far ahead of it.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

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
                        }
                    }
                }
                Mode::Sequential => unreachable!("sequential never waits"),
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
}
