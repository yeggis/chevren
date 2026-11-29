//! Per-video subtitle cache with completion markers.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cue::{Cue, Origin};
use crate::messages;

/// Current `.cues.json` format version.
pub const CUES_VERSION: u32 = 1;

/// Merge state of one video/language: the laid-out cues plus Whisper progress.
#[derive(Debug, Clone, PartialEq)]
pub struct CuesFile {
    pub cues: Vec<Cue>,
    /// Indices of Whisper windows already merged into `cues`.
    pub windows_done: Vec<usize>,
    /// Total Whisper windows once the audio length is known.
    pub whisper_total_windows: Option<usize>,
}

#[derive(Serialize, Deserialize)]
struct CueRec {
    start_ms: u64,
    end_ms: u64,
    text: String,
    origin: Origin,
}

#[derive(Serialize, Deserialize)]
struct CuesDisk {
    version: u32,
    windows_done: Vec<usize>,
    whisper_total_windows: Option<usize>,
    cues: Vec<CueRec>,
}

fn invalid(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Writes `data` to `path` via a temp file and rename (no partial file is ever visible).
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // Unique per call, so concurrent writers never share a temp file.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.{n}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// One cached video and the languages whose translation finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    pub video_id: String,
    pub complete_langs: Vec<String>,
}

#[derive(Clone)]
pub struct Cache {
    root: PathBuf,
}

