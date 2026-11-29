# v2.0.0 yayın adımları (sen yapacaksın)

Hazırlık bitti; aşağıdakiler dış etkili olduğu için sende. Sırayla git.

```
rewrite ──PR──▶ main ──etiket v2.0.0──▶ GitHub Actions ──▶ taslak sürüm (deb, rpm, tar.gz)
                                                        └─▶ sen yayımla ──▶ AUR (updpkgsums)
```

1. **PR'ı gözden geçir ve birleştir.** (Windows CI işi `src/watch.rs` içindeki kullanılmayan `watch_url` içe aktarması yüzünden kırmızı; birleştirmeden önce düzelt.) `docs/release/v2.0.0-pr.md` içeriği PR açıklamasıdır:
   `gh pr create --base main --head rewrite --title "chevren v2.0.0" --body-file docs/release/v2.0.0-pr.md`
   Önce `rewrite` dalındaki son CI'nin (CI + Distros) yeşil olduğunu kontrol et, sonra birleştir.
2. **Etiketle ve gönder** (birleştirilmiş `main` üzerinde):
   ```sh
   git checkout main && git pull
   git tag v2.0.0 && git push origin v2.0.0
   ```
3. **Release iş akışını bekle:** GitHub → Actions → "Release". Bitince Releases sayfasında `v2.0.0` **taslak** olarak durur (tar.gz, deb, rpm, SHA256SUMS). Dosyaları bir kez indirip dene, sonra "Publish release".
4. **AUR sağlama toplamı** (etiket GitHub'da varken):
   ```sh
   cd packaging/aur
   updpkgsums
   makepkg --printsrcinfo > .SRCINFO
   ```
5. **AUR'a gönder:**
   ```sh
   git clone ssh://aur@aur.archlinux.org/chevren.git /tmp/aur-chevren
   cp PKGBUILD .SRCINFO /tmp/aur-chevren/
   cd /tmp/aur-chevren && git add PKGBUILD .SRCINFO && git commit -m "chevren 2.0.0" && git push
   ```
   Yerelde denemek için önce `makepkg -si` (Vulkan'lı derleme, birkaç dakika sürer).
6. **Userscript güncelleme adresini kontrol et** (birleştirmeden sonra `main`de olmalı):
   `curl -sI https://raw.githubusercontent.com/yeggis/chevren/main/userscript/chevren.user.js | head -1` → `200` dönmeli.
   Violentmonkey'de betiği "Güncellemeyi denetle" ile dene.

## Geri dönüş
Sorun çıkarsa v1: `git checkout v1-python`. Etiketi geri çekmek istersen: `git push origin :refs/tags/v2.0.0` (önce taslak sürümü sil).

## Bilmen gerekenler
- Release iş akışı etiketsiz çalışmaz; ilk gerçek çalıştırması etiket atınca olacak (aynı derleme adımları CI'da zaten denendi, yalnız GitHub sürüm oluşturma adımı denenmedi). Takılırsa taslağı silip düzeltip etiketi yeniden at.
- `packaging/aur/chevren-git/PKGBUILD` (git sürümü) hâlâ `rewrite` dalını izliyor; birleştirmeden sonra `branch=rewrite` yerine `branch=main` yap.
