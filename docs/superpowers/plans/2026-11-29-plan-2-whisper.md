# chevren v2 — Plan 2: Whisper ve İleriyi İşleme (TASLAK)

> **Durum:** Onaylandı (2026-11-29). Kullanıcı açık soruların kararını yöneticiye bıraktı; kararlar en altta.
> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Plan 1, 1b, 1c, 1d kuralları geçerli.

**Goal:** Altyazısı olmayan videoda Türkçe altyazı ≤30 sn'de başlar ve müdahalesiz izlemede hiç beklenmez; otomatik altyazılı videoda Whisper yetiştikçe otomatik altyazının yerini cümle sınırında, ekranda zıplama olmadan alır.

**Spec:** `docs/superpowers/specs/2026-11-29-chevren-v2-design.md` — §2 hedef 1–2 ve 6, §6.2, §6.3, §6.5 (GPU özellikleri), §6.7 (Whisper geçişi, GPU, satır kayması testi), §8.2.

**Plan 1 sonundaki durum (bu planın üstüne kurulduğu):** kaynak seçimi (`select_track`), cümle gruplu çeviri + Netflix kurallı yerleşim, cam kutu, mpv IPC (komut + `sub-text`/`osd-dimensions` gözlemcisi), önbellek (`<lang>.srt` + `.done`), `CHEVREN_DEBUG`. Ölçülen ilk altyazı: 3.9–10.6 sn (altyazılı videoda).

## Kararlar (taslakta önerilen — onayda düzeltilebilir)

| Konu | Öneri | Neden |
|---|---|---|
| Whisper bağlaması | `whisper-rs` (whisper.cpp), özellikler `vulkan` (varsayılan), `cuda`, CPU | spec §4, §6.5 |
| Sistem bağımlılıkları | derleme: `cmake`, `clang`, Vulkan başlıkları + `shaderc`/`glslc`; çalışma: `libvulkan`, `ffmpeg`, `yt-dlp` | whisper.cpp Vulkan derlemesi bunları ister; kurulumu kullanıcı onaylar (pkexec, kısmi güncelleme yok) |
| Varsayılan model | `large-v3-turbo` q5_0 (~550 MB, çok dilli, TR kaynak için de) | 8 GB VRAM'e sığar, kalite/hız dengesi; daha küçükleri ayarla |
| Model yeri | `ProjectDirs` veri dizini `models/`; indirme Hugging Face `ggerganov/whisper.cpp` deposundan, SHA-256 doğrulamalı, ilk kullanımda sorarak | elle uğraş yok (spec §8.5) |
| Ses | `yt-dlp -f bestaudio -g` → `ffmpeg -i <url> -f f32le -ac 1 -ar 16000 -` akışı; yerel dosya girdisi de (`chevren <dosya>`) | PO token sürtünmesi yok (spec §6.2) |
| Pencere | 30 sn pencere, ±3 sn komşu bağlam; her pencere yalnız kendi merkez aralığının segmentlerine sahip (örtüşmede tekrar yok) | Myna yaklaşımı (spec §6.3) |
| VAD | whisper.cpp yerleşik VAD varsa açık (sessiz bölümleri atla); yoksa kapalı | hız; halüsinasyon azaltır |
| Zamanlayıcı | iki kuyruk (Whisper GPU, çeviri ağ); öncelik = oynatma noktasından ileri mesafe; hedef öngörü 120 sn; ileri sarmada yeniden sıralama veri yapısında hazır, bağlama Task 8 | spec §6.3, §6.7 |
| Otomatik → Whisper | Whisper bir pencereyi bitirince o pencerenin ekrandaki satırdan **sonraki** kısmı Whisper cue'larıyla değişir; metin eşleştirme yok | spec §6.7 |
| Önbellek | `<lang>.srt` (oynatıcı için) + `<lang>.cues.json` (her cue'nun `origin`'i ve pencere durumu); `.done` yalnız tüm pencereler Whisper + çeviriden geçince (otomatik+Whisper durumunda) | spec §6.7 "kaynağı işaretlenir" |

