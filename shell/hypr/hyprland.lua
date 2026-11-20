-- Hyprland config for the "Hyprshell" desktop (Lua config, Hyprland 0.55+).
-- Place at ~/.config/hypr/hyprland.lua
--
-- This is the base compositor config the Quickshell shell (../quickshell/)
-- runs on top of. It intentionally stays out of the shell's way: the bar,
-- dock, launcher, panels, overview, OSD and lock screen are all drawn by
-- Quickshell as layer-shell surfaces, not by Hyprland itself.

------------------
---- MONITORS ----
------------------

hl.monitor({
    output   = "",
    mode     = "preferred",
    position = "auto",
    scale    = "auto",
})

---------------------
---- MY PROGRAMS ----
---------------------
-- Edit these to match what's actually installed. Quickshell's dock reads
-- the same set from quickshell/config/Apps.qml — keep the two in sync.

-- The shell's own terminal, found the way the file manager is (see
-- `filesApp` further down for why a bare name is not enough). Whatever
-- you had before is the fallback, so removing hyprshell-term does not
-- leave you without a terminal.
local terminal = 'command -v hyprshell-term >/dev/null 2>&1 && exec hyprshell-term "$@"; '
    .. 'for d in "$HOME/.local/bin" /usr/local/bin /usr/bin; do '
    .. '[ -x "$d/hyprshell-term" ] && exec "$d/hyprshell-term" "$@"; done; '
    .. 'for t in kitty foot alacritty wezterm xterm; do '
    .. 'command -v "$t" >/dev/null 2>&1 && exec "$t" "$@"; done; '
    .. 'notify-send "Terminal" "no terminal is installed" 2>/dev/null'

local fileManager = "nautilus"
local browser     = "firefox"

-- Shell shortcuts write a line to a file the shell is reading.
--
-- That is the fourth mechanism tried here, and the first with nothing in it
-- that can fail to find anything:
--
--   global shortcuts     need a Quickshell built with
--                        hyprland-global-shortcuts-v1. This one is not, so
--                        nothing registered and every bind was a silent
--                        no-op.
--
--   qs ipc call          has to find the running shell first. Naming the
--                        config makes it hash the config file path, read
--                        $XDG_RUNTIME_DIR/quickshell/by-path/<hash> and
--                        filter what it finds by display connection. On this
--                        machine that came back "No running instances for
--                        ~/.config/quickshell/hyprshell/shell.qml" while
--                        `qs list --all` printed the instance, its pid and
--                        that exact config path.
--
--   by pid, by id        the same call addressed differently — the route
--                        DankMaterialShell's helper takes. No better here.
--
-- So the shortcuts stop trying to find the shell. The shell opens
-- $XDG_RUNTIME_DIR/hyprshell.cmd and reads it (services/Commands.qml); a
-- shortcut appends one line to it. There is no binary to locate, no socket,
-- no protocol, no instance lookup and no agreement needed about how the
-- shell was started — only that both ends see the same $XDG_RUNTIME_DIR,
-- which these binds had already proven, because their own log has been
-- landing in it the whole time.
--
-- Nothing may *start* with "[", which Hyprland reads as an exec rule.
--
-- Tracing: Hyprland sends a spawned command's output to /dev/null, so a
-- failing shortcut is otherwise silent. Each one appends what it asked for
-- and whether the shell's watcher was alive to $XDG_RUNTIME_DIR/
-- hyprshell-bind.log, and writes down what it could see when it was not.
-- `hyprshellctl trace` prints it. Set this to false to stop.
local traceBinds = true
local bindLog = '"$XDG_RUNTIME_DIR/hyprshell-bind.log"'

local function shell(fn, arg)
    local call = fn .. (arg and (" " .. arg) or "")

    local head = [[f="${XDG_RUNTIME_DIR:-/tmp}/hyprshell.cmd"; ]]
    local write = "echo '" .. call .. "' >> \"$f\""

    if not traceBinds then
        return head .. write .. " 2>/dev/null"
    end

    -- The watcher writes its pid into hyprshell.cmd.status when the shell
    -- starts, so "did anything hear that" is answerable without waiting for
    -- a reply that a one-way channel cannot give.
    local alive = [[w=$(sed -n 's/^watcher //p' "$f.status" 2>/dev/null); ]]
        .. [[if [ -n "$w" ] && kill -0 "$w" 2>/dev/null; then s=0; else s=1; fi; ]]

    local facts = '{ echo "  no watcher — the shell is not reading '
        .. 'commands"; if [ -f "$f.status" ]; then sed "s/^/    /" '
        .. '"$f.status"; else echo "    (no status file: no shell has '
        .. 'started a watcher since boot)"; fi; '
        .. [[echo "  qs running: $(pgrep -x qs | tr '\n' ' ')"; } >>]]
        .. bindLog .. " 2>&1"

    return head .. write .. " 2>>" .. bindLog .. "; " .. alive
        .. 'printf "%s %s -> %s\\n" "$(date +%T)" ' .. "'" .. call .. "' "
        .. '"$s" >>' .. bindLog .. '; test "$s" = 0 || ' .. facts
end

-------------------------------
---- ENVIRONMENT VARIABLES ----
-------------------------------

-- The pointer's theme and size, as Settings → Appearance last set them
-- (the shell writes them to session.env). Every app that draws its own
-- pointer — XWayland apps, and Qt for shapes it doesn't hand to Hyprland —
-- reads XCURSOR_SIZE, so when this said 24 and the shell's setting said
-- something else, the pointer changed size as it moved across a window.
-- Read here so the very first pointer of the session is already right.
do
    local cursor = { XCURSOR_THEME = nil, XCURSOR_SIZE = "24",
                     HYPRCURSOR_THEME = nil, HYPRCURSOR_SIZE = "24" }
    local state = os.getenv("XDG_STATE_HOME")
    if not state or state == "" then state = (os.getenv("HOME") or "") .. "/.local/state" end
    local f = io.open(state .. "/hyprshell/session.env", "r")
    if f then
        local text = f:read("*a") or ""
        f:close()
        for k, v in text:gmatch('([%u_]+)="?([^"%s]+)"?') do
            if cursor[k] ~= nil or k:match("CURSOR_THEME$") then cursor[k] = v end
        end
    end
    for k, v in pairs(cursor) do
        if v then hl.env(k, v) end
    end
end
-- How windows behave, as Settings → Hyprland → Window behaviour last set
-- it (the shell writes it to window-mode and reloads): "tiling", the
-- default, "windows" — Windows 11's way: windows float, open centred
-- and snap with Super and the arrows — or "macos": windows float and open
-- centred too, Super is Command (Super+C copies, Super+Q quits an app, and
-- so on) and Ctrl+number picks the workspace.
local window_mode = "tiling"
do
    local state = os.getenv("XDG_STATE_HOME")
    if not state or state == "" then state = (os.getenv("HOME") or "") .. "/.local/state" end
    local f = io.open(state .. "/hyprshell/window-mode", "r")
    if f then
        local m = (f:read("*l") or ""):gsub("%s", "")
        f:close()
        if m == "windows" or m == "macos" then window_mode = m end
    end
