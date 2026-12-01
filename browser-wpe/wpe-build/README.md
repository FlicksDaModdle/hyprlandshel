# A WPE WebKit with video calls (and, later, DRM)

Arch's `wpewebkit` is built without WebRTC and without encrypted media, so a page has no
`RTCPeerConnection` and no `requestMediaKeySystemAccess`. This is Arch's recipe with
WebRTC turned on (GStreamer's WebRTC, libnice for connections).

    # once: what the build needs and Arch's package doesn't list for runtime
    sudo pacman -S --needed gperf ruby unifdef

    cd browser-wpe/wpe-build
    ./build.sh            # downloads the source, checks it, builds (an hour or more)
    sudo pacman -U ~/.cache/hyprshell/wpe-build/out/wpewebkit-2.54.3-1.2-*.pkg.tar.zst

The package replaces `wpewebkit`; restart the browser afterwards. Pacman will want to upgrade
it back when Arch releases a new version: add `wpewebkit` to `IgnorePkg` in /etc/pacman.conf
while you use this one, and rebuild when you want to move up.
