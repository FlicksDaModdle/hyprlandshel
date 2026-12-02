#!/bin/sh
# Starts the shell (hyprshell-rs) and keeps it running: if it crashes it is
# started again, and if it keeps crashing a notification says why and it
# stops. Installed by install.sh to ~/.local/share/hyprshell/, outside the
# shell's own folder; hyprland.lua starts the shell through it.
set -u

# Settings used to live in ~/.config/quickshell/hyprshell (an earlier version of
# the shell ran on Quickshell). Copied across once, never overwriting, and the
# old folder is left as it is.
migrate_config() {
    _c="${XDG_CONFIG_HOME:-$HOME/.config}"
    _old="$_c/quickshell/hyprshell"; _new="$_c/hyprshell"
    [ -d "$_old" ] && [ ! -L "$_old" ] && [ ! -e "$_new/theme.json" ] || return 0
    mkdir -p "$_new" || return 0
    for _f in "$_old"/*.json "$_old"/*.css; do [ -f "$_f" ] && cp -pn "$_f" "$_new/"; done
    for _d in scripts bin; do [ -d "$_old/$_d" ] && cp -an "$_old/$_d" "$_new/" 2>/dev/null; done
    return 0
}
migrate_config

# The environment the shell needs, however this was started — from
# hyprland.lua, which sets it too, or by hand, which didn't, and left a shell
# with NVIDIA's EGL driver loaded and glibc keeping every freed page:
#   memory      two glibc arenas
#   GPU         Mesa's EGL, Vulkan ICD and VA-API rather than NVIDIA's,
#               wherever Mesa has a GPU — NVIDIA's switched off included,
#               which glvnd would otherwise still load (not NVIDIA-only)
export MALLOC_ARENA_MAX="${MALLOC_ARENA_MAX:-2}"
_mesa=/usr/share/glvnd/egl_vendor.d/50_mesa.json
if [ -f "$_mesa" ] && [ -z "${__EGL_VENDOR_LIBRARY_FILENAMES:-}" ]; then
    _nv= _other= _amd=
    for _u in /sys/class/drm/renderD*/device/uevent; do
        [ -r "$_u" ] || continue
        case "$(sed -n 's/^DRIVER=//p' "$_u")" in
            nvidia) _nv=1 ;;
            amdgpu) _other=1 _amd=1 ;;
            i915|xe|radeon) _other=1 ;;
        esac
    done
    if [ -n "$_other" ]; then
        export __EGL_VENDOR_LIBRARY_FILENAMES="$_mesa" __GLX_VENDOR_LIBRARY_NAME=mesa
        for _icd in /usr/share/vulkan/icd.d/radeon_icd.x86_64.json /usr/share/vulkan/icd.d/intel_icd.x86_64.json; do
            [ -f "$_icd" ] && { export VK_DRIVER_FILES="$_icd" VK_ICD_FILENAMES="$_icd"; break; }
        done
        export QT_FFMPEG_DECODING_HW_DEVICE_TYPES=vaapi
        # AMD: shaders compiled by Mesa's ACO rather than LLVM, the biggest
        # library the shell would otherwise page in.
        [ -n "$_amd" ] && export AMD_DEBUG="${AMD_DEBUG:-useaco}"
    fi
fi
export QT_QPA_PLATFORM=wayland

# One of these at a time. Hyprland starts this on a reload as well as at login, and a
# guard that only looked for `qs` let the Rust shell be started again and again: three
# shells, each with its own launcher, so Escape closed one of three.
LOCKD=${XDG_RUNTIME_DIR:-/tmp}/hyprshell-start.d

# --restart: the running shell goes first, and the copy of this that
# was looking after it.
if [ "${1:-}" = "--restart" ]; then
    # Not while the screen is locked: the lock belongs to the running shell, and Hyprland would be
    # left showing "the lockscreen app died". `--restart --force` does it anyway.
    if [ -e "${XDG_RUNTIME_DIR:-/tmp}/hyprshell-locked" ] && [ "${2:-}" != "--force" ]; then
        echo "The screen is locked: not restarting the shell. Unlock it first (or use --restart --force)." >&2
        exit 1
    fi
    old=$(cat "$LOCKD/pid" 2>/dev/null)
    if [ -n "$old" ] && [ "$old" != "$$" ] && [ -r "/proc/$old/cmdline" ] && tr '\0' ' ' <"/proc/$old/cmdline" 2>/dev/null | grep -q 'start-shell\.sh'; then
        kill "$old" 2>/dev/null
    fi
    stopped=0
    pkill -x hyprshell-rs 2>/dev/null && stopped=1
    pkill -f "hyprshell-theming watch" 2>/dev/null
    [ "$stopped" = 1 ] && sleep 0.4
