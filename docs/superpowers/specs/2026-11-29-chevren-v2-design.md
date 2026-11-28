# chevren v2 — Tasarım Belgesi

- **Tarih:** 2026-11-29
- **Durum:** Onaylandı (2026-11-29)
- **Kapsam:** chevren'in Rust ile sıfırdan yeniden yazımı (`rewrite` dalı). v1 (Python) `v1-python` etiketinde donduruldu.

İşaretler: **[K]** kullanıcının kararı · **[Ö]** tasarımcının önerisi/kararı (kullanıcı düzeltebilir) · **[İ]** inşa edene bırakıldı.

---

## 1. Amaç ve neden

Kullanıcı YouTube'da gezerken İngilizce videolara denk geliyor, İngilizcesi yetmediği için izleyemiyor. **Bunu değiştirmek** istiyor. Piyasada (2026-11 araştırması) kişisel kullanımda tam istediğini yapan ücretsiz bir araç yok. [K]

**İyi bir an:** Video açılır → altyazı ihtiyacı olunca tek hamleyle chevren'e geçilir → Türkçe altyazı hemen başlar ve izledikçe parça parça gelir; kullanıcı okurken arkada geri kalanı üretilir. [K]

v1 bunun en alt sınırını yapıyordu ama kırılgandı: 4 dil / 4 süreç (Python iş hattı, Rust sunucu, JS eklenti, Lua mpv betiği), HTTP + Unix socket ile birbirine bağlı. Kullanıcıyı en çok yıldıran şey: **tarayıcı eklentisinin her güncellemede elle yeniden kurulması**, Firefox/Chromium çakışmaları, düğme yeri ve durum geri bildiriminin bir türlü oturmaması. [K]

## 2. Hedefler

1. **İzledikçe gelen altyazı:** Müdahale edilmeden izlenirken altyazı beklenmez; motor oynatma noktasının ilerisini işler. [K]
2. **Altyazı kaynak sırası** [K]:
   1. Kanal sahibinin yüklediği altyazı (varsa) → doğrudan çeviriye.
   2. Yoksa YouTube otomatik altyazısı → yalnızca **anında başlamak** için.
   3. Whisper yetişince otomatik altyazının yerini alır. Geçiş **doğal** olmalı: cümle sınırında, ekranda zıplama olmadan. [K: doğal geçiş; Ö: cümle sınırı]
   4. Hiç altyazı yoksa yalnız Whisper.
3. **Doğal ve doğru çeviri** öncelikli; hız ikinci. [K]
4. **Diller:** EN→TR ve TR→EN ilk günden. Diğer diller olgunlaşınca. Dil kodu koda gömülmez, ayardan gelir. [K]
5. **Takılıp çıkarılabilir motorlar:** En iyi kalite/performans, mümkün olduğunca ücretsiz yollarla; ücretli motorlar da desteklenir. Kota dolunca sıradaki anahtar/modele geçilir. [K]
6. **İleri sarınca o noktadan devam** (atlanan yerin parçası sıranın başına alınır). "Mümkünse" hedefi; mimari baştan buna izin vermeli, ilk sürümde zorunlu değil. [K: mümkünse; Ö: mimaride baştan yeri olsun]
7. **Belgeler kodla paralel:** Her özelliğin README/docs güncellemesi aynı değişiklikte. [K]

## 3. Hedef dışı / anti-hedefler

- ❌ Elle güncellenmesi gereken tarayıcı eklentisi. [K]
- ❌ Birbirine socket'le bağlı çok dilli, çok süreçli kırılgan yapı. [K]
- ❌ İlk sürümde youtube.com sayfası üstüne bindirme (ikinci aşama, bkz. §5). [K: A yolu seçildi]
- ❌ İlk sürümde EN/TR dışındaki diller. [K]
- ❌ Docker ile son kullanıcıya dağıtım (Docker yalnız CI testinde). [Ö]
- Başarısızlık sayılır (çalışsa bile): altyazı sürekli videonun gerisinde kalıyorsa; çeviri satır kayması yüzünden yanlış zamanda görünüyorsa; kurulum/güncelleme elle uğraş gerektiriyorsa. [Ö, kullanıcının şikâyetlerinden türetildi]

