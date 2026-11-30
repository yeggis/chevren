//! WebVTT parsing and YouTube auto-caption cleanup.

use super::SubtitleError;
use crate::cue::{Cue, Origin};

fn malformed(line: usize, reason: &str) -> SubtitleError {
    SubtitleError::Malformed {
        line,
        reason: reason.to_string(),
    }
}

/// Parses `[hh:]mm:ss.mmm` into milliseconds.
fn parse_ts(s: &str) -> Option<u64> {
    let (hms, ms) = s.split_once('.')?;
    if ms.len() != 3 {
        return None;
    }
    let nums: Vec<u64> = hms
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let (h, m, sec) = match nums[..] {
        [m, s] => (0, m, s),
        [h, m, s] => (h, m, s),
        _ => return None,
    };
    if m > 59 || sec > 59 {
        return None;
    }
    Some(((h * 60 + m) * 60 + sec) * 1_000 + ms.parse::<u64>().ok()?)
}

/// Removes `<...>` tags (timestamps, `<c>`, `<i>`, ...) and decodes basic entities.
fn strip_tags(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_tag = false;
    for ch in line.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn parse_timing(line: &str, n: usize) -> Result<(u64, u64), SubtitleError> {
    let (a, rest) = line
        .split_once("-->")
        .ok_or_else(|| malformed(n, "missing '-->'"))?;
    let b = rest.split_whitespace().next().unwrap_or("");
    let start = parse_ts(a.trim()).ok_or_else(|| malformed(n, "bad start timestamp"))?;
    let end = parse_ts(b).ok_or_else(|| malformed(n, "bad end timestamp"))?;
    Ok((start, end))
}

pub fn parse_vtt(s: &str, origin: Origin) -> Result<Vec<Cue>, SubtitleError> {
    let s = s.strip_prefix('\u{feff}').unwrap_or(s);
    let lines: Vec<&str> = s.lines().map(|l| l.trim_end_matches('\r')).collect();
    if !lines.first().is_some_and(|l| l.starts_with("WEBVTT")) {
        return Err(malformed(1, "missing WEBVTT header"));
    }
    let mut cues = Vec::new();
    // The header block (WEBVTT plus optional metadata) runs to the first blank line.
    let mut i = 1;
    while i < lines.len() && !lines[i].is_empty() {
        i += 1;
    }
    while i < lines.len() {
        if lines[i].is_empty() {
            i += 1;
            continue;
        }
        let start = i;
        while i < lines.len() && !lines[i].is_empty() {
            i += 1;
        }
        let block = &lines[start..i];
        let kw = block[0].split_whitespace().next().unwrap_or("");
        if matches!(kw, "NOTE" | "STYLE" | "REGION") && !block[0].starts_with(' ') {
            continue;
        }
        let t = match block.iter().position(|l| l.contains("-->")) {
            Some(t) if t <= 1 => t,
            Some(_) => return Err(malformed(start + 1, "cue timing line too far into block")),
            None => return Err(malformed(start + 1, "block without timing line")),
        };
        let (start_ms, end_ms) = parse_timing(block[t], start + t + 1)?;
        // An inverted timing line must not yield a negative duration.
        let end_ms = end_ms.max(start_ms);
        let text = block[t + 1..]
            .iter()
            .map(|l| strip_tags(l).trim().to_string())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        cues.push(Cue {
            start_ms,
            end_ms,
            text,
            origin,
            untranslated: false,
        });
    }
    Ok(cues)
}

/// A caption line that only names a sound (`[Music]`, `[Applause]`, `♪ ♪`):
/// it is no speech, so it must not take part in sentence grouping, where it
/// would pull the group's start time before the words that follow it.
fn is_sound_tag(line: &str) -> bool {
    let t = line.trim();
    // Exactly one bracket pair spanning the whole line; "[Music] hi [Music]"
    // and "[ __ ]" (YouTube's censor mask, which is speech) stay.
    let one_pair = |open: char, close: char| {
        t.strip_prefix(open)
            .and_then(|r| r.strip_suffix(close))
            .is_some_and(|inner| {
                !inner.contains([open, close, '[', ']', '(', ')'])
                    && inner.chars().any(|c| c.is_alphanumeric())
            })
    };
    one_pair('[', ']') || one_pair('(', ')') || t.chars().all(|c| matches!(c, '♪' | '♫' | ' '))
}

/// Collapses YouTube's rolling auto-caption cues into one cue per phrase.
pub fn clean_auto(cues: Vec<Cue>) -> Vec<Cue> {
    let mut out: Vec<Cue> = Vec::new();
    for mut cue in cues {
        if cue.end_ms.saturating_sub(cue.start_ms) < 50 {
            continue;
        }
        let mut lines: Vec<&str> = cue.text.lines().filter(|l| !is_sound_tag(l)).collect();
        if let (Some(prev), Some(first)) = (out.last(), lines.first()) {
            if prev.text.lines().next_back() == Some(*first) {
                lines.remove(0);
            }
        }
        if lines.is_empty() {
            continue;
        }
        cue.text = lines.join("\n");
        if let Some(prev) = out.last_mut() {
            if prev.end_ms > cue.start_ms {
                // Never before the previous cue's own start (unordered input).
                prev.end_ms = cue.start_ms.max(prev.start_ms);
            }
        }
        out.push(cue);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTO: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/auto.vtt"
    ));
    const MANUAL: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/manual.vtt"
    ));

    const MUSIC_INTRO: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/auto_music_intro.vtt"
    ));

    #[test]
    fn clean_auto_drops_sound_tags_so_speech_keeps_its_own_time() {
        // Real captions (y9UtF3B53fE): "[Music]" 0.4-5.03 s, speech from 5.04 s.
        // A tag cue grouped with the speech pulled the group start to 0.4 s.
        let cues = clean_auto(parse_vtt(MUSIC_INTRO, Origin::Auto).unwrap());
        assert!(
            cues.iter().all(|c| !c.text.contains("[Music]")),
            "{:?}",
            cues.first()
        );
        assert_eq!(cues[0].text, "The Greek one kind of reminds me of");
        assert_eq!(cues[0].start_ms, 5_040);
    }

    #[test]
    fn clean_auto_keeps_tags_that_share_a_line_with_speech() {
        let c = |t: &str| Cue {
            start_ms: 0,
            end_ms: 1_000,
            text: t.into(),
            origin: Origin::Auto,
            untranslated: false,
        };
        let out = clean_auto(vec![c("[Applause]\nthank you [laughter] all")]);
        assert_eq!(out[0].text, "thank you [laughter] all");
        assert!(clean_auto(vec![c("[Music]"), c("♪ ♪")]).is_empty());
        for kept in [
            "[Music] hello [Music]",
            "(laughs) yeah (laughs)",
            "[ __ ]",
            "♪ la la ♪",
        ] {
            assert_eq!(clean_auto(vec![c(kept)])[0].text, kept);
        }
    }

    #[test]
    fn parse_vtt_reads_header_cues_and_settings() {
        let cues = parse_vtt(MANUAL, Origin::Channel).unwrap();
        assert_eq!(cues.len(), 3);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1_000, 3_500));
        assert_eq!(cues[0].text, "Hello and welcome.");
        assert_eq!((cues[1].start_ms, cues[1].end_ms), (4_000, 6_250));
        assert_eq!(cues[1].text, "This is a manual caption\nwith two lines.");
        assert_eq!((cues[2].start_ms, cues[2].end_ms), (65_000, 67_000));
        assert!(cues.iter().all(|c| c.origin == Origin::Channel));
        assert!(
            cues.iter()
                .all(|c| !c.text.contains("NOTE") && !c.text.contains("align"))
        );
    }

    #[test]
    fn parse_vtt_strips_inline_tags() {
        let vtt =
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<00:00:01.120><c> hello</c><c> there</c>\n";
        let cues = parse_vtt(vtt, Origin::Auto).unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "hello there");
    }

    #[test]
    fn parse_vtt_rejects_missing_header() {
        let err = parse_vtt("00:00:01.000 --> 00:00:02.000\nx\n", Origin::Auto).unwrap_err();
        assert!(matches!(err, SubtitleError::Malformed { line: 1, .. }));
    }

    #[test]
    fn clean_auto_removes_rolling_duplicates() {
        let raw = parse_vtt(AUTO, Origin::Auto).unwrap();
        assert_eq!(raw.len(), 6);
        let cues = clean_auto(raw);
        let texts: Vec<&str> = cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            ["hello everyone", "welcome back to", "the channel today"]
        );
        for c in &cues {
            assert!(c.end_ms - c.start_ms >= 50);
            assert_eq!(c.origin, Origin::Auto);
        }
        for w in cues.windows(2) {
            assert!(w[0].start_ms < w[1].start_ms);
            assert!(w[0].end_ms <= w[1].start_ms);
        }
    }

    #[test]
    fn parse_vtt_skips_note_style_region_but_not_similar_ids() {
        let vtt = "WEBVTT\n\nNOTE hi\n\nSTYLE\n::cue {}\n\nREGION\nid:a\n\nNOTES1\n00:00:01.000 --> 00:00:02.000\nx\n";
        let cues = parse_vtt(vtt, Origin::Channel).unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "x");
    }

    #[test]
    fn parse_vtt_rejects_malformed_blocks() {
        let late = "WEBVTT\n\nid\nextra\n00:00:01.000 --> 00:00:02.000\nx\n";
        assert!(matches!(
            parse_vtt(late, Origin::Channel).unwrap_err(),
            SubtitleError::Malformed { line: 3, .. }
        ));
        let stray = "WEBVTT\n\njust text\n";
        assert!(matches!(
            parse_vtt(stray, Origin::Channel).unwrap_err(),
            SubtitleError::Malformed { line: 3, .. }
        ));
    }

    #[test]
    fn clean_auto_clips_overlapping_end() {
        let c = |s, e, t: &str| Cue {
            start_ms: s,
            end_ms: e,
            text: t.into(),
            origin: Origin::Auto,
            untranslated: false,
        };
        let out = clean_auto(vec![c(0, 3_000, "one"), c(2_000, 4_000, "two")]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].end_ms, 2_000);
        assert_eq!(out[1].end_ms, 4_000);
    }

    #[test]
    fn parse_vtt_clamps_inverted_timing() {
        let vtt = "WEBVTT\n\n00:00:05.000 --> 00:00:01.000\nx\n";
        let cues = parse_vtt(vtt, Origin::Channel).unwrap();
        assert!(cues[0].end_ms >= cues[0].start_ms);
    }

    #[test]
    fn clean_auto_never_yields_end_before_start() {
        let c = |s, e, t: &str| Cue {
            start_ms: s,
            end_ms: e,
            text: t.into(),
            origin: Origin::Auto,
            untranslated: false,
        };
        let out = clean_auto(vec![c(5_000, 9_000, "late"), c(1_000, 3_000, "early")]);
        assert!(out.iter().all(|c| c.end_ms >= c.start_ms), "{out:?}");
    }
}
