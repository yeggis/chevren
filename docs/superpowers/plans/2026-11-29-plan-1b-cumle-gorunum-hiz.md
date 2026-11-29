# chevren v2 — Plan 1b: Cümle, Görünüm, Hız

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Plan 1'in Global Constraints'i aynen geçerli; aşağıdaki **değişen kural** hariç.

**Neden:** Plan 1 gerçek videoda çalıştı ama kullanıcı üç sorun gördü (2026-11-29):
1. Satır satır çeviri Türkçede cümleyi askıda bırakıyor (fiil sonda; otomatik altyazı parçaları cümle değil). v1'de de vardı. Kullanıcı "cümle grupla, grubun süresine yay" önerisini onayladı.
2. Videoya gömülü İngilizce altyazının üstüne gelen altyazımız okunmuyor. İstek: arkasında "sıvı cam" gibi bir zemin.
3. Ölçüm: `gemini-3.8-flash` tek kısa istekte 96–122 sn, `gemini-3.6-flash` 6–58 sn, `gemini-3.5-flash-lite` 0.5 sn. Düşünme (thinking) seviyesi ve zaman aşımı yönetilmezse ilk altyazı 10 sn tavanını aşar.

**Spec:** `docs/superpowers/specs/2026-11-29-chevren-v2-design.md` (§6.4, §6.7, §8). Değişen kural spec §6.7 "Satır kayması testi" maddesinin yeniden tanımıdır.

## Değişen kural (spec §6.7 yeniden tanımı)

Eski: "çeviri çıktısı satır sayısı ve zaman damgaları girdiyle birebir eşleşmeli."
Yeni: **Her kaynak cue tam olarak bir çıktı grubuna aittir; gruplar sıralı ve bitişiktir; grubun zamanı = ilk kaynak cue'nun `start_ms` → son kaynak cue'nun `end_ms`.** Kaynakta olmayan zaman üretilmez, hiçbir kaynak cue atlanmaz. Satır kayması = 0 bu tanımla ölçülür.

## Task 1: Cümle gruplu çeviri protokolü ve hattı

**Files:** `src/translate/protocol.rs`, `src/translate/chain.rs`, `src/pipeline.rs`, `src/app.rs` (gerekirse), testler aynı dosyalarda, `tests/e2e_youtube.rs`.

- Yanıt biçimi: `{"groups":[{"ids":[1,2],"text":"..."},...],"open_tail":false}`.
  - `ids`: 1 tabanlı, her grup bitişik artan, tüm gruplar birlikte `1..=N`'i tam bir kez kapsar. Grup en çok `max_group_lines` (config, varsayılan 4) satır.
  - `open_tail: true` = son grubun cümlesi partinin dışında sürüyor.
  - İhlal → `ProtocolError` (mevcut yeniden deneme/bölme yolu aynen çalışır). Tek satırlık parti her zaman tek grup.
- Prompt: satırlar konuşma parçasıdır; ardışık satırları **tam cümle** olacak şekilde grupla; her grup için hedef dilde doğal tek çeviri; grup içinde satır atlama/ekleme yok; son cümle partiden taşıyorsa `open_tail:true`.
- `EngineChain::translate` → `Vec<TranslatedGroup { first: usize, last: usize, text: String, translated: bool }>` (parti içi 0 tabanlı indeksler). Geri düşmede her satır kendi grubu, `translated:false`.
- Pipeline: `open_tail:true` ise (ve son parti değilse) son grubun satırları çıktıya yazılmaz, sonraki partinin başına eklenir (bağlam yine önceki kaynak satırlar). Son partide `open_tail` yok sayılır.
- Çıktı cue: grup başına bir cue, zaman = kapsadığı kaynak cue'ların aralığı, `origin` = ilk kaynak cue'nunki. `untranslated` = `translated:false` gruplardaki **kaynak satır** sayısı.
- `Ready` iz (çevirisiz) davranışı değişmez.
- Testler: grup kapsaması doğrulaması (eksik id, örtüşen id, bitişik olmayan grup, `max_group_lines` aşımı → hata); `open_tail` taşıması (taşınan satırlar sonraki istekte ilk satırlar; çıktı zamanları kaynak aralıklarıyla birebir); geri düşme; e2e: her kaynak cue tam bir gruba ait ve grup zamanları kaynak aralığıyla eşit.
- Commit: `feat: translate whole sentences by grouping caption lines`

## Task 2: Okunur altyazı zemini

**Files:** `src/config.rs`, `src/player/mpv.rs`, `src/messages.rs` (örnek config), README.md, README-tr.md.

- Config `[subtitle]` bölümü: `style = "box" | "outline"` (varsayılan `"box"`), `back_color` (varsayılan `"#C0101418"`, mpv `#AARRGGBB`), `font_size` (varsayılan 44), `margin_y` (varsayılan 40).
- `box` → mpv'ye `--sub-border-style=background-box --sub-back-color=<renk> --sub-font-size=<n> --sub-margin-y=<n> --sub-shadow-offset=0`; `outline` → yalnız font/margin. Yarı saydam koyu zemin gömülü altyazıyı bastırır; gerçek bulanık "cam" mpv'de yok (README'de bir cümleyle söylenir).
- `Mpv::launch` bu ayarları alır (imza: `launch(media, socket, &SubtitleStyle)`); `Deps.player` kapanışı config'i iletir.
- Testler: config varsayılanları ve ayrıştırma; mpv argüman listesini üreten saf fonksiyon (`mpv_args(...) -> Vec<String>`) için birim testi.
- Commit: `feat: draw subtitles on a translucent background box`

## Task 3: Hız — düşünme seviyesi, zaman aşımı, varsayılan zincir

**Files:** `src/config.rs`, `src/translate/gemini.rs`, `src/translate/engine.rs`, `src/translate/chain.rs`, `src/messages.rs`, README.md, README-tr.md.

- `EngineConfig.thinking: Option<String>` → Gemini gövdesine `generationConfig.thinkingConfig.thinkingLevel`. Yoksa alan gönderilmez. (Gemini 3.8 `minimal` kabul etmiyor; değer doğrulanmaz, API hatası `Http(400)` → sıradaki slot.)
- `EngineConfig.timeout_secs: Option<u64>` (varsayılan 20). Zaman aşımı `Network` → sıradaki slot (slot ölmez).
- Varsayılan örnek zincir: `["gemini-3.5-flash-lite", "gemini-3.6-flash"]`, `thinking = "low"`. README'de hız/kalite notu: ilk model hızlı, sonraki yedek.
- Testler: wiremock ile `thinkingConfig` gövdede var/yok; gecikmeli yanıt + kısa timeout → `Network`.
- Commit: `feat: make Gemini thinking level and request timeout configurable`

## Doğrulama

- Her task: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`.
- Sonda gerçek video: otomatik altyazılı İngilizce video ile mpv; `ilk altyazı ≤10 sn`, ekran görüntüsünde tam cümle + zemin; 3 e2e yeniden.
