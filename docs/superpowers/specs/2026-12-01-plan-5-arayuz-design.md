# chevren v2 — Plan 5: Arayüz (GUI) tasarımı

Tarih: 2026-12-01. Durum: kullanıcı onayı bekliyor.
Ekler (yetki sırası: bu belge > taslak > notlar):
- Görsel taslak: `assets/2026-12-01-gui-mockup.html` (r2, renksiz; tarayıcıda aç).
- Tasarımcı notları: `assets/2026-12-01-gui-design-notes.md` (tur 3; amber ve "motor" terimi artık geçersiz).
- Eleştiri ve r2 değişiklikleri: `assets/2026-12-01-gui-critique.md`.
Çelişkide: bu belge, sonra eleştiri (r2), sonra tasarımcı notları.

## 1. Amaç ve neden

chevren'in amacı değişmedi: İngilizce videoya denk gelen kullanıcı "bunu takip edemem" deyip vazgeçmesin. Bugün chevren bir komut satırı aracı; ayarları ve senaryoları denemek (aynı video, farklı model ya da görünüm) terminal ve dosya düzenleme gerektiriyor. Kullanıcı bunu istemiyor.

Arayüz **chevren'in kendisidir**, ayarlar penceresi değil. Video uygulamanın penceresinde oynar. İki başlı düzen (ayar penceresi + ayrı mpv) istenmiyor. Harici mpv yalnız seçenek olarak kalır. Motor zaten hazır, arayüz onun işlevlerini giydirir (Rclone Manager benzetmesi kullanıcının).

Ürün ölçütü: tek geliştiricinin aracı değil, insanların vazgeçemeyeceği sakin, güven veren bir ürün. Altyazı kahramandır. Bekleme dürüst ve sakin görünür, bozuk görünmez.

## 2. Hedefler, hedef dışı, karşı hedefler

