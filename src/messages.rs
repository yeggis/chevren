//! User-facing messages in both interface languages (Turkish and English), collected in one place.

use crate::i18n::{Lang, texts};

/// Display label of a stored source kind.
pub fn kind_label(kind: &str) -> &str {
    match (crate::i18n::lang(), kind) {
        (Lang::Tr, "channel") => "kanal",
        (Lang::Tr, "auto") => "otomatik",
        (Lang::Tr, "mixed") => "karma",
        (Lang::En, "mixed") => "mixed",
        (Lang::En, "auto") => "auto",
        (Lang::En, "channel") => "channel",
        (_, "whisper") => "whisper",
        (_, other) => other,
    }
}
/// A browser profile with no name of its own: "Profil 2" / "Profile 2".
pub fn profile_n(n: usize) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("Profil {n}"),
        Lang::En => format!("Profile {n}"),
    }
}

pub fn err_app_file(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("app.toml okunamadı ({detail}); dosyayı düzelt ya da sil"),
        Lang::En => format!("app.toml could not be read ({detail}); fix the file or delete it"),
    }
}
pub fn err_thumb_fetch(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("küçük resim indirilemedi: {detail}"),
        Lang::En => format!("could not download the thumbnail: {detail}"),
    }
}
pub fn err_cache_not_found(id: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("önbellekte \"{id}\" yok; `chevren cache list` ile bak"),
        Lang::En => format!("\"{id}\" is not in the cache; see `chevren cache list`"),
    }
}
pub fn err_cache_no_lang(id: &str, lang: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("\"{id}\" için \"{lang}\" altyazısı önbellekte yok"),
        Lang::En => format!("no \"{lang}\" subtitles for \"{id}\" in the cache"),
    }
}
pub fn err_cache_no_prev(id: &str, lang: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("\"{id}\" için \"{lang}\" önceki sürümü yok (.prev.srt)"),
        Lang::En => format!("\"{id}\" has no previous \"{lang}\" version (.prev.srt)"),
    }
}
pub fn info_cache_removed_video(id: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("silindi: {id} (tüm video)"),
        Lang::En => format!("deleted: {id} (whole video)"),
    }
}
pub fn info_cache_removed_files(id: &str, files: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("silindi: {id}: {files}"),
        Lang::En => format!("deleted: {id}: {files}"),
    }
}
pub fn info_cache_exported(lang: &str, out: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("{lang} altyazısı yazıldı: {out}"),
        Lang::En => format!("{lang} subtitles written: {out}"),
    }
}
pub fn info_cache_restored(id: &str, lang: &str, complete: bool) -> String {
    match crate::i18n::lang() {
        Lang::Tr => {
            let state = if complete { "tamamlanmış" } else { "kısmi" };
            format!("{id}/{lang}: önceki sürüm geri alındı ({state}); şimdiki sürüm .prev.srt oldu")
        }
        Lang::En => {
            let state = if complete { "complete" } else { "partial" };
            format!(
                "{id}/{lang}: previous version restored ({state}); the current version became .prev.srt"
            )
        }
    }
}

pub fn err_bad_color(key: &str, value: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "[subtitle] {key}: geçersiz renk \"{value}\"; #RRGGBB biçiminde olmalı (örn. \"#FFFFFF\")"
        ),
        Lang::En => format!(
            "[subtitle] {key}: invalid color \"{value}\"; it must look like #RRGGBB (e.g. \"#FFFFFF\")"
        ),
    }
}
pub fn err_bad_opacity(key: &str, value: f32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => {
            format!("[subtitle] {key}: geçersiz opaklık {value}; 0.0 ile 1.0 arasında olmalı")
        }
        Lang::En => {
            format!("[subtitle] {key}: invalid opacity {value}; it must be between 0.0 and 1.0")
        }
    }
}
pub fn err_bad_choice(key: &str, value: &str, allowed: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "[subtitle] {key}: geçersiz değer \"{value}\"; şunlardan biri olmalı: {allowed}"
        ),
        Lang::En => {
            format!("[subtitle] {key}: invalid value \"{value}\"; it must be one of: {allowed}")
        }
    }
}
pub fn err_bad_blur(value: u32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("[subtitle] blur: geçersiz değer {value}; 0 ile 40 arasında olmalı"),
        Lang::En => format!("[subtitle] blur: invalid value {value}; it must be between 0 and 40"),
    }
}
pub fn err_bad_controls_px(value: u32, max: u32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => {
            format!("[subtitle] controls_px: geçersiz değer {value}; 0 ile {max} arasında olmalı")
        }
        Lang::En => {
            format!("[subtitle] controls_px: invalid value {value}; it must be between 0 and {max}")
        }
    }
}
pub fn err_bad_range(key: &str, value: f32, min: f32, max: f32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => {
            format!("[subtitle] {key}: geçersiz değer {value}; {min} ile {max} arasında olmalı")
        }
        Lang::En => {
            format!("[subtitle] {key}: invalid value {value}; it must be between {min} and {max}")
        }
    }
}
pub fn err_bad_size(value: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "[subtitle] font_size: geçersiz değer \"{value}\"; 6-200 arası bir sayı ya da \"%1-%20\" biçiminde (örn. \"4.2%\") olmalı"
        ),
        Lang::En => format!(
            "[subtitle] font_size: invalid value \"{value}\"; it must be a number from 6 to 200 or a percentage like \"1%-20%\" (e.g. \"4.2%\")"
        ),
    }
}

