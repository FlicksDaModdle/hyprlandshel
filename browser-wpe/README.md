# Hyprshell Browser (WPE WebKit)

A browser whose web engine is WPE WebKit (the embeddable WebKit, no GTK or Qt)
and whose whole interface is GPUI, in the shell's design, laid out like Safari: one
toolbar (sidebar button, back and forward at the left; the address field in the middle
with the host centred, a lock and reload inside it; new tab, settings and the window's
buttons at the right), a flat tab bar under it (always shown),
and the page edge to edge. Ctrl+B (or the sidebar button) swaps the tab bar for a tab
sidebar. The window's buttons are only ever at the top right. Ctrl+L or a click on the
address opens it in place, with tabs and pages you have visited listed under it. Right-click
a tab to pin, duplicate or close it.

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

What works: tabs (sidebar or top, pins, close, middle-click, reopen), the command field,
back/forward/reload, links, popups, scrolling, typing, zoom, light/dark and colours from
the shell's palette. Restored tabs are lazy (listed, with their saved titles, but nothing of
them runs until you open one). Copy, cut and paste between pages and other apps; our own
right-click menu in pages (link, image, selection, editing, navigation); `<select>`
dropdowns; alert, confirm and prompt dialogs; downloads to ~/Downloads (files the engine
cannot show, or marked as attachments); a "stopped working" card if a page crashes.

Frames are copied at most every 16 ms while you interact and every 33 ms when a page is only
animating on its own; a page that is not shown stops painting. A page that never stops
animating still costs about a third of a core; showing the engine's buffers on the GPU
without a copy would remove most of that.

Also: find in page (Ctrl+F, Ctrl+G; matches counted), error pages for failed loads and untrusted
certificates (with Try again), pages that close themselves (popups and sign-in windows), the
shell's own file picker for `<input type=file>`, full screen from a page (the chrome goes, Esc
returns), and permission prompts for location, notifications and camera/microphone.

Not yet: favicons, audio and video checks (needs the GStreamer plugins), ad blocking, reading
mode, bookmarks and a history page, private tabs, tab dragging, Chrome extensions (WPE 2.54 can
read a manifest but has no extension runtime in its public API yet).
