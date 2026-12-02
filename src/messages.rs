//! User-facing messages (Turkish), collected in one place for future localization.

/// Short program description shown in `--help`.
pub const ABOUT: &str = "YouTube altyazılarını gerçek zamanlı çevirir";

/// Commented default config file written on first run.
pub const DEFAULT_CONFIG: &str = r##"# chevren ayar dosyası
# Silinen veya boş bırakılan alanlar varsayılana döner.

# Kaynak ve hedef dil kodları (--from / --to bayrakları bunları ezer).
# source_lang = "en"
# target_lang = "tr"

# Çeviri toplu iş boyutları (bulut motorlarının varsayılanı; yerel motorlar
# kendi profilini kullanır: ilk istek 4, sonrası 20 satır, zaman aşımı 180 sn).
# batch_lines = 120
# first_batch_lines = 8
# context_lines = 5
# Bir cümle olarak birlikte çevrilen en çok altyazı satırı.
# max_group_lines = 4

# Çevrilmeden bırakılacak özel adlar.
# protected_names = []

# Altyazı görünümü (mpv). preset hazır bir görünüm seçer; aşağıdaki anahtarlar
# preset'in üzerine yazar. Renkler #RRGGBB, opaklıklar 0.0-1.0. Sayısal boyutlar
# 720 piksel yüksekliğe göre ölçeklenir. Videoda gömülü altyazı varsa
# position = "top" dene.
# [subtitle]
# preset = "glass"            # "glass" (varsayılan), "apple", "netflix" ya da "classic"
# font = "Inter SemiBold"
# font_size = "4.2%"          # video yüksekliğinin yüzdesi ya da 720p'ye göre sayı (30)
# text_color = "#FFFFFF"
# text_opacity = 1.0
# background_color = "#000000"  # cam kutunun tonu
# background_opacity = 0.45   # 0 = ton yok
# box = true                  # false: kutu çizilmez
# corner_radius = 0.5         # em (yazı boyunun katı), 0-2
# padding_x = 0.7             # em, 0-3
# padding_y = 0.3             # em, 0-3
# blur = 24                   # 0-40; kutu arkasındaki video bulanıklığı (GPU gerekir)
# border_opacity = 0.15       # cam kutunun ince beyaz kenarı
# edge = "shadow"             # "none", "outline" ya da "shadow"
# position = "bottom"         # "bottom" ya da "top"
# margin = 24
# controls_px = 100           # oynatıcı kontrol çubuğunun piksel yüksekliği
# Eski anahtarlar (style, back_color, margin_y) hâlâ okunur.

# Altyazı yerleşimi (profesyonel altyazı kuralları): uzun cümleler en çok
# max_lines satırlık ardışık altyazılara bölünür.
# [layout]
# max_lines = 2
# max_chars_per_line = 42
# max_cps = 17            # okuma hızı sınırı (aşılırsa yalnız CHEVREN_DEBUG uyarır)
# min_duration_ms = 1000
# max_duration_ms = 7000
# chain_gap_ms = 500      # bundan kısa boşluklar kapatılır (altyazılar bitişik olur)

