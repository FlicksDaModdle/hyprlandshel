# The Rust shell itself (rshell): it starts, draws its bar and dock, and
# each of its surfaces opens from the command a keybind sends.

test_starts() {
    start_shell
    sleep 1
    shot desktop
}

panel() {
    start_shell
    cmd "$1"
    sleep 0.8
    shot open
    alive hyprshell-rs || fail "the shell went away opening $1"
    cmd closePanels
    sleep 0.6
    shot closed
}
test_control_center() { panel toggleControlCenter; }
test_notifications() { panel toggleNotifications; }
test_calendar() { panel toggleCalendar; }
test_power_menu() { panel togglePower; }
test_timers() { panel toggleTimers; }
test_updates() { panel toggleUpdates; }

test_launcher() {
    start_shell
    cmd toggleLauncher
    sleep 0.8
    shot open
    keys "term"
    sleep 0.6
    shot searched
    keys "" esc
    sleep 0.6
    shot closed
}

test_identify() {
    start_shell
    cmd "identify HEADLESS-1"
    sleep 0.6
    shot numbered
}

test_volume_keys() {
    start_shell
    cmd volumeUp
    wait_for 3 in_log daemon.log 'pa-volume' || fail "volume up didn't reach the sound service"
    sleep 0.4
    shot osd
}

test_settings_command() {
    start_shell
    cmd "openSettings Sound"
    wait_for 5 alive hyprshell-setti || fail "openSettings didn't start Settings"
}

# Settings → Appearance → Corner rounding, changed while the shell runs:
# the panels and dock go square at 0%.
set_theme() {
    python3 - "$XDG_CONFIG_HOME/hyprshell/theme.json" "$1" "$2" <<'PY'
import json, sys
p, k, v = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
d = json.load(open(p)); d[k] = v; json.dump(d, open(p, "w"), indent=2)
PY
}
test_rounding_follows() {
    start_shell
    set_theme rounding 0
    sleep 1.5
    cmd toggleControlCenter
    sleep 0.8
    shot square
    cmd closePanels
    cmd toggleLauncher
    sleep 0.8
    shot launcher-square
}

# Settings → Bar → Auto-hide: away until the pointer rests on the top edge,
# back away a moment after it leaves.
test_bar_autohide() {
    start_shell
    set_theme barHide true
    sleep 1
    shot hidden
    # Resting on the top edge (held there while the screenshot is taken).
    tt-ptr 700 1 hover 2.5 &
    local held=$!
    sleep 1.5
    shot revealed
    # That one only: a bare `wait` would wait for the shell too.
    wait "$held"
    click 700 500 move
    sleep 1.2
    shot hidden-again
}

# A setting changed in Settings shows at once, not at the next once-a-second
# look: the dock hides within half a second of being told to.
test_dock_autohide_prompt() {
    start_shell
    click 700 400 move
    set_theme dockHide true
    sleep 0.5
    shot dock-hidden
}

# The launcher, opened a second time, still takes what's typed.
test_launcher_reopened_types() {
    start_shell
    cmd toggleLauncher
    sleep 0.6
    keys "" esc
    sleep 0.8
    cmd toggleLauncher
    sleep 0.6
    keys "files"
    sleep 0.6
    shot searched-again
}

# The launcher's search field takes the usual text shortcuts: Ctrl+A selects
# all (so the next letter replaces it), Ctrl+Left jumps a word, Ctrl+Backspace
# deletes one.
test_launcher_text_shortcuts() {
    start_shell
    cmd toggleLauncher
    sleep 0.6
    keys "hello world" ctrl-a
    keys "files"
    sleep 0.5
    shot ctrl-a-replaced
    keys "" ctrl-back
    sleep 0.3
    keys "term" ctrl-left
    keys "my "
    sleep 0.5
    shot word-jump
}

# Settings → Appearance → Screen corners: black rounded corners, all four,
# on every screen (the test's isn't a built-in panel); one turned off.
test_screen_corners() {
    start_shell
    set_theme screenCornerScreens '"all"'
    set_theme screenCornerRadius 40
    set_theme screenCorners true
    sleep 0.8
    shot four
    set_theme screenCornerBR false
    sleep 0.8
    shot three
}

