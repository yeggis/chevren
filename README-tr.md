# chevren

chevren, YouTube altyazılarını anında çevirir; tam anlamadığın dildeki videoları izleyebilmen için. Bir videoda başlatınca çevrilmiş altyazı hemen görünür, geri kalanı sen izlerken arkada üretilir.

**Durum:** v2.0.0. Rust ile baştan yazıldı; v1 (Python) `v1-python` etiketinde. Bkz. [CHANGELOG.md](CHANGELOG.md) (İngilizce).

## Hızlı başlangıç

1. chevren'i **kur** (aşağıda); ayrıca `mpv` ve `yt-dlp` (Whisper için `ffmpeg`) gerekir.
2. **Bağlantıları kaydet:** `chevren setup` (bir kez; tarayıcının `chevren://` bağlantılarını açmasını sağlar).
3. YouTube düğmesi için **userscript'i kur** ("YouTube düğmesi" bölümü). İsteğe bağlı: doğrudan `chevren <URL>` da çalıştırabilirsin.
4. **Gemini anahtarını ekle:** `chevren config path` komutunun yazdığı dosyayı aç ve `[[engines]]` bloğundaki `api_keys` içine anahtarını yaz ("Ayar" bölümü). Ücretsiz anahtar: <https://aistudio.google.com/apikey>.
5. **İlk çalıştırma:** bir YouTube videosu aç ve chevren düğmesine bas ya da `chevren 'https://www.youtube.com/watch?v=...'` çalıştır. İlk altyazılar birkaç saniyede mpv'de görünür. Videoda altyazı yoksa chevren Whisper modelini (~574 MB) indirmek için bir kez sorar.

## Kurulum

### Arch Linux (AUR)

```sh
yay -S chevren          # Whisper için Vulkan desteğiyle derlenir
```

### Debian / Ubuntu / Fedora

