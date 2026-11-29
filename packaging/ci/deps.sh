#!/bin/sh
# Installs build + smoke-test dependencies in a clean distro container.
set -eu
distro="$1"
case "$distro" in
  arch)
    pacman -Syu --noconfirm --needed base-devel git cmake clang ffmpeg espeak-ng curl pkgconf sudo
    ;;
  ubuntu)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends build-essential git cmake clang libclang-dev \
      ffmpeg espeak-ng curl ca-certificates pkg-config xz-utils tar
    ;;
  fedora)
    dnf install -y gcc gcc-c++ make git cmake clang clang-devel ffmpeg-free espeak-ng \
      curl pkgconf-pkg-config tar xz
    ;;
esac
if ! command -v cargo >/dev/null 2>&1; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
