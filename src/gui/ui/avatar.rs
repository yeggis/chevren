//! Channel avatar: photo, or a coloured circle with the initial.

use eframe::egui::{self, Align2, Color32, Image, Response, Sense, TextureHandle, Ui, vec2};

use super::semibold;
use crate::gui::theme::Tokens;

/// Six muted tones that read well under a white initial in both themes.
pub const TONES: [Color32; 6] = [
    Color32::from_rgb(0x4F, 0x6D, 0x8F),
    Color32::from_rgb(0x5C, 0x7F, 0x6A),
    Color32::from_rgb(0x8A, 0x62, 0x7E),
    Color32::from_rgb(0x9A, 0x6B, 0x4A),
    Color32::from_rgb(0x6A, 0x62, 0x93),
    Color32::from_rgb(0x4B, 0x82, 0x86),
];

/// First letter, upper-cased with the Turkish rule (i→İ, ı→I); "?" if empty.
pub fn avatar_initial(name: &str) -> String {
    match name.trim().chars().next() {
        None => "?".to_string(),
        Some('i') => "İ".to_string(),
        Some('ı') => "I".to_string(),
        Some(c) => c.to_uppercase().collect(),
    }
}

/// FNV-1a: stable across runs and platforms.
fn fnv(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

pub fn tone(name: &str) -> Color32 {
    TONES[(fnv(name) as usize) % TONES.len()]
}

pub fn avatar(
    ui: &mut Ui,
    _t: &Tokens,
    name: &str,
    texture: Option<&TextureHandle>,
    size: f32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    match texture {
        Some(tex) => {
            Image::new(tex)
                .fit_to_exact_size(vec2(size, size))
                .corner_radius(egui::CornerRadius::same((size / 2.0) as u8))
                .paint_at(ui, rect);
        }
        None => {
            let p = ui.painter();
            p.circle_filled(rect.center(), size / 2.0, tone(name));
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                avatar_initial(name),
                semibold((size * 0.45).max(13.0)),
                Color32::WHITE,
            );
        }
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_initial_is_first_letter_uppercase_turkish() {
        assert_eq!(avatar_initial("ıstanbul kanalı"), "I");
        assert_eq!(avatar_initial("ilber"), "İ");
        assert_eq!(avatar_initial(""), "?");
    }

    #[test]
    fn tone_is_stable_and_from_the_list() {
        assert_eq!(tone("Fireship"), tone("Fireship"));
        assert!(TONES.contains(&tone("Veritasium")));
    }
}
