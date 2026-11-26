#!/usr/bin/env bash
#
# Hyprshell installer.
#
# Checks what's present, backs up anything it would overwrite, and copies the
# shell into place. It never deletes: existing configs are moved aside with a
# timestamped suffix so you can always put them back.
#
#   ./install.sh --check        report only, change nothing
#   ./install.sh                install (prompts before touching anything)
#   ./install.sh --with-quickshell  also install the old Quickshell (QML) fallback shell
  ./install.sh --shell-only   install only the shell, and print
#                               the lines to add to an existing Hyprland config
#   ./install.sh --force        don't prompt
#   ./install.sh --debug        trace every command (for reporting a bug here)
#
# Deliberately NOT `set -e`. Most of this script probes for things that are
# expected to be missing, and under `set -e` a probe that comes back negative
# can take the whole script down mid-report with no output — which is exactly
# what an earlier version of this file did. Failures that actually matter (the
# copies and backups at the end) are checked explicitly instead.

set -u

usage() {
    cat <<'EOF'
Hyprshell installer.

  ./install.sh --check        report only, change nothing
  ./install.sh                install (prompts before touching anything)
  ./install.sh --shell-only   install only the Quickshell tree, and print
                              the lines to add to an existing Hyprland config
  ./install.sh --force        don't prompt
  ./install.sh --debug        trace every command
EOF
}

SRC="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
HYPR_DIR="$CONFIG_HOME/hypr"
QS_DIR="$CONFIG_HOME/quickshell/hyprshell"
KITTY_DIR="$CONFIG_HOME/kitty"
STAMP="$(date +%Y%m%d-%H%M%S)"

MODE=install
FORCE=0
# The Quickshell (QML) shell is a fallback and is no longer installed unless
# asked for: ./install.sh --with-quickshell
WITH_QS=0

for arg in "$@"; do
    case "$arg" in
        --check)      MODE=check ;;
        --shell-only) MODE=shell-only ;;
        --force)      FORCE=1 ;;
        --with-quickshell) WITH_QS=1 ;;
        --debug)      set -x ;;
        -h|--help)    usage; exit 0 ;;
        *)            echo "unknown option: $arg (try --help)" >&2; exit 2 ;;
    esac
done

die() { printf '\n%serror:%s %s\n' "${RED-}" "${RST-}" "$1" >&2; exit 1; }

# ── output helpers ───────────────────────────────────────────────────────────
if [ -t 1 ]; then
    BOLD=$'\033[1m'; DIM=$'\033[2m'; RED=$'\033[31m'; GRN=$'\033[32m'
    YEL=$'\033[33m'; RST=$'\033[0m'
else
    BOLD=; DIM=; RED=; GRN=; YEL=; RST=
fi

ok()    { printf '  %s✓%s %-22s %s%s%s\n' "$GRN" "$RST" "$1" "$DIM" "${2-}" "$RST"; }
warn()  { printf '  %s•%s %-22s %s%s%s\n' "$YEL" "$RST" "$1" "$DIM" "${2-}" "$RST"; }
fail()  { printf '  %s✗%s %-22s %s%s%s\n' "$RED" "$RST" "$1" "$DIM" "${2-}" "$RST"; }
head1() { printf '\n%s%s%s\n' "$BOLD" "$1" "$RST"; }

MISSING_REQUIRED=0
MISSING_PKGS=""

add_pkg() {
    [ -n "${1:-}" ] || return 0
    case " $MISSING_PKGS " in
        *" $1 "*) ;;
        *) MISSING_PKGS="$MISSING_PKGS $1" ;;
    esac
    return 0
}

# ── distro package names ─────────────────────────────────────────────────────
distro_id() {
    if [ -r /etc/os-release ]; then
        # Read it in a subshell so its variables don't leak into ours.
        ( . /etc/os-release 2>/dev/null
          case "${ID:-}${ID_LIKE:-}" in
              *arch*)            echo arch ;;
              *debian*|*ubuntu*) echo debian ;;
              *fedora*|*rhel*)   echo fedora ;;
              *suse*)            echo suse ;;
              *)                 echo unknown ;;
          esac )
    else
        echo unknown
    fi
}
DISTRO="$(distro_id)"
[ -n "$DISTRO" ] || DISTRO=unknown

# pkg <arch> <debian> <fedora> <suse>
pkg() {
    case "$DISTRO" in
        arch)   printf '%s' "$1" ;;
        debian) printf '%s' "$2" ;;
        fedora) printf '%s' "$3" ;;
        suse)   printf '%s' "$4" ;;
        *)      printf '%s' "$1" ;;
    esac
}

install_hint() {
    case "$DISTRO" in
        arch)   echo "sudo pacman -S --needed" ;;
        debian) echo "sudo apt install" ;;
        fedora) echo "sudo dnf install" ;;
        suse)   echo "sudo zypper install" ;;
        *)      echo "install with your package manager:" ;;
    esac
}

# need <command> <required|optional> <purpose> <arch> <deb> <fedora> <suse>
need() {
    if command -v "$1" >/dev/null 2>&1; then
        ok "$1" "$3"
        return 0
    fi
    if [ "$2" = required ]; then
        fail "$1" "$3"
        MISSING_REQUIRED=$((MISSING_REQUIRED + 1))
    else
        warn "$1" "$3"
    fi
    add_pkg "$(pkg "${4-}" "${5-}" "${6-}" "${7-}")"
    return 0
}

