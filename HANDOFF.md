# chevren — Devir Notu (2026-11-30)

**Durum:** v2 `rewrite` dalında; Plan 1, 1b–1d, 2, 3 bitti ve push edildi. CI (Linux, Vulkan, Windows) + Distros (Arch/Ubuntu/Fedora, deb/rpm/makepkg) yeşil. Sürüm 2.0.0 hazır, yayımlanmadı.

**Önce oku:** `AGENTS.md` (2026-11-30'da yenilendi: risk tabanlı gözden geçirme, modül düzeyi cfg, devir kuralı), `docs/superpowers/plans/2026-11-30-plan-4-dogrulama-surum.md` (sıradaki iş, taslak), `.superpowers/sdd/*/progress.md` (git dışı defterler).

**Sıradaki (Plan 4):**
1. Çeviri kalitesi karşılaştırması (flash-lite / 3.6 / 3.8) → kullanıcı seçer → varsayılan zincir.
2. Gerçek kullanıcı yolu: Zen + Violentmonkey userscript, `chevren://`, pano "Aç" (kullanıcıyla).
3. Sürüm: PR → birleştirme → `v2.0.0` etiketi → AUR. Her adım ayrı kullanıcı onayı. Kullanıcı bu adımları yöneticiye yaptırmak istiyor.

**Bu makine:** `cargo build --release --features cuda`; yerel `.cargo/config.toml` (hazır whisper bağlamaları, git'te yok). Model `~/.local/share/chevren/models/ggml-large-v3-turbo-q5_0.bin`. `chevren://` bağlayıcısı kayıtlı. Kullanıcı config'i `~/.config/chevren/config.toml` (anahtar içerir — okuma/yazma yok; model satırı ve `[subtitle] blur = 8` önceden eklendi).

**Ölçümler:** ilk altyazı 1.6–2.2 sn (altyazılı), 6.6–7.2 sn (Whisper); 1 videoda 7 Gemini isteği; 1 sa yerel ses 120 sn'de yazıya dökülüyor.

**Dikkat (geçen oturumdan dersler):**
- Uzun yönetici oturumu kotanın ana gideri → plan başına yeni oturum, sonunda devret.
- Gemini ücretsiz katmanda darboğaz istek sayısı (flash-lite 15 RPM / 500 RPD; 3.x flash 5 / 20). Gerçek-kota denemelerini sınırla.
- Görev başına gözden geçirme ince kalınca agy plan sonunda 13–14 bulgu çıkardı (güvenlik, veri kaybı) → riskli görevlerde gözden geçirici zorunlu.
- agy: `agy --mode plan -p "..."`; komut izni yok → diff dosyası ver, "komut çalıştırma" de.
- Push: `git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push origin rewrite` (gh `workflow` izni verildi).

**Açık / doğrulanmadı:** Vulkan hızı (yerelde clang + vulkan-headers yok), Windows/macOS çalıştırma, `release.yml` hiç koşmadı, userscript gerçek YouTube'da denenmedi.
