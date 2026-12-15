//! Interface texts in both languages (Turkish and English, side by side in the
//! `texts!` table; `tx()` picks the one in force) and the type scale. The word
//! "motor" ("engine") does not appear in the interface: model, connection,
//! translated text, translation.

use eframe::egui::{FontFamily, FontId, RichText, TextStyle};

use crate::i18n::{Lang, lang, texts};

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

// Launcher.
/// A finished background run that left lines in the source language.
pub fn job_err_untranslated(n: usize) -> String {
    match lang() {
        Lang::Tr => format!("{n} satır çevrilemedi"),
        Lang::En => format!("{n} {} could not be translated", plural(n, "line", "lines")),
    }
}

// Watch options (the İzle ⌄ menu).
/// Language codes the direction picker offers, in this order.
pub const DIR_LANGS: [&str; 12] = [
    "en", "tr", "de", "fr", "es", "it", "pt", "ru", "ja", "ko", "zh", "ar",
];

// Export.
/// "Kaydedildi · dosya.tr.srt".
pub fn export_saved(name: &str) -> String {
    match lang() {
        Lang::Tr => format!("Kaydedildi · {name}"),
        Lang::En => format!("Saved · {name}"),
    }
}
/// "Dışa aktarılamadı: neden".
pub fn export_failed(why: &str) -> String {
    match lang() {
        Lang::Tr => format!("Dışa aktarılamadı: {why}"),
        Lang::En => format!("Could not export: {why}"),
    }
}

// Delete dialog (per language).
/// "“Başlık”" lead line of the delete dialog.
pub fn delete_lead(title: &str) -> String {
    format!("“{title}”")
}
/// "Türkçe (tamamlanmamış)" or just "Türkçe".
pub fn delete_lang_row(code: &str, complete: bool) -> String {
    if complete {
        lang_name(code)
    } else {
        format!("{} ({})", lang_name(code), tx().delete_lang_partial)
    }
}

/// "n. sırada".
pub fn queued_at(n: usize) -> String {
    match lang() {
        Lang::Tr => format!("{n}. sırada"),
        Lang::En => format!("#{n} in queue"),
    }
}
/// "<Dil adı> hazır".
pub fn lang_ready(code: &str) -> String {
    match lang() {
        Lang::Tr => format!("{} hazır", lang_name(code)),
        Lang::En => format!("{} ready", lang_name(code)),
    }
}

/// "12:40'tan sürdür" / "Resume from 12:40": the Turkish suffix follows how
/// the last number is read aloud.
pub fn resume_from(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let clock = if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    };
    if lang() == Lang::En {
        return format!("Resume from {clock}");
    }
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

pub fn wait_with_secs(what: &str, secs: u64) -> String {
    match lang() {
        Lang::Tr => format!("{what} · {secs} sn"),
        Lang::En => format!("{what} · {secs} s"),
    }
}
pub fn wait_preparing_model(name: &str, secs: u64) -> String {
    match lang() {
        Lang::Tr => format!("{name} hazırlanıyor · {secs} sn"),
        Lang::En => format!("Preparing {name} · {secs} s"),
    }
}
pub fn wait_rate_limit(secs: u64) -> String {
    match lang() {
        Lang::Tr => format!("Kısa bir bekleme · {secs} sn"),
        Lang::En => format!("A short wait · {secs} s"),
    }
}

// Player: model box.
/// "kalite 7,9": a measured score.
pub fn model_quality(overall: f64) -> String {
    match lang() {
        Lang::Tr => format!("kalite {}", dec1(overall)),
        Lang::En => format!("quality {}", dec1(overall)),
    }
}
/// "20 satır ~1 sn": the measured time of a 20-line request.
pub fn model_secs(secs: &str) -> String {
    match lang() {
        Lang::Tr => format!("20 satır {secs} sn"),
        Lang::En => format!("20 lines {secs} s"),
    }
}
pub fn model_quota_left(n: u32) -> String {
    match lang() {
        Lang::Tr => format!("bugün {n} hak"),
        Lang::En => format!("{n} left today"),
    }
}
pub fn retranslate_with_cost(requests: usize) -> String {
    let base = tx().retranslate;
    match lang() {
        Lang::Tr => format!("{base} · ~{requests} istek"),
        Lang::En => format!(
            "{base} · ~{requests} {}",
            plural(requests, "request", "requests")
        ),
    }
}

// Player: short notes.
pub fn toast_volume(v: u32) -> String {
    match lang() {
        Lang::Tr => format!("Ses {v}"),
        Lang::En => format!("Volume {v}"),
    }
}
pub fn toast_sub_size(pct: f32) -> String {
    match lang() {
        Lang::Tr => format!("Altyazı boyutu %{}", dec1(pct as f64)),
        Lang::En => format!("Subtitle size {}%", dec1(pct as f64)),
    }
}
pub fn toast_sub_height(pct: f32) -> String {
    match lang() {
        Lang::Tr => format!("Altyazı yüksekliği %{}", dec1(pct as f64)),
        Lang::En => format!("Subtitle height {}%", dec1(pct as f64)),
    }
}

// Settings.
pub fn set_file_broken(why: &str) -> String {
    match lang() {
        Lang::Tr => format!(
            "app.toml okunamadı ({why}). Düzeltilene kadar buradaki değişiklikler yazılmaz."
        ),
        Lang::En => format!(
            "app.toml could not be read ({why}). Changes made here are not written until it is fixed."
        ),
    }
}

pub fn set_key_del_title(masked: &str) -> String {
    match lang() {
        Lang::Tr => format!("{masked} anahtarı silinsin mi?"),
        Lang::En => format!("Delete the {masked} key?"),
    }
}

pub fn set_measured(overall: f64) -> String {
    format!("{} {}", tx().set_measured, dec1(overall))
}

pub fn set_downloading(pct: u32) -> String {
    match lang() {
        Lang::Tr => format!("İndiriliyor · %{pct}"),
        Lang::En => format!("Downloading · {pct}%"),
    }
}
/// Weak-hardware box: the speech model suggested (not necessarily in use).
pub fn hw_weak_speech_title(name: &str) -> String {
    match lang() {
        Lang::Tr => format!("Önerilen konuşma tanıma: {name}"),
        Lang::En => format!("Suggested speech recognition: {name}"),
    }
}
pub fn set_download_failed_named(name: &str) -> String {
    match lang() {
        Lang::Tr => format!("{name} indirilemedi."),
        Lang::En => format!("{name} could not be downloaded."),
    }
}
pub fn set_model_del_title(name: &str) -> String {
    match lang() {
        Lang::Tr => format!("{name} modeli silinsin mi?"),
        Lang::En => format!("Delete the {name} model?"),
    }
}

/// "Bulundu · 3 model".
pub fn set_found_n(n: usize) -> String {
    match lang() {
        Lang::Tr => format!("Bulundu · {n} model"),
        Lang::En => format!("Found · {n} {}", plural(n, "model", "models")),
    }
}

/// "Ollama bulundu · 3 model".
pub fn fr_found_n(n: usize) -> String {
    match lang() {
        Lang::Tr => format!("Ollama bulundu · {n} model"),
        Lang::En => format!("Ollama found · {n} {}", plural(n, "model", "models")),
    }
}

/// "Kaydet ve başla · 6,6 GB indir" when a model has to be downloaded.
pub fn fr_save_download(size: &str) -> String {
    match lang() {
        Lang::Tr => format!("Kaydet ve başla · {size} indir"),
        Lang::En => format!("Save and start · download {size}"),
    }
}

/// The tag of a model that is not installed yet.
pub fn fr_to_download(size: &str) -> String {
    match lang() {
        Lang::Tr => format!("iner · {size}"),
        Lang::En => format!("downloads · {size}"),
    }
}

/// Progress line while a model is pulled.
pub fn fr_pulling(name: &str, percent: u32, done: &str, total: &str) -> String {
    match lang() {
        Lang::Tr => format!("{name} iniyor · %{percent} · {done} / {total}"),
        Lang::En => format!("Downloading {name} · {percent}% · {done} / {total}"),
    }
}