**Hedefler (Plan 5a, bu planın kapsamı):**
1. `chevren` (bağımsız argümansız) ve `chevren gui` pencereyi açar. `chevren <URL>` ve `chevren://` bağlantıları açık pencereye gider (tek örnek, Linux).
2. Başlatıcı: bağlantı alanı, son izlenenler (küçük resim, başlık, kaldığın yer, istisna durumları), ilk açılış (bağlantı kurulumu).
3. Gömülü oynatıcı: video pencerenin tamamı; altyazı mpv'de; krom (ilerleme + çevrilmiş aralıklar, oynat, ses, süre, model kutusu, `Aa` kutusu, tam ekran, Durdur) egui'de ve kendiliğinden gizlenir.
4. Oynarken model ve dil yönü seçip **yeniden çevir** (bugünkü `--refresh` anlamı, eski çeviri `.prev` olarak kalır; "önceki çeviriye dön" = `cache restore`).
5. Durumlar: bekleme satırı (geçen süre), kota (dakikalık/günlük), hata, yerel model ulaşılamıyor, Whisper modeli yok (indir), libmpv yok (harici mpv'ye düşüldü), gelen bağlantı kartı.
6. Ayarlar: bağlantılar (Gemini anahtarı yapıştır + Dene; Ollama'yı bul, modelleri listele), model sırası (↑/↓), kalite puanları ("ölçüm" etiketiyle yalnız burada), konuşma tanıma modeli (indir/sil, ilerleme), önbellek (boyut, klasörü aç, temizle onaylı), pano izleyici (varsayılan kapalı), harici mpv'de aç, varsayılan dil yönü, tema, hareketi azalt.
7. Kullanıcı tüm seçenekleri arayüzden deneyebilir. CI yeşil.

**Plan 5b'ye kalan (bu planda yok):** model başına önbellek ve A/B karşılaştırma (`B`, `Shift+B`, ad etiketi), "Buradan ~3 dk dene" ve "Deneme hazır → hangisi kalsın" şeridi, orijinal satır (`O`), dar pencerede altyazı + kromun siyah boşluğa inmesi, açık tema cilası, AccessKit, `?` kısayol sayfası.

**Hedef dışı:** Windows'ta oynatma (bugün de yok: `player/mpv/unsupported.rs`; Windows'ta arayüz başlatıcı + ayarlar olarak derlenir ve çalışır, "İzle" `messages`'taki "bu sistemde oynatma henüz yok" metnini gösterir), glass görünümünün arayüzde sunulması (deneysel kalır, yalnız config ile), kota grafikleri, tarayıcı düğmesi kurulum sihirbazı, dışa aktarma akışı.

**Karşı hedefler (teknik olarak çalışsa da başarısızlık):**
- Herhangi bir kutu, şerit ya da ipucu altyazı bandının üstüne biner.
- Video küçültülür ya da kırpılır, panel yer kaplar.
- Arayüz amber/sarı-turuncu, mor/mavi degrade, parıltı, emoji süsü, uydurma sayı içerir (AI slop).
- Bekleme dönen simge ya da sahte geri sayımla anlatılır. "Konuşma yok" ile "henüz çevrilmedi" karışır.
- Gelen bağlantı oynayan videoyu kendiliğinden değiştirir.
- `config.toml` program tarafından yeniden yazılır.

## 3. Kısıtlar

`AGENTS.md` Global Constraints aynen geçerli. Özellikle: dil kodları gömülmez; kullanıcıya görünen metinler Türkçe ve `src/messages.rs` (ya da arayüz için `src/gui/text.rs`, aynı kural: sabitler tek yerde); Python/Node yok; Windows derlemesi kırılmaz (platforma özgü kod modül düzeyinde `#[cfg]`); satır kayması = 0; README.md + README-tr.md her kullanıcıya görünen özellikle aynı commit'te; her görev sonunda fmt + clippy (+ `--features cuda`) + test yeşil.

Ek: Hyprland/Wayland'de mpv `--wid` çalışmaz. 8 GB ekran kartında Whisper ile yerel gemma4 birlikte sığmaz.

## 4. Yaklaşımlar

| Yol | Artı | Eksi |
|---|---|---|
| **A. egui/eframe (glow) + libmpv render API (seçilen)** | glow ham OpenGL verir; libmpv FBO'yu aynı yüzeye çizmek kısa ve bilinen yol. Wayland + Windows aynı kod. Anlık mod canlı kaydırıcı ve kutular için rahat. | Görsel cila elle (tema katmanı); arka plan bulanıklığı yok; OpenType özelliği yok. |
| B. iced | Düzenli mimari | wgpu odaklı; GL birlikte çalışma sancılı |
| C. gtk4-rs (Celluloid yolu) | GtkGLArea hazır | Windows paketleme zahmetli, Rust'ta ağır |
| D. Slint | Şık bileşenler | Özel FBO yükü, lisans |

Kullanıcı yolu teknik karara bıraktı; A'yı iki bağımsız inceleme (Gemini 4 Neon, Opus) de önerdi.

**Gömme yöntemi (seçilen):** libmpv çalışma anında `libloading` ile açılır (Linux `libmpv.so.2`, Windows `libmpv-2.dll`/`mpv-2.dll`). Derleme libmpv'ye bağlanmaz, böylece Windows ve CI kırılmaz. Bulunamazsa (Linux) harici mpv'ye düşülür ve tek satırla söylenir.

**Motorla bağlantı (kilit karar, değişikliği küçültür):** gömülü libmpv'ye bugünkü `mpv_args_at` seçenekleri `mpv_set_option_string` ile verilir, `input-ipc-server` dahil. Böylece motordaki IPC kodu (`MpvIpc::connect`, gözlemciler, altyazı ekleme, kutu komutları, playhead) **değişmeden** gömülü mpv ile konuşur. `Deps.player` kapanışının yerine arayüzün verdiği bir kapanış geçer: "gömülü oynatıcıda bu medyayı bu seçeneklerle aç, soket hazır olunca bağlan". `Mpv` yapısındaki `child` süreci isteğe bağlı olur (gömülüde süreç yok). Kapanma: arayüz `stop`/`quit` ile.

## 5. Mimari

```
 chevren (tek ikili, feature "gui" varsayılan açık)
 ├─ argümansız / `gui`  → GUI süreci
 │    ├─ UI iş parçacığı: eframe (glow)  ── çizer ──▶ libmpv render context (FBO → egui yüzeyi)
 │    ├─ tokio çalışma zamanı (arka iş parçacığı): app::run_until(...)  ◀── komutlar (aç, durdur, yeniden çevir)
 │    │        │  IPC soketi (input-ipc-server)          ──▶ olaylar (RunEvent: aşama, kota, hata, çevrilen aralıklar)
 │    │        └──────────────▶ gömülü libmpv ◀────────────┘
 │    └─ tek örnek dinleyici (Linux: kullanıcı başına unix soketi) ◀── `chevren <URL>`, chevren:// , pano
 └─ diğer alt komutlar (cache, usage, model, watch…) aynen
```

- **Olay kanalı (motor değişikliği):** `RunOptions`'a isteğe bağlı `events: Option<mpsc::UnboundedSender<RunEvent>>`. `RunEvent` en az: `Stage { text_key, since }` (hazırlanıyor, YouTube altyazısı alınıyor, konuşma tanıma…), `FirstSub`, `Translated { ranges }` (çevrilmiş zaman aralıkları), `RateLimited { model, wait_secs }`, `DailyQuotaHit { model, resets_at, next_model }`, `EngineUnreachable { model }`, `WhisperMissing { size_bytes }`, `Error { message }`, `Finished(RunReport)`. CLI bu kanalı vermez, davranışı değişmez. Metinler `messages.rs`'te.
- **Model seçimi:** `RunOptions.pin_model: Option<String>` zinciri o modelden başlatır (kalanlar geri düşüş olarak kalır). Dil yönü zaten `from/to`.
- **Durdur:** `run_until` `stop` geleceği zaten var; arayüz bir `CancelToken`/oneshot verir. Çevrilen kısım saklanır (bugünkü davranış: `.done` yazılmaz, sonraki açılış kaldığı yerden).
- **Ayar deposu (kullanıcı kararı):** arayüzün kendi dosyası `app.toml`, `config.toml`'un yanında, izinler 0600 (Unix; Windows'ta kullanıcı profili yeterli), atomik yazım. İçerik: `[[engines]]` (anahtarlar dahil), tercihler (pano izleyici, harici mpv, tema, hareketi azalt, varsayılan yön). **Yükleme kuralı:** `app.toml`'da `engines` varsa geçerli olan odur, `config.toml`'un `engines`'i yok sayılır. Yoksa `config.toml`'unki kullanılır. Ayarlar'da `config.toml` motorları varsa "Uygulamaya taşı" düğmesi kopyalar (config.toml'a dokunmaz) ve hangi dosyanın geçerli olduğunu bir satırla söyler. CLI de aynı yükleme kuralını kullanır (tek doğruluk kuralı).
- **Altyazı görünümü:** boyut/yükseklik bugünkü `subtitle-overrides.toml`'a yazılır (zaten "ileride arayüz de yazar" diye tasarlanmış); kutu koyuluğu bu dosyaya yeni alan olarak eklenir. Canlı uygulama IPC ile.
- **Son izlenenler:** `cache.listing()` + `Meta`; `Meta`'ya `position_secs` (kaldığın yer, oynatma sırasında ~10 sn'de bir ve kapanışta) ve `thumbnail` (video açılırken YouTube'dan bir kez indirilen küçük resim, video klasöründe `thumb.jpg`; kullanıcı kararı: indir) eklenir. Eski `Meta` dosyaları alan yoksa sorunsuz okunur.
- **Tek örnek (Linux):** `$XDG_RUNTIME_DIR/chevren/gui.sock`. GUI açıkken `chevren <URL>` ve `chevren://` adresi sokete yazar ve çıkar; GUI kapalıyken `chevren://` GUI'yi açar (masaüstü dosyası güncellenir), `chevren <URL>` terminalde bugünkü gibi çalışır. Bağlantı girdisi aynı doğrulamadan geçer (`link.rs`). Windows: tek örnek yok (hedef dışı).
- **Kota bilgisi:** `usage` modülü kitaplık olarak çağrılır (`--json` ile aynı veri), alt süreç değil.
- **Bağlantı testi ("Dene"):** Gemini: tek ucuz istek (model listesi ya da 1 satırlık çeviri; hangisi kota yemiyorsa o — uygulayıcı belgeyle doğrular). Ollama: `GET /api/tags` (localhost:11434 açılışta yoklanır).

## 6. Tasarım sistemi (özet; ayrıntı taslakta)

- **Renk: renksiz (kullanıcı kararı A).** Vurgu = yazı rengi. Koyu: `bg #0E0E0F`, `surface #141416`, `raised #1F1F22` (%96 opak), `line #2A2A2E`, `text #EDEBE7`, `text-2 #A3A19C`, `text-3 #8A8883` (yalnız ipucu/devre dışı, 4,6:1), `danger #E06A5C` (tek renk, yalnız gerçek hata). Hover `#1E1E21`. Sorunsuz durum sessizdir: yeşil "çalışıyor" noktası yok. Durumlar biçimle: oynatılan 4 px dolu; çevrilmiş 2 px düz (beyaz %60); çevriliyor 2 px kesikli. Açık tema yalnız başlatıcı/ayarlar için token karşılıkları taslakta; cila 5b.
- **Yazı:** Inter 4 (OFL), statik 400/500/600, uygulamaya gömülü (`include_bytes!`, lisans dosyasıyla). En küçük boyut 13 px (egui yazıyı ipucusuz çizer, küçük gri yazı bulanıklaşır). Ölçek: başlık 22/28·600, bölüm 15/20·600, gövde 14/20·400, etiket 13/18·500. Sayaçta rakamlar sabit genişlikli hücrelere tek tek yerleştirilir (OpenType `tnum` yok, ayrı font kopyası da yok). Büyük harf yalnız kısaltmada.
- **Altyazı:** Inter SemiBold, mpv/libass çizer, font `sub-fonts-dir` ile uygulamanın verdiği klasörden; boyut **görüntü** yüksekliğinin %4,2'si; düz kutu siyah %70; yazı `#F4F2ED`; bekleme yazısı `#D8D4CC`, 500. En çok 2 satır, kare genişliğinin %80'i. Bekleme satırı mümkünse mpv `osd-overlay` (ASS) ile altyazıyla aynı geometride çizilir.
- **Altyazı bandı kuralı:** o anki iki satırlık alan + 12 px hesaplanır (`band_fractions` zaten var). Açılır kutuların alt kenarı bandın 12 px üstünde biter. Kutu sığmazsa içi kayar. Krom açılınca altyazı kalkışı, o anki satır bitince sıçrayarak olur (kayma animasyonu yok).
- **Ölçü:** aralık 4·8·12·16·24·32·48; satır 64, düğme 32; köşe 4/6/10/12. Derinlik: opak yüzey + 1 px `rgba(255,255,255,.07)` kenar + tek gölge (y 8, 24, siyah %45). Kontrol çubuğu arkasında alttan 140 px siyah %70→0 geçiş.
- **Simge:** Phosphor Regular (`egui-phosphor`), tek set.
- **Hareket:** krom görünme 140 ms, kaybolma 220 ms (ease-out); açılır kutu 120 ms saydamlık + 4 px; şerit 180 ms. Altyazı metni, sayılar, ilerleme çizgisi hareket etmez. "Hareketi azalt" tümünü 0 yapar.
- **Terimler (sözlük):** *model* (Flash-Lite, Gemma 4), *bağlantı* (Gemini anahtarı, Ollama), *çevrilen metin* kaynağı (YouTube altyazısı / otomatik altyazı / konuşma tanıma), *çeviri* (çıktı). "Motor" arayüzde geçmez.

## 7. Ekranlar ve davranış (5a)

- **İlk açılış (geçerli bağlantı yok):** "Çeviri için bir yol seç." Bulut (Gemini anahtarı + Dene) ya da Bu bilgisayarda (Ollama bulundu/bulunamadı + modeller). "Şimdilik geç": insan yazımı Türkçe altyazılı videolar yine açılır.
- **Başlatıcı:** bağlantı alanı açılışta odaklı; Enter/İzle. Panoda YouTube bağlantısı varsa altta tek satır öneri. Sağ üst: geçerli model + bugünkü kalan istek (sessiz yazı). Son izlenenler: 96×54 küçük resim, başlık, kanal · süre, kaldığın yer çizgisi, yalnız istisna durumu ("%40 · durdu", "YouTube altyazısı"). `⋯` (üzerine gelince): önceki çeviriye dön, yeniden çevir, konuşma tanımayla yeniden yaz, önbellekten sil, klasörü aç. Boş: "Henüz video yok. Bir bağlantı yapıştır ya da YouTube'daki TR düğmesine bas." Bağlantı sorunları (kaldırılmış, üyelere özel, canlı yayın, oynatma listesi) alanın altında tek satır.
- **Oynatıcı:** boşta yalnız video + altyazı; fare 2 sn durunca imleç ve krom gizlenir. Krom: üstte geri + başlık; altta ilerleme + çevrilmiş aralık hattı, oynat, ses, `4:12 / 11:05`, sağda model düğmesi (`Flash-Lite ⌄`), `Aa`, tam ekran; çeviri sürüyorsa "Çevriliyor · %58 · Durdur". Video tamponlanması (ortada) ile çeviri beklemesi (altyazı yerinde) ayrı gösterilir. Çevrilmemiş yere atlanınca: "Bu kısım öne alındı · çevriliyor".
- **Model kutusu:** modeller radyo satırı (ad, Bulut/Bu bilgisayarda, bugünkü kalan ya da "ilk satır ~45 sn"), dil yönü, birincil "Bu modelle yeniden çevir · ~N istek" (bedel yazılır), "Önceki çeviriye dön" (`.prev` varsa).
- **Aa kutusu:** Boyut, Yükseklik, Kutu (Yok / Hafif / Koyu); gerçek videoda anında; o an altyazı yoksa önizleme satırı; sürüklerken kutu %40 saydam.
- **Şeritler (tek sütun, sağ üst; krom açıksa onun altında, üst üste binmez):** günlük kota "Flash-Lite'ın bugünkü hakkı bitti, 11.00'de yenilenir. Gemma 4 ile sürüyor." [Durdur] [Kapat] (yenilenme saati veriden, Pasifik gece yarısı); hata `danger` nokta + kısa cümle + [Günlüğü kopyala]; yerel model ulaşılamıyor + [Yeniden dene]; Whisper yok "Bu videoda altyazı yok. Konuşmayı yazıya dökmek için 574 MB'lık model gerekiyor." [İndir] + ilerleme; libmpv yok → "Video ayrı pencerede açıldı."
- **Gelen bağlantı:** kart "Yeni video: *başlık*" [Şimdi aç] [Sonra izle]; 12 sn sonra kendiliğinden listeye düşer; aynı videoysa "Bu video zaten açık" 1,4 sn.
- **Pencere kapanırken çeviri sürüyorsa:** sormadan durur; sonraki açılışta "%40 · durdu".
- **Klavye (5a):** Boşluk/K oynat · ←/→ 5 sn · J/L 10 sn · ↑/↓ ses · M sessiz · F tam ekran · C altyazı aç/kapa · `+`/`−` (metin olayından; Türkçe Q'da Shift+4 dahil) ve Ctrl+=/Ctrl+- boyut · Shift+↑/↓ yükseklik · Esc bir katman geri · Ctrl+V başlatıcıda aç · Ctrl+, ayarlar. Metin alanı odaklı değilse tuşlar oynatıcınındır; oynatıcıdaki düğmeler odak almaz (Boşluk'u yutmasın).
- **Gömülü mpv yalıtımı:** `config=no` (kullanıcının mpv.conf ve betikleri, uosc dahil, yüklenmez), `osc=no`, `input-default-bindings=no`, `input-vo-keyboard=no`. Betikler yalnız harici mpv seçeneğinde.
- **VRAM:** yerel model + konuşma tanıma birlikte gerekiyorsa bekleme satırı bunu söyler; sıralama motor işidir ve 5a'da yeni zamanlama yazılmaz (yalnız uyarı).

## 8. Metinler (ilk set; tamamı `messages.rs`/`gui/text.rs`)

| Durum | Metin |
|---|---|
| Boş liste | Henüz video yok. Bir bağlantı yapıştır ya da YouTube'daki TR düğmesine bas. |
| Hazırlanıyor | Gemma 4 hazırlanıyor · 12 sn |
| İlk kez yerel | İlk satır genelde 45 sn sürer. Sonrası daha hızlı. |
| Geride | Çeviri geliyor |
| Durduruldu | Çeviri durdu. Çevrilen kısım saklandı. |
| Dakikalık sınır | Kısa bir bekleme · 20 sn |
| Günlük hak | Flash-Lite'ın bugünkü hakkı bitti, 11.00'de yenilenir. |
| Anahtar iyi | Anahtar çalışıyor. |
| Anahtar kötü | Bu anahtar kabul edilmedi. Kopyalarken eksik kalmış olabilir. |
| libmpv yok | Video ayrı pencerede açıldı. |

## 9. Uygulayıcıya bırakılanlar

- egui/eframe/egui-phosphor/libloading sürümleri (MSRV 1.85 ile uyumlu en yeni), libmpv FFI'nın en küçük yüzeyi (create, set_option_string, initialize, command, render context OpenGL create/render/update callback, terminate).
- Render güncelleme geri çağrısının egui'yi uyandırması (`ctx.request_repaint` iş parçacığı güvenli).
- Inter statik TTF'lerin depoya eklenmesi: kaynak rsms/inter resmi sürümü (indirme kullanıcı onayıyla), `assets/fonts/` + `OFL.txt`.
- Testler: olay kanalı, `app.toml` yükleme kuralı ve 0600, Meta geriye uyum, tek örnek bağlantı doğrulaması, altyazı bandı geometrisi (saf işlev) birim testleri. Pencere ve libmpv gerçek denemesi elle/imleçle; ekran görüntüsü kanıtı.
- Windows CI'da `gui` özelliği derlenir (libmpv çalışma anında, derlemede gerekmez).

## 10. Kararlar kaydı

| Karar | Kimin |
|---|---|
| Arayüz uygulamanın kendisi, video içeride, harici mpv seçenek | Kullanıcı |
| Video hep tam pencere, hiçbir şey küçültmez | Kullanıcı |
| Renksiz arayüz, amber yok | Kullanıcı |
| Anahtarlar ayrı 0600 dosyada; ikisi varsa uygulamanınki geçerli | Kullanıcı |
| Küçük resimler indirilir | Kullanıcı |
| Kalite puanları yalnız Ayarlar'da | Kullanıcı |
| egui + çalışma anında libmpv + input-ipc-server ile motor bağlantısı | Claude (iki inceleme destekli) |
| Plan 5a / 5b bölünmesi | Claude |
| Dosya adı `app.toml`, olay kanalı biçimi, tek örnek soketi | Claude |

## 11. Netleştirmeler (uygulayıcı okumasından sonra, Claude kararları)

1. **Gömülü mpv seçenekleri:** `mpv_args_at` ikiye ayrılır: ortak altyazı/kutu seçenekleri (saf işlev, testli) + harici sürece özgü olanlar (`force-window`, `vo=gpu-next`, `glsl-shaders`). Gömülüde `vo=libmpv`, `input-ipc-server`, §7 yalıtım seçenekleri ve ortak liste verilir. Gömülüde kutu her zaman yerel (`flat`); config `glass` derse yerel kutuya düşer (CHEVREN_DEBUG notu).
2. **Çevrilmiş aralıklar ve yüzde:** kaynak `flow::Publisher`. Her `publish()` sonunda, olay kanalı verilmişse, `cues_snapshot`'tan çevrilmiş cue zaman aralıkları (bitişikler birleştirilmiş) ve `çevrilmiş / bilinen toplam` gönderilir. Pipeline'a dokunulmaz; Publisher'a isteğe bağlı gönderici eklenir.
3. **`app.toml` kuralı `Config::load` içinde** uygulanır (yanındaki `app.toml` okunur, `engines` varsa değiştirilir). CLI ve arayüz aynı yolu kullanır. `config.toml` yalnız okunur. `pin_model`: `EngineChain` sabitlenen (bağlantı, model) çiftini başa alır; geri kalan sıra config sırasıdır; kota defteri model başına aynen sayar.
4. **Whisper indirme:** arayüzün `transcriber` kapanışı, mevcut `Answer` özelliğinin arayüz uygulamasını verir: soru `WhisperMissing{size_bytes}` olayı olarak gider, cevap arayüzden oneshot ile döner. İndirme `ensure_model_in` ile; ilerleme arayüzde kısmi dosya boyutu yoklanarak gösterilir. Ayarlar'daki "indir" aynı işlevi çağırır.
5. **Oynatıcı yaşam döngüsü:** GUI süreci başına tek libmpv örneği ve tek IPC soketi (`$XDG_RUNTIME_DIR/chevren/mpv-gui.sock`). Her video `loadfile`. `Mpv.child` `Option` olur. Başlatıcıya dönüş, yeni video ve pencere kapanışı motoru `run_until`'in `stop` geleceğiyle durdurur, sonra `stop` komutu verilir. Gözlemcilerin "oynatıcı kapandı" algısı gömülüde soket kapanmasından değil bu durdurmadan gelir. Soket uygulama çıkışında silinir.
6. **Kaldığın yer ≠ devam:** `Meta.position_secs` yalnız izleme konumudur; `resume.rs` çeviri durumudur. Karışmaz. Video açılırken `start_secs = position_secs`.
7. **Pano izleyici:** arayüz kendi izleyicisini çalıştırmaz; anahtar Linux'ta mevcut systemd kullanıcı servisini `setup::run_setup(watch=true, remove)` ile kurar/kaldırır. İzleyicinin "Aç"ı `chevren://` açar, o da tek örnek soketiyle pencereye gelir. Windows'ta anahtar gizli.
8. **İlk görev bir dikenli deneme (spike):** eframe(glow) + libmpv render API Hyprland'de bir yerel dosyayı oynatır mı? Çalışmazsa durulur ve kullanıcıya dönülür (yedek: gömme yerine harici mpv + başlatıcı); plan buna göre güncellenir.
9. **`.prev` göstergesi:** `listing()` `.prev`'i filtrelediği için `Cache::has_prev(video, lang)` eklenir.
10. **`gui` özelliği varsayılan açık;** Linux/Windows CI onu derler. libmpv derlemede gerekmez.