end

-- How ordinary (SDR) apps' colours are decoded when a display is in HDR:
-- Settings → Display → HDR calibration → Shadows (the shell writes it to
-- sdr-curve). Hyprland's default is the piecewise sRGB curve, which lifts
-- every dark tone: blacks go grey and contrast goes flat, the usual
-- "HDR looks washed out". Gamma 2.2 is what SDR content is made on and
-- what SDR mode shows, and "force" applies it to apps that tag their
-- colours as sRGB too (Firefox, Chromium, mpv). This is Hyprland's global
-- setting, read when the config loads; a monitor's own sdr_eotf doesn't
-- reach apps.
do
    local curve = "gamma22force"
    local state = os.getenv("XDG_STATE_HOME")
    if not state or state == "" then state = (os.getenv("HOME") or "") .. "/.local/state" end
    local f = io.open(state .. "/hyprshell/sdr-curve", "r")
    if f then
        local c = (f:read("*l") or ""):gsub("%s", "")
        f:close()
        if c == "gamma22force" or c == "gamma22" or c == "srgb" or c == "default" then curve = c end
    end
    pcall(hl.config, { render = { cm_sdr_eotf = curve } })
end

-- The main display, as Settings → Display last chose it (the shell writes
-- it to main-display): workspace 1 lives there, so the desktop you log in
-- to is on it. Nothing chosen leaves Hyprland's own order.
do
    local state = os.getenv("XDG_STATE_HOME")
    if not state or state == "" then state = (os.getenv("HOME") or "") .. "/.local/state" end
    local f = io.open(state .. "/hyprshell/main-display", "r")
    if f then
        -- An output name ("DP-1"), or the monitor itself ("desc:Dell Inc.
        -- DELL U2720Q 1A2B3C"), which follows it from port to port.
        local main = (f:read("*l") or ""):gsub("^%s+", ""):gsub("%s+$", "")
        f:close()
        local ok = main:match("^[%w_.:-]+$")
            or (main:match("^desc:[%w%s_.,:()/+-]+$") and #main < 200)
        if ok then
            pcall(hl.workspace_rule, { workspace = "1", monitor = main, default = true })
        end
    end
end

-- Qt apps pick up the Wayland backend and drop their own window decorations,
-- so client windows match the shell's own chrome instead of doubling it.
hl.env("QT_QPA_PLATFORM", "wayland;xcb")
hl.env("QT_WAYLAND_DISABLE_WINDOWDECORATION", "1")

-- Which terminal everything else on the desktop should open.
--
-- $TERMINAL is the oldest of the several answers to that question and
-- still the most widely read: i3-sensible-terminal, xdg-terminal-exec's
-- fallback, ranger, lf, nnn and a long tail of scripts all check it
-- first. The freedesktop way is ~/.config/xdg-terminals.list, which
-- term/install.sh writes; this is the half that costs one line and
-- reaches everything started from this session.
hl.env("TERMINAL", "hyprshell-term")
hl.env("TERMCMD", "hyprshell-term")

-------------------
---- AUTOSTART ----
-------------------

-- Starting the shell.
--
-- Two paths, because one is not enough:
--
--   login   the body of this file runs during the very first config parse,
--           which Hyprland does in initManagers(STAGE_PRIORITY) — before
--           initServer has created the Wayland socket. hl.exec_cmd forks
--           right then (it is not deferred the way exec-once was), so the
--           child has no display to connect to and the shell dies on the
--           spot. The login launch therefore lives in the hyprland.start
--           hook, which fires on the first rendered frame.
--
--   reload  hyprland.start fires once per compositor run, so the hook alone
--           can never bring the shell back after `hyprctl reload`. That is
--           the body's job — but only on a reload, and the body has to tell
--           the two apart by itself.
--
-- It tells them apart by WAYLAND_DISPLAY. Hyprland sets that in every
-- process it spawns, from the socket name it has at the time: empty during
-- the first parse, because the socket does not exist yet, and the real name
-- on every reload after. So an empty one *is* "too early to launch
-- anything", which is the exact condition that made the login launch fail.
--
-- This used to be a marker file the start hook dropped. It worked, but only
-- from the next login: a session whose hook had already run under an older
-- config had no marker, so reload-restart stayed dead until you logged out.
-- Nothing is remembered now, so there is nothing to be stale.
--
-- The pgrep guard makes both paths safe: with the shell already running,
-- either is a no-op rather than a second instance.
--
-- QT_QPA_PLATFORM is forced on the launch rather than left to hl.env above,
-- because a login shell that pins it (plenty of setups pin it to "xcb" for
-- legacy Qt apps) wins over the session env, and the shell comes up on X11.
-- On X11 there is no wlr-layer-shell, so every WlrLayershell attached
-- property fails to build, every surface holding one is "not ready", and
-- the bar, dock, wallpaper and panel layer are never created. Setting it
-- here leaves every other Qt app on the session default.
--
-- Nothing here is wrapped in `sh -c`: Hyprland already runs exec commands
-- through /bin/sh. They just must not *start* with "[", which Hyprland
-- would read as an exec rule.
-- Memory. Two things the shell's process does not need to carry:
--
--   NVIDIA's EGL driver. On a hybrid laptop (an AMD or Intel GPU driving
--   the screen, an NVIDIA one beside it) glvnd can hand Quickshell the
--   NVIDIA driver, whose libraries are well over a hundred megabytes of
--   the process and keep the discrete GPU awake. Mesa's is used instead,
--   but only where Mesa has a GPU to drive: with the MUX set to the
--   NVIDIA GPU alone there is none, and nothing is changed.
--
--   glibc's per-thread arenas, one per thread up to eight per core, each
--   holding on to what it once used. Two are plenty for a shell.
local JEMALLOC_CONF = "background_thread:true,narenas:4,dirty_decay_ms:1000,muzzy_decay_ms:0"
local function shell_env()
    -- (glibc's trim and mmap thresholds were tried here, and made the shell
    -- grow, 445 MB to 575 MB in minutes, where it had been 285 without.)
    -- Quickshell allocates with jemalloc, which by default keeps freed
    -- memory for ten seconds in each of up to 4 arenas per CPU thread:
    -- here a few arenas, handed back after a second by a background thread.
    local env = "MALLOC_ARENA_MAX=2 MALLOC_CONF=" .. JEMALLOC_CONF
    local mesa = "/usr/share/glvnd/egl_vendor.d/50_mesa.json"
    local f = io.open(mesa, "r")
    if not f then return env end
    f:close()
    local has_nvidia, has_mesa_gpu, has_amd = false, false, false
    for n = 128, 135 do
        local u = io.open("/sys/class/drm/renderD" .. n .. "/device/uevent", "r")
        if u then
            local text = u:read("*a") or ""
            u:close()
            local driver = text:match("DRIVER=([%w_]+)")
            if driver == "nvidia" then has_nvidia = true
            elseif driver == "amdgpu" then has_mesa_gpu, has_amd = true, true
            elseif driver == "i915" or driver == "xe" or driver == "radeon" then has_mesa_gpu = true end
        end
    end
    -- Wherever Mesa has a GPU to drive — whether or not NVIDIA's is there
    -- too: with it switched off (no render node), glvnd still tries NVIDIA's
    -- vendor first (10_ before 50_), loading some 40 MB of its libraries to
    -- find no GPU. Only an NVIDIA-only machine is left to its driver.
    if has_mesa_gpu then
        env = env .. " __EGL_VENDOR_LIBRARY_FILENAMES=" .. mesa .. " __GLX_VENDOR_LIBRARY_NAME=mesa"
        -- Vulkan and video decoding too (the lock screen's live wallpaper):
        -- Mesa's driver for the integrated GPU and VA-API, not NVIDIA's ICD
        -- or CUDA, each of which loads its own libraries into the process.
        for _, icd in ipairs({ "/usr/share/vulkan/icd.d/radeon_icd.x86_64.json",
                                "/usr/share/vulkan/icd.d/intel_icd.x86_64.json" }) do
            local v = io.open(icd, "r")
            if v then
                v:close()
                env = env .. " VK_DRIVER_FILES=" .. icd .. " VK_ICD_FILENAMES=" .. icd
                break
            end
        end
        env = env .. " QT_FFMPEG_DECODING_HW_DEVICE_TYPES=vaapi"
        -- AMD: shaders compiled by Mesa's own compiler (ACO), not LLVM, the
        -- biggest library the shell would otherwise page in.
        if has_amd then env = env .. " AMD_DEBUG=useaco" end
    end
    return env
end

local launch = "pgrep -x qs >/dev/null 2>&1 || "
    -- QT_LOGGING_RULES: Hyprland hangs up after answering each request on
    -- its socket, and Quickshell logs every hang-up as a warning; the shell
    -- asks it something on every window event (services/HyprIpc.qml).
    .. "exec env " .. shell_env() .. " QT_QPA_PLATFORM=wayland QT_LOGGING_RULES='quickshell.io.socket.warning=false' "
    -- Through start-shell.sh where it's installed: it falls back to the
    -- last version that loaded if this one doesn't, and says why.
    .. [[sh -c 'f="${XDG_DATA_HOME:-$HOME/.local/share}/hyprshell/start-shell.sh"; [ -f "$f" ] && exec sh "$f"; exec qs -c hyprshell']]

-- Reload only: WAYLAND_DISPLAY is empty on the first parse, so this does
-- nothing then and the hook below does the real work.
hl.exec_cmd('test -n "$WAYLAND_DISPLAY" && { ' .. launch .. "; }")

-- Hand the session's environment to D-Bus and systemd.
--
-- Anything started *by the bus* rather than by the compositor inherits the
-- bus daemon's environment, which was set before this session existed: no
-- WAYLAND_DISPLAY, no XDG_CURRENT_DESKTOP. A Qt or GTK program activated
-- that way cannot find a display at all and dies during startup, and what
-- the caller sees is an activation that failed for no stated reason. The
-- file manager answering "show in file manager" and the file-dialog portal
-- are both started exactly that way, so both need this.
--
-- XDG_CURRENT_DESKTOP is in the list for a second reason: xdg-desktop-portal
-- matches it against each backend's UseIn= line, and with it unset every
-- backend is skipped.
local shareEnv = "dbus-update-activation-environment --systemd "
    .. "WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE "
    .. "HYPRLAND_INSTANCE_SIGNATURE XDG_SESSION_DESKTOP "
    -- and the pointer, so apps started at login (xdg autostart, portals)
    -- draw it at the same size as everything else.
    .. "XCURSOR_THEME XCURSOR_SIZE HYPRCURSOR_THEME HYPRCURSOR_SIZE 2>/dev/null"

hl.on("hyprland.start", function()
    -- Before the shell, and before anything that might ask the bus for a
    -- program: an activation that happens first gets the old environment.
    hl.exec_cmd(shareEnv)
    hl.exec_cmd(launch)
    -- Idle (lock, screen off, sleep) is the shell's own, through
    -- hyprshell-daemon. hypridle only runs where its file still has
    -- listeners: your own, or the shell's on a machine without the daemon.
    hl.exec_cmd([[pgrep -x hypridle >/dev/null 2>&1 || { grep -qs listener "$HOME/.config/hypr/hypridle.conf" && exec hypridle; }]])
    -- The keyring, where Mail (and the browser, and anything else that
    -- asks the Secret Service) keeps passwords: started if it is installed
    -- and nothing else is answering for it — KeePassXC, a PAM-started
    -- gnome-keyring, KWallet's bridge.
    hl.exec_cmd([[busctl --user status org.freedesktop.secrets >/dev/null 2>&1 || { command -v gnome-keyring-daemon >/dev/null 2>&1 && exec gnome-keyring-daemon --start --components=secrets; }]])
    -- After a login with your face, its password (sealed with the TPM, from
    -- Settings → Login screen → Keyring) opens it — here, at once, before
    -- Mail and the rest ask for it and put up an unlock window. Nothing
    -- happens when none is kept. The shell tries again as it starts.
    hl.exec_cmd([[f="$HOME/.config/quickshell/hyprshell/scripts/face-keyring.sh"; [ -s "${XDG_DATA_HOME:-$HOME/.local/share}/hyprshell/keyring.cred" ] && [ -f "$f" ] && exec bash "$f" --unlock >/dev/null 2>&1]])
    -- The programs set to start at login (~/.config/autostart and
    -- /etc/xdg/autostart — the list the task manager's Startup apps view
    -- edits). Desktops like GNOME and KDE run these themselves; Hyprland
    -- does not, so without this every one of them is silently ignored.
    -- systemd's generator turns each entry into a unit and honours
    -- Hidden=, OnlyShowIn= and NotShowIn= against XDG_CURRENT_DESKTOP,
    -- which is why it has to come after shareEnv.
    hl.exec_cmd("sleep 1; systemctl --user start xdg-desktop-autostart.target")
end)

-----------------------
---- LOOK AND FEEL ----
-----------------------
-- Gaps/rounding/border here style Hyprland's own client windows (real
-- terminals, browsers, etc.) — kept close to the shell's design tokens
-- (14px family rounding, hairline borders, restrained shadow) so real
-- windows read as part of the same system as the shell chrome.

hl.config({
    general = {
        gaps_in  = 4,
        gaps_out = 8,

        border_size = 1,

        col = {
            active_border   = "rgba(ec3013ee)",
            inactive_border = "rgba(32302eaa)",
        },

        resize_on_border = true,
        allow_tearing    = false,
        layout           = "dwindle",
    },

    decoration = {
        rounding       = 14,
        rounding_power = 2,

        active_opacity   = 1.0,
        inactive_opacity = 0.97,

        shadow = {
            enabled      = true,
            range        = 12,
            render_power = 2,
            color        = 0x66000000,
        },

        blur = {
            enabled  = true,
            size     = 4,
            passes   = 2,
            vibrancy = 0.16,
        },
    },

    animations = {
        enabled = true,
    },

    dwindle = {
        preserve_split = true,
    },

    misc = {
        force_default_wallpaper = 0,
        disable_hyprland_logo   = true,
        -- The shell paints the desktop ground on the background layer, so
        -- Hyprland never needs to render its own.
        background_color        = "rgb(201e1d)",
        -- Adaptive sync is toggled at runtime by the control center's
        -- "Game mode" tile; 0 is the resting state.
        vrr                     = 0,
    },
})

-- Every animation is a spring: the same physics as the shell's own
-- (quickshell/modules/common/Spring.qml), which re-sends these with
-- Settings → Appearance → Animation applied once it is running. Arrive
-- settles with a touch of give; leave, fade and border are critically
-- damped, so they never swing.
--
-- The spring's third field is `dampening` on Hyprland 0.55, which is this
-- config's minimum. Upstream's own example currently spells it `damping`,
-- so it was renamed at some point; both are tried. Getting it wrong is
-- quiet but not harmless — Hyprland reads nil, rejects the curve, and the
-- animations below fail too with `no such spring` — so each of those
-- falls back to a plain ease-out curve rather than to nothing.
local function spring(name, stiffness, damping)
    if not pcall(hl.curve, name, { type = "spring", mass = 1, stiffness = stiffness, dampening = damping }) then
        pcall(hl.curve, name, { type = "spring", mass = 1, stiffness = stiffness, damping = damping })
    end
end
spring("hsArrive", 223.8, 23.34)   -- 0.42 s swing, damping ratio 0.78
spring("hsLeave",  438.65, 41.89)  -- 0.30 s, critically damped
spring("hsFade",   438.65, 41.89)
spring("hsBorder", 246.74, 31.42)
hl.curve("hsSmooth", { type = "bezier", points = { {0.23, 1}, {0.32, 1} } })

local function animate(leaf, curve, speed, style)
    local spec = { leaf = leaf, enabled = true, speed = speed, style = style, spring = curve }
    if not pcall(hl.animation, spec) then
        spec.spring = nil
        spec.bezier = "hsSmooth"
        pcall(hl.animation, spec)
    end
end
animate("windows",          "hsArrive", 4.5, "popin 86%")
animate("windowsOut",       "hsLeave",  2.6, "popin 90%")
animate("windowsMove",      "hsArrive", 4.5)
animate("workspaces",       "hsArrive", 4,   "slide")
animate("specialWorkspace", "hsArrive", 4,   "slidevert")
animate("fade",             "hsFade",   2.5)
animate("border",           "hsBorder", 5)
animate("layers",           "hsFade",   2.5, "fade")

-- The shell's layer-shell surfaces get real compositor blur-behind here,
-- matched by the namespaces each module sets via WlrLayershell.namespace.
-- Without these rules the panel/sheet tints still read correctly — just
-- flatter, since there's nothing blurred behind them.
--
-- xray: blur the wallpaper, which Hyprland blurs once and keeps, rather
-- than whatever is behind, blurred again whenever that changes. The menus,
-- the launcher and floating Settings are full-screen surfaces that Qt
-- redraws whole on every frame of an animation, so live blur on them means
-- re-blurring the entire screen each frame; but xray over a window shows the
-- desktop through a menu instead of the window under it. The bar and dock
-- are thin strips, cheap to blur live. These are the starting point: the
-- shell sends its own (Settings → Hyprland → "Blur behind the shell"),
-- switching the menus to live while there are windows on screen.
local shell_layers = {
    bar = false, dock = false, panel = true, launcher = true, overview = true,
}
for name, xray in pairs(shell_layers) do
    hl.layer_rule({
        name         = "blur-quickshell-" .. name,
        match        = { namespace = "^quickshell:" .. name .. "$" },
        blur         = true,
        ignore_alpha = 0.15,
        xray         = xray,
    })
end

-- The password prompt: blurred behind its card only. The dimming around it
-- is drawn at 0.3 alpha, under this cut-off; the card never goes below 0.44.
hl.layer_rule({
    name         = "blur-quickshell-polkit",
    match        = { namespace = "^quickshell:polkit$" },
    blur         = true,
    ignore_alpha = 0.38,
})

-- The launcher draws its own opening and closing, out of the dock and
-- back into it; a compositor fade on top of that is a second movement
-- over the first, and the dock flickers at both ends.
pcall(hl.layer_rule, {
    name    = "launcher-no-anim",
    match   = { namespace = "^quickshell:launcher$" },
    no_anim = true,
})

-- The wallpaper layer is the ground itself; blurring it would be blurring
-- nothing, and it must not animate on every reload.
hl.layer_rule({
    name     = "wallpaper-no-anim",
    match    = { namespace = "^quickshell:wallpaper$" },
    animation = "fade",
})

-- A live wallpaper (Settings → Wallpaper) is a video on mpvpaper's own
-- surface, over that ground; it fades in over it
-- rather than sliding. The shell sends this rule itself before starting one,
-- so it holds under a config that does not have it.
hl.layer_rule({
    name      = "wallpaper-live-fade",
    match     = { namespace = "^mpvpaper$" },
    animation = "fade",
})

---------------
---- INPUT ----
-- Power. Let a fullscreen game hand its frames straight to the display
-- rather than through the compositor ("auto": games that ask for it, not
-- every fullscreen window, since some setups flicker with it on for
-- everything). The shell gets out of the way of fullscreen windows for
-- this. (Drawing a frame only when something changed needs no option:
-- Hyprland always does, and no longer knows misc.vfr.)
-- Off: with it on, a fullscreen app whose buffers differ from the desktop's 10-bit format made
-- the display re-sync, and the screen went black for a moment when it went fullscreen.
-- Set 2 to bring it back for games, if that flash is not something your panel does.
hl.config({
    -- Auto-HDR off too: a fullscreen app that declares HDR content (a Chromium-based one, say)
    -- otherwise switches the whole display's colour mode, which re-syncs the panel and makes
    -- Hyprland forget the scale until it is set again.
    render = { direct_scanout = 0, cm_auto_hdr = 0 },
})

---------------
-- Settings → Input writes these live with `hyprctl keyword`; the values
-- here are what the session starts from.

hl.config({
    input = {
        kb_layout    = "us",
        follow_mouse = 1,
        sensitivity  = 0,
        repeat_rate  = 25,
        repeat_delay = 600,

        touchpad = {
            natural_scroll = true,
            tap_to_click   = true,
        },
    },
})

hl.gesture({ fingers = 3, direction = "horizontal", action = "workspace" })

---------------------
---- KEYBINDINGS ----
---------------------

local mainMod = "SUPER"

-- Apps
hl.bind(mainMod .. " + Return", hl.dsp.exec_cmd(terminal))
-- The file manager is its own application, so this launches it directly
-- rather than going through the shell. `fileManager` at the top of this
-- file is the second opinion, on SHIFT.
--
-- Not a bare name: Hyprland's PATH is the session's, not your terminal's,
-- and ~/.local/bin — where files/install.sh puts it by default — is
-- routinely missing from it. A bare name there is a bind that silently does
-- nothing while the same command works when you type it.
local filesApp = 'command -v hyprshell-files >/dev/null 2>&1 && exec hyprshell-files; '
    .. 'for d in "$HOME/.local/bin" /usr/local/bin /usr/bin; do '
    .. '[ -x "$d/hyprshell-files" ] && exec "$d/hyprshell-files"; done; '
    .. 'notify-send "Files" "hyprshell-files is not installed" 2>/dev/null'

hl.bind(mainMod .. " + E",      hl.dsp.exec_cmd(filesApp))
hl.bind(mainMod .. " + SHIFT + E", hl.dsp.exec_cmd(fileManager))
hl.bind(mainMod .. " + B",      hl.dsp.exec_cmd(browser))

-- The task manager, on the key every other desktop puts it on. Found the
-- same way as Files, for the same PATH reason.
local tasksApp = 'command -v hyprshell-tasks >/dev/null 2>&1 && exec hyprshell-tasks; '
    .. 'for d in "$HOME/.local/bin" /usr/local/bin /usr/bin; do '
    .. '[ -x "$d/hyprshell-tasks" ] && exec "$d/hyprshell-tasks"; done; '
    .. 'notify-send "Task Manager" "hyprshell-tasks is not installed (tasks/install.sh)" 2>/dev/null'
hl.bind("CTRL + SHIFT + Escape", hl.dsp.exec_cmd(tasksApp))

-- Window management
hl.bind(mainMod .. " + Q",           hl.dsp.window.close())
hl.bind(mainMod .. " + V",           hl.dsp.window.float({ action = "toggle" }))
-- Native dispatchers rather than `hyprctl dispatch fullscreen 0`: under a
-- Lua config hyprctl evaluates its argument as Lua — it is a wrapper for
-- hl.dispatch(...) — so the old hyprlang wording is a syntax error, and the
-- only sign of it is a line in a log nobody reads.
hl.bind(mainMod .. " + F",
    hl.dsp.window.fullscreen({ mode = "fullscreen", action = "toggle" }))
hl.bind(mainMod .. " + SHIFT + F",
    hl.dsp.window.fullscreen({ mode = "maximized", action = "toggle" }))
hl.bind(mainMod .. " + SHIFT + P",   hl.dsp.window.pin())
hl.bind(mainMod .. " + P",           hl.dsp.window.pseudo())
hl.bind(mainMod .. " + J",           hl.dsp.layout("togglesplit"))
-- Super+R: the same, easier to find: two windows stacked top and bottom go side by side, and back.
hl.bind(mainMod .. " + R",           hl.dsp.layout("togglesplit"))

-- The launcher, on Super by itself.
--
-- A bare modifier cannot be an ordinary bind, so this is a *release* bind on
-- the Super key: it fires when you let the key go. It does not fire at the
-- end of SUPER+C, because Hyprland shadows a release bind whose key took
-- part in a chord (shadowBinds, src/keybinds/Manager.cpp).
--
-- There are two ways to spell this key, and they are the *same physical
-- key*, not alternatives:
--
--   Super_L    the keysym. On current Hyprland this is also in
--              SIDED_MODIFIER_NAMES, so naming it sets the SUPER bit in the
--              mask as well as binding the key.
--   code:133   the keycode — evdev KEY_LEFTMETA (125) plus the 8 that xkb
--              adds. Independent of layout and of keysym naming entirely.
--
-- This used to bind both, on the theory that whichever one worked would win
-- and the shell's duplicate filter would absorb the other. That was wrong,
-- and it is what made the tap unreliable: when both spellings register, one
-- press fires *two* commands, and any time the second arrives more than a
-- moment after the first it toggles the launcher straight back shut. A
-- filter cannot fix that — the right number of binds is one.
--
-- So pick one. "name" is the default because it is what Hyprland documents;
-- if the tap does nothing at all on your keyboard, change this to "code".
-- `hyprshellctl doctor` step 5 prints what Hyprland actually registered.
local superSpelling = "name"   -- "name" | "code"

if superSpelling == "code" then
    hl.bind("SUPER + code:133", hl.dsp.exec_cmd(shell("toggleLauncher")),
        { release = true })
    hl.bind("SUPER + code:134", hl.dsp.exec_cmd(shell("toggleLauncher")),
        { release = true })
else
    hl.bind("SUPER + Super_L", hl.dsp.exec_cmd(shell("toggleLauncher")),
        { release = true })
    hl.bind("SUPER + Super_R", hl.dsp.exec_cmd(shell("toggleLauncher")),
        { release = true })
end

-- Kept until the tap above is confirmed working on your keyboard, so there
-- is always a way to open the launcher. Delete this line once it is.
if window_mode ~= "macos" then
    hl.bind("SUPER + SPACE", hl.dsp.exec_cmd(shell("toggleLauncher")))
end

-- Shell surfaces — routed into Quickshell over its IPC socket.
hl.bind(mainMod .. " + Tab",         hl.dsp.exec_cmd(shell("toggleOverview")))
hl.bind(mainMod .. " + C",           hl.dsp.exec_cmd(shell("toggleControlCenter")))
hl.bind(mainMod .. " + N",           hl.dsp.exec_cmd(shell("toggleNotifications")))
hl.bind(mainMod .. " + SHIFT + N",   hl.dsp.exec_cmd(shell("toggleDnd")))
hl.bind(mainMod .. " + comma",       hl.dsp.exec_cmd(shell("openSettings", "Appearance")))
hl.bind(mainMod .. " + SHIFT + T",   hl.dsp.exec_cmd(shell("toggleTheme")))
hl.bind(mainMod .. " + SHIFT + R",   hl.dsp.exec_cmd(shell("reloadShell")))
hl.bind(mainMod .. " + L",           hl.dsp.exec_cmd(shell("lock")))
hl.bind(mainMod .. " + D",           hl.dsp.exec_cmd(shell("showDesktop")))

-- Screenshots and recording, through the shell (services/Capture.qml):
-- Print opens the capture toolbar. Super+Shift+S freezes the screen and
-- lets you take a rectangle, a window or a whole screen of it, like the
-- Windows Snipping Tool (modules/capture/Snipper.qml). Shift+Print takes
-- the screen at once. Both save to ~/Pictures/Screenshots and copy to the
-- clipboard. Super+Shift+Print starts or stops a screen recording.
hl.bind("Print",                         hl.dsp.exec_cmd(shell("toggleCapture")))
hl.bind(mainMod .. " + SHIFT + S",       hl.dsp.exec_cmd(shell("screenshot", "region")))
hl.bind("SHIFT + Print",                 hl.dsp.exec_cmd(shell("screenshot", "screen")))
hl.bind(mainMod .. " + SHIFT + Print",   hl.dsp.exec_cmd(shell("toggleRecording")))

if window_mode == "windows" then
    -- Windows 11's snapping: Super+Left/Right to a half, then Up/Down to
    -- a quarter; Super+Up maximises, Super+Down restores. The shell works
    -- out each monitor's free area (around the bar and dock) and places
    -- the window (Compositor.snapActive).
    hl.bind(mainMod .. " + left",  hl.dsp.exec_cmd(shell("snapWindow", "left")))
    hl.bind(mainMod .. " + right", hl.dsp.exec_cmd(shell("snapWindow", "right")))
    hl.bind(mainMod .. " + up",    hl.dsp.exec_cmd(shell("snapWindow", "up")))
    hl.bind(mainMod .. " + down",  hl.dsp.exec_cmd(shell("snapWindow", "down")))
    -- Super+Z: the snap layouts, at the window's top-right, as on Windows.
    hl.bind(mainMod .. " + Z",     hl.dsp.exec_cmd(shell("snapLayouts")))
else
    -- Focus movement
    hl.bind(mainMod .. " + left",  hl.dsp.focus({ direction = "left" }))
    hl.bind(mainMod .. " + right", hl.dsp.focus({ direction = "right" }))
    hl.bind(mainMod .. " + up",    hl.dsp.focus({ direction = "up" }))
    hl.bind(mainMod .. " + down",  hl.dsp.focus({ direction = "down" }))
end

-- Workspaces 1-10, and moving windows to them
local wsMod = window_mode == "macos" and "CTRL" or mainMod
for i = 1, 10 do
    local key = i % 10
    hl.bind(wsMod .. " + " .. key,         hl.dsp.focus({ workspace = i }))
    hl.bind(wsMod .. " + SHIFT + " .. key, hl.dsp.window.move({ workspace = i }))
end

hl.bind(mainMod .. " + mouse_down", hl.dsp.focus({ workspace = "e+1" }))
hl.bind(mainMod .. " + mouse_up",   hl.dsp.focus({ workspace = "e-1" }))

-- Move/resize with mouse
hl.bind(mainMod .. " + mouse:272", hl.dsp.window.drag(),   { mouse = true })
hl.bind(mainMod .. " + mouse:273", hl.dsp.window.resize(), { mouse = true })

-- Media and backlight keys go through the shell so its OSD is what appears,
-- rather than each key silently poking wpctl with nothing on screen.
hl.bind("XF86AudioRaiseVolume",  hl.dsp.exec_cmd(shell("volumeUp")),       { locked = true, repeating = true })
hl.bind("XF86AudioLowerVolume",  hl.dsp.exec_cmd(shell("volumeDown")),     { locked = true, repeating = true })
hl.bind("XF86AudioMute",         hl.dsp.exec_cmd(shell("volumeMute")),     { locked = true })
hl.bind("XF86AudioMicMute",      hl.dsp.exec_cmd(shell("micMute")),        { locked = true })
hl.bind("XF86MonBrightnessUp",   hl.dsp.exec_cmd(shell("brightnessUp")),   { locked = true, repeating = true })
hl.bind("XF86MonBrightnessDown", hl.dsp.exec_cmd(shell("brightnessDown")), { locked = true, repeating = true })

-- Transport keys are the player's business, not the shell's.
hl.bind("XF86AudioPlay", hl.dsp.exec_cmd("playerctl play-pause"), { locked = true })
hl.bind("XF86AudioNext", hl.dsp.exec_cmd("playerctl next"),       { locked = true })
hl.bind("XF86AudioPrev", hl.dsp.exec_cmd("playerctl previous"),   { locked = true })

--------------------------------
---- WINDOWS AND WORKSPACES ----
--------------------------------

-- The minimise plugin (shell/hyprplugin): Hyprland drops the request an
-- app's own minimise button sends, and this passes it on to the shell,
-- which puts the window away. Loaded only when it was built for the
-- Hyprland installed now; after an update the shell builds it again, and
-- until then the minimise buttons just do nothing.
do
    local data = os.getenv("XDG_DATA_HOME")
    if not data or data == "" then data = (os.getenv("HOME") or "") .. "/.local/share" end
    local dir = data .. "/hyprshell/hyprplugin"
    local f = io.open(dir .. "/built-for", "r")
    if f then
        local built = f:read("*l") or ""
        f:close()
        local now = nil
        pcall(function()
            local p = io.popen([[b=$(command -v Hyprland || command -v hyprland) && stat -Lc '%s %Y' "$b"]])
            if p then now = p:read("*l"); p:close() end
        end)
        if built ~= "" and (now == nil or now == built) and hl.plugin and hl.plugin.load then
            pcall(hl.plugin.load, dir .. "/hyprshell-minimize.so")
        end
    end
end

-- An app's own maximise button: Hyprland's answer to it is to flip the
-- window between floating and tiled, so that request is ignored here and
-- the shell's plugin (shell/hyprplugin) passes it on, and the shell does
-- the real thing: the window fills the screen above the bar and dock, and
-- a second press puts it back.
hl.window_rule({
    name  = "suppress-maximize-events",
    match = { class = ".*" },
    suppress_event = "maximize",
})

-- No blur rule for kitty. Windows are not layer surfaces: decoration.blur
-- above already blurs behind any window with transparency, so kitty's
-- background_opacity reads as the mockup's translucent sheet on its own.
-- Window rules only have the opt-*out* (no_blur) — there is no positive
-- `blur` field for them, unlike the layer rules above, where the opt-in is
-- required.

-- Firefox's Library — the window "Show all downloads" opens, and the
-- same one for history and bookmarks.
--
-- Firefox has no setting for this: in normal browsing that button opens
-- a window, full stop, and only a private window gets about:downloads as
-- a tab instead. (A bookmark with a keyword pointing at about:downloads
-- is the usual way to get a tab in normal browsing.) So it is treated
-- for what it is — a utility window that should not rearrange the
-- workspace for as long as it is up.
--
-- Matched by title because every Firefox window carries the same app id.
-- "Library" is its English title; if the interface is in another
-- language, `hyprctl clients` prints what to put here instead.
hl.window_rule({
    name  = "float-firefox-library",
    match = { class = "^(firefox|firefox-esr|librewolf|zen)$", title = "^(Library)$" },
    float = true,
    size  = { 1000, 640 },
})

hl.window_rule({
    name  = "float-pavucontrol",
    match = { class = "^(org.pulseaudio.pavucontrol|pavucontrol)$" },
    float = true,
})

-- The shell's own toplevels. Both Settings and Files are Quickshell
-- FloatingWindows when set to tiled, so they carry Quickshell's app id and
-- are told apart by title. Giving Files a decent opening size matters
-- because Hyprland only uses it in a floating layout; tiled, the layout
-- decides and this is ignored.
-- The file manager. Its own application now, so it carries its own app id
-- rather than Quickshell's, and the size only applies in a floating layout
-- — tiled, the layout decides and this is ignored.
hl.window_rule({
    name  = "hyprshell-files",
    match = { class = "^(hyprshell-files)$" },
    size  = { 1100, 700 },
})

-- The shell's own windows — Settings, Icon Maker, the screenshot editor —
-- carry Quickshell's app id, and all of them float, centred. Matched by the
-- app id alone: a window's title can still be empty at the moment it maps,
-- which is when Hyprland decides, so a rule on the title "Settings" never
-- matched and Settings opened tiled. The shell sends this rule too, and
-- floats Settings itself if it ever arrives tiled.
pcall(hl.window_rule, {
    name   = "hyprshell-own-windows",
    match  = { class = "^(org\\.quickshell)$" },
    float  = true,
    center = true,
})
pcall(hl.window_rule, {
    name  = "hyprshell-settings-size",
    match = { class = "^(org\\.quickshell)$", title = "^(Settings)$" },
    size  = { 900, 620 },
})

-- Settings and the Task Manager are their own applications now, each with its
-- own app id, and open as floating, centred windows rather than tiled ones.
hl.window_rule({
    name   = "hyprshell-settings-app",
    match  = { class = "^(hyprshell-settings)$" },
    float  = true,
    center = true,
    size   = { 900, 620 },
})
hl.window_rule({
    name   = "hyprshell-tasks-app",
    match  = { class = "^(hyprshell-tasks)$" },
    float  = true,
    center = true,
    size   = { 980, 640 },
})

-- The shell's terminal. The size is a sensible number of columns and rows
-- at the default font, and applies only in a floating layout — tiled, the
-- layout decides and this is ignored.
hl.window_rule({
    name  = "hyprshell-term",
    match = { class = "^(hyprshell-term)$" },
    size  = { 900, 560 },
})

-- The file dialogs it puts up for the rest of the desktop — a browser
-- saving a download, anything attaching a file.
--
-- Tiled, a "Save as…" rearranges every window on the workspace and then
-- puts them back when it closes, which is not what a dialog is for. It
-- floats instead.
--
-- The dialog carries an app id of its own — the portal backend is its
-- own process and says so — which is what this matches.
hl.window_rule({
    name  = "hyprshell-files-dialog",
    match = { class = "^(hyprshell-files-dialog)$" },
    float = true,
    size  = { 940, 620 },
})

-- And the same by title, for a dialog that came up as a window of the
-- file manager itself. That cannot happen as things stand — only the
-- backend answers the portal — but the titles are fixed in
-- qml/FileDialog.qml either way, and a rule that costs nothing is
-- cheaper than a "Save as…" rearranging the workspace if it ever does.
hl.window_rule({
    name  = "hyprshell-files-dialog-by-title",
    match = {
        class = "^(hyprshell-files)$",
        title = "^(Save a file|Open a file|Choose a folder) — Files$",
    },
    float = true,
    size  = { 940, 620 },
})

-- Windows 11 behaviour (window_mode above): every window floats and opens
-- centred where the app did not ask for a place, and floating windows snap
-- to the screen's edges and to each other as they are dragged.
if window_mode == "windows" or window_mode == "macos" then
    pcall(hl.window_rule, {
        name   = "hyprshell-windows-float",
        match  = { class = ".*" },
        float  = true,
        center = true,
    })
    pcall(hl.config, { general = { snap = { enabled = true, window_gap = 12, monitor_gap = 12 } } })
    -- A click focuses a window, as on Windows: with windows floating over
    -- each other, the pointer passing over one doesn't take the keyboard
    -- from the one you're typing in (scrolling still reaches what's under
    -- it). The shell keeps this from Settings → Keyboard once it starts.
    pcall(hl.config, { input = { follow_mouse = 2, float_switch_override_focus = 0 } })
