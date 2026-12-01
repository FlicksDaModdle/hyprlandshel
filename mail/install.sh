#!/usr/bin/env bash
#
# Builds and installs Hyprshell Mail: the app (hyprshell-mail) and its
# background service (hyprshell-maild), which keeps mail arriving with the
# window closed.
#
#   ./install.sh            build and install to ~/.local
#   ./install.sh --check    report what's missing, build nothing
#   ./install.sh --prefix /usr/local
#
# Not `set -e`: most of this probes for things that may legitimately be
# absent, and a probe coming back negative should not take the script down
# mid-report.

set -u

PREFIX="${HOME}/.local"
MODE=install

while [ $# -gt 0 ]; do
    case "$1" in
        --check)  MODE=check ;;
        --prefix) shift; PREFIX="${1:-$PREFIX}" ;;
        -h|--help)
            sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
            exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

if [ -t 1 ]; then
    BOLD=$'\033[1m'; DIM=$'\033[2m'; RED=$'\033[31m'; GRN=$'\033[32m'
    YEL=$'\033[33m'; RST=$'\033[0m'
else
    BOLD=; DIM=; RED=; GRN=; YEL=; RST=
fi
ok()   { printf '  %s✓%s %-22s %s%s%s\n' "$GRN" "$RST" "$1" "$DIM" "${2-}" "$RST"; }
warn() { printf '  %s•%s %-22s %s%s%s\n' "$YEL" "$RST" "$1" "$DIM" "${2-}" "$RST"; }
bad()  { printf '  %s✗%s %-22s %s%s%s\n' "$RED" "$RST" "$1" "$DIM" "${2-}" "$RST"; }
head1(){ printf '\n%s%s%s\n' "$BOLD" "$1" "$RST"; }

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MISSING=0

head1 "To build"
if command -v cargo >/dev/null 2>&1; then ok "cargo" "$(cargo --version 2>/dev/null | cut -d' ' -f2)"
else bad "cargo" "sudo pacman -S --needed rust"; MISSING=$((MISSING + 1)); fi
if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists fontconfig; then ok "fontconfig" "formatted mail"
else warn "fontconfig" "sudo pacman -S --needed fontconfig pkgconf"; fi
if [ -e /usr/lib/libvulkan.so.1 ] || [ -e /usr/lib64/libvulkan.so.1 ] || [ -e /usr/lib/x86_64-linux-gnu/libvulkan.so.1 ]; then ok "Vulkan" "the window draws on the GPU"
else warn "Vulkan" "sudo pacman -S --needed vulkan-icd-loader, and your driver's Vulkan package"; fi

head1 "To run"
# Passwords and sign-ins live in the desktop keyring (the Secret Service).
if command -v busctl >/dev/null 2>&1 && busctl --user list 2>/dev/null | grep -q "org.freedesktop.secrets"; then
    ok "keyring" "a Secret Service is running"
elif command -v gnome-keyring-daemon >/dev/null 2>&1; then
    warn "keyring" "gnome-keyring is installed but not running — see below"
else
    warn "keyring" "none — sudo pacman -S gnome-keyring  (Mail keeps passwords there)"
fi
command -v notify-send >/dev/null 2>&1 && ok "notify-send" "new-mail notifications" \
    || warn "notify-send" "no new-mail notifications — sudo pacman -S libnotify"
command -v xdg-open >/dev/null 2>&1 && ok "xdg-open" "opening attachments and sign-in pages" \
    || warn "xdg-open" "sudo pacman -S xdg-utils"

if [ "$MODE" = check ]; then
    [ "$MISSING" -gt 0 ] && printf '\n%s%d required item(s) missing.%s\n' "$RED" "$MISSING" "$RST"
    exit 0
fi
if [ "$MISSING" -gt 0 ]; then
    printf '\n%s%d required item(s) missing.%s\n' "$RED" "$MISSING" "$RST"
    exit 1
fi

