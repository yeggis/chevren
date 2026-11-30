# chevren — Devir Notu (2026-12-01, Plan 4 → Plan 5)

**Durum:** v2 `rewrite` dalında, push edildi. **Sürüm bilerek ertelendi:** kullanıcı kararı "main'e alma ve sürüm arayüzden sonra".

**Önce oku:** `AGENTS.md`, `.superpowers/sdd/2026-11-30-plan-4-dogrulama-surum/progress.md` (git dışı defter), `docs/quality/2026-11-30-en-tr/README.md`.

**Sıradaki iş — Plan 5: arayüz (GUI).** Kullanıcı terminalden seçenekleri ve senaryoları deneyemiyor, bir arayüz istiyor. Hızlı ilerlemek istiyor; yan konulara takılma.
1. Önce `superpowers:brainstorming`: kullanıcıyla arayüzde ne olacağını netleştir. Aday konular:
   - motor ve model seçimi (kalite bilgisi ipucu olarak), dil yönü;
   - altyazı görünümü (`preset`, konum, boyut);
   - önbellek yönetimi, kota görünümü, profil (yerel/bulut), pano izleyici açma/kapatma.
2. Teknoloji seç. Kısıtlar: Python/Node yok, Windows derlemesi kırılmaz, saf Rust tercih. Veri `chevren usage --json` ile hazır (`quality` {overall, rank, tooltip}, `profile`). Sonra spec, sonra plan.
3. Kullanıcı arayüzden denedikten sonra: PR → main → `v2.0.0` → AUR. **Her adım ayrı açık onay.**

**Bu oturumda biten (Plan 4 ve gerçek kullanım hataları):**
- Kalite ölçümü: 5 model, 60 satır, 2 kör Claude hakemi. Sıra: flash-lite 7.94, gemma4 6.39, qwen3.5 5.06, aya 4.67, glm4 3.39. Veri `assets/model-quality.json`, `usage`'da gösteriliyor.
- İstek israfı giderildi: bütçe 6/parti, tembel otomatik altyazı. Motor profilleri: yerel 4/20 satır, 180 sn; bulut 8/120 satır, 40 sn.
- Kapanış: SIGTERM/SIGINT/SIGHUP'ta mpv kapanır; Linux'ta PDEATHSIG ile chevren çökse de mpv, ffmpeg, wl-paste, notify-send ölür.
- Whisper durumu çalıştırma başına bir kez ayrılıyor (ekran kartı dolunca ggml çöküyordu).
- Başlangıç zamanlaması: `[Music]` gibi ses etiketleri atılıyor; ileri sarınca Whisper eski otomatik satırları değiştiriyor; ekrandaki satır korunuyor.
- Pano izleyici: bildirim 60 sn sonra düşer; yanıtsız bildirim bağlantıyı engellemez; açılıştaki eski pano yok sayılır.
- Altyazı kutusu: varsayılan artık `flat` (mpv'nin kendi yarı saydam kutusu, yazıyla aynı karede, 2516f7f). `glass`/`apple` deneysel: shader seçeneği mpv'de bir kare sonra uygulanıyor (ölçüm 40 ms @25 fps). Sıfır-kare çözüm adayı (gizli önden iz, `secondary-sid`) araştırıldı, uygulanmadı.

**Açık / doğrulanmadı:**
- Gemini 3.6/3.8 kalite ölçümü: 503 verdiler. Toparlanınca model başına 1 istek.
- Yerel çeviri yavaş: ~4 sn/satır; ilk TR altyazı ~45 sn. Arayüzde uyarı olarak gösterilebilir.
- Omarchy tam ekranda bildirim katmanı sağ üstü örtüyor (upstream, yama yok).
- Gerçek ileri sarma denemesi, `whisper_real` testi, `flat` ile chevren'in kendisiyle oynatma yapılmadı.
- Windows/macOS'ta gerçek çalıştırma yok; `release.yml` hiç koşmadı.
- Küçük: Debounce'ta eski `finish` üzerine yazma.

**Dersler:** plan başına yeni oturum. Gerçek denemeler izole `XDG_CONFIG_HOME`/`XDG_CACHE_HOME` + yerel Ollama gemma4. İnsan yapımı TR izi olan video motoru çağırmaz (Whisper denemesi için `dh0pJdgY6Lc`). Push: `git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push origin rewrite`.
