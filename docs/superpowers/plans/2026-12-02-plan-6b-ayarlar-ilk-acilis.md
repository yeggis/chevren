# Plan 6b — Arayüz dili, Kütüphane boşlukları, Ayarlar ve ilk açılış (Arayüz v3) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Arayüzü ve komut satırını iki dilli (Türkçe/English) yapmak; Kütüphane kartlarındaki veri boşluklarını kapatmak; Ayarlar'ı (8 bölüm) ve ilk açılışı v3 bileşen kitiyle baştan yazmak; donanım tanıma + model önerisi ve genişletilmiş tarayıcı taramasını (Linux + Windows) eklemek. Eski `settings.rs` / `first_run.rs` çizim kodu bu planın sonunda silinir.

**Architecture:** Dil: `src/i18n.rs` küresel dil seçimi + `texts!` makrosuyla iki dili yan yana tutan tablolar (`gui::text`, `messages`); değişkenli metinler `match lang()` içeren işlevler. Ayarlar: `src/gui/screens/settings/` (bölüm başına dosya), mantık işlevleri `src/gui/settings.rs`'ten `screens/settings/logic.rs`'e taşınır. Donanım: `src/hardware/` (Linux/Windows modül düzeyinde kapılı) + durağan katalog `assets/hardware-models.json`. Tarayıcılar: `source/browsers/{linux,windows,family}.rs`.

**Tech Stack:** Rust, eframe/egui 0.32, `gui::ui` bileşen kiti (6a), egui_kittest (wgpu) ekransız görüntü, yeni bağımlılıklar yalnız `sys-locale` (sistem dili) ve Windows hedefinde `windows-sys` (`Win32_System_SystemInformation`, bellek miktarı).

**Spec:** `docs/superpowers/specs/2026-12-02-plan-6-arayuz-v3-design.md` — §4.1 (6b kapsamı), §6 tablo (Ayarlar satırları), §7.4, §7.4.1, §7.5, §7.6, §7.7, §12 (4, 7, 8), §12.1. Görsel hedef: `.superpowers/sdd/2026-12-02-plan-6-arayuz-yeniden/figma/<düğüm>.png` — Ayarlar 3-2/3-366/3-730, Ayarlar-diğer 3-1077 (1100) / 3-1547 (700), Donanım 13-2, Tarayıcılar 13-358, İlk açılış 6-2/6-52/6-102, İlk açılış önerisi 13-721, Silme onayı 6-743, Kütüphane 1-2/1-371/1-740. 6a defteri: `.superpowers/sdd/2026-12-02-plan-6a/{progress,final-review,eval}.md`.

## Global Constraints

