//! Colour tokens, fonts and egui visuals. Colourless: emphasis is the text
//! colour; `danger` is the single colour, for real errors only.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, Visuals,
};

use super::text;

/// Family of the icon glyphs alone.
pub const ICON_FAMILY: &str = "Icons";

const INTER_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub bg: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub text: Color32,
    pub text2: Color32,
    /// Hints and disabled text only.
    pub text3: Color32,
    pub accent: Color32,
    /// Accent container (tinted fill behind accent content).
    pub accent_c: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub danger_c: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Tokens {
    pub const fn dark() -> Tokens {
        Tokens {
            bg: rgb(0x0F1113),
            surface: rgb(0x16191C),
            raised: rgb(0x1D2125),
            hover: rgb(0x23282D),
            line: rgb(0x2A3036),
            text: rgb(0xE8ECEB),
            text2: rgb(0xA4ADAD),
            text3: rgb(0x7D8787),
            accent: rgb(0xFF8A5B),
            accent_c: rgb(0x3D2016),
            on_accent: rgb(0x2A0E07),
            danger: rgb(0xF25F7A),
            danger_c: rgb(0x3A1A22),
        }
    }

    pub const fn light() -> Tokens {
        Tokens {
            bg: rgb(0xF6F7F6),
            surface: rgb(0xFFFFFF),
            raised: rgb(0xEEF1F0),
            hover: rgb(0xE4E9E7),
            line: rgb(0xD8DEDC),
            text: rgb(0x15191A),
            text2: rgb(0x4F5859),
            text3: rgb(0x6B7475),
            accent: rgb(0xC2410C),
            accent_c: rgb(0xFCE3D8),
            on_accent: rgb(0xFFFFFF),
            danger: rgb(0xB4233F),
            danger_c: rgb(0xF9DCE2),
        }
    }

    pub const fn for_mode(dark: bool) -> Tokens {
        if dark {
            Tokens::dark()
        } else {
            Tokens::light()
        }
    }

    /// Makes the window background (and the surface over it) translucent.
    /// Only `bg` and `surface` change; text and accents stay opaque.
    pub fn with_bg_alpha(mut self, a: f32) -> Tokens {
        let a = a.clamp(0.0, 1.0);
        let alpha = |c: Color32| {
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0).round() as u8)
        };
        self.bg = alpha(self.bg);
        self.surface = alpha(self.surface);
        self
    }
}

/// The window clear colour; the background comes from the token, so a
/// translucent `bg` shows the desktop through. Gamma-space and premultiplied,
/// like eframe's own default, so it matches the bg-filled panels.
pub fn clear_color(t: &Tokens) -> [f32; 4] {
    t.bg.to_normalized_gamma_f32()
}

pub fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    for (key, bytes) in [
        (text::FAMILY_REGULAR, INTER_REGULAR),
        (text::FAMILY_MEDIUM, INTER_MEDIUM),
        (text::FAMILY_SEMIBOLD, INTER_SEMIBOLD),
    ] {
        f.font_data.insert(
            key.into(),
            std::sync::Arc::new(FontData::from_static(bytes)),
        );
        // Each weight falls back to the default fonts for missing glyphs.
        let mut chain = vec![key.to_string()];
        chain.extend(f.families[&FontFamily::Proportional].iter().cloned());
        f.families.insert(FontFamily::Name(key.into()), chain);
    }
    // The body face is Inter Regular; egui's own text uses Proportional.
    f.families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, text::FAMILY_REGULAR.to_string());
    egui_phosphor::add_to_fonts(&mut f, egui_phosphor::Variant::Regular);
    f.families.insert(
        FontFamily::Name(ICON_FAMILY.into()),
        vec!["phosphor".to_string()],
    );
    f
}

/// Applies fonts, type scale and visuals. Call once at startup (and when the
/// theme changes).
pub fn install(ctx: &egui::Context, t: &Tokens, dark: bool) {
    ctx.set_fonts(fonts());
    ctx.style_mut(|s| {
        s.text_styles = text::scale().into_iter().collect();
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = 32.0;
        s.visuals = visuals(t, dark);
    });
}