/// Printed once on stderr when the glass shader cannot be used and the
/// subtitles fall back to mpv's own square background box.
pub fn warn_glass_fallback(reason: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "chevren: cam efekti kullanılamadı ({reason}); altyazı düz kutu arka planına geçti"
        ),
        Lang::En => format!(
            "chevren: the glass effect is not available ({reason}); subtitles fell back to a plain box background"
        ),
    }
}

/// Printed when a 429 makes the run wait (`secs` seconds) before retrying.
pub fn info_rate_wait(model: &str, secs: u64) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("chevren: {model} istek sınırına takıldı; {secs} sn bekleniyor"),
        Lang::En => format!("chevren: {model} hit its request limit; waiting {secs} s"),
    }
}

/// Printed on stderr when an unfinished run is continued from its cache.
pub fn info_resuming(windows_done: usize, lines: usize) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "chevren: önbellekten devam ediliyor ({windows_done} Whisper penceresi hazır, {lines} satır yeniden çevrilecek)"
        ),
        Lang::En => format!(
            "chevren: continuing from the cache ({windows_done} Whisper windows ready, {lines} lines will be translated again)"
        ),
    }
}

pub fn err_model_unknown(name: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => {
            format!("bilinmeyen model \"{name}\"; `chevren model list` ile seçenekleri gör")
        }
        Lang::En => format!("unknown model \"{name}\"; see the options with `chevren model list`"),
    }
}
pub fn err_session_runtime(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("Çeviri başlatılamadı: {detail}"),
        Lang::En => format!("Could not start the translation: {detail}"),
    }
}
pub fn err_model_missing(name: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => {
            format!("Whisper modeli \"{name}\" kurulu değil; `chevren model get {name}` ile indir")
        }
        Lang::En => format!(
            "The Whisper model \"{name}\" is not installed; download it with `chevren model get {name}`"
        ),
    }
}
pub fn err_model_declined(name: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "model \"{name}\" indirilmedi; `chevren model get {name}` ile sonra indirebilirsin"
        ),
        Lang::En => format!(
            "model \"{name}\" was not downloaded; you can download it later with `chevren model get {name}`"
        ),
    }
}
pub fn err_model_sha(name: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "model \"{name}\" indirildi ama SHA-256 doğrulaması tutmadı; dosya silindi, tekrar dene"
        ),
        Lang::En => format!(
            "model \"{name}\" was downloaded but its SHA-256 check failed; the file was deleted, try again"
        ),
    }
}
pub fn err_model_http(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("model indirilemedi: {detail}"),
        Lang::En => format!("could not download the model: {detail}"),
    }
}
pub fn err_model_io(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("model dosyası hatası: {detail}"),
        Lang::En => format!("model file error: {detail}"),
    }
}
pub fn model_ask_download(name: &str, size: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("{name} (~{size}) indirilsin mi? [y/N]"),
        Lang::En => format!("Download {name} (~{size})? [y/N]"),
    }
}
pub fn model_progress(name: &str, done: u64, total: u64) -> String {
    let pct = (done * 100).checked_div(total).unwrap_or(0);
    let (d, t) = (done / 1_000_000, total / 1_000_000);
    match crate::i18n::lang() {
        Lang::Tr => format!("{name}: {d} / {t} MB (%{pct})"),
        Lang::En => format!("{name}: {d} / {t} MB ({pct}%)"),
    }
}

