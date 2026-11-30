# shell/

What the shell (`rshell/`, the `hyprshell-rs` program) runs on, and the
installer that puts it all in place.

    install.sh        installs the shell: Hyprland and kitty config, the
                      background service, helper scripts, the minimise plugin,
                      Settings and the task manager
    start-shell.sh    starts the shell and keeps it running; installed to
                      ~/.local/share/hyprshell/ and called from hyprland.lua
    hypr/             hyprland.lua, the compositor config (Hyprland 0.55+)
    hyprplugin/       the minimise-button plugin, built from Hyprland's headers
    kitty/            kitty.conf and the light and dark palettes
    rust/             the Rust workspace:
                        daemon/   hyprshell-daemon: NetworkManager, BlueZ,
                                  PulseAudio, brightness, clipboard history,
                                  file search, laptop controls
                        theming/  carries the theme out to kitty, Qt and KDE,
                                  GTK, Firefox, Spotify and fastfetch
                        cursors/  draws the accent-coloured cursor
                        tools/    build-time helpers
    scripts/          helpers that Settings and the lock screen run: face
                      unlock, the keyring, EDID, updates, the Wi-Fi helper
    icons/            IconPaths.js, the glyph set the icon tables are made from
    face/             the face-unlock service (its own README)
    limine/           the boot menu theme (its own README)
    monitors.sh       DDC/CI brightness for external monitors

## Installing

    ./install.sh                 install (asks before touching anything)
    ./install.sh --check         report only, change nothing
    ./install.sh --shell-only    keep your Hyprland config; print the lines to add
    ./install.sh --force         don't ask

Needs Hyprland 0.55 or newer, a Rust toolchain, and a few development libraries
(`./install.sh --check` lists what is missing). Anything the installer would
replace is moved aside as `<name>.bak.<date>`.

It builds the shell and installs it to `~/.local/share/hyprshell/rust/bin/`,
sets it to start at login through `start-shell.sh`, and puts
`~/.config/hypr/hyprland.lua`, kitty's config and the helper scripts in place.
Run it again after pulling a new version.

## Where things live

| What | Where |
| --- | --- |
| Settings, written as you change them | `~/.config/hyprshell/theme.json` |
| Helper scripts | `~/.config/hyprshell/scripts/` |
| The daemon and cursor builder | `~/.config/hyprshell/bin/` |
| The shell and Settings binaries | `~/.local/share/hyprshell/rust/bin/` |
| The shell's log | `$XDG_RUNTIME_DIR/hyprshell-rs.log` |

Settings from an older install lived in `~/.config/quickshell/hyprshell/`.
`start-shell.sh` and `install.sh` copy `theme.json`, `icons.json`,
`shortcuts.json`, the colour files, `scripts/` and `bin/` across the first time,
without overwriting anything and leaving the old folder as it was.

## How shortcuts reach the shell

Hyprland binds append a line to `$XDG_RUNTIME_DIR/hyprshell.cmd`
(`toggleLauncher`, `toggleControlCenter`, `showWifi`, …) and the shell reads it.
There is no socket to find and no binary to locate, only a file both sides can
see. The file is read by offset, so append with `>>`; overwriting it garbles the
command.

## Starting by hand

From inside a Hyprland session:

    setsid -f ~/.local/share/hyprshell/start-shell.sh --restart

If the shell crashes three times in two minutes, `start-shell.sh` stops and
sends a notification with the end of the log.