# ── version helpers ──────────────────────────────────────────────────────────
# `hyprctl version` has had two shapes over the years:
#     Hyprland 0.51.1 built from branch ...
#     Hyprland, built from branch main at commit ...      <- version is in Tag:
#     Tag: v0.41.2, commits: 5821
# so both are tried. Every pipeline here uses `sed -n 1p` rather than `head`,
# because `head` closes the pipe early and the writer upstream dies on SIGPIPE.
hypr_version() {
    local raw tag
    raw="$(hyprctl version 2>/dev/null)"
    [ -n "$raw" ] || raw="$(Hyprland --version 2>/dev/null)"
    [ -n "$raw" ] || raw="$(hyprland --version 2>/dev/null)"
    [ -n "$raw" ] || return 0

    tag="$(printf '%s\n' "$raw" | sed -n 's/^Hyprland v\{0,1\}\([0-9][0-9.]*\).*/\1/p' | sed -n 1p)"
    [ -n "$tag" ] || tag="$(printf '%s\n' "$raw" | sed -n 's/^Tag: v\{0,1\}\([0-9][0-9.]*\).*/\1/p' | sed -n 1p)"
    printf '%s' "$tag"
}

# ver_lt <have> <want> -> 0 when have < want. An unparseable version returns
# 1 (not less than), so a version we can't read never blocks the install.
ver_lt() {
    local h="${1:-}" w="${2:-}" h1 h2 w1 w2 rest
    [ -n "$h" ] || return 1
    h1="${h%%.*}"; rest="${h#*.}"; [ "$rest" = "$h" ] && rest=0; h2="${rest%%.*}"
    w1="${w%%.*}"; rest="${w#*.}"; [ "$rest" = "$w" ] && rest=0; w2="${rest%%.*}"
    case "${h1}${h2}${w1}${w2}" in ''|*[!0-9]*) return 1 ;; esac
    [ "$h1" -lt "$w1" ] && return 0
    [ "$h1" -gt "$w1" ] && return 1
    [ "$h2" -lt "$w2" ]
}

# ── checks ───────────────────────────────────────────────────────────────────
head1 "Required"

if command -v hyprctl >/dev/null 2>&1 || command -v Hyprland >/dev/null 2>&1 \
   || command -v hyprland >/dev/null 2>&1; then
    HVER="$(hypr_version)"
    if [ -z "$HVER" ]; then
        # Installed, but the version could not be read — commonly because
        # hyprctl needs a running session. Not a reason to refuse.
        warn "Hyprland" "installed; version unreadable (needs 0.55+ for the Lua config)"
    elif ver_lt "$HVER" 0.55; then
        fail "Hyprland" "found $HVER — the Lua config needs 0.55 or newer"
        MISSING_REQUIRED=$((MISSING_REQUIRED + 1))
    else
        ok "Hyprland" "$HVER"
    fi
else
    fail "Hyprland" "not installed"
    MISSING_REQUIRED=$((MISSING_REQUIRED + 1))
    add_pkg "$(pkg hyprland hyprland hyprland hyprland)"
fi

# The shell is the Rust one (hyprshell-rs) and needs nothing from Quickshell.
# The older QML shell is only installed with --with-quickshell; it is a fallback
# the Rust one can fall back on.
if command -v qs >/dev/null 2>&1; then
    QSVER="$(qs --version 2>/dev/null | sed -n 1p)"
    ok "quickshell (qs)" "${QSVER:-installed} — the fallback shell"
else
    warn "quickshell (qs)" "not installed — only the fallback shell needs it; the Rust shell does not"
fi

if command -v fc-list >/dev/null 2>&1 && fc-list 2>/dev/null | grep -qi inter; then
    ok "Inter font" "text renders as designed"
else
    warn "Inter font" "the shell falls back to the system sans"
    add_pkg "$(pkg inter-font fonts-inter rsms-inter-fonts inter-fonts)"
fi

# Not conditional on kitty: this is Appearance.monoFamily too, so the shell's
# own monospaced text wants it whether or not the terminal is installed.
if command -v fc-list >/dev/null 2>&1 && fc-list 2>/dev/null | grep -qi 'jetbrains mono'; then
    ok "JetBrains Mono" "monospaced text in the shell and the terminal"
else
    warn "JetBrains Mono" "falls back to the system monospace"
    add_pkg "$(pkg ttf-jetbrains-mono fonts-jetbrains-mono jetbrains-mono-fonts jetbrains-mono-fonts)"
fi

head1 "Optional — each one only affects the feature named"
# What the Rust shell is built against (headers, not just the libraries).
if command -v pkg-config >/dev/null 2>&1; then
    for _lib in "pam:pam-devel:pam:libpam0g-dev:pam-devel:pam" "xkbcommon:libxkbcommon:libxkbcommon:libxkbcommon-dev:libxkbcommon-devel:libxkbcommon" "fontconfig:fontconfig:fontconfig:libfontconfig-dev:fontconfig-devel:fontconfig-devel" "wayland-client:wayland:wayland:libwayland-dev:wayland-devel:wayland-devel"; do
        IFS=: read -r _pc _arch _unused _deb _fed _sus <<<"$_lib"
        if pkg-config --exists "$_pc" 2>/dev/null; then ok "lib$_pc" "headers present"; else
            [ "$_pc" = pam ] && [ -e /usr/include/security/pam_appl.h ] && { ok "libpam" "headers present"; continue; }
            warn "lib$_pc" "headers missing — needed to build the shell"; add_pkg "$(pkg "$_arch" "$_deb" "$_fed" "$_sus")"
        fi
    done
else
    need pkg-config required "finds the libraries the shell is built against" pkgconf pkg-config pkgconf-pkg-config pkg-config
fi
need nmcli         optional "Wi-Fi tile, Network pane"   networkmanager network-manager NetworkManager NetworkManager
need bluetoothctl  optional "Bluetooth tile and pane"    bluez-utils bluez bluez bluez
# hyprshell-daemon and the cursor builder (rust/): Bluetooth pairing and
# Wi-Fi password prompts, network, brightness and audio-device state
# without polling, the equalizer, clipboard history, file search, ASUS
# laptop controls, and the accent cursor drawn with resvg. Without cargo
# the shell polls nmcli/brightnessctl/pactl, pairs only what asks no
# questions, and has none of the rest.
need cargo         required "builds the shell itself, Settings and hyprshell-daemon" rust cargo cargo cargo
# ASUS laptops: Settings → Laptop (performance profile, charge limit,
# keyboard light, GPU mode) talks to asusctl's service. Only asked for on
# an ASUS machine.
if grep -qi asus /sys/class/dmi/id/sys_vendor 2>/dev/null; then
    need asusctl   optional "Settings → Laptop: profile, charge limit, keyboard light, GPU (then: systemctl enable --now asusd)" asusctl asusctl asusctl asusctl
