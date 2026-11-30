# Hyprshell Images, in GPUI

The image viewer of `../images`, rebuilt in [GPUI](https://crates.io/crates/gpui)
(Zed's UI framework): the same title bar, filmstrip, side arrows, info panel,
toast, springs and keys, drawn the same way, with the shell's colours.

    ./install.sh                build, install to ~/.local as hyprshell-images, set as default
    ./install.sh --no-default   install, but leave the default viewer alone

Or run it from here: `cargo build --release`, then
`target/release/hyprshell-images-gpui [picture or folder]`. An existing
`hyprshell-images` (the Qt one) is kept as `hyprshell-images.qt`.

| | |
|---|---|
| ← → · Page Up/Down · Space · Backspace · ↑ ↓ | previous and next |
| Home · End | first and last |
| wheel · Ctrl+wheel · + − | zoom, about the pointer |
| double-click | look closer, or fit again |
| drag · two fingers | move about a zoomed picture |
| sideways swipe | previous and next, when it fits |
| 0 · 1 | fit · one picture pixel per screen pixel |
| R · Shift+R | turn |
| F · F11 | full screen |
| I | info panel |
| Ctrl+C | copy the picture |
| Delete | move it to the bin |
| Ctrl+O | open another (Files' dialog), or drop one on the window |
| Esc | leave full screen, then fit, then quit |

Formats: PNG, JPEG (turned the right way up by their EXIF), GIF, WebP and APNG
(played), BMP, TIFF, ICO and SVG.

The colours come from the palette file the shell writes for the browser
(`~/.config/hyprshell/firefox-colors.css`), reloaded when it changes, so it
follows light and dark, the accent, and the Mac-style window buttons.

## What differs from the Qt one

- **Turning is instant:** the original spins the picture on a spring; here the
  pixels are turned in one go.
- **No pinch-to-zoom:** GPUI doesn't pass touchpad pinches on. Ctrl+wheel and
  two-finger scrolling do the rest.
- **Copy** puts the picture on the clipboard as PNG; the Qt one also adds the
  file's address, so pasting into a file manager gave the file.
- **Fewer formats:** AVIF, HEIC and JPEG XL need more than `image` reads.
- **Set as wallpaper** now goes through the shell's command file, which works
  with the Rust shell (the Qt one called a program that no longer exists).
- **Needs Vulkan** (GPUI draws on the GPU), and so can't run in the test
  desktop, which has no GPU.

`vendor/xattr` is `xattr 0.2.3` with a one-line fix: a dependency of GPUI's HTTP
client uses `libc::ENOATTR`, which current `libc` doesn't have on Linux.
