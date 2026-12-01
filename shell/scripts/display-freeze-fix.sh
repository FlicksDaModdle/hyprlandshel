#!/bin/bash
# The screen that freezes at the login screen or just after it, with the cursor stuck in the middle.
#
# Seen on this laptop after the system update of 2026-11-30 (linux-cachyos 7.3.5-1 -> 7.3.6-3, NVIDIA
# 620.70.06 -> 620.73.04, Hyprland 0.57.2-1 -> -2): every boot before it is clean; every boot after it logs
# `nvidia-drm ... Flip event timeout on head 0` and an `amdgpu` warning from `mod_power_set_psr_event` (the
# laptop panel's self-refresh), and the display stops presenting frames.
#
#   sudo ./display-freeze-fix.sh --check       what is installed, and which old packages are still cached
#   sudo ./display-freeze-fix.sh --downgrade   put the 7.3.5-1 kernel and NVIDIA 620.70.06 back from the pacman
#                                              cache, hold them there (IgnorePkg), and rebuild the boot menu
#   sudo ./display-freeze-fix.sh --upgrade     lift the hold again (then `pacman -Syu` as usual)
#   sudo ./display-freeze-fix.sh --no-psr      switch the laptop panel's self-refresh (PSR and Panel Replay) off
#                                              for good: amdgpu.dcdebugmask=0x410 on the kernel command line
#   sudo ./display-freeze-fix.sh --now         switch it off on the running system too, and wake the panel
#                                              (until the next boot; no reboot needed)
#   sudo ./display-freeze-fix.sh --psr         put self-refresh back
#
# Nothing is deleted. Each change keeps the file as it was (.before-display-fix) and says what it did.
# After --downgrade or --no-psr, reboot.
set -euo pipefail

CACHE=/var/cache/pacman/pkg
ARCH=x86_64_v4
# name-version, the set that was installed before the update.
OLD=(
    linux-cachyos-7.3.5-1
    linux-cachyos-headers-7.3.5-1
    linux-cachyos-nvidia-open-7.3.5-1
    nvidia-utils-620.70.06-2
    lib32-nvidia-utils-620.70.06-1
    opencl-nvidia-620.70.06-2
    lib32-opencl-nvidia-620.70.06-1
    nvidia-settings-620.70.06-1
    libxnvctrl-620.70.06-1
    # The LTS kernel's NVIDIA module needs nvidia-utils at exactly its own version, so it goes back too.
    linux-cachyos-lts-6.18.60-2
    linux-cachyos-lts-headers-6.18.60-2
    linux-cachyos-lts-nvidia-open-6.18.60-2
)
HOLD="linux-cachyos linux-cachyos-headers linux-cachyos-nvidia-open linux-cachyos-lts linux-cachyos-lts-headers linux-cachyos-lts-nvidia-open nvidia-utils lib32-nvidia-utils opencl-nvidia lib32-opencl-nvidia nvidia-settings libxnvctrl"
MARK="# hyprshell display-freeze-fix"
LIMINE=/etc/default/limine
# DC_DISABLE_PSR (0x10) and DC_DISABLE_REPLAY (0x400): newer kernels can use Panel Replay instead of PSR.
PSR="amdgpu.dcdebugmask=0x410"

say() { printf '  %s\n' "$*"; }
die() { printf 'display-freeze-fix.sh: %s\n' "$*" >&2; exit 1; }
[ "$(id -u)" -eq 0 ] || die "run it with sudo"

files() { for p in "${OLD[@]}"; do echo "$CACHE/$p-$ARCH.pkg.tar.zst"; done; }

rebuild_boot() {
    if command -v limine-update >/dev/null 2>&1; then
        if limine-update; then say "boot menu rebuilt (limine-update)"; else say "limine-update failed (its words are above)"; fi
    else
        say "no limine-update: rebuild your boot menu the way you usually do"
    fi
}

