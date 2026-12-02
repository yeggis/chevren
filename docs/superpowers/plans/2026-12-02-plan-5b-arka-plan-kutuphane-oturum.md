# Plan 5b — Arka planda çeviri, kütüphane ızgarası, YouTube oturumu — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** YouTube bot engeli tarayıcı oturumuyla aşılır; çeviri oynatıcıdan çıkınca tek bir kuyrukta arka planda sürer (Duraklat/Sürdür/İptal, yüzde); başlatıcının son izlenenleri büyük küçük resimli sıkı bir ızgara olur.

**Architecture:** Çerez ayarı `app.toml` → `Config.youtube` → süreç genelinde tek bir `source::auth` durumu; yt-dlp (bilgi, ses), harici mpv ve gömülü mpv aynı saf argüman üreticilerinden beslenir. Kuyruk saf bir durum makinesi (`gui/queue.rs`); oturum aktörü (`gui/session.rs`) aynı anda tek koşu yürütür: izlenen video oynatıcıya bağlı, kapatılınca aynı video `no_play` koşuya devredilir ve önbellekten sürer. İş durumu ve kapsama `meta.json`'da, kilitli oku-değiştir-yaz ile.

**Tech Stack:** Rust 2024 (MSRV 1.85), eframe/egui (glow), libmpv (libloading), tokio, yt-dlp (dış süreç), mevcut chevren kitaplığı.

**Spec:** `docs/superpowers/specs/2026-12-02-plan-5b-arka-plan-kutuphane-oturum-design.md` (üst belge `2026-12-01-plan-5-arayuz-design.md` tasarım sistemi ve metin kuralları geçerli).

## Global Constraints

