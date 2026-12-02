//! Progress events a run reports to a listener (the GUI). The CLI passes no
//! channel and behaves as before; sending on a closed channel is ignored.

use std::time::Instant;

pub type EventTx = tokio::sync::mpsc::UnboundedSender<RunEvent>;

/// Largest gap (ms) between two ranges that still counts as one.
const MERGE_GAP_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    /// Loading the speech model.
    Preparing {
        model: String,
    },
    FetchingCaptions,
    Transcribing,
    Translating,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    Stage {
        stage: Stage,
        since: Instant,
    },
    VideoInfo {
        video_id: String,
        title: String,
        duration_secs: Option<u64>,
    },
    /// The first subtitle file is written (and loaded by the player, if any).
    FirstSub,
    /// Nothing more will be translated for this video (it was ready, cached,
    /// or the run is over); the player may still be playing. The window stops
    /// saying "translating" and shows what it has.
    TranslationDone,
    /// Time ranges (ms) that already have translated text.
    ///
    /// `done` and `total` count published cues (translated / all published),
    /// not source cues: the source total is unknown for progressive sources.
    /// The GUI derives percent from range coverage over the video duration.
    Translated {
        ranges: Vec<(u64, u64)>,
        done: usize,
        total: usize,
    },
    RateLimited {
        model: String,
        wait_secs: u64,
    },
    DailyQuotaHit {
        model: String,
        resets_at_unix: i64,
        next_model: Option<String>,
    },
    EngineUnreachable {
        model: String,
    },
    WhisperMissing {
        model: String,
        size_bytes: u64,
    },
    /// YouTube asked for a signed-in session; the `Error` event follows.
    SignInRequired,
    Error {
        message: String,
    },
    Finished(crate::app::RunReport),
}

/// Answer to a pending question: `true` downloads, `false` or a dropped
/// sender declines.
pub type Reply = tokio::sync::oneshot::Sender<bool>;

/// Where the pending [`Reply`] waits for the GUI, which takes it when it
/// handles the matching event.
pub type PendingReply = std::sync::Arc<std::sync::Mutex<Option<Reply>>>;

/// The GUI's source of answers. A missing speech model becomes a
/// [`RunEvent::WhisperMissing`]; the reply sender is put in `pending` before
/// the event is sent, and the run waits for it.
pub struct EventAnswer {
    tx: Option<EventTx>,
    pending: PendingReply,
}

impl EventAnswer {
    pub fn new(tx: Option<EventTx>, pending: PendingReply) -> Self {
        EventAnswer { tx, pending }
    }
}

#[async_trait::async_trait]
impl crate::asr::model::Answer for EventAnswer {
    async fn confirm(&mut self, _question: &str) -> bool {
        // Without the model's name and size there is nothing to show.
        false
    }

    async fn confirm_download(&mut self, model: &str, size_bytes: u64, _question: &str) -> bool {
        let (reply, rx) = tokio::sync::oneshot::channel();
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(reply);
        let Some(tx) = &self.tx else { return false };
        let event = RunEvent::WhisperMissing {
            model: model.to_string(),
            size_bytes,
        };
        // Nobody listens any more: decline instead of waiting forever.
        if tx.send(event).is_err() {
            return false;
        }
        rx.await.unwrap_or(false)
    }

    fn can_ask(&self) -> bool {
        self.tx.is_some()
    }
}

/// Sends `event` when there is a listener; a closed channel is ignored.
pub fn send(tx: &Option<EventTx>, event: RunEvent) {
    if let Some(tx) = tx {
        let _ = tx.send(event);
    }
}

