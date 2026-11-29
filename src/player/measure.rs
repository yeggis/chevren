//! Text measurement for the glass subtitle box.
//!
//! The box has to wrap what libass draws, so the text is measured with the
//! same font file (found with fontconfig's `fc-match`). Without fontconfig or
//! the font file, widths fall back to an average-character estimate.
//! `ab_glyph` was chosen over `fontdue`: it is pure Rust, reads `.ttc`
//! collections by index (Inter's static instances live in one) and exposes
//! the advance, kerning and ascent/descent that libass sizing needs, without
//! pulling in a rasteriser we do not use.

use std::path::{Path, PathBuf};

use ab_glyph::{Font, FontVec};

/// Average glyph advance as a multiple of the font size, used without a font.
const ESTIMATE_ADVANCE: f32 = 0.55;

pub struct Measure {
    font: Option<FontVec>,
}

impl Measure {
    /// No font: widths are `chars * 0.55 * size`.
    pub fn estimate() -> Measure {
        Measure { font: None }
    }

    /// From font file bytes (`index` selects a face of a collection).
    pub fn from_bytes(data: Vec<u8>, index: u32) -> Option<Measure> {
        let font = FontVec::try_from_vec_and_index(data, index).ok()?;
        // libass sizes by ascent + descent; a degenerate font cannot be used.
        if font.ascent_unscaled() - font.descent_unscaled() <= 0.0 {
            return None;
        }
        Some(Measure { font: Some(font) })
    }

    pub fn from_file(path: &Path, index: u32) -> Option<Measure> {
        Measure::from_bytes(std::fs::read(path).ok()?, index)
    }

    /// Loads the font fontconfig picks for `query` (e.g. `Inter SemiBold`),
    /// or the estimate if fontconfig or the file is unavailable.
    pub fn load(query: &str) -> Measure {
        let out = std::process::Command::new("fc-match")
            .args(["-f", "%{file}|%{index}", query])
            .output();
        let found = match out {
            Ok(o) if o.status.success() => parse_fc_match(&String::from_utf8_lossy(&o.stdout)),
            _ => None,
        };
        found
            .and_then(|(path, index)| Measure::from_file(&path, index))
            .unwrap_or_else(Measure::estimate)
    }

    pub fn is_estimate(&self) -> bool {
        self.font.is_none()
    }

    /// Width in the same unit as `size` (px) of one line of text.
    ///
    /// libass makes `size` the height of ascent + descent, so one em is
    /// `size * units_per_em / (ascent - descent)`; working in font units
    /// avoids needing units_per_em at all.
    pub fn line_width(&self, line: &str, size: f32) -> f32 {
        let Some(font) = &self.font else {
            return line.chars().count() as f32 * ESTIMATE_ADVANCE * size;
        };
        let per_unit = size / (font.ascent_unscaled() - font.descent_unscaled());
        let mut units = 0.0;
        let mut prev = None;
        for c in line.chars() {
            let id = font.glyph_id(c);
            if let Some(p) = prev {
                units += font.kern_unscaled(p, id);
            }
            units += font.h_advance_unscaled(id);
            prev = Some(id);
        }
        units * per_unit
    }

    /// Height of one line: libass lines are exactly `size` tall.
    pub fn line_height(&self, size: f32) -> f32 {
        size
    }
}

/// Parses `fc-match -f '%{file}|%{index}'` output. The index of a variable
/// font's named instance carries flags in its high bits; only the face number
/// (low 16 bits) is used.
pub fn parse_fc_match(s: &str) -> Option<(PathBuf, u32)> {
    let (file, index) = s.trim().rsplit_once('|')?;
    if file.is_empty() {
        return None;
    }
    let index: u32 = index.trim().parse().ok()?;
    Some((PathBuf::from(file), index & 0xFFFF))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fc_match_output() {
        assert_eq!(
            parse_fc_match("/usr/share/fonts/inter/Inter.ttc|12\n"),
            Some((PathBuf::from("/usr/share/fonts/inter/Inter.ttc"), 12))
        );
        // Variable-font named instance: high bits are flags.
        assert_eq!(parse_fc_match("/a/V.ttf|131072").map(|x| x.1), Some(0));
        assert_eq!(parse_fc_match(""), None);
        assert_eq!(parse_fc_match("|0"), None);
        assert_eq!(parse_fc_match("/a/b.ttf"), None);
    }

    #[test]
    fn estimate_is_chars_times_055_times_size() {
        let m = Measure::estimate();
        assert!(m.is_estimate());
        assert!((m.line_width("ABCD", 30.0) - 4.0 * 0.55 * 30.0).abs() < 1e-4);
        assert_eq!(m.line_width("", 30.0), 0.0);
        assert_eq!(m.line_height(30.0), 30.0);
    }

    #[test]
    fn missing_font_file_gives_none() {
        assert!(Measure::from_file(Path::new("/nonexistent/font.ttf"), 0).is_none());
        assert!(Measure::from_bytes(vec![1, 2, 3], 0).is_none());
    }

    #[test]
    fn load_never_fails_and_measures_positive_widths() {
        // Real font when fontconfig finds one, the estimate otherwise.
        let m = Measure::load("sans-serif");
        let w = m.line_width("ABC", 30.0);
        assert!(w > 0.0, "{w}");
        // Wider text is wider; width scales linearly with size.
        assert!(m.line_width("ABC ABC", 30.0) > w);
        assert!((m.line_width("ABC", 60.0) - 2.0 * w).abs() < 0.01);
        // Two lines are two line heights tall.
        assert!((2.0 * m.line_height(30.0) - 60.0).abs() < 1e-4);
    }

    #[test]
    fn unknown_font_name_still_loads_something() {
        let m = Measure::load("definitely-not-a-font-xyz");
        assert!(m.line_width("Hello", 20.0) > 0.0);
    }
}
