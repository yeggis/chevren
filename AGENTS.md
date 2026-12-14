# chevren v2 — Ajan Kuralları

## Amaç
Kullanıcı YouTube'da gezerken İngilizce videolara denk geliyor ve İngilizcesi yetmediği için izleyemiyor; chevren bunu değiştirir. Video açılınca tek hamleyle Türkçe altyazı başlar ve izledikçe parça parça gelir; kullanıcı okurken arkada geri kalanı üretilir.

## Belgeler
- Tasarım (yetki kaynağı): `docs/superpowers/specs/2026-11-29-chevren-v2-design.md`
- Plan 1: `docs/superpowers/plans/2026-11-29-plan-1-altyazili-dilim.md`
- Plan 1b/1c/1d (cümle gruplama, altyazı standardı, cam kutu): `docs/superpowers/plans/2026-11-29-plan-1{b,c,d}-*.md` — Plan 1b satır kayması kuralını grup tanımıyla değiştirir.
- Plan 2 (Whisper): `docs/superpowers/plans/2026-11-29-plan-2-whisper.md` (tamam).
- Plan 3 (tek tıkla açma, önbellek yönetimi, paketleme): `docs/superpowers/plans/2026-11-29-plan-3-kullanim-paketleme.md` (tamam).
- Plan 5a (arayüz: pencere, gömülü libmpv, başlatıcı, oynatıcı, ayarlar): `docs/superpowers/plans/2026-12-01-plan-5a-arayuz.md`; tasarım `docs/superpowers/specs/2026-12-01-plan-5-arayuz-design.md`.
- Plan 5b (YouTube oturumu, arka planda çeviri kuyruğu, kütüphane ızgarası): `docs/superpowers/plans/2026-12-02-plan-5b-arka-plan-kutuphane-oturum.md`.
- Sürüm: `docs/release/v2.0.0-pr.md`, `docs/release/RELEASE-STEPS.md`; değişiklik günlüğü `CHANGELOG.md`.
- İlerleme defterleri (git dışı): `.superpowers/sdd/<plan>/progress.md` — oturum devrinde önce bunları oku.

## Çalışma düzeni (ajanlar) — tasarım §6.6
- Yönetici: temiz bağlamlı Opus oturumu; plan başına bir oturum. Bir oturum bir planı bitirince devreder (`bengu devret`, ≤40 satır `HANDOFF.md`) — uzun oturum her turda tüm geçmişi yeniden okur, kotanın en büyük gideri budur.
- Devralan oturum ilk işinde kendini üst oturumdan ayırır (`detach_session self`): yoksa her tur sonu raporu şişkin üst oturumu uyandırıp kotayı gizlice yer. Devreden oturum devirden sonra iş yapmaz, arşivlenir.
- Uygulayıcı: Sonnet (`medium`) alt ajan, görev başına; rapor ≤15 satır, ayrıntı rapor dosyasında. Alt ajan alt ajan açmaz.
- **Risk tabanlı gözden geçirme** (her görevden sonra, sonraki göreve geçmeden):
  - Dış girdi (URL, pano, dosya yolu), süreç başlatma, dosya silme/yazma, ağ, eşzamanlılık → Sonnet gözden geçirici **zorunlu**.
  - Saf mantık / belge → yönetici diff'e bakar.
  - Plan sonunda agy bağımsız inceleme (salt okunur, diff dosyası verilerek; komut çalıştırmaz).
- Kota: plan başında `bengu havuz`; tempo kuralı (kullanım > beklenen + 15) tetiklenirse dur. `xhigh`/`max` yok.
- Kullanıcı: başta plan, sonda kanıt (şema + gerçek çıktı + yapacağı 1–3 adım). Kopyala-yapıştır yok.

## Global Constraints
- Dil kodları koda gömülmez; `Config.source_lang` / `target_lang` (varsayılan `"en"` / `"tr"`) ve `--from` / `--to` bayraklarından gelir. EN→TR ve TR→EN ikisi de çalışmalı.
- Hiçbir satır sessizce atlanmaz; çevrilemeyen satır kaynak dilde kalır ve sayısı kullanıcıya bildirilir.
- **Satır kayması = 0 (Plan 1b tanımı):** her kaynak cue tam bir çıktı grubuna aittir; gruplar sıralı ve bitişiktir; grubun/olayın zamanı kaynak aralığının içindedir; kaynakta olmayan zaman üretilmez.
- Kullanıcıya görünen metin iki dilde (TR/EN), `src/gui/text.rs` ve `src/messages.rs` tablolarında; yeni anahtar iki dille birlikte eklenir.
- Commit mesajları İngilizce, Conventional Commits; son satır tam olarak `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` (alt ajan kendi model adını yazmaz). Yazar e-postası GitHub noreply (repo yerel ayarı).
- Her kullanıcıya görünen özellik `README.md` (EN) ve `README-tr.md` (TR) güncellemesiyle aynı commit'te gelir.
- Windows derlemesi kırılmaz (aşağıdaki cfg kuralı). Yollar `directories` crate'iyle.
- Python/Node bağımlılığı yok.
- Push: yalnız `rewrite` dalına, kullanıcı izniyle verilen otonom görevlerde. `main`, etiket, GitHub sürümü, AUR gönderimi **her seferinde** açık kullanıcı onayı ister.
- Her görev sonunda `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test` (+ `--features cuda` clippy) yeşil; push sonrası CI (Linux, Vulkan, Windows, Distros) yeşil görülmeden "bitti" denmez.