end

-- Windows 11 behaviour, too: an app opens where you last left it, at the
-- size you left it — or maximised, if it was. Remembered per app (its
-- class) when its last window closes, in $XDG_STATE_HOME/hyprshell/
-- window-places, and put back when its first window opens again. A second
-- window, a dialog or a splash screen is left where the app puts it, and a
-- place that's no longer on any screen (a monitor unplugged) is forgotten
-- for that opening.
if (window_mode == "windows" or window_mode == "macos") and hl.on and hl.get_windows then
    local state = os.getenv("XDG_STATE_HOME")
    if not state or state == "" then state = (os.getenv("HOME") or "") .. "/.local/state" end
    local file = state .. "/hyprshell/window-places"
    local places = {}
    -- Where each open window started, for one that is closed maximised
    -- before its place was ever remembered.
    local opened = {}

    pcall(function()
        local f = io.open(file, "r")
        if not f then return end
        for line in f:lines() do
            local cls, x, y, w, h, m = line:match("^(.-)\t(%-?%d+)\t(%-?%d+)\t(%d+)\t(%d+)\t([01])$")
            if cls and cls ~= "" then
                places[cls] = { x = tonumber(x), y = tonumber(y), w = tonumber(w), h = tonumber(h), max = m == "1" }
            end
        end
        f:close()
    end)

    local function save()
        pcall(function()
            local f = io.open(file .. ".new", "w")
            if not f then return end
            for cls, p in pairs(places) do
                if p.w then
                    f:write(string.format("%s\t%d\t%d\t%d\t%d\t%d\n", cls, p.x, p.y, p.w, p.h, p.max and 1 or 0))
                end
            end
            f:close()
            os.rename(file .. ".new", file)
        end)
    end

    -- Dialogs, file pickers, splash and update windows, picture-in-picture:
    -- never the app's own place.
    local function passing(w)
        local t = string.lower(w.initial_title or w.title or "")
        return t:find("updat") or t:find("splash") or t:find("loading") or t:find("picture.in.picture")
            or t:find("^save") or t:find("^open") or t:find("^choose") or t:find("^select")
            or t:find("— files$")
    end

    -- Another window of the same app already open.
    local function another(w)
        local ok, list = pcall(hl.get_windows)
        if not ok or type(list) ~= "table" then return true end
        for _, o in ipairs(list) do
            if o.address ~= w.address and o.class == w.class then return true end
        end
        return false
    end

    -- Its middle on one of the screens, as they are now.
    local function onScreen(p)
        local ok, mons = pcall(hl.get_monitors)
        if not ok or type(mons) ~= "table" then return false end
        local cx, cy = p.x + p.w / 2, p.y + p.h / 2
        for _, m in ipairs(mons) do
            local s = tonumber(m.scale) or 1
            if s <= 0 then s = 1 end
            local mw, mh = (m.width or 0) / s, (m.height or 0) / s
            if (m.transform or 0) % 2 == 1 then mw, mh = mh, mw end
            if cx >= m.x and cx < m.x + mw and cy >= m.y and cy < m.y + mh then return true end
        end
        return false
    end

    hl.on("window.open", function(w)
        pcall(function()
            if not w or not w.floating or (w.class or "") == "" or passing(w) then return end
            if w.at and w.size then
                opened[w.address] = { x = w.at.x, y = w.at.y, w = w.size.x, h = w.size.y }
            end
            local p = places[w.class]
            if not p or not p.w or another(w) then return end
            opened[w.address] = { x = p.x, y = p.y, w = p.w, h = p.h }
            local sel = "address:" .. w.address
            if onScreen(p) then
                hl.dispatch(hl.dsp.window.resize({ x = p.w, y = p.h, window = sel }))
                hl.dispatch(hl.dsp.window.move({ x = p.x, y = p.y, window = sel }))
            end
            if p.max then
                hl.dispatch(hl.dsp.window.fullscreen({ mode = "maximized", action = "set", window = sel }))
            end
        end)
    end)

    hl.on("window.close", function(w)
        pcall(function()
            local start = w and opened[w.address]
            if w then opened[w.address] = nil end
            if not w or (w.class or "") == "" or passing(w) or another(w) then return end
            local fs = tonumber(w.fullscreen) or 0
            local p = places[w.class] or {}
            if fs == 1 then
                -- Maximised: that, and the place it had before stays (or
                -- the one it opened at, the first time).
                if not p.w then
                    if not start then return end
                    p.x, p.y, p.w, p.h = start.x, start.y, start.w, start.h
                end
                p.max = true
            elseif fs == 0 and w.floating and w.at and w.size then
                -- Too small to be the app's main window: a leftover popup.
                if w.size.x < 320 or w.size.y < 200 then return end
                p.x, p.y, p.w, p.h, p.max = w.at.x, w.at.y, w.size.x, w.size.y, false
            else
                return
            end
            places[w.class] = p
            save()
        end)
    end)
