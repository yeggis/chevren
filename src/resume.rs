//! Resuming an interrupted run from `<lang>.cues.json`.
//!
//! Pure functions: they decide what an earlier run already did (Whisper
//! windows, translated lines) and what is left. No I/O, no engine calls.

use crate::asr::audio::Grid;
use crate::cache::{CuesFile, ResumeKey};
use crate::cue::{Cue, Origin};

/// Layout leaves small gaps between the events of one group; a source line
/// starting this soon after a saved cue's end (with another saved cue after
/// it) is part of that cue's group.
const GAP_SLACK_MS: u64 = 500;

/// The usable part of an earlier run's state.
#[derive(Debug, Clone, PartialEq)]
pub struct Restored {
    /// Everything shown so far (sorted): Whisper cues of done windows and
    /// the caption-derived cues, translated or not.
    pub cues: Vec<Cue>,
    /// Time ranges of the Whisper windows already merged.
    pub ranges: Vec<(u64, u64)>,
    pub windows_done: Vec<usize>,
    pub total_windows: Option<usize>,
    /// Translated caption-derived cues: kept as they are.
    pub base: Vec<Cue>,
}

/// Takes what a saved state offers a run with `key`. `None` when the state
/// was made with something else (other language, other window grid, an old
/// file without a key): then the run starts from scratch. Without Whisper
/// (`whisper == false`) only caption-derived cues are used.
pub fn restore(saved: &CuesFile, key: &ResumeKey, whisper: bool) -> Option<Restored> {
    if saved.key.as_ref() != Some(key) {
        return None;
    }
    let keep = |c: &&Cue| whisper || c.origin != Origin::Whisper;
    let mut cues: Vec<Cue> = saved.cues.iter().filter(keep).cloned().collect();
    cues.sort_by_key(|c| (c.start_ms, c.end_ms));
    let base: Vec<Cue> = cues
        .iter()
        .filter(|c| c.origin != Origin::Whisper && !c.untranslated)
        .cloned()
        .collect();
    let mut windows_done = Vec::new();
    let mut ranges = Vec::new();
    let mut total_windows = None;
    if whisper {
        let grid = Grid {
            first_ms: key.first_ms,
            window_ms: key.window_ms,
        };
        windows_done = saved.windows_done.clone();
        windows_done.sort_unstable();
        windows_done.dedup();
        ranges = windows_done
            .iter()
            .map(|&i| grid.bounds(i as u64))
            .collect();
        total_windows = saved.whisper_total_windows;
    }
    if cues.is_empty() && windows_done.is_empty() {
        return None;
    }
    Some(Restored {
        cues,
        ranges,
        windows_done,
        total_windows,
        base,
    })
}

/// Source (caption) cues an earlier run did not translate yet, as runs of
/// neighbours (a run never spans lines that are already done, so one group
/// cannot stretch over them). A source cue is done when it lies in a merged
/// Whisper window or a saved translated cue covers its start.
pub fn pending_source_runs(source: &[Cue], r: &Restored) -> Vec<Vec<Cue>> {
    // Only caption-derived cues say what captions were translated; Whisper
    // cues are covered by `ranges`.
    let caps: Vec<&Cue> = r
        .cues
        .iter()
        .filter(|c| c.origin != Origin::Whisper)
        .collect();
    let done = |c: &Cue| {
        if r.ranges
            .iter()
            .any(|(a, b)| c.start_ms >= *a && c.start_ms < *b)
        {
            return true;
        }
        let at = caps.partition_point(|x| x.start_ms <= c.start_ms);
        let Some(x) = at.checked_sub(1).map(|i| caps[i]) else {
            return false;
        };
        // A line after the last saved cue was never reached; between two
        // saved cues a gap this small is just event spacing inside one group.
        let slack = if at < caps.len() { GAP_SLACK_MS } else { 0 };
        !x.untranslated && c.start_ms < x.end_ms.saturating_add(slack)
    };
    let mut runs: Vec<Vec<Cue>> = Vec::new();
    let mut prev_pending = false;
    for c in source {
        if done(c) {
            prev_pending = false;
            continue;
        }
        match runs.last_mut() {
            Some(run) if prev_pending => run.push(c.clone()),
            _ => runs.push(vec![c.clone()]),
        }
        prev_pending = true;
    }
    runs
}

