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

Subtitles are drawn on a translucent dark box so they stay readable over subtitles burned into the video. mpv cannot blur the video behind the text, so this is a tinted box, not real frosted glass.

```toml
[subtitle]
style = "box"            # or "outline" for plain outlined text
back_color = "#C0101418" # mpv #AARRGGBB (AA = opacity)
font_size = 44
margin_y = 40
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