/// Joins ranges that touch, overlap or lie at most 500 ms apart.
pub fn merge_ranges(cues: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut sorted = cues.to_vec();
    sorted.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::new();
    for (s, e) in sorted {
        match out.last_mut() {
            Some(last) if s <= last.1.saturating_add(MERGE_GAP_MS) => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

/// Largest gap (ms) that still joins ranges for the library's coverage.
const COVERAGE_GAP_MS: u64 = 10_000;

/// Seconds of video covered by `ranges` (ms): ranges at most 10 s apart join,
/// and a first range starting within 10 s counts from 0. Rounded down.
pub fn coverage_secs(ranges: &[(u64, u64)]) -> u64 {
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    let mut total = 0u64;
    let mut cur: Option<(u64, u64)> = None;
    for (i, (s, e)) in sorted.into_iter().enumerate() {
        let s = if i == 0 && s <= COVERAGE_GAP_MS { 0 } else { s };
        match &mut cur {
            Some(c) if s <= c.1.saturating_add(COVERAGE_GAP_MS) => c.1 = c.1.max(e),
            _ => {
                if let Some(c) = cur.take() {
                    total += c.1.saturating_sub(c.0);
                }
                cur = Some((s, e));
            }
        }
    }
    if let Some(c) = cur {
        total += c.1.saturating_sub(c.0);
    }
    total / 1000
}

/// Percent done for a card: 100 when complete, none without a duration,
/// otherwise at most 99.
pub fn percent(covered: u64, duration: Option<u64>, complete: bool) -> Option<u8> {
    if complete {
        return Some(100);
    }
    let d = duration.filter(|d| *d > 0)?;
    Some((covered.saturating_mul(100) / d).min(99) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_joins_small_gaps() {
        // (0..5000 from the start) + (9000..12000 joined) = 12 s, plus 1 s.
        assert_eq!(
            coverage_secs(&[(2000, 5000), (9000, 12000), (40000, 41000)]),
            13
        );
        assert_eq!(coverage_secs(&[]), 0);
    }

    #[test]
    fn coverage_inverted_range_counts_zero() {
        assert_eq!(coverage_secs(&[(50_000, 40_000)]), 0);
    }

    #[test]
    fn percent_caps_at_99_until_complete() {
        assert_eq!(percent(50, Some(100), false), Some(50));
        assert_eq!(percent(500, Some(100), false), Some(99));
        assert_eq!(percent(5, Some(100), true), Some(100));
        assert_eq!(percent(5, None, false), None);
        assert_eq!(percent(5, Some(0), false), None);
        assert_eq!(percent(0, None, true), Some(100));
    }

    #[test]
    fn merge_ranges_joins_adjacent() {
        assert_eq!(
            merge_ranges(&[(0, 1000), (1200, 2000), (5000, 6000)]),
            vec![(0, 2000), (5000, 6000)]
        );
    }

    #[test]
    fn merge_ranges_handles_overlap_and_unsorted() {
        assert_eq!(
            merge_ranges(&[(5000, 6000), (0, 3000), (1000, 2000)]),
            vec![(0, 3000), (5000, 6000)]
        );
        assert!(merge_ranges(&[]).is_empty());
    }

    #[tokio::test]
    async fn gui_answer_sends_whisper_missing() {
        use crate::asr::model::Answer;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let pending = PendingReply::default();
        let mut a = EventAnswer::new(Some(tx), pending.clone());
        assert!(a.can_ask());
        let task = tokio::spawn(async move { a.confirm_download("tiny", 78, "?").await });
        let ev = rx.recv().await.unwrap();
        assert_eq!(
            ev,
            RunEvent::WhisperMissing {
                model: "tiny".into(),
                size_bytes: 78
            }
        );
        pending.lock().unwrap().take().unwrap().send(true).unwrap();
        assert!(task.await.unwrap());
    }

    #[tokio::test]
    async fn gui_answer_dropped_reply_is_no() {
        use crate::asr::model::Answer;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let pending = PendingReply::default();
        let mut a = EventAnswer::new(Some(tx), pending.clone());
        let task = tokio::spawn(async move { a.confirm_download("tiny", 1, "?").await });
        rx.recv().await.unwrap();
        drop(pending.lock().unwrap().take());
        assert!(!task.await.unwrap());
        assert!(!EventAnswer::new(None, pending).can_ask());
    }

    #[tokio::test]
    async fn gui_answer_closed_channel_is_no() {
        use crate::asr::model::Answer;
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        drop(rx);
        let mut a = EventAnswer::new(Some(tx), PendingReply::default());
        assert!(!a.confirm_download("tiny", 1, "?").await);
        let mut none = EventAnswer::new(None, PendingReply::default());
        assert!(!none.confirm_download("tiny", 1, "?").await);
    }

    #[test]
    fn send_on_closed_channel_is_ignored() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        drop(rx);
        send(&Some(tx), RunEvent::FirstSub);
        send(&None, RunEvent::FirstSub);
    }
}
