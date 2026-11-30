# chevren — Devir Notu (2026-11-30, Plan 4 → Plan 5)

**Durum:** v2 `rewrite` dalında. Plan 4'ün kullanım ve doğrulama kısmı bitti, push edildi, CI yeşil. **Sürüm bilerek ertelendi:** kullanıcı kararı "main'e alma ve sürüm arayüzden sonra". Tek başına `rewrite` dalı ayrı yaşıyor; başka katkı yok, sorun değil.

**Önce oku:** `AGENTS.md`, `.superpowers/sdd/2026-11-30-plan-4-dogrulama-surum/progress.md` (git dışı defter), `docs/quality/2026-11-30-en-tr/README.md`.

**Sıradaki iş — Plan 5: arayüz (GUI).** Kullanıcı terminalden seçenekleri ve senaryoları deneyemiyor, bir arayüz istiyor.
1. Önce `superpowers:brainstorming`: kullanıcıyla arayüzde ne olacağını netleştir. Aday konular:
   - motor ve model seçimi (kalite bilgisi ipucu olarak), dil yönü, altyazı konumu/boyutu/yüksekliği, spoiler;
   - önbellek yönetimi, kota görünümü, profil (yerel/bulut), pano izleyici açma/kapatma.
2. Teknoloji seç. Kısıtlar: Python/Node yok, Windows derlemesi kırılmaz, saf Rust tercih. Veri `chevren usage --json` ile hazır (`quality` {overall, rank, tooltip}, `profile`). Sonra spec, sonra plan.
3. Kullanıcı arayüzden denedikten sonra: PR → main → `v2.0.0` → AUR. **Her adım ayrı açık onay.**

**Bu oturumda biten (Plan 4):**
- Kalite ölçümü: 5 model, 60 satır, 2 kör Claude hakemi. Sıra: flash-lite 7.94, gemma4 6.39, qwen3.5 5.06, aya 4.67, glm4 3.39. Veri `assets/model-quality.json`, `usage`'da gösteriliyor.
- İstek israfı giderildi: bütçe 6/parti, tembel otomatik altyazı. Motor profilleri: yerel 4/20 satır, 180 sn; bulut 8/120 satır, 40 sn; ev ağı yerel sayılıyor.
- Hatalar:
  - Testler masaüstüne gerçek bildirim atıyordu ("video kimliği" bildirimleri), düzeltildi.
  - SIGTERM, SIGINT ve SIGHUP gelince mpv kapanıyor, geçici dosyalar siliniyor.
  - Whisper her pencerede ekran kartında yer istiyordu ve kart dolunca ggml çöküyordu: durum artık bir kez ayrılıyor.
  - Linux'ta PDEATHSIG: chevren çökse de mpv, ffmpeg, wl-paste ve notify-send ölüyor.
- Gerçek yol doğrulandı: userscript düğmesi → mpv; pano "Aç" → ilk TR altyazı ~45 sn (yerel gemma4, Whisper videosu).

**Açık / doğrulanmadı:**
- Gemini 3.6/3.8 kalite ölçümü: 503 verdiler. Toparlanınca model başına 1 istek, 3 dosya birleşik.
- Yerel çeviri yavaş: ~4 sn/satır, 55 sn/istek; Whisper ve voxtype ile ekran kartında yarışıyor. Arayüzde uyarı olarak gösterilebilir.
- Windows/macOS'ta gerçek çalıştırma yapılmadı; `release.yml` hiç koşmadı.
- `whisper_real` (göz ardı edilen gerçek model testi) bu değişiklikten sonra koşulmadı.
- Kullanıcı isterse `~/.config/chevren/quality-key` dosyasını silebilir.

**Dersler:** uzun yönetici oturumu kotayı yer, plan başına yeni oturum aç. Gerçek denemeleri izole `XDG_CONFIG_HOME`/`XDG_CACHE_HOME` + yerel Ollama ile yap. İnsan yapımı TR izi olan video (TED `iG9CE55wbtY`) motoru hiç çağırmaz. Push: `git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push origin rewrite`.
