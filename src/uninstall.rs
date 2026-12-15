//! `chevren uninstall-data`: lists and removes the personal data chevren
//! created (cache, models, config, user-level setup files). Package files
//! are the package manager's business and are never touched here.

use std::path::{Path, PathBuf};

use crate::setup::{DESKTOP_FILE, SERVICE_FILE};

/// Where chevren keeps its user-level files.
#[derive(Debug, Clone)]
pub struct Locations {
    pub cache: PathBuf,
    /// Data directory (holds `models/`).
    pub data: PathBuf,
    pub config: PathBuf,
    /// `<data home>/applications`
    pub desktop_dir: PathBuf,
    /// `<config home>/systemd/user`
    pub service_dir: PathBuf,
    /// `<config home>/mimeapps.list`
    pub mimeapps: PathBuf,
}

impl Locations {
    pub fn from_env() -> Option<Locations> {
        let p = directories::ProjectDirs::from("", "", "chevren")?;
        let b = directories::BaseDirs::new()?;
        Some(Locations {
            cache: p.cache_dir().to_path_buf(),
            data: p.data_dir().to_path_buf(),
            config: p.config_dir().to_path_buf(),
            desktop_dir: b.data_dir().join("applications"),
            service_dir: b.config_dir().join("systemd").join("user"),
            mimeapps: b.config_dir().join("mimeapps.list"),
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Item {
    pub label: &'static str,
    pub path: PathBuf,
    pub bytes: u64,
}

pub fn dir_size(p: &Path) -> u64 {
    let Ok(md) = std::fs::symlink_metadata(p) else {
        return 0;
    };
    if md.is_dir() {
        std::fs::read_dir(p)
            .map(|rd| rd.flatten().map(|e| dir_size(&e.path())).sum())
            .unwrap_or(0)
    } else {
        md.len()
    }
}

/// Everything that exists right now and would be removed.
pub fn plan(l: &Locations) -> Vec<Item> {
    let cands: [(&'static str, PathBuf); 5] = [
        ("cache", l.cache.clone()),
        ("models", l.data.clone()),
        ("config", l.config.clone()),
        ("desktop entry", l.desktop_dir.join(DESKTOP_FILE)),
        ("systemd unit", l.service_dir.join(SERVICE_FILE)),
    ];
    cands
        .into_iter()
        .filter(|(_, p)| std::fs::symlink_metadata(p).is_ok())
        .map(|(label, path)| Item {
            label,
            bytes: dir_size(&path),
            path,
        })
        .collect()
}

pub fn human_size(b: u64) -> String {
    const U: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else {
        let n = format!("{v:.1}");
        crate::i18n::decimal_mark(format!("{} {}", n.strip_suffix(".0").unwrap_or(&n), U[i]))
    }
}

pub fn format_plan(items: &[Item]) -> String {
    let mut s = String::new();
    for it in items {
        s.push_str(&format!(
            "  {:<14} {:>9}  {}\n",
            it.label,
            human_size(it.bytes),
            it.path.display()
        ));
    }
    s
}

/// Drops the `chevren://` default-handler lines `xdg-mime default` wrote.
/// Returns the new text and whether anything was dropped.
pub fn strip_mime_lines(content: &str) -> (String, bool) {
    let mut changed = false;
    let mut out = String::new();
    for line in content.split_inclusive('\n') {
        if line.trim_start().starts_with("x-scheme-handler/chevren=") {
            changed = true;
        } else {
            out.push_str(line);
        }
    }
    (out, changed)
}

fn remove_path(p: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Ok(md) if md.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Defensive guard run before anything is deleted: only an absolute path
/// that is clearly chevren's own may go. Refuses empty paths, the root, the
/// home directory, `..` and anything without a `chevren` component or one of
/// the two known setup file names.
pub fn is_safe_target(p: &Path) -> bool {
    use std::path::Component;
    if p.as_os_str().is_empty() || !p.is_absolute() || p.parent().is_none() {
        return false;
    }
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    if directories::BaseDirs::new().is_some_and(|b| b.home_dir() == p) {
        return false;
    }
    let known_file = p
        .file_name()
        .is_some_and(|n| n == DESKTOP_FILE || n == SERVICE_FILE);
    known_file || p.components().any(|c| c.as_os_str() == "chevren")
}

fn unsafe_target(p: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        crate::messages::err_uninstall_unsafe(&p.display().to_string()),
    )
}

/// Writes `text` over `path` through a temp file in the same directory, so a
/// crash never leaves a half-written file. A symlinked file is written
/// through (its target is replaced, the link stays).
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let real = std::fs::canonicalize(path)?;
    let mut tmp = real.clone().into_os_string();
    tmp.push(".chevren-tmp");
    let tmp = PathBuf::from(tmp);
    let perms = std::fs::metadata(&real)?.permissions();
    std::fs::write(&tmp, text)?;
    let r = std::fs::set_permissions(&tmp, perms).and_then(|()| std::fs::rename(&tmp, &real));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Removes the planned items and the mimeapps lines. Returns how many items
/// were removed and whether `mimeapps.list` changed. Every target is
/// checked first; one unsafe path means nothing is removed.
pub fn execute(l: &Locations, items: &[Item]) -> std::io::Result<(usize, bool)> {
    if let Some(bad) = items.iter().find(|it| !is_safe_target(&it.path)) {
        return Err(unsafe_target(&bad.path));
    }
    for it in items {
        remove_path(&it.path)?;
    }
    let mut mime = false;
    if let Ok(text) = std::fs::read_to_string(&l.mimeapps) {
        let (new, changed) = strip_mime_lines(&text);
        if changed {
            write_atomic(&l.mimeapps, &new)?;
            mime = true;
        }
    }
    Ok((items.len(), mime))
}

#[cfg(test)]
mod tests {
    #[test]
    fn human_size_follows_the_language() {
        let bytes = 1_572_864_000; // 1.46 GiB -> "1.5"
        {
            let _g = crate::i18n::test_lock(crate::i18n::Lang::Tr);
            assert_eq!(human_size(bytes), "1,5 GB");
            assert_eq!(human_size(2048), "2 KB");
        }
        let _g = crate::i18n::test_lock(crate::i18n::Lang::En);
        assert_eq!(human_size(bytes), "1.5 GB");
    }

    use super::*;

    fn locs(root: &Path) -> Locations {
        Locations {
            cache: root.join("cache/chevren"),
            data: root.join("data/chevren"),
            config: root.join("config/chevren"),
            desktop_dir: root.join("data/applications"),
            service_dir: root.join("config/systemd/user"),
            mimeapps: root.join("config/mimeapps.list"),
        }
    }

    fn put(p: &Path, n: usize) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![b'x'; n]).unwrap();
    }

    #[test]
    fn plan_lists_only_existing_with_sizes_and_execute_removes() {
        let t = tempfile::tempdir().unwrap();
        let l = locs(t.path());
        put(&l.cache.join("vid/a.srt"), 100);
        put(&l.data.join("models/m.bin"), 2000);
        put(&l.desktop_dir.join(DESKTOP_FILE), 10);
        put(&l.mimeapps, 0);
        std::fs::write(
            &l.mimeapps,
            "[Default Applications]\nx-scheme-handler/chevren=chevren-url.desktop\ntext/html=a.desktop\n",
        )
        .unwrap();
        let items = plan(&l);
        let labels: Vec<_> = items.iter().map(|i| i.label).collect();
        assert_eq!(labels, ["cache", "models", "desktop entry"]);
        assert_eq!(items[0].bytes, 100);
        assert_eq!(items[1].bytes, 2000);
        assert!(format_plan(&items).contains("2 KB"));
        let (n, mime) = execute(&l, &items).unwrap();
        assert_eq!(n, 3);
        assert!(mime);
        assert!(plan(&l).is_empty());
        assert!(!l.cache.exists());
        assert_eq!(
            std::fs::read_to_string(&l.mimeapps).unwrap(),
            "[Default Applications]\ntext/html=a.desktop\n"
        );
    }

    #[test]
    fn unsafe_targets_are_refused_and_nothing_is_removed() {
        let t = tempfile::tempdir().unwrap();
        assert!(is_safe_target(&t.path().join("cache/chevren")));
        assert!(is_safe_target(&t.path().join("x/chevren-url.desktop")));
        assert!(!is_safe_target(Path::new("")));
        assert!(!is_safe_target(Path::new("/")));
        assert!(!is_safe_target(Path::new("chevren")));
        assert!(!is_safe_target(t.path()));
        assert!(!is_safe_target(&t.path().join("chevren/../other")));
        if let Some(b) = directories::BaseDirs::new() {
            assert!(!is_safe_target(b.home_dir()));
        }
        let l = locs(t.path());
        put(&l.cache.join("a.srt"), 1);
        let good = plan(&l);
        let victim = t.path().join("precious");
        std::fs::create_dir_all(&victim).unwrap();
        let mut items = good;
        items.push(Item {
            label: "cache",
            path: victim.clone(),
            bytes: 0,
        });
        let e = execute(&l, &items).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
        assert!(victim.exists());
        assert!(l.cache.join("a.srt").exists(), "nothing removed on refusal");
    }

    fn mimeapps_rewritten(l: &Locations, real: &Path) {
        let (_, mime) = execute(l, &[]).unwrap();
        assert!(mime);
        assert_eq!(std::fs::read_to_string(real).unwrap(), "k=v\n");
        let leftovers: Vec<_> = std::fs::read_dir(real.parent().unwrap())
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(leftovers.len(), 1, "no temp file left");
    }

    const MIME_BEFORE: &str = "x-scheme-handler/chevren=a.desktop\nk=v\n";

    #[test]
    fn mimeapps_is_rewritten_atomically() {
        let t = tempfile::tempdir().unwrap();
        let l = locs(t.path());
        std::fs::create_dir_all(l.mimeapps.parent().unwrap()).unwrap();
        std::fs::write(&l.mimeapps, MIME_BEFORE).unwrap();
        mimeapps_rewritten(&l, &l.mimeapps);
    }

    #[cfg(unix)]
    mod unix {
        use super::*;

        #[test]
        fn mimeapps_symlinks_survive_the_rewrite() {
            let t = tempfile::tempdir().unwrap();
            let l = locs(t.path());
            let real = t.path().join("dotfiles/mimeapps.list");
            put(&real, 0);
            std::fs::write(&real, MIME_BEFORE).unwrap();
            std::fs::create_dir_all(l.mimeapps.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&real, &l.mimeapps).unwrap();
            mimeapps_rewritten(&l, &real);
            assert!(
                std::fs::symlink_metadata(&l.mimeapps)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        }
    }

    #[test]
    fn empty_plan_when_nothing_exists() {
        let t = tempfile::tempdir().unwrap();
        assert!(plan(&locs(t.path())).is_empty());
    }

    #[test]
    fn strip_keeps_other_lines() {
        let (s, c) = strip_mime_lines("a=b\n");
        assert_eq!((s.as_str(), c), ("a=b\n", false));
    }
}