# Super+Shift+S: the screen freezes, a rectangle dragged over it is saved
# to ~/Pictures/Screenshots at its own size, put on the clipboard and
# announced, and the frozen screen goes.
test_screenshot_region() {
    start_shell
    rm -rf "${HOME:?}/Pictures/Screenshots"
    cmd "screenshot region"
    sleep 1.2
    tt-ptr 100 100 hover 0.4 >/dev/null 2>&1
    tt-ptr 300 250 hover 0.6 >/dev/null 2>&1
    shot frozen
    # Mid-drag the toolbar and the hint are out of the way (the shot shows only the picture).
    tt-ptr 200 200 drag 600 500 1.6 >/dev/null 2>&1 &
    local dp=$!
    sleep 1.4
    shot dragging
    wait "$dp"
    wait_for 5 sh -c 'ls "$HOME"/Pictures/Screenshots/Screenshot_*.png' >/dev/null 2>&1 || fail "no screenshot was saved: $(tail -n 3 "$TT_LOGS/shell.log")"
    local f
    f=$(ls "$HOME"/Pictures/Screenshots/Screenshot_*.png 2>/dev/null | head -n 1)
    [ -n "$f" ] || return
    local size
    size=$(python3 -c 'import struct,sys; d=open(sys.argv[1],"rb").read(24); print("%dx%d" % struct.unpack(">II", d[16:24]))' "$f")
    [ "$size" = 400x300 ] || fail "the screenshot is $size, not the 400x300 dragged"
    wait_for 3 in_log wl-copy.log 'image/png' || fail "the screenshot wasn't put on the clipboard"
    wait_for 3 in_log notify-send.log 'Screenshot saved' || fail "the screenshot wasn't announced"
    sleep 0.5
    shot after
}

# Esc puts everything back, and nothing is saved.
test_screenshot_cancel() {
    start_shell
    rm -rf "${HOME:?}/Pictures/Screenshots"
    cmd "screenshot region"
    sleep 1.2
    # Letting go of Super+Shift+S is a Super release: no launcher for it.
    cmd toggleLauncher
    keys "" esc
    sleep 0.6
    shot cancelled
    ! ls "$HOME"/Pictures/Screenshots/Screenshot_*.png >/dev/null 2>&1 || fail "a cancelled screenshot was saved"
    alive hyprshell-rs || fail "the shell went away"
}

# Shift+Print: the whole screen, at once.
test_screenshot_screen() {
    start_shell
    rm -rf "${HOME:?}/Pictures/Screenshots"
    cmd "screenshot screen"
    wait_for 5 sh -c 'ls "$HOME"/Pictures/Screenshots/Screenshot_*.png' >/dev/null 2>&1 || fail "no screenshot was saved: $(tail -n 3 "$TT_LOGS/shell.log")"
}

# Wi-Fi off and on again from the tile: two commands, and nothing turns it off afterwards.
test_wifi_tile_stays_on() {
    start_shell
    cmd toggleControlCenter
    sleep 0.8
    click 1200 170
    sleep 1.5
    click 1200 170
    sleep 8
    shot after
    local n
    n=$(grep -c '"net-wifi"' "$TT_LOGS/daemon.log")
    [ "$n" = 2 ] || fail "expected 2 net-wifi commands, saw $n: $(grep '"net-wifi"' "$TT_LOGS/daemon.log" | tr '\n' ' ')"
    [ "$(grep '"net-wifi"' "$TT_LOGS/daemon.log" | tail -1 | grep -c true)" = 1 ] || fail "Wi-Fi's last command wasn't 'on'"
}

# The launcher grows out of the dock's pill and shrinks back into it. Frames on the way are
# kept (not compared: when exactly they fall isn't fixed); the resting ones are.
test_launcher_morph() {
    start_shell
    sleep 1
    shot dock
    # Slowed right down, so the grabs below fall on the way rather than after it.
    set_theme animSpeed 12
    sleep 0.5
    cmd toggleLauncher
    local pids=""
    for t in 0.03 0.07 0.11 0.16 0.22 0.3; do ( sleep $t; grim "$TT_DIR/mid-open-$t.png" ) & pids="$pids $!"; done
    wait $pids
    sleep 7
    shot open
    cmd toggleLauncher
    pids=""
    for t in 0.03 0.07 0.11 0.16 0.22 0.3; do ( sleep $t; grim "$TT_DIR/mid-close-$t.png" ) & pids="$pids $!"; done
    wait $pids
    sleep 7
    shot closed
    # And again: it must grow out of the dock the second time as it did the first.
    cmd toggleLauncher
    pids=""
    for t in 0.03 0.07 0.11 0.16 0.22 0.3; do ( sleep $t; grim "$TT_DIR/again-open-$t.png" ) & pids="$pids $!"; done
    wait $pids
    sleep 1
}