- `AGENTS.md` Global Constraints aynen: dil kodları gömülmez; satır kayması = 0; hiçbir satır sessizce atlanmaz; Python/Node yok; Windows derlemesi kırılmaz (platforma özgü kod **modül düzeyinde** `#[cfg]`); kullanıcıya görünen özellik README.md + README-tr.md ile aynı commit'te; commit son satırı `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Metinler Türkçe ve sabit: motor `src/messages.rs`, arayüz `src/gui/text.rs`. Arayüzde "motor" kelimesi yok.
- 5a tasarım tokenları ve renksizlik aynen (amber/degrade/emoji yok); en küçük yazı 13 px; simge Phosphor Regular.
- Arayüz iş parçacığında bloklayan iş yok: dosya, mpv, ağ, yt-dlp, tarayıcı profil taraması hep arka planda (5a R7, 5e18ff9).
- `config.toml` program tarafından yazılmaz; ayar `app.toml` (0600, atomik).
- Çerez değeri, `cookies.txt` içeriği, profil yolu **hiçbir** log'a, hata metnine, `CHEVREN_DEBUG` çıktısına girmez; yalnız `tarayıcı oturumu: <tarayıcı adı>` düzeyi. chevren çerez dosyası/veritabanı **açmaz, okumaz, kopyalamaz**; yalnız yt-dlp'ye argüman verir. Profil keşfi yalnız `profiles.ini` / `Local State` okur.
- Dış süreç: URL'den önce `--`; `kill_on_drop(true)`.
- Aynı anda en çok bir çeviri koşusu (izlenen ya da arka plan).
- Her görev sonu: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` ve `cargo clippy --all-targets --features cuda -- -D warnings` yeşil.
- Gerçek denemeler izole `XDG_CONFIG_HOME`/`XDG_CACHE_HOME` + yerel Ollama `gemma4:e4b`; kullanıcının `~/.config/chevren/config.toml` ve `quality-key` dosyaları okunmaz. Gemini kullanılmaz.
- Eşzamanlılık testlerinde gerçek `sleep` yok (kanal/engel ya da duraklatılmış tokio zamanı).

## Review Focus

1. **yt-dlp stderr'i çerez ipuçları taşır** (`[Cookies]` satırları, Firefox profil yolu, `cookies.txt` yolu): kullanıcıya giden hata ve debug çıktısı bunları içermez. → T1 testi `scrub_removes_profile_path_and_cookie_lines`.
2. **Çevrilmekte/sırada olan videoyu `⋯ → Sil`**: önce koşu durur, iş kuyruktan çıkar, silmeden sonra koşu dosya yeniden yaratmaz. → T6 testi `delete_stops_running_job_first`.
3. **Arka plan koşusu Whisper modeli ister ama indirilmemiş**: sessiz indirme yok, görünmeyen soru penceresi yok; iş `Hata: Konuşma tanıma modeli yok` olur, kuyruk sonrakine geçer. → T6 testi `background_whisper_missing_fails_job`.
4. **Açılışta tuhaf kuyruk durumu** (eski sürüm `meta.json` iş alanı yok, iki `Running` iş, meta'sı bozuk klasör): çökme yok, sıra numarasına göre tek tek sürer. → T4 `old_meta_without_job_reads`, T6 `startup_resumes_in_order_one_at_a_time`.
5. **Eşzamanlı meta yazımı** (10 sn'lik konum kaydı + kapsama + iş durumu): hiçbir alan kaybolmaz. → T4 `meta_updates_do_not_lose_fields` (iş parçacıkları + `Barrier`, sleep yok).

---

## Dosya haritası

| Dosya | Sorumluluk |
|---|---|
| `src/source/auth.rs` (yeni) | `YoutubeAuth`, yt-dlp/mpv argümanları, bot engeli tanıma, stderr temizleme, süreç geneli durum, `probe` |
| `src/source/browsers/{mod,linux}.rs` (yeni) | kurulu tarayıcı profillerini bulma (Linux; diğerlerinde sabit liste) |
| `src/source/youtube.rs`, `src/asr/audio.rs` | yt-dlp çağrılarına çerez argümanı, engel tanıma |
| `src/player/mpv/mod.rs`, `src/gui/video.rs` | mpv'ye `ytdl-raw-options` |
| `src/config.rs`, `src/app_settings.rs` | `youtube` ayarı `app.toml` → `Config`; `youtube_asked` |
| `src/app.rs`, `src/events.rs`, `src/messages.rs` | auth'u koşu başında kur; `RunEvent::SignInRequired` |
| `src/cache.rs` | kilitli `update_meta`, `covered_secs`, `job` alanı |
| `src/gui/queue.rs` (yeni) | saf kuyruk durum makinesi |
| `src/gui/session.rs` (+`tests.rs`) | tek koşu, devir, arka plan, komutlar, açılışta sürdürme |
| `src/gui/launcher.rs`, `src/gui/grid.rs` (yeni), `src/gui/text.rs` | ızgara, kart durumu/düğmeleri |
| `src/gui/settings.rs`, `src/gui/app.rs` | "YouTube oturumu" bölümü, "bir kez sor" penceresi |

---

### Task 1: YouTube oturumu çekirdeği (yt-dlp + mpv argümanları, engel tanıma)

**Files:** Create `src/source/auth.rs`; Modify `src/source/mod.rs`, `src/source/youtube.rs`, `src/asr/audio.rs`, `src/player/mpv/mod.rs`, `src/gui/video.rs` (yalnız seçenek listesine ekleme), `src/config.rs`, `src/app_settings.rs`, `src/app.rs`, `src/events.rs`, `src/messages.rs`, `README.md`, `README-tr.md`.

**Interfaces:**
- Produces (`src/source/auth.rs`):
```rust
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum YoutubeAuth {
    #[default] Off,
    /// yt-dlp tarayıcı adı (`firefox`, `chrome`, `chromium`, `brave`, `vivaldi`, `edge`)
    /// ve isteğe bağlı profil (Firefox ailesinde mutlak profil klasörü, Chromium ailesinde klasör adı).
    /// `label` yalnız gösterim ve log için ("Zen", "Brave").
    Browser { browser: String, profile: Option<String>, label: String },
    /// Mutlak yol; içerik asla okunmaz.
    CookiesFile { path: PathBuf },
}
pub const BROWSERS: &[&str] = &["firefox","chrome","chromium","brave","vivaldi","edge"];
impl YoutubeAuth {
    pub fn validate(&self) -> Result<(), String>;          // tarayıcı listede; dosya yolu mutlak, `..` yok
    pub fn ytdlp_args(&self) -> Vec<String>;               // Off → []; ["--cookies-from-browser","firefox:/p"]; ["--cookies","/p"]
    pub fn mpv_raw_option(&self) -> Option<String>;        // "cookies-from-browser=firefox:/p" | "cookies=/p"
    pub fn log_label(&self) -> String;                     // "kapalı" | "tarayıcı oturumu: Zen" | "cookies.txt"
}
pub fn set_current(a: YoutubeAuth);   // süreç geneli (RwLock); koşu başında ve arayüz kaydedince
pub fn current() -> YoutubeAuth;
pub fn is_sign_in_block(stderr: &str) -> bool;
pub fn scrub(stderr: &str, a: &YoutubeAuth) -> String;
```
- `SourceError::SignInRequired` (yeni varyant); `fetch_info_ytdlp` başarısızlıkta `is_sign_in_block` → bu varyant, değilse `YtDlpFailed(scrub(..))`. `rustypipe` hatası yt-dlp'ye düşmeye devam eder (değişmez).
- `info_args(url, &YoutubeAuth)` ve `yt_dlp_resolve_args(url, &YoutubeAuth)`: çerez argümanları `--`'dan **önce**; çağıran `auth::current()` verir. Ses çözümlemesinde engel → `AudioError::SignInRequired`.
- mpv: `external_args` ve gömülü seçenek listesi `mpv_raw_option()` varsa `ytdl-raw-options-append=<değer>` ekler (append biçimi virgüllü yolu bölmez). Gömülü libmpv için değer `loadfile` seçenek dizesine konmaz (virgül sorunu); `set_option_string("ytdl-raw-options-append", ..)` ile kurulur ve testte/kanıtta `ytdl-raw-options` özelliği geri okunur. Bu çalışmazsa `change-list ytdl-raw-options append <değer>` komutu; ikisi de olmazsa görev DURUR, yöneticiye dönülür.
- `AppSettings` += `youtube: YoutubeAuth`, `youtube_asked: bool`; `Config` += `#[serde(skip)] youtube: YoutubeAuth` (yalnız `app.toml`'dan gelir, `load_or_init` engines gibi doldurur). `run_inner` config yükleyince `auth::set_current(cfg.youtube.clone())`; `CHEVREN_DEBUG` yalnız `log_label()` basar.
- `RunEvent::SignInRequired` (alanı yok); `AppError::user_message()` → `messages::ERR_YT_SIGN_IN` = `"YouTube giriş istiyor. Ayarlar → YouTube oturumu'ndan tarayıcını seç."`; koşu bu hatada önce `SignInRequired`, sonra `Error` yollar.

