//! Windows: `%LOCALAPPDATA%` and `%APPDATA%` roots. Compiled only on
//! Windows; the root list itself is [`super::scan::windows_roots`], tested
//! on every OS.

use super::BrowserProfile;
use super::scan::{discover_entries, windows_roots};

pub fn discover() -> Vec<BrowserProfile> {
    let (Some(local), Some(roaming)) = (
        std::env::var_os("LOCALAPPDATA"),
        std::env::var_os("APPDATA"),
    ) else {
        return Vec::new();
    };
    discover_entries(&windows_roots(
        std::path::Path::new(&local),
        std::path::Path::new(&roaming),
    ))
}