# Altyazısı olmayan (ya da yalnız otomatik altyazılı) videolarda konuşmayı bu
# bilgisayarda tanıyan Whisper. Modeller `chevren model list` ile görülür.
# [whisper]
# enabled = true
# model = "large-v3-turbo-q5_0"
# use_gpu = true             # cuda/vulkan ile derlendiyse GPU kullanılır
# window_secs = 30           # bir seferde çözümlenen ses uzunluğu
# lookahead_secs = 120       # izleme noktasının en çok bu kadar ilerisi çözümlenir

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
# İstek başına zaman aşımı (sn); dolunca sıradaki modele geçilir. Varsayılan 40.
# timeout_secs = 40
# Bu motorun istek boyutları (varsayılan: profil; bulutta yukarıdaki genel değerler).
# batch_lines = 120
# first_batch_lines = 8
# Model başına dakikalık / günlük istek sınırı (0 = sınırsız). Ücretsiz Gemini
# katmanındaki bilinen modeller için hazır değerler vardır (örn. flash-lite 15/500,
# diğer flash modeller 5/20); kendi planına göre buradan değiştir. Sınıra gelen
# istek 429 yemeden bekler; günlük hak bitince model o gün atlanır (gün
# Pasifik saatiyle gece yarısı sıfırlanır). Noktalı model adları tırnak ister.
# [engines.rpm]
# "gemini-3.6-flash" = 5
# [engines.rpd]
# "gemini-3.6-flash" = 20
#
# [[engines]]
# kind = "openai_compat"
# base_url = "http://localhost:11434/v1"
# models = ["YOUR_MODEL_NAME"]
# api_keys = []
# localhost / 127.0.0.1 / ::1 adresi "local" profil sayılır (küçük istekler, 180 sn
# zaman aşımı, istek sınırı yok); başka bir adres için profile = "local" yaz.
# profile = "local"
# batch_lines = 20
# first_batch_lines = 4
# timeout_secs = 180
"##;

pub const ERR_NO_CAPTIONS: &str = "bu videoda kullanılabilir altyazı yok; konuşmayı Whisper ile çözmek için ayar dosyasında [whisper] enabled = true yap";
pub const ERR_NO_ENGINE: &str = "çeviri motoru ayarlı değil; ayar dosyasının yerini `chevren config path` ile öğrenip en az bir [[engines]] bloğu ekle";
/// YouTube refused without a signed-in session ("confirm you're not a bot").
pub const ERR_YT_SIGN_IN: &str =
    "YouTube giriş istiyor. Ayarlar → YouTube oturumu'ndan tarayıcını seç.";
pub const ERR_YTDLP_MISSING: &str = "yt-dlp bulunamadı; kurup tekrar dene";
pub const ERR_MPV_MISSING: &str = "mpv bulunamadı; kurup tekrar dene (ya da --no-play kullan)";
pub const ERR_PLAYER_UNSUPPORTED: &str = "oynatıcı bu platformda desteklenmiyor; --no-play kullan";
/// GUI: shown when libmpv is missing and the video opens in a separate mpv window.
pub const INFO_VIDEO_EXTERNAL: &str = "Video ayrı pencerede açıldı.";
pub const INFO_FIRST_SUB: &str = "ilk altyazı";
pub const INFO_INTERRUPTED: &str =
    "kesildi: sonlandırma sinyali alındı; çevrilen kısım önbellekte, sonraki açılışta sürer.";
pub const INFO_UNTRANSLATED: &str = "çevrilemeyen satır";
pub const INFO_CACHE_EMPTY: &str = "önbellek boş";
pub const INFO_CACHE_CLEARED: &str = "silinen video";

pub const CACHE_COL_ID: &str = "KİMLİK";
pub const CACHE_COL_TITLE: &str = "BAŞLIK";
pub const CACHE_COL_LANGS: &str = "DİLLER";
pub const CACHE_COL_KIND: &str = "KAYNAK";
pub const CACHE_COL_SIZE: &str = "BOYUT";
pub const CACHE_COL_UPDATED: &str = "GÜNCELLEME (UTC)";
pub const CACHE_PARTIAL: &str = "(kısmi)";
pub const CACHE_LEGACY: &str = "eski";
pub const CACHE_ASK_CLEAR: &str = "Tüm önbellek silinsin mi? [y/N]";
pub const INFO_CACHE_ABORTED: &str = "vazgeçildi; hiçbir şey silinmedi";
pub const INFO_REFRESH_KEPT_PREV: &str =
    "önceki tamamlanmış sürüm .prev.srt olarak saklandı (geri almak için: chevren cache restore)";

