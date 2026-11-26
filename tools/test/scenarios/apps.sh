# Not a test: the README's app screenshots, taken in the private headless sway
# from this checkout's own builds (files/build, term/build, ...), over a
# made-up home folder.
#   tools/hyprshell-dev test apps --keep
TT_TESTS=(test_apps)

appshot() { sleep 1.5; grim "$TT_DIR/$1.png"; }
stop_ours() { local pid name; while read -r pid name; do [ "$name" = "${1:0:15}" ] && kill "$pid"; done < <(tt_ours); sleep 1; }

test_apps() {
    local H=$HOME D=$HOME/Projects/atlas
    python3 - "$XDG_CONFIG_HOME/quickshell/hyprshell/theme.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1])); d["theme"] = "dark"; json.dump(d, open(sys.argv[1], "w"), indent=2)
PY
    printf "PS1='%%F{green}atlas%%f %%F{blue}%%~%%f %%# '\n" > "$H/.zshrc"
    mkdir -p "$D/src" "$D/docs" "$H/Pictures" "$H/Documents" "$H/Downloads" "$H/Music"
    printf '# Atlas\n\nA small mapping toolkit.\n' > "$D/README.md"
    printf 'fn main() {}\n' > "$D/src/main.rs"; printf '[package]\nname = "atlas"\n' > "$D/Cargo.toml"
    printf 'MIT\n' > "$D/LICENSE"; printf 'notes\n' > "$D/docs/notes.txt"; : > "$D/build.sh"; chmod +x "$D/build.sh"
    head -c 482000 /dev/urandom > "$H/Downloads/dataset.zip"; head -c 2400000 /dev/urandom > "$H/Downloads/report-final.pdf"
    printf 'Quarterly numbers\n' > "$H/Documents/budget.txt"; printf '# Ideas\n' > "$H/Documents/ideas.md"

    # Pictures: a few generated gradients.
    for i in 1 2 3 4 5 6; do
        python3 - "$H/Pictures/photo-$i.png" "$i" <<'PY'
import sys, zlib, struct
p, n = sys.argv[1], int(sys.argv[2]); w, h = 640, 420
raw = b""
for y in range(h):
    raw += b"\0" + b"".join(bytes((min(255, x * 255 // w * (8 - n) // 8 + n * 14), min(255, y * 255 // h * n // 7 + 60), min(255, (w - x) * 255 // w * (n + 2) // 8 + 40))) for x in range(w))
def ch(t, d): c = struct.pack(">I", len(d)) + t + d; return c + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
open(p, "wb").write(b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw)) + ch(b"IEND", b""))
PY
    done

    local B=$REPO
    tt_spawn "$B/files/build/hyprshell-files" "$H" > "$TT_LOGS/files.log" 2>&1 < /dev/null
    sleep 4; appshot files
    # The New button, top right of the window.
    click 1470 64; sleep 1; appshot files-new
    keys "" esc; sleep 0.5
    stop_ours hyprshell-files

    tt_spawn "$B/images/build/hyprshell-images" "$H/Pictures" > "$TT_LOGS/images.log" 2>&1 < /dev/null
    sleep 4; appshot images; stop_ours hyprshell-images

    cd "$D"
    tt_spawn "$B/term/build/hyprshell-term" > "$TT_LOGS/term.log" 2>&1 < /dev/null
    sleep 4
    keys "ls" enter; sleep 1; keys "cat README.md" enter; sleep 0.6
    appshot terminal; stop_ours hyprshell-term

    tt_spawn "$B/tasks/build/hyprshell-tasks" > "$TT_LOGS/tasks.log" 2>&1 < /dev/null
    sleep 4; appshot tasks; stop_ours hyprshell-tasks
}
