//! Interface texts (Turkish, fixed) and the type scale. The word "motor" does
//! not appear in the interface: model, bağlantı, çevrilen metin, çeviri.

use eframe::egui::{FontFamily, FontId, RichText, TextStyle};

/// Family names of the three embedded Inter weights.
pub const FAMILY_REGULAR: &str = "Inter";
pub const FAMILY_MEDIUM: &str = "Inter-Medium";
pub const FAMILY_SEMIBOLD: &str = "Inter-SemiBold";

/// Smallest size used anywhere (egui draws without hinting; smaller grey text blurs).
pub const MIN_SIZE: f32 = 13.0;

pub fn title_style() -> TextStyle {
    TextStyle::Name("Title".into())
}
pub fn section_style() -> TextStyle {
    TextStyle::Name("Section".into())
}
pub fn label_style() -> TextStyle {
    TextStyle::Name("Label".into())
}

/// The type scale: (style, size, family). Title 22/600, Section 15/600,
/// Body 14/400, Label 13/500, Small 13/400.
pub fn scale() -> Vec<(TextStyle, FontId)> {
    let fam = |n: &str| FontFamily::Name(n.into());
    vec![
        (title_style(), FontId::new(22.0, fam(FAMILY_SEMIBOLD))),
        (section_style(), FontId::new(15.0, fam(FAMILY_SEMIBOLD))),
        (TextStyle::Body, FontId::new(14.0, fam(FAMILY_REGULAR))),
        (TextStyle::Button, FontId::new(14.0, fam(FAMILY_MEDIUM))),
        (TextStyle::Heading, FontId::new(22.0, fam(FAMILY_SEMIBOLD))),
        (label_style(), FontId::new(13.0, fam(FAMILY_MEDIUM))),
        (TextStyle::Small, FontId::new(13.0, fam(FAMILY_REGULAR))),
        (
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        ),
    ]
}

pub fn title(s: impl Into<String>) -> RichText {
    RichText::new(s).text_style(title_style())
}
pub fn section(s: impl Into<String>) -> RichText {
    RichText::new(s).text_style(section_style())
}
pub fn label(s: impl Into<String>) -> RichText {
    RichText::new(s).text_style(label_style())
}

pub const URL_HINT: &str = "YouTube bağlantısını yapıştır";
pub const OPEN: &str = "Aç";
pub const BAD_LINK: &str = "Bu bir YouTube bağlantısı değil.";
/// Windows: the embedded player does not exist there.
pub const NO_PLAYBACK: &str = "Bu sistemde video oynatma yok; çeviri yalnız dosyaya yazılır.";

// Connection tests (`gui::connect`).
pub const CONNECT_BAD_KEY: &str = "Anahtar kabul edilmedi.";
pub const CONNECT_NETWORK: &str = "Bağlantı kurulamadı.";
