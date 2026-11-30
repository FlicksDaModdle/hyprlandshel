# What differs from gpui 0.2.2

GPUI's Wayland backend asked for a new frame callback after every frame,
forever, so even a window with nothing to draw woke its main thread about 60
times a second. This copy lets that loop sleep:

- `src/window.rs`: `WindowInvalidator` calls a *wake* hook when the window gains
  something to draw (`set_dirty(true)`, `invalidate_view`, `on_next_frame`).
- `src/platform.rs`: `PlatformWindow::wake_handle()` (a no-op by default).
- `src/platform/linux/wayland/window.rs`: `frame()` asks for the next frame only
  while something has wanted one in the last 1.5 s; the wake hook (and any input
  event) extends that and starts the loop again if it has stopped.

An idle window now wakes about once a second, from 63. Playing GIFs, animations,
hover, scrolling, resizing and full screen were checked. Everything else is
unchanged from the published crate (examples removed).