# With the dock set to auto-hide the panel leaves as itself; opened again it must still grow
# out of the dock, not appear already open.
test_launcher_morph_autohide() {
    start_shell
    sleep 1
    set_theme dockHide true
    set_theme animSpeed 12
    sleep 1
    cmd toggleLauncher
    sleep 9
    cmd toggleLauncher
    sleep 9
    cmd toggleLauncher
    local pids=""
    for t in 0.05 0.15; do ( sleep $t; grim "$TT_DIR/again-$t.png" ) & pids="$pids $!"; done
    wait $pids
    sleep 9
    grim "$TT_DIR/rest.png"
    # Early in the second opening the panel is still on its way: not what it is at rest.
    tt-diff "$TT_DIR/rest.png" "$TT_DIR/again-0.15.png" "$TT_DIR/d.png" 0.05 >/dev/null 2>&1
    [ $? = 1 ] || fail "the second opening did not grow out of the dock (it was already open at 0.15s)"
}

# A bar panel grows out of its button each time it opens, not only the first.
test_panel_animates_every_time() {
    start_shell
    sleep 1
    set_theme animSpeed 12
    sleep 0.5
    local n
    for n in 1 2 3; do
        cmd toggleControlCenter
        ( sleep 0.15; grim "$TT_DIR/early-$n.png" ) &
        local p=$!
        wait $p
        sleep 9
        [ "$n" = 1 ] && grim "$TT_DIR/rest.png"
        cmd toggleControlCenter
        sleep 9
    done
    local k
    for k in 1 2 3; do
        tt-diff "$TT_DIR/rest.png" "$TT_DIR/early-$k.png" "$TT_DIR/d$k.png" 0.05 >/dev/null 2>&1
        [ $? = 1 ] || fail "opening number $k was already fully open at 0.15s: no animation"
    done
}

# Windows 11's taskbar: a full-width strip along the bottom with the status area at its right
# end and no top bar; the control center rises from it, the launcher is a Start menu above it.
test_taskbar() {
    start_shell
    sleep 1
    set_theme dockStyle '"taskbar"'
    sleep 2
    shot taskbar
    cmd toggleControlCenter
    sleep 1.2
    shot control
    cmd toggleControlCenter
    sleep 1
    cmd toggleLauncher
    sleep 1.5
    shot start
    cmd toggleLauncher
    sleep 1
    set_theme taskbarAlign '"left"'
    sleep 1.5
    shot left
}

# Frames of a bar panel opening, slowed right down (kept to look at, not compared).
test_panel_frames() {
    start_shell
    sleep 1
    set_theme animSpeed 12
    sleep 0.5
    cmd toggleControlCenter
    local pids="" t
    for t in 0.05 0.12 0.2 0.3 0.45 0.65; do ( sleep $t; grim "$TT_DIR/open-$t.png" ) & pids="$pids $!"; done
    wait $pids
    sleep 6
}

# The animated wallpapers: each style draws, and moves (two grabs a moment apart differ).
test_wallpaper_animates() {
    start_shell
    sleep 1
    local st
    for st in topo aurora blobs cells stars synth waves; do
        set_theme wallpaperStyle "\"$st\""
        sleep 2.5
        grim "$TT_DIR/$st-a.png"
        sleep 1.5
        grim "$TT_DIR/$st-b.png"
        tt-diff "$TT_DIR/$st-a.png" "$TT_DIR/$st-b.png" "$TT_DIR/$st-d.png" 0.01 >/dev/null 2>&1
        [ $? = 1 ] || fail "the $st wallpaper didn't move"
    done
}

