//! Local media files: no yt-dlp lookup, no captions, so Whisper is the only source.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::SourceError;
use super::youtube::VideoInfo;

/// The path when `input` names an existing local file.
pub fn as_local_file(input: &str) -> Option<PathBuf> {
    let p = Path::new(input);
    p.is_file().then(|| p.to_path_buf())
}

const EDGE: u64 = 1 << 20;

/// Cache id from the file's content, not its path: `local-` plus the first 16
/// hex digits of SHA-256(size as 8 LE bytes, first 1 MiB, last 1 MiB), so a
/// moved or renamed file keeps its subtitles.
pub fn content_id(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let edge = size.min(EDGE) as usize;
    let mut h = Sha256::new();
    h.update(size.to_le_bytes());
    let mut buf = vec![0u8; edge];
    f.read_exact(&mut buf)?;
    h.update(&buf);
    f.seek(SeekFrom::Start(size - edge as u64))?;
    f.read_exact(&mut buf)?;
    h.update(&buf);
    let digest = h.finalize();
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Ok(format!("local-{hex}"))
}

/// Windows `canonicalize` returns `\\?\C:\...` (or `\\?\UNC\host\share`);
/// tools and humans want the plain form.
pub(crate) fn strip_verbatim_prefix(s: &str) -> String {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.to_string()
    }
}

/// Absolute, symlink-free path without the Windows verbatim prefix; the input
/// itself when it cannot be resolved.
pub(crate) fn clean_canonical(path: &Path) -> PathBuf {
    let abs = std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    PathBuf::from(strip_verbatim_prefix(&abs.to_string_lossy()))
}

/// `scheme:` at the start (`http:`, `concat:`, `pipe:` ...) makes ffmpeg treat
/// the argument as a protocol, not a file.
fn has_protocol_prefix(s: &str) -> bool {
    match s.find(':') {
        Some(i) if i > 0 => {
            let scheme = &s[..i];
            scheme
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        _ => false,
    }
}

/// A local file as an ffmpeg/ffprobe input argument: absolute, and forced
/// through the `file:` protocol when it could be read as an option or as a
/// protocol URL.
pub fn media_arg(path: &Path) -> String {
    let s = clean_canonical(path).to_string_lossy().into_owned();
    if s.starts_with('-') || has_protocol_prefix(&s) {
        format!("file:{s}")
    } else {
        s
    }
}

/// `ffprobe` arguments for the duration of `path`.
fn probe_args(path: &Path) -> Vec<String> {
    let mut v: Vec<String> = [
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=nw=1:nk=1",
        "-i",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    v.push(media_arg(path));
    v
}

fn parse_duration(stdout: &str) -> Option<f64> {
    stdout
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d >= 0.0)
}

/// Duration in seconds via `ffprobe`; `None` when it is missing, fails
/// (non-zero exit) or prints something that is not a finite number.
async fn probe_duration(path: &Path) -> Option<f64> {
    let out = tokio::process::Command::new("ffprobe")
        .args(probe_args(path))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_duration(&String::from_utf8_lossy(&out.stdout))
}

pub async fn local_info(path: &Path) -> Result<VideoInfo, SourceError> {
    let canon = std::fs::canonicalize(path).map_err(|e| SourceError::Fetch(e.to_string()))?;
    let canon = PathBuf::from(strip_verbatim_prefix(&canon.to_string_lossy()));
    let id = content_id(&canon).map_err(|e| SourceError::Fetch(e.to_string()))?;
    Ok(VideoInfo {
        id,
        title: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        duration: probe_duration(&canon).await,
        subtitles: BTreeMap::new(),
        automatic_captions: BTreeMap::new(),
        ..VideoInfo::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_existing_files_are_local() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.mp3");
        std::fs::write(&f, b"x").unwrap();
        assert!(as_local_file(f.to_str().unwrap()).is_some());
        assert!(as_local_file(dir.path().to_str().unwrap()).is_none());
        assert!(as_local_file("https://youtu.be/x").is_none());
    }

    #[test]
    fn media_arg_is_absolute_and_never_an_option_or_protocol() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("a.wav");
        std::fs::write(&plain, b"x").unwrap();
        let a = media_arg(&plain);
        assert!(
            Path::new(&a).is_absolute() && !a.starts_with("file:"),
            "{a}"
        );
        // Relative names that look like options or protocols are made
        // absolute (cwd-joined), so they no longer start with `-` or `http:`.
        for raw in ["-i", "--help", "http://evil/x", "concat:a|b", "pipe:0"] {
            let a = media_arg(Path::new(raw));
            assert!(Path::new(&a).is_absolute(), "{raw} -> {a}");
        }
    }

    #[test]
    fn protocol_and_option_prefixes_get_file_scheme() {
        assert!(has_protocol_prefix("http://x"));
        assert!(has_protocol_prefix("concat:a|b"));
        assert!(has_protocol_prefix("C:\\x"));
        assert!(!has_protocol_prefix("/tmp/a:b"));
        assert!(!has_protocol_prefix("plain.wav"));
        assert!(!has_protocol_prefix(":x"));
    }

    #[test]
    fn verbatim_prefix_is_stripped() {
        assert_eq!(strip_verbatim_prefix(r"\\?\C:\a\b"), r"C:\a\b");
        assert_eq!(strip_verbatim_prefix(r"\\?\UNC\h\s\f"), r"\\h\s\f");
        assert_eq!(strip_verbatim_prefix("/usr/x"), "/usr/x");
    }

    #[test]
    fn duration_parsing_rejects_non_finite_and_negative() {
        assert_eq!(parse_duration("12.5\n"), Some(12.5));
        assert_eq!(parse_duration("inf"), None);
        assert_eq!(parse_duration("NaN"), None);
        assert_eq!(parse_duration("-3"), None);
        assert_eq!(parse_duration("N/A"), None);
    }

    #[test]
    fn probe_args_end_with_the_safe_input() {
        let a = probe_args(Path::new("-evil.mp4"));
        assert_eq!(a[a.len() - 2], "-i");
        assert!(Path::new(a.last().unwrap()).is_absolute());
    }

    #[tokio::test]
    async fn id_follows_content_not_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let (a, b) = (dir.path().join("a.bin"), dir.path().join("sub/renamed.bin"));
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&a, &data).unwrap();
        std::fs::write(&b, &data).unwrap();
        let (ia, ia2, ib) = (
            local_info(&a).await.unwrap(),
            local_info(&a).await.unwrap(),
            local_info(&b).await.unwrap(),
        );
        assert_eq!(ia.id, ia2.id);
        assert_eq!(ia.id, ib.id);
        assert!(ia.id.starts_with("local-") && ia.id.len() == 6 + 16);
        assert!(ia.subtitles.is_empty() && ia.automatic_captions.is_empty());
        // One changed byte in the first or the last MiB gives a new id.
        for pos in [10, data.len() - 10] {
            let mut d2 = data.clone();
            d2[pos] ^= 1;
            std::fs::write(&b, &d2).unwrap();
            assert_ne!(local_info(&b).await.unwrap().id, ia.id, "byte {pos}");
        }
        // Size is part of the id (tiny files too).
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"xx").unwrap();
        assert_ne!(content_id(&a).unwrap(), content_id(&b).unwrap());
    }
}
