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
pub const OPEN: &str = "İzle";
pub const BAD_LINK: &str = "Bu bir YouTube bağlantısı değil.";
/// Windows: the embedded player does not exist there.
pub const NO_PLAYBACK: &str = "Bu sistemde video oynatma yok; çeviri yalnız dosyaya yazılır.";

// Connection tests (`gui::connect`).
pub const CONNECT_BAD_KEY: &str = "Bu anahtar kabul edilmedi. Kopyalarken eksik kalmış olabilir.";
pub const CONNECT_NETWORK: &str = "Bağlantı kurulamadı.";

// Launcher.
pub const OPENING: &str = "Açılıyor…";
pub const BACK: &str = "Başlatıcıya dön";
pub const RECENT: &str = "Son izlenenler";
pub const RECENT_LOADING: &str = "Yükleniyor…";
pub const RECENT_EMPTY: &str =
    "Henüz video yok. Bir bağlantı yapıştır ya da YouTube'daki TR düğmesine bas.";
pub const RECENT_FAILED: &str = "Önbellek okunamadı.";
pub const CLIPBOARD_OFFER: &str = "Panodaki video";
pub const CLIPBOARD_ENTER: &str = "Enter ile aç";
pub const MENU_RESTORE_PREV: &str = "Önceki çeviriye dön";
pub const MENU_RETRANSLATE: &str = "Yeniden çevir";
pub const MENU_REWRITE_WHISPER: &str = "Konuşma tanımayla yeniden yaz";
pub const MENU_DELETE: &str = "Önbellekten sil";
pub const MENU_OPEN_FOLDER: &str = "Klasörü aç";
pub const MENU_MORE: &str = "Diğer işlemler";
pub const DELETE_TITLE: &str = "Bu videonun önbelleği silinsin mi?";
pub const DELETE_BODY: &str = "Çeviriler ve küçük resim silinir. Geri alınamaz.";
pub const DELETE_CONFIRM: &str = "Sil";
pub const CANCEL: &str = "Vazgeç";
pub const ACTION_FAILED: &str = "İşlem yapılamadı.";
pub const STATUS_PARTIAL: &str = "Yarım kaldı";
pub const STATUS_NONE: &str = "Çeviri yok";
pub const STATUS_MANY: &str = "Birden çok çeviri";
pub const STATUS_CHANNEL: &str = "YouTube altyazısı";
pub const UNTITLED: &str = "Başlıksız video";
pub const NO_MODEL: &str = "Model seçilmedi";

// First run.
pub const FIRST_TITLE: &str = "Çeviri için bir yol seç.";
pub const FIRST_CLOUD: &str = "Bulut (Gemini)";
pub const FIRST_CLOUD_HINT: &str = "Google AI Studio'dan aldığın anahtarı yapıştır.";
pub const FIRST_KEY_HINT: &str = "Gemini anahtarı";
pub const FIRST_TRY: &str = "Dene";
pub const FIRST_TRYING: &str = "Deneniyor…";
pub const FIRST_KEY_OK: &str = "Anahtar çalışıyor.";
pub const FIRST_LOCAL: &str = "Bu bilgisayarda (Ollama)";
pub const FIRST_LOCAL_FOUND: &str = "Ollama bulundu. Bir model seç.";
pub const FIRST_LOCAL_NONE: &str = "Ollama bulunamadı. Açıksa ve model yüklüyse tekrar dene.";
pub const FIRST_LOCAL_EMPTY: &str = "Ollama açık ama yüklü model yok.";
pub const FIRST_LOCAL_CHECKING: &str = "Aranıyor…";
pub const FIRST_RETRY: &str = "Tekrar dene";
pub const FIRST_SAVE: &str = "Kaydet";
pub const FIRST_SKIP: &str = "Şimdilik geç";
pub const FIRST_SKIP_NOTE: &str = "Geçersen insan yazımı Türkçe altyazılı videolar yine açılır.";
pub const FIRST_SAVE_FAILED: &str = "Ayar dosyası yazılamadı.";
