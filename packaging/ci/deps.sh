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
  # Throwaway CI container: fetch the official rustup installer over HTTPS to a
  # file (no `curl | sh`), then run it. Distro rust packages are not used: they
  # lag behind the MSRV (1.85) on Ubuntu and are not pinned on Arch/Fedora, so
  # one rustup path keeps all three distros on the same toolchain.
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs -o /tmp/rustup-init.sh
  sh /tmp/rustup-init.sh -y --profile minimal
  rm -f /tmp/rustup-init.sh
fi
