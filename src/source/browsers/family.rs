//! Browser family of a folder the user points at ("not in the list?").
//!
//! Only the *existence* of `cookies.sqlite`, `Cookies` and `Network/Cookies`
//! is checked; no file is opened or read. Neither the folder path nor any
//! part of it reaches an error text.

use std::path::{Component, Path};

use crate::source::auth::YoutubeAuth;

/// Which kind of profile folder yt-dlp has to be told about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserFamily {
    Firefox,
    Chromium,
}

/// Why a folder cannot be used. The texts hold no path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileDirError {
    /// Relative, or contains `..`.
    NotAbsolute,
    /// The folder does not exist.
    Missing,
    /// It holds neither a Firefox nor a Chromium cookie store.
    Unknown,
    /// A comma, `::` or control character that would break the argument.
    BadChars,
}

impl ProfileDirError {
    pub fn message(self) -> &'static str {
        match self {
            ProfileDirError::NotAbsolute => crate::messages::err_profile_dir_not_absolute(),
            ProfileDirError::Missing => crate::messages::err_profile_dir_missing(),
            ProfileDirError::Unknown => crate::messages::err_profile_dir_unknown(),
            ProfileDirError::BadChars => crate::messages::err_profile_dir_bad_chars(),
        }
    }
}

impl std::fmt::Display for ProfileDirError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for ProfileDirError {}

/// The family of a profile folder, from file existence alone:
/// `cookies.sqlite` is Firefox; `Cookies` or `Network/Cookies` is Chromium.
pub fn family_of_dir(dir: &Path) -> Result<BrowserFamily, ProfileDirError> {
    if !dir.is_absolute() || dir.components().any(|c| c == Component::ParentDir) {
        return Err(ProfileDirError::NotAbsolute);
    }
    if !dir.is_dir() {
        return Err(ProfileDirError::Missing);
    }
    if dir.join("cookies.sqlite").is_file() {
        Ok(BrowserFamily::Firefox)
    } else if dir.join("Cookies").is_file() || dir.join("Network").join("Cookies").is_file() {
        Ok(BrowserFamily::Chromium)
    } else {
        Err(ProfileDirError::Unknown)
    }
}

/// Windows `canonicalize` gives `\\?\C:\x`; yt-dlp wants `C:\x`. UNC
/// (`\\?\UNC\...`) paths are left as they are.
fn strip_verbatim_prefix(p: &str) -> &str {
    match p.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest,
        _ => p,
    }
}

/// The session for a folder the user chose: Firefox family takes
/// `firefox`, Chromium family `chromium`, both with the absolute folder.
pub fn custom_profile(dir: &Path) -> Result<YoutubeAuth, ProfileDirError> {
    let browser = match family_of_dir(dir)? {
        BrowserFamily::Firefox => "firefox",
        BrowserFamily::Chromium => "chromium",
    };
    // The raw input passed the rules above; from here on the resolved
    // folder is used. A name that is not valid UTF-8 cannot be handed to
    // yt-dlp without corruption.
    let real = std::fs::canonicalize(dir).map_err(|_| ProfileDirError::Missing)?;
    let text = real.to_str().ok_or(ProfileDirError::Unknown)?;
    let text = strip_verbatim_prefix(text);
    if !crate::source::auth::safe_profile(text) {
        return Err(ProfileDirError::BadChars);
    }
    Ok(YoutubeAuth::Browser {
        browser: browser.into(),
        profile: Some(text.to_string()),
        label: crate::messages::custom_folder_label().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, test_lock};

    #[test]
    fn custom_profile_family_detection() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("cookies.sqlite"), b"").unwrap();
        assert_eq!(family_of_dir(d.path()), Ok(BrowserFamily::Firefox));
        let c = tempfile::tempdir().unwrap();
        std::fs::create_dir(c.path().join("Network")).unwrap();
        std::fs::write(c.path().join("Network/Cookies"), b"").unwrap();
        assert_eq!(family_of_dir(c.path()), Ok(BrowserFamily::Chromium));
        let c2 = tempfile::tempdir().unwrap();
        std::fs::write(c2.path().join("Cookies"), b"").unwrap();
        assert_eq!(family_of_dir(c2.path()), Ok(BrowserFamily::Chromium));
        assert_eq!(
            family_of_dir(Path::new("rel/dir")),
            Err(ProfileDirError::NotAbsolute)
        );
        assert_eq!(
            family_of_dir(&d.path().join("../x")),
            Err(ProfileDirError::NotAbsolute)
        );
        assert_eq!(
            family_of_dir(&d.path().join("nope")),
            Err(ProfileDirError::Missing)
        );
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(family_of_dir(empty.path()), Err(ProfileDirError::Unknown));
        // A folder named like a store is not one.
        let tricky = tempfile::tempdir().unwrap();
        std::fs::create_dir(tricky.path().join("Cookies")).unwrap();
        assert_eq!(family_of_dir(tricky.path()), Err(ProfileDirError::Unknown));
    }

    #[test]
    fn custom_profile_builds_the_session() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("cookies.sqlite"), b"").unwrap();
        let a = custom_profile(d.path()).unwrap();
        assert_eq!(
            a,
            YoutubeAuth::Browser {
                browser: "firefox".into(),
                profile: Some(
                    std::fs::canonicalize(d.path())
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .into()
                ),
                label: crate::messages::custom_folder_label().into(),
            }
        );
        assert!(a.validate().is_ok());
        let c = tempfile::tempdir().unwrap();
        std::fs::write(c.path().join("Cookies"), b"").unwrap();
        match custom_profile(c.path()).unwrap() {
            YoutubeAuth::Browser { browser, .. } => assert_eq!(browser, "chromium"),
            other => panic!("{other:?}"),
        }
        assert!(custom_profile(Path::new("x")).is_err());
        assert_eq!(strip_verbatim_prefix(r"\\?\C:\x"), r"C:\x");
        assert_eq!(strip_verbatim_prefix(r"\\?\UNC\h\s"), r"\\?\UNC\h\s");
    }

    #[test]
    fn custom_profile_rejects_bad_chars() {
        let base = tempfile::tempdir().unwrap();
        let real = base.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("cookies.sqlite"), b"").unwrap();
        let comma = base.path().join("a,b");
        std::fs::create_dir(&comma).unwrap();
        std::fs::write(comma.join("cookies.sqlite"), b"").unwrap();
        assert_eq!(custom_profile(&comma), Err(ProfileDirError::BadChars));
    }

    #[cfg(unix)]
    #[test]
    fn custom_profile_resolves_symlinks() {
        let base = tempfile::tempdir().unwrap();
        let real = base.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("cookies.sqlite"), b"").unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        match custom_profile(&link).unwrap() {
            YoutubeAuth::Browser { profile, .. } => assert_eq!(
                profile.as_deref(),
                std::fs::canonicalize(&real).unwrap().to_str()
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn labels_and_errors_carry_no_paths() {
        for lang in [Lang::Tr, Lang::En] {
            let _g = test_lock(lang);
            for e in [
                ProfileDirError::NotAbsolute,
                ProfileDirError::Missing,
                ProfileDirError::Unknown,
                ProfileDirError::BadChars,
            ] {
                for t in [e.message().to_string(), e.to_string()] {
                    assert!(!t.contains(['/', '\\']), "{t}");
                }
            }
            assert!(!crate::messages::custom_folder_label().contains(['/', '\\']));
        }
    }
}
