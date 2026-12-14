//! Linux: native, Flatpak and Snap roots under the home folder.

use std::path::Path;

use super::BrowserProfile;
use super::scan::{discover_entries, linux_entries};

pub fn discover(home: &Path) -> Vec<BrowserProfile> {
    discover_with(home, std::env::var_os("XDG_CONFIG_HOME"))
}

/// `xdg` is `$XDG_CONFIG_HOME`; like yt-dlp, an empty or relative value is
/// not used (the spec says so) and `~/.config` applies.
pub fn discover_with(home: &Path, xdg: Option<std::ffi::OsString>) -> Vec<BrowserProfile> {
    let config = match xdg {
        Some(x) if Path::new(&x).is_absolute() => std::path::PathBuf::from(x),
        _ => home.join(".config"),
    };
    discover_entries(&linux_entries(home, &config))
}