end

-- Nothing round a window that fills the screen. Fullscreen (Super+F) and
-- maximised (Super+Shift+F) alike: no border, no rounded corners, no
-- shadow, so the app runs right to the edge whichever way it got there.
-- Window rules beat the border and rounding Settings → Hyprland applies,
-- so this holds whatever those are set to.
--
-- Each in a pcall: a Hyprland that spells one of these fields differently
-- skips that rule instead of taking the rest of this file down with it.
for _, rule in ipairs({
    {
        name        = "fullscreen-edge-to-edge",
        match       = { fullscreen = true },
        border_size = 0,
        rounding    = 0,
        no_shadow   = true,
    },
    {
        -- "1 *": maximised by the compositor, whatever the app thinks.
        name        = "maximised-edge-to-edge",
        match       = { fullscreen_state_internal = "1 *" },
        border_size = 0,
        rounding    = 0,
        no_shadow   = true,
    },
}) do
    pcall(hl.window_rule, rule)
end

-------------------------------------
---- SHELL-MANAGED KEYBINDS (last) ---
-------------------------------------
-- Settings → Keybinds writes ~/.config/hypr/binds.lua and reloads. It is
-- read here, at the very end, so anything it defines replaces the default
-- bound above rather than the other way round.
--
-- Nothing in this file is ever rewritten by the shell: your comments and
-- your own binds stay exactly as you left them. Delete binds.lua to go back
-- to the defaults above.
--
-- pcall, because a missing file is the normal case on a fresh install and
-- should not take the whole config down with it.
--
-- The generated file calls back into `shell` above rather than carrying its
-- own copy of that command. One definition means a rebound shortcut cannot
-- drift from the default it replaced — which it did once already, when the
-- generated file shadowed working binds with a worse version of the same
-- thing.
_G.hyprshellCall = shell

