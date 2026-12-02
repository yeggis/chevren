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
pub fn help_style() -> TextStyle {
    TextStyle::Name("Help".into())
}

/// The type scale: (style, size, family). Title 24/600, Section 15/600,
/// Body 14/400, Label 13/500, Help 13/400, Small 13/400.
pub fn scale() -> Vec<(TextStyle, FontId)> {
    let fam = |n: &str| FontFamily::Name(n.into());
    vec![
        (title_style(), FontId::new(24.0, fam(FAMILY_SEMIBOLD))),
        (section_style(), FontId::new(15.0, fam(FAMILY_SEMIBOLD))),
        (TextStyle::Body, FontId::new(14.0, fam(FAMILY_REGULAR))),
        (TextStyle::Button, FontId::new(14.0, fam(FAMILY_MEDIUM))),
        (TextStyle::Heading, FontId::new(22.0, fam(FAMILY_SEMIBOLD))),
        (label_style(), FontId::new(13.0, fam(FAMILY_MEDIUM))),
        (help_style(), FontId::new(13.0, fam(FAMILY_REGULAR))),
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
pub fn help(s: impl Into<String>) -> RichText {
    RichText::new(s).text_style(help_style())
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
pub const TRANSLATION_DONE: &str = "Çeviri hazır.";
pub const OPENING: &str = "Açılıyor…";
pub const BACK: &str = "Başlatıcıya dön";
pub const RECENT: &str = "Son izlenenler";
pub const RECENT_LOADING: &str = "Yükleniyor…";
pub const RECENT_EMPTY: &str =
    "Henüz video yok. Bir bağlantı yapıştır ya da YouTube'daki TR düğmesine bas.";
pub const RECENT_FAILED: &str = "Önbellek okunamadı.";
pub const CLIPBOARD_OFFER: &str = "Panoda";
pub const CLIPBOARD_ENTER: &str = "Enter ile aç";
pub const MENU_RESTORE_PREV: &str = "Önceki çeviriye dön";
pub const MENU_RETRANSLATE: &str = "Yeniden çevir";
pub const MENU_REWRITE_WHISPER: &str = "Konuşma tanımayla yeniden yaz";
pub const MENU_DELETE: &str = "Önbellekten sil…";
pub const MENU_OPEN_FOLDER: &str = "Klasörü aç";
pub const MENU_MORE: &str = "Diğer işlemler";
pub const DELETE_TITLE: &str = "Önbellekten silinsin mi?";
pub const DELETE_BODY: &str = "Çeviriler ve küçük resim silinir. Geri alınamaz.";
pub const DELETE_CONFIRM: &str = "Sil";
pub const CANCEL: &str = "Vazgeç";
pub const ACTION_FAILED: &str = "İşlem yapılamadı.";
/// A background job that needs the speech model, which is not installed.
pub const JOB_ERR_WHISPER_MISSING: &str = "Konuşma tanıma modeli yok";
/// A background job that failed without saying why.
pub const JOB_ERR_UNKNOWN: &str = "Çeviri tamamlanamadı";
/// Translate-only was asked for something that names no video.
pub const ENQUEUE_NO_ID: &str =
    "Bu bağlantıdan video bulunamadı; YouTube bağlantısı ya da yerel video dosyası yapıştırın.";
/// A background job whose video could not be deleted.
pub const JOB_ERR_DELETE: &str = "Silinemedi";
/// A finished background run that left lines in the source language.
pub fn job_err_untranslated(n: usize) -> String {
    format!("{n} satır çevrilemedi")
}
pub const CARD_RUNNING: &str = "Çevriliyor";
pub const CARD_QUEUED: &str = "Sırada";
pub const CARD_PAUSED: &str = "Duraklatıldı";
pub const CARD_CANCELLED: &str = "İptal edildi";
pub const CARD_ERROR: &str = "Hata";
pub const CARD_PAUSE: &str = "Duraklat";
pub const CARD_RESUME: &str = "Sürdür";
pub const CARD_CANCEL: &str = "İptal";
pub const UNTITLED: &str = "Başlıksız video";
pub const NO_MODEL: &str = "Model seçilmedi";

// Library (v3).
pub const LIB_TITLE: &str = "Kütüphane";
pub const SEARCH_HINT: &str = "Başlıkta ara";
pub const SEARCH_TIP_NAME: &str = "Ara";
pub const SEARCH_TIP: &str = "Kütüphanede başlığa ve kanal adına göre ara";
pub const SEARCH_CLEAR: &str = "Aramayı temizle";
pub const SEARCH_CLEAR_TIP: &str = "Arama kutusunu boşalt";
pub const FILTER_ALL: &str = "Tümü";
pub const FILTER_RUNNING: &str = "Sürüyor";
pub const FILTER_READY: &str = "Hazır";
pub const FILTER_PROBLEM: &str = "Sorunlu";
pub const FILTER_ALL_TIP: &str = "Bütün videoları göster";
pub const FILTER_RUNNING_TIP: &str = "Çevrilen, sırada bekleyen ve duraklatılan videolar";
pub const FILTER_READY_TIP: &str = "Çevirisi tamamlanmış videolar";
pub const FILTER_PROBLEM_TIP: &str = "Çevirisi hata veren videolar";
pub const CARD_PAUSE_TIP: &str = "Çeviri bekler; sonra sürdürebilirsin";
pub const CARD_RESUME_TIP: &str = "Çeviriye kaldığı yerden devam et";
pub const CARD_CANCEL_TIP: &str = "Çeviri işini iptal et; çevrilen kısım saklanır";
pub const SETTINGS_TIP: &str = "Ayarları aç";
pub const CLIPBOARD_TIP: &str = "Panodaki videoyu aç";
pub const STATUS_TIP_NAME: &str = "Durum";
pub const TITLE_TIP_NAME: &str = "Başlık";
pub const STATUS_NOT_TRANSLATED: &str = "Henüz çevrilmedi";
pub const LINK_TIP_NAME: &str = "Bağlantı";
pub const LINK_TIP: &str = "Bir YouTube bağlantısı yapıştır ya da yaz";
pub const WATCH_TIP: &str = "Videoyu aç ve çevirmeye başla";
pub const TRANSLATE_ONLY: &str = "Çevir";
pub const TRANSLATE_ONLY_TIP: &str = "Bu sistemde oynatma henüz yok; altyazı dosyası hazırlanır";
pub const CARD_OPEN_TIP: &str = "Videoyu aç";
pub const CHANNEL_TIP_NAME: &str = "Kanal";
pub const CHANNEL_TIP: &str = "Kanalı tarayıcıda aç";
pub const EMPTY_TITLE: &str = "Henüz video yok";
pub const EMPTY_BODY: &str = "Bir YouTube bağlantısını yukarıya yapıştır ya da tarayıcıdaki TR düğmesine bas. İzlediklerin burada birikir.";
pub const EMPTY_PASTE: &str = "yapıştır ve aç";
pub const EMPTY_SETTINGS: &str = "Ayarlar";
pub const NO_MATCH_TITLE: &str = "Eşleşen video yok";
pub const NO_MATCH_BODY: &str = "Aramayı ya da süzgeci değiştir.";
pub const LOAD_FAILED_TITLE: &str = "Önbellek okunamadı";
pub const LOAD_FAILED_BODY: &str = "Klasör açılamadı ya da bozuk. Tekrar denenebilir.";
pub const RETRY: &str = "Tekrar dene";
pub const RETRY_TIP: &str = "Kütüphaneyi yeniden oku";
pub const MENU_ITEM_TIP: &str = "Bu videoya uygula";
pub const MENU_MORE_TIP: &str = "Videonun diğer işlemleri";
pub const DELETE_DIALOG_TIP: &str = "Önbellekten sil";
pub const CANCEL_TIP: &str = "Silmeden kapat";

// Watch options (the İzle ⌄ menu).
pub const WATCH_OPTIONS: &str = "İzleme seçenekleri";
pub const WATCH_OPTIONS_TIP: &str = "Yalnız çevir, çeviri yönü, şuradan başla";
pub const WATCH_ONLY_TRANSLATE: &str = "Yalnız çevir";
pub const WATCH_ONLY_TRANSLATE_TIP: &str = "Açmadan arka planda çevir";
pub const DIR_CAPTION: &str = "Çeviri yönü (bu video)";
pub const DIR_FROM_NAME: &str = "Kaynak dil";
pub const DIR_FROM_TIP: &str = "Videonun konuşulan dili; yalnız bu video için";
pub const DIR_TO_NAME: &str = "Hedef dil";
pub const DIR_TO_TIP: &str = "Altyazının dili; yalnız bu video için";
pub const DIR_SWAP_NAME: &str = "Yönü değiştir";
pub const DIR_SWAP_TIP: &str = "Kaynak ve hedef dili yer değiştir";
pub const DIR_PICK_TIP_NAME: &str = "Dil";
pub const DIR_PICK_TIP: &str = "Bu dili seç";
/// Language codes the direction picker offers, in this order.
pub const DIR_LANGS: [&str; 12] = [
    "en", "tr", "de", "fr", "es", "it", "pt", "ru", "ja", "ko", "zh", "ar",
];
pub const START_AT: &str = "Şuradan başla";
pub const START_AT_TIP: &str = "Videoyu belli bir saniyeden açar";
pub const START_FIELD_NAME: &str = "Başlangıç";
pub const START_FIELD_TIP: &str = "dakika:saniye yaz (ör. 12:40)";
pub const START_FIELD_HINT: &str = "0:00";
pub const START_GO: &str = "Başlat";
pub const START_GO_TIP: &str = "Videoyu bu andan aç";
pub const START_BAD: &str = "dakika:saniye biçiminde yaz (ör. 12:40)";

// Card menu.
pub const MENU_RESUME_TIP: &str = "Kaldığın yerden aç";
pub const MENU_RESTART: &str = "Baştan izle";
pub const MENU_RESTART_TIP: &str = "Videoyu en baştan aç";
pub const MENU_BACKGROUND: &str = "Arka planda çevir";
pub const MENU_BACKGROUND_TIP: &str = "Açmadan çeviriyi sıraya koy";
pub const MENU_RETRANSLATE_TIP: &str = "Seçili modelle baştan. Eski çeviri saklanır.";
pub const MENU_REWRITE_TIP: &str = "Konuşmayı yeniden tanır, sonra yeniden çevirir";
pub const MENU_RESTORE_TIP: &str = "Eski çeviriyle şimdikini yer değiştirir";
pub const MENU_EXPORT: &str = "Altyazıyı dışa aktar (.srt)";
pub const MENU_EXPORT_TIP: &str = "İndirilenler klasörüne .srt olarak kaydeder";
pub const MENU_OPEN_FOLDER_TIP: &str = "Videonun önbellek klasörünü göster";
pub const MENU_YOUTUBE: &str = "YouTube'da aç";
pub const MENU_YOUTUBE_TIP: &str = "Videoyu tarayıcıda aç";
pub const MENU_CHANNEL: &str = "Kanalı aç";
pub const MENU_CHANNEL_TIP: &str = "Kanalı tarayıcıda aç";
pub const MENU_DELETE_TIP: &str = "Çevirileri ve küçük resmi sil; seçim sorulur";

// Export.
pub const EXPORT_NO_DOWNLOADS: &str = "İndirilenler klasörü bulunamadı.";
pub const EXPORT_ERR_DENIED: &str = "Klasöre yazma izni yok.";
pub const EXPORT_ERR_MISSING: &str = "Altyazı dosyası bulunamadı.";
pub const EXPORT_ERR_FULL: &str = "Disk dolu.";
pub const EXPORT_FOLDER: &str = "Klasörü aç";
pub const EXPORT_FOLDER_TIP: &str = "Kaydedilen dosyanın klasörünü göster";
/// "Kaydedildi · dosya.tr.srt".
pub fn export_saved(name: &str) -> String {
    format!("Kaydedildi · {name}")
}
/// "Dışa aktarılamadı: neden".
pub fn export_failed(why: &str) -> String {
    format!("Dışa aktarılamadı: {why}")
}

// Delete dialog (per language).
pub const DELETE_WHAT: &str = "Silinecek";
pub const DELETE_NONE_TIP: &str = "Silmek için en az bir çeviri seç";
pub const DELETE_LANG_TIP: &str = "Bu çeviriyi sil";
pub const DELETE_LANG_PARTIAL: &str = "tamamlanmamış";
pub const DELETE_BODY_RECORD: &str =
    "Videonun kaydı ve küçük resmi silinir. Video YouTube'da kalır.";
pub const DELETE_BODY_SOME: &str = "Yalnız seçilen çeviriler silinir; video ve küçük resim kalır.";
pub const DELETE_BODY_ALL: &str =
    "Seçilen çeviriler ve küçük resim silinir. Video YouTube'da kalır; istersen yeniden çevrilir.";
/// "“Başlık” için:" lead line of the delete dialog.
pub fn delete_lead(title: &str) -> String {
    format!("“{title}”")
}
/// "Türkçe (tamamlanmamış)" or just "Türkçe".
pub fn delete_lang_row(code: &str, complete: bool) -> String {
    if complete {
        lang_name(code)
    } else {
        format!("{} ({DELETE_LANG_PARTIAL})", lang_name(code))
    }
}

/// "n. sırada".
pub fn queued_at(n: usize) -> String {
    format!("{n}. sırada")
}
/// "<Dil adı> hazır".
pub fn lang_ready(code: &str) -> String {
    format!("{} hazır", lang_name(code))
}

/// "12:40'tan sürdür": the suffix follows how the last number is read aloud.
pub fn resume_from(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let clock = if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    };
    // The last number read aloud decides the vowel: 6 altı, 9 dokuz, 10 on,
    // 30 otuz, 40 kırk end in a back vowel ("tan"); the rest take "ten".
    let last = [s, m, h].into_iter().find(|n| *n != 0).unwrap_or(0);
    let back = match last % 10 {
        0 => matches!(last / 10 % 10, 1 | 3 | 4),
        d => matches!(d, 6 | 9),
    };
    let suffix = if back { "tan" } else { "ten" };
    format!("{clock}'{suffix} sürdür")
}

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

// Player: chrome.
pub const PLAY: &str = "Oynat";
pub const PAUSE: &str = "Duraklat";
pub const MUTE: &str = "Sesi kapat";
pub const UNMUTE: &str = "Sesi aç";
pub const FULLSCREEN: &str = "Tam ekran";
pub const LEAVE_FULLSCREEN: &str = "Tam ekrandan çık";
pub const SUB_LOOK: &str = "Altyazı görünümü";
pub const TRANSLATING: &str = "Çevriliyor";
pub const STOP: &str = "Durdur";
pub const TRANSLATION_STOPPED: &str = "Çeviri durdu. Çevrilen kısım saklandı.";

// Player: waiting line (shown where the subtitle goes).
pub const WAIT_BEHIND: &str = "Çeviri geliyor";
pub const WAIT_JUMPED: &str = "Bu kısım öne alındı · çevriliyor";
pub const WAIT_FIRST_LOCAL: &str = "İlk satır genelde 45 sn sürer. Sonrası daha hızlı.";
pub const WAIT_VRAM: &str = "Konuşma tanıma ve yerel model sırayla çalışır.";
pub const WAIT_PREPARING_SPEECH: &str = "Konuşma tanıma hazırlanıyor";
pub const WAIT_FETCHING: &str = "YouTube altyazısı alınıyor";
pub const WAIT_TRANSCRIBING: &str = "Konuşma yazıya dökülüyor";
pub const WAIT_TRANSLATING: &str = "Çeviri hazırlanıyor";
pub const PREVIEW_LINE: &str = "Altyazı böyle görünür.";

pub fn wait_with_secs(what: &str, secs: u64) -> String {
    format!("{what} · {secs} sn")
}
pub fn wait_preparing_model(name: &str, secs: u64) -> String {
    format!("{name} hazırlanıyor · {secs} sn")
}
pub fn wait_rate_limit(secs: u64) -> String {
    format!("Kısa bir bekleme · {secs} sn")
}

// Player: model box.
pub const MODEL_CLOUD: &str = "Bulut";
pub const MODEL_LOCAL: &str = "Bu bilgisayarda";
pub const MODEL_BEST: &str = "Önerilen";
pub const MODEL_BEST_QUALITY: &str = "en iyi kalite";
pub const MODEL_BEST_QUALITY_SPEED: &str = "en iyi kalite ve hız";
pub const MODEL_SLOWER_OFFLINE: &str = "Daha yavaş, internetsiz çalışır";
pub const MODEL_OFFLINE: &str = "İnternetsiz çalışır";
pub const MODEL_LOWER_QUALITY: &str = "Önerilenden düşük kalite";
pub const MODEL_UNMEASURED: &str = "Kalitesi ölçülmedi";
pub const MODEL_QUOTA_SPENT: &str = "bugünkü hak bitti";
/// "kalite 7,9": a measured score.
pub fn model_quality(overall: f64) -> String {
    format!("kalite {}", format!("{overall:.1}").replace('.', ","))
}
/// "20 satır ~1 sn": the measured time of a 20-line request.
pub fn model_secs(secs: &str) -> String {
    format!("20 satır {secs} sn")
}
pub fn model_quota_left(n: u32) -> String {
    format!("bugün {n} hak")
}
pub const MODEL_DIRECTION: &str = "Çeviri yönü";
pub const MODEL_SWAP: &str = "Yönü çevir";
pub const RETRANSLATE: &str = "Bu modelle yeniden çevir";
pub const RESTORE_PREVIOUS: &str = "Önceki çeviriye dön";
pub fn retranslate_with_cost(requests: usize) -> String {
    format!("{RETRANSLATE} · ~{requests} istek")
}

// Player: subtitle look box.
pub const AA_SIZE: &str = "Boyut";
pub const AA_HEIGHT: &str = "Yükseklik";
pub const AA_BOX: &str = "Kutu";
pub const BOX_NONE: &str = "Yok";
pub const BOX_LIGHT: &str = "Hafif";
pub const BOX_DARK: &str = "Koyu";

// Player: strips and incoming link.
pub const STRIP_CLOSE: &str = "Kapat";
pub const STRIP_DOWNLOAD: &str = "İndir";
pub const STRIP_DOWNLOADING: &str = "Model indiriliyor…";
pub const STRIP_COPY_LOG: &str = "Günlüğü kopyala";
pub const STRIP_RETRY: &str = "Yeniden dene";
pub const INCOMING: &str = "Yeni video";
pub const INCOMING_NOW: &str = "Şimdi aç";
pub const INCOMING_LATER: &str = "Sonra izle";
pub const ALREADY_OPEN: &str = "Bu video zaten açık";

// Player: short notes.
pub const TOAST_SUBS_ON: &str = "Altyazı açık";
pub const TOAST_SUBS_OFF: &str = "Altyazı kapalı";
pub const TOAST_MUTED: &str = "Ses kapalı";
pub fn toast_volume(v: u32) -> String {
    format!("Ses {v}")
}
pub fn toast_sub_size(pct: f32) -> String {
    format!("Altyazı boyutu %{}", format!("{pct:.1}").replace('.', ","))
}
pub fn toast_sub_height(pct: f32) -> String {
    format!(
        "Altyazı yüksekliği %{}",
        format!("{pct:.1}").replace('.', ",")
    )
}

// Settings.
pub const SETTINGS: &str = "Ayarlar";
pub const SET_CONNECTIONS: &str = "Bağlantılar";
pub const SET_ORDER: &str = "Model sırası";
pub const SET_SPEECH: &str = "Konuşma tanıma";
pub const SET_CACHE: &str = "Önbellek";
pub const SET_PLAYBACK: &str = "Oynatma";
pub const SET_LOOK: &str = "Görünüm";
pub const SET_SAVE_FAILED: &str = "Ayar dosyası yazılamadı.";
pub const SET_ACTION_FAILED: &str = "İşlem yapılamadı.";
pub fn set_file_broken(why: &str) -> String {
    format!("app.toml okunamadı ({why}). Düzeltilene kadar buradaki değişiklikler yazılmaz.")
}
pub const SET_IN_EFFECT_APP: &str = "Geçerli bağlantılar: app.toml";
pub const SET_IN_EFFECT_CONFIG: &str = "Geçerli bağlantılar: config.toml";
pub const SET_IN_EFFECT_NONE: &str = "Henüz bağlantı yok.";
pub const SET_CONFIG_IGNORED: &str = "config.toml'daki bağlantılar kullanılmıyor.";
pub const SET_MOVE: &str = "Uygulamaya taşı";
pub const SET_MOVE_NOTE: &str = "Bağlantılar app.toml'a kopyalanır. config.toml'a dokunulmaz; bundan sonra app.toml geçerli olur.";
pub const SET_LOCKED: &str = "Düzenlemek için önce bağlantıları uygulamaya taşı.";

pub const SET_GEMINI: &str = "Gemini anahtarları";
pub const SET_NO_KEYS: &str = "Henüz anahtar yok.";
pub const SET_ADD: &str = "Ekle";
pub const SET_DELETE: &str = "Sil";
pub const SET_KEY_TEST_FIRST: &str = "Eklemeden önce anahtarı dene.";
pub fn set_key_del_title(masked: &str) -> String {
    format!("{masked} anahtarı silinsin mi?")
}
pub const SET_KEY_DEL_BODY: &str =
    "Anahtar bu bilgisayardan kalkar. Geri getirmek için yeniden yapıştırman gerekir.";
pub const SET_KEY_UNCHECKED: &str =
    "Anahtar denenemedi. Yine de eklenebilir; çalışıp çalışmadığı bilinmiyor.";
pub const SET_OLLAMA: &str = "Ollama (bu bilgisayarda)";
pub const SET_OLLAMA_URL: &str = "Ollama adresi";
pub const SET_OLLAMA_BAD_URL: &str = "Adres http:// ya da https:// ile başlamalı.";
pub const SET_OLLAMA_INSTALLED: &str = "Yüklü modeller";
pub const SET_OLLAMA_USED: &str = "Kullanılıyor";
pub const SET_OLLAMA_USE: &str = "Kullan";
pub const SET_REMOVE: &str = "Kaldır";

pub const SET_ORDER_HINT: &str = "Çeviri için sıradaki ilk model önce denenir.";
pub const SET_ORDER_EMPTY: &str = "Henüz model yok. Bağlantılar'dan bir yol ekle.";
pub const SET_MEASURED: &str = "ölçüm";
pub const SET_UNMEASURED: &str = "ölçülmedi";
pub const SET_MOVE_UP: &str = "Yukarı al";
pub const SET_MOVE_DOWN: &str = "Aşağı al";
pub fn set_measured(overall: f64) -> String {
    format!(
        "{SET_MEASURED} {}",
        format!("{overall:.1}").replace('.', ",")
    )
}

pub const SET_SPEECH_HINT: &str =
    "Videonun altyazısı yoksa konuşma yazıya dökülür. Model bu bilgisayarda çalışır.";
pub const SET_SPEECH_INSTALLED: &str = "Kurulu";
pub const SET_SPEECH_IN_USE: &str = "Kullanılıyor";
pub const SET_DOWNLOAD: &str = "İndir";
pub fn set_downloading(pct: u32) -> String {
    format!("İndiriliyor · %{pct}")
}
pub fn set_model_del_title(name: &str) -> String {
    format!("{name} modeli silinsin mi?")
}
pub const SET_MODEL_DEL_IN_USE: &str =
    "Bu model şu an kullanılıyor. Silersen konuşma tanıma gerektiğinde yeniden indirmen istenir.";
pub const SET_CANCEL_DOWNLOAD: &str = "İptal";
pub const SET_DOWNLOADING_ELSEWHERE: &str = "İndiriliyor";
pub const SET_MODEL_DEL_BODY: &str = "Dosya bu bilgisayardan silinir. Gerekirse yeniden indirilir.";
pub const SET_DOWNLOAD_FAILED: &str = "Model indirilemedi.";

pub const SET_CACHE_SIZE: &str = "Toplam boyut";
pub const SET_CACHE_MEASURING: &str = "Hesaplanıyor…";
pub const SET_CACHE_OPEN: &str = "Klasörü aç";
pub const SET_CACHE_CLEAR: &str = "Önbelleği temizle";
pub const SET_CACHE_CLEAR_TITLE: &str = "Önbellek temizlensin mi?";
pub const SET_CACHE_CLEAR_BODY: &str = "Tüm videoların çevirileri ve küçük resimleri silinir. Konuşma tanıma modelleri silinmez. Geri alınamaz.";
pub const SET_CACHE_CLEARED: &str = "Önbellek temizlendi.";

pub const SET_WATCH: &str = "Pano izleyici";
pub const SET_WATCH_NOTE: &str =
    "Panoya kopyaladığın YouTube bağlantısını fark eder. Arka planda bir kullanıcı hizmeti kurar.";
pub const SET_EXTERNAL: &str = "Videoyu harici mpv'de aç";
pub const SET_EXTERNAL_NOTE: &str = "Bir sonraki açılışta geçerli olur.";
pub const SET_DIRECTION: &str = "Varsayılan çeviri yönü";
pub const SET_DIRECTION_FROM: &str = "Kaynak dil";
pub const SET_DIRECTION_TO: &str = "Çeviri dili";
pub const SET_DIRECTION_BAD: &str = "Dil kodu iki ya da üç harf olmalı (örnek: en, tr).";

pub const SET_THEME: &str = "Tema";
pub const SET_THEME_SYSTEM: &str = "Sistem";
pub const SET_THEME_DARK: &str = "Koyu";
pub const SET_THEME_LIGHT: &str = "Açık";
pub const SET_REDUCE_MOTION: &str = "Hareketi azalt";

// YouTube session (settings and the one-time question).
pub const SET_YOUTUBE: &str = "YouTube oturumu";
pub const SET_YT_NOTE: &str = "YouTube bazı videolarda giriş ister. Tarayıcında açık oturumu kullanırsan video açılır. Çerezler okunmaz, kopyalanmaz; yalnız yt-dlp ve mpv'ye hangi tarayıcı olduğu söylenir.";
pub const SET_YT_OFF: &str = "Kapalı";
pub const SET_YT_BROWSER: &str = "Tarayıcıdan al";
pub const SET_YT_FILE: &str = "cookies.txt dosyası";
pub const SET_YT_PROFILES_LOADING: &str = "Tarayıcılar aranıyor…";
pub const SET_YT_NO_PROFILES: &str = "Tarayıcı oturumu bulunamadı.";
pub const SET_YT_PATH_HINT: &str = "/tam/yol/cookies.txt";
pub const SET_YT_BAD_PATH: &str = "Yol mutlak olmalı ve `..` içermemeli.";
pub const SET_YT_TEST: &str = "Dene";
pub const SET_YT_TESTING: &str = "Deneniyor…";
pub const SET_YT_SAVE: &str = "Kaydet";
pub const SET_YT_SAVED: &str = "YouTube oturumu kaydedildi.";
pub const YT_PROBE_OK: &str = "Çalışıyor";
pub const YT_PROBE_SIGN_IN: &str = "YouTube hâlâ giriş istiyor";
pub const YT_PROBE_YTDLP_MISSING: &str = "yt-dlp bulunamadı";
pub fn yt_probe_failed(why: &str) -> String {
    format!("Olmadı: {why}")
}
pub const YT_ASK_TITLE: &str = "YouTube giriş istiyor";
pub fn yt_ask_body(label: &str) -> String {
    format!("{label} oturumunu kullanayım mı?")
}
pub const YT_ASK_YES: &str = "Kullan";
pub const YT_ASK_NO: &str = "Hayır";
pub const YT_SESSION_FAILED: &str = "YouTube oturumu işe yaramadı. Ayarlar'dan başka profil dene.";

// Shell (sidebar and rail).
pub const BRAND_NAME: &str = "chevren";
pub const NAV_LIBRARY: &str = "Kütüphane";
pub const NAV_JOBS: &str = "İşler";
pub const NAV_QUOTA: &str = "Kota";
pub const NAV_SETTINGS: &str = "Ayarlar";
pub const NAV_LIBRARY_TIP: &str = "videoların ve yeni çeviri başlatma";
pub const NAV_JOBS_TIP: &str = "arka plandaki çeviriler";
pub const NAV_QUOTA_TIP: &str = "modellerin bugünkü kalan hakkı";
pub const NAV_SETTINGS_TIP: &str = "model, görünüm ve YouTube oturumu";
pub const QUOTA_TIP_NAME: &str = "Kota";
// Jobs screen.
pub const JOBS_SECTION_NOW: &str = "Şimdi";
pub const JOBS_SECTION_NEXT: &str = "Sırada";
pub const JOBS_SECTION_WAITING: &str = "Bekleyenler";
pub const JOBS_HELP_TAIL: &str = "Pencereyi kapatsan da kaldığı yerden sürer.";
pub fn jobs_help(running: usize, queued: usize) -> String {
    match (running, queued) {
        (0, 0) => JOBS_HELP_TAIL.to_string(),
        (r, 0) => format!("Arka planda {r} video çevriliyor. {JOBS_HELP_TAIL}"),
        (0, q) => format!("{q} video sırada. {JOBS_HELP_TAIL}"),
        (r, q) => format!("Arka planda {r} video çevriliyor, {q} sırada. {JOBS_HELP_TAIL}"),
    }
}
pub const JOBS_PAUSE_ALL: &str = "Tümünü duraklat";
pub const JOBS_PAUSE_ALL_TIP: &str = "çeviriler kaldığı yerden sürer";
pub const JOBS_EMPTY_TITLE: &str = "Arka planda çeviri yok";
pub const JOBS_EMPTY_BODY: &str =
    "Kütüphaneden bir videoyu arka planda çevirmeye başlayınca burada görünür.";
pub const JOBS_NEXT_STARTS: &str = "bu bittiğinde başlar";
pub const JOBS_PAUSED_KEPT: &str = "duraklatıldı, çevrilen kısım saklandı";
pub fn jobs_stopped_at(percent: u8) -> String {
    format!("%{percent}'da durdu")
}
pub const JOBS_PERCENT_UNKNOWN: &str = "—";
pub const JOBS_PAUSE_TIP: &str = "Çeviri bekler; sonra sürdürebilirsin";
pub const JOBS_SETUP_SESSION: &str = "Oturumu ayarla";
pub const JOBS_SETUP_SESSION_TIP: &str = "YouTube oturumunu Ayarlar'da seç";
pub const JOBS_RETRY: &str = "Yeniden dene";
pub const JOBS_RETRY_TIP: &str = "Çeviriye kaldığı yerden yeniden başla";
pub const JOBS_TITLE_TIP_NAME: &str = "Başlık";
pub const JOBS_ERROR_TIP_NAME: &str = "Hata";
pub fn percent(p: u8) -> String {
    format!("%{p}")
}

// Quota screen.
pub const QUOTA_TITLE: &str = "Kota";
pub const QUOTA_HELP: &str = "Bugünkü istek hakların. Sayaç yalnız chevren'in kendi isteklerini bilir; aynı anahtarı başka yerde kullanıyorsan gerçek kalan daha az olabilir.";
pub const QUOTA_NOW: &str = "Şu an bununla çevriliyor";
pub const QUOTA_CLOUD: &str = "Bulut";
pub const QUOTA_LOCAL_CHIP: &str = "Bu bilgisayarda";
pub const QUOTA_UNLIMITED: &str = "Sınırsız";
pub const QUOTA_UNLIMITED_NOTE: &str = "bu bilgisayarda çalışır";
pub const QUOTA_UNKNOWN: &str = "—";
pub const QUOTA_UNKNOWN_NOTE: &str = "hak sınırı bilinmiyor";
pub fn quota_of_left(total: u32) -> String {
    format!("/ {total} kaldı")
}
pub const QUOTA_ROW_USED: &str = "Bugün kullanılan";
pub const QUOTA_ROW_RPM: &str = "Dakikalık sınır";
pub const QUOTA_ROW_RESETS: &str = "Yenilenme";
pub const QUOTA_ROW_QUALITY: &str = "Kalite";
pub fn quota_requests(n: u32) -> String {
    format!("{n} istek")
}
pub fn quota_per_min(n: u32) -> String {
    format!("{n} / dk")
}
pub fn quota_exhausted(clock: &str) -> String {
    format!("Bugünkü hak bitti. Sıradaki model devralır; hak {clock} saatinde yenilenir.")
}
pub const QUOTA_EXHAUSTED_NO_CLOCK: &str = "Bugünkü hak bitti. Sıradaki model devralır.";
pub fn quota_quality(overall: f64, ranked: usize, rank: u32) -> String {
    format!(
        "{} · {ranked} model içinde {rank}.",
        format!("{overall:.1}").replace('.', ",")
    )
}
/// "11.00 · 7 sa 12 dk sonra" (hours are left out under an hour).
pub fn quota_resets(clock: &str, hours: i64, mins: i64) -> String {
    if hours > 0 {
        format!("{clock} · {hours} sa {mins} dk sonra")
    } else {
        format!("{clock} · {mins} dk sonra")
    }
}
pub fn quota_note(pair: &str) -> String {
    let p = pair.to_uppercase().replace('-', "→");
    if p.is_empty() {
        "Sıra Ayarlar → Model sırası'ndan değişir.".to_string()
    } else {
        format!("Sıra Ayarlar → Model sırası'ndan değişir. Kalite puanı {p} ölçümüdür.")
    }
}
/// "Bugün 412 / 500 hak kaldı", or without the total when it is not known.
pub fn quota_line(left: u32, total: Option<u32>) -> String {
    match total {
        Some(t) => format!("Bugün {left} / {t} hak kaldı"),
        None => format!("Bugün {left} hak kaldı"),
    }
}
/// Tooltip text of the rail's ring: "bugün 412/500 kaldı".
pub fn quota_tip(left: u32, total: Option<u32>) -> String {
    match total {
        Some(t) => format!("bugün {left}/{t} kaldı"),
        None => format!("bugün {left} kaldı"),
    }
}

/// Display name of a language code ("tr" is "Türkçe"); an unknown code is
/// shown upper-cased.
pub fn lang_name(code: &str) -> String {
    match code.to_lowercase().as_str() {
        "en" => "İngilizce",
        "tr" => "Türkçe",
        "de" => "Almanca",
        "fr" => "Fransızca",
        "es" => "İspanyolca",
        "it" => "İtalyanca",
        "pt" => "Portekizce",
        "ru" => "Rusça",
        "ja" => "Japonca",
        "ko" => "Korece",
        "zh" => "Çince",
        "ar" => "Arapça",
        other => return other.to_uppercase(),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_names_and_unknown_codes() {
        assert_eq!(lang_name("tr"), "Türkçe");
        assert_eq!(lang_name("EN"), "İngilizce");
        assert_eq!(lang_name("sv"), "SV");
        assert_eq!(lang_ready("tr"), "Türkçe hazır");
    }

    #[test]
    fn resume_suffix_follows_the_spoken_number() {
        assert_eq!(resume_from(12 * 60 + 40), "12:40'tan sürdür");
        assert_eq!(resume_from(5 * 60 + 3), "5:03'ten sürdür");
        assert_eq!(resume_from(60 + 6), "1:06'tan sürdür");
        assert_eq!(resume_from(60 + 29), "1:29'tan sürdür");
        assert_eq!(resume_from(60 + 20), "1:20'ten sürdür");
        assert_eq!(resume_from(3600 + 120), "1:02:00'ten sürdür");
    }
}
