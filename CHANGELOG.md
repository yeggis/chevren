# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Library: older entries without a channel or length get them from YouTube in the background (thumbnails first, then channel and length, then channel photos; a channel's photo is downloaded once and copied for its other videos); a local file's card shows a file icon and "Local file". Card title lines are 20 px tall and the rows follow the design offsets.
- Background translation in the desktop window: leaving the player no longer stops the translation; the video keeps translating from where it was (cached lines are not translated again), one video at a time. Opening another video puts the running one in the queue; jobs left running when the window closes continue on the next start. Library cards show the state (`Çevriliyor · %n`, `Sırada`, `Duraklatıldı · %n`, `İptal edildi · %n`, `Hata: …`, `Hazır`) with Pause / Resume / Cancel buttons; the percent is the translated share of the video's length. Job state and coverage are kept in the video's `meta.json` (written under a lock).
- Library grid: cards fill the window width (1 to 5 columns, at least 260 px wide), larger thumbnails (`hq720`, falling back to `mqdefault`), only visible cards load images.
- YouTube session: Settings → "YouTube oturumu" can pass a browser's YouTube login (on Linux the profiles of Firefox, Zen, LibreWolf, Chromium, Chrome, Brave and Vivaldi are found automatically) or a `cookies.txt` file to yt-dlp and mpv, with a "Dene" check. When YouTube asks to sign in, the window asks once whether to use the first browser profile found. chevren never reads or copies cookies; only `tarayıcı oturumu: <browser>` appears in debug output.

### Fixed
- Background translation: a run that ends on its own with an unfinished translation no longer loses its job (a closed external mpv window keeps the video translating in the background; a background job shows `Hata: N satır çevrilemedi` or the missing-model error); leaving the player after an error no longer starts the failed video again or stops another video's background run; "Önceki çeviriye dön" and Settings → "Önbelleği temizle" now go through the session (the run stops first, the queue is emptied), and a thumbnail arriving after its video was deleted no longer brings the folder back.
- The glass subtitle box lagged behind the text: it was set with 12 separate mpv commands (each one resets the renderer, about 7 ms, so the box took ~85 ms and passed through half-updated shapes) and, when the text ended, it stayed on for another 250 ms. It is now set with one command (about 7 ms), and the switch-off delay is 100 ms (measured in real mpv: back-to-back cues and `sub-reload` during a cue send no empty text at all, so the delay is only a safety margin). Box removal: 250 ms to about 107 ms.
- A run ended by `SIGTERM` / `SIGINT` / `SIGHUP` said "kesildi: oynatıcı kapatıldı" even with `--no-play` (no player at all); it now says a termination signal was received. Closing mpv itself is not a signal and ends a run normally.
- Auto captions plus Whisper: when you seek ahead right after opening and Whisper finishes an earlier window while the playhead is elsewhere, that window's auto captions were kept as "already past" and Whisper's text was thrown away, so seeking back showed wrong captions (video y9UtF3B53fE, 0-12 s). The playhead now only protects the window it is in; a window it jumped past or has not reached is replaced whole.
- Auto captions: sound-only caption lines (`[Music]`, `[Applause]`, `♪`) are dropped before translation. Grouped with the speech that follows them, they pulled the subtitle's start to the tag's time, so the Turkish text showed seconds early over other speech (video y9UtF3B53fE: text of 5-10 s shown from 0.4 s).
- Whisper no longer crashes (segfault in ggml) when another program, e.g. a local Ollama model, takes the GPU memory during a run: the Whisper state (its GPU compute buffers) is created once at model load and reused for every window instead of being re-allocated per window. If that one allocation fails, chevren says so in Turkish and suggests `use_gpu = false` instead of crashing.
- `SIGTERM`, `SIGINT` and `SIGHUP` (Ctrl-C on Windows) no longer leave mpv running: the run is dropped like on an early error, so mpv (and the audio/engine children) are killed and the mpv socket and glass-shader file are removed. The cache keeps the partial track and is never marked finished; exit code 143 / 130 / 129 (Windows 130). A crash or `SIGKILL` of chevren cannot clean up, but on Linux mpv and the audio ffmpeg now get `SIGTERM` from the kernel (`PR_SET_PDEATHSIG`) when chevren dies, so they no longer outlive it (the socket and temp files stay behind).
- `chevren watch`: the offer notification stayed only 15 s, so pressing "Aç" a bit later did nothing (and in fullscreen it was easy to miss); it now stays 60 s. An offer that expired or was dismissed no longer blocks the link for 10 minutes: copying it again asks again (a 3 s cooldown absorbs clipboard managers re-setting the same content); while an offer is showing, the same link is not offered twice, and after "Aç" it is not asked about for 10 minutes. The link already on the clipboard when the watcher starts is no longer offered.
- `chevren watch` killed with `SIGTERM` (or `SIGKILL`) no longer leaves its `wl-paste --watch` child running (and calling the hook on every clipboard change): on Linux the kernel now signals wl-paste, and a pending `notify-send` offer, when the watcher dies.