do
    local home = os.getenv("HOME") or ""
    local generated = home .. "/.config/hypr/binds.lua"
    local f = io.open(generated, "r")
    if f then
        f:close()
        local ok, err = pcall(dofile, generated)
        if not ok then
            print("hyprshell: binds.lua failed to load: " .. tostring(err))
        end
    end
end

-----------------------------
---- macOS: COMMAND KEYS ----
-----------------------------
-- (Read after the shell-managed keybinds, below, and it takes the keys it
-- needs from whatever bound them before: Command+C is copy, not the control
-- center. The shell's own shortcuts have other keys in this mode.)
-- In macOS mode Super is Command. Apps listen for Ctrl, so Command+key is
-- passed on as Ctrl+key to the window in focus (a terminal gets Ctrl+Shift,
-- where plain Ctrl+C would stop what is running). The shell's own
-- shortcuts (quit, hide, minimise, the launcher on Command+Space, and the
-- rest in Settings → Keybinds) are bound separately and are left out here.
if window_mode == "macos" then
    pcall(function()
        local terminals = {
            ["hyprshell-term"] = true, kitty = true, foot = true, alacritty = true, xterm = true,
            ["org.wezfurlong.wezterm"] = true, ["com.mitchellh.ghostty"] = true, konsole = true,
        }
        local function isTerminal()
            local ok, w = pcall(hl.get_active_window)
            return ok and w and terminals[w.class or ""] or false
        end
        -- A key given over to Command: whatever had it lets it go first.
        local function take(combo, fn)
            pcall(hl.unbind, combo)
            hl.bind(combo, fn)
        end
        -- What a terminal wants in place of plain Ctrl for these.
        local shifted = { c = true, v = true, t = true, n = true, w = true, f = true }
        local function pass(mods, key, tmods)
            return function()
                local m = mods
                if tmods and isTerminal() then m = tmods end
                hl.dispatch(hl.dsp.send_shortcut({ mods = m, key = key, window = "activewindow" }))
            end
        end
        -- Command+letter. Q (quit), M (minimise), H (hide) and Space are the shell's.
        for _, k in ipairs({ "a", "c", "v", "x", "z", "s", "f", "n", "t", "o", "p", "w", "r", "b", "i", "u", "k", "l", "g", "y", "d", "e", "j" }) do
            take("SUPER + " .. k, pass("CTRL", k, shifted[k] and "CTRL SHIFT" or nil))
        end
        -- Redo, private window, reopen a tab, and the like: Command+Shift+letter.
        for _, k in ipairs({ "z", "t", "n", "w", "p", "r", "b", "k", "g", "l" }) do
            take("SUPER + SHIFT + " .. k, pass("CTRL SHIFT", k))
        end
        -- Spotlight: the launcher's search on its own, on Command+Space.
        take("SUPER + space", hl.dsp.exec_cmd(shell("toggleSpotlight")))
        -- Back and forward; the tab number.
        take("SUPER + bracketleft",  pass("ALT", "Left"))
        take("SUPER + bracketright", pass("ALT", "Right"))
        for i = 1, 9 do
            take("SUPER + " .. i, pass("CTRL", tostring(i)))
        end
        -- Command+arrows: the start and end of the line and of the document;
        -- Option+arrows: by word.
        take("SUPER + left",          pass("", "Home"))
        take("SUPER + right",         pass("", "End"))
        take("SUPER + up",            pass("CTRL", "Home"))
        take("SUPER + down",          pass("CTRL", "End"))
        take("SUPER + SHIFT + left",  pass("SHIFT", "Home"))
        take("SUPER + SHIFT + right", pass("SHIFT", "End"))
        take("SUPER + BackSpace",     pass("CTRL", "BackSpace"))
        take("ALT + left",            pass("CTRL", "Left"))
        take("ALT + right",           pass("CTRL", "Right"))
        take("ALT + SHIFT + left",    pass("CTRL SHIFT", "Left"))
        take("ALT + SHIFT + right",   pass("CTRL SHIFT", "Right"))
        take("ALT + BackSpace",       pass("CTRL", "BackSpace"))
    end)
end

