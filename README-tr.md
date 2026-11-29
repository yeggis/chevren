# chevren

chevren, YouTube altyazılarını anında çevirir; tam anlamadığın dildeki videoları izleyebilmen için. Bir videoda başlatınca çevrilmiş altyazı hemen görünür, geri kalanı sen izlerken arkada üretilir.

**Durum:** v2 geliştirme aşamasında — v1 (Python) `v1-python` etiketinde.

## Kurulum

`PATH` üzerinde [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) ve [`mpv`](https://mpv.io) gerekir.

```sh
cargo install --path .
```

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
# İstek başına zaman aşımı (sn, varsayılan 20); dolunca sıradaki modele geçilir.
timeout_secs = 20

# OpenAI uyumlu yerel sunucu (ör. Ollama)
[[engines]]
kind = "openai_compat"
base_url = "http://localhost:11434/v1"
models = ["YOUR_MODEL_NAME"]
api_keys = []
```

**Gizlilik uyarısı:** Gemini ücretsiz katmanında gönderdiğin metinler (altyazılar) Google tarafından ürünlerini geliştirmek ve modelleri eğitmek için kullanılabilir. Bu seni ilgilendiriyorsa ücretli anahtar ya da yerel motor kullan. Ayar dosyasını kimseyle paylaşma; API anahtarların içinde.

### Altyazı görünümü

Ayarlar YouTube'un altyazı seçeneklerini yansıtır. Varsayılanlar küçüktür (video yüksekliğinin ~%4'ü) ve %75 opak siyah bir kutu kullanır.

```toml
[subtitle]
font = "sans-serif"
font_size = 30              # 720 piksel yüksekliğe göre ölçeklenir
text_color = "#FFFFFF"      # #RRGGBB
text_opacity = 1.0          # 0.0-1.0
background_color = "#000000"
background_opacity = 0.75   # 0 = zemin yok
box = true                  # false: zemin kutusu yok
edge = "none"               # "none", "outline" ya da "shadow"
position = "bottom"         # ya da "top"
margin = 24
blur = 0                    # 0-20; 0'dan büyükse altyazı arkasındaki video bulanır (deneysel)
```

Videoda altta gömülü altyazı varsa `position = "top"` dene. **Blur (deneysel):** `blur > 0` iken chevren küçük bir GLSL gölgelendirici yükler (mpv `--vo=gpu-next`); videonun, o anki altyazının çizildiği şeridini bulanıklaştırır ve altyazı gelip gittikçe açıp kapatır. Çalışan bir GPU çıktısı gerekir; mpv ile bağlantı kurulamazsa oynatma blur olmadan sürer. `blur = 0` hiçbir şey yüklemez.

Geçersiz renk, opaklık ya da seçenek açık bir mesajla durdurur. Eski anahtarlar `style`, `back_color`, `margin_y` hâlâ okunur; ikisi birden varsa yenisi geçerlidir.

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

## Kullanım

```sh
chevren <URL>                       # çevir ve mpv'de izle
chevren <URL> --no-play             # yalnızca çevrilmiş .srt'yi önbelleğe yaz
chevren <URL> --from tr --to en     # ayardaki dilleri geçici olarak değiştir
chevren cache list                  # önbellekteki videoları listele
chevren cache clear                 # önbelleği tamamen sil
chevren config path                 # ayar dosyasının yolunu yazdır
```

İlk çevrilmiş satırlar birkaç saniyede mpv'de görünür; kalanı sen izlerken arkada gelir. Biten çeviriler önbelleğe alınır ve bir sonraki seferde anında açılır. Altyazı satırları tam cümle olarak gruplanıp birlikte çevrilir; cümleler askıda kalmaz (ayarda `max_group_lines`, varsayılan 4).

## Sınırlamalar

Altyazısız videolar için Whisper desteği bir sonraki sürümde.
