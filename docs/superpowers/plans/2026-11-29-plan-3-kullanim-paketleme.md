# chevren v2 — Plan 3: Tek Tıkla Açma, Önbellek Yönetimi, Paketleme

> **Durum:** Onaylandı (kullanıcı, 2026-11-29). Açık kararlar yöneticide; aşağıda kayıtlı.
> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Önceki planların kuralları geçerli.

**Goal:** Kullanıcı YouTube'da tek tıkla chevren'i açar; altyazıları yönetebilir (listele, sil, yeniden üret); chevren paket yöneticisiyle temiz kurulur ve kaldırılır; Arch/Ubuntu/Fedora'da CI kanıtı vardır. Sonunda v2.0.0 sürümü hazırdır (birleştirme ve AUR gönderimi kullanıcıda).

**Spec:** §2 hedef 5, §3 (elle kurulan eklenti yok), §6.1, §6.2 (rustypipe), §6.5, §6.7 (tarayıcı, CI), §8.4, §8.5.

## Kararlar

| Konu | Karar | Neden |
|---|---|---|
| Önbellek kimliği | YouTube: video id. Yerel dosya: **içerik özeti** (boyut + ilk/son 1 MB'ın SHA-256'sı), yol değil | dosya taşınınca altyazı kaybolmasın; tüm dosyayı okumak yavaş |
| Önbellek komutları | `cache list` (başlık, diller, kaynak türü, boyut, tarih), `cache rm <id\|url> [--lang L]`, `cache clear`, `cache path <id>`, `cache export <id> --lang L <dosya>` | kullanıcı isteği: sil / yeniden üret / tümünü sil |
| Yeniden üretme | `chevren <url> --refresh` (o video+dil önbelleğini silip baştan), `--refresh-whisper` yalnız Whisper pencerelerini | ayrı komut yerine bayrak: tek akış |
| Sürümler (istifleme) | Önbellek yazımında önceki tamamlanmış sürüm `<lang>.prev.srt` olarak bir kez saklanır; `cache restore <id> --lang L` geri alır | yeniden üretme kötü çıkarsa geri dönüş |
| `chevren://` | `chevren://open?v=<11 karakter id>&t=<sn>`; id `^[A-Za-z0-9_-]{11}$` ile doğrulanır, başka hiçbir parametre kabul edilmez | bağlantı dışarıdan gelir → katı doğrulama |
| Kayıt | `chevren setup` kullanıcı düzeyinde `~/.local/share/applications/chevren-url.desktop` + `xdg-mime default`; `chevren setup --remove`; paketler sistem düzeyinde kurar | root gerekmeden de çalışsın |
| Userscript düğmesi | Oynatıcının sağ kontrol çubuğuna (`.ytp-right-controls`) küçük simge; bulunamazsa sağ altta yüzen düğme; SPA gezintisi için `yt-navigate-finish` + MutationObserver; o anki zamanı `t=` ile geçirir | YouTube eklentilerinin yaygın, en az kırılan yeri; yedekli |
| Userscript güncelleme | `@updateURL`/`@downloadURL` = `main` dalındaki ham dosya (sürümden sonra çalışır); test için yerel kurulum | spec §8.5 |
| Pano | `chevren watch`: `wl-paste --watch` ile YouTube linki görünce `notify-send` (eylemli: "Aç") bildirimi; isteğe bağlı systemd kullanıcı servisi `chevren setup --watch` | Wayland (Hyprland); yedek yol |
| Başlangıç zamanı | `t=` → mpv `--start`; Whisper zamanlayıcısı o pencereden başlar | düğmeye basıldığı yerden izleme |
| Yalnız yazıya dökme | Kaynak dil = hedef dil ise çeviri atlanır (Whisper/altyazı → doğrudan SRT) | CI'da anahtarsız SRT kanıtı; ayrıca kullanışlı |
| rustypipe | Önce spike: bilgi + altyazı URL'si; yt-dlp'den belirgin hızlıysa ve güvenilirse `fetch_info` arkasına, yt-dlp yedek | spec §6.2; ~3 sn açılış |
| Paketler | AUR `PKGBUILD` (`packaging/aur/`, `vulkan` özelliği, makedepends: cmake clang vulkan-headers shaderc), `.deb` (`cargo-deb`), `.rpm` (`cargo-generate-rpm`); `.desktop` ve userscript paket içinde | spec §6.5 |
| Kaldırma | Paket yalnız kendi dosyalarını kaldırır; `chevren uninstall-data` önbellek, model ve config'i listeler ve onayla siler | kullanıcı verisini paket yöneticisi silmez (dağıtım kuralı) |
| Sürüm | `CHANGELOG.md`, sürüm `2.0.0`, PR açıklaması taslağı; birleştirme/etiket/AUR gönderimi **kullanıcı** | dış etki |

## Görevler

1. **Önbellek yönetimi:** içerik özeti kimliği (eski yol tabanlı kimlikten geçiş), `cache list/rm/clear/path/export/restore`, `--refresh`, `--refresh-whisper`, `.prev.srt`. Testler + README.
2. **`chevren://` + kurulum:** URL ayrıştırma/doğrulama (fuzz benzeri testler: enjeksiyon, uzun girdi, yabancı parametre), `chevren setup [--remove]`, `.desktop` dosyası, `t=` → başlangıç zamanı (mpv `--start` + zamanlayıcı). Gerçek deneme: `xdg-open 'chevren://open?v=…&t=30'`.
3. **Userscript:** `userscript/chevren.user.js`; düğme, SPA gezintisi, zaman, Türkçe/İngilizce ipucu; ESLint yok (Node bağımlılığı yok) — sözdizimi `node --check` yerine elle + tarayıcıda deneme talimatı; README kurulum adımları.
4. **Pano izleme:** `chevren watch` (+ `setup --watch` systemd kullanıcı servisi); tekrar eden linki bir kez sor; testler (link tanıma saf fonksiyon).
5. **Yalnız yazıya dökme + rustypipe spike:** kaynak = hedef dil yolu; rustypipe ölçümü ve karar (benimsenirse `fetch_info` arkasına, yt-dlp yedek).
6. **Paketleme:** `packaging/aur/PKGBUILD`, `cargo-deb` ve `cargo-generate-rpm` metadata, `chevren uninstall-data`; yerelde `makepkg` ile AUR paketinin derlenip kurulup kaldırılması denenir (pkexec gerekiyorsa kullanıcıya bırakılır).
7. **Dağıtım CI matrisi:** Arch, Ubuntu, Fedora konteynerleri: derleme (CPU), `chevren --version`, `tiny` model + yerel örnek sesle kaynak=hedef SRT üretimi; `.deb`/`.rpm` paketlerinin kurulup kaldırılması.
8. **Dayanıklılık:** 1 saatlik video `--no-play` (Whisper ve altyazılı yol), ses URL'si yenileme yolu (yapay kesinti), bellek/VRAM sabit kalıyor mu.
9. **Sürüm hazırlığı:** `CHANGELOG.md`, sürüm 2.0.0, README son okuma, PR açıklaması taslağı (`docs/release/v2.0.0-pr.md`), AUR gönderim adımları kullanıcı için.

## Kullanıcıya kalanlar

- Vulkan hız ölçümü için: `pkexec pacman -S clang vulkan-headers`.
- Userscript'i Zen + Violentmonkey'de kurup bir kez denemek.
- v2.0.0: PR'ı birleştirme, etiket, AUR gönderimi.
