# Yerel ve bulut modeller arasında EN→TR çeviri kalitesinde açık fark var: gemini-3.5-flash-lite en iyi ve en hızlı

60 satırlık kör bir ölçümde `gemini-3.5-flash-lite` 7,9/10 aldı ve iki hakemde de birinci oldu. En iyi yerel model `gemma4:e4b` (6,4/10) ikinci geldi; `qwen3.5:9b`, `aya-expanse:8b` ve `glm4:9b` ondan belirgin geride. `gemini-3.6-flash` ve `gemini-3.8-flash` ölçülemedi (HTTP 503 / 40 sn zaman aşımı). Sonuçlar `assets/model-quality.json` içinde; `chevren usage` ve ileride GUI model menüsü bunu gösterir.

## Nasıl ölçüldü
1. 3 videodan (`channel`, `auto`, `whisper`: biri kanal altyazılı, biri otomatik altyazılı, biri Whisper çıktısı) 20'şer satır alındı (toplam 60), her model aynı boru hattı ve aynı istemle çevirdi (`gem2.json`, `lite.json`, `g4.json`, `loc-*.json`: ham çıktılar).
2. Çıktılar her dosya için karıştırılıp A–E etiketlendi (`paket.json`; etiket→model eşlemesi `anahtar.json`, hakemlere verilmedi).
3. İki bağımsız Claude hakemi (Opus: `opus.json`, Sonnet: `sonnet.json`) her aday için doğruluk, akıcılık ve altyazı uygunluğunu 1–10 puanladı, hataları listeledi ve sıraladı. İki hakem üç dosyada da birebir aynı sıralamayı verdi.
4. "Genel" = üç puanın ortalaması (dosya ve hakemler üzerinden ortalama). Sayılar `src/model_quality.rs` içindeki bir testle bu dosyalardan yeniden hesaplanıp JSON ile karşılaştırılır.

## Sonuç
| model | genel /10 | doğruluk | akıcılık | altyazı | ort. sıra (1–5) | hakem başına ağır hata | biçim tamam | 20 satır süresi (sn) |
|---|---|---|---|---|---|---|---|---|
| gemini-3.5-flash-lite | 7,94 | 7,67 | 8,50 | 7,67 | 1,00 | 2,0 | 3/3 (eski bir denemede JSON bir kez bozuldu) | ~1 |
| gemma4:e4b (Ollama) | 6,39 | 6,50 | 6,33 | 6,33 | 2,00 | 3,5 | 3/3 | 27–54 |
| qwen3.5:9b (Ollama, `reasoning_effort` none) | 5,06 | 5,33 | 4,83 | 5,00 | 3,33 | 6,5 | 2/3 | 48–71 |
| aya-expanse:8b (Ollama) | 4,67 | 3,83 | 5,50 | 4,67 | 4,00 | 9,5 | 2/3 | 26–60 |
| glm4:9b (Ollama) | 3,39 | 3,50 | 3,33 | 3,33 | 4,67 | 12,0 | 1/3 | 36–79 |
| gemini-3.6-flash | ölçülemedi | | | | | | | 503 |
| gemini-3.8-flash | ölçülemedi | | | | | | | 503 |

## Ne yapmalı
Varsayılan zincir flash-lite ile başlamaya devam eder (ölçülen en iyi ve en hızlı). Yerel (`openai_compat`/Ollama) için önerilen motor `gemma4:e4b`.

## Sınırlar
- Örneklem küçük: 60 satır, 3 video, tek dil çifti (EN→TR). Sıralama güçlü, puanların kendisi kesin değil.
- Hakemler insan değil, LLM (Claude Opus ve Sonnet); ikisi de aynı model ailesinden, ortak bir yanlılık olabilir.
- `gemini-3.6-flash` ve `gemini-3.8-flash` 2026-11-30'da iki farklı API projesinde de 503 verdi ya da 40 sn'de zaman aşımına uğradı; ölçüm yok, sonra tekrarlanmalı.
- Süreler o günkü makineye ve yüke bağlıdır (yerel modeller 8 GB VRAM'li GPU'da).
