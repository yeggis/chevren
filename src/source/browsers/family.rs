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
}

impl ProfileDirError {
    pub fn message(self) -> &'static str {
        match self {
            ProfileDirError::NotAbsolute => crate::messages::err_profile_dir_not_absolute(),
            ProfileDirError::Missing => crate::messages::err_profile_dir_missing(),
            ProfileDirError::Unknown => crate::messages::err_profile_dir_unknown(),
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

/// The session for a folder the user chose: Firefox family takes
/// `firefox`, Chromium family `chromium`, both with the absolute folder.
pub fn custom_profile(dir: &Path) -> Result<YoutubeAuth, ProfileDirError> {
    let browser = match family_of_dir(dir)? {
        BrowserFamily::Firefox => "firefox",
        BrowserFamily::Chromium => "chromium",
    };
    Ok(YoutubeAuth::Browser {
        browser: browser.into(),
        profile: Some(dir.display().to_string()),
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
                profile: Some(d.path().display().to_string()),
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
    }

    #[test]
    fn labels_and_errors_carry_no_paths() {
        for lang in [Lang::Tr, Lang::En] {
            let _g = test_lock(lang);
            for e in [
                ProfileDirError::NotAbsolute,
                ProfileDirError::Missing,
                ProfileDirError::Unknown,
            ] {
                for t in [e.message().to_string(), e.to_string()] {
                    assert!(!t.contains(['/', '\\']), "{t}");
                }
            }
            assert!(!crate::messages::custom_folder_label().contains(['/', '\\']));
        }
    }
}
