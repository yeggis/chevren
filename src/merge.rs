//! Source planning and the Whisper replacement rule (spec §6.7).
//!
//! Pure functions: no I/O, no text matching, time ranges only.

use crate::cue::{Cue, Origin};
use crate::source::youtube::TrackChoice;

/// Which sources feed the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourcePlan {
    /// Ready target-language track or a channel-made track to translate; no Whisper.
    ChannelOnly(TrackChoice),
    /// Start from the auto captions now; Whisper replaces them window by window.
    AutoThenWhisper(TrackChoice),
    /// No captions at all: Whisper is the only source.
    WhisperOnly,
}

/// No caption track exists and Whisper is disabled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoSource;

pub fn plan_sources(
    choice: Option<TrackChoice>,
    whisper_enabled: bool,
) -> Result<SourcePlan, NoSource> {
    match choice {
        Some(c @ TrackChoice::Ready { .. }) => Ok(SourcePlan::ChannelOnly(c)),
        Some(TrackChoice::Translate {
            origin: Origin::Auto,
            lang,
            url,
        }) => {
            let c = TrackChoice::Translate {
                lang,
                url,
                origin: Origin::Auto,
            };
            if whisper_enabled {
                Ok(SourcePlan::AutoThenWhisper(c))
            } else {
                // Auto captions are all there is: use them without replacement.
                Ok(SourcePlan::ChannelOnly(c))
            }
        }
        Some(c @ TrackChoice::Translate { .. }) => Ok(SourcePlan::ChannelOnly(c)),
        None if whisper_enabled => Ok(SourcePlan::WhisperOnly),
        None => Err(NoSource),
    }
}

