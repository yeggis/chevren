# chevren v2 — Ajan Kuralları

## Amaç
Kullanıcı YouTube'da gezerken İngilizce videolara denk geliyor ve İngilizcesi yetmediği için izleyemiyor; chevren bunu değiştirir. Video açılınca tek hamleyle Türkçe altyazı başlar ve izledikçe parça parça gelir; kullanıcı okurken arkada geri kalanı üretilir.

## Belgeler
- Tasarım (yetki kaynağı): `docs/superpowers/specs/2026-11-29-chevren-v2-design.md`
- Plan 1: `docs/superpowers/plans/2026-11-29-plan-1-altyazili-dilim.md`
- Plan 1b/1c/1d (cümle gruplama, altyazı standardı, cam kutu): `docs/superpowers/plans/2026-11-29-plan-1{b,c,d}-*.md` — Plan 1b satır kayması kuralını grup tanımıyla değiştirir.
- Plan 2 (Whisper): `docs/superpowers/plans/2026-11-29-plan-2-whisper.md` (onaylı).
- Plan 3 (tek tıkla açma, önbellek yönetimi, paketleme): `docs/superpowers/plans/2026-11-29-plan-3-kullanim-paketleme.md` (onaylı).

## Çalışma düzeni (ajanlar) — tasarım §6.6
- Tasarım + plan: Opus (bu oturum). Uygulama: **yeni, temiz bağlamlı yönetici Opus oturumu** yalnız bu belge + planla başlar; her görevi Sonnet (`medium`) alt ajana verir; alt ajan kısa rapor döner (değişen dosyalar + test çıktısı, ≤40 satır); Opus yalnız diff'e bakar. Büyük paket sonunda agy bağımsız doğrular. `xhigh`/`max` yok; kota sağlayıcı başına haftada ≤%40.
- Kullanıcı: başta plan, sonda diff + kanıt. Kopyala-yapıştır yok.
- Bu kurallar repo kökündeki `AGENTS.md`'ye (ve ona işaret eden `CLAUDE.md`'ye) yazılır.

## Global Constraints
- Dil kodları koda gömülmez; `Config.source_lang` / `target_lang` (varsayılan `"en"` / `"tr"`) ve `--from` / `--to` bayraklarından gelir. EN→TR ve TR→EN ikisi de çalışmalı.
- Hiçbir satır sessizce atlanmaz; çevrilemeyen satır kaynak dilde kalır ve sayısı kullanıcıya bildirilir.
- Çeviri çıktısı satır sayısı ve zaman damgaları girdiyle **birebir** aynıdır (satır kayması = 0).
- Kullanıcıya görünen mesajlar Türkçe, `src/messages.rs` içinde sabit olarak toplanır (ileride çeviri için tek yer).
- Commit mesajları İngilizce, Conventional Commits (`feat:`, `fix:`, `docs:`, `test:`, `chore:`).
- Her kullanıcıya görünen özellik `README.md` (EN) ve `README-tr.md` (TR) güncellemesiyle aynı commit'te gelir.
- Windows derlemesini engelleyecek bir şey yok: yollar `directories` crate'iyle, Unix'e özgü kod `#[cfg(unix)]` arkasında.
- Python/Node bağımlılığı yok. `git push` yok (push kararı kullanıcıda).
- Her task sonunda `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` yeşil.

## Komutlar
- `cargo test`
- `cargo clippy --all-targets -- -D warnings`
- `cargo fmt`
- Yerel derleme (libclang yok): `.cargo/config.toml` git'te YOK (gitignore); her klonda yerelde oluştur:
  `mkdir -p .cargo && printf '[env]\nWHISPER_DONT_GENERATE_BINDINGS = "1"\n' > .cargo/config.toml`
  (whisper-rs-sys build.rs değişkeni *herhangi bir değerle* tanımlıysa hazır bağlamaları kullanır; CI'da tanımlı olmamalı, çünkü hazır bağlamalar yalnız Linux x86_64 + Vulkan'sız.) libclang kuruluysa dosyayı oluşturma.

## Kurallar
- `git push` yok; push kararı kullanıcıdadır.
- Aynı hata ikinci kez olursa buraya tek satırlık kural ekle.
- Yalnız `#[cfg(unix)]` kodun kullandığı sabit/fonksiyon/tip de `#[cfg(unix)]` olmalı (Windows'ta `dead_code` → `-D warnings` kırılır; iki kez oldu, CI'da `windows-build` işi yakalar). Aynısı `use` satırları ve `#[cfg(target_os = "linux")]` için de geçerli (üçüncü kez: `watch.rs`; dördüncü: `tests/cli.rs` — testlerdeki `use` satırları da).
- Hata ayıklama: `CHEVREN_DEBUG=1` her motor çağrısı için stderr'e model, satır sayısı, süre ve sonuç basar (protokol hatasında yanıtın ilk 700 karakteri dahil; anahtar/istek başlığı asla). Yalnız teşhis için.