/// Whisper cues left in the source language, as runs of neighbours in
/// `cues` (the list is sorted). Each cue goes back out as a plain source
/// line: one line, no line break, no flag.
pub fn pending_whisper_runs(cues: &[Cue]) -> Vec<Vec<Cue>> {
    let mut runs: Vec<Vec<Cue>> = Vec::new();
    let mut prev_pending = false;
    for c in cues {
        let pending = c.origin == Origin::Whisper && c.untranslated;
        if pending {
            let line = Cue {
                text: c.text.split_whitespace().collect::<Vec<_>>().join(" "),
                untranslated: false,
                ..c.clone()
            };
            match runs.last_mut() {
                Some(run) if prev_pending => run.push(line),
                _ => runs.push(vec![line]),
            }
        }
        prev_pending = pending;
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> ResumeKey {
        ResumeKey {
            source_lang: "en".into(),
            first_ms: 10_000,
            window_ms: 30_000,
        }
    }

    fn cue(s: u64, e: u64, t: &str, o: Origin, untranslated: bool) -> Cue {
        Cue {
            start_ms: s,
            end_ms: e,
            text: t.into(),
            origin: o,
            untranslated,
        }
    }

    fn saved(cues: Vec<Cue>, done: Vec<usize>) -> CuesFile {
        CuesFile {
            cues,
            windows_done: done,
            whisper_total_windows: Some(9),
            key: Some(key()),
        }
    }

    #[test]
    fn restore_needs_the_same_key() {
        let f = saved(vec![cue(0, 1000, "a", Origin::Whisper, false)], vec![0]);
        assert!(restore(&f, &key(), true).is_some());
        let other_lang = ResumeKey {
            source_lang: "de".into(),
            ..key()
        };
        assert!(restore(&f, &other_lang, true).is_none());
        let other_grid = ResumeKey {
            window_ms: 20_000,
            ..key()
        };
        assert!(restore(&f, &other_grid, true).is_none());
        let mut old = f.clone();
        old.key = None;
        assert!(
            restore(&old, &key(), true).is_none(),
            "v1 files never resume"
        );
    }

    #[test]
    fn restore_maps_done_windows_to_time_ranges() {
        let f = saved(
            vec![cue(0, 1000, "a", Origin::Whisper, false)],
            vec![2, 0, 1, 1],
        );
        let r = restore(&f, &key(), true).unwrap();
        assert_eq!(r.windows_done, vec![0, 1, 2]);
        assert_eq!(
            r.ranges,
            vec![(0, 10_000), (10_000, 40_000), (40_000, 70_000)]
        );
        assert_eq!(r.total_windows, Some(9));
    }

    #[test]
    fn restore_without_whisper_drops_whisper_state() {
        let f = saved(
            vec![
                cue(0, 1000, "w", Origin::Whisper, false),
                cue(2000, 3000, "c", Origin::Auto, false),
                cue(4000, 5000, "u", Origin::Auto, true),
            ],
            vec![0],
        );
        let r = restore(&f, &key(), false).unwrap();
        assert!(r.windows_done.is_empty() && r.ranges.is_empty());
        assert_eq!(r.total_windows, None);
        assert_eq!(r.cues.len(), 2);
        // Only the translated caption cue is kept as is.
        assert_eq!(r.base.len(), 1);
        assert_eq!(r.base[0].text, "c");
    }

    #[test]
    fn nothing_saved_is_nothing_to_resume() {
        let f = saved(vec![], vec![]);
        assert!(restore(&f, &key(), true).is_none());
    }

    #[test]
    fn pending_source_runs_skip_translated_and_whisper_owned_lines() {
        let f = saved(
            vec![
                cue(0, 2000, "t0", Origin::Auto, false),
                cue(2000, 4000, "t1", Origin::Auto, false),
                cue(4000, 6000, "src2", Origin::Auto, true),
                cue(8000, 9000, "t4", Origin::Auto, false),
                cue(50_000, 51_000, "w", Origin::Whisper, false),
            ],
            vec![1],
        );
        let r = restore(&f, &key(), true).unwrap();
        let src: Vec<Cue> = (0..6)
            .map(|i| {
                cue(
                    i * 2000,
                    i * 2000 + 1500,
                    &format!("s{i}"),
                    Origin::Auto,
                    false,
                )
            })
            .collect();
        // s0,s1 translated; s2 untranslated; s3 (6000) no cue covers it but
        // t4 starts later; s4 (8000) translated; s5 (10_000) lies in window 1.
        let runs = pending_source_runs(&src, &r);
        let texts: Vec<Vec<&str>> = runs
            .iter()
            .map(|run| run.iter().map(|c| c.text.as_str()).collect())
            .collect();
        assert_eq!(texts, vec![vec!["s2", "s3"]], "{texts:?}");
    }

    #[test]
    fn pending_source_runs_split_around_done_lines() {
        let f = saved(
            vec![
                cue(0, 1000, "t0", Origin::Auto, false),
                cue(20_000, 21_000, "t1", Origin::Auto, false),
            ],
            vec![],
        );
        let r = restore(&f, &key(), false).unwrap();
        let src = vec![
            cue(500, 900, "a", Origin::Auto, false),
            cue(5000, 6000, "b", Origin::Auto, false),
            cue(20_000, 20_500, "c", Origin::Auto, false),
            cue(30_000, 31_000, "d", Origin::Auto, false),
            cue(32_000, 33_000, "e", Origin::Auto, false),
        ];
        let runs = pending_source_runs(&src, &r);
        let texts: Vec<Vec<&str>> = runs
            .iter()
            .map(|run| run.iter().map(|c| c.text.as_str()).collect())
            .collect();
        assert_eq!(texts, vec![vec!["b"], vec!["d", "e"]], "{texts:?}");
    }

    #[test]
    fn a_line_right_after_the_last_saved_cue_was_never_reached() {
        let f = saved(vec![cue(0, 2000, "t0", Origin::Auto, false)], vec![]);
        let r = restore(&f, &key(), false).unwrap();
        let src = vec![
            cue(0, 2000, "a", Origin::Auto, false),
            cue(2000, 4000, "b", Origin::Auto, false),
        ];
        let runs = pending_source_runs(&src, &r);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0][0].text, "b");
    }

    #[test]
    fn pending_whisper_runs_group_neighbours_and_reset_the_line() {
        let cues = vec![
            cue(0, 1000, "ok", Origin::Whisper, false),
            cue(1000, 2000, "hello\nthere", Origin::Whisper, true),
            cue(2000, 3000, "world", Origin::Whisper, true),
            cue(3000, 4000, "fine", Origin::Whisper, false),
            cue(4000, 5000, "again", Origin::Whisper, true),
            cue(5000, 6000, "cap", Origin::Auto, true),
        ];
        let runs = pending_whisper_runs(&cues);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].len(), 2);
        assert_eq!(runs[0][0].text, "hello there");
        assert!(!runs[0][0].untranslated);
        assert_eq!((runs[0][1].start_ms, runs[0][1].end_ms), (2000, 3000));
        assert_eq!(runs[1][0].text, "again");
    }
}
