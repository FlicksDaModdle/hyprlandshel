#!/bin/bash
# Your face at the lock screen and the login screen, with Hyprshell's own face service (shell/face).
#
#   sudo ./face-setup.sh                  set it up
#   sudo ./face-setup.sh --check          say what is there
#   sudo ./face-setup.sh --remove         take it out again
#   sudo ./face-setup.sh --camera DEVICE  use that camera (/dev/videoN)
#   sudo ./face-setup.sh --add-face       enrol your face (look at the camera)
#   sudo ./face-setup.sh --add-face --alt …as an alternative look (glasses, a beard)
#   sudo ./face-setup.sh --add-face --stills DIR   …with webcam pictures taken meanwhile
#   sudo ./face-setup.sh --webcam-check on DEVICE  the webcam has to know you too
#   sudo ./face-setup.sh --webcam-check off        the infrared camera alone
#   sudo ./face-setup.sh --face-set threshold=0.5 …   the face service's settings (shell/face)
#   sudo ./face-setup.sh --remove-face ID forget one look (the ID from --list-faces)
#   pkexec … --serve                         Settings: one password for a while of changes
#   sudo ./face-setup.sh --shell-auth on|off   your face for admin prompts (polkit) and sudo too
#   sudo ./face-setup.sh --clear-faces    forget every face of yours
#   sudo ./face-setup.sh --list-faces     the faces enrolled for you
#
# Settings → Login screen runs these through pkexec. Faces are always the
# ones of the person who ran it (pkexec's or sudo's caller), never anyone
# named on the command line.
#
# The face service comes first: sudo shell/face/install.sh. (paru -S
# linux-enable-ir-emitter, then `sudo linux-enable-ir-emitter configure`, if
# the IR camera's light stays off.)
#
# What this changes:
#
#   /etc/pam.d/hyprshell-lock   new: the lock screen's face-only service.
#                               Your password still goes through `login`,
#                               exactly as before; this is only the face.
#   /etc/pam.d/greetd           one line, marked "# hyprshell-face", just before
#                               the password is asked for: your face first, and if
#                               it doesn't find you, the password as before.
#                               The file as it was is kept beside it, as
#                               greetd.before-hyprshell-face.
#
# Logging in with your face can't unlock the keyring: that needs the
# password itself. After a face login, the first thing that wants the
# keyring asks for it once.
set -euo pipefail

LOCK=/etc/pam.d/hyprshell-lock
GREETD=/etc/pam.d/greetd
POLKIT=/etc/pam.d/polkit-1
POLKIT_PKG=/usr/lib/pam.d/polkit-1
SUDOPAM=/etc/pam.d/sudo
MARK="# hyprshell-face"

say() { printf '  %s\n' "$*"; }
die() { printf 'face-setup.sh: %s\n' "$*" >&2; exit 1; }
[ "$(id -u)" -eq 0 ] || die "run it with sudo"

# Our lines out of a PAM file; a copy of polkit's own that is back to what the package ships goes.
strip_face() {
    local f=$1
    [ -f "$f" ] && grep -q "$MARK" "$f" || return 0
    grep -v "$MARK" "$f" > "$f.new"
    chmod --reference="$f" "$f.new"
    mv -f "$f.new" "$f"
    if [ "$f" = "$POLKIT" ] && [ -f "$POLKIT_PKG" ] && cmp -s "$f" "$POLKIT_PKG"; then rm -f "$f"; fi
}

# The face lines, before the password is asked for, marked.
put_face() {
    local f=$1
    [ -f "$f.before-hyprshell-face" ] || [ "$f" = "$POLKIT" ] || cp -p "$f" "$f.before-hyprshell-face"
    grep -v "$MARK" "$f" | awk -v block="$face_lines" '
        { lines[NR] = $0 }
        /^[[:space:]]*-?auth[[:space:]]/ {
            if (!first) first = NR
            if (!at && ($0 ~ /[[:space:]](include|substack)[[:space:]]/ || $0 ~ /pam_unix/)) at = NR
        }
        END {
            if (!at) at = first
            for (i = 1; i <= NR; i++) { if (i == at) print block; print lines[i] }
            if (!at) print block
        }' > "$f.new"
    chmod --reference="$f" "$f.new" 2>/dev/null || chmod 644 "$f.new"
    mv -f "$f.new" "$f"
}

