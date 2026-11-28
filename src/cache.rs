//! Per-video subtitle cache with completion markers.

use std::fs;
use std::io;
use std::path::PathBuf;

/// One cached video and the languages whose translation finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    pub video_id: String,
    pub complete_langs: Vec<String>,
}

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
}