/// The suggestion line under the hardware summary: a local model fits.
pub fn fr_note_local(name: &str, installed: bool, size: &str) -> String {
    match (lang(), installed) {
        (Lang::Tr, true) => format!(
            "Bu bilgisayarda çeviri {name} ile iyi çalışır ve kurulu. Gemini'yi sonra Ayarlar'dan ekleyebilirsin."
        ),
        (Lang::Tr, false) => format!(
            "Bu bilgisayarda çeviri {name} ile iyi çalışır. Onu seçersen “Kaydet ve başla” ile iner ({size}); Gemini de seçilebilir."
        ),
        (Lang::En, true) => format!(
            "Translation runs well on this computer with {name}, and it is installed. You can add Gemini later in Settings."
        ),
        (Lang::En, false) => format!(
            "Translation runs well on this computer with {name}. If you choose it, “Save and start” downloads it ({size}); Gemini is also an option."
        ),
    }
}

/// A local model would fit, but Ollama is not there.
pub fn fr_note_no_ollama(name: &str) -> String {
    match lang() {
        Lang::Tr => format!(
            "Bu bilgisayarda çeviri {name} ile iyi çalışır ama Ollama bulunamadı. Şimdilik Gemini ile başla."
        ),
        Lang::En => format!(
            "Translation would run well here with {name}, but Ollama was not found. Start with Gemini for now."
        ),
    }
}

/// Status line of a saved key: only what the request counter knows.
pub fn set_key_status(used: Option<u32>, exhausted: bool) -> String {
    match (lang(), used, exhausted) {
        (Lang::Tr, _, true) => "Günlük hak doldu".to_string(),
        (Lang::En, _, true) => "Daily allowance used up".to_string(),
        (Lang::Tr, Some(n), _) if n > 0 => format!("Bugün {n} istek"),
        (Lang::En, Some(n), _) if n > 0 => {
            format!("{n} {} today", plural(n as usize, "request", "requests"))
        }
        (Lang::Tr, _, _) => "Bugün istek yok".to_string(),
        (Lang::En, _, _) => "No requests today".to_string(),
    }
}

/// Tooltip of a settings category.
pub fn set_nav_tip(label: &str) -> String {
    match lang() {
        Lang::Tr => format!("{label} ayarlarını göster"),
        Lang::En => format!("Show the {label} settings"),
    }
}

/// Confirmation hint of the delete-all dialog.
pub fn wipe_prompt() -> String {
    match lang() {
        Lang::Tr => format!("Onaylamak için “{}” yaz.", tx().delete_word),
        Lang::En => format!("Type “{}” to confirm.", tx().delete_word),
    }
}

/// Plain name of a `uninstall::plan` item, in the interface language.
pub fn wipe_label(label: &str) -> &str {
    match label {
        "cache" => tx().wipe_cache,
        "models" => tx().wipe_models,
        "config" => tx().wipe_config,
        "desktop entry" => tx().wipe_desktop,
        "systemd unit" => tx().wipe_service,
        other => other,
    }
}

// YouTube session (settings and the one-time question).
pub fn yt_probe_failed(why: &str) -> String {
    match lang() {
        Lang::Tr => format!("Olmadı: {why}"),
        Lang::En => format!("Failed: {why}"),
    }
}
pub fn yt_ask_body(label: &str) -> String {
    match lang() {
        Lang::Tr => format!("{label} oturumunu kullanayım mı?"),
        Lang::En => format!("Use your {label} session?"),
    }
}

// YouTube session page.
/// "Bu bilgisayarda bulunanlar (n)".
pub fn yt_found(n: usize) -> String {
    match lang() {
        Lang::Tr => format!("Bu bilgisayarda bulunanlar ({n})"),
        Lang::En => format!("Found on this computer ({n})"),
    }
}
/// "Firefox ailesi · profil: Default".
pub fn yt_detail_profile(family: &str, profile: &str) -> String {
    match lang() {
        Lang::Tr => format!("{family} · profil: {profile}"),
        Lang::En => format!("{family} · profile: {profile}"),
    }
}
/// "Firefox ailesi · 2 profil".
pub fn yt_detail_count(family: &str, n: usize) -> String {
    match lang() {
        Lang::Tr => format!("{family} · {n} profil"),
        Lang::En => format!("{family} · {n} {}", plural(n, "profile", "profiles")),
    }
}
/// "2 dk önce denendi" for a trial `secs` seconds ago.
pub fn yt_tried_ago(secs: u64) -> String {
    let (m, h, d) = (secs / 60, secs / 3600, secs / 86_400);
    match lang() {
        Lang::Tr => match secs {
            0..=59 => "az önce denendi".to_string(),
            60..=3599 => format!("{m} dk önce denendi"),
            3600..=86_399 => format!("{h} sa önce denendi"),
            _ => format!("{d} gün önce denendi"),
        },
        Lang::En => match secs {
            0..=59 => "tried just now".to_string(),
            60..=3599 => format!("tried {m} min ago"),
            3600..=86_399 => format!("tried {h} h ago"),
            _ => format!("tried {d} d ago"),
        },
    }
}

// Jobs screen.
pub fn jobs_help(running: usize, queued: usize) -> String {
    let tail = tx().jobs_help_tail;
    match (lang(), running, queued) {
        (_, 0, 0) => tail.to_string(),
        (Lang::Tr, r, 0) => format!("Arka planda {r} video çevriliyor. {tail}"),
        (Lang::Tr, 0, q) => format!("{q} video sırada. {tail}"),
        (Lang::Tr, r, q) => format!("Arka planda {r} video çevriliyor, {q} sırada. {tail}"),
        (Lang::En, r, 0) => format!(
            "Translating {r} {} in the background. {tail}",
            plural(r, "video", "videos")
        ),
        (Lang::En, 0, q) => format!("{q} {} queued. {tail}", plural(q, "video", "videos")),
        (Lang::En, r, q) => format!(
            "Translating {r} {} in the background, {q} queued. {tail}",
            plural(r, "video", "videos")
        ),
    }
}
pub fn jobs_stopped_at(percent: u8) -> String {
    match lang() {
        Lang::Tr => format!("%{percent}'da durdu"),
        Lang::En => format!("stopped at {percent}%"),
    }
}
/// A percentage with one decimal ("%4,2" / "4.2%").
pub fn percent_dec(p: f32) -> String {
    match lang() {
        Lang::Tr => format!("%{}", dec1(p as f64)),
        Lang::En => format!("{}%", dec1(p as f64)),
    }
}
pub fn percent(p: u8) -> String {
    match lang() {
        Lang::Tr => format!("%{p}"),
        Lang::En => format!("{p}%"),
    }
}

// Quota screen.
pub fn quota_of_left(total: u32) -> String {
    match lang() {
        Lang::Tr => format!("/ {total} kaldı"),
        Lang::En => format!("/ {total} left"),
    }
}
pub fn quota_requests(n: u32) -> String {
    match lang() {
        Lang::Tr => format!("{n} istek"),
        Lang::En => format!("{n} {}", plural(n as usize, "request", "requests")),
    }
}
pub fn quota_per_min(n: u32) -> String {
    match lang() {
        Lang::Tr => format!("{n} / dk"),
        Lang::En => format!("{n} / min"),
    }
}
pub fn quota_exhausted(clock: &str) -> String {
    match lang() {
        Lang::Tr => {
            format!("Bugünkü hak bitti. Sıradaki model devralır; hak {clock} saatinde yenilenir.")
        }
        Lang::En => format!(
            "Today's allowance is used up. The next model takes over; it renews at {clock}."
        ),
    }
}
pub fn quota_quality(overall: f64, ranked: usize, rank: u32) -> String {
    match lang() {
        Lang::Tr => format!("{} · {ranked} model içinde {rank}.", dec1(overall)),
        Lang::En => format!("{} · {rank} of {ranked} models", dec1(overall)),
    }
}
/// "11.00 · 7 sa 12 dk sonra" (hours are left out under an hour).
pub fn quota_resets(clock: &str, hours: i64, mins: i64) -> String {
    match (lang(), hours > 0) {
        (Lang::Tr, true) => format!("{clock} · {hours} sa {mins} dk sonra"),
        (Lang::Tr, false) => format!("{clock} · {mins} dk sonra"),
        (Lang::En, true) => format!("{clock} · in {hours} h {mins} min"),
        (Lang::En, false) => format!("{clock} · in {mins} min"),
    }
}
pub fn quota_note(pair: &str) -> String {
    let p = pair.to_uppercase().replace('-', "→");
    match (lang(), p.is_empty()) {
        (Lang::Tr, true) => "Sıra Ayarlar → Model sırası'ndan değişir.".to_string(),
        (Lang::Tr, false) => {
            format!("Sıra Ayarlar → Model sırası'ndan değişir. Kalite puanı {p} ölçümüdür.")
        }
        (Lang::En, true) => "Change the order under Settings → Model order.".to_string(),
        (Lang::En, false) => {
            format!(
                "Change the order under Settings → Model order. Quality score is measured on {p}."
            )
        }
    }
}
/// "Bugün 412 / 500 hak kaldı", or without the total when it is not known.
pub fn quota_line(left: u32, total: Option<u32>) -> String {
    match (lang(), total) {
        (Lang::Tr, Some(t)) => format!("Bugün {left} / {t} hak kaldı"),
        (Lang::Tr, None) => format!("Bugün {left} hak kaldı"),
        (Lang::En, Some(t)) => format!("{left} / {t} left today"),
        (Lang::En, None) => format!("{left} left today"),
    }
}
/// Tooltip text of the rail's ring: "bugün 412/500 kaldı".
pub fn quota_tip(left: u32, total: Option<u32>) -> String {
    match (lang(), total) {
        (Lang::Tr, Some(t)) => format!("bugün {left}/{t} kaldı"),
        (Lang::Tr, None) => format!("bugün {left} kaldı"),
        (Lang::En, Some(t)) => format!("{left}/{t} left today"),
        (Lang::En, None) => format!("{left} left today"),
    }
}