pub fn warn_whisper_unavailable(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => {
            format!("chevren: Whisper kullanılamadı ({detail}); yalnız otomatik altyazı çevriliyor")
        }
        Lang::En => format!(
            "chevren: Whisper is not available ({detail}); only automatic subtitles are translated"
        ),
    }
}
/// Whisper could not reserve its working memory (GPU memory taken by another program).
pub fn err_whisper_state(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "Whisper çalışma belleği ayrılamadı ({detail}); ekran kartı belleği başka programlarca dolu olabilir, `use_gpu = false` dene"
        ),
        Lang::En => format!(
            "Whisper could not reserve its working memory ({detail}); graphics memory may be full from other programs, try `use_gpu = false`"
        ),
    }
}
pub fn warn_whisper_stopped(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("chevren: Whisper durdu: {detail}"),
        Lang::En => format!("chevren: Whisper stopped: {detail}"),
    }
}
pub fn err_cache_bad_json(path: &str, detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("{path}: bozuk JSON: {detail}"),
        Lang::En => format!("{path}: broken JSON: {detail}"),
    }
}
pub fn err_cache_bad_version(path: &str, found: &str, expected: u32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("{path}: desteklenmeyen önbellek sürümü {found} (beklenen {expected})"),
        Lang::En => format!("{path}: unsupported cache version {found} (expected {expected})"),
    }
}
pub fn err_cache_bad_content(path: &str, detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("{path}: bozuk içerik: {detail}"),
        Lang::En => format!("{path}: broken content: {detail}"),
    }
}
pub fn err_asr(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("konuşma tanıma hatası: {detail}"),
        Lang::En => format!("speech recognition error: {detail}"),
    }
}
pub fn err_audio(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("ses okunamadı: {detail}"),
        Lang::En => format!("could not read the audio: {detail}"),
    }
}

pub fn err_link_param(name: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "chevren:// bağlantısında kabul edilmeyen ya da tekrarlanan parametre: \"{name}\""
        ),
        Lang::En => format!("unsupported or repeated parameter in the chevren:// link: \"{name}\""),
    }
}

pub fn err_setup_cmd(cmd: &str, detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("`{cmd}` çalışmadı: {detail}"),
        Lang::En => format!("`{cmd}` failed: {detail}"),
    }
}

pub fn err_watch_missing(cmd: &str, hint: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("`{cmd}` bulunamadı; {hint}"),
        Lang::En => format!("`{cmd}` not found; {hint}"),
    }
}
pub fn watch_question(title_or_id: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("{title_or_id} çevrilsin mi?"),
        Lang::En => format!("Translate {title_or_id}?"),
    }
}

pub fn uninstall_done(n: usize) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("{n} öğe silindi"),
        Lang::En => format!("{n} items deleted"),
    }
}
pub fn err_cache_reserved(name: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("\"{name}\" chevren'in iç klasörü; video değil, silinemez"),
        Lang::En => {
            format!("\"{name}\" is chevren's internal folder, not a video; it cannot be deleted")
        }
    }
}
pub fn err_uninstall_unsafe(path: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("güvenlik: chevren'e ait görünmeyen yol silinmez: {path}"),
        Lang::En => {
            format!("safety: a path that does not look like chevren's own is not deleted: {path}")
        }
    }
}

pub fn warn_overrides_unreadable(why: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("uyarı: altyazı ayar dosyası okunamadı, yok sayıldı: {why}"),
        Lang::En => {
            format!("warning: the subtitle settings file could not be read and was ignored: {why}")
        }
    }
}
pub fn osd_sub_height(margin: u32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("Altyazı yüksekliği: {margin}"),
        Lang::En => format!("Subtitle height: {margin}"),
    }
}
pub fn osd_sub_size(size: f32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("Altyazı boyutu: {size:.0}"),
        Lang::En => format!("Subtitle size: {size:.0}"),
    }
}
pub fn warn_overrides_not_saved(why: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => {
            format!("uyarı: altyazı ayarı kaydedilemedi, dosya olduğu gibi bırakıldı: {why}")
        }
        Lang::En => format!(
            "warning: the subtitle setting could not be saved, the file was left as it was: {why}"
        ),
    }
}
pub fn osd_sub_height_pending(margin: u32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("Altyazı yüksekliği: {margin} (kontrol çubuğu kapanınca görünür)"),
        Lang::En => format!("Subtitle height: {margin} (shows when the control bar closes)"),
    }
}

// `chevren usage`: per-model daily request counts and limits.
pub fn usage_reset(local_time: &str, in_hours: i64, in_minutes: i64) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "kota sıfırlanması (Pasifik gece yarısı): {local_time} yerel saat, {in_hours} sa {in_minutes} dk sonra"
        ),
        Lang::En => format!(
            "quota reset (Pacific midnight): {local_time} local time, in {in_hours} h {in_minutes} min"
        ),
    }
}