## 4. Kısıtlar

- **Platform:** Önce Linux, **tüm dağıtımlar**. Windows sonra, "neden olmasın". Mimari Windows'u engellememeli (ör. yalnız Unix socket'e bağlı kalmamalı). [K]
- **GPU:** Yalnız NVIDIA/CUDA'ya bağlı kalınmaz; AMD/Intel de çalışmalı → Vulkan. CPU yedeği olur ama yavaş. [Ö, "her Linux" hedefinden]
- **Kullanıcının makinesi:** RTX 2070 (8 GB VRAM), 15 GB RAM, Arch/Omarchy, Wayland (Hyprland), yt-dlp/mpv/ffmpeg kurulu. Whisper + yerel çeviri modeli aynı anda 8 GB'a sığmakta zorlanır. [gerçek]
- **Dil:** Çekirdek %100 Rust. **yt-dlp dış araç olarak kalır** (YouTube neredeyse her hafta bozuyor, en hızlı yamalayan o). ffmpeg ve mpv de dış araç. [K: Rust; Ö: yt-dlp istisnası]
- **Repo:** Aynı repo (`yeggis/chevren`). v1 `v1-python` etiketinde; v2 yetim (`--orphan`) `rewrite` dalında sıfırdan, temiz geçmişle. v2 v1'i geçince `rewrite` → `main` olur. Repo açık/gizli kararı kullanıcıda. AUR paketi `chevren` (bakımcı: yeggis) v2 ile güncellenecek. [K: aynı repo + rewrite dalı; Ö: yetim dal]

## 5. Yaklaşımlar

Üç yolun çekirdeği aynı (Rust motor: kaynak seçimi → ileriyi işleme → çeviri → önbellek); fark altyazının hangi ekranda göründüğü.

| Yol | Özet | Artı | Eksi |
|---|---|---|---|
| **A — Önce motor + terminal, ilk ekran mpv** ✅ | Motor = kütüphane + CLI + yerel servis. mpv'yi motor açar, altyazıyı canlı besler. YouTube'dan geçiş: `chevren://` bağlantı açıcı + kendiliğinden güncellenen userscript + kopyalanan linki yakalama. GUI (Tauri) ve youtube.com bindirmesi aynı servisin ince istemcileri olarak sonra. | En sağlam; her parça terminalde test edilir; GUI sonradan esneklik kaybı olmadan gelir. | İlk sürümde YouTube sayfası yerine ayrı mpv penceresi. |
| B — Doğrudan Tauri uygulaması (Myna Player gibi) | Oynatıcı + ayarlar + motor tek uygulamada. | Baştan bitmiş ürün hissi. | Arayüz ve motor iç içe büyür (esneklik kaybı); oynatıcıyı kendimiz çözeriz. |
| C — youtube.com üstüne userscript bindirmesi | Altyazı YouTube sayfasında. | En doğal his. | YouTube DOM değiştikçe kırılır; v1 kırılganlığının yarısı geri gelir. |

**Seçilen: A.** [K] Neden: "önce terminal mi arayüz mü" sorusunu çözer — arayüz motorun yerel servisine bağlanan ince istemci olduğu için B ve C sonradan eklenebilir. mpv "izledikçe gelsin"i en kısa yoldan kanıtlar.

## 6. Kararlaştırılan tasarım

### 6.1 Parçalar

```
 YouTube (tarayıcı)                         Kopyalanan link (wl-paste --watch)
   │ userscript: "chevren'de aç" düğmesi            │
   ▼                                                 ▼
 chevren://open?v=… ──► chevren (tek Rust ikili dosya)
                          ├─ CLI:   chevren <url|dosya>, chevren config, chevren cache …
                          ├─ servis: yerel API (durum, iptal, ileri-sarma olayı) — GUI/userscript istemcileri için
                          └─ motor:
                               kaynak seçici ─► zamanlayıcı (oynatma noktası önceliği)
                                 │                 │
                                 │       ┌─────────┴─────────┐
                                 ▼       ▼                   ▼
                       YouTube altyazı   Whisper (whisper-rs,  çeviri motorları
                       (rustypipe/yt-dlp) Vulkan/CUDA/CPU)     (adaptör katmanı)
                                 └──────────┬────────────────┘
                                            ▼
                                  önbellek (video başına, dil başına)
                                            ▼
                                  mpv (IPC ile altyazı besleme, oynatma konumu okuma)
```

