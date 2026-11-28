# chevren v2 — Plan 1: Altyazılı Dilim

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Altyazısı olan bir YouTube videosu için `chevren <url>` komutu mpv'yi açar, Türkçe (veya İngilizce) altyazıyı parça parça çevirerek canlı besler ve sonucu önbelleğe yazar.

**Architecture:** Tek Rust paketi: kütüphane (`src/lib.rs`, motor) + ikili dosya (`src/main.rs`, CLI). Altyazı kaynağı `yt-dlp -J` çıktısından seçilir, VTT indirilir ve temizlenir. Çeviri takılabilir motor zincirinden (Gemini + OpenAI uyumlu) geçer: satır numaralı JSON protokolü ve sayım doğrulaması kullanılır. mpv JSON IPC ile beslenir. Servis yok, tek süreç (tasarım §6.7).

**Tech Stack:** Rust (edition 2024, `rust-version = "1.85"`), tokio, reqwest (rustls), serde/serde_json/toml, clap (derive), thiserror, anyhow (yalnız `main.rs`), async-trait, futures, directories, tracing. Test: tempfile, wiremock, assert_cmd, predicates. Dış araçlar PATH'ten: `yt-dlp`, `mpv`.

**Spec:** `docs/superpowers/specs/2026-11-29-chevren-v2-design.md`

**Yol haritası:** Plan 2 = Whisper + ileriyi işleme + otomatik→Whisper geçişi. Plan 3 = `chevren://` + userscript + pano + paketleme + dağıtım CI matrisi + Windows derlemesi. Bu planda bunlara ait kod yazılmaz.

## Global Constraints

- Dil kodları koda gömülmez; `Config.source_lang` / `target_lang` (varsayılan `"en"` / `"tr"`) ve `--from` / `--to` bayraklarından gelir. EN→TR ve TR→EN ikisi de çalışmalı.
- Hiçbir satır sessizce atlanmaz; çevrilemeyen satır kaynak dilde kalır ve sayısı kullanıcıya bildirilir.
- Çeviri çıktısı satır sayısı ve zaman damgaları girdiyle **birebir** aynıdır (satır kayması = 0).
- Kullanıcıya görünen mesajlar Türkçe, `src/messages.rs` içinde sabit olarak toplanır (ileride çeviri için tek yer).
- Commit mesajları İngilizce, Conventional Commits (`feat:`, `fix:`, `docs:`, `test:`, `chore:`).
- Her kullanıcıya görünen özellik `README.md` (EN) ve `README-tr.md` (TR) güncellemesiyle aynı commit'te gelir.
- Windows derlemesini engelleyecek bir şey yok: yollar `directories` crate'iyle, Unix'e özgü kod `#[cfg(unix)]` arkasında.
- Python/Node bağımlılığı yok. `git push` yok (push kararı kullanıcıda).
- Her task sonunda `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` yeşil.

## Review Focus

1. **Videoda hiç uygun altyazı yok** → panik yok; Türkçe açıklayıcı mesaj ("Whisper desteği sonraki sürümde"), çıkış kodu 1. *(Task 11: `run_fails_cleanly_without_captions`)*
2. **Motor N satıra N±1 satır döner** → çıktı yine N satır, doğru zamanlarda; gerekirse parti bölünür. *(Task 8: `mismatch_splits_batch_and_keeps_alignment`)*
3. **Tüm anahtarlar kotada (429)** → program durmaz; satırlar kaynak dilde kalır, `untranslated` sayısı raporlanır. *(Task 8: `all_slots_rate_limited_falls_back_to_source`)*
4. **Kullanıcı mpv'yi çeviri sürerken kapatır** → pipeline durur, panik yok, yarım çıktı "tamamlandı" işaretlenmez; tekrar çalıştırınca baştan çevrilir. *(Task 10: `stops_when_callback_breaks`; Task 11: `partial_run_is_not_marked_complete`)*
5. **YouTube otomatik altyazısındaki kayan/tekrarlı satırlar** → her söz bir kez görünür. *(Task 3: `clean_auto_removes_rolling_duplicates`)*

---

## Dosya Yapısı

```
Cargo.toml
AGENTS.md                 # ajan kuralları (tasarım §6.6)
CLAUDE.md                 # tek satır: @AGENTS.md
README.md / README-tr.md
.github/workflows/ci.yml  # fmt + clippy + test (ubuntu); dağıtım matrisi Plan 3
src/main.rs               # clap CLI, yalnız bağlama
src/lib.rs                # pub mod ...
src/messages.rs           # Türkçe kullanıcı mesajları
src/cue.rs                # Cue, Origin
src/subtitle/mod.rs       # SubtitleError
src/subtitle/srt.rs       # SRT yaz/oku, atomik yazım
src/subtitle/vtt.rs       # VTT oku, otomatik altyazı temizliği
src/config.rs             # Config, EngineConfig, TOML, XDG
src/source/mod.rs         # SourceError
src/source/youtube.rs     # yt-dlp bilgi JSON, iz seçimi, VTT indirme
src/translate/mod.rs      # pub use
src/translate/protocol.rs # BatchRequest, prompt, yanıt ayrıştırma
src/translate/engine.rs   # Engine trait, EngineError
src/translate/gemini.rs
src/translate/openai.rs
src/translate/chain.rs    # EngineChain: yedek zinciri, bölme, geri düşme
src/cache.rs
src/pipeline.rs           # partili, bağlamlı, kademeli çeviri
src/player/mod.rs         # PlayerError
src/player/mpv.rs         # JSON IPC, başlatma
src/app.rs                # run(): her şeyi bağlayan akış
tests/cli.rs              # assert_cmd
tests/fixtures/           # ytdlp_info.json, auto.vtt, manual.vtt
```

