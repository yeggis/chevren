//! Windows: `%LOCALAPPDATA%` and `%APPDATA%` roots. Compiled only on
//! Windows; the root list itself is [`super::scan::windows_roots`], tested
//! on every OS.

use super::BrowserProfile;
use super::scan::{discover_entries, windows_roots_present};

pub fn discover() -> Vec<BrowserProfile> {
    let local = std::env::var_os("LOCALAPPDATA");
    let roaming = std::env::var_os("APPDATA");
    discover_entries(&windows_roots_present(local.as_deref(), roaming.as_deref()))
}