/// Keeps only `[A-Za-z0-9_-]`; everything else becomes `_`. Empty becomes `_`.
fn sanitize(s: &str) -> String {
    if s.is_empty() {
        return "_".into();
    }
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

impl Cache {
    pub fn new(root: PathBuf) -> Self {
        Cache { root }
    }

    pub fn default_root() -> PathBuf {
        match directories::ProjectDirs::from("", "", "chevren") {
            Some(dirs) => dirs.cache_dir().to_path_buf(),
            None => PathBuf::from("chevren-cache"),
        }
    }

    fn video_dir(&self, video_id: &str) -> PathBuf {
        self.root.join(sanitize(video_id))
    }

    pub fn srt_path(&self, video_id: &str, lang: &str) -> PathBuf {
        self.video_dir(video_id)
            .join(format!("{}.srt", sanitize(lang)))
    }

    fn done_path(&self, video_id: &str, lang: &str) -> PathBuf {
        self.video_dir(video_id)
            .join(format!("{}.done", sanitize(lang)))
    }

    pub fn cues_path(&self, video_id: &str, lang: &str) -> PathBuf {
        self.video_dir(video_id)
            .join(format!("{}.cues.json", sanitize(lang)))
    }

    /// Atomically writes the merge state (`<lang>.cues.json`).
    pub fn write_cues_atomic(&self, video_id: &str, lang: &str, f: &CuesFile) -> io::Result<()> {
        let disk = CuesDisk {
            version: CUES_VERSION,
            windows_done: f.windows_done.clone(),
            whisper_total_windows: f.whisper_total_windows,
            cues: f
                .cues
                .iter()
                .map(|c| CueRec {
                    start_ms: c.start_ms,
                    end_ms: c.end_ms,
                    text: c.text.clone(),
                    origin: c.origin,
                })
                .collect(),
        };
        let json = serde_json::to_vec_pretty(&disk).map_err(io::Error::other)?;
        write_atomic(&self.cues_path(video_id, lang), &json)
    }

    /// Reads the merge state; `Ok(None)` when absent. A different `version`
    /// or malformed JSON is an `InvalidData` error with a readable message.
    pub fn read_cues(&self, video_id: &str, lang: &str) -> io::Result<Option<CuesFile>> {
        let path = self.cues_path(video_id, lang);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| {
            invalid(messages::err_cache_bad_json(
                &path.display().to_string(),
                &e.to_string(),
            ))
        })?;
        let ver = v.get("version").and_then(|x| x.as_u64());
        if ver != Some(u64::from(CUES_VERSION)) {
            return Err(invalid(messages::err_cache_bad_version(
                &path.display().to_string(),
                &format!("{ver:?}"),
                CUES_VERSION,
            )));
        }
        let d: CuesDisk = serde_json::from_value(v).map_err(|e| {
            invalid(messages::err_cache_bad_content(
                &path.display().to_string(),
                &e.to_string(),
            ))
        })?;
        Ok(Some(CuesFile {
            cues: d
                .cues
                .into_iter()
                .map(|c| Cue {
                    start_ms: c.start_ms,
                    end_ms: c.end_ms,
                    text: c.text,
                    origin: c.origin,
                })
                .collect(),
            windows_done: d.windows_done,
            whisper_total_windows: d.whisper_total_windows,
        }))
    }

    /// Note (Plan 2): for Whisper runs, "complete" must mean the `.done` marker is
    /// written only after every window in `whisper_total_windows` is in
    /// `windows_done` and merged; an auto-caption-only run completes as before.
    /// `.cues.json` alone never implies completeness. (Semantics only; the app
    /// does not use this yet.)
    pub fn is_complete(&self, video_id: &str, lang: &str) -> bool {
        self.done_path(video_id, lang).is_file()
    }

    pub fn mark_complete(&self, video_id: &str, lang: &str) -> io::Result<()> {
        fs::create_dir_all(self.video_dir(video_id))?;
        fs::write(self.done_path(video_id, lang), b"")
    }

    /// Cached videos sorted by id, with their completed languages sorted.
    pub fn list(&self) -> io::Result<Vec<CacheEntry>> {
        let rd = match fs::read_dir(&self.root) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for entry in rd {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let video_id = entry.file_name().to_string_lossy().into_owned();
            let mut complete_langs = Vec::new();
            for f in fs::read_dir(entry.path())? {
                let name = f?.file_name().to_string_lossy().into_owned();
                if let Some(lang) = name.strip_suffix(".done") {
                    complete_langs.push(lang.to_string());
                }
            }
            complete_langs.sort();
            out.push(CacheEntry {
                video_id,
                complete_langs,
            });
        }
        out.sort_by(|a, b| a.video_id.cmp(&b.video_id));
        Ok(out)
    }

    /// Removes every cached video; returns how many were deleted.
    pub fn clear(&self) -> io::Result<usize> {
        let rd = match fs::read_dir(&self.root) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        let mut n = 0;
        for entry in rd {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
                n += 1;
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache() -> (tempfile::TempDir, Cache) {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().to_path_buf());
        (dir, c)
    }

    #[test]
    fn paths_are_per_video_and_lang() {
        let (dir, c) = cache();
        assert_eq!(
            c.srt_path("abc", "tr"),
            dir.path().join("abc").join("tr.srt")
        );
        assert_ne!(c.srt_path("abc", "tr"), c.srt_path("abc", "en"));
        assert_ne!(c.srt_path("abc", "tr"), c.srt_path("xyz", "tr"));
    }

    #[test]
    fn incomplete_until_marked() {
        let (_d, c) = cache();
        assert!(!c.is_complete("abc", "tr"));
        c.mark_complete("abc", "tr").unwrap();
        assert!(c.is_complete("abc", "tr"));
        assert!(!c.is_complete("abc", "en"));
    }

    #[test]
    fn list_reports_only_complete_langs() {
        let (_d, c) = cache();
        c.mark_complete("v1", "tr").unwrap();
        fs::write(c.srt_path("v1", "en"), "partial").unwrap();
        c.mark_complete("v0", "en").unwrap();
        let list = c.list().unwrap();
        assert_eq!(
            list,
            vec![
                CacheEntry {
                    video_id: "v0".into(),
                    complete_langs: vec!["en".into()]
                },
                CacheEntry {
                    video_id: "v1".into(),
                    complete_langs: vec!["tr".into()]
                },
            ]
        );
    }

    #[test]
    fn list_and_clear_on_missing_root() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache::new(dir.path().join("nope"));
        assert!(c.list().unwrap().is_empty());
        assert_eq!(c.clear().unwrap(), 0);
    }

    #[test]
    fn clear_removes_all_and_counts() {
        let (_d, c) = cache();
        c.mark_complete("a", "tr").unwrap();
        c.mark_complete("b", "tr").unwrap();
        assert_eq!(c.clear().unwrap(), 2);
        assert!(c.list().unwrap().is_empty());
        assert!(!c.is_complete("a", "tr"));
    }

    #[test]
    fn video_id_with_path_chars_is_rejected() {
        let (dir, c) = cache();
        let p = c.srt_path("../x", "tr");
        assert!(p.starts_with(dir.path()));
        assert_eq!(p, dir.path().join("___x").join("tr.srt"));
        assert!(!c.is_complete("../x", "tr"));
        assert_eq!(c.srt_path("", "tr"), dir.path().join("_").join("tr.srt"));
        assert_eq!(
            c.srt_path("a", "../b"),
            dir.path().join("a").join("___b.srt")
        );
    }

    fn sample() -> CuesFile {
        CuesFile {
            cues: vec![
                Cue {
                    start_ms: 0,
                    end_ms: 1500,
                    text: "Merhaba\ndünya".into(),
                    origin: Origin::Auto,
                },
                Cue {
                    start_ms: 2000,
                    end_ms: 3000,
                    text: "İkinci".into(),
                    origin: Origin::Whisper,
                },
            ],
            windows_done: vec![0, 2],
            whisper_total_windows: Some(5),
        }
    }

    #[test]
    fn cues_path_name() {
        let (dir, c) = cache();
        assert_eq!(
            c.cues_path("abc", "tr"),
            dir.path().join("abc").join("tr.cues.json")
        );
    }

    #[test]
    fn cues_roundtrip_and_no_temp_left() {
        let (_d, c) = cache();
        assert_eq!(c.read_cues("v", "tr").unwrap(), None);
        c.write_cues_atomic("v", "tr", &sample()).unwrap();
        assert_eq!(c.read_cues("v", "tr").unwrap(), Some(sample()));
        let mut s2 = sample();
        s2.whisper_total_windows = None;
        c.write_cues_atomic("v", "tr", &s2).unwrap();
        assert_eq!(c.read_cues("v", "tr").unwrap(), Some(s2));
        let names: Vec<_> = fs::read_dir(c.cues_path("v", "tr").parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["tr.cues.json".to_string()]);
        assert!(!c.is_complete("v", "tr"));
    }

    #[test]
    fn cues_version_mismatch_is_clear_error() {
        let (_d, c) = cache();
        c.write_cues_atomic("v", "tr", &sample()).unwrap();
        let p = c.cues_path("v", "tr");
        let txt = fs::read_to_string(&p)
            .unwrap()
            .replace("\"version\": 1", "\"version\": 99");
        fs::write(&p, txt).unwrap();
        let e = c.read_cues("v", "tr").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(e.to_string().contains("sürüm"), "{e}");
        assert!(e.to_string().contains("99"), "{e}");
    }
}