/// Turkish label for a stored source kind.
pub fn kind_label(kind: &str) -> &str {
    match kind {
        "channel" => "kanal",
        "auto" => "otomatik",
        "whisper" => "whisper",
        "mixed" => "karma",
        other => other,
    }
}
pub fn err_app_file(detail: &str) -> String {
    format!("app.toml okunamadı ({detail}); dosyayı düzelt ya da sil")
}
pub const ERR_THUMB_ID: &str = "küçük resim için geçersiz video kimliği";
pub const ERR_THUMB_SIZE: &str = "küçük resim çok büyük";
pub fn err_thumb_fetch(detail: &str) -> String {
    format!("küçük resim indirilemedi: {detail}")
}
pub fn err_cache_not_found(id: &str) -> String {
    format!("önbellekte \"{id}\" yok; `chevren cache list` ile bak")
}
pub fn err_cache_no_lang(id: &str, lang: &str) -> String {
    format!("\"{id}\" için \"{lang}\" altyazısı önbellekte yok")
}
pub fn err_cache_no_prev(id: &str, lang: &str) -> String {
    format!("\"{id}\" için \"{lang}\" önceki sürümü yok (.prev.srt)")
}
pub fn info_cache_removed_video(id: &str) -> String {
    format!("silindi: {id} (tüm video)")
}
pub fn info_cache_removed_files(id: &str, files: &str) -> String {
    format!("silindi: {id}: {files}")
}
pub fn info_cache_exported(lang: &str, out: &str) -> String {
    format!("{lang} altyazısı yazıldı: {out}")
}
pub fn info_cache_restored(id: &str, lang: &str, complete: bool) -> String {
    let state = if complete { "tamamlanmış" } else { "kısmi" };
    format!("{id}/{lang}: önceki sürüm geri alındı ({state}); şimdiki sürüm .prev.srt oldu")
}

pub fn err_bad_color(key: &str, value: &str) -> String {
    format!(
        "[subtitle] {key}: geçersiz renk \"{value}\"; #RRGGBB biçiminde olmalı (örn. \"#FFFFFF\")"
    )
}
pub fn err_bad_opacity(key: &str, value: f32) -> String {
    format!("[subtitle] {key}: geçersiz opaklık {value}; 0.0 ile 1.0 arasında olmalı")
}
pub fn err_bad_choice(key: &str, value: &str, allowed: &str) -> String {
    format!("[subtitle] {key}: geçersiz değer \"{value}\"; şunlardan biri olmalı: {allowed}")
}
pub fn err_bad_blur(value: u32) -> String {
    format!("[subtitle] blur: geçersiz değer {value}; 0 ile 40 arasında olmalı")
}
pub fn err_bad_controls_px(value: u32, max: u32) -> String {
    format!("[subtitle] controls_px: geçersiz değer {value}; 0 ile {max} arasında olmalı")
}
pub fn err_bad_range(key: &str, value: f32, min: f32, max: f32) -> String {
    format!("[subtitle] {key}: geçersiz değer {value}; {min} ile {max} arasında olmalı")
}
pub fn err_bad_size(value: &str) -> String {
    format!(
        "[subtitle] font_size: geçersiz değer \"{value}\"; 6-200 arası bir sayı ya da \"%1-%20\" biçiminde (örn. \"4.2%\") olmalı"
    )
}

/// Printed once on stderr when the glass shader cannot be used and the
/// subtitles fall back to mpv's own square background box.
pub fn warn_glass_fallback(reason: &str) -> String {
    format!("chevren: cam efekti kullanılamadı ({reason}); altyazı düz kutu arka planına geçti")
}

/// Printed once on stderr when every engine slot is dead (quota spent).
/// Printed when a 429 makes the run wait (`secs` seconds) before retrying.
pub fn info_rate_wait(model: &str, secs: u64) -> String {
    format!("chevren: {model} istek sınırına takıldı; {secs} sn bekleniyor")
}

pub const WARN_QUOTA_EXHAUSTED: &str = "chevren: çeviri kotası doldu; kalan satırlar kaynak dilde, daha sonra `chevren <url>` ile devam edilebilir";

/// Printed on stderr when an unfinished run is continued from its cache.
pub fn info_resuming(windows_done: usize, lines: usize) -> String {
    format!(
        "chevren: önbellekten devam ediliyor ({windows_done} Whisper penceresi hazır, {lines} satır yeniden çevrilecek)"
    )
}

