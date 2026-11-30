//! Live subtitle adjustments (height, size), kept in their own file beside
//! `config.toml` so the hand-written config is never rewritten. A future GUI
//! writes this same file; it is merged over the `[subtitle]` style at load.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::SubtitleStyle;

/// File name beside `config.toml`.
pub const FILE_NAME: &str = "subtitle-overrides.toml";

/// Subtitle height (distance from the video edge, 720-px space) bounds.
pub const MARGIN_MAX: u32 = 300;
/// Subtitle size bounds (720-px space).
pub const FONT_SIZE_MIN: f32 = 12.0;
pub const FONT_SIZE_MAX: f32 = 120.0;

/// Values the user changed while watching (or in a GUI). `None` = follow
/// the config.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SubtitleOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f32>,
}

impl SubtitleOverrides {
    /// The overrides file that sits beside `config_path`.
    pub fn path_beside(config_path: &Path) -> PathBuf {
        config_path.with_file_name(FILE_NAME)
    }

    /// Reads the file. A missing file is "no overrides"; a broken one is an
    /// error the caller may report and ignore.
    pub fn load(path: &Path) -> Result<SubtitleOverrides, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(SubtitleOverrides::default());
            }
            Err(e) => return Err(e.to_string()),
        };
        toml::from_str(&text).map_err(|e| e.to_string())
    }

    /// Writes the file atomically (temp file in the same directory, then
    /// rename), so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Merges the overrides over `style` (clamped to sane bounds).
    pub fn apply(&self, style: &mut SubtitleStyle) {
        if let Some(m) = self.margin {
            style.margin = m.min(MARGIN_MAX);
        }
        if let Some(f) = self.font_size.filter(|f| f.is_finite()) {
            style.font_size = f.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
        }
    }
}

/// `style` with the overrides file beside `config_path` merged in. A broken
/// file is reported on stderr and ignored.
pub fn merged_style(config_path: &Path, mut style: SubtitleStyle) -> SubtitleStyle {
    let path = SubtitleOverrides::path_beside(config_path);
    match SubtitleOverrides::load(&path) {
        Ok(o) => o.apply(&mut style),
        Err(e) => eprintln!("{}", crate::messages::warn_overrides_unreadable(&e)),
    }
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_no_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let o = SubtitleOverrides::load(&dir.path().join(FILE_NAME)).unwrap();
        assert_eq!(o, SubtitleOverrides::default());
    }

    #[test]
    fn save_then_load_round_trips_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(FILE_NAME);
        let o = SubtitleOverrides {
            margin: Some(64),
            font_size: Some(34.0),
        };
        o.save(&path).unwrap();
        assert_eq!(SubtitleOverrides::load(&path).unwrap(), o);
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }

    #[test]
    fn only_set_fields_are_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        SubtitleOverrides {
            margin: Some(10),
            font_size: None,
        }
        .save(&path)
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("margin") && !text.contains("font_size"),
            "{text}"
        );
    }

    #[test]
    fn apply_merges_over_style_and_clamps() {
        let mut s = SubtitleStyle::default();
        let (m, f) = (s.margin, s.font_size);
        SubtitleOverrides::default().apply(&mut s);
        assert_eq!((s.margin, s.font_size), (m, f));
        SubtitleOverrides {
            margin: Some(9999),
            font_size: Some(1.0),
        }
        .apply(&mut s);
        assert_eq!((s.margin, s.font_size), (MARGIN_MAX, FONT_SIZE_MIN));
        SubtitleOverrides {
            margin: Some(50),
            font_size: Some(40.0),
        }
        .apply(&mut s);
        assert_eq!((s.margin, s.font_size), (50, 40.0));
    }

    #[test]
    fn broken_file_is_an_error_and_merged_style_keeps_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.toml");
        std::fs::write(SubtitleOverrides::path_beside(&cfg), "margin = \"x\"\n").unwrap();
        assert!(SubtitleOverrides::load(&SubtitleOverrides::path_beside(&cfg)).is_err());
        let base = SubtitleStyle::default();
        assert_eq!(merged_style(&cfg, base.clone()), base);
    }

    #[test]
    fn merged_style_reads_the_file_beside_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.toml");
        std::fs::write(SubtitleOverrides::path_beside(&cfg), "margin = 77\n").unwrap();
        assert_eq!(merged_style(&cfg, SubtitleStyle::default()).margin, 77);
    }
}
