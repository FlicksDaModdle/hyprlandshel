#!/bin/bash
# Your face at the lock screen and the login screen, with Howdy.
#
#   sudo ./howdy-setup.sh                  set it up
#   sudo ./howdy-setup.sh --check          say what is there
#   sudo ./howdy-setup.sh --remove         take it out again
#   sudo ./howdy-setup.sh --camera DEVICE  use that camera (/dev/videoN)
#   sudo ./howdy-setup.sh --add-face       enrol your face (look at the camera)
#   sudo ./howdy-setup.sh --add-face --alt …as an alternative look (glasses, a beard)
#   sudo ./howdy-setup.sh --add-face --stills DIR   …with webcam pictures taken meanwhile
#   sudo ./howdy-setup.sh --webcam-check on DEVICE  the webcam has to know you too
#   sudo ./howdy-setup.sh --webcam-check off        the infrared camera alone
#   sudo ./howdy-setup.sh --set video.certainty=3.2 …  Howdy's settings (scripts/howdy-config.py)
#   sudo ./howdy-setup.sh --face-set threshold=0.5 …   Hyprshell's face service's (shell/face)
#   sudo ./howdy-setup.sh --remove-face ID forget one look (the ID from --list-faces)
#   pkexec … --serve                         Settings: one password for a while of changes
#   sudo ./howdy-setup.sh --shell-auth on|off   your face for admin prompts (polkit) and sudo too
#   sudo ./howdy-setup.sh --clear-faces    forget every face of yours
#   sudo ./howdy-setup.sh --list-faces     the faces enrolled for you
#
# Settings → Login screen runs these through pkexec. Faces are always the
# ones of the person who ran it (pkexec's or sudo's caller), never anyone
# named on the command line.
#
# Howdy itself comes first (it is not part of Hyprshell):
#
#   paru -S howdy-git                       Howdy 3, with pam_howdy.so
#   paru -S linux-enable-ir-emitter         if the IR camera's light stays off
#   sudo linux-enable-ir-emitter configure  …and set it up
#   sudo howdy config                       device_path = your IR camera
#   sudo howdy add                          your face, once or twice
#
# What this changes:
#
#   /etc/pam.d/hyprshell-lock   new: the lock screen's face-only service.
#                               Your password still goes through `login`,
#                               exactly as before; this is only the face.
#   /etc/pam.d/greetd           one line, marked "# hyprshell-face", just before
#                               the password is asked for: your face first, and if
#                               Howdy doesn't find you, the password as before.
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
# There: Howdy is left out — Hyprshell's own face recognition alone, at
# the lock and login screens, and new faces added to it only.
NOHOWDY=/etc/hyprshell-face/no-howdy

say() { printf '  %s\n' "$*"; }
die() { printf 'howdy-setup.sh: %s\n' "$*" >&2; exit 1; }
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
    --set)
        mode=set; shift
        settings=("$@")
        [ ${#settings[@]} -gt 0 ] || die "--set section.key=value …"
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
    --howdy)
        mode=howdy; want=${2:-}
        [ "$want" = on ] || [ "$want" = off ] || die "--howdy on|off"
        ;;
    --list-faces) mode=list ;;
    --camera)
        mode=camera; camera=${2:-}
        [[ $camera =~ ^/dev/video[0-9]{1,3}$ || $camera =~ ^/dev/v4l/by-(id|path)/[A-Za-z0-9._:-]{1,200}$ ]] \
            || die "not a camera device: $camera"
        [ -c "$camera" ] || die "no such camera: $camera"
        ;;
    "") ;;
    *) sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; exit 1 ;;
esac

# Whose faces: the person behind pkexec or sudo.
person=""
if [ -n "${PKEXEC_UID:-}" ]; then person=$(id -nu "$PKEXEC_UID")
elif [ -n "${SUDO_USER:-}" ]; then person=$SUDO_USER
fi
need_person() { [ -n "$person" ] && [ "$person" != root ] || die "run it as yourself, through sudo or pkexec"; }
need_howdy() { command -v howdy >/dev/null 2>&1 || die "Howdy isn't installed — paru -S howdy-git"; }
CONFIG=""
for c in /etc/howdy/config.ini /usr/lib/security/howdy/config.ini /lib/security/howdy/config.ini; do
    [ -f "$c" ] && { CONFIG=$c; break; }
done

