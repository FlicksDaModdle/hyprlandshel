# Hyprshell Images — a GPUI trial

The image viewer rebuilt in [GPUI](https://crates.io/crates/gpui) (Zed's UI
framework), to compare with the Qt one in `../images`. Not installed by
anything; build and run it by hand:

    cd images-gpui && cargo build --release
    target/release/hyprshell-images-gpui ~/Pictures          # a folder
    target/release/hyprshell-images-gpui ~/Pictures/a.png    # a picture and its folder

Works: the picture and the rest of its folder in natural order (2 before 10),
a filmstrip, fit to window, wheel zoom about the pointer, drag to pan,
double-click, full screen, trash, and the shell's colours (read from the
palette the shell writes for the browser, so it follows light and dark).

| | |
|---|---|
| ← → · Page Up/Down · Space | previous and next |
| Home · End | first and last |
| wheel · + − | zoom |
| 0 · 1 | fit · one picture pixel per screen pixel |
| F · F11 | full screen |
| Delete | move it to the bin |
| Esc · Ctrl+Q | leave full screen, then quit |

Not yet: rotate, info, copy, an open dialog, drag and drop, animated GIF/WebP,
and a title-bar menu.

`vendor/xattr` is `xattr 0.2.3` with a one-line fix: a dependency of GPUI's HTTP
client uses `libc::ENOATTR`, which current `libc` doesn't have on Linux.

Needs Vulkan (GPUI draws on the GPU), so the headless test desktop, which has
no GPU, can't run it.
