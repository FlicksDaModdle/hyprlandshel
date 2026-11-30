# Hyprshell Images

The image viewer, written in Rust with [GPUI](https://crates.io/crates/gpui)
(Zed's UI framework), in the shell's design and colours: a Photos-style home page
of your pictures by day, then a title bar, filmstrip, side arrows, info panel and
keys. Installing it makes it what opens pictures.

    ./install.sh                build, install to ~/.local, set as default
    ./install.sh --no-default   install, but leave the default viewer alone

Or run it from here: `cargo build --release`, then
`target/release/hyprshell-images [picture or folder]`. With nothing to open it
shows the home page.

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

## Good to know

- **Needs Vulkan** (GPUI draws on the GPU), so it can't run in the test desktop,
  which has no GPU. It starts in about 90 ms because, when there is an AMD or
  Intel GPU, only that Vulkan driver is loaded (an NVIDIA one that has nothing to
  drive costs about 230 ms). `HYPRSHELL_IMAGES_TIMING=1` prints the start-up stages.
- **Turning** is instant rather than a spin, **copy** puts a PNG on the clipboard,
  and **pinch-to-zoom** isn't passed on by GPUI (Ctrl+wheel and two-finger
  scrolling do the rest).
- **Formats**: AVIF, HEIC and JPEG XL aren't read.
- **Set as wallpaper** goes through the shell's command file.

`vendor/xattr` is `xattr 0.2.3` with a one-line fix: a dependency of GPUI's HTTP
client uses `libc::ENOATTR`, which current `libc` doesn't have on Linux.