# Hovering a dock tile that has windows shows a card of them above it.
test_dock_preview() {
    cat > "$TT_LOGS/clients.json" <<'JSON'
[{"address":"0x1","mapped":true,"class":"hyprshell-term","title":"~/work - fish","workspace":{"id":1,"name":"1"},"monitor":0,"stableId":"s1","at":[100,100],"size":[800,500],"floating":false,"pinned":false,"fullscreen":0},
 {"address":"0x2","mapped":true,"class":"hyprshell-term","title":"cargo build","workspace":{"id":1,"name":"1"},"monitor":0,"stableId":"s2","at":[200,200],"size":[800,500],"floating":false,"pinned":false,"fullscreen":0}]
JSON
    export HYPRSHELL_TEST_CLIENTS="$TT_LOGS/clients.json"
    start_shell
    sleep 1
    set_theme dockScope '"all"'
    sleep 1.5
    tt-ptr 701 918 hover 1.2 >/dev/null 2>&1
    shot card
    tt-ptr 300 300 hover 0.8 >/dev/null 2>&1
    shot gone
}

# The dock on the left edge: a column along it, its menu beside it.
test_dock_left() {
    start_shell
    sleep 1
    set_theme dockPosition "\"Left\""
    sleep 1.5
    shot left-dock
    click 40 450 right
    sleep 0.8
    shot left-dock-menu
}

# Right-click a dock tile: its menu; Change icon… opens the icon picker, which
# takes what is typed, and a click on a glyph changes the tile.
test_dock_menu_icon_picker() {
    start_shell
    sleep 1
    click 701 918 right
    sleep 0.8
    shot menu
    click 668 781
    sleep 0.8
    keys "cam"
    sleep 0.5
    shot picker
    # The first glyph found for "cam" is the one Return takes.
    keys "" enter
    sleep 0.6
    shot changed
    grep -q '"icon": *"camera"\|\\"icon\\":\\"camera' "$XDG_CONFIG_HOME/hyprshell/theme.json" || fail "the tile didn't take the icon"
}

# Choose application… opens the launcher as a chooser; what is picked takes
# the tile's slot instead of starting.
test_dock_menu_choose_app() {
    start_shell
    sleep 1
    click 746 918 right
    sleep 0.8
    click 732 781
    sleep 1
    shot chooser
    keys "task"
    sleep 0.5
    keys "" enter
    sleep 0.8
    grep -q 'Task Manager' "$XDG_CONFIG_HOME/hyprshell/theme.json" || fail "the tile didn't take the chosen entry"
    shot chosen
}

# The icon maker: draw a circle on the grid, name it, save it; it lands in
# icons.json with its shapes, ready for the picker and the dock.
test_icon_maker_saves() {
    start_shell
    sleep 1
    cmd iconMaker
    sleep 1
    shot open
    click 412 338
    drag 702 462 822 462
    sleep 0.3
    # The circle's handle (its east edge) dragged out two units: the radius is 8.
    drag 822 462 862 462
    sleep 0.3
    click 600 188
    keys "testicon"
    sleep 0.3
    shot drawn
    click 786 188
    sleep 0.6
    shot saved
    grep -q '"testicon"' "$XDG_CONFIG_HOME/hyprshell/icons.json" || fail "the icon wasn't saved"
    grep -q '"kind": "circle"' "$XDG_CONFIG_HOME/hyprshell/icons.json" || fail "the icon was saved without its shapes"
    grep -q '"r": 8' "$XDG_CONFIG_HOME/hyprshell/icons.json" || fail "dragging the circle's handle didn't resize it"
}

# The maker's extras: keys, a flip, undo, loading a saved icon, deleting it.
test_icon_maker_extras() {
    start_shell
    sleep 1
    cmd iconMaker
    sleep 1
    # Line tool by key, drawn from the top left towards the right.
    keys "l"
    drag 502 262 622 262
    sleep 0.3
    keys "v"
    # Flip across the middle: it ends up on the right.
    click 412 590
    sleep 0.3
    shot flipped
    click 600 188
    keys "linetest"
    click 786 188
    sleep 0.5
    # The Delete key takes the selected shape away.
    click 702 262
    keys "" delete
    sleep 0.3
    shot deleted
    tt-kbd "" >/dev/null 2>&1
}

