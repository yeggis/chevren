# chevren

chevren translates YouTube subtitles on the fly so you can watch videos in a language you do not fully understand. Start it on a video and translated subtitles appear within moments, with the rest produced in the background as you watch.

**Status:** v2 is under development. v1 (Python) lives at the `v1-python` tag.

## Installation

Requires [`yt-dlp`](https://github.com/yt-dlp/yt-dlp) and [`mpv`](https://mpv.io) on your `PATH`.

```sh
cargo install --path .
```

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
# Per-request timeout in seconds (default 20); on timeout the next model is tried.
timeout_secs = 20

# Local model through an OpenAI-compatible server (e.g. Ollama)
[[engines]]
kind = "openai_compat"
base_url = "http://localhost:11434/v1"
models = ["YOUR_MODEL_NAME"]
api_keys = []
```

**Privacy warning:** on the Gemini free tier, Google may use your submitted text (the subtitles) to improve its products and train models. Use a paid key or a local engine if that matters to you. Never share your config file; it holds your API keys.

### Subtitle appearance

The settings mirror YouTube's caption options. Defaults are small (about 4 % of the video height) on a 75 % opaque black box.

```toml
[subtitle]
font = "sans-serif"
font_size = 30              # scaled to a 720-px-high video
text_color = "#FFFFFF"      # #RRGGBB
text_opacity = 1.0          # 0.0-1.0
background_color = "#000000"
background_opacity = 0.75   # 0 = no background
box = true                  # false: no background box
edge = "none"               # "none", "outline" or "shadow"
position = "bottom"         # or "top"
margin = 24
blur = 0                    # 0-20; above 0 blurs the video behind the subtitles (experimental)
```

If the video has burned-in subtitles at the bottom, try `position = "top"`. **Blur (experimental):** with `blur > 0` chevren loads a small GLSL shader (mpv `--vo=gpu-next`) that blurs a band of the video exactly where the current subtitle is drawn, and switches it on and off as subtitles appear and disappear. It needs a working GPU renderer; if the connection to mpv fails, playback continues without blur. `blur = 0` loads nothing.

Invalid colours, opacities or choices stop chevren with a clear message. The older keys `style`, `back_color` and `margin_y` are still read; the new keys win when both are present.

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

## Usage

```sh
chevren <URL>                       # translate and watch in mpv
chevren <URL> --no-play             # only write the translated .srt to the cache
chevren <URL> --from tr --to en     # override the configured languages
chevren cache list                  # list cached videos
chevren cache clear                 # delete all cached subtitles
chevren config path                 # print the config file location
```

The first translated lines appear in mpv within seconds; the rest arrive in the background as you watch. Caption lines are grouped into whole sentences and translated together, so sentences are not left hanging (`max_group_lines` in the config, default 4). Finished translations are cached and reused instantly.

## Limitations

Whisper support for videos without captions arrives in the next release.
