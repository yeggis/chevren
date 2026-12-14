//! Finds the browser profiles a YouTube session can be taken from.
//!
//! Only `profiles.ini` (Firefox family) and `Local State` (Chromium family)
//! are read; cookie databases are never opened. Profile paths stay inside
//! [`YoutubeAuth`] and never reach a label, a log or an error text.

use std::path::Path;

use super::auth::YoutubeAuth;

mod family;
mod scan;

pub use family::{BrowserFamily, ProfileDirError, custom_profile, family_of_dir};
pub use scan::{
    Entry, Kind, Root, discover_entries, linux_entries, windows_roots, windows_roots_present,
};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// One selectable browser session. `label` is what the UI shows
/// (e.g. `"Zen · Default (release)"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserProfile {
    pub label: String,
    pub auth: YoutubeAuth,
    pub family: BrowserFamily,
    /// The browser's display name ("Zen").
    pub browser: String,
    /// Profiles found for this browser (0 for a hand-made entry).
    pub profile_count: usize,
    /// Proven with yt-dlp on a real machine; `false` shows a hint.
    pub tested: bool,
}

impl BrowserProfile {
    /// A hand-made entry (saved session no longer found, plain default).
    pub fn basic(label: impl Into<String>, auth: YoutubeAuth) -> Self {
        let (family, browser) = match &auth {
            YoutubeAuth::Browser { browser, label, .. } => (
                if browser == "firefox" {
                    BrowserFamily::Firefox
                } else {
                    BrowserFamily::Chromium
                },
                if label.is_empty() { browser } else { label }.clone(),
            ),
            _ => (BrowserFamily::Chromium, String::new()),
        };
        Self {
            label: label.into(),
            auth,
            family,
            browser,
            profile_count: 0,
            tested: false,
        }
    }
}

/// Installed browser profiles; each browser's default profile first.
#[cfg(target_os = "linux")]
pub fn discover(home: &Path) -> Vec<BrowserProfile> {
    linux::discover(home)
}

#[cfg(windows)]
pub fn discover(_home: &Path) -> Vec<BrowserProfile> {
    windows::discover()
}

