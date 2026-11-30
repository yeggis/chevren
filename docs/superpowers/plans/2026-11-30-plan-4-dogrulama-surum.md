# chevren v2 — Plan 4: Kalite Doğrulaması ve v2.0.0 Sürümü

> **Durum:** Taslak (2026-11-30). Yeni, temiz bağlamlı yönetici oturumu yürütür. Önceki planların ve `AGENTS.md`'nin kuralları geçerli.

**Neden:** Plan 1–3 işlevsel olarak bitti ve CI yeşil; ama üç kör nokta kaldı:
1. **Çeviri kalitesi hiç ölçülmedi.** Spec §2.3 "doğal ve doğru çeviri öncelikli" diyor; model zinciri hız ve kotaya göre seçildi (flash-lite önde).
2. **Gerçek kullanıcı yolu denenmedi.** Zen + Violentmonkey'de userscript, `chevren://` tıklaması, pano bildirimindeki "Aç" eylemi.
3. **Sürüm adımları** (PR, birleştirme, etiket, sürüm iş akışı, AUR) hiç koşmadı; `release.yml` hiç çalışmadı.

## Task 1: Çeviri kalitesi karşılaştırması
- Altın küme: 3 videodan (kanal altyazılı, otomatik, Whisper) toplam ~60 kaynak satır + bağlam, `tests/fixtures/quality/` altına (yalnız metin ve zamanlar).
- Aynı kümeyi `gemini-3.5-flash-lite`, `gemini-3.6-flash` (thinking low), `gemini-3.8-flash` (thinking low) ile çevir; istek sayısı ve süreyi kaydet (toplam ≤10 istek; RPD'ye dikkat).
- Yan yana karşılaştırma sayfası (HTML Artifact): kaynak | her model; kullanıcı her satır için en iyisini seçer (kaydedilen seçimler artifact veritabanına).
- Karar: varsayılan zincir ve `first_batch` modeli kullanıcı seçimine göre; gerekirse "ilk parti hızlı model, sonrası kaliteli model" ayrımı (config'te `first_batch_model`).

## Task 1b: Erken altyazı (spoiler) — kullanıcı geri bildirimi 2026-11-30
- Belirti: bazen altyazı konuşmacı söylemeden önce ekranda; izleyici cümlenin sonunu önceden okuyor.
- Önce kök neden (systematic-debugging): grup başlangıcı mı kaynak cue'nun başından önce, kaynak cue'nun kendisi mi erken (otomatik altyazı/Whisper), yoksa grup çok uzun mu (ilk cue başında tüm cümle görünüyor)?
- Düzeltme "satır kayması = 0" kuralını bozmaz; ölçüm: gerçek videoda grup başlangıcı ile konuşma başlangıcı farkı.

## Task 1c: Altyazı konumu/boyutu ayarı
- mpv OSC (oynatma çubuğu) fare hareketiyle görününce altyazı çubuğun üstüne kalkar, çubuk kaybolunca geri iner.
- Çalışırken kısayollarla yükseklik ve boyut ayarı; değer config'e kalıcı yazılır (ileride GUI aynı ayarları kullanır).
- README (EN+TR) güncellenir.

## Task 1d: Kota görünümü — kullanıcı geri bildirimi 2026-11-30
- Kullanıcı model başına bugünkü kullanımı, sınırı (RPM/RPD), kalan hakkı ve sıfırlanma saatini (Pasifik gece yarısı → yerel saat) görebilmeli.
- Şimdilik CLI (`chevren kota` ya da `usage`): `request-usage.json` + config sınırlarından tablo; veri katmanı ileride GUI'nin okuyacağı biçimde (JSON çıktısı `--json`).
- Dürüst not: yerel sayaç yalnız chevren'in kendi isteklerini bilir; aynı anahtarı başka araç kullanıyorsa AI Studio'daki sayı daha yüksektir (Gemini API kalan kotayı söylemiyor). 429 alınınca o modelin bugünü "dolu" işaretlenir.
- README (EN+TR).

## Task 2: Gerçek kullanıcı yolu (Claude imleçle sürer, ~5 dk)
- Claude `bengu-imlec` ile sürer; başta ve sonda Claude penceresini odaklayıp kullanıcıya "dokunma" / "kullanabilirsin" der.
- Violentmonkey'de `userscript/chevren.user.js`'i yerel dosyadan kurar; bir videoda düğmeye basar.
- Yönetici: süreç ve mpv'yi gözler (`hypruse` ekran görüntüsü), `ilk altyazı` ve `t=` başlangıcını doğrular; sorun çıkarsa düzeltme görevi.
- Pano: `chevren watch` ön planda; kullanıcı link kopyalar, bildirimde "Aç"a basar.

## Task 3: Sürüm (her adım ayrı kullanıcı onayıyla)
1. `gh pr create --base main --head rewrite` (açıklama `docs/release/v2.0.0-pr.md`); CI'ın PR'da yeşil olduğunu gör.
2. Kullanıcı "birleştir" derse: birleştirme yöntemi (yetim dal → `main`'in yerine geçer; `--allow-unrelated-histories` ya da `main`'i `rewrite`'a eşitleme) kullanıcıyla kararlaştırılır; v1 `v1-python` etiketinde güvende.
3. `v2.0.0` etiketi → `release.yml` → taslak GitHub sürümü; varlıklar (tarball, deb, rpm) indirilip `--version` ile denenir.
4. AUR: `updpkgsums`, `.SRCINFO`, `ssh://aur@aur.archlinux.org/chevren.git` push (kullanıcının AUR SSH anahtarı gerekir; yoksa kullanıcı yapar).
5. Userscript `@updateURL`'ünün `main`'de çözüldüğü doğrulanır; `chevren-git` PKGBUILD `main`'e çevrilir.

## Kabul
- Kalite seçimi kayıtlı ve varsayılan zincir buna göre; README'de not.
- Gerçek YouTube düğmesiyle ekran görüntüsü kanıtı.
- `v2.0.0` sürüm sayfası ve AUR paketi yayında (kullanıcı onayıyla).