/// Display name of a language code in the interface language ("tr" is
/// "Türkçe" / "Turkish"); an unknown code is shown upper-cased.
pub fn lang_name(code: &str) -> String {
    let code = code.to_lowercase();
    let known = [
        ("en", "İngilizce", "English"),
        ("tr", "Türkçe", "Turkish"),
        ("de", "Almanca", "German"),
        ("fr", "Fransızca", "French"),
        ("es", "İspanyolca", "Spanish"),
        ("it", "İtalyanca", "Italian"),
        ("pt", "Portekizce", "Portuguese"),
        ("ru", "Rusça", "Russian"),
        ("ja", "Japonca", "Japanese"),
        ("ko", "Korece", "Korean"),
        ("zh", "Çince", "Chinese"),
        ("ar", "Arapça", "Arabic"),
    ];
    match known.iter().find(|k| k.0 == code) {
        Some(k) => match lang() {
            Lang::Tr => k.1,
            Lang::En => k.2,
        }
        .to_string(),
        None => code.to_uppercase(),
    }
}

/// One decimal, with the decimal mark of the interface language.
fn dec1(x: f64) -> String {
    let s = format!("{x:.1}");
    match lang() {
        Lang::Tr => s.replace('.', ","),
        Lang::En => s,
    }
}

/// English noun number ("1 video", "2 videos").
fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