/// Replaces the not-yet-shown part of `current` inside `[win_start_ms, win_end_ms)`
/// with `whisper` cues.
///
/// Kept unchanged: cues already past (`end <= now`), the cue on screen at `now`
/// (`start <= now < end`), and everything starting outside the window.
/// Inserted: whisper cues starting inside the window and ending after
/// `floor = max(now, on-screen cue end)`; their start is clipped to `floor`
/// (so a cue that already passed is never inserted, and a cue spanning `now`
/// shows from `now`). Whisper cue ends are clipped to the next cue's start.
/// The result is sorted by start and non-overlapping.
pub fn merge_window(
    current: &[Cue],
    whisper: &[Cue],
    win_start_ms: u64,
    win_end_ms: u64,
    now_ms: u64,
) -> Vec<Cue> {
    // The playhead only protects what it is on in this window. A window it
    // already jumped past (or has not reached) was never on screen: no cue of
    // it is "past", so Whisper replaces all of it (seeking back must not find
    // wrong auto captions there).
    let seen = now_ms >= win_start_ms && now_ms < win_end_ms;
    let floor = if now_ms >= win_end_ms { 0 } else { now_ms };
    // The cue on screen at `now` is kept until it ends; Whisper cues that
    // reach it start after it, those wholly before it replace as usual.
    let mut screen: Option<(u64, u64)> = None;
    // (cue, inserted)
    let mut out: Vec<(Cue, bool)> = Vec::new();
    for c in current {
        let on_screen = c.start_ms <= now_ms && now_ms < c.end_ms;
        let past = seen && c.end_ms <= now_ms;
        let in_window = c.start_ms >= win_start_ms && c.start_ms < win_end_ms;
        if on_screen {
            screen = Some((c.start_ms, c.end_ms));
        }
        if on_screen || past || !in_window {
            out.push((c.clone(), false));
        }
    }
    for w in whisper {
        if w.start_ms < win_start_ms || w.start_ms >= win_end_ms || w.end_ms <= floor {
            continue;
        }
        let mut c = w.clone();
        c.start_ms = c.start_ms.max(floor);
        if let Some((s, e)) = screen
            && c.end_ms > s
        {
            c.start_ms = c.start_ms.max(e);
        }
        if c.start_ms < c.end_ms {
            out.push((c, true));
        }
    }
    out.sort_by_key(|(c, _)| (c.start_ms, c.end_ms));
    let mut res: Vec<(Cue, bool)> = Vec::with_capacity(out.len());
    for (mut c, inserted) in out {
        while let Some((prev, prev_ins)) = res.last_mut() {
            if prev.end_ms <= c.start_ms {
                break;
            }
            if *prev_ins {
                prev.end_ms = c.start_ms;
                if prev.start_ms >= prev.end_ms {
                    res.pop();
                    continue;
                }
                break;
            }
            if inserted {
                c.start_ms = prev.end_ms;
            }
            break;
        }
        if c.start_ms < c.end_ms {
            res.push((c, inserted));
        }
    }
    res.into_iter().map(|(c, _)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(s: u64, e: u64, t: &str, o: Origin) -> Cue {
        Cue {
            start_ms: s,
            end_ms: e,
            text: t.into(),
            origin: o,
            untranslated: false,
        }
    }
    fn a(s: u64, e: u64, t: &str) -> Cue {
        cue(s, e, t, Origin::Auto)
    }
    fn w(s: u64, e: u64, t: &str) -> Cue {
        cue(s, e, t, Origin::Whisper)
    }
    fn texts(v: &[Cue]) -> Vec<&str> {
        v.iter().map(|c| c.text.as_str()).collect()
    }
    fn ready() -> TrackChoice {
        TrackChoice::Ready {
            lang: "tr".into(),
            url: "u".into(),
        }
    }
    fn tr(origin: Origin) -> TrackChoice {
        TrackChoice::Translate {
            lang: "en".into(),
            url: "u".into(),
            origin,
        }
    }

    #[test]
    fn plan_all_cases() {
        for on in [true, false] {
            assert_eq!(
                plan_sources(Some(ready()), on),
                Ok(SourcePlan::ChannelOnly(ready()))
            );
            assert_eq!(
                plan_sources(Some(tr(Origin::Channel)), on),
                Ok(SourcePlan::ChannelOnly(tr(Origin::Channel)))
            );
        }
        assert_eq!(
            plan_sources(Some(tr(Origin::Auto)), true),
            Ok(SourcePlan::AutoThenWhisper(tr(Origin::Auto)))
        );
        assert_eq!(
            plan_sources(Some(tr(Origin::Auto)), false),
            Ok(SourcePlan::ChannelOnly(tr(Origin::Auto)))
        );
        assert_eq!(plan_sources(None, true), Ok(SourcePlan::WhisperOnly));
        assert_eq!(plan_sources(None, false), Err(NoSource));
    }

    #[test]
    fn keeps_on_screen_and_past_replaces_rest_of_window() {
        let cur = vec![
            a(0, 1000, "past"),
            a(1500, 3500, "onscreen"),
            a(4000, 5000, "future-in"),
            a(20_000, 21_000, "outside"),
        ];
        let wh = vec![w(3600, 4500, "w1"), w(4600, 6000, "w2")];
        let r = merge_window(&cur, &wh, 0, 10_000, 2000);
        assert_eq!(texts(&r), ["past", "onscreen", "w1", "w2", "outside"]);
        assert_eq!(r[1].origin, Origin::Auto);
        assert_eq!(r[2].origin, Origin::Whisper);
    }

    #[test]
    fn window_the_playhead_jumped_past_is_replaced_whole() {
        // Seek ahead, then window 0 finishes with `now` at 20 s: nothing of it
        // was on screen, so no auto cue of the window counts as "past".
        let cur = vec![
            a(400, 7400, "x"),
            a(8000, 12_870, "y"),
            a(10_500, 11_000, "z"),
        ];
        let wh = vec![w(520, 1860, "hello"), w(4940, 8480, "greek")];
        let r = merge_window(&cur, &wh, 0, 10_000, 20_000);
        assert_eq!(texts(&r), ["hello", "greek", "z"]);
        assert_eq!(r[0].origin, Origin::Whisper);
    }

    #[test]
    fn on_screen_cue_survives_a_lagging_window() {
        // Window 0-10 s finishes at 11 s; the auto cue 8-12.87 s is on screen.
        let cur = vec![a(400, 7400, "x"), a(8000, 12_870, "on")];
        let wh = vec![w(520, 1860, "hello"), w(9_140, 9_520, "late")];
        let r = merge_window(&cur, &wh, 0, 10_000, 11_000);
        assert_eq!(texts(&r), ["hello", "on"]);
    }

    #[test]
    fn whisper_before_now_is_not_inserted() {
        let cur = vec![a(5000, 6000, "future")];
        let wh = vec![w(0, 1000, "old"), w(7000, 8000, "new")];
        let r = merge_window(&cur, &wh, 0, 10_000, 3000);
        assert_eq!(texts(&r), ["new"]);
    }

    #[test]
    fn overlap_with_on_screen_is_clipped_or_dropped() {
        let cur = vec![a(1000, 4000, "on")];
        let wh = vec![w(500, 3000, "inside"), w(3500, 6000, "overlap")];
        let r = merge_window(&cur, &wh, 0, 10_000, 2000);
        assert_eq!(texts(&r), ["on", "overlap"]);
        assert_eq!((r[1].start_ms, r[1].end_ms), (4000, 6000));
    }

    #[test]
    fn outside_window_untouched_and_end_clipped_to_next() {
        let cur = vec![a(10_000, 12_000, "next-window")];
        let wh = vec![w(8000, 11_000, "tail"), w(12_000, 13_000, "beyond")];
        let r = merge_window(&cur, &wh, 0, 10_000, 0);
        assert_eq!(texts(&r), ["tail", "next-window"]);
        assert_eq!((r[0].start_ms, r[0].end_ms), (8000, 10_000));
        assert_eq!((r[1].start_ms, r[1].end_ms), (10_000, 12_000));
    }

    #[test]
    fn sorted_and_non_overlapping() {
        let cur = vec![a(0, 500, "p"), a(900, 2000, "on"), a(2100, 3000, "f")];
        let wh = vec![w(4000, 5000, "b"), w(2500, 3900, "x"), w(1500, 2600, "y")];
        let r = merge_window(&cur, &wh, 0, 10_000, 1000);
        for p in r.windows(2) {
            assert!(p[0].start_ms <= p[1].start_ms);
            assert!(p[0].end_ms <= p[1].start_ms, "{p:?}");
        }
        assert_eq!(texts(&r), ["p", "on", "y", "x", "b"]);
    }
}