[Releases](https://github.com/yeggis/chevren/releases) sayfasından `.deb` ya da `.rpm` dosyasını indirip paket yöneticinle kur (`sudo apt install ./chevren_*.deb` ya da `sudo dnf install ./chevren-*.rpm`). Bu paketler (ve yanlarındaki taşınabilir `chevren-*-x86_64-linux.tar.gz`) yalnız CPU derlemesidir ve AVX2'li (2013 ve sonrası) her x86-64 işlemcide çalışır. GPU'lu Whisper için kaynaktan derle ya da AUR paketini kullan.

### Kaynaktan

`PATH` üzerinde [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) ve [`mpv`](https://mpv.io) gerekir.

```sh
cargo install --path . --features cuda   # NVIDIA GPU (Whisper için önerilir)
cargo install --path .                   # yalnız CPU: her yerde çalışır, Whisper yavaştır
```

Whisper'ı derlemek için `libclang` (ve `cmake`) gerekir. `libclang` yoksa klonunda git'e girmeyen bir `.cargo/config.toml` oluşturup hazır bağlamaları kullan:

```sh
mkdir -p .cargo && printf '[env]\nWHISPER_DONT_GENERATE_BINDINGS = "1"\n' > .cargo/config.toml
```

### Kaldırma

Programı paket yöneticinle kaldır (`sudo pacman -R chevren`, `sudo apt remove chevren`, `sudo dnf remove chevren` ya da `cargo uninstall chevren`). Paket yöneticisi kişisel verine dokunmaz. Önbelleği, Whisper modellerini, config'i ve `chevren setup`'ın yazdığı dosyaları silmek için programı kaldırmadan **önce** şunu çalıştır:

```sh
chevren uninstall-data          # her şeyi boyutlarıyla listeler, y/N sorar
chevren uninstall-data --yes    # soru sormaz
```

### Sistem gereksinimleri

- `PATH` üzerinde `yt-dlp`, `mpv` (cam altyazı kutusu için `gpu-next` video çıkışıyla) ve Whisper için `ffmpeg`/`ffprobe`.
- Whisper GPU derlemeleri: `--features cuda` derleme sırasında CUDA araç takımı ve `cmake` ister; `--features vulkan` için `cmake`, Vulkan başlıkları ve `glslc`/`shaderc` gerekir. Varsayılan derleme yalnız CPU kullanır: her yerde çalışır ama varsayılan modelde gerçek zamandan çok yavaştır; CPU'da kalacaksan daha küçük bir model seç (`model = "small"`).
- Pencere (`chevren` argümansız) videoyu `libmpv` ile kendi içinde oynatır (Linux: `libmpv.so.2`, çalışma anında aranır; Arch'ta `mpv` ile gelir, Debian/Ubuntu'da `libmpv2`, Fedora'da `mpv-libs`). Yoksa ya da "Videoyu harici mpv'de aç" açıksa video sıradan bir mpv penceresinde açılır ve pencere bunu söyler ("Video ayrı pencerede açıldı."). Windows'ta pencere çeviriyi yürütür ama video henüz oynatmaz (bunu söyler, altyazı önbelleğe yazılır); orada terminal komutunu kullan.
- Disk ve bellek: varsayılan model diskte ~574 MB. Yazarın makinesinde (RTX 2070, 8 GB) bir çalışma Whisper için yaklaşık 1,1 ile 1,7 GB ek GPU belleği kullandı (masaüstünün kendi 2,5 GB'ıyla birlikte tepe 3,6 GB; mpv'nin cam kutusu da oynarken 4,2 GB), kartın sınırının çok altında.

## Ayar

Ayar dosyasının yerini `chevren config path` ile öğren. İlk çalıştırmada yorumlu varsayılanlarla oluşturulur. En az bir `[[engines]]` bloğu ekle; motorlar sırayla denenir, model ve anahtarlar arasında yedekleme yapılır:

```toml
source_lang = "en"
target_lang = "tr"

[[engines]]
kind = "gemini"
# Önce hızlı model, diğerleri yedek. Ücretsiz katmanda yavaş modeller istek başına bir dakikadan fazla sürebilir.
models = ["gemini-3.5-flash-lite", "gemini-3.6-flash"]
# Yedek anahtarlar yalnızca farklı bir Google Cloud projesinden geliyorsa kota ekler (limitler proje başınadır).
api_keys = ["YOUR_GEMINI_KEY"]
# Gemini düşünme seviyesi; boşsa istekte gönderilmez. Bazı modeller "minimal" kabul etmez.
thinking = "low"
# İstek başına zaman aşımı (sn, varsayılan 40); dolunca sıradaki modele geçilir.
timeout_secs = 40

# OpenAI uyumlu yerel sunucu (ör. Ollama)
[[engines]]
kind = "openai_compat"
base_url = "http://localhost:11434/v1"
models = ["YOUR_MODEL_NAME"]
# Yerel düşünen modelde `thinking`, `reasoning_effort` olarak gönderilir (ör. "none").
# thinking = "none"
api_keys = []
```

**İstek sınırları.** Gemini ücretsiz katmanını token değil istek sayısı sınırlar (model başına dakikalık ve günlük). chevren istekleri sıraya koyar: 429 yemek yerine boş hak bekler, günlük istekleri anahtar ve model başına önbellek klasöründeki `request-usage.json` dosyasında sayar (yalnız anahtarın kısa özeti tutulur, anahtarın kendisi asla; gün Pasifik saatiyle gece yarısı sıfırlanır) ve günlük hakkı biten modeli atlar. Dakikalık sınır bildiren 429 beklenip (en çok 60 sn) yeniden denenir; günlük 429 o modeli o günlük emekli eder. Hazır ücretsiz katman değerleri: `gemini-3.5-flash-lite` dakikada 15 / günde 500, `gemini-3.6-flash`, `gemini-3.8-flash` ve `gemini-2.5-flash` 5 / 20; diğer modeller sınırsız. Planın farklıysa motor başına değiştir (`0` sınırsız demek; noktalı model adları tırnak ister):

```toml
[engines.rpm]
"gemini-3.6-flash" = 10
[engines.rpd]
"gemini-3.6-flash" = 0
```

Her motorun bir **profili** vardır: isteklerin büyüklüğünü ve ne kadar bekleneceğini belirler. Bulut hizmetinin kotası vardır, bu yüzden az ve büyük istek ister; yerel modelin kotası yoktur ama satır başına yavaştır, bu yüzden küçük istekler (ilk altyazı çabuk gelsin, GPU Whisper ile paylaşılıyor) ve uzun zaman aşımı ister.

| | `cloud` | `local` |
|---|---|---|
| Ne zaman | geri kalan her şey | `base_url` sunucusu kendi makinen ya da ağındaki bir adres olan `openai_compat`: `localhost`, `127.0.0.0/8`, `0.0.0.0`, `::1`, `10/8`, `172.16/12`, `192.168/16`, link-local, `*.local`, `*.lan` |
| `first_batch_lines` | 8 | 4 |
| `batch_lines` | 120 | 20 |
| `timeout_secs` | 40 | 180 |
| `rpm` / `rpd` | Gemini için hazır ücretsiz katman tablosu | yok |

Motor başına `profile = "local"` ya da `"cloud"` (algılamayı ezer; ör. başka makinedeki sunucu), `batch_lines`, `first_batch_lines` ve `timeout_secs` yazılabilir. Öncelik: motor alanı, sonra profil varsayılanı. Üst düzey `batch_lines` / `first_batch_lines` eskisi gibi çalışır ve **bulut varsayılanıdır**: bulut motorlarında 120 / 8 yerine geçer, yerel motora asla uygulanmaz (kotalı hizmet için yazılmıştı; yerel motoru ayarlamak için kendi bloğuna yaz). İstekler listedeki ilk motora göre boyutlanır; bir istek `batch_lines` değeri daha küçük bir motora düşerse oraya en çok o büyüklükte ardışık parçalar halinde gider (her parçanın bağlamı önceki satırlardır; hiçbir satır kaymaz ya da atlanmaz). `k` parçalı bir toplu iş toplam `6 + k` isteğe kadar harcayabilir (tek ortak sınır, hatalar dahil); parçalar toplu işin ulaştığı motordan başlar, yani hata veren bulut motoru her parça için yeniden denenmez. **Sıra önemlidir:** yerel motor başta, bulut yedekteyse istekler yerel motora göre boyutlanır ve Gemini'ye küçük istekler gider; kota önemliyse bulut motorunu başa koy. `chevren usage` her modelin profilini gösterir.

Daha az istek harcamak için çeviri büyük gruplar halinde gider (`batch_lines`, varsayılan 120; ilk altyazı çabuk gelsin diye ilk istek küçük kalır, `first_batch_lines = 8`) ve izleme noktasının bir dakikadan fazla ilerisindeki Whisper pencereleri bekletilip birlikte çevrilir; izlenen pencere asla bekletilmez.

`CHEVREN_DEBUG=1` çalışma sonunda bir istek özeti basar (model başına istek, 429, bekleme).

**Gizlilik uyarısı:** Gemini ücretsiz katmanında gönderdiğin metinler (altyazılar) Google tarafından ürünlerini geliştirmek ve modelleri eğitmek için kullanılabilir. Bu seni ilgilendiriyorsa ücretli anahtar ya da yerel motor kullan. Ayar dosyasını kimseyle paylaşma; API anahtarların içinde.

### Altyazı görünümü

Altyazılar varsayılan olarak mpv'nin kendi çizdiği düz, yarı saydam siyah bir kutu üzerinde durur (YouTube altyazıları gibi); kutu metinle birlikte çizilir, bu yüzden metinden geri kalmaz. Deneysel `glass` ve `apple` presetleri bunun yerine yuvarlak kutuyu küçük bir GLSL gölgelendiriciyle (mpv `--vo=gpu-next`; `glass` metnin arkasını da bulanıklaştırır) çizer ve boyutunu ölçülen altyazı metninden hesaplar (yazı tipi `fc-match` ile bulunur; yoksa genişlik tahmin edilir). `preset` ile hazır bir görünüm seç; diğer anahtarlar preset'in üzerine yazar.

| preset | görünüm |
|---|---|
| `flat` (varsayılan) | Inter SemiBold, video yüksekliğinin %4,2'si, mpv'nin kendi kutusu, %62 siyah, 0,3 em iç boşluk, köşeli |
| `glass` (deneysel) | Inter SemiBold, %4,2, siyah %45 ton, 24 px bulanıklık, beyaz %15 kenar, 0,5 em köşe; gölgelendirici kutusu metinden bir video karesi geri kalabilir |
| `apple` (deneysel) | Inter Medium, %4,4, siyah %70 yuvarlak kutu, bulanıklık yok; `glass` ile aynı bir kare gecikme |
| `netflix` | kalın sans, %4,6, kutu yok, siyah gölge |
| `classic` | mpv'nin köşeli kutusu, %75 siyah, boyut 30 (preset öncesi görünüm) |

```toml
[subtitle]
preset = "flat"             # "flat", "glass", "apple", "netflix" ya da "classic"
font = "Inter SemiBold"     # mpv/fontconfig'in bildiği bir yazı tipi
font_size = "4.2%"          # video yüksekliğinin yüzdesi ya da 720 piksel yüksekliğe göre sayı (30)
text_color = "#FFFFFF"      # #RRGGBB
text_opacity = 1.0          # 0.0-1.0
background_color = "#000000"  # kutunun tonu
background_opacity = 0.45   # 0 = ton yok
box = true                  # false: kutu yok
corner_radius = 0.5         # em (yazı boyunun katı), 0-2
padding_x = 0.7             # em, 0-3
padding_y = 0.3             # em, 0-3
blur = 24                   # 0-40; kutunun arkasındaki videonun bulanıklığı
border_opacity = 0.15       # cam kutunun ince beyaz kenarı
edge = "shadow"             # "none", "outline" ya da "shadow"
position = "bottom"         # ya da "top"
margin = 24
controls_px = 100           # oynatıcı kontrol çubuğunun gerçek piksel yüksekliği
```

Videoda altta gömülü altyazı varsa `position = "top"` dene. Cam kutu çalışan bir GPU çıktısı (`gpu-next`) ister; yoksa ya da gölgelendirici yüklenemez/derlenemezse chevren stderr'e bir kez uyarı yazar ve mpv'nin kendi köşeli kutusuna döner. `preset = "classic"` ile `blur > 0` eskisi gibi altyazının arkasında tam genişlikte bir şeridi bulanıklaştırır.

Geçersiz renk, opaklık, boyut ya da seçenek açık bir mesajla durdurur. Eski anahtarlar `style`, `back_color`, `margin_y` hâlâ okunur; ikisi birden varsa yenisi geçerlidir.

**İzlerken.** Altyazı görüntüden olabildiğince az yer kaplar: siyah bantlı (letterbox) pencerede alttaki bantta, kontrol çubuğunun hemen üstünde durur ve hiç oynamaz; aksi halde `margin` yüksekliğinde kalır ve yalnız kontrol çubuğu görünürken (fare pencerede hareket ediyor ya da alt kenara yakın duruyor) çubukla gerçekten çakışırsa tam çakışma kadar yukarı kalkar. `controls_px` çubuğun gerçek piksel yüksekliğidir (uosc: yaklaşık 95). `r` / `R` altyazıyı yukarı / aşağı, `G` / `F` büyütür / küçültür (mpv'nin altyazı konumu ve ölçeği için kullandığı tuşlar); yeni değer ekranda kısa süre görünür. Değerler bir sonraki video için `config.toml`'ın yanındaki `subtitle-overrides.toml` dosyasında saklanır (anahtarlar `margin`, `font_size`; config'e dönmek için dosyayı sil). chevren `config.toml` dosyasını kendisi hiç değiştirmez.

### Altyazı yerleşimi

Çevrilen cümleler profesyonel altyazı kurallarına (Netflix Timed Text) göre yerleştirilir: en çok 2 satır, satır başına 42 karakter; uzun cümleler üç nokta kullanılmadan ardışık kısa altyazılara bölünür; satırlar noktalamada ve bağlaçtan önce kırılır; zamanlar özgün altyazı sınırlarına oturtulur; ekranda en az 1 sn, en çok 7 sn kalır. Çeviri isteği modele kısa ve öz yazmasını söyler (saniyede ~17 karakter); yine de çok hızlı okunan altyazılar için uyarı görmek istersen `CHEVREN_DEBUG=1` kullan.

```toml
[layout]
max_lines = 2
max_chars_per_line = 42
max_cps = 17
min_duration_ms = 1000
max_duration_ms = 7000
chain_gap_ms = 500      # bundan kısa boşluklar kapatılır (altyazılar bitişik olur)
```

### Whisper (altyazısız videolar)

Videoda kullanılabilir altyazı yoksa chevren sesi yerel bir Whisper modeliyle kendisi dinler ve duyduğunu çevirir. Yalnızca YouTube'un otomatik altyazısı varsa önce o başlar (hızlı), Whisper pencereleri bittikçe sonraki bölümleri onunla değiştirir. Yalnızca ekrana gelmek üzere olan ve Whisper'ın henüz kapsamadığı birkaç altyazı satırı çevrilir; Whisper'ın değiştireceği satırlara istek harcanmaz; ekrandaki altyazı cümle ortasında değişmez. Yerel ses ya da video dosyası da olur (`chevren konusma.mp3`): tek kaynak dosyadır, `ffmpeg` (süre için `ffprobe`) gerekir.

```toml
[whisper]
enabled = true                    # false: altyazısız videolar hata ile durur
model = "large-v3-turbo-q5_0"     # `chevren model list`
use_gpu = true                    # --features cuda ya da vulkan ile derlendiyse GPU
window_secs = 30                  # her adımda çözümlenen ses (ilk adım 10 sn)
lookahead_secs = 120              # izleme noktasının ne kadar ilerisi çözümlenir
```

Whisper için `ffmpeg` PATH'te olmalı. Model ilk kullanımda iner (terminalde önce sorar). GPU hızı için `--features cuda` (NVIDIA) ya da `--features vulkan` ile derle; varsayılan derleme CPU kullanır ve yavaştır.

RTX 2070 (8 GB), CUDA derlemesi, varsayılan model `large-v3-turbo-q5_0`, gerçek YouTube videolarında ölçüldü:

| Durum | İlk altyazı | Tüm video |
|---|---|---|
| Hiç altyazı yok (3,3 dk konuşma), yalnız Whisper | 6,6 ile 7,2 sn | 15 ile 20 sn'de çözümlenip çevrildi |
| Yalnız otomatik altyazı (2 dk video), önce o, sonra Whisper değiştirir | 3,9 sn | Whisper 15 sn sonra her yeri değiştirmişti |

İlk altyazı mpv'nin, yt-dlp'nin açılmasını, modelin yüklenmesini ve ilk çeviriyi içerir; tasarımdaki sınır 30 sn olduğundan varsayılan model kalır. 60 sn'lik oynatmada ekrandaki altyazı her 50 ms'de örneklendi: komşu altyazılar arasında boş an yok, video altyazının önüne geçmedi. Vulkan derlemesi ve CPU hızı henüz ölçülmedi.

Whisper sessizlikte ya da müzikte metin uydurabilir ("Thanks for watching", tekrar eden satırlar). chevren bilinen kalıpları, tekrarları ve modelin kendisinin konuşma değil dediği parçaları eler; yine de ara sıra uydurma bir satır geçebilir: Whisper altyazısını kusursuz bir döküm değil, iyi bir yol gösterici say.

## Kullanım

```sh
chevren <URL>                       # çevir ve mpv'de izle
chevren <URL> --no-play             # yalnızca çevrilmiş .srt'yi önbelleğe yaz
chevren <URL> --from tr --to en     # ayardaki dilleri geçici olarak değiştir
chevren <file> --from en --to en    # yalnız yazıya dökme: aynı dil, çeviri yok, API anahtarı gerekmez
chevren <URL> --refresh             # bu videonun altyazısını baştan üret
chevren cache list                  # önbellekteki videoları listele ("Önbellek")
chevren usage [--json]              # model başına bugünkü istek, sınır, kalan ve kota sıfırlanma saati (takma ad: kota)
chevren config path                 # ayar dosyasının yolunu yazdır
```

`chevren usage` (ya da `chevren kota`) model ve anahtar başına (yalnız kısa özet kodu) bugünkü istek sayısını, ayarındaki ya da yerleşik ücretsiz katman tablosundaki dakikalık/günlük sınırı, kalan hakkı ve günlük kotanın ne zaman sıfırlandığını (Pasifik gece yarısı, yerel saatinle) gösterir. Sayı yerel bir dosyadan gelir ve yalnız chevren'in kendi isteklerini bilir: aynı anahtarı başka bir araç kullanıyorsa Google AI Studio'da daha yüksek bir sayı görürsün. Günlük kota 429'u alan model gün sonuna kadar "dolu" görünür. `--json` aynı veriyi betik ya da arayüz için sabit bir şemayla yazar.

İlk çevrilmiş satırlar birkaç saniyede mpv'de görünür; kalanı sen izlerken arkada gelir. Biten çeviriler önbelleğe alınır ve bir sonraki seferde anında açılır. Altyazı satırları tam cümle olarak gruplanıp birlikte çevrilir; cümleler askıda kalmaz (ayarda `max_group_lines`, varsayılan 4).

## YouTube düğmesi

Küçük bir userscript YouTube oynatıcısına chevren düğmesi ekler (sağ alt kontroller; oynatıcı çubuğu bulunamazsa yüzen bir düğme çıkar). Tek tıkla video durur ve o anki zamandan chevren'de açılır.

1. Zen'e (ya da herhangi bir Firefox/Chromium tarayıcıya) [Violentmonkey](https://violentmonkey.github.io/) kur.
2. Ham betik adresini açıp kurulumu onayla: <https://raw.githubusercontent.com/yeggis/chevren/main/userscript/chevren.user.js>
3. Tarayıcının `chevren://` bağlantılarını chevren'e verebilmesi için bir kez `chevren setup` çalıştır.

Betik ağ isteği yapmaz, veri toplamaz. Dosyadaki `@version` yükseldikçe Violentmonkey'nin olağan güncelleme denetimiyle kendini günceller. Tarayıcı `chevren://` bağlantılarını hangi programın açacağını sorarsa chevren'i seç.

## YouTube'dan tek tık

`chevren setup`, chevren'i kullanıcın için `chevren://` bağlantılarının işleyicisi olarak kaydeder (root gerekmez): `~/.local/share/applications/chevren-url.desktop` dosyasını yazar ve `xdg-mime default` çalıştırır. Sonra YouTube düğmesi videoyu, durdurduğun saniyeden mpv'de açar. `chevren setup --remove` geri alır. Yalnız Linux.

Kullanıcı başına tek pencere (Linux): chevren penceresi açıkken `chevren <URL>` ve `chevren://` bağlantıları ikinci bir program açmaz, o pencereye gider; pencere kapalıyken `chevren://` bağlantısı pencereyi o bağlantıyla açar. Seçenekli `chevren <URL>` (`--from`, `--to`, `--start`, `--no-play`, `--refresh…`) her zaman terminalde çalışır.

```sh
chevren setup                       # chevren:// bağlantılarını kaydet
chevren 'chevren://open?v=jNQXAC9IVRw&t=5'   # düğmenin yaptığı (t = başlangıç saniyesi)
chevren <URL> --start 90            # 90. saniyeden başla (mpv ve Whisper oradan başlar)
```

Bağlantılar sıkı doğrulanır: yalnız `open`, 11 karakterlik video kimliği ve isteğe bağlı `t` (0-86400) kabul edilir; gerisi reddedilir. Tarayıcı chevren'i başlatınca açık terminal olmadığından hatalar masaüstü bildirimi (`notify-send`) olarak gösterilir. Whisper ile çeviri istenen andan başlar, atlanan baş kısım sonradan tamamlanır.

## Pencere

Solda bir **kenar çubuğu** (pencere 900 px'ten darsa 64 px'lik simge şeridi) sayfaları taşır: **Kütüphane**, **İşler** (çalışan ve sıradaki çevirilerin sayısıyla; duraklatılmışlar sayılmaz), **Kota** ve altta **Ayarlar** (Ctrl+,); onun altında ilk modelin bugünkü kalan hakkı ("Bugün 412 / 500 hak kaldı"; yalnız sayılar biliniyorsa görünür). **İşler** sayfası arka plandaki çevirileri üç bölümde listeler: *Şimdi*, *Sırada* (kuyruk sırasıyla) ve *Bekleyenler* (duraklatılmış ya da hata vermiş); satırda küçük resim, başlık, kanal ve model, yüzde olarak ilerleme ve sağda sabit bir sütunda düğmeler (duraklat, sürdür, iptal; *Tümünü duraklat* başlıktadır) bulunur. Hata veren satır nedenini ve çaresini söyler — YouTube giriş hatasında *Oturumu ayarla* Ayarlar'ı açar. "Tüm kişisel verileri sil" çalışırken kenar çubuğuyla Ayarlar'dan çıkılamaz (bitince program kendiliğinden kapanır). Oynatıcı olmayan yerde (Windows) kart menüsü yine *Yeniden çevir* ve *Konuşma tanımayla yeniden yaz* sunar; videoyu yeniden sıraya koyarlar. Zaten çalışan ya da sıradaki bir video eklenirse hiçbir şey değişmez ve "Bu video zaten sırada." denir. Arayüz dilini değiştirince önceden gösterilmiş metinler (hata satırı, not) yapıldıkları dilde kalır; yenileri yeni dili izler. **Kota** sayfasında zincir sırasıyla her model için bir kart vardır: bugün kalan hak (büyük) ve günlük toplam ile bir çubuk, bugün kullanılan, dakikalık sınır, kotanın yenilenme zamanı (yerel saat, "11.00 · 7 sa 12 dk sonra") ve ölçülmüş kalite sırası. Hakkı biten model sıradakinin devralacağını söyler; yerel model *Sınırsız* gösterir; bilinmeyen sınır "—" olur (sayılar yerel sayaçtan gelir, hiç uydurulmaz). Kartlar eşit boydadır; içerik 640 px'ten darsa tek sütunda dizilir.

`chevren` argümansız çalışınca pencere açılır (`gui` özelliği, varsayılan açık). Açık video yokken **Kütüphane**'yi gösterir: başlıkta arama kutusu (başlık ve kanal adına göre; dar pencerede simgeye katlanır), 56 px'lik bağlantı çubuğu (açılışta odaklı; YouTube bağlantısını yapıştırıp Enter'a bas ya da doğrudan Ctrl+V yap) ve bölünmüş **İzle** düğmesi: Enter izler, Shift+Enter yalnız çevirir, yanındaki **⌄** izleme seçeneklerini açar — *Yalnız çevir*, *Çeviri yönü (bu video)* ("İngilizce → Türkçe" ve takas düğmesi; dil adları listeden seçilir, yalnız bu video için geçerlidir) ve *Şuradan başla* (dakika:saniye alanı; geçersiz süre düğmeyi kapatır ve nedenini söyler); oynatıcının olmadığı yerde (Windows) ana düğme **Çevir** olur ve videoyu altyazı dosyası için sıraya koyar. Çubuğun altında panoda YouTube bağlantısı varsa tek satırlık öneri görünür ("Panoda: … [Enter ile aç]"), sayılarıyla **Tümü / Sürüyor / Hazır / Sorunlu** süzgeç çipleri (sığmazsa yatay kayar) ve videolar: pencere genişliğine göre bir ila beş sütunlu kart ızgarası (kartlar satırı tam doldurur). Kart küçük resmi, süreyi ve küçük resmin boyunca ince bir çizgiyi (çevrilen yer düz, hâlâ çevrilen yer kesikli; fareyle üstüne gelince kaldığın yer kalın çizgiyle, oynat simgesi ve "12:40'tan sürdür" çipi), başlığı (iki satır), kanalı (20 px fotoğraf ya da renkli dairede baş harf, yanında ad; ada tıklamak kanalı tarayıcıda açar) ve bir durum çipini gösterir. Kanal ve süre kaydedilmeden önceki kayıtlar, Kütüphane açıkken bunları arka planda alır (önce küçük resimler, sonra kanal ve süre, en son kanal fotoğrafları; aynı kanalın fotoğrafı bir kez indirilip yeniden kullanılır, başarısız sorgu aynı oturumda yinelenmez); diskten bir dosyanın YouTube verisi olmadığından kartında düz bir resim üstünde dosya simgesi ve kanal yerinde "Yerel dosya" yazar. Küçük resimleri yalnız ekranda görünen kartlar yükler. Kütüphane boşken, yüklenirken ve önbellek okunamadığında ayrı birer ekran görünür. Oynatıcıdan çıksan da çeviri arka planda sürer, bir seferde tek video; her kart durumunu söyler (`Çevriliyor · %45`, `2. sırada`, `Duraklatıldı · %30`, `İptal edildi · %12`, hata nedeni, `Türkçe hazır`, `Henüz çevrilmedi`) ve duraklat, sürdür, iptal için küçük simge düğmeleri taşır (üstüne gelince adı görünür; sürdür, işi olmayan yarım çeviriyi de yeniden başlatır). Karta tıklamak videoyu kaldığın yerden oynatır. Karttaki `...` menüsü düğmenin üstünde açılır: sürdür ("12:40'tan sürdür") ve baştan izle (yalnız oynatıcı olan yerde), arka planda çevir (tamam değilse), yeniden çevir, konuşma tanımayla yeniden yaz, önceki çeviriye dön, altyazıyı (.srt) İndirilenler klasörüne dışa aktar ("Kaydedildi · ad" notu ve *Klasörü aç* düğmesi; ad doluysa " (2)" eklenir; İndirilenler klasörü yoksa sessizce başka yere yazmaz, hata verir), klasörü aç, YouTube'da aç ve kanalı aç (yalnız biliniyorsa) ve önbellekten sil: kutu her önbellekteki dili onay kutusuyla listeler, işaretlileri siler (hepsi işaretliyse küçük resim dahil bütün video gider), kalanı saklar. Kutu açıkken biten bir dil kutuda işaretsiz belirir; gösterilenlerin hepsi işaretliyken onaylarsan bütün video, ancak o arada başka dil gelmediyse gider; geldiyse yalnız gördüklerin silinir. Her öğenin ne yaptığı ipucunda yazar. Esc videodan çıkıp başlatıcıya döner.

İlk açılışta kullanılabilir bir çeviri yolu yoksa pencere nasıl çevireceğini sorar: **Bulut** (Gemini anahtarını yapıştır, Dene'ye bas; test geçmeden kaydedilmez) ya da **Bu bilgisayarda** (Ollama `localhost:11434` adresinde aranır, modelleri listelenir). Pencere önce bilgisayarına (ekran kartı ve bellek) bakar ve ona uyan seçenekle başlar: zayıf ya da olmayan kartta Gemini, güçlü kartta önerilen Ollama modeli seçili gelir; indirme boyutu düğmede yazar ("Kaydet ve başla · 6,6 GB indir"). Tıklamadan hiçbir şey inmez; kalite ölçümü olmayan model "ölçülmedi" etiketi taşır ve asla önerilmez. **Şimdilik geç** atlar: insan yazımı Türkçe altyazısı olan videolar yine açılır. Seçim `config.toml`'un yanındaki `app.toml` dosyasına yazılır (yalnız sahibi okur); `config.toml` hiç yeniden yazılmaz.

### Oynatıcı

Video oynarken pencerede yalnız video ve altyazı görünür. Fareyi oynat (ya da bir tuşa bas); kontroller belirir: üstte geri ve başlık, altta ilerleme çizgisi (oynatılan kısım 4 px dolu; üstünde çevrilmiş kısımlar için düz 2 px çizgi, çeviri sürerken kesikli), oynat, ses, `4:12 / 11:05`, çeviri sürerken "Çevriliyor · %58 · Durdur", model düğmesi (`Gemini 3.1 Flash-Lite`), `Aa` ve tam ekran. 2 saniye kıpırdamayınca kontroller ve imleç kaybolur. Kontroller açıkken altyazı üstlerine kalkar; hiçbir kutu altyazının iki satırını kapatmaz.

**Model kutusu** zincirindeki her modeli bir kez, sürümüyle (bulut ya da bu bilgisayarda), ölçülmüşse kalite ve hızıyla, bugün kalan hakla ve bir "Önerilen" (hakkı olan en iyi ölçülmüş model) işaretiyle, çeviri yönünü ve bedeliyle birlikte "Bu modelle yeniden çevir · ~N istek" düğmesini gösterir; varsa "Önceki çeviriye dön" de çıkar. **`Aa` kutusu** altyazı boyutunu, yüksekliğini ve kutuyu (yok / hafif / koyu) canlı videoda ayarlar; değerler `subtitle-overrides.toml` dosyasında saklanır. Kota, hata, yerel model ve konuşma modeli uyarıları sağ üstte şerit olarak çıkar. Video oynarken gelen bir bağlantı videoyu değiştirmez; küçük bir kart ("Şimdi aç" / "Sonra izle") sorar.

Tuşlar: Boşluk / K oynat-duraklat, Sol / Sağ 5 sn, J / L 10 sn, Yukarı / Aşağı ses, M sessiz, F tam ekran, C altyazı aç/kapa, `+` / `-` (ya da Ctrl+= / Ctrl+-) altyazı boyutu, Shift+Yukarı / Shift+Aşağı altyazı yüksekliği, Esc önce kutuyu kapatır, sonra videodan çıkar. Düğmeler klavye odağı almaz; Boşluk her zaman oynatır/duraklatır.

### Ayarlar

Kenar çubuğundaki **Ayarlar** düğmesiyle ya da Ctrl+, ile açılır; Esc geri döner. Kategoriler solda bir liste (1300 px'ten darsa içeriğin üstünde sarılı çipler). Sayfalar:

- **Bağlantılar:** Gemini anahtarları maskeli listelenir (en çok son dört karakter); her birinin altında bugünkü istek sayısı yazar; anahtar alanı yazdığını gizler, **Ekle**'den önce **Dene** (kota yemeyen model listesi çağrısı) gelir, silmeden önce sorulur. Ollama: adres (varsayılan `localhost:11434`), yüklü modeller ve eklemek için **Kullan**. Bağlantılar yalnız `config.toml`'daysa sayfa bunu söyler ve **Uygulamaya taşı** sunar; bu, bağlantıları `app.toml`'a kopyalar (`config.toml`'a dokunulmaz). Hangi dosyanın geçerli olduğu hep bir satırda yazar (bağlantısı varsa `app.toml` kazanır).
- **Model sırası:** bağlantılar ve modeller yukarı/aşağı ile sıralanır; her modelde ölçülmüş çeviri puanı ("ölçüm" etiketiyle, `assets/model-quality.json`) görünür. Puanlar başka hiçbir yerde gösterilmez.
- **Konuşma tanıma:** bir kutu bu bilgisayarda ne olduğunu söyler (ekran kartı, ekran belleği, bellek; açılışta arka planda taranır, **Yeniden tara** yineler; hiçbir şey dışarı gönderilmez). Altında iki liste: **bu bilgisayarda çeviri modelleri** (indirme boyutları doğrulanmış yerleşik bir katalogdan) ve **konuşma tanıma modelleri**. Her satırda bir radyo (çeviri modelini seçmek onu model sırasına ekler; konuşma modelini seçmek `app.toml`'a kaydeder), etiketler (*Önerilen*, *Zorlayıcı*, *Önerilmez*, *ölçülmedi*, *Kurulu*), ekran belleğine sığıp sığmadığını söyleyen bir not ve indirme düğmesi bulunur. Hiçbir model tıklamadan inmez. Çeviri modeli Ollama'nın kendi `/api/pull` uç noktasıyla, ilerleme satırı ve **İptal** ile indirilir; Ollama bulunamazsa düğme kapalıdır ve nedeni ipucunda yazar. Konuşma modeli ilerlemeyle iner, **Sil** önce sorar, **Model klasörü** klasörü açar. Seçtiğin konuşma modeli `app.toml`'a yazılır ve `config.toml`'daki `[whisper] model` değerini geçersiz kılar. Ekran belleği 8 GB ve altındaysa kutu, konuşma tanıma ile yerel çevirinin sırayla çalıştığını söyler. Ekran kartı olmayan ya da 4 GB'ın altındaki bilgisayarda ikinci bir kutu çevirinin bulutta daha iyi olduğunu söyler (**Anahtar ekle** Bağlantılar'a gider) ve küçük konuşma modeli `small-q5_1`'i önerir: düğmesi yalnız seçer (`whisper_model`'i kaydeder, bununla hiçbir şey inmez), kullanımdaysa *Seçili* yazar. Önerilen çeviri modeli Ayarlar'da da ilk açılışta da aynıdır: yalnız dil çiftin için ölçülmüş model önerilir ve Ollama model adı `:latest` ile ya da onsuz eşleşir. Başarısız indirme notunda hangi indirme olduğu (konuşma modeli ya da Ollama modeli) yazar.
- **Önbellek:** toplam boyut (arka planda ölçülür), **Klasörü aç**, **Temizle** (önce sorar; konuşma modelleri kalır).
- **Oynatma:** pano izleyici açık/kapalı (Linux; kullanıcı hizmetini kurar ya da kaldırır; başka sistemlerde satır devre dışıdır ve nedenini söyler), videoyu harici mpv'de açma (sonraki açılışta), varsayılan çeviri yönü (iki dili listeden seç; tek düğmeyle yer değiştir).
- **YouTube oturumu:** bu bilgisayarda bulunan tarayıcılar, her biri bir satır (aile, profil, birden çok varsa **Profil** menüsü); satırı seçmek hemen kaydeder. **Dene** tek bir yt-dlp isteği yapar, satır "Çalışıyor · 2 dk önce denendi" (ya da nedeniyle "Çalışmadı") der. "Listede yok mu?" bir profil klasörü alır (Flatpak, Snap, taşınabilir kurulum) ve hangi çerez dosyasının var olduğuna bakarak ailesini anlar, dosyayı açmaz; `cookies.txt` yolu ve "Kapalı" diğer seçeneklerdir. Canlı denemeyle doğrulanmamış tarayıcılar bunu ipucunda söyler; Windows'ta kilitli çerez deposu "Tarayıcıyı kapatıp yeniden dene" gösterir.
- **Görünüm:** tema (sistem, koyu, açık), arayüz dili (sistem, Türkçe, English), hareketi azalt ve **pencere opaklığı** (%100'den %80'e inen kaydırıcı, bırakınca kaydedilir; %100 altında saydam pencereyi destekleyen bir kompozitör ister); hemen uygulanır. Dil yeniden başlatmadan değişir; "Sistem" sistem dilini izler (`tr*` Türkçe, gerisi English). Pencerenin ve sonradan başlatılan komutların metnini değiştirir, çeviri yönünü değiştirmez; zaten çalışan bir pano izleyici (`chevren watch` ya da hizmet) yeniden başlatılana kadar başladığı dilde kalır.
- **Gelişmiş:** `chevren://` bağlantı kaydını yaz ya da kaldır (Linux; `chevren setup` ile aynı), ayar klasörünü aç ve **Tüm kişisel verileri sil…**: bir iletişim kutusu nelerin gideceğini boyutlarıyla listeler (önbellek, modeller ve veri, ayarlar ve anahtarlar, bağlantı ve hizmet kayıtları); onay sözcüğünü ("sil", İngilizce arayüzde "delete"; baştaki/sondaki boşluk ve büyük/küçük harf önemsiz, Türkçede hem "SİL" hem "SIL" kabul edilir) yazana kadar **Her şeyi sil** devre dışı kalır. Her yol önce denetlenir (mutlak, `..` yok, bir `chevren` klasörünün içinde; ev klasörüne asla dokunulmaz), biri denetimi geçemezse hiçbir şey silinmez ve program kurulu kalır. Onaylayınca önce çalışan çeviriler, model indirmeleri ve küçük resim yükleyici durdurulur, dosyalar ancak sonra silinir; böylece silinen klasörlere hiçbir şey yazılmaz. Bitince pencere hemen kapanır.

Hepsi `app.toml`'a yazılır (yalnız sahibi okur, atomik yazılır, `config.toml`'un yanındadır; klasörü `chevren config path` gösterir). Anahtarlar: `[[engines]]` (anahtarlı bağlantılar; varsa hem pencere hem CLI için `config.toml`'un `engines`'inin yerine geçer), `external_player`, `clipboard_watch`, `whisper_model` (Ayarlar'da seçilen konuşma modeli; katalogda olmayan ad yok sayılır), `theme` (`System`, `Dark`, `Light`), `ui_lang` (`system`, `tr`, `en`; bilinmeyen değer `system` okunur), `reduce_motion`, `window_alpha` (0,8 ile 1,0 arası, varsayılan 1,0; başka değerler sınırlanır), `default_from`, `default_to`, `[youtube]`, `youtube_asked`. Okunamayan dosya bildirilir, sessizce yok sayılmaz. Ağ denemeleri, indirmeler, silmeler ve hizmet kurulumu arka planda çalışır; pencere beklemez.

Uygulamanın kendi simgesi var: kurulumdan sonra başlatıcıda (`chevren.desktop`, Video kategorisi) ve pencere simgesi olarak görünür; simge boyları `assets/icon/` altındadır ve hicolor temasına kurulur.

## YouTube oturumu

YouTube bazen "Sign in to confirm you're not a bot" diye giriş ister. chevren, yt-dlp ve mpv'ye tarayıcı oturumunu verebilir; böylece video açılır. Çerezleri ve tarayıcı profilini asla okumaz, kopyalamaz, loglamaz. Çıktıda yalnız tarayıcı adı görünür; profil klasörü (ya da bir `cookies.txt` yolu) yt-dlp ve mpv'ye argüman olarak geçirilir, hiçbir yerde gösterilmez. `app.toml` dosyasına ekle (`config.toml`'un yanında; klasörü `chevren config path` gösterir):

```toml
[youtube]
kind = "browser"             # ya da "cookies_file" ve path = "/mutlak/cookies.txt"; varsayılan "off"
browser = "firefox"          # firefox, chrome, chromium, brave, vivaldi, edge
profile = "/home/sen/.config/zen/xxxx.Default"  # isteğe bağlı; Firefox ailesinde mutlak profil klasörü
label = "Zen"                # yalnız mesajlarda görünür
```

`CHEVREN_DEBUG=1` yalnız etiketi yazar ("tarayıcı oturumu: Zen"), hiçbir yol yazmaz. Pencereden de ayarlanır (Ayarlar, YouTube oturumu). YouTube giriş ister ve oturum kapalıysa pencere bir kez sorar ("YouTube giriş istiyor": bulunan ilk profili kullan, başkasını seç ya da "Hayır"); evet denirse aynı video yeniden açılır. Hayır dediysen ya da oturum açıkken engel sürerse yalnız Ayarlar düğmeli bir hata satırı çıkar. Penceredeki gömülü oynatıcı ayarı her yüklemede okur. Başarısız bir YouTube yüklemesi engel için 8 saniye içinde denetlenir.

## Pano izleyici

`chevren watch` (Linux, Wayland; `wl-clipboard` ve `notify-send` gerekir) ön planda bekler. Bir YouTube linki kopyalayınca bildirim "çevrilsin mi?" diye sorar ve "Aç" düğmesi gösterir; düğme `chevren <link>` komutunu başlatır. Bildirim 60 saniye ekranda kalır. Görünürken aynı linki yeniden kopyalamak bir şey yapmaz; süresi dolunca ya da kapatılınca linki yeniden kopyalarsan yine sorar; "Aç"a basınca aynı link 10 dakika sorulmaz. İzleyici başlarken panoda zaten duran link sorulmaz. Her oturumda arka planda çalışması için: `chevren setup --watch` bir systemd kullanıcı servisi (`~/.config/systemd/user/chevren-watch.service`) kurar ve başlatır; `chevren setup --watch --remove` durdurup siler. Bu komutu çalıştırmadıkça servis açılmaz.

## Önbellek

Her video önbellekte kendi klasörüne sahiptir (`chevren cache path <kimlik|URL|dosya>` yolunu yazar). Yerel dosyalar yola göre değil içeriğe göre tanınır (boyut + ilk ve son 1 MiB); dosyayı taşıyıp adını değiştirsen de altyazısı kaybolmaz. `<hedef>` yazan yere kimlik, YouTube bağlantısı (`watch?v=`, `youtu.be/`, `shorts/`) ya da yerel dosya yazabilirsin; bağlantılar ağa çıkmadan çözülür.

```sh
chevren cache list                                # kimlik, başlık, diller (✓ bitti, (kısmi) yarım), kaynak, boyut, güncelleme
chevren cache rm <hedef> [--lang tr]              # videoyu ya da yalnız bir dili sil
chevren cache clear [--yes]                       # hepsini sil (terminalde y/N sorar)
chevren cache path <hedef>                        # videonun önbellek klasörünü yazdır
chevren cache export <hedef> --lang tr out.srt    # önbellekteki .srt'yi kopyala
chevren cache restore <hedef> --lang tr           # önceki sürümü geri getir
chevren <URL> --refresh                           # bu video/dil önbelleğini silip baştan üret
chevren <URL> --refresh-whisper                   # yalnız Whisper kısmını yeniden yap, altyazı satırları kalsın
```

`--refresh`, son tamamlanmış sürümü `tr.prev.srt` olarak saklar; `cache restore` onu geri getirir (bir daha çalıştırırsan geri alınır). İçerik kimliğinden önce oluşan kayıtlar listede "eski" görünür ve taşınmaz.

Tüm çeviri anahtarları ve modelleri sınırına dayanınca (örneğin uzun bir videoda Gemini ücretsiz katmanı) chevren stderr'e tek bir uyarı yazar ve devam eder: kalan satırlar kaynak dilde kalır, sayısı sonda bildirilir.

**Devam etme.** Bitmeyen bir çalışma (çeviri kotası dolması, oynatıcının kapanması, kesilme) aynı `chevren <URL>` komutuyla sürdürülür: daha önce çözülmüş Whisper pencereleri yeniden çözülmez, çevrilmiş satırlar korunur, yalnız kaynak dilde kalan satırlar özgün zamanlarıyla çeviriye gönderilir. Kaynak dil ya da Whisper pencere uzunluğu değiştiyse devam edilmez (baştan başlar); `--refresh` ve `--refresh-whisper` eskisi gibi her zaman baştan başlar.

**Durdurma.** `SIGTERM`, `SIGINT` (Ctrl-C) ve `SIGHUP`, çalışmayı mpv'yi kapatmakla aynı şekilde bitirir: mpv kapanır, soketi ve geçici dosyaları silinir, o ana kadar çevrilen kısım önbellekte kalır (bitmiş sayılmaz), sonraki çalıştırma kaldığı yerden sürer. Çıkış kodu 143 / 130 / 129 (Windows: Ctrl-C, 130).

## Whisper modeli

Altyazısız videolarda konuşma tanıma yerel bir Whisper modeliyle yapılır (`ggerganov/whisper.cpp` ggml dosyaları, SHA-256 ile doğrulanır). Varsayılan `large-v3-turbo-q5_0` (~574 MB).

```sh
chevren model list                  # modeller, boyutlar, kurulu mu
chevren model get large-v3-turbo-q5_0   # indir (yarıda kalırsa devam eder)
chevren model path                  # varsayılan modelin dosya yolunu yazdır
```

Modeller chevren'in veri klasöründe `models/` altında durur.

## Çeviri kalitesi

Çeviri modellerinin ölçülmüş EN→TR kalitesi (2026-11-30): 3 videodan 60 satır, çıktılar karıştırılıp etiketlenerek iki Claude hakemince (Opus ve Sonnet; ikisi de birebir aynı sıralamayı verdi) kör puanlandı. Kanıt ve yöntem: [`docs/quality/2026-11-30-en-tr/`](docs/quality/2026-11-30-en-tr/README.md). `chevren usage` her modelin puanını gösterir.

| model | genel /10 | sıra | biçim tamam | 20 satır süresi (sn) |
|---|---|---|---|---|
| gemini-3.5-flash-lite | 7,9 | 1 | 3/3 | ~1 |
| gemma4:e4b (Ollama) | 6,4 | 2 | 3/3 | 27–54 |
| qwen3.5:9b (Ollama) | 5,1 | 3 | 2/3 | 48–71 |
| aya-expanse:8b (Ollama) | 4,7 | 4 | 2/3 | 26–60 |
| glm4:9b (Ollama) | 3,4 | 5 | 1/3 | 36–79 |

`gemini-3.6-flash` ve `gemini-3.8-flash` ölçülemedi (o gün HTTP 503 / zaman aşımı). Varsayılan zincir flash-lite ile başlamaya devam eder (ölçülen en iyi ve en hızlı); önerilen yerel (`openai_compat`/Ollama) motor `gemma4:e4b`. Sınırlar: 60 satır, 3 video, hakemler insan değil LLM.

## Sınırlamalar

Whisper zaman damgaları yaklaşıktır: altyazı konuşmadan biraz önce ya da sonra başlayabilir. İleri sarınca altyazı üretimi yeni konumda yeniden başlar (atlanan kısım sonradan doldurulur). Yarıda kalan çalışma önbellekten sürdürülür; yalnız son biten Whisper penceresinde cümle ortasında bekletilen bir kısım `--refresh-whisper` yapılana dek eksik kalabilir. Whisper sessizlikte ya da müzikte metin uydurabilir. Pano izleyici Wayland ister, `chevren setup` yalnız Linux'ta çalışır. Tam liste için [CHANGELOG.md](CHANGELOG.md) (İngilizce).