/// Printed on stderr when mpv never loaded the newest subtitle batch.
pub const WARN_LAST_RELOAD_FAILED: &str =
    "chevren: son altyazı parçası oynatıcıya yüklenemedi; önbellek tamamlandı sayılmadı";

pub const MODEL_INSTALLED: &str = "kurulu";
pub const MODEL_NOT_INSTALLED: &str = "kurulu değil";
pub const INFO_MODEL_READY: &str = "model hazır";

pub fn err_model_unknown(name: &str) -> String {
    format!("bilinmeyen model \"{name}\"; `chevren model list` ile seçenekleri gör")
}
pub fn err_session_runtime(detail: &str) -> String {
    format!("Çeviri başlatılamadı: {detail}")
}
pub fn err_model_missing(name: &str) -> String {
    format!("Whisper modeli \"{name}\" kurulu değil; `chevren model get {name}` ile indir")
}
pub fn err_model_declined(name: &str) -> String {
    format!("model \"{name}\" indirilmedi; `chevren model get {name}` ile sonra indirebilirsin")
}
pub fn err_model_sha(name: &str) -> String {
    format!(
        "model \"{name}\" indirildi ama SHA-256 doğrulaması tutmadı; dosya silindi, tekrar dene"
    )
}
pub fn err_model_http(detail: &str) -> String {
    format!("model indirilemedi: {detail}")
}
pub fn err_model_io(detail: &str) -> String {
    format!("model dosyası hatası: {detail}")
}
pub const MODEL_LOCKED: &str = "başka bir indirme bu modeli zaten indiriyor";
pub const MODEL_TOO_LARGE: &str = "sunucu beklenenden büyük dosya gönderdi; indirme durduruldu";
pub fn model_ask_download(name: &str, size: &str) -> String {
    format!("{name} (~{size}) indirilsin mi? [y/N]")
}
pub fn model_progress(name: &str, done: u64, total: u64) -> String {
    let pct = (done * 100).checked_div(total).unwrap_or(0);
    format!(
        "{name}: {} / {} MB (%{pct})",
        done / 1_000_000,
        total / 1_000_000
    )
}

pub fn warn_whisper_unavailable(detail: &str) -> String {
    format!("chevren: Whisper kullanılamadı ({detail}); yalnız otomatik altyazı çevriliyor")
}
/// Whisper could not reserve its working memory (GPU memory taken by another program).
pub fn err_whisper_state(detail: &str) -> String {
    format!(
        "Whisper çalışma belleği ayrılamadı ({detail}); ekran kartı belleği başka programlarca dolu olabilir, `use_gpu = false` dene"
    )
}
pub fn warn_whisper_stopped(detail: &str) -> String {
    format!("chevren: Whisper durdu: {detail}")
}
pub fn err_cache_bad_json(path: &str, detail: &str) -> String {
    format!("{path}: bozuk JSON: {detail}")
}
pub fn err_cache_bad_version(path: &str, found: &str, expected: u32) -> String {
    format!("{path}: desteklenmeyen önbellek sürümü {found} (beklenen {expected})")
}
pub fn err_cache_bad_content(path: &str, detail: &str) -> String {
    format!("{path}: bozuk içerik: {detail}")
}
pub fn err_asr(detail: &str) -> String {
    format!("konuşma tanıma hatası: {detail}")
}
pub fn err_audio(detail: &str) -> String {
    format!("ses okunamadı: {detail}")
}

pub const ERR_LINK_TOO_LONG: &str = "chevren:// bağlantısı çok uzun";
pub const ERR_LINK_SHAPE: &str =
    "geçersiz chevren:// bağlantısı (beklenen: chevren://open?v=<11 karakterlik id>&t=<saniye>)";
pub const ERR_LINK_ID: &str = "chevren:// bağlantısında video kimliği (v) geçersiz";
pub const ERR_LINK_TIME: &str =
    "chevren:// bağlantısında başlangıç zamanı (t) geçersiz; 0 ile 86400 arasında tam sayı olmalı";
pub fn err_link_param(name: &str) -> String {
    format!("chevren:// bağlantısında kabul edilmeyen ya da tekrarlanan parametre: \"{name}\"")
}

