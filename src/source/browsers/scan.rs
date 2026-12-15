//! Browser tables and the profile scan shared by Linux and Windows.
//!
//! The tables are plain functions of a base folder so they run (and are
//! tested) on every OS; `linux.rs` / `windows.rs` only choose the table.
//! Only `profiles.ini` (Firefox family) and `Local State` (Chromium family)
//! are read; cookie databases are never opened, and no path reaches a label.

use std::path::{Path, PathBuf};

use super::BrowserProfile;
use super::family::{BrowserFamily, family_of_dir};
use crate::source::auth::YoutubeAuth;

/// Where a browser keeps its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub dir: PathBuf,
    /// `Some("Flatpak")` / `Some("Snap")` for a sandboxed install.
    pub via: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Firefox,
    Chromium {
        /// yt-dlp's browser name.
        ytdlp: &'static str,
        /// yt-dlp itself finds the native folder of this name, so a profile
        /// can be given by folder name. False for forks and sandboxed roots:
        /// the profile is then an absolute path.
        native_name: bool,
        /// One profile only (Opera): no profile argument.
        single: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: &'static str,
    pub kind: Kind,
    /// Proven with yt-dlp on a real machine. Flipped only by a live trial.
    pub tested: bool,
    pub roots: Vec<Root>,
}

fn native(dir: PathBuf) -> Root {
    Root { dir, via: None }
}

fn flatpak(home: &Path, app_id: &str, inside: &str) -> Root {
    Root {
        dir: home.join(".var/app").join(app_id).join(inside),
        via: Some("Flatpak"),
    }
}

fn snap(home: &Path, name: &str, inside: &str) -> Root {
    Root {
        dir: home.join("snap").join(name).join("common").join(inside),
        via: Some("Snap"),
    }
}

fn chromium(name: &'static str, ytdlp: &'static str, native_name: bool, roots: Vec<Root>) -> Entry {
    Entry {
        name,
        kind: Kind::Chromium {
            ytdlp,
            native_name,
            single: false,
        },
        tested: false,
        roots,
    }
}

fn firefox_entry(name: &'static str, roots: Vec<Root>) -> Entry {
    Entry {
        name,
        kind: Kind::Firefox,
        tested: false,
        roots,
    }
}

/// Linux browsers under `home` (`config_home` is `$XDG_CONFIG_HOME`, as in
/// yt-dlp, default `~/.config`), in display order. Roots: yt-dlp's
/// `cookies.py` for the named Chromium browsers; the Flathub manifests
/// (`--persist=` for the Firefox family, `$XDG_CONFIG_HOME` =
/// `~/.var/app/<id>/config` for Chromium); the browsers' own sources for
/// Helium, Thorium and Brave Origin.
pub fn linux_entries(home: &Path, config_home: &Path) -> Vec<Entry> {
    let h = |p: &str| native(home.join(p));
    let c = |p: &str| native(config_home.join(p));
    let cfg = |app: &str, inside: &str| flatpak(home, app, &format!("config/{inside}"));
    let mut opera = chromium(
        "Opera",
        "opera",
        true,
        vec![c("opera"), cfg("com.opera.Opera", "opera")],
    );
    if let Kind::Chromium { single, .. } = &mut opera.kind {
        *single = true;
    }
    vec![
        firefox_entry(
            "Zen",
            vec![
                c("zen"),
                h(".zen"),
                flatpak(home, "app.zen_browser.zen", ".zen"),
            ],
        ),
        firefox_entry(
            "Firefox",
            vec![
                h(".mozilla/firefox"),
                c("mozilla/firefox"),
                flatpak(home, "org.mozilla.firefox", ".mozilla/firefox"),
                flatpak(home, "org.mozilla.firefox", "config/mozilla/firefox"),
                snap(home, "firefox", ".mozilla/firefox"),
            ],
        ),
        firefox_entry(
            "LibreWolf",
            vec![
                h(".librewolf"),
                c("librewolf/librewolf"),
                flatpak(home, "io.gitlab.librewolf-community", ".librewolf"),
            ],
        ),
        firefox_entry(
            "Floorp",
            vec![h(".floorp"), flatpak(home, "one.ablaze.floorp", ".floorp")],
        ),
        firefox_entry(
            "Waterfox",
            vec![
                h(".waterfox"),
                flatpak(home, "net.waterfox.waterfox", ".waterfox"),
            ],
        ),
        firefox_entry(
            "Mullvad Browser",
            vec![flatpak(
                home,
                "net.mullvad.MullvadBrowser",
                ".mullvad-browser",
            )],
        ),
        chromium(
            "Chromium",
            "chromium",
            true,
            vec![
                c("chromium"),
                cfg("org.chromium.Chromium", "chromium"),
                snap(home, "chromium", "chromium"),
            ],
        ),
        chromium(
            "ungoogled-chromium",
            "chromium",
            false,
            vec![cfg(
                "io.github.ungoogled_software.ungoogled_chromium",
                "chromium",
            )],
        ),
        chromium(
            "Chrome",
            "chrome",
            true,
            vec![
                c("google-chrome"),
                cfg("com.google.Chrome", "google-chrome"),
            ],
        ),
        chromium(
            "Brave",
            "brave",
            true,
            vec![
                c("BraveSoftware/Brave-Browser"),
                cfg("com.brave.Browser", "BraveSoftware/Brave-Browser"),
            ],
        ),
        // Live trial 2026-12-14 (Linux, yt-dlp one-request probe with the
        // absolute profile folder): works.
        Entry {
            tested: true,
            ..chromium(
                "Brave Origin",
                "brave",
                false,
                vec![c("BraveSoftware/Brave-Origin")],
            )
        },
        chromium(
            "Vivaldi",
            "vivaldi",
            true,
            vec![c("vivaldi"), cfg("com.vivaldi.Vivaldi", "vivaldi")],
        ),
        chromium(
            "Edge",
            "edge",
            true,
            vec![
                c("microsoft-edge"),
                cfg("com.microsoft.Edge", "microsoft-edge"),
            ],
        ),
        opera,
        chromium("Helium", "chromium", false, vec![c("net.imput.helium")]),
        chromium("Thorium", "chromium", false, vec![c("thorium")]),
    ]
}