---

### Task 1: İskelet, ajan kuralları, CI

**Files:**
- Create: `Cargo.toml`, `src/main.rs`, `src/lib.rs`, `src/messages.rs`, `AGENTS.md`, `CLAUDE.md`, `README.md`, `README-tr.md`, `.github/workflows/ci.yml`, `.gitignore`, `LICENSE` (MIT, `© 2026 yeggis`)
- Test: `tests/cli.rs`

**Interfaces:**
- Produces: `chevren` ikili dosyası; `chevren --version` → `chevren 2.0.0-dev`.

- [ ] **Step 1: Write the failing test** — `tests/cli.rs`:

```rust
#[test]
fn version_prints_name_and_version() {
    assert_cmd::Command::cargo_bin("chevren").unwrap()
        .arg("--version").assert().success()
        .stdout(predicates::str::starts_with("chevren 2.0.0-dev"));
}
```

- [ ] **Step 2: Run** `cargo test --test cli` → derleme hatası (paket yok).
- [ ] **Step 3:** `Cargo.toml`'u oluştur: `name = "chevren"`, `version = "2.0.0-dev"`, `edition = "2024"`, `rust-version = "1.85"`, `license = "MIT"`, Tech Stack'teki bağımlılıklar. `main.rs` içinde clap `#[command(version)]`. `.gitignore`: `/target`.
- [ ] **Step 4:** `AGENTS.md` yaz. İçerik: proje amacı (spec §1'den 2 cümle); spec ve plan yolları; tasarım §6.6'daki ajan düzeni birebir; Global Constraints; komutlar (`cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt`); "push yok, kullanıcı karar verir"; "aynı hata ikinci kez olursa buraya tek satırlık kural ekle". `CLAUDE.md` = `@AGENTS.md`.
- [ ] **Step 5:** README.md ve README-tr.md: başlık, 2 cümlelik amaç, "Durum: v2 geliştirme aşamasında — v1 (Python) `v1-python` etiketinde", boş "Kurulum" ve "Kullanım" başlıkları. ci.yml: `ubuntu-latest`, `dtolnay/rust-toolchain@stable` (rustfmt, clippy bileşenleriyle), sırayla fmt-check, clippy, test.
- [ ] **Step 6: Run** `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` → PASS.
- [ ] **Step 7: Commit** `chore: scaffold chevren v2 crate, agent rules and CI`

---

### Task 2: Cue modeli ve SRT

**Files:**
- Create: `src/cue.rs`, `src/subtitle/mod.rs`, `src/subtitle/srt.rs`
- Test: `src/subtitle/srt.rs` içinde `#[cfg(test)] mod tests`

**Interfaces:**
- Produces:
  - `pub enum Origin { Channel, Auto, Whisper }` (`Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize`)
  - `pub struct Cue { pub start_ms: u64, pub end_ms: u64, pub text: String, pub origin: Origin }` (`Clone, Debug, PartialEq`)
  - `pub enum SubtitleError { Malformed { line: usize, reason: String } }` (thiserror)
  - `pub fn to_srt(cues: &[Cue]) -> String`
  - `pub fn parse_srt(s: &str, origin: Origin) -> Result<Vec<Cue>, SubtitleError>`
  - `pub fn write_srt_atomic(path: &Path, cues: &[Cue]) -> std::io::Result<()>`

- [ ] **Step 1: Write the failing tests:**
  - `to_srt_formats_index_and_timestamps`: `[Cue{start_ms:1_500,end_ms:3_250,text:"Merhaba".into(),..}]` → `"1\n00:00:01,500 --> 00:00:03,250\nMerhaba\n\n"`.
  - `srt_roundtrip`: 3 cue (biri iki satırlı metin `"a\nb"`, biri ≥1 saat `3_725_004` ms) → `parse_srt(&to_srt(&c), Origin::Channel) == c`.
  - `parse_srt_rejects_bad_timestamp`: `"1\n00:00:xx,000 --> 00:00:01,000\nx\n"` → `Err(Malformed{line:2,..})`.
  - `write_atomic_leaves_no_temp_file`: tempdir'e yaz; dosya içeriği `to_srt` ile eşit, dizinde yalnız hedef dosya var.
- [ ] **Step 2: Run** `cargo test subtitle::srt` → FAIL.
- [ ] **Step 3: Implement.** Atomik yazım: aynı dizinde `.<ad>.tmp` dosyasına yaz → `std::fs::rename` (mpv hiçbir zaman yarım dosya okumasın).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: add cue model and SRT read/write`

---

### Task 3: VTT ve otomatik altyazı temizliği

**Files:**
- Create: `src/subtitle/vtt.rs`, `tests/fixtures/auto.vtt`, `tests/fixtures/manual.vtt`
- Test: `src/subtitle/vtt.rs` içinde

**Interfaces:**
- Consumes: `Cue`, `Origin`, `SubtitleError` (Task 2)
- Produces: `pub fn parse_vtt(s: &str, origin: Origin) -> Result<Vec<Cue>, SubtitleError>`, `pub fn clean_auto(cues: Vec<Cue>) -> Vec<Cue>`

YouTube otomatik VTT biçimi: her blok iki satırlıdır. İlk satır önceki bloğun ikinci satırının tekrarıdır, ikinci satır `<00:00:01.120><c> word</c>` gibi kelime-zaman etiketleri taşır. Ayrıca 10 ms'lik "geçiş" blokları vardır. Fixture'ı bu biçimde elle yaz: 6 blok, 3 benzersiz söz öbeği ("hello everyone", "welcome back to", "the channel today").

- [ ] **Step 1: Write the failing tests:**
  - `parse_vtt_reads_header_cues_and_settings`: `manual.vtt` (WEBVTT başlığı, `align:start position:0%` ayarlı satırlar, `NOTE` bloğu) → 3 cue, doğru ms, ayarlar ve `NOTE` metne girmez.
  - `parse_vtt_strips_inline_tags`: `"<00:00:01.120><c> hello</c><c> there</c>"` → metin `"hello there"`.
  - `clean_auto_removes_rolling_duplicates`: `auto.vtt` → `parse_vtt` + `clean_auto` → metinler tam olarak `["hello everyone", "welcome back to", "the channel today"]`; zamanlar artan, örtüşmesiz; süresi < 50 ms olan geçiş blokları atılmış.
- [ ] **Step 2: Run** `cargo test subtitle::vtt` → FAIL.
- [ ] **Step 3: Implement.** `clean_auto` kuralı: (a) süresi < 50 ms olan cue'ları at; (b) her cue'da önceki cue'nun son satırıyla aynı olan ilk satırı at; (c) boş kalanı at; (d) bir cue'nun `end_ms` değeri sonrakinin `start_ms` değerini geçiyorsa `end_ms` değerini kırp.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: parse WebVTT and clean YouTube auto captions`

---

### Task 4: Ayarlar

**Files:**
- Create: `src/config.rs`
- Test: `src/config.rs` içinde

**Interfaces:**
- Produces:
  - `pub struct Config { pub source_lang: String, pub target_lang: String, pub batch_lines: usize, pub first_batch_lines: usize, pub context_lines: usize, pub protected_names: Vec<String>, pub engines: Vec<EngineConfig> }`. Varsayılanlar: `"en"`, `"tr"`, `30`, `8`, `5`, `[]`, `[]`. `#[serde(default)]` ile eksik alanlar varsayılana düşer.
  - `pub struct EngineConfig { pub kind: EngineKind, pub base_url: Option<String>, pub models: Vec<String>, pub api_keys: Vec<String> }`
  - `pub enum EngineKind { Gemini, OpenaiCompat }`, serde adları `"gemini"` / `"openai_compat"`.
  - `pub enum ConfigError { Io(std::io::Error), Parse(String), NoEngine }`
  - `impl Config { pub fn default_path() -> PathBuf; pub fn load_or_init(path: &Path) -> Result<Config, ConfigError>; pub fn with_langs(self, from: Option<String>, to: Option<String>) -> Config; pub fn require_engine(&self) -> Result<(), ConfigError> }`

`first_batch_lines = 8` ilk satırın hızlı gelmesi içindir (spec §8: ≤10 sn tavan).

- [ ] **Step 1: Write the failing tests:**
  - `load_or_init_creates_commented_default_file`: olmayan yol → dosya oluşur, `Config::default()` döner, dosya `[[engines]]` için yorum satırı içeren örnek barındırır.
  - `partial_toml_falls_back_to_defaults`: `target_lang = "en"` tek satır → `target_lang=="en"`, `batch_lines==30`.
  - `engines_parse_both_kinds`: biri `kind="gemini"` (2 model, 2 anahtar), biri `kind="openai_compat"` (`base_url="http://localhost:11434/v1"`).
  - `with_langs_overrides_only_given`: varsayılandan `with_langs(Some("tr".into()), Some("en".into()))` → `tr`/`en`; `with_langs(None, Some("de".into()))` → `en`/`de`.
  - `require_engine_errors_when_empty`: `Err(ConfigError::NoEngine)`.
- [ ] **Step 2: Run** `cargo test config` → FAIL.
- [ ] **Step 3: Implement.** `default_path` = `directories::ProjectDirs::from("", "", "chevren")` config dizini + `config.toml`. Örnek dosya içeriği `messages.rs`'te sabit metin olarak tutulur.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: add TOML config with engine list and language overrides`

---

### Task 5: YouTube altyazı kaynağı

**Files:**
- Create: `src/source/mod.rs`, `src/source/youtube.rs`, `tests/fixtures/ytdlp_info.json`
- Test: `src/source/youtube.rs` içinde

**Interfaces:**
- Consumes: `Origin` (Task 2)
- Produces:
  - `pub struct Track { pub ext: String, pub url: String }`
  - `pub struct VideoInfo { pub id: String, pub title: String, pub subtitles: BTreeMap<String, Vec<Track>>, pub automatic_captions: BTreeMap<String, Vec<Track>> }`
  - `pub enum TrackChoice { Ready { lang: String, url: String }, Translate { lang: String, url: String, origin: Origin } }`
  - `pub enum SourceError { YtDlpMissing, YtDlpFailed(String), BadInfo(String), Fetch(String) }`
  - `pub fn parse_info(json: &str) -> Result<VideoInfo, SourceError>`
  - `pub fn select_track(info: &VideoInfo, source_lang: &str, target_lang: &str) -> Option<TrackChoice>`
  - `pub async fn fetch_info(url: &str) -> Result<VideoInfo, SourceError>`
  - `pub async fn fetch_text(url: &str) -> Result<String, SourceError>`

Not: Spec §6.2 "önce rustypipe" der; Plan 1 yalnız `yt-dlp -J` kullanır (altyazı URL'leri için yeterli, PO token derdi yok). rustypipe denemesi Plan 3'te `fetch_info` arkasına eklenir — imza aynı kalır.

Seçim kuralı (spec §6.7). Dil eşleşmesi: anahtar `== lang` ya da `lang-` ile başlıyor (`en-US`, `en-GB`). Yalnız `ext == "vtt"` izler:
1. `subtitles` içinde `target_lang` varsa → `Ready` (çevrilmeden kullanılır).
2. `subtitles` içinde `source_lang` varsa → `Translate { origin: Channel }`.
3. `automatic_captions` içinde `"{source_lang}-orig"` varsa onu, yoksa anahtarı `source_lang` olup URL'si `tlang=` **içermeyen** izi seç → `Translate { origin: Auto }`. `tlang=` taşıyan izler YouTube makine çevirisidir ve kullanılmaz.
4. Hiçbiri yoksa → `None`.

- [ ] **Step 1: Write the failing tests** (fixture: `id`, `title`; `subtitles` = `en-US` vtt + `en-US` json3; `automatic_captions` = `en-orig` vtt, `en` vtt, `tr` vtt (URL'de `tlang=tr`)):
  - `parse_info_reads_tracks`: `id`, `title`, iz sayıları doğru.
  - `manual_source_lang_is_translated`: `(en→tr)` → `Translate{lang:"en-US", origin:Channel}`, URL vtt olanın.
  - `manual_target_lang_is_ready`: fixture'a `subtitles.tr` ekle → `Ready{lang:"tr"}`.
  - `auto_prefers_orig_and_ignores_tlang`: `subtitles` boş → `Translate{lang:"en-orig", origin:Auto}`; `tr→en` yönünde → `None` (çünkü `tr` otomatik izi `tlang` taşıyor).
  - `no_tracks_returns_none`.
- [ ] **Step 2: Run** `cargo test source` → FAIL.
- [ ] **Step 3: Implement.** `fetch_info`: `tokio::process::Command::new("yt-dlp").args(["-J","--skip-download","--no-warnings",url])`. `NotFound` → `YtDlpMissing`, sıfır olmayan çıkış → stderr ile `YtDlpFailed`. `fetch_text`: reqwest GET, 2xx değilse `Fetch`.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: select YouTube caption track via yt-dlp metadata`

---

### Task 6: Çeviri protokolü

**Files:**
- Create: `src/translate/mod.rs`, `src/translate/protocol.rs`
- Test: `src/translate/protocol.rs` içinde

**Interfaces:**
- Produces:
  - `pub struct BatchRequest { pub source_lang: String, pub target_lang: String, pub context: Vec<String>, pub lines: Vec<String>, pub protected_names: Vec<String> }`
  - `pub fn build_prompt(req: &BatchRequest) -> String`
  - `pub enum ProtocolError { InvalidJson(String), CountMismatch { expected: usize, got: usize }, BadIds }`
  - `pub fn parse_reply(raw: &str, expected: usize) -> Result<Vec<String>, ProtocolError>`

Protokol: prompt'un sonunda girdi `{"context":[...],"lines":[{"id":1,"text":"..."},...]}` biçiminde. İstenen yanıt yalnız `{"lines":[{"id":1,"text":"..."},...]}`. Prompt şunları açıkça söyler: kaynak ve hedef dil adı (kod değil, `language_name(code)` küçük eşlemesi; bilinmeyen kod → kodun kendisi); "context yalnız anlam içindir, çevirme"; "her id için tam bir satır, birleştirme/bölme yok"; korunan isimler listesi (boşsa bölüm hiç yok); doğal konuşma dili.

- [ ] **Step 1: Write the failing tests:**
  - `prompt_contains_langs_ids_and_protected_names`: `en→tr`, 2 satır, `protected_names=["Linus"]` → prompt `"English"`, `"Turkish"`, `"\"id\":2"`, `"Linus"` içerir. `protected_names` boşken `"Linus"` ve isim bölümü başlığı yok.
  - `prompt_never_hardcodes_direction`: `tr→en` → `"Turkish"` kaynak, `"English"` hedef konumunda.
  - `parse_reply_accepts_fenced_json`: "```json\n{...}\n```" → doğru 2 metin.
  - `parse_reply_orders_by_id`: id sırası `2,1` → çıktı id 1,2 sırasıyla.
  - `parse_reply_detects_count_mismatch`: 3 beklenip 2 gelince `CountMismatch{expected:3,got:2}`.
  - `parse_reply_detects_bad_ids`: id'ler `1,1` veya `1,3` (beklenen 2) → `BadIds`.
- [ ] **Step 2: Run** `cargo test translate::protocol` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: add numbered JSON translation protocol with validation`

---

### Task 7: Motor adaptörleri (Gemini, OpenAI uyumlu)

**Files:**
- Create: `src/translate/engine.rs`, `src/translate/gemini.rs`, `src/translate/openai.rs`
- Test: her dosyada `#[tokio::test]` + wiremock

**Interfaces:**
- Produces:
  - `#[async_trait] pub trait Engine: Send + Sync { async fn complete(&self, model: &str, key: &str, prompt: &str) -> Result<String, EngineError>; }`
  - `pub enum EngineError { RateLimited, Auth, Http(u16), Network(String), BadResponse(String) }`
  - `pub struct GeminiEngine` + `pub fn new(base_url: Option<String>) -> Self` (varsayılan `https://generativelanguage.googleapis.com`)
  - `pub struct OpenAiCompatEngine` + `pub fn new(base_url: String) -> Self`

İstek biçimleri:
- **Gemini:** `POST {base}/v1beta/models/{model}:generateContent`, başlık `x-goog-api-key: {key}` (anahtar URL'ye konmaz). Gövde: `{"contents":[{"parts":[{"text":prompt}]}],"generationConfig":{"responseMimeType":"application/json","temperature":0.3}}`. Yanıt: `candidates[0].content.parts[0].text`.
- **OpenAI uyumlu:** `POST {base}/chat/completions`, `Authorization: Bearer {key}` (anahtar boşsa başlık gönderilmez; Ollama için). Gövde: `{"model":model,"messages":[{"role":"user","content":prompt}],"response_format":{"type":"json_object"},"temperature":0.3}`. Yanıt: `choices[0].message.content`.
- Durum eşleme (ikisi için): 429 → `RateLimited`; 401/403 → `Auth`; diğer 2xx olmayanlar → `Http(code)`; bağlantı hatası → `Network`; beklenen alan yok → `BadResponse`. Zaman aşımı 60 sn.

- [ ] **Step 1: Write the failing tests** (her adaptör için):
  - `sends_expected_request_and_reads_text`: wiremock yol, başlık ve gövdedeki `responseMimeType` / `response_format` eşleşmesi → dönen metin `"{\"lines\":[]}"`.
  - `maps_429_to_rate_limited`, `maps_403_to_auth`, `maps_500_to_http`.
  - `openai_omits_auth_header_for_empty_key` (yalnız OpenAI).
- [ ] **Step 2: Run** `cargo test translate::` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: add Gemini and OpenAI-compatible engine adapters`

---

### Task 8: Motor zinciri (yedek, bölme, geri düşme)

**Files:**
- Create: `src/translate/chain.rs`
- Test: `src/translate/chain.rs` içinde; sahte `Engine` (senaryo kuyruğu) ile

**Interfaces:**
- Consumes: `Engine`, `EngineError` (Task 7); `BatchRequest`, `build_prompt`, `parse_reply`, `ProtocolError` (Task 6); `EngineConfig`, `EngineKind`, `ConfigError` (Task 4)
- Produces:
  - `pub struct Slot { pub engine: Arc<dyn Engine>, pub model: String, pub key: String }`
  - `pub struct Translated { pub text: String, pub translated: bool }`
  - `pub struct EngineChain` + `pub fn new(slots: Vec<Slot>) -> Self` + `pub fn from_config(engines: &[EngineConfig]) -> Result<Self, ConfigError>`
  - `pub async fn translate(&self, req: &BatchRequest) -> Vec<Translated>` (her zaman `req.lines.len()` eleman döner)

Davranış:
- Slot sırası: motorlar config sırasıyla; her motorda model sırasıyla; her modelde anahtar sırasıyla. Yani önce aynı modelin diğer anahtarı, sonra sıradaki model (v1 davranışı). OpenAI uyumlu motorda anahtar listesi boşsa tek boş anahtarlı slot oluşur.
- `RateLimited` / `Auth` → slot oturum boyunca ölü işaretlenir (`Mutex<Vec<bool>>`), sıradaki slota geçilir.
- `Network` / `Http` / `BadResponse` → sıradaki slot. Slot ölü sayılmaz.
- `CountMismatch` / `BadIds` / `InvalidJson` → aynı slotta en çok 2 yeniden deneme. Sonra parti ikiye bölünür, her yarı ayrı `translate` çağrısıyla çevrilir. İkinci yarının `context` değeri, ilk yarının kaynak satırlarıyla uzatılmış bağlamın son `req.context.len().max(1)` satırıdır. Tek satırlık parti de başarısızsa → o satır kaynak metinle `translated:false`.
- Canlı slot kalmadıysa → tüm satırlar kaynak metinle `translated:false`.

- [ ] **Step 1: Write the failing tests:**
  - `uses_next_key_then_next_model_on_rate_limit`: slotlar `(m1,k1)`, `(m1,k2)`, `(m2,k1)`; ilk ikisi 429 → çağrı sırası tam olarak `[(m1,k1),(m1,k2),(m2,k1)]`, sonuç çevrilmiş.
  - `dead_slot_is_skipped_on_next_batch`: 429 veren slot ikinci `translate` çağrısında hiç çağrılmaz.
  - `mismatch_splits_batch_and_keeps_alignment`: 4 satırlık partide motor 4'lük istekte hep 3 satır, 2'lik isteklerde doğru döner → sonuç 4 eleman, sıra korunmuş, hepsi `translated:true`, motor 3+2 = 5 çağrı almış (1 + 2 yeniden deneme + 2 yarı).
  - `single_line_failure_falls_back_to_source`: 1 satırda hep geçersiz JSON → `[Translated{text:<kaynak>, translated:false}]`.
  - `all_slots_rate_limited_falls_back_to_source`: tüm slotlar 429 → N eleman, hepsi kaynak, `translated:false`.
  - `from_config_orders_slots`: 2 modelli, 2 anahtarlı Gemini + anahtarsız openai_compat → 5 slot, beklenen sıra.
- [ ] **Step 2: Run** `cargo test translate::chain` → FAIL.
- [ ] **Step 3: Implement.** Bölme özyinelemeli: `Box::pin` ile async özyineleme.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: add engine chain with key/model fallback and batch splitting`

---

### Task 9: Önbellek

**Files:**
- Create: `src/cache.rs`
- Test: `src/cache.rs` içinde (tempdir)

**Interfaces:**
- Produces:
  - `pub struct Cache` + `pub fn new(root: PathBuf) -> Self` + `pub fn default_root() -> PathBuf` (`ProjectDirs` cache dizini)
  - `pub fn srt_path(&self, video_id: &str, lang: &str) -> PathBuf` → `<root>/<video_id>/<lang>.srt`
  - `pub fn is_complete(&self, video_id: &str, lang: &str) -> bool` (`<lang>.done` işaret dosyası var mı)
  - `pub fn mark_complete(&self, video_id: &str, lang: &str) -> std::io::Result<()>`
  - `pub fn list(&self) -> std::io::Result<Vec<CacheEntry>>`; `pub struct CacheEntry { pub video_id: String, pub complete_langs: Vec<String> }`
  - `pub fn clear(&self) -> std::io::Result<usize>` (silinen video sayısı)

- [ ] **Step 1: Write the failing tests:** `paths_are_per_video_and_lang`; `incomplete_until_marked`; `list_reports_only_complete_langs` (bir video `tr` tamam + `en.srt` yarım → `complete_langs == ["tr"]`); `clear_removes_all_and_counts`; `video_id_with_path_chars_is_rejected` (`"../x"` → `srt_path` panik değil, `is_complete` false; `video_id` yalnız `[A-Za-z0-9_-]` kabul edilir, değilse karakterler `_` ile değiştirilir).
- [ ] **Step 2: Run** `cargo test cache` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: add per-video subtitle cache with completion markers`

---

### Task 10: Kademeli çeviri hattı

**Files:**
- Create: `src/pipeline.rs`
- Test: `src/pipeline.rs` içinde; sahte `Engine` ile kurulan `EngineChain`

**Interfaces:**
- Consumes: `Cue` (Task 2), `Config` (Task 4), `BatchRequest`, `EngineChain`, `Translated` (Task 6, 8)
- Produces:
  - `pub struct PipelineOutput { pub cues: Vec<Cue>, pub untranslated: usize, pub stopped: bool }`
  - `pub async fn translate_cues<F>(source: &[Cue], chain: &EngineChain, cfg: &Config, on_batch: F) -> PipelineOutput where F: FnMut(&[Cue]) -> std::ops::ControlFlow<()>`

Davranış: İlk parti `cfg.first_batch_lines`, sonrakiler `cfg.batch_lines` satır. Her partinin bağlamı, önceki `cfg.context_lines` **kaynak** satırıdır. Çıktı cue'ları kaynakla aynı `start_ms`, `end_ms` ve `origin` değerlerini taşır. Her partiden sonra `on_batch(o ana kadarki tüm çıktı)` çağrılır. `Break` dönerse hemen durulur ve `stopped:true` olur.

- [ ] **Step 1: Write the failing tests:**
  - `batches_are_first_small_then_regular`: 50 cue, first=8, batch=30 → motor parti boyutları `[8, 30, 12]`; `on_batch` 3 kez çağrılır, uzunluklar `[8, 38, 50]`.
  - `context_is_previous_source_lines`: first=8, context_lines=5 → ikinci partinin isteğindeki `context` = kaynak indeksleri `3,4,5,6,7` metinleri (çeviri değil kaynak); ilk partinin `context`'i boş.
  - `timings_and_count_preserved`: çıktı uzunluğu = girdi; her i için zamanlar eşit.
  - `counts_untranslated`: motor ikinci partide tüm slotlarda 429 → `untranslated == 30`, o satırlar kaynak metinde.
  - `stops_when_callback_breaks`: ilk `on_batch` `Break` döner → motor yalnız 1 kez çağrılır, `stopped:true`, `cues.len()==8`.
- [ ] **Step 2: Run** `cargo test pipeline` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat: add progressive batched translation pipeline`

---

### Task 11: mpv IPC ve uçtan uca `run`

**Files:**
- Create: `src/player/mod.rs`, `src/player/mpv.rs`, `src/app.rs`
- Modify: `src/main.rs` (alt komutlar), `src/messages.rs`, `README.md`, `README-tr.md`
- Test: `src/player/mpv.rs` içinde (sahte Unix soket sunucusu), `src/app.rs` içinde (sahte bağımlılıklar), `tests/cli.rs`

**Interfaces:**
- Consumes: Task 2–10'un hepsi.
- Produces:
  - `pub fn command_json(args: &[&str], request_id: u64) -> String` → `{"command":[...],"request_id":n}\n`
  - `pub struct MpvIpc` + `pub async fn connect(socket: &Path) -> Result<MpvIpc, PlayerError>` + `pub async fn command(&mut self, args: &[&str]) -> Result<(), PlayerError>` (yanıttaki `"error":"success"` beklenir)
  - `pub struct Mpv { child: tokio::process::Child, ipc: MpvIpc }` + `pub async fn launch(media: &str, socket: &Path) -> Result<Mpv, PlayerError>` + `pub async fn add_sub(&mut self, path: &Path) -> Result<(), PlayerError>` (`sub-add <path> select`) + `pub async fn reload_sub(&mut self) -> Result<(), PlayerError>` (`sub-reload`)
  - `pub enum PlayerError { MpvMissing, Launch(String), Closed, Io(String), Unsupported }`. Bağlantı kopması / EOF / EPIPE → `Closed`. Windows'ta `connect` → `Unsupported` (`#[cfg(not(unix))]`).
  - `pub struct RunOptions { pub no_play: bool, pub from: Option<String>, pub to: Option<String> }`
  - `pub struct RunReport { pub video_id: String, pub lang: String, pub untranslated: usize, pub from_cache: bool, pub first_sub_after: Option<std::time::Duration> }`
  - `pub enum AppError { Config(ConfigError), Source(SourceError), NoCaptions, Player(PlayerError), Io(std::io::Error) }`
  - `pub async fn run(input: &str, opts: RunOptions, deps: &Deps) -> Result<RunReport, AppError>`. `Deps` test için enjekte edilir: `config_path`, `cache: Cache`, `info: Box<dyn Fn(&str) -> BoxFuture<Result<VideoInfo,SourceError>>>`, `fetch: Box<dyn Fn(&str) -> BoxFuture<Result<String,SourceError>>>`, `chain: Option<EngineChain>` (None → config'ten kurulur), `player` (aşağıda `SubPlayer` ile tanımlı). `BoxFuture` = `futures::future::BoxFuture`. `Deps::real()` gerçek fonksiyonları bağlar.

`run` akışı:
1. Config'i yükle, `with_langs(opts.from, opts.to)` uygula.
2. `info` al. Önbellekte `is_complete(id, target)` varsa → `from_cache:true`, oynat (veya `no_play`) ve dön.
3. `select_track` → `None` ise `NoCaptions`.
4. `Ready` → indir, SRT'ye çevirip yaz, tamamlandı işaretle, oynat.
5. `Translate` → önce `require_engine`. VTT'yi indir, `parse_vtt`; origin `Auto` ise `clean_auto` uygula. `!no_play` ise mpv'yi video URL'siyle başlat (soket: `$XDG_RUNTIME_DIR` veya geçici dizin altında `chevren-mpv-<pid>.sock`). Ardından `translate_cues` çalışır. Her partide `write_srt_atomic` çağrılır. İlk partide `add_sub` ve `first_sub_after` ölçümü, sonrakilerde `reload_sub` yapılır. Player hatası `Closed` ise `Break`.
6. `!stopped` ise `mark_complete`. `untranslated > 0` ise uyarı mesajı göster.

CLI: `chevren <INPUT> [--no-play] [--from <LANG>] [--to <LANG>]`, `chevren cache list`, `chevren cache clear`, `chevren config path`. Hatalar `messages.rs`'teki Türkçe metinle stderr'e yazılır, çıkış kodu 1. Bilgi satırları (`ilk altyazı: 4.2 sn`, `çevrilemeyen satır: N`) stderr'e gider.

- [ ] **Step 1: Write the failing tests:**
  - `command_json_shape`: `command_json(&["sub-add","/a b.srt","select"], 7)` → `{"command":["sub-add","/a b.srt","select"],"request_id":7}\n`.
  - `ipc_sends_commands_and_reads_success` (unix): tempdir'de `UnixListener` sahte mpv kur; gelen satırları kaydet ve `{"request_id":1,"error":"success"}` dön; `command` Ok döner.
  - `ipc_reports_closed_when_peer_goes_away` (unix): sunucu bağlantıyı kapatır → `Err(PlayerError::Closed)`.
  - `run_fails_cleanly_without_captions`: sahte `info` iz döndürmez → `Err(AppError::NoCaptions)`.
  - `run_no_play_translates_and_marks_complete`: sahte info (manual `en` izi) + sahte VTT (10 cue) + sahte motor zinciri → `tr.srt` 10 cue, zamanlar VTT ile aynı, `is_complete` true.
  - `run_ready_track_skips_translation`: `subtitles.tr` var → motor hiç çağrılmaz, `tr.srt` yazılır.
  - `second_run_is_served_from_cache`: aynı girdiyle ikinci `run` → `from_cache:true`, `info` dışında hiçbir bağımlılık çağrılmaz.
  - `partial_run_is_not_marked_complete`: `translate_cues` durdurulduğunda (sahte oyuncu ilk partide `Closed`) → `is_complete` false. Bunu test edebilmek için oyuncu da `Deps`'e enjekte edilir: `player: Box<dyn Fn(&str,&Path)->BoxFuture<Result<Box<dyn SubPlayer>,PlayerError>>>`, `trait SubPlayer { async fn add_sub(&mut self,&Path)->Result<(),PlayerError>; async fn reload_sub(&mut self)->Result<(),PlayerError>; }` ve `Mpv: SubPlayer`.
  - `run_without_engine_reports_no_engine`: sahte info (manual `en` izi), boş config, `chain: None` → `Err(AppError::Config(ConfigError::NoEngine))`; `messages.rs` karşılığı `chevren config path` ipucunu içerir.
  - `tests/cli.rs` → `cache_list_on_empty_cache_succeeds` (`XDG_CACHE_HOME` tempdir'e yönlendirilir) ve `invalid_input_fails_with_turkish_error` (`XDG_CONFIG_HOME` tempdir; `chevren --no-play nonexistent://x` → çıkış 1, stderr `chevren:` ile başlar, panik izi yok).
- [ ] **Step 2: Run** `cargo test` → FAIL.
- [ ] **Step 3: Implement** `player`, sonra `app`, sonra `main.rs` bağlaması.
- [ ] **Step 4: Run** `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` → PASS.
- [ ] **Step 5: README güncelle** (EN + TR). Kurulum: `cargo install --path .`; gereksinimler `yt-dlp`, `mpv`. Ayar: `chevren config path`; örnek Gemini ve Ollama `[[engines]]` blokları; Gemini ücretsiz katmanında metinlerin eğitimde kullanılabileceği uyarısı. Kullanım: dört komut ve `--from/--to` örneği (`--from tr --to en`). Sınırlama: "Altyazısız videolar için Whisper desteği bir sonraki sürümde".
- [ ] **Step 6: Commit** `feat: wire mpv playback and end-to-end run command`

---

### Task 12: Gerçek video ile doğrulama (elle, kanıtlı)

**Files:**
- Create: `tests/e2e_youtube.rs` (`#[ignore]`)
- Modify: gerekirse README "Bilinen sınırlamalar"

- [ ] **Step 1:** `tests/e2e_youtube.rs`: `#[ignore] #[tokio::test] async fn real_captioned_video_translates_aligned()`. Ortam değişkeni `CHEVREN_E2E_URL` verilmemişse test atlanır (erken `return`). Verilmişse gerçek `Deps::real()` ve kullanıcının config'i ile `--no-play` çalıştırılır. Kontroller: `tr.srt` cue sayısı = kaynak VTT'nin temizlenmiş cue sayısı; her cue'nun zamanları eşit; `untranslated` raporlanır.
- [ ] **Step 2: Run** (kullanıcının anahtarı config'te olmalı; yoksa dur ve kullanıcıdan iste): `CHEVREN_E2E_URL=<kanal altyazılı bir video> cargo test --test e2e_youtube -- --ignored --nocapture` → PASS. Çıktıyı kanıt olarak kaydet.
- [ ] **Step 3: Run** aynı şeyi yalnız otomatik altyazısı olan bir video ile ve `--from tr --to en` ile Türkçe bir video için de dene. Üç çıktıyı kaydet.
- [ ] **Step 4: Elle mpv denemesi:** `cargo run --release -- <url>`. stderr'deki `ilk altyazı: X sn` değeri ≤10 sn olmalı (spec §8.1; tavan). mpv'de altyazının görünüp yeni partilerle uzadığını ekran görüntüsüyle kanıtla. `hypruse` ekran görüntüsü veya `grim` kullanılabilir.
- [ ] **Step 5: Commit** `test: add ignored end-to-end check against a real captioned video`

---

## Plan 1 bitince

- Kullanıcıya: değişiklik farkı (`git diff v1-python..rewrite --stat` değil, `rewrite` dalının commit listesi), Task 12 kanıtları (3 test çıktısı + ekran görüntüsü + ilk altyazı süresi).
- Sonra Plan 2 (Whisper) yazılır. Bu plandaki `Origin::Whisper`, `SubPlayer` ve pipeline geri çağırma yapısı Plan 2'nin kullanacağı noktalardır.
