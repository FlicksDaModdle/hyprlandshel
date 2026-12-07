# The browser's own WPE WebKit build

WPE WebKit 2.54.4, built for this machine (Ryzen 9 8945HS, `-march=znver4 -O3`, ThinLTO) with
profile-guided optimisation trained on Speedometer 3.1 and test pages. Same source as the system
package; no source changes. Measured 2026-12-07, off-screen, same browser build, 4 rounds each:
Speedometer 3.1 averaged **18.5** against **15.9** for the system engine (+16%).

It installs into `~/.local/opt/wpe-hs`. The browser looks there first (its run path is
`$ORIGIN/../opt/wpe-hs/lib`, set in `build.rs`) and uses the system engine when it is not there.
To run with the system engine anyway: `LD_LIBRARY_PATH=/usr/lib hyprshell-browser-wpe`.
To go back for good: `rm -r ~/.local/opt/wpe-hs`.

**Security:** this build does not update with the system. When Arch/CachyOS ships a new wpewebkit
(often for security fixes), rebuild from that version, or remove the build.

## Rebuilding (hours; keep the laptop on mains)

```sh
W=~/.local/src/wpe-build; V=2.54.4
mkdir -p $W/download && cd $W/download
curl -O https://wpewebkit.org/releases/wpewebkit-$V.tar.xz
curl -O https://wpewebkit.org/releases/wpewebkit-$V.tar.xz.sums   # compare the sha256
mkdir -p $W/src && tar -xf wpewebkit-$V.tar.xz -C $W/src --strip-components=1
cp configure.sh $W/

# 1. A build that records how it runs.
$W/configure.sh build-gen "-fprofile-generate=$W/profiles"
nice ninja -C $W/build-gen -j4 && ninja -C $W/build-gen install

# 2. Train: run the browser on Speedometer and ordinary pages with
#    LLVM_PROFILE_FILE="$W/profiles/wpe-%m-%p.profraw" WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
#    (local pages only), and let the browser end normally so the web processes write their files
#    (killing them loses the data; the %c continuous mode wrote files llvm-profdata could not read).
llvm-profdata merge -o $W/merged.profdata $W/profiles/*.profraw

# 3. The build that uses it.
$W/configure.sh build-use "-fprofile-use=$W/merged.profdata -Wno-profile-instr-unprofiled -Wno-profile-instr-out-of-date -Wno-backend-plugin"
nice ninja -C $W/build-use -j4 && ninja -C $W/build-use install/strip
```

Eight jobs held the CPU at 88 °C under the Quiet fan profile; four is gentler.
