# chevren arayüzü — eleştiri ve r2

Mockup: `content/opus-design-r2.html`. Kontrast değerleri WCAG formülüyle hesaplandı (sRGB, alfa önce birleştirildi).

## 1. Ne iyi
Altyazı bandı kuralı, "bekleme dürüsttür", bedeli düğmede yazmak, gelen bağlantının oynayanı değiştirmemesi, egui sınırlarının (bulanıklık yok, değişken font yok, tnum kopyası) dürüstçe yazılması. Bunlar kalır.

## 2. Bulgular (etkiye göre)

**1. Amber (#E2A24A) → kaldırıldı (kullanıcı kararı).** Ayrıca kendi kuralını da bozuyordu: başlatıcıda amber `.rb` = *izlenen yer*, oynatıcıda amber `.lane` = *çevrilmiş kısım*. Aynı renk iki ekranda iki anlam. Alan odağındaki `box-shadow:0 0 0 3px rgba(226,162,74,.14)` çamurlu bir hale (glow).
**r2:** Renksiz arayüz. Vurgu = yazı rengi #EDEBE7, üstünde #141416 (15,5:1). Durum biçimle: oynatılan 4 px dolu; çevrilmiş 2 px düz hat (beyaz %60; siyaha 7,4:1, boş ize 4,1:1); çevriliyor 2 px kesikli + boş halka. Hata tek renk: #E06A5C (5,6:1). Yeşil "çalışıyor" noktası atıldı: sorunsuz hâl sessizdir. Adaylar (§0): A renksiz (öneri), B soluk İznik kobaltı #7F9BD0 (zeminde 6,6:1; link mavisine ve videodaki gökyüzüne yakın), C zeytin #A7AC78 (7,7:1; ten/iç mekân tonuyla ve "ok yeşili"yle karışır). Neden A: Infuse/IINA'da da krom renksizdir; video her karede farklı renk getirir, sabit bir renk tonu er geç sahneyle çatışır. Renk ileride gerekirse tek token'dan açılır.

**2. Altyazı çevresindeki okunurluk.** Kutu %62 siyah, beyaz karede #616161'e iner:
- Orijinal satır `.sub .orig` #B9B6B0 → **3,06:1** (16 px, 500): kalmaz.
- Bekleme yazısı `.sub.wait` `--text2` #A3A19C → **2,4:1**; alt satır `--text3` %50 kutuda → **1,18:1**: parlak sahnede yok.
**r2:** Kutu %70 (#4D4D4D eşdeğeri). Altyazı #F4F2ED 7,6:1; orijinal ve bekleme #D8D4CC 5,7:1. Bekleme altyazıdan renkle değil ağırlıkla (500, 17 px) ayrılır. Mockup'a parlak (karlı) sahne eklendi; özgün taslakta yalnız loş sahne vardı, en kötü durum hiç gösterilmemişti.

**3. Dar pencere yok.** Hyprland'de pencere çoğu zaman yarım ekran (960×1080, hatta 640 genişlik). Taslağın `zoom` betiği her şeyi küçültüyor; dar düzen hiç tasarlanmamış. Oysa dikey pencerede 16:9 video üstte/altta ~270 px siyah boşluk bırakır.
**r2 (§6):** Alt boşluk ≥ 2 satır + 16 px ise altyazı ve krom oraya iner (mpv `sub-use-margins`), görüntüye hiç binmez. Altyazı boyutu pencere değil *görüntü* yüksekliğinden (taslak "yüksekliğin %4,2'si" diyor, hangisi belirsiz). Daralma sırası tanımlandı; açılır kutu 360 px'e sığmazsa pencere − 24 px; kutu en çok "bant üstü − 12 px", içi kayar.

**4. Ana döngü yarım: "dene" var, "karar" yok.** Kullanıcının asıl isteği "aynı videoyu farklı modelle dene, karşılaştır". Taslak `Buradan dene`ye basıldıktan sonra ne olduğunu göstermiyor; kazananı seçmenin yolu yok.
**r2 (§4):** Deneme bitince şerit: "Gemma 4 denemesi hazır · 9:58–12:58. B ile Flash-Lite'la karşılaştır." [Gemma 4 kalsın] [Flash-Lite kalsın]. Eski çeviri `.prev.srt` olarak kalır.
A/B göstergesi de belirsizdi: `A|B` hapında A ve B'nin ne olduğu yazmıyor, üçüncü çeviride bozuluyor, OSD sol üstte (göz altyazıdayken). **r2:** Hap yerine model adları ("Flash-Lite | Gemma 4"; darda A|B); B'ye basınca etiket altyazının hemen üstünde, 1,4 sn.

**5. Kontrast ve egui yazı gerçeği.**
- `--text3` #76746F, `.btn em` bedel yazısında #1F1F22 üstünde **3,5:1**: ilke 4 "bedel söylenir" derken en okunmaz renkte söylüyordu. r2: bedel `--text2` (6,4:1), `--text3` #8A8883 (4,6:1).
- egui'de ipucu (hinting) ve alt-piksel yumuşatma yok; 12 px/400 gri yazı koyu zeminde bulanık. r2: en küçük boyut 13 px, ikincil 13/18. `kbd` 11 → 12 px.
- Hover `.r.hov` #1A1A1D/#141416 = 1,06:1, görünmez → #1E1E21. Açık temada seçili menü #ECEAE5/#F6F5F2 = 1,1:1 → kalın yazı + 2 px çizgi. Kapalı anahtar #D6D3CD beyazda 1,49:1 (bileşen için 3:1 gerekir) → 1,5 px #8F8B84 kenar + koyu düğme.

## 3. Diğer bulgular
- **Veri çelişkisi (sahte durum):** Ayarlar'da Flash-Lite "Çalışıyor", Flash "Anahtar reddedildi" ama ikisi aynı Gemini anahtarı; ayrıca Flash'ta 18 istek kalmış. Anahtar sağlayıcıya, hak modele aittir. r2: "Model sırası" ve "Bağlantılar" ayrı listeler.
- **Yenilenme saati yanlış:** Gemini hakkı Pasifik gece yarısı yenilenir; TR'de yazın 10.00, kışın **11.00**. Aralık mockup'ında "10.00" yazıyor. Veriden hesaplanmalı.
- **Anahtar config.toml'a yazılamaz** (elle yazılan, programın dokunmadığı dosya). İlk açılış anahtarı oraya yazıyor gibi. Açık soru olarak işaretlendi.
- **"Anahtar çalışıyor · bugün 1000 istek hakkı var":** tek istek bunu bilemez; tablodan geliyor. r2: yalnız "Anahtar çalışıyor."
- **Durum gürültüsü:** başlatıcıda 4 satırın 3'ü "Türkçe hazır". r2: yalnız istisna yazar (%40 · durdu, 2 çeviri, YouTube altyazısı).
- **Bildirim yığını tanımsız:** şerit `top:16px`, üst krom `top:14px`, kart `top:16px`: aynı anda üçü üst üste biner. r2: tek sütun, krom açıksa onun altından.
- **Geri sayım çubuğu** (`.card .meter`) baskı yaratır; kaldırıldı. "Listeye ekle" → "Sonra izle".
- **Altyazı kalkışı 160 ms kaydırma** okunan yazıyı gözün altından kaydırır ve her karede libass yeniden dizer. r2: kalkış o anki satır bitince, sıçrayarak.
- **Kullanıcının mpv betikleri (uosc) gömülü mpv'de** kendi OSC'sini çizer ve tuşları yakalar: iki krom, çakışan tuşlar. Gömülü örnekte `osc=no`, `input-default-bindings=no`, `input-vo-keyboard=no`; betikler yalnız harici mpv seçeneğinde.
- **Klavye:** Türkçe Q'da `+` Shift+4; egui `Key::Plus` düzene göre değişebilir. Boyut için metin olayından `+`/`-` ve `Ctrl+=`/`Ctrl+-` ikisi de. Odaklı egui düğmesi Boşluk'u yutar: oynatıcıda düğmeler odak almamalı.
- **Ölçü tutarsızlığı:** belge satır 64 px diyor, CSS 72 px; kutu 356 px. r2: 64 ve 360.
- **Terimler:** "Konuşma metni / Konuşmadan yazıya / Konuşma tanıma" ve "Motorlar" sayfasında modeller. r2 sözlüğü: *model* (Flash-Lite, Gemma 4), *bağlantı* (Gemini anahtarı, Ollama), *çevrilen metin* (YouTube altyazısı / otomatik altyazı / konuşma tanıma), *çeviri* (çıktı). "Motor" arayüzde yok.
- **Metinler:** "sonra Ayarlar'dan değişir" → "değiştirebilirsin"; "bugünlük doldu" → "bugünkü hakkı bitti"; "Tüm video" → "Tümünü çevir"; "ücretsiz günlük kota" → "ücretsiz günlük hak".

## 4. İlk haftada eksik durumlar (r2'de olanlar ✓)
- ✓ Deneme bitti → seç. ✓ Yerel model durdu (Ollama kapalı) + [Yeniden dene]. ✓ Konuşma tanıma ile Gemma 4 ekran kartına sığmıyor: sırayla.
- libmpv bulunamadı → harici mpv'ye düşüldüğü tek satırla söylenmeli.
- Bağlantı sorunları: üyelere özel, yaş sınırlı, canlı yayın, Shorts, oynatma listesi bağlantısı, video kaldırılmış → başlatıcıda, alanın altında tek satır.
- Ağ yavaş: **video tamponlanıyor** ile **çeviri bekleniyor** karışmamalı (ilki oynatıcı ortasında, ikincisi altyazı yerinde).
- Çevrilmemiş yere atlama: "Bu kısım öne alındı · çevriliyor".
- Gelen bağlantı oynayan videonun kendisiyse kart yok, "Bu video zaten açık" 1,4 sn.
- Pencere kapanırken çeviri sürüyorsa: sormadan durur, bir sonraki açılışta "%40 · durdu".
- `⋯` menüsü: önceki çeviriye dön, yeniden çevir, konuşma tanımayla yeniden yaz, önbellekten sil.

## 5. egui uygulanabilirliği
Hepsi özel çizimle mümkün: kesikli hat = döngüde dikdörtgen; gradyan scrim = mesh köşe renkleri; gölge = epaint `Shadow`. Pahalı olan tek şey altyazı kaydırma animasyonuydu (kaldırıldı). Bekleme yazısı egui'de çizilirse mpv kutusuyla aynı geometri ve %70 siyah kullanılmalı; daha tutarlısı mpv `osd-overlay` (ASS) ile aynı libass'te çizmek.

## 6. Tasarımcıyla ayrıştığım yerler
- **Amber**: kullanıcı kararıyla düştü; ben de ayrıca anlam çakışması yüzünden bırakırdım.
- **Yeşil "çalışıyor" noktası**: sağlıklı durum sessiz olmalı; nokta yalnız hatada.
- **Altyazı kalkışı animasyonu**: okunan metin hareket etmemeli; satır sınırında sıçrama.
- **OSD konumu**: sol üst değil, altyazının üstü.

## 7. Açık sorular (kullanıcı)
1. Anahtarlar nerede: sistem anahtarlığı (Secret Service / Windows Credential Manager) mı, `subtitle-overrides.toml` yanında 0600 izinli ayrı makine dosyası mı? config.toml elle yazılırsa o mu kazansın?
2. Renksiz (A) mi, tek vurgu mu (B kobalt / C zeytin)?
3. YouTube küçük resimleri indirilsin mi (ağ isteği, önbellek boyutu)?
4. Kalite puanları (7,94 vb.) arayüzde gösterilsin mi? Öneri: yalnız Ayarlar'da, "ölçüm" etiketiyle; oynatıcıda değil.
