//! SRT reading and writing.

use std::path::Path;

use super::SubtitleError;
use crate::cue::{Cue, Origin};

fn format_ts(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1_000 % 60,
        ms % 1_000
    )
}

fn parse_ts(s: &str) -> Option<u64> {
    let (hms, ms) = s.trim().split_once(',')?;
    let mut parts = hms.split(':');
    let h: u64 = parts.next()?.parse().ok()?;
    let m: u64 = parts.next()?.parse().ok()?;
    let sec: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || ms.len() != 3 || m > 59 || sec > 59 {
        return None;
    }
    let ms: u64 = ms.parse().ok()?;
    Some(((h * 60 + m) * 60 + sec) * 1_000 + ms)
}

fn malformed(line: usize, reason: &str) -> SubtitleError {
    SubtitleError::Malformed {
        line,
        reason: reason.to_string(),
    }
}

pub fn to_srt(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (i, c) in cues.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            format_ts(c.start_ms),
            format_ts(c.end_ms),
            c.text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    out
}

pub fn parse_srt(s: &str, origin: Origin) -> Result<Vec<Cue>, SubtitleError> {
    let s = s.strip_prefix('\u{feff}').unwrap_or(s);
    let mut lines = s
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.trim_end_matches('\r')));
    let mut cues = Vec::new();
    while let Some((n, line)) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        if line.trim().parse::<u64>().is_err() {
            return Err(malformed(n, "expected cue index"));
        }
        let (tn, ts) = lines
            .next()
            .ok_or_else(|| malformed(n + 1, "missing timestamp line"))?;
        let (a, b) = ts
            .split_once("-->")
            .ok_or_else(|| malformed(tn, "missing '-->'"))?;
        let start_ms = parse_ts(a).ok_or_else(|| malformed(tn, "bad start timestamp"))?;
        let end_ms = parse_ts(b).ok_or_else(|| malformed(tn, "bad end timestamp"))?;
        let mut text: Vec<&str> = Vec::new();
        for (_, l) in lines.by_ref() {
            if l.trim().is_empty() {
                break;
            }
            text.push(l);
        }
        cues.push(Cue {
            start_ms,
            end_ms,
            text: text.join("\n"),
            origin,
            untranslated: false,
        });
    }
    Ok(cues)
}

pub fn write_srt_atomic(path: &Path, cues: &[Cue]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?
        .to_string_lossy();
    // Unique per call: two writers of one file must not share a temp file.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()));
    std::fs::write(&tmp, to_srt(cues))?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start_ms: u64, end_ms: u64, text: &str) -> Cue {
        Cue {
            start_ms,
            end_ms,
            text: text.into(),
            origin: Origin::Channel,
            untranslated: false,
        }
    }

    #[test]
    fn to_srt_formats_index_and_timestamps() {
        let out = to_srt(&[cue(1_500, 3_250, "Merhaba")]);
        assert_eq!(out, "1\n00:00:01,500 --> 00:00:03,250\nMerhaba\n\n");
    }

    #[test]
    fn concurrent_atomic_writes_never_collide_or_leave_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.srt");
        std::thread::scope(|s| {
            for t in 0..8 {
                let path = path.clone();
                s.spawn(move || {
                    for i in 0..50 {
                        let c = vec![cue(0, 1_000, &format!("t{t} i{i}"))];
                        write_srt_atomic(&path, &c).unwrap();
                    }
                });
            }
        });
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["x.srt".to_string()]);
        assert!(parse_srt(&std::fs::read_to_string(&path).unwrap(), Origin::Channel).is_ok());
    }

    #[test]
    fn srt_roundtrip() {
        let c = vec![
            cue(0, 900, "one"),
            cue(1_000, 2_000, "a\nb"),
            cue(3_725_004, 3_726_000, "late"),
        ];
        assert_eq!(parse_srt(&to_srt(&c), Origin::Channel).unwrap(), c);
    }

    #[test]
    fn parse_srt_rejects_bad_timestamp() {
        let err = parse_srt("1\n00:00:xx,000 --> 00:00:01,000\nx\n", Origin::Channel).unwrap_err();
        assert!(matches!(err, SubtitleError::Malformed { line: 2, .. }));
    }

    #[test]
    fn write_atomic_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.srt");
        let c = vec![cue(1_500, 3_250, "Merhaba")];
        write_srt_atomic(&path, &c).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), to_srt(&c));
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("out.srt")]);
    }

    #[test]
    fn to_srt_collapses_blank_lines_in_text() {
        let c = vec![cue(0, 1_000, "a\n\nb"), cue(2_000, 3_000, "c")];
        let back = parse_srt(&to_srt(&c), Origin::Channel).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].text, "a\nb");
        assert_eq!(back[1].text, "c");
    }
}