## Görevler

### Task 1: Whisper bağlaması ve derleme özellikleri
- `Cargo.toml` özellikleri: `vulkan` (varsayılan), `cuda`, `cpu`; `src/asr/mod.rs` → `trait Transcriber { async fn transcribe(&self, pcm: &[f32], offset_ms: u64, lang: &str) -> Result<Vec<Segment>, AsrError> }`; `WhisperTranscriber` (whisper-rs).
- Sahte `Transcriber` testlerde; gerçek model testi `#[ignore]` (kısa bir WAV ile).
- CI: CPU özelliğiyle derleme + test; ayrı işte `vulkan` yalnız derleme (spec §6.7).
- Kabul: `cargo build --release` (vulkan) bu makinede; `#[ignore]` test gerçek modelle metin üretir.

### Task 2: Model yöneticisi
- `chevren model list | get <ad> | path`; katalog (tiny, base, small, medium, large-v3-turbo, q5_0 varyantları) ad → URL → SHA-256 → boyut.
- İndirme ilerleme çubuğu (stderr), yarım indirme `.part` + yeniden deneme, SHA uyuşmazsa sil.
- İlk Whisper ihtiyacında model yoksa Türkçe soru: "large-v3-turbo (~550 MB) indirilsin mi?".
- Testler: wiremock ile indirme, SHA doğrulama, `.part` devamı.

### Task 3: Ses kaynağı ve pencereleme
- `src/asr/audio.rs`: URL → `yt-dlp -g` → ffmpeg PCM akışı; yerel dosya → doğrudan ffmpeg. Akış okuyucu pencereleri üretir (`Window { index, start_ms, end_ms, pcm_with_context }`).
- Sahiplik kuralı: segmentin orta noktası pencerenin merkez aralığındaysa o pencereye ait.
- Testler: ffmpeg ile üretilen sinüs/ses dosyasıyla pencere sınırları; sahiplik ve tekrar yok.

### Task 4: Zamanlayıcı
- `src/schedule.rs`: pencere iş kuyrukları; öncelik = `start_ms - playhead_ms` (negatifler sonda; ekranda olan önce); öngörü dolunca bekle.
- `playhead` mpv `time-pos` gözleminden (mevcut gözlemci altyapısı); `--no-play` modunda baştan sona sıralı.
- `reprioritize(new_playhead)` fonksiyonu ve testi (bağlama Task 8).
- Testler: sıralama, öngörü sınırı, yeniden sıralama, iptal.

### Task 5: Kaynak birleştirme ve önbellek biçimi
- Akış kararı: kanal altyazısı → Plan 1 yolu (Whisper yok); otomatik altyazı → hemen otomatikten başla + arkada Whisper; hiç altyazı yok → yalnız Whisper (artık `NoCaptions` hatası yerine bu yol; Whisper kapalıysa eski mesaj).
- Değiştirme kuralı (spec §6.7) saf fonksiyon: `merge(current: &[Cue], whisper: &[Cue], window, now_ms) -> Vec<Cue>`; ekrandaki cue korunur, sonrası değişir; satır kayması kuralı (Plan 1b tanımı) korunur.
- `<lang>.cues.json` yaz/oku (atomik); `.done` kuralı yukarıdaki gibi.
- Testler: üç kaynak durumu; ekrandaki cue korunur; sınırda zıplama yok; JSON gidiş-dönüş.

### Task 6: Hat entegrasyonu
- Whisper segmentleri → `Cue { origin: Whisper }` → mevcut cümle gruplu çeviri + yerleşim → birleştirme → atomik SRT + `sub-reload`.
- Whisper ve çeviri eşzamanlı (GPU ve ağ ayrı); bir pencerenin çevirisi önceki pencerenin son kaynak satırlarını bağlam alır.
- Mevcut `on_batch`/`SubPlayer` arayüzü korunur.
- Testler: sahte `Transcriber` + sahte motor ile uçtan uca; ilk pencere hızlı yolu; mpv kapanınca durma ve `.done` yazılmaması.