mode=install camera="" alt=0 id="" stills="" webcam=""
settings=()
case ${1:-} in
    --check) mode=check ;;
    --shell-auth)
        mode=shellauth; want=${2:-}
        [ "$want" = on ] || [ "$want" = off ] || die "--shell-auth takes on or off" ;;
    --serve) mode=serve ;;
    --remove) mode=remove ;;
    --add-face)
        mode=add; shift
        while [ $# -gt 0 ]; do
            case $1 in
                --alt) alt=1 ;;
                --stills) stills=${2:-}; shift ;;
                *) die "unknown option: $1" ;;
            esac
            shift
        done
        ;;
    --face-set)
        mode=faceset; shift
        settings=("$@")
        [ ${#settings[@]} -gt 0 ] || die "--face-set key=value …"
        ;;
    --webcam-check)
        mode=webcam; webcam=${2:-}
        case $webcam in
            on)
                camera=${3:-}
                [[ $camera =~ ^/dev/video[0-9]{1,3}$ ]] || die "not a camera device: $camera"
                [ -c "$camera" ] || die "no such camera: $camera" ;;
            off) ;;
            *) die "--webcam-check on DEVICE, or off" ;;
        esac
        ;;
    --remove-face)
        mode=forget; id=${2:-}
        [[ $id =~ ^[0-9]{1,5}$ ]] || die "not a face ID: $id"
        ;;
    --clear-faces) mode=clear ;;
    --list-faces) mode=list ;;
    --camera)
        mode=camera; camera=${2:-}
        [[ $camera =~ ^/dev/video[0-9]{1,3}$ || $camera =~ ^/dev/v4l/by-(id|path)/[A-Za-z0-9._:-]{1,200}$ ]] \
            || die "not a camera device: $camera"
        [ -c "$camera" ] || die "no such camera: $camera"
        ;;
    "") ;;
    *) sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'; exit 1 ;;
esac

# Whose faces: the person behind pkexec or sudo.
person=""
if [ -n "${PKEXEC_UID:-}" ]; then person=$(id -nu "$PKEXEC_UID")
elif [ -n "${SUDO_USER:-}" ]; then person=$SUDO_USER
fi
need_person() { [ -n "$person" ] && [ "$person" != root ] || die "run it as yourself, through sudo or pkexec"; }
here=$(cd "${0%/*}" && pwd)
# Hyprshell's own face service (shell/face): where faces are kept and checked.
FACE=/usr/local/bin/hyprshell-face
svc_up() { [ -x "$FACE" ] && "$FACE" status >/dev/null 2>&1; }
need_engine() { svc_up || die "Hyprshell's face service isn't running (sudo shell/face/install.sh)"; }

# Settings → Login screen asks for the password once, then sends the
# changes it makes here, one a line (arguments separated by tabs), while
# this keeps running as root. It answers each with what was said and
# "\037EXIT code". Five minutes without one, or Settings letting go of it
# (its end of the pipe closing), and it's done: the next change asks
# again.
#
# It runs the copies it takes now, into a folder only root can touch:
# the scripts in your config folder can't be changed under it while it's
# open.
if [ "$mode" = serve ]; then
    dir=$(mktemp -d /run/hyprshell-face.XXXXXX) || die "no folder to work in"
    trap 'rm -rf -- "${dir:?}"' EXIT
    for f in face-setup.sh; do
        install -m 600 -o root -g root "$here/$f" "$dir/$f"
    done
    printf '\037READY\n'
    while IFS=$'\t' read -r -t 300 -a args; do
        # No arguments is a request too ("turn face unlock on", as run by hand): it is answered, not skipped,
        # or Settings waits for a reply that never comes.
        [ "${args[0]:-}" = --serve ] && { printf 'face-setup.sh: already serving\n\037EXIT 1\n'; continue; }
        rc=0
        bash "$dir/face-setup.sh" "${args[@]}" 2>&1 || rc=$?
        printf '\037EXIT %d\n' "$rc"
    done
    exit 0
fi

case $mode in
    camera)
        need_engine
        "$FACE" set "ir_device=$camera" || exit 1
        say "Face unlock uses $camera"
        exit 0 ;;
    add)
        need_person; need_engine
        if [ "$alt" = 1 ]; then label="Alt look $(date +%Y-%m-%d)"; else label="Face $(date +%Y-%m-%d)"; fi
        # Webcam pictures from Settings, taken while you lined up: only
        # from your own runtime folder, where Settings puts them.
        if [ -n "$stills" ]; then
            uid=$(id -u "$person")
            [ "$stills" = "/run/user/$uid/hyprshell-face-stills" ] && [ -d "$stills" ] && [ ! -L "$stills" ] \
                || die "webcam pictures aren't where Settings keeps them: $stills"
        fi
        # (For Settings: the camera is being recorded from now.)
        echo recording
        "$FACE" enrol "$person" "$label" ${stills:+"$stills"} || die "the face service couldn't add your face: look straight at the camera"
        exit 0 ;;
    forget)
        need_person; need_engine
        "$FACE" remove "$id" "$person" >/dev/null || exit $?
        exit 0 ;;
    clear)
        need_person; need_engine
        "$FACE" clear "$person" >/dev/null || exit 1
        exit 0 ;;
    webcam)
        need_engine
        if [ "$webcam" = on ]; then "$FACE" set webcam_check=true "webcam_device=$camera" || exit 1
        else "$FACE" set webcam_check=false || exit 1; fi
        [ "$webcam" = on ] && say "The webcam has to recognise you too ($camera); in low light the infrared camera decides alone" \
                           || say "The infrared camera decides alone"
        exit 0 ;;
    faceset)
        need_engine
        "$FACE" set "${settings[@]}" || exit 1
        exit 0 ;;
    list)
        need_person; need_engine
        "$FACE" list "$person"
        exit $? ;;
