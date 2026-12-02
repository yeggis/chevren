# chevren v2 — Plan 6: Arayüz v3 (baştan tasarım)

Tarih: 2026-12-02. Durum: kullanıcı onayladı (2026-12-02).
Görsel hedef (yetki kaynağı, ölçüler buradan alınır): Figma `chevren — arayüz v3 (Plan 6)`,
https://www.figma.com/design/1PVekrIOcGECVyw1tDZ295 (düğüm kimlikleri §11).
Çelişkide: bu belge > Figma > `.superpowers/sdd/2026-12-02-plan-6-arayuz-yeniden/` notları.
Plan 5 tasarımı (`2026-12-01-plan-5-arayuz-design.md`) görünüm konusunda **geçersizdir** (renksiz, amber yasağı, başlatıcı düzeni). Davranış kuralları (altyazı bandına binilmez, gelen bağlantı videoyu kendiliğinden değiştirmez, sahte ETA yok, `config.toml` yeniden yazılmaz) geçerlidir.

## 1. Amaç ve neden

chevren'in amacı değişmedi: İngilizce videoya denk gelen kullanıcı vazgeçmesin, tek hamleyle Türkçe altyazıyla izlesin.

Bugünkü arayüz bir dizi kısıtın ürünü. Komut satırındaki pek çok yetenek (yalnız çevir, tek seferlik dil yönü, başlangıç saniyesi, altyazıyı dışa aktar, kullanım tablosu, chevron:// kaydı, veri silme) arayüzde yok. 43 düğmeden yalnız 10'unda ipucu var. Kullanıcı yeni bir arayüz istiyor. Kendi sözleriyle "etkileşimli, kullanıcıyla adeta konuşan" bir arayüz. Bunu "hissiyat ve etkileşim" olarak açıkladı: kullanıcı dostu olacak, kullanıcıyı aptal yerine koymayacak, anlatıcılık yapmayacak.

Sevdiği arayüzler: Rclone Manager, Claude desktop, YouTube ReVanced, LocalSend, KeePassXC (esneklik; dağınıklığı sevmiyor), LibreraFD, Image Toolbox. Simge: WhiteSur(-dark) simgeleriyle uyumlu, macOS (Big Sur) tasarım dili.

## 2. Hedefler, hedef dışı, karşı hedefler

**Hedefler**
1. Komut satırındaki her kullanıcı yeteneği arayüzde bir yere sahip (§6 tablo). Hiçbiri kaybolmaz.
2. Her etkileşimli denetimin bir ipucu (tooltip) vardır (§5.4).
3. Ekranlar Figma hedefiyle 1900 / 1100 / 700 genişlikte eşleşir. Bir Opus değerlendiricisi her ekranı üç genişlikte onaylar.
4. Kütüphane, İşler, Kota, Ayarlar ve Oynatıcı. Oynatıcıda altyazı dili menüsü, iki dilli altyazı ve döküm paneli (§7.3).
5. Donanım tanıma ve donanıma göre model önerisi. İlk açılışta hazır gelir, Ayarlar'da değiştirilir (§7.5).
6. YouTube oturumu için tarayıcı taraması Linux ve Windows'ta çalışır. Listede olmayan tarayıcı profil klasörüyle eklenir (§7.6).
7. Kanal bilgisi: kartta kanal fotoğrafı ve adı. Tıklayınca kanal tarayıcıda açılır. ⋯ menüsünde "YouTube'da aç" ve "Kanalı aç" bulunur.
8. Marka: seçilen uygulama simgesi (§5.7). Simge Linux masaüstü dosyasına, pencere simgesine ve Windows .ico'ya girer.
9. Saydamlık kapısı: katmanlar ayrı çizilir. İleride pencere saydamlığı ve bulanıklığı eklenebilir (§5.6).
10. Arayüz dili seçilebilir: Türkçe ve English (§7.4.1, 6b).
11. README.md ve README-tr.md güncel. Kapılar ve CI yeşil. Sonda bir canlı deneme yapılır.

**Hedef dışı (bu planda yok, ama önü açık)**
- EN↔TR dışındaki dil çiftleri. Dil kodları zaten koda gömülü değil (`Config.source_lang/target_lang`). Arayüz, dil adlarını ve seçimlerini bir listeden alır; yeni bir çift eklemek arayüz değişikliği gerektirmez. Bugün listede EN ve TR var.
- Windows'ta oynatma (bugün yok: `player/mpv/unsupported.rs`). Windows'ta arayüzün geri kalanı çalışır.
- Pencere saydamlığının ve bulanıklığının kendisi (§5.6). Bu planda yalnız katman ayrımı yapılır.
- Ölçülmemiş modeller için kalite iddiası.

**Karşı hedefler (çalışsa da başarısızlık)**
- Herhangi bir kutu, şerit ya da ipucu altyazı bandının üstüne biner.
- Kesik ya da hizasız metin (zorunlu düzeltme).
- Uydurma sayı, sahte geri sayım, dönen simgeyle oyalama.
- Kullanıcıya her adımı anlatan açıklama kalabalığı. Bir satırlık yardım metni yeter; geri kalanı ipucunda olur.
- Çocuksu ya da "AI slop" görünüm: şekerli degrade, emoji süsü, parıltı.
- `config.toml`'un program tarafından yeniden yazılması. Gelen bağlantının oynayan videoyu kendiliğinden değiştirmesi.

## 3. Kısıtlar

- AGENTS.md Global Constraints aynen geçerlidir. Kısaca:
  - kullanıcı metni `src/gui/text.rs` ve `src/messages.rs` içindedir;
  - Windows derlemesi kırılmaz ve platform kodu modül düzeyinde kapılanır;
  - Python/Node bağımlılığı yoktur;
  - kullanıcıya görünen her özellik README EN+TR ile aynı commit'te gelir.
- Araç takımı: eframe/egui 0.32 (glow) ve çalışma anında yüklenen libmpv. Ekransız görüntü testi `egui_kittest` (wgpu) ile yapılır.
- Gizlilik: chevren çerez dosyalarını ve tarayıcı veritabanlarını açmaz, okumaz, kopyalamaz. Yalnız yt-dlp'ye ve mpv'ye hangi tarayıcının ve profilin kullanılacağını söyler (`source/auth.rs` kuralı). Profil yolları günlüğe yazılmaz.
- Kota: gerçek Gemini denemeleri sayıyla sınırlıdır. Dayanıklılık ve boru hattı denemeleri yerel Ollama (`gemma4:e4b`) ya da sahte motorla yapılır.

## 4. Yaklaşımlar ve seçim

**A. Arayüz katmanını yeniden yazmak, mantığı korumak (seçilen).**
- Yeni bir kabuk yazılır: kenar çubuğu, yönlendirme ve katmanlar.
- Ortak bileşenler `src/gui/ui/` altında toplanır: düğme, çip, satır, kart, açılır kutu, ipucu, şerit, kaydırıcı, anahtar, bölümlü seçici. Hepsi tasarım token'larını kullanır.
- Ekranlar bu bileşenlerle baştan yazılır.
- Durum ve mantık modülleri olduğu gibi kullanılır: `session`, `queue`, `connect`, `youtube_ui` mantığı, `video`, `mpv_ffi`, `keymap`, `grid` hesapları.
- Bedel: ekran kodunun çoğu yeniden yazılır. Kazanç: tek tip görünüm, ipucu ve kısayol kuralı bileşende bir kez çözülür.

**B. Mevcut ekranları yerinde yeniden boyamak.** Daha ucuz. Ama eski düzen (kenar çubuğu yok, başlatıcı merkezli) yeni yerleşimle çatışır ve ipucu kuralı her ekranda ayrı ayrı çözülmek zorunda kalır. Elendi.

**C. Araç takımını değiştirmek (Slint, Qt, Tauri).** Gömülü libmpv egui'de zaten çalışıyor. Tauri Node getirir (yasak). Qt büyük bir yeniden yazım ve paketleme yükü demek. Elendi.

Seçim Claude'un kararıdır. Kullanıcı "nasıl"ı bıraktı ve yerleşimi Figma'da onayladı.

### 4.1 Planın bölünmesi (her biri ayrı oturum, AGENTS.md §6.6)
- **6a — Temel ve listeler:** token'lar ve tema, bileşen kitaplığı, kabuk (kenar çubuğu, simge şeridi), katman ayrımı, simge ve marka, Kütüphane, İşler, Kota, ekransız görüntü testinin bütün ekranlara genişletilmesi.
- **6b — Ayarlar ve ilk açılış:** arayüz dili (TR/EN, §7.4.1; ilk iş), tüm ayar bölümleri, donanım tanıma ve öneri, tarayıcı taraması (Linux + Windows), Gelişmiş (chevren:// kaydı, ayar klasörü, verileri sil), ilk açılış.
- **6c — Oynatıcı:** krom, model kutusu, Aa kutusu, altyazı dili menüsü, iki dilli altyazı, döküm paneli, şeritler, bekleme satırları, gelen bağlantı.

Bu belge üçünün ortak tasarımıdır. Her alt plan `superpowers:writing-plans` ile ayrı yazılır.

## 5. Görsel dil

### 5.1 Renk token'ları

| Token | Koyu (varsayılan) | Açık |
|---|---|---|
| bg | #0F1113 | #F6F7F6 |
| surface | #16191C | #FFFFFF |
| raised | #1D2125 | #EEF1F0 |
| hover | #23282D | #E4E9E7 |
| line | #2A3036 | #D8DEDC |
| text | #E8ECEB | #15191A |
| text2 | #A4ADAD | #4F5859 |
| text3 | #7D8787 | #6B7475 |
| accent | #FF8A5B (simgeden, mercan) | #C2410C |
| accentC | #3D2016 | #FCE3D8 |
| onAccent | #2A0E07 | #FFFFFF |
| danger | #F25F7A (gül kırmızısı) | #B4233F |
| dangerC | #3A1A22 | #F9DCE2 |

- Tema seçenekleri Sistem / Koyu / Açık; varsayılan Sistem.
- Vurgu rengi yalnız seçili durumda, birincil eylemde, ilerlemede ve çevrilmiş aralıkta kullanılır.
- Metin kontrastı WCAG AA'yı sağlar: gövde metni en az 4.5:1, 13 px etiket en az 4.5:1.

### 5.2 Yazı, aralık, köşe
- Yazı tipi Inter, gömülü (Regular, Medium, SemiBold). Ölçek:

  | Kullanım | Boyut | Kalınlık |
  |---|---|---|
  | Ekran başlığı | 24/32 | 600 |
  | Bölüm | 15/20 | 600 |
  | Gövde | 14/20 | normal |
  | Düğme, kart başlığı | 14/20 | 500 |
  | Etiket | 13/18 | 500 |
  | Yardım | 13/18 | 400 |

  En küçük yazı 13 px.
- Aralık ölçeği: 4·8·12·16·20·24·32·48.
- Düğme yüksekliği 36 px; birincil düğme 40–44 px.
- Köşeler: çip tam yuvarlak, düğme 10, kart 14–16, iletişim kutusu 18, ipucu 8.

### 5.3 Yerleşim
- Kenar çubuğu 232 px (pencere ≥900 px) ya da 64 px simge şeridi (<900 px).
  - Sırasıyla: marka, Kütüphane, İşler (sayı rozeti), Kota; altta Ayarlar ve etkin modelin kota özeti.
- Yan boşluk: ≥1300 px pencerede 48, 900–1300'de 32, <900'de 16. İçerik en çok 1600 px, Ayarlar en çok 1200 px.
- Kütüphane ızgarası:
  - sütun sayısı `clamp(floor((CW+16)/256), 1, 5)`;
  - aralık yatayda 16, dikeyde 28;
  - kart başlığı her zaman 2 satır yüksekliğinde (40 px) durur, taşarsa üç noktayla kesilir; böylece durum satırları hizalı kalır.
- Oynatıcı tam penceredir; kenar çubuğu görünmez.
  - Altyazı boyutu = `round(0.042 · min(H, W·9/16))`, en az 18 px.
  - Altyazı alt çubuğun 12 px üstünde durur. Bekleme satırı altyazı boyutunun 0,72 katıdır.

### 5.4 İpucu kuralı
- Biçim: "<Ad> · <ne yapar>". Kısayolu varsa sağında kısayol kutusu durur.
- Davranış: 500 ms sonra açılır, ayrılınca 100 ms içinde kapanır. Denetimin 8 px altında durur; ekrana sığmazsa üstüne geçer.
- Görünüm: açık yüzey, koyu yazı, 13/500, köşe 8.
- Devre dışı denetimin ipucu nedenini söyler. Örnek: "İndir · başka bir pencerede iniyor".
- Bileşen düzeyinde zorunludur. Ipucu verilmeden düğme kurulamaz; bunu API sağlar (ör. `Btn::new(label, tip)`).

### 5.5 Hareket
- Seçim 120 ms, açılır kutu 140 ms (opaklık + 4 px kayma), şerit 180 ms.
- "Hareketi azalt" açıkken hepsi 0'dır.

### 5.6 Katmanlar ve saydamlık kapısı
- Çizim sırası (alttan üste):
  1. pencere zemini;
  2. yüzeyler (kenar çubuğu, kart, kutu);
  3. video (libmpv FBO, her zaman opak);
  4. krom ve altyazı dışı katmanlar (açılır kutu, ipucu, şerit).
- Zemin ve yüzey renkleri alfa taşıyan token'lardır. Hiçbir ekran "arkası zaten opak" varsayımıyla zemini atlayıp yüzeyi zemine boyamaz.
- Pencere `ViewportBuilder::with_transparent` ile açılabilir durumda tutulur.
  - Bu planda varsayılan opaktır: zemin alfası 1.
  - İleride Görünüm'e "Pencere saydamlığı" eklenecek. Bulanıklığı pencere yöneticisi yapar (Hyprland, niri, KWin); Windows'ta Mica/Acrylic düşünülür.
- Kabul ölçütü: zemin alfası 0,6'ya indirilince ekransız görüntüde yüzeyler ve metin bozulmadan durur. Bunu bir test denetler.

### 5.7 Simge ve marka
- Seçilen simge: Figma 21:2, "simge/Ç1".
  - Taban: macOS Big Sur yumuşak köşeli kare (sürekli köşe), beyazdan açık griye geçiş, yumuşak gölge.
  - Harf: Poppins Bold "C" (tam daire, simetrik uçlar) ve ona bağlı ince bir çengel. Rengi kırmızı geçiş: #FF6A45'ten #C21F45'e.
  - Halkanın göbeğinde oynat üçgeni.
- Çıktılar:
  - Figma'dan 1024 px PNG ve SVG dışa aktarılır;
  - Linux için hicolor boyutları (16–512) ve masaüstü dosyası;
  - pencere simgesi;
  - Windows için `.ico`;
  - uygulama içindeki marka işareti (kenar çubuğu 32 px, ilk açılış 48 px).
- Poppins yalnız simgeye vektör olarak girer. Uygulamaya yazı tipi olarak gömülmez.

## 6. Komut satırındaki her şeyin arayüzdeki yeri

| CLI | Arayüzde |
|---|---|
| `chevren <URL>`, `chevren gui` | Kütüphane bağlantı çubuğu, İzle (Enter) |
| `--no-play` | İzle ⌄ → "Yalnız çevir" (Shift+Enter) |
| `--from/--to` tek seferlik | İzle ⌄ → "Çeviri yönü (bu video)"; oynatıcıda altyazı menüsü → Çeviri yönü |
| `--start SEC` | İzle ⌄ → "Şuradan başla" |
| `--refresh` | Kart ⋯ → "Yeniden çevir"; model kutusu → "Bu modelle yeniden çevir" |
| `--rewhisper` | Kart ⋯ → "Konuşma tanımayla yeniden yaz" |
| `cache restore` | Kart ⋯ → "Önceki çeviriye dön"; model kutusu |
| `cache export` | Kart ⋯ → "Altyazıyı dışa aktar (.srt)" (İndirilenler'e kaydedilir, not + Klasörü aç) |
| `cache rm [--lang]` | Kart ⋯ → "Önbellekten sil…" (dil çipleriyle onay) |
| `cache list/path/clear` | Kütüphane (liste), Ayarlar → Önbellek (boyut, klasörü aç, temizle onaylı) |
| `usage [--json]` | Kota ekranı (model başına kalan, sınırlar, yenilenme saati, kalite sırası) |
| `model list/get/path` | Ayarlar → Konuşma tanıma (liste, indir, sil, klasörü aç) |
| `config path` | Ayarlar → Gelişmiş → "Ayar dosyaları" (klasörü aç) |
| `setup [--remove]` | Ayarlar → Gelişmiş → "chevren:// bağlantıları" (kaydet/kaldır) |
| `uninstall-data [--yes]` | Ayarlar → Gelişmiş → "Tüm kişisel verileri sil…" (yazarak onay) |
| `watch` | Ayarlar → Oynatma → Pano izleyici |

## 7. Ekranlar

Her ekranın ölçülü hâli Figma'dadır. Aşağıda davranış ve Figma'dan çıkmayan kurallar var.

### 7.1 Kütüphane
- Üst kısım:
  - başlık ve başlıkta arama;
  - 56 px bağlantı çubuğu, içinde Ctrl+V ipucu ve bölünmüş İzle düğmesi;
  - pano önerisi: "Panoda: … [Enter ile aç]";
  - süzgeç çipleri: Tümü / Sürüyor / Hazır / Sorunlu, her biri sayısıyla.
- Kart:
  - küçük resim ve süre çipi; altında çevrilmiş kısım (vurgu rengi) ve izlenen kısım çizgisi;
  - 2 satırlık başlık;
  - kanal satırı: 20 px kanal fotoğrafı ve kanal adı; ad tıklanınca kanal tarayıcıda açılır;
  - durum çipi: Çevriliyor · %n, n. sırada, Duraklatıldı · %n, Hata nedeni, ✓ Türkçe hazır, Henüz çevrilmedi;
  - durum düğmeleri ve ⋯ menüsü.
- Kartın üzerine gelince oynat simgesi ve "mm:ss'ten sürdür" çipi görünür.
- ⋯ menüsü: sürdür, baştan izle, arka planda çevir, yeniden çevir, konuşma tanımayla yeniden yaz, önceki çeviriye dön, dışa aktar, klasörü aç, YouTube'da aç, kanalı aç, önbellekten sil….
- Durumlar: boş, yükleniyor, okunamadı.
- Kanal bilgisi `meta.json`'a eklenir: kanal adı, kanal adresi, kanal fotoğrafı dosyası. Kaynak yt-dlp `uploader`/`channel`/`channel_url`. Fotoğraf yoksa kanal adının baş harfi renkli bir dairede gösterilir (Figma'daki gibi).

### 7.2 İşler ve Kota
- **İşler** üç bölümden oluşur: Şimdi / Sırada / Bekleyenler.
  - Satırda küçük resim, başlık, model ve kaynak, satır sayısıyla ilerleme ve metin düğmeleri bulunur.
  - Hata satırı nedeni ve çaresini söyler (ör. "Oturumu ayarla").
  - Başlıkta "Tümünü duraklat" düğmesi var.
- **Kota:** her model için bir kart.
  - Kalan hak büyük yazılır, yanında toplam; altında çubuk.
  - Ayrıca bugün kullanılan, dakikalık sınır, yenilenme saati ("11.00 · 7 sa 12 dk sonra") ve kalite sırası gösterilir.
  - Hak bitince "Sıradaki model devralır" yazar. Yerel model "Sınırsız" gösterir.
  - Kaynak `usage` modülüdür; sayılar uydurulmaz.

### 7.3 Oynatıcı
- **Üst çubuk:** geri, başlık, "Çevriliyor · %n [Durdur]".
- **Alt çubuk:** zaman çizelgesi (çevrilmiş aralıklar vurgu renginde %45, izlenen kısım beyaz), oynat/duraklat, ses, süre, model hapı, Aa, altyazı (CC), tam ekran.
- **Altyazı menüsü (CC):**
  - seçenekler: Türkçe (çeviri, model adıyla), English (orijinal), İkisi birden, Kapalı;
  - Çeviri yönü seçicisi;
  - "Dökümü aç" (T).
  - Dil adları ve seçenekler yapılandırmadaki dil çiftinden ve önbellekte bulunan dillerden gelir; sabit yazılmaz.
- **İki dilli altyazı:** Türkçe üstte; orijinal metin altta, 0,72 boyutta ve soluk.
  - Eşzamanlılık: Plan 1b'ye göre her çıktı grubu, kaynak cue'larının bitişik bir dizisinden oluşur ve grubun zamanı bu aralığın içindedir.
  - Bu yüzden grubun kaynak metni, grubun kaynak aralığındaki cue'ların metinleri birleştirilerek gösterilir. İki satır aynı anda değişir.
  - Bunun için kaynak dildeki cue'lar önbellekte tutulur. Tutulmuyorsa 6c'de eklenir.
- **Döküm paneli:** sağda 360 px.
  - Bölümlü seçici: Türkçe / English / İkisi.
  - Arama alanı.
  - Satırlar zamanıyla listelenir; o an oynayan satır vurgulanır ve panel onu takip eder.
  - Satıra tıklayınca video oraya atlar. Kullanıcı kaydırınca takip durur; "Şimdiye dön" düğmesiyle geri gelir.
  - Video alanı panel kadar daralır. Altyazı bandı küçülen alana göre yeniden hesaplanır.
- **Model kutusu, Aa kutusu, şeritler, bekleme satırları, gelen bağlantı:** envanter §3–6, görünüm Figma'da. Şeritler altyazı bandına binmez.
- **Kısayollar:** envanterdeki tüm kısayollar korunur. Yeni olanlar:

  | Kısayol | İş |
  |---|---|
  | T | Döküm |
  | B | İki dilli |
  | C | Altyazı aç/kapa (değişmedi) |

  Hepsi ipucunda yazar.

### 7.4 Ayarlar
- Kategoriler: Bağlantılar, Model sırası, Konuşma tanıma, YouTube oturumu, Oynatma, Görünüm, Önbellek, Gelişmiş.
  - ≥1300 px pencerede kategoriler solda dikey liste olur, altında sarılı çipler.
  - Satır yapısı: başlık + açıklama + denetim (anahtar, bölümlü seçici ya da düğmeler).
- **Gelişmiş:** chevren:// kaydı, ayar klasörü ve "Tüm kişisel verileri sil…".
  - Silme onayı: kullanıcı "sil" yazarak onaylar ve neyin silineceği listelenir.
  - Mevcut yol koruması aynen uygulanır (mutlak yol, `..` yok, yolda `chevren` bileşeni).

### 7.4.1 Arayüz dili (6b, 2026-12-02 eklendi — kullanıcı canlı denemede eksik buldu)
- Ayarlar → Görünüm → **Arayüz dili:** Sistem / Türkçe / English. Varsayılan Sistem: sistem dili `tr*` ise Türkçe, değilse English.
- Değişiklik yeniden başlatmadan uygulanır; seçim `app.toml`'a yazılır (`config.toml`'a değil).
- Kapsam: arayüzün bütün metni (`src/gui/text.rs`, ipuçları dahil) ve komut satırı iletileri (`src/messages.rs`). Komut satırı aynı ayarı, yoksa sistem dilini kullanır.
- Yapı (Claude'un kararı): her dil aynı alanlara sahip bir metin tablosu; bir dilde eksik anahtar derlenmez ya da testte yakalanır. Değişken içeren metinler işlev olarak kalır. Dil adları (`lang_name`) seçili arayüz diliyle yazılır.
- Arayüz dili, çeviri yönünden (`source_lang`/`target_lang`) bağımsızdır.
- AGENTS.md "Kullanıcıya görünen mesajlar Türkçe" kuralı bu işle birlikte "iki dilde, tablo üzerinden" olarak güncellenir. Ekransız görüntü testi her iki dilde alınır; İngilizce metin daha uzun olduğundan kesik metin denetimi iki dilde yapılır.

### 7.5 Donanım tanıma ve model önerisi
- **Tanıma:** ekran kartı adı ve belleği, sistem belleği.
  - NVIDIA için NVML ya da `nvidia-smi`.
  - Diğer kartlar için Vulkan aygıt özellikleri ya da işletim sistemi kaynakları.
  - Hiçbiri yoksa "ekran kartı bulunamadı" sayılır.
  - İlk açılışta tanıma yapılır. Ayarlar'da "Yeniden tara" düğmesi var.
- **Öneri katmanları** (yerel çeviri ve konuşma tanıma için ayrı ayrı):
  - **Önerilen:** ekran belleğine sığar ve ölçülmüş kalitesi en iyi olan model.
  - **Zorlayıcı:** daha iyi olabilir ama bu donanımda sığmaz ya da yavaşlar. Etiketle ve "Yine de indir" düğmesiyle sunulur.
  - **Zayıf:** küçük modeller; listede kalır, önerilmez.
- **Zayıf donanım kararı (Claude):**
  - Ekran kartı yoksa ya da bellek yetersizse yerel çeviri önerilmez; ilk açılışta Gemini anahtarı önerilir.
  - Konuşma tanıma `small-q5_1` olur ve yalnız YouTube altyazısı olmayan videolarda devreye girer. Yavaş çalıştığı şeritte dürüstçe söylenir.
- Kullanıcının tıklaması olmadan hiçbir model inmez. İlk açılışta öneri seçili gelir ve indirme boyutu yazılır.
- 8 GB'ta konuşma tanıma ile yerel çeviri sırayla çalışır (bugünkü VRAM sırası). Bu kural Ayarlar'daki donanım kutusunda yazar.
- Ölçülmemiş modeller "ölçülmedi" etiketini taşır. Model adları ve boyutları katalogda doğrulanmadan arayüze girmez (§10).

### 7.6 YouTube oturumu ve tarayıcılar
- **Linux:** bugünkü tarama (`source/browsers/linux.rs`: Zen, Firefox, LibreWolf, Chromium, Chrome, Brave, Vivaldi) genişler.
  - Yeni tarayıcılar: Brave Origin, Helium, Floorp, Waterfox, Mullvad, Edge, Opera, Thorium, ungoogled-chromium.
  - Yeni kurulum yerleri: Flatpak (`~/.var/app/…`) ve Snap (`~/snap/…`) yolları.
- **Windows:** yeni `source/browsers/windows.rs` modülü, modül düzeyinde kapılı.
  - Aranan tarayıcılar: Edge, Chrome, Brave, Firefox, Opera, Vivaldi, Zen, LibreWolf.
  - Aranan yerler: `%LOCALAPPDATA%` ve `%APPDATA%` profil yolları.
- Her bulunan tarayıcı için ailesi gösterilir (Firefox ailesi ya da Chromium ailesi), profil seçilebilir ve "Dene" düğmesi bulunur. Dene, yt-dlp'yi kısa bir istekle çalıştırır.
- "Listede yok mu?": kullanıcı profil klasörünü seçer; aile, klasördeki dosyalardan (`cookies.sqlite` ya da `Cookies`) anlaşılır.
- Bir de cookies.txt seçeneği ve Kapalı seçeneği var.
- Windows'ta Chromium tarayıcısı açıkken çerez dosyası kilitlenir. Bu durumda "Tarayıcıyı kapatıp yeniden dene" mesajı gösterilir.
- Chromium türevleri (Helium, Brave Origin, Thorium) yt-dlp'ye hangi tarayıcı adıyla ve anahtarlık (keyring) adıyla verilirse çalışır? Her biri bir kez gerçek denemeyle doğrulanır. Çalışmayan tarayıcı listede "desteklenmiyor" ipucuyla görünür, gizlenmez.

### 7.7 İlk açılış
- Ekranda iki yol var: Bulut · Gemini (anahtar + Dene) ve Bu bilgisayarda · Ollama (model listesi).
- Üstte donanım özeti ve öneri görünür. Önerilen yol ve model seçili gelir.
- Düğmeler: "Kaydet ve başla" (indirmeleri de başlatır, toplam boyut yazılı) ve "Şimdilik geç".
- Durumlar: anahtar hatalı, ağ yok, Ollama bulunamadı, model yok, kaydedilemedi.

## 8. Doğrulama süreci

1. Ekransız görüntü testi bütün ekranlara ve durumlara genişletilir.
   - Her ekran 1900, 1100 ve 700 genişlikte çekilir.
   - Sahte veriler `src/gui/snapshots.rs`'ten gelir.
   - Çıktılar `<ekran>-<durum>-<genişlik>.png` olarak yazılır.
2. Uygulayıcı kendi çıktısına bakar.
3. Bir Opus değerlendiricisi çıktıyı Figma ile karşılaştırır.
   - Hizasızlık, kesik metin ve üst üste binme zorunlu düzeltmedir.
   - Her ekran için en çok 2 düzeltme turu yapılır. Sonra kullanıcıya sorulur.
   - agy ikinci göz olarak bakabilir (salt okunur).
4. İpucu kapsamı test edilir: bileşen API'si ipucusuz denetimi derlemede engeller.
5. Saydamlık testi (§5.6).
6. Kapılar: `cargo fmt --check`, `clippy -D warnings` (+cuda), `cargo test`. Push sonrası CI yeşil olmalı.
7. Sonda bir canlı deneme: gerçek pencere ve gerçek bir video, imleç protokolüyle.

## 9. Riskler
- `egui_kittest` ile açılır kutuların ve ipuçlarının görüntüsünü almak zaman ayarı ister (500 ms gecikme). Test modunda gecikme 0'a çekilir.
- Kanal fotoğrafı ek bir ağ isteği demektir. Küçük resim işçisiyle aynı kuyrukta, aynı hata kurallarıyla çalışır.
- Kaynak dil cue'larının saklanması önbellek biçimini değiştirebilir. Değişirse sürüm artırılır ve eski önbellek okunmaya devam eder.
- Donanım tanıma platforma özgüdür. Linux ve Windows modülleri ayrıdır. Tanıma başarısız olursa öneri "bilinmiyor" sayılır ve hiçbir şey bozulmaz.

## 10. Kurucuya kalanlar (Claude'un kararları, değiştirilebilir)
- Bileşen API'sinin ayrıntısı ve modül adları.
- Kanal fotoğrafının boyutu ve önbellek yeri.
- `gemma4:e2b` ve `gemma4:26b` gibi henüz doğrulanmamış model adları ile boyutları. Ollama kütüphanesinden doğrulanır; yoksa yerine doğrulanmış modeller konur.
- Kısayol çakışmaları: B ve T'nin mevcut haritada boş olduğu doğrulanır.
- Açık tema ekranları Figma'da çizili değil. Token tablosundan türetilir ve ekransız görüntüde Opus değerlendiricisinden geçer.

## 11. Figma düğümleri (1900 / 1100 / 700)

| Ekran ya da durum | Düğüm |
|---|---|
| Kütüphane | 1:2 / 1:371 / 1:740 |
| İşler | 2:2 / 2:694 / 2:1386 |
| Kota | 2:353 / 2:1045 / 2:1703 |
| Ayarlar–Bağlantılar | 3:2 / 3:366 / 3:730 |
| Ayarlar–diğer | 3:1077 (1100) / 3:1547 (700) |
| Oynatıcı denetimler açık | 4:2 / 4:65 / 4:128 |
| Oynatıcı boşta | 4:58 / 4:121 / 4:180 |
| İlk açılış | 6:2 / 6:52 / 6:102 |
| Model kutusu | 4:187 |
| Aa kutusu | 4:283 |
| Bekleme + kota | 4:369 |
| Whisper + indirme + gelen bağlantı | 4:436 |
| Kart menüsü + ipucu | 6:152 |
| İzle seçenekleri | 6:463 |
| Silme onayı | 6:743 |
| YouTube sorusu + not | 6:1014 |
| Boş | 6:1287 |
| Yükleniyor | 6:1554 |
| Altyazı menüsü | 12:3 |
| İki dilli | 12:94 |
| Döküm | 12:151 |
| Donanım ve modeller | 13:2 |
| Tarayıcılar | 13:358 |
| İlk açılış önerisi | 13:721 |
| Tasarım dili | 7:2 |
| Simge | 21:2 |

## 12. Kurucu kontrolünden gelen kararlar (Claude'un kararları)

1. **Figma erişimi:** Planlayıcı ve değerlendirici Figma MCP'sini (`use_figma`, `get_screenshot`) kullanır. Uygulayıcılar için bütün çerçeveler PNG olarak `.superpowers/sdd/2026-12-02-plan-6-arayuz-yeniden/figma/<düğüm>.png` altına dışa aktarılır (git dışı). Ölçü gerektiğinde düğüm `use_figma` ile salt okunur sorgulanır.
2. **Alt plan sınırları:**
   - **6a'ya girenler:**
     - kanal bilgisi: `meta.json` alanları ve kanal fotoğrafının indirilmesi;
     - oturum ve kuyruk API'sinde iş başına dil yönü, başlangıç saniyesi ve yalnız çevir;
     - kart menüsündeki her eylem: dışa aktar, dile göre sil, geri al, yeniden çevir, konuşma tanımayla yeniden yaz.
   - **Geçiş:** 6a bittiğinde Ayarlar ve oynatıcı eski görünümleriyle yeni kabuğun içinde çalışır. Bu geçicidir; 6b ve 6c bitince eski kod silinir.
   - **Planlama sırası:** her alt plan, bir öncekinin bitişinde ayrı bir oturumda yazılır. Şimdi yalnız 6a planlanır.
3. **Kaynak dil cue'ları:** Bugün önbellekte yalnız hedef dil var (`tr.cues.json`, `tr.srt`). 6c'de kaynak cue'lar `<kaynak>.cues.json` olarak yazılır.
   - Kaynak cue'lar YouTube altyazısından ya da konuşma tanımadan gelir.
   - Hedef dilin biçim sürümü değişmez; yeni dosya ek bir dosyadır.
   - **Eski önbellek:** "English" ve "İkisi birden" seçenekleri devre dışı görünür. İpucu nedenini söyler ve "Orijinali al" eylemi sunar. Bu eylem YouTube altyazısını yeniden çeker; çeviri kotası harcamaz. Konuşma tanımayla yazılmış videolarda yalnız yeniden yazım bu eksiği giderir.
4. **Donanım kataloğu:** `assets/hardware-models.json` dosyası, durağan ve git'te.
   - Her model için boyut, gereken bellek (VRAM), kaynak (Ollama ya da whisper.cpp) ve ölçüm bağlantısı tutulur (`model-quality.json`).
   - Katmanlar gereken bellek ile tanınan bellek karşılaştırılarak hesaplanır:
     - **Önerilen:** sığan ve ölçümü en iyi model;
     - **Zorlayıcı:** sığmayan ama daha büyük model;
     - **Zayıf:** sığan ama bilinen biçimde zayıf model.
   - Yalnız doğrulanmış girdiler gönderilir. Eksik katman boş kalır ve öneri yine çalışır.
5. **Görüntü testleri:**
   - Görüntü testleri yerel kapıdır (`--ignored`, wgpu/Vulkan); CI'da çalışmaz.
   - CI'da otomatik denetlenenler iki tane:
     - **İpucu kapsamı:** ekranlar ham egui düğmesi kullanamaz, yalnız `gui::ui` bileşenlerini kullanır. Bunu bir birim testi denetler: test `src/gui/screens/` altında `ui.button(`, `Button::new` gibi ham çağrıları arar ve bulursa başarısız olur.
     - **Saydamlık:** token'ların alfa taşıdığı ve zemin çiziminin token'dan geldiği bir birim testiyle denetlenir.
   - Yarı saydam zeminin görsel kanıtı yerel görüntü testindedir.
6. **Simge varlıkları:** Figma'dan 1024 px PNG dışa aktarılır. Hicolor boyutları (16–512) ve `.ico` geliştirme sırasında ImageMagick ile üretilir ve git'e işlenir. Derlemede dönüştürme yapılmaz.
7. **Tarayıcı denemeleri:**
   - Helium, Brave Origin ve Thorium kullanıcının makinesinde canlı denenir; bu deneme 6b'nin kabul ölçütüdür.
   - Denenemeyen tarayıcı listede "denenmedi" ipucuyla görünür.
   - Windows modülü CI'da derlenir. Gerçek Windows denemesi kullanıcının makine durumuna bağlıdır (açık soru).
8. **Windows'ta İzle:** Birincil düğme "Çevir" olur ve işi yalnız-çevir olarak başlatır. İpucu "Bu sistemde oynatma henüz yok; altyazı dosyası hazırlanır" der. Oynatıcı ekranları Windows'ta açılmaz.

### 12.1 Figma incelemesinden gelen kararlar (Claude'un kararları)
- **Küçük simge boyları:** Ç1, 32 px ve üstünde olduğu gibi kullanılır. 16 ve 24 px için ayrı, sadeleştirilmiş çizim yapılır: taban tam taşar (köşe 4), glif tabanın %80'i, 16 px'te oynat üçgeni yok, çengel çizgisi en az 2 px, açık zeminde 1 px rgba(0,0,0,.12) kenar. 6a'nın simge görevinde çizilir.
- **Tek yön adı:** Her yerde "İngilizce → Türkçe" yazılır ve yanında takas düğmesi bulunur. "English", "EN ⇄ TR" gibi biçimler kullanılmaz.
- **Durum satırı:** Kart durumu her zaman aynı 27 px çiptir; "Türkçe hazır" bilgisi nötr bir çip ve tik ile gösterilir.
- **Açılır kutular** her zaman en üst katmandadır ve opaktır (1,0). Kutu açıkken kartın hover durumu kalkar.
- **İnceleme raporu:** `.superpowers/sdd/2026-12-02-plan-6-arayuz-yeniden/figma-review.md`. ZORUNLU maddeler Figma'da kapatıldı, kaydı `figma-fixes.md` dosyasında. Kalan ÖNERİ maddeleri uygulayıcıya bırakılır; 6a ile 6b planı bu maddeleri listeler.
