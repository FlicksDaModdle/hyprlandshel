# Not a test: the README's screenshots, taken in the private headless sway
# with the dark theme, a moving wallpaper and a few sample notifications, so
# nothing of anyone's desktop is in them.
#   tools/hyprshell-dev test showcase --keep
# The images are in $TT_DIR (see --keep); copy them to docs/screenshots.

TT_TESTS=(test_showcase)

notify() { # app summary body
    gdbus call --session --dest org.freedesktop.Notifications --object-path /org/freedesktop/Notifications \
        --method org.freedesktop.Notifications.Notify "$1" 0 "" "$2" "$3" '[]' '{}' 8000 >/dev/null 2>&1
}
conf() {
    python3 - "$XDG_CONFIG_HOME/quickshell/hyprshell/theme.json" "$@" <<'PY'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
for kv in sys.argv[2:]:
    k, v = kv.split("=", 1)
    d[k] = json.loads(v)
json.dump(d, open(p, "w"), indent=2)
PY
}
snap() { sleep 0.4; grim "$TT_DIR/$1.png"; }

test_showcase() {
    conf 'theme="dark"' 'wallpaperStyle="aurora"' 'animPalette="aurora"'
    start_shell
    sleep 3
    snap desktop
    cmd toggleControlCenter; sleep 1; snap control-center; cmd closePanels; sleep 0.6
    cmd toggleLauncher; sleep 1; snap launcher; keys "" esc; sleep 0.6
    notify Mail "Ana Torres" "Lunch tomorrow? I booked the place by the harbour."
    notify Calendar "Design review" "Starts in 10 minutes · Room 4"
    notify Files "Download finished" "report-final.pdf · 2.4 MB"
    sleep 1.2; snap toasts
    sleep 4
    cmd toggleNotifications; sleep 1; snap notifications; cmd closePanels; sleep 0.6
    cmd "screenshot region"; sleep 1.5; snap snip; keys "" esc; sleep 0.5
    while read -r pid name; do [ "$name" = hyprshell-rs ] && kill "$pid"; done < <(tt_ours); sleep 1
    start_settings Appearance
    sleep 2; snap settings
}