// Measured translation quality (`model_quality`), used by the usage table and GUI tooltips.
// Measured translation quality (`model_quality`), used by the usage table and GUI tooltips.
pub fn quality_tooltip(
    overall: f64,
    rank: u32,
    of: usize,
    lines: u32,
    judges: usize,
    measured: &str,
) -> String {
    let o = format!("{overall:.1}");
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "Türkçe çeviri: {}/10 · {rank}. sıra / {of} · {lines} satır, {judges} Claude hakemi (kör) · {measured}",
            o.replace('.', ",")
        ),
        Lang::En => format!(
            "Turkish translation: {o}/10 · rank {rank} of {of} · {lines} lines, {judges} Claude judges (blind) · {measured}"
        ),
    }
}
pub fn quality_tooltip_unmeasured(note: &str, measured: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("Türkçe çeviri: {note} · {measured}"),
        Lang::En => format!("Turkish translation: {note} · {measured}"),
    }
}
pub fn usage_col_quality(source: &str, target: &str) -> String {
    let (s, t) = (source.to_uppercase(), target.to_uppercase());
    match crate::i18n::lang() {
        Lang::Tr => format!("KALİTE ({s}→{t})"),
        Lang::En => format!("QUALITY ({s}→{t})"),
    }
}
pub fn usage_quality_cell(overall: f64, rank: u32, of: usize) -> String {
    let o = format!("{overall:.1}");
    let o = if crate::i18n::lang() == Lang::Tr {
        o.replace('.', ",")
    } else {
        o
    };
    format!("{o}/10 ({rank}/{of})")
}

