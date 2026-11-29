# chevren v2 — Plan 1c: Altyazı Standardı ve Görünüm Ayarları

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Plan 1 ve 1b kuralları geçerli.

**Neden (kullanıcı, 2026-11-29):** Uzun cümleler ekranda 3 satır / ~160 karakter kaplıyor, videoyu kapatıyor. "Film/dizi/belgesel çevirisindeki standart neyse ona göre düzen kur." Ayrıca YouTube'daki gibi görünüm ayarları (yazı tipi, boyut, renk, arka plan rengi ve opaklığı, kenar stili) ve **blur desteği** isteniyor; varsayılanlar küçültülmeli.

**Kaynak standart:** Netflix Timed Text Style Guide — General Requirements, Subtitle Timing Guidelines ve Turkish Timed Text Style Guide (partnerhelp.netflixstudios.com, 2026-11-29 okundu). BBC sayfası erişilemedi.

## Benimsenen kurallar (config'ten değiştirilebilir varsayılanlar)

| Kural | Varsayılan | Kaynak |
|---|---|---|
| Satır sayısı | en çok 2; sığıyorsa 1 | Netflix General + TR I.12 |
| Satır uzunluğu | 42 karakter | Netflix TR I.8 (ekrana 42 karakter sığacak font) |
| Okuma hızı | en çok 17 karakter/sn (yetişkin) | Netflix TR I.17 |
| Süre | en az 1000 ms, en çok 7000 ms | Netflix General (5/6 sn–7 sn); TR I.22 "1 sn'ye uzatma teşvik edilir" |
| Boşluk | ardışık altyazı arası < 500 ms ise boşluğu 0'a kapat (bitişik); Netflix'in 2 kare kuralından sapma: arka plan kutusu görünümünde boşluk kutuyu yanıp söndürür | Netflix Timing (chaining, gap 0) |
| Bölme | uzun cümle ardışık altyazılara bölünür, **üç nokta/tire yok** | Netflix TR I.5 |
| Satır kırma | noktalamadan sonra; bağlaçtan (ve, ama, fakat, çünkü, ya da, veya, ki…) önce; edat/son çekim edatından (için, gibi, kadar, diye, dek) sonra; isim–sıfat, ad–soyad, fiil–yardımcı fiil ayrılmaz; satırda tek kısa kelime kalmaz; piramit/dikdörtgen şekil tercih | Netflix General + TR I.12 |

Kırma sözcük listeleri dile göre ayrı tutulur (`tr`, `en`); bilinmeyen dilde yalnız noktalama + denge kuralı.

## Task 1: Yerleşim motoru (layout)

**Files:** `src/subtitle/layout.rs` (yeni), `src/subtitle/mod.rs`, `src/pipeline.rs`, `src/translate/protocol.rs`, `src/config.rs`, `src/messages.rs`, README.md, README-tr.md.

- `pub struct LayoutRules { max_lines, max_chars_per_line, max_cps, min_duration_ms, max_duration_ms, chain_gap_ms }` → config `[layout]` (varsayılanlar tablodaki gibi; `chain_gap_ms = 500`).
- `pub fn layout_group(text: &str, src: &[Cue], lang: &str, rules: &LayoutRules) -> Vec<Cue>`:
  1. Metin tek altyazıya sığıyorsa (≤ max_lines × max_chars_per_line, grup süresi ≤ max_duration_ms) tek cue.
  2. Değilse metni dil kurallarıyla en iyi kırma noktalarından **olayları** (event) böl: her olay ≤ 2 satıra sığmalı; parça sayısı en az olacak, parçalar dengeli olacak.
  3. Zaman: olay sınırları önce kaynak cue sınırlarına (konuşmanın gerçek zamanı) oturtulur — karakter oranına göre hesaplanan ideal noktaya en yakın kaynak sınırı seçilir; uygun sınır yoksa oransal zaman. Grup aralığının dışına çıkılmaz.
  4. Her olayın içinde satır kırma: dengeli iki satır, kırma kuralları; satır ≤ max_chars_per_line.