fi

# The lock is a directory (mkdir is atomic) holding this one's pid, rather than a file lock:
# a lock fd is inherited by whatever this starts, and one browser would hold it for good.
# A directory left by a copy that is no longer running is taken over.
tries=0
until mkdir "$LOCKD" 2>/dev/null; do
    old=$(cat "$LOCKD/pid" 2>/dev/null)
    if [ -n "$old" ] && [ "$old" != "$$" ] && [ -r "/proc/$old/cmdline" ] && tr '\0' ' ' <"/proc/$old/cmdline" 2>/dev/null | grep -q 'start-shell\.sh'; then
        exit 0
    fi
    tries=$((tries + 1))
    if [ -z "$old" ] && [ "$tries" -lt 10 ]; then
        sleep 0.05
        continue
    fi
    [ "$(cat "$LOCKD/pid" 2>/dev/null)" = "$old" ] && rm -rf "$LOCKD"
    [ "$tries" -ge 30 ] && exit 0
done
echo $$ >"$LOCKD/pid"
trap 'rm -rf "$LOCKD"' EXIT

RUSTBIN=${XDG_DATA_HOME:-$HOME/.local/share}/hyprshell/rust/bin
RLOG=${XDG_RUNTIME_DIR:-/tmp}/hyprshell-rs.log
if [ ! -x "$RUSTBIN/hyprshell-rs" ]; then
    notify-send -u critical -a Hyprshell "Hyprshell isn't installed" "Run ./install.sh in the hyprshell folder." 2>/dev/null
    exit 1
fi
[ -x "$RUSTBIN/hyprshell-daemon" ] && export HYPRSHELL_DAEMON="$RUSTBIN/hyprshell-daemon"
export PATH="$RUSTBIN:$PATH"
# The theme carried out to the other programs: kitty, KDE and Qt, the browser, Spotify, fastfetch,
# and the accent cursor. One watcher (it keeps a pid file); it follows theme.json.
[ -x "$RUSTBIN/hyprshell-theming" ] && { "$RUSTBIN/hyprshell-theming" watch >/dev/null 2>&1 & }
# The Hyprland plugin that passes apps' minimise and maximise buttons on to the shell: built again
# (and loaded) when Hyprland was updated, or those buttons do nothing. Quiet, and only when stale.
plugin="${XDG_DATA_HOME:-$HOME/.local/share}/hyprshell/hyprplugin/install.sh"
[ -f "$plugin" ] && { bash "$plugin" --if-stale >/dev/null 2>&1 & }
crashes=""
while :; do
    # The last run's log is kept (and how it ended), or a crash is gone with the restart.
    [ -s "$RLOG" ] && cp -f "$RLOG" "$RLOG.prev"
    : >"$RLOG"
    start=$(date +%s)
    "$RUSTBIN/hyprshell-rs" >>"$RLOG" 2>&1
    code=$?
    # Ended on purpose (the session ending, or --restart).
    if [ "$code" = 0 ] || [ "$code" = 143 ] || [ "$code" = 130 ]; then exit 0; fi
    echo "$(date +%T) hyprshell-rs ended with status $code (signal $((code - 128)))" >>"$RLOG"
    now=$(date +%s)
    crashes="$crashes $now"
    recent=0
    for t in $crashes; do [ $((now - t)) -lt 120 ] && recent=$((recent + 1)); done
    if [ "$recent" -ge 3 ]; then
        notify-send -u critical -a Hyprshell "The shell keeps crashing" \
            "$(tail -n 6 "$RLOG")

The full log: $RLOG" 2>/dev/null
        exit 1
    fi
    # Crashed straight away: a moment before the next try.
    [ $((now - start)) -lt 5 ] && sleep 2
done
