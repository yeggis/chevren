# Plan 5a — Arayüz (GUI) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `chevren` argümansız açıldığında videoyu kendi penceresinde oynatan, model/dil/görünüm/ayarları tıklayarak denemeyi sağlayan egui arayüzü (Plan 5a kapsamı).

**Architecture:** Tek ikili, `gui` özelliği (varsayılan açık). eframe (glow) UI iş parçacığı; libmpv çalışma anında `libloading` ile açılır ve render API ile egui yüzeyine çizer; gömülü mpv `input-ipc-server` açtığı için motorun mevcut IPC kodu değişmeden konuşur. Motor arka iş parçacığındaki tokio çalışma zamanında `app::run_until` ile koşar; arayüze `RunEvent` kanalıyla durum bildirir.

**Tech Stack:** Rust 2024 (MSRV 1.85), eframe/egui (glow), egui-phosphor, libloading, tokio, mevcut chevren kitaplığı.

**Spec:** `docs/superpowers/specs/2026-12-01-plan-5-arayuz-design.md` (§11 netleştirmeler dahil). Görsel referans: `docs/superpowers/specs/assets/2026-12-01-gui-mockup.html` (çelişkide spec kazanır).

## Global Constraints

- `AGENTS.md` Global Constraints aynen (dil kodları gömülmez; satır kayması = 0; Python/Node yok; Windows derlemesi kırılmaz; platforma özgü kod modül düzeyinde `#[cfg]`; README.md + README-tr.md kullanıcıya görünen özellikle aynı commit'te; commit son satırı `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`).
- Kullanıcıya görünen tüm metinler Türkçe ve sabit: motor tarafı `src/messages.rs`, arayüz `src/gui/text.rs`. Arayüzde "motor" kelimesi geçmez (sözlük: model, bağlantı, çevrilen metin, çeviri).
- Renk: renksiz. Koyu tokenlar: `bg #0E0E0F`, `surface #141416`, `raised #1F1F22` (%96), `line #2A2A2E`, `text #EDEBE7`, `text-2 #A3A19C`, `text-3 #8A8883`, `danger #E06A5C`, hover `#1E1E21`. Amber/sarı/turuncu, mor/mavi degrade, parıltı, emoji yok.
- Yazı Inter 4 statik 400/500/600, gömülü; en küçük boyut 13 px. Simge Phosphor Regular.
- Hiçbir arayüz öğesi altyazı bandına (o anki 2 satır + 12 px) girmez; video asla küçülmez.
- `config.toml` program tarafından yazılmaz. Arayüz ayarları `app.toml` (0600, atomik).
- Her görev sonu: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` ve `cargo clippy --all-targets --features cuda -- -D warnings` yeşil.
- Kullanıcının `~/.config/chevren/config.toml` ve `quality-key` dosyaları okunmaz. Gerçek denemeler izole `XDG_CONFIG_HOME`/`XDG_CACHE_HOME` + yerel Ollama `gemma4:e4b`.

## Review Focus

1. **libmpv yok / yanlış sürüm** (Linux'ta `libmpv.so.2` yok, Windows): panik yok; Linux'ta harici mpv'ye düşülür ve "Video ayrı pencerede açıldı." şeridi; Windows'ta "İzle" oynatma yok metni. → Task 1 testi `load_reports_missing_library`.
2. **Oynarken yeni video açma / başlatıcıya dönüş / pencere kapatma:** önceki `run_until` durur, `.done` yazılmaz, soket ve mpv aynı örnekte yeniden kullanılır, iki çalıştırma aynı anda yayın yapmaz. → Task 5 testi `open_while_running_stops_previous_run`.
3. **Bozuk ya da yarım `app.toml`** (geçersiz TOML, izin 0644, anahtarsız motor): uygulama açılır, hata bir satırda söylenir, `config.toml` motorlarına sessizce dönülmez; dosya 0600'e çekilir. → Task 3 testleri `broken_app_toml_is_reported_not_ignored`, `app_toml_written_private`.
4. **Tek örnek soketine gelen kötü girdi** (YouTube olmayan URL, `..` içeren yol, çok uzun satır, yarım satır): reddedilir, pencere etkilenmez. → Task 6 testi `single_instance_rejects_bad_input`.
5. **Kota/429 olayı oynarken:** şerit üst üste binmez, aynı olay tekrarında yeni şerit açılmaz, yenilenme saati Pasifik gece yarısından (Aralık'ta TR 11.00). → Task 2 testi `daily_quota_event_has_reset_time`, Task 7 testi `strips_dedupe_same_model`.

---

## Dosya haritası

| Dosya | Sorumluluk |
|---|---|
| `src/events.rs` (yeni) | `RunEvent`, `EventTx` türü, aralık birleştirme |
| `src/app_settings.rs` (yeni) | `app.toml` okuma/yazma (0600, atomik), `AppSettings` |
| `src/config.rs` | `load_or_init` app.toml kuralı |
| `src/translate/chain.rs` | `pin`, olay gönderimi (429, günlük hak, ulaşılamıyor) |
| `src/flow.rs` | Publisher olayları (çevrilmiş aralıklar, yüzde) |
| `src/app.rs` | `RunOptions.events/pin_model`, aşama olayları, Whisper `Answer` kancası |
| `src/cache.rs` | `Meta.position_secs/thumbnail`, `has_prev`, `set_position` |
| `src/player/mpv/mod.rs` | seçenek listesi bölünmesi, `Mpv.child: Option`, `Mpv::attach` |
| `src/gui/mod.rs` (yeni, `#[cfg(feature="gui")]`) | `run_gui()`, eframe App, ekran yönlendirme |
| `src/gui/mpv_ffi.rs` | libmpv dinamik yükleme, en küçük C yüzeyi |
| `src/gui/video.rs` | render context, FBO çizimi, `EmbeddedPlayer` |
| `src/gui/session.rs` | tokio köprüsü: `Command` → motor, `RunEvent` → UI |
| `src/gui/theme.rs` | tokenlar, fontlar, ölçek, `Visuals` |
| `src/gui/text.rs` | arayüz metinleri |
| `src/gui/launcher.rs`, `first_run.rs`, `player_ui.rs`, `settings.rs`, `strips.rs` | ekranlar |
| `src/gui/layout.rs` | saf geometri: altyazı bandı, kutu yerleşimi, sayaç hücreleri |
| `src/gui/single/{mod,linux}.rs` | tek örnek soketi (Linux), diğerlerinde no-op |
| `src/gui/connect.rs` | Gemini "Dene", Ollama `/api/tags` |
| `assets/fonts/Inter-{Regular,Medium,SemiBold}.ttf`, `assets/fonts/OFL.txt` | yazı tipi |

---

### Task 1: libmpv gömme temeli (dikenli deneme — başarısızsa DUR)

**Files:** Modify `Cargo.toml`, `src/lib.rs`, `src/main.rs`; Create `src/gui/mod.rs`, `src/gui/mpv_ffi.rs`, `src/gui/video.rs`.

**Interfaces:**
- Produces: `pub struct MpvLib` (`MpvLib::load() -> Result<MpvLib, String>`; aday adlar `mpv_ffi::LIB_CANDIDATES`: Linux `["libmpv.so.2","libmpv.so"]`, Windows `["libmpv-2.dll","mpv-2.dll","mpv-1.dll"]`, macOS `["libmpv.2.dylib","libmpv.dylib"]`); `pub struct EmbeddedMpv` (`new(lib: Arc<MpvLib>, opts: &[(String,String)], repaint: egui::Context) -> Result<Self,String>`, `command(&self, args:&[&str]) -> Result<(),String>`, `paint(&self, gl:&glow::Context, fbo, w:i32, h:i32)`, `Drop` → `mpv_render_context_free` sonra `mpv_terminate_destroy`); `pub fn run_gui(start: Option<String>) -> ExitCode`.
- `Cargo.toml`: `[features] default = ["gui"]`, `gui = ["dep:eframe","dep:egui-phosphor","dep:libloading"]`; eframe `default-features=false, features=["glow","wayland","x11","default_fonts","accesskit"]` (MSRV 1.85 ile uyumlu en yeni sürüm; `cargo +1.85 check` ile doğrula).
- main.rs: argümansız ve `chevren gui [INPUT]` → `run_gui`. Gizli geliştirici bayrağı `chevren gui --dev-play <FILE>` yerel dosyayı gömülü oynatır (yalnız deneme; README'de yok).

- [ ] **Step 1:** Test `mpv_ffi::tests::load_reports_missing_library`: `MpvLib::load_from(&["libdefinitely-missing.so"])` → `Err` (panik yok), hata metni aday adı içerir.
- [ ] **Step 2:** Çalıştır, FAIL gör.
- [ ] **Step 3:** FFI: `mpv_create, mpv_initialize, mpv_set_option_string, mpv_command, mpv_terminate_destroy, mpv_render_context_create, mpv_render_context_render, mpv_render_context_set_update_callback, mpv_render_context_free, mpv_error_string` sembolleri; OpenGL init params (`MPV_RENDER_PARAM_API_TYPE="opengl"`, `get_proc_address` eframe glow'dan). Gömülü seçenekler: `vo=libmpv`, `config=no`, `osc=no`, `input-default-bindings=no`, `input-vo-keyboard=no`, `hwdec=auto-safe`. Update callback yalnız `ctx.request_repaint()` çağırır. Video `egui::PaintCallback` + `egui_glow::CallbackFn` ile tam pencereye çizilir.
- [ ] **Step 4:** Test geçer; `cargo build --release --features cuda`.
- [ ] **Step 5 (kanıt):** `target/release/chevren gui --dev-play <yerel mp4>` Hyprland'de; pencerede görüntü + ses. Yönetici hypruse `screenshot` ile kanıt alır. **Görüntü gelmezse görev DURUR, kullanıcıya dönülür** (spec §11.8).
- [ ] **Step 6:** Windows derlemesi: `cargo check --target x86_64-pc-windows-gnu` yoksa CI'ya bırak; `src/gui/*` hiçbir unix API kullanmaz.
- [ ] **Step 7:** Commit `feat(gui): embed libmpv in an egui window`.

Gözden geçirici: **zorunlu** (unsafe FFI, dinamik yükleme).

### Task 2: Motor olay kanalı ve model sabitleme

**Files:** Create `src/events.rs`; Modify `src/app.rs`, `src/flow.rs`, `src/translate/chain.rs`, `src/messages.rs`, `src/lib.rs`.

**Interfaces:**
- Produces:
```rust
pub type EventTx = tokio::sync::mpsc::UnboundedSender<RunEvent>;
#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    Stage { stage: Stage, since: std::time::Instant },   // Stage: Preparing{model}, FetchingCaptions, Transcribing, Translating
    VideoInfo { video_id: String, title: String, duration_secs: Option<u64> },
    FirstSub,
    Translated { ranges: Vec<(u64, u64)>, done: usize, total: usize }, // ms
    RateLimited { model: String, wait_secs: u64 },
    DailyQuotaHit { model: String, resets_at_unix: i64, next_model: Option<String> },
    EngineUnreachable { model: String },
    WhisperMissing { model: String, size_bytes: u64 },
    Error { message: String },
    Finished(crate::app::RunReport),
}
pub fn merge_ranges(cues: &[(u64,u64)]) -> Vec<(u64,u64)>; // bitişik/örtüşen birleşir, ≤ 500 ms boşluk birleşir
```
- `RunOptions` += `events: Option<EventTx>`, `pin_model: Option<String>`; `RunOptions` `Default` kalır.
- `EngineChain::pin(&mut self, model: &str) -> bool` (bulunan slotu başa alır, sırayı korur); `EngineChain::set_events(&self, tx: EventTx)`.
- Publisher: `set_events(&self, tx: EventTx)`; her başarılı `publish()` sonunda `Translated` gönderir.
- `RunEvent::Error.message` = `AppError::user_message()`.

- [ ] **Step 1:** Testler: `events::tests::merge_ranges_joins_adjacent` (`[(0,1000),(1200,2000),(5000,6000)]` → `[(0,2000),(5000,6000)]`); `chain::tests::pin_moves_model_first_keeps_order` (`[a,b,c]` pin `c` → `[c,a,b]`, pin `x` → false, sıra aynı); `chain::tests::daily_quota_event_has_reset_time` (sahte motor günlük 429 → `DailyQuotaHit`, `resets_at_unix` = sabit `now` için sonraki Pasifik gece yarısı, yani `usage` modülünün zaten kullandığı yenilenme hesabının çıktısı; o hesabı yeniden kullan, yeni hesap yazma; 2026-12-01 12:00 TR için beklenen 2026-12-02 08:00 UTC); `chain::tests::minute_429_emits_rate_limited`; `app` testi `events_channel_sees_first_sub_and_finished` (mevcut sahte `Deps` ile, `no_play`).
- [ ] **Step 2:** FAIL gör.
- [ ] **Step 3:** Uygula. Kanal yoksa hiçbir davranış değişmez (CLI); gönderim hatası yok sayılır.
- [ ] **Step 4:** Tüm testler + clippy yeşil.
- [ ] **Step 5:** Commit `feat(app): report run progress as events and pin a model`.

Gözden geçirici: **zorunlu** (eşzamanlılık).

### Task 3: `app.toml`, Meta alanları, `has_prev`, küçük resim

**Files:** Create `src/app_settings.rs`; Modify `src/config.rs`, `src/cache.rs`, `src/messages.rs`, `src/lib.rs`.

**Interfaces:**
```rust
pub const APP_FILE: &str = "app.toml";
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub engines: Option<Vec<crate::config::EngineConfig>>,
    pub external_player: bool,          // false
    pub clipboard_watch: bool,          // false (görünüm; gerçek durum servis)
    pub theme: Theme,                   // System | Dark | Light, varsayılan System
    pub reduce_motion: bool,
    pub default_from: Option<String>,
    pub default_to: Option<String>,
}
impl AppSettings {
    pub fn path_beside(config_path: &Path) -> PathBuf;
    pub fn load(path: &Path) -> Result<AppSettings, String>;   // yok → Default; bozuk → Err
    pub fn save(&self, path: &Path) -> std::io::Result<()>;    // private_file::write_private + atomik rename, 0600
}
```
- `Config::load_or_init(path)`: yanındaki `app.toml` `engines: Some(v)` ise `cfg.engines = v`. Bozuk `app.toml` → `ConfigError::AppFile(String)` (yeni varyant, mesaj `messages::err_app_file`). `config.toml`'a yazılmaz.
- `Meta` += `#[serde(default)] position_secs: u64`, `#[serde(default)] thumbnail: Option<String>` (dosya adı). `Listing` += `position_secs`, `thumbnail: Option<PathBuf>`, `duration_secs: Option<u64>` (varsa).
- `Cache::set_position(&self, video_id:&str, secs:u64) -> io::Result<()>`; `Cache::has_prev(&self, video_id:&str, lang:&str) -> bool`; `Cache::thumb_path(&self, video_id:&str) -> PathBuf` (`thumb.jpg`).
- `pub async fn fetch_thumbnail(video_id:&str, dest:&Path) -> Result<(), String>` (`src/cache.rs` ya da `src/source/`): `https://i.ytimg.com/vi/{id}/mqdefault.jpg`, ≤ 512 KB, video id `link` doğrulamasından geçmiş olmalı, atomik yazım.

- [ ] **Step 1:** Testler: `app_toml_engines_override_config` ; `missing_app_toml_keeps_config_engines` ; `broken_app_toml_is_reported_not_ignored` ; `app_toml_written_private` (unix: mod `0o600`; `#[cfg(unix)]` test modülü) ; `config_toml_untouched_after_app_save` (içerik baytları aynı) ; `old_meta_without_position_reads` ; `has_prev_sees_prev_srt` ; `thumbnail_rejects_oversize` (wiremock 600 KB → Err, dosya yok).
- [ ] **Step 2:** FAIL. **Step 3:** Uygula. **Step 4:** Yeşil.
- [ ] **Step 5:** Commit `feat(config): keep GUI settings and keys in app.toml`.

Gözden geçirici: **zorunlu** (dosya yazma, ağ).

### Task 4: Gömülü oynatıcı motor tarafı

**Files:** Modify `src/player/mpv/mod.rs`, `src/player/mpv/unix.rs`, `src/app.rs`, `src/asr/model.rs` (yalnız `Answer` dışa açma gerekirse).

**Interfaces:**
- `pub fn subtitle_options(style:&SubtitleStyle, start_secs:u64) -> Vec<(String,String)>` (ortak; anahtar `--` olmadan) ve `pub fn external_args(media, socket, style, shader, start_secs) -> Vec<String>` (bugünkü `mpv_args_at` çıktısıyla **birebir aynı**; `mpv_args_at` bunu çağırır). Gömülü liste: `subtitle_options` + `input-ipc-server` (+ `vo`, `force-window`, `glsl-shaders` yok; `glass` → yerel kutu).
- `Mpv.child: Option<tokio::process::Child>`; `pub async fn Mpv::attach(socket:&Path, style:&SubtitleStyle, overrides:&Path) -> Result<Mpv, PlayerError>` (soket hazır olana dek bugünkü 100 deneme döngüsü; süreç yok).
- `Deps` += `answer: AnswerFn` = `Box<dyn Fn() -> Box<dyn Answer> + Send + Sync>`; `real()` bugünkü stdin davranışı. Arayüz kendi `Answer`ını verir: `confirm` → `WhisperMissing` olayı + oneshot bekler.

- [ ] **Step 1:** Testler: `external_args_unchanged` (bugünkü `mpv_args_at` test beklentileri geçmeye devam eder; altın liste), `embedded_options_have_no_vo_or_shader`, `embedded_glass_falls_back_to_native_box`, `attach_connects_without_child` (unix; geçici soket dinleyicisiyle), `gui_answer_sends_whisper_missing`.
- [ ] **Step 2-4:** FAIL → uygula → yeşil.
- [ ] **Step 5:** Commit `feat(player): attach to an embedded mpv over its IPC socket`.

Gözden geçirici: **zorunlu** (süreç, soket).

### Task 5: Oturum köprüsü (UI ↔ tokio)

**Files:** Create `src/gui/session.rs`; Modify `src/gui/mod.rs`, `src/gui/video.rs`.

**Interfaces:**
```rust
pub enum Command {
    Open { input: String, from: Option<String>, to: Option<String>, pin_model: Option<String>, refresh: bool, start_secs: u64 },
    Stop,                       // çeviriyi durdur, video oynamaya devam eder
    Close,                      // run durdur + mpv `stop` (başlatıcıya dönüş)
    AnswerWhisper(bool),
    SavePosition(u64),
}
pub struct Session { /* tokio Runtime iş parçacığı */ }
impl Session {
    pub fn start(deps_factory: impl Fn(PlayerHandle) -> chevren::app::Deps + Send + 'static, ctx: egui::Context) -> Session;
    pub fn send(&self, c: Command);
    pub fn poll(&self) -> Vec<chevren::events::RunEvent>; // UI her karede boşaltır
}
```
- Gömülü `Deps.player` kapanışı: `PlayerHandle` üzerinden UI'a "bu medyayı `loadfile` et, seçenekleri uygula" der, sonra `Mpv::attach`. Soket `$XDG_RUNTIME_DIR/chevren/mpv-gui.sock` (yoksa `cache_dir`), Windows'ta oynatma yok → `PlayerError::Unsupported` → metin.
- `Open` çalışırken yeni `Open`/`Close`: önce eski `run_until`'in stop'u tetiklenir ve bitmesi beklenir, sonra yenisi.
- libmpv yüklenemezse (Linux) `Deps::real().player` (harici mpv) kullanılır ve UI "Video ayrı pencerede açıldı." gösterir.
- Kaldığın yer: oynarken 10 sn'de bir ve `Close`'da `Cache::set_position`.

- [ ] **Step 1:** Testler (sahte Deps, sahte player): `open_while_running_stops_previous_run` (ilk run'ın stop'u tetiklenir, ikisi aynı anda publish etmez), `close_does_not_write_done`, `stop_keeps_translated_part`, `position_saved_on_close`.
- [ ] **Step 2-4.** **Step 5 (kanıt):** `chevren gui` → URL yapıştır (izole XDG + gemma4) → pencerede TR altyazı; ekran görüntüsü.
- [ ] **Step 6:** Commit `feat(gui): run translations from the window`.

Gözden geçirici: **zorunlu** (eşzamanlılık).

### Task 6: Tema, fontlar, başlatıcı, ilk açılış, tek örnek

**Files:** Create `src/gui/theme.rs`, `text.rs`, `launcher.rs`, `first_run.rs`, `src/gui/single/{mod.rs,linux.rs}`, `assets/fonts/*`; Modify `src/main.rs`, `src/setup/mod.rs` (masaüstü dosyası `Exec=chevren gui %u` değil — `chevren %u` aynı kalır; `chevren <chevren://…>` GUI açıksa sokete yollar, değilse GUI'yi o bağlantıyla açar), `packaging/` gerekirse.

**Interfaces:**
- `theme::Tokens { bg, surface, raised, line, text, text2, text3, danger, hover }` (Global Constraints hex'leri), `theme::install(ctx:&egui::Context, dark:bool)`; tip ölçeği `TextStyle` adları: `Title 22`, `Section 15`, `Body 14`, `Label 13`, `Small 13`. Fontlar `include_bytes!("../../assets/fonts/Inter-*.ttf")`; Phosphor `egui_phosphor::add_to_fonts`.
- `single::try_forward(input:&str) -> bool` (Linux: soket varsa satır yazar → true; diğer OS false), `single::listen(tx) -> Option<Guard>`; satır protokolü: tek satır UTF-8, ≤ 2048 bayt, `link::parse_chevren_url` ya da `clipboard_video_id` geçmeyen girdi reddedilir.
- Başlatıcı: spec §7 (bağlantı alanı odaklı, panodaki bağlantı satırı, son izlenenler 96×54 + kaldığın yer çizgisi + yalnız istisna durumu, `⋯` menüsü: önceki çeviriye dön (`has_prev`), yeniden çevir, konuşma tanımayla yeniden yaz, önbellekten sil (onaylı), klasörü aç; boş durum metni; bağlantı hatası tek satır).
- İlk açılış: geçerli motor yoksa; Bulut (Gemini anahtarı + Dene → Task 8 `connect::test_gemini`) / Bu bilgisayarda (Ollama yokla) / "Şimdilik geç". Kaydet → `AppSettings.engines`.

- [ ] **Step 0:** Inter 4 statik TTF'leri resmi `rsms/inter` GitHub sürümünden indir (kullanıcı onaylı), yalnız Regular/Medium/SemiBold + `OFL.txt` → `assets/fonts/`. Kaynak URL ve sürüm commit mesajında.
- [ ] **Step 1:** Testler: `single_instance_rejects_bad_input` (http olmayan, `../`, 3000 bayt, NUL, yarım satır), `single_instance_accepts_watch_url_and_chevren_link`, `theme_tokens_contrast` (text/surface ≥ 15:1, text2 ≥ 4.5, text3 ≥ 4.5, danger ≥ 4.5 — WCAG formülü testte), `launcher_status_only_exceptions` (saf işlev `row_status(&Listing) -> Option<&'static str>`: tam & tek çeviri → None).
- [ ] **Step 2-4.** **Step 5 (kanıt):** ilk açılış ve başlatıcı ekran görüntüleri; ikinci `chevren <url>` açık pencereye gider.
- [ ] **Step 6:** Commit `feat(gui): launcher, first run and single instance`.

Gözden geçirici: **zorunlu** (dış girdi, soket).

### Task 7: Oynatıcı kromu, kutular, şeritler, klavye

**Files:** Create `src/gui/layout.rs`, `player_ui.rs`, `strips.rs`; Modify `src/gui/mod.rs`, `src/subtitle_overrides.rs` (`box_opacity: Option<f32>` alanı).

**Interfaces:**
- `layout::subtitle_band(frame_h:f32, video_rect:Rect, lines:usize, style:&SubtitleStyle) -> Rect` (`player::mpv::band_fractions` kullanır) ; `layout::popover_rect(anchor:Rect, size:Vec2, band:Rect, window:Rect) -> Rect` (alt kenar ≤ `band.top - 12`; sığmazsa yükseklik kısalır) ; `layout::counter_cells(text:&str, digit_w:f32) -> Vec<(char, f32)>`.
- Krom: 2 sn hareketsizlikte gizlenir (imleç dahil); görünme 140 ms, kaybolma 220 ms ease-out; `reduce_motion` → 0. İlerleme çubuğu: oynatılan 4 px dolu, `Translated.ranges` 2 px düz beyaz %60, çevriliyor 2 px kesikli. Model kutusu, `Aa` kutusu, "Çevriliyor · %N · Durdur", geri + başlık, ses, tam ekran — spec §7. Bedel: "Bu modelle yeniden çevir · ~N istek" (N = kalan satır / profil parti boyutu, yukarı yuvarla).
- Bekleme satırı: mpv `osd-overlay` (ASS) ile altyazı konumunda, `Stage.since`'ten geçen saniye; ilk kez yerelse ikinci satır.
- Şeritler: tek sütun sağ üst, krom açıksa altında; aynı (tür, model) tekrar açılmaz. Gelen bağlantı kartı 12 sn sonra "Sonra izle"ye düşer; aynı video → "Bu video zaten açık".
- Klavye: spec §7 listesi; `+`/`-` metin olayından ve Ctrl+=/Ctrl+-; oynatıcı düğmeleri odak almaz.

- [ ] **Step 1:** Testler: `popover_never_enters_band` (çeşitli pencere/çizgi sayıları; özellik tabanlı döngü), `popover_shrinks_when_no_room`, `counter_cells_fixed_width`, `strips_dedupe_same_model`, `retranslate_cost_rounds_up`, `key_plus_from_text_event` (saf eşleme işlevi `keymap::action(&egui::Event) -> Option<Action>`).
- [ ] **Step 2-4.** **Step 5 (kanıt):** krom açık + model kutusu + `Aa` canlı boyut + kota şeridi (sahte olayla `--dev-strip` değil; test motoruyla ya da kısa `rpd=1` ile izole config) ekran görüntüleri.
- [ ] **Step 6:** Commit `feat(gui): player chrome, popovers and status strips`.

Gözden geçirici: yönetici diff'e bakar (saf UI + saf geometri); şerit/olay eşzamanlılığı varsa Sonnet.

### Task 8: Ayarlar ve bağlantı testi

**Files:** Create `src/gui/settings.rs`, `src/gui/connect.rs`; Modify `src/gui/mod.rs`.

**Interfaces:**
- `connect::test_gemini(key:&str, base:&str) -> Result<(), ConnectError>`: kota yemeyen çağrı `GET {base}/v1beta/models`, anahtar URL'de değil başlıkta (`x-goog-api-key`), 200 → Ok, 400/403 → `BadKey`, diğer → `Network`. Anahtar asla loglanmaz.
- `connect::ollama_models(base:&str) -> Result<Vec<String>, ConnectError>`: `GET {base}/api/tags`, 2 sn zaman aşımı.
- Sayfalar: Bağlantılar (Gemini anahtarı ekle/sil/Dene; Ollama URL + modeller), Model sırası (↑/↓, kalite puanı "ölçüm" etiketiyle `model_quality`), Konuşma tanıma (model listesi, indir/sil, kısmi dosya boyutuyla ilerleme), Önbellek (toplam boyut, klasörü aç, temizle — onay penceresi), Bağlantılar/Oynatma (pano izleyici anahtarı → `setup::run_setup(true, !on)`, yalnız Linux; harici mpv; varsayılan dil yönü), Görünüm (tema, hareketi azalt). `config.toml` motorları varken "Uygulamaya taşı" + hangi dosyanın geçerli olduğu satırı.

- [ ] **Step 1:** Testler (wiremock): `gemini_test_ok`, `gemini_bad_key_is_bad_key`, `gemini_key_not_in_url` (istek URL'sinde anahtar yok), `ollama_tags_parsed`, `ollama_timeout_is_network`.
- [ ] **Step 2-4.** **Step 5 (kanıt):** Ayarlar ekran görüntüleri; gerçek Ollama modelleri listelenir.
- [ ] **Step 6:** Commit `feat(gui): settings page with connection tests`.

Gözden geçirici: **zorunlu** (ağ, anahtar, servis kurulumu).

### Task 9: Belgeler, CI, uçtan uca kanıt

**Files:** `README.md`, `README-tr.md`, `CHANGELOG.md`, `.github/workflows/ci.yml` (Linux iş zaten varsayılan özellikle `gui` derler; Windows işi `cargo clippy --all-targets` varsayılanla `gui` dahil), `AGENTS.md` (Belgeler listesine Plan 5 satırı).

- [ ] **Step 1:** README EN/TR: "Arayüz" bölümü (açma, ekranlar, kısayollar, `app.toml`, libmpv gereği/harici mpv'ye düşme, Windows'ta oynatma yok). CHANGELOG `Unreleased`.
- [ ] **Step 2:** Tam doğrulama: fmt, clippy (+cuda), test; `cargo build --release --features cuda`.
- [ ] **Step 3 (uçtan uca, izole XDG, gemma4):** başlatıcı → URL → gömülü oynatma → model değiştir + yeniden çevir → `Aa` boyut → başlatıcıya dön → kaldığın yer görünür → ikinci URL tek örnekle gelir. Ekran görüntüleri `.superpowers/sdd/2026-12-01-plan-5a-arayuz/`.
- [ ] **Step 4:** Commit `docs: document the GUI`; push `rewrite`; CI (Linux, Vulkan, Windows, Distros) yeşil görülene dek bitmedi.
- [ ] **Step 5:** Plan sonu agy bağımsız inceleme (salt okunur, diff dosyası).
