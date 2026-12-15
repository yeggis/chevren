# chevren

chevren translates YouTube subtitles on the fly so you can watch videos in a language you do not fully understand. Start it on a video and translated subtitles appear within moments, with the rest produced in the background as you watch.

**Status:** v2.0.0. It is a full rewrite in Rust; v1 (Python) lives at the `v1-python` tag. See [CHANGELOG.md](CHANGELOG.md).

## Quick start

1. **Install** chevren (below), plus `mpv` and `yt-dlp` (and `ffmpeg` for Whisper).
2. **Register the links:** `chevren setup` (once; lets the browser open `chevren://` links).
3. **Install the userscript** for the YouTube button (see "YouTube button"). Optional: you can also just run `chevren <URL>`.
4. **Add your Gemini key:** run `chevren config path`, open that file and put your key in `api_keys` of the `[[engines]]` block (see "Configuration"). Get a free key at <https://aistudio.google.com/apikey>.
5. **First run:** open a YouTube video and click the chevren button, or run `chevren 'https://www.youtube.com/watch?v=...'`. The first subtitles appear in mpv within a few seconds. If the video has no captions, chevren asks once to download the Whisper model (~574 MB).

## Installation

### Arch Linux (AUR)

```sh
yay -S chevren          # builds with Vulkan Whisper support
```

### Debian / Ubuntu / Fedora