texts! {
    pub struct Texts;
    url_hint: "YouTube bağlantısını yapıştır", "Paste a YouTube link";
    open: "İzle", "Watch";
    bad_link: "Bu bir YouTube bağlantısı değil.", "This is not a YouTube link.";
/// Windows: the embedded player does not exist there.
    no_playback: "Bu sistemde video oynatma yok; çeviri yalnız dosyaya yazılır.", "Video playback is not available on this system; the translation is only written to a file.";
    connect_bad_key: "Bu anahtar kabul edilmedi. Kopyalarken eksik kalmış olabilir.", "This key was not accepted. Part of it may be missing from the copy.";
    connect_network: "Bağlantı kurulamadı.", "Could not connect.";
    translation_done: "Çeviri hazır.", "Translation ready.";
    opening: "Açılıyor…", "Opening…";
    back: "Başlatıcıya dön", "Back to launcher";
    recent: "Son izlenenler", "Recently watched";
    recent_loading: "Yükleniyor…", "Loading…";
    recent_empty: "Henüz video yok. Bir bağlantı yapıştır ya da YouTube'daki TR düğmesine bas.", "No videos yet. Paste a link or press the TR button on YouTube.";
    recent_failed: "Önbellek okunamadı.", "Could not read the cache.";
    clipboard_offer: "Panoda", "On the clipboard";
    clipboard_enter: "Enter ile aç", "Press Enter to open";
    menu_restore_prev: "Önceki çeviriye dön", "Go back to the previous translation";
    menu_retranslate: "Yeniden çevir", "Translate again";
    menu_rewrite_whisper: "Konuşma tanımayla yeniden yaz", "Rewrite with speech recognition";
    menu_delete: "Önbellekten sil…", "Delete from cache…";
    menu_open_folder: "Klasörü aç", "Open folder";
    menu_more: "Diğer işlemler", "More actions";
    delete_title: "Önbellekten silinsin mi?", "Delete from cache?";
    delete_body: "Çeviriler ve küçük resim silinir. Geri alınamaz.", "Translations and the thumbnail are deleted. This cannot be undone.";
    delete_confirm: "Sil", "Delete";
    cancel: "Vazgeç", "Cancel";
    action_failed: "İşlem yapılamadı.", "The action failed.";
    enqueue_dup: "Bu video zaten sırada.", "This video is already queued.";
    enqueue_dup_refresh: "Bu video zaten sırada; yeniden çeviri eklenmedi.", "This video is already queued; the re-translation was not added.";
    no_session: "Çeviri oturumu kapalı; uygulamayı yeniden açın.", "The translation session is closed; restart the app.";
/// A background job that needs the speech model, which is not installed.
    job_err_whisper_missing: "Konuşma tanıma modeli yok", "The speech recognition model is missing";
/// A background job that failed without saying why.
    job_err_unknown: "Çeviri tamamlanamadı", "The translation did not finish";
/// Translate-only was asked for something that names no video.
    enqueue_no_id: "Bu bağlantıdan video bulunamadı; YouTube bağlantısı ya da yerel video dosyası yapıştırın.", "No video found in this link; paste a YouTube link or a local video file.";
/// A background job whose video could not be deleted.
    job_err_delete: "Silinemedi", "Could not delete";
    card_running: "Çevriliyor", "Translating";
    card_queued: "Sırada", "Queued";
    card_paused: "Duraklatıldı", "Paused";
    card_cancelled: "İptal edildi", "Cancelled";
    card_error: "Hata", "Error";
    card_pause: "Duraklat", "Pause";
    card_resume: "Sürdür", "Resume";
    card_cancel: "İptal", "Cancel";
    untitled: "Başlıksız video", "Untitled video";
    no_model: "Model seçilmedi", "No model selected";
    lib_title: "Kütüphane", "Library";
    search_hint: "Başlıkta ara", "Search by title";
    search_tip_name: "Ara", "Search";
    search_tip: "Kütüphanede başlığa ve kanal adına göre ara", "Search the library by title and channel name";
    search_clear: "Aramayı temizle", "Clear search";
    search_clear_tip: "Arama kutusunu boşalt", "Empty the search box";
    filter_all: "Tümü", "All";
    filter_running: "Sürüyor", "Running";
    filter_ready: "Hazır", "Ready";
    filter_problem: "Sorunlu", "Problems";
    filter_all_tip: "Bütün videoları göster", "Show all videos";
    filter_running_tip: "Çevrilen, sırada bekleyen ve duraklatılan videolar", "Videos being translated, queued or paused";
    filter_ready_tip: "Çevirisi tamamlanmış videolar", "Videos with a finished translation";
    filter_problem_tip: "Çevirisi hata veren videolar", "Videos whose translation failed";
    card_pause_tip: "Çeviri bekler; sonra sürdürebilirsin", "The translation waits; you can resume it later";
    card_resume_tip: "Çeviriye kaldığı yerden devam et", "Continue the translation where it stopped";
    card_cancel_tip: "Çeviri işini iptal et; çevrilen kısım saklanır", "Cancel the translation job; the translated part is kept";
    settings_tip: "Ayarları aç", "Open settings";
    clipboard_tip: "Panodaki videoyu aç", "Open the video on the clipboard";
    status_tip_name: "Durum", "Status";
    title_tip_name: "Başlık", "Title";
    status_not_translated: "Henüz çevrilmedi", "Not translated yet";
    link_tip_name: "Bağlantı", "Link";
    link_tip: "Bir YouTube bağlantısı yapıştır ya da yaz", "Paste or type a YouTube link";
    watch_tip: "Videoyu aç ve çevirmeye başla", "Open the video and start translating";
    translate_only: "Çevir", "Translate";
    translate_only_tip: "Bu sistemde oynatma henüz yok; altyazı dosyası hazırlanır", "Playback is not available on this system yet; a subtitle file is prepared";
    card_open_tip: "Videoyu aç", "Open the video";
    channel_tip_name: "Kanal", "Channel";
    channel_tip: "Kanalı tarayıcıda aç", "Open the channel in the browser";
    local_file: "Yerel dosya", "Local file";
    empty_title: "Henüz video yok", "No videos yet";
    empty_body: "Bir YouTube bağlantısını yukarıya yapıştır ya da tarayıcıdaki TR düğmesine bas. İzlediklerin burada birikir.", "Paste a YouTube link above or press the TR button in the browser. What you watch collects here.";
    empty_paste: "yapıştır ve aç", "paste and open";
    empty_settings: "Ayarlar", "Settings";
    no_match_title: "Eşleşen video yok", "No matching videos";
    no_match_body: "Aramayı ya da süzgeci değiştir.", "Change the search or the filter.";
    load_failed_title: "Önbellek okunamadı", "Could not read the cache";
    load_failed_body: "Klasör açılamadı ya da bozuk. Tekrar denenebilir.", "The folder could not be opened or is damaged. You can try again.";
    retry: "Tekrar dene", "Try again";
    retry_tip: "Kütüphaneyi yeniden oku", "Read the library again";
    menu_item_tip: "Bu videoya uygula", "Apply to this video";
    menu_more_tip: "Videonun diğer işlemleri", "Other actions for the video";
    delete_dialog_tip: "Önbellekten sil", "Delete from cache";
    cancel_tip: "Silmeden kapat", "Close without deleting";
    watch_options: "İzleme seçenekleri", "Watch options";
    watch_options_tip: "Yalnız çevir, çeviri yönü, şuradan başla", "Translate only, translation direction, start at";
    watch_only_translate: "Yalnız çevir", "Translate only";
    watch_only_translate_tip: "Açmadan arka planda çevir", "Translate in the background without opening";
    dir_caption: "Çeviri yönü (bu video)", "Translation direction (this video)";
    dir_from_name: "Kaynak dil", "Source language";
    dir_from_tip: "Videonun konuşulan dili; yalnız bu video için", "The language spoken in the video; for this video only";
    dir_to_name: "Hedef dil", "Target language";
    dir_to_tip: "Altyazının dili; yalnız bu video için", "The language of the subtitles; for this video only";
    dir_swap_name: "Yönü değiştir", "Swap direction";
    dir_swap_tip: "Kaynak ve hedef dili yer değiştir", "Swap the source and target language";
    dir_pick_tip_name: "Dil", "Language";
    dir_pick_tip: "Bu dili seç", "Pick this language";
    start_at: "Şuradan başla", "Start at";
    start_at_tip: "Videoyu belli bir saniyeden açar", "Opens the video at a given second";
    start_field_name: "Başlangıç", "Start";
    start_field_tip: "dakika:saniye yaz (ör. 12:40)", "Type minutes:seconds (e.g. 12:40)";
    start_field_hint: "0:00", "0:00";
    start_go: "Başlat", "Start";
    start_go_tip: "Videoyu bu andan aç", "Open the video from this moment";
    start_bad: "dakika:saniye biçiminde yaz (ör. 12:40)", "Type it as minutes:seconds (e.g. 12:40)";
    menu_resume_tip: "Kaldığın yerden aç", "Open where you left off";
    menu_restart: "Baştan izle", "Watch from the start";
    menu_restart_tip: "Videoyu en baştan aç", "Open the video from the very beginning";
    menu_background: "Arka planda çevir", "Translate in the background";
    menu_background_tip: "Açmadan çeviriyi sıraya koy", "Queue the translation without opening";
    menu_retranslate_tip: "Seçili modelle baştan. Eski çeviri saklanır.", "From scratch with the selected model. The old translation is kept.";
    menu_rewrite_tip: "Konuşmayı yeniden tanır, sonra yeniden çevirir", "Recognizes the speech again, then translates again";
    menu_restore_tip: "Eski çeviriyle şimdikini yer değiştirir", "Swaps the old translation with the current one";
    menu_export: "Altyazıyı dışa aktar (.srt)", "Export subtitles (.srt)";
    menu_export_tip: "İndirilenler klasörüne .srt olarak kaydeder", "Saves an .srt file in the Downloads folder";
    menu_open_folder_tip: "Videonun önbellek klasörünü göster", "Show the video's cache folder";
    menu_youtube: "YouTube'da aç", "Open on YouTube";
    menu_youtube_tip: "Videoyu tarayıcıda aç", "Open the video in the browser";
    menu_channel: "Kanalı aç", "Open channel";
    menu_channel_tip: "Kanalı tarayıcıda aç", "Open the channel in the browser";
    menu_delete_tip: "Çevirileri ve küçük resmi sil; seçim sorulur", "Delete translations and the thumbnail; you choose which";
    export_no_downloads: "İndirilenler klasörü bulunamadı.", "The Downloads folder was not found.";
    export_err_denied: "Klasöre yazma izni yok.", "No permission to write to the folder.";
    export_err_missing: "Altyazı dosyası bulunamadı.", "The subtitle file was not found.";
    export_err_full: "Disk dolu.", "The disk is full.";
    export_folder: "Klasörü aç", "Open folder";
    export_folder_tip: "Kaydedilen dosyanın klasörünü göster", "Show the folder of the saved file";
    delete_what: "Silinecek", "To delete";
    delete_none_tip: "Silmek için en az bir çeviri seç", "Select at least one translation to delete";
    delete_lang_tip: "Bu çeviriyi sil", "Delete this translation";
    delete_lang_partial: "tamamlanmamış", "incomplete";
    delete_body_record: "Videonun kaydı ve küçük resmi silinir. Video YouTube'da kalır.", "The video's record and thumbnail are deleted. The video stays on YouTube.";
    delete_body_some: "Yalnız seçilen çeviriler silinir; video ve küçük resim kalır.", "Only the selected translations are deleted; the video and thumbnail stay.";
    delete_body_all: "Seçilen çeviriler ve küçük resim silinir. Video YouTube'da kalır; istersen yeniden çevrilir.", "The selected translations and the thumbnail are deleted. The video stays on YouTube; you can translate it again.";
    first_key_hint: "Gemini anahtarı", "Gemini key";
    fr_title: "Çeviri için bir yol seç", "Choose a way to translate";
    fr_sub: "İkisini de sonra Ayarlar'dan ekleyip değiştirebilirsin.", "You can add and change both later in Settings.";
    fr_cloud_title: "Bulut · Gemini", "Cloud · Gemini";
    fr_cloud_help: "Hızlı ve kaliteli. Ücretsiz bir anahtarla başlayabilirsin.", "Fast and good quality. You can start with a free key.";
    fr_local_title: "Bu bilgisayarda · Ollama", "On this computer · Ollama";
    fr_local_help: "İnternetsiz çalışır. İlk satır biraz bekletir.", "Works without internet. The first line takes a moment.";
    fr_get_key: "Anahtarı Google AI Studio'dan alırsın →", "Get the key from Google AI Studio →";
    fr_get_key_tip: "Google AI Studio'nun anahtar sayfasını tarayıcıda açar", "Opens the Google AI Studio key page in your browser";
    fr_model_name: "Model", "Model";
    fr_tip_model: "Çeviriyi bu modelle yapar", "Translates with this model";
    fr_tip_model_dl: "Bu modeli seçer; “Kaydet ve başla” indirir", "Chooses this model; “Save and start” downloads it";
    fr_retry_tip: "Ollama'yı yeniden arar", "Looks for Ollama again";
    fr_save: "Kaydet ve başla", "Save and start";
    fr_save_tip: "Seçimi kaydeder ve uygulamayı açar", "Saves the choice and opens the app";
    fr_save_need_key: "Önce anahtarı dene", "Test the key first";
    fr_save_need_model: "Önce bir model seç", "Choose a model first";
    fr_skip_tip: "Çeviri yolu olmadan devam eder; sonra Ayarlar'dan eklersin", "Continues without a translation engine; you add one later in Settings";
    fr_pull_failed: "Model indirilemedi. Ollama açık mı, internet var mı?", "The model could not be downloaded. Is Ollama running, and are you online?";
    fr_note_weak: "Bu bilgisayarın ekran kartı zayıf ya da yok; yerel model yavaş çalışır. Gemini ile başlamanı öneririz.", "This computer's graphics card is weak or missing; a local model would be slow. We suggest starting with Gemini.";
    fr_note_unmeasured: "Bu bilgisayar için ölçülmüş bir yerel model yok. Gemini ile başlamak daha güvenli.", "There is no measured local model for this computer. Starting with Gemini is safer.";
    first_try: "Dene", "Test";
    first_trying: "Deneniyor…", "Testing…";
    first_key_ok: "Anahtar çalışıyor.", "The key works.";
    first_local_none: "Ollama bulunamadı. Açıksa ve model yüklüyse tekrar dene.", "Ollama not found. If it is running and a model is installed, try again.";
    first_local_empty: "Ollama açık ama yüklü model yok.", "Ollama is running but no model is installed.";
    first_local_checking: "Aranıyor…", "Looking…";
    first_retry: "Tekrar dene", "Try again";
    first_skip: "Şimdilik geç", "Skip for now";
    first_skip_note: "Geçersen insan yazımı Türkçe altyazılı videolar yine açılır.", "If you skip, videos with human-written subtitles in your language still open.";
    first_save_failed: "Ayar dosyası yazılamadı.", "The settings file could not be written.";
    play: "Oynat", "Play";
    pause: "Duraklat", "Pause";
    mute: "Sesi kapat", "Mute";
    unmute: "Sesi aç", "Unmute";
    fullscreen: "Tam ekran", "Full screen";
    leave_fullscreen: "Tam ekrandan çık", "Leave full screen";
    sub_look: "Altyazı görünümü", "Subtitle look";
    translating: "Çevriliyor", "Translating";
    stop: "Durdur", "Stop";
    translation_stopped: "Çeviri durdu. Çevrilen kısım saklandı.", "Translation stopped. The translated part is kept.";
    wait_behind: "Çeviri geliyor", "Translation is coming";
    wait_jumped: "Bu kısım öne alındı · çevriliyor", "This part was moved forward · translating";
    wait_first_local: "İlk satır genelde 45 sn sürer. Sonrası daha hızlı.", "The first line usually takes 45 s. After that it is faster.";
    wait_vram: "Konuşma tanıma ve yerel model sırayla çalışır.", "Speech recognition and the local model run one after the other.";
    wait_preparing_speech: "Konuşma tanıma hazırlanıyor", "Preparing speech recognition";
    wait_fetching: "YouTube altyazısı alınıyor", "Fetching YouTube subtitles";
    wait_transcribing: "Konuşma yazıya dökülüyor", "Transcribing speech";
    wait_translating: "Çeviri hazırlanıyor", "Preparing the translation";
    preview_line: "Altyazı böyle görünür.", "This is how subtitles look.";
    model_cloud: "Bulut", "Cloud";
    model_local: "Bu bilgisayarda", "On this computer";
    model_best: "Önerilen", "Recommended";
    model_best_quality: "en iyi kalite", "best quality";
    model_best_quality_speed: "en iyi kalite ve hız", "best quality and speed";
    model_slower_offline: "Daha yavaş, internetsiz çalışır", "Slower, works offline";
    model_offline: "İnternetsiz çalışır", "Works offline";
    model_lower_quality: "Önerilenden düşük kalite", "Lower quality than recommended";
    model_unmeasured: "Kalitesi ölçülmedi", "Quality not measured";
    model_quota_spent: "bugünkü hak bitti", "today's allowance is used up";
    model_direction: "Çeviri yönü", "Translation direction";
    model_swap: "Yönü çevir", "Swap direction";
    retranslate: "Bu modelle yeniden çevir", "Translate again with this model";
    restore_previous: "Önceki çeviriye dön", "Go back to the previous translation";
    aa_size: "Boyut", "Size";
    aa_height: "Yükseklik", "Height";
    aa_box: "Kutu", "Box";
    box_none: "Yok", "None";
    box_light: "Hafif", "Light";
    box_dark: "Koyu", "Dark";
    strip_close: "Kapat", "Close";
    strip_download: "İndir", "Download";
    strip_downloading: "Model indiriliyor…", "Downloading the model…";
    strip_copy_log: "Günlüğü kopyala", "Copy log";
    strip_retry: "Yeniden dene", "Try again";
    incoming: "Yeni video", "New video";
    incoming_now: "Şimdi aç", "Open now";
    incoming_later: "Sonra izle", "Watch later";
    already_open: "Bu video zaten açık", "This video is already open";
    toast_subs_on: "Altyazı açık", "Subtitles on";
    toast_subs_off: "Altyazı kapalı", "Subtitles off";
    toast_muted: "Ses kapalı", "Muted";
    settings: "Ayarlar", "Settings";
    set_connections: "Bağlantılar", "Connections";
    set_order: "Model sırası", "Model order";
    set_speech: "Konuşma tanıma", "Speech recognition";
    set_cache: "Önbellek", "Cache";
    set_playback: "Oynatma", "Playback";
    set_look: "Görünüm", "Appearance";
    set_advanced: "Gelişmiş", "Advanced";
    set_ui_lang_help: "Menüler ve mesajlar bu dilde görünür.", "Menus and messages appear in this language.";
    set_tip_cancel: "Vazgeçer; hiçbir şey silinmez", "Cancels; nothing is deleted";
    set_gemini_help: "Bulutta çeviri için. Google AI Studio'dan ücretsiz alınır; birden çok anahtar eklersen sırayla kullanılır.", "For cloud translation. Free from Google AI Studio; with several keys they are used in turn.";
    set_ollama_title: "Ollama · bu bilgisayarda", "Ollama · on this computer";
    set_ollama_help: "İnternetsiz çeviri. Ollama açıksa modeller kendiliğinden bulunur.", "Offline translation. When Ollama is running, its models are found automatically.";
    set_key_hint: "Yeni anahtarı yapıştır", "Paste a new key";
    set_key_field_tip: "Anahtar yazarken gizlenir, ekranda hep maskeli görünür ve günlüğe yazılmaz", "The key is hidden while you type, always shown masked and never written to the log";
    set_rescan: "Yeniden ara", "Search again";
    set_rescan_tip: "Ollama'yı bu adreste yeniden arar", "Looks for Ollama at this address again";
    set_ollama_notfound: "Bulunamadı", "Not found";
    set_ollama_url_tip: "Ollama'nın çalıştığı adres", "The address Ollama is running at";
    set_tip_key_delete: "Anahtarı bu bilgisayardan kaldırır", "Removes the key from this computer";
    set_tip_try: "Anahtarı Google'a sorarak dener; eklemez", "Checks the key with Google; does not add it";
    set_tip_add: "Denenen anahtarı listeye ekler", "Adds the tested key to the list";
    set_tip_use: "Bu modeli çeviri sırasına ekler", "Adds this model to the translation order";
    set_tip_unuse: "Bu modeli çeviri sırasından çıkarır", "Takes this model out of the translation order";
    set_tip_up: "Çeviri sırasında bir yukarı alır", "Moves it one place up in the translation order";
    set_tip_down: "Çeviri sırasında bir aşağı alır", "Moves it one place down in the translation order";
    set_tip_move: "app.toml'a kopyalar; config.toml'a dokunmaz", "Copies them to app.toml; config.toml is not touched";
    set_conn_footer_app: "Bağlantılar app.toml'da saklanır (yalnız senin okuyabildiğin dosya).", "Connections are stored in app.toml (a file only you can read).";
    set_save_failed: "Ayar dosyası yazılamadı.", "The settings file could not be written.";
    set_action_failed: "İşlem yapılamadı.", "The action failed.";
    set_in_effect_app: "Geçerli bağlantılar: app.toml", "Connections in effect: app.toml";
    set_in_effect_config: "Geçerli bağlantılar: config.toml", "Connections in effect: config.toml";
    set_in_effect_none: "Henüz bağlantı yok.", "No connections yet.";
    set_config_ignored: "config.toml'daki bağlantılar kullanılmıyor.", "The connections in config.toml are not used.";
    set_move: "Uygulamaya taşı", "Move to the app";
    set_move_note: "Bağlantılar app.toml'a kopyalanır. config.toml'a dokunulmaz; bundan sonra app.toml geçerli olur.", "The connections are copied to app.toml. config.toml is not touched; from then on app.toml is in effect.";
    set_locked: "Düzenlemek için önce bağlantıları uygulamaya taşı.", "To edit, first move the connections to the app.";
    set_gemini: "Gemini anahtarları", "Gemini keys";
    set_no_keys: "Henüz anahtar yok.", "No keys yet.";
    set_add: "Ekle", "Add";
    set_delete: "Sil", "Delete";
    set_key_test_first: "Eklemeden önce anahtarı dene.", "Test the key before adding it.";
    set_key_del_body: "Anahtar bu bilgisayardan kalkar. Geri getirmek için yeniden yapıştırman gerekir.", "The key is removed from this computer. To bring it back you have to paste it again.";
    set_key_unchecked: "Anahtar denenemedi. Yine de eklenebilir; çalışıp çalışmadığı bilinmiyor.", "The key could not be tested. It can still be added; it is not known whether it works.";
    set_ollama: "Ollama (bu bilgisayarda)", "Ollama (on this computer)";
    set_ollama_url: "Ollama adresi", "Ollama address";
    set_ollama_bad_url: "Adres http:// ya da https:// ile başlamalı.", "The address must start with http:// or https://.";
    set_ollama_installed: "Yüklü modeller", "Installed models";
    set_ollama_used: "Kullanılıyor", "In use";
    set_ollama_use: "Kullan", "Use";
    set_remove: "Kaldır", "Remove";
    set_order_hint: "Çeviri için sıradaki ilk model önce denenir.", "The first model in the order is tried first for translation.";
    set_order_empty: "Henüz model yok. Bağlantılar'dan bir yol ekle.", "No models yet. Add a way under Connections.";
    set_measured: "ölçüm", "measured";
    set_unmeasured: "ölçülmedi", "not measured";
    set_move_up: "Yukarı al", "Move up";
    set_move_down: "Aşağı al", "Move down";
    set_speech_hint: "Videonun altyazısı yoksa konuşma yazıya dökülür. Model bu bilgisayarda çalışır.", "If a video has no subtitles, the speech is transcribed. The model runs on this computer.";
    set_speech_installed: "Kurulu", "Installed";
    set_speech_in_use: "Kullanılıyor", "In use";
    set_download: "İndir", "Download";
    set_model_del_in_use: "Bu model şu an kullanılıyor. Silersen konuşma tanıma gerektiğinde yeniden indirmen istenir.", "This model is in use. If you delete it, you will be asked to download it again when speech recognition is needed.";
    set_cancel_download: "İptal", "Cancel";
    set_downloading_elsewhere: "İndiriliyor", "Downloading";
    set_model_del_body: "Dosya bu bilgisayardan silinir. Gerekirse yeniden indirilir.", "The file is deleted from this computer. It is downloaded again if needed.";
    set_download_failed: "Model indirilemedi.", "The model could not be downloaded.";
    set_cache_size: "Toplam boyut", "Total size";
    set_cache_measuring: "Hesaplanıyor…", "Calculating…";
    set_cache_open: "Klasörü aç", "Open folder";
    set_cache_clear_title: "Önbellek temizlensin mi?", "Clear the cache?";
    set_cache_clear_body: "Tüm videoların çevirileri ve küçük resimleri silinir. Konuşma tanıma modelleri silinmez. Geri alınamaz.", "The translations and thumbnails of all videos are deleted. Speech recognition models are not deleted. This cannot be undone.";
    set_cache_cleared: "Önbellek temizlendi.", "Cache cleared.";
    set_watch: "Pano izleyici", "Clipboard watcher";
    set_watch_note: "Kopyaladığın YouTube bağlantısını fark eder.", "Notices YouTube links you copy.";
    set_tip_watch: "Panoya kopyaladığın YouTube bağlantısını fark eder. Arka planda küçük bir kullanıcı hizmeti kurar.", "Notices a YouTube link you copy to the clipboard. Installs a small user service in the background.";
    set_external: "Videoyu harici mpv'de aç", "Open videos in external mpv";
    set_external_note: "Bir sonraki açılışta geçerli olur.", "Takes effect the next time you open a video.";
    set_direction: "Varsayılan çeviri yönü", "Default translation direction";
    set_theme: "Tema", "Theme";
    set_theme_system: "Sistem", "System";
    set_theme_dark: "Koyu", "Dark";
    set_theme_light: "Açık", "Light";
    set_reduce_motion: "Hareketi azalt", "Reduce motion";
    set_ui_lang: "Arayüz dili", "Interface language";
    set_ui_lang_tr: "Türkçe", "Türkçe";
    set_ui_lang_en: "English", "English";
    set_youtube: "YouTube oturumu", "YouTube session";
    set_yt_off: "Kapalı", "Off";
    set_yt_profiles_loading: "Tarayıcılar aranıyor…", "Looking for browsers…";
    set_yt_no_profiles: "Tarayıcı oturumu bulunamadı.", "No browser session found.";
    set_yt_path_hint: "/tam/yol/cookies.txt", "/full/path/cookies.txt";
    set_yt_bad_path: "Yol mutlak olmalı ve `..` içermemeli.", "The path must be absolute and must not contain `..`.";
    set_yt_test: "Dene", "Test";
    set_yt_testing: "Deneniyor…", "Testing…";
    set_yt_save: "Kaydet", "Save";
    set_yt_saved: "YouTube oturumu kaydedildi.", "YouTube session saved.";
    set_yt_help: "YouTube “bot değilim” dediğinde senin tarayıcındaki oturum kullanılır. chevren çerezleri okumaz, kopyalamaz; yalnız yt-dlp'ye hangi tarayıcı olduğunu söyler.", "When YouTube asks you to prove you are not a bot, the session in your browser is used. chevren does not read or copy cookies; it only tells yt-dlp which browser it is.";
    set_yt_family_chromium: "Chromium ailesi", "Chromium family";
    set_yt_family_firefox: "Firefox ailesi", "Firefox family";
    set_yt_radio_name: "Oturum", "Session";
    set_yt_radio_tip: "Bu tarayıcının oturumunu kullanır.", "Uses this browser's session.";
    set_yt_test_tip: "Bu oturumla YouTube'a kısa bir istek yapar.", "Makes one short request to YouTube with this session.";
    set_yt_profile: "Profil", "Profile";
    set_yt_profile_tip_name: "Profil seç", "Choose a profile";
    set_yt_profile_tip: "Bu tarayıcının hangi profilini kullanacağını seçer.", "Chooses which profile of this browser is used.";
    set_yt_untested: "Bu tarayıcıyla henüz denenmedi; Dene ile bir kez yokla.", "Not tried with this browser yet; use Test to try it once.";
    set_yt_other_title: "Listede yok mu?", "Not in the list?";
    set_yt_other_help: "Başka bir tarayıcı (Flatpak, Snap, taşınabilir kurulum): profil klasörünün yolunu yaz, ailesini biz anlarız.", "Another browser (Flatpak, Snap, portable install): type the path of its profile folder and we work out the family.";
    set_yt_folder_hint: "/tam/yol/profil-klasörü", "/full/path/profile-folder";
    set_yt_folder_name: "Profil klasörü", "Profile folder";
    set_yt_folder_tip: "Tarayıcının profil klasörünün tam yolu. İçindeki dosyalar açılmaz; yalnız çerez dosyasının var olduğuna bakılır.", "The full path of the browser's profile folder. Its files are not opened; only the presence of the cookie file is checked.";
    set_yt_add: "Ekle", "Add";
    set_yt_add_tip: "Klasörü listeye ekler ve oturumu olarak seçer.", "Adds the folder to the list and selects it as the session.";
    set_yt_file_title: "cookies.txt dosyası", "cookies.txt file";
    set_yt_file_help: "Tarayıcıdan dışa aktardığın bir çerez dosyası. İçeriğini açmayız; yalnız yolunu veririz.", "A cookie file you exported from a browser. We do not open it; only its path is handed over.";
    set_yt_file_name: "Çerez dosyası", "Cookie file";
    set_yt_file_tip: "cookies.txt dosyasının tam yolu.", "The full path of the cookies.txt file.";
    set_yt_off_help: "Oturum kullanılmaz; YouTube engellerse kartta “YouTube giriş istiyor” görünür.", "No session is used; if YouTube blocks, the card shows “YouTube asks for a sign-in”.";
    yt_chip_failed: "Çalışmadı", "Did not work";
    yt_cookie_locked: "Tarayıcıyı kapatıp yeniden dene", "Close the browser and try again";
    set_playback_help: "Pano, oynatıcı ve çeviri yönü.", "Clipboard, player and translation direction.";
    set_look_help: "Tema, dil ve hareket.", "Theme, language and motion.";
    set_adv_help: "Komut satırındaki her şey burada da var.", "Everything on the command line is here too.";
    set_cache_help: "Çeviriler ve küçük resimler. Konuşma tanıma modelleri burada sayılmaz.", "Translations and thumbnails. Speech recognition models are not counted here.";
    set_theme_help: "Açık ya da koyu görünüm; Sistem masaüstünü izler.", "Light or dark; System follows the desktop.";
    set_reduce_motion_help: "Geçişler ve kaymalar kapanır.", "Transitions and slides are turned off.";
    set_alpha: "Pencere opaklığı", "Window opacity";
    set_alpha_help: "En az %80.", "At least 80%.";
    set_not_available: "Bu sistemde yok", "Not on this system";
    set_watch_linux_only: "Pano izleyici yalnız Linux'ta çalışır.", "The clipboard watcher works on Linux only.";
    set_direction_help: "Tek video için İzle düğmesinin yanındaki oktan değiştirebilirsin.", "For a single video you can change it with the arrow next to Watch.";
    set_clear: "Temizle", "Clear";
    set_cache_clearing: "Önbellek temizleniyor", "The cache is being cleared";
    set_tip_cache_open: "Önbellek klasörünü dosya yöneticisinde açar", "Opens the cache folder in your file manager";
    set_tip_cache_clear: "Tüm çevirileri ve küçük resimleri siler; önce sorar", "Deletes all translations and thumbnails; asks first";
    set_proto: "chevren:// bağlantıları", "chevren:// links";
    set_proto_help: "Tarayıcıdaki TR düğmesi videoyu doğrudan burada açar.", "The TR button in the browser opens the video directly here.";
    set_proto_save: "Kaydet", "Register";
    set_proto_linux_only: "chevren:// bağlantıları yalnız Linux'ta kaydedilir.", "chevren:// links can be registered on Linux only.";
    set_proto_saved: "Bağlantı kaydı yazıldı.", "Link handler registered.";
    set_proto_removed: "Bağlantı kaydı kaldırıldı.", "Link handler removed.";
    set_tip_proto_save: "chevren:// bağlantılarını bu programla açan kaydı yazar", "Writes the entry that opens chevren:// links with this program";
    set_tip_proto_remove: "chevren:// bağlantı kaydını kaldırır", "Removes the chevren:// link entry";
    set_files: "Ayar dosyaları", "Settings files";
    set_tip_files_open: "Ayar klasörünü dosya yöneticisinde açar", "Opens the settings folder in your file manager";
    set_wipe: "Tüm kişisel verileri sil", "Delete all personal data";
    set_wipe_help: "Önbellek, modeller, ayarlar ve kayıtlar silinir. Program kalır.", "Cache, models, settings and records are deleted. The program stays.";
    set_wipe_btn: "Sil…", "Delete…";
    set_tip_wipe: "Nelerin silineceğini listeler; önce onay ister", "Lists what would be deleted; asks first";
    set_wipe_title: "Tüm kişisel veriler silinsin mi?", "Delete all personal data?";
    set_wipe_body: "Aşağıdakiler bu bilgisayardan silinir. Geri alınamaz. Program kalır; silme bitince kapanır.", "The following is deleted from this computer. This cannot be undone. The program stays; it closes when the deletion is done.";
    set_wipe_none: "Silinecek bir şey yok.", "There is nothing to delete.";
    set_wipe_running: "Siliniyor…", "Deleting…";
    set_wipe_confirm: "Her şeyi sil", "Delete everything";
    set_tip_wipe_confirm: "Listelenen her şeyi siler; geri alınamaz", "Deletes everything listed; this cannot be undone";
    set_tip_wipe_locked: "Önce onay sözcüğünü yaz", "Type the confirmation word first";
    set_tip_wipe_field: "Silmeyi onaylamak için sözcüğü yaz", "Type the word to confirm the deletion";
    delete_word: "sil", "delete";
    set_wipe_field_hint: "Sözcüğü buraya yaz", "Type the word here";
    wipe_cache: "Önbellek", "Cache";
    wipe_models: "Modeller ve veri", "Models and data";
    wipe_config: "Ayarlar ve anahtarlar", "Settings and keys";
    wipe_desktop: "Bağlantı kaydı", "Link handler entry";
    wipe_service: "Pano hizmeti", "Clipboard service";
    yt_probe_ok: "Çalışıyor", "Works";
    yt_probe_sign_in: "YouTube hâlâ giriş istiyor", "YouTube still asks for a sign-in";
    yt_probe_ytdlp_missing: "yt-dlp bulunamadı", "yt-dlp not found";
    yt_ask_title: "YouTube giriş istiyor", "YouTube asks for a sign-in";
    yt_ask_yes: "Kullan", "Use it";
    yt_ask_no: "Hayır", "No";
    yt_session_failed: "YouTube oturumu işe yaramadı. Ayarlar'dan başka profil dene.", "The YouTube session did not help. Try another profile in Settings.";
    brand_name: "chevren", "chevren";
    nav_library: "Kütüphane", "Library";
    nav_jobs: "İşler", "Jobs";
    nav_quota: "Kota", "Quota";
    nav_settings: "Ayarlar", "Settings";
    nav_library_tip: "videoların ve yeni çeviri başlatma", "your videos and starting new translations";
    nav_jobs_tip: "arka plandaki çeviriler", "translations running in the background";
    nav_quota_tip: "modellerin bugünkü kalan hakkı", "what is left of each model's allowance today";
    nav_settings_tip: "model, görünüm ve YouTube oturumu", "model, appearance and YouTube session";
    quota_tip_name: "Kota", "Quota";
    jobs_section_now: "Şimdi", "Now";
    jobs_section_next: "Sırada", "Next";
    jobs_section_waiting: "Bekleyenler", "Waiting";
    jobs_help_tail: "Pencereyi kapatsan da kaldığı yerden sürer.", "They continue where they left off even if you close the window.";
    jobs_pause_all: "Tümünü duraklat", "Pause all";
    jobs_pause_all_tip: "çeviriler kaldığı yerden sürer", "translations continue where they left off";
    jobs_empty_title: "Arka planda çeviri yok", "No translations in the background";
    jobs_empty_body: "Kütüphaneden bir videoyu arka planda çevirmeye başlayınca burada görünür.", "When you start translating a video from the library in the background, it shows up here.";
    jobs_next_starts: "bu bittiğinde başlar", "starts when this one ends";
    jobs_paused_kept: "duraklatıldı, çevrilen kısım saklandı", "paused, the translated part is kept";
    jobs_percent_unknown: "—", "—";
    jobs_pause_tip: "Çeviri bekler; sonra sürdürebilirsin", "The translation waits; you can resume it later";
    jobs_setup_session: "Oturumu ayarla", "Set up session";
    jobs_setup_session_tip: "YouTube oturumunu Ayarlar'da seç", "Choose the YouTube session in Settings";
    jobs_retry: "Yeniden dene", "Try again";
    jobs_retry_tip: "Çeviriye kaldığı yerden yeniden başla", "Start the translation again from where it stopped";
    jobs_title_tip_name: "Başlık", "Title";
    jobs_error_tip_name: "Hata", "Error";
    quota_title: "Kota", "Quota";
    quota_help: "Bugünkü istek hakların. Sayaç yalnız chevren'in kendi isteklerini bilir; aynı anahtarı başka yerde kullanıyorsan gerçek kalan daha az olabilir.", "Your request allowance for today. The counter only knows chevren's own requests; if you use the same key elsewhere, the real amount left may be lower.";
    quota_now: "Şu an bununla çevriliyor", "Translating with this right now";
    quota_cloud: "Bulut", "Cloud";
    quota_local_chip: "Bu bilgisayarda", "On this computer";
    quota_unlimited: "Sınırsız", "Unlimited";
    quota_unlimited_note: "bu bilgisayarda çalışır", "runs on this computer";
    quota_unknown: "—", "—";
    quota_unknown_note: "hak sınırı bilinmiyor", "the allowance is not known";
    quota_row_used: "Bugün kullanılan", "Used today";
    quota_row_rpm: "Dakikalık sınır", "Per-minute limit";
    quota_row_resets: "Yenilenme", "Resets";
    quota_row_quality: "Kalite", "Quality";
    quota_exhausted_no_clock: "Bugünkü hak bitti. Sıradaki model devralır.", "Today's allowance is used up. The next model takes over.";
    hw_rescan: "Yeniden tara", "Scan again";
    hw_rescan_tip: "Ekran kartını ve belleği yeniden okur", "Reads the graphics card and memory again";
    hw_scanning: "Bilgisayar taranıyor…", "Scanning this computer…";
    hw_scanning_tip: "Tarama sürüyor", "A scan is running";
    hw_found_note: "İlk açılışta bunu kendimiz bulduk ve aşağıdaki modelleri seçtik.", "We found this at first start and picked the models below.";
    hw_shared_note: "Ekran belleği 8 GB ve altındaysa konuşma tanıma ile yerel çeviri aynı anda sığmaz; sırayla çalışırlar.", "With 8 GB of video memory or less, speech recognition and local translation do not fit together; they run one after the other.";
    hw_unknown_note: "Yerel modeller için öneri yapılmıyor.", "No recommendation for local models.";
    hw_gpu_nvidia: "NVIDIA ekran kartı", "NVIDIA GPU";
    hw_gpu_amd: "AMD ekran kartı", "AMD GPU";
    hw_gpu_intel: "Intel ekran kartı", "Intel GPU";
    hw_gpu_other: "Ekran kartı", "GPU";
    hw_translate_title: "Çeviri modeli (bu bilgisayarda)", "Translation model (on this computer)";
    hw_translate_help: "Yalnız yerel model için. Gemini gibi bulut modelleri donanım istemez; sırası “Model sırası”nda.", "Only for local models. Cloud models like Gemini need no hardware; their order is under “Model order”.";
    hw_speech_title: "Konuşma tanıma modeli", "Speech recognition model";
    hw_speech_help: "YouTube'un altyazısı olmayan videolarda sesi yazıya döker.", "Turns the sound into text for videos YouTube has no subtitles for.";
    hw_tier_recommended: "Önerilen", "Recommended";
    hw_tier_demanding: "Zorlayıcı", "Demanding";
    hw_tier_weak: "Önerilmez", "Not advised";
    hw_pull: "İndir", "Download";
    hw_pull_anyway: "Yine de indir", "Download anyway";
    hw_ollama_missing: "Ollama bulunamadı", "Ollama not found";
    hw_ollama_checking: "Ollama aranıyor", "Looking for Ollama";
    hw_other_download: "Başka bir model iniyor", "Another model is downloading";
    hw_tip_pull: "Modeli Ollama ile bu bilgisayara indirir; ilerlemeyi burada görürsün", "Downloads the model to this computer with Ollama; you see the progress here";
    hw_tip_pull_anyway: "Bu bilgisayar için zorlayıcı; yine de indirir", "Demanding for this computer; downloads it anyway";
    hw_tip_pull_cancel: "İndirmeyi durdurur; sonra kaldığı yerden sürer", "Stops the download; a later one continues where it stopped";
    hw_tip_radio_ollama: "Bu modeli çeviri sırasına ekler", "Adds this model to the translation order";
    hw_tip_radio_ollama_on: "Bu model çeviri sırasında; çıkarmak için Bağlantılar", "This model is in the translation order; remove it under Connections";
    hw_tip_radio_needs_install: "Önce indir; sonra seçilebilir", "Download it first; then it can be chosen";
    hw_tip_radio_locked: "Bağlantılar config.toml'da; önce uygulamaya taşı", "The connections are in config.toml; move them to the app first";
    hw_tip_radio_speech: "Konuşma tanıma için bu modeli kullanır", "Uses this model for speech recognition";
    hw_tip_radio_speech_on: "Konuşma tanıma bu modelle çalışır", "Speech recognition runs with this model";
    hw_tip_speech_dl: "Modeli indirir; bu bilgisayarda saklanır", "Downloads the model; it is kept on this computer";
    hw_tip_speech_del: "Model dosyasını siler; gerekirse yeniden indirilir", "Deletes the model file; it is downloaded again if needed";
    hw_tip_speech_cancel: "İndirmeyi durdurur; sonra kaldığı yerden sürer", "Stops the download; a later one continues where it stopped";
    hw_tip_speech_busy: "Başka bir model iniyor", "Another model is downloading";
    hw_models_folder: "Model klasörü", "Models folder";
    hw_tip_models_folder: "Konuşma tanıma modellerinin klasörünü dosya yöneticisinde açar", "Opens the speech recognition models folder in your file manager";
    hw_note_recommended: "bu bilgisayar için önerilen", "recommended for this computer";
    hw_note_fits: "ekran belleğine sığar", "fits in video memory";
    hw_note_weak: "biçimi tutturamıyor ya da anlamı bozuyor", "does not keep the format or distorts the meaning";
    hw_note_cpu: "ekran kartı yok; işlemcide yavaş çalışır", "no graphics card; runs slowly on the processor";
    hw_note_cpu_best: "ekran kartı olmayan bilgisayar için", "for a computer without a graphics card";
    hw_weak_title: "Ekran kartı zayıf ya da yok", "Weak or no graphics card";
    hw_weak_help: "Yerel modeller bu bilgisayarda yavaş çalışır.", "Local models run slowly on this computer.";
    hw_weak_cloud: "Çeviri buluta geçer", "Translation moves to the cloud";
    hw_weak_cloud_help: "Yerel çeviri önerilmez; ücretsiz Gemini anahtarıyla daha iyi ve hızlı sonuç alırsın. Yerel modeller listede kalır ama önerilmez.", "Local translation is not recommended; a free Gemini key gives better and faster results. Local models stay in the list but are not recommended.";
    hw_weak_add_key: "Anahtar ekle", "Add a key";
    hw_weak_add_key_tip: "Bağlantılar'a gider; orada Gemini anahtarı eklenir", "Goes to Connections, where a Gemini key is added";
    hw_weak_speech_help: "Yalnız YouTube altyazısı olmayan videolarda devreye girer; yavaş çalıştığını şeritte söyleriz. Seçmek hiçbir şey indirmez.", "Only used for videos without YouTube subtitles; we say in the strip when it runs slowly. Selecting it downloads nothing.";
    hw_weak_use: "Bunu seç", "Use this";
    hw_weak_use_tip: "Konuşma tanıma için bu modeli seçer; hiçbir şey indirmez", "Selects this model for speech recognition; downloads nothing";
    hw_weak_in_use: "Seçili", "Selected";
}