texts! {
    pub struct Messages;
/// Short program description shown in `--help`.
    about: "YouTube altyazılarını gerçek zamanlı çevirir", "Translates YouTube subtitles in real time";
/// Commented default config file written on first run.
    default_config: r##"# chevren ayar dosyası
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
"##, r##"# chevren config file
# Removed or empty fields fall back to the default.

# Source and target language codes (the --from / --to flags override these).
# source_lang = "en"
# target_lang = "tr"

# Translation batch sizes (defaults for cloud engines; local engines use their
# own profile: first request 4 lines, then 20, timeout 180 s).
# batch_lines = 120
# first_batch_lines = 8
# context_lines = 5
# The most subtitle lines translated together as one sentence.
# max_group_lines = 4

# Proper names that are left untranslated.
# protected_names = []

# Subtitle look (mpv). preset picks a ready-made look; the keys below override
# the preset. Colors are #RRGGBB, opacities 0.0-1.0. Numeric sizes are scaled
# to a 720 pixel height. If the video has embedded subtitles, try
# position = "top".
# [subtitle]
# preset = "glass"            # "glass" (default), "apple", "netflix" or "classic"
# font = "Inter SemiBold"
# font_size = "4.2%"          # percent of the video height, or a number for 720p (30)
# text_color = "#FFFFFF"
# text_opacity = 1.0
# background_color = "#000000"  # tint of the glass box
# background_opacity = 0.45   # 0 = no tint
# box = true                  # false: no box is drawn
# corner_radius = 0.5         # em (multiple of the text size), 0-2
# padding_x = 0.7             # em, 0-3
# padding_y = 0.3             # em, 0-3
# blur = 24                   # 0-40; blur of the video behind the box (needs a GPU)
# border_opacity = 0.15       # the thin white edge of the glass box
# edge = "shadow"             # "none", "outline" or "shadow"
# position = "bottom"         # "bottom" or "top"
# margin = 24
# controls_px = 100           # pixel height of the player's control bar
# The old keys (style, back_color, margin_y) are still read.

# Subtitle layout (professional subtitling rules): long sentences are split
# into consecutive subtitles of at most max_lines lines.
# [layout]
# max_lines = 2
# max_chars_per_line = 42
# max_cps = 17            # reading speed limit (if exceeded, only CHEVREN_DEBUG warns)
# min_duration_ms = 1000
# max_duration_ms = 7000
# chain_gap_ms = 500      # gaps shorter than this are closed (subtitles touch)

# Whisper recognizes the speech on this computer for videos without subtitles
# (or with auto-generated subtitles only). See the models with `chevren model list`.
# [whisper]
# enabled = true
# model = "large-v3-turbo-q5_0"
# use_gpu = true             # the GPU is used if built with cuda/vulkan
# window_secs = 30           # length of audio transcribed at a time
# lookahead_secs = 120       # at most this far ahead of the playhead is transcribed

# Translation engines, tried in order. At least one engine is required.
# Write your keys here; never share them.
#
# [[engines]]
# kind = "gemini"
# The first model is fast, the following ones are backups.
# models = ["gemini-3.5-flash-lite", "gemini-3.6-flash"]
# api_keys = ["YOUR_GEMINI_KEY"]
# Gemini thinking level (not sent if empty; some models do not accept "minimal").
# thinking = "low"
# Timeout per request (s); when it runs out the next model is used. Default 40.
# timeout_secs = 40
# Request sizes of this engine (default: the profile; for cloud, the general values above).
# batch_lines = 120
# first_batch_lines = 8
# Per-model requests per minute / per day limit (0 = unlimited). The known models
# of the free Gemini tier have ready-made values (e.g. flash-lite 15/500, other
# flash models 5/20); change them here to match your own plan. A request at the
# limit waits instead of getting a 429; when the daily allowance is spent the
# model is skipped for that day (the day resets at midnight Pacific time).
# Model names with dots need quotes.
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
# A localhost / 127.0.0.1 / ::1 address counts as the "local" profile (small
# requests, 180 s timeout, no request limit); for another address write profile = "local".
# profile = "local"
# batch_lines = 20
# first_batch_lines = 4
# timeout_secs = 180
"##;
    err_no_captions: "bu videoda kullanılabilir altyazı yok; konuşmayı Whisper ile çözmek için ayar dosyasında [whisper] enabled = true yap", "this video has no usable subtitles; to transcribe the speech with Whisper, set [whisper] enabled = true in the config file";
    err_no_engine: "çeviri motoru ayarlı değil; ayar dosyasının yerini `chevren config path` ile öğrenip en az bir [[engines]] bloğu ekle", "no translation engine is configured; find the config file with `chevren config path` and add at least one [[engines]] block";
/// YouTube refused without a signed-in session ("confirm you're not a bot").
    err_yt_sign_in: "YouTube giriş istiyor. Ayarlar → YouTube oturumu'ndan tarayıcını seç.", "YouTube asks for a sign-in. Choose your browser under Settings → YouTube session.";
    err_ytdlp_missing: "yt-dlp bulunamadı; kurup tekrar dene", "yt-dlp not found; install it and try again";
    err_mpv_missing: "mpv bulunamadı; kurup tekrar dene (ya da --no-play kullan)", "mpv not found; install it and try again (or use --no-play)";
    err_player_unsupported: "oynatıcı bu platformda desteklenmiyor; --no-play kullan", "the player is not supported on this platform; use --no-play";
/// GUI: shown when libmpv is missing and the video opens in a separate mpv window.
    info_video_external: "Video ayrı pencerede açıldı.", "The video opened in a separate window.";
    info_first_sub: "ilk altyazı", "first subtitle";
    info_interrupted: "kesildi: sonlandırma sinyali alındı; çevrilen kısım önbellekte, sonraki açılışta sürer.", "interrupted: termination signal received; the translated part is in the cache and continues next time.";
    info_untranslated: "çevrilemeyen satır", "untranslated lines";
    info_cache_empty: "önbellek boş", "cache is empty";
    info_cache_cleared: "silinen video", "videos deleted";
    cache_col_id: "KİMLİK", "ID";
    cache_col_title: "BAŞLIK", "TITLE";
    cache_col_langs: "DİLLER", "LANGUAGES";
    cache_col_kind: "KAYNAK", "SOURCE";
    cache_col_size: "BOYUT", "SIZE";
    cache_col_updated: "GÜNCELLEME (UTC)", "UPDATED (UTC)";
    cache_partial: "(kısmi)", "(partial)";
    cache_legacy: "eski", "legacy";
    cache_ask_clear: "Tüm önbellek silinsin mi? [y/N]", "Delete the whole cache? [y/N]";
    info_cache_aborted: "vazgeçildi; hiçbir şey silinmedi", "cancelled; nothing was deleted";
    info_refresh_kept_prev: "önceki tamamlanmış sürüm .prev.srt olarak saklandı (geri almak için: chevren cache restore)", "the previous finished version was kept as .prev.srt (to restore it: chevren cache restore)";
    err_thumb_id: "küçük resim için geçersiz video kimliği", "invalid video id for a thumbnail";
    err_thumb_size: "küçük resim çok büyük", "thumbnail is too large";
    warn_quota_exhausted: "chevren: çeviri kotası doldu; kalan satırlar kaynak dilde, daha sonra `chevren <url>` ile devam edilebilir", "chevren: translation quota is used up; the remaining lines stay in the source language, continue later with `chevren <url>`";
/// Printed on stderr when mpv never loaded the newest subtitle batch.
    warn_last_reload_failed: "chevren: son altyazı parçası oynatıcıya yüklenemedi; önbellek tamamlandı sayılmadı", "chevren: the last subtitle part could not be loaded into the player; the cache was not marked complete";
    model_installed: "kurulu", "installed";
    model_not_installed: "kurulu değil", "not installed";
    info_model_ready: "model hazır", "model ready";
    model_locked: "başka bir indirme bu modeli zaten indiriyor", "another download is already fetching this model";
    model_too_large: "sunucu beklenenden büyük dosya gönderdi; indirme durduruldu", "the server sent a file larger than expected; download stopped";
    err_link_too_long: "chevren:// bağlantısı çok uzun", "chevren:// link is too long";
    err_link_shape: "geçersiz chevren:// bağlantısı (beklenen: chevren://open?v=<11 karakterlik id>&t=<saniye>)", "invalid chevren:// link (expected: chevren://open?v=<11-character id>&t=<seconds>)";
    err_link_id: "chevren:// bağlantısında video kimliği (v) geçersiz", "the video id (v) in the chevren:// link is invalid";
    err_link_time: "chevren:// bağlantısında başlangıç zamanı (t) geçersiz; 0 ile 86400 arasında tam sayı olmalı", "the start time (t) in the chevren:// link is invalid; it must be a whole number from 0 to 86400";
    err_setup_no_home: "ev dizini bulunamadı", "home directory not found";
    err_setup_unsupported: "bu özellik bu platformda desteklenmiyor", "this feature is not supported on this platform";
    info_setup_wrote: "yazıldı", "written";
    info_setup_db_updated: "masaüstü veritabanı güncellendi", "desktop database updated";
    info_setup_mime_set: "chevren:// bağlantıları artık chevren ile açılır", "chevren:// links are now opened with chevren";
    info_setup_url_done: "kurulum tamam; geri almak için: chevren setup --remove", "setup done; to undo: chevren setup --remove";
    info_setup_url_removed: "chevren:// kaydı silindi", "chevren:// registration removed";
    info_setup_url_not_found: "chevren:// kaydı zaten yok", "chevren:// registration was already absent";
    info_setup_watch_done: "pano izleyici servisi açıldı ve her oturumda başlar; kapatmak için: chevren setup --watch --remove", "clipboard watcher service enabled and starts every session; to turn it off: chevren setup --watch --remove";
    info_setup_watch_removed: "pano izleyici servisi kapatıldı ve silindi", "clipboard watcher service turned off and deleted";
    info_setup_watch_not_found: "pano izleyici servisi zaten yok", "clipboard watcher service was already absent";
    err_watch_unsupported: "pano izleme yalnız Linux'ta (Wayland) desteklenir", "clipboard watching is only supported on Linux (Wayland)";
    hint_wl_paste: "wl-clipboard paketini kur (Wayland gerekir)", "install the wl-clipboard package (Wayland required)";
    hint_notify_send: "libnotify paketini kur ve bir bildirim servisi çalıştır", "install the libnotify package and run a notification service";
    info_watch_started: "pano izleniyor; YouTube linki kopyalayınca sorulacak (Ctrl+C ile çık)", "watching the clipboard; you will be asked when you copy a YouTube link (Ctrl+C to quit)";
    watch_action_label: "Aç", "Open";
    uninstall_header: "Silinecek kişisel veriler:", "Personal data to be deleted:";
    uninstall_nothing: "silinecek kişisel veri yok", "no personal data to delete";
    uninstall_ask: "Bunların hepsi silinsin mi? [y/N]", "Delete all of these? [y/N]";
    uninstall_needs_yes: "etkileşimli terminal yok; silmek için --yes ver (hiçbir şey silinmedi)", "no interactive terminal; pass --yes to delete (nothing was deleted)";
    uninstall_mime_cleaned: "mimeapps.list içindeki chevren:// kaydı temizlendi", "chevren:// entry in mimeapps.list cleaned up";
    uninstall_package_hint: "program dosyalarını paket yöneticisi kaldırır (ör. pacman -R chevren)", "the package manager removes the program files (e.g. pacman -R chevren)";
    cache_clear_needs_yes: "etkileşimli terminal yok; önbelleği silmek için --yes ver (hiçbir şey silinmedi)", "no interactive terminal; pass --yes to clear the cache (nothing was deleted)";
    err_setup_bad_exe_path: "program yolu boş ya da satır sonu/NUL karakteri içeriyor; kurulum yapılamadı", "the program path is empty or contains a line break/NUL character; setup was not done";
    usage_col_engine: "MOTOR", "ENGINE";
    usage_col_model: "MODEL", "MODEL";
    usage_col_profile: "PROFİL", "PROFILE";
    usage_col_key: "ANAHTAR", "KEY";
    usage_col_used: "BUGÜN", "TODAY";
    usage_col_remaining: "KALAN", "LEFT";
    usage_col_rpd: "GÜNLÜK SINIR", "DAILY LIMIT";
    usage_col_rpm: "DAKİKALIK SINIR", "PER-MINUTE LIMIT";
    usage_full: "dolu (429)", "full (429)";
    usage_unlimited: "sınırsız", "unlimited";
    usage_no_slots: "ayarda hiç model yok", "no models in the config";
    usage_note: "not: sayaç yalnız chevren'in kendi isteklerini bilir; aynı anahtarı başka araç kullanıyorsa Google AI Studio'daki sayı daha yüksek olabilir. Gemini kalan kotayı bildirmez; \"dolu\" bir model 429 ile bugünlük bittiği anlaşılan modeldir.", "note: the counter only knows chevren's own requests; if another tool uses the same key, the number in Google AI Studio may be higher. Gemini does not report the remaining quota; a \"full\" model is one that a 429 showed to be finished for today.";
    usage_quality_unmeasured: "ölçülemedi", "not measured";
/// YouTube session test (Dene): took longer than the time limit.
    probe_timeout: "Deneme zaman aşımına uğradı.", "The test timed out.";
/// YouTube session test: yt-dlp could not be started.
    probe_start_failed: "yt-dlp başlatılamadı.", "yt-dlp could not be started.";
/// YouTube session test: yt-dlp found no playable format.
    probe_no_formats: "yt-dlp bu oturumla video bulamadı; yt-dlp güncellemesi gerekebilir.", "yt-dlp found no video with this session; yt-dlp may need an update.";
/// YouTube session test: yt-dlp failed without an error text.
    probe_failed: "yt-dlp hata verdi (ayrıntı yok).", "yt-dlp failed (no details).";
}

