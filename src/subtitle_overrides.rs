//! Live subtitle adjustments (height, size, box), kept in their own file beside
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
    /// Opacity of the subtitle box, 0 (none) to 1 (solid).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_opacity: Option<f32>,
}

impl SubtitleOverrides {
    /// The overrides file that sits beside `config_path`.
    pub fn path_beside(config_path: &Path) -> PathBuf {
        config_path.with_file_name(FILE_NAME)
    }

    /// Reads the file. A missing file is "no overrides"; a file that is not
    /// valid TOML is an error the caller may report and ignore. A field with
    /// a bad value (wrong type, negative, out of range) is dropped alone.
    pub fn load(path: &Path) -> Result<SubtitleOverrides, String> {
        match read_table(path)? {
            None => Ok(SubtitleOverrides::default()),
            Some(t) => Ok(SubtitleOverrides {
                margin: t
                    .get("margin")
                    .and_then(toml::Value::as_integer)
                    .and_then(|m| u32::try_from(m).ok()),
                font_size: t.get("font_size").and_then(|v| {
                    v.as_float()
                        .or_else(|| v.as_integer().map(|i| i as f64))
                        .map(|f| f as f32)
                        .filter(|f| f.is_finite())
                }),
                box_opacity: t
                    .get("box_opacity")
                    .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
                    .map(|f| f as f32)
                    .filter(|f| (0.0..=1.0).contains(f)),
            }),
        }
    }

    /// Writes the set fields into the file, keeping every other key in it
    /// (a GUI's, or hand-written). The file is re-read first, so edits made
    /// since this program loaded it survive. A file that exists but cannot
    /// be parsed is never overwritten (`Err`). The write is atomic: a unique
    /// temp file in the same directory, then rename.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut table = read_table(path)
            .map_err(std::io::Error::other)?
            .unwrap_or_default();
        if let Some(m) = self.margin {
            table.insert("margin".into(), toml::Value::Integer(i64::from(m)));
        }
        if let Some(f) = self.font_size {
            table.insert("font_size".into(), toml::Value::Float(f64::from(f)));
        }
        if let Some(o) = self.box_opacity {
            table.insert("box_opacity".into(), toml::Value::Float(f64::from(o)));
        }
        let text = toml::to_string(&table).map_err(std::io::Error::other)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_extension(format!("toml.{}.{n}.tmp", std::process::id()));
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
        if let Some(o) = self.box_opacity.filter(|o| o.is_finite()) {
            style.background_opacity = o.clamp(0.0, 1.0);
        }
    }
}

/// The file as a TOML table; `None` when it does not exist.
fn read_table(path: &Path) -> Result<Option<toml::Table>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    text.parse::<toml::Table>()
        .map(Some)
        .map_err(|e| e.to_string())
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
            ..Default::default()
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
            ..Default::default()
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
    fn box_opacity_round_trips_applies_and_ignores_bad_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let o = SubtitleOverrides {
            box_opacity: Some(0.35),
            ..Default::default()
        };
        o.save(&path).unwrap();
        assert_eq!(SubtitleOverrides::load(&path).unwrap(), o);
        let mut s = SubtitleStyle::default();
        o.apply(&mut s);
        assert_eq!(s.background_opacity, 0.35);
        std::fs::write(&path, "box_opacity = 7.0\n").unwrap();
        assert_eq!(SubtitleOverrides::load(&path).unwrap().box_opacity, None);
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
            ..Default::default()
        }
        .apply(&mut s);
        assert_eq!((s.margin, s.font_size), (MARGIN_MAX, FONT_SIZE_MIN));
        SubtitleOverrides {
            margin: Some(50),
            font_size: Some(40.0),
            ..Default::default()
        }
        .apply(&mut s);
        assert_eq!((s.margin, s.font_size), (50, 40.0));
    }

    #[test]
    fn broken_file_is_an_error_and_merged_style_keeps_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config.toml");
        std::fs::write(SubtitleOverrides::path_beside(&cfg), "margin = [oops\n").unwrap();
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

    #[test]
    fn bad_field_drops_only_that_field() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "margin = -5\nfont_size = 40\n").unwrap();
        let o = SubtitleOverrides::load(&path).unwrap();
        assert_eq!((o.margin, o.font_size), (None, Some(40.0)));
        std::fs::write(&path, "margin = 12\nfont_size = \"big\"\n").unwrap();
        let o = SubtitleOverrides::load(&path).unwrap();
        assert_eq!((o.margin, o.font_size), (Some(12), None));
    }

    #[test]
    fn save_keeps_unknown_keys_and_edits_made_since_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "margin = 12\nfuture_gui_key = \"x\"\n").unwrap();
        // The file changes after the program read it.
        std::fs::write(
            &path,
            "margin = 12\nfont_size = 50\nfuture_gui_key = \"x\"\n",
        )
        .unwrap();
        SubtitleOverrides {
            margin: Some(20),
            font_size: None,
            ..Default::default()
        }
        .save(&path)
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("future_gui_key"), "{text}");
        let o = SubtitleOverrides::load(&path).unwrap();
        assert_eq!((o.margin, o.font_size), (Some(20), Some(50.0)));
    }

    #[test]
    fn save_never_overwrites_a_file_it_cannot_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "margin = [oops\n").unwrap();
        let err = SubtitleOverrides {
            margin: Some(20),
            font_size: None,
            ..Default::default()
        }
        .save(&path);
        assert!(err.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "margin = [oops\n");
    }
}
