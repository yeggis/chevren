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

By default subtitles sit on a rounded **glass** box: the video behind the text is blurred, tinted dark and edged with a hairline, and the box wraps the text with even padding. mpv cannot draw this itself, so chevren draws the box with a small GLSL shader (mpv `--vo=gpu-next`) and sizes it from the measured subtitle text (the font is found with `fc-match`; without it widths are estimated). Pick a ready-made look with `preset`; any other key overrides the preset.

| preset | look |
|---|---|
| `glass` (default) | Inter SemiBold, 4.2 % of the video height, black 45 % tint, 24 px blur, white 15 % border, rounded 0.5 em |
| `apple` | Inter Medium, 4.4 %, black 70 % rounded box, no blur |
| `netflix` | bold sans, 4.6 %, no box, black drop shadow |
| `classic` | mpv's square box on 75 % black, size 30 (the pre-preset look) |

```toml
[subtitle]
preset = "glass"            # "glass", "apple", "netflix" or "classic"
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
```

If the video has burned-in subtitles at the bottom, try `position = "top"`. The glass box needs a working GPU renderer (`gpu-next`); if it is not in use, or the shader fails to load or compile, chevren prints one warning on stderr and switches to mpv's own square background box. With `preset = "classic"`, `blur > 0` blurs a full-width band behind the subtitle as before.

Invalid colours, opacities, sizes or choices stop chevren with a clear message. The older keys `style`, `back_color` and `margin_y` are still read; the new keys win when both are present.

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

When a video has no usable captions, chevren listens to the audio itself with a local Whisper model and translates what it hears. With only YouTube's automatic captions, those start first (fast) and Whisper replaces the later parts as its windows finish; the subtitle on screen is never swapped mid-sentence. A local audio or video file works too (`chevren talk.mp3`): the file is the only source, and it needs `ffmpeg` (and `ffprobe` for the length).

```toml
[whisper]
enabled = true                    # false: videos without captions stop with an error
model = "large-v3-turbo-q5_0"     # see `chevren model list`
use_gpu = true                    # GPU when built with --features cuda or vulkan
window_secs = 30                  # audio transcribed per step (the first step is 10 s)
lookahead_secs = 120              # how far ahead of the playhead to transcribe
```

Whisper needs `ffmpeg` on the PATH. The model downloads on first use (it asks first when run in a terminal). Build with `--features cuda` (NVIDIA) or `--features vulkan` for GPU speed; the default build uses the CPU.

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

## Whisper model

Speech recognition for videos without captions uses a local Whisper model (ggml files from `ggerganov/whisper.cpp`, SHA-256 verified). The default is `large-v3-turbo-q5_0` (~574 MB).

```sh
chevren model list                  # models, sizes, installed or not
chevren model get large-v3-turbo-q5_0   # download (resumes if interrupted)
chevren model path                  # print the default model's file path
```

Models are stored in chevren's data directory under `models/`.

## Limitations

Whisper timestamps are approximate: a subtitle may start slightly before or after the speech, and a sentence cut by a window edge is translated in two parts. Seeking ahead does not reorder the Whisper windows yet; they are transcribed in order. An interrupted Whisper run is not resumed (it starts over).