/// The texts in the language in force.
pub fn mx() -> &'static Messages {
    match crate::i18n::lang() {
        crate::i18n::Lang::Tr => &TR,
        crate::i18n::Lang::En => &EN,
    }
}

/// "bulunamadı" (a helper program is not installed).
pub fn err_not_found() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "bulunamadı",
        Lang::En => "not found",
    }
}
/// "zaman aşımı" (a helper program ran too long and was stopped).
pub fn err_timed_out() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "zaman aşımı",
        Lang::En => "timed out",
    }
}
/// "dosya hatası: ..." (an I/O failure).
pub fn err_io(e: &dyn std::fmt::Display) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("dosya hatası: {e}"),
        Lang::En => format!("file error: {e}"),
    }
}
pub fn err_config_text(e: &dyn std::fmt::Display) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("ayar hatası: {e}"),
        Lang::En => format!("config error: {e}"),
    }
}
pub fn err_source_text(e: &dyn std::fmt::Display) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("video bilgisi alınamadı: {e}"),
        Lang::En => format!("could not get the video information: {e}"),
    }
}
pub fn err_player_text(e: &dyn std::fmt::Display) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("oynatıcı hatası: {e}"),
        Lang::En => format!("player error: {e}"),
    }
}
pub fn err_subtitle_text(e: &dyn std::fmt::Display) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("altyazı okunamadı: {e}"),
        Lang::En => format!("could not read the subtitles: {e}"),
    }
}
/// `app.toml` parse failure detail: the line number only, never file content.
pub fn settings_line(line: usize) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("satır {line}"),
        Lang::En => format!("line {line}"),
    }
}
pub fn settings_invalid() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "geçersiz",
        Lang::En => "invalid",
    }
}
pub fn err_auth_browser() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "bilinmeyen tarayıcı",
        Lang::En => "unknown browser",
    }
}
pub fn err_auth_profile() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "geçersiz tarayıcı profili",
        Lang::En => "invalid browser profile",
    }
}
pub fn err_profile_dir_not_absolute() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "klasör yolu mutlak olmalı ve `..` içermemeli",
        Lang::En => "the folder path must be absolute and must not contain `..`",
    }
}
pub fn err_profile_dir_missing() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "böyle bir klasör yok",
        Lang::En => "that folder does not exist",
    }
}
pub fn err_profile_dir_unknown() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "klasörde tarayıcı çerez deposu bulunamadı (cookies.sqlite ya da Cookies)",
        Lang::En => "no browser cookie store found in the folder (cookies.sqlite or Cookies)",
    }
}
pub const TR_CUSTOM_FOLDER: &str = "Özel klasör";
pub const EN_CUSTOM_FOLDER: &str = "Custom folder";
pub fn custom_folder_label() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => TR_CUSTOM_FOLDER,
        Lang::En => EN_CUSTOM_FOLDER,
    }
}
pub fn err_auth_profile_comma() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "profil yolunda virgül olamaz",
        Lang::En => "the profile path must not contain a comma",
    }
}
pub fn err_profile_dir_bad_chars() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "klasör yolunda virgül, `::` ya da denetim karakteri olamaz",
        Lang::En => "the folder path must not contain a comma, `::` or control characters",
    }
}
pub fn err_auth_cookies_path() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "çerez dosyası yolu mutlak olmalı ve `..` içermemeli",
        Lang::En => "the cookies file path must be absolute and must not contain `..`",
    }
}
pub fn err_wl_paste_output() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "wl-paste çıktısı alınamadı",
        Lang::En => "could not read the output of wl-paste",
    }
}
pub fn err_wl_paste_closed(status: &dyn std::fmt::Display) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("beklenmedik şekilde kapandı ({status})"),
        Lang::En => format!("closed unexpectedly ({status})"),
    }
}
pub fn err_libmpv_missing(detail: &str) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("libmpv bulunamadı ({detail})"),
        Lang::En => format!("libmpv not found ({detail})"),
    }
}
pub fn err_mpv_code(code: i32) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!("mpv hatası {code}"),
        Lang::En => format!("mpv error {code}"),
    }
}
pub fn err_mpv_nul() -> &'static str {
    match crate::i18n::lang() {
        Lang::Tr => "NUL içeren mpv argümanı",
        Lang::En => "mpv argument containing NUL",
    }
}
/// "ilk altyazı: 1.2 sn" (time to the first subtitle).
pub fn info_first_sub(secs: f64) -> String {
    match crate::i18n::lang() {
        Lang::Tr => format!(
            "{}: {} sn",
            mx().info_first_sub,
            format!("{secs:.1}").replace('.', ",")
        ),
        Lang::En => format!("{}: {secs:.1} s", mx().info_first_sub),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unnamed_profile_is_numbered_in_the_interface_language() {
        {
            let _g = crate::i18n::test_lock(Lang::Tr);
            assert_eq!(profile_n(2), "Profil 2");
        }
        let _g = crate::i18n::test_lock(Lang::En);
        assert_eq!(profile_n(2), "Profile 2");
    }

    /// Keys whose two texts are the same on purpose (names, symbols, codes).
    const ALLOW_SAME: &[&str] = &["usage_col_model"];

    #[test]
    fn every_key_has_two_real_texts() {
        for (k, tr, en) in Messages::pairs() {
            assert!(!tr.trim().is_empty() && !en.trim().is_empty(), "{k}");
        }
        let same: Vec<_> = Messages::pairs()
            .into_iter()
            .filter(|(k, tr, en)| tr == en && !ALLOW_SAME.contains(k))
            .map(|p| p.0)
            .collect();
        assert!(same.is_empty(), "not translated: {same:?}");
    }

    #[test]
    fn english_has_no_turkish_letters() {
        let bad: Vec<_> = Messages::pairs()
            .into_iter()
            .filter(|(k, _, en)| {
                !ALLOW_SAME.contains(k) && en.chars().any(|c| "çğıöşüİÇĞÖŞÜ".contains(c))
            })
            .map(|p| p.0)
            .collect();
        assert!(bad.is_empty(), "Turkish letters in English text: {bad:?}");
    }

    #[test]
    fn interrupted_message_names_the_signal_not_the_player() {
        // `--no-play` runs have no player; only a signal ends a run this way.
        assert!(TR.info_interrupted.contains("sinyal"));
        assert!(!TR.info_interrupted.contains("oynatıcı"));
        assert!(EN.info_interrupted.contains("signal"));
        assert!(!EN.info_interrupted.contains("player"));
    }

    #[test]
    fn functions_follow_the_language() {
        let en = crate::i18n::test_lock(crate::i18n::Lang::En);
        assert_eq!(
            err_cache_not_found("x"),
            "\"x\" is not in the cache; see `chevren cache list`"
        );
        assert_eq!(kind_label("auto"), "auto");
        assert_eq!(usage_quality_cell(7.94, 1, 5), "7.9/10 (1/5)");
        drop(en);
        let _tr = crate::i18n::test_lock(crate::i18n::Lang::Tr);
        assert_eq!(kind_label("auto"), "otomatik");
        assert_eq!(usage_quality_cell(7.94, 1, 5), "7,9/10 (1/5)");
    }
}