# Howdy's own folder (compare.py and its rubberstamps), wherever the
# package put it.
howdy_dir() {
    local d c
    d=$(readlink -f "$(command -v howdy 2>/dev/null)" 2>/dev/null) && d=${d%/*}
    for c in "$d" /usr/lib/howdy /usr/lib/security/howdy /lib/security/howdy /usr/share/howdy; do
        [ -n "$c" ] && [ -f "$c/compare.py" ] && [ -d "$c/rubberstamps" ] && { printf '%s\n' "$c"; return 0; }
    done
    return 1
}
here=$(cd "${0%/*}" && pwd)
STAMP=hyprshell_webcam.py
# Hyprshell's own face service (shell/face), when it's installed and
# running: faces are added to it first, and to Howdy too, its fallback.
FACE=/usr/local/bin/hyprshell-face
svc_up() { [ -x "$FACE" ] && "$FACE" status >/dev/null 2>&1; }
howdy_off() { [ -f "$NOHOWDY" ]; }
has_howdy() { ! howdy_off && command -v howdy >/dev/null 2>&1; }
need_engine() { has_howdy || svc_up || die "neither Howdy nor Hyprshell's face service is installed"; }
webcam_py() { python3 -I "$here/howdy-webcam.py" "$@"; }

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
    for f in howdy-setup.sh howdy-webcam.py howdy-config.py hyprshell_webcam.py; do
        install -m 600 -o root -g root "$here/$f" "$dir/$f"
    done
    printf '\037READY\n'
    while IFS=$'\t' read -r -t 300 -a args; do
        # No arguments is a request too ("turn face unlock on", as run by hand): it is answered, not skipped,
        # or Settings waits for a reply that never comes.
        [ "${args[0]:-}" = --serve ] && { printf 'howdy-setup.sh: already serving\n\037EXIT 1\n'; continue; }
        rc=0
        bash "$dir/howdy-setup.sh" "${args[@]}" 2>&1 || rc=$?
        printf '\037EXIT %d\n' "$rc"
    done
    exit 0
fi

case $mode in
    camera)
        need_engine
        if svc_up; then "$FACE" set "ir_device=$camera" || exit 1; fi
        if has_howdy && [ -n "$CONFIG" ]; then
            if grep -Eq '^[[:space:]]*device_path[[:space:]]*=' "$CONFIG"; then
                sed -i -E "s|^[[:space:]]*device_path[[:space:]]*=.*|device_path = $camera|" "$CONFIG"
            else
                die "no device_path in $CONFIG"
            fi
        fi
        say "Face unlock uses $camera"
        exit 0 ;;
    add)
        need_person; need_engine
        # Howdy asks for a name for the new face (24 characters at most);
        # this gives it one.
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
        # Hyprshell's face service first: it decides, when it's there.
        if svc_up; then
            "$FACE" enrol "$person" "$label" ${stills:+"$stills"} || die "$("$FACE" status >/dev/null 2>&1 && echo "the face service couldn't add your face: look straight at the camera" || echo "the face service stopped")"
        fi
        # Howdy too, so its fallback knows you as well.
        if has_howdy; then
            if printf '%s\n' "$label" | howdy -U "$person" add; then
                if [ -n "$stills" ]; then
                    hdir=$(howdy_dir) && webcam_py enrol "$hdir" "$person" "$label" "$stills" \
                        || echo "webcam: the webcam pictures couldn't be kept for Howdy"
                fi
            elif ! svc_up; then
                exit 1
            fi
        fi
        exit 0 ;;
    forget)
        need_person; need_howdy
        howdy -U "$person" -y remove "$id" || exit $?
        { hdir=$(howdy_dir) && webcam_py forget "$hdir" "$person" "$id"; } || true
        exit 0 ;;
    clear)
        need_person; need_engine
        if svc_up; then "$FACE" clear "$person" >/dev/null || exit 1; fi
        if has_howdy; then
            howdy -U "$person" -y clear || exit $?
            { hdir=$(howdy_dir) && webcam_py clear "$hdir" "$person"; } || true
        fi
        exit 0 ;;
    set)
        need_howdy
        [ -n "$CONFIG" ] || die "Howdy's config.ini wasn't found"
        # Checked there, every one, before anything is written.
        python3 -I "$here/howdy-config.py" "$CONFIG" "${settings[@]}" || exit 1
        exit 0 ;;
    webcam)
        need_engine
        if svc_up; then
            if [ "$webcam" = on ]; then "$FACE" set webcam_check=true "webcam_device=$camera" || exit 1
            else "$FACE" set webcam_check=false || exit 1; fi
        fi
        # Howdy's rubberstamp too, for when it's the fallback.
        if has_howdy && [ -n "$CONFIG" ] && hdir=$(howdy_dir); then
            if [ "$webcam" = on ]; then
                install -m 644 -o root -g root "$here/$STAMP" "$hdir/rubberstamps/$STAMP"
                webcam_py rule "$CONFIG" on "$camera"
            else
                webcam_py rule "$CONFIG" off
                rm -f "$hdir/rubberstamps/$STAMP"
            fi
        fi
        [ "$webcam" = on ] && say "The webcam has to recognise you too ($camera); in low light the infrared camera decides alone" \
                           || say "The infrared camera decides alone"
        exit 0 ;;
    faceset)
        svc_up || die "Hyprshell's face service isn't running"
        "$FACE" set "${settings[@]}" || exit 1
        exit 0 ;;
    list)
        need_person; need_howdy
        howdy -U "$person" list
        exit $? ;;
esac

module="" ours=""
for d in /usr/lib/security /lib/security /usr/lib64/security /lib64/security /usr/lib/x86_64-linux-gnu/security; do
    [ -z "$module" ] && [ -f "$d/pam_howdy.so" ] && module="$d/pam_howdy.so"
    [ -z "$ours" ] && [ -f "$d/pam_hyprshell_face.so" ] && ours="$d/pam_hyprshell_face.so"
done
# Hyprshell's own face service (shell/face): asked first when it's there,
# with Howdy after it only when it can't say (not running, no face of
# yours added to it).
ours_up() { [ -n "$ours" ] && systemctl is-enabled --quiet hyprshell-faced.service 2>/dev/null; }

# Howdy left out, or back: remembered, and the lock and login screens set
# up again to match if face login is on. Never off without the service,
# or there'd be no face unlock at all.
if [ "$mode" = howdy ]; then
    if [ "$want" = off ]; then
        ours_up && svc_up || die "Hyprshell's face service isn't running, so Howdy is the only face unlock here: it stays"
        mkdir -p "${NOHOWDY%/*}"
        printf '%s\n' "# Hyprshell: Howdy left out of face unlock (Settings → Login screen)" > "$NOHOWDY"
        chmod 644 "$NOHOWDY"
        say "Howdy is left out: Hyprshell's own face recognition alone"
    else
        rm -f "$NOHOWDY"
        say "Howdy is back, as the fallback"
    fi
    [ -f "$LOCK" ] || exit 0
    mode=install
fi
howdy_off && module=""

if [ "$mode" = check ]; then
    say "Howdy's PAM module: ${module:-$(howdy_off && echo "left out ($NOHOWDY)" || echo "not found (install howdy-git: Howdy 3)")}"
    say "Hyprshell's face service: $(ours_up && echo "installed ($ours)" || echo "not installed (shell/face/install.sh)")"
    say "lock screen service: $([ -f "$LOCK" ] && echo "$LOCK" || echo "not set up")"
    say "login screen: $(grep -q "$MARK" "$GREETD" 2>/dev/null && echo "face first" || echo "password only")"
    say "admin prompts: $(grep -q "$MARK" "$POLKIT" 2>/dev/null && echo "face first" || echo "password only"); sudo: $(grep -q "$MARK" "$SUDOPAM" 2>/dev/null && echo "face first" || echo "password only")"
    command -v howdy >/dev/null 2>&1 && say "faces enrolled for ${SUDO_USER:-root}: $(howdy -U "${SUDO_USER:-root}" list 2>/dev/null | tail -n +2 | wc -l)"
    exit 0
fi

if [ "$mode" = remove ]; then
    rm -f "$LOCK"
    if [ -n "$CONFIG" ] && hdir=$(howdy_dir) && [ -f "$hdir/rubberstamps/$STAMP" ]; then
        webcam_py rule "$CONFIG" off || true
        rm -f "$hdir/rubberstamps/$STAMP"
    fi
    if [ -f "$GREETD" ] && grep -q "$MARK" "$GREETD"; then
        grep -v "$MARK" "$GREETD" > "$GREETD.new"
        chmod --reference="$GREETD" "$GREETD.new"
        mv -f "$GREETD.new" "$GREETD"
    fi
    strip_face "$SUDOPAM"
    strip_face "$POLKIT"
    say "Face login is off: the lock screen and the login screen ask for your password only."
    exit 0
fi

ours_up || ours=""
[ -n "$module" ] || [ -n "$ours" ] || die "neither Howdy 3's pam_howdy.so nor Hyprshell's face service is installed — paru -S howdy-git, or shell/face/install.sh"

# Admin prompts (pkexec, the shell's password dialog) and sudo: the face first, then the password as
# before. polkit has no file of its own in /etc/pam.d, so one is made from the package's.
if [ "$mode" = shellauth ]; then
    if [ "$want" = off ]; then
        strip_face "$SUDOPAM"
        strip_face "$POLKIT"
        say "Admin prompts and sudo ask for your password only"
        exit 0
    fi
    if [ -n "$ours" ] && [ -n "$module" ]; then
        face_lines="auth       [success=done authinfo_unavail=ignore default=1]  pam_hyprshell_face.so $MARK
auth       sufficient   pam_howdy.so $MARK"
    elif [ -n "$ours" ]; then
        face_lines="auth       [success=done default=ignore]  pam_hyprshell_face.so $MARK"
    else
        face_lines="auth       sufficient   pam_howdy.so $MARK"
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

# The lock screen's face-only service: ours, and Howdy only if ours can't
# say; or whichever of them there is.
{
    echo "#%PAM-1.0"
    echo "# Hyprshell's lock screen: your face (scripts/howdy-setup.sh)."
    echo "# Only the face: the password goes through \`login\`, as before."
    if [ -n "$ours" ] && [ -n "$module" ]; then
        echo "auth      [success=done authinfo_unavail=ignore default=die]  pam_hyprshell_face.so"
        echo "auth      required     pam_howdy.so"
    elif [ -n "$ours" ]; then
        echo "auth      required     pam_hyprshell_face.so"
    else
        echo "auth      required     pam_howdy.so"
    fi
    echo "account   include      login"
} > "$LOCK.new"
chmod 644 "$LOCK.new"
mv -f "$LOCK.new" "$LOCK"
say "lock screen: looks for your face as it locks ($LOCK$([ -n "$ours" ] && echo ", Hyprshell's face service first"))"

# The login screen's lines, marked so they can be found again: the face
# first; on "not you", straight on to the password (default=1 jumps over
# Howdy's line).
if [ -n "$ours" ] && [ -n "$module" ]; then
    face_lines="auth       [success=done authinfo_unavail=ignore default=1]  pam_hyprshell_face.so $MARK
auth       sufficient   pam_howdy.so $MARK"
elif [ -n "$ours" ]; then
    face_lines="auth       [success=done default=ignore]  pam_hyprshell_face.so $MARK"
else
    face_lines="auth       sufficient   pam_howdy.so $MARK"
fi
if [ ! -f "$GREETD" ]; then
    say "no $GREETD (is greetd installed?) — the login screen is left as it is"
else
    [ -f "$GREETD.before-hyprshell-face" ] || cp -p "$GREETD" "$GREETD.before-hyprshell-face"
    # Ours from before taken out, then put in just before the password:
    # after the checks that come first (no logins during maintenance, root
    # only on secure terminals), which a face must not skip either.
    grep -v "$MARK" "$GREETD" | awk -v block="$face_lines" '
        { lines[NR] = $0 }
        /^[[:space:]]*-?auth[[:space:]]/ {
            if (!first) first = NR
            if (!at && ($0 ~ /[[:space:]](include|substack)[[:space:]]/ || $0 ~ /pam_unix/)) at = NR
        }
        END {
            if (!at) at = first
            for (i = 1; i <= NR; i++) { if (i == at) print block; print lines[i] }
            if (!at) print block
        }' > "$GREETD.new"
    chmod --reference="$GREETD" "$GREETD.new"
    mv -f "$GREETD.new" "$GREETD"
    say "login screen: your face first, then the password ($GREETD; the old file is greetd.before-hyprshell-face)"
fi

if command -v howdy >/dev/null 2>&1 && [ -n "${SUDO_USER:-}" ]; then
    n=$(howdy -U "$SUDO_USER" list 2>/dev/null | tail -n +2 | wc -l || echo 0)
    [ "$n" -gt 0 ] || say "no face enrolled for $SUDO_USER yet: sudo howdy add"
fi
say "Lock the screen (Super+L) to try it. Logging in with your face can't unlock the keyring;"
say "the first thing that needs it after a face login asks for your password once."