pub const ERR_SETUP_NO_HOME: &str = "ev dizini bulunamadı";
pub const ERR_SETUP_UNSUPPORTED: &str = "bu özellik bu platformda desteklenmiyor";
pub const INFO_SETUP_WROTE: &str = "yazıldı";
pub const INFO_SETUP_DB_UPDATED: &str = "masaüstü veritabanı güncellendi";
pub const INFO_SETUP_MIME_SET: &str = "chevren:// bağlantıları artık chevren ile açılır";
pub const INFO_SETUP_URL_DONE: &str = "kurulum tamam; geri almak için: chevren setup --remove";
pub const INFO_SETUP_URL_REMOVED: &str = "chevren:// kaydı silindi";
pub const INFO_SETUP_URL_NOT_FOUND: &str = "chevren:// kaydı zaten yok";
pub const INFO_SETUP_WATCH_DONE: &str = "pano izleyici servisi açıldı ve her oturumda başlar; kapatmak için: chevren setup --watch --remove";
pub const INFO_SETUP_WATCH_REMOVED: &str = "pano izleyici servisi kapatıldı ve silindi";
pub const INFO_SETUP_WATCH_NOT_FOUND: &str = "pano izleyici servisi zaten yok";
pub fn err_setup_cmd(cmd: &str, detail: &str) -> String {
    format!("`{cmd}` çalışmadı: {detail}")
}

pub const ERR_WATCH_UNSUPPORTED: &str = "pano izleme yalnız Linux'ta (Wayland) desteklenir";
pub fn err_watch_missing(cmd: &str, hint: &str) -> String {
    format!("`{cmd}` bulunamadı; {hint}")
}
pub const HINT_WL_PASTE: &str = "wl-clipboard paketini kur (Wayland gerekir)";
pub const HINT_NOTIFY_SEND: &str = "libnotify paketini kur ve bir bildirim servisi çalıştır";
pub const INFO_WATCH_STARTED: &str =
    "pano izleniyor; YouTube linki kopyalayınca sorulacak (Ctrl+C ile çık)";
pub fn watch_question(title_or_id: &str) -> String {
    format!("{title_or_id} çevrilsin mi?")
}
pub const WATCH_ACTION_LABEL: &str = "Aç";

pub const UNINSTALL_HEADER: &str = "Silinecek kişisel veriler:";
pub const UNINSTALL_NOTHING: &str = "silinecek kişisel veri yok";
pub const UNINSTALL_ASK: &str = "Bunların hepsi silinsin mi? [y/N]";
pub const UNINSTALL_NEEDS_YES: &str =
    "etkileşimli terminal yok; silmek için --yes ver (hiçbir şey silinmedi)";
pub const UNINSTALL_MIME_CLEANED: &str = "mimeapps.list içindeki chevren:// kaydı temizlendi";
pub const UNINSTALL_PACKAGE_HINT: &str =
    "program dosyalarını paket yöneticisi kaldırır (ör. pacman -R chevren)";
pub fn uninstall_done(n: usize) -> String {
    format!("{n} öğe silindi")
}
pub const CACHE_CLEAR_NEEDS_YES: &str =
    "etkileşimli terminal yok; önbelleği silmek için --yes ver (hiçbir şey silinmedi)";
pub fn err_cache_reserved(name: &str) -> String {
    format!("\"{name}\" chevren'in iç klasörü; video değil, silinemez")
}
pub const ERR_SETUP_BAD_EXE_PATH: &str =
    "program yolu boş ya da satır sonu/NUL karakteri içeriyor; kurulum yapılamadı";
pub fn err_uninstall_unsafe(path: &str) -> String {
    format!("güvenlik: chevren'e ait görünmeyen yol silinmez: {path}")
}