/// Windows browsers from `%LOCALAPPDATA%` and `%APPDATA%`. Pure, so it is
/// tested on every OS. Chromium roots: yt-dlp's `cookies.py`; Firefox
/// family: the browsers' default `%APPDATA%` folders.
pub fn windows_roots(local: &Path, roaming: &Path) -> Vec<Entry> {
    windows_entries(Some(local), Some(roaming))
}

/// Same, from the raw environment values: each folder is scanned on its own
/// when the other variable is missing or empty.
pub fn windows_roots_present(
    local: Option<&std::ffi::OsStr>,
    roaming: Option<&std::ffi::OsStr>,
) -> Vec<Entry> {
    fn some(v: Option<&std::ffi::OsStr>) -> Option<&Path> {
        v.filter(|v| !v.is_empty()).map(Path::new)
    }
    windows_entries(some(local), some(roaming))
}

fn windows_entries(local: Option<&Path>, roaming: Option<&Path>) -> Vec<Entry> {
    let l = |p: &str| local.map(|b| vec![native(b.join(p))]);
    let r = |p: &str| roaming.map(|b| vec![native(b.join(p))]);
    let mut opera =
        r("Opera Software/Opera Stable").map(|roots| chromium("Opera", "opera", true, roots));
    if let Some(Entry {
        kind: Kind::Chromium { single, .. },
        ..
    }) = &mut opera
    {
        *single = true;
    }
    [
        r("zen").map(|x| firefox_entry("Zen", x)),
        r("Mozilla/Firefox").map(|x| firefox_entry("Firefox", x)),
        r("librewolf").map(|x| firefox_entry("LibreWolf", x)),
        l("Chromium/User Data").map(|x| chromium("Chromium", "chromium", true, x)),
        l("Google/Chrome/User Data").map(|x| chromium("Chrome", "chrome", true, x)),
        l("BraveSoftware/Brave-Browser/User Data").map(|x| chromium("Brave", "brave", true, x)),
        l("Vivaldi/User Data").map(|x| chromium("Vivaldi", "vivaldi", true, x)),
        l("Microsoft/Edge/User Data").map(|x| chromium("Edge", "edge", true, x)),
        opera,
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Profiles of every entry; each browser's default profile first, a profile
/// found twice (same session) listed once.
pub fn discover_entries(entries: &[Entry]) -> Vec<BrowserProfile> {
    let mut out: Vec<BrowserProfile> = Vec::new();
    for e in entries {
        let mut found: Vec<BrowserProfile> = Vec::new();
        for root in &e.roots {
            let list = match e.kind {
                Kind::Firefox => firefox(e, root),
                Kind::Chromium { .. } => chromium_root(e, root),
            };
            for p in list {
                if !found.iter().any(|o| o.auth == p.auth) {
                    found.push(p);
                }
            }
        }
        let n = found.len();
        for mut p in found {
            p.profile_count = n;
            if !out.iter().any(|o| o.auth == p.auth) {
                out.push(p);
            }
        }
    }
    out
}

#[derive(Default)]
struct IniProfile {
    name: String,
    path: String,
    relative: bool,
    default_flag: bool,
}

/// Profiles of one `profiles.ini`: (profile, is the install default).
fn parse_profiles_ini(text: &str) -> Vec<(IniProfile, bool)> {
    let mut profiles: Vec<IniProfile> = Vec::new();
    let mut install_defaults: Vec<String> = Vec::new();
    #[derive(PartialEq)]
    enum Sec {
        None,
        Profile,
        Install,
        Other,
    }
    let mut sec = Sec::None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(h) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sec = if h.starts_with("Profile") {
                profiles.push(IniProfile {
                    relative: true,
                    ..Default::default()
                });
                Sec::Profile
            } else if h.starts_with("Install") {
                Sec::Install
            } else {
                Sec::Other
            };
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match (&sec, k.trim()) {
            (Sec::Profile, "Name") => profiles.last_mut().unwrap().name = v.trim().into(),
            (Sec::Profile, "Path") => profiles.last_mut().unwrap().path = v.trim().into(),
            (Sec::Profile, "IsRelative") => profiles.last_mut().unwrap().relative = v.trim() != "0",
            (Sec::Profile, "Default") => {
                profiles.last_mut().unwrap().default_flag = v.trim() == "1"
            }
            (Sec::Install, "Default") => install_defaults.push(v.trim().into()),
            _ => {}
        }
    }
    let has_install = !install_defaults.is_empty();
    profiles
        .into_iter()
        .map(|p| {
            let is_default = if has_install {
                install_defaults.contains(&p.path)
            } else {
                p.default_flag
            };
            (p, is_default)
        })
        .collect()
}

/// Reads a text file of at most 1 MiB; larger or unreadable files give `None`.
fn read_small(path: &Path) -> Option<String> {
    use std::io::Read;
    const MAX: u64 = 1024 * 1024;
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX {
        return None;
    }
    let mut text = String::new();
    file.take(MAX + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX).then_some(text)
}

fn label(e: &Entry, root: &Root, profile: &str) -> String {
    match root.via {
        Some(via) => format!("{} ({via}) · {profile}", e.name),
        None => format!("{} · {profile}", e.name),
    }
}

fn firefox(e: &Entry, root: &Root) -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    let Some(text) = read_small(&root.dir.join("profiles.ini")) else {
        return out;
    };
    let mut list = parse_profiles_ini(&text);
    // Stable: the default profile first, the rest keep file order.
    list.sort_by_key(|(_, d)| !*d);
    for (idx, (p, _)) in list.into_iter().enumerate() {
        if p.path.is_empty() {
            continue;
        }
        if p.relative
            && Path::new(&p.path)
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            continue;
        }
        let dir: PathBuf = if p.relative {
            root.dir.join(&p.path)
        } else {
            PathBuf::from(&p.path)
        };
        if !dir.is_absolute()
            || !dir.is_dir()
            || !dir.to_str().is_some_and(crate::source::auth::safe_profile)
        {
            continue;
        }
        let fallback = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| crate::messages::profile_n(idx + 1));
        let name = if p.name.is_empty() {
            &fallback
        } else {
            &p.name
        };
        out.push(BrowserProfile {
            label: label(e, root, name),
            auth: YoutubeAuth::Browser {
                browser: "firefox".into(),
                profile: Some(dir.display().to_string()),
                label: e.name.into(),
            },
            family: BrowserFamily::Firefox,
            browser: e.name.into(),
            profile_count: 0,
            tested: e.tested,
        });
    }
    out
}

