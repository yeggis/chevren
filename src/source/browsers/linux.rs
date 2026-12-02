//! Linux browser roots: `profiles.ini` and `Local State` only.

use std::path::{Path, PathBuf};

use super::BrowserProfile;
use crate::source::auth::YoutubeAuth;

struct Firefox {
    name: &'static str,
    roots: &'static [&'static str],
}

struct Chromium {
    name: &'static str,
    /// yt-dlp's browser name.
    ytdlp: &'static str,
    root: &'static str,
}

enum Family {
    Firefox(Firefox),
    Chromium(Chromium),
}

const BROWSERS: &[Family] = &[
    Family::Firefox(Firefox {
        name: "Zen",
        roots: &[".config/zen", ".zen"],
    }),
    Family::Firefox(Firefox {
        name: "Firefox",
        roots: &[".mozilla/firefox", ".config/mozilla/firefox"],
    }),
    Family::Firefox(Firefox {
        name: "LibreWolf",
        roots: &[".librewolf", ".config/librewolf/librewolf"],
    }),
    Family::Chromium(Chromium {
        name: "Chromium",
        ytdlp: "chromium",
        root: ".config/chromium",
    }),
    Family::Chromium(Chromium {
        name: "Chrome",
        ytdlp: "chrome",
        root: ".config/google-chrome",
    }),
    Family::Chromium(Chromium {
        name: "Brave",
        ytdlp: "brave",
        root: ".config/BraveSoftware/Brave-Browser",
    }),
    Family::Chromium(Chromium {
        name: "Vivaldi",
        ytdlp: "vivaldi",
        root: ".config/vivaldi",
    }),
];

pub fn discover(home: &Path) -> Vec<BrowserProfile> {
    let mut out: Vec<BrowserProfile> = Vec::new();
    for fam in BROWSERS {
        let found = match fam {
            Family::Firefox(f) => firefox(home, f),
            Family::Chromium(c) => chromium(home, c),
        };
        for p in found {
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

fn firefox(home: &Path, f: &Firefox) -> Vec<BrowserProfile> {
    let mut out = Vec::new();
    for root in f.roots {
        let root = home.join(root);
        let Ok(text) = read_small(&root.join("profiles.ini")).ok_or(()) else {
            continue;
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
                root.join(&p.path)
            } else {
                PathBuf::from(&p.path)
            };
            if !dir.is_absolute() || !dir.is_dir() {
                continue;
            }
            let fallback = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("Profil {}", idx + 1));
            let name = if p.name.is_empty() {
                &fallback
            } else {
                &p.name
            };
            out.push(BrowserProfile {
                label: format!("{} · {}", f.name, name),
                auth: YoutubeAuth::Browser {
                    browser: "firefox".into(),
                    profile: Some(dir.display().to_string()),
                    label: f.name.into(),
                },
            });
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

fn chromium(home: &Path, c: &Chromium) -> Vec<BrowserProfile> {
    let Ok(text) = read_small(&home.join(c.root).join("Local State")).ok_or(()) else {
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
        .map(|(dir, name)| BrowserProfile {
            label: format!("{} · {}", c.name, name),
            auth: YoutubeAuth::Browser {
                browser: c.ytdlp.into(),
                profile: Some(dir.clone()),
                label: c.name.into(),
            },
        })
        .collect()
}
