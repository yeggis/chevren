# chevren arayüzü — tasarım (Opus, tur 3)

Mockup: `content/opus-design.html`. Araç: egui/eframe (glow), video libmpv render API ile pencerenin içinde.

## 1. design-v2 eleştirisi

- **Altyazıyı kapatıyor.** Model kutusu `bottom:44px`, altyazı `bottom:17%`: kutu altyazı bandının tam üstüne biniyor. "Ayarlar altyazıyı kapatmaz" kuralını ilk ekranda bozuyor.
- **Amber dört iş yapıyor:** birincil düğme, seçili satır, çevrilen aralık, uyarı şeridinin yazısı. Her şey vurgulu olunca hiçbir şey vurgulu değil. Kahverengi-sarı şerit (`rgba(40,32,14)`) sıradan bir kota olayını alarm gibi gösteriyor.
- **Alt çubukta 6 çerçeveli hap:** form gibi, oynatıcı gibi değil. `⏸ ■ ▾` metin karakteri: her sistemde başka çiziliyor.
- **İç adlar sızıyor:** `flash-lite`, `gemma4`, `Kaynak`, `412 kaldı` (neyin 412'si?).
- **Tipografi kontrolsüz:** `system-ui`, boyutlar 11/12/13/17 rastgele. Kaynak satırı 12 px ve `opacity:.75`; parlak sahnede okunmuyor.
- **Eksikler:** geri dönüş, başlık, ses, tam ekran, çeviri ilerlemesi, durdurma maliyeti ("Tümünü çevir" kaç istek?), ilk açılış, boş liste, kaldığın yer.
- **Başlatıcı başlıksız tablo;** "sil · klasör" her satırda hep görünür.

## 2. İlkeler

1. **Altyazı bandı dokunulmazdır.** Altyazının o anki iki satırlık alanı (+12 px) hesaplanır; hiçbir kutu, şerit, imleç ipucu oraya girmez. Krom çekilir, altyazı kalır.
2. **Video renkleri bozulmaz.** Video üstündeki her yüzey renksizdir (nötr gri, sıcak eğilimli). Vurgu rengi video üstünde yalnız ince çizgi ve küçük nokta olarak görünür, asla dolgu alanı olarak.
3. **Bekleme dürüsttür.** Sahte geri sayım yok, dönen simge yok. Ne olduğunu ve geçen süreyi söyleriz. "Konuşma yok" ile "henüz çevrilmedi" asla karışmaz.
4. **Masraflı eylem bedelini söyler, durdurulabilir.** İstek sayısı düğmede yazar; eski çeviri silinmez.
5. **İnsan dili.** "Bulut / Bu bilgisayarda", "bugün 412 istek kaldı", "yarın 10.00'da yenilenir". Model kodu yalnız Ayarlar'da, ikincil yazıyla.

## 3. Tasarım sistemi

### Yazı
- **Aile: Inter 4 (OFL), statik kesimler:** Regular 400, Medium 500, SemiBold 600. Türkçe (ı İ ş Ş ğ Ğ ç ö ü) tam. egui değişken font eksenini ve OpenType özelliklerini (tnum) okumaz: statik dosya yüklenir. Zaman sayaçları için `tnum` önceden dondurulmuş ayrı bir kopya ("Inter Tabular", OFL izin verir; ad değişmeli) — saniye ilerlerken rakamlar oynamasın.
- **Altyazı da Inter SemiBold**, ama mpv/libass çizer: font uygulamayla gelir, `sub-fonts-dir` ile verilir; fontconfig'e güvenilmez.

| Rol | Boyut / satır | Ağırlık | Aralık |
|---|---|---|---|
| Başlık (sayfa) | 22 / 28 | 600 | −0,2 px |
| Bölüm başlığı | 15 / 20 | 600 | 0 |
| Gövde | 14 / 20 | 400 | 0 |
| Etiket, düğme | 13 / 18 | 500 | 0 |
| İkincil | 12 / 16 | 400 | +0,1 px |
| Sayaç (oynatıcı) | 13 / 16 | 500, tabular | 0 |
| Altyazı | yüksekliğin %4,2'si, satır 1,22 | 600 | 0 |

Büyük harf yalnız kısaltmada (EN, TR). Etiketler cümle düzeninde.

**Altyazı arayüzden farklı:** daha kalın (600, çünkü hareketli görüntü üstünde ince çizgi titrer), daha büyük, daha sıkı satır aralığı (iki satır tek blok okunsun), en çok 2 satır, en çok ~42 karakter/satır, kare genişliğinin %80'i.

### Renk (koyu öncelikli)
| Token | Koyu | Açık | Not |
|---|---|---|---|
| `bg` | #0E0E0F | #F6F5F2 | oynatıcı kenarı #000 |
| `surface` | #141416 | #FFFFFF | başlatıcı, ayarlar |
| `raised` | #1F1F22 | #FFFFFF + kenar | açılır kutu, %96 opak |
| `line` | #2A2A2E | #E4E2DD | 1 px ayraç |
| `text` | #EDEBE7 | #1C1B19 | 15,4:1 / 15,8:1 |
| `text-2` | #A3A19C | #5C5A55 | 7,1:1 / 6,3:1 |
| `text-3` | #76746F | #85827C | 3,9:1 — yalnız ipucu, devre dışı |
| `accent` | #E2A24A | #D9952F (dolgu), #9A5B0C (yazı) | 8,3:1 / 5,0:1 |
| `on-accent` | #1A1206 | #1A1206 | 8,4:1 / 7,3:1 |
| `danger` | #E06A5C | #B23B2E | 5,6:1 / 5,9:1 |

**Neden amber:** YouTube/Netflix kırmızısıyla karışmaz, mavi-mor klişeden uzak. **Doygunluk kuralı:** video üstünde amber ≤2 px çizgi veya ≤8 px nokta; dolgu yalnız başlatıcı/ayarlardaki tek birincil düğmede. Uyarılar kırmızı değil; sadece gerçek hata `danger`.
**Altyazı kutusu:** siyah %62 opak, yazı #F4F2ED. En kötü durumda (bembeyaz kare) zemin #5F5F5F'e eşdeğer: 5,7:1.

### Ölçü, köşe, derinlik, simge, hareket
- **Aralık:** 4 · 8 · 12 · 16 · 24 · 32 · 48. Yükseklik: liste satırı 64, düğme 32.
- **Köşe:** 4 (etiket), 6 (düğme, alan), 10 (açılır kutu, şerit), 12 (pencere içi kart). Hap biçimi yalnız A/B göstergesinde.
- **Derinlik (bulanıklık yok):** egui'de video arkası bulanıklaştırılamaz. Yerine: opak `raised` + 1 px `rgba(255,255,255,.07)` kenar + tek gölge (y 8, yumuşaklık 24, siyah %45; epaint `Shadow`). Kontrol çubuğunun arkasında 140 px alttan siyah %70 → 0 geçiş (mesh köşe renkleri).
- **Simgeler:** Phosphor Regular (MIT), `egui-phosphor` yazı tipi olarak; 20 px'te ~1,5 px çizgi. Tek set, dolu sürüm yalnız oynat/duraklat.
- **Hareket:** krom görünme 140 ms, kaybolma 220 ms (ease-out); açılır kutu 120 ms saydamlık + 4 px yükselme; şerit 180 ms. A/B etiketi anında gelir, 1,4 sn kalır, 300 ms'de söner. Altyazı kalkışı 160 ms konum, yazının kendisi asla.
- **Asla hareket etmeyen:** altyazı metni (girer/çıkar, solmaz), sayılar (sayarak artmaz), ilerleme çizgisi (zıplar, kaymaz), yükleme simgesi yok. "Hareketi azalt" ayarı tüm süreleri 0 yapar.

## 4. Ekranlar ve akışlar

**İlk açılış (motor yok).** Tek sütun, 560 px. "Çeviri için bir yol seç." İki satır seçenek: *Bulut (Gemini)* — anahtar yapıştır + `Dene` (1 ucuz istek, sonuç satır içinde); *Bu bilgisayarda (Ollama)* — localhost:11434 açılışta yoklanır, bulunan modeller listelenir. Altta: "Şimdilik geç". Atlanırsa insan yazımı Türkçe altyazılı videolar yine açılır.

**Başlatıcı.** Üstte bağlantı alanı (açılışta odaklı). Panoda YouTube bağlantısı varsa altında tek satır: "Panodaki video: *başlık* — Enter ile aç". Sağ üstte motor durumu: nokta + "Flash-Lite · bugün 412 istek". Altında **Son izlenenler**: 96×54 küçük resim, başlık, kanal · süre, kaldığın yer çizgisi, durum ("Türkçe hazır", "%40 çevrildi"). Eylemler (`⋯`) yalnız üzerine gelince. Boşken: "Henüz video yok. Bir bağlantı yapıştır ya da YouTube'daki TR düğmesine bas."

**Oynatıcı.**
- *Boşta:* yalnız video + altyazı. Fare 2 sn durunca imleç ve krom gizlenir.
- *Krom açık:* üstte geri oku + başlık (alttan geçiş yok, üstte ince geçiş). Altta ilerleme çizgisi; üstünde ayrı 2 px hat = çevrilmiş aralıklar. Sol: oynat, ses, `4:12 / 11:05`. Sağ: `Flash-Lite ⌄` (çeviri), A/B (yalnız iki çeviri varsa), `Aa` (görünüm), tam ekran. Çeviri sürüyorsa çizgide "Çevriliyor · %58 · Durdur".
- *Açılır kutular* sağa yaslı, alt kenarları altyazı bandının 12 px üstünde biter.

**Çeviri kutusu.** Seçenekler radyo satırı: ad, tür, kalan/hız. Altta: `Buradan dene (~3 dk, 2 parti)` birincil; `Tüm videoyu çevir · ~38 istek` ikincil; önbellekteki çeviriler "Bu videoda: Flash-Lite, Gemma 4 — B ile geç".

**Karşılaştırma.** `B`: gösterilen çeviriyi değiştirir (önbellekte ikiden fazlaysa sırayla döner). Sol üstte 1,4 sn "B · Gemma 4". `Shift+B`: değiştir + 3 sn geri. `O`: orijinal satır, çevirinin altında %70 boyut, `text-2` renginde, kutu içinde.

**Bekleme.** Altyazının yerinde, altyazı kutusu içinde, `text-2`: "Gemma 4 hazırlanıyor · 12 sn" (geçen süre, tahmin değil; ilk kez ise altında "İlk satır genelde 45 sn sürer"). Kaynakta konuşma var ama çeviri yoksa: "Çeviri geliyor". Konuşma yoksa hiçbir şey.

**Kota.** Dakikalık sınır: bekleme satırında "Kısa bir bekleme · 20 sn". Günlük sınır: üstte opak şerit (`raised`, amber yok): "Flash-Lite bugünlük doldu, yarın 10.00'da yenilenir. Gemma 4 ile sürüyor." [Durdur] [Kapat] — motor sırası zaten kendiliğinden geçer; şerit bunu söyler, karar sormaz. Çevrilmiş kısım oynamaya devam eder.

**Hata.** Üst şerit, `danger` nokta + kısa cümle + [Günlüğü kopyala]. Video hiç durmaz.

**Gelen bağlantı (tek örnek).** Sağ üstte kart: "Yeni video: *başlık*" [Şimdi aç] [Listeye ekle]. 12 sn sonra kendiliğinden listeye düşer. Oynayan video asla kendiliğinden değişmez.

**Ayarlar.** Solda liste (Motorlar, Konuşma tanıma, Görünüm, Önbellek, Bağlantılar), sağda içerik; koyu/açık temayı izler. Motorlar: sıralı liste (↑/↓), her satırda durum noktası ve "Dene". Konuşma tanıma: Whisper modeli, boyut, indir/sil, ilerleme. Önbellek: toplam boyut, klasörü aç, temizle (onaylı). Bağlantılar: pano izleyici (varsayılan kapalı), harici mpv'de aç. Görünüm: altyazı varsayılanları, tema, hareketi azalt.

**Klavye.** Boşluk/K oynat · ←/→ 5 sn · J/L 10 sn · ↑/↓ ses · M sessiz · F tam ekran · C altyazı aç/kapa · B / Shift+B karşılaştır · O orijinal satır · + / − altyazı boyutu · Shift+↑/↓ altyazı yüksekliği · T buradan dene · Esc kutuyu kapat / tam ekrandan çık · Ctrl+V başlatıcıda bağlantıyı açar · Ctrl+, ayarlar · ? kısayollar. (CLI'daki G/F boyut tuşu GUI'de F tam ekran olduğu için + / −'ye taşındı.)

**Odak.** Metin alanı odaklı değilse tuşlar oynatıcınındır. Kaydırıcı fare bırakılınca odağı geri verir. Videoya tıklamak: odak oynatıcıya + oynat/duraklat. Esc her zaman bir katman geri.

**Erişilebilirlik.** AccessKit açık, Türkçe adlar; gövde ≥4,5:1; tıklama ≥32 px; altyazı %3–7.

## 5. Altyazı görünümü

Varsayılan: Inter SemiBold, yüksekliğin %4,2'si (1080p'de ~45 px), düz kutu siyah %62, iç boşluk 0,3 em, alttan %6. Türkçe uzun satır için kare genişliğinin %80'i, 2 satır sınırı. Krom açılınca 160 ms'de çubuğun üstüne kalkar.
Ayar (`Aa` kutusu): Boyut, Yükseklik, Kutu (Yok / Hafif / Koyu), Orijinal satır. Gerçek videoda anında görünür; o an altyazı yoksa önizleme satırı basılır. Sürüklerken kutu %40 saydamlaşır.

## 6. Metinler

| Durum | Metin |
|---|---|
| Boş liste | Henüz video yok. Bir bağlantı yapıştır ya da YouTube'daki TR düğmesine bas. |
| Hazırlanıyor | Gemma 4 hazırlanıyor · 12 sn |
| İlk kez yerel | İlk satır genelde 45 sn sürer. Sonrası daha hızlı. |
| Geride | Çeviri geliyor |
| Durduruldu | Çeviri durdu. Çevrilen kısım saklandı. |
| Günlük kota | Flash-Lite bugünlük doldu, yarın 10.00'da yenilenir. |
| Anahtar iyi | Anahtar çalışıyor · bugün 1000 istek hakkı var |
| Anahtar kötü | Bu anahtar kabul edilmedi. Kopyalarken eksik kalmış olabilir. |
| Whisper yok | Bu videoda altyazı yok. Konuşmayı yazıya dökmek için 574 MB'lık model gerekiyor. [İndir] |

## 7. İlk sürümden çıkanlar

- **Glass görünümü:** libass bulanıklık çizemez, harici mpv'de farklı görünür; yalnız düz kutu.
- **Windows'ta gömülü oynatıcı:** başlatıcı + harici mpv açma; kumanda yok.
- **Kota geçmişi, grafikler:** yalnız bugün ve yenilenme saati.
- **Motor sürükle-bırak:** ↑/↓ yeter.
- **Tarayıcı düğmesi kurulum sihirbazı:** README.
- **Dışa aktarma:** klasörü aç yeter.

**Yeniden açılanlar** (artık "tek kullanıcı" ölçütü yok): kaldığın yer, küçük resimler, ilk açılış ekranı, açık tema (yalnız başlatıcı/ayarlar), AccessKit.

## 8. egui notları
Bulanıklık yok (opak yüzey). Değişken font ve OpenType özelliği yok (statik + dondurulmuş tnum). SVG simge yerine simge yazı tipi. Altyazı mpv'de, krom egui'de; bant hesabı `sub-margin-y`'den.
