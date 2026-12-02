# Plan 6a — Temel, kabuk ve listeler (Arayüz v3) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Yeni görsel dili (token, bileşen, simge, katman) ve kenar çubuklu kabuğu kurmak; Kütüphane, İşler ve Kota ekranlarını Figma hedefiyle 1900/1100/700'de eşleşecek şekilde yazmak. Ayarlar ve oynatıcı bu planda eski görünümleriyle yeni kabuğun içinde çalışmaya devam eder.

**Architecture:** Ekran kodu `src/gui/screens/`, ortak bileşenler `src/gui/ui/`, kabuk `src/gui/shell.rs`. Durum/mantık modülleri (`session`, `queue`, `launcher`'ın işçileri, `grid`, `usage`) korunur, ekranlar bunları okur ve `Command` gönderir. Bileşenler ipucusuz kurulamaz (API zorunlu kılar); ekranlarda ham egui düğmesi bir birim testiyle yasaklanır.

**Tech Stack:** Rust, eframe/egui 0.32 (glow), egui-phosphor simgeleri, egui_kittest (wgpu) ekransız görüntü testi, rustypipe 0.11, yt-dlp, ImageMagick (yalnız geliştirmede, simge boyları için).

**Spec:** `docs/superpowers/specs/2026-12-02-plan-6-arayuz-v3-design.md` (§4.1 6a kapsamı, §5 görsel dil, §6 tablo, §7.1–7.2, §12, §12.1). Görsel hedef: `.superpowers/sdd/2026-12-02-plan-6-arayuz-yeniden/figma/<düğüm>.png` (Figma düğüm tablosu spec §11). Ölçü gerekirse Figma `1PVekrIOcGECVyw1tDZ295` düğümü `use_figma` ile salt okunur sorgulanır.

## Global Constraints

- AGENTS.md Global Constraints aynen: kullanıcı metni `src/gui/text.rs` / `src/messages.rs`'te sabit; dil kodu koda gömülmez (`Config.source_lang/target_lang`); Python/Node yok; Windows derlemesi kırılmaz, platform kodu **modül düzeyinde** `#[cfg]` ile kapılanır.
- Commit: İngilizce Conventional Commits, son satır tam olarak `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. `HANDOFF.md` asla stage edilmez.
- Kullanıcıya görünen her özellik `README.md` + `README-tr.md` güncellemesiyle aynı commit'te.
- Her görev sonunda: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` ve `cargo clippy --all-targets --features cuda -- -D warnings` yeşil.
- Token değerleri (koyu / açık), spec §5.1'den aynen: bg #0F1113/#F6F7F6, surface #16191C/#FFFFFF, raised #1D2125/#EEF1F0, hover #23282D/#E4E9E7, line #2A3036/#D8DEDC, text #E8ECEB/#15191A, text2 #A4ADAD/#4F5859, text3 #7D8787/#6B7475, accent #FF8A5B/#C2410C, accentC #3D2016/#FCE3D8, onAccent #2A0E07/#FFFFFF, danger #F25F7A/#B4233F, dangerC #3A1A22/#F9DCE2.
- Yazı ölçeği: ekran başlığı 24/600, bölüm 15/600, gövde 14/400, düğme ve kart başlığı 14/500, etiket 13/500, yardım 13/400; en küçük 13 px. Aralık ölçeği 4·8·12·16·20·24·32·48. Düğme 36 px (birincil 40–44). Köşe: çip tam, düğme 10, kart 14–16, iletişim 18, ipucu 8.
- Yerleşim: kenar çubuğu 232 px (pencere ≥900) / 64 px simge şeridi (<900); yan boşluk 48 (≥1300) / 32 (900–1300) / 16 (<900); içerik en çok 1600. Izgara sütunu `clamp(floor((CW+16)/256), 1, 5)`, yatay aralık 16, dikey 28, kart genişliği FILL (`(CW − 16·(n−1))/n`), kart başlığı sabit 2 satır (40 px).
- İpucu: "<Ad> · <ne yapar>", 500 ms gecikme (test modunda 0), 8 px altta, sığmazsa üstte; açık yüzey + koyu yazı 13/500, köşe 8; devre dışıysa nedeni söyler.
- Açılır kutular `egui::Order::Foreground` katmanında ve tam opak; kutu açıkken kart hover'ı çizilmez. Hareket: seçim 120, açılır kutu 140 (opaklık + 4 px), şerit 180 ms; "Hareketi azalt" açıkken 0.
- Tek yön adı: "İngilizce → Türkçe" (dil adı listeden gelir), yanında takas düğmesi.
- Kart durumu her zaman aynı 27 px çiptir; "Türkçe hazır" nötr çip + tik.
- Windows'ta (oynatıcı yok) birincil düğme "Çevir"; ipucu "Bu sistemde oynatma henüz yok; altyazı dosyası hazırlanır".
- Çerez/tarayıcı veritabanı okunmaz; kanal fotoğrafı ve küçük resim aynı boyut sınırı ve hata kurallarıyla iner.

## Review Focus

1. **Eski önbellek (kanal bilgisi yok, `meta.json`'da yeni alan yok):** kart kanal satırında baş harf dairesi + "Kanal bilinmiyor" yerine boş satır değil, satır tamamen çizilmez ama kart yüksekliği değişmez (durum çipleri hizalı kalır). Test: Görev 5 `old_meta_without_channel_reads`, Görev 7 `card_height_same_without_channel`.
2. **Bağlantı çubuğuna YouTube olmayan girdi (yerel dosya yolu, bozuk URL, boş) ile "Yalnız çevir":** video kimliği çözülemezse iş kuyruğa girmez, Türkçe hata notu çıkar, uygulama donmaz. Test: Görev 6 `enqueue_without_video_id_reports_error`.
3. **Pencere tam eşik genişliklerinde (899/900, 1299/1300) ve 700'ün altında (ör. 480):** kenar çubuğu ve kenar payı tek bir değere oturur, ızgara en az 1 sütun, süzgeç çipleri düşmez (sığmazsa yatay kaydırma). Test: Görev 4 `breakpoints_are_exclusive`, Görev 7 `filter_chips_never_dropped`.
4. **İndirilenler klasörü yoksa/yazılamıyorsa "Altyazıyı dışa aktar":** dosya ev dizinine düşmez sessizce; hata notu nedeni söyler. Test: Görev 7 `export_target_falls_back_and_reports`.
5. **Kota: yerel motor, kayıt defteri (ledger) dosyası yok, sınırı bilinmeyen model:** "Sınırsız" / "—" gösterilir, uydurma sayı yok. Test: Görev 9 `quota_card_for_unknown_limits`.

## Dosya yapısı

| Dosya | Sorumluluk |
|---|---|
| `src/gui/theme.rs` (değişir) | v3 token'ları, alfa taşıyan zemin/yüzey, yazı ölçeği kurulumu |
| `src/gui/ui/mod.rs` + `button.rs`, `chip.rs`, `tip.rs`, `menu.rs`, `segmented.rs`, `toggle.rs`, `progress.rs`, `avatar.rs`, `dialog.rs`, `toast.rs` | Bileşen kitaplığı |
| `src/gui/brand.rs` | Gömülü simge PNG'leri, pencere simgesi, marka işareti dokusu |
| `src/gui/shell.rs` | Kenar çubuğu / simge şeridi, `Route`, içerik alanı ve kenar payı |
| `src/gui/screens/{mod,library,jobs,quota}.rs` | Ekranlar (yalnız `gui::ui` bileşenleri) |
| `src/gui/launcher.rs` (küçülür) | Kütüphane durumu ve işçileri (liste, küçük resim, kanal fotoğrafı, pano); çizim `screens/library.rs`'e taşınır |
| `src/cache.rs`, `src/source/youtube.rs`, `src/app.rs` | Kanal bilgisi |
| `src/gui/session.rs`, `src/gui/queue.rs` | `Enqueue`, `PauseAll` komutları |
| `src/gui/snapshots.rs` | Tüm 6a ekran/durumlarının 3 genişlikte görüntüsü |
| `assets/icon/` | `chevren-1024.png`, `chevren.svg`, `hicolor/<n>x<n>/apps/chevren.png` (16,24,32,48,64,128,256,512), `chevren.ico` |
| `packaging/chevren.desktop`, `packaging/aur/PKGBUILD` | Uygulama başlatıcı girdisi ve simge kurulumu |

İlerleme defteri: `.superpowers/sdd/2026-12-02-plan-6a/progress.md` (git dışı).

---

### Task 1: v3 token'ları ve saydamlık kapısı

**Files:**
- Modify: `src/gui/theme.rs`, `src/gui/text.rs` (yazı ölçeği), `src/gui/app.rs` (pencere seçenekleri, `clear_color`)
- Test: `src/gui/theme.rs` içi `#[cfg(test)] mod tests`

**Interfaces:**
- Produces:
  - `pub struct Tokens { bg, surface, raised, hover, line, text, text2, text3, accent, accent_c, on_accent, danger, danger_c: Color32 }`, `Tokens::dark()`, `Tokens::light()`, `Tokens::for_mode(dark: bool)`.
  - `impl Tokens { pub fn with_bg_alpha(self, a: f32) -> Tokens }` — yalnız `bg` ve `surface`'in alfasını değiştirir (premultiplied doğru).
  - `pub fn install(ctx: &egui::Context, t: &Tokens, dark: bool)`.
  - `pub fn clear_color(t: &Tokens) -> [f32; 4]` — `eframe::App::clear_color` bunu döndürür (zemin token'dan gelir).
  - `text::title_style()` 24/SemiBold; `text::section_style()` 15/SemiBold; `text::label_style()` 13/Medium; `text::help_style()` 13/Regular. Mevcut adlar korunur, boyutlar spec §5.2'ye çekilir.
- Eski alan adlarını kullanan ekranlar (player_ui, settings, first_run) derlenmeye devam etmeli: eski `raised`/`hover` vb. aynı adla kalır; yeni alanlar eklenir.

- [ ] **Step 1: Failing testler**

```rust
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
    assert_eq!(t.text.a(), 255); // metin hiç saydamlaşmaz
}
#[test]
fn default_window_is_opaque() {
    assert_eq!(clear_color(&Tokens::dark())[3], 1.0);
}
```

- [ ] **Step 2: Çalıştır, başarısız olduğunu gör** — `cargo test --lib gui::theme` → FAIL (alan/işlev yok).
- [ ] **Step 3: Uygula.** `ViewportBuilder::with_transparent(true)` açılır; `GuiApp::clear_color` `theme::clear_color(&self.tokens)` döndürür; her ekran zemini `Frame::new().fill(t.bg)` ile çizer (zemini atlayan ekran kalmaz). Varsayılan alfa 1.
- [ ] **Step 4: Testler + kapılar yeşil.**
- [ ] **Step 5: Commit** — `feat(gui): v3 colour tokens with an alpha-ready background`

---

### Task 2: Bileşen kitaplığı ve ipucu zorunluluğu

**Files:**
- Create: `src/gui/ui/{mod,button,chip,tip,menu,segmented,toggle,progress,avatar,dialog,toast}.rs`, `src/gui/screens/mod.rs` (boş modül + yasak testi)
- Modify: `src/gui/mod.rs` (`pub mod ui; pub mod screens;`)
- Test: her dosyanın içi + `src/gui/screens/mod.rs` testi

**Interfaces:**
- Produces (hepsi `&Tokens` alır, `egui::Response` döndürür):
  - `pub struct Tip { pub name: &'static str, pub what: String, pub shortcut: Option<&'static str>, pub disabled_reason: Option<String> }`; `Tip::new(name, what)`, `.key(k)`, `.disabled(reason)`; `pub fn tip_text(&Tip) -> String` → `"<name> · <what>"`, devre dışıysa `"<name> · <reason>"`.
  - `pub enum BtnKind { Primary, Secondary, Ghost, Danger }`; `pub struct Btn` — `Btn::new(label: &str, tip: Tip)`, `.icon(&'static str)`, `.kind(BtnKind)`, `.enabled(bool)`, `.show(ui, t) -> Response`. `pub struct IconBtn` — `IconBtn::new(icon, tip)`, 36×36.
  - `pub fn chip(ui, t, label, selected: bool, count: Option<usize>, tip: Tip) -> Response`; `pub fn status_chip(ui, t, kind: StatusKind, label: &str)` 27 px; `pub enum StatusKind { Live, Neutral, Ready, Paused, Failed }`.
  - `pub struct Menu` — `Menu::open(ctx, id, anchor: Rect, prefer_above: bool)`, öğe `menu.item(icon, label, tip, shortcut) -> bool`, `menu.separator()`; `Order::Foreground`, opak `raised`, 36 px öğe; `pub fn menu_rect(anchor: Rect, size: Vec2, screen: Rect, prefer_above: bool) -> Rect` (saf).
  - `segmented`, `toggle`, `progress_bar(ui, t, frac, height)`, `avatar(ui, t, name: &str, texture: Option<&TextureHandle>, size)` (fotoğraf yoksa baş harf dairesi; renk adın karmasından token dışı olmayan 6 tonluk sabit listeden), `dialog(ctx, t, id, title, body: impl FnOnce(&mut Ui)) -> Option<DialogResult>` (genişlik 440, köşe 18), `toast(ctx, t, text, action: Option<(&str, Tip)>) -> bool`.
  - `pub fn tooltip_delay(ctx) -> f32` — `CHEVREN_SNAP_DIR` ya da test modunda 0, yoksa 0.5.

- [ ] **Step 1: Failing testler**

```rust
#[test] fn tip_text_formats() {
    assert_eq!(tip_text(&Tip::new("İzle", "videoyu aç ve çevir".into())), "İzle · videoyu aç ve çevir");
    assert_eq!(tip_text(&Tip::new("İndir", "x".into()).disabled("başka bir pencerede iniyor".into())),
               "İndir · başka bir pencerede iniyor");
}
#[test] fn menu_opens_above_when_asked_and_stays_on_screen() {
    let screen = Rect::from_min_size(pos2(0.,0.), vec2(1100.,760.));
    let anchor = Rect::from_min_size(pos2(762.,490.), vec2(32.,32.));
    let r = menu_rect(anchor, vec2(300.,440.), screen, true);
    assert_eq!(r.right(), 794.); assert_eq!(r.bottom(), 486.);
    let low = Rect::from_min_size(pos2(10.,700.), vec2(32.,32.));
    assert!(screen.contains_rect(menu_rect(low, vec2(300.,440.), screen, false)));
}
#[test] fn avatar_initial_is_first_letter_uppercase_turkish() {
    assert_eq!(avatar_initial("ıstanbul kanalı"), "I"); // Türkçe büyük harf kuralı: ı→I
    assert_eq!(avatar_initial("ilber"), "İ");
    assert_eq!(avatar_initial(""), "?");
}
// src/gui/screens/mod.rs
#[test] fn screens_use_only_gui_ui_controls() {
    // src/gui/screens/ altındaki her .rs dosyasını okur; yorum satırları hariç
    // `ui.button(`, `Button::new(`, `ui.small_button(`, `ui.selectable_label(`, `ui.checkbox(`
    // geçerse dosya adı ve satırla başarısız olur.
}
```

- [ ] **Step 2: FAIL gör.**
- [ ] **Step 3: Uygula.** `Btn`/`IconBtn` ipucunu `on_hover_ui_at_pointer` değil, denetimin altına `tip` modülüyle çizer (8 px, sığmazsa üstte). Ham `egui::Button` yalnız `src/gui/ui/` içinde kullanılır.
- [ ] **Step 4: Yeşil.**
- [ ] **Step 5: Commit** — `feat(gui): component kit with mandatory tooltips`

---

### Task 3: Simge ve marka

**Files:**
- Create: `assets/icon/chevren-1024.png`, `assets/icon/chevren.svg`, `assets/icon/hicolor/{16,24,32,48,64,128,256,512}x…/apps/chevren.png`, `assets/icon/chevren.ico`, `src/gui/brand.rs`, `packaging/chevren.desktop`
- Modify: `src/gui/app.rs` (`with_icon`), `packaging/aur/PKGBUILD`, `Cargo.toml` (`image` özelliklerine `png`), `src/gui/mod.rs`

**Interfaces:**
- Produces: `pub fn window_icon() -> egui::IconData` (256 px PNG'den); `pub fn mark(ctx, size: u32) -> TextureHandle` (32/48 px; kenar çubuğu ve ilk açılış).

- [ ] **Step 1: Küçük boy çizimi.** Figma'da 21:2 çerçevesine spec §12.1'deki sadeleştirilmiş 16 ve 24 px çizimi ekle (taban tam taşma köşe 4, glif tabanın %80'i, 16 px'te oynat üçgeni yok, çengel ≥2 px, açık zeminde 1 px rgba(0,0,0,.12) kenar); 16/20/32 px örneklerini koyu ve açık zeminde koy. Büyük simge = "simge/Ç1". Büyük simgeyi 1024 PNG + SVG, küçük çizimi 16 ve 24 PNG olarak dışa aktar.
- [ ] **Step 2: Boyları üret.** 32–512 için `magick chevren-1024.png -resize NxN …`; 16/24 küçük çizimden. `.ico`: `magick hicolor/{16,24,32,48,64,256}…png chevren.ico`. Komutlar `assets/icon/README.md`'ye bir satır olarak yazılır (derlemede dönüştürme yok).
- [ ] **Step 3: Failing test** — `brand::tests::window_icon_is_256_rgba` (`window_icon()` 256×256, `rgba.len()==256*256*4`).
- [ ] **Step 4: Uygula.** `packaging/chevren.desktop`: `Name=chevren`, `Exec=/usr/bin/chevren gui %u`, `Icon=chevren`, `Categories=AudioVideo;Video;`, `MimeType=x-scheme-handler/chevren;` değil (o `chevren-url.desktop`'ta kalır). PKGBUILD her hicolor boyunu `/usr/share/icons/hicolor/<n>x<n>/apps/chevren.png`'ye, desktop dosyasını `/usr/share/applications/`'a kurar.
- [ ] **Step 5: Yeşil + `desktop-file-validate packaging/chevren.desktop` (varsa) temiz.**
- [ ] **Step 6: Commit** (README EN/TR: simge ve başlatıcı girdisi) — `feat(gui): app icon, window icon and launcher entry`

---

### Task 4: Kabuk — kenar çubuğu, simge şeridi, yönlendirme

**Files:**
- Create: `src/gui/shell.rs`
- Modify: `src/gui/app.rs` (`launcher_screen` → `shell::show`), `src/gui/text.rs`

**Interfaces:**
- Consumes: `ui::*`, `brand::mark`, `session.jobs()`, `usage::build_report`.
- Produces:
  - `pub enum Route { Library, Jobs, Quota, Settings }` (varsayılan Library).
  - `pub fn sidebar_width(window_w: f32) -> f32` → 232 (≥900) / 64.
  - `pub fn side_margin(window_w: f32) -> f32` → 48 (≥1300) / 32 (≥900) / 16.
  - `pub fn content_width(window_w: f32, route: Route) -> f32` — pencere − kenar çubuğu − 2·pay, en çok 1600 (Settings 1200).
  - `pub struct ShellOut { pub route: Route, pub content: Rect }`; `pub fn show(ctx, t, state: &mut ShellState, jobs: usize, quota: Option<QuotaSummary>) -> ShellOut`.
  - `pub struct QuotaSummary { pub model: String, pub left: Option<u32>, pub total: Option<u32> }` — kenar çubuğu altı ("Bugün 412 / 500 hak kaldı"); 64 px şeritte 32 px halka + ipucu "Kota · bugün 412/500 kaldı".
- Settings rotası mevcut `settings_screen` çizimini kabuğun içerik alanında çağırır (geçici). Ctrl+, Ayarlar'a gider. Oynatıcı açıkken kabuk çizilmez (değişmez).

- [ ] **Step 1: Failing testler**

```rust
#[test] fn breakpoints_are_exclusive() {
    assert_eq!(sidebar_width(899.), 64.); assert_eq!(sidebar_width(900.), 232.);
    assert_eq!(side_margin(1299.), 32.); assert_eq!(side_margin(1300.), 48.);
    assert_eq!(side_margin(480.), 16.);
}
#[test] fn content_is_capped() {
    assert_eq!(content_width(4000., Route::Library), 1600.);
    assert_eq!(content_width(4000., Route::Settings), 1200.);
    assert_eq!(content_width(1900., Route::Library), 1900. - 232. - 96.);
}
```

- [ ] **Step 2: FAIL. Step 3: Uygula** (görünüm: Figma 1:2 / 1:371 / 1:740 sol sütun). **Step 4: Yeşil.**
- [ ] **Step 5: Commit** (README EN/TR: kenar çubuğu ve sayfalar) — `feat(gui): sidebar shell with library, jobs, quota and settings routes`

---

### Task 5: Kanal bilgisi

**Files:**
- Modify: `src/source/youtube.rs` (`VideoInfo`, `info_from_parts`, `rustypipe_info`), `src/cache.rs` (`Meta`, `Listing`, `write_meta` çağrısı, kanal fotoğrafı indirme), `src/app.rs` (meta yazımı), `src/events.rs` (gerekirse `VideoInfo` olayına kanal)
- Test: aynı dosyaların test modülleri

**Interfaces:**
- Produces:
  - `VideoInfo { …, #[serde(default)] channel: Option<String>, #[serde(default)] uploader: Option<String>, #[serde(default)] channel_id: Option<String>, #[serde(default)] channel_url: Option<String> }`; `impl VideoInfo { pub fn channel_name(&self) -> Option<&str> /* channel, yoksa uploader */; pub fn channel_link(&self) -> Option<String> /* channel_url, yoksa https://www.youtube.com/channel/<id> */ }`.
  - `Meta { …, #[serde(default)] channel_name: Option<String>, #[serde(default)] channel_url: Option<String>, #[serde(default)] channel_avatar: Option<String> /* dosya adı, "channel.jpg" */ }`; `Listing.channel_avatar: Option<PathBuf>` (dosya varsa).
  - `Cache::set_channel(&self, id, name: Option<&str>, url: Option<&str>) -> io::Result<()>`; `Cache::channel_avatar_path(&self, id) -> PathBuf`.
  - `pub async fn fetch_channel_avatar(channel_id: &str, dest: &Path) -> Result<(), String>` — rustypipe `query().channel_videos(id)` `avatar` listesinden ≥48 px en küçüğünü indirir; `THUMB_MAX_BYTES` sınırı, `write_thumbnail` ile aynı atomik yazım ve "video silindiyse yazma" kuralı.
- Launcher'ın küçük resim işçisi aynı kuyrukta kanal fotoğrafını da ister (kanal kimliği `channel_url`'den `/channel/<id>` ile çıkarılır; çıkarılamazsa istemez).

- [ ] **Step 1: Failing testler**

```rust
#[test] fn parse_info_reads_channel_fields() {
    let j = r#"{"id":"x","title":"t","channel":"Veritasium","channel_id":"UCHnyfMqiRRG1u-2MsSQLbXA","channel_url":"https://www.youtube.com/channel/UCHnyfMqiRRG1u-2MsSQLbXA"}"#;
    let i = parse_info(j).unwrap();
    assert_eq!(i.channel_name(), Some("Veritasium"));
    assert_eq!(i.channel_link().as_deref(), Some("https://www.youtube.com/channel/UCHnyfMqiRRG1u-2MsSQLbXA"));
}
#[test] fn uploader_and_id_fallbacks() {
    let i = parse_info(r#"{"id":"x","title":"t","uploader":"U","channel_id":"UC1"}"#).unwrap();
    assert_eq!(i.channel_name(), Some("U"));
    assert_eq!(i.channel_link().as_deref(), Some("https://www.youtube.com/channel/UC1"));
}
#[test] fn old_meta_without_channel_reads() { /* kanal alanı olmayan meta.json okunur, üç alan None */ }
#[test] fn avatar_not_written_after_video_deleted() { /* write_thumbnail kuralıyla aynı: klasör yoksa yazmaz */ }
```

- [ ] **Step 2: FAIL. Step 3: Uygula.** Kanal yalnız ilk yazımda ya da alanlar boşsa yazılır (`update_meta`). Ağ isteği `CHEVREN_DEBUG` dışında günlüğe yazmaz.
- [ ] **Step 4: Yeşil.**
- [ ] **Step 5: Commit** — `feat(cache): store channel name, link and avatar per video`

---

### Task 6: Oturum komutları — yalnız çevir ve tümünü duraklat

**Files:**
- Modify: `src/gui/session.rs`, `src/gui/queue.rs`, `src/gui/text.rs`
- Test: `queue.rs` ve `session.rs` test modülleri

**Interfaces:**
- Produces:
  - `Command::Enqueue { input: String, from: Option<String>, to: Option<String> }` — videoyu oynatmadan iş olarak kuyruğa koyar (`--no-play`). Video kimliği `source::youtube::video_id_from_url` ya da yerel dosyanın içerik kimliğiyle (oynatırken kullanılan işlevle aynı) çözülür; çözülemezse iş eklenmez ve `Session::take_notices() -> Vec<String>` yoluyla `text::ENQUEUE_NO_ID` gelir.
  - `Command::PauseAll` — çalışan ve sıradaki her işi `Paused` yapar (izlenen videonun işi dahil; video oynamaya devam eder).
  - `Queue::pause_all(&mut self) -> Vec<String>` (duraklatılan kimlikler).
  - `Session::can_play(&self) -> bool` (`!no_play`).
  - `Command::Open` değişmez: tek seferlik yön (`from`/`to`) ve `start_secs` zaten var; ekranlar bunları doldurur.

- [ ] **Step 1: Failing testler**

```rust
#[test] fn pause_all_pauses_running_and_queued_only() {
    let mut q = Queue::default();
    q.enqueue("a","A","tr",None,None); q.enqueue("b","B","tr",None,None); q.enqueue("c","C","tr",None,None);
    q.start("a"); q.cancel("c");
    assert_eq!(q.pause_all(), vec!["a".to_string(), "b".to_string()]);
    assert_eq!(state(&q,"c"), JobState::Cancelled);
}
#[test] fn enqueue_keeps_per_job_direction() { /* Enqueue{from:Some("tr"),to:Some("en")} → JobMeta{lang:"en",from:Some("tr")} */ }
#[test] fn enqueue_without_video_id_reports_error() { /* input "https://example.com/x" → kuyruk boş, take_notices()==[ENQUEUE_NO_ID] */ }
```

Oturum testi sahte `Deps` ile mevcut test düzenini kullanır; gerçek `sleep` yok (kanal/engel ile adım adım).

- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil.**
- [ ] **Step 5: Commit** — `feat(gui): translate-only jobs and pause-all in the session`

---

### Task 7: Kütüphane — ızgara, kart, süzgeç, arama

**Files:**
- Create: `src/gui/screens/library.rs`
- Modify: `src/gui/launcher.rs` (çizimi çıkar; durum, işçiler, `card_status`, `progress_fraction`, `open_input` kalır), `src/gui/grid.rs`, `src/gui/text.rs`
- Test: `screens/library.rs`, `grid.rs`, `launcher.rs` testleri

**Interfaces:**
- Consumes: Görev 2 bileşenleri, Görev 4 `content` alanı, Görev 5 `Listing` kanal alanları, `JobView`.
- Produces:
  - `pub enum Filter { All, Running, Ready, Problem }`; `pub fn filter_of(l: &Listing, job: Option<&JobView>) -> Filter` (Running = Running/Queued/Paused işi; Problem = Failed ya da hata; Ready = hedef dil tamam); `pub fn counts(rows, jobs) -> [usize; 4]`; `pub fn matches_search(l: &Listing, q: &str) -> bool` (başlık + kanal adı, Türkçe küçük harf katlamasıyla: "I"↔"ı", "İ"↔"i").
  - `grid::columns(cw) -> usize` = `clamp(floor((cw+16)/256),1,5)`; `grid::card_width(cw) -> f32` = `(cw − 16·(n−1))/n`.
  - `card_status` dönüşü `StatusKind` taşır (Görev 2) ve metinler: "Çevriliyor · %n", "n. sırada", "Duraklatıldı · %n", "<neden>", "Türkçe hazır" (dil adı listeden), "Henüz çevrilmedi".
  - `pub enum LibraryAction` — `Open{input,start_secs,from,to}`, `Enqueue{input,from,to}`, `Card(CardButton,String)`, `Menu(MenuItem,String)`, `OpenUrl(String)`, `Settings`.
- Kart: Figma 1:2 / 1:371 / 1:740; hover'da oynat simgesi + "mm:ss'ten sürdür" çipi; kanal satırı 20 px avatar + ad, ad tıklanınca `OpenUrl(channel_url)`; kanal yoksa satır yeri boş kalır (yükseklik sabit).
- Süzgeç çipleri sayılarıyla, sığmazsa yatay kaydırılır, düşmez. Boş / yükleniyor (iskelet kart: küçük resim + 2 başlık çubuğu + avatar çubuğu + çip, kart yüksekliği gerçekle aynı) / okunamadı durumları (Figma 6:1287, 6:1554).

- [ ] **Step 1: Failing testler**

```rust
#[test] fn columns_and_width_fill_the_row() {
    assert_eq!(grid::columns(1572.), 5); assert_eq!(grid::columns(804.), 3); assert_eq!(grid::columns(604.), 2);
    let w = grid::card_width(1572.); assert!((5.*w + 64. - 1572.).abs() < 0.01);
    assert_eq!(grid::columns(100.), 1);
}
#[test] fn counts_split_rows_by_filter() { /* 1 çalışan, 1 sırada, 1 hata, 2 hazır, 1 çevrilmemiş → [6,2,2,1] */ }
#[test] fn search_folds_turkish_case() { assert!(matches_search(&row("Işık hızı"), "ışık")); assert!(matches_search(&row("İstanbul"), "istanbul")); }
#[test] fn card_height_same_without_channel() { /* kanal alanlı ve alansız listing için card_height eşit */ }
#[test] fn filter_chips_never_dropped() { /* 480 px içerikte chip_row_layout 4 çip döndürür, taşma → scroll=true */ }
```

- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil + `CHEVREN_SNAP_DIR=… cargo test --features gui,ui-snapshots ui_snapshots -- --ignored` ile kendi çıktına bak (Görev 10'dan önce mevcut kütüphane görüntü testi yeter).**
- [ ] **Step 5: Commit** (README EN/TR: kütüphane, süzgeç, arama, kanal) — `feat(gui): v3 library grid with channel row, filters and search`

---

### Task 8: Kütüphane — bağlantı çubuğu, İzle ⌄, kart menüsü, iletişim kutuları

**Files:**
- Modify: `src/gui/screens/library.rs`, `src/gui/launcher.rs` (`menu_items`), `src/gui/app.rs` (eylemlerin `Command`'a çevrilmesi), `src/gui/text.rs`

**Interfaces:**
- Consumes: Görev 6 `Enqueue`, `PauseAll`, `can_play`; `Cache::{export, rm, restore}`; `launcher::open_folder`.
- Produces:
  - `pub fn menu_items(l: &Listing, can_play: bool) -> Vec<MenuItem>` — sıra: Sürdür (konum>0 ve can_play), Baştan izle (can_play), Arka planda çevir (tamam değilse), Yeniden çevir, Konuşma tanımayla yeniden yaz, Önceki çeviriye dön (prev varsa), ayraç, Altyazıyı dışa aktar (.srt) (hedef dil dosyası varsa), Klasörü aç, ayraç, YouTube'da aç (kaynak URL ise), Kanalı aç (kanal adresi varsa), ayraç, Önbellekten sil….
  - `pub fn export_target(downloads: Option<PathBuf>, home: Option<PathBuf>, title: &str, lang: &str) -> Result<PathBuf, String>` — İndirilenler yoksa ev dizini değil hata (`text::EXPORT_NO_DOWNLOADS`); dosya adı başlıktan güvenli karakterlerle, çakışırsa " (2)".
  - `pub fn primary_label(can_play: bool) -> &'static str` → "İzle" / "Çevir".
- Bağlantı çubuğu 56 px: Ctrl+V ipucu, Enter = İzle (Windows'ta Çevir = `Enqueue`), Shift+Enter = Yalnız çevir; ⌄ menüsü: Yalnız çevir, Çeviri yönü (bu video) (yön bileşeni + takas), Şuradan başla (mm:ss alanı). Pano önerisi "Panoda: … [Enter ile aç]" metnin yanında (700'de de).
- Kart menüsü Figma 6:152 (düğmenin üstünde açılır, açıklamalar ipucunda), İzle seçenekleri 6:463, silme onayı 6:743 (dil satırları onay kutusu; seçilen diller `rm(id, Some(lang))`, hepsi seçiliyse `Command::Delete`), dışa aktarma sonrası toast "Kaydedildi · <ad>" + "Klasörü aç".

- [ ] **Step 1: Failing testler**

```rust
#[test] fn menu_hides_play_items_without_player() { assert!(!menu_items(&watched_row(), false).contains(&MenuItem::Resume)); }
#[test] fn menu_offers_channel_and_youtube_only_when_known() { /* yerel dosya: ikisi de yok; kanallı YouTube: ikisi de var */ }
#[test] fn export_target_falls_back_and_reports() {
    assert!(export_target(None, Some("/home/u".into()), "t", "tr").is_err());
    let p = export_target(Some(tmp.clone()), None, "a/b:c", "tr").unwrap();
    assert_eq!(p.file_name().unwrap(), "a b c.tr.srt");
}
#[test] fn primary_label_on_windows_is_cevir() { assert_eq!(primary_label(false), "Çevir"); }
```

- [ ] **Step 2: FAIL. Step 3: Uygula. Step 4: Yeşil.**
- [ ] **Step 5: Commit** (README EN/TR: İzle seçenekleri, kart menüsü, dışa aktar, dile göre sil) — `feat(gui): watch options, full card menu, export and per-language delete`

---

### Task 9: İşler ve Kota ekranları

**Files:**
- Create: `src/gui/screens/jobs.rs`, `src/gui/screens/quota.rs`
- Modify: `src/gui/app.rs`, `src/gui/text.rs`

**Interfaces:**
- Consumes: `session.jobs()`, launcher listing (başlık, küçük resim), `usage::build_report` + `attach_quality`, `Command::{Pause,Resume,Cancel,PauseAll}`.
- Produces:
  - `pub struct JobSections { pub now: Vec<JobRow>, pub next: Vec<JobRow>, pub waiting: Vec<JobRow> }`; `pub fn sections(jobs: &[JobView], rows: &[Listing]) -> JobSections` (Running → now; Queued → next, kuyruk sırasıyla; Paused/Failed → waiting).
  - İş satırı: küçük resim, başlık, model + kaynak, "212 / 366 satır" ilerleme, eylem sütunu sabit 216 px sağa yaslı, ilerleme çubuğu eylem sütununun 16 px solunda biter; hata satırı neden + çare düğmesi (ör. YouTube oturumu hatasında "Oturumu ayarla" → `Route::Settings`). Başlık sayıları: "Şimdi 1", "Sırada n", "Bekleyenler n". "Tümünü duraklat" ipucu: "Tümünü duraklat · çeviriler kaldığı yerden sürer". İçerik en çok 1200.
  - `pub struct QuotaCard { pub model: String, pub left: Option<u32>, pub total: Option<u32>, pub used: Option<u32>, pub rpm: Option<u32>, pub resets: String, pub rank: Option<u32>, pub exhausted: bool, pub local: bool }`; `pub fn cards(r: &UsageReport) -> Vec<QuotaCard>`; `pub fn resets_label(resets_at_unix: i64, now_unix: i64) -> String` → "11.00 · 7 sa 12 dk sonra" (yerel saat).
  - Kota kartları aynı satırda eşit boy, sabit yuvalar (başlık 24 → durum 28 → sayı 40 → çubuk 6 → uyarı 36 → tablo); içerik < 640 iken tek sütun. Hak bitince uyarı yuvasında "Sıradaki model devralır"; yerel motor "Sınırsız".

- [ ] **Step 1: Failing testler**

```rust
#[test] fn sections_split_by_state() { /* Running a, Queued b c, Paused d, Failed e → now [a], next [b,c], waiting [d,e] */ }
#[test] fn quota_card_for_unknown_limits() {
    /* rpd None + profile "local" → local=true, left None; render metni "Sınırsız"; rpd None + cloud → "—" */
}
#[test] fn resets_label_formats_hours_minutes() { assert!(resets_label(now + 7*3600 + 12*60, now).ends_with("7 sa 12 dk sonra")); }
```

- [ ] **Step 2: FAIL. Step 3: Uygula** (Figma 2:2/2:694/2:1386, 2:353/2:1045/2:1703). **Step 4: Yeşil.**
- [ ] **Step 5: Commit** (README EN/TR: İşler ve Kota sayfaları) — `feat(gui): jobs and quota screens`

---

### Task 10: Ekransız görüntüler ve görsel onay

**Files:**
- Modify: `src/gui/snapshots.rs`, `AGENTS.md` (UI görüntüsü satırı: yeni dosya adları)

**Interfaces:**
- Consumes: tüm ekranlar; sahte satırlar (kanallı/kanalsız, uzun Türkçe başlık, her durum).
- Produces: `<ekran>-<durum>-<genişlik>.png`, genişlikler 1900×1080, 1100×760, 700×640: `library-default`, `library-empty`, `library-loading`, `library-menu` (6:152), `library-watch-options` (6:463), `library-delete` (6:743), `jobs-default`, `quota-default`, `shell-settings` (eski ayarlar kabukta), `library-default-alpha60` (zemin alfa 0,6). İpucu gecikmesi 0, açılır kutular `Harness` ile tıklanarak açılır.

- [ ] **Step 1:** Görüntüleri üret: `CHEVREN_SNAP_DIR=$PWD/.superpowers/sdd/2026-12-02-plan-6a/snaps cargo test --features gui,ui-snapshots ui_snapshots -- --ignored` → her dosya var, çıkış 0.
- [ ] **Step 2:** Uygulayıcı kendi çıktısına bakar (kesik metin, hizasızlık, üst üste binme).
- [ ] **Step 3:** Opus değerlendiricisi görüntüleri `.superpowers/sdd/2026-12-02-plan-6-arayuz-yeniden/figma/` PNG'leriyle karşılaştırır; rapor `.superpowers/sdd/2026-12-02-plan-6a/eval.md`, ZORUNLU / ÖNERİ. Ekran başına en çok 2 düzeltme turu; sonra kullanıcıya sorulur.
- [ ] **Step 4:** `library-default-alpha60` görüntüsünde yüzeyler ve metin bozulmadan durur (değerlendirici onaylar).
- [ ] **Step 5: Commit** — `test(gui): snapshots for every 6a screen and state`

---

### Task 11: Kapanış — kapılar, CI, canlı deneme

- [ ] **Step 1:** `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo clippy --all-targets --features cuda -- -D warnings && cargo test` → hepsi 0.
- [ ] **Step 2:** README.md / README-tr.md'de 6a özelliklerinin hepsi var mı denetle (kenar çubuğu, kanal, süzgeç/arama, İzle seçenekleri, kart menüsü, dışa aktar, İşler, Kota, simge).
- [ ] **Step 3:** `rewrite` dalına push (yalnız kullanıcı izniyle) → CI (Linux, Vulkan, Windows, Distros) yeşil görülmeden bitti denmez.
- [ ] **Step 4:** Canlı deneme, imleç protokolüyle (önce Claude penceresini odakla ve kullanıcıyı uyar): `cargo build --release --features cuda`, pencereyi aç, bir YouTube bağlantısını Shift+Enter ile yalnız çevir, İşler'de gör, kartın kanal adına tıkla, ⋯ → dışa aktar. Ekran görüntüleri kanıt.
- [ ] **Step 5:** agy bağımsız inceleme (salt okunur, diff dosyası verilerek). Kalan ÖNERİ maddeleri (figma-review.md) 6b/6c'ye not.
- [ ] **Step 6:** `bengu devret` ile ≤40 satır HANDOFF; 6b planı yeni oturumda yazılır.