fi
if command -v rustup >/dev/null 2>&1 && ! { cargo --version && rustc --version; } >/dev/null 2>&1; then
    printf '  %s!%s %-14s %s\n' "$YEL" "$RST" "rust toolchain" "not usable — see the note at the build step below"
fi
need brightnessctl optional "brightness slider and keys" brightnessctl brightnessctl brightnessctl brightnessctl
need grim          optional "screenshots"                grim grim grim grim
need slurp         optional "screenshot region picker"   slurp slurp slurp slurp
need wl-copy       optional "screenshot to clipboard"    wl-clipboard wl-clipboard wl-clipboard wl-clipboard
need wf-recorder   optional "screen recording"            wf-recorder wf-recorder wf-recorder wf-recorder
need tesseract     optional "text from the screen (OCR)"  "tesseract tesseract-data-eng" tesseract-ocr tesseract tesseract-ocr
need notify-send   optional "timers, alarms and screenshot confirmations"   libnotify libnotify-bin libnotify libnotify-tools
need playerctl     optional "media transport keys"       playerctl playerctl playerctl playerctl
need checkupdates  optional "update checks without a password" pacman-contrib "" "" ""
need kitty         optional "the themed terminal"        kitty kitty kitty kitty
# The style plugin is what actually draws; kvantummanager only comes with it
# and is the thing that is reliably on PATH to look for.
need kvantummanager optional "Kvantum widget theme"        kvantum qt6-style-kvantum kvantum kvantum-qt6

