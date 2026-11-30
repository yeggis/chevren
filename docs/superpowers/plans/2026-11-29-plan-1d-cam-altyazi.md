# chevren v2 — Plan 1d: Cam Altyazı Kutusu ve Hazır Stiller

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Plan 1, 1b, 1c kuralları geçerli.

**Neden (kullanıcı, 2026-11-29):** Plan 1c'deki blur "pek doğru görünmüyor", kutu köşeli. Araştırma (`.superpowers/sdd/2026-11-29-plan-1c-altyazi-standardi/style-research.md`): libass/mpv yuvarlak köşe ve arka plan bulanıklığı yapamaz; hiçbir yaygın oynatıcı yapmıyor. Önizleme karşılaştırmasından sonra kullanıcı **koyulaştırılmış Cam** stilini varsayılan olarak onayladı; diğer stiller ayarla seçilebilir.

## Tasarım

- Kutuyu mpv değil **bizim GLSL gölgelendiricimiz** çizer: yuvarlak köşeli dikdörtgen (SDF maske) içinde arka plan bulanıklığı + renk tonu + ince açık kenar çizgisi. Metni libass kutusuz çizer (hafif gölge).
- Kutu boyutu metinden ölçülür: ekrandaki altyazı metni (`sub-text`, satırlar `\n` ile) aynı yazı tipiyle Rust'ta ölçülür (`fontdue` veya `ab_glyph`; yazı tipi dosyası Linux'ta `fc-match -f '%{file}' <font>` ile bulunur; bulunamazsa ortalama karakter genişliği tahmini). Kutu genişliği = en geniş satır + yatay iç boşluk; yükseklik = satır sayısı × satır yüksekliği + dikey iç boşluk.
- Koordinatlar video oranı cinsinden (`--sub-use-margins=no`). Font pikseli = `font_size / 720 × video yüksekliği`. Video genişlik/yükseklik IPC'den bir kez okunur (`video-params/w`, `video-params/h` veya `dwidth/dheight`).
- Parametreler DYNAMIC (`box_x0, box_x1, box_y0, box_y1, radius, blur, tint_r/g/b/a, border_a, active`); tek `set_property glsl-shader-opts` komutu (her seçenek değişimi mpv işleyicisini sıfırlar). Açılış ve boyut anında; kapanış 100 ms güvenlik gecikmesiyle (eski 250 ms; gerçek mpv ölçümünde art arda altyazı ve `sub-reload` sırasında boş metin anı 0 ms). Kutu konumu değişince ani sıçrama yok: art arda altyazılarda kutu boyutu yeni metne göre bir sonraki karede güncellenir (animasyon yok).
- `vo=gpu-next` yoksa veya gölgelendirici yüklenemezse: mpv `background-box` (köşeli) yedeği + tek uyarı.

> Not: `glass` artık varsayılan değil, isteğe bağlı/deneysel (kutu metinden bir kare geri kalır); varsayılan `flat` (mpv'nin kendi kutusu).

## Hazır stiller (`[subtitle] preset`)

| preset | Kutu | Değerler |
|---|---|---|
| `glass` (**varsayılan**) | gölgelendirici | Inter SemiBold (yoksa sans-serif), boyut %4.2 yükseklik, beyaz; ton siyah %45; köşe 0.5 em; iç boşluk 0.7 em × 0.3 em; bulanıklık 24 px; kenar çizgisi beyaz %15; metin gölgesi siyah %35 |
| `apple` | gölgelendirici, bulanıklık 0 | Inter Medium, %4.4, beyaz; siyah %70; köşe 0.3 em; iç boşluk 0.45 em × 0.2 em |
| `netflix` | yok | Sans Bold, %4.6, beyaz; gölge siyah %80 |
| `classic` | mpv köşeli kutu | Plan 1c görünümü |

Tek tek anahtarlar (font, font_size, text_color, text_opacity, background_color, background_opacity, corner_radius, padding_x, padding_y, blur, border_opacity, edge, position, margin) preset'in üzerine yazar. Boyut ayarı yüzde olarak da verilebilir (`font_size = "4.2%"`) veya mpv birimiyle (sayı).

## Task 1: Cam kutu + preset sistemi

**Files:** `assets/subblur.glsl` (yeniden yazılır, ör. `assets/subglass.glsl`), `src/player/mpv.rs`, `src/player/` altında yeni `measure.rs`, `src/config.rs`, `src/messages.rs`, `Cargo.toml`, README.md, README-tr.md.

- Testler: preset çözümleme ve geçersiz değerler; ölçüm (bilinen yazı tipiyle "ABC" genişliği > 0, iki satırda yükseklik ikiye yakın; yazı tipi yoksa tahmin); kutu koordinat hesabı (bottom/top, 1–2 satır, en-boy oranı); gölgelendirici argümanları preset'e göre; DYNAMIC parametre adları gölgelendiricide var.
- Commit: `feat: draw subtitles on a rounded glass box with presets`

## Doğrulama

`cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`. Gerçek mpv: `RHUbOjmO7nw` ile `glass` ve `apple` ekran görüntüleri; kutu metni sarmalı (her yanda iç boşluk görünür), köşeler yuvarlak, arka plan bulanık.