- [ ] **Step 1: Testleri yaz** (`auth::tests` + ilgili modüller):
  - `off_adds_nothing`: `Off.ytdlp_args()==[]`, `mpv_raw_option()==None`.
  - `browser_args_go_before_double_dash`: `info_args("--exec=x", &Browser{browser:"firefox",profile:Some("/h/.config/zen/a.Default".into()),..})` → `["-J","--skip-download","--no-warnings","--cookies-from-browser","firefox:/h/.config/zen/a.Default","--","--exec=x"]`; ses için aynısı `yt_dlp_resolve_args`.
  - `cookies_file_args`: `["--cookies","/h/c.txt"]`, mpv `"cookies=/h/c.txt"`.
  - `validate_rejects_unknown_browser_and_relative_file` (`"netscape"`, `"c.txt"`, `"/a/../b"` → Err).
  - `detects_sign_in_block`: `"ERROR: [youtube] abc: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication."` → true (düz ve kıvrık kesme işaretiyle); `"Video unavailable"` → false; `"HTTP Error 429"` → false.
  - `scrub_removes_profile_path_and_cookie_lines`: stderr'de `[Cookies] Extracting cookies from firefox`, `/h/.config/zen/a.Default/cookies.sqlite` ve `ERROR: x` satırları → çıktıda yalnız `ERROR: x`; profil yolu hiçbir biçimde geçmez.
  - `external_args_carry_cookie_option`: `external_args(.., auth)` içinde tam bir `--ytdl-raw-options-append=cookies-from-browser=firefox:/p,q` öğesi (virgüllü yol tek öğe); Off'ta yok — 5a altın listesi Off ile birebir aynı kalır.
  - `app_toml_youtube_reaches_config` ve `missing_youtube_is_off`.
  - `sign_in_error_sends_event_then_error` (app testi, sahte `info` `SignInRequired` döner; olay sırası `SignInRequired`, `Error{message==ERR_YT_SIGN_IN}`).