fn chromium_root(e: &Entry, root: &Root) -> Vec<BrowserProfile> {
    let Kind::Chromium {
        ytdlp,
        native_name,
        single,
    } = e.kind
    else {
        return Vec::new();
    };
    let by_name = native_name && root.via.is_none();
    let make = |profile: Option<String>, label: String| BrowserProfile {
        label,
        auth: YoutubeAuth::Browser {
            browser: ytdlp.into(),
            profile,
            label: e.name.into(),
        },
        family: BrowserFamily::Chromium,
        browser: e.name.into(),
        profile_count: 0,
        tested: e.tested,
    };
    if single {
        // Opera has no profiles: the folder itself holds the session.
        if family_of_dir(&root.dir) != Ok(BrowserFamily::Chromium) {
            return Vec::new();
        }
        let profile = (!by_name).then(|| root.dir.display().to_string());
        return vec![make(profile, label_plain(e, root))];
    }
    let Some(text) = read_small(&root.dir.join("Local State")) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(cache) = json
        .pointer("/profile/info_cache")
        .and_then(|v| v.as_object())
    else {
        return Vec::new();
    };
    let mut dirs: Vec<(&String, &str)> = cache
        .iter()
        .filter(|(dir, _)| !(dir.is_empty() || dir.contains(['/', '\\']) || dir.contains("..")))
        .map(|(dir, v)| (dir, v.get("name").and_then(|n| n.as_str()).unwrap_or(dir)))
        .collect();
    dirs.sort_by(|a, b| (a.0 != "Default", a.0).cmp(&(b.0 != "Default", b.0)));
    dirs.into_iter()
        .map(|(dir, name)| {
            let profile = if by_name {
                dir.clone()
            } else {
                root.dir.join(dir).display().to_string()
            };
            make(Some(profile), label(e, root, name))
        })
        .collect()
}