- AGENTS.md Global Constraints aynen (dil kodu koda gömülmez; Python/Node yok; platform kodu **modül düzeyinde** `#[cfg]`; yollar `directories` ile; `config.toml` asla yazılmaz, GUI ayarı `app.toml`'a).
- Commit: İngilizce Conventional Commits, son satır tam olarak `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. `HANDOFF.md` asla stage edilmez.
- Kullanıcıya görünen her özellik `README.md` + `README-tr.md` ile aynı commit'te.
- Her görev sonunda: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` ve `cargo clippy --all-targets --features cuda -- -D warnings` yeşil.
- Görsel dil 6a ile aynı (token, yazı ölçeği, ipucu, açılır kutu kuralları: 6a planı Global Constraints). Ayarlar içerik genişliği en çok 1200; ≥1300 px pencerede kategoriler solda dikey liste, altında sarılı çipler (spec §7.4).
- Ayar satırı yapısı: başlık + bir satır açıklama + denetim (anahtar, bölümlü seçici ya da düğmeler). Açıklama kalabalığı yok; ayrıntı ipucunda.
- Ekranlarda ham egui düğmesi yasak (6a `screens_use_only_gui_ui_controls` testi `screens/settings/` alt klasörünü de taramalı).
- Arayüz dili çeviri yönünden (`source_lang`/`target_lang`) bağımsızdır. Tek yön adı her iki dilde: "İngilizce → Türkçe" / "English → Turkish" (dil adları seçili arayüz diliyle).
- Gizlilik: çerez dosyası ve tarayıcı veritabanı açılmaz/okunmaz; yalnız dosya **varlığı** denetlenir (`cookies.sqlite`, `Cookies`, `Network/Cookies`). Profil yolları günlüğe ve hata metnine girmez.
- Kullanıcının tıklaması olmadan hiçbir model inmez. Ölçülmemiş model "ölçülmedi" etiketi taşır; katalog girdisi doğrulanmadan gönderilmez.
- Dış süreç (`nvidia-smi`, yt-dlp denemesi, `xdg-open`): `kill_on_drop(true)`, zaman sınırı, girdi argümanından önce `--` (destekleyen araçta).
- Windows deneme makinesi yok: Windows kodu yalnız CI'da derlenir; davranışı saf işlevlerle (yol listesi, çıktı ayrıştırma) Linux'ta birim testlenir.

## Review Focus

1. **Dil oturum ortasında değişince:** önceden üretilmiş hata/not metinleri eski dilde kalır; "YouTube giriş istiyor" algısı (M2) iki dilde de çalışmalı, "Oturumu ayarla" kaybolmamalı. Test: Görev 1 `sign_in_text_detected_in_both_languages`.
2. **`app.toml`'da bilinmeyen `ui_lang` ("de") ya da sistem dili yok / `C` / `POSIX` / `tr_TR.UTF-8` / `TR`:** ayar dosyası bozuk sayılmaz; bilinmeyen değer Sistem'e düşer; `tr*` → Türkçe, gerisi English. Test: Görev 1 `unknown_ui_lang_reads_as_system`, `system_locale_maps`.
3. **`nvidia-smi` yok / takılıyor / bozuk çıktı / iki kart:** 3 sn'de kesilir, panik yok, en büyük bellekli kart seçilir, hiçbiri yoksa öneri "bilinmiyor" ve sayfa yine çalışır. Test: Görev 5 `parse_nvidia_smi_cases`, `recommend_with_unknown_hardware`.
4. **"Listede yok mu?" ile verilen klasör:** göreli yol, `..`, ne `cookies.sqlite` ne `Cookies` içeren klasör, var olmayan yol → anlaşılır hata, `YoutubeAuth` kaydedilmez; klasör içeriği okunmaz (yalnız varlık). Test: Görev 7 `custom_profile_family_detection`.
5. **"Tüm kişisel verileri sil…" onayı:** onay sözcüğü arayüz diliyle ("sil" / "delete"); baş/son boşluk ve büyük harf ("SİL", " Sil ") kabul, başka sözcük reddedilir; yol koruması (mutlak, `..` yok, `chevren` bileşeni) değişmez. Test: Görev 4 `delete_confirm_word_rules`.

## Dosya yapısı

| Dosya | Sorumluluk |
|---|---|
| `src/i18n.rs` (yeni) | `Lang`, `UiLang`, küresel seçim, sistem dili algısı, `texts!` makrosu |
| `src/messages.rs`, `src/gui/text.rs` (değişir) | İki dilli tablo (`mx()`, `tx()`), değişkenli işlevler |
| `src/app_settings.rs` | `ui_lang`, `window_alpha` alanları |
| `src/gui/screens/library.rs`, `src/gui/launcher.rs`, `src/cache.rs` | Geri doldurma, yerel dosya satırı/yer tutucu, işçi sırası (M4) |
| `src/gui/screens/settings/{mod,connections,order,speech,youtube,playback,look,cache,advanced,logic}.rs` (yeni) | Ayarlar ekranı ve mantığı |
| `src/hardware/{mod,linux,windows,catalog}.rs` (yeni), `assets/hardware-models.json` | Donanım tanıma, katalog, katman hesabı |
| `src/source/browsers/{mod,linux,windows,family}.rs`, `src/source/auth.rs` | Genişletilmiş tarama, aile algısı, mutlak Chromium profili |
| `src/gui/screens/first_run.rs` (yeni) | İlk açılış (eski `src/gui/first_run.rs` çizimi silinir, mantığı taşınır) |
| `src/gui/snapshots.rs` | 6b durumları, iki dilde |

İlerleme defteri: `.superpowers/sdd/2026-12-02-plan-6b/progress.md` (git dışı).

**Görev 0 (yönetici, kod yok):** Figma 3-1077 ve 3-1547 PNG'lerini `figma/` klasörüne dışa aktar (Figma MCP `get_screenshot`); `bengu havuz`; Ollama kütüphanesinden `gemma4:e2b`, `gemma4:e4b`, `gemma4:26b` (ve katalog adayları) adlarını ve boyutlarını doğrula, sonucu defterde yaz (Görev 5 bu tabloyu kullanır).

---

### Task 1: Arayüz dili (TR/EN) — altyapı, tablolar, seçim

**Files:**
- Create: `src/i18n.rs`
- Modify: `src/lib.rs`, `src/main.rs` (dil `Cli::parse()`'tan önce kurulur), `src/app_settings.rs`, `src/messages.rs`, `src/gui/text.rs`, `src/gui/app.rs` (açılışta ve ayar değişince `i18n::set`), `src/gui/settings.rs` (eski Görünüm bölümüne geçici "Arayüz dili" satırı; Görev 4 yeniden yazar), `src/gui/youtube_ui.rs` (`is_sign_in_text`), `src/gui/snapshots.rs`, her `text::X` / `messages::X` çağrı yeri, `Cargo.toml` (`sys-locale`), `AGENTS.md`, `README.md`, `README-tr.md`

**Interfaces:**
- Produces:
  - `pub enum Lang { Tr, En }`; `pub enum UiLang { System, Tr, En }` (serde `snake_case`, varsayılan `System`; bilinmeyen değer `System` okunur — `#[serde(other)]` ya da özel `Deserialize`).
  - `pub fn i18n::lang() -> Lang` (küresel `AtomicU8`, varsayılan `En` değil, `detect()` sonucu); `pub fn i18n::set(choice: UiLang)`; `pub fn i18n::resolve(choice: UiLang, locale: Option<&str>) -> Lang` (saf: `tr*` büyük/küçük harf duyarsız → `Tr`, gerisi/yok → `En`); `pub fn i18n::system_locale() -> Option<String>` (`sys_locale::get_locale()`).
  - `texts!` makrosu: `texts! { pub struct Texts; open: "İzle", "Watch"; bad_link: "…", "…"; }` → `pub struct Texts { pub open: &'static str, … }`, `pub static TR: Texts`, `pub static EN: Texts`, `impl Texts { pub fn pairs() -> Vec<(&'static str, &'static str, &'static str)> /* (anahtar, tr, en) */ }`. Bir dili eksik satır derlenmez.
  - `pub fn text::tx() -> &'static Texts`, `pub fn messages::mx() -> &'static Messages`. Sabit çağrılar `text::OPEN` → `text::tx().open`, `messages::ERR_X` → `messages::mx().err_x` (mekanik dönüşüm). Değişkenli işlevler adlarını ve imzalarını korur, gövdeleri `match i18n::lang()` içerir.
  - `text::lang_name(code)` seçili arayüz diliyle ("en" → "İngilizce" / "English").
  - `AppSettings { …, ui_lang: UiLang }`. Komut satırı `app.toml`'u okuyabilirse onu, yoksa sistem dilini kullanır; okunamayan `app.toml` dili bozmaz (sistem dili).
  - `youtube_ui::is_sign_in_text(msg)` her iki dildeki `err_yt_sign_in` ve `yt_session_failed` ile eşleşir (M2 de kapanır: `screens/jobs.rs` aynı işlevi kullanır).
  - Görüntü testi: her durum TR'de mevcut adla, EN'de `-en` sonekiyle yazılır (`library-default-1100-en.png`).

- [ ] **Step 1: Failing testler**

```rust
// src/i18n.rs
#[test] fn system_locale_maps() {
    assert_eq!(resolve(UiLang::System, Some("tr_TR.UTF-8")), Lang::Tr);
    assert_eq!(resolve(UiLang::System, Some("TR")), Lang::Tr);
    assert_eq!(resolve(UiLang::System, Some("en-US")), Lang::En);
    assert_eq!(resolve(UiLang::System, Some("C")), Lang::En);
    assert_eq!(resolve(UiLang::System, Some("POSIX")), Lang::En);
    assert_eq!(resolve(UiLang::System, None), Lang::En);
    assert_eq!(resolve(UiLang::Tr, Some("en_US")), Lang::Tr);
    assert_eq!(resolve(UiLang::En, Some("tr_TR")), Lang::En);
}
// src/app_settings.rs
#[test] fn unknown_ui_lang_reads_as_system() {
    let s: AppSettings = toml::from_str("ui_lang = \"de\"").unwrap();
    assert_eq!(s.ui_lang, UiLang::System);
}
// src/gui/text.rs ve src/messages.rs (ikisinde aynı biçim)
#[test] fn every_key_has_two_real_texts() {
    for (k, tr, en) in Texts::pairs() {
        assert!(!tr.trim().is_empty() && !en.trim().is_empty(), "{k}");
    }
    // TR ile aynı EN metni yalnız izinli anahtarlarda (marka, "Ollama", "OK" gibi): ALLOW_SAME
    let same: Vec<_> = Texts::pairs().into_iter()
        .filter(|(k, tr, en)| tr == en && !ALLOW_SAME.contains(k)).map(|p| p.0).collect();
    assert!(same.is_empty(), "çevrilmemiş: {same:?}");
}
#[test] fn english_has_no_turkish_letters() { /* EN metinlerinde ç ğ ı ö ş ü İ Ç Ğ Ö Ş Ü yok (ALLOW_SAME dışında) */ }
// src/gui/youtube_ui.rs
#[test] fn sign_in_text_detected_in_both_languages() {
    assert!(is_sign_in_text(crate::messages::TR.err_yt_sign_in));
    assert!(is_sign_in_text(crate::messages::EN.err_yt_sign_in));
    assert!(!is_sign_in_text("başka bir hata"));
}
#[test] fn lang_names_follow_ui_language() { /* set(En) → lang_name("tr")=="Turkish"; set(Tr) → "Türkçe"; testler küresel dili değiştirdiği için bir kilit (static Mutex) altında */ }
```

- [ ] **Step 2: FAIL gör** — `cargo test --lib i18n` (modül yok).
- [ ] **Step 3: `src/i18n.rs` + `AppSettings.ui_lang`.** `main.rs`: `app.toml` okunur → `i18n::set` → sonra `Cli::parse()` (clap `about = messages::mx().about` çalışma anında değerlendirilir).
- [ ] **Step 4: `messages.rs`'i tabloya çevir**, çağrı yerlerini dönüştür, İngilizce metinleri yaz. Komut satırı metinleri kısa, düz İngilizce. Commit: `feat(i18n): language table for command-line messages`
- [ ] **Step 5: `gui/text.rs`'i tabloya çevir**, çağrı yerleri, `lang_name`, Türkçe ek kuralları (`resume_from`'un "'tan/'ten"i) yalnız TR kolunda; EN: "Resume from 12:40". `const SECTIONS` gibi sabit diziler işleve döner.
- [ ] **Step 6: Seçim.** Eski Ayarlar → Görünüm'e "Arayüz dili: Sistem / Türkçe / English" bölümlü seçici; değişince `app.toml` yazılır, `i18n::set`, `ctx.request_repaint()` — yeniden başlatma yok.
- [ ] **Step 7: Görüntü testi iki dilde**; uygulayıcı EN görüntülerinde kesik/taşan metne bakar (EN daha uzun) ve düzeltir.
- [ ] **Step 8: AGENTS.md** "Kullanıcıya görünen mesajlar Türkçe…" satırı → "Kullanıcıya görünen metin iki dilde (TR/EN), `src/gui/text.rs` ve `src/messages.rs` tablolarında; yeni anahtar iki dille birlikte eklenir." README EN/TR: arayüz dili.
- [ ] **Step 9: Yeşil + Opus görsel değerlendirici** (EN ve TR 30'ar görüntü; yalnız kesik/taşma/hiza).
- [ ] **Step 10: Commit** — `feat(i18n): interface language setting with Turkish and English`

Gözden geçirici: Sonnet (ayar dosyası okuma, küresel durum).

---

### Task 2: Kütüphane veri boşlukları

**Files:**
- Modify: `src/gui/launcher.rs` (küçük resim işçisi), `src/cache.rs`, `src/source/youtube.rs` (kanal+süre sorgusu), `src/gui/screens/library.rs`, `src/gui/text.rs`, `src/gui/snapshots.rs`
- Test: aynı dosyaların test modülleri

**Interfaces:**
- Consumes: 6a `Cache::set_channel`, `Cache::set_duration`, `fetch_channel_avatar`, `channel_id_from_url`.
- Produces:
  - `pub async fn youtube::video_details(id: &str) -> Result<VideoDetails, String>`; `pub struct VideoDetails { pub channel_name: Option<String>, pub channel_url: Option<String>, pub duration_secs: Option<u64> }` (rustypipe `query().video_details`/`player` — hangisi süre ve kanalı tek istekte veriyorsa; 15 sn sınır).
  - `pub fn launcher::backfill_needed(row: &Listing) -> bool` — YouTube kimliği olan ve (`channel_name` ya da `duration_secs`) eksik satır; yerel dosya kimliği hiçbir zaman.
  - İşçi sırası (M4): önce bekleyen bütün küçük resimler, sonra geri doldurma, sonra kanal fotoğrafları. Kanal kimliği → indirilmiş `channel.jpg` hatırlanır (aynı kanalın ikinci videosu kopyalar, sorgu yok). Başarısız geri doldurma oturum başına bir kez denenir (her karede değil).
  - `pub fn library::is_local(row: &Listing) -> bool`. Yerel dosya kartı: küçük resim alanında `raised` zemin + ortada dosya simgesi (phosphor `FILE_VIDEO` / ses için `FILE_AUDIO`), kanal satırında simge + "Yerel dosya" / "Local file". Kanal satırının yeri her kartta korunur (hiza).
- **Önce tanı (systematic-debugging):** (a) canlı Kütüphane görüntüsünü Figma 1-371 ile karşılaştır; başlık ile durum çipi arası boşluğu ölç (canlıda ~77 px) ve Figma değerine indir — fark kart yüksekliği formülündeyse onu düzelt; (b) TechHut kaydında `meta.json`'da kanal var ama kartta yok: açılışta okunan liste mi eski, alan adı mı uyuşmuyor, `Listing` dolduruluyor mu — kök nedeni defterde yaz, testle sabitle.

- [ ] **Step 1: Tanı** (yukarıdaki a/b), bulgular `progress.md`'ye.
- [ ] **Step 2: Failing testler**

```rust
#[test] fn backfill_only_for_youtube_rows_missing_fields() {
    let mut r = listing("dQw4w9WgXcQ"); r.channel_name = None; r.duration_secs = Some(10);
    assert!(backfill_needed(&r));
    r.channel_name = Some("K".into()); assert!(!backfill_needed(&r));
    let mut local = listing("local-3f2a…"); local.channel_name = None;
    assert!(!backfill_needed(&local));
}
#[test] fn thumbnails_before_backfill_before_avatars() { /* işçi kuyruğu sıralama işlevi: [Avatar(a), Thumb(b), Backfill(c), Thumb(d)] → [Thumb(b), Thumb(d), Backfill(c), Avatar(a)] */ }
#[test] fn same_channel_avatar_is_copied_not_fetched() { /* hatıra tablosu: ikinci istek Copy(path) döner */ }
#[test] fn local_card_shows_local_row_and_placeholder() { /* kittest: yerel satırda "Yerel dosya" metni var, kart yüksekliği YouTube kartıyla aynı */ }
#[test] fn channel_from_meta_reaches_card() { /* tanı (b)'nin kök nedenini sabitleyen test */ }
```

- [ ] **Step 3: FAIL. Step 4: Uygula.** Geri doldurma yalnız ağ varken ve kullanıcı Kütüphane'deyken çalışır; meta yazımı `update_meta` ile (video silindiyse yazmaz). **Step 5: Yeşil.**
- [ ] **Step 6: Görüntü** (`library-default` 3 genişlik, TR+EN; sahte veriye bir yerel dosya satırı eklenir) + Opus görsel değerlendirici: Figma 1-2/1-371/1-740 ile hiza ve boşluk.
- [ ] **Step 7: Commit** (README EN/TR: eski kayıtlara kanal/süre gelir, yerel dosya kartı) — `feat(library): backfill channel and duration, local file cards`

Gözden geçirici: Sonnet (ağ, dosya yazma, eşzamanlı işçi).

---

### Task 3: Ayarlar iskeleti — gezinme, satır, Bağlantılar, Model sırası

**Files:**
- Create: `src/gui/screens/settings/{mod,logic,connections,order}.rs`
- Modify: `src/gui/settings.rs` (mantık işlevleri `logic.rs`'e taşınır: `mask_key`, `source_of`, `move_engine`, `move_model`, `add_gemini_key`, `remove_gemini_key`, `ollama_*`, `add_ollama_model`, `remove_model`, `valid_lang`, `quality_label`, `direction_to_save`, `key_addable`), `src/gui/shell.rs` (Settings rotası yeni ekranı çağırır), `src/gui/screens/mod.rs` (yasak testi alt klasörü tarar), `src/gui/text.rs`, `src/gui/snapshots.rs`

**Interfaces:**
- Produces:
  - `pub enum SettingsSection { Connections, Order, Speech, Youtube, Playback, Look, Cache, Advanced }` (bu sırayla; `ALL: [SettingsSection; 8]`, `label()` → `tx()`).
  - `pub fn nav_vertical(window_w: f32) -> bool` → `window_w >= 1300.`
  - `pub struct SettingsScreen` — `new(ctx, paths)`, `show(&mut self, ui, t, ctx: &SettingsCtx) -> Option<SettingsAction>`; `SettingsAction` eski `settings::Outcome`'un karşılığı (kaydedildi, model indir, kapat…).
  - `pub fn setting_row(ui, t, title: &str, help: &str, control: impl FnOnce(&mut Ui))` — başlık 14/500, açıklama 13/400 `text2`, denetim sağda dikey ortalı; 700 genişlikte denetim alta iner.
  - Bağlantılar: Gemini anahtarları kartı (maskeli anahtar, durum satırı "Çalışıyor · bugün 88 istek" — istek sayısı `usage`'dan, yoksa yalnız durum; Dene, Ekle, sil) ve Ollama kartı (adres, "Bulundu · n model" çipi, Yeniden ara, model satırları "Kullan"/"Kullanılıyor"). Figma 3-2/3-366/3-730.
  - Model sırası: bağlantı ve model sırası yukarı/aşağı, kalite puanı (`model-quality.json`), "ölçülmedi".
- [ ] **Step 1: Failing testler**

```rust
#[test] fn nav_switches_at_1300() { assert!(!nav_vertical(1299.)); assert!(nav_vertical(1300.)); }
#[test] fn sections_in_spec_order() { assert_eq!(ALL[0], SettingsSection::Connections); assert_eq!(ALL[7], SettingsSection::Advanced); }
#[test] fn settings_screens_use_only_kit() { /* 6a yasak testi screens/settings/*.rs'i de bulur — bilinçli kötü satırla bir kez doğrula, sonra sil */ }
```
Taşınan mantık işlevlerinin mevcut testleri `logic.rs`'e taşınır ve yeşil kalır.
- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil.**
- [ ] **Step 5: Görüntü** `settings-connections`, `settings-order` (3 genişlik × TR/EN) + Opus değerlendirici (Figma 3-2/3-366/3-730).
- [ ] **Step 6: Commit** — `feat(settings): new settings shell with connections and model order`

Gözden geçirici: yönetici diff (taşınan mantık; yeni dış girdi yok) — anahtar ekleme yolu değiştiyse Sonnet.

---

### Task 4: Ayarlar — Oynatma, Görünüm, Önbellek, Gelişmiş

**Files:**
- Create: `src/gui/screens/settings/{playback,look,cache,advanced}.rs`
- Modify: `src/app_settings.rs` (`window_alpha`), `src/gui/app.rs` (alfa → `Tokens::with_bg_alpha`), `src/uninstall.rs` (yalnız çağrı arayüzü gerekirse), `src/setup/mod.rs`, `src/gui/text.rs`, `src/gui/snapshots.rs`, README EN/TR

**Interfaces:**
- Consumes: `uninstall::{Locations, plan, execute, is_safe_target, human_size}`, `setup::run_setup(watch, remove)`, `Cache::default_root`, `Tokens::with_bg_alpha`.
- Produces:
  - Oynatma: dış oynatıcı, pano izleyici (`watch` — kur/kaldır `setup::run_setup(true, remove)`; Windows'ta devre dışı + nedenli ipucu), varsayılan çeviri yönü ("İngilizce → Türkçe" + takas).
  - Görünüm: Tema (Sistem/Koyu/Açık), Arayüz dili (Görev 1'deki satır buraya taşınır), Hareketi azalt, **Pencere saydamlığı** kaydırıcısı `window_alpha: f32` (varsayılan 1.0, alt sınır 0.8 — eval Ö15; okurken `clamp(0.8, 1.0)`).
  - Önbellek: boyut (`dir_size`, arka planda), Klasörü aç, Temizle (onay kutusu, `Danger`).
  - Gelişmiş: "chevren:// bağlantıları" Kaydet/Kaldır (`setup::run_setup(false, remove)`; Linux dışı devre dışı + ipucu), "Ayar dosyaları" Klasörü aç, "Tüm kişisel verileri sil…" → iletişim kutusu (Figma 6-743 biçimi): `uninstall::plan` listesi + boyutlar, yazma alanı, `Danger` düğmesi yalnız `delete_confirmed(input)` doğruyken etkin. Silme bitince uygulama kendini kapatır (veri yok).
  - `pub fn delete_confirmed(input: &str) -> bool` — `input.trim()` Türkçe kurala göre küçültülmüş (`İ`→`i`, `I`→`ı`) hâli `tx().delete_word` ("sil" / "delete") ile eşit.
- [ ] **Step 1: Failing testler**

```rust
#[test] fn delete_confirm_word_rules() {
    i18n_lock(Lang::Tr);
    assert!(delete_confirmed("sil")); assert!(delete_confirmed(" SİL ")); assert!(delete_confirmed("Sil"));
    assert!(!delete_confirmed("si")); assert!(!delete_confirmed("delete"));
    i18n_lock(Lang::En);
    assert!(delete_confirmed("DELETE")); assert!(!delete_confirmed("sil"));
}
#[test] fn window_alpha_is_clamped() {
    let s: AppSettings = toml::from_str("window_alpha = 0.3").unwrap();
    assert_eq!(s.window_alpha(), 0.8);
    assert_eq!(AppSettings::default().window_alpha(), 1.0);
}
#[test] fn uninstall_targets_stay_guarded() { /* plan() çıktısındaki her yol is_safe_target; mevcut testler dokunulmadan yeşil */ }
```
- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil.**
- [ ] **Step 5: Görüntü** `settings-{playback,look,cache,advanced}`, `settings-advanced-delete` (3 × TR/EN), ayrıca `settings-look` açık temada (6a ruling: text3 kontrast ve ipucu rengi açık temada değerlendirilir) + Opus değerlendirici (Figma 3-1077/3-1547, 6-743).
- [ ] **Step 6: Commit** (README EN/TR: Gelişmiş, saydamlık) — `feat(settings): playback, appearance, cache and advanced sections`

Gözden geçirici: Sonnet **zorunlu** (dosya silme, süreç başlatma).

---

### Task 5: Donanım tanıma, katalog ve öneri

**Files:**
- Create: `src/hardware/{mod,catalog}.rs`, `src/hardware/linux.rs` (`#[cfg(target_os = "linux")] mod linux;`), `src/hardware/windows.rs` (`#[cfg(windows)] mod windows;`), `assets/hardware-models.json`
- Modify: `src/lib.rs`, `Cargo.toml` (`[target.'cfg(windows)'.dependencies] windows-sys = { version = "0.59", features = ["Win32_System_SystemInformation"] }`)

**Interfaces:**
- Produces:
  - `pub struct Gpu { pub name: String, pub vram_mb: u64, pub vendor: Vendor }`; `pub enum Vendor { Nvidia, Amd, Intel, Other }`; `pub struct Hardware { pub gpu: Option<Gpu>, pub ram_mb: Option<u64> }`.
  - `pub async fn detect() -> Hardware` — NVIDIA: `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits` (3 sn, `kill_on_drop`); Linux diğer: `/sys/class/drm/card*/device/{vendor,mem_info_vram_total}` (ad: vendor'dan "AMD ekran kartı"; Intel tümleşik ve `mem_info_vram_total` yoksa GPU sayılmaz); RAM: Linux `/proc/meminfo` `MemTotal`, Windows `GlobalMemoryStatusEx`. Windows'ta NVIDIA dışı kart "bilinmiyor" (karar: COM/DXGI bağımlılığı yok).
  - `pub fn parse_nvidia_smi(out: &str) -> Option<Gpu>` (birden çok satır → en büyük bellek), `pub fn parse_meminfo(s: &str) -> Option<u64>`.
  - `pub struct CatalogModel { pub name: String, pub source: Source /* Ollama|Whisper */, pub size_mb: u64, pub need_vram_mb: u64, pub weak: bool, pub quality_ref: Option<String> }`; `pub fn catalog() -> &'static [CatalogModel]` (`include_str!` JSON, testte ayrıştırılır).
  - `pub enum Tier { Recommended, Demanding, Weak, Other }`; `pub fn tiers(hw: &Hardware, source: Source, quality: &ModelQuality) -> Vec<(&'static CatalogModel, Tier)>` — sığan (`need_vram_mb <= vram_mb`) ve ölçülmüş kalitesi en iyi (eşitlikte büyük) → Recommended (tek); sığmayan → Demanding; `weak: true` → Weak; GPU yoksa yerel çeviride Recommended yok ve whisper `small-q5_1` Recommended.
  - JSON alanları: `name`, `source`, `size_mb`, `need_vram_mb`, `weak`, `quality_ref`, `verified` (tarih + kaynak bağlantısı). Whisper boyutları `asr::model::CATALOG`'dan (test ikisinin tutarlılığını denetler); Ollama adları/boyutları Görev 0 doğrulamasından. `need_vram_mb` kuralı JSON başında `need_rule` olarak yazılır (dosya boyutu × 1,2 + 512 MB bağlam payı; whisper için whisper.cpp README bellek tablosu).
- [ ] **Step 1: Failing testler**

```rust
#[test] fn parse_nvidia_smi_cases() {
    assert_eq!(parse_nvidia_smi("NVIDIA GeForce RTX 4060, 8188\n").unwrap().vram_mb, 8188);
    assert_eq!(parse_nvidia_smi("A, 4096\nB, 12288\n").unwrap().name, "B");
    assert!(parse_nvidia_smi("").is_none());
    assert!(parse_nvidia_smi("NVIDIA-SMI has failed").is_none());
}
#[test] fn parse_meminfo_reads_total() { assert_eq!(parse_meminfo("MemTotal:       32768000 kB\n"), Some(32000)); }
#[test] fn catalog_parses_and_matches_whisper_sizes() { /* her Whisper girdisi asr::model::CATALOG'da, boyut ±1 MB */ }
#[test] fn recommend_8gb_nvidia() { /* 8 GB: yerel çeviri Recommended == gemma4:e4b, 26b Demanding; whisper Recommended large-v3-turbo(-q5_0), large-v3 Demanding */ }
#[test] fn recommend_with_unknown_hardware() { /* gpu None: Ollama'da Recommended yok, whisper Recommended small-q5_1; panik yok */ }
#[test] fn detect_times_out() { /* sahte komut (sleep eden betik değil: tokio duraklatılmış zaman + enjekte edilen komut çalıştırıcı) → None, 3 sn */ }
```
- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil + `cargo check --target x86_64-pc-windows-gnu` varsa yerelde, yoksa CI'ya bırak (defterde not).**
- [ ] **Step 5: Gerçek deneme:** bu makinede `detect()` çıktısını defterde yaz (gerçek kart adı/bellek).
- [ ] **Step 6: Commit** — `feat(hardware): detect GPU and memory, tiered model catalog`

Gözden geçirici: Sonnet **zorunlu** (süreç başlatma, platform kodu).

---

### Task 6: Ayarlar — Konuşma tanıma ve donanım kutusu

**Files:**
- Create: `src/gui/screens/settings/speech.rs`
- Modify: `src/gui/app.rs` (açılışta `hardware::detect` arka planda, sonuç `Arc<Mutex<Option<Hardware>>>`), `src/gui/text.rs`, `src/gui/snapshots.rs`, README EN/TR

**Interfaces:**
- Consumes: `hardware::{Hardware, tiers, Tier, catalog}`, eski `settings::Downloads` (indirme, iptal, kısmi ilerleme — `logic.rs`'e taşınır), `delete_speech_model`, `lock_is_live`.
- Produces (Figma 13-2):
  - Donanım kutusu (accentC zemin): "Bilgisayarın: <kart> · <n> GB ekran belleği · <m> GB bellek", 8 GB kuralı satırı (`vram_mb <= 8192` ise "konuşma tanıma ile yerel çeviri sırayla çalışır"), Yeniden tara.
  - "Çeviri modeli (bu bilgisayarda)" listesi: radyo, ad, katman çipi (Önerilen accent / Zorlayıcı danger / ölçülmedi nötr / Kurulu), alt satır boyut + not, düğme İndir · boyut / Yine de indir (Zorlayıcı) / yok (kurulu). Seçmek Ollama modelini sıraya ekler (`add_ollama_model`); indirmek `ollama pull` değil — Ollama'nın `/api/pull` uç noktası (ilerlemeli); Ollama yoksa düğme devre dışı + ipucu "Ollama bulunamadı".
  - "Konuşma tanıma modeli" listesi: aynı satır, indir/sil/klasörü aç (mevcut whisper indirme yolu).
  - Zayıf donanım kutusu (yalnız GPU yokken ya da `vram_mb < 4096`): "Çeviri buluta geçer" + Anahtar ekle (Bağlantılar'a gider), "Konuşma tanıma: small-q5_1".
- [ ] **Step 1: Failing testler**

```rust
#[test] fn hardware_line_formats() { /* Gpu{RTX, 8192}, ram 32768 → "Bilgisayarın: NVIDIA GeForce … · 8 GB ekran belleği · 32 GB bellek"; EN karşılığı */ }
#[test] fn weak_box_only_on_weak_hardware() { /* gpu None → true; 8 GB → false; 2 GB → true */ }
#[test] fn ollama_pull_progress_parses() { /* {"status":"pulling","total":100,"completed":40} satırı → 0.4; "success" → bitti */ }
```
- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil.**
- [ ] **Step 5: Görüntü** `settings-speech` (sahte 8 GB NVIDIA) ve `settings-speech-weak` (GPU yok), 3 × TR/EN + Opus değerlendirici (Figma 13-2).
- [ ] **Step 6: Commit** (README EN/TR: donanım önerisi) — `feat(settings): speech and local models with hardware-based tiers`

Gözden geçirici: Sonnet **zorunlu** (ağ indirme, dosya silme).

---

### Task 7: Tarayıcı taraması — Linux genişlemesi, Windows, özel klasör

**Files:**
- Create: `src/source/browsers/family.rs`, `src/source/browsers/windows.rs` (`#[cfg(windows)] mod windows;`)
- Modify: `src/source/browsers/{mod,linux}.rs`, `src/source/auth.rs`

**Interfaces:**
- Produces:
  - `pub enum BrowserFamily { Firefox, Chromium }`; `BrowserProfile { label, auth, family: BrowserFamily, browser: String /* görünen ad */, profile_count: usize }`.
  - `pub fn family_of_dir(dir: &Path) -> Result<BrowserFamily, ProfileDirError>` — yalnız varlık: `cookies.sqlite` → Firefox; `Cookies` ya da `Network/Cookies` → Chromium; yol mutlak değilse / `..` içeriyorsa / yoksa / hiçbiri yoksa ayrı hata (`ProfileDirError::{NotAbsolute, Missing, Unknown}`, metinleri `tx()`'te, yol içermez).
  - `pub fn custom_profile(dir: &Path) -> Result<YoutubeAuth, ProfileDirError>` → Firefox: `Browser{browser:"firefox", profile:Some(abs)}`; Chromium: `Browser{browser:"chromium", profile:Some(abs)}`.
  - `YoutubeAuth::validate`: Chromium ailesinde profil mutlak yol da olabilir (`..` yok). `BROWSERS`'e yt-dlp'nin bildiği `opera`, `whale` eklenir.
  - Linux tablosu (mevcut + yeni): Firefox ailesi Floorp (`.floorp`), Waterfox (`.waterfox`), Mullvad (`.mullvad-browser`… gerçek kök yt-dlp/tarayıcı belgesinden doğrulanır); Chromium ailesi Edge (`.config/microsoft-edge`, ytdlp `edge`), Opera (`.config/opera`, `opera`), Brave Origin, Helium, Thorium, ungoogled-chromium (`chromium` adıyla, profil mutlak yol). Her köke Flatpak (`.var/app/<app-id>/…`) ve Snap (`snap/<ad>/common/…`) karşılığı eklenir. Kökler yalnız `profiles.ini` / `Local State` okunarak gezilir (mevcut kural).
  - `pub fn windows_roots(local: &Path, roaming: &Path) -> Vec<(…)>` saf işlev (Linux'ta test edilir): Edge `Microsoft/Edge/User Data`, Chrome `Google/Chrome/User Data`, Brave `BraveSoftware/Brave-Browser/User Data`, Vivaldi `Vivaldi/User Data` (LOCALAPPDATA); Firefox `Mozilla/Firefox`, Zen `zen`, LibreWolf `librewolf`, Opera `Opera Software/Opera Stable` (APPDATA). `windows::discover` bunları `%LOCALAPPDATA%`/`%APPDATA%` ile çağırır.
  - Her girdide `tested: bool` (spec §12.7): Helium, Brave Origin, Thorium yalnız Görev 8'deki canlı denemeden sonra `true`; denenmeyen "denenmedi", çalışmayan "desteklenmiyor" ipucuyla listede kalır.
- [ ] **Step 1: Failing testler**

```rust
#[test] fn custom_profile_family_detection() {
    let d = tempdir(); std::fs::write(d.path().join("cookies.sqlite"), b"").unwrap();
    assert_eq!(family_of_dir(d.path()).unwrap(), BrowserFamily::Firefox);
    let c = tempdir(); std::fs::create_dir(c.path().join("Network")).unwrap();
    std::fs::write(c.path().join("Network/Cookies"), b"").unwrap();
    assert_eq!(family_of_dir(c.path()).unwrap(), BrowserFamily::Chromium);
    assert_eq!(family_of_dir(Path::new("rel/dir")), Err(ProfileDirError::NotAbsolute));
    assert_eq!(family_of_dir(&d.path().join("../x")), Err(ProfileDirError::NotAbsolute));
    assert_eq!(family_of_dir(tempdir().path()), Err(ProfileDirError::Unknown));
}
#[test] fn flatpak_and_snap_roots_found() { /* sahte ev: .var/app/org.mozilla.firefox/.mozilla/firefox/profiles.ini + snap/chromium/common/chromium/Local State → iki profil */ }
#[test] fn windows_roots_list() { /* windows_roots("C:/L","C:/R") Edge, Chrome, Brave, Firefox, Opera, Vivaldi, Zen, LibreWolf içerir */ }
#[test] fn chromium_absolute_profile_validates() { /* Browser{chromium, Some("/abs/Helium/Default")} ok; Some("/a/../b") hata */ }
#[test] fn labels_and_errors_carry_no_paths() { /* hata metinlerinde "/" yok */ }
```
- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil (Windows modülü CI'da derlenir).**
- [ ] **Step 5: Commit** — `feat(auth): more browsers, Flatpak/Snap and Windows profiles, custom folder`

Gözden geçirici: Sonnet **zorunlu** (dış girdi yol, gizlilik).

---

### Task 8: Ayarlar — YouTube oturumu ve canlı tarayıcı denemesi

**Files:**
- Create: `src/gui/screens/settings/youtube.rs`
- Modify: `src/gui/youtube_ui.rs` (durum/işçi mantığı kalır, çizim eski `show` silinir), `src/gui/text.rs`, `src/gui/snapshots.rs`, `src/source/browsers/linux.rs` (`tested` bayrakları), README EN/TR

**Interfaces:**
- Consumes: Görev 7 `BrowserProfile`, `custom_profile`, `auth::probe` (mevcut Dene), `youtube_ui::save_in_background`.
- Produces (Figma 13-358): "Bu bilgisayarda bulunanlar (n)"; satır: radyo, baş harf karesi (`avatar`), ad + durum çipi ("Çalışıyor · 2 dk önce denendi" — zaman gerçek deneme anından), "<aile> ailesi · profil: <ad>" ya da "n profil", sağda Dene (seçiliyse) / Profil ⌄ menüsü; "Listede yok mu?" satırı → yol alanı + Ekle (hata `ProfileDirError` metni); cookies.txt (yol alanı, mevcut doğrulama); Kapalı. Figma'daki alt Windows notu kutusu çizilmez; yerine **yalnız Windows'ta**, Dene başarısız olunca kilit uyarısı: probe stderr'i kilit hatasıysa (`auth::is_cookie_locked(stderr)`: "Could not copy Chrome cookie database" / "database is locked") "Tarayıcıyı kapatıp yeniden dene".
  - `pub fn auth::is_cookie_locked(stderr: &str) -> bool`.
- [ ] **Step 1: Failing testler** — `cookie_lock_detected`, `tried_ago_text` ("2 dk önce denendi" / "tried 2 min ago"), `untested_browser_has_tip`.
- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil.**
- [ ] **Step 5: Canlı deneme (yönetici, kullanıcının makinesi, spec §12.7):** Helium, Brave Origin, Thorium kuruluysa her biri için Dene bir kez (yt-dlp kısa istek; Gemini kotası harcamaz). Sonuç → `tested`/`desteklenmiyor` bayrağı; kurulu değilse "denenmedi". Defterde gerçek çıktı.
- [ ] **Step 6: Görüntü** `settings-youtube` (3 × TR/EN) + Opus değerlendirici (Figma 13-358).
- [ ] **Step 7: Commit** — `feat(settings): youtube session page with browser families and custom folder`

Gözden geçirici: Sonnet **zorunlu** (süreç, dış girdi).

---

### Task 9: İlk açılış

**Files:**
- Create: `src/gui/screens/first_run.rs`
- Modify: `src/gui/first_run.rs` (çizim silinir; `needs_first_run`, `gemini_engine`, `ollama_engine`, `save_engine` kalır), `src/gui/app.rs`, `src/gui/text.rs`, `src/gui/snapshots.rs`, README EN/TR

**Interfaces:**
- Consumes: `hardware::{Hardware, tiers}`, `connect` (anahtar denemesi), Ollama model listesi, Görev 6 Ollama pull.
- Produces (Figma 6-2/6-52/6-102, 13-721): marka 48 px, başlık "Çeviri için bir yol seç", üstte donanım özeti + öneri satırı; iki kart: Bulut · Gemini (anahtar alanı + Dene + "Anahtarı Google AI Studio'dan alırsın →") ve Bu bilgisayarda · Ollama (bulundu çipi + model radyoları, önerilen seçili, kurulu değilse boyutuyla). Zayıf donanımda Gemini kartı seçili ve öneri satırı bunu söyler. "Kaydet ve başla" (indirme varsa "Kaydet ve başla · 6,6 GB indir") ve "Şimdilik geç". Durumlar: `FirstRunState::{KeyBad, NoNetwork, NoOllama, NoModel, SaveFailed}` — her biri tek satır, kart içinde.
  - `pub fn preselect(hw: &Hardware, ollama_models: &[String]) -> Preselect { Gemini | Ollama(String) }` (saf).
- [ ] **Step 1: Failing testler** — `preselect_weak_goes_gemini`, `preselect_8gb_picks_recommended_installed`, `start_label_shows_download_size`.
- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil.**
- [ ] **Step 5: Görüntü** `first-run-{default,weak,key-bad}` (3 × TR/EN) + Opus değerlendirici.
- [ ] **Step 6: Commit** — `feat(gui): first run with hardware-based suggestion`

Gözden geçirici: Sonnet (anahtar kaydı, ağ).

---

### Task 10: 6a artıkları, eski kodun silinmesi, görsel tur

**Files:**
- Modify: `src/gui/session.rs`, `src/gui/queue.rs`, `src/gui/screens/{library,jobs}.rs`, `src/gui/launcher.rs`, `src/gui/app.rs`, README EN/TR
- Delete: `src/gui/settings.rs` çizim kodu (dosya tamamen gider; mantık Görev 3'te taşındı)

**Interfaces / işler:**
  - `Command::Enqueue { …, refresh: bool, refresh_whisper: bool }`; oynatıcısız sistemde (Windows) ⋯ menüsündeki "Yeniden çevir" ve "Konuşma tanımayla yeniden yaz" görünür ve bu bayraklarla kuyruğa koyar (6a ruling T8).
  - Aynı video ikinci kez Enqueue → kuyruk değişmez, not "Bu video zaten sırada" (M5). Test: `second_enqueue_keeps_job_and_notes`.
  - M1 çift "Dışa aktarılamadı:" — test `export_error_not_wrapped_twice`. M3 `export_target` ölü kodu sil. M6 rozet yalnız çalışan+sıradaki (test). M7 README "Başlatıcının sağ üstü" → kenar çubuğu. M8 oturum yokken Enqueue/DeleteLangs/Card hata notu verir (test). M10 silme kutusu açıkken dil listesi güncellenir; "hepsi işaretli" kararı kutunun açıldığı andaki dillerle değil onay anındakilerle (test). M9 testteki ifade düzeyi `#[cfg(unix)]` → modül düzeyi.
  - Görsel tur: 6a eval Ö1–Ö14 (Ö15 Görev 4'te kapandı) — her madde ya düzeltilir ya defterde "kabul, neden" ile kapanır.
- [ ] **Step 1: Failing testler** (yukarıdaki adlar). **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil.**
- [ ] **Step 5: Tüm görüntüler** (6a + 6b durumları × 3 × TR/EN) + Opus değerlendirici bütün set.
- [ ] **Step 6: Commit'ler** — `fix(gui): …` madde başına ya da mantıklı gruplar; `refactor(gui): remove the old settings page`.

Gözden geçirici: Sonnet (eşzamanlılık: kuyruk, silme).

---

## Kapanış (yönetici)

1. Opus tüm dal incelemesi (`git diff 13cd692..HEAD`) + agy salt okur inceleme (diff dosyası verilerek).
2. Kapılar yerelde yeşil; kullanıcı izniyle `rewrite`'a push; CI (Linux, Vulkan, Windows, Distros) yeşil.
3. Canlı deneme (imleç protokolü): dil değiştirme TR↔EN yeniden başlatmadan, Ayarlar her bölüm, Yeniden tara, bir tarayıcı Dene, ilk açılış (geçici `XDG_CONFIG_HOME`/`XDG_DATA_HOME` ile boş yapılandırma; gerçek ayarlara dokunulmaz), Kütüphane'de eski kayıtta kanal/süre gelmesi. 6a'dan kalan tıklamalı adımlar (Shift+Enter → İşler, kanal adı, ⋯ → dışa aktar).
4. ≤40 satır `HANDOFF.md` (6c), 6c oturumunu başlat.