- [ ] **Step 2:** `cargo test auth` ve diğerleri FAIL.
- [ ] **Step 3:** Uygula (yukarıdaki imzalar). Gömülü libmpv'de seçeneğin geri okunmasını `src/gui/video.rs` içinde `#[ignore]`'sız çalışamayacağı için Step 5 kanıtına bırak.
- [ ] **Step 4:** Tüm denetimler yeşil.
- [ ] **Step 5 (kanıt, yönetici):** izole XDG'de `app.toml`'a `[youtube] kind="browser" browser="firefox" profile="<zen profili>" label="Zen"` yaz; `CHEVREN_DEBUG=1 chevren --no-play --from en --to en <kısa video>` → log'da `tarayıcı oturumu: Zen`, profil yolu yok; gömülü oynatmada `ytdl-raw-options` geri okunur.
- [ ] **Step 6:** README EN/TR "YouTube oturumu" kısa bölüm (CLI için `app.toml` örneği). Commit `feat(source): pass a browser session to yt-dlp and mpv`.

Gözden geçirici: **zorunlu** (dış süreç argümanları, gizlilik).

### Task 2: Tarayıcı profillerini bulma ve "Dene"

**Files:** Create `src/source/browsers/mod.rs`, `src/source/browsers/linux.rs`; Modify `src/source/mod.rs`, `src/source/auth.rs`.

