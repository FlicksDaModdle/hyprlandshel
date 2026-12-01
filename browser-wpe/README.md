# Hyprshell Browser (WPE WebKit)

A browser whose web engine is WPE WebKit (the embeddable WebKit, no GTK or Qt)
and whose whole interface is GPUI, in the shell's design, with the tabs in a
rail down the left.

WPE runs headless on a GLib thread (`src/engine.rs`) and paints each page into
a buffer; the window shows the newest frame as an image and sends the mouse,
wheel and keyboard back to the page. Frames are copied at most every 16 ms, and a
page that is not shown stops painting.

    cargo build --release          # → target-gpui/release/hyprshell-browser-wpe
    BROWSER_DEBUG=1 …              # frame and command counts on stderr
    BROWSER_START=<url> …          # open this address instead of the last session

Needs the `wpewebkit` package.

What works: tabs (rail, close, middle-click, reopen), address with the host in
full ink, back/forward/reload, links, popups, scrolling, typing, zoom, session
restore, light/dark and colours from the shell's palette.

Not yet: copy and paste between pages and other apps, text cursor shapes,
context menus, `<select>` menus, JS dialogs, downloads, favicons, find in page,
audio and video checks, Chrome extensions (WPE 2.54 can read a manifest but has
no extension runtime in its public API yet).
