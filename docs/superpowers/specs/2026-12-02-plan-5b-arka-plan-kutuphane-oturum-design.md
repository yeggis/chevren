# chevren v2 — Plan 5b: arka planda çeviri, kütüphane ızgarası, YouTube oturumu

Tarih: 2026-12-02. Durum: kullanıcı onayı bekliyor.
Üst belge: `2026-12-01-plan-5-arayuz-design.md` (tasarım sistemi, metin kuralları, karşı hedefler aynen geçerli). Çelişkide bu belge kazanır.
5a belgesindeki eski "5b" listesi (A/B karşılaştırma, "Buradan ~3 dk dene", `O` satırı, AccessKit, `?` sayfası, açık tema cilası) **Plan 5c**'ye kaydı.

## 1. Neden

İlk gerçek kullanımda üç sorun çıktı:
- Videodan geri dönünce çeviri bitmiş gibi davranılıyor ("Yarım kaldı"). Oysa kullanıcı "Durdur" demediyse çeviri sürmeli, ana ekran da sürdüğünü göstermeli.
- Son izlenenler listesi küçük, pencerenin alanını kullanmıyor. YouTube/Netflix gibi büyük küçük resimler bekleniyor.
- YouTube IP'ye "bot değilim" engeli koyunca video hiç açılmıyor. Kullanıcı terminale ya da yt-dlp ayarına gitmeden, tarayıcısındaki oturumla aşabilmeli.

## 2. Hedefler

