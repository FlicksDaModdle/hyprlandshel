# Hyprshell Browser (WPE WebKit)

A browser whose web engine is WPE WebKit (the embeddable WebKit, no GTK or Qt)
and whose whole interface is GPUI, in the shell's design. Laid out after
searchbrowser.app: no toolbar, the tabs down the left (pinned tiles on top, the tab
list, a faint "+ New tab", back/forward/reload and settings at the foot), the page as
one rounded card, and a command field on Ctrl+L / Ctrl+T that takes an address,
a search, or the name of an open tab or a page you have been to. Ctrl+Shift+S puts
the tabs across the top instead (pills, with the address row under them); Ctrl+B
folds the sidebar to icons. Right-click a tab to pin, duplicate or close it.

WPE runs headless on a GLib thread (`src/engine.rs`) and paints each page into
a buffer; the window shows the newest frame as an image and sends the mouse,
wheel and keyboard back to the page. Frames are copied at most every 16 ms, and a
page that is not shown stops painting.

    cargo build --release          # → target-gpui/release/hyprshell-browser-wpe
    BROWSER_DEBUG=1 …              # frame and command counts on stderr
    BROWSER_START=<url> …          # open this address instead of the last session

Needs the `wpewebkit` package, and for pages with audio or video the GStreamer
plugins (`gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav`): without
`autoaudiosink` a page with a video crashes its web process (the tab then shows a
"stopped working" card with a Reload button).

What works: tabs (sidebar or top, pins, close, middle-click, reopen), the command field, back/forward/reload, links, popups, scrolling, typing, zoom, session
restore, light/dark and colours from the shell's palette.

Not yet: copy and paste between pages and other apps, text cursor shapes,
context menus, `<select>` menus, JS dialogs, downloads, favicons, find in page,
audio and video checks, Chrome extensions (WPE 2.54 can read a manifest but has
no extension runtime in its public API yet).