### Task 7: Ölçüm, belgeler, e2e
- `tests/e2e_whisper.rs` (`#[ignore]`): altyazısız bir video; ilk satır süresi; tüm cue'lar ≤2 satır, ≤42 karakter; satır kayması kuralı.
- Bu makinede Vulkan ve CUDA karşılaştırması (ilk satır süresi, gerçek zaman oranı); 30 sn'yi Vulkan tutturamıyorsa README'de `--features cuda` önerisi (spec §6.7).
- Altın SRT testi (spec §6.7): bilinen bir videonun altın SRT'si ile otomatik test.
- README (EN + TR): Whisper, model indirme, sistem bağımlılıkları, GPU özellikleri.
- Kabul (spec §8.2): altyazısız videoda ilk Türkçe satır ≤30 sn; müdahalesiz izlemede `sub-text` boş kalan an yok (öngörü yetişiyor) — Plan 1c'deki 50 ms örnekleme yöntemiyle ölçülür.

### Task 8 (isteğe bağlı, spec hedef 6): İleri sarmada yeniden sıralama
- mpv `seek` olayı → `reprioritize`; atlanan yerin penceresi kuyruğun başına; yarım pencere bitmeden "tamamlandı" sayılmaz.

## Riskler ve açık sorular (kullanıcıya)

1. **Sistem paketleri:** `cmake`, `clang`, `vulkan-headers`, `shaderc` kurulumu gerekecek (pkexec + tam güncelleme). Onay?
2. **Model indirme:** ~550 MB; varsayılan `large-v3-turbo` uygun mu, yoksa ilk sürümde daha küçük (`small`, ~190 MB) mı?
3. **GPU paylaşımı:** cam kutu gölgelendiricisi + mpv gpu-next + Whisper aynı GPU'da; 8 GB'ta sorun beklenmiyor ama Task 7'de VRAM ölçülecek.
4. **YouTube ses akışı:** yt-dlp `-g` URL'leri birkaç saatte süresi dolar; uzun videoda akış kopabilir → yeniden URL alıp kaldığı yerden devam (Task 3'e ek iş).
5. **Halüsinasyon:** Whisper sessiz/müzikli bölümlerde uydurabilir ("Thanks for watching"); VAD + bilinen kalıp filtresi Task 3/6'da.

## Kararlar (2026-11-29, yönetici; kullanıcı yetkisiyle)

1. **Sistem paketleri:** Makinede `cmake`, `shaderc`, `glslang`, `vulkan-icd-loader` ve **CUDA 13.4** kurulu; `clang` ve `vulkan-headers` yok. Kurulum parola ister (pkexec), otonom yapılamaz. Karar: Cargo varsayılan özelliği **CPU** (her yerde `cargo test` derlensin); bu makinede çalışan derleme `--features cuda`; `vulkan` özelliği kodda ve CI derleme işinde durur, yerelde `vulkan-headers` kurulunca denenir. whisper-rs bağlamaları için libclang gerekiyorsa önce hazır (pregenerated) bağlamalar denenir. Spec §6.5'teki "vulkan varsayılan" dağıtım paketleri için geçerli kalır (Plan 3).
2. **Model:** Varsayılan `large-v3-turbo` q5_0 (çeviri kalitesi öncelikli, spec §2.3; 8 GB VRAM'e sığar). İlk denemede ölçülür; ilk satır 30 sn'yi geçerse varsayılan `small`'a iner ve README'de yazılır.
3. **GPU paylaşımı:** Task 7'de `nvidia-smi` ile tepe VRAM ölçülür; 7 GB'ı geçerse gölgelendirici blur yarıçapı ve model boyutu için uyarı.
4. **YouTube ses URL süresi:** ffmpeg akışı koparsa `yt-dlp -g` yeniden çağrılır ve `-ss <son_ms>` ile kaldığı yerden devam edilir (Task 3).
5. **Halüsinasyon:** whisper.cpp VAD (varsa) + bilinen kalıp filtresi ("thanks for watching", "altyazı …", tekrar eden aynı satır) + `no_speech` eşiği (Task 3/6).