# Which Qt the style plugin was built for decides whether it reaches anything.
# Debian and Ubuntu split them, and the Qt6 package does not exist on older
# releases — Ubuntu 24.04 ships qt5-style-kvantum only — so say so rather
# than printing an install line that cannot succeed.
if command -v kvantummanager >/dev/null 2>&1 && [ "$DISTRO" = debian ]; then
    if ! ls /usr/lib/*/qt6/plugins/styles/libkvantum.so >/dev/null 2>&1; then
        warn "kvantum (Qt6)" "only the Qt5 plugin is installed; Qt6 apps ignore it"
        printf '      Install qt6-style-kvantum if your release has it.\n'
    fi
fi
need hypridle      optional "idle timeout to lock"       hypridle "" "" ""
need loginctl      optional "suspend, reboot, power off" systemd systemd systemd systemd

if command -v hyprsunset >/dev/null 2>&1 || command -v wlsunset >/dev/null 2>&1; then
    ok "hyprsunset/wlsunset" "Night light"
else
    warn "hyprsunset/wlsunset" "Night light tile reports 'not installed'"
    add_pkg "$(pkg hyprsunset wlsunset wlsunset wlsunset)"
fi

if command -v powerprofilesctl >/dev/null 2>&1; then
    ok "power-profiles-daemon" "power profiles, Game mode"
else
    warn "power-profiles-daemon" "power profile row is inert"
    add_pkg power-profiles-daemon
fi

if command -v zenity >/dev/null 2>&1 || command -v kdialog >/dev/null 2>&1; then
    ok "zenity/kdialog" "wallpaper file picker"
else
    warn "zenity/kdialog" "set the wallpaper path in theme.json by hand instead"
    add_pkg "$(pkg zenity zenity zenity zenity)"
fi

if command -v mpvpaper >/dev/null 2>&1; then
    ok "mpvpaper" "live (video) wallpapers"
else
    # AUR only, so it is named rather than added to the package list.
    warn "mpvpaper" "no live wallpapers — AUR: mpvpaper (optional)"
fi

if command -v ffmpeg >/dev/null 2>&1; then
    ok "ffmpeg" "live wallpaper thumbnails"
else
    warn "ffmpeg" "live wallpapers show without a still (optional)"
fi

head1 "Session — checked as this shell sees it, not as root"
# Both of these are invisible until the shell fails, and they fail loudly but
# unhelpfully: a shell on X11 loses every layer-shell surface it has, and one
# that can't reach Hyprland has no workspaces, no window list and no keybinds.
if [ -n "${WAYLAND_DISPLAY:-}" ]; then
    case "${QT_QPA_PLATFORM:-}" in
        "")        ok   "QT_QPA_PLATFORM" "unset — Qt picks Wayland on its own" ;;
        *wayland*) ok   "QT_QPA_PLATFORM" "${QT_QPA_PLATFORM}" ;;
        *)         warn "QT_QPA_PLATFORM" "is '${QT_QPA_PLATFORM}' — no layer shell, so no bar/dock/wallpaper"
                   printf '      the installed hyprland.lua launches the shell with\n'
                   printf '      QT_QPA_PLATFORM=wayland regardless, so this only bites a shell\n'
                   printf '      you start by hand. Use run.sh, which sets it for you:\n'
                   printf '          %s/run.sh\n' "$QS_DIR" 
                   printf '      To find what sets it: grep -rn QT_QPA_PLATFORM ~/.profile\n'
                   printf '          ~/.bashrc ~/.zshrc ~/.zshenv /etc/environment 2>/dev/null\n' ;;
    esac
else
    warn "WAYLAND_DISPLAY" "unset — this is not a Wayland session"
fi

if [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]; then
    ok "HYPRLAND_INSTANCE_SIGNATURE" "set — the shell can reach Hyprland"
else
    warn "HYPRLAND_INSTANCE_SIGNATURE" "unset — no workspaces, window list or keybinds"
    if [ -d "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/hypr" ]; then
        printf '      Hyprland IS running:\n'
        for _i in "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/hypr"/*; do
            [ -d "$_i" ] && printf '          %s\n' "$(basename -- "$_i")"
        done
        printf '      so this terminal was started outside that session. run.sh\n'
        printf '      finds the live one and exports it for you:\n'
        printf '          %s/run.sh\n' "$QS_DIR"
    else
        printf '      and no Hyprland instance is running at all.\n'
    fi
fi

if [ -x "$QS_DIR/hyprshellctl" ]; then
    if command -v hyprshellctl >/dev/null 2>&1; then
        ok "hyprshellctl" "on PATH — run 'hyprshellctl doctor'"
    else
        ok "hyprshellctl" "installed (not on PATH; run $QS_DIR/hyprshellctl)"
    fi
else
    warn "hyprshellctl" "missing from $QS_DIR — shortcuts still work; this is"
    printf '      the diagnostic (hyprshellctl doctor)\n'
fi

head1 "Lock screen"
if [ -r /etc/pam.d/login ]; then
    ok "/etc/pam.d/login" "PAM stack the lock authenticates against"
else
    fail "/etc/pam.d/login" "missing — the lock screen cannot authenticate"
fi

# ── suggested install line ───────────────────────────────────────────────────
if [ -n "${MISSING_PKGS# }" ]; then
    head1 "To install what's missing"
    # shellcheck disable=SC2086
    printf '  %s %s\n' "$(install_hint)" "$(printf '%s\n' $MISSING_PKGS | sort -u | tr '\n' ' ')"
    [ "$DISTRO" = unknown ] && \
        printf '  %s(package names are Arch'\''s — adjust for your distro)%s\n' "$DIM" "$RST"
fi

# ── existing config ──────────────────────────────────────────────────────────
head1 "Current config"
if [ -e "$HYPR_DIR/hyprland.lua" ]; then warn "hyprland.lua" "exists — would be backed up"
                                    else ok   "hyprland.lua" "not present"; fi
if [ -e "$HYPR_DIR/hyprland.conf" ]; then warn "hyprland.conf" "exists — see the note below"
                                     else ok   "hyprland.conf" "not present"; fi
if [ -e "$QS_DIR" ]; then warn "quickshell/hyprshell" "exists — would be backed up"
                     else ok   "quickshell/hyprshell" "not present"; fi
if command -v kitty >/dev/null 2>&1; then
    if [ -e "$KITTY_DIR/kitty.conf" ]; then warn "kitty.conf" "exists — would be backed up"
                                       else ok   "kitty.conf" "not present"; fi
fi

if [ "$MODE" = check ]; then
    head1 "Check only — nothing was changed."
    [ "$MISSING_REQUIRED" -gt 0 ] && exit 1
    exit 0
fi

if [ "$MISSING_REQUIRED" -gt 0 ]; then
    printf '\n%s%d required item(s) missing.%s Install them, then re-run.\n' \
        "$RED" "$MISSING_REQUIRED" "$RST"
    exit 1
fi

# ── confirm ──────────────────────────────────────────────────────────────────
head1 "About to install"
if [ "$WITH_QS" = 1 ]; then printf '  %s  <- the Quickshell tree\n' "$QS_DIR"
else printf '  %s  <- your settings (theme.json); no Quickshell is installed\n' "$QS_DIR"; fi
if command -v kitty >/dev/null 2>&1; then
    printf '  %s  <- kitty.conf and the two palettes\n' "$KITTY_DIR"
fi
if [ "$MODE" = shell-only ]; then
    printf '  %s(your Hyprland config is left alone)%s\n' "$DIM" "$RST"
else
    printf '  %s/hyprland.lua  <- the compositor config\n' "$HYPR_DIR"
fi
printf '  %sAnything already there is moved to <name>.bak.%s, not deleted.%s\n' \
    "$DIM" "$STAMP" "$RST"

# ── checked first ────────────────────────────────────────────────────────────
# A shell with an error in it doesn't load at all — no bar, no dock, no
# lock screen — so this one is checked before anything is touched
# (tools/check.sh), and not installed if it fails: yours stays as it was.
head1 "Checking"
if [ "$WITH_QS" = 1 ] && [ -f "$SRC/tools/check.sh" ]; then
    if bash "$SRC/tools/check.sh"; then
        ok "this version" "no errors found"
    else
        die "this version of the shell has the errors above, so it wasn't installed — your shell is as it was.
        Pull again in a while (git pull), when it's been fixed."
    fi
fi

if [ "$FORCE" -ne 1 ]; then
    printf '\nProceed? [y/N] '
    if ! read -r reply; then reply=""; fi
    case "$reply" in [yY]*) ;; *) echo "Cancelled."; exit 0 ;; esac
fi

backup() {
    [ -e "$1" ] || return 0
    mv -- "$1" "$1.bak.$STAMP" || die "could not back up $1"
    printf '  backed up %s -> %s.bak.%s\n' "$1" "$1" "$STAMP"
}

head1 "Installing"

mkdir -p "$(dirname "$QS_DIR")" || die "could not create $(dirname "$QS_DIR")"
if [ "$WITH_QS" = 1 ]; then
    backup "$QS_DIR"
    cp -r -- "$SRC/quickshell" "$QS_DIR" || die "could not copy the Quickshell tree to $QS_DIR"
    printf '  installed %s\n' "$QS_DIR"
else
    # Only the folder that holds theme.json and the helper binaries; none of
    # the QML. Whatever an earlier install left there is kept as it is.
    mkdir -p "$QS_DIR" || die "could not create $QS_DIR"
    printf '  using     %s (settings and helpers; no Quickshell)\n' "$QS_DIR"
fi

# For Settings → Updates (scripts/hyprshell-update.py): where this checkout
# is, and the commit the shell is now installed from.
HS_STATE="${XDG_STATE_HOME:-$HOME/.local/state}/hyprshell"
if mkdir -p "$HS_STATE/installed" 2>/dev/null; then
    printf '%s\n' "$(dirname "$SRC")" > "$HS_STATE/repo"
    _head=$(git -C "$SRC" rev-parse HEAD 2>/dev/null) && printf '%s\n' "$_head" > "$HS_STATE/installed/shell"
fi

# The launcher with the fallback (start-shell.sh), outside the shell's own
# folder so a broken shell can't take it with it.
HS_DATA="${XDG_DATA_HOME:-$HOME/.local/share}/hyprshell"
mkdir -p "$HS_DATA" 2>/dev/null && cp -- "$SRC/start-shell.sh" "$HS_DATA/start-shell.sh" 2>/dev/null \
    && chmod +x "$HS_DATA/start-shell.sh" && printf '  installed %s/start-shell.sh\n' "$HS_DATA"
# Something to fall back to from the first start: the version running
# before this install, until this one has loaded and takes its place.
if [ ! -f "$HS_DATA/last-good/shell.qml" ] && [ -f "$QS_DIR.bak.$STAMP/shell.qml" ]; then
    cp -a -- "$QS_DIR.bak.$STAMP" "$HS_DATA/last-good" 2>/dev/null \
        && printf '  kept      the previous version, to fall back to if this one does not load\n'
fi

cp -- "$SRC/run.sh" "$QS_DIR/run.sh" 2>/dev/null && chmod +x "$QS_DIR/run.sh" \
    && printf '  installed %s/run.sh\n' "$QS_DIR"
cp -- "$SRC/hyprshellctl" "$QS_DIR/hyprshellctl" 2>/dev/null \
    && chmod +x "$QS_DIR/hyprshellctl" \
    && printf '  installed %s/hyprshellctl\n' "$QS_DIR"

# ...and onto PATH, because a diagnostic you have to type the full path to
# is a diagnostic nobody runs. ~/.local/bin is the XDG user location and is
# already on PATH on most distributions.
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
if mkdir -p "$BIN_DIR" 2>/dev/null; then
    ln -sf "$QS_DIR/hyprshellctl" "$BIN_DIR/hyprshellctl" 2>/dev/null \
        && printf '  linked    %s/hyprshellctl\n' "$BIN_DIR"
    case ":${PATH}:" in
        *":$BIN_DIR:"*) : ;;
        *) printf '  note      %s is not on your PATH; add it, or run the copy\n' "$BIN_DIR"
           printf '            at %s/hyprshellctl\n' "$QS_DIR" ;;
    esac
fi

# Your files live *inside* the tree that was just moved aside, so without
# this a reinstall would take them with it.
#
# The rule is "anything in the old directory that the new one does not
# have is yours". Not a list of names: this used to carry theme.json
# across and nothing else, so every icon drawn in the icon maker
# vanished on the next reinstall — icons.json was sitting in the backup
# directory, untouched and unreferenced. A list is a thing you have to
# remember to add to, and the next file the shell learns to write would
# have gone the same way.
#
# Directories are walked, so a store that grows subdirectories later is
# carried too.
OLD="$QS_DIR.bak.$STAMP"
if [ "$WITH_QS" = 1 ] && [ -d "$OLD" ]; then
    kept=0
    # -print rather than -exec: the names are handled one at a time so a
    # path with a space in it stays one path.
    find "$OLD" -type f 2>/dev/null | while IFS= read -r f; do
        rel="${f#"$OLD"/}"
        # Shipped by this tree, so the new copy is the right one.
        [ -e "$SRC/quickshell/$rel" ] && continue
        # Our own, copied in or built here rather than from the source tree.
        case "$rel" in run.sh|hyprshellctl|bin/hyprshell-agent|bin/hyprshell-cursors|bin/hyprshell-daemon) continue ;; esac
        mkdir -p "$QS_DIR/$(dirname -- "$rel")" 2>/dev/null
        if cp -- "$f" "$QS_DIR/$rel" 2>/dev/null; then
            printf '  kept your %s\n' "$rel"
        else
            printf '  %scould not carry across %s — it is still in%s\n' \
                   "$YEL" "$rel" "$RST"
            printf '  %s  %s%s\n' "$YEL" "$OLD" "$RST"
        fi
    done
    kept=$(find "$OLD" -type f 2>/dev/null | wc -l)
    [ "$kept" -gt 0 ] || printf '  nothing of yours to carry across\n'
fi

# The Rust helpers (rust/). The daemon replaces the shell's polling of
# nmcli, brightnessctl, pactl and pgrep with NetworkManager's D-Bus signals,
# kernel events and PulseAudio's own protocol; the cursor builder draws
# with resvg and takes over from the Qt one built above. The daemon is
# also the Bluetooth and Wi-Fi password agent, runs the equalizer and noise
# suppression, keeps the clipboard history, finds files for the launcher
# and reads the wallpaper's colour. Crates come from
# crates.io on the first build, so that one needs the network; later ones
# are incremental. The PulseAudio part links libpulse (part of libpulse /
# pipewire-pulse); without its headers the daemon is built without it.
RUST_TARGET="${XDG_CACHE_HOME:-$HOME/.cache}/hyprshell/rust-target"
# `cargo` on PATH is not the same as a working cargo: with rustup installed
# but no toolchain chosen yet (how Arch and CachyOS ship it), every cargo
# command stops with "no default is configured". Ask it, and say the fix.
# A toolchain whose download was interrupted is the other way it goes
# wrong: cargo starts, rustc doesn't ("missing manifest in toolchain").
CARGO_OK=0
if command -v cargo >/dev/null 2>&1 && cargo --version >/dev/null 2>&1 && rustc --version >/dev/null 2>&1; then
    CARGO_OK=1
elif command -v rustup >/dev/null 2>&1; then
    if rustup default >/dev/null 2>&1 && rustup default 2>/dev/null | grep -qv "no default"; then
        printf '  %sthe Rust toolchain is installed but broken (an interrupted download?), so the Rust helpers were not built.%s\n' "$YEL" "$RST"
        printf '  %sReinstall it, then run install.sh again:%s\n' "$YEL" "$RST"
        printf '      rustup toolchain uninstall stable && rustup toolchain install stable && rustup default stable\n'
    else
        printf '  %srustup is installed but has no Rust toolchain yet, so the Rust helpers were not built.%s\n' "$YEL" "$RST"
        printf '  %sRun this once, then install.sh again:%s\n' "$YEL" "$RST"
        printf '      rustup default stable\n'
    fi
fi
if [ "$CARGO_OK" = 1 ]; then
    mkdir -p "$RUST_TARGET" "$QS_DIR/bin" 2>/dev/null
    RUST_LOG="$RUST_TARGET/build.log"
    built_daemon=0
    if (cd "$SRC/rust" && CARGO_TARGET_DIR="$RUST_TARGET" cargo build --release --locked >"$RUST_LOG" 2>&1 \
        || CARGO_TARGET_DIR="$RUST_TARGET" cargo build --release >>"$RUST_LOG" 2>&1); then
        built_daemon=1
    elif (cd "$SRC/rust" && CARGO_TARGET_DIR="$RUST_TARGET" cargo build --release \
              -p hyprshell-daemon --no-default-features >>"$RUST_LOG" 2>&1 \
          && CARGO_TARGET_DIR="$RUST_TARGET" cargo build --release -p hyprshell-cursors -p hyprshell-tools >>"$RUST_LOG" 2>&1); then
        built_daemon=1
        printf '  %sbuilt hyprshell-daemon without its audio part (no libpulse headers) — pactl does that%s\n' "$YEL" "$RST"
    fi
    if [ "$built_daemon" = 1 ]; then
        cp -- "$RUST_TARGET/release/hyprshell-daemon" "$QS_DIR/bin/hyprshell-daemon" \
            && printf '  built     %s/bin/hyprshell-daemon\n' "$QS_DIR"
        [ -x "$RUST_TARGET/release/hyprshell-cursors" ] \
            && cp -- "$RUST_TARGET/release/hyprshell-cursors" "$QS_DIR/bin/hyprshell-cursors" \
            && printf '  built     %s/bin/hyprshell-cursors (resvg)\n' "$QS_DIR"
    else
        printf '  %scould not build the Rust helpers — see %s; the shell polls instead%s\n' "$YEL" "$RUST_LOG" "$RST"
        [ -x "$OLD/bin/hyprshell-daemon" ] && cp -- "$OLD/bin/hyprshell-daemon" "$QS_DIR/bin/" \
            && printf '  kept the previous hyprshell-daemon\n'
        [ -x "$OLD/bin/hyprshell-cursors" ] && cp -- "$OLD/bin/hyprshell-cursors" "$QS_DIR/bin/"
    fi
elif ! command -v rustup >/dev/null 2>&1; then
    printf '  %snot building hyprshell-daemon: needs cargo (rust) — no pairing prompts, clipboard history, file search or laptop controls, and the shell polls nmcli, brightnessctl and pactl%s\n' "$YEL" "$RST"
fi
if [ "$CARGO_OK" != 1 ] && [ -x "$OLD/bin/hyprshell-daemon" ] && [ ! -x "$QS_DIR/bin/hyprshell-daemon" ]; then
    cp -- "$OLD/bin/hyprshell-daemon" "$QS_DIR/bin/" && printf '  kept the previous hyprshell-daemon\n'
fi
if [ "$CARGO_OK" != 1 ] && [ -x "$OLD/bin/hyprshell-cursors" ] && [ ! -x "$QS_DIR/bin/hyprshell-cursors" ]; then
    cp -- "$OLD/bin/hyprshell-cursors" "$QS_DIR/bin/"
fi

# The task manager (../tasks), built and installed alongside, so Ctrl+Shift+Esc
# and the launcher's "Task Manager" have something to open. Its own
# installer does the work; its output goes to a log so this one stays
# readable.
TASKS_SRC="$SRC/../tasks"
if [ -x "$TASKS_SRC/install.sh" ]; then
    TASKS_LOG="${XDG_CACHE_HOME:-$HOME/.cache}/hyprshell/tasks-install.log"
    mkdir -p "$(dirname "$TASKS_LOG")"
    if "$TASKS_SRC/install.sh" >"$TASKS_LOG" 2>&1; then
        printf '  built     %s/.local/bin/hyprshell-tasks (the task manager)\n' "$HOME"
    else
        printf '  %scould not build the task manager — see %s%s\n' "$YEL" "$TASKS_LOG" "$RST"
    fi
fi

if command -v kitty >/dev/null 2>&1; then
    mkdir -p "$KITTY_DIR" || die "could not create $KITTY_DIR"
    backup "$KITTY_DIR/kitty.conf"
    for f in kitty.conf colors-light.conf colors-dark.conf; do
        cp -- "$SRC/kitty/$f" "$KITTY_DIR/$f" || die "could not copy $f to $KITTY_DIR"
    done

    # hyprshell-colors.conf names the live palette. An existing one is the
    # running shell's own choice, so a reinstall leaves it alone.
    #
    # A new one must not be the file's shipped default. That default is light,
    # and installing it under a dark shell is how you end up with one blinding
    # white terminal on a dark desktop until something happens to resync. So
    # derive it from the theme you actually have.
    if [ ! -e "$KITTY_DIR/hyprshell-colors.conf" ]; then
        _theme=light
        _json="$QS_DIR/theme.json"
        if [ -r "$_json" ]; then
            _theme="$(sed -n 's/.*"theme"[[:space:]]*:[[:space:]]*"\([a-z]*\)".*/\1/p' "$_json" \
                      | head -n1)"
            [ -n "$_theme" ] || _theme=light
        fi
        # "auto" is dark from 19:00 to 07:00 — the same rule Appearance.qml uses.
        if [ "$_theme" = auto ]; then
            _hour="$(date +%H)"
            _hour="${_hour#0}"
            if [ "${_hour:-0}" -ge 19 ] || [ "${_hour:-0}" -lt 7 ]
                then _theme=dark; else _theme=light; fi
        fi
        [ "$_theme" = dark ] || _theme=light
        sed "s/^include colors-.*/include colors-$_theme.conf/" \
            "$SRC/kitty/hyprshell-colors.conf" > "$KITTY_DIR/hyprshell-colors.conf" \
            || die "could not write $KITTY_DIR/hyprshell-colors.conf"
        printf '  kitty palette set to %s, from your theme.json\n' "$_theme"
    fi

    printf '  installed %s/kitty.conf and its palettes\n' "$KITTY_DIR"
    # Recolour any kitty already running, and tell a running shell to re-read
    # the file it now shares with us. Both are best-effort.
    pkill -USR1 -x kitty 2>/dev/null || true
    qs -c hyprshell ipc call shell syncTheming >/dev/null 2>&1 || true
