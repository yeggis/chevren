#!/bin/sh
# Transcribe-only end-to-end check with the installed/built chevren binary.
# Usage: smoke.sh /path/to/chevren
set -eu
bin="$1"
work="$(mktemp -d)"
export XDG_CONFIG_HOME="$work/config" XDG_CACHE_HOME="$work/cache" XDG_DATA_HOME="$work/data"
mkdir -p "$work/config"
"$bin" --version
"$bin" model get tiny
cfg="$("$bin" config path)"
mkdir -p "$(dirname "$cfg")"
printf '[whisper]\nmodel = "tiny"\n' > "$cfg"
espeak-ng -v en -s 140 -w "$work/sample.wav" \
  "Hello everyone. Today we are going to talk about how to cook a simple meal at home. First, you need fresh vegetables and a sharp knife."
"$bin" --no-play --from en --to en "$work/sample.wav"
"$bin" cache export "$work/sample.wav" --lang en "$work/out.srt"
cat "$work/out.srt"
grep -q -- '-->' "$work/out.srt"
