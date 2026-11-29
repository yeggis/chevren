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

/// FNV-1a: a stable cache id that does not depend on the std hasher's seed.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Duration in seconds via `ffprobe`; `None` when it is missing or fails.
async fn probe_duration(path: &Path) -> Option<f64> {
    let out = tokio::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

pub async fn local_info(path: &Path) -> Result<VideoInfo, SourceError> {
    let canon = std::fs::canonicalize(path).map_err(|e| SourceError::Fetch(e.to_string()))?;
    let size = std::fs::metadata(&canon).map(|m| m.len()).unwrap_or(0);
    let key = format!("{}:{size}", canon.display());
    Ok(VideoInfo {
        id: format!("local-{:016x}", fnv1a(key.as_bytes())),
        title: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        duration: probe_duration(&canon).await,
        subtitles: BTreeMap::new(),
        automatic_captions: BTreeMap::new(),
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

    #[tokio::test]
    async fn id_is_stable_and_differs_per_file() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.bin"), dir.path().join("b.bin"));
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"x").unwrap();
        let (ia, ia2, ib) = (
            local_info(&a).await.unwrap(),
            local_info(&a).await.unwrap(),
            local_info(&b).await.unwrap(),
        );
        assert_eq!(ia.id, ia2.id);
        assert_ne!(ia.id, ib.id);
        assert!(ia.id.starts_with("local-"));
        assert!(ia.subtitles.is_empty() && ia.automatic_captions.is_empty());
    }
}
