#!/bin/sh
# Builds the PKGBUILD as a non-root user against the checked-out commit.
set -eu
repo="$(pwd)"; sha="$(git rev-parse HEAD)"
useradd -m builder 2>/dev/null || true
echo 'builder ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/builder
mkdir -p /home/builder/pkg
cp packaging/aur/chevren-git/PKGBUILD /home/builder/pkg/PKGBUILD
# Point the VCS source at the local checkout.
sed -i "s|^source=.*|source=(\"chevren::git+file://$repo#commit=$sha\")|" /home/builder/pkg/PKGBUILD
chown -R builder /home/builder
git config --global --add safe.directory "$repo"
git config --system --add safe.directory '*'
cd /home/builder/pkg
su builder -c 'makepkg --syncdeps --noconfirm --cleanbuild'
pacman -U --noconfirm /home/builder/pkg/chevren-git-*.pkg.tar.zst
chevren --version
pacman -R --noconfirm chevren-git
! test -e /usr/bin/chevren