/// The texts in the language in force.
pub fn tx() -> &'static Texts {
    match crate::i18n::lang() {
        crate::i18n::Lang::Tr => &TR,
        crate::i18n::Lang::En => &EN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, test_lock};

    /// Keys whose two texts are the same on purpose (brand, symbols, examples).
    const ALLOW_SAME: &[&str] = &[
        "brand_name",
        "quota_unknown",
        "jobs_percent_unknown",
        "start_field_hint",
        "set_yt_path_hint",
        "set_ui_lang_tr",
        "set_ui_lang_en",
        "fr_model_name",
    ];

    #[test]
    fn every_key_has_two_real_texts() {
        for (k, tr, en) in Texts::pairs() {
            assert!(!tr.trim().is_empty() && !en.trim().is_empty(), "{k}");
        }
        let same: Vec<_> = Texts::pairs()
            .into_iter()
            .filter(|(k, tr, en)| tr == en && !ALLOW_SAME.contains(k))
            .map(|p| p.0)
            .collect();
        assert!(same.is_empty(), "not translated: {same:?}");
    }

    #[test]
    fn english_has_no_turkish_letters() {
        let bad: Vec<_> = Texts::pairs()
            .into_iter()
            .filter(|(k, _, en)| {
                !ALLOW_SAME.contains(k) && en.chars().any(|c| "çğıöşüİÇĞÖŞÜ".contains(c))
            })
            .map(|p| p.0)
            .collect();
        assert!(bad.is_empty(), "Turkish letters in English text: {bad:?}");
    }

    #[test]
    fn lang_names_follow_ui_language() {
        {
            let _g = test_lock(Lang::En);
            assert_eq!(lang_name("tr"), "Turkish");
            assert_eq!(lang_name("EN"), "English");
            assert_eq!(lang_name("sv"), "SV");
            assert_eq!(lang_ready("tr"), "Turkish ready");
        }
        let _g = test_lock(Lang::Tr);
        assert_eq!(lang_name("tr"), "Türkçe");
    }

    #[test]
    fn english_variable_texts() {
        let _g = test_lock(Lang::En);
        assert_eq!(resume_from(12 * 60 + 40), "Resume from 12:40");
        assert_eq!(percent(40), "40%");
        assert_eq!(quota_line(412, Some(500)), "412 / 500 left today");
        assert_eq!(model_quality(7.94), "quality 7.9");
        assert_eq!(
            jobs_help(1, 2),
            "Translating 1 video in the background, 2 queued. They continue where they left off even if you close the window."
        );
        assert_eq!(
            quota_note("en-tr"),
            "Change the order under Settings → Model order. Quality score is measured on EN→TR."
        );
    }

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