fi

if [ "$MODE" != shell-only ]; then
    mkdir -p "$HYPR_DIR" || die "could not create $HYPR_DIR"
    backup "$HYPR_DIR/hyprland.lua"
    cp -- "$SRC/hypr/hyprland.lua" "$HYPR_DIR/hyprland.lua" \
        || die "could not copy hyprland.lua to $HYPR_DIR"
    printf '  installed %s/hyprland.lua\n' "$HYPR_DIR"

    if [ -e "$HYPR_DIR/hyprland.conf" ]; then
        printf '\n  %sNote:%s hyprland.conf is still there alongside hyprland.lua.\n' "$YEL" "$RST"
        printf '  Hyprland loads one config, and which one wins with both present is\n'
        printf '  not something to leave to chance. Move it aside when you are ready:\n'
        printf '      mv %s/hyprland.conf %s/hyprland.conf.bak.%s\n' \
            "$HYPR_DIR" "$HYPR_DIR" "$STAMP"
    fi
fi

# ── the files other programs read ────────────────────────────────────────────
#
# The accent, written out where anything else can read it: a fastfetch
# preset and one line of hex. The shell writes these itself whenever the
# accent changes, but only while it is running — so they are written here
# too, and exist from the moment this finishes rather than from the next
# time the shell starts.
#
# The accent is resolved by hyprshell-accent-files (rust/tools) exactly as
# config/Appearance.qml resolves it, reading the palette out of that file
# rather than carrying a copy. It is built with the other Rust helpers
# above; without cargo the shell writes these on its first start instead.
ACCENT_TOOL="$RUST_TARGET/release/hyprshell-accent-files"
if [ -x "$ACCENT_TOOL" ]; then
    head1 "Accent"
    if _accent=$("$ACCENT_TOOL" "$QS_DIR/config/Appearance.qml" "$CONFIG_HOME" 2>/dev/null); then
        ok "fastfetch preset" "$CONFIG_HOME/fastfetch/presets/hyprshell.jsonc"
        ok "accent" "$_accent — $CONFIG_HOME/hyprshell/accent"
    else
        warn "accent files" "could not be written"
    fi