### Changed
- `--no-play` (and a background job in the window) with auto captions, Whisper enabled and the speech model missing: the run now fails with the model error after writing the translated auto captions (it used to end with a warning and exit code 0, leaving an unfinished translation nobody was told about). With a player the auto captions still play and the warning stays.
- The default subtitle preset is now `flat`: a translucent black box (62 %, 0.3 em padding) drawn by mpv together with the text, so it cannot lag it, and it needs no shader or `gpu-next`. The shader presets `glass` and `apple` are marked experimental because their box is applied one video frame after the text (measured 40 ms at 25 fps); set `preset = "glass"` to keep the old look. A native box now takes its padding from `padding_y`.
- Engine profiles: each engine is `local` (`openai_compat` on localhost / 127.0.0.1 / ::1, or `profile = "local"`) or `cloud`. Local defaults: first request 4 lines, then 20, timeout 180 s, no rpm/rpd; cloud keeps 8 / 120 / 40 s (the top-level `batch_lines` / `first_batch_lines` are the cloud default and never apply to local engines). New per-engine `batch_lines`, `first_batch_lines` (and `profile`); `timeout_secs` now defaults per profile. Requests are sized for the first engine; a batch that falls back to an engine with a smaller `batch_lines` is sent there in chunks (context carried, no line shifted), with one shared request budget of 6 + one per chunk (chunks start at the engine the batch reached, so a failing cloud engine is not retried per chunk). Local detection also covers 127.0.0.0/8, 0.0.0.0, ::ffff:127.0.0.1, private LAN ranges, link-local and `*.local` / `*.lan` names. `chevren usage` shows the profile (`PROFİL` column, `profile` in `--json`). Fixes local engines timing out on 120-line batches (a 20-line batch took 27-54 s with `gemma4:e4b`).
- Fewer translation requests with auto captions plus Whisper: the auto captions are no longer all translated up front (Whisper replaces most of them). Only a small batch at the playhead (and again after a seek, or when the playhead runs past the translated lines) is translated, and nothing where a Whisper window already covers; lines nobody covers are filled in once Whisper has finished or stopped, so the captions stay complete. In a scripted 10 min session (300 caption lines) the whole-track requests (4: 8 + 120 + 120 + 52 lines) became 3 small ones.
- Whisper windows: the window at the playhead now takes the following windows that are already queued (up to one batch) instead of going out alone; it still never waits for more windows.
- `openai_compat` engines send `thinking` as `reasoning_effort` (e.g. `"none"` for local thinking models); an empty reply now counts as a failed request instead of a protocol error.
- Gemini: if a model answers 400 to the reply schema, the request is repeated once without it and that model skips the schema from then on.
- A 5xx, network or timeout error is retried once on the same model/key after 2 s before the next one is tried (4xx other than 429 is not retried).
- A model/key given up after three per-minute 429s is usable again once the minute has passed; only a spent daily quota keeps it out for the day.
- A systematically bad reply format no longer explodes into hundreds of requests: a bad reply is retried once, then the next model/key is tried, the batch is halved at most once, and at most 6 such requests are spent per batch; the rest stays in the source language (was ~4 requests per line).
- Gemini requests now send a `responseSchema` (groups of `ids` + `text`, `open_tail`) so the reply keeps to the expected shape.
- Fewer wasted translation requests: a reply that is damaged or covers only part of the batch (the model writing `id` for `ids`, a missing quote, a cut-off reply) keeps its valid leading groups, and only the remaining lines are requested again (once) instead of re-sending or halving the whole batch.

### Added
- A window (`chevren` with no arguments; `gui` feature, on by default): launcher with the recently watched list and where you stopped, first-run set-up (cloud key or local Ollama), video playing inside the window through `libmpv` loaded at run time (external mpv when it is missing or chosen in Settings; no playback on Windows yet), player controls with progress/translation line, model box (translate again with another model, back to the previous translation), `Aa` subtitle size/height/box, quota/error/local-model/speech-model strips, an incoming-link card, keyboard shortcuts, and a Settings page (connections with tests, model order with measured scores, speech models, cache, playback, look). Its settings live in `app.toml` next to `config.toml`; `engines` there take precedence over `config.toml` for the window and the CLI, and `config.toml` is never rewritten. One window per user: `chevren <URL>` and `chevren://` links go to the open window.
- Measured EN→TR translation quality per model (`assets/model-quality.json`, evidence in `docs/quality/2026-11-30-en-tr/`): `chevren usage` shows a quality column (`KALİTE (EN→TR)`) and `usage --json` gets an optional `quality` object per model plus `quality_pair`; `model_quality::tooltip_tr` provides a one-line Turkish tooltip for a future GUI model menu. Default chain unchanged (flash-lite first); `gemma4:e4b` recommended for local use.
- `chevren usage` (alias `kota`, `--json`): per-model requests today, RPM/RPD limits, remaining requests and the quota reset time in local time; a daily-quota 429 marks the model full. Every request is now counted in `request-usage.json`, even for models without a configured daily limit.
- Unfinished runs resume from `<lang>.cues.json` (format version 2: per-cue `translated` flag and a resume key). Finished Whisper windows are not transcribed again, translated lines are kept, and lines left in the source language are translated on the next run.
- One stderr notice when every translation key and model is spent; Whisper keeps going so its cues are cached for the resume.
- `CHEVREN_DEBUG=1` notes when the audio stream is reconnected (`-ss` position).
- Subtitles take as little picture as possible: in a letterboxed window they sit in the bottom black bar above the control bar and never move; otherwise they lift only by the real overlap with the control bar (`[subtitle] controls_px`, default 100). `r`/`R` (height) and `G`/`F` (size) adjust them live and the values persist in `subtitle-overrides.toml` beside `config.toml`.