- **Tek ikili dosya** CLI + servis + motoru içerir. [Ö]
- **mpv ile konuşma:** Motor mpv'yi kendisi başlatır, JSON IPC ile hem altyazı yeniler hem oynatma konumunu/ileri-sarmayı dinler. v1'deki ayrı Lua betiği ve ayrı HTTP sunucusu kalkar. Windows için IPC soyutlanmalı (mpv Windows'ta named pipe kullanır). [Ö]
- **YouTube'dan geçiş:** `chevren://` URL şeması (`.desktop` + `xdg-mime`) + userscript (Violentmonkey/Tampermonkey; GitHub'dan otomatik güncellenir — elle kurulum derdini çözer). Yedek yol: panodaki YouTube linkini yakalayıp sormak. Userscript **yalnız düğme** koyar, altyazı çizmez. [Ö; referans: `mpv-handler`]

### 6.2 Kaynak ve geçiş

- Kanal altyazısı > otomatik altyazı (geçici) > Whisper. [K]
- Otomatik altyazıdan Whisper'a geçiş cümle sınırında; o an ekranda olan satır bitmeden değiştirilmez. [Ö]
- YouTube'dan altyazı/bilgi: `rustypipe` denenir; olmazsa `yt-dlp`. Ses akışı: `yt-dlp` (PO token sürtünmesi yüzünden). [Ö]

### 6.3 Zamanlayıcı (ileriyi işleme)

- Ses sabit pencerelere bölünür, her pencere komşu birkaç saniyelik bağlamla işlenir (Myna Player yaklaşımı). Whisper ve çeviri ayrı kuyruklar. [Ö]
- Öncelik = oynatma noktasından ileriye. İleri sarma olayı gelince kuyruk o noktaya yeniden sıralanır (hedef 6 — ilk sürümde yapılmasa da veri yapısı buna hazır). [Ö]
- Biten pencere + çıktısı önbelleğe tek adımda yazılır (yarım pencere "bitti" sayılmaz). [Ö]

### 6.4 Çeviri motorları

- **Adaptör katmanı:** OpenAI uyumlu tek adaptör (Groq, OpenRouter, Ollama, llama.cpp sunucusu, LM Studio, birçok ücretli servis) + Gemini adaptörü (yerel API). [Ö]
- **Sıra/yedek zinciri** ayardan: anahtar havuzu + model zinciri; 429/kota → sıradaki. Hiçbir parça sessizce atlanmaz; her şey tükenirse kaynak dilde gösterilir ve kullanıcıya bildirilir. [v1'den]
- **Varsayılan:** Gemini ücretsiz katman (Türkçe kalitesi için en güçlü başlangıç). Uyarı: ücretsiz katmanda metinler eğitimde kullanılabilir — README'de yazılır. [Ö]
- **Yerel seçenek:** TranslateGemma (4B, Whisper'ın yanında 8 GB'a muhtemelen sığar) / Ollama. Türkçe kalitesi ölçülmeden varsayılan yapılmaz. [Ö]
- Çeviri **bağlamlı**: önceki N satır bağlam olarak gönderilir; özel isim koruma listesi prompt'a eklenir. [v1'den]

### 6.5 Dağıtım ve "her Linux'ta çalışıyor" kanıtı

- Tek statik ikili (Rust). Paketler: AUR (mevcut `chevren`), `.deb`, `.rpm` — `cargo-dist` veya eşdeğeriyle otomatik. [Ö]
- CI (GitHub Actions): her commit'te Arch, Debian/Ubuntu, Fedora konteynerlerinde derleme + test. Windows koşucusunda derleme (çalışma testi sonra). [Ö]
- GPU arka uçları derleme özelliği (feature) olarak: `vulkan` (varsayılan), `cuda`, CPU. [Ö]

