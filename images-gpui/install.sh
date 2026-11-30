#!/usr/bin/env bash
#
# Builds and installs Hyprshell Images (the GPUI one) as `hyprshell-images`,
# in place of the Qt viewer, and makes it what opens pictures.
#
#   ./install.sh                build, install to ~/.local, set as default
#   ./install.sh --no-default   install, but leave the default viewer alone
#   ./install.sh --prefix /usr/local
#
# An existing hyprshell-images is kept as hyprshell-images.qt.

set -u
PREFIX="${HOME}/.local"
DEFAULT=1
while [ $# -gt 0 ]; do
    case "$1" in
        --no-default) DEFAULT=0 ;;
        --prefix)     shift; PREFIX="${1:-$PREFIX}" ;;
        -h|--help)    sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
command -v cargo >/dev/null 2>&1 || { echo "cargo (Rust) is needed to build this" >&2; exit 1; }
[ -e /usr/lib/libvulkan.so.1 ] || [ -e /usr/lib64/libvulkan.so.1 ] || [ -e /usr/lib/x86_64-linux-gnu/libvulkan.so.1 ] \
    || echo "note: no Vulkan loader found; GPUI draws on the GPU, so install your driver's Vulkan package"

echo "Building…"
( cd "$SRC" && cargo build --release ) || { echo "build failed" >&2; exit 1; }

echo "Installing…"
mkdir -p "$PREFIX/bin" "$PREFIX/share/applications"
if [ -e "$PREFIX/bin/hyprshell-images" ] && [ ! -e "$PREFIX/bin/hyprshell-images.qt" ] && ! cmp -s "$PREFIX/bin/hyprshell-images" "$SRC/target/release/hyprshell-images-gpui"; then
    mv "$PREFIX/bin/hyprshell-images" "$PREFIX/bin/hyprshell-images.qt"
fi
install -m 755 "$SRC/target/release/hyprshell-images-gpui" "$PREFIX/bin/hyprshell-images.new" && mv -f "$PREFIX/bin/hyprshell-images.new" "$PREFIX/bin/hyprshell-images"
sed "s#@BINDIR@#$PREFIX/bin#" "$SRC/hyprshell-images.desktop.in" > "$PREFIX/share/applications/hyprshell-images.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$PREFIX/share/applications" 2>/dev/null
echo "  $PREFIX/bin/hyprshell-images"

if [ "$DEFAULT" = 1 ] && command -v xdg-mime >/dev/null 2>&1; then
    types=$(sed -n 's/^MimeType=//p' "$PREFIX/share/applications/hyprshell-images.desktop" | tr ';' ' ')
    # shellcheck disable=SC2086
    xdg-mime default hyprshell-images.desktop $types && echo "  pictures open in Images"
fi
echo "Run it: hyprshell-images [picture or folder]"