esac

ours=""
for d in /usr/lib/security /lib/security /usr/lib64/security /lib64/security /usr/lib/x86_64-linux-gnu/security; do
    [ -z "$ours" ] && [ -f "$d/pam_hyprshell_face.so" ] && ours="$d/pam_hyprshell_face.so"
done
ours_up() { [ -n "$ours" ] && systemctl is-enabled --quiet hyprshell-faced.service 2>/dev/null; }

# The face lines: the face first; on "not you" (or no answer), straight on to the password.
face_lines="auth       [success=done default=ignore]  pam_hyprshell_face.so $MARK"

if [ "$mode" = check ]; then
    say "Hyprshell's face service: $(ours_up && echo "installed ($ours)" || echo "not installed (shell/face/install.sh)")"
    say "lock screen service: $([ -f "$LOCK" ] && echo "$LOCK" || echo "not set up")"
    say "login screen: $(grep -q "$MARK" "$GREETD" 2>/dev/null && echo "face first" || echo "password only")"
    say "admin prompts: $(grep -q "$MARK" "$POLKIT" 2>/dev/null && echo "face first" || echo "password only"); sudo: $(grep -q "$MARK" "$SUDOPAM" 2>/dev/null && echo "face first" || echo "password only")"
    if svc_up; then say "faces enrolled for ${SUDO_USER:-root}: $("$FACE" list "${SUDO_USER:-root}" 2>/dev/null | tr ',' '\n' | grep -c '"id"')"; fi
    exit 0
fi

if [ "$mode" = remove ]; then
    rm -f "$LOCK"
    strip_face "$GREETD"
    strip_face "$SUDOPAM"
    strip_face "$POLKIT"
    say "Face login is off: the lock screen and the login screen ask for your password only."
    exit 0
fi

ours_up || die "Hyprshell's face service isn't installed — sudo shell/face/install.sh"

# Admin prompts (pkexec, the shell's password dialog) and sudo: the face first, then the password as
# before. polkit has no file of its own in /etc/pam.d, so one is made from the package's.
if [ "$mode" = shellauth ]; then
    if [ "$want" = off ]; then
        strip_face "$SUDOPAM"
        strip_face "$POLKIT"
        say "Admin prompts and sudo ask for your password only"
        exit 0
    fi
    [ -f "$POLKIT" ] || { [ -f "$POLKIT_PKG" ] && cp -p "$POLKIT_PKG" "$POLKIT" || die "no $POLKIT_PKG (is polkit installed?)"; }
    put_face "$POLKIT"
    say "admin prompts: your face first, then the password ($POLKIT)"
    if [ -f "$SUDOPAM" ]; then
        put_face "$SUDOPAM"
        say "sudo: your face first, then the password ($SUDOPAM; the old file is sudo.before-hyprshell-face)"
    fi
    exit 0
fi

# The lock screen's face-only service.
{
    echo "#%PAM-1.0"
    echo "# Hyprshell's lock screen: your face (scripts/face-setup.sh)."
    echo "# Only the face: the password goes through \`login\`, as before."
    echo "auth      required     pam_hyprshell_face.so"
    echo "account   include      login"
} > "$LOCK.new"
chmod 644 "$LOCK.new"
mv -f "$LOCK.new" "$LOCK"
say "lock screen: looks for your face as it locks ($LOCK)"

# The login screen's lines, marked so they can be found again, just before the password: after the checks
# that come first (no logins during maintenance, root only on secure terminals), which a face must not skip.
if [ ! -f "$GREETD" ]; then
    say "no $GREETD (is greetd installed?) — the login screen is left as it is"
else
    put_face "$GREETD"
    say "login screen: your face first, then the password ($GREETD; the old file is greetd.before-hyprshell-face)"
fi

say "Lock the screen (Super+L) to try it. Logging in with your face can't unlock the keyring;"
say "the first thing that needs it after a face login asks for your password once."