else
    warn "accent files" "left to the shell, which writes them when it starts (no Rust helpers built)"
fi

# ── the minimise plugin ──────────────────────────────────────────────────────
#
# Hyprland drops the request an app's own minimise button sends; a small
# plugin (hyprplugin/) passes it on to the shell. Built here from
# Hyprland's headers, as you; if they aren't there, minimise still works
# from Super+Down and the dock, just not from apps' own buttons.
head1 "Minimise buttons"
if [ -f "$SRC/hyprplugin/install.sh" ]; then
    if _plug=$(bash "$SRC/hyprplugin/install.sh" 2>&1); then
        ok "minimise plugin" "$(printf '%s\n' "$_plug" | tail -n 1)"
    else
        warn "minimise plugin" "$(printf '%s\n' "$_plug" | tail -n 1)"
    fi
fi

# ── the files the shell generates ────────────────────────────────────────────
#
# The shell writes several files from your theme: kitty's palette include,
# a fontconfig, kdeglobals for KDE applications, a fastfetch preset and the
# accent as one line of hex. They are written when it starts and whenever
# the theme changes — so after an install they are still whatever the
# *previous* version of the shell wrote, and anything newly added does not
# exist at all until the next login.
#
# A running shell has just had its QML replaced under it and reloads
# itself, so this waits a moment and then asks it to regenerate.
#
# The reload takes a few seconds on a large shell, and until it is done the
# call is refused, so it is asked again for a while rather than once.
# The Rust shell: built, put where the start script runs it from, and made
# the one that starts (~/.config/hyprshell/engine). The fallback QML shell
# is untouched above and takes over by itself if this one keeps failing.
RUST_SHELL=0
if [ "$MODE" != check ] && [ "$CARGO_OK" = 1 ] && [ -x "$SRC/../tools/hyprshell-dev" ]; then
    head1 "The shell"
    if "$SRC/../tools/hyprshell-dev" use rust; then
        RUST_SHELL=1
        ok "Rust shell" "built and set to start at login"
    else
        warn "Rust shell" "did not build — the fallback shell stays in use. Run tools/hyprshell-dev build to see why"
    fi
