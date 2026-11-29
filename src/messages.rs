//! User-facing messages (Turkish), collected in one place for future localization.

/// Short program description shown in `--help`.
pub const ABOUT: &str = "YouTube altyazılarını gerçek zamanlı çevirir";

/// Commented default config file written on first run.
pub const DEFAULT_CONFIG: &str = r##"# chevren ayar dosyası
# Silinen veya boş bırakılan alanlar varsayılana döner.

# Kaynak ve hedef dil kodları (--from / --to bayrakları bunları ezer).
# source_lang = "en"
# target_lang = "tr"

# Çeviri toplu iş boyutları.
# batch_lines = 30
# first_batch_lines = 8
# context_lines = 5
# Bir cümle olarak birlikte çevrilen en çok altyazı satırı.
# max_group_lines = 4

# Çevrilmeden bırakılacak özel adlar.
# protected_names = []

# Altyazı görünümü (mpv). "box" yarı saydam koyu zemin çizer; videodaki
# gömülü altyazıyı bastırır. "outline" yalnız konturlu yazıdır.
# back_color: #AARRGGBB (AA = saydamlık).
# [subtitle]
# style = "box"
# back_color = "#C0101418"
# font_size = 44
# margin_y = 40

# Altyazı yerleşimi (profesyonel altyazı kuralları): uzun cümleler en çok
# max_lines satırlık ardışık altyazılara bölünür.
# [layout]
# max_lines = 2
# max_chars_per_line = 42
# max_cps = 17            # okuma hızı sınırı (aşılırsa yalnız CHEVREN_DEBUG uyarır)
# min_duration_ms = 1000
# max_duration_ms = 7000
# chain_gap_ms = 500      # bundan kısa boşluklar ~80 ms'ye kapatılır

# Çeviri motorları, sırayla denenir. En az bir motor gerekir.
# Anahtarlarınızı buraya yazın; asla paylaşmayın.
#
# [[engines]]
# kind = "gemini"
# İlk model hızlı, sonrakiler yedektir.
# models = ["gemini-3.5-flash-lite", "gemini-3.6-flash"]
# api_keys = ["YOUR_GEMINI_KEY"]
# Gemini düşünme seviyesi (boşsa gönderilmez; bazı modeller "minimal" kabul etmez).
# thinking = "low"
# İstek başına zaman aşımı (sn); dolunca sıradaki modele geçilir. Varsayılan 20.
# timeout_secs = 20
#
# [[engines]]
# kind = "openai_compat"
# base_url = "http://localhost:11434/v1"
# models = ["YOUR_MODEL_NAME"]
# api_keys = []
# timeout_secs = 60
"##;

pub const ERR_NO_CAPTIONS: &str =
    "bu videoda kullanılabilir altyazı yok (Whisper desteği bir sonraki sürümde)";
pub const ERR_NO_ENGINE: &str = "çeviri motoru ayarlı değil; ayar dosyasının yerini `chevren config path` ile öğrenip en az bir [[engines]] bloğu ekle";
pub const ERR_YTDLP_MISSING: &str = "yt-dlp bulunamadı; kurup tekrar dene";
pub const ERR_MPV_MISSING: &str = "mpv bulunamadı; kurup tekrar dene (ya da --no-play kullan)";
pub const ERR_PLAYER_UNSUPPORTED: &str = "oynatıcı bu platformda desteklenmiyor; --no-play kullan";
pub const INFO_FIRST_SUB: &str = "ilk altyazı";
pub const INFO_UNTRANSLATED: &str = "çevrilemeyen satır";
pub const INFO_CACHE_EMPTY: &str = "önbellek boş";
pub const INFO_CACHE_CLEARED: &str = "silinen video";
