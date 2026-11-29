#!/bin/sh
# Proves a release build is portable: ggml was configured without -march=native
# and the binary contains no AVX-512 instructions (zmm registers).
# Usage: check-portable.sh /path/to/chevren
set -eu
bin="$1"
cache="$(find -L target/release/build -path '*whisper-rs-sys*/out/build/CMakeCache.txt' | head -n 1)"
test -n "$cache" || { echo "whisper CMakeCache.txt not found" >&2; exit 1; }
grep -E '^GGML_NATIVE:' "$cache"
grep -q '^GGML_NATIVE:BOOL=OFF' "$cache" || { echo "GGML_NATIVE is not OFF" >&2; exit 1; }
# crc32fast ships an AVX-512 routine that is only called after a runtime CPU check
# (is_x86_feature_detected), so functions named *avx512* are allowed; any other zmm use is not.
n="$(objdump -d "$bin" | awk '/^[0-9a-f]+ <.*>:$/{f=$2} /zmm/ && f !~ /avx512/{c++} END{print c+0}')"
echo "zmm uses outside runtime-dispatched *avx512* functions in $bin: $n"
test "$n" -eq 0 || { echo "binary uses AVX-512 unconditionally; not portable" >&2; exit 1; }