fn visuals(t: &Tokens, dark: bool) -> Visuals {
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let r = CornerRadius::same(6);
    v.panel_fill = t.bg;
    v.window_fill = t.raised;
    v.extreme_bg_color = t.surface;
    v.faint_bg_color = t.surface;
    v.window_stroke = Stroke::new(1.0_f32, t.line);
    v.window_corner_radius = CornerRadius::same(12);
    v.override_text_color = Some(t.text);
    v.hyperlink_color = t.text;
    v.warn_fg_color = t.text;
    v.error_fg_color = t.danger;
    v.selection.bg_fill = t.accent_c;
    v.selection.stroke = Stroke::new(1.0_f32, t.accent);
    let w = &mut v.widgets;
    for (wv, fill) in [
        (&mut w.noninteractive, t.bg),
        (&mut w.inactive, t.surface),
        (&mut w.hovered, t.hover),
        (&mut w.active, t.line),
        (&mut w.open, t.hover),
    ] {
        wv.bg_fill = fill;
        wv.weak_bg_fill = fill;
        wv.bg_stroke = Stroke::new(1.0_f32, t.line);
        wv.fg_stroke = Stroke::new(1.0_f32, t.text);
        wv.corner_radius = r;
    }
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text2);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(c: u8) -> f64 {
        let s = f64::from(c) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    fn luminance(c: Color32) -> f64 {
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }
    /// WCAG 2.x contrast ratio.
    fn contrast(a: Color32, b: Color32) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn theme_tokens_contrast() {
        for (name, t) in [("dark", Tokens::dark()), ("light", Tokens::light())] {
            for bg in [t.bg, t.surface] {
                assert!(
                    contrast(t.text, bg) >= 14.0,
                    "{name} text {}",
                    contrast(t.text, bg)
                );
                assert!(contrast(t.text2, bg) >= 4.5, "{name} text2");
                assert!(
                    contrast(t.text3, bg) >= 4.4,
                    "{name} text3 {}",
                    contrast(t.text3, bg)
                );
                assert!(contrast(t.danger, bg) >= 4.5, "{name} danger");
            }
        }
    }

    #[test]
    fn dark_tokens_are_the_design_values() {
        let t = Tokens::dark();
        assert_eq!(t.bg, Color32::from_rgb(0x0F, 0x11, 0x13));
    }

    #[test]
    fn dark_tokens_match_spec() {
        let t = Tokens::dark();
        assert_eq!(t.bg, Color32::from_rgb(0x0F, 0x11, 0x13));
        assert_eq!(t.accent, Color32::from_rgb(0xFF, 0x8A, 0x5B));
        assert_eq!(t.danger, Color32::from_rgb(0xF2, 0x5F, 0x7A));
        assert_eq!(t.accent_c, Color32::from_rgb(0x3D, 0x20, 0x16));
    }

    #[test]
    fn light_tokens_match_spec() {
        let t = Tokens::light();
        assert_eq!(t.accent, Color32::from_rgb(0xC2, 0x41, 0x0C));
        assert_eq!(t.danger_c, Color32::from_rgb(0xF9, 0xDC, 0xE2));
    }

    #[test]
    fn bg_alpha_reaches_clear_color_and_surface() {
        let t = Tokens::dark().with_bg_alpha(0.6);
        assert!((clear_color(&t)[3] - 0.6).abs() < 0.01);
        assert_eq!(t.surface.a(), 153);
        assert_eq!(t.text.a(), 255); // text never turns translucent
    }

    #[test]
    fn default_window_is_opaque() {
        let c = clear_color(&Tokens::dark());
        assert_eq!(c[3], 1.0);
        for (got, want) in c.iter().zip([0x0F_u8, 0x11, 0x13]) {
            assert!((got - f32::from(want) / 255.0).abs() < 0.01);
        }
    }

    #[test]
    fn fonts_register_all_three_weights_and_phosphor() {
        let f = fonts();
        for k in [
            text::FAMILY_REGULAR,
            text::FAMILY_MEDIUM,
            text::FAMILY_SEMIBOLD,
        ] {
            assert!(f.families.contains_key(&FontFamily::Name(k.into())), "{k}");
        }
        assert_eq!(
            f.families[&FontFamily::Proportional][0],
            text::FAMILY_REGULAR
        );
    }
}