- `pub fn finalize_timing(cues: &mut [Cue], rules)`: min süre (sonraki cue'ya kadar boşluk varsa uzat, çakışma yok), max süre, boşluk zincirleme (< chain_gap_ms → bitişi = sonraki başlangıç, boşluk 0).
- Pipeline: her grup cue'su `layout_group`'tan geçer; `on_batch` ve SRT yerleşmiş cue'ları alır. **Satır kayması kuralı** korunur: olaylar grubun kaynak aralığının içinde, sıralı, örtüşmesiz.
- Prompt: girdi satırlarına `ms` (süre) eklenir; "altyazı dilinde kısa ve öz çevir; okuma hızı ~17 karakter/sn'yi aşmasın; anlam kaybı yok" kuralı. Satırlar için `\n` istenmez (kırmayı motor yapar).
- Okuma hızı aşılırsa (çeviri çok uzun) olay yine yerleştirilir; `CHEVREN_DEBUG` ile uyarı yazılır (sessiz kısaltma yok).
- Testler: kısa metin tek satır; 60 karakter iki dengeli satır; 160 karakter → ≥2 olay, her biri ≤2×42; bağlaçtan önce kırma (TR + EN); ad–soyad bölünmez; tek kelimelik satır yok; olay zamanları kaynak sınırlarına oturuyor ve grup aralığında; min/max süre ve zincirleme; e2e'de her cue ≤2 satır ve satır ≤42 (kırılamayan tek uzun kelime hariç).
- Commit: `feat: lay out subtitles per professional timing and line-break rules`

## Task 2: Görünüm ayarları (YouTube benzeri)

**Files:** `src/config.rs`, `src/player/mpv.rs`, `src/messages.rs`, README.md, README-tr.md.

- `[subtitle]` (Plan 1b alanlarının yerini alır, eski `style/back_color` okunmaya devam eder):
  - `font` (varsayılan `"sans-serif"`), `font_size` (varsayılan **30**; mpv'de 720p yüksekliğine göre ölçeklenir, ~%4), `text_color` `"#FFFFFF"`, `text_opacity` 1.0,
  - `background_color` `"#000000"`, `background_opacity` **0.75** (YouTube varsayılanı), `edge` `"none" | "outline" | "shadow"` (varsayılan `"none"` kutu varken), `box` true,
  - `position` `"bottom" | "top"`, `margin` (varsayılan 24), `blur` (0–20, varsayılan 0 = kapalı; Task 3).
- Renk + opaklık → mpv `#AARRGGBB`. Geçersiz değer → Türkçe açıklayıcı config hatası.
- mpv argümanları: `--sub-font`, `--sub-font-size`, `--sub-color`, `--sub-back-color`, `--sub-border-style`, `--sub-outline-size`, `--sub-shadow-offset`, `--sub-align-y`, `--sub-margin-y`.
- README'de ayar tablosu (EN + TR) + "gömülü altyazı varsa `position = "top"` dene" notu.
- Testler: varsayılanlar; renk/opaklık dönüşümü; her `edge` değeri için arg listesi; eski alanların geriye uyumu.
- Commit: `feat: add YouTube-style subtitle appearance settings`

## Task 3: Arka plan bulanıklığı (blur) — deneysel

mpv metnin arkasındaki videoyu doğrudan bulanıklaştıramaz. Yol: libplacebo GLSL kullanıcı gölgelendiricisi (`--glsl-shaders`, `vo=gpu-next`) altyazı bandını bulanıklaştırır; bandın konumu/yüksekliği ve açık/kapalı durumu **DYNAMIC** parametrelerle (`glsl-shader-opts`) chevren tarafından IPC'den, altyazı görünüp kaybolurken güncellenir.

- Önce **spike**: mpv 0.41 + gpu-next'te DYNAMIC parametrenin çalışırken değiştirilebildiğini kanıtla (küçük shader, IPC ile `change-list glsl-shader-opts set`). Olmazsa Task 3 durur, yerine "yumuşak kenarlı kutu" (`--sub-blur` yalnız kutu kenarını yumuşatır) sunulur ve kullanıcıya söylenir.
- Shader `assets/subblur.glsl` (ikiliye `include_str!` ile gömülü, çalışırken geçici dosyaya yazılır). Parametreler: `active`, `band_top`, `band_bottom` (0–1 oran), `radius`.
- chevren mpv'de `sub-text` özelliğini gözler (`observe_property`); metin boş değilken bandı satır sayısına göre ayarlar ve `active=1`, boşken `active=0`.
- `blur = 0` → shader hiç yüklenmez. gpu-next yoksa uyarı + blur kapalı.
- Testler: shader argümanı yalnız `blur > 0` iken; band hesaplama (satır sayısı, font boyutu, margin, position) saf fonksiyon testi; IPC gözlem olay ayrıştırma.
- Commit: `feat: blur the video behind subtitles (experimental)`

## Doğrulama

Her task: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`. Sonda gerçek video (gömülü altyazılı `RHUbOjmO7nw`): ekran görüntüsünde ≤2 satır, ≤42 karakter, küçük font, kutu; blur açık/kapalı iki görüntü; `ilk altyazı ≤10 sn`.