**Interfaces:**
- `pub struct BrowserProfile { pub label: String, pub auth: YoutubeAuth }` (label örn. `"Zen · Default (release)"`).
- `pub fn discover(home: &Path) -> Vec<BrowserProfile>`: Linux'ta `browsers::linux::discover`; diğer OS'ta profilsiz sabit liste (`firefox, chrome, edge, brave`). Sıra: Zen, Firefox, LibreWolf, Chromium, Chrome, Brave, Vivaldi; her tarayıcıda varsayılan profil önce.
- Linux kökleri (home'a göre): Zen `.config/zen`, `.zen`; Firefox `.mozilla/firefox`, `.config/mozilla/firefox`; LibreWolf `.librewolf`, `.config/librewolf/librewolf`; Chromium `.config/chromium`; Chrome `.config/google-chrome`; Brave `.config/BraveSoftware/Brave-Browser`; Vivaldi `.config/vivaldi`. Firefox ailesi: `profiles.ini` `[ProfileN] Name/Path/IsRelative/Default` (+ `[InstallXXXX] Default=` varsayılanı belirler) → `browser:"firefox"`, `profile: Some(<mutlak profil klasörü>)`; klasör yoksa atla. Chromium ailesi: `Local State` JSON `profile.info_cache.<dir>.name` → `browser:<chromium|chrome|brave|vivaldi>`, `profile: Some(<dir>)`. Bozuk dosya → o tarayıcı atlanır, panik yok. Yalnız bu iki dosya okunur.
- `pub async fn probe(a: &YoutubeAuth) -> ProbeResult` (`auth.rs`): `yt-dlp --simulate --no-warnings --no-playlist <çerez args> -- https://www.youtube.com/watch?v=jNQXAC9IVRw`, 30 sn zaman aşımı, `kill_on_drop`. `pub enum ProbeResult { Ok, SignInRequired, YtDlpMissing, Failed(String /*scrub'lı*/) }`. İç çekirdek `probe_with(program: &str, ..)` testte sahte betik yoluyla çağrılabilir (yalnız `#[cfg(unix)]` test modülü).

- [ ] **Step 1:** Testler (`tempdir` ev klasörü): `finds_zen_profiles_default_first` (iki profil, `Install` bölümü ikinciyi varsayılan yapar → ilk sırada o), `relative_and_absolute_firefox_paths`, `chromium_local_state_names` (`Default`→"Kişi 1" adı label'da), `broken_files_are_skipped`, `nothing_installed_is_empty`; unix: `probe_maps_exit_and_stderr` (sahte `yt-dlp` betiği: çıkış 0 → Ok; engel metni → SignInRequired; olmayan program → YtDlpMissing).
- [ ] **Step 2-4:** FAIL → uygula → yeşil (Windows derlemesi: `linux.rs` modül düzeyinde kapılı).
- [ ] **Step 5 (kanıt):** gerçek evde `discover` çıktısı (yalnız label'lar) — Zen profilleri görünür.
- [ ] **Step 6:** Commit `feat(source): find browser profiles and test a YouTube session`.

Gözden geçirici: **zorunlu** (kullanıcı dosyası okuma, süreç).

### Task 3: Arayüz — Ayarlar "YouTube oturumu" ve "bir kez sor"

**Files:** Modify `src/gui/settings.rs`, `src/gui/app.rs`, `src/gui/session.rs` (yalnız olay iletimi ve gömülü yükleme hatası), `src/gui/text.rs`, `README.md`, `README-tr.md`.

**Interfaces:**
- Consumes: T1 `YoutubeAuth`, `auth::set_current`, `RunEvent::SignInRequired`; T2 `discover`, `probe`, `ProbeResult`.
- Ayarlar bölümü "YouTube oturumu": seçenekler `Kapalı` / `Tarayıcıdan al` (açılır liste: `discover` label'ları; tarama sayfa açılınca arka planda bir kez) / `cookies.txt dosyası` (dosya seçici yoksa yol alanı; mutlak yol doğrulanır). `Dene` düğmesi → arka planda `probe` → tek satır: `Çalışıyor` / `YouTube hâlâ giriş istiyor` / `yt-dlp bulunamadı` / `Olmadı: <kısa hata>`. Kaydet → `AppSettings.youtube` + `auth::set_current`.
- Bir kez sor: `SignInRequired` gelince, `youtube == Off && !youtube_asked && !profiller.is_empty()` ise pencere: başlık `YouTube giriş istiyor`, metin `<ilk profil label> oturumunu kullanayım mı?`, profil açılır listesi, düğmeler `Kullan` / `Hayır`. Kullan → kaydet (`youtube_asked=true`) → aynı `Command::Open` yeniden gönderilir. Hayır → `youtube_asked=true`, şerit `ERR_YT_SIGN_IN` + `Ayarlar` düğmesi. Zaten sorulmuşsa ya da oturum açıkken engel sürerse yalnız şerit (oturum açıkken metin `YouTube oturumu işe yaramadı. Ayarlar'dan başka profil dene.`).
- Gömülü oynatmada YouTube yüklemesi `end-file` hata ile biterse (bilgi rustypipe'tan gelmiş olabilir): oturum `probe(&auth::current())` çalıştırır; `SignInRequired` → `RunEvent::SignInRequired` yayınlanır. Saf karar işlevi `fn should_probe(input:&str, load_failed: bool) -> bool` (YouTube URL'si ve hata).

- [ ] **Step 1:** Testler: `ask_once_rules` (saf `fn sign_in_action(s:&AppSettings, has_profiles:bool) -> SignInAction { Ask, StripOnly, SessionFailed }` tüm dallar), `accept_saves_and_reopens_same_command` (saf yardımcı: kabul sonrası kaydedilen ayar + yeniden gönderilecek komut eşit), `should_probe_only_for_youtube_failures`, `probe_result_texts` (her `ProbeResult` için metin; profil yolu içermez).
- [ ] **Step 2-4:** FAIL → uygula → yeşil.
- [ ] **Step 5 (kanıt, yönetici, canlı imleç):** izole XDG'de Ayarlar → YouTube oturumu → Zen seç → Dene → `Çalışıyor` ekran görüntüsü. Bot engeli şu an yoksa "bir kez sor" penceresi sahte olayla değil, `info` hatasını taklit eden bir test ile kanıtlanır; gerçek engel görülürse kullanıcı izniyle canlı.
- [ ] **Step 6:** `cargo build --release --features cuda`; README EN/TR; commit `feat(gui): YouTube session settings and a one-time prompt`. **Ara teslim:** push `rewrite`, CI yeşil; kullanıcıya "artık video açabilirsin" + 3 adım.

Gözden geçirici: **zorunlu** (dış süreç, ayar yazma).

### Task 4: Önbellek — kilitli meta, kapsama, iş durumu

**Files:** Modify `src/cache.rs`, `src/events.rs`.

**Interfaces:**
- `Cache::update_meta(&self, video_id:&str, f: impl FnOnce(&mut Meta)) -> io::Result<()>`: süreç geneli `static META_LOCK: Mutex<()>` altında oku-değiştir-atomik yaz; meta yoksa `not_found`. `write_meta`, `set_position`, `set_duration` bunun üstüne taşınır (davranış aynı).
- `Meta` += `#[serde(default)] covered_secs: BTreeMap<String, u64>` (dil → saniye), `#[serde(default)] job: Option<JobMeta>`.
```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobMeta { pub state: JobState, pub lang: String, pub from: Option<String>,
                     pub pin_model: Option<String>, pub seq: i64, pub error: Option<String> }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState { Running, Queued, Paused, Cancelled, Failed }
```
  (`Done` tutulmaz: bitince `job = None`.)
- `Cache::set_coverage(&self, id, lang, secs)`, `Cache::set_job(&self, id, Option<JobMeta>)`; `Listing` += `covered_secs: BTreeMap<String,u64>`, `job: Option<JobMeta>`.
- `events::coverage_secs(ranges:&[(u64,u64)]) -> u64` (ms aralıklar): aralarında ≤ 10 000 ms boşluk olanlar birleşir; ilk aralık ≤ 10 000 ms'de başlıyorsa 0'dan sayılır; toplam saniye (aşağı yuvarla).
- `pub fn percent(covered:u64, duration:Option<u64>, complete:bool) -> Option<u8>`: complete → 100; süre yok/0 → None; aksi `min(99, covered*100/duration)`.

- [ ] **Step 1:** Testler: `old_meta_without_job_reads` (5a biçimi meta → `job None`, `covered_secs` boş), `meta_updates_do_not_lose_fields` (3 iş parçacığı `Barrier` ile aynı anda position/coverage/job yazar, 50 tur; sonunda üçü de son değerinde), `coverage_joins_small_gaps` (`[(2000,5000),(9000,12000),(40000,41000)]` → 12+1=13), `percent_caps_at_99_until_complete`, `listing_exposes_job_and_coverage`, `write_meta_keeps_job`.
- [ ] **Step 2-4:** FAIL → uygula → yeşil.
- [ ] **Step 5:** Commit `feat(cache): keep job state and coverage in meta under a lock`.

Gözden geçirici: **zorunlu** (dosya yazma, eşzamanlılık).

### Task 5: Saf kuyruk durum makinesi

**Files:** Create `src/gui/queue.rs`; Modify `src/gui/mod.rs`.

**Interfaces:**
```rust
pub struct Job { pub video_id: String, pub input: String, pub meta: JobMeta }
pub struct Queue { jobs: Vec<Job> }   // seq'e göre sıralı
pub enum Next { Start(String /*video_id*/), Idle }
impl Queue {
    pub fn from_cache(listing: &[Listing]) -> Queue;     // job'u olanlar; Running → Queued'a çevrilir (açılışta)
    pub fn watch(&mut self, video_id, input, lang, from, pin_model); // başa (seq = min-1), Running; diğer Running → Queued
    pub fn pause(&mut self, id) -> bool;   // Running|Queued → Paused (seq korunur)
    pub fn resume(&mut self, id) -> bool;  // Paused|Failed → Queued (seq korunur); Cancelled → Queued, seq = max+1
    pub fn cancel(&mut self, id) -> bool;  // Running|Queued|Paused → Cancelled
    pub fn finished(&mut self, id);        // iş silinir (Done)
    pub fn failed(&mut self, id, msg: String);
    pub fn remove(&mut self, id);          // silme
    pub fn next(&self) -> Next;            // en küçük seq'li Running ya da Queued
    pub fn get(&self, id) -> Option<&Job>;
    pub fn changed(&mut self) -> Vec<(String, Option<JobMeta>)>; // son çağrıdan beri değişen işler (meta'ya yazılacak)
}
```
- [ ] **Step 1:** Testler: `watch_moves_to_front_and_queues_running`, `pause_keeps_place_resume_returns_there`, `cancel_never_auto_next`, `cancelled_resume_goes_to_back`, `failed_skipped_by_next`, `startup_running_becomes_queued_in_seq_order`, `changed_reports_each_mutation_once`.
- [ ] **Step 2-4:** FAIL → uygula → yeşil.
- [ ] **Step 5:** Commit `feat(gui): a single translation queue`.

Gözden geçirici: yönetici diff'e bakar (saf mantık).

### Task 6: Oturum — tek koşu, oynatıcıdan çıkınca devir, arka plan, komutlar

**Files:** Modify `src/gui/session.rs`, `src/gui/session/tests.rs`, `src/gui/app.rs` (komut gönderimi), `src/gui/launcher.rs` (silmeyi oturuma yönlendir), `src/gui/text.rs`.

**Interfaces:**
- Consumes: T4 `update_meta/set_job/set_coverage/coverage_secs/percent`, T5 `Queue`.
- `Command` += `Pause(String)`, `Resume(String)`, `Cancel(String)`, `Delete(String)` (video_id). `Command::Stop` (oynatıcıdaki "Durdur") = izlenen videonun `Pause`'u.
- `pub struct JobView { pub video_id: String, pub state: JobState, pub percent: Option<u8>, pub error: Option<String> }`; `Session::jobs(&self) -> Vec<JobView>` (paylaşılan `Arc<Mutex<_>>`, değişince `request_repaint`; UI yalnız okur).
- Aktör kuralları:
  - Tek `Active`; türü `Watching` ya da `Background`.
  - `Open`: aktif koşu durur (arka plandaki → `Queued`); `queue.watch(..)`; oynatıcılı koşu başlar (bugünkü gibi). Açılan video arka planda koşuyorsa aynı video için iki koşu olmaz: önce durdurulur.
  - Koşu bitince ya da `Close`: video `cache.is_complete(id, lang)` → `finished`; değilse ve iş `Running` ise **aynı girdi, aynı from/to/pin_model ile `no_play` arka plan koşusu** başlar (önbellekten sürer). `Close` yine konumu kaydeder ve mpv'yi durdurur.
  - Arka plan koşusu bitince/hata verince `queue.next()`'teki iş başlar. Oynatıcılı koşu varken arka plan koşusu başlamaz.
  - Arka plan koşusunun olayları oynatıcı `Sink`'ine gitmez; yalnız `Translated` (kapsama, en çok 2 sn'de bir `set_coverage` + son değer bitişte), `VideoInfo` (süre), `Error` (→ `failed`) kullanılır.
  - Arka plan koşusunda `Answer` her soruya "hayır" der; Whisper modeli eksikse iş `Hata: Konuşma tanıma modeli yok` (`text::JOB_ERR_WHISPER_MISSING`).
  - `Pause/Cancel` aktif işi durdurur ve sonrakine geçer; `Resume` boştaysa başlatır. `Delete`: iş aktifse önce durur (`stop_run` tamamen biter), `queue.remove`, sonra `cache.rm`; sonuç UI'ya bildirilir (launcher artık `rm`'yi kendisi çağırmaz).
  - Her kuyruk değişikliği `queue.changed()` → `set_job` (aktör iş parçacığında; UI'da değil).
  - Açılış: aktör başında `cache.listing()` → `Queue::from_cache` → `next()` varsa arka planda başlar.
  - Pencere kapanırken: aktif iş meta'da `Running` kalır (sonraki açılışta sürsün); koşu durdurulur.
- `RunOptions` alanları değişmez; arka plan koşusu `no_play: true, start_secs: 0`.

- [ ] **Step 1:** Testler (mevcut sahte `Deps` ile, sleep yok): `close_hands_off_to_background_without_losing_cues` (izlenen koşu 3 grup yayınlar → `Close` → arka plan koşusu başlar, önbellekteki 3 grup korunur, bitince 6 grup, satır kayması kuralı `flow` test yardımcısıyla), `close_of_complete_video_starts_nothing`, `open_while_background_queues_it` (A arka planda, B açılır → A `Queued`, aynı anda tek koşu), `open_video_running_in_background_takes_it_over`, `pause_resume_cancel_drive_runs`, `player_stop_pauses_watched_job`, `delete_stops_running_job_first`, `background_whisper_missing_fails_job`, `startup_resumes_in_order_one_at_a_time`, `background_events_do_not_reach_player_sink`, `coverage_written_throttled_and_final` (duraklatılmış tokio zamanı).
- [ ] **Step 2-4:** FAIL → uygula → yeşil.
- [ ] **Step 5 (kanıt):** izole XDG + gemma4: video aç → 20 sn → geri dön → `meta.json` `job.state=running`, `covered_secs` artıyor (iki okuma arası).
- [ ] **Step 6:** Commit `feat(gui): keep translating in the background after leaving the player`.

Gözden geçirici: **zorunlu** (eşzamanlılık, süreç, dosya silme).

### Task 7: Kütüphane ızgarası ve kart durumları

**Files:** Create `src/gui/grid.rs`; Modify `src/gui/launcher.rs`, `src/gui/text.rs`, `src/gui/mod.rs`, `src/cache.rs` (yalnız küçük resim adresi), `README.md`, `README-tr.md`.

**Interfaces:**
- `grid::layout(avail_w: f32) -> (usize /*cols*/, f32 /*card_w*/)`: kenar 16, yatay boşluk 8, en küçük kart 260, en çok 5 sütun: `cols = clamp(floor((w - 32 + 8) / 268), 1, 5)`, `card_w = (w - 32 - 8*(cols-1)) / cols`. Dikey boşluk 12. Küçük resim 16:9 = `card_w * 9/16`.
- `launcher::card_status(l:&Listing, job:Option<&JobView>) -> CardStatus { text: String, buttons: &'static [CardButton] }`; `CardButton { Pause, Resume, Cancel }`. Metinler (`text.rs`): `Çevriliyor · %{n}` [Duraklat, İptal]; `Sırada` [Duraklat, İptal]; `Duraklatıldı · %{n}` [Sürdür, İptal]; `İptal edildi · %{n}` [Sürdür]; `Hata: {kısa}` [Sürdür]; tam → `Hazır` (düğme yok); yüzde yoksa `· %n` kısmı düşer. `STATUS_PARTIAL` ("Yarım kaldı") kaldırılır; iş yok ama eksik çeviri → `Duraklatıldı · %n` gibi davranır [Sürdür] (Sürdür → `Command::Resume` iş yoksa kuyruğa ekler).
- Kart: küçük resim (yuvarlatma 5a tokenı), sağ altta süre, alt kenarda kapsama çizgisi (çevrilen düz, çevriliyor kesikli — 5a biçim dili), hover'da izlenen kısım 4 px dolu; altında başlık (≤ 2 satır, `…`), durum satırı: metin solda, düğmeler sağda, en sağda `⋯`. Düğme yüksekliği ≥ 28, metinle arası ≥ 6; dar kartta metin kısalır, düğme küçülmez. Düğmeler tıklamayı karta geçirmez; kart tıklaması oynatır (kaldığın yerden). Yer tutucu: gri dikdörtgen + başlık; boş kütüphane ve yükleniyor durumları.
- Yalnız görünen satırların küçük resim dokusu yüklenir (`ScrollArea::show_rows` ya da görünürlük testi); `MAX_ROWS` kaldırılır.
- Yeni indirilen küçük resim: önce `hq720.jpg`, 404 ise `mqdefault.jpg` (aynı 512 KB sınırı).

- [ ] **Step 1:** Testler: `grid_columns_by_width` (1920→5, 1100→4, 700→2, 500→1, 200→1 ve `card_w ≥ 0`), `card_status_texts_and_buttons` (her durum), `no_partial_text_left`, `narrow_card_keeps_buttons` (saf `fn status_row(card_w, text_w, buttons) -> (text_max_w, buttons_w)`: düğme genişliği sabit, metin kısalır), `thumbnail_falls_back_to_mq` (wiremock).
- [ ] **Step 2-4:** FAIL → uygula → yeşil.
- [ ] **Step 5 (kanıt, canlı imleç):** 3 genişlikte (≈1900, ≈1100, ≈700) ekran görüntüsü; kartta Duraklat/Sürdür/İptal tıklanır ve durum değişir.
- [ ] **Step 6:** README EN/TR; commit `feat(gui): library grid with background translation status`.

Gözden geçirici: yönetici diff'e bakar (UI); oturuma komut gönderimi değiştiyse Sonnet.

### Task 8: Belgeler, uçtan uca kanıt, CI, inceleme

**Files:** `CHANGELOG.md`, `AGENTS.md` (Belgeler listesine Plan 5b satırı), ledger `.superpowers/sdd/2026-12-02-plan-5b/`.

- [ ] **Step 1:** CHANGELOG `Unreleased`: YouTube oturumu, arka planda çeviri, ızgara.
- [ ] **Step 2:** Tam doğrulama (fmt, clippy +cuda, test) ve `cargo build --release --features cuda`.
- [ ] **Step 3 (uçtan uca, izole XDG, gemma4, gerçek imleç):** video aç → 20 sn izle → geri dön → kart `Çevriliyor · %N` artıyor → ikinci video aç/kapat → biri `Sırada` → Duraklat/Sürdür/İptal → uygulamayı kapat/aç → `Çevriliyor` olan sürüyor. Izgara 3 genişlik. Zen oturumuyla `Dene`. Görüntüler ledger klasörüne.
- [ ] **Step 4:** Commit `docs: background translation, library grid and YouTube session`; push `rewrite`; CI (Linux, Vulkan, Windows, Distros) yeşil görülmeden bitmedi.
- [ ] **Step 5:** Opus tüm-dal incelemesi (5a final-review biçimi) + agy salt-okur bağımsız inceleme (diff dosyasıyla). Bulgular düzeltilir, yeniden CI.