# Importing a picture: an SVG from the clipboard or a file is read as the curves it is,
# a bitmap is traced; either becomes editable shapes in the drawing.
test_icon_maker_import() {
    start_shell
    sleep 1
    cmd iconMaker
    sleep 1
    printf '%s' '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path fill-rule="evenodd" d="M50 5a45 45 0 1 0 0 90a45 45 0 1 0 0-90zM50 25a25 25 0 1 1 0 50a25 25 0 1 1 0-50z"/><rect x="42" y="42" width="16" height="16" rx="4"/></svg>' > "$TT_ROOT/ring.svg"
    echo "$TT_ROOT/ring.svg" > "$XDG_RUNTIME_DIR/maker-test-picture"
    click 1115 488
    sleep 1
    shot svg
    # A bitmap is traced: a white disc with a hole on transparent, as a PNG.
    python3 - "$TT_ROOT/ring.png" <<'PY'
import struct, sys, zlib
w = h = 120
rows = b""
for y in range(h):
    rows += b"\x00"
    for x in range(w):
        d = ((x - 60) ** 2 + (y - 60) ** 2) ** 0.5
        on = 18 < d < 50
        rows += bytes((0, 0, 0, 255 if on else 0))
def chunk(t, d):
    c = struct.pack(">I", len(d)) + t + d
    return c + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")
open(sys.argv[1], "wb").write(png)
PY
    echo "$TT_ROOT/ring.png" > "$XDG_RUNTIME_DIR/maker-test-picture"
    click 1051 188
    click 1115 488
    sleep 1
    shot bitmap
    # The Threshold and Detail steppers retrace in place.
    click 1135 520
    sleep 0.5
    shot retraced
}

# The password prompt (polkit): the password typed into it and Return pressed
# answers it. (A single-line field keeps Return from a parent's key handler,
# which is how this once did nothing at all.) polkit itself is stood in for:
# `testpw` is the right word.
test_polkit_prompt_return() {
    export HYPRSHELL_TEST_POLKIT="$TT_LOGS/polkit.log"
    start_shell
    sleep 1
    cmd polkitTest
    sleep 1
    shot prompt
    keys "wrong"
    keys "" enter
    wait_for 5 grep -q refused "$HYPRSHELL_TEST_POLKIT" || fail "Return didn't send the password (wrong word)"
    sleep 0.5
    shot refused
    # The field keeps what it had? It was cleared; the right word now.
    keys "testpw"
    keys "" enter
    wait_for 5 grep -q ' ok' "$HYPRSHELL_TEST_POLKIT" || fail "Return didn't send the right password"
    sleep 1
    shot answered
}

# Admin prompts that look for your face first: the lock screen's glyph scans, then the ring and
# tick when it is found, and the prompt goes by itself.
test_polkit_face_found() {
    export HYPRSHELL_TEST_POLKIT="$TT_LOGS/polkit.log" HYPRSHELL_TEST_POLKIT_FACE=found
    start_shell
    sleep 1
    cmd polkitTest
    sleep 0.5
    shot looking
    wait_for 5 grep -q ' face' "$HYPRSHELL_TEST_POLKIT" || fail "the face wasn't taken"
    shot found
    sleep 1.5
    shot gone
    unset HYPRSHELL_TEST_POLKIT_FACE
}

# Not recognised: the glyph dims, says so, and the password is typed instead.
test_polkit_face_missed() {
    export HYPRSHELL_TEST_POLKIT="$TT_LOGS/polkit.log" HYPRSHELL_TEST_POLKIT_FACE=missed
    start_shell
    sleep 1
    cmd polkitTest
    sleep 2.6
    shot missed
    keys "testpw"
    keys "" enter
    wait_for 5 grep -q ' ok' "$HYPRSHELL_TEST_POLKIT" || fail "the password wasn't taken after the face was missed"
    unset HYPRSHELL_TEST_POLKIT_FACE
}

# The volume mixer: the control center's Apps chip opens it, with the output's level and
# each playing app's own.
test_control_center_mixer() {
    start_shell
    cmd toggleControlCenter
    sleep 1
    shot cc
    click 1262 411
    sleep 0.8
    shot mixer
}

# The pen: three clicks and Return make a path; it is saved with its nodes.
test_icon_maker_pen() {
    start_shell
    sleep 1
    cmd iconMaker
    sleep 1
    click 412 474
    click 560 320
    click 760 320
    click 760 480
    keys "" enter
    sleep 0.3
    shot pen
    click 600 188
    keys "penicon"
    click 786 188
    sleep 0.6
    local f="$XDG_CONFIG_HOME/hyprshell/icons.json"
    grep -q '"penicon"' "$f" || fail "the pen drawing wasn't saved"
    python3 - "$f" <<'PY' || fail "the saved path doesn't have its three nodes"
import json, sys
s = json.load(open(sys.argv[1]))["icons"]["penicon"]["shapes"][0]
assert s["kind"] == "path" and len(s["nodes"]) == 3, s
PY
}

