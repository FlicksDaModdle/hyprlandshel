#!/bin/sh
# A checksum of the shell binary greeter/install.sh copies into
# /usr/share/hyprshell-greeter. install.sh keeps it there as .source, and the
# shell's install.sh compares the two to say when the installed login screen
# is older than this checkout's build.
REPO=$(cd "$(dirname "$0")/.." && pwd)
f="$REPO/rshell/target/release/hyprshell-rs"
[ -f "$f" ] || exit 1
cksum < "$f" | cut -d' ' -f1