pub fn warn_overrides_unreadable(why: &str) -> String {
    format!("uyarı: altyazı ayar dosyası okunamadı, yok sayıldı: {why}")
}
pub fn osd_sub_height(margin: u32) -> String {
    format!("Altyazı yüksekliği: {margin}")
}
pub fn osd_sub_size(size: f32) -> String {
    format!("Altyazı boyutu: {size:.0}")
}
pub fn warn_overrides_not_saved(why: &str) -> String {
    format!("uyarı: altyazı ayarı kaydedilemedi, dosya olduğu gibi bırakıldı: {why}")
}
pub fn osd_sub_height_pending(margin: u32) -> String {
    format!("Altyazı yüksekliği: {margin} (kontrol çubuğu kapanınca görünür)")
}

// `chevren usage`: per-model daily request counts and limits.
pub const USAGE_COL_ENGINE: &str = "MOTOR";
pub const USAGE_COL_MODEL: &str = "MODEL";
pub const USAGE_COL_PROFILE: &str = "PROFİL";
pub const USAGE_COL_KEY: &str = "ANAHTAR";
pub const USAGE_COL_USED: &str = "BUGÜN";
pub const USAGE_COL_REMAINING: &str = "KALAN";
pub const USAGE_COL_RPD: &str = "GÜNLÜK SINIR";
pub const USAGE_COL_RPM: &str = "DAKİKALIK SINIR";
pub const USAGE_FULL: &str = "dolu (429)";
pub const USAGE_UNLIMITED: &str = "sınırsız";
pub const USAGE_NO_SLOTS: &str = "ayarda hiç model yok";
pub const USAGE_NOTE: &str = "not: sayaç yalnız chevren'in kendi isteklerini bilir; aynı anahtarı başka araç kullanıyorsa Google AI Studio'daki sayı daha yüksek olabilir. Gemini kalan kotayı bildirmez; \"dolu\" bir model 429 ile bugünlük bittiği anlaşılan modeldir.";
pub fn usage_reset(local_time: &str, in_hours: i64, in_minutes: i64) -> String {
    format!(
        "kota sıfırlanması (Pasifik gece yarısı): {local_time} yerel saat, {in_hours} sa {in_minutes} dk sonra"
    )
}

// Measured translation quality (`model_quality`), used by the usage table and GUI tooltips.
pub fn quality_tooltip(
    overall: f64,
    rank: u32,
    of: usize,
    lines: u32,
    judges: usize,
    measured: &str,
) -> String {
    let o = format!("{overall:.1}").replace('.', ",");
    format!(
        "Türkçe çeviri: {o}/10 · {rank}. sıra / {of} · {lines} satır, {judges} Claude hakemi (kör) · {measured}"
    )
}
pub fn quality_tooltip_unmeasured(note: &str, measured: &str) -> String {
    format!("Türkçe çeviri: {note} · {measured}")
}
pub fn usage_col_quality(source: &str, target: &str) -> String {
    format!(
        "KALİTE ({}→{})",
        source.to_uppercase(),
        target.to_uppercase()
    )
}
pub fn usage_quality_cell(overall: f64, rank: u32, of: usize) -> String {
    format!(
        "{}/10 ({rank}/{of})",
        format!("{overall:.1}").replace('.', ",")
    )
}
pub const USAGE_QUALITY_UNMEASURED: &str = "ölçülemedi";

/// YouTube session test (Dene): took longer than the time limit.
pub const PROBE_TIMEOUT: &str = "Deneme zaman aşımına uğradı.";
/// YouTube session test: yt-dlp could not be started.
pub const PROBE_START_FAILED: &str = "yt-dlp başlatılamadı.";
/// YouTube session test: yt-dlp found no playable format.
pub const PROBE_NO_FORMATS: &str =
    "yt-dlp bu oturumla video bulamadı; yt-dlp güncellemesi gerekebilir.";
/// YouTube session test: yt-dlp failed without an error text.
pub const PROBE_FAILED: &str = "yt-dlp hata verdi (ayrıntı yok).";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_message_names_the_signal_not_the_player() {
        // `--no-play` runs have no player; only a signal ends a run this way.
        assert!(INFO_INTERRUPTED.contains("sinyal"));
        assert!(!INFO_INTERRUPTED.contains("oynatıcı"));
    }
}