# The lasso: a line drawn with the pen, then a region drawn round its far end; what is inside
# becomes a piece of its own, in the accent.
test_icon_maker_lasso() {
    start_shell
    sleep 1
    cmd iconMaker
    sleep 1
    click 412 474
    click 560 320
    click 620 320
    click 760 320
    click 760 480
    keys "" enter
    sleep 0.3
    click 412 508
    tt-ptr 700 250 path 820 250 820 540 700 540 700 250 >/dev/null 2>&1; sleep 0.4
    shot lassoed
    click 600 188
    keys "lassoicon"
    click 786 188
    sleep 0.6
    local f="$XDG_CONFIG_HOME/hyprshell/icons.json"
    python3 - "$f" <<'PY' || fail "the lasso didn't split the line in two (inside in the accent)"
import json, sys
shapes = json.load(open(sys.argv[1]))["icons"]["lassoicon"]["shapes"]
assert len(shapes) == 2, shapes
assert sorted(s["c"] for s in shapes) == ["acc", "ink"], shapes
PY
}

# The theme carried out to other programs (outward.rs): kitty told which
# palette, the accent for anything, KDE's colours and Kvantum, the
# browser's colours, and fontconfig, each following the theme as it
# changes; kdeglobals keeps what isn't the shell's.
test_theme_outward() {
    local c="$XDG_CONFIG_HOME"
    rm -rf "${c:?}/kitty" "$c/Kvantum" "$c/fontconfig" "$c/fastfetch" "$c/hyprshell/accent"
    mkdir -p "$c/kitty"
    echo "include colors-light.conf" > "$c/kitty/hyprshell-colors.conf"
    printf '[KDE]\nSingleClick=false\n\n[Icons]\nTheme=Papirus\n' > "$c/kdeglobals"
    set_theme theme '"light"'
    set_theme themeQtApps true
    set_theme kvantumTheme true
    set_theme subpixel '"rgb"'
    start_shell
    wait_for 5 test -s "$c/hyprshell/firefox-colors.css" || fail "the browser's colours weren't written"
    grep -q 'color-scheme: light' "$c/hyprshell/firefox-colors.css" || fail "the browser's colours aren't light"
    grep -q '^#[0-9a-f]\{6\}$' "$c/hyprshell/accent" || fail "no accent file: $(cat "$c/hyprshell/accent" 2>&1)"
    test -s "$c/fastfetch/presets/hyprshell.jsonc" || fail "no fastfetch preset"
    grep -q 'ColorScheme=Hyprshell' "$c/kdeglobals" || fail "KDE's colours weren't written"
    grep -q 'SingleClick=false' "$c/kdeglobals" || fail "kdeglobals lost a setting that isn't the shell's"
    grep -q 'Theme=Papirus' "$c/kdeglobals" || fail "kdeglobals lost the icon theme"
    grep -q 'widgetStyle=kvantum' "$c/kdeglobals" || fail "Kvantum isn't the widget style"
    grep -q 'theme=Hyprshell' "$c/Kvantum/kvantum.kvconfig" || fail "Kvantum isn't wearing the theme"
    python3 -c 'import sys, xml.dom.minidom as m; m.parse(sys.argv[1])' "$c/Kvantum/Hyprshell/Hyprshell.svg" 2>/dev/null \
        || fail "the Kvantum SVG doesn't parse"
    grep -q '<const>rgb</const>' "$c/fontconfig/conf.d/99-hyprshell-text.conf" || fail "no fontconfig snippet"
    # Dark: kitty, the browser and KDE follow.
    set_theme theme '"dark"'
    wait_for 5 grep -q 'colors-dark.conf' "$c/kitty/hyprshell-colors.conf" || fail "kitty wasn't switched to dark"
    wait_for 3 grep -q 'color-scheme: dark' "$c/hyprshell/firefox-colors.css" || fail "the browser's colours didn't go dark"
    # Off again: Kvantum is no longer the widget style, the rest stays.
    set_theme kvantumTheme false
    wait_for 5 sh -c '! grep -q widgetStyle=kvantum "$1"' sh "$c/kdeglobals" || fail "Kvantum stayed the widget style after it was turned off"
    grep -q 'SingleClick=false' "$c/kdeglobals" || fail "kdeglobals lost a setting on the way back"
}
