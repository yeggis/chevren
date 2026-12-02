//! Finds the browser profiles a YouTube session can be taken from.
//!
//! Only `profiles.ini` (Firefox family) and `Local State` (Chromium family)
//! are read; cookie databases are never opened. Profile paths stay inside
//! [`YoutubeAuth`] and never reach a label, a log or an error text.

use std::path::Path;

use super::auth::YoutubeAuth;

#[cfg(target_os = "linux")]
mod linux;

/// One selectable browser session. `label` is what the UI shows
/// (e.g. `"Zen · Default (release)"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserProfile {
    pub label: String,
    pub auth: YoutubeAuth,
}

/// Installed browser profiles, in the order Zen, Firefox, LibreWolf,
/// Chromium, Chrome, Brave, Vivaldi; each browser's default profile first.
#[cfg(target_os = "linux")]
pub fn discover(home: &Path) -> Vec<BrowserProfile> {
    linux::discover(home)
}

/// Without profile discovery on this OS: yt-dlp's own default profile of each
/// browser.
#[cfg(not(target_os = "linux"))]
pub fn discover(_home: &Path) -> Vec<BrowserProfile> {
    [
        ("firefox", "Firefox"),
        ("chrome", "Chrome"),
        ("edge", "Edge"),
        ("brave", "Brave"),
    ]
    .into_iter()
    .map(|(browser, name)| BrowserProfile {
        label: name.into(),
        auth: YoutubeAuth::Browser {
            browser: browser.into(),
            profile: None,
            label: name.into(),
        },
    })
    .collect()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;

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