fi

RUNNING=0
if [ "$RUST_SHELL" = 1 ] && pgrep -x hyprshell-rs >/dev/null 2>&1; then
    RUNNING=1
elif command -v qs >/dev/null 2>&1 && pgrep -x qs >/dev/null 2>&1; then
    RUNNING=1
    head1 "Generated files"
    _synced=0
    for _try in 1 2 3 4 5 6 7 8 9 10 11 12; do
        sleep 1
        if qs -c hyprshell ipc call shell syncTheming >/dev/null 2>&1; then
            _synced=1
            break
        fi
    done
    if [ "$_synced" = 1 ]; then
        ok "regenerated" "from your theme.json"
    else
        warn "not regenerated" "the running shell did not answer — restart it (super + shift + R)"
    fi
fi

# ── next steps ───────────────────────────────────────────────────────────────
head1 "Next"
if [ "$RUST_SHELL" = 1 ]; then
    if [ "$RUNNING" = 1 ]; then
cat <<EOF
  1. The shell has been restarted with this version. Changes to
     hyprland.lua take effect the next time Hyprland reloads its config, or
     at the next login.
EOF
    else
cat <<EOF
  1. Log out and back in, and pick Hyprland at the login screen: the bar,
     dock and wallpaper start by themselves.

     To see it first without logging out, from inside a Hyprland session:

         setsid -f ~/.local/share/hyprshell/start-shell.sh --restart

     If it ever fails to start, the log is in \$XDG_RUNTIME_DIR/hyprshell-rs.log
     (tools/hyprshell-dev logs), and the fallback shell starts in its place.