/// Without profile discovery on this OS: yt-dlp's own default profile of each
/// browser.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn discover(_home: &Path) -> Vec<BrowserProfile> {
    [
        ("firefox", "Firefox"),
        ("chrome", "Chrome"),
        ("edge", "Edge"),
        ("brave", "Brave"),
    ]
    .into_iter()
    .map(|(browser, name)| {
        BrowserProfile::basic(
            name,
            YoutubeAuth::Browser {
                browser: browser.into(),
                profile: None,
                label: name.into(),
            },
        )
    })
    .collect()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;

    /// Fixed `~/.config` so the tests do not depend on the real environment.
    fn discover(home: &Path) -> Vec<BrowserProfile> {
        linux::discover_with(home, None)
    }

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    fn firefox_auth(a: &YoutubeAuth) -> (&str, &str) {
        match a {
            YoutubeAuth::Browser {
                browser,
                profile: Some(p),
                label,
            } => {
                assert_eq!(browser, "firefox");
                (p.as_str(), label.as_str())
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn finds_zen_profiles_default_first() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".config/zen");
        fs::create_dir_all(root.join("aaa.Default (alpha)")).unwrap();
        fs::create_dir_all(root.join("bbb.Default (release)")).unwrap();
        write(
            &root.join("profiles.ini"),
            "[Profile0]\nName=Default (alpha)\nIsRelative=1\nPath=aaa.Default (alpha)\n\n\
             [Profile1]\nName=Default (release)\nIsRelative=1\nPath=bbb.Default (release)\nDefault=1\n\n\
             [Install123]\nDefault=bbb.Default (release)\nLocked=1\n",
        );
        let found = discover(home.path());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].label, "Zen · Default (release)");
        assert_eq!(found[1].label, "Zen · Default (alpha)");
        let (p, l) = firefox_auth(&found[0].auth);
        assert_eq!(p, root.join("bbb.Default (release)").to_str().unwrap());
        assert_eq!(l, "Zen");
        assert!(!found[0].label.contains(home.path().to_str().unwrap()));
    }

    #[test]
    fn install_section_beats_profile_default_flag() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".mozilla/firefox");
        fs::create_dir_all(root.join("a")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        write(
            &root.join("profiles.ini"),
            "[Profile0]\nName=one\nIsRelative=1\nPath=a\nDefault=1\n\n\
             [Profile1]\nName=two\nIsRelative=1\nPath=b\n\n\
             [InstallABC]\nDefault=b\n",
        );
        let found = discover(home.path());
        assert_eq!(found[0].label, "Firefox · two");
        assert_eq!(found[1].label, "Firefox · one");
    }

    #[test]
    fn relative_and_absolute_firefox_paths() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".librewolf");
        let abs = home.path().join("elsewhere/prof");
        fs::create_dir_all(root.join("rel")).unwrap();
        fs::create_dir_all(&abs).unwrap();
        write(
            &root.join("profiles.ini"),
            &format!(
                "[Profile0]\nName=rel\nIsRelative=1\nPath=rel\n\n\
                 [Profile1]\nName=abs\nIsRelative=0\nPath={}\n\n\
                 [Profile2]\nName=gone\nIsRelative=1\nPath=missing\n",
                abs.display()
            ),
        );
        let found = discover(home.path());
        assert_eq!(found.len(), 2, "missing folder is skipped");
        let paths: Vec<&str> = found.iter().map(|b| firefox_auth(&b.auth).0).collect();
        assert!(paths.contains(&root.join("rel").to_str().unwrap()));
        assert!(paths.contains(&abs.to_str().unwrap()));
        assert!(found.iter().all(|b| b.label.starts_with("LibreWolf · ")));
    }

    #[test]
    fn chromium_local_state_names() {
        let home = tempfile::tempdir().unwrap();
        write(
            &home
                .path()
                .join(".config/BraveSoftware/Brave-Browser/Local State"),
            r#"{"profile":{"info_cache":{"Profile 2":{"name":"İş"},"Default":{"name":"Kişi 1"}}}}"#,
        );
        write(
            &home.path().join(".config/google-chrome/Local State"),
            r#"{"profile":{"info_cache":{"Default":{"name":"Ben"}}}}"#,
        );
        let found = discover(home.path());
        let labels: Vec<&str> = found.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Chrome · Ben", "Brave · Kişi 1", "Brave · İş"]);
        assert_eq!(
            found[1].auth,
            YoutubeAuth::Browser {
                browser: "brave".into(),
                profile: Some("Default".into()),
                label: "Brave".into(),
            }
        );
    }

    #[test]
    fn broken_files_are_skipped() {
        let home = tempfile::tempdir().unwrap();
        write(
            &home.path().join(".config/zen/profiles.ini"),
            "\u{0}\u{1}garbage [[",
        );
        write(
            &home.path().join(".config/chromium/Local State"),
            "{not json",
        );
        write(
            &home.path().join(".config/vivaldi/Local State"),
            r#"{"profile":{"info_cache":{"Default":{"name":"V"}}}}"#,
        );
        let found = discover(home.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "Vivaldi · V");
    }

    #[test]
    fn nothing_installed_is_empty() {
        let home = tempfile::tempdir().unwrap();
        assert!(discover(home.path()).is_empty());
    }

    #[test]
    fn dotdot_relative_path_is_skipped() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".config/zen");
        fs::create_dir_all(root.join("ok")).unwrap();
        write(
            &root.join("profiles.ini"),
            "[Profile0]\nName=evil\nIsRelative=1\nPath=../../..\n\n\
             [Profile1]\nName=ok\nIsRelative=1\nPath=ok\n",
        );
        let found = discover(home.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "Zen · ok");
    }

    #[test]
    fn nameless_profile_label_never_has_a_path() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".config/zen");
        fs::create_dir_all(root.join("sub/abc.Default")).unwrap();
        write(
            &root.join("profiles.ini"),
            "[Profile0]\nIsRelative=1\nPath=sub/abc.Default\n",
        );
        let found = discover(home.path());
        assert_eq!(found[0].label, "Zen · abc.Default");
    }

    #[test]
    fn chromium_unsafe_keys_are_skipped() {
        let home = tempfile::tempdir().unwrap();
        write(
            &home.path().join(".config/chromium/Local State"),
            r#"{"profile":{"info_cache":{"":{"name":"a"},"../x":{"name":"b"},"a/b":{"name":"c"},"a\\b":{"name":"d"},"..":{"name":"e"},"Default":{"name":"ok"}}}}"#,
        );
        let found = discover(home.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "Chromium · ok");
    }

    #[test]
    fn flatpak_and_snap_roots_found() {
        let home = tempfile::tempdir().unwrap();
        let root = home
            .path()
            .join(".var/app/org.mozilla.firefox/.mozilla/firefox");
        fs::create_dir_all(root.join("x.default")).unwrap();
        write(
            &root.join("profiles.ini"),
            "[Profile0]\nName=default\nIsRelative=1\nPath=x.default\nDefault=1\n",
        );
        write(
            &home
                .path()
                .join("snap/chromium/common/chromium/Local State"),
            r#"{"profile":{"info_cache":{"Default":{"name":"Ben"}}}}"#,
        );
        let found = discover(home.path());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].label, "Firefox (Flatpak) · default");
        assert_eq!(found[1].label, "Chromium (Snap) · Ben");
        assert_eq!(found[1].family, BrowserFamily::Chromium);
        // A sandboxed root cannot be found by yt-dlp from a folder name.
        let snap_dir = home.path().join("snap/chromium/common/chromium/Default");
        match &found[1].auth {
            YoutubeAuth::Browser {
                browser, profile, ..
            } => {
                assert_eq!(browser, "chromium");
                assert_eq!(profile.as_deref(), snap_dir.to_str());
            }
            other => panic!("{other:?}"),
        }
        assert!(found[1].auth.validate().is_ok());
    }

    #[test]
    fn firefox_forks_and_flatpak_only_browsers() {
        let home = tempfile::tempdir().unwrap();
        for (root, name) in [
            (".floorp", "a"),
            (".waterfox", "b"),
            (".var/app/net.mullvad.MullvadBrowser/.mullvad-browser", "c"),
        ] {
            let r = home.path().join(root);
            fs::create_dir_all(r.join(name)).unwrap();
            write(
                &r.join("profiles.ini"),
                &format!("[Profile0]\nName={name}\nIsRelative=1\nPath={name}\nDefault=1\n"),
            );
        }
        let found = discover(home.path());
        let labels: Vec<&str> = found.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Floorp · a",
                "Waterfox · b",
                "Mullvad Browser (Flatpak) · c"
            ]
        );
        assert!(found.iter().all(|b| b.family == BrowserFamily::Firefox));
        assert!(found.iter().all(|b| b.profile_count == 1 && !b.tested));
    }

    #[test]
    fn chromium_forks_use_absolute_profiles() {
        let home = tempfile::tempdir().unwrap();
        let state = r#"{"profile":{"info_cache":{"Default":{"name":"P"}}}}"#;
        write(
            &home.path().join(".config/net.imput.helium/Local State"),
            state,
        );
        write(&home.path().join(".config/thorium/Local State"), state);
        write(
            &home
                .path()
                .join(".config/BraveSoftware/Brave-Origin/Local State"),
            state,
        );
        let found = discover(home.path());
        let names: Vec<&str> = found.iter().map(|b| b.browser.as_str()).collect();
        assert_eq!(names, ["Brave Origin", "Helium", "Thorium"]);
        for b in &found {
            match &b.auth {
                YoutubeAuth::Browser {
                    browser, profile, ..
                } => {
                    assert!(["brave", "chromium"].contains(&browser.as_str()));
                    assert!(Path::new(profile.as_deref().unwrap()).is_absolute());
                }
                other => panic!("{other:?}"),
            }
            assert!(b.auth.validate().is_ok());
        }
    }

    #[test]
    fn xdg_config_home_is_honoured() {
        let home = tempfile::tempdir().unwrap();
        let xdg = tempfile::tempdir().unwrap();
        let state = r#"{"profile":{"info_cache":{"Default":{"name":"X"}}}}"#;
        write(&xdg.path().join("chromium/Local State"), state);
        write(&home.path().join(".config/vivaldi/Local State"), state);
        let found = linux::discover_with(home.path(), Some(xdg.path().into()));
        let labels: Vec<&str> = found.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, ["Chromium · X"]);
        // Relative or missing: back to ~/.config.
        for v in [Some("rel".into()), None] {
            let found = linux::discover_with(home.path(), v);
            assert_eq!(found[0].label, "Vivaldi · X");
        }
    }

    #[test]
    fn unsafe_absolute_firefox_paths_are_not_listed() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".librewolf");
        let comma = home.path().join("a,b");
        let colons = home.path().join("a::b");
        let ok = home.path().join("fine");
        for d in [&comma, &colons, &ok] {
            fs::create_dir_all(d).unwrap();
        }
        write(
            &root.join("profiles.ini"),
            &format!(
                "[Profile0]\nName=c\nIsRelative=0\nPath={}\n\n[Profile1]\nName=d\nIsRelative=0\nPath={}\n\n[Profile2]\nName=ok\nIsRelative=0\nPath={}\n",
                comma.display(),
                colons.display(),
                ok.display()
            ),
        );
        let found = discover(home.path());
        assert_eq!(found.len(), 1);
        assert!(found[0].auth.validate().is_ok());
    }

    #[test]
    fn opera_is_one_profile_without_argument() {
        let home = tempfile::tempdir().unwrap();
        write(&home.path().join(".config/opera/Cookies"), "");
        let found = discover(home.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "Opera");
        assert_eq!(
            found[0].auth,
            YoutubeAuth::Browser {
                browser: "opera".into(),
                profile: None,
                label: "Opera".into(),
            }
        );
    }

    #[test]
    fn discovered_labels_carry_no_paths() {
        let home = tempfile::tempdir().unwrap();
        write(
            &home
                .path()
                .join("snap/chromium/common/chromium/Local State"),
            r#"{"profile":{"info_cache":{"Default":{"name":"Ben"}}}}"#,
        );
        write(&home.path().join(".config/opera/Cookies"), "");
        for b in discover(home.path()) {
            assert!(!b.label.contains(['/', '\\']), "{}", b.label);
            assert!(!b.browser.contains(['/', '\\']));
            assert!(!b.auth.log_label().contains(home.path().to_str().unwrap()));
        }
    }

    #[test]
    fn oversized_files_are_skipped() {
        let home = tempfile::tempdir().unwrap();
        let big = format!(
            "{}{}",
            " ".repeat(2 * 1024 * 1024),
            r#"{"profile":{"info_cache":{"Default":{"name":"x"}}}}"#
        );
        write(&home.path().join(".config/chromium/Local State"), &big);
        assert!(discover(home.path()).is_empty());
    }
}