case ${1:-} in
    --check)
        say "kernel running: $(uname -r)"
        say "installed: $(pacman -Q linux-cachyos linux-cachyos-nvidia-open nvidia-utils 2>/dev/null | tr '\n' ' ')"
        missing=0
        while read -r f; do [ -f "$f" ] || { say "not in the cache: ${f##*/}"; missing=1; }; done < <(files)
        [ "$missing" = 0 ] && say "all ${#OLD[@]} old packages are in $CACHE"
        grep -q "$MARK" /etc/pacman.conf 2>/dev/null && say "held at the old versions (IgnorePkg)" || say "not held: pacman -Syu will bring the new ones back"
        grep -q "^[^#]*dcdebugmask" "$LIMINE" 2>/dev/null && say "boot options: self-refresh off ($LIMINE)" || say "boot options: self-refresh on (default)"
        say "this boot: amdgpu.dcdebugmask=$(cat /sys/module/amdgpu/parameters/dcdebugmask 2>/dev/null) (1040 = off)"
        grep -o 'amdgpu.dcdebugmask=[^ ]*' /proc/cmdline >/dev/null && say "kernel command line: $(grep -o 'amdgpu.dcdebugmask=[^ ]*' /proc/cmdline)" || say "kernel command line: no amdgpu.dcdebugmask"
        for f in /sys/kernel/debug/dri/*/eDP-*/psr_state; do [ -r "$f" ] && say "${f#/sys/kernel/debug/dri/}: $(cat "$f")"; done
        ;;
    --downgrade)
        while read -r f; do [ -f "$f" ] || die "missing from the cache: ${f##*/} (nothing was changed)"; done < <(files)
        say "reinstalling: ${OLD[*]}"
        pacman -U --noconfirm $(files)
        if ! grep -q "$MARK" /etc/pacman.conf; then
            cp -p /etc/pacman.conf /etc/pacman.conf.before-display-fix
            # Under [options], so it applies: a line after the first [options] header.
            awk -v hold="IgnorePkg = $HOLD $MARK" '{ print } /^\[options\]/ && !done { print hold; done = 1 }' /etc/pacman.conf > /etc/pacman.conf.new
            chmod --reference=/etc/pacman.conf /etc/pacman.conf.new
            mv -f /etc/pacman.conf.new /etc/pacman.conf
            say "held at these versions (/etc/pacman.conf; the old file is pacman.conf.before-display-fix)"
        fi
        rebuild_boot
        say "Reboot. To go back to updating: sudo $0 --upgrade"
        ;;
    --upgrade)
        if grep -q "$MARK" /etc/pacman.conf; then
            grep -v "$MARK" /etc/pacman.conf > /etc/pacman.conf.new
            chmod --reference=/etc/pacman.conf /etc/pacman.conf.new
            mv -f /etc/pacman.conf.new /etc/pacman.conf
            say "no longer held: pacman -Syu updates them again"
        else
            say "wasn't held"
        fi
        ;;
    --no-psr)
        [ -f "$LIMINE" ] || die "no $LIMINE (boot options are somewhere else here)"
        # The file as it was before this script first touched it is kept, not replaced by a later one.
        [ -f "$LIMINE.before-display-fix" ] || cp -p "$LIMINE" "$LIMINE.before-display-fix"
        # limine-entry-tool reads each line as it is: no comment may follow the value (it would end up on the
        # kernel command line). The marker is a line of its own, before it. Any earlier try is replaced.
        grep -v -e "$MARK" -e "dcdebugmask" "$LIMINE" > "$LIMINE.new" || true
        printf '%s\nKERNEL_CMDLINE[default]+=" %s"\n' "$MARK" "$PSR" >> "$LIMINE.new"
        chmod --reference="$LIMINE" "$LIMINE.new"
        mv -f "$LIMINE.new" "$LIMINE"
        say "$LIMINE now ends with:"; tail -2 "$LIMINE" | sed 's/^/      /'
        rebuild_boot
        if grep -rqs -- "$PSR" /boot/limine.conf /boot/limine/limine.conf /boot/EFI/limine/limine.conf 2>/dev/null; then
            say "the boot menu has it:"; grep -rhs -- "$PSR" /boot/limine.conf /boot/limine/limine.conf /boot/EFI/limine/limine.conf | head -2 | cut -c1-160 | sed 's/^/      /'
        else
            say "WARNING: $PSR is not in the boot menu (looked in /boot/limine.conf): tell Claude"
        fi
        say "Reboot. After it, sudo $0 --check should say 1040. To undo: sudo $0 --psr"
        ;;
    --now)
        n=0
        for f in /sys/kernel/debug/dri/*/eDP-*/disallow_edp_enter_psr; do
            [ -w "$f" ] || continue
            echo 1 > "$f" && n=$((n + 1)) && say "${f#/sys/kernel/debug/dri/}: 1"
        done
        [ "$n" -gt 0 ] || say "this kernel has no disallow_edp_enter_psr switch: only the boot option (--no-psr) can do it"
        for f in /sys/kernel/debug/dri/*/eDP-*/psr_state; do [ -r "$f" ] && say "${f#/sys/kernel/debug/dri/}: $(cat "$f")"; done
        say "the panel wakes at its next mode change: Hyprland's screen is re-sent when you run this as yourself:"
        say "  hyprctl dispatch dpms off eDP-2; sleep 1; hyprctl dispatch dpms on eDP-2"
        ;;
    --psr)
        [ -f "$LIMINE" ] && grep -q -e "$MARK" -e "dcdebugmask" "$LIMINE" || { say "self-refresh was never switched off here"; exit 0; }
        grep -v -e "$MARK" -e "dcdebugmask" "$LIMINE" > "$LIMINE.new" || true
        chmod --reference="$LIMINE" "$LIMINE.new"
        mv -f "$LIMINE.new" "$LIMINE"
        say "self-refresh is back on at the next boot"
        rebuild_boot
        ;;
    *)
        sed -n 2,24p "$0" | sed 's/^# \{0,1\}//'
        exit 1
        ;;
esac