### 6.6 Çalışma düzeni (ajanlar)

- Tasarım + plan: Opus (bu oturum). Uygulama: **yeni, temiz bağlamlı yönetici Opus oturumu** yalnız bu belge + planla başlar; her görevi Sonnet (`medium`) alt ajana verir; alt ajan kısa rapor döner (değişen dosyalar + test çıktısı, ≤40 satır); Opus yalnız diff'e bakar. Büyük paket sonunda agy bağımsız doğrular. `xhigh`/`max` yok; kota sağlayıcı başına haftada ≤%40. [K]
- Kullanıcı: başta plan, sonda diff + kanıt. Kopyala-yapıştır yok. [K]
- Bu kurallar repo kökündeki `AGENTS.md`'ye (ve ona işaret eden `CLAUDE.md`'ye) yazılır. [K]

### 6.7 İlk sürümün (v2.0) sınırları [Ö — okuyucu kontrolünden]

- **Tek süreç, servis yok:** `chevren://` açıcı yalnız `chevren <url>` komutunu başlatır; motor mpv ile doğrudan IPC'den konuşur. Yerel HTTP servisi GUI/bindirme istemcisi gelince eklenir (§5'teki "ince istemci" yolu açık kalır; motor kütüphane olarak yazıldığı için).
- **Tarayıcı:** Userscript önce Zen (Firefox tabanlı, kullanıcının günlük tarayıcısı) + Violentmonkey; repodan `@updateURL` ile kendiliğinden güncellenir. Chromium/Brave aynı betikle çalışabilir ama ilk sürümde test hedefi değil. Pano yakalama yedek yol olarak kalır.
- **İleri sarma:** v2.0'da motor mpv'den oynatma konumunu (`time-pos`) okuyup zamanlamada kullanır; ileri sarınca yeniden sıralama sonraki sürüm. Kuyruk veri yapısı buna hazır yazılır.
- **Çeviri istekleri toplu:** Ücretsiz kota (RPM/RPD) için pencereler birleştirilerek gönderilir; anahtar havuzu + model zinciri ilk dikey dilimde var (v1'de vardı, kullanıcının anahtarları mevcut). Varsayılan model zinciri inşa sırasında güncel Gemini ücretsiz modellerinden seçilir [İ].
- **GPU:** Varsayılan çeviri bulutta olduğu için VRAM çakışması yok. Yerel çeviri seçilirse Whisper ile sırayla çalışması kabul. Kullanıcının NVIDIA'sında Vulkan ile CUDA ölçülür; 30 sn hedefini Vulkan tutturamıyorsa o makinede `cuda` özelliği kullanılır.
- **Altyazı kaynağı dili:** Videonun konuşma dilindeki kanal altyazısı kaynak olur. Kanal hedef dilde (ör. Türkçe) altyazı yüklemişse çevrilmeden doğrudan kullanılır. YouTube'un kendi makine çevirisi kullanılmaz.
- **Otomatik altyazı → Whisper geçişi zaman aralığıyla:** Metin eşleştirme yok. Whisper bir pencereyi bitirince, o pencerenin ekranda gösterilmekte olan satırdan **sonraki** kısmı Whisper satırlarıyla değiştirilir. Önbellekte her satırın kaynağı (kanal/otomatik/whisper) işaretlenir.
- **Satır kayması testi:** Bilinen bir videonun altın (golden) SRT'si ile otomatik test; çeviri çıktısı satır sayısı ve zaman damgaları girdiyle birebir eşleşmeli.
- **CI:** Konteynerlerde CPU özelliğiyle derleme + test; ayrı bir işte Vulkan özelliğiyle yalnız derleme. "Tek ikili" = Python/Node bağımlılığı yok; çalışma anında `libvulkan`, ffmpeg, mpv, yt-dlp sistemden gelir (tam statik değil).
- **Önbellek:** `chevren cache list|clear`; boyut/süre sınırı yok (kişisel kullanım). Altyazılar video + dil başına ayrı.
- **Repo/AUR:** Plan; `AGENTS.md`/`CLAUDE.md`, README ve özellik başına belge güncellemesini içerir. AUR güncellemesi planlanır ama gönderimi kullanıcı yapar (kendi AUR hesabı).

## 7. v1'den taşınan dersler (kod değil, bilgi)

- Gemini N satır girdiye N±1 satır dönebiliyor → satır numaralı protokol + doğrulama + eksik/fazla satırda yeniden deneme şart. Satır kayması = yanlış zamanda altyazı (anti-hedef).
- Parça sınırında kopuk cümleler → önceki 5 satır `[context]` olarak gönderiliyordu; v2'de bağlam penceresi korunur.
- Çeviri yanıtı ayrıştırma: `^\s*(\d+)\s*[.):-]\s*(.*)` kalıbı Gemini'nin format varyantlarını yakalıyordu; v2'de mümkünse yapılandırılmış (JSON) çıktı tercih edilir.
- `protected_names` (özel isim/sponsor halüsinasyonuna karşı) faydalıydı.
- YouTube otomatik altyazı VTT'sinde tekrar eden/boşluklu satırlar sorun çıkarmıştı (v1'de aynı gün eklenip kaldırıldı) → birleştirme/temizleme adımı gerekir.
- Cookie: yaş kısıtlı videolar için `cookies.txt` veya tarayıcıdan (Firefox/Zen/Librewolf) okuma; Chromium keyring'i otomatik okumayı engeller.

