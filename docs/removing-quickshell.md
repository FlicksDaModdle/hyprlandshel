# Removing the Quickshell shell

Every job the Quickshell shell (`shell/quickshell`) did now has a Rust
equivalent. What is left is moving the files the Rust side still borrows
from it, then deleting it. This is the checklist for that pass.

## Already ported (nothing left to do)

| Quickshell service | Rust |
|---|---|
| Theming, Kvantum, Spicetify | `rshell/src/outward.rs` |
| Cursor + CursorShapes.js | `rshell/src/cursor.rs`, `shell/rust/cursors` (`--draw`, `shapes.rs`) |
| PowerSaver | `rshell/src/saver.rs` |
| WallpaperAccent | `rshell/src/app.rs` (`wall_accent`), the daemon's `wp-accent` |
| FaceKeyring (unlock at start) | `rshell/src/lock.rs` (`keyring_unlock`) |
| BootTheme | `apps/settings/src/rows.rs` (`boot_update`, `boot_palette`) |

Everything else (bar, dock, panels, launcher, lock, greeter, overview,
OSK, screenshots, recording, timers, clipboard, notifications, mail, USB,
Bluetooth agent, keybinds, idle, night light…) was ported before.

## Still borrowed from `shell/quickshell`

1. **Scripts** in `shell/quickshell/scripts/`, installed to
   `~/.config/quickshell/hyprshell/scripts/`:
   - `face-keyring.sh`: `rshell/src/lock.rs`, `apps/settings/src/keyring.rs`
   - `edid-caps.py`: `apps/settings/src/display.rs`
   - `howdy-setup.sh`: `apps/settings/src/face.rs`; the other `howdy-*.py`,
     `hyprshell_webcam.py` and `keyring-unlock.py` are called by those scripts
     and by `shell/face` (check with `grep -rn` before moving)
   - `wifi-tune.sh`: `apps/settings/src/rows.rs` (`WIFI_HELPER_INSTALL`)
   - `hyprshell-update.py`: `apps/settings/src/updates.rs`

   Move them to `shell/scripts/` and install them to
   `~/.config/hyprshell/scripts/`.
2. **The config folder** `~/.config/quickshell/hyprshell/`, which holds
   `theme.json`, `icons.json`, `firefox-colors.css` and `bin/`. It's read in
   `rshell/src/theme.rs`, `rshell/src/iconpick.rs`, `apps/kit/src/theme.rs`,
   `rshell/src/daemon.rs`, `apps/settings/src/daemon.rs` and
   `rshell/src/cursor.rs`, and by the browser (`browser/`), the greeter
   (`greeter/`), `firefox/`, `spotify/install.sh` and the tests
   (`tools/test/lib.sh`, `scenarios/*.sh`).

   Move it to `~/.config/hyprshell/`. On first start, copy an existing
   `~/.config/quickshell/hyprshell/` across (never delete the old one in
   the same step), and keep reading the old place as a fallback for a
   release.
3. **`shell/install.sh`** installs the QML shell and builds
   `hyprshell-accent-files`, which reads the palette out of
   `config/Appearance.qml`. Make the Rust tools the installer's main job.
   The accent files are now written by the shell (`outward.rs`), so the
   installer can drop that step or read `theme.json` instead.
4. **`shell/start-shell.sh`** falls back to Quickshell after three crashes,
   and **`tools/hyprshell-dev`** switches between the two. Remove the
   fallback and the `use quickshell` switch only once the Rust shell has run
   for a while without trouble.
5. **`rshell/assets/spicetify/user.css`** is a copy of
   `shell/quickshell/assets/spicetify/user.css`, which `spotify/install.sh`
   still reads. Point it at the copy, then delete the original.

## Can stay as they are

- Layer namespaces `quickshell:*` (bar, panel, dock…) are what
  hyprland.lua's blur and animation rules match. Renaming them means
  changing those rules at the same moment, which is best done with the
  shell's new name.
- `"quickshell"` / `"qs"` in the task manager's and window filters only
  recognise the old shell if it is running. They're harmless.

## After the delete

- `tools/test/run.sh` still passes: the tests start only the Rust shell.
- Update the READMEs (root, `shell/`, `rshell/`) for a Rust-only Hyprshell.
