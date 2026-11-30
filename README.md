# Hyprshell

A complete Hyprland desktop built from one design: a shell written in Rust
with Slint, and a matching set of apps — terminal, files, images, task
manager, mail, a browser, a login screen, and more.

Everything is set in one place (Settings, `Super + ,`), shares one theme, and
follows it live: light or dark, accent colour, fonts, corner radius, bar and
dock layout, and a Windows 11 or macOS look if you prefer.

> **A note before you try it.** This shell is entirely vibe coded: the code
> was written with AI. The design direction, and every decision about what
> it should look like and how it should behave, is mine. I built it first
> and foremost for my own use, around what I want from a Linux desktop, and
> I'm sharing it in case it's useful to someone else. It isn't tuned for
> every setup, and I make no promises beyond that.
>
> It does go beyond my own setup in places, to make it easier to pick up:
> a Windows 11 mode (a taskbar, floating windows that snap to the edges), a
> macOS-style layout (a top bar and a dock), and plenty of settings.
>
> If you don't like vibe-coded software, that's completely fair, and this
> shell isn't for you. I made it for what I want, and it's here if you want
> it too.

![Settings → Appearance](docs/screenshots/settings.png)

<table>
<tr>
<td><img src="docs/screenshots/control-center.png" alt="Control center"><br><sub>Control center</sub></td>
<td><img src="docs/screenshots/launcher.png" alt="Launcher, grown out of the dock"><br><sub>Launcher, grown out of the dock</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/notifications.png" alt="Notifications"><br><sub>Notifications</sub></td>
<td><img src="docs/screenshots/snip.png" alt="Super+Shift+S freezes the screen to choose a shot"><br><sub>Super+Shift+S: the screen frozen to choose a shot</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/files.png" alt="Files, with the New menu open"><br><sub>Files, with the New menu</sub></td>
<td><img src="docs/screenshots/images.png" alt="Images, the home page"><br><sub>Images: your pictures by day</sub></td>
</tr>
<tr>
<td><img src="docs/screenshots/terminal.png" alt="Terminal"><br><sub>Terminal</sub></td>
<td><img src="docs/screenshots/tasks.png" alt="Task manager"><br><sub>Task manager</sub></td>
</tr>
</table>

<sub>Taken in a headless test compositor without a GPU, so without the blur
behind the bar, dock and panels that Hyprland draws on a real machine.</sub>

## What's in it

    rshell/    the shell: bar, dock, launcher, control center, notifications,
               overview, lock screen and the login screen (one program,
               hyprshell-rs), drawn with Slint
    shell/     what the shell runs on: the Hyprland and kitty configuration,
               the background service (hyprshell-daemon), theming, helper
               scripts, the minimise plugin, and the installer
    apps/      Settings and the smaller apps, in Rust: Notes, Snapshots, Disks,
               Passwords and Keys, Documents, Music, Videos, Sound Recorder,
               Chats, ROG Control Center
    files/     Files, the file manager (Qt 6), and the file dialog every app uses
    term/      the terminal
    images/    Images: the image viewer, in Rust with GPUI
    tasks/     the task manager: processes, performance, services, startup
    mail/      Mail: Gmail, Outlook and IMAP, with its own background service
    browser/   Hyprshell Browser: Firefox's engine in the design's interface
    greeter/   installs the login screen for greetd
    spotify/   the Spotify theme (Spicetify)

Each part has its own README and its own `install.sh`, and works on its own:
the shell runs without the file manager, and the file manager picks up the
shell's theme when it is there.

## Installing

You need **Hyprland 0.55 or newer** (the config is Lua), a Rust toolchain, and
a few development libraries. The installer checks all of it first and says what
is missing.

    git clone <this repository> hyprshell
    cd hyprshell
    ./install.sh

It asks which parts you want: a checklist with everything but the login screen
ticked, and an option to install the packages they need. Or say it on the
command line:

    ./install.sh --all --deps          everything, packages included
    ./install.sh --shell               just the shell
    ./install.sh --shell-only          the shell, keeping your Hyprland config
    ./install.sh --terminal --files    any mix: --shell --terminal --files
                                       --images --mail --tasks --browser
                                       --apps --greeter
    ./install.sh --check --all         what each part is missing, changing nothing
    ./install.sh --list                what is installed already

`--deps` installs the packages the chosen parts need, by the names your
distribution uses: pacman (with paru or yay for the AUR) on Arch and CachyOS,
and apt, dnf or zypper on Debian and Ubuntu, Fedora, and openSUSE. A part that
fails does not stop the others; the summary at the end says how each went.

Nothing is deleted: a config the installer would replace is moved aside as
`<name>.bak.<date>`, so putting it back is a `mv`.

Run `./install.sh` again after pulling a new version. It rebuilds and
restarts the shell, and your settings stay.

### The login screen

    sudo ./greeter/install.sh

Installs the shell's own login screen for greetd, in your theme. If anything
goes wrong there, switch to a text console (`Ctrl+Alt+F2`), log in, and run
`sudo ./greeter/install.sh --uninstall`.

## Using it

- **Settings:** `Super + ,`. Every setting is written to
  `~/.config/hyprshell/theme.json` the moment you change it, and the
  shell, the apps and the terminal follow. (Settings from an older install,
  in `~/.config/quickshell/hyprshell/`, are copied across the first time the
  shell starts.)
- **Launcher:** tap `Super`. Right-click a result to pin it
  to the dock or hide it from search.
- **Dock:** drag apps to rearrange them; right-click for the menu.
- **Wi-Fi, Bluetooth, volume, brightness:** the control center, `Super + C`.
- **Looks:** Settings → Desktop style switches between the Hyprshell, Windows 11
  and macOS looks. Settings → Fonts takes any installed family, or a `.ttf` /
  `.otf` file you import.
- **Date and time:** Settings → Date & time can follow your time zone
  automatically.

## Developing

    tools/hyprshell-dev build          build the shell, Settings and the daemon
    tools/hyprshell-dev install        build, then restart the running shell
    tools/hyprshell-dev test           the automated tests
    tools/hyprshell-dev logs           the shell's log

The tests run the shell, Settings and the login screen in a private headless
sway with stand-ins for NetworkManager, PAM, greetd and the rest, drive them
with a virtual pointer and keyboard, and compare screenshots. Nothing of yours
is touched. See `tools/test/README.md`.

The screenshots above come from the same machinery:
`tools/hyprshell-dev test showcase --keep` and `tools/hyprshell-dev test apps
--keep` take them, with a made-up user and files, in the dark theme.