## Komutlar
- `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt`
- Bu makinede çalışan derleme: `cargo build --release --features cuda`
- Yerel derleme (libclang yok): `.cargo/config.toml` git'te YOK (gitignore); her klonda yerelde oluştur:
  `mkdir -p .cargo && printf '[env]\nWHISPER_DONT_GENERATE_BINDINGS = "1"\n' > .cargo/config.toml`
  (whisper-rs-sys build.rs değişkeni *herhangi bir değerle* tanımlıysa hazır bağlamaları kullanır; CI'da tanımlı olmamalı.) libclang kuruluysa dosyayı oluşturma.
- Hata ayıklama: `CHEVREN_DEBUG=1` (motor çağrıları, istek özeti, ses yeniden bağlanma; anahtar asla).
- UI görüntüsü (pencere yok, wgpu/Vulkan gerekir): `CHEVREN_SNAP_DIR=/mutlak/dizin cargo test --features gui,ui-snapshots ui_snapshots -- --ignored` her ekran/durumu 1900×1080, 1100×760, 700×640'ta `<ekran>-<durum>-<genişlik>.png` yazar (`library-default|empty|loading|menu|watch-options|delete|default-alpha60`, `jobs-default`, `quota-default`, `settings-connections|order|playback|look|look-light|cache|advanced|advanced-delete`; 17 durum × 3 = 51 dosya, her biri bir de `-en` ile); sahte satırlar `src/gui/snapshots.rs`.

## Kurallar (tekrarlanan hatalardan)
- Aynı hata ikinci kez olursa buraya tek satırlık kural ekle.
- **Platforma özgü kod modül düzeyinde kapılanır:** Linux/unix'e özgü işlev ayrı modülde durur ve `lib.rs`'te `#[cfg(...)] mod x;` ile kapılanır; içerideki `use`/sabitler tek tek kapılanmaz. Testlerde de aynı (`#[cfg(target_os = "linux")] mod ...`). Windows `dead_code`/`unused_import` hatası dört kez CI'da yakalandı.
- **Eşzamanlılık testlerinde gerçek `sleep` yok:** kanal/engel ile adım adım sür ya da `tokio` duraklatılmış zaman. Bir kez gerçek bir yarışı (kaybolan seek) gizledi.
- **tokio `watch::changed()`** değeri "görüldü" yapar; olay kaçırmamak için sayaç karşılaştır.
- **Dış süreç:** URL/girdi argümanlarından önce `--`; `kill_on_drop(true)`; yerel yollar kanonik.
- **Kullanıcı verisi silen komutlar:** TTY yoksa `--yes` olmadan reddet; yol koruması (mutlak, `..` yok, `chevren` bileşeni).
- **Gerçek kota harcayan denemeler** (Gemini) yalnız gerektiğinde ve sayıyla sınırlı; dayanıklılık testleri yalnız-yazıya-dökme (`--from en --to en`) veya sahte motorla.
- **Boru hattı/dayanıklılık denemelerinde çeviri motoru yerel Ollama** (`openai_compat`, `http://localhost:11434/v1`, şu an `gemma4:e4b` (biçimi tutturuyor; `translategemma` tutturmuyor, `qwen3:8b` anlam bozuyor)); Gemini yalnız kalite ölçümü için. Whisper + gemma4 (6,6 GB) 8 GB VRAM'e birlikte sığmaz — Whisper'lı denemede yerel çeviri sırayla.
- **Ölçüm olmadan kalite iddiası yok:** çeviri kalitesi, gecikme, istek sayısı gerçek çıktıyla raporlanır.
- **Arayüz işi önce görsel hedefle:** 3 genişlikte (≈1900/1100/700) ölçülü hedef ve sonuç görüntüleri bir Opus değerlendiricisinden geçer (agy ek göz); uygulayıcı ekransız görüntü testiyle kendi çıktısına bakar; hizasızlık ve kesik metin zorunlu düzeltmedir (Plan 5b ızgarası hizasız çıktı).
