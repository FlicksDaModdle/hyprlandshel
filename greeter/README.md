# Hyprshell greeter

The login screen, in the shell's own design. It is the lock screen's view, run
as `hyprshell-rs --greeter` by [greetd](https://sr.ht/~kennylevinsen/greetd/):
a light clock high up, a frosted card with your picture, name and the password
field, sleep / restart / shut down in the corner, over your desktop's own
wallpaper and in your theme (accent, light or dark, fonts, corner rounding).

**It follows your shell.** Change the accent, theme or wallpaper in Settings and
the next login screen has it: the shell keeps a copy of your theme, wallpaper
and picture in `/var/lib/hyprshell-greeter/users/<you>`, the one place both it
and the greeter can reach. Someone who has never run the shell gets the
greeter's own look (`--theme`).

**At your desktop's size, with your pointer.** The same folder holds each
screen's resolution, refresh rate, position and scale, and your cursor theme and
size, and the greeter hands them to its Hyprland as it starts.

**Your login unlocks the keyring** (where Mail, the browser and Wi-Fi keep
passwords): the installer adds `pam_gnome_keyring` to `/etc/pam.d/greetd` (the
old file is kept as `greetd.before-hyprshell`; `--no-keyring` skips it). For
that the keyring's password has to be your login password; if it isn't, change
it in Passwords and Keys (seahorse): right-click *Login* → *Change Password*.

## Installing

```sh
(cd ../rshell && cargo build --release)   # the greeter is the shell's binary
sudo ./install.sh              # install it and point greetd at it
sudo ./install.sh --enable     # …and make greetd the display manager
sudo ./install.sh --theme      # after changing your theme, give it the new one
sudo ./install.sh --uninstall  # put greetd's previous config back
./install.sh --status          # what greetd will start, and whether it is this
```

**Reboot after installing.** greetd reads its config when it starts and keeps
it, so logging out still brings back the greeter it started with. A reboot
starts it on the new one (or, from a text console on Ctrl+Alt+F2,
`sudo systemctl restart greetd`, which ends every session).

Needs `greetd` and Hyprland (`pacman -S greetd`). If another greeter is already
installed and enabled, installing this simply replaces it; its config is kept
beside it with `.before-hyprshell` added, which `--uninstall` puts back.

greetd reads `/etc/greetd/greetd.conf` when it exists and `config.toml` only
when it does not (or whatever its service passes with `--config`). The
installer writes whichever greetd will actually read.

To look at it without logging out: `../rshell/target/release/hyprshell-rs
--greeter` from your session (outside greetd it is a preview; Escape on an empty
field leaves). Nothing logs in from a preview.

## Using it

- **Type your password** (there is no field to click first) and Enter. Face
  unlock is tried first when it is in greetd's PAM file.
- **More than one screen:** the card is on an external monitor rather than the
  laptop's own panel; move the mouse onto another screen, or click it, and the
  card (and your typing) go there.
- **Someone else:** the arrows beside the name, or Up and Down.
- **Another session:** click the session under the card, or Tab.
- **The eye** shows what you typed, for when Caps Lock is on.
- **Sleep, restart, shut down:** bottom right.

It remembers who logged in last and into what. A PAM step after the password (a
one-time code, a new password when yours has expired) is asked in the same field.

## How it is put together

```
greetd  →  Hyprland, /etc/hyprshell-greeter/hyprland.lua
        →  /usr/share/hyprshell-greeter/hyprshell-rs --greeter
```

`install.sh` copies the shell binary to `/usr/share/hyprshell-greeter`, writes
the Hyprland config and greetd's, and keeps a copy of your theme in
`/var/lib/hyprshell-greeter`. greetd runs the greeter as its own unprivileged
user; your password goes to greetd, which checks it with PAM and starts your
session as you.

If anything goes wrong at the login screen, switch to a text console with
Ctrl+Alt+F2, log in there, and run `sudo ./install.sh --uninstall`, or copy the
`.before-hyprshell` file in `/etc/greetd` back over the one it was.

`source-sum.sh` checksums the binary; the shell's installer compares it with the
installed one and says when the login screen is older than your build.