fn label_plain(e: &Entry, root: &Root) -> String {
    match root.via {
        Some(via) => format!("{} ({via})", e.name),
        None => e.name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_roots_list() {
        let (l, r) = (Path::new("C:/L"), Path::new("C:/R"));
        let list = windows_roots(l, r);
        let dir = |name: &str| {
            let e = list.iter().find(|e| e.name == name).unwrap_or_else(|| {
                panic!("missing {name}");
            });
            assert_eq!(e.roots.len(), 1);
            assert!(!e.tested, "{name}");
            e.roots[0].dir.clone()
        };
        assert_eq!(dir("Edge"), l.join("Microsoft/Edge/User Data"));
        assert_eq!(dir("Chrome"), l.join("Google/Chrome/User Data"));
        assert_eq!(
            dir("Brave"),
            l.join("BraveSoftware/Brave-Browser/User Data")
        );
        assert_eq!(dir("Vivaldi"), l.join("Vivaldi/User Data"));
        assert_eq!(dir("Firefox"), r.join("Mozilla/Firefox"));
        assert_eq!(dir("Zen"), r.join("zen"));
        assert_eq!(dir("LibreWolf"), r.join("librewolf"));
        assert_eq!(dir("Opera"), r.join("Opera Software/Opera Stable"));
        // Everything yt-dlp's own Windows table knows is covered.
        assert_eq!(dir("Chromium"), l.join("Chromium/User Data"));
    }

    #[test]
    fn windows_roots_scan_each_folder_alone() {
        use std::ffi::OsStr;
        let only_local = windows_roots_present(Some(OsStr::new("C:/L")), None);
        assert!(only_local.iter().any(|e| e.name == "Edge"));
        assert!(only_local.iter().all(|e| e.name != "Firefox"));
        let only_roaming = windows_roots_present(Some(OsStr::new("")), Some(OsStr::new("C:/R")));
        assert!(only_roaming.iter().any(|e| e.name == "Firefox"));
        assert!(only_roaming.iter().all(|e| e.name != "Edge"));
        assert!(windows_roots_present(None, None).is_empty());
    }

    #[test]
    fn ytdlp_names_are_known_and_forks_use_absolute_profiles() {
        for e in linux_entries(Path::new("/h"), Path::new("/h/.config"))
            .into_iter()
            .chain(windows_roots(Path::new("L"), Path::new("R")))
        {
            if let Kind::Chromium { ytdlp, .. } = e.kind {
                assert!(crate::source::auth::BROWSERS.contains(&ytdlp), "{}", e.name);
            }
            // Only a live trial sets this flag; Brave Origin was tried on a real
            // Linux machine (Helium and Thorium were not installed there).
            assert_eq!(
                e.tested,
                e.name == "Brave Origin",
                "{}: only a live trial sets this",
                e.name
            );
            assert!(!e.roots.is_empty());
        }
    }
}