## [2.0.0] - 2026-11-30

chevren v2 is a ground-up rewrite. v1 (Python plus a browser extension) stays available at the `v1-python` tag.

### Added
- Rust rewrite: one `chevren` binary, no Python or Node runtime.
- Playback in mpv: translated subtitles are loaded live, the first ones within seconds, the rest produced in the background while you watch.
- Captions plus Whisper: YouTube captions are used when present; videos without usable captions are transcribed locally with Whisper (default `large-v3-turbo-q5_0`, SHA-256 verified model download, `chevren model list|get|path`). Automatic captions start first and Whisper replaces later parts as its windows finish. A look-ahead scheduler follows the playhead, and seeking restarts generation at the new position.
- Local audio and video files work as sources; `--from X --to X` transcribes without translating (no API key needed).
- Sentence grouping: caption lines are merged into whole sentences and translated together; every source line still belongs to exactly one group (line shift is zero).
- Netflix-style subtitle layout: at most 2 lines of 42 characters, 17 characters per second, 1 to 7 s on screen, line breaks at punctuation and conjunctions, contiguous events. Configurable under `[layout]`.
- Rounded glass subtitle box drawn with a GLSL shader on mpv `gpu-next`, with presets `glass`, `apple`, `netflix` and `classic`, plus fine-grained `[subtitle]` settings. Falls back to mpv's square box if the shader cannot load.
- Translation engines: Gemini (several models and keys with fallback and per-request timeouts) and any OpenAI-compatible server such as Ollama.
- Cache commands: `chevren cache list|rm|clear|path|export|restore`, `--refresh`, `--refresh-whisper`, content-based ids for local files, and a kept previous version (`tr.prev.srt`).
- One-click opening: `chevren://` links (`chevren setup`), a YouTube userscript that adds a player button, and `chevren <URL> --start SECONDS`.
- Clipboard watcher: `chevren watch` offers to translate copied YouTube links; `chevren setup --watch` installs an optional systemd user service.
- Faster video info through rustypipe with a yt-dlp fallback.
- Packaging: AUR (`chevren` and `chevren-git`), `.deb`, `.rpm` and a portable `.tar.gz` for Linux x86_64; `chevren uninstall-data` removes personal data before uninstalling.
- Debugging aid: `CHEVREN_DEBUG=1` prints model, line count, time and outcome for every engine call.

### Changed
- Gemini: if a model answers 400 to the reply schema, the request is repeated once without it and that model skips the schema from then on.
- A 5xx, network or timeout error is retried once on the same model/key after 2 s before the next one is tried (4xx other than 429 is not retried).
- A model/key given up after three per-minute 429s is usable again once the minute has passed; only a spent daily quota keeps it out for the day.
- A systematically bad reply format no longer explodes into hundreds of requests: a bad reply is retried once, then the next model/key is tried, the batch is halved at most once, and at most 6 such requests are spent per batch; the rest stays in the source language (was ~4 requests per line).
- Gemini requests now send a `responseSchema` (groups of `ids` + `text`, `open_tail`) so the reply keeps to the expected shape.
- Configuration moved to a new TOML file (`chevren config path`); the v1 config is not read.
- The cache moved to a new location with a new layout; v1 cache entries are not migrated.
- The AUR package now builds the Rust binary (Vulkan Whisper) instead of installing Python code.
- Release binaries (`.deb`, `.rpm`, `.tar.gz`) are built without `-march=native`, so they run on any x86-64 CPU with AVX2 (Haswell or newer, 2013+). The AUR package builds on your own machine and keeps native tuning.

### Removed
- The Python implementation and the browser extension of v1.

### Known limitations
- Whisper timestamps are approximate; a subtitle can start slightly before or after the speech.
- Whisper can invent text in silence or music; known phrases and repeats are filtered but an occasional made-up line gets through.
- An interrupted Whisper run is not resumed; seeking forward fills the skipped part afterwards.
- `--refresh-whisper` reruns the whole language rather than resuming.
- The CPU-only build is far slower than real time on the default model; use a smaller model (for example `small`) or a GPU build (`--features cuda` or `vulkan`).
- The Vulkan build and CPU speed are only compile-tested or unmeasured; measurements were taken on an RTX 2070 CUDA build.
- The clipboard watcher needs Wayland (`wl-clipboard`) and `notify-send`; `chevren setup` is Linux only. The userscript was not tested on every browser.
- Gemini free tier: Google may use submitted subtitle text for training. Use a paid key or a local engine if that matters.

[2.0.0]: https://github.com/yeggis/chevren/releases/tag/v2.0.0
