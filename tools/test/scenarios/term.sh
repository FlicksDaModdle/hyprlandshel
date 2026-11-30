# The terminal (term/): the wheel goes to a program that asked for the mouse
# (a full-screen one such as Claude Code, vim or less), as buttons 4 and 5.
TT_TESTS=(test_term_wheel_reaches_program)

test_term_wheel_reaches_program() {
    cd "$HOME"
    : > "$HOME/.zshrc"
    # What a full-screen program does: ask for the mouse, then read what comes.
    cat > "$HOME/m.sh" <<'SH'
printf '\033[?1000h\033[?1006h'
stty raw -echo
cat > "$HOME/wheel.txt"
SH
    tt_spawn "$REPO/term/build/hyprshell-term" > "$TT_LOGS/term.log" 2>&1 < /dev/null
    sleep 4
    keys "sh m.sh" enter
    sleep 1
    tt-ptr 700 400 move >/dev/null 2>&1; sleep 0.3
    tt-ptr 700 400 up >/dev/null 2>&1; sleep 0.3
    tt-ptr 700 400 up >/dev/null 2>&1; sleep 0.3
    tt-ptr 700 400 down >/dev/null 2>&1; tt-ptr 700 400 down >/dev/null 2>&1; sleep 0.8
    grep -q '\[<64;' "$HOME/wheel.txt" || fail "the wheel up wasn't sent to the program as button 4 (got: $(cat -v "$HOME/wheel.txt" 2>/dev/null))"
    grep -q '\[<65;' "$HOME/wheel.txt" || fail "the wheel down wasn't sent to the program as button 5"
}
