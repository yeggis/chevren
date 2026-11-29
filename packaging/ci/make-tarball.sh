#!/bin/sh
# Builds chevren-<version>-x86_64-linux.tar.gz from target/release/chevren.
# Usage: make-tarball.sh <outdir>
set -eu
out="$1"
ver="$(target/release/chevren --version | awk '{print $2}')"
name="chevren-$ver-x86_64-linux"
stage="$(mktemp -d)/$name"
mkdir -p "$stage" "$out"
cp target/release/chevren LICENSE README.md README-tr.md CHANGELOG.md \
  packaging/chevren-url.desktop userscript/chevren.user.js "$stage/"
tar -C "$(dirname "$stage")" -czf "$out/$name.tar.gz" "$name"
echo "$out/$name.tar.gz"