head1 "Building (the first time takes a few minutes)"
TARGET="$SRC/../target-gpui"
( cd "$SRC/app"  && cargo build --release ) || { echo "window build failed" >&2; exit 1; }
( cd "$SRC/html" && cargo build --release --target-dir "$TARGET" ) || { echo "formatted-mail helper build failed" >&2; exit 1; }
( cd "$SRC/core" && cargo build --release ) || { echo "service build failed" >&2; exit 1; }
MAILD="$SRC/core/target/release/hyprshell-maild"

head1 "Installing"
mkdir -p "$PREFIX/bin" "$PREFIX/share/applications" "$PREFIX/share/icons/hicolor/scalable/apps" "$PREFIX/share/icons/hicolor/256x256/apps"
# Written beside the old file and moved in, so a running copy is not disturbed.
put() { install -m 755 "$1" "$2.new" && mv -f "$2.new" "$2"; }
put "$TARGET/release/hyprshell-mail"      "$PREFIX/bin/hyprshell-mail"      && ok "app" "$PREFIX/bin/hyprshell-mail"
put "$TARGET/release/hyprshell-mail-html" "$PREFIX/bin/hyprshell-mail-html" && ok "formatted mail" "$PREFIX/bin/hyprshell-mail-html"
put "$MAILD" "$PREFIX/bin/hyprshell-maild" && ok "service" "$PREFIX/bin/hyprshell-maild"
sed "s#@CMAKE_INSTALL_FULL_BINDIR@#$PREFIX/bin#g" "$SRC/hyprshell-mail.desktop.in" > "$PREFIX/share/applications/hyprshell-mail.desktop"
ok "desktop entry" "$PREFIX/share/applications/hyprshell-mail.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$PREFIX/share/applications" 2>/dev/null
install -m 644 "$SRC/hyprshell-mail.svg" "$PREFIX/share/icons/hicolor/scalable/apps/hyprshell-mail.svg"
install -m 644 "$SRC/hyprshell-mail.png" "$PREFIX/share/icons/hicolor/256x256/apps/hyprshell-mail.png"
ok "icon" "$PREFIX/share/icons/hicolor/scalable/apps/hyprshell-mail.svg"
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" 2>/dev/null

# mailto: links (in the browser, anywhere) open a new message here.
if command -v xdg-mime >/dev/null 2>&1; then
    xdg-mime default hyprshell-mail.desktop x-scheme-handler/mailto && ok "mailto: links" "open in Mail"
fi

# The service, as a systemd user unit: started with the session, restarted
# if it stops, so mail keeps arriving with the window closed.
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
mkdir -p "$UNIT_DIR"
cat > "$UNIT_DIR/hyprshell-maild.service" <<UNIT
[Unit]
Description=Hyprshell Mail service (keeps mail in sync, sends scheduled mail)
After=graphical-session.target

[Service]
ExecStart=$PREFIX/bin/hyprshell-maild
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
UNIT
if command -v systemctl >/dev/null 2>&1 && systemctl --user daemon-reload 2>/dev/null; then
    systemctl --user enable hyprshell-maild.service >/dev/null 2>&1
    if systemctl --user is-active --quiet hyprshell-maild.service; then
        systemctl --user restart hyprshell-maild.service && ok "service" "restarted on the new build"
    else
        systemctl --user start hyprshell-maild.service && ok "service" "running, and starts with each session"
    fi
else
    warn "service" "no systemd user session — the app starts it when it opens"
fi

case ":${PATH}:" in
    *":$PREFIX/bin:"*) ;;
    *) printf '\n  %snote%s %s/bin is not on your PATH.\n' "$YEL" "$RST" "$PREFIX" ;;
esac

cat <<EOF

  Run it:     hyprshell-mail                 (or "Mail" in the launcher)
  Write:      hyprshell-mail --compose       hyprshell-mail mailto:someone@example.com

  The first time, add an account. Gmail and Outlook sign in through the
  browser once you have made a client ID for each (free, a few minutes —
  see mail/README.md); Gmail can also use an app password, and any IMAP
  account (school, work) uses its password.

  Passwords and sign-ins are kept in the desktop keyring. The shell's
  hyprland.lua starts gnome-keyring at login when it is installed and no
  other keyring is running; the first time, it asks you to choose a
  password for the new keyring.
EOF
