#!/usr/bin/env bash
# Builds the WebRTC-enabled wpewebkit package into ~/.cache/hyprshell/wpe-build/out.
set -eu
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORK="${XDG_CACHE_HOME:-$HOME/.cache}/hyprshell/wpe-build/pkg"
OUT="${XDG_CACHE_HOME:-$HOME/.cache}/hyprshell/wpe-build/out"
mkdir -p "$WORK" "$OUT"
cp "$HERE/PKGBUILD" "$WORK/PKGBUILD"
cp "$HERE"/*.patch "$WORK/"
# Already downloaded for a look at its options: no need to fetch it again.
T="${XDG_CACHE_HOME:-$HOME/.cache}/hyprshell/wpe-build/wpewebkit-2.54.3.tar.xz"
[ -f "$T" ] && [ ! -e "$WORK/wpewebkit-2.54.3.tar.xz" ] && ln -s "$T" "$WORK/wpewebkit-2.54.3.tar.xz"
cd "$WORK"
# --skippgpcheck: the tarball's checksum is in the PKGBUILD; the signature key is not in your keyring.
# WPE_INCREMENTAL=1 reuses the tree and build of the last run (for a small change).
EXTRA=""; [ "${WPE_INCREMENTAL:-}" = 1 ] && EXTRA="-e --skipchecksums"
PKGDEST="$OUT" MAKEFLAGS="-j$(nproc)" makepkg -f --noconfirm --skippgpcheck $EXTRA
echo "Built. Install with: sudo pacman -U $OUT/wpewebkit-*.pkg.tar.zst"