Download the `.deb` or `.rpm` from the [Releases](https://github.com/yeggis/chevren/releases) page and install it with your package manager (`sudo apt install ./chevren_*.deb` or `sudo dnf install ./chevren-*.rpm`). These packages (and the portable `chevren-*-x86_64-linux.tar.gz` next to them) are CPU-only builds that run on any x86-64 CPU with AVX2 (2013 or newer). For GPU Whisper, build from source or use the AUR package.

### From source

Requires [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) and [`mpv`](https://mpv.io) on your `PATH`.

```sh
cargo install --path . --features cuda   # NVIDIA GPU (recommended for Whisper)
cargo install --path .                   # CPU only: works everywhere, Whisper is slow
```

Building Whisper needs `libclang` (and `cmake`). Without `libclang`, use the prebuilt bindings by creating an untracked `.cargo/config.toml` in your clone:

```sh
mkdir -p .cargo && printf '[env]\nWHISPER_DONT_GENERATE_BINDINGS = "1"\n' > .cargo/config.toml
```

### Uninstall

Remove the program with your package manager (`sudo pacman -R chevren`, `sudo apt remove chevren`, `sudo dnf remove chevren`, or `cargo uninstall chevren`). The package manager does not touch your personal data. To delete the cache, Whisper models, config and the files written by `chevren setup`, run this **before** removing the program:

```sh
chevren uninstall-data          # lists everything with sizes, asks y/N
chevren uninstall-data --yes    # no question
```

### System requirements

- `yt-dlp`, `mpv` (with the `gpu-next` video output, only for the experimental glass subtitle box) and, for Whisper, `ffmpeg`/`ffprobe` on the `PATH`.
- Whisper GPU builds: `--features cuda` needs the CUDA toolkit and `cmake` at build time; `--features vulkan` needs `cmake`, the Vulkan headers and `glslc`/`shaderc`. The default build is CPU-only: it works anywhere but is far slower than real time on the default model, so use a smaller one (`model = "small"`) if you stay on the CPU.
- The window (`chevren` with no arguments) plays video inside itself through `libmpv` (Linux: `libmpv.so.2`, found at run time; on Arch it comes with `mpv`, on Debian/Ubuntu `libmpv2`, on Fedora `mpv-libs`). Without it, or with "Open videos in an external mpv" on, the video opens in an ordinary mpv window and the window says so ("Video ayrı pencerede açıldı."). On Windows the window runs the translation but does not play video yet (it says so and the subtitles are written to the cache); use the terminal command there.
- Disk and memory: the default model is ~574 MB on disk. On the author's machine (RTX 2070, 8 GB) a run used about 1.1 to 1.7 GB of extra GPU memory for Whisper (peak 3.6 GB in use with the desktop's own 2.5 GB, 4.2 GB with mpv's glass box playing), far below the card's limit.

## Configuration

Find the config file with `chevren config path`. It is created with commented defaults on first run. Add at least one `[[engines]]` block; engines are tried in order, with fallback across models and keys:

```toml
source_lang = "en"
target_lang = "tr"

[[engines]]
kind = "gemini"
# Fast model first, the rest are fallbacks. Slower models can take a minute or more per request on the free tier.
models = ["gemini-3.5-flash-lite", "gemini-3.6-flash"]
# Backup keys only add quota if they come from a different Google Cloud project (limits are per project).
api_keys = ["YOUR_GEMINI_KEY"]
# Gemini thinking level; omitted from the request when unset. Some models reject "minimal".
thinking = "low"
# Per-request timeout in seconds (default 40); on timeout the next model is tried.
timeout_secs = 40

# Local model through an OpenAI-compatible server (e.g. Ollama)
[[engines]]
kind = "openai_compat"
base_url = "http://localhost:11434/v1"
models = ["YOUR_MODEL_NAME"]
# For a local thinking model, `thinking` is sent as `reasoning_effort` (e.g. "none").
# thinking = "none"
api_keys = []
```

**Request limits.** The Gemini free tier is limited by request count (per minute and per day, per model), not by tokens. chevren paces its requests so it waits for a free slot instead of running into a 429, counts the daily requests per key and model in `request-usage.json` in the cache folder (only a short hash of the key, never the key; the day resets at midnight Pacific time), and skips a model whose daily budget is used. A 429 that names a per-minute limit is waited out (at most 60 s) and retried; a per-day 429 retires that model for the day. Built-in free-tier defaults: `gemini-3.5-flash-lite` 15 per minute / 500 per day, `gemini-3.6-flash`, `gemini-3.8-flash` and `gemini-2.5-flash` 5 / 20; other models are unlimited. Override them per engine (`0` means unlimited, model names with dots need quotes) if your plan differs:

```toml
[engines.rpm]
"gemini-3.6-flash" = 10
[engines.rpd]
"gemini-3.6-flash" = 0
```

Each engine has a **profile** that sets how big its requests are and how long they may take. A cloud service has a quota, so it wants few big requests; a local model has none but is slow per line, so it wants small requests (a quick first subtitle, the GPU shared with Whisper) and a long timeout.

| | `cloud` | `local` |
|---|---|---|
| Detected when | everything else | `openai_compat` with a `base_url` host on your own machine or network: `localhost`, `127.0.0.0/8`, `0.0.0.0`, `::1`, `10/8`, `172.16/12`, `192.168/16`, link-local, `*.local`, `*.lan` |
| `first_batch_lines` | 8 | 4 |
| `batch_lines` | 120 | 20 |
| `timeout_secs` | 40 | 180 |
| `rpm` / `rpd` | built-in free-tier table for Gemini | none |

Per engine you can set `profile = "local"` or `"cloud"` (overrides the detection, e.g. for a server on another machine), `batch_lines`, `first_batch_lines` and `timeout_secs`. Precedence: the engine field, then the profile default. The top-level `batch_lines` / `first_batch_lines` still work and are the **cloud default**: they replace 120 / 8 for cloud engines and never apply to a local engine (they were written for a quota-bound service; to tune a local engine, set the fields in its own block). Requests are sized for the first engine in the list; if a request falls back to an engine whose `batch_lines` is smaller, it is sent there in consecutive chunks of at most that size (the lines before each chunk are its context, so no line moves or is skipped). A chunked batch of `k` chunks is allowed `6 + k` requests in all (one shared cap, failures included); chunks start at the engine the batch reached, so a failing cloud engine is not asked again for every chunk. **Order matters:** with a local engine first and cloud as fallback, batches are sized for the local engine, so Gemini gets small requests; put the cloud engine first when quota matters. `chevren usage` shows each model's profile.

To spend fewer requests, translation goes out in big batches (`batch_lines`, default 120; the first request stays small, `first_batch_lines = 8`, so the first subtitle is quick), and Whisper windows more than about a minute ahead of the playhead are held back and translated together; the window being watched is never held.

`CHEVREN_DEBUG=1` prints a request summary (per model, 429s, waits) at the end of a run.

**Privacy warning:** on the Gemini free tier, Google may use your submitted text (the subtitles) to improve its products and train models. Use a paid key or a local engine if that matters to you. Never share your config file; it holds your API keys.

### Subtitle appearance

By default subtitles sit on a flat, translucent black box drawn by mpv itself (like YouTube's captions); it is drawn together with the text, so it never lags it. The experimental `glass` and `apple` presets draw a rounded box with a small GLSL shader instead (mpv `--vo=gpu-next`; `glass` also blurs the video behind the text), sized from the measured subtitle text (the font is found with `fc-match`; without it widths are estimated). Pick a ready-made look with `preset`; any other key overrides the preset.

| preset | look |
|---|---|
| `flat` (default) | Inter SemiBold, 4.2 % of the video height, mpv's own box on 62 % black, 0.3 em padding, square corners |
| `glass` (experimental) | Inter SemiBold, 4.2 %, black 45 % tint, 24 px blur, white 15 % border, rounded 0.5 em; the shader box can trail the text by one video frame |
| `apple` (experimental) | Inter Medium, 4.4 %, black 70 % rounded box, no blur; same one-frame lag as `glass` |
| `netflix` | bold sans, 4.6 %, no box, black drop shadow |
| `classic` | mpv's square box on 75 % black, size 30 (the pre-preset look) |

```toml
[subtitle]
preset = "flat"             # "flat", "glass", "apple", "netflix" or "classic"
font = "Inter SemiBold"     # a font name mpv/fontconfig knows
font_size = "4.2%"          # % of the video height, or a number scaled to a 720-px-high video (30)
text_color = "#FFFFFF"      # #RRGGBB
text_opacity = 1.0          # 0.0-1.0
background_color = "#000000"  # tint of the box
background_opacity = 0.45   # 0 = no tint
box = true                  # false: no box
corner_radius = 0.5         # em (multiples of the font size), 0-2
padding_x = 0.7             # em, 0-3
padding_y = 0.3             # em, 0-3
blur = 24                   # 0-40; blur of the video behind the box
border_opacity = 0.15       # hairline white border of the glass box
edge = "shadow"             # "none", "outline" or "shadow"
position = "bottom"         # or "top"
margin = 24
controls_px = 100           # height of the player control bar in real px
```

If the video has burned-in subtitles at the bottom, try `position = "top"`. The glass box needs a working GPU renderer (`gpu-next`); if it is not in use, or the shader fails to load or compile, chevren prints one warning on stderr and switches to mpv's own square background box. With `preset = "classic"`, `blur > 0` blurs a full-width band behind the subtitle as before.

Invalid colours, opacities, sizes or choices stop chevren with a clear message. The older keys `style`, `back_color` and `margin_y` are still read; the new keys win when both are present.

**While watching.** The subtitle takes as little of the picture as possible: in a letterboxed window (black bars) it sits in the bottom bar, just above the control bar, and never moves; otherwise it stays at `margin` and, only while the control bar shows (mouse moving over the window or resting near its bottom edge) and would actually overlap it, lifts by exactly the overlap. `controls_px` is the bar height in real pixels (uosc: about 95). `r` / `R` move the subtitle up / down, `G` / `F` make it bigger / smaller (the same keys mpv uses for subtitle position and scale); an on-screen message shows the new value. The values are remembered for the next video in `subtitle-overrides.toml` next to `config.toml` (keys `margin`, `font_size`; delete the file to go back to the config). chevren never rewrites `config.toml` itself.

### Subtitle layout

Translated sentences are laid out the way professional subtitles are (Netflix Timed Text rules): at most 2 lines of 42 characters, long sentences split into consecutive short subtitles (no ellipsis), lines broken at punctuation and before conjunctions, event times snapped to the original caption boundaries, and a minimum of 1 s / maximum of 7 s on screen. The translation prompt asks the model for concise text (about 17 characters per second); set `CHEVREN_DEBUG=1` to see warnings for subtitles that still read too fast.

```toml
[layout]
max_lines = 2
max_chars_per_line = 42
max_cps = 17
min_duration_ms = 1000
max_duration_ms = 7000
chain_gap_ms = 500      # gaps shorter than this are closed (cues made contiguous)
```

### Whisper (videos without captions)

When a video has no usable captions, chevren listens to the audio itself with a local Whisper model and translates what it hears. With only YouTube's automatic captions, those start first (fast) and Whisper replaces the later parts as its windows finish. Only the few caption lines about to show (and not yet covered by Whisper) are translated, so no requests are spent on lines Whisper would replace; the subtitle on screen is never swapped mid-sentence. A local audio or video file works too (`chevren talk.mp3`): the file is the only source, and it needs `ffmpeg` (and `ffprobe` for the length).

```toml
[whisper]
enabled = true                    # false: videos without captions stop with an error
model = "large-v3-turbo-q5_0"     # see `chevren model list`
use_gpu = true                    # GPU when built with --features cuda or vulkan
window_secs = 30                  # audio transcribed per step (the first step is 10 s)
lookahead_secs = 120              # how far ahead of the playhead to transcribe
```

Whisper needs `ffmpeg` on the PATH. The model downloads on first use (it asks first when run in a terminal). Build with `--features cuda` (NVIDIA) or `--features vulkan` for GPU speed; the default build uses the CPU and is slow.

Measured on RTX 2070 (8 GB), CUDA build, default model `large-v3-turbo-q5_0`, real YouTube videos:

| Case | First subtitle | Whole video |
|---|---|---|
| No captions at all (3.3 min talk), Whisper only | 6.6 to 7.2 s | transcribed and translated in 15 to 20 s |
| Only auto captions (2 min video), auto first, Whisper replaces | 3.9 s | Whisper had replaced everything after 15 s |

The first subtitle includes starting mpv, yt-dlp, loading the model and the first translation; the spec ceiling is 30 s, so the default model stays. Over a 60 s playback the on-screen subtitle was sampled every 50 ms: no blank gap between neighbouring subtitles and no moment where the video was ahead of the subtitles. The Vulkan build and CPU speed are not measured yet.

Whisper can invent text in silence or music ("Thanks for watching", repeated lines). chevren drops known phrases, repeats and segments the model itself marks as non-speech, but an occasional made-up line can still get through: treat Whisper subtitles as a good guide, not a transcript.

## Usage

```sh
chevren <URL>                       # translate and watch in mpv
chevren <URL> --no-play             # only write the translated .srt to the cache
chevren <URL> --from tr --to en     # override the configured languages
chevren <file> --from en --to en    # transcription only: same language, no translation, no API key
chevren <URL> --refresh             # regenerate this video's subtitles from scratch
chevren cache list                  # list cached videos (see "Cache")
chevren usage [--json]              # today's requests, limits, remaining and quota reset time per model (alias: kota)
chevren config path                 # print the config file location
```

`chevren usage` shows, per model and key (short hash only), today's request count, the RPM/RPD limits from your config or the built-in free-tier table, what is left, and when the daily quota resets (Pacific midnight, shown in your local time). The count comes from a local file and only knows chevren's own requests: if another tool uses the same key, Google AI Studio shows a higher number. A model that answered with a daily-quota 429 is shown as full for the rest of the day. `--json` prints the same data in a stable schema for scripts or a GUI.

The first translated lines appear in mpv within seconds; the rest arrive in the background as you watch. Caption lines are grouped into whole sentences and translated together, so sentences are not left hanging (`max_group_lines` in the config, default 4). Finished translations are cached and reused instantly.

## YouTube button

A small userscript adds a chevren button to the YouTube player (bottom-right controls; a floating button appears if the player bar is not found). One click pauses the video and opens it in chevren at the current time.

1. Install [Violentmonkey](https://violentmonkey.github.io/) in Zen (or any Firefox/Chromium browser).
2. Open the raw script URL and confirm the install: <https://raw.githubusercontent.com/yeggis/chevren/main/userscript/chevren.user.js>
3. Run `chevren setup` once so the browser can hand `chevren://` links to chevren.

The script makes no network requests and collects nothing. It updates itself through Violentmonkey's normal update check whenever the `@version` in that file goes up. If the browser asks which program opens `chevren://` links, choose chevren.

## One-click from YouTube

`chevren setup` registers chevren as the handler of `chevren://` links for your user (no root): it writes `~/.local/share/applications/chevren-url.desktop` and runs `xdg-mime default`. After that the YouTube button (see above) opens the video in mpv at the time you paused it. `chevren setup --remove` undoes it. Linux only.

One window per user (Linux): while the chevren window is open, `chevren <URL>` and `chevren://` links go to that window instead of starting a second program; a `chevren://` link with no window open opens the window with it. `chevren <URL>` with options (`--from`, `--to`, `--start`, `--no-play`, `--refresh…`) always runs in the terminal.

```sh
chevren setup                       # register chevren:// links
chevren 'chevren://open?v=jNQXAC9IVRw&t=5'   # what the button does (t = start second)
chevren <URL> --start 90            # start 90 s in (mpv and Whisper both begin there)
```

Links are validated strictly: only `open` with an 11-character video id and an optional `t` (0-86400); anything else is refused. Because no terminal is open when the browser starts chevren, errors are shown as a desktop notification (`notify-send`). With Whisper, transcription starts at the requested time and the skipped beginning is filled in afterwards.

## The window

A **sidebar** on the left (a 64 px icon rail when the window is narrower than 900 px) holds the pages: **Library**, **Jobs** (with a count of the translations running or waiting; paused ones are not counted), **Quota**, and at the bottom **Settings** (Ctrl+,) with the first model's remaining requests for today ("Today 412 / 500 left"; shown only when the numbers are known). The **Jobs** page lists the background translations in three sections, *Now*, *Next* (queue order) and *Waiting* (paused or failed); a row shows the thumbnail, title, channel and model, the progress in percent and the buttons in a fixed column on the right (pause, resume, cancel; *Pause all* is in the header). A failed row says why and what to do — for a YouTube sign-in error, *Set up the session* opens Settings. The sidebar cannot be used to leave Settings while "Delete all personal data" is running (the program closes by itself when it ends). Where there is no player (Windows) the card menu still offers *Translate again* and *Rewrite with speech recognition*; they queue the video again. Adding a video that is already running or waiting changes nothing and says "This video is already queued." Texts that were already shown (an error line, a note) stay in the language they were made in when you switch the interface language; new ones follow the switch. The **Quota** page has one card per model, in chain order: requests left today (large) with the daily total and a bar, requests used today, the per-minute limit, when the quota resets (local time, "11.00 · 7 h 12 min later" style) and the measured quality rank. An exhausted model says the next one takes over; a local model says *Unlimited*; an unknown limit shows "—" (numbers come from the local counter and are never guessed). Cards are equally tall; under 640 px of content they stack in one column.

`chevren` with no arguments opens the window (the `gui` feature, on by default). With no video open it shows the **Library**: the title with a search box (title and channel name; folded into an icon in a narrow window), a 56 px link bar (focused on open; paste a YouTube link and press Enter, or just press Ctrl+V) with a split **Watch** button: Enter watches, Shift+Enter translates only, and the **⌄** next to it opens the watch options — *Translate only*, *Translation direction (this video)* ("English → Turkish" with a swap button; the language names come from a list, and it applies to this video only) and *Start at* (a mm:ss field; an invalid time turns the button off and says why); where there is no player (Windows) the main button is **Translate** and queues the video for a subtitle file. Below the bar a one-line offer shows when the clipboard holds a YouTube link ("On the clipboard: … [Enter to open]"), filter chips **All / Running / Ready / Problem** with their counts (they scroll sideways when they do not fit), and the videos as a grid of cards (one to five columns, by window width; the cards fill the row exactly). A card shows the thumbnail, length and a thin line along the thumbnail (solid where the video is translated, dashed where translation is still going; on hover a thick line for where you stopped, a play icon and a "12:40 resume" chip), the title (two lines), the channel (20 px photo, or the first letter in a coloured circle, and the name; clicking the name opens the channel in the browser) and a status chip. Entries saved before the channel and length were recorded get them in the background while the Library is open (thumbnails first, then the channel and length, then channel photos; one photo per channel is reused, and a failed lookup is not repeated in the same session); a file from your disk has no YouTube data, so its card shows a file icon on a plain picture and "Local file" where the channel would be. Only the cards on screen load their thumbnails. An empty library, a loading one and an unreadable cache each have their own screen. Translation keeps going in the background after you leave the player, one video at a time; each card says where it stands (`Translating · %45`, `2nd in queue`, `Paused · %30`, `Cancelled · %12`, the reason of an error, `Turkish ready`, `Not translated yet`) with small icon buttons for pause, resume and cancel (hover shows the name; resume also restarts an unfinished translation that has no job). Clicking a card plays it from where you left off. The `...` menu on a card opens above its button: resume ("12:40 resume") and watch from the start (only where there is a player), translate in the background (unless it is done), translate again, rewrite with speech recognition, go back to the previous translation, export the subtitles (.srt) to the Downloads folder (a note "Saved · name" with an *Open folder* button; a taken name gets " (2)"; no Downloads folder is an error, never a silent fallback), open the folder, open on YouTube and open the channel (only when known), and delete from the cache: the dialog lists every cached language with a tick box, deletes the ticked ones (all ticked removes the whole video, thumbnail included) and keeps the rest. A language that finishes while the dialog is open appears in it unticked; confirming with everything shown ticked removes the whole video only if no other language has appeared since, otherwise just the ones you saw. What each entry does is in its tooltip. Esc leaves a video and returns to the launcher.

On the first run, with no usable translation engine, the window asks how to translate: **Cloud** (paste a Gemini key and press Try; it is saved only when the test passes) or **On this computer** (Ollama is looked for at `localhost:11434` and its models are listed). The window first looks at your computer (graphics card and memory) and starts on what suits it: a weak or missing card starts on Gemini; a capable one starts on the recommended Ollama model, with its download size on the button ("Save and start · download 6.6 GB"). Nothing is downloaded before you click, and a model with no quality measurement is tagged "not measured" and never recommended. **Not now** skips it: videos that already have human-written Turkish subtitles still open. The choice goes to `app.toml` next to `config.toml` (owner-only permissions); `config.toml` is never rewritten.

### The player

While a video plays the window shows only the video and its subtitle. Move the mouse (or press a key) and the controls fade in: back and title on top; below, the progress line (played part 4 px solid; above it a plain 2 px line for the translated stretches, dashed where translation is still going), play, volume, `4:12 / 11:05`, "Translating · 58% · Stop" while it runs, the model button (`Gemini 3.1 Flash-Lite`), `Aa` and full screen. After 2 seconds without movement the controls and the cursor disappear. The subtitle rises above the controls while they are up, and no box ever covers the two subtitle lines.

The **model box** lists each model of your chain once, with its version (cloud or on this computer), the measured quality and speed where they are known, today's requests left, and one "Recommended" (the best measured model that still has requests), the translation direction, and "Translate again with this model · ~N requests" with its price; "Back to the previous translation" appears when there is one. The **`Aa` box** sets subtitle size, height and box (none / light / dark) on the live video; the values are kept in `subtitle-overrides.toml`. Quota, error, local-model and speech-model notices appear as strips at the top right. A link that arrives while a video plays opens a small card ("Open now" / "Watch later") instead of replacing the video.

Keys: Space / K play-pause, Left / Right 5 s, J / L 10 s, Up / Down volume, M mute, F full screen, C subtitles on/off, `+` / `-` (or Ctrl+= / Ctrl+-) subtitle size, Shift+Up / Shift+Down subtitle height, Esc closes a box, then leaves the video. The buttons never take keyboard focus, so Space always plays and pauses.

### Settings

Open with the **Settings** button in the sidebar, or Ctrl+, ; Esc goes back. The categories are a list on the left (wrapped chips above the content under 1300 px). Pages:

- **Connections:** Gemini keys are listed masked (last four characters at most); a line under each says today's request count; the key field hides what you type, and **Try** (the free model-list call, no quota) comes before **Add**; delete asks first. Ollama: the address (default `localhost:11434`), the installed models, and **Use** to add one. If only `config.toml` has connections, the page says so and offers **Move to the app**, which copies them into `app.toml` (`config.toml` is never touched); a line always says which file is in effect (`app.toml` wins when it has connections).
- **Model order:** connections and models with up/down; each model shows its measured translation score (labelled "measured", from `assets/model-quality.json`). Scores appear nowhere else.
- **Speech recognition:** a box says what this computer has (graphics card, video memory, memory; found by a background scan at start, **Scan again** repeats it; nothing is sent anywhere). Under it two lists: **translation models on this computer** (from a built-in catalog with verified download sizes) and **speech recognition models**. Each row has a radio (choosing a translation model adds it to the model order; choosing a speech model saves it in `app.toml`), tags (*Recommended*, *Demanding*, *Not advised*, *not measured*, *Installed*), a note on whether it fits video memory and a download button. Models are never downloaded without a click. A translation model is pulled through Ollama's own `/api/pull` with a progress line and a **Cancel**; the button is off, with the reason in its tooltip, when Ollama is not found. A speech model downloads with progress and **Delete** asks first; **Models folder** opens it. The speech model you pick is stored in `app.toml` and overrides `[whisper] model` of `config.toml`. With 8 GB of video memory or less the box says that speech recognition and local translation take turns. On a machine with no graphics card or under 4 GB a second box says translation is better in the cloud (**Add a key** goes to Connections) and suggests the small speech model `small-q5_1`: its button only selects it (it saves `whisper_model`, nothing is downloaded by that), and it reads *Selected* once it is the one in use. The recommended translation model is the same in Settings and on first run: only a model measured for your language pair is ever recommended, and an Ollama model name matches with or without `:latest`. A failed download is named in its note (the speech model or the Ollama model).
- **Cache:** total size (measured in the background), **Open folder**, **Clear** (asks first; speech models stay).
- **Playback:** clipboard watcher on/off (Linux; installs or removes the user service; on other systems the row is disabled and says why), open videos in an external mpv (next start), default translation direction (pick the two languages from a list; swap with one button).
- **YouTube session:** the browsers found on this computer, one row each (family, profile, a **Profile** menu when there are several); picking a row saves it at once. **Test** makes one yt-dlp request and the row shows "Works · tried 2 min ago" (or "Did not work" with the reason). "Not in the list?" takes a profile folder (Flatpak, Snap, portable install) and works out the family from which cookie file exists, without opening it; a `cookies.txt` path and "Off" are the other choices. Browsers no live trial has proven say so in their tooltip; on Windows a locked cookie store shows "Close the browser and try again".
- **Look:** theme (system, dark, light), interface language (system, Türkçe, English), reduce motion and **window opacity** (a slider from 100 % down to 80 %, saved when you let go; below 100 % it needs a compositor that supports transparent windows), applied at once. The language switches without a restart; "System" follows the system locale (`tr*` is Turkish, anything else English). It changes the window text and the text of commands started afterwards, not the translation direction; a clipboard watcher that is already running (`chevren watch`, or the service) keeps the language it started with until it is restarted.
- **Advanced:** register or remove the `chevren://` link handler (Linux; the same as `chevren setup`), open the settings folder, and **Delete all personal data…**: a dialog lists what would go (cache, models and data, settings and keys, the link and service entries) with sizes; **Delete everything** stays disabled until you type the confirmation word ("delete", or "sil" in Turkish; surrounding spaces and upper or lower case do not matter, and in Turkish both "SİL" and "SIL" are accepted). Every path is checked first (absolute, no `..`, inside a `chevren` folder; the home folder is never touched), nothing is removed if one fails the check, and the program stays installed. Once you confirm, running translations, model downloads and the picture loader are stopped first, and only then are the files removed, so nothing writes into the folders being deleted. When it is done the window closes at once.

Everything lands in `app.toml` (owner-only permissions, written atomically, next to `config.toml`; `chevren config path` shows the folder). Its keys: `[[engines]]` (connections with keys; when present they replace the `engines` of `config.toml` for both the window and the CLI), `external_player`, `clipboard_watch`, `whisper_model` (the speech model picked in Settings; a name outside the catalog is ignored), `theme` (`System`, `Dark`, `Light`), `ui_lang` (`system`, `tr`, `en`; unknown values read as `system`), `reduce_motion`, `window_alpha` (0.8 to 1.0, default 1.0; other values are clamped), `default_from`, `default_to`, `[youtube]`, `youtube_asked`. A file that cannot be read is reported, never silently ignored. Network tests, downloads, deletes and the service setup run in the background; the window never waits for them.

The app has its own icon: after install it appears in the launcher (`chevren.desktop`, category Video) and as the window icon; the icon sizes ship under `assets/icon/` and install into the hicolor theme.

## YouTube session

YouTube sometimes answers "Sign in to confirm you're not a bot". chevren can hand yt-dlp and mpv your browser session so the video opens. It never reads, copies or logs cookies or the browser profile. Only the browser name appears in output; the profile folder (or a `cookies.txt` path) is passed to yt-dlp and mpv as an argument and never shown. Add this to `app.toml` (next to `config.toml`; `chevren config path` shows the folder):

```toml
[youtube]
kind = "browser"             # or "cookies_file" with path = "/abs/cookies.txt"; default "off"
browser = "firefox"          # firefox, chrome, chromium, brave, vivaldi, edge
profile = "/home/you/.config/zen/xxxx.Default"  # optional; Firefox family: absolute profile folder
label = "Zen"                # only shown in messages
```

With `CHEVREN_DEBUG=1` only the label is printed ("tarayıcı oturumu: Zen"), never a path. You can also set it in the window (Settings, YouTube session). When YouTube asks for sign-in and no session is on, the window asks once ("YouTube giriş istiyor": use the first profile found, pick another, or "Hayır") and, on yes, opens the same video again. If you said no, or a session is on and YouTube still blocks, only an error line with a Settings button shows. The window's embedded player reads the setting at every load. A failed YouTube load is checked for the block within 8 seconds.

## Clipboard watcher

`chevren watch` (Linux, Wayland; needs `wl-clipboard` and `notify-send`) waits in the foreground. When you copy a YouTube link, a notification asks whether to translate it, with an "Aç" (open) button; pressing it starts `chevren <link>`. The notification stays for 60 seconds. While it is showing, copying the same link again does nothing; once it expired or was dismissed, copying the link again asks again; after you press "Aç" the same link is not asked about for 10 minutes. A link that was already on the clipboard when the watcher started is not offered. To run it in the background at every login: `chevren setup --watch` installs and starts a systemd user service (`~/.config/systemd/user/chevren-watch.service`); `chevren setup --watch --remove` stops and deletes it. It is never enabled unless you run that command.

## Cache

Every video gets a folder in the cache (`chevren cache path <id|URL|file>` prints it). Local files are identified by their content (size plus the first and last 1 MiB), not their path, so moving or renaming a file keeps its subtitles. Wherever a command takes `<target>`, an id, a YouTube URL (`watch?v=`, `youtu.be/`, `shorts/`) or a local file works; URLs are resolved without any network access.

```sh
chevren cache list                                # id, title, languages (✓ done, (kısmi) partial), source, size, updated
chevren cache rm <target> [--lang tr]             # remove a video, or just one language
chevren cache clear [--yes]                       # remove everything (asks y/N in a terminal)
chevren cache path <target>                       # print the video's cache folder
chevren cache export <target> --lang tr out.srt   # copy the cached .srt out
chevren cache restore <target> --lang tr          # swap the previous version back in
chevren <URL> --refresh                           # forget this video/language and redo it
chevren <URL> --refresh-whisper                   # redo only the Whisper part, keep caption lines
```

`--refresh` keeps the last completed version as `tr.prev.srt`; `cache restore` swaps it back (run it again to undo). Entries made before content ids existed show as "eski" (old) in the list and are not migrated.

When every translation key or model has hit its limit (for example the Gemini free tier on a long video), chevren prints one notice on stderr and keeps going: the remaining lines stay in the source language, and the count is reported at the end.

**Resuming.** A run that did not finish (translation quota spent, player closed, interrupted) is continued by running the same `chevren <URL>` again: Whisper windows that were already transcribed are not transcribed again, lines that were translated are kept, and only the lines left in the source language are sent to translation, with their original times. Nothing is resumed if the source language or the Whisper window length changed (it starts over); `--refresh` and `--refresh-whisper` always start over as before.

**Stopping.** `SIGTERM`, `SIGINT` (Ctrl-C) and `SIGHUP` end a run the same way closing mpv does: mpv is closed, its socket and temp files are removed, the part translated so far stays in the cache (never marked finished) and the next run resumes it. Exit code 143 / 130 / 129 (Windows: Ctrl-C, 130).

## Whisper model

Speech recognition for videos without captions uses a local Whisper model (ggml files from `ggerganov/whisper.cpp`, SHA-256 verified). The default is `large-v3-turbo-q5_0` (~574 MB).

```sh
chevren model list                  # models, sizes, installed or not
chevren model get large-v3-turbo-q5_0   # download (resumes if interrupted)
chevren model path                  # print the default model's file path
```

Models are stored in chevren's data directory under `models/`.

## Translation quality

Measured EN→TR quality of the translation models (2026-11-30): 60 lines from 3 videos, outputs shuffled and labelled, scored blind by two Claude judges (Opus and Sonnet; both gave identical rankings). Evidence and method: [`docs/quality/2026-11-30-en-tr/`](docs/quality/2026-11-30-en-tr/README.md). `chevren usage` shows the score per model.

| model | overall /10 | rank | format ok | s per 20 lines |
|---|---|---|---|---|
| gemini-3.5-flash-lite | 7.9 | 1 | 3/3 | ~1 |
| gemma4:e4b (Ollama) | 6.4 | 2 | 3/3 | 27–54 |
| qwen3.5:9b (Ollama) | 5.1 | 3 | 2/3 | 48–71 |
| aya-expanse:8b (Ollama) | 4.7 | 4 | 2/3 | 26–60 |
| glm4:9b (Ollama) | 3.4 | 5 | 1/3 | 36–79 |

`gemini-3.6-flash` and `gemini-3.8-flash` could not be measured (HTTP 503 / timeouts that day). The default chain stays flash-lite first (best measured and fastest); `gemma4:e4b` is the recommended local (`openai_compat`/Ollama) engine. Limits: 60 lines, 3 videos, LLM judges rather than humans.

## Limitations

Whisper timestamps are approximate: a subtitle may start slightly before or after the speech. Seeking forward restarts subtitle generation at the new position (the part you skipped is filled in afterwards). An interrupted run is continued from the cache, but a sentence that was still being held back at the last finished Whisper window may be missing until `--refresh-whisper`. Whisper can invent text in silence or music. The clipboard watcher needs Wayland, and `chevren setup` works on Linux only. See [CHANGELOG.md](CHANGELOG.md) for the full list.
