//! Linux: native, Flatpak and Snap roots under the home folder.

use std::path::Path;

use super::BrowserProfile;
use super::scan::{discover_entries, linux_entries};

pub fn discover(home: &Path) -> Vec<BrowserProfile> {
    discover_entries(&linux_entries(home))
}