1. **Çeviri arka planda sürer.** Oynatıcıdan çıkmak çeviriyi durdurmaz. Yalnız kullanıcının "Duraklat" ya da "İptal" demesi durdurur.
2. **Tek kuyruk.** Aynı anda tek çeviri çalışır (8 GB ekran kartı: Whisper ile yerel model birlikte sığmaz, Gemini kotası paralel yanmaz). Açılan/izlenen video kuyruğun başına geçer, diğeri "Sırada" bekler.
3. **Uygulama kapanıp açılınca** "Çevriliyor" ya da "Sırada" olanlar kendiliğinden sürer. "Duraklatıldı" ve "İptal edildi" bekler.
4. **Kart durumları ve düğmeleri** (video başına):
   - Durum: `Çevriliyor · %62`, `Sırada`, `Duraklatıldı · %40`, `İptal edildi · %40`, `Hazır`, `Hata: …` (kısa, Türkçe).
   - **Duraklat / Sürdür** (tek düğme, yer değiştirir): çeviri bekler, kuyruktaki yerini korur.
   - **İptal**: çeviri kuyruktan çıkar, kendiliğinden sürmez. Yarım altyazı **silinmez** (kullanıcı o an karar vermeye zorlanmaz; birkaç on KB). Sonra "Sürdür" ile kaldığı yerden devam edilebilir.
   - Silmek ayrı, bilinçli adım: kartın `⋯` menüsü (5a'daki onaylı silme).
   - "Yarım kaldı" metni kalkar.
5. **Kütüphane ızgarası** (başlatıcının son izlenenler bölümü):
   - 16:9 büyük küçük resimli kartlar. Sütun sayısı pencereye göre (kart en az ~260 pt; geniş ekranda 4–5, dar pencerede 2, çok darda 1).
   - **Sıkı yerleşim (kullanıcı kararı):** alanı olabildiğince küçük resimler kaplar. Kartlar arası boşluk az (yatay ~8 pt, dikey ~12 pt; kenar boşluğu ~16 pt). Sütunlar kalan genişliği paylaşır; satır sonunda büyük boş alan kalmaz. Resmin altındaki bilgi bloğu kompakt: başlık + durum/düğme satırı en çok 3 satır, aralar 2–4 pt. Kompakt ama sıkışık değil: düğmeler en az 28 pt tıklama alanı, metinle aralarında en az 6 pt.
   - Resmin sağ altında süre. Alt kenarında ince çizgi: çevrilen kısım (5a biçim dili: çevrilmiş düz, çevriliyor kesikli). Kaldığın yer, imleç kartın üstüne gelince görünür (izlenen kısım 4 px dolu).
   - Resmin altında: başlık (en çok 2 satır, taşan `…`), durum satırı + düğmeler, sağda `⋯`.
   - Düğmeler resmin üstüne binmez; durum satırında, metinle aynı hizada, sıkışmadan durur. Dar kartta önce metin kısalır, düğmeler küçülmez.
   - Karta tıklamak oynatır (kaldığın yerden). Düğmeler tıklamayı karta geçirmez.
   - Boş kütüphane, yükleniyor ve küçük resim yok durumları tasarlanır (gri yer tutucu + başlık).
6. **YouTube oturumu (çerez)**, güvenli ve sürtüşmesiz:
   - chevren çerez **kopyalamaz, saklamaz**: yt-dlp'ye her çağrıda `--cookies-from-browser <tarayıcı>[:<profil>]` verir; mpv'ye (gömülü ve harici) aynı değer `ytdl-raw-options` ile gider. Elle verilen `cookies.txt` yalnız yolu olarak saklanır; içeriği okunmaz, kopyalanmaz.
   - Kurulu tarayıcılar ve profiller kendiliğinden bulunur: Zen, Firefox, LibreWolf, Chromium, Chrome, Brave, Vivaldi (Linux yolları; Windows'ta yt-dlp'nin bildiği varsayılanlar).
   - **Otomatik:** yt-dlp çıktısında bot/giriş engeli tanınır (`Sign in to confirm`, `--cookies-from-browser` ipucu). İlk seferde tek kutu: "YouTube giriş istiyor. Zen oturumunu kullanayım mı?" (profil seçilebilir) → Evet: seçim `app.toml`'a yazılır, aynı video hemen yeniden denenir; bir daha sorulmaz. Hayır: hata kalır, Ayarlar'a yol gösterir. (Kullanıcı kararı: bir kez sor.)
   - **Elle:** Ayarlar'da "YouTube oturumu" bölümü: Kapalı / Tarayıcıdan al (bulunan profiller listesi) / `cookies.txt` dosyası seç. **Dene** düğmesi tek istekle (bilinen kısa bir video, `--simulate`) çalışıp çalışmadığını söyler.
   - Çerez değeri, dosya içeriği ya da profil yolu ayrıntısı hiçbir log'a, hata metnine, `CHEVREN_DEBUG` çıktısına girmez (yalnız "tarayıcı oturumu: zen" düzeyi).
   - CLI de aynı ayarı kullanır (`app.toml` → `Config`), böylece `chevren <URL>` terminalde de geçer.

## 3. Karşı hedefler

- Çeviri kullanıcı istemeden durur ya da "Yarım kaldı" gibi bitmiş gibi görünür.
- İki çeviri aynı anda yerel modeli/VRAM'i paylaşır.
- Tarayıcı verisine kullanıcının ilk onayı olmadan dokunulur; çerez diske kopyalanır ya da log'a düşer.
- Kart düğmeleri küçük resmin üstüne biner ya da dar pencerede üst üste biner.
- Arka plan çevirisi açık videonun oynatımını takılttırır (arayüz iş parçacığında bekleme yok; 5a'daki vsync ve async mpv kuralları).

## 4. Yaklaşımlar

- **A (seçilen): arayüz sahipli tek kuyruk.** `gui/queue.rs`: video başına durum (Running/Queued/Paused/Cancelled/Done/Failed) + sıra. Kuyruk, oturumdan (session) ayrı bir "çevirmen" yürütür. Oynatılan video açıkken çeviri oynatıcıya bağlı koşar (bugünkü gibi: izlenen yer öncelikli). Oynatıcıdan çıkınca aynı video oynatıcısız (`no_play`) koşuya devredilir ve önbellekteki ilerlemeden sürer (Plan 2/4'ün kaldığı yerden sürdürme anahtarı). Durum `meta.json`'da kalıcı (yeniden açılışta sürdürme için).
- B: her video için ayrı süreç (`chevren <URL> --no-play` alt süreçleri). Basit ama VRAM/kota yarışı, süreç yönetimi, Windows farkı. Reddedildi.
- C: koşuyu hiç bölmeden oynatıcıyı koşudan ayırmak. Koşu bugün oynatıcının izlenen yerine göre çalışıyor; ayırmak `app.rs` akışını derinden değiştirir. Reddedildi; A'daki devir yeterli.

Arka planda çeviri baştan sona ilerler (oynatıcıdaki "yalnız gösterileni çevir" tasarrufu yok). Gemini'de video başına birkaç istek fazladan demek; kart bunu göstermez, model kutusundaki istek tahmini zaten var.

## 5. Kapsama yüzdesi

"%N" için önbellekte kapsama bilgisi gerekir (5a R9 kararı). `meta.json`'a `covered_secs` (çevrilen sürenin toplamı) ve `duration_secs` (5a'da eklendi) yazılır; yüzde = covered/duration. Koşu her pencere/grup yayınladığında günceller (kilitli, atomik; 5a'daki oku-değiştir-yaz yarışı burada kapatılır).

## 6. Uygulayıcıya bırakılanlar

- Kart ölçüleri, boşluklar, hover davranışı (5a tasarım tokenları içinde).
- Tarayıcı profil bulmanın ayrıntısı (profiles.ini okuma, Chromium `Local State`), yalnız profil adları gösterilir.
- Bot engeli metin eşleşmesinin listesi (testle sabitlenir).
- Kuyruğun koşu ile haberleşme biçimi (5a'daki `RunEvent`/oturum desenlerini izler).

## 7. Doğrulama

- Birim/entegrasyon: kuyruk durum geçişleri (duraklat/sürdür/iptal/yeniden başlatma), açılışta sürdürme, oynatıcıdan çıkınca devir (çeviri kesilmez, satır kaybı yok, satır kayması = 0 kuralı), kapsama yüzdesi, bot engeli tanıma, çerez argümanlarının yt-dlp ve mpv'ye gitmesi, çerezin log'a düşmemesi.
- Canlı (yerel Ollama `gemma4:e4b`, izole XDG, gerçek imleç `bengu-imlec` ile): video aç → 20 sn izle → geri dön → kart "Çevriliyor · %N" artıyor → ikinci video "Sırada" → Duraklat/Sürdür/İptal → uygulamayı kapat/aç → sürüyor. Izgara 3 pencere genişliğinde ekran görüntüsü.
- Çerez: Zen profiliyle "Dene" ve bot engelli bir bağlantıda otomatik akış (kullanıcının izniyle, tek seferlik).
- CI yeşil (Linux, Vulkan, Windows, Distros).