EOF
    fi
cat <<EOF

  2. Everything is set in Settings (super + ,); it writes
     $QS_DIR/theme.json
     the moment you change something. Pin and rearrange apps by dragging them
     on the dock, or right-click one in the launcher's search.

  3. After pulling a new version, run ./install.sh again: it rebuilds and
     restarts the shell, and keeps your settings.
EOF
elif [ "$RUNNING" = 1 ]; then
cat <<EOF
  1. The running shell has reloaded itself with this version. If anything
     looks stale, restart it with super + shift + R, or start it afresh
     (with the environment it needs — plain qs -c hyprshell leaves it out):

         setsid -f ~/.local/share/hyprshell/start-shell.sh --restart

  2. Changes to hyprland.lua take effect the next time Hyprland reloads
     its config, or at the next login.
EOF
else
cat <<EOF
  1. Start the shell by hand first, so you can read any errors:

         $QS_DIR/run.sh

     Leave it running in a terminal. The bar, dock and wallpaper should
     appear. Ctrl-C to stop it.

  2. If that looks right, log out and back in — hyprland.lua autostarts it.
EOF
fi
cat <<EOF

  3. Preferences live in:

         $QS_DIR/theme.json

     Written the moment you change something in Settings (super + ,), and
     re-read if you edit it by hand.

  4. Edit the pinned apps to what you actually run:

         $QS_DIR/config/Apps.qml
EOF

if [ "$MODE" = shell-only ]; then
    cat <<EOF

  Your Hyprland config was left alone, so add these to it to reach the shell.
  The full set of bindings is in $SRC/hypr/hyprland.lua.

      exec-once = $QS_DIR/run.sh

      bind = SUPER, Tab,    exec, qs -c hyprshell ipc call shell toggleOverview
      bind = SUPER, C,      exec, qs -c hyprshell ipc call shell toggleControlCenter
      bind = SUPER, N,      exec, qs -c hyprshell ipc call shell toggleNotifications
      bind = SUPER, L,      exec, qs -c hyprshell ipc call shell lock
      bind = SUPER, comma,  exec, qs -c hyprshell ipc call shell openSettings Appearance
      bindr = SUPER, SUPER_L, exec, qs -c hyprshell ipc call shell toggleLauncher

      # Media keys through the shell, so its OSD is what appears
      bindl = , XF86AudioRaiseVolume,  exec, qs -c hyprshell ipc call shell volumeUp
      bindl = , XF86AudioLowerVolume,  exec, qs -c hyprshell ipc call shell volumeDown
      bindl = , XF86AudioMute,         exec, qs -c hyprshell ipc call shell volumeMute
      bindl = , XF86MonBrightnessUp,   exec, qs -c hyprshell ipc call shell brightnessUp
      bindl = , XF86MonBrightnessDown, exec, qs -c hyprshell ipc call shell brightnessDown

      # Compositor blur behind the shell's surfaces
      layerrule = blur, ^(quickshell:bar)\$
      layerrule = blur, ^(quickshell:dock)\$
      layerrule = blur, ^(quickshell:panel)\$
      layerrule = blur, ^(quickshell:launcher)\$
      layerrule = noanim, ^(quickshell:launcher)\$
      layerrule = blur, ^(quickshell:polkit)\$
      layerrule = ignorealpha 0.38, ^(quickshell:polkit)\$
      layerrule = blur, ^(quickshell:overview)\$
EOF
fi

# The login screen is drawn with this same code, but from its own copy in
# /usr/share, which only greeter/install.sh (with sudo) can replace.
GREETER_SHARE=/usr/share/hyprshell-greeter
if [ -d "$GREETER_SHARE" ] && [ -f "$SRC/../greeter/source-sum.sh" ]; then
    if [ "$(cat "$GREETER_SHARE/.source" 2>/dev/null)" != "$(sh "$SRC/../greeter/source-sum.sh")" ]; then
        printf '\n  %s•%s The login screen is older than this shell. To update it:\n' "$YEL" "$RST"
        printf '      %ssudo %s/greeter/install.sh%s\n' "$BOLD" "$(cd "$SRC/.." && pwd)" "$RST"
    fi
fi

# Settings → Network's Wi-Fi performance runs this as root, so it is only run
# from a root-owned copy; it needs installing (and updating) with sudo.
WIFI_HELPER=/usr/local/libexec/hyprshell-wifi-tune
if ! cmp -s "$SRC/quickshell/scripts/wifi-tune.sh" "$WIFI_HELPER" 2>/dev/null; then
    printf '\n  %s•%s The Wi-Fi performance helper (Settings → Network) is %s. To install it:\n' "$YEL" "$RST" "$([ -e "$WIFI_HELPER" ] && echo "older than this one" || echo "not installed")"
    printf '      %ssudo install -m 755 -o root -g root %s/quickshell/scripts/wifi-tune.sh %s%s\n' "$BOLD" "$SRC" "$WIFI_HELPER" "$RST"
fi

cat <<EOF

  If the lock screen ever traps you: Ctrl+Alt+F2, log in, ${BOLD}pkill qs${RST}.
  Hyprland drops the lock when the client holding it exits.

  To undo all of this, move the .bak.$STAMP files back.
EOF