## 8. Başarı ölçütleri [K — onaylandı]

Süreler **tavan**dır, hedef değil: daha hızlı yapılabiliyorsa hızlandırılır. [K]

1. Altyazılı bir YouTube videosunda, `chevren://` tıklamasından ilk Türkçe satırın görünmesine kadar **≤10 sn**.
2. Altyazısız videoda (yalnız Whisper, RTX 2070) ilk Türkçe satır **≤30 sn**; sonrasında müdahalesiz izlemede altyazı hiç beklenmez.
3. 30 dakikalık videoda satır kayması kaynaklı yanlış zamanlı altyazı **0**.
4. Temiz bir Arch, Ubuntu ve Fedora konteynerinde kurulum + `chevren --version` + örnek bir yerel dosyada SRT üretimi CI'da yeşil.
5. Kullanıcı güncelleme için hiçbir şeyi elle yeniden kurmaz (paket yöneticisi + userscript otomatik güncellemesi).

## 9. İnşa edene bırakılanlar [İ]

- Crate düzeni (workspace mı tek crate mı), modül sınırları.
- Yerel servis API'sinin biçimi (HTTP/JSON, port) ve servis yaşam döngüsü (istek üzerine mi, systemd kullanıcı servisi mi).
- Önbellek biçimi (SRT/VTT + durum dosyası mı, SQLite mi).
- Pencere/parça boyutları, bağlam uzunlukları, VAD kullanımı.
- Whisper model varsayılanı (VRAM'e göre), model indirme yeri.
- Prompt metinleri ve yapılandırılmış çıktı şeması.
- Ayar dosyası biçimi ve yeri (XDG).
- İlk kurulum sihirbazının biçimi (terminal).

## 10. Kaynaklar (pazar araştırması, 2026-11-29)

- Myna Player (Rust+Tauri, oynatma noktası ilerisini işleme): https://dev.to/ademisler/how-myna-player-generates-context-aware-subtitles-ahead-of-playback-4n3i
- Subtide (kademeli kaynak: YouTube altyazı → Whisper → kademeli çeviri): https://github.com/rennerdo30/subtide
- LLPlayer (çok motorlu oynatıcı): https://github.com/umlx5h/LLPlayer
- whisper.cpp canlı akış GUI tartışması: https://github.com/ggml-org/whisper.cpp/discussions/3845
- whisper-rs (Vulkan özelliği): https://github.com/tazz4843/whisper-rs
- rustypipe (Rust YouTube istemcisi, PO token notu): https://docs.rs/rustypipe
- TranslateGemma: https://blog.google/innovation-and-ai/technology/developers-tools/translategemma/
- mpv-handler (URL şeması + userscript): https://aur.archlinux.org/packages/mpv-handler
