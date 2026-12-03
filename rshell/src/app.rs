//! The shell itself: a bar on every monitor, the panels that drop from it
//! (one overlay surface per monitor, there only while a panel is open), the
//! notification banners, and everything they do.
//!
//! Slint callbacks only queue an `Action`; the main loop carries them out
//! here with the whole shell in hand, so no callback has to borrow it.

use crate::art::Pixels;
use crate::spring::{Motion, Spring};
use crate::{appmenu, launcher, daemon, extras, glyphs, hypr, mpris, notify, shortcuts, sys, theme, timers, tray, wl};
use crate::{AppTop, OskKey, OskRow, ClipItem, Bar, DayCell, DriveRow, MediaInfo, MenuEntry, Note, NoteAction, Panels, PrivacyRow, Theme, Tile, TimerItem, AlarmItem, TimerRow, Toasts, TrayItem, Workspace};
use serde_json::json;
use crate::platform::ShellWindow;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::QueueHandle;

pub enum TimerCmd {
    Add(i32),
    Custom(String),
    Pause(i32),
    Resume(i32),
    Cancel(i32),
    PomoStart,
    PomoPause,
    PomoResume,
    PomoSkip,
    PomoStop,
    Lengths(i32, i32, i32, i32),
    AddAlarm(i32, i32, String, String),
    AlarmOn(i32, bool),
    AlarmRemove(i32),
    Sound(bool),
}

pub enum ClipCmd {
    Edited(String),
    Choose(i32),
    Forget(i32),
    Clear,
}

pub enum Action {
    Desktop(String),
    OskKey(i32, i32),
    OskClose,
    Clip(ClipCmd),
    Timer(TimerCmd),
    TogglePanel(usize, String, f32),
    ClosePanel,
    Workspace(i32),
    WorkspaceStep(i32),
    VolumeStep(i32),
    SetVolume(f32),
    ToggleMute,
    SetBrightness(f32),
    SetMonitor(String, f32),
    SetMic(f32),
    ToggleMic,
    Media(mpris::Cmd),
    Power(String),
    WindowAct(String),
    WindowSnap(i32),
    MonthStep(i32),
    MonthReset,
    CycleTheme,
    Tile(String),
    /// The control center rearranged: a tile moved, taken off, put on.
    TileMove(i32, i32),
    /// A button on an applet's panel.
    AppletAct(String),
    /// A tool's input changed: widget id, value. And a tool's button pressed: its index.
    ToolSet(String, String),
    ToolPress(i32),
    /// A bar plugin: clicked (bar, id, x), right-clicked, scrolled (up is positive).
    PluginClick(usize, String, f32),
    PluginSecondary(String),
    /// The bar's own menu (right-click on it): bar, x. And editing the layout where it
    /// is: the pointer on the bar (0 down, 1 moved, 2 up), on the palette's chips
    /// (the module, and where, in the screen's own coordinates), the palette's
    /// buttons, and a module's width as the bar lays it out.
    BarMenu(usize, f32),
    BarEditPointer(i32, f32, f32),
    PalettePointer(i32, String, f32, f32),
    PaletteDone,
    PaletteReset,
    PaletteNewPlugin,
    PalettePluginsFolder,
    ModuleWidth(String, f32),
    PluginScroll(String, i32),
    TileRemove(String),
    TileAdd(String),
    NoteDismiss(i32),
    NoteAct(i32, String),
    NotesClear,
    ToggleDnd,
    OpenSettingsPane(String),
    HistSearch(String),
    HistForget(i32),
    HistClear,
    NcView(String),
    MixSet(i32, f32),
    MixMute(i32),
    MixOut(i32),
    MixEq(i32),
    DriveOpen(String),
    DriveMount(String),
    DriveEject(String),
    RunUpdates,
    OpenMail,
    TrayToggle,
    TrayActivate(usize, String, f32),
    TraySecondary(String),
    TrayMenu(usize, String, f32),
    /// One of the focused app's own menus on the bar: bar, id, label, x.
    BarAppMenu(usize, i32, String, f32),
    TrayScroll(String, i32),
    MenuPick(i32, bool),
    MenuBack,
    ToastHover(bool),
    DockActivate(usize, usize),
    DockMenu(usize, usize, f32),
    DockMove(usize, usize, usize),
    DockMiddle(usize, usize),
    TileHover(usize, usize, bool, f32),
    ShowDesktop,
    PreviewHover(usize, bool),
    PreviewPick(usize, usize),
    PreviewClose(usize, usize),
    DockHover(usize, bool),
    AppMenu(String),
    IconQuery(String),
    IconPick(String),
    CcPane(String),
    /// Switch the output (true) or the microphone (false) to a device, or a sound card on.
    AudioUse(bool, String),
    AudioOn(String, String),
    Wifi(bool),
    Bt(bool),
    Join(String),
    JoinSecret(String, String),
    AskCancel,
    AskHidden,
    Disconnect,
    Forget(String),
    Device(String),
    PairAnswer(bool),
}

type Queue = Rc<RefCell<Vec<Action>>>;

/// The control center's tiles by id, in order: `ccTiles` in theme.json, or the
/// usual ones until it is changed.
const CC_DEFAULT: &[&str] = &["wifi", "bluetooth", "nightlight", "airplane", "capture", "gamemode", "keepawake", "performance", "keyboard"];

fn cc_layout() -> Vec<String> {
    match theme::raw()["ccTiles"].as_array() {
        Some(a) => a.iter().filter_map(|v| v.as_str()).map(String::from).collect(),
        None => CC_DEFAULT.iter().map(|s| s.to_string()).collect(),
    }
}

/// `ids` (the tiles shown, in order) with the one at `from` moved to `to`, put
/// back into the saved list: ones saved but not shown (no Bluetooth just now)
/// keep their places.
fn cc_move(saved: &[String], shown: &[String], from: usize, to: usize) -> Vec<String> {
    let mut order = shown.to_vec();
    if from >= order.len() || to >= order.len() {
        return saved.to_vec();
    }
    let item = order.remove(from);
    order.insert(to, item);
    let mut next = order.into_iter();
    saved.iter().map(|id| if shown.contains(id) { next.next().unwrap_or_else(|| id.clone()) } else { id.clone() }).collect()
}

/// The shell's own app menus (ids below 0 on the bar): from the app's name,
/// and the Edit menu an app without menus of its own gets.
const MENU_APP: i32 = -1;
const MENU_EDIT: i32 = -2;
const B_SETTINGS: i32 = 1;
const B_HIDE: i32 = 2;
const B_HIDE_OTHERS: i32 = 3;
const B_SHOW_ALL: i32 = 4;
const B_QUIT: i32 = 5;
const B_UNDO: i32 = 10;
const B_REDO: i32 = 11;
const B_CUT: i32 = 12;
const B_COPY: i32 = 13;
const B_PASTE: i32 = 14;
const B_SELECT_ALL: i32 = 15;
const B_FIND: i32 = 16;

/// A shortcut for the window with focus, as if typed: Hyprland's own
/// `send_shortcut` (which names the window), else wtype.
fn send_shortcut(mods: &str, key: &str) {
    let lua = format!("hl.dsp.send_shortcut({{ mods = \"{mods}\", key = \"{key}\", window = \"activewindow\" }})");
    if hypr::ask(&format!("dispatch {lua}")).is_some_and(|t| t.trim() == "ok") {
        return;
    }
    let mut args: Vec<String> = Vec::new();
    for m in mods.split_whitespace() {
        args.extend(["-M".into(), m.to_lowercase()]);
    }
    args.extend(["-k".into(), key.to_string()]);
    for m in mods.split_whitespace().rev() {
        args.extend(["-m".into(), m.to_lowercase()]);
    }
    let _ = std::process::Command::new("wtype").args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}

/// Whether Wi-Fi counts as on: what it was asked to be if that was a moment
/// ago and NetworkManager hasn't caught up, else what NetworkManager says.
/// NetworkManager's words for why a join failed, in ours. A wrong
/// password is reported as "secrets were required" or "login failed".
fn friendly_net_error(e: &str, with_password: bool) -> String {
    let l = e.to_lowercase();
    if with_password && (l.contains("secrets were required") || l.contains("login failed") || l.contains("supplicant") || l.contains("timed out")) {
        "Couldn\u{2019}t join. The password may be wrong \u{2014} check it and try again.".into()
    } else if l.contains("could not be found") || l.contains("no network with ssid") {
        "That network isn\u{2019}t in range right now.".into()
    } else if l.contains("ip configuration") || l.contains("dhcp") {
        "Joined the network but it didn\u{2019}t hand out an address. Try again in a moment.".into()
    } else if l.contains("can't be reached") {
        "NetworkManager isn\u{2019}t answering.".into()
    } else if e.is_empty() {
        "Couldn\u{2019}t join that network.".into()
    } else {
        e.to_string()
    }
}

fn wifi_shown(want: Option<(bool, Instant)>, actual: bool, now: Instant) -> bool {
    match want {
        Some((w, at)) if now.duration_since(at) < Duration::from_secs(5) => w,
        _ => actual,
    }
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(v)))
}

macro_rules! theme_into {
    ($c:expr, $t:expr, $us:expr) => {{
        let t: &theme::Theme = $t;
        let g = $c.global::<Theme>();
        g.set_panel(t.panel.slint());
        g.set_ink(t.ink.slint());
        g.set_ink2(t.ink2.slint());
        g.set_ink3(t.ink3.slint());
        g.set_accent(t.accent.slint());
        g.set_ink_on_accent(t.ink_on_accent.slint());
        g.set_hover(t.hover.slint());
        g.set_sel(t.sel.slint());
        g.set_edge(t.edge.slint());
        g.set_rule(t.rule.slint());
        g.set_div(t.div.slint());
        g.set_seam(t.seam.slint());
        g.set_dark(t.dark);
        g.set_style(t.style.clone().into());
        g.set_r_cap(t.r);
        g.set_r_sm(t.r_sm);
        g.set_us($us);
        g.set_ff(t.font_factor);
        g.set_font(t.font.clone().into());
        g.set_ws($us * t.workspace_scale);
        g.set_bar_height(t.bar_height);
        g.set_bar_font(t.bar_font);
        g.set_bar_title(t.bar_title);
        g.set_bar_app(t.bar_app);
        g.set_bar_menu(t.bar_menu);
        g.set_bar_clock(t.bar_clock);
        g.set_bar_badge(t.bar_badge);
        g.set_bar_icon(t.bar_icon);
        g.set_badges(t.badges);
    }};
}

/// The local time, broken down.
fn now_tm() -> libc::tm {
    // SAFETY: localtime_r fills the tm it is given and keeps nothing.
    unsafe {
        let t = crate::testhooks::now();
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MONTHS_LONG: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// The local time as the bar shows it: "14:27" or "2:27 PM", "Thu 5 Nov".
fn clock(h24: bool) -> (String, String) {
    let tm = now_tm();
    let time = if h24 {
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    } else {
        let h = match tm.tm_hour % 12 {
            0 => 12,
            h => h,
        };
        format!("{}:{:02} {}", h, tm.tm_min, if tm.tm_hour < 12 { "AM" } else { "PM" })
    };
    let date = format!("{} {} {}", DAYS[tm.tm_wday as usize % 7], tm.tm_mday, MONTHS[tm.tm_mon as usize % 12]);
    (time, date)
}

/// A month's grid, Sunday first, as CalendarPanel.qml lays it out.
fn month(offset: i32) -> (String, Vec<DayCell>) {
    let tm = now_tm();
    let total = tm.tm_year * 12 + tm.tm_mon + offset;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12));
    let days_in = |y: i32, m: i32| -> i32 {
        let year = y + 1900;
        match m {
            1 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
            1 => 28,
            3 | 5 | 8 | 10 => 30,
            _ => 31,
        }
    };
    // Weekday of the 1st (Zeller-free: mktime does it).
    // SAFETY: mktime reads and normalises the tm it is given.
    let first = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        t.tm_year = y;
        t.tm_mon = m;
        t.tm_mday = 1;
        t.tm_hour = 12;
        libc::mktime(&mut t);
        t.tm_wday
    };
    let mut cells = Vec::new();
    for _ in 0..first {
        cells.push(DayCell { day: 0, today: false });
    }
    for d in 1..=days_in(y, m) {
        cells.push(DayCell { day: d, today: offset == 0 && d == tm.tm_mday });
    }
    while cells.len() % 7 != 0 {
        cells.push(DayCell { day: 0, today: false });
    }
    (format!("{} {}", MONTHS_LONG[m as usize], y + 1900), cells)
}

fn ago(t: SystemTime) -> String {
    let s = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    if s < 60 {
        "now".into()
    } else if s < 3600 {
        format!("{} min", s / 60)
    } else {
        let tm = {
            let secs = t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
            // SAFETY: as in now_tm.
            unsafe {
                let mut tm: libc::tm = std::mem::zeroed();
                libc::localtime_r(&secs, &mut tm);
                tm
            }
        };
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

fn mmss(us: i64) -> String {
    let s = (us / 1_000_000).max(0);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn uptime() -> String {
    let s = std::fs::read_to_string("/proc/uptime").ok().and_then(|t| t.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or(0.0) as u64;
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

/// The login name: $USER, or the password database when that isn't set.
fn user_name() -> String {
    if let Some(u) = std::env::var("USER").ok().filter(|u| !u.is_empty()) {
        return u;
    }
    // SAFETY: getpwuid returns a pointer into static storage, or null; the
    // name is copied out before anything else could call it.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_name.is_null() {
            return "user".into();
        }
        std::ffi::CStr::from_ptr((*pw).pw_name).to_string_lossy().into_owned()
    }
}

fn which(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

/// Workspace slots for one monitor's bar, as Compositor.workspaceSlots:
/// every workspace that exists, padded to five with the lowest free
/// numbers; the one that monitor shows is focused.
fn slots_for(monitor: &str) -> (Vec<Workspace>, String, String, bool) {
    let all = hypr::json("j/workspaces");
    let monitors = hypr::json("j/monitors");
    let clients = hypr::json("j/clients");
    let focused = monitors
        .as_array()
        .and_then(|ms| ms.iter().find(|m| m["name"] == monitor).or(ms.first()))
        .and_then(|m| m["activeWorkspace"]["id"].as_i64())
        .unwrap_or(1);
    let urgent: std::collections::HashSet<i64> = clients
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["urgent"] == true)
        .filter_map(|c| c["workspace"]["id"].as_i64())
        .collect();
    let mut ids: Vec<(i64, i64)> = Vec::new();
    for w in all.as_array().into_iter().flatten() {
        let id = w["id"].as_i64().unwrap_or(0);
        // Show desktop's stash (99) only when something landed on it.
        if id > 0 && (id != 99 || w["windows"].as_i64().unwrap_or(0) > 0) {
            ids.push((id, w["windows"].as_i64().unwrap_or(0)));
        }
    }
    if !ids.iter().any(|(i, _)| *i == focused) && focused > 0 && focused != 99 {
        ids.push((focused, 0));
    }
    let mut i = 1;
    while ids.len() < 5 && i <= 5 {
        if !ids.iter().any(|(x, _)| *x == i) {
            ids.push((i, 0));
        }
        i += 1;
    }
    ids.sort();
    let list = ids
        .into_iter()
        .map(|(id, n)| Workspace { id: id as i32, focused: id == focused, occupied: n > 0, urgent: urgent.contains(&id) })
        .collect();
    let active = hypr::json("j/activewindow");
    let class = active["class"].as_str().unwrap_or("").to_string();
    let title = active["title"].as_str().unwrap_or("").to_string();
    let has = active["address"].as_str().is_some_and(|a| !a.is_empty());
    (list, class, title, has)
}

struct BarOn {
    bar: Bar,
    monitor: String,
    output: WlOutput,
    /// Logical height of the bar.
    height: f32,
    panels: Panels,
    panel_window: Rc<ShellWindow>,
    panel_surface: Option<usize>,
    /// Entrance.qml's springs for the panel on this monitor.
    anim: PanelAnim,
    /// Closed, and fading: the surface goes once it has.
    closing: bool,
    dock: crate::Dock,
    dock_surface: usize,
    dock_geom: DockGeom,
    /// The pill's place: shown, or tucked under the bottom edge.
    reveal: Spring,
    reveal_to: f64,
    /// The pointer has been on it (and for a moment after it leaves).
    latch: bool,
    hide_at: Option<Instant>,
    dock_tiles: Vec<crate::dock::Tile>,
    /// The tiles the dock shows, kept and changed in place: a new model each time would rebuild
    /// every tile, and the focused one's highlight would pop in instead of moving.
    dock_model: Rc<VecModel<crate::DockTileData>>,
    dock_input: Vec<(i32, i32, i32, i32)>,
    /// Over a fullscreen window: on the overlay layer, keeping no room.
    over: bool,
    fullscreen: bool,
    /// The height and room last given the dock's surface.
    applied: (u32, i32),
    applied_left: bool,
    /// The wallpaper's surface, what was last drawn on it, and whether a
    /// drawing is under way.
    ground: usize,
    ground_done: Option<(crate::ground::Spec, u32, u32)>,
    ground_busy: bool,
    bar_surface: usize,
    /// Auto-hide: where the bar is (0 out, -height-4 away), the pointer's
    /// latch and its timers, and the room and input last given.
    bar_slide: Spring,
    bar_to: f64,
    bar_latch: bool,
    bar_hover_since: Option<Instant>,
    bar_hide_at: Option<Instant>,
    bar_applied: Option<(i32, bool, bool)>,
}

/// The dock's measures on one monitor, logical px (Dock.qml's).
#[derive(Clone, Copy, Default)]
struct DockGeom {
    head: f32,
    breadth: f32,
    edge: f32,
    exclusive: i32,
    hides: bool,
    left: bool,
    /// Hovering a tile with windows shows a card of them (above the pill, so the dock's surface has room for it).
    previews: bool,
    /// Windows 11's taskbar: the dock as a full-width strip along the bottom, the top bar gone.
    taskbar: bool,
    tb_left: bool,
}

/// A DDC monitor's slider from its backlight (0..100) and any software dim (Monitors.ddcSlider).
fn ddc_slider(backlight: f64, dim: Option<f64>) -> f64 {
    let (split, floor) = (0.2, 0.1);
    match dim {
        Some(d) if d < 0.999 => split * ((d - floor) / (1.0 - floor)).max(0.0),
        _ => split + (1.0 - split) * backlight.clamp(0.0, 100.0) / 100.0,
    }
}

/// How much the dock's icons grow under the pointer (the macOS dock): none on the taskbar.
fn dock_magnify(raw: &serde_json::Value) -> f32 {
    if raw["dockMagnify"].as_bool() == Some(true) && raw["dockStyle"].as_str() != Some("taskbar") {
        0.7
    } else {
        0.0
    }
}

/// The hover preview's size as a factor: "dockPreviewSize" is a percentage, 100 as it has been.
fn preview_scale(raw: &serde_json::Value) -> f32 {
    (raw["dockPreviewSize"].as_f64().unwrap_or(100.0) as f32 / 100.0).clamp(0.6, 1.6)
}

fn dock_geom(raw: &serde_json::Value, us: f32) -> (DockGeom, f32, f32, f32, f32, f32, f32) {
    let num = |k: &str, d: f64| raw[k].as_f64().unwrap_or(d) as f32;
    let u = |px: f32| (px * us).round().max(1.0);
    let taskbar = raw["dockStyle"].as_str() == Some("taskbar");
    let size = if taskbar { 40.0 } else { num("dockSize", 42.0) };
    let tile = u(size);
    let icon = if taskbar { u(24.0) } else { u((size * num("dockIcon", 50.0) / 100.0).round().max(8.0)) };
    let breadth = if taskbar { u(48.0) } else { u(size + 10.0) };
    let edge = if taskbar { 0.0 } else { u(num("dockGap", 16.0).clamp(0.0, 40.0)) };
    let hides = raw["dockHide"].as_bool().unwrap_or(false);
    let gaps_out = num("gapsOut", 8.0).max(0.0);
    let exclusive = if hides { 0 } else if taskbar { breadth.round() as i32 } else { breadth.max(breadth + edge * 2.0 - gaps_out).round() as i32 };
    let left = raw["dockPosition"].as_str() == Some("Left") && !taskbar;
    let previews = raw["dockPreviews"].as_bool().unwrap_or(true) && !left;
    // Room above the pill: for the names, or for the preview card if it is on (DockPreview.fullHeight + gap).
    let card = u(8.0) * 2.0 + u(28.0) + (u(200.0 * preview_scale(&raw)) * 0.6).ceil() + u(6.0) + u(10.0) + u(4.0);
    let head = if previews { u(46.0).max(card) } else { u(46.0) };
    (DockGeom { head, breadth, edge, exclusive, hides, left, previews, taskbar, tb_left: raw["taskbarAlign"].as_str() == Some("left") }, tile, icon, if taskbar { u(12.0) } else { u(7.0) }, if taskbar { ((breadth - tile) / 2.0).round() } else { u(5.0) }, if taskbar { u(4.0) } else { u(3.0) }, num("dockLabelSize", 12.0))
}

fn shell_input_off(id: usize, pending: &mut Vec<usize>) {
    pending.push(id);
}

/// Entrance.qml: the panel grows out of its button (width from 74 %,
/// height from 50 %, a little lift) with some bounce, the sheet fades in
/// quickly and the content after it; going, all of it quickly and without
/// bounce. Without "panels grow", it only rises a little.
struct PanelAnim {
    sx: Spring,
    sy: Spring,
    lift: Spring,
    glass: Spring,
    inner: Spring,
    /// Rising from the dock rather than dropping from the bar.
    up: bool,
}

impl PanelAnim {
    fn new() -> PanelAnim {
        PanelAnim { sx: Spring::new(1.0), sy: Spring::new(1.0), lift: Spring::new(0.0), glass: Spring::new(0.0), inner: Spring::new(0.0), up: false }
    }

    fn from_y(&self) -> f64 {
        if self.up { 10.0 } else { -10.0 }
    }

    fn start(&self, grows: bool) -> (f64, f64, f64) {
        if grows {
            // A small drop at the button: narrower and much shorter than the panel, which
            // then swells to size on the springs below.
            (0.62, 0.30, self.from_y() * 0.55)
        } else {
            (0.97, 0.97, self.from_y() * 1.2)
        }
    }

    fn show(&mut self, fresh: bool, grows: bool, m: &Motion) {
        let grows = grows && m.springy && m.speed > 0.0;
        let (x0, y0, l0) = self.start(grows);
        // From the start unless it is still mostly there (reopened while
        // fading out), as Entrance does.
        if fresh || self.glass.value <= 0.05 {
            self.sx.snap(x0);
            self.sy.snap(y0);
            self.lift.snap(l0);
            self.inner.snap(-1.1);
            if fresh {
                self.glass.snap(0.0);
            }
        }
        // The width leads, the height follows a beat behind (the glass pours down out of the
        // button), each landing with a little give; the contents wait for the shape to be most
        // of the way there, then come up into place.
        self.sx.go(1.0, 380.0, 0.72, m);
        self.sy.go(1.0, 450.0, 0.74, m);
        self.lift.go(0.0, 400.0, 0.8, m);
        self.glass.go(1.0, 110.0, 0.0, m);
        self.inner.go(1.0, 340.0, 0.0, m);
    }

    fn hide(&mut self, grows: bool, m: &Motion) {
        let grows = grows && m.springy && m.speed > 0.0;
        let (x0, y0, l0) = self.start(grows);
        // Going: the contents first and quickly, then the shape draws back into the button.
        self.sx.go(x0.max(0.8), 250.0, 0.0, m);
        self.sy.go(y0.max(0.55), 230.0, 0.0, m);
        self.lift.go(l0, 230.0, 0.0, m);
        self.glass.go(0.0, 190.0, 0.0, m);
        self.inner.go(0.0, 90.0, 0.0, m);
    }

    fn moving(&self) -> bool {
        self.sx.moving || self.sy.moving || self.lift.moving || self.glass.moving || self.inner.moving
    }

    fn step(&mut self, dt: f64, m: &Motion) {
        for s in [&mut self.sx, &mut self.sy, &mut self.lift, &mut self.glass, &mut self.inner] {
            s.step(dt, m);
        }
    }

    fn apply(&self, p: &Panels) {
        p.set_sx(self.sx.value as f32);
        p.set_sy(self.sy.value as f32);
        p.set_lift(self.lift.value as f32);
        p.set_glass(self.glass.value as f32);
        p.set_inner(self.inner.value as f32);
        // How fast the shape is changing: the corners soften and the sides draw in while it travels.
        p.set_flow((self.sy.speed().abs().max(self.sx.speed().abs()) / 5.0).min(1.0) as f32);
    }
}

struct Stored {
    id: u32,
    app: String,
    summary: String,
    body: String,
    icon: Option<slint::Image>,
    urgent: bool,
    actions: Vec<(String, String)>,
    at: SystemTime,
}

pub struct App {
    actions: Queue,
    bars: Vec<BarOn>,
    open: Option<(usize, String)>,

    toasts: Toasts,
    toast_window: Rc<ShellWindow>,
    toast_surface: Option<usize>,
    /// Shown as banners: id and when each goes (None: until dismissed).
    toast_list: Vec<(u32, Option<Instant>)>,
    toast_hover: bool,
    notes: Vec<Stored>,
    notify_conn: Option<zbus::blocking::Connection>,

    look: theme::Theme,
    look_stamp: Option<SystemTime>,
    /// theme.json changed (theme::watch): looked at now, not at the next tick.
    look_changed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Accent from wallpaper: the picture last asked about, and a frame of
    /// a video wallpaper once ffmpeg has made one (outward::wall_source).
    wall_asked: String,
    /// The accent cursor (cursor.rs).
    cursor: crate::cursor::Cursor,
    /// Battery saver (saver.rs).
    saver: crate::saver::Saver,
    wall_frame: (std::sync::mpsc::Sender<(String, String)>, std::sync::mpsc::Receiver<(String, String)>),
    /// Screenshots (capture.rs) and the frozen screen's surfaces.
    capture: crate::capture::Capture,
    snips: Vec<SnipWin>,
    snip_mode: String,
    snip_kind: crate::capture::Kind,
    snip_acts: Rc<RefCell<Vec<SnipAct>>>,
    sound: daemon::State,
    /// Night light (hyprsunset or wlsunset): installed, on, which.
    night: (bool, bool, String),
    night_at: Option<Instant>,
    /// Idle (the daemon's idle module): what was last sent, the Keep awake switch, and
    /// when the lock it asked for is to be confirmed back to it.
    idle_sent: String,
    idle_holds: (bool, bool),
    keep_awake: bool,
    /// What the Wi-Fi radio was last asked to be, and when: shown at once, as the
    /// state to press from, until NetworkManager says it (or a few seconds pass).
    wifi_want: Option<(bool, Instant)>,
    shortcuts: shortcuts::Shortcuts,
    /// Applets (a Pomodoro, a counter): their state, and the one whose panel is open.
    applets: crate::applets::Applets,
    applet_open: Option<String>,
    /// Bar plugins (plugins.rs), and what the bar's module lists were last made from.
    bar_plugins: crate::plugins::Plugins,
    bar_sig: String,
    /// The bar is being edited: a mock bar of chips over it.
    bar_edit: bool,
    /// The bar being edited where it is: each module's width as laid out, which are on
    /// show on each side (in order), the drag under way, and what the bar and palette
    /// are told of it.
    bar_widths: HashMap<String, f32>,
    bar_on_left: Vec<String>,
    bar_on_right: Vec<String>,
    edit_drag: Option<(String, bool)>,
    edit_hint: f32,
    edit_removing: bool,
    edit_ghost: Option<(f32, f32, String)>,
    palette_ghost: Option<(f32, f32, String)>,
    edit_bar: usize,
    /// What a tool button's steps printed, from the thread that ran them: (shortcut, output widget, text).
    tool_rx: Receiver<(String, Vec<String>, Option<String>)>,
    tool_tx: Sender<(String, Vec<String>, Option<String>)>,
    tool_wake: std::sync::Arc<std::sync::Mutex<UnixStream>>,
    /// The login screen's copy of the screens and theme.
    greeter_sync: crate::greeter_sync::GreeterSync,
    /// The ids of the control center tiles as last shown, in order.
    cc_shown: Vec<String>,
    /// The daemon's gamma module (Night light, extra dim): its last report, whether it
    /// turned out not to be usable, the config sent, and the extra-dim level of the
    /// laptop's panel (1 for none) with the panel's name.
    gamma: Option<serde_json::Value>,
    /// External monitors' brightness (the daemon's ddc module): output, name, whether DDC, the slider's value.
    displays: Vec<(String, String, bool, f64)>,
    ddc_asked: usize,
    gamma_refused: bool,
    gamma_sent: String,
    /// Settings → Display → Picture, as last sent (colourCal).
    cal_sent: Option<String>,
    extra_dim: f64,
    dim_panel: String,
    dim_restored: bool,
    /// Notification history (the daemon's nhist): what the search last answered, how
    /// many are kept, the search's number, what the box says, and the config sent.
    hist: Vec<serde_json::Value>,
    hist_total: i32,
    hist_asked: u64,
    hist_query: String,
    hist_active: bool,
    hist_sent: String,
    idle_locked_due: Option<Instant>,
    /// Whether power-profiles-daemon has a performance profile (Game mode's other half).
    can_set_profile: bool,
    daemon: daemon::Daemon,
    /// The equalizer, noise suppression and listening (AudioFx.qml).
    fx: crate::audiofx::Fx,
    media: mpris::Media,
    media_cmd: Sender<mpris::Cmd>,
    art: (String, Option<slint::Image>),
    eq: slint::Timer,
    eq_tick: Rc<RefCell<i32>>,
    sharing: bool,
    /// Hyprland's word on screen capture, and when its "stopped" takes effect: a recorder's capture can
    /// stop and start between frames, and the bar's indicator came and went with each.
    hypr_sharing: bool,
    sharing_off_at: Option<Instant>,
    /// The shell's own recording (capture.rs), as last shown.
    recording_shown: bool,

    hypr_rx: Receiver<String>,
    /// When the overview next reads the windows again (after one was moved).
    overview_refresh: Option<Instant>,
    /// The timers panel's custom length was unreadable.
    bad_custom: bool,
    opened: HashMap<String, Instant>,
    updates_checked: Option<Instant>,
    updates_checking: bool,
    /// The on-screen keyboard while it is up: its view, surface and state.
    osk: Option<(crate::Osk, usize, crate::osk::Osk)>,
    osk_acts: Queue,
    /// Clipboard history, from the daemon: (available, enabled, error, entries).
    clip: (bool, bool, String, Vec<serde_json::Value>),
    clip_query: String,
    clip_sent: Option<(bool, i64)>,
    clip_thumbs: HashMap<String, slint::Image>,
    daemon_rx: Receiver<serde_json::Value>,
    media_rx: Receiver<mpris::Media>,
    art_tx: Sender<(String, Option<Pixels>)>,
    art_rx: Receiver<(String, Option<Pixels>)>,
    notify_rx: Receiver<notify::Event>,
    notify_ready: Receiver<zbus::blocking::Connection>,
    tray_rx: Receiver<tray::Event>,
    tray_cmd: Sender<tray::Cmd>,
    appmenu_rx: Receiver<appmenu::Event>,
    appmenu_cmd: Sender<appmenu::Cmd>,
    /// The focused app's menu bar, its process, and which top menu is open.
    app_tops: Vec<tray::Entry>,
    active_pid: i32,
    menu_top: i32,
    extras_rx: Receiver<extras::Event>,
    updates_now: Sender<()>,

    tray_items: Vec<tray::Item>,
    menu_key: String,
    menu_stack: Vec<(i32, String)>,
    menu_entries: Vec<tray::Entry>,
    menu_at: Option<(usize, f32)>,
    updates: Vec<String>,
    update_helper: String,
    mail: Option<i64>,
    month_offset: i32,
    /// Hyprland's windows, the focused one, the pinned apps: the docks'.
    clients: Vec<crate::dock::Client>,
    active_addr: String,
    active_class: String,
    pinned: Vec<crate::launcher::Pinned>,
    dock_labels: HashMap<String, String>,
    /// The launcher's hand-over with the dock: its glass steps aside once the launcher's
    /// first frame is on screen (`cover_at`), and the dock stays out a moment after the
    /// Start tile closes it (`dock_hold_until`).
    /// The dock's preview card: which tile's is showing, one waiting to open or to close, the
    /// tile and the card under the pointer, the pictures had so far and what the card lists.
    prev_show: Option<(usize, usize)>,
    prev_pending: Option<(Instant, usize, usize, f32)>,
    prev_close_at: Option<Instant>,
    prev_hover: Option<(usize, usize)>,
    prev_card_hover: bool,
    prev_info: Vec<(String, String, String)>,
    pics: HashMap<String, slint::Image>,
    launcher_cover_at: Option<Instant>,
    launcher_covering: bool,
    dock_hold_until: Option<Instant>,
    switcher: crate::switch_ui::Host,
    switch_acts: Rc<RefCell<Vec<crate::switch_ui::Act>>>,
    overview: crate::overview::Host,
    over_acts: Rc<RefCell<Vec<crate::overview::Act>>>,
    osd: crate::Osd,
    osd_window: Rc<ShellWindow>,
    osd_surface: Option<usize>,
    /// When the popup goes, and its springs: rise, fade, grow.
    osd_until: Option<Instant>,
    osd_springs: [Spring; 3],
    /// Settings → Display's Identify: a number on each screen, until then.
    ident: Vec<(crate::Identify, usize)>,
    ident_until: Option<Instant>,
    /// The control center's list on screen ("", "wifi", "bluetooth"), the
    /// network asking for its password, the one being joined, the device
    /// being worked on, and a pairing question: (id, name, code).
    cc_pane: String,
    asking: String,
    /// The password screen is for a network whose name is typed.
    asking_hidden: bool,
    /// The last join was sent with a password (so a failure stays on its screen).
    joining_secret: bool,
    joining: String,
    wifi_note: String,
    bt_busy: String,
    pairing: Option<(u64, String, String)>,
    net_id: u64,
    /// The dock tile a menu is open for: (monitor, tile).
    menu_for: Option<(usize, usize)>,
    /// Where the dock menu was opened (its x), and the tile the icon picker is for: (bar, key, x).
    menu_x: f32,
    icon_for: Option<(usize, String, f32)>,
    /// The polkit agent: its prompt, the request on it and those waiting,
    /// and where it tells the agent how each ended.
    prompt: crate::PolkitPrompt,
    prompt_window: Rc<ShellWindow>,
    prompt_surface: Option<usize>,
    /// The icon maker; its drawing is kept while the window is closed.
    maker: crate::maker::Host,
    /// Pictures of windows (thumbs.rs), for the switchers.
    thumbs: crate::thumbs::Thumbs,
    /// The compositor's blur rules for the shell's surfaces.
    blur: crate::blur::Blur,
    displays_at: Option<Instant>,
    auth: Option<crate::polkit::Request>,
    auth_queue: Vec<crate::polkit::Request>,
    /// A face is being looked for for the request showing: where the password goes if it isn't found.
    auth_pw: Option<Sender<String>>,
    auth_user: usize,
    outcomes: std::sync::Arc<std::sync::Mutex<HashMap<String, bool>>>,
    polkit_rx: Receiver<crate::polkit::Event>,
    said_tx: Sender<crate::polkit::Said>,
    said_rx: Receiver<crate::polkit::Said>,
    /// The admin prompt's face: its state ("looking", "found", "failed", ""), its springs (shown,
    /// closing into a ring, the tick, dimmed), when it began looking, the last frame, and when a
    /// face that was found lets the prompt go (after its tick has been seen).
    pk_face: String,
    pk_springs: [Spring; 4],
    pk_t0: Instant,
    pk_last: Instant,
    pk_end_at: Option<Instant>,
    prompt_acts: Rc<RefCell<Vec<i32>>>,
    ground_spec: crate::ground::Spec,
    /// The animated wallpapers (anim.rs): their thread, what it was last told, and when this was last looked at.
    anim: crate::anim::Anim,
    anim_key: String,
    anim_still: Vec<usize>,
    anim_checked: Instant,
    anim_dirty: bool,
    /// The animated wallpapers on the card (gpuwall.rs): the connection's display, the card, the screens it
    /// draws, and whether it has failed (then the processor draws them).
    pub display_ptr: usize,
    gpu: Option<crate::gpuwall::Gpu>,
    gpu_bars: Vec<usize>,
    gpu_off: bool,
    lock_backdrops: Vec<usize>,
    ground_tx: Sender<(usize, crate::ground::Spec, u32, u32, Vec<u8>)>,
    ground_rx: Receiver<(usize, crate::ground::Spec, u32, u32, Vec<u8>)>,
    live: crate::ground::Live,
    /// The monitor in use when last asked (for sizes that follow its scale).
    focused_bar_cached: usize,
    launcher: crate::launch_ui::Host,
    launch_acts: Rc<RefCell<Vec<crate::launch_ui::Act>>>,
    icon_tx: Sender<Vec<(String, Pixels)>>,
    icon_rx: Receiver<Vec<(String, Pixels)>>,
    last_tick: Instant,
    last_frame: Instant,
    /// Panel surfaces to stop taking the pointer, at the next step.
    pending_input: Vec<usize>,
    wake: UnixStream,
    /// The lock screen, and logind's word (lock, unlock, sleep, wake).
    lock: crate::lock::Lock,
    /// Screen corners: (monitor, which, its window, its surface), and what
    /// they were made for, to know when to make them again.
    corners: Vec<(String, i32, crate::Corner, usize)>,
    /// When each pinned app was last started from the dock, by its key.
    launched: HashMap<String, Instant>,
    corners_for: Option<(Vec<(String, bool)>, u32, [bool; 4])>,
    lock_wanted: bool,
    logind: Receiver<&'static str>,
    battery_now: Option<(i32, bool)>,
}

impl App {
    pub fn new(shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, wake: UnixStream) -> App {
        let w = || wake.try_clone().expect("wake");
        let (hypr_tx, hypr_rx) = channel();
        hypr::listen(hypr_tx, w());
        let (daemon_tx, daemon_rx) = channel();
        let mut daemon = daemon::start(daemon_tx, w());
        // Hyprland forgets what Settings set (input, borders, gaps, motion,
        // displays, binds.lua) every time it starts: put it back, as
        // Quickshell's Devices.qml did. Nothing happens without the app.
        extras::spawn(&["hyprshell-settings", "--apply"]);
        let (media_tx, media_rx) = channel();
        let (media_cmd, media_cmd_rx) = channel();
        mpris::start(media_tx, media_cmd_rx, w());
        let (art_tx, art_rx) = channel();
        let (notify_tx, notify_rx) = channel();
        let (ready_tx, notify_ready) = channel();
        notify::start(notify_tx, w(), ready_tx, w());
        let (tray_tx, tray_rx) = channel();
        let (tray_cmd, tray_cmd_rx) = channel();
        tray::start(tray_tx, tray_cmd_rx, w());
        let (tool_tx, tool_rx) = channel();
        let (appmenu_tx, appmenu_rx) = channel();
        let (appmenu_cmd, appmenu_cmd_rx) = channel();
        appmenu::start(appmenu_tx, appmenu_cmd_rx, w());
        let (extras_tx, extras_rx) = channel();
        let (updates_now, updates_now_rx) = channel();
        extras::updates(extras_tx.clone(), updates_now_rx, w());
        extras::mail(extras_tx, w());
        crate::tzauto::start();

        let look = theme::load();
        let look_stamp = theme::modified();
        let raw = theme::raw();
        daemon.send(json!({ "cmd": "bt-hello" }));
        daemon.send(json!({
            "cmd": "usb-config",
            "automount": raw["usbAutomount"].as_bool().unwrap_or(true),
            "notify": raw["usbNotify"].as_bool().unwrap_or(true)
        }));

        let actions: Queue = Rc::new(RefCell::new(Vec::new()));

        // A bar, a panel layer and a dock on every monitor.
        let mut bars = Vec::new();
        let outputs: Vec<_> = shell.outputs.outputs().collect();
        for (i, output) in outputs.iter().enumerate() {
            let monitor = shell.outputs.info(output).and_then(|i| i.name).unwrap_or_default();
            let us = look.screen_scale(&monitor);
            let bar = Bar::new().expect("the bar");
            theme_into!(bar, &look, us);
            wire_bar(&bar, i, &actions);
            let height = (look.bar_height * us).round().max(1.0);
            let bar_surface = shell.add(qh, Some(output), &wl::Placement {
                // The Quickshell bar's namespace, so hyprland.lua's layer
                // rules (the blur behind it) apply to this one as well.
                namespace: "hyprshell:bar",
                layer: Layer::Top,
                anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
                width: 0,
                height: height as u32,
                exclusive: height as i32,
                keyboard: KeyboardInteractivity::None,
            });
            let panels = Panels::new().expect("the panels");
            let panel_window = crate::platform::take_adapter().expect("the panels' window");
            theme_into!(panels, &look, us);
            wire_panels(&panels, &actions);
            panels.set_user(user_name().into());
            // The wallpaper, under everything.
            let ground = shell.add_picture(qh, Some(output), &wl::Placement {
                namespace: "hyprshell:wallpaper",
                layer: Layer::Background,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                width: 0,
                height: 0,
                exclusive: -1,
                keyboard: KeyboardInteractivity::None,
            });
            // The dock, under everything on this monitor.
            let dock = crate::Dock::new().expect("the dock");
            wire_taskbar(&dock, i, &actions);
            theme_into!(dock, &look, us);
            dock.set_us(us);
            let dock_model: Rc<VecModel<crate::DockTileData>> = Rc::new(VecModel::default());
            dock.set_tiles(ModelRc::from(dock_model.clone()));
            dock.set_preview_scale(preview_scale(&theme::raw()));
            dock.set_magnify(dock_magnify(&theme::raw()));
            {
                let q = actions.clone();
                dock.on_activate(move |t, _| q.borrow_mut().push(Action::DockActivate(i, t as usize)));
                let q = actions.clone();
                dock.on_secondary(move |t, x| q.borrow_mut().push(Action::DockMenu(i, t as usize, x)));
                let q = actions.clone();
                dock.on_reorder(move |from, to| q.borrow_mut().push(Action::DockMove(i, from as usize, to as usize)));
                let q = actions.clone();
                dock.on_middle(move |t| q.borrow_mut().push(Action::DockMiddle(i, t as usize)));
                let q = actions.clone();
                dock.on_tile_hover(move |t, on, x| q.borrow_mut().push(Action::TileHover(i, t as usize, on, x)));
                let q = actions.clone();
                dock.on_preview_hover(move |on| q.borrow_mut().push(Action::PreviewHover(i, on)));
                let q = actions.clone();
                dock.on_preview_pick(move |k| q.borrow_mut().push(Action::PreviewPick(i, k as usize)));
                let q = actions.clone();
                dock.on_preview_close(move |k| q.borrow_mut().push(Action::PreviewClose(i, k as usize)));
                let q = actions.clone();
                dock.on_hovered(move |h| q.borrow_mut().push(Action::DockHover(i, h)));
            }
            let (geom, tile, icon, pad_h, pad_v, gap, label) = dock_geom(&raw, us);
            dock.set_tile(tile);
            dock.set_icon_size(icon);
            dock.set_pad_h(pad_h);
            dock.set_pad_v(pad_v);
            dock.set_gap(gap);
            dock.set_label_size(label);
            dock.set_left(geom.left);
            dock.set_taskbar(geom.taskbar);
            dock.set_tb_left(geom.tb_left);
            dock.set_pos(if geom.left { geom.edge } else { geom.head });
            let dock_surface = shell.add(qh, Some(output), &wl::Placement {
                namespace: "hyprshell:dock",
                layer: Layer::Top,
                anchor: if geom.left { Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT } else { Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT },
                width: if geom.left { (geom.head + geom.breadth + geom.edge) as u32 } else { 0 },
                height: if geom.left { 0 } else { (geom.head + geom.breadth + geom.edge) as u32 },
                exclusive: geom.exclusive,
                keyboard: KeyboardInteractivity::None,
            });
            bars.push(BarOn {
                bar,
                monitor,
                output: output.clone(),
                height,
                panels,
                panel_window,
                panel_surface: None,
                anim: PanelAnim::new(),
                closing: false,
                dock,
                dock_surface,
                dock_geom: geom,
                reveal: Spring::new(geom.head as f64),
                reveal_to: geom.head as f64,
                latch: false,
                hide_at: None,
                dock_tiles: Vec::new(),
                dock_model,
                dock_input: Vec::new(),
                over: false,
                fullscreen: false,
                applied_left: geom.left,
                applied: ((geom.head + geom.breadth + geom.edge) as u32, geom.exclusive),
                ground,
                ground_done: None,
                ground_busy: false,
                bar_surface,
                bar_slide: Spring::new(0.0),
                bar_to: 0.0,
                bar_latch: false,
                bar_hover_since: None,
                bar_hide_at: None,
                bar_applied: None,
            });
        }

        let toasts = Toasts::new().expect("the banners");
        let toast_window = crate::platform::take_adapter().expect("the banners' window");
        theme_into!(toasts, &look, 1.0);
        {
            let q = actions.clone();
            toasts.on_dismiss(move |id| q.borrow_mut().push(Action::NoteDismiss(id)));
            let q = actions.clone();
            toasts.on_act(move |id, k| q.borrow_mut().push(Action::NoteAct(id, k.to_string())));
            let q = actions.clone();
            toasts.on_hovered(move |h| q.borrow_mut().push(Action::ToastHover(h)));
        }

        let launch_acts = Rc::new(RefCell::new(Vec::new()));
        let launcher = crate::launch_ui::Host::new(launch_acts.clone());
        theme_into!(launcher.ui, &look, 1.0);
        let (icon_tx, icon_rx) = channel();

        let (ground_tx, ground_rx) = channel();
        let outcomes = std::sync::Arc::new(std::sync::Mutex::new(HashMap::new()));
        let (polkit_tx, polkit_rx) = channel();
        crate::polkit::start(polkit_tx, wake.try_clone().expect("wake"), outcomes.clone());
        let (said_tx, said_rx) = channel();
        let prompt = crate::PolkitPrompt::new().expect("the password prompt");
        let prompt_window = crate::platform::take_adapter().expect("the prompt's window");
        theme_into!(prompt, &look, 1.0);
        // -1 submit, -2 cancel, n ≥ 0 that user.
        let prompt_acts: Rc<RefCell<Vec<i32>>> = Rc::new(RefCell::new(Vec::new()));
        {
            let q = prompt_acts.clone();
            prompt.on_submit(move || q.borrow_mut().push(-1));
            let q = prompt_acts.clone();
            prompt.on_cancel(move || q.borrow_mut().push(-2));
            let q = prompt_acts.clone();
            prompt.on_pick_user(move |i| q.borrow_mut().push(i));
        }
        let switch_acts = Rc::new(RefCell::new(Vec::new()));
        let switcher = crate::switch_ui::Host::new(switch_acts.clone());
        theme_into!(switcher.ui, &look, 1.0);
        let over_acts = Rc::new(RefCell::new(Vec::new()));
        let overview = crate::overview::Host::new(over_acts.clone());
        theme_into!(overview.ui, &look, 1.0);
        let osd = crate::Osd::new().expect("the popup");
        let osd_window = crate::platform::take_adapter().expect("the popup's window");
        theme_into!(osd, &look, 1.0);

        let osk_acts_q = actions.clone();
        let mut app = App {
            switcher,
            switch_acts,
            overview,
            over_acts,
            osd,
            osd_window,
            osd_surface: None,
            osd_until: None,
            osd_springs: [Spring::new(24.0), Spring::new(0.0), Spring::new(0.86)],
            ident: Vec::new(),
            fx: crate::audiofx::Fx::new(),
            ident_until: None,
            launcher,
            prompt,
            prompt_window,
            prompt_surface: None,
            maker: crate::maker::Host::new(),
            thumbs: crate::thumbs::Thumbs::start(wake.try_clone().expect("wake"), 640),
            blur: crate::blur::Blur::new(),
            displays_at: None,
            auth: None,
            auth_queue: Vec::new(),
            auth_pw: None,
            auth_user: 0,
            outcomes,
            polkit_rx,
            said_tx,
            said_rx,
            pk_face: String::new(),
            pk_springs: [Spring::new(0.0), Spring::new(0.0), Spring::new(0.0), Spring::new(0.0)],
            pk_t0: Instant::now(),
            pk_last: Instant::now(),
            pk_end_at: None,
            prompt_acts,
            ground_spec: crate::ground::spec(&raw, look.dark),
            anim: crate::anim::Anim::start(wake.try_clone().expect("wake")),
            anim_key: String::new(),
            anim_still: Vec::new(),
            anim_checked: Instant::now() - Duration::from_secs(5),
            anim_dirty: true,
            display_ptr: 0,
            gpu: None,
            gpu_bars: Vec::new(),
            gpu_off: false,
            lock_backdrops: Vec::new(),
            ground_tx,
            ground_rx,
            live: crate::ground::Live::new(),
            focused_bar_cached: 0,
            clients: Vec::new(),
            active_addr: String::new(),
            active_class: String::new(),
            pinned: Vec::new(),
            dock_labels: HashMap::new(),
            prev_show: None,
            prev_pending: None,
            prev_close_at: None,
            prev_hover: None,
            prev_card_hover: false,
            prev_info: Vec::new(),
            pics: HashMap::new(),
            launcher_cover_at: None,
            launcher_covering: false,
            dock_hold_until: None,
            menu_for: None,
            menu_x: 0.0,
            icon_for: None,
            cc_pane: String::new(),
            asking: String::new(),
            asking_hidden: false,
            joining_secret: false,
            joining: String::new(),
            wifi_note: String::new(),
            bt_busy: String::new(),
            pairing: None,
            net_id: 0,
            launch_acts,
            icon_tx,
            icon_rx,
            actions,
            bars,
            open: None,
            toasts,
            toast_window,
            toast_surface: None,
            toast_list: Vec::new(),
            toast_hover: false,
            notes: Vec::new(),
            notify_conn: None,
            look,
            look_stamp,
            look_changed: theme::watch(&wake),
            wall_asked: String::new(),
            cursor: Default::default(),
            saver: Default::default(),
            wall_frame: std::sync::mpsc::channel(),
            sound: daemon::State { kbd_level: -1, ..Default::default() },
            night: (false, false, String::new()),
            night_at: None,
            idle_sent: String::new(),
            idle_holds: (false, false),
            keep_awake: false,
            wifi_want: None,
            shortcuts: shortcuts::Shortcuts::load(),
            applets: crate::applets::Applets::load(),
            applet_open: None,
            bar_plugins: crate::plugins::Plugins::new(),
            bar_sig: String::new(),
            bar_edit: false,
            bar_widths: HashMap::new(),
            bar_on_left: Vec::new(),
            bar_on_right: Vec::new(),
            edit_drag: None,
            edit_hint: -1.0,
            edit_removing: false,
            edit_ghost: None,
            palette_ghost: None,
            edit_bar: 0,
            tool_rx,
            tool_tx,
            tool_wake: std::sync::Arc::new(std::sync::Mutex::new(w())),
            greeter_sync: crate::greeter_sync::GreeterSync::new(),
            cc_shown: Vec::new(),
            gamma: None,
            displays: Vec::new(),
            ddc_asked: usize::MAX,
            gamma_refused: false,
            gamma_sent: String::new(),
            cal_sent: None,
            extra_dim: 1.0,
            dim_panel: String::new(),
            dim_restored: false,
            hist: Vec::new(),
            hist_total: 0,
            hist_asked: 0,
            hist_query: String::new(),
            hist_active: false,
            hist_sent: String::new(),
            idle_locked_due: None,
            can_set_profile: std::process::Command::new("powerprofilesctl").arg("list").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("performance")),
            daemon,
            media: mpris::Media::default(),
            media_cmd,
            art: (String::new(), None),
            eq: slint::Timer::default(),
            eq_tick: Rc::new(RefCell::new(0)),
            sharing: false,
            hypr_sharing: false,
            sharing_off_at: None,
            recording_shown: false,
            hypr_rx,
            overview_refresh: None,
            bad_custom: false,
            opened: HashMap::new(),
            updates_checked: None,
            updates_checking: false,
            osk: None,
            osk_acts: osk_acts_q,
            clip: (false, true, String::new(), Vec::new()),
            clip_query: String::new(),
            clip_sent: None,
            clip_thumbs: HashMap::new(),
            daemon_rx,
            media_rx,
            art_tx,
            art_rx,
            notify_rx,
            notify_ready,
            tray_rx,
            tray_cmd,
            appmenu_rx,
            appmenu_cmd,
            app_tops: Vec::new(),
            active_pid: 0,
            menu_top: -1,
            extras_rx,
            updates_now,
            tray_items: Vec::new(),
            menu_key: String::new(),
            menu_stack: Vec::new(),
            menu_entries: Vec::new(),
            menu_at: None,
            updates: Vec::new(),
            update_helper: String::new(),
            mail: None,
            month_offset: 0,
            last_tick: Instant::now() - Duration::from_secs(2),
            last_frame: Instant::now(),
            pending_input: Vec::new(),
            lock: crate::lock::Lock::new(&wake),
            corners: Vec::new(),
            launched: HashMap::new(),
            corners_for: None,
            // A shell that starts into a locked session (the last one ended while it was locked) locks again.
            lock_wanted: crate::lock::was_locked(),
            logind: crate::lock::watch_logind(&wake),
            battery_now: None,
            capture: crate::capture::Capture::new(&wake),
            snips: Vec::new(),
            snip_mode: "region".into(),
            snip_kind: crate::capture::Kind::Shot,
            snip_acts: Rc::new(RefCell::new(Vec::new())),
            wake,
        };
        // A face login at the login screen gave the keyring no password.
        crate::lock::keyring_unlock();
        app.refresh_hypr();
        app.refresh_look();
        app.refresh_second();
        app.refresh_session();
        app
    }

    /// How long the loop may sleep before something here is due.
    pub fn next_tick(&self) -> Duration {
        let mut d = Duration::from_secs(1).saturating_sub(self.last_tick.elapsed());
        if let Some(c) = self.cursor.due() {
            d = d.min(c);
        }
        for (_, until) in &self.toast_list {
            if let Some(t) = until {
                d = d.min(t.saturating_duration_since(Instant::now()));
            }
        }
        // A frame's time while a panel moves.
        if self.bars.iter().any(|b| b.anim.moving() || b.reveal.moving || b.hide_at.is_some()) || self.launcher.moving() || self.dock_hold_until.is_some() || self.launcher_cover_at.is_some() || self.prev_pending.is_some() || self.prev_close_at.is_some() {
            d = d.min(Duration::from_millis(7));
        }
        if let Some(t) = self.switcher.next_due() {
            d = d.min(t);
        }
        // The next frame of an animated wallpaper on the card.
        if let Some(t) = self.gpu.as_ref().and_then(|g| g.next_due()) {
            d = d.min(t);
        }
        if self.osd_until.is_some() || self.osd_springs.iter().any(|s| s.moving) {
            d = d.min(Duration::from_millis(7));
        }
        if let Some(t) = self.ident_until {
            d = d.min(t.saturating_duration_since(Instant::now()));
        }
        if self.bars_moving() {
            d = d.min(Duration::from_millis(7));
        }
        // The admin prompt's face, as it looks, finds or misses.
        if self.polkit_face_busy() {
            d = d.min(Duration::from_millis(16));
        }
        // The lock screen's springs, the face glyph, PAM's answers.
        if self.lock.busy() {
            d = d.min(Duration::from_millis(16));
        }
        d.max(Duration::from_millis(1))
    }

    // ── what arrived ─────────────────────────────────────────────────────

    pub fn step(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        // Hyprland: workspaces, focus, screen sharing.
        let mut hypr_changed = false;
        while let Ok(line) = self.hypr_rx.try_recv() {
            hypr_changed = true;
            // A reload puts hyprland.lua's values back under the battery saver.
            if line.starts_with("configreloaded") {
                // A reload puts everything Settings had sent (mouse, touchpad, animations, each
                // screen's mode, scale and position) back to the config's defaults: send it all again.
                self.displays_at = Some(Instant::now() + Duration::from_millis(1200));
                self.saver.reloaded();
                self.sync_saver();
            }
            if self.overview.open && ["movewindow", "openwindow", "closewindow", "workspace", "createworkspace", "destroyworkspace", "changefloatingmode"].iter().any(|k| line.starts_with(k)) {
                self.overview_refresh = Some(Instant::now() + Duration::from_millis(120));
            }
            // An app's own minimise button (the shell's Hyprland plugin
            // passes it on), or a taskbar's request: "ADDRESS,1" puts it
            // away, "ADDRESS,0" brings it back.
            // When each window opened: an app that starts out asking to be
            // maximised is left as the layout has it.
            // A screen added, removed or woken: Hyprland gives it its automatic scale again, so
            // what Settings holds for it (scale, colour, position) is sent again a moment after.
            if line.starts_with("monitoradded") || line.starts_with("monitorremoved") {
                self.displays_at = Some(Instant::now() + Duration::from_millis(1500));
            }
            if let Some(d) = line.strip_prefix("openwindow>>") {
                if let Some(a) = d.split(',').next() {
                    self.opened.retain(|_, t| t.elapsed() < Duration::from_secs(10));
                    self.opened.insert(a.trim().trim_start_matches("0x").to_string(), Instant::now());
                }
            }
            // An app's own maximise button (the plugin passes the request
            // on; Hyprland itself ignores it): fill the screen above the
            // bar and dock, or give it back.
            if let Some(d) = line.strip_prefix("maximize>>") {
                if let Some((addr, state)) = d.split_once(',') {
                    let key = addr.trim().trim_start_matches("0x");
                    let fresh = self.opened.get(key).is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
                    if !fresh {
                        let sel = hypr::lua_str(&format!("address:0x{key}"));
                        let action = if state.trim() == "0" { "unset" } else { "set" };
                        hypr::dispatch(
                            &format!("hl.dsp.window.fullscreen({{ mode = \"maximized\", action = \"{action}\", window = {sel} }})"),
                            "fullscreen 1",
                        );
                    }
                }
            }
            if let Some(d) = line.strip_prefix("minimized>>") {
                if let Some((addr, state)) = d.split_once(',') {
                    let addr = format!("0x{}", addr.trim().trim_start_matches("0x"));
                    if state.trim() == "0" {
                        let ws = hypr::json("j/activeworkspace")["id"].as_i64().unwrap_or(1);
                        crate::dock::focus(&addr, true, ws);
                    } else {
                        crate::dock::minimise(&addr);
                    }
                }
            }
            if let Some(d) = line.strip_prefix("screencast>>") {
                if d.starts_with('1') {
                    self.hypr_sharing = true;
                    self.sharing_off_at = None;
                    self.update_sharing();
                } else if self.hypr_sharing {
                    // Only once it has stayed stopped for a moment.
                    self.sharing_off_at = Some(Instant::now() + Duration::from_secs(2));
                }
            }
        }
        if hypr_changed {
            self.refresh_hypr();
        }
        for (pic, x, y) in std::mem::take(&mut shell.desktop_clicks) {
            if let Some(bar) = self.bars.iter().position(|b| b.ground == pic) {
                self.desktop_menu(shell, qh, bar, x as f32, y as f32);
            }
        }
        if self.overview_refresh.is_some_and(|t| Instant::now() >= t) {
            self.overview_refresh = None;
            if self.overview.open {
                let bar = self.focused_bar();
                let monitor = self.bars.get(bar).map(|b| b.monitor.clone()).unwrap_or_default();
                let us = self.look.screen_scale(&monitor);
                let (ws, _, _, _) = slots_for(&monitor);
                let slots: Vec<(i64, bool)> = ws.iter().map(|w| (w.id as i64, w.focused)).collect();
                let ids = self.overview.open(&monitor, us, &slots);
                self.thumbs.ask(self.overview.missing(ids));
            }
        }

        // The daemon.
        let mut changed = false;
        let mut fx_due = false;
        while let Ok(ev) = self.daemon_rx.try_recv() {
            fx_due |= self.fx.event(&ev);
            if ev["ev"] == "cmd" {
                if let Some(line) = ev["line"].as_str() {
                    self.command(shell, qh, line);
                }
                continue;
            }
            match ev["ev"].as_str() {
                Some("clip") => {
                    self.clip = (
                        ev["available"].as_bool().unwrap_or(false),
                        ev["enabled"].as_bool().unwrap_or(true),
                        ev["error"].as_str().unwrap_or("").to_string(),
                        ev["entries"].as_array().cloned().unwrap_or_default(),
                    );
                    self.refresh_clip();
                    continue;
                }
                // Accent from wallpaper: the daemon's colours for the picture
                // asked about (a late answer about another one is dropped).
                Some("wp-accent") => {
                    if ev["path"].as_str() == Some(self.wall_asked.as_str()) {
                        let (light, dark) = (ev["light"].as_str().unwrap_or(""), ev["dark"].as_str().unwrap_or(""));
                        if ev["error"].is_string() || light.is_empty() || dark.is_empty() {
                            eprintln!("accent from wallpaper: {}", ev["error"].as_str().unwrap_or("no colour"));
                            theme::set("wallAccentLight", json!(""));
                            theme::set("wallAccentDark", json!(""));
                        } else {
                            theme::set("wallAccentLight", json!(light));
                            theme::set("wallAccentDark", json!(dark));
                        }
                        theme::set("wallAccentFor", json!(self.wall_source_key()));
                    }
                    continue;
                }
                Some("net-done") => {
                    // A join that was asked for on the password screen stays on
                    // it when it fails, with the reason; when it works the
                    // screen goes and so does the password.
                    let ok = ev["ok"] == true;
                    if !ok {
                        let e = friendly_net_error(ev["error"].as_str().unwrap_or(""), self.joining_secret);
                        self.wifi_note = if self.joining.is_empty() || self.joining_secret { e } else { format!("Couldn't join {}: {e}", self.joining) };
                    } else {
                        self.wifi_note.clear();
                        if self.joining_secret {
                            self.asking.clear();
                            self.asking_hidden = false;
                            for b in &self.bars {
                                b.panels.set_secret("".into());
                                b.panels.set_hidden_name("".into());
                            }
                        }
                    }
                    self.joining.clear();
                    self.joining_secret = false;
                    self.refresh_lists();
                    continue;
                }
                Some("bt-done") | Some("bt-error") => {
                    self.bt_busy.clear();
                    self.refresh_lists();
                    if ev["ev"] == "bt-done" {
                        continue;
                    }
                }
                Some("bt-request") => {
                    let id = ev["id"].as_u64().unwrap_or(0);
                    let name = ev["name"].as_str().unwrap_or("A device").to_string();
                    match ev["kind"].as_str().unwrap_or("") {
                        "confirm" | "authorize" | "service" => {
                            self.pairing = Some((id, name, ev["passkey"].as_str().unwrap_or("").to_string()));
                        }
                        // Typing a PIN in isn't here yet: turned down, so
                        // the device doesn't wait.
                        _ => {
                            self.daemon.send(json!({ "cmd": "bt-reply", "id": id, "accept": false }));
                            self.wifi_note.clear();
                        }
                    }
                    self.refresh_lists();
                    continue;
                }
                Some("bt-cancel") => {
                    self.pairing = None;
                    self.refresh_lists();
                    continue;
                }
                // The gamma module's report (NightLight.qml's onEvent).
                // The monitors it can dim, apart from the laptop's own (Monitors.qml).
                Some("ddc") => {
                    let saved = self.monitor_dims();
                    self.displays = ev["displays"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|d| {
                            let out = d["output"].as_str().unwrap_or("").to_string();
                            let ddc = d["method"].as_str() == Some("ddc");
                            let dim = saved.get(&out).copied();
                            let value = if !ddc { dim.unwrap_or(1.0) } else { ddc_slider(d["value"].as_f64().unwrap_or(0.0), dim) };
                            (out.clone(), d["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&out).to_string(), ddc, value)
                        })
                        .collect();
                    self.refresh_sound();
                    continue;
                }
                Some("gamma") => {
                    let active = ev["active"] == true;
                    if ev["available"] == false && active && !self.gamma_refused {
                        // It can't hold the colours: the programs that can are used instead.
                        self.gamma_refused = true;
                        self.night_at = None;
                    }
                    self.gamma = Some(ev.clone());
                    self.refresh_sound();
                    continue;
                }
                Some("nh-results") => {
                    if ev["id"].as_u64() == Some(self.hist_asked) {
                        self.hist = ev["entries"].as_array().cloned().unwrap_or_default();
                        self.hist_total = ev["total"].as_i64().unwrap_or(0) as i32;
                        self.publish_history();
                    }
                    continue;
                }
                Some("nh-changed") => {
                    self.hist_total = ev["total"].as_i64().unwrap_or(0) as i32;
                    if self.hist_active {
                        self.hist_search();
                    } else {
                        self.publish_history();
                    }
                    continue;
                }
                // The idle module: after a while untouched (Idle.qml's onEvent).
                Some("idle-action") => {
                    match ev["action"].as_str().unwrap_or("") {
                        "lock" => {
                            self.lock_wanted = true;
                            self.idle_locked_due = Some(Instant::now() + Duration::from_millis(400));
                        }
                        "screen-off" => hypr::dispatch("hl.dsp.dpms({ action = \"off\" })", "dpms off"),
                        "screen-on" => hypr::dispatch("hl.dsp.dpms({ action = \"on\" })", "dpms on"),
                        _ => {}
                    }
                    continue;
                }
                _ => {}
            }
            if ev["ev"] == "calc" {
                let q = ev["query"].as_str().unwrap_or("").to_string();
                self.launcher.calc_result(&q, ev["result"].as_str().map(str::to_string));
                continue;
            }
            if ev["ev"] == "fs-results" {
                let q = ev["query"].as_str().unwrap_or("").to_string();
                let list = ev["results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
                        (s("path"), s("name"), s("dir"), r["isDir"] == true)
                    })
                    .collect();
                self.launcher.file_results(&q, list);
                continue;
            }
            if ev["ev"] == "usb-open" {
                if let Some(m) = ev["mount"].as_str() {
                    extras::spawn(&["xdg-open", m]);
                }
                continue;
            }
            changed |= daemon::apply(&mut self.sound, &ev);
        }
        if fx_due {
            self.fx.sync(&theme::raw(), &mut self.daemon);
        }
        if changed {
            self.refresh_lists();
            self.refresh_sound();
            self.refresh_privacy();
            self.refresh_drives();
        }

        // What's playing.
        let mut media_changed = false;
        while let Ok(m) = self.media_rx.try_recv() {
            self.media = m;
            media_changed = true;
        }
        while let Ok((url, px)) = self.art_rx.try_recv() {
            if url == self.media.art {
                self.art = (url, px.map(slint::Image::from_rgba8));
                media_changed = true;
            }
        }
        if media_changed {
            self.refresh_media();
        }

        // Notifications.
        if let Ok(c) = self.notify_ready.try_recv() {
            self.notify_conn = Some(c);
        }
        let mut notes_changed = false;
        while let Ok(ev) = self.notify_rx.try_recv() {
            notes_changed = true;
            match ev {
                notify::Event::Note(n) => self.incoming(n),
                notify::Event::Close(id) => {
                    self.forget(id);
                    if let Some(c) = &self.notify_conn {
                        notify::signal_closed(c, id, 3);
                    }
                }
            }
        }
        if notes_changed {
            self.refresh_notes(shell, qh);
        }

        // The tray.
        while let Ok(ev) = self.tray_rx.try_recv() {
            match ev {
                tray::Event::Items(items) => {
                    self.tray_items = items;
                    self.refresh_tray();
                }
                tray::Event::Menu { key, heading, nested, entries } => self.show_menu(shell, qh, key, heading, nested, entries),
            }
        }

        // A tool button's run came back.
        while let Ok((id, var, out)) = self.tool_rx.try_recv() {
            if let Some(o) = out {
                self.applets.tool_done(&id, &var, &o);
            }
            if self.applet_open.as_deref() == Some(id.as_str()) {
                self.refresh_applet(true);
            }
        }

        // The focused app's own menus.
        while let Ok(ev) = self.appmenu_rx.try_recv() {
            match ev {
                appmenu::Event::Tops(tops) => {
                    if std::env::var_os("HYPRSHELL_APPMENU_LOG").is_some() {
                        eprintln!("app menu: {}", tops.iter().map(|t| t.label.as_str()).collect::<Vec<_>>().join(" | "));
                    }
                    self.app_tops = tops;
                    self.refresh_app_tops();
                }
                appmenu::Event::Menu { heading, nested, entries } => self.show_menu(shell, qh, "app:menu".into(), heading, nested, entries),
            }
        }

        // Updates, Mail.
        while let Ok(ev) = self.extras_rx.try_recv() {
            match ev {
                extras::Event::Updates { names, helper } => {
                    self.updates_checked = Some(Instant::now());
                    self.updates_checking = false;
                    self.updates = names;
                    self.update_helper = helper;
                }
                extras::Event::Mail(n) => self.mail = n,
            }
            self.refresh_extras();
        }

        // The keyboard arrived on the launcher: typing goes to the search box.
        for id in std::mem::take(&mut shell.entered) {
            if self.launcher.surface == Some(id) && self.launcher.is_open() {
                self.launcher.ui.invoke_focus_field();
            }
        }

        // Esc on a panel.
        for (id, _) in std::mem::take(&mut shell.keys) {
            if self.maker.surface == Some(id) {
                self.close_maker(shell);
            }
            if self.bars.iter().any(|b| b.panel_surface == Some(id)) {
                self.close_panel();
            }
        }

        // The banners' surface follows their height once they are laid out
        // at their real width.
        if let Some(id) = self.toast_surface {
            let h = (self.toasts.get_wanted_height().ceil() as u32).max(1);
            shell.resize(id, 376 + 12, h);
        }

        // Banners that have had their time.
        if !self.toast_hover {
            let now = Instant::now();
            let before = self.toast_list.len();
            self.toast_list.retain(|(_, until)| until.is_none_or(|t| t > now));
            if self.toast_list.len() != before {
                self.refresh_toasts(shell, qh);
            }
        }

        for id in std::mem::take(&mut self.pending_input) {
            shell.set_input(id, false);
        }

        // The panels' springs, a step each frame; a panel surface goes once
        // its panel has faded out.
        let dt = self.last_frame.elapsed().as_secs_f64();
        self.last_frame = Instant::now();
        let m = self.look.motion;
        for b in &mut self.bars {
            if b.anim.moving() {
                b.anim.step(dt, &m);
                b.anim.apply(&b.panels);
            }
            if b.closing && !b.anim.moving() {
                // (panels)
                b.closing = false;
                b.panels.set_which("".into());
                if let Some(id) = b.panel_surface.take() {
                    shell.remove(id);
                }
            }
        }

        self.step_docks(shell, dt);
        self.step_bars(shell, dt);
        self.step_corners(shell, qh);
        self.step_lock(shell, qh, dt);
        self.step_ground(shell, qh);
        self.step_polkit(shell, qh);
        self.step_switcher(shell, qh);
        self.step_overview(shell, qh);
        self.step_capture(shell, qh);
        self.wall_frames();
        if self.cursor.due().is_some_and(|d| d.is_zero()) {
            self.cursor.step(&self.look, &theme::raw());
        }
        self.step_osd(shell, dt);
        if self.ident_until.is_some_and(|t| Instant::now() >= t) {
            self.ident_until = None;
            for (_, id) in self.ident.drain(..) {
                shell.remove(id);
            }
        }

        // The launcher: its springs, its icons, and its surface once it has
        // gone.
        if self.launcher.moving() {
            self.launcher.step(dt, &m);
        }
        if self.launcher.closing && !self.launcher.moving() {
            self.launcher.closing = false;
            self.launcher.reset_springs();
            self.launcher_covering = false;
            self.launcher_cover_at = None;
            if let Some(id) = self.launcher.surface.take() {
                shell.remove(id);
            }
        }
        while let Ok(icons) = self.icon_rx.try_recv() {
            self.launcher.add_icons(icons);
        }

        let theme_now = self.look_changed.swap(false, std::sync::atomic::Ordering::SeqCst);
        if theme_now || self.last_tick.elapsed() >= Duration::from_secs(1) {
            let tick = self.last_tick.elapsed() >= Duration::from_secs(1);
            if tick {
                self.last_tick = Instant::now();
            }
            self.fx.sync(&theme::raw(), &mut self.daemon);
            self.clip_sync();
            let stamp = theme::modified();
            if stamp != self.look_stamp {
                self.look_stamp = stamp;
                self.look = theme::load();
                if self.saver.calm {
                    self.look.motion.speed = 0.0;
                }
                self.refresh_look();
                self.refresh_extras();
                // Settings → Power may have changed what the saver does.
                self.sync_saver();
            }
            if tick {
                self.refresh_second();
                self.live.tick();
            }
        }
    }

    // ── refreshing what is shown ─────────────────────────────────────────

    fn refresh_hypr(&mut self) {
        for b in &self.bars {
            let (ws, class, title, has) = slots_for(&b.monitor);
            b.bar.set_workspaces(model(ws));
            b.bar.set_app_class(SharedString::from(class));
            b.bar.set_window_title(SharedString::from(title));
            b.bar.set_has_client(has);
        }
        self.refresh_dock();
    }

    /// The docks' windows and tiles, from Hyprland now.
    fn refresh_dock(&mut self) {
        self.clients = crate::dock::clients();
        let active = hypr::json("j/activewindow");
        self.active_addr = active["address"].as_str().unwrap_or("").to_string();
        self.active_class = active["class"].as_str().unwrap_or("").to_string();
        let pid = active["pid"].as_i64().unwrap_or(0) as i32;
        if pid != self.active_pid {
            self.active_pid = pid;
            let _ = self.appmenu_cmd.send(appmenu::Cmd::Focus(pid));
        }
        self.dock_tiles();
    }

    /// The tiles as they stand (Start lit while the launcher is open).
    fn dock_tiles(&mut self) {
        use crate::dock::Tile;
        let raw = theme::raw();
        self.pinned = crate::launcher::pinned(&raw);
        let scope_all = raw["dockScope"].as_str() == Some("all");
        let desktop = raw["dockDesktopTile"].as_bool().unwrap_or(true);
        let taskbar = raw["dockStyle"].as_str() == Some("taskbar");
        let labels = raw["dockLabels"].as_bool().unwrap_or(true) && raw["dockPosition"].as_str() != Some("Left");
        let launcher_open = self.launcher.is_open();
        for b in &mut self.bars {
            let shown = crate::dock::shown_on(&self.clients, &b.monitor, scope_all);
            b.fullscreen = shown.iter().any(|c| c.fullscreen == 2 && !c.minimised);
            let tiles = crate::dock::tiles(&self.pinned, &shown, desktop, taskbar);
            let count = |n: usize| match n {
                0 => "not running".to_string(),
                1 => "1 window".to_string(),
                n => format!("{n} windows"),
            };
            let rows: Vec<crate::DockTileData> = tiles
                .iter()
                .map(|t| {
                    let mut d = crate::DockTileData {
                        kind: "app".into(),
                        label: "".into(),
                        sub: "".into(),
                        glyph: crate::glyphs::glyph("square"),
                        windows: 0,
                        active: false,
                        accent: false,
                        named: false,
                    };
                    match t {
                        Tile::Start => {
                            d.kind = "start".into();
                            d.label = "Start".into();
                            d.sub = "super".into();
                            d.glyph = crate::glyphs::glyph("grid");
                            d.accent = launcher_open;
                            d.active = launcher_open;
                        }
                        Tile::Divider => d.kind = "divider".into(),
                        Tile::Search => {
                            d.kind = "search".into();
                            d.label = "Search".into();
                            d.glyph = crate::glyphs::glyph("search");
                        }
                        Tile::Pin { index, windows } => {
                            let p = &self.pinned[*index];
                            d.kind = "pin".into();
                            d.label = p.label.clone().into();
                            d.sub = count(windows.len()).into();
                            d.glyph = crate::glyphs::glyph(&p.icon);
                            d.windows = windows.len() as i32;
                            d.active = !self.active_class.is_empty() && windows.contains(&self.active_addr);
                            d.named = d.active && labels;
                        }
                        Tile::App { class, windows } => {
                            let label = self
                                .dock_labels
                                .entry(class.clone())
                                .or_insert_with(|| crate::dock::label_for(class))
                                .clone();
                            d.label = label.into();
                            d.sub = "not pinned".into();
                            d.glyph = crate::glyphs::glyph(crate::launcher::glyph_for_class(class));
                            d.windows = windows.len() as i32;
                            d.active = windows.contains(&self.active_addr);
                            d.named = d.active && labels;
                        }
                        Tile::Desktop => {
                            d.kind = "desktop".into();
                            d.label = "Show desktop".into();
                            d.sub = "toggle".into();
                            d.glyph = crate::glyphs::glyph("minus");
                        }
                    }
                    d
                })
                .collect();
            if slint::Model::row_count(&*b.dock_model) == rows.len() {
                for (i, r) in rows.into_iter().enumerate() {
                    if slint::Model::row_data(&*b.dock_model, i).as_ref() != Some(&r) {
                        slint::Model::set_row_data(&*b.dock_model, i, r);
                    }
                }
            } else {
                b.dock_model.set_vec(rows);
            }
            b.dock_tiles = tiles;
        }
        self.publish_dock_targets();
    }

    /// Where each window's dock icon is on the screen, for the minimise animation to shrink
    /// into. Only for a dock along the bottom edge that is showing.
    fn publish_dock_targets(&self) {
        use crate::dock::Tile;
        let monitors = hypr::json("j/monitors");
        let mut out: Vec<(String, (f64, f64))> = Vec::new();
        for b in &self.bars {
            // A dock down the left edge has no icon along the bottom to aim at.
            if b.dock_geom.left {
                continue;
            }
            let Some(m) = monitors.as_array().and_then(|a| a.iter().find(|m| m["name"].as_str() == Some(b.monitor.as_str()))) else { continue };
            let scale = m["scale"].as_f64().unwrap_or(1.0).max(0.1);
            let (mx, my, mh) = (m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0), m["height"].as_f64().unwrap_or(0.0) / scale);
            let (tile, gap) = (b.dock.get_tile() as f64, b.dock.get_gap() as f64);
            let (row_x, row_y, win_h) = (b.dock.get_row_x() as f64, b.dock.get_row_y() as f64, b.dock.get_win_h() as f64);
            let mut x = row_x;
            for t in &b.dock_tiles {
                let width = if matches!(t, Tile::Divider) { 7.0 } else { tile };
                if let Tile::Pin { windows, .. } | Tile::App { windows, .. } = t {
                    // Where the icon is when the dock shows: its row sits the dock's gap above the
                    // screen's bottom edge (the taskbar's, none), whether or not it is tucked away.
                    let _ = (row_y, win_h);
                    let centre = (mx + x + width / 2.0, my + mh - b.dock_geom.edge as f64 - b.dock_geom.breadth as f64 / 2.0);
                    for w in windows {
                        out.push((w.clone(), centre));
                    }
                }
                x += width + gap;
            }
        }
        crate::dock::set_targets(out);
    }

    /// Each frame: where each dock's pill should be, the spring taking it
    /// there, which layer it's on, and where it takes the pointer.
    fn step_docks(&mut self, shell: &mut wl::Shell, dt: f64) {
        let m = self.look.motion;
        // The launcher is on this dock's screen: opening, open, or shrinking back into the
        // dock (not when it is leaving as itself, nor once the Start tile's hold has run out).
        let launcher_here = if self.launcher.surface.is_some() && !(self.launcher.closing && self.launcher.leaving_whole) { Some(self.focused_bar_cached) } else { None };
        let now = Instant::now();
        if self.launcher_cover_at.is_some_and(|t| now >= t) {
            self.launcher_cover_at = None;
            self.launcher_covering = true;
        }
        let covering = self.launcher_covering && self.launcher.morphing && self.launcher.surface.is_some();
        let held = self.dock_hold_until.is_some_and(|t| now < t);
        if !held {
            self.dock_hold_until = None;
        }
        let focused = self.focused_bar_cached;
        let mut close_prev = false;
        if self.prev_pending.is_some_and(|p| now >= p.0) {
            if let Some((_, bar, t, x)) = self.prev_pending.take() {
                if self.prev_hover == Some((bar, t)) {
                    self.show_preview(bar, t, x);
                }
            }
        }
        if self.prev_close_at.is_some_and(|t| now >= t) {
            self.prev_close_at = None;
            if self.prev_hover.is_none() && !self.prev_card_hover {
                self.close_preview();
            }
        }
        let card_held = self.prev_card_hover;
        // A panel (calendar, notifications, control center…) open on this screen keeps the dock
        // — the taskbar — in view until it has closed.
        let panel_on = self.open.as_ref().map(|o| o.0);
        for (i, b) in self.bars.iter_mut().enumerate() {
            if b.hide_at.is_some_and(|t| now >= t) && !card_held {
                b.hide_at = None;
                b.latch = false;
            }
            let g = b.dock_geom;
            let hides = g.hides || b.fullscreen;
            let revealed = !hides || b.latch || launcher_here == Some(i) || (held && focused == i) || panel_on == Some(i) || b.panel_surface.is_some() || b.dock.get_dragging();
            b.dock.set_covered(covering && focused == i);
            if !revealed && b.dock.get_preview_open() || (launcher_here == Some(i) && self.prev_show.is_some()) {
                close_prev = true;
            }
            // Where the pill's near edge goes: its top at the bottom (the room above is
            // for the names), its left edge on the left, sliding off the screen to hide.
            let to = match (g.left, revealed) {
                (false, true) => g.head as f64,
                (false, false) => (g.head + g.breadth + 20.0) as f64,
                (true, true) => g.edge as f64,
                (true, false) => -((g.breadth + 20.0) as f64),
            };
            if to != b.reveal_to {
                b.reveal_to = to;
                if revealed {
                    b.reveal.go(to, 380.0, 0.7, &m);
                } else {
                    b.reveal.go(to, 260.0, 0.0, &m);
                }
            }
            if b.reveal.moving {
                b.reveal.step(dt, &m);
            }
            b.dock.set_pos(b.reveal.value as f32);
            // Over a fullscreen window it takes the overlay layer and keeps
            // no room; otherwise the top layer and its strip.
            let want = ((g.head + g.breadth + g.edge) as u32, g.exclusive);
            if g.left != b.applied_left {
                b.applied_left = g.left;
                let size = (g.head + g.breadth + g.edge) as u32;
                shell.set_anchor(b.dock_surface, if g.left { Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT } else { Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT }, if g.left { size } else { 0 }, if g.left { 0 } else { size });
            }
            if want != b.applied {
                b.applied = want;
                if g.left {
                    shell.resize(b.dock_surface, want.0, 0);
                } else {
                    shell.resize(b.dock_surface, 0, want.0);
                }
                if !b.over {
                    shell.set_layer(b.dock_surface, Layer::Top, want.1);
                }
            }
            if b.fullscreen != b.over {
                b.over = b.fullscreen;
                let (layer, ex) = if b.over { (Layer::Overlay, 0) } else { (Layer::Top, g.exclusive) };
                shell.set_layer(b.dock_surface, layer, ex);
            }
            let total = (g.head + g.breadth + g.edge) as i32;
            // While hidden, the strip along the edge that brings it back — not under a fullscreen window
            // unless Settings says the dock may come over it (Dock.qml's edgeStrip).
            let edge_strip = |r: Vec<(i32, i32, i32, i32)>| if b.fullscreen && !self.look.dock_over_fullscreen { Vec::new() } else { r };
            let mut input: Vec<(i32, i32, i32, i32)> = if g.left {
                if revealed {
                    let (y, h) = (b.dock.get_pill_y() as i32, b.dock.get_pill_height() as i32);
                    let x = b.reveal.value as i32;
                    vec![(0, y - 40, total.min(x + b.dock.get_pill_width() as i32 + 40), h + 80)]
                } else {
                    edge_strip(vec![(0, 0, 3, 100_000)])
                }
            } else if revealed {
                let (x, w) = (b.dock.get_pill_x() as i32, b.dock.get_pill_width() as i32);
                let y = b.reveal.value as i32;
                vec![(x - 40, y, w + 80, total - y)]
            } else {
                edge_strip(vec![(0, total - 3, 100_000, 3)])
            };
            // Over the pill, the preview card where it is showing.
            if b.dock.get_preview_open() && revealed {
                input.push((b.dock.get_card_x() as i32, b.dock.get_card_y() as i32, b.dock.get_card_w().ceil() as i32, b.dock.get_card_h().ceil() as i32));
            }
            if input != b.dock_input {
                b.dock_input = input.clone();
                shell.set_input_rects(b.dock_surface, &input);
            }
        }
        if close_prev {
            self.close_preview();
        }
    }

    /// The bar's auto-hide (Bar.qml): out while the pointer is on it — once
    /// it has rested on the top edge for barRevealDelay ms, and until it
    /// has been away from it for 420 — while one of its panels is open, and
    /// while the launcher is open with the dock hidden too; otherwise slid
    /// up, keeping no room, taking clicks only along the very top.
    fn step_bars(&mut self, shell: &mut wl::Shell, dt: f64) {
        let m = self.look.motion;
        // No top bar in taskbar mode: it is away for good, keeping no room and taking no clicks.
        let taskbar = self.look.taskbar;
        let (auto, dock_hides) = (self.look.bar_auto_hide || taskbar, self.look.dock_auto_hide);
        let delay = Duration::from_millis(self.look.bar_reveal_delay);
        let open_on = self.open.as_ref().map(|o| o.0);
        let editing = self.bar_edit;
        let launcher_on = self.launcher.is_open().then_some(self.focused_bar_cached);
        let now = Instant::now();
        let pointer = shell.pointer_on;
        let pointer_y = shell.pointer_at.1;
        for (i, b) in self.bars.iter_mut().enumerate() {
            // A panel covers the bar while it is open (and as it fades): the
            // pointer still along the bar's strip counts as being on the bar,
            // so closing a menu doesn't drop the bar from under it.
            let on_panel_strip = b.panel_surface.is_some() && pointer == b.panel_surface && pointer_y <= b.height + 8.0;
            let hovered = pointer == Some(b.bar_surface) || on_panel_strip;
            if hovered {
                b.bar_hide_at = None;
                if !b.bar_latch {
                    let since = *b.bar_hover_since.get_or_insert(now);
                    if delay.is_zero() || now - since >= delay {
                        b.bar_latch = true;
                    }
                }
            } else {
                b.bar_hover_since = None;
                if b.bar_latch && b.bar_hide_at.is_none() {
                    b.bar_hide_at = Some(now + Duration::from_millis(420));
                }
                if b.bar_hide_at.is_some_and(|t| now >= t) {
                    b.bar_hide_at = None;
                    b.bar_latch = false;
                }
            }
            // The launcher open over a fullscreen window: the bar comes over it too (on the overlay
            // layer, keeping no room), and goes back when the launcher closes.
            let over_fs = b.fullscreen && launcher_on == Some(i) && !taskbar;
            let revealed = !self.lock.active
                && !taskbar
                && (!auto || editing || b.bar_latch || open_on == Some(i) || (dock_hides && launcher_on == Some(i)) || over_fs);
            let to = if revealed { 0.0 } else { -(b.height as f64) - 4.0 };
            if to != b.bar_to {
                b.bar_to = to;
                if revealed {
                    b.bar_slide.go(to, 340.0, 0.6, &m);
                } else {
                    b.bar_slide.go(to, 260.0, 0.0, &m);
                }
            }
            if b.bar_slide.moving {
                b.bar_slide.step(dt, &m);
            }
            b.bar.set_slide(b.bar_slide.value as f32);
            // No room kept while it hides; clicks only along the top while away.
            let want = (if auto || over_fs { 0 } else { b.height as i32 }, revealed, over_fs);
            if b.bar_applied != Some(want) {
                b.bar_applied = Some(want);
                shell.set_layer(b.bar_surface, if over_fs { Layer::Overlay } else { Layer::Top }, want.0);
                shell.set_input_rect(b.bar_surface, if revealed { Some((0, 0, 100_000, b.height as i32)) } else if taskbar { None } else { Some((0, 0, 100_000, 3)) });
            }
        }
    }

    /// Screen corners (modules/corners/ScreenCorners.qml): a small black
    /// surface in each corner chosen, on the overlay layer over everything,
    /// the pointer kept out of them; on the built-in screen or on all of them; away
    /// while a window is fullscreen there, if Settings says so.
    fn step_corners(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        let l = &self.look;
        let r = l.corner_radius;
        let screens: Vec<(String, bool)> = self
            .bars
            .iter()
            .filter(|b| {
                let builtin = ["eDP", "LVDS", "DSI"].iter().any(|p| b.monitor.starts_with(p));
                l.corners && r > 0 && (l.corners_all || builtin) && (l.corners_fullscreen || !b.fullscreen)
            })
            .map(|b| (b.monitor.clone(), true))
            .collect();
        let want = (screens, r, l.corner_on);
        if self.corners_for.as_ref() == Some(&want) {
            return;
        }
        for (_, _, _, id) in self.corners.drain(..) {
            shell.guards.remove(&id);
            shell.remove(id);
        }
        for (monitor, _) in &want.0 {
            let Some(output) = self.bars.iter().find(|b| &b.monitor == monitor).map(|b| b.output.clone()) else { continue };
            for (turn, anchor) in [
                (0, Anchor::TOP | Anchor::LEFT),
                (1, Anchor::TOP | Anchor::RIGHT),
                (2, Anchor::BOTTOM | Anchor::RIGHT),
                (3, Anchor::BOTTOM | Anchor::LEFT),
            ] {
                if !want.2[turn as usize] {
                    continue;
                }
                let Ok(c) = crate::Corner::new() else { continue };
                c.set_turn(turn);
                let id = shell.add(qh, Some(&output), &wl::Placement {
                    namespace: "hyprshell:corners",
                    layer: Layer::Overlay,
                    anchor,
                    width: r,
                    height: r,
                    // Into the very corner, whatever room the bar keeps.
                    exclusive: -1,
                    keyboard: KeyboardInteractivity::None,
                });
                // A wall: the pointer can't go onto the black.
                shell.guard_corner(id, turn, r as i32);
                self.corners.push((monitor.clone(), turn, c, id));
            }
        }
        self.corners_for = Some(want);
    }

    /// Anything the bars are doing that needs frames.
    fn bars_moving(&self) -> bool {
        self.bars.iter().any(|b| b.bar_slide.moving || b.bar_hover_since.is_some() || b.bar_hide_at.is_some())
    }

    /// The pointer on a dock tile or off it. The card opens after 380 ms on a tile with windows (at
    /// once if one is showing for a neighbour), and closes 300 ms after the pointer has left both.
    fn dock_hover(&mut self, bar: usize, t: usize, on: bool, x: f32) {
        use crate::dock::Tile;
        if !self.bars.get(bar).is_some_and(|b| b.dock_geom.previews) || self.launcher.surface.is_some() {
            return;
        }
        let has_windows = matches!(self.bars[bar].dock_tiles.get(t), Some(Tile::Pin { windows, .. } | Tile::App { windows, .. }) if !windows.is_empty());
        if on && has_windows {
            self.prev_hover = Some((bar, t));
            self.prev_close_at = None;
            if self.prev_show.is_some() {
                self.show_preview(bar, t, x);
            } else {
                self.prev_pending = Some((Instant::now() + Duration::from_millis(380), bar, t, x));
            }
            return;
        }
        if !on {
            if self.prev_hover == Some((bar, t)) {
                self.prev_hover = None;
            }
            if self.prev_pending.is_some_and(|p| p.1 == bar && p.2 == t) {
                self.prev_pending = None;
            }
            if self.prev_show.is_some() && self.prev_hover.is_none() {
                self.prev_close_at = Some(Instant::now() + Duration::from_millis(300));
            }
        }
    }

    fn show_preview(&mut self, bar: usize, t: usize, x: f32) {
        use crate::dock::Tile;
        let Some(Tile::Pin { windows, .. } | Tile::App { windows, .. }) = self.bars.get(bar).and_then(|b| b.dock_tiles.get(t)).cloned() else { return };
        if windows.is_empty() {
            return;
        }
        let all = hypr::json("j/clients");
        let current = hypr::json("j/activewindow")["address"].as_str().unwrap_or("").to_string();
        self.prev_info = windows
            .iter()
            .filter_map(|a| {
                let c = all.as_array()?.iter().find(|c| c["address"].as_str() == Some(a.as_str()))?;
                let title = c["title"].as_str().filter(|t| !t.is_empty()).or(c["class"].as_str()).unwrap_or("Window").to_string();
                Some((a.clone(), title, c["stableId"].as_str().unwrap_or("").to_string()))
            })
            .collect();
        let _ = current;
        let glyph = slint::Model::row_data(&self.bars[bar].dock.get_tiles(), t).map(|d| d.glyph).unwrap_or_default();
        let b = &self.bars[bar];
        b.dock.set_preview_glyph(glyph);
        b.dock.set_preview_anchor(x);
        self.prev_show = Some((bar, t));
        self.prev_pending = None;
        let ids: Vec<String> = self.prev_info.iter().map(|w| w.2.clone()).filter(|s| !s.is_empty()).collect();
        if !ids.is_empty() {
            self.thumbs.ask(ids);
        }
        self.publish_preview();
        if let Some(b) = self.bars.get(bar) {
            b.dock.set_preview_open(true);
        }
    }

    /// The card's windows, with the pictures had so far.
    fn publish_preview(&mut self) {
        let Some((bar, _)) = self.prev_show else { return };
        let active = self.active_addr.clone();
        let rows: Vec<crate::PreviewWin> = self
            .prev_info
            .iter()
            .map(|(addr, title, stable)| {
                let pic = self.pics.get(stable);
                crate::PreviewWin { title: title.clone().into(), thumb: pic.cloned().unwrap_or_default(), has_thumb: pic.is_some(), current: *addr == active }
            })
            .collect();
        if let Some(b) = self.bars.get(bar) {
            b.dock.set_preview(model(rows));
        }
    }

    fn close_preview(&mut self) {
        self.prev_pending = None;
        self.prev_close_at = None;
        self.prev_card_hover = false;
        if let Some((bar, _)) = self.prev_show.take() {
            if let Some(b) = self.bars.get(bar) {
                b.dock.set_preview_open(false);
                b.dock.set_preview(model(Vec::<crate::PreviewWin>::new()));
            }
        }
        self.prev_info.clear();
    }

    fn dock_activate(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, bar: usize, t: usize) {
        use crate::dock::Tile;
        let Some(tile) = self.bars.get(bar).and_then(|b| b.dock_tiles.get(t)).cloned() else { return };
        let raw = theme::raw();
        let windows_mode = raw["windowMode"].as_str() == Some("windows");
        let ws = crate::dock::monitor(&self.bars[bar].monitor).1;
        match tile {
            Tile::Start | Tile::Search => self.toggle_launcher(shell, qh, false),
            Tile::Divider => {}
            Tile::Pin { index, windows } => {
                if windows.is_empty() {
                    let Some(p) = self.pinned.get(index) else { return };
                    // Started a moment ago and its window not there yet: a second click is
                    // impatience, not a second window. (An app open on another workspace
                    // still gets a new window here: the dock shows this workspace's.)
                    let now = Instant::now();
                    if self.launched.get(&p.key).is_some_and(|t| now.duration_since(*t) < Duration::from_secs(6)) {
                        return;
                    }
                    if let Some(argv) = crate::dock::command_for(p) {
                        self.launched.insert(p.key.clone(), now);
                        crate::launcher::launch(&argv, "");
                    }
                } else {
                    crate::dock::activate(&windows, &self.clients, &self.active_addr, windows_mode, ws);
                }
            }
            Tile::App { windows, .. } => crate::dock::activate(&windows, &self.clients, &self.active_addr, false, ws),
            Tile::Desktop => crate::dock::toggle_desktop(),
        }
    }

    /// The dock menu's heading and rows for a tile (Apps.menuFor).
    fn menu_rows(&self, tile: &crate::dock::Tile) -> Option<(String, Vec<crate::AppMenuRow>)> {
        use crate::dock::Tile;
        let row = |key: &str, label: &str, glyph: &str, rule: bool, danger: bool| crate::AppMenuRow {
            key: key.into(),
            label: label.into(),
            glyph: crate::glyphs::glyph(glyph),
            rule,
            danger,
        };
        Some(match tile {
            Tile::Pin { index, .. } => {
                let p = &self.pinned[*index];
                let mut r = Vec::new();
                if crate::dock::command_for(p).is_some() {
                    r.push(row("open", "Open new window", "plus", false, false));
                }
                if *index > 0 {
                    let vertical = theme::raw()["dockPosition"].as_str() == Some("Left");
                    r.push(row("left", if vertical { "Move up" } else { "Move left" }, if vertical { "chevronUp" } else { "chevronLeft" }, !r.is_empty(), false));
                }
                if *index + 1 < self.pinned.len() {
                    let vertical = theme::raw()["dockPosition"].as_str() == Some("Left");
                    r.push(row("right", if vertical { "Move down" } else { "Move right" }, if vertical { "chevronDown" } else { "chevronRight" }, !r.is_empty() && *index == 0, false));
                }
                r.push(row("icon", "Change icon…", "palette", !r.is_empty(), false));
                if !matches!(p.key.as_str(), "appSettings" | "appFiles" | "appTerm" | "appMusic") {
                    r.push(row("choose", "Choose application…", "grid", false, false));
                }
                r.push(row("unpin", "Unpin from dock", "minus", false, false));
                r.push(row("settings", "Dock settings", "settings", true, false));
                (p.label.clone(), r)
            }
            Tile::App { class, .. } => {
                let r = vec![
                    row("open", "Open new window", "plus", false, false),
                    row("pin", "Pin to dock", "plus", true, false),
                    row("settings", "Dock settings", "settings", true, false),
                ];
                (self.dock_labels.get(class).cloned().unwrap_or_else(|| class.clone()), r)
            }
            _ => return None,
        })
    }

    /// A pinned app dropped on another pinned app's place: it takes that slot.
    fn dock_move(&mut self, bar: usize, from: usize, to: usize) {
        use crate::dock::Tile;
        let Some(b) = self.bars.get(bar) else { return };
        let (Some(Tile::Pin { index: a, .. }), Some(Tile::Pin { index: z, .. })) = (b.dock_tiles.get(from), b.dock_tiles.get(to)) else { return };
        let Some(key) = self.pinned.get(*a).map(|p| p.key.clone()) else { return };
        crate::dock::move_pin_to(&theme::raw(), &key, *z);
        self.dock_tiles();
    }

    fn dock_menu(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, bar: usize, t: usize, x: f32) {
        let Some(tile) = self.bars.get(bar).and_then(|b| b.dock_tiles.get(t)).cloned() else { return };
        let Some((heading, rows)) = self.menu_rows(&tile) else { return };
        let Some(b) = self.bars.get(bar) else { return };
        let g = b.dock_geom;
        b.panels.set_app_menu_heading(heading.into());
        b.panels.set_app_menu(model(rows));
        b.panels.set_dock_gap(g.breadth + g.edge + 10.0);
        // Beside a dock on the left, pointing at the tile, rather than above one at the bottom.
        b.panels.set_dock_left(if g.left { g.edge + g.breadth + 16.0 } else { -1.0 });
        b.panels.set_dock_point(if g.left { x } else { -1.0 });
        self.menu_for = Some((bar, t));
        self.menu_x = x;
        self.toggle_panel(shell, qh, bar, "appmenu", x);
    }

    /// The icon picker's cells for a search: every glyph whose name has the
    /// text in it, the current one marked by the panel.
    fn icon_cells(&mut self, query: &str) {
        let q = query.trim().to_lowercase();
        let cells: Vec<crate::IconCell> = crate::iconpick::all_names()
            .into_iter()
            .filter(|n| q.is_empty() || n.to_lowercase().contains(&q))
            .map(|n| crate::IconCell { glyph: crate::glyphs::glyph(&n), name: n.into() })
            .collect();
        for b in &self.bars {
            b.panels.set_icon_cells(model(cells.clone()));
        }
    }

    fn app_menu(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, key: &str) {
        use crate::dock::Tile;
        let Some((bar, t)) = self.menu_for else { return };
        // Move left / right keep the menu open, being clicked more than once:
        // the rows are made again for the tile where it has gone.
        if key == "left" || key == "right" {
            let Some(Tile::Pin { index, .. }) = self.bars.get(bar).and_then(|b| b.dock_tiles.get(t)).cloned() else { return };
            let pin = self.pinned[index].key.clone();
            crate::dock::move_pin(&theme::raw(), &pin, if key == "left" { -1 } else { 1 });
            self.dock_tiles();
            let at = self.bars.get(bar).and_then(|b| b.dock_tiles.iter().position(|k| matches!(k, Tile::Pin { index, .. } if self.pinned.get(*index).is_some_and(|p| p.key == pin))));
            if let Some(nt) = at {
                self.menu_for = Some((bar, nt));
                if let Some((heading, rows)) = self.bars.get(bar).and_then(|b| b.dock_tiles.get(nt)).and_then(|k| self.menu_rows(k)) {
                    if let Some(b) = self.bars.get(bar) {
                        b.panels.set_app_menu_heading(heading.into());
                        b.panels.set_app_menu(model(rows));
                    }
                }
            }
            return;
        }
        // Change icon… swaps this panel for the picker, in place.
        if key == "icon" {
            let Some(Tile::Pin { index, .. }) = self.bars.get(bar).and_then(|b| b.dock_tiles.get(t)).cloned() else { return };
            let p = self.pinned[index].clone();
            self.menu_for = None;
            self.icon_for = Some((bar, p.key.clone(), self.menu_x));
            if let Some(b) = self.bars.get(bar) {
                b.panels.set_icon_title(format!("Icon for {}", p.label).into());
                b.panels.set_icon_current(p.icon.clone().into());
                b.panels.set_icon_query("".into());
            }
            self.icon_cells("");
            let x = self.menu_x;
            self.open_panel(shell, qh, bar, "iconpick", x);
            if let Some(b) = self.bars.get(bar) {
                b.panels.invoke_focus_icons();
            }
            return;
        }
        self.menu_for = None;
        self.close_panel();
        let Some(tile) = self.bars.get(bar).and_then(|b| b.dock_tiles.get(t)).cloned() else { return };
        let raw = theme::raw();
        match (&tile, key) {
            (Tile::Pin { index, .. }, "open") => {
                if let Some(argv) = self.pinned.get(*index).and_then(crate::dock::command_for) {
                    crate::launcher::launch(&argv, "");
                }
            }
            (Tile::Pin { index, .. }, "left") => crate::dock::move_pin(&raw, &self.pinned[*index].key, -1),
            (Tile::Pin { index, .. }, "right") => crate::dock::move_pin(&raw, &self.pinned[*index].key, 1),
            (Tile::Pin { index, .. }, "unpin") => crate::dock::unpin(&raw, &self.pinned[*index].key),
            (Tile::App { class, .. }, "open") => {
                let argv = crate::launcher::entry_for_class(class).map(|e| e.exec).filter(|e| !e.is_empty()).unwrap_or_else(|| vec![class.clone()]);
                crate::launcher::launch(&argv, "");
            }
            (Tile::App { class, .. }, "pin") => crate::dock::pin_class(&raw, class),
            (_, "settings") => extras::spawn(&["hyprshell-settings", "Dock"]),
            (Tile::Pin { index, .. }, "choose") => {
                self.launcher.picking = Some(self.pinned[*index].key.clone());
                if !self.launcher.is_open() {
                    self.toggle_launcher(shell, qh, false);
                }
            }
            _ => {}
        }
        // A pin or an unpin changed theme.json: the tiles now.
        self.dock_tiles();
    }

    fn refresh_look(&mut self) {
        // Settings may have sent rules of its own with the change.
        self.blur.stale();
        let raw = theme::raw();
        // The theme carried out to kitty, KDE apps, the browser, Spotify…
        crate::outward::sync_soon(&self.look, &raw);
        self.wall_accent(&raw);
        self.cursor.follow(&self.look, &raw);
        for b in &mut self.bars {
            let us = self.look.screen_scale(&b.monitor);
            theme_into!(b.bar, &self.look, us);
            theme_into!(b.panels, &self.look, us);
            theme_into!(b.dock, &self.look, us);
            b.dock.set_us(us);
            b.dock.set_preview_scale(preview_scale(&raw));
            b.dock.set_magnify(dock_magnify(&raw));
            let (geom, tile, icon, pad_h, pad_v, gap, label) = dock_geom(&raw, us);
            b.dock.set_tile(tile);
            b.dock.set_icon_size(icon);
            b.dock.set_pad_h(pad_h);
            b.dock.set_pad_v(pad_v);
            b.dock.set_gap(gap);
            b.dock.set_label_size(label);
            b.dock.set_left(geom.left);
            b.dock.set_taskbar(geom.taskbar);
            b.dock.set_tb_left(geom.tb_left);
            b.dock_geom = geom;
            b.reveal_to = -1.0;
            b.bar_applied = None;
            b.bar.set_quiet(self.look.dnd);
            b.dock.set_quiet(self.look.dnd);
            b.bar.set_show_tray(self.look.show_tray);
            b.dock.set_show_tray(self.look.show_tray);
            b.bar.set_tray_open(self.look.tray_open);
            b.dock.set_tray_open(self.look.tray_open);
            b.panels.set_quiet(self.look.dnd);
            b.panels.set_theme_mode(self.look.mode.clone().into());
        }
        theme_into!(self.toasts, &self.look, 1.0);
        theme_into!(self.switcher.ui, &self.look, 1.0);
        theme_into!(self.overview.ui, &self.look, 1.0);
        theme_into!(self.osd, &self.look, 1.0);
        theme_into!(self.prompt, &self.look, 1.0);
        theme_into!(self.maker.ui, &self.look, 1.0);
        let us = self.bars.get(self.focused_bar_cached).map(|b| self.look.screen_scale(&b.monitor)).unwrap_or(1.0);
        theme_into!(self.launcher.ui, &self.look, us);
        if !self.launcher.is_open() {
            self.launcher.configure(&theme::raw(), us, &user_name(), None, self.look.bar_height, self.launcher.ui.get_spotlight());
        }
        // Pins and the dock's tile settings may have changed with it.
        self.dock_tiles();
        let raw = theme::raw();
        self.ground_spec = crate::ground::spec(&raw, self.look.dark);
        self.anim_dirty = true;
        self.live.follow(&raw);
    }

    /// Night light is on: by the gamma module's word, or the program's.
    fn night_active(&self) -> bool {
        if self.gamma_refused {
            self.night.1
        } else {
            self.gamma.as_ref().is_some_and(|g| g["active"] == true)
        }
    }

    /// The daemon's gamma module, as NightLight.qml configures it; and the laptop panel
    /// extra dim is for, found once.
    fn sync_gamma(&mut self) {
        let raw = theme::raw();
        let text = |k: &str| raw[k].as_str().unwrap_or("").to_string();
        let cfg = format!("{}|{}|{}|{}|{}|{}", text("nightMode"), raw["nightTemp"].as_i64().unwrap_or(3400), text("nightFrom"), text("nightTo"), text("nightLat"), text("nightLon"));
        if cfg != self.gamma_sent && !self.gamma_refused {
            let first = self.gamma_sent.is_empty();
            self.gamma_sent = cfg;
            let mut msg = json!({ "cmd": "gamma-config", "mode": text("nightMode"), "temp": raw["nightTemp"].as_i64().unwrap_or(3400), "from": text("nightFrom"), "to": text("nightTo") });
            if let (Ok(lat), Ok(lon)) = (text("nightLat").parse::<f64>(), text("nightLon").parse::<f64>()) {
                msg["lat"] = json!(lat);
                msg["lon"] = json!(lon);
            }
            if first {
                // Two programs holding the colours would fight.
                extras::sh("pkill -x hyprsunset; pkill -x wlsunset; true");
            }
            self.daemon.send(msg);
        }
        // Each display's picture settings: the whole set, whenever it changes (and once at the start).
        let cal = raw["colourCal"].as_str().unwrap_or("").to_string();
        if self.cal_sent.as_deref() != Some(cal.as_str()) && !self.gamma_refused {
            let parsed: serde_json::Value = serde_json::from_str(&cal).unwrap_or_else(|_| json!({}));
            if self.cal_sent.is_some() || parsed.as_object().is_some_and(|o| !o.is_empty()) {
                self.daemon.send(json!({ "cmd": "gamma-calib", "cal": parsed }));
            }
            self.cal_sent = Some(cal);
        }
        if self.dim_panel.is_empty() {
            self.dim_panel = hypr::json("j/monitors")
                .as_array()
                .and_then(|m| m.iter().filter_map(|x| x["name"].as_str()).find(|n| ["eDP", "LVDS", "DSI"].iter().any(|p| n.starts_with(p))).map(str::to_string))
                .unwrap_or_default();
        }
        // The dim the panel was left at, put back once extra dim is possible.
        if self.can_extra_dim() && !self.dim_restored {
            self.dim_restored = true;
            let saved = serde_json::from_str::<serde_json::Value>(raw["monitorDims"].as_str().unwrap_or("{}")).ok().and_then(|d| d[&self.dim_panel].as_f64());
            if let Some(d) = saved.filter(|d| *d < 0.999) {
                self.apply_dim(d);
            }
        }
    }

    /// Extra dim: the gamma module is there and the laptop has a panel (Brightness.qml).
    fn can_extra_dim(&self) -> bool {
        !self.dim_panel.is_empty() && !self.gamma_refused && self.gamma.as_ref().is_some_and(|g| g["available"] != false)
    }

    /// monitorDims: each dimmed monitor's level, 0..1.
    fn monitor_dims(&self) -> std::collections::HashMap<String, f64> {
        let raw = theme::raw();
        let m: serde_json::Value = serde_json::from_str(raw["monitorDims"].as_str().unwrap_or("{}")).unwrap_or_default();
        m.as_object().map(|o| o.iter().filter_map(|(k, v)| v.as_f64().map(|v| (k.clone(), v))).collect()).unwrap_or_default()
    }

    /// A monitor's slider moved (Monitors.apply): a DDC one sets its backlight above the
    /// extra-dim range and dims in software below it; any other dims in software throughout.
    fn set_monitor(&mut self, output: &str, v: f64) {
        let Some(i) = self.displays.iter().position(|d| d.0 == output) else { return };
        let ddc = self.displays[i].2;
        let v = v.clamp(if ddc { 0.0 } else { 0.05 }, 1.0);
        self.displays[i].3 = v;
        let mut all = self.monitor_dims();
        let (split, floor) = (0.2, 0.1);
        if ddc {
            if v >= split {
                self.daemon.send(json!({ "cmd": "ddc-set", "output": output, "value": ((v - split) / (1.0 - split) * 100.0).round() as i64 }));
                if all.remove(output).is_some() {
                    self.daemon.send(json!({ "cmd": "gamma-dim", "output": output, "value": 100 }));
                }
            } else {
                let dim = floor + (v / split) * (1.0 - floor);
                if !all.contains_key(output) {
                    self.daemon.send(json!({ "cmd": "ddc-set", "output": output, "value": 0 }));
                }
                self.daemon.send(json!({ "cmd": "gamma-dim", "output": output, "value": (dim * 100.0).round() as i64 }));
                all.insert(output.to_string(), (dim * 100.0).round() / 100.0);
            }
        } else {
            self.daemon.send(json!({ "cmd": "gamma-dim", "output": output, "value": (v * 100.0).round() as i64 }));
            if v >= 0.999 {
                all.remove(output);
            } else {
                all.insert(output.to_string(), (v * 100.0).round() / 100.0);
            }
        }
        theme::set("monitorDims", json!(serde_json::to_string(&all).unwrap_or_else(|_| "{}".into())));
        self.refresh_sound();
    }

    fn dim_split(&self) -> f64 {
        if self.can_extra_dim() { 0.2 } else { 0.0 }
    }

    /// Where the brightness slider stands: the extra-dim range at the bottom, then the backlight.
    fn brightness_slider(&self) -> f64 {
        let (split, floor) = (self.dim_split(), 0.1);
        if self.extra_dim < 0.999 {
            split * ((self.extra_dim - floor) / (1.0 - floor)).max(0.0)
        } else {
            split + (1.0 - split) * self.sound.brightness.unwrap_or(0.0)
        }
    }

    fn brightness_label(&self) -> String {
        if self.extra_dim < 0.999 { "extra dim".into() } else { format!("{}%", (self.sound.brightness.unwrap_or(0.0) * 100.0).round() as i32) }
    }

    fn set_brightness_slider(&mut self, v: f64) {
        if self.sound.bl_max == 0 {
            return;
        }
        let (v, split) = (v.clamp(0.0, 1.0), self.dim_split());
        if !self.can_extra_dim() || v >= split {
            self.set_brightness(if split > 0.0 { (v - split) / (1.0 - split) } else { v });
            return;
        }
        let dim = 0.1 + (v / split) * 0.9;
        if self.extra_dim >= 0.999 {
            self.set_brightness(0.01);
        }
        self.apply_dim(dim);
        self.refresh_sound();
    }

    fn apply_dim(&mut self, dim: f64) {
        self.extra_dim = dim;
        self.daemon.send(json!({ "cmd": "gamma-dim", "output": self.dim_panel, "value": (dim * 100.0).round() as i64 }));
        let mut all = serde_json::from_str::<serde_json::Value>(theme::raw()["monitorDims"].as_str().unwrap_or("{}")).ok().filter(|v| v.is_object()).unwrap_or(json!({}));
        if dim >= 0.999 {
            all.as_object_mut().map(|o| o.remove(&self.dim_panel));
        } else {
            all[&self.dim_panel] = json!((dim * 100.0).round() / 100.0);
        }
        theme::set("monitorDims", json!(all.to_string()));
    }

    fn hist_search(&mut self) {
        self.hist_asked += 1;
        self.daemon.send(json!({ "cmd": "nh-search", "id": self.hist_asked, "query": self.hist_query, "limit": 300 }));
    }

    /// The history tab's rows, by day (NotifHistory.byDay).
    fn publish_history(&self) {
        let raw = theme::raw();
        let clock24 = self.look.clock24;
        let local_day = |t: i64| {
            let (y, mo, d, _, _, _) = local_parts(t);
            (y, mo, d)
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let (today, yesterday) = (local_day(now), local_day(now - 86400));
        let mut last = String::new();
        let rows: Vec<crate::HistEntry> = self
            .hist
            .iter()
            .map(|e| {
                let t = e["time"].as_i64().unwrap_or(0);
                let (y, mo, d, h, mi, _) = local_parts(t);
                let day = if (y, mo, d) == today {
                    "Today".to_string()
                } else if (y, mo, d) == yesterday {
                    "Yesterday".to_string()
                } else {
                    // The weekday from the day count (1 Jan 1970 was a Thursday).
                    let (ty, tm, td, ..) = (y, mo, d, 0, 0, 0);
                    let days = days_from_civil(ty, tm, td);
                    let wd = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days.rem_euclid(7)) as usize];
                    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(mo as usize).saturating_sub(1).min(11)];
                    format!("{wd} {td} {mon}")
                };
                let show_day = day != last;
                last = day.clone();
                let time = if clock24 { format!("{h:02}:{mi:02}") } else { format!("{}:{mi:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }) };
                let app = e["app"].as_str().filter(|a| !a.is_empty()).unwrap_or("Notification");
                crate::HistEntry {
                    id: e["id"].as_i64().unwrap_or(0) as i32,
                    day: day.into(),
                    show_day,
                    head: format!("{app} · {time}").into(),
                    summary: e["summary"].as_str().unwrap_or("").into(),
                    body: e["body"].as_str().unwrap_or("").into(),
                    urgent: e["urgency"].as_i64() == Some(2),
                }
            })
            .collect();
        let on = raw["notifHistory"].as_bool().unwrap_or(true);
        for b in &self.bars {
            b.panels.set_history_on(on);
            b.panels.set_hist(model(rows.clone()));
            b.panels.set_hist_total(self.hist_total);
        }
    }

    /// The daemon's idle module, as Idle.qml configures it: when to lock, switch
    /// the screen off and suspend, and what holds that off (Keep awake, media
    /// playing, a fullscreen window). Sent when they change.
    fn sync_idle(&mut self) {
        let raw = theme::raw();
        let mins = |k: &str, d: i64| raw[k].as_i64().unwrap_or(d) * 60;
        let cfg = format!("{}|{}|{}", mins("idleLock", 10), mins("idleOff", 12), mins("idleSuspend", 30));
        let media = raw["idleHoldMedia"].as_bool().unwrap_or(true) && self.media.playing;
        let full = raw["idleHoldFullscreen"].as_bool().unwrap_or(true) && hypr::json("j/activewindow")["fullscreen"].as_i64() == Some(2);
        if cfg != self.idle_sent {
            self.idle_sent = cfg;
            self.daemon.send(json!({ "cmd": "idle-config", "lock": mins("idleLock", 10), "off": mins("idleOff", 12), "suspend": mins("idleSuspend", 30) }));
            self.daemon.send(json!({ "cmd": "idle-lock-before-sleep", "on": true }));
            self.daemon.send(json!({ "cmd": "idle-hold", "why": "awake", "on": self.keep_awake }));
            self.idle_holds = (!media, !full);
        }
        if self.idle_holds.0 != media {
            self.idle_holds.0 = media;
            self.daemon.send(json!({ "cmd": "idle-hold", "why": "media", "on": media }));
        }
        if self.idle_holds.1 != full {
            self.idle_holds.1 = full;
            self.daemon.send(json!({ "cmd": "idle-hold", "why": "fullscreen", "on": full }));
        }
        // The lock it asked for has happened: said back to it, a moment on.
        if self.idle_locked_due.is_some_and(|t| Instant::now() >= t) {
            self.idle_locked_due = None;
            self.daemon.send(json!({ "cmd": "idle-locked" }));
        }
    }

    /// The timers panel's contents.
    fn show_timers(&self, tv: &timers::View) {
        let clock24 = self.look.clock24;
        let items: Vec<TimerItem> = tv
            .timers
            .iter()
            .map(|t| TimerItem { id: t.id as i32, label: t.label.clone().into(), left: timers::clock(t.left).into(), running: t.running, frac: t.left as f32 / t.total as f32 })
            .collect();
        let alarms: Vec<AlarmItem> = tv
            .alarms
            .iter()
            .map(|a| AlarmItem { id: a.id as i32, time: timers::alarm_time(a.h, a.m, clock24).into(), about: format!("{} · {}", a.label, timers::days_text(&a.days)).into(), on: a.on })
            .collect();
        let p = &tv.pomo;
        let clock = if p.active { timers::clock(p.left) } else { format!("{}:00", p.work) };
        let title = if p.active { format!("{}{}", timers::phase_name(&p.phase), if p.running { "" } else { " · paused" }) } else { "Focus, then a break, on repeat".into() };
        let sessions = match p.done {
            0 => String::new(),
            1 => "1 session today".into(),
            n => format!("{n} sessions today"),
        };
        let next = tv.next_alarm.map(|at| format!("Next {}", timers::until_text(at))).unwrap_or_default();
        for b in &self.bars {
            let w = &b.panels;
            w.set_timer_items(model(items.clone()));
            w.set_alarm_items(model(alarms.clone()));
            w.set_pomo_active(p.active);
            w.set_pomo_running(p.running);
            w.set_pomo_clock(clock.clone().into());
            w.set_pomo_title(title.clone().into());
            w.set_pomo_sessions(sessions.clone().into());
            w.set_pomo_work(p.work as i32);
            w.set_pomo_short(p.short as i32);
            w.set_pomo_long(p.long as i32);
            w.set_pomo_every(p.every as i32);
            w.set_alarm_next(next.clone().into());
            w.set_timer_sound(tv.sound);
            w.set_bad_custom(self.bad_custom);
        }
    }

    fn timer_cmd(&mut self, c: TimerCmd) {
        match c {
            TimerCmd::Add(s) => timers::add_timer(s as i64, ""),
            TimerCmd::Custom(t) => {
                let (len, name) = t.split_once(',').map(|(a, b)| (a.to_string(), b.trim().to_string())).unwrap_or((t.clone(), String::new()));
                let secs = timers::parse_duration(&len);
                self.bad_custom = secs <= 0 && !t.trim().is_empty();
                if secs > 0 {
                    timers::add_timer(secs, &name);
                }
            }
            TimerCmd::Pause(i) => timers::pause_timer(i as i64),
            TimerCmd::Resume(i) => timers::resume_timer(i as i64),
            TimerCmd::Cancel(i) => timers::cancel_timer(i as i64),
            TimerCmd::PomoStart => timers::pomo_start(),
            TimerCmd::PomoPause => timers::pomo_pause(),
            TimerCmd::PomoResume => timers::pomo_resume(),
            TimerCmd::PomoSkip => timers::pomo_skip(),
            TimerCmd::PomoStop => timers::pomo_stop(),
            TimerCmd::Lengths(a, b, c, d) => timers::set_lengths(a as i64, b as i64, c as i64, d as i64),
            TimerCmd::AddAlarm(h, m, days, name) => {
                let days: Vec<i64> = days.split(',').filter_map(|d| d.trim().parse().ok()).collect();
                timers::add_alarm(h as i64, m as i64, &days, name.trim());
            }
            TimerCmd::AlarmOn(i, on) => timers::alarm_on(i as i64, on),
            TimerCmd::AlarmRemove(i) => timers::remove_alarm(i as i64),
            TimerCmd::Sound(on) => timers::set_sound(on),
        }
        let tv = timers::view();
        self.show_timers(&tv);
    }

    /// What the daemon keeps of the clipboard, as the user asked (Settings → Clipboard).
    fn clip_sync(&mut self) {
        let raw = theme::raw();
        let want = (raw["clipboardHistory"].as_bool().unwrap_or(true), raw["clipboardMax"].as_i64().unwrap_or(100).max(5));
        if self.clip_sent != Some(want) {
            self.clip_sent = Some(want);
            self.daemon.send(json!({ "cmd": "clip-enable", "on": want.0, "max": want.1 }));
        }
    }

    /// The entries matching the search, newest first.
    fn clip_shown(&self) -> Vec<&serde_json::Value> {
        let q = self.clip_query.trim().to_lowercase();
        self.clip.3.iter().filter(|e| q.is_empty() || (e["kind"] == "text" && e["preview"].as_str().unwrap_or("").to_lowercase().contains(&q))).collect()
    }

    fn refresh_clip(&mut self) {
        let age = |t: i64| {
            let s = (timers::now_ms() / 1000 - t).max(0);
            if s < 45 {
                "just now".to_string()
            } else if s < 3600 {
                format!("{} min ago", (s as f64 / 60.0).round())
            } else if s < 86400 {
                format!("{} h ago", (s as f64 / 3600.0).round())
            } else {
                format!("{} d ago", (s as f64 / 86400.0).round())
            }
        };
        let size = |n: i64| if n < 1024 { format!("{n} B") } else if n < 1_048_576 { format!("{} KB", n / 1024) } else { format!("{:.1} MB", n as f64 / 1_048_576.0) };
        let shown: Vec<serde_json::Value> = self.clip_shown().into_iter().cloned().collect();
        let mut items = Vec::new();
        for e in &shown {
            let id = e["id"].as_str().unwrap_or("").to_string();
            let image = e["kind"] == "image";
            let when = age(e["time"].as_i64().unwrap_or(0));
            let n = e["size"].as_i64().unwrap_or(0);
            let (text, meta) = if image {
                ("Image".to_string(), format!("{when} · {}", size(n)))
            } else {
                let lines = e["lines"].as_i64().unwrap_or(1);
                let t = e["preview"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
                (t, format!("{when}{}{}", if lines > 1 { format!(" · {lines} lines") } else { String::new() }, if n > 2000 { format!(" · {}", size(n)) } else { String::new() }))
            };
            let mut thumb = slint::Image::default();
            let mut has = false;
            if image {
                if !self.clip_thumbs.contains_key(&id) {
                    if let Some(px) = e["path"].as_str().and_then(|p| crate::art::file(std::path::Path::new(p), 160)) {
                        self.clip_thumbs.insert(id.clone(), slint::Image::from_rgba8(px));
                    }
                }
                if let Some(t) = self.clip_thumbs.get(&id) {
                    thumb = t.clone();
                    has = true;
                }
            }
            items.push(ClipItem { id: id.into(), text: text.into(), meta: meta.into(), image, thumb, has_thumb: has });
        }
        let note = if !self.clip.1 {
            "Clipboard history is off — Settings → Clipboard".to_string()
        } else if !self.daemon_has_clip() {
            "Clipboard history needs hyprshell-daemon".to_string()
        } else if !self.clip.2.is_empty() {
            self.clip.2.clone()
        } else if !self.clip_query.trim().is_empty() {
            "Nothing copied matches that".into()
        } else {
            "Nothing copied yet".into()
        };
        let total = self.clip.3.len() as i32;
        for b in &self.bars {
            b.panels.set_clip_items(model(items.clone()));
            b.panels.set_clip_total(total);
            b.panels.set_clip_note(note.clone().into());
        }
    }

    fn daemon_has_clip(&self) -> bool {
        self.clip.0 || !self.clip.3.is_empty()
    }

    /// The keyboard's keys, as the model it draws.
    fn osk_rows(osk: &crate::osk::Osk) -> Vec<OskRow> {
        let shifted = osk.shifted();
        crate::osk::rows()
            .iter()
            .map(|row| {
                let keys: Vec<OskKey> = row
                    .iter()
                    .map(|k| {
                        let label = match (k.label, k.c) {
                            (Some(l), _) => l.to_string(),
                            (None, Some((a, b))) => if shifted { b } else { a }.to_string(),
                            _ => String::new(),
                        };
                        OskKey { label: label.into(), units: k.w, is_mod: k.m.is_some(), lit: k.m.is_some_and(|m| osk.is_held(m)), big: k.c.is_some() && k.label.is_none() }
                    })
                    .collect();
                OskRow { keys: model(keys) }
            })
            .collect()
    }

    /// Asks the supervisor for a fresh shell (Session.reloadShell).
    fn reload_shell(&self) {
        // Not while the screen is locked: the lock is this program's, and would be left without one.
        if self.lock.active {
            return;
        }
        let script = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share/hyprshell/start-shell.sh"));
        if let Some(sc) = script.filter(|p| p.exists()) {
            extras::spawn(&[&sc.to_string_lossy(), "--restart"]);
        }
    }

    /// Right click on the desktop: the menu where it was clicked.
    fn desktop_menu(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, bar: usize, x: f32, y: f32) {
        let row = |key: &str, label: &str, glyph: &str, rule: bool| crate::AppMenuRow { key: key.into(), label: label.into(), glyph: crate::glyphs::glyph(glyph), rule, danger: false };
        let rows = vec![
            row("terminal", "Open terminal here", "terminal", false),
            row("files", "Open file manager", "folder", false),
            row("overview", "Overview", "panelsTopLeft", true),
            row("wallpaper", "Change wallpaper", "image", false),
            row("display", "Display settings", "monitor", false),
            row("theme", "Toggle theme", "moon", true),
            row("reload", "Reload shell", "refresh", false),
        ];
        let Some(b) = self.bars.get(bar) else { return };
        b.panels.set_desktop_rows(model(rows));
        b.panels.set_desktop_x(x);
        b.panels.set_desktop_y(y);
        if self.open.is_some() {
            self.close_panel();
        }
        self.open_panel(shell, qh, bar, "desktop", x);
    }

    fn toggle_osk(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        if let Some((_, id, _)) = self.osk.take() {
            shell.remove(id);
            return;
        }
        let bar = self.focused_bar();
        let Some(b) = self.bars.get(bar) else { return };
        let output = b.output.clone();
        let width = b.panel_window.size().width as f32 / b.panel_window.scale_factor();
        let Ok(view) = crate::Osk::new() else { return };
        let Some(adapter) = crate::platform::take_adapter() else { return };
        let us = self.look.screen_scale(&b.monitor);
        theme_into!(view, &self.look, us);
        let state = crate::osk::Osk::default();
        view.set_rows(model(Self::osk_rows(&state)));
        view.set_units(crate::osk::widest());
        let (units, gap, pad) = (crate::osk::widest(), 5.0f32, 12.0f32);
        let max_w = (width - 32.0).min(1180.0);
        let unit = ((max_w - pad * 2.0 - (units - 1.0) * gap) / units).max(26.0);
        let key_h = (unit * 0.92).clamp(30.0, 48.0);
        let height = pad * 2.0 + 5.0 * key_h + 4.0 * gap + 26.0 + 16.0;
        let q = self.osk_acts.clone();
        view.on_key(move |r, c| q.borrow_mut().push(Action::OskKey(r, c)));
        let q = self.osk_acts.clone();
        view.on_close(move || q.borrow_mut().push(Action::OskClose));
        let id = shell.add_window(qh, adapter, Some(&output), &wl::Placement {
            namespace: "hyprshell:osk",
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: height.ceil() as u32,
            exclusive: 0,
            // Never: the window being typed into has to stay the focused one.
            keyboard: KeyboardInteractivity::None,
        });
        self.osk = Some((view, id, state));
    }

    fn osk_key(&mut self, r: i32, c: i32) {
        let Some((view, _, state)) = self.osk.as_mut() else { return };
        let rows = crate::osk::rows();
        if let Some(key) = rows.get(r as usize).and_then(|row| row.get(c as usize)) {
            state.press(key);
        }
        view.set_rows(model(Self::osk_rows(state)));
        view.set_note(state.note.clone().into());
    }

    fn clip_cmd(&mut self, c: ClipCmd) {
        match c {
            ClipCmd::Edited(t) => {
                self.clip_query = t;
                self.refresh_clip();
            }
            ClipCmd::Choose(i) => {
                let id = self.clip_shown().get(i.max(0) as usize).and_then(|e| e["id"].as_str().map(str::to_string));
                if let Some(id) = id {
                    self.daemon.send(json!({ "cmd": "clip-copy", "id": id }));
                    self.close_panel();
                }
            }
            ClipCmd::Forget(i) => {
                let id = self.clip_shown().get(i.max(0) as usize).and_then(|e| e["id"].as_str().map(str::to_string));
                if let Some(id) = id {
                    self.clip.3.retain(|e| e["id"].as_str() != Some(id.as_str()));
                    self.daemon.send(json!({ "cmd": "clip-delete", "id": id }));
                    self.refresh_clip();
                }
            }
            ClipCmd::Clear => {
                self.clip.3.clear();
                self.daemon.send(json!({ "cmd": "clip-clear" }));
                self.refresh_clip();
            }
        }
    }

    fn refresh_second(&mut self) {
        // Shortcuts: the file read again when it changes, and a toggle's state
        // looked at while the control center is open to show it.
        self.bar_plugins.refresh();
        self.refresh_bar_modules();
        self.greeter_sync.tick();
        // Applets: their clocks moved on; what is shown, kept up to date.
        {
            let specs: Vec<(String, String, crate::applets::Spec)> = self.shortcuts.list.iter().filter_map(|s| s.applet.clone().map(|a| (s.id.clone(), s.name.clone(), a))).collect();
            if !specs.is_empty() {
                let fx = self.applets.tick(&specs);
                self.apply_effects(fx);
                if self.applets.any_running() || self.applet_open.is_some() {
                    self.refresh_applet(false);
                    self.refresh_sound();
                }
            }
        }
        // A Wi-Fi switch NetworkManager never confirmed stops showing as done.
        if self.wifi_want.is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(5)) {
            self.refresh_sound();
        }
        let changed = self.shortcuts.reload();
        let open_cc = self.open.as_ref().is_some_and(|o| o.1 == "control");
        if open_cc {
            self.shortcuts.poll(false);
        }
        if changed || (open_cc && self.shortcuts.list.iter().any(|s| s.toggle)) {
            self.refresh_sound();
        }
        let mode = theme::raw()["shellBlurMode"].as_str().unwrap_or("auto").to_string();
        self.blur.sync(&mode);
        if self.displays_at.is_some_and(|t| Instant::now() >= t) {
            self.displays_at = None;
            extras::spawn(&["hyprshell-settings", "--apply"]);
        }
        self.sync_idle();
        self.sync_gamma();
        if self.sharing_off_at.is_some() || crate::capture::recording() != self.recording_shown {
            self.update_sharing();
        }
        if self.ddc_asked != self.bars.len() {
            self.ddc_asked = self.bars.len();
            self.daemon.send(json!({ "cmd": "ddc-refresh" }));
        }
        // History's own settings, once and when they change (NotifHistory.tell).
        {
            let raw = theme::raw();
            let cfg = format!("{}|{}", raw["notifHistory"].as_bool().unwrap_or(true), raw["notifHistoryDays"].as_i64().unwrap_or(30).max(1));
            if cfg != self.hist_sent {
                self.hist_sent = cfg;
                self.daemon.send(json!({ "cmd": "nh-config", "on": raw["notifHistory"].as_bool().unwrap_or(true), "days": raw["notifHistoryDays"].as_i64().unwrap_or(30).max(1) }));
                self.publish_history();
            }
        }
        if self.night_at.is_none_or(|t| t.elapsed() > Duration::from_secs(8)) {
            self.night_at = Some(Instant::now());
            let probe = std::process::Command::new("sh")
                .args(["-c", "if pgrep -x hyprsunset >/dev/null 2>&1; then echo 'on hyprsunset'; elif pgrep -x wlsunset >/dev/null 2>&1; then echo 'on wlsunset'; elif command -v hyprsunset >/dev/null 2>&1; then echo 'off hyprsunset'; elif command -v wlsunset >/dev/null 2>&1; then echo 'off wlsunset'; else echo none; fi"])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            let mut it = probe.split(' ');
            let state = it.next().unwrap_or("none");
            let backend = it.next().unwrap_or("hyprsunset").to_string();
            let now = (state != "none", state == "on", backend);
            if now != self.night {
                self.night = now;
                self.refresh_sound();
            }
        }
        let (time, date) = clock(self.look.clock24);
        let battery = sys::battery();
        self.battery_now = battery.as_ref().map(|b| (b.percent, b.charging));
        self.sync_saver();
        timers::tick(self.look.clock24);
        let tv = timers::view();
        let soonest: Option<(i64, bool)> = tv
            .timers
            .iter()
            .filter(|t| t.running)
            .map(|t| (t.left, false))
            .chain((tv.pomo.active && tv.pomo.running).then_some((tv.pomo.left, true)))
            .min_by_key(|t| t.0);
        let any_timer = !tv.timers.is_empty() || tv.pomo.active;
        let timer_text = soonest.map(|t| extras::clock(t.0)).unwrap_or_else(|| "paused".into());
        let rows: Vec<TimerRow> = Vec::new();
        for b in &self.bars {
            b.bar.set_time(time.clone().into());
            b.dock.set_time(time.clone().into());
            b.bar.set_date(date.clone().into());
            b.dock.set_date(date.clone().into());
            b.bar.set_battery(battery.as_ref().map(|x| x.percent).unwrap_or(-1));
            b.dock.set_battery(battery.as_ref().map(|x| x.percent).unwrap_or(-1));
            b.bar.set_charging(battery.as_ref().is_some_and(|x| x.charging));
            b.dock.set_charging(battery.as_ref().is_some_and(|x| x.charging));
            b.bar.set_has_timer(any_timer);
            b.dock.set_has_timer(any_timer);
            b.bar.set_timer_text(timer_text.clone().into());
            b.dock.set_timer_text(timer_text.clone().into());
            b.bar.set_timer_running(soonest.is_some());
            b.dock.set_timer_running(soonest.is_some());
            b.bar.set_timer_pomodoro(soonest.is_some_and(|t| t.1));
            b.dock.set_timer_pomodoro(soonest.is_some_and(|t| t.1));
            b.panels.set_timers(model(rows.clone()));
        }
        self.show_timers(&tv);
        // "5 min" on the cards moves on.
        if !self.notes.is_empty() && self.open.as_ref().is_some_and(|o| o.1 == "notifications") {
            self.refresh_note_models();
        }
    }

    fn refresh_session(&mut self) {
        // The tag as Hyprland gives it, "v0.57.0": SysInfo.compositorVersion.
        let version = hypr::json("j/version")["tag"].as_str().unwrap_or("").trim().to_string();
        let monitors = self.bars.len();
        for b in &self.bars {
            b.panels.set_uptime(uptime().into());
            b.panels.set_hyprland(if version.is_empty() { "Hyprland".into() } else { format!("Hyprland {version}").into() });
            // SysInfo.sessionLabel.
            let wm = if version.is_empty() { "hyprland".to_string() } else { format!("hyprland {version}") };
            b.panels.set_session(format!("{wm} · wayland · {}", if monitors == 1 { "1 monitor".to_string() } else { format!("{monitors} monitors") }).into());
        }
    }

    /// Wi-Fi as it should show: see `wifi_shown`.
    fn wifi_now(&self) -> bool {
        wifi_shown(self.wifi_want, self.sound.wifi_on, Instant::now())
    }

    /// Ask the radio for a state, and show it now.
    fn set_wifi(&mut self, on: bool) {
        self.wifi_want = Some((on, Instant::now()));
        self.daemon.send(json!({ "cmd": "net-wifi", "on": on }));
        self.refresh_sound();
        self.refresh_lists();
    }

    fn refresh_sound(&mut self) {
        // NetworkManager caught up (or the wait is over): back to what it says.
        if self.wifi_want.is_some_and(|(w, at)| w == self.sound.wifi_on || at.elapsed() >= Duration::from_secs(5)) {
            self.wifi_want = None;
        }
        let wifi_on = self.wifi_now();
        let s = &self.sound;
        let pct = (s.volume * 100.0).round() as i32;
        let vol_label = if !s.have_audio { String::new() } else if s.muted { "muted".into() } else { format!("{pct}%") };
        let vol_icon = if s.muted || s.volume <= 0.001 { "volume-x" } else if s.volume < 0.5 { "volume-low" } else { "volume" };
        let mk = |kind: &str, name: &str, sub: String, on: bool, glyph: &str| Tile {
            id: if kind == "wifi-off" { "wifi" } else { kind }.into(),
            kind: kind.into(),
            name: name.into(),
            sub: sub.into(),
            on,
            glyph: glyphs::glyph(glyph),
        };
        let mut tiles = vec![mk(
            if wifi_on { "wifi" } else { "wifi-off" },
            "Wi-Fi",
            if s.wifi_blocked && !wifi_on {
                "blocked by a switch".into()
            } else if !wifi_on {
                if s.wired { "wired".into() } else { "off".into() }
            } else if s.wifi_on { s.net_label.clone() } else { "turning on…".into() },
            wifi_on,
            if wifi_on { "wifi" } else { "wifi-off" },
        )];
        if s.bt_available {
            tiles.push(mk("bluetooth", "Bluetooth", s.bt_label.clone(), s.bt_on, "bluetooth"));
        }
        // Night light after Bluetooth, as ControlCenter.qml has them.
        {
            let raw = theme::raw();
            let temp = raw["nightTemp"].as_i64().unwrap_or(3400);
            let (builtin, avail, on) = (!self.gamma_refused, self.night.0, self.night_active());
            let mode = raw["nightMode"].as_str().unwrap_or("off");
            let sunset = self.gamma.as_ref().and_then(|g| g["sunset"].as_str()).unwrap_or("").to_string();
            let sub = if !builtin && !avail {
                "not installed".to_string()
            } else if on {
                format!("{temp} K")
            } else if builtin && mode == "sun" && !sunset.is_empty() {
                format!("at {sunset}")
            } else if builtin && mode == "times" {
                format!("at {}", raw["nightFrom"].as_str().unwrap_or("20:00"))
            } else {
                "off".to_string()
            };
            tiles.push(mk("nightlight", "Night light", sub, on, "moon"));
        }
        let airplane = !wifi_on && (!s.bt_available || !s.bt_on);
        tiles.push(mk("airplane", "Airplane", if airplane { "radios off" } else { "radios on" }.into(), airplane, "plane"));
        tiles.push(mk("capture", "Capture", "region".into(), false, "camera"));
        {
            let game = theme::raw()["gameMode"].as_bool().unwrap_or(false);
            let cp = self.can_set_profile;
            let sub = if game { if cp { "performance · vrr" } else { "vrr" } } else if cp { "balanced" } else { "vrr off" };
            tiles.push(mk("gamemode", "Game mode", sub.into(), game, "gamepad"));
        }
        // No lock, screen off or sleep until switched off again.
        tiles.push(mk("keepawake", "Keep awake", if self.keep_awake { "on" } else { "off" }.into(), self.keep_awake, "sun"));
        if !s.rog_profiles.is_empty() {
            tiles.push(mk("performance", "Performance", daemon::profile_name(s.rog_profile).to_lowercase(), s.rog_profile == 1, "zap"));
        }
        if s.kbd_level >= 0 {
            let levels = ["off", "low", "medium", "high"];
            tiles.push(mk("keyboard", "Keyboard light", levels.get(s.kbd_level as usize).copied().unwrap_or("").into(), s.kbd_level > 0, "keyboard"));
        }
        // More that can be put on: Do not disturb, the lock screen, the
        // speakers' mute.
        tiles.push(mk("dnd", "Do not disturb", if self.look.dnd { "on" } else { "off" }.into(), self.look.dnd, "bell-off"));
        tiles.push(mk("lock", "Lock", "screen".into(), false, "lock"));
        tiles.push(mk("mute", "Mute", if s.muted { "speakers off" } else { "speakers on" }.into(), s.muted, if s.muted { "volume-x" } else { "volume" }));
        // And the shortcuts you made.
        for sc in &self.shortcuts.list {
            if let Some(spec) = &sc.applet {
                let v = self.applets.view(&sc.id, spec);
                tiles.push(Tile { id: format!("sc:{}", sc.id).into(), kind: "applet".into(), name: sc.name.clone().into(), sub: v.glance.into(), on: v.running, glyph: glyphs::glyph(&sc.icon) });
                continue;
            }
            let on = sc.toggle && self.shortcuts.is_on(sc);
            let sub = if sc.toggle { if on { "on" } else { "off" } } else { "shortcut" };
            tiles.push(Tile { id: format!("sc:{}", sc.id).into(), kind: "shortcut".into(), name: sc.name.clone().into(), sub: sub.into(), on, glyph: glyphs::glyph(&sc.icon) });
        }
        // The control center shows the ones chosen, in the order chosen (what
        // is installed until chosen); the rest are there to add.
        let chosen = cc_layout();
        let shown: Vec<Tile> = chosen.iter().filter_map(|id| tiles.iter().find(|t| t.id.as_str() == id.as_str()).cloned()).collect();
        let more: Vec<Tile> = tiles.iter().filter(|t| !chosen.contains(&t.id.to_string())).cloned().collect();
        self.cc_shown = shown.iter().map(|t| t.id.to_string()).collect();
        let tiles = shown;
        let (bright, bright_label) = (self.brightness_slider(), self.brightness_label());
        // The equalizer on for some apps only: each stream gets its EQ switch.
        let raw_fx = theme::raw();
        let eq_per_app = raw_fx["eqEnabled"].as_bool().unwrap_or(false) && raw_fx["eqScope"].as_str() == Some("apps");
        let eq_apps: Vec<String> = serde_json::from_str(raw_fx["eqApps"].as_str().unwrap_or("[]")).unwrap_or_default();
        let mixer: Vec<crate::MixRow> = s
            .streams
            .iter()
            
            .map(|m| {
                let here = s.outputs.iter().find(|o| o.0 == m.sink);
                crate::MixRow {
                    index: m.index as i32,
                    title: m.app.clone().into(),
                    sub: m.media.clone().into(),
                    vol: m.volume.clamp(0.0, 1.0) as f32,
                    muted: m.mute,
                    pct: if m.mute { "muted".into() } else { format!("{}%", (m.volume * 100.0).round() as i32).into() },
                    has_out: s.outputs.len() > 1,
                    out_label: here.map(|o| if o.2.is_empty() { o.1.clone() } else { o.2.clone() }).unwrap_or_else(|| "Output".into()).into(),
                    has_eq: eq_per_app,
                    eq_on: eq_apps.contains(&m.key),
                }
            })
            .collect();
        for b in &self.bars {
            b.bar.set_net_label(s.net_label.clone().into());
            b.dock.set_net_label(s.net_label.clone().into());
            b.bar.set_net_icon(s.net_icon.into());
            b.dock.set_net_icon(s.net_icon.into());
            b.bar.set_volume_label(vol_label.clone().into());
            b.dock.set_volume_label(vol_label.clone().into());
            b.bar.set_volume_icon(vol_icon.into());
            b.dock.set_volume_icon(vol_icon.into());
            let p = &b.panels;
            p.set_tiles(model(tiles.clone()));
            p.set_more_tiles(model(more.clone()));
            p.set_mixer(model(mixer.clone()));
            p.set_mixer_device(if s.sink_desc.is_empty() { "Output".into() } else { s.sink_desc.clone().into() });
            p.set_mixer_sub(match s.streams.len() { 0 => "Nothing is playing".to_string(), 1 => "1 app playing".to_string(), n => format!("{n} apps playing") }.into());
            let devs = |l: &Vec<crate::daemon::AudioDev>| -> Vec<crate::AudioDev> {
                l.iter().map(|d| crate::AudioDev { name: d.name.clone().into(), label: d.label.clone().into(), sub: d.sub.clone().into(), glyph: crate::glyphs::glyph(d.glyph), current: d.current, dim: d.dim }).collect()
            };
            p.set_out_devs(model(devs(&s.out_devs)));
            p.set_in_devs(model(devs(&s.in_devs)));
            p.set_in_name(s.in_devs.iter().find(|d| d.current).map(|d| d.label.clone()).unwrap_or_default().into());
            p.set_off_cards(model(s.off_cards.iter().map(|o| crate::AudioOff { card: o.card.clone().into(), label: o.label.clone().into(), profile: o.profile.clone().into(), what: o.what.into() }).collect::<Vec<_>>()));
            p.set_mixer_chip(if s.streams.is_empty() { "Apps".to_string() } else { format!("Apps · {}", s.streams.len()) }.into());
            p.set_volume(s.volume as f32);
            p.set_muted(s.muted);
            p.set_monitors(model(
                self.displays
                    .iter()
                    .map(|(o, name, ddc, v)| crate::MonSlider {
                        output: o.clone().into(),
                        name: name.clone().into(),
                        value: *v as f32,
                        label: if *ddc {
                            if *v < 0.2 { "extra dim".to_string() } else { format!("{}%", ((*v - 0.2) / 0.8 * 100.0).round() as i32) }
                        } else {
                            format!("{}%", (*v * 100.0).round() as i32)
                        }
                        .into(),
                    })
                    .collect::<Vec<_>>(),
            ));
            p.set_has_brightness(s.brightness.is_some());
            p.set_brightness(bright as f32);
            p.set_brightness_label(bright_label.clone().into());
            p.set_has_mic(s.mic.is_some());
            if let Some((_, v, m)) = &s.mic {
                p.set_mic(*v as f32);
                p.set_mic_muted(*m);
            }
        }
    }

    /// The Wi-Fi and Bluetooth lists and the state around them.
    fn refresh_lists(&mut self) {
        let wifi_on = self.wifi_now();
        let s = &self.sound;
        let nets: Vec<crate::WifiRow> = s
            .aps
            .iter()
            .map(|a| crate::WifiRow {
                ssid: a.ssid.clone().into(),
                bars: ((a.signal + 12) / 25).clamp(1, 4) as i32,
                secure: a.secure,
                saved: a.saved.is_some(),
                active: a.active,
                busy: self.joining == a.ssid,
            })
            .collect();
        let asking_bars = s.aps.iter().find(|a| a.ssid == self.asking).map(|a| ((a.signal + 12) / 25).clamp(1, 4) as i32).unwrap_or(2);
        let devs: Vec<crate::BtRow> = s
            .bt_devices
            .iter()
            .map(|d| crate::BtRow {
                mac: d.mac.clone().into(),
                name: d.name.clone().into(),
                kind: if d.icon.starts_with("audio") { "audio".into() } else if d.icon.starts_with("input") { "input".into() } else if d.icon.contains("phone") { "phone".into() } else { "other".into() },
                paired: d.paired,
                connected: d.connected,
                battery: d.battery as i32,
                busy: self.bt_busy == d.mac,
            })
            .collect();
        let wifi_sub = if !wifi_on {
            if s.wifi_blocked { "Blocked by a hardware switch".to_string() } else { "Wi-Fi is off".to_string() }
        } else if let Some(a) = s.aps.iter().find(|a| a.active) {
            format!("Connected to {}", a.ssid)
        } else {
            "Not connected".to_string()
        };
        let paired = s.bt_devices.iter().filter(|d| d.paired).count();
        let bt_sub = if !s.bt_on {
            "Bluetooth is off".to_string()
        } else if s.bt_scanning {
            format!("{paired} paired · looking for others")
        } else {
            format!("{paired} paired")
        };
        for b in &self.bars {
            let p = &b.panels;
            p.set_cc_pane(self.cc_pane.clone().into());
            p.set_wifi_on(wifi_on);
            p.set_wifi_sub(wifi_sub.clone().into());
            p.set_networks(model(nets.clone()));
            p.set_asking(self.asking.clone().into());
            p.set_asking_open(!self.asking.is_empty() || self.asking_hidden);
            p.set_asking_hidden(self.asking_hidden);
            p.set_asking_bars(asking_bars);
            p.set_asking_busy(self.joining_secret && !self.joining.is_empty());
            p.set_wifi_note(self.wifi_note.clone().into());
            p.set_bt_on(s.bt_on);
            p.set_bt_sub(bt_sub.clone().into());
            p.set_devices(model(devs.clone()));
            p.set_pair_name(self.pairing.as_ref().map(|x| x.1.clone()).unwrap_or_default().into());
            p.set_pair_code(self.pairing.as_ref().map(|x| x.2.clone()).unwrap_or_default().into());
        }
    }

    /// Opens or leaves a list: the daemon reads every access point and
    /// scans, or looks for Bluetooth devices, only while one is on screen.
    fn set_cc_pane(&mut self, pane: &str) {
        if self.cc_pane == pane {
            return;
        }
        match self.cc_pane.as_str() {
            "wifi" => self.daemon.send(json!({ "cmd": "net-watch", "on": false })),
            "bluetooth" => self.daemon.send(json!({ "cmd": "bt-scan", "on": false })),
            _ => {}
        }
        self.cc_pane = pane.to_string();
        self.asking.clear();
        self.asking_hidden = false;
        self.wifi_note.clear();
        match pane {
            "wifi" => {
                self.daemon.send(json!({ "cmd": "net-watch", "on": true }));
                self.daemon.send(json!({ "cmd": "net-scan" }));
            }
            "bluetooth" => {
                self.daemon.send(json!({ "cmd": "bt-hello" }));
                self.daemon.send(json!({ "cmd": "bt-scan", "on": true }));
            }
            _ => {}
        }
        self.refresh_lists();
    }

    fn net(&mut self, mut cmd: serde_json::Value) {
        self.net_id += 1;
        cmd["id"] = json!(self.net_id);
        self.daemon.send(cmd);
    }

    /// The screen is being captured: by Hyprland's word (held through brief stops), or because the shell
    /// itself is recording. The bar's indicator changes only when this does.
    fn update_sharing(&mut self) {
        if self.sharing_off_at.is_some_and(|t| Instant::now() >= t) {
            self.sharing_off_at = None;
            self.hypr_sharing = false;
        }
        let rec = crate::capture::recording();
        self.recording_shown = rec;
        let now = self.hypr_sharing || rec;
        if now != self.sharing {
            self.sharing = now;
            self.refresh_privacy();
        }
    }

    fn refresh_privacy(&mut self) {
        let s = &self.sound;
        let mut rows: Vec<PrivacyRow> = Vec::new();
        rows.extend(s.mic_apps.iter().map(|a| PrivacyRow { kind: "mic".into(), name: a.clone().into() }));
        rows.extend(s.camera_apps.iter().map(|a| PrivacyRow { kind: "camera".into(), name: a.clone().into() }));
        if self.sharing {
            rows.push(PrivacyRow { kind: "screen".into(), name: "being shared".into() });
        }
        for b in &self.bars {
            b.bar.set_mic_in_use(!s.mic_apps.is_empty());
            b.dock.set_mic_in_use(!s.mic_apps.is_empty());
            b.bar.set_camera_in_use(!s.camera_apps.is_empty());
            b.dock.set_camera_in_use(!s.camera_apps.is_empty());
            b.bar.set_screen_shared(self.sharing);
            b.dock.set_screen_shared(self.sharing);
            b.panels.set_privacy(model(rows.clone()));
        }
    }

    fn refresh_drives(&mut self) {
        let rows: Vec<DriveRow> = self
            .sound
            .drives
            .iter()
            .map(|d| DriveRow {
                drive: d.path.clone().into(),
                name: d.name.clone().into(),
                detail: d.detail.clone().into(),
                part: d.part.clone().into(),
                mount: d.mount.clone().into(),
                mounted: !d.mount.is_empty(),
            })
            .collect();
        for b in &self.bars {
            b.bar.set_has_drives(!rows.is_empty());
            b.dock.set_has_drives(!rows.is_empty());
            b.panels.set_drives(model(rows.clone()));
        }
    }

    fn refresh_extras(&mut self) {
        let note = if self.updates_checking {
            "Checking…".to_string()
        } else if let Some(t) = self.updates_checked {
            let m = t.elapsed().as_secs() / 60;
            if m < 1 { "Checked just now".into() } else if m < 60 { format!("Checked {m} min ago") } else { format!("Checked {} h ago", m / 60) }
        } else {
            "Not checked yet".to_string()
        };
        let names: Vec<SharedString> = self.updates.iter().take(12).map(|n| n.clone().into()).collect();
        for b in &self.bars {
            b.bar.set_updates(self.updates.len() as i32);
            b.dock.set_updates(self.updates.len() as i32);
            b.bar.set_show_updates(self.look.updates_in_bar);
            b.dock.set_show_updates(self.look.updates_in_bar);
            b.bar.set_mail_unread(if self.look.mail_in_bar { self.mail.map(|n| n as i32).unwrap_or(-1) } else { -1 });
            b.dock.set_mail_unread(if self.look.mail_in_bar { self.mail.map(|n| n as i32).unwrap_or(-1) } else { -1 });
            b.panels.set_update_count(self.updates.len() as i32);
            b.panels.set_update_names(model(names.clone()));
            b.panels.set_update_note(note.clone().into());
        }
    }

    fn refresh_media(&mut self) {
        let m = &self.media;
        if m.art != self.art.0 {
            self.art = (m.art.clone(), None);
            if !m.art.is_empty() {
                let (url, tx) = (m.art.clone(), self.art_tx.clone());
                let mut wake = self.wake.try_clone().expect("wake");
                std::thread::spawn(move || {
                    let px = crate::art::album(&url, 256);
                    let _ = tx.send((url, px));
                    let _ = std::io::Write::write_all(&mut wake, b"!");
                });
            }
        }
        let player = m.bus.trim_start_matches("org.mpris.MediaPlayer2.").split('.').next().unwrap_or("").to_string();
        let player = player.chars().next().map(|c| c.to_uppercase().collect::<String>() + &player[c.len_utf8()..]).unwrap_or_default();
        let info = MediaInfo {
            available: m.available,
            playing: m.playing,
            title: m.title.clone().into(),
            artist: m.artist.clone().into(),
            has_art: self.art.1.is_some(),
            art: self.art.1.clone().unwrap_or_default(),
            progress: if m.length_us > 0 { (m.position_us as f32 / m.length_us as f32).clamp(0.0, 1.0) } else { 0.0 },
            has_length: m.length_us > 0,
            position: mmss(m.position_us).into(),
            length: mmss(m.length_us).into(),
            player: player.into(),
            can_prev: m.can_prev,
            can_next: m.can_next,
            can_toggle: m.can_toggle,
            can_seek: m.can_seek,
            album: m.album.clone().into(),
            identity: m.identity.clone().into(),
            shuffle: m.shuffle,
            can_shuffle: m.can_shuffle,
            loop_state: m.loop_state.clone().into(),
            can_loop: m.can_loop,
            volume: m.volume as f32,
            can_volume: m.can_volume,
        };
        for b in &self.bars {
            b.bar.set_media(info.clone());
            b.panels.set_media(info.clone());
        }
        if m.playing && !self.eq.running() {
            let tick = self.eq_tick.clone();
            let handles: Vec<slint::Weak<Bar>> = self.bars.iter().map(|b| b.bar.as_weak()).collect();
            self.eq.start(slint::TimerMode::Repeated, Duration::from_millis(83), move || {
                let mut t = tick.borrow_mut();
                *t = t.wrapping_add(1);
                for h in &handles {
                    if let Some(b) = h.upgrade() {
                        b.set_eq_tick(*t);
                    }
                }
            });
        } else if !m.playing {
            self.eq.stop();
        }
        if !m.available && self.open.as_ref().is_some_and(|o| o.1 == "media") {
            self.close_panel();
        }
    }

    /// A dbusmenu to show on the menu panel: a tray item's, or the focused
    /// app's own (key "app:menu").
    fn show_menu(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, key: String, heading: String, nested: bool, entries: Vec<tray::Entry>) {
        if entries.is_empty() && !nested {
            return;
        }
        if !nested {
            self.menu_stack.clear();
        }
        self.menu_key = key;
        self.menu_entries = entries.clone();
        let rows: Vec<MenuEntry> = entries
            .iter()
            .map(|e| MenuEntry {
                id: e.id,
                label: e.label.clone().into(),
                enabled: e.enabled,
                separator: e.separator,
                toggle: e.toggle,
                checked: e.checked,
                submenu: e.submenu,
                icon: Default::default(),
                has_icon: false,
            })
            .collect();
        for b in &self.bars {
            b.panels.set_menu(model(rows.clone()));
            b.panels.set_menu_heading(heading.clone().into());
            b.panels.set_menu_nested(nested);
            b.panels.set_menu_toggles(entries.iter().any(|e| e.toggle > 0));
        }
        if let Some((bar, x)) = self.menu_at {
            if self.open.as_ref().map(|o| o.1.as_str()) != Some("tray") {
                self.open_panel(shell, qh, bar, "tray", x);
            }
        }
        self.refresh_app_tops();
    }

    /// A module's name for a menu.
    fn module_label(&self, id: &str) -> String {
        if crate::barmods::is_builtin(id) {
            crate::barmods::name(id).to_string()
        } else {
            self.bar_plugins.get(id).map(|m| format!("{} (plugin)", m.name)).unwrap_or_else(|| id.to_string())
        }
    }

    /// The layout as it stands: every module, whether or not it has anything to show now.
    fn edit_layout(&self) -> crate::barmods::Layout {
        crate::barmods::layout(&theme::raw(), &self.bar_plugins.ids())
    }

    /// Write a layout, and show it at once on the bar and on the mock of it.
    fn save_layout(&mut self, l: &crate::barmods::Layout) {
        theme::set("barLeft", json!(l.left));
        theme::set("barRight", json!(l.right));
        theme::set("barHidden", json!(l.hidden));
        self.bar_sig.clear();
        self.refresh_bar_modules();
        self.refresh_bar_edit();
    }

    /// The bar's width, in its own units.
    fn bar_width(&self) -> f32 {
        self.bars.get(self.edit_bar).or(self.bars.first()).map(|b| b.bar.window().size().width as f32 / b.bar.window().scale_factor()).unwrap_or(1000.0)
    }

    /// Where each module on show sits: (bar width, left, right).
    fn edit_slots(&self) -> (f32, Vec<crate::barmods::Slot>, Vec<crate::barmods::Slot>) {
        let w = self.bar_width();
        (w, crate::barmods::slots(&self.bar_on_left, &self.bar_widths, w, false), crate::barmods::slots(&self.bar_on_right, &self.bar_widths, w, true))
    }

    /// A module's name on a chip.
    fn chip_label(&self, id: &str) -> String {
        if crate::barmods::is_builtin(id) {
            crate::barmods::short(id).to_string()
        } else {
            self.bar_plugins.get(id).map(|m| m.name.chars().take(14).collect()).unwrap_or_else(|| id.to_string())
        }
    }

    /// Start editing the bar where it is: an outline on each module, and the
    /// palette under the bar to drag from.
    fn start_bar_edit(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, bar: usize) {
        self.bar_edit = true;
        self.edit_bar = bar;
        self.refresh_bar_edit();
        let w = self.bar_width();
        self.open_panel(shell, qh, bar, "barpalette", w / 2.0);
        self.constrain_palette_input(shell);
    }

    /// The palette's panel is over the whole screen; only its own sheet takes
    /// clicks, so the bar underneath can be dragged on.
    fn constrain_palette_input(&mut self, shell: &mut wl::Shell) {
        let Some(host) = self.bars.get(self.edit_bar) else { return };
        let Some(id) = host.panel_surface else { return };
        let (w, bh) = (self.bar_width(), host.height);
        shell.set_input_rects(id, &[(((w / 2.0) - 300.0) as i32, bh as i32, 600, 460)]);
    }

    fn stop_bar_edit(&mut self) {
        self.bar_edit = false;
        self.edit_drag = None;
        self.edit_ghost = None;
        self.palette_ghost = None;
        self.edit_hint = -1.0;
        if self.open.as_ref().is_some_and(|o| o.1 == "barpalette") {
            self.close_panel();
        }
        self.refresh_bar_edit();
    }

    /// Where a drop at `x` would go: (side is the left, the index among that
    /// side's modules on show, the drop line's x).
    fn drop_at(&self, x: f32) -> (bool, usize, f32) {
        let (w, left, right) = self.edit_slots();
        let is_left = crate::barmods::is_left(&left, &right, w, x);
        let side = if is_left { &left } else { &right };
        let j = crate::barmods::index_for(side, x);
        (is_left, j, crate::barmods::hint_x(side, j, w, !is_left))
    }

    /// Put `id` where a drop at `x` goes (the module may be new to the bar).
    fn place_module(&mut self, id: &str, x: f32) {
        let (is_left, j, _) = self.drop_at(x);
        let (_, left, right) = self.edit_slots();
        let mut l = self.edit_layout();
        l.hidden.retain(|h| h != id);
        l.left.retain(|m| m != id);
        l.right.retain(|m| m != id);
        // Rebuild each side from what the bar had, so a module that was on show elsewhere is moved.
        if is_left {
            crate::barmods::insert_at(&mut l.left, &left, j, id);
        } else {
            crate::barmods::insert_at(&mut l.right, &right, j, id);
        }
        self.save_layout(&l);
    }

    fn hide_module(&mut self, id: &str) {
        let mut l = self.edit_layout();
        l.left.retain(|m| m != id);
        l.right.retain(|m| m != id);
        if !l.hidden.iter().any(|h| h == id) {
            l.hidden.push(id.to_string());
        }
        self.save_layout(&l);
    }

    /// The pointer on the bar while it is edited.
    fn edit_pointer(&mut self, kind: i32, x: f32, y: f32) {
        let bh = self.bars.get(self.edit_bar).map(|b| b.height).unwrap_or(40.0);
        let (_, left, right) = self.edit_slots();
        match kind {
            0 => {
                // The × at a module's corner takes it off.
                if y < 15.0 {
                    if let Some(s) = left.iter().chain(right.iter()).find(|s| x >= s.x - 5.0 && x <= s.x + 11.0) {
                        let id = s.id.clone();
                        self.hide_module(&id);
                        return;
                    }
                }
                if let Some(s) = crate::barmods::hit(&left, x).map(|i| &left[i]).or_else(|| crate::barmods::hit(&right, x).map(|i| &right[i])) {
                    self.edit_drag = Some((s.id.clone(), true));
                    self.edit_ghost = Some((x, s.w, self.chip_label(&s.id)));
                    self.edit_hint = -1.0;
                    self.refresh_bar_edit();
                }
            }
            1 => {
                let Some((id, _)) = self.edit_drag.clone() else { return };
                let w = self.edit_slots().1.iter().chain(self.edit_slots().2.iter()).find(|s| s.id == id).map(|s| s.w).unwrap_or(80.0);
                // Pulled down off the bar: it would be taken away.
                self.edit_removing = y > bh + 14.0;
                self.edit_ghost = Some((x, w, self.chip_label(&id)));
                self.edit_hint = if self.edit_removing { -1.0 } else { self.drop_at(x).2 };
                self.refresh_edit_drag();
            }
            _ => {
                let Some((id, _)) = self.edit_drag.take() else { return };
                let removing = self.edit_removing;
                self.edit_removing = false;
                self.edit_ghost = None;
                self.edit_hint = -1.0;
                if removing {
                    self.hide_module(&id);
                } else {
                    self.place_module(&id, x);
                }
                self.refresh_bar_edit();
            }
        }
    }

    /// The pointer on a chip of the palette (screen coordinates).
    fn palette_pointer(&mut self, kind: i32, id: &str, x: f32, y: f32) {
        let bh = self.bars.get(self.edit_bar).map(|b| b.height).unwrap_or(40.0);
        let over_bar = y <= bh + 6.0;
        match kind {
            0 | 1 => {
                let first = self.palette_ghost.is_none();
                self.edit_drag = Some((id.to_string(), false));
                self.palette_ghost = Some((x, y, self.chip_label(id)));
                self.edit_hint = if over_bar { self.drop_at(x).2 } else { -1.0 };
                if !first {
                    // Moving: only the drop line changes (the chip follows the pointer in
                    // the panel itself).
                    self.refresh_edit_drag();
                    return;
                }
            }
            _ => {
                self.edit_drag = None;
                self.palette_ghost = None;
                self.edit_hint = -1.0;
                if over_bar {
                    self.place_module(id, x);
                }
            }
        }
        self.refresh_bar_edit();
    }

    /// While a drag goes on: only what changes with the pointer, which is little, so
    /// the bar is not rebuilt at every move.
    fn refresh_edit_drag(&mut self) {
        for b in &self.bars {
            b.bar.set_edit_hint(self.edit_hint);
            b.bar.set_edit_removing(self.edit_removing);
        }
    }

    /// What the bar and the palette show of the editing.
    fn refresh_bar_edit(&mut self) {
        let (_, left, right) = self.edit_slots();
        let dragging = self.edit_drag.as_ref().filter(|d| d.1).map(|d| d.0.clone());
        let slots: Vec<crate::EditSlot> = left
            .iter()
            .chain(right.iter())
            .filter(|s| s.w > 0.0)
            .map(|s| crate::EditSlot { id: s.id.clone().into(), label: self.chip_label(&s.id).into(), x: s.x, w: s.w, dragging: dragging.as_deref() == Some(s.id.as_str()) })
            .collect();
        // The palette: every module there is, the ones on the bar marked.
        let l = self.edit_layout();
        let mut ids: Vec<String> = crate::barmods::LEFT.iter().chain(crate::barmods::RIGHT.iter()).map(|s| s.to_string()).collect();
        ids.extend(self.bar_plugins.ids());
        let items: Vec<crate::PaletteItem> = ids
            .iter()
            .map(|id| crate::PaletteItem { id: id.clone().into(), label: self.chip_label(id).into(), plugin: !crate::barmods::is_builtin(id), on_bar: l.left.contains(id) || l.right.contains(id) })
            .collect();
        for b in &self.bars {
            b.bar.set_editing(self.bar_edit);
            b.bar.set_edit_slots(model(slots.clone()));
            b.bar.set_edit_hint(self.edit_hint);
            b.bar.set_edit_removing(self.edit_removing);
            b.bar.set_edit_ghost_on(self.edit_ghost.is_some());
            if let Some((gx, gw, label)) = &self.edit_ghost {
                b.bar.set_edit_ghost_x(*gx);
                b.bar.set_edit_ghost_w(*gw);
                b.bar.set_edit_ghost_label(label.clone().into());
            }
            b.panels.set_palette(model(items.clone()));
            b.panels.set_palette_ghost_on(self.palette_ghost.is_some());
            if let Some((_, _, label)) = &self.palette_ghost {
                b.panels.set_palette_ghost_label(label.clone().into());
            }
        }
    }

    /// The bar's modules, as each side has them: in the order of the layout
    /// (theme.json, barmods.rs), the ones that have something to show, with
    /// a plugin's last output. Sent to the bars only when they changed.
    fn refresh_bar_modules(&mut self) {
        use crate::barmods;
        let Some(first) = self.bars.first() else { return };
        let layout = barmods::layout(&theme::raw(), &self.bar_plugins.ids());
        let b = &first.bar;
        let present = |id: &str| -> bool {
            match id {
                "tray" => b.get_show_tray() && self.tray_items.len() > 0,
                "privacy" => b.get_mic_in_use() || b.get_camera_in_use() || b.get_screen_shared(),
                "timers" => b.get_has_timer(),
                "updates" => b.get_show_updates() && b.get_updates() > 0,
                "mail" => b.get_mail_unread() >= 0,
                "drives" => b.get_has_drives(),
                "appmenus" => slint::Model::row_count(&b.get_app_menus()) > 0,
                _ => true,
            }
        };
        let build = |ids: &[String]| -> Vec<crate::BarModule> {
            ids.iter()
                .filter(|id| present(id))
                .filter_map(|id| {
                    if id.starts_with("plugin:") {
                        let o = self.bar_plugins.shown(id);
                        // Nothing to show yet, or nothing to say now: not there.
                        if o.text.is_empty() && o.icon.is_empty() {
                            return None;
                        }
                        Some(crate::BarModule {
                            id: id.clone().into(),
                            kind: "plugin".into(),
                            text: o.text.clone().into(),
                            has_icon: !o.icon.is_empty(),
                            icon: if o.icon.is_empty() { Default::default() } else { glyphs::glyph(&o.icon) },
                            tint: o.tint,
                            tooltip: o.tooltip.clone().into(),
                        })
                    } else {
                        Some(crate::BarModule { id: id.clone().into(), kind: "builtin".into(), text: "".into(), icon: Default::default(), has_icon: false, tint: 0, tooltip: "".into() })
                    }
                })
                .collect()
        };
        let (left, right) = (build(&layout.left), build(&layout.right));
        self.bar_on_left = left.iter().map(|m| m.id.to_string()).collect();
        self.bar_on_right = right.iter().map(|m| m.id.to_string()).collect();
        let sig = format!(
            "{}|{}|{}",
            self.bars.len(),
            left.iter().map(|m| format!("{}:{}:{}", m.id, m.text, m.tint)).collect::<Vec<_>>().join(","),
            right.iter().map(|m| format!("{}:{}:{}:{}", m.id, m.text, m.tint, m.has_icon)).collect::<Vec<_>>().join(","),
        );
        if sig == self.bar_sig {
            return;
        }
        self.bar_sig = sig;
        for bar in &self.bars {
            bar.bar.set_left_modules(model(left.clone()));
            bar.bar.set_right_modules(model(right.clone()));
            // A taskbar's status area is Windows': tray, indicators, network and sound, clock,
            // notifications. The counters and shortcuts the top bar carries stay off it.
            bar.dock.set_right_modules(model(right.iter().filter(|m| !["updates", "mail", "drives", "power"].contains(&m.id.as_str())).cloned().collect::<Vec<_>>()));
        }
    }

    /// What a tick or a press of an applet asks of the shell.
    fn apply_effects(&mut self, fx: Vec<crate::applets::Effect>) {
        for e in fx {
            match e {
                crate::applets::Effect::Run(steps) => shortcuts::run(steps),
                crate::applets::Effect::Notify(title, text) => shortcuts::run(vec![format!("notify {title} | {text}")]),
            }
        }
    }

    /// The open applet's panel, from its state now.
    fn refresh_applet(&mut self, widgets: bool) {
        let Some(id) = self.applet_open.clone() else { return };
        let Some(sc) = self.shortcuts.get(&id).cloned() else { return };
        let Some(spec) = &sc.applet else { return };
        let v = self.applets.view(&id, spec);
        let buttons: Vec<crate::AppletButton> = v.buttons.iter().map(|(i, l, p)| crate::AppletButton { id: i.clone().into(), label: l.clone().into(), primary: *p }).collect();
        for b in &self.bars {
            let p = &b.panels;
            p.set_applet_title(sc.name.clone().into());
            p.set_applet_big(v.big.clone().into());
            p.set_applet_sub(v.sub.clone().into());
            p.set_applet_progress(v.progress);
            p.set_applet_buttons(model(buttons.clone()));
        }
        // A tool's widgets only when asked: they are rebuilt as a whole, which
        // would take the cursor out of a field being typed in.
        if widgets {
            let rows: Vec<crate::AppletWidget> = v
                .widgets
                .iter()
                .map(|w| crate::AppletWidget {
                    kind: w.kind.clone().into(),
                    id: w.id.clone().into(),
                    label: w.label.clone().into(),
                    text: w.text.clone().into(),
                    value: w.value.clone().into(),
                    options: model(w.options.iter().map(|o| SharedString::from(o.as_str())).collect()),
                    pick: w.pick,
                    num: w.num,
                    min: w.min,
                    max: w.max,
                    step: w.step,
                    unit: w.unit.clone().into(),
                    on: w.on,
                    primary: w.primary,
                    placeholder: w.placeholder.clone().into(),
                })
                .collect();
            for b in &self.bars {
                b.panels.set_applet_widgets(model(rows.clone()));
            }
        }
    }

    /// The name of the focused app, as the bar shows it.
    fn active_app_name(&self) -> String {
        self.dock_labels.get(&self.active_class).cloned().unwrap_or_else(|| self.active_class.clone())
    }

    /// The menus the shell makes itself: the app's name menu (`MENU_APP`) and
    /// the plain Edit menu (`MENU_EDIT`), as a heading and entries.
    fn builtin_menu(&self, which: i32) -> (String, Vec<tray::Entry>) {
        let item = |id: i32, label: String| tray::Entry { id, label, enabled: true, separator: false, toggle: 0, checked: false, submenu: false };
        let sep = || tray::Entry { id: -1, label: String::new(), enabled: false, separator: true, toggle: 0, checked: false, submenu: false };
        let name = self.active_app_name();
        if which == MENU_APP {
            let others = self.clients.iter().any(|c| !c.minimised && c.class != self.active_class);
            let hidden = self.clients.iter().any(|c| c.minimised);
            let mut hide_others = item(B_HIDE_OTHERS, "Hide Others".into());
            hide_others.enabled = others;
            let mut show_all = item(B_SHOW_ALL, "Show All".into());
            show_all.enabled = hidden;
            (name.clone(), vec![item(B_SETTINGS, "Settings…".into()), sep(), item(B_HIDE, format!("Hide {name}")), hide_others, show_all, sep(), item(B_QUIT, format!("Quit {name}"))])
        } else {
            (
                "Edit".into(),
                vec![item(B_UNDO, "Undo".into()), item(B_REDO, "Redo".into()), sep(), item(B_CUT, "Cut".into()), item(B_COPY, "Copy".into()), item(B_PASTE, "Paste".into()), item(B_SELECT_ALL, "Select All".into()), sep(), item(B_FIND, "Find".into())],
            )
        }
    }

    /// An entry of the shell's own app menus. The panel is already closed, so
    /// the app is the window with focus again.
    fn builtin_click(&mut self, id: i32) {
        let same: Vec<String> = self.clients.iter().filter(|c| c.class == self.active_class).map(|c| c.address.clone()).collect();
        let ws = hypr::json("j/activeworkspace")["id"].as_i64().unwrap_or(1);
        match id {
            B_SETTINGS => send_shortcut("CTRL", "comma"),
            B_HIDE => same.iter().for_each(|a| crate::dock::minimise(a)),
            B_HIDE_OTHERS => {
                for c in self.clients.iter().filter(|c| !c.minimised && c.class != self.active_class && c.workspace == ws) {
                    crate::dock::minimise(&c.address);
                }
            }
            B_SHOW_ALL => {
                for c in self.clients.iter().filter(|c| c.minimised) {
                    crate::dock::restore(&c.address, ws);
                }
            }
            B_QUIT => same.iter().for_each(|a| crate::dock::close(a)),
            B_UNDO => send_shortcut("CTRL", "z"),
            B_REDO => send_shortcut("CTRL SHIFT", "z"),
            B_CUT => send_shortcut("CTRL", "x"),
            B_COPY => send_shortcut("CTRL", "c"),
            B_PASTE => send_shortcut("CTRL", "v"),
            B_SELECT_ALL => send_shortcut("CTRL", "a"),
            B_FIND => send_shortcut("CTRL", "f"),
            _ => {}
        }
        self.refresh_dock();
    }

    /// The focused app's menus on every bar, and which is open.
    fn refresh_app_tops(&mut self) {
        let mut tops: Vec<AppTop> = self.app_tops.iter().filter(|t| !t.separator).map(|t| AppTop { id: t.id, label: t.label.clone().into(), enabled: t.enabled }).collect();
        // An app that publishes no menu gets a plain Edit one, which sends the
        // usual shortcuts to it.
        if tops.is_empty() && !self.active_class.is_empty() {
            tops.push(AppTop { id: MENU_EDIT, label: "Edit".into(), enabled: true });
        }
        let lit = self.open.as_ref().is_some_and(|o| o.1 == "tray") && (self.menu_key == "app:menu" || self.menu_key == "app:builtin");
        let open = if lit { self.menu_top } else { -100 };
        for b in &self.bars {
            b.bar.set_app_menus(model(tops.clone()));
            b.bar.set_app_menu_open(open);
        }
    }

    fn refresh_tray(&mut self) {
        let items: Vec<TrayItem> = self
            .tray_items
            .iter()
            .map(|i| TrayItem {
                key: i.key.clone().into(),
                has_icon: i.icon.is_some(),
                icon: i.icon.clone().map(slint::Image::from_rgba8).unwrap_or_default(),
                letter: i.title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into()).into(),
                tip: i.title.clone().into(),
                passive: i.passive,
            })
            .collect();
        for b in &self.bars {
            b.bar.set_tray(model(items.clone()));
            b.dock.set_tray(model(items.clone()));
        }
    }

    fn note_row(n: &Stored) -> Note {
        Note {
            id: n.id as i32,
            app: n.app.clone().into(),
            summary: n.summary.clone().into(),
            body: n.body.clone().into(),
            time: ago(n.at).into(),
            has_icon: n.icon.is_some(),
            icon: n.icon.clone().unwrap_or_default(),
            urgent: n.urgent,
            actions: model(
                n.actions
                    .iter()
                    .filter(|(k, l)| k != "default" && !l.is_empty())
                    .map(|(k, l)| NoteAction { key: k.clone().into(), label: l.clone().into() })
                    .collect(),
            ),
        }
    }

    fn refresh_note_models(&mut self) {
        let rows: Vec<Note> = self.notes.iter().map(Self::note_row).collect();
        for b in &self.bars {
            b.bar.set_notifications(rows.len() as i32);
            b.dock.set_notifications(rows.len() as i32);
            b.panels.set_notes(model(rows.clone()));
        }
    }

    fn refresh_notes(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        self.refresh_note_models();
        self.refresh_toasts(shell, qh);
    }

    fn refresh_toasts(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        self.toast_list.retain(|(id, _)| self.notes.iter().any(|n| n.id == *id));
        // Newest at the top, three at most, as NotificationToasts.qml.
        let rows: Vec<Note> = self
            .toast_list
            .iter()
            .rev()
            .take(3)
            .filter_map(|(id, _)| self.notes.iter().find(|n| n.id == *id))
            .map(Self::note_row)
            .collect();
        let any = !rows.is_empty();
        self.toasts.set_notes(model(rows));
        if !any {
            self.toast_hover = false;
            if let Some(id) = self.toast_surface.take() {
                shell.remove(id);
            }
            return;
        }
        let width = 376 + 12;
        self.toasts.set_bottom(self.look.taskbar);
        let height = (self.toasts.get_wanted_height().ceil() as u32).max(1);
        match self.toast_surface {
            Some(id) => shell.resize(id, width, height),
            None => {
                // On the monitor in use.
                let focused = self.focused_bar();
                let output = self.bars.get(focused).map(|b| b.output.clone());
                self.toast_surface = Some(shell.add_window(qh, self.toast_window.clone(), output.as_ref(), &wl::Placement {
                    namespace: "hyprshell:panel",
                    layer: Layer::Overlay,
                    anchor: if self.look.taskbar { Anchor::BOTTOM | Anchor::RIGHT } else { Anchor::TOP | Anchor::RIGHT },
                    width,
                    height,
                    exclusive: 0,
                    keyboard: KeyboardInteractivity::None,
                }));
            }
        }
    }

    fn incoming(&mut self, n: notify::Incoming) {
        let replaced = self.notes.iter().position(|s| s.id == n.id);
        // Kept in the daemon's history, as the Quickshell shell does.
        if !n.transient && replaced.is_none() {
            self.daemon.send(json!({
                "cmd": "nh-add", "app": n.app, "summary": n.summary, "body": n.body,
                "icon": n.icon_name, "urgency": n.urgency
            }));
        }
        let stored = Stored {
            id: n.id,
            app: n.app,
            summary: n.summary,
            body: n.body,
            icon: n.icon.map(slint::Image::from_rgba8),
            urgent: n.urgency >= 2,
            actions: n.actions,
            at: SystemTime::now(),
        };
        let urgent = stored.urgent;
        match replaced {
            Some(i) => self.notes[i] = stored,
            None => self.notes.insert(0, stored),
        }
        // A banner, unless Do not disturb holds it back (urgent ones still
        // show) or the notification center is open to see it in.
        let centre_open = self.open.as_ref().is_some_and(|o| o.1 == "notifications");
        if (!self.look.dnd || urgent) && !centre_open {
            let until = if urgent {
                None
            } else {
                Some(Instant::now() + Duration::from_millis(if n.timeout > 0 { n.timeout.clamp(2000, 30000) as u64 } else { 6000 }))
            };
            self.toast_list.retain(|(id, _)| *id != n.id);
            self.toast_list.push((n.id, until));
        }
        if n.transient {
            // Shown, not kept: gone from the list when the banner goes.
        }
    }

    fn forget(&mut self, id: u32) {
        self.notes.retain(|n| n.id != id);
        self.toast_list.retain(|(i, _)| *i != id);
    }

    fn focused_bar(&self) -> usize {
        let monitors = hypr::json("j/monitors");
        let name = monitors.as_array().and_then(|ms| ms.iter().find(|m| m["focused"] == true)).and_then(|m| m["name"].as_str()).unwrap_or("").to_string();
        self.bars.iter().position(|b| b.monitor == name).unwrap_or(0)
    }

    // ── panels ───────────────────────────────────────────────────────────

    fn open_panel(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, bar: usize, which: &str, x: f32) {
        // The blur rules, in place before the panel maps (blur.rs).
        let blur_mode = theme::raw()["shellBlurMode"].as_str().unwrap_or("auto").to_string();
        self.blur.sync_now(&blur_mode);
        if let Some((b, _)) = self.open.clone() {
            if b != bar {
                self.close_panel();
            }
        }
        if which == "calendar" && self.open.as_ref().map(|o| o.1.as_str()) != Some("calendar") {
            self.month_offset = 0;
            self.refresh_month();
        }
        if which == "media" {
            // The seek bar is on screen: read the player twice a second.
            let _ = self.media_cmd.send(mpris::Cmd::Watch(true));
        }
        if which == "power" {
            self.refresh_session();
        }
        if which == "clipboard" {
            self.clip_query.clear();
            for b in &self.bars {
                b.panels.set_clip_query("".into());
            }
            self.refresh_clip();
        }
        if which == "control" {
            self.daemon.send(json!({ "cmd": "bl-watch", "on": true }));
            self.daemon.send(json!({ "cmd": "bt-hello" }));
        }
        if which == "notifications" {
            // Seen now: the banners for these go.
            self.toast_list.clear();
            self.refresh_toasts(shell, qh);
            self.refresh_note_models();
        }
        let (m, grows) = (self.look.motion, self.look.panels_grow);
        self.last_frame = Instant::now();
        let Some(host) = self.bars.get_mut(bar) else { return };
        host.panels.set_anchor(x);
        // Appearance.panelTop: the bar's setting plus a gap, not the scaled surface.
        host.panels.set_top(self.look.bar_height + 10.0);
        host.panels.set_taskbar(host.dock_geom.taskbar);
        host.panels.set_tb_bottom(host.dock_geom.breadth + 10.0);
        // Switching from one panel to another starts the new one afresh.
        let fresh = host.panels.get_which().as_str() != which;
        host.panels.set_which(which.into());
        host.bar.set_open_panel(which.into());
        host.dock.set_open_panel(which.into());
        host.closing = false;
        host.anim.up = which == "appmenu";
        host.anim.show(fresh, grows, &m);
        host.anim.apply(&host.panels);
        if let Some(id) = host.panel_surface {
            shell.set_input(id, true);
            // A panel that was just closed queued "no clicks" for its surface; this one
            // is using it now, so that is withdrawn (or it would arrive a frame later and
            // leave the new panel unclickable).
            self.pending_input.retain(|p| *p != id);
        }
        if host.panel_surface.is_none() {
            host.panel_surface = Some(shell.add_window(qh, host.panel_window.clone(), Some(&host.output), &wl::Placement {
                namespace: "hyprshell:panel",
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                width: 0,
                height: 0,
                // Over the whole output, the bar included: a click on the
                // bar's empty part closes the panel too.
                exclusive: -1,
                keyboard: KeyboardInteractivity::OnDemand,
            }));
        }
        self.open = Some((bar, which.into()));
    }

    fn close_panel(&mut self) {
        let Some((bar, which)) = self.open.take() else { return };
        if which == "tray" {
            self.refresh_app_tops();
        }
        if which == "barpalette" && self.bar_edit {
            self.bar_edit = false;
            self.edit_drag = None;
            self.edit_ghost = None;
            self.palette_ghost = None;
            self.edit_hint = -1.0;
            self.refresh_bar_edit();
        }
        if which == "media" {
            let _ = self.media_cmd.send(mpris::Cmd::Watch(false));
        }
        if which == "control" {
            self.daemon.send(json!({ "cmd": "bl-watch", "on": false }));
            self.set_cc_pane("");
        }
        if which == "notifications" {
            // Back to the live list, with the search emptied, as the QML panel does.
            self.hist_active = false;
            self.hist_query.clear();
            for b in &self.bars {
                b.panels.set_nc_view("now".into());
                b.panels.set_hist_query("".into());
            }
        }
        if which == "tray" {
            self.menu_at = None;
            self.menu_stack.clear();
        }
        let (m, grows) = (self.look.motion, self.look.panels_grow);
        self.last_frame = Instant::now();
        if let Some(host) = self.bars.get_mut(bar) {
            host.bar.set_open_panel("".into());
            host.dock.set_open_panel("".into());
            host.closing = true;
            host.anim.hide(grows, &m);
            // The dock was held in view by the panel (and, for its own menu, by the pointer
            // having been on it): it goes after a moment unless the pointer is on it again.
            host.hide_at = Some(Instant::now() + Duration::from_millis(500));
            // Clicks go through to what's under it while it fades.
            if let Some(id) = host.panel_surface {
                shell_input_off(id, &mut self.pending_input);
            }
        }
    }

    fn toggle_panel(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, bar: usize, which: &str, x: f32) {
        if self.open.as_ref().is_some_and(|(b, w)| *b == bar && w == which) {
            self.close_panel();
        } else {
            self.open_panel(shell, qh, bar, which, x);
        }
    }

    /// From a key, with no button to hang under: the focused monitor's,
    /// at the right-hand edge.
    fn toggle_from_key(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, which: &str) {
        let bar = self.focused_bar();
        self.toggle_panel(shell, qh, bar, which, 100000.0);
    }

    fn refresh_month(&mut self) {
        let (title, cells) = month(self.month_offset);
        for b in &self.bars {
            b.panels.set_month(title.clone().into());
            b.panels.set_cells(model(cells.clone()));
            b.panels.set_month_away(self.month_offset != 0);
        }
    }

    // ── doing ────────────────────────────────────────────────────────────

    pub fn run_actions(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        // The lock screen's keys and clicks, this frame.
        if self.lock.has_actions() {
            self.step_lock(shell, qh, 0.0);
        }
        if !self.prompt_acts.borrow().is_empty() {
            self.step_polkit(shell, qh);
        }
        self.maker.poll();
        // Window pictures that have come: onto the cards that show them.
        while let Ok(t) = self.thumbs.rx.try_recv() {
            let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&t.rgba, t.w, t.h);
            let img = slint::Image::from_rgba8(buf);
            self.overview.picture(&t.id, img.clone());
            self.pics.insert(t.id.clone(), img.clone());
            self.switcher.picture(&t.id, img);
            if self.prev_info.iter().any(|w| w.2 == t.id) {
                self.publish_preview();
            }
        }
        if !self.maker.acts.borrow().is_empty() {
            let acts: Vec<crate::maker::Act> = std::mem::take(&mut *self.maker.acts.borrow_mut());
            for a in acts {
                if self.maker.act(a) {
                    self.close_maker(shell);
                }
                if let Some(kind) = self.maker.want.take() {
                    self.maker.spawn_import(&kind, self.wake.try_clone().expect("wake"));
                }
            }
        }
        if !self.snip_acts.borrow().is_empty() {
            self.step_capture(shell, qh);
        }
        let sw: Vec<crate::switch_ui::Act> = std::mem::take(&mut *self.switch_acts.borrow_mut());
        let any = !sw.is_empty();
        for a in sw {
            self.switcher.act(a);
        }
        if any {
            self.step_switcher(shell, qh);
        }
        let ov: Vec<crate::overview::Act> = std::mem::take(&mut *self.over_acts.borrow_mut());
        if !ov.is_empty() {
            for a in ov {
                use crate::overview::Act;
                match a {
                    Act::Focus(i) => {
                        if let Some((addr, min, ws)) = self.overview.client(i) {
                            crate::dock::focus(&addr, min, self.overview.current_ws());
                            let _ = ws;
                        }
                        self.overview.close();
                    }
                    Act::Close(i) => {
                        if let Some((addr, _, _)) = self.overview.client(i) {
                            crate::dock::close(&addr);
                        }
                    }
                    Act::FocusWs(id) => {
                        crate::hypr::dispatch(&format!("hl.dsp.focus({{ workspace = {id} }})"), &format!("workspace {id}"));
                        self.overview.close();
                    }
                    Act::Move(i, ws) => {
                        if let Some((addr, _, _)) = self.overview.client(i) {
                            crate::hypr::dispatch(
                                &format!("hl.dsp.window.move({{ workspace = {ws}, follow = false, window = \"address:{addr}\" }})"),
                                &format!("movetoworkspacesilent {ws},address:{addr}"),
                            );
                        }
                        // The overview stays: it reads the windows again once
                        // Hyprland has tiled them where they went.
                        self.overview_refresh = Some(Instant::now() + Duration::from_millis(150));
                    }
                    Act::Reorder(from, to) => {
                        for (addr, ws) in self.overview.reorder(from.max(0) as usize, to.max(0) as usize) {
                            crate::hypr::dispatch(
                                &format!("hl.dsp.window.move({{ workspace = {ws}, follow = false, window = \"address:{addr}\" }})"),
                                &format!("movetoworkspacesilent {ws},address:{addr}"),
                            );
                        }
                        self.overview_refresh = Some(Instant::now() + Duration::from_millis(200));
                    }
                    Act::Cancel => self.overview.close(),
                }
            }
            self.step_overview(shell, qh);
        }
        let acts: Vec<crate::launch_ui::Act> = std::mem::take(&mut *self.launch_acts.borrow_mut());
        for a in acts {
            let wants = self.launcher.act(a, &mut self.daemon);
            self.launcher_wants(shell, qh, wants);
        }
        loop {
            let batch: Vec<Action> = std::mem::take(&mut *self.actions.borrow_mut());
            if batch.is_empty() {
                return;
            }
            for a in batch {
                self.act(shell, qh, a);
            }
        }
    }

    fn set_volume(&mut self, v: f64) {
        if !self.sound.have_audio {
            return;
        }
        self.sound.volume = v.clamp(0.0, 1.0);
        self.sound.volume_pin = Some(Instant::now() + Duration::from_millis(600));
        self.daemon.send(json!({ "cmd": "pa-volume", "name": self.sound.sink, "volume": self.sound.volume }));
        if self.sound.muted {
            self.daemon.send(json!({ "cmd": "pa-mute", "name": self.sound.sink, "mute": false }));
            self.sound.muted = false;
        }
        self.refresh_sound();
    }

    fn set_brightness(&mut self, v: f64) {
        if self.sound.bl_max == 0 {
            return;
        }
        // Setting the backlight leaves extra dim (Brightness.set).
        if self.extra_dim < 0.999 {
            self.apply_dim(1.0);
        }
        let v = v.clamp(0.01, 1.0);
        self.sound.brightness = Some(v);
        self.daemon.send(json!({ "cmd": "bl-set", "value": ((v * self.sound.bl_max as f64).round() as u64).max(1) }));
        self.refresh_sound();
    }

    fn act(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, a: Action) {
        match a {
            Action::TogglePanel(bar, which, x) => {
                if which == "window" && !self.bars.get(bar).is_some_and(|b| b.bar.get_has_client()) {
                    return;
                }
                self.toggle_panel(shell, qh, bar, &which, x);
            }
            Action::ClosePanel => self.close_panel(),
            Action::Workspace(id) => hypr::dispatch(&format!("hl.dsp.focus({{ workspace = {id} }})"), &format!("workspace {id}")),
            Action::WorkspaceStep(d) => {
                let w = if d < 0 { "m-1" } else { "m+1" };
                hypr::dispatch(&format!("hl.dsp.focus({{ workspace = \"{w}\" }})"), &format!("workspace {w}"));
            }
            Action::VolumeStep(d) => {
                self.set_volume(self.sound.volume + 0.05 * d as f64);
                self.show_osd(shell, qh, "volume");
            }
            Action::SetVolume(v) => self.set_volume(v as f64),
            Action::ToggleMute => {
                if self.sound.have_audio {
                    self.sound.muted = !self.sound.muted;
                    self.daemon.send(json!({ "cmd": "pa-mute", "name": self.sound.sink, "mute": self.sound.muted }));
                    self.refresh_sound();
                }
            }
            Action::SetBrightness(v) => self.set_brightness_slider(v as f64),
            Action::SetMonitor(o, v) => self.set_monitor(&o, v as f64),
            Action::SetMic(v) => {
                if let Some((name, vol, muted)) = self.sound.mic.as_mut() {
                    *vol = (v as f64).clamp(0.0, 1.0);
                    self.daemon.send(json!({ "cmd": "pa-source-volume", "name": name, "volume": *vol }));
                    if *muted {
                        *muted = false;
                        self.daemon.send(json!({ "cmd": "pa-source-mute", "name": name, "mute": false }));
                    }
                    self.refresh_sound();
                }
            }
            Action::ToggleMic => {
                if let Some((name, _, muted)) = self.sound.mic.as_mut() {
                    *muted = !*muted;
                    self.daemon.send(json!({ "cmd": "pa-source-mute", "name": name, "mute": *muted }));
                    self.refresh_sound();
                }
            }
            Action::Media(c) => {
                let _ = self.media_cmd.send(c);
            }
            Action::Power(what) => {
                self.close_panel();
                self.power(&what);
            }
            Action::WindowAct(what) => {
                self.close_panel();
                let (lua, old) = match what.as_str() {
                    "fullscreen" => ("hl.dsp.window.fullscreen({ mode = \"fullscreen\", action = \"toggle\" })", "fullscreen 0"),
                    "maximize" => ("hl.dsp.window.fullscreen({ mode = \"maximized\", action = \"toggle\" })", "fullscreen 1"),
                    "float" => ("hl.dsp.window.float({ action = \"toggle\" })", "togglefloating"),
                    "pin" => ("hl.dsp.window.pin()", "pin"),
                    "center" => ("hl.dsp.window.center()", "centerwindow"),
                    "togglesplit" => ("hl.dsp.layout(\"togglesplit\")", "togglesplit"),
                    "next" => ("hl.dsp.window.move({ workspace = \"+1\" })", "movetoworkspace +1"),
                    "prev" => ("hl.dsp.window.move({ workspace = \"-1\" })", "movetoworkspace -1"),
                    "close" => ("hl.dsp.window.close()", "killactive"),
                    _ => return,
                };
                hypr::dispatch(lua, old);
            }
            Action::WindowSnap(i) => {
                self.close_panel();
                snap(i);
            }
            Action::MonthStep(d) => {
                self.month_offset += d;
                self.refresh_month();
            }
            Action::MonthReset => {
                self.month_offset = 0;
                self.refresh_month();
            }
            Action::CycleTheme => {
                let next = match self.look.mode.as_str() {
                    "light" => "dark",
                    "dark" => "auto",
                    _ => "light",
                };
                theme::set("theme", json!(next));
                self.reload_look();
            }
            Action::Tile(kind) if kind == "capture" => {
                self.close_panel();
                self.command(shell, qh, "toggleCapture");
            }
            Action::Tile(kind) => self.tile(&kind),
            Action::ToolSet(var, value) => {
                if let Some(id) = self.applet_open.clone() {
                    self.applets.tool_set(&id, &var, &value);
                }
            }
            Action::PluginClick(bar, id, x) => {
                let Some(m) = self.bar_plugins.get(&id).cloned() else { return };
                if !m.on_click.is_empty() {
                    crate::plugins::act(&m, m.on_click.clone());
                } else if !m.menu.is_empty() {
                    let entries: Vec<tray::Entry> = m
                        .menu
                        .iter()
                        .enumerate()
                        .map(|(i, it)| tray::Entry { id: i as i32, label: it.label.clone(), enabled: true, separator: false, toggle: 0, checked: false, submenu: false })
                        .collect();
                    if self.open.as_ref().is_some_and(|o| o.1 == "tray") && self.menu_key == id {
                        self.close_panel();
                        return;
                    }
                    self.menu_at = Some((bar, x));
                    self.show_menu(shell, qh, id, m.name.clone(), false, entries);
                }
            }
            Action::BarMenu(bar, x) => {
                if self.open.as_ref().is_some_and(|o| o.1 == "tray") && self.menu_key == "bar:menu" {
                    self.close_panel();
                    return;
                }
                let item = |id: i32, label: &str, toggle: i32, checked: bool| tray::Entry { id, label: label.into(), enabled: true, separator: false, toggle, checked, submenu: false };
                let sep = tray::Entry { id: 0, label: String::new(), enabled: false, separator: true, toggle: 0, checked: false, submenu: false };
                let entries = vec![
                    item(1, if self.bar_edit { "Done editing" } else { "Edit bar" }, 0, false),
                    item(2, "Bar settings…", 0, false),
                    sep.clone(),
                    item(3, "Auto-hide", 1, self.look.bar_auto_hide),
                    sep,
                    item(4, "Open the plugins folder", 0, false),
                    item(5, "Reset the layout", 0, false),
                ];
                self.menu_at = Some((bar, x));
                self.show_menu(shell, qh, "bar:menu".into(), "Top bar".into(), false, entries);
            }
            Action::BarEditPointer(kind, x, y) => self.edit_pointer(kind, x, y),
            Action::PalettePointer(kind, id, x, y) => self.palette_pointer(kind, &id, x, y),
            Action::PaletteDone => self.stop_bar_edit(),
            Action::PaletteReset => {
                for k in ["barLeft", "barRight", "barHidden"] {
                    theme::set(k, serde_json::Value::Null);
                }
                self.reload_look();
                self.bar_sig.clear();
                self.refresh_bar_modules();
                self.refresh_bar_edit();
            }
            Action::PaletteNewPlugin => {
                if let Some(f) = crate::plugins::make_template() {
                    extras::spawn(&["xdg-open", &f.display().to_string()]);
                }
            }
            Action::PalettePluginsFolder => {
                let d = crate::plugins::dir();
                let _ = std::fs::create_dir_all(&d);
                extras::spawn(&["xdg-open", &d.display().to_string()]);
            }
            Action::ModuleWidth(id, w) => {
                if self.bar_widths.get(&id).copied() != Some(w) {
                    self.bar_widths.insert(id, w);
                    if self.bar_edit {
                        self.refresh_bar_edit();
                    }
                }
            }
            Action::PluginSecondary(id) => {
                if let Some(m) = self.bar_plugins.get(&id).cloned() {
                    crate::plugins::act(&m, m.on_right_click.clone());
                }
            }
            Action::PluginScroll(id, d) => {
                if let Some(m) = self.bar_plugins.get(&id).cloned() {
                    crate::plugins::act(&m, if d > 0 { m.on_scroll_up.clone() } else { m.on_scroll_down.clone() });
                }
            }
            Action::ToolPress(i) => {
                let Some(id) = self.applet_open.clone() else { return };
                let Some(sc) = self.shortcuts.get(&id).cloned() else { return };
                let Some(spec) = &sc.applet else { return };
                if let Some(run) = self.applets.tool_press(&id, spec, i.max(0) as usize) {
                    let (tx, wake) = (self.tool_tx.clone(), self.tool_wake.clone());
                    std::thread::spawn(move || {
                        let out = shortcuts::run_tool(&run.steps, &run.env);
                        if tx.send((id, run.capture, out)).is_ok() {
                            if let Ok(mut w) = wake.lock() {
                                use std::io::Write;
                                let _ = w.write_all(b"!");
                            }
                        }
                    });
                }
            }
            Action::AppletAct(a) => {
                if let Some(id) = self.applet_open.clone() {
                    if let Some(sc) = self.shortcuts.get(&id).cloned() {
                        if let Some(spec) = &sc.applet {
                            let fx = self.applets.act(&id, spec, &sc.name, &a);
                            self.apply_effects(fx);
                            self.refresh_applet(false);
                            self.refresh_sound();
                        }
                    }
                }
            }
            Action::TileMove(from, to) => {
                let saved = cc_layout();
                let shown = self.cc_shown.clone();
                theme::set("ccTiles", json!(cc_move(&saved, &shown, from.max(0) as usize, to.max(0) as usize)));
                self.reload_look();
            }
            Action::TileRemove(id) => {
                let mut l = cc_layout();
                l.retain(|t| *t != id);
                theme::set("ccTiles", json!(l));
                self.reload_look();
            }
            Action::TileAdd(id) => {
                let mut l = cc_layout();
                if !l.contains(&id) {
                    l.push(id);
                }
                theme::set("ccTiles", json!(l));
                self.set_cc_pane("");
                self.reload_look();
            }
            Action::NoteDismiss(id) => {
                let id = id as u32;
                self.forget(id);
                if let Some(c) = &self.notify_conn {
                    notify::signal_closed(c, id, 2);
                }
                self.refresh_notes(shell, qh);
            }
            Action::NoteAct(id, key) => {
                let id = id as u32;
                let has = self.notes.iter().find(|n| n.id == id).is_some_and(|n| n.actions.iter().any(|(k, _)| *k == key));
                if let Some(c) = &self.notify_conn {
                    if has {
                        notify::signal_action(c, id, &key);
                    }
                    notify::signal_closed(c, id, 2);
                }
                self.forget(id);
                self.refresh_notes(shell, qh);
                if has {
                    self.close_panel();
                }
            }
            Action::NotesClear => {
                let ids: Vec<u32> = self.notes.iter().map(|n| n.id).collect();
                self.notes.clear();
                if let Some(c) = &self.notify_conn {
                    for id in ids {
                        notify::signal_closed(c, id, 2);
                    }
                }
                self.refresh_notes(shell, qh);
            }
            // The volume mixer: one app's level, through pactl (the stream's index).
            Action::MixSet(index, v) => {
                let pct = (v.clamp(0.0, 1.0) * 100.0).round() as i32;
                extras::spawn(&["pactl", "set-sink-input-volume", &index.to_string(), &format!("{pct}%")]);
                if let Some(st) = self.sound.streams.iter_mut().find(|x| x.index == index as i64) {
                    st.volume = v as f64;
                }
                self.refresh_sound();
            }
            // Moved to the next output (Audio.moveStream), round the list.
            Action::MixOut(index) => {
                let outs = self.sound.outputs.clone();
                if let (Some(st), true) = (self.sound.streams.iter().find(|x| x.index == index as i64), outs.len() > 1) {
                    let at = outs.iter().position(|o| o.0 == st.sink).unwrap_or(outs.len() - 1);
                    let next = &outs[(at + 1) % outs.len()];
                    self.daemon.send(json!({ "cmd": "pa-move-input", "index": index, "sink": next.1 }));
                }
            }
            // In the equalizer's list or out of it (AudioFx.setEqApp): the effects follow the pref.
            Action::MixEq(index) => {
                if let Some(st) = self.sound.streams.iter().find(|x| x.index == index as i64) {
                    let key = st.key.clone();
                    if !key.is_empty() {
                        let mut list: Vec<String> = serde_json::from_str(theme::raw()["eqApps"].as_str().unwrap_or("[]")).unwrap_or_default();
                        if list.contains(&key) {
                            list.retain(|k| *k != key);
                        } else {
                            list.push(key);
                        }
                        theme::set("eqApps", json!(serde_json::to_string(&list).unwrap_or_default()));
                    }
                }
                self.refresh_sound();
            }
            Action::MixMute(index) => {
                let now = self.sound.streams.iter().find(|x| x.index == index as i64).is_some_and(|x| x.mute);
                extras::spawn(&["pactl", "set-sink-input-mute", &index.to_string(), if now { "0" } else { "1" }]);
                if let Some(st) = self.sound.streams.iter_mut().find(|x| x.index == index as i64) {
                    st.mute = !now;
                }
                self.refresh_sound();
            }
            Action::HistSearch(q) => {
                self.hist_query = q;
                self.hist_search();
            }
            Action::HistForget(id) => {
                self.hist.retain(|e| e["id"].as_i64() != Some(id as i64));
                self.daemon.send(json!({ "cmd": "nh-delete", "id": id }));
                self.publish_history();
            }
            Action::HistClear => {
                self.hist.clear();
                self.daemon.send(json!({ "cmd": "nh-clear" }));
                self.publish_history();
            }
            Action::NcView(v) => {
                self.hist_active = v == "history";
                if self.hist_active {
                    self.hist_search();
                    if let Some((bar, _)) = self.open.clone() {
                        if let Some(b) = self.bars.get(bar) {
                            b.panels.invoke_focus_history();
                        }
                    }
                }
            }
            Action::OpenSettingsPane(p) => {
                self.close_panel();
                self.command(shell, qh, &format!("openSettings {p}"));
            }
            Action::ToggleDnd => {
                theme::set("dnd", json!(!self.look.dnd));
                self.reload_look();
            }
            Action::DriveOpen(m) => {
                self.close_panel();
                extras::spawn(&["xdg-open", &m]);
            }
            Action::DriveMount(p) => self.daemon.send(json!({ "cmd": "usb-mount", "path": p })),
            Action::DriveEject(d) => self.daemon.send(json!({ "cmd": "usb-eject", "drive": d })),
            Action::RunUpdates if self.updates.is_empty() => {
                // Nothing waiting: the button asks again instead.
                self.updates_checking = true;
                let _ = self.updates_now.send(());
                self.refresh_extras();
            }
            Action::RunUpdates => {
                self.close_panel();
                let step = if self.update_helper.is_empty() { "sudo pacman -Syu".to_string() } else { format!("{} -Syu", self.update_helper) };
                let run = format!("echo; echo \"$ {step}\"; {step}; echo; printf 'Done. Press Enter to close. '; read _");
                let term = extras::terminal();
                extras::spawn(&[&term, "-e", "sh", "-c", &run]);
                // Looked at again once the terminal is done with.
                self.updates.clear();
                self.refresh_extras();
            }
            Action::OpenMail => {
                let w = hypr::json("j/clients");
                let addr = w
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|c| c["class"].as_str().is_some_and(|x| x.eq_ignore_ascii_case("hyprshell-mail")))
                    .and_then(|c| c["address"].as_str().map(str::to_string));
                match addr {
                    Some(a) => {
                        let sel = hypr::lua_str(&format!("address:{a}"));
                        hypr::dispatch(&format!("hl.dsp.focus({{ window = {sel} }})"), &format!("focuswindow address:{a}"));
                    }
                    None => extras::spawn(&["hyprshell-mail"]),
                }
            }
            Action::TrayToggle => {
                theme::set("trayOpen", json!(!self.look.tray_open));
                self.reload_look();
            }
            Action::TrayActivate(bar, key, x) => {
                self.menu_at = Some((bar, x));
                let _ = self.tray_cmd.send(tray::Cmd::Activate(key, x as i32, self.bars.get(bar).map(|b| b.height as i32).unwrap_or(0)));
            }
            Action::TraySecondary(key) => {
                let _ = self.tray_cmd.send(tray::Cmd::Secondary(key, 0, 0));
            }
            Action::TrayMenu(bar, key, x) => {
                if self.open.as_ref().is_some_and(|o| o.1 == "tray") && self.menu_key == key {
                    self.close_panel();
                    return;
                }
                self.menu_at = Some((bar, x));
                let _ = self.tray_cmd.send(tray::Cmd::Menu(key, 0, String::new()));
            }
            Action::BarAppMenu(bar, id, label, x) => {
                let key = if id < 0 { "app:builtin" } else { "app:menu" };
                if self.open.as_ref().is_some_and(|o| o.1 == "tray") && self.menu_key == key && self.menu_top == id {
                    self.close_panel();
                    return;
                }
                self.menu_top = id;
                self.menu_at = Some((bar, x));
                if id < 0 {
                    // The shell's own: the app's name menu, or the plain Edit one.
                    self.menu_stack.clear();
                    let (heading, entries) = self.builtin_menu(id);
                    self.show_menu(shell, qh, key.into(), heading, false, entries);
                    return;
                }
                // From another menu's open panel: the new one replaces it.
                if self.open.as_ref().is_some_and(|o| o.1 == "tray") {
                    self.menu_stack.clear();
                }
                let _ = self.appmenu_cmd.send(appmenu::Cmd::Open(id, label, false));
            }
            Action::TrayScroll(key, d) => {
                let _ = self.tray_cmd.send(tray::Cmd::Scroll(key, d));
            }
            Action::MenuPick(id, sub) => {
                if sub {
                    let label = self.menu_entries.iter().find(|e| e.id == id).map(|e| e.label.clone()).unwrap_or_default();
                    self.menu_stack.push((id, label.clone()));
                    if self.menu_key == "app:menu" {
                        let _ = self.appmenu_cmd.send(appmenu::Cmd::Open(id, label, true));
                    } else {
                        let _ = self.tray_cmd.send(tray::Cmd::Menu(self.menu_key.clone(), id, label));
                    }
                } else {
                    if self.menu_key == "bar:menu" {
                        self.close_panel();
                        match id {
                            1 => {
                                if self.bar_edit {
                                    self.stop_bar_edit();
                                } else {
                                    let bar = self.menu_at.map(|m| m.0).unwrap_or(0);
                                    self.start_bar_edit(shell, qh, bar);
                                }
                            }
                            2 => self.act(shell, qh, Action::OpenSettingsPane("Bar".into())),
                            3 => {
                                theme::set("barHide", json!(!self.look.bar_auto_hide));
                                self.reload_look();
                            }
                            4 => {
                                let d = crate::plugins::dir();
                                let _ = std::fs::create_dir_all(&d);
                                extras::spawn(&["xdg-open", &d.display().to_string()]);
                            }
                            5 => {
                                for k in ["barLeft", "barRight", "barHidden"] {
                                    theme::set(k, serde_json::Value::Null);
                                }
                                self.reload_look();
                                self.bar_sig.clear();
                                self.refresh_bar_modules();
                                self.refresh_bar_edit();
                            }
                            _ => {}
                        }
                        return;
                    }
                    if self.menu_key.starts_with("plugin:") {
                        let key = self.menu_key.clone();
                        self.close_panel();
                        if let Some(m) = self.bar_plugins.get(&key).cloned() {
                            if let Some(item) = m.menu.get(id.max(0) as usize) {
                                crate::plugins::act(&m, item.steps.clone());
                            }
                        }
                        return;
                    }
                    if self.menu_key == "app:builtin" {
                        self.close_panel();
                        self.builtin_click(id);
                        return;
                    }
                    if self.menu_key == "app:menu" {
                        let _ = self.appmenu_cmd.send(appmenu::Cmd::Click(id));
                    } else {
                        let _ = self.tray_cmd.send(tray::Cmd::Click(self.menu_key.clone(), id));
                    }
                    self.close_panel();
                }
            }
            Action::MenuBack => {
                self.menu_stack.pop();
                let (id, label) = self.menu_stack.last().cloned().unwrap_or((0, String::new()));
                if self.menu_key == "app:menu" {
                    // Back to the top menu's own entries (its id, under its label).
                    let (id, label) = if self.menu_stack.is_empty() {
                        (self.menu_top, self.app_tops.iter().find(|t| t.id == self.menu_top).map(|t| t.label.clone()).unwrap_or_default())
                    } else {
                        (id, label)
                    };
                    let _ = self.appmenu_cmd.send(appmenu::Cmd::Open(id, label, !self.menu_stack.is_empty()));
                } else {
                    let _ = self.tray_cmd.send(tray::Cmd::Menu(self.menu_key.clone(), id, label));
                }
            }
            Action::DockActivate(bar, t) => self.dock_activate(shell, qh, bar, t),
            Action::DockMenu(bar, t, x) => self.dock_menu(shell, qh, bar, t, x),
            Action::DockMove(bar, from, to) => self.dock_move(bar, from, to),
            Action::ShowDesktop => crate::dock::toggle_desktop(),
            Action::TileHover(bar, t, on, x) => self.dock_hover(bar, t, on, x),
            Action::PreviewHover(bar, on) => {
                self.prev_card_hover = on;
                // The card is part of the dock: the pointer on it keeps the dock out, and the
                // dock's own hide timer starts again when the pointer leaves it.
                if let Some(b) = self.bars.get_mut(bar) {
                    if on {
                        b.latch = true;
                        b.hide_at = None;
                    } else {
                        b.hide_at = Some(Instant::now() + Duration::from_millis(420));
                    }
                }
                if on {
                    self.prev_close_at = None;
                } else if self.prev_show.is_some() && self.prev_hover.is_none() {
                    self.prev_close_at = Some(Instant::now() + Duration::from_millis(300));
                }
            }
            Action::PreviewPick(_, k) => {
                if let Some((addr, _, _)) = self.prev_info.get(k).cloned() {
                    self.close_preview();
                    // Focusing a window on another workspace takes you there.
                    crate::dock::focus(&addr, false, 0);
                }
            }
            Action::PreviewClose(_, k) => {
                if let Some((addr, _, _)) = self.prev_info.get(k).cloned() {
                    crate::dock::close(&addr);
                    self.prev_info.remove(k);
                    if self.prev_info.is_empty() {
                        self.close_preview();
                    } else {
                        self.publish_preview();
                    }
                }
            }
            Action::DockMiddle(bar, t) => {
                if let Some(crate::dock::Tile::Pin { windows, .. } | crate::dock::Tile::App { windows, .. }) =
                    self.bars.get(bar).and_then(|b| b.dock_tiles.get(t)).cloned()
                {
                    if let Some(w) = windows.first() {
                        crate::dock::close(w);
                    }
                }
            }
            Action::DockHover(bar, h) => {
                if let Some(b) = self.bars.get_mut(bar) {
                    if h {
                        b.latch = true;
                        b.hide_at = None;
                    } else {
                        b.hide_at = Some(Instant::now() + Duration::from_millis(420));
                    }
                }
            }
            Action::AppMenu(k) => self.app_menu(shell, qh, &k),
            Action::IconQuery(q) => self.icon_cells(&q),
            Action::IconPick(n) => {
                if let Some((_, key, _)) = self.icon_for.take() {
                    crate::dock::set_icon(&theme::raw(), &key, &n);
                }
                self.close_panel();
                self.dock_tiles();
            }
            Action::CcPane(p) => self.set_cc_pane(&p),
            // The default moves; the equalizer and noise suppression follow it (audiofx.rs).
            Action::AudioUse(out, name) => {
                // With the equalizer (or noise suppression) as the default, the device chosen is where the
                // effect sends its sound (as Settings does it): made the default instead, the effect took
                // the default straight back and kept playing to the old device.
                let pactl = |args: &[&str]| std::process::Command::new("pactl").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
                let (virt, stream, list, mv, key) = if out {
                    (crate::audiofx::EQ_SINK, crate::audiofx::EQ_OUT, "sink-inputs", "move-sink-input", "eqTarget")
                } else {
                    (crate::audiofx::NS_SOURCE, crate::audiofx::NS_IN, "source-outputs", "move-source-output", "nsTarget")
                };
                let current = std::process::Command::new("pactl").arg(if out { "get-default-sink" } else { "get-default-source" }).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
                if current == virt && name != virt {
                    crate::theme::set(key, json!(name));
                    let streams: serde_json::Value = std::process::Command::new("pactl").args(["-f", "json", "list", list]).output().ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default();
                    let idx = streams.as_array().into_iter().flatten().find(|x| x["properties"]["node.name"] == stream).and_then(|x| x["index"].as_u64());
                    if let Some(i) = idx {
                        let _ = pactl(&[mv, &i.to_string(), &name]);
                    }
                } else {
                    let verb = if out { "set-default-sink" } else { "set-default-source" };
                    std::thread::spawn(move || {
                        let _ = std::process::Command::new("pactl").args([verb, &name]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
                    });
                }
                self.refresh_sound();
            }
            Action::AudioOn(card, profile) => {
                std::thread::spawn(move || {
                    let _ = std::process::Command::new("pactl").args(["set-card-profile", &card, &profile]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
                });
            }
            Action::Wifi(on) => self.set_wifi(on),
            Action::Bt(on) => self.daemon.send(json!({ "cmd": "bt-power", "on": on })),
            Action::Join(ssid) => {
                let Some(a) = self.sound.aps.iter().find(|a| a.ssid == ssid).cloned() else { return };
                self.wifi_note.clear();
                if let Some(uuid) = a.saved {
                    self.joining = ssid;
                    self.net(json!({ "cmd": "net-up", "uuid": uuid }));
                } else if !a.secure {
                    self.joining = ssid.clone();
                    self.net(json!({ "cmd": "net-join", "ssid": ssid }));
                } else {
                    // Its password, on a screen of its own.
                    self.asking = ssid;
                    self.asking_hidden = false;
                }
                self.refresh_lists();
            }
            Action::Desktop(k) => {
                self.close_panel();
                match k.as_str() {
                    "terminal" => self.command(shell, qh, "openTerminal"),
                    "files" => self.command(shell, qh, "openFiles"),
                    "overview" => self.command(shell, qh, "toggleOverview"),
                    "wallpaper" => self.command(shell, qh, "openSettings Wallpaper"),
                    "display" => self.command(shell, qh, "openSettings Display"),
                    "theme" => self.command(shell, qh, "toggleTheme"),
                    "reload" => self.reload_shell(),
                    _ => {}
                }
            }
            Action::OskKey(r, c) => self.osk_key(r, c),
            Action::OskClose => {
                if let Some((_, id, _)) = self.osk.take() {
                    shell.remove(id);
                }
            }
            Action::Timer(c) => self.timer_cmd(c),
            Action::Clip(c) => self.clip_cmd(c),
            Action::JoinSecret(ssid, secret) => {
                let ssid = ssid.trim().to_string();
                if secret.is_empty() || ssid.is_empty() || !self.joining.is_empty() {
                    return;
                }
                let hidden = self.asking_hidden;
                // Stays on its screen while it joins; the password goes to
                // the daemon's input, and from there straight to
                // NetworkManager: never on a command line.
                self.joining = ssid.clone();
                self.joining_secret = true;
                self.wifi_note.clear();
                let mut cmd = json!({ "cmd": "net-join", "ssid": ssid, "secret": secret });
                if hidden {
                    cmd["hidden"] = json!(true);
                }
                self.net(cmd);
                self.refresh_lists();
            }
            Action::AskCancel => {
                if self.joining.is_empty() {
                    self.asking.clear();
                    self.asking_hidden = false;
                    self.wifi_note.clear();
                    for b in &self.bars {
                        b.panels.set_secret("".into());
                        b.panels.set_hidden_name("".into());
                    }
                    self.refresh_lists();
                }
            }
            Action::AskHidden => {
                self.asking.clear();
                self.asking_hidden = true;
                self.wifi_note.clear();
                self.refresh_lists();
            }
            Action::Disconnect => self.net(json!({ "cmd": "net-disconnect" })),
            Action::Forget(ssid) => {
                if let Some(uuid) = self.sound.aps.iter().find(|a| a.ssid == ssid).and_then(|a| a.saved.clone()) {
                    self.net(json!({ "cmd": "net-forget", "uuid": uuid }));
                }
            }
            Action::Device(mac) => {
                let Some(d) = self.sound.bt_devices.iter().find(|d| d.mac == mac).cloned() else { return };
                let op = if d.connected { "bt-disconnect" } else if d.paired { "bt-connect" } else { "bt-pair" };
                self.bt_busy = mac.clone();
                self.daemon.send(json!({ "cmd": op, "mac": mac }));
                self.refresh_lists();
            }
            Action::PairAnswer(yes) => {
                if let Some((id, _, _)) = self.pairing.take() {
                    self.daemon.send(json!({ "cmd": "bt-reply", "id": id, "accept": yes }));
                }
                self.refresh_lists();
            }
            Action::ToastHover(h) => {
                self.toast_hover = h;
                if !h {
                    // A moment more to read what the pointer was on.
                    let soon = Instant::now() + Duration::from_secs(2);
                    for (_, until) in &mut self.toast_list {
                        if let Some(t) = until {
                            *t = (*t).max(soon);
                        }
                    }
                }
            }
        }
    }

    /// A video wallpaper's frame, made: asked about.
    fn wall_frames(&mut self) {
        while let Ok((video, frame)) = self.wall_frame.1.try_recv() {
            if video == self.wall_source_key() {
                self.wall_asked = frame.clone();
                self.daemon.send(json!({ "cmd": "wp-accent", "path": frame }));
            }
        }
    }

    /// What the accent is taken from: theme.json's live wallpaper (a video)
    /// or its picture; "" for the gradient and the drawn ones, which have
    /// no picture to take a colour from.
    fn wall_source_key(&self) -> String {
        let raw = theme::raw();
        let live = raw["liveWallpaper"].as_str().unwrap_or("");
        if !live.is_empty() {
            return live.to_string();
        }
        raw["wallpaper"].as_str().unwrap_or("").to_string()
    }

    /// Accent from wallpaper (WallpaperAccent.qml): asks the daemon for the
    /// picture's colours whenever the picture changes, while it is on. A
    /// video is asked about by a frame of it, which ffmpeg makes on a thread.
    fn wall_accent(&mut self, raw: &serde_json::Value) {
        self.wall_frames();
        if !raw["accentFromWallpaper"].as_bool().unwrap_or(false) {
            return;
        }
        let source = self.wall_source_key();
        let known = raw["wallAccentFor"].as_str() == Some(source.as_str()) && !raw["wallAccentLight"].as_str().unwrap_or("").is_empty();
        if source.is_empty() {
            if !raw["wallAccentLight"].as_str().unwrap_or("").is_empty() {
                theme::set("wallAccentLight", json!(""));
                theme::set("wallAccentDark", json!(""));
                theme::set("wallAccentFor", json!(""));
            }
            return;
        }
        if known || self.wall_asked == source || self.wall_asked.ends_with(&format!("{:x}.png", fnv(&source))) {
            return;
        }
        let video = !raw["liveWallpaper"].as_str().unwrap_or("").is_empty();
        if !video {
            self.wall_asked = source.clone();
            self.daemon.send(json!({ "cmd": "wp-accent", "path": source }));
            return;
        }
        let cache = std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"));
        let frame = cache.join("hyprshell").join(format!("wall-accent-{:x}.png", fnv(&source)));
        self.wall_asked = frame.to_string_lossy().to_string();
        let tx = self.wall_frame.0.clone();
        let mut wake = self.wake.try_clone().expect("wake");
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(frame.parent().unwrap_or(std::path::Path::new("/")));
            // A couple of seconds in, past any fade from black.
            let ok = frame.exists()
                || std::process::Command::new("ffmpeg")
                    .args(["-nostdin", "-loglevel", "error", "-y", "-ss", "2", "-i", &source, "-frames:v", "1", "-vf", "scale=640:-2"])
                    .arg(&frame)
                    .status()
                    .is_ok_and(|s| s.success());
            if ok {
                let _ = tx.send((source, frame.to_string_lossy().to_string()));
                let _ = std::io::Write::write_all(&mut wake, b"!");
            }
        });
    }

    /// Battery saver, from the power supply and the theme. Its "still"
    /// setting holds the shell's own motion, as an animation speed of 0.
    fn sync_saver(&mut self) {
        let was = self.saver.calm;
        self.saver.sync(&theme::raw(), sys::on_mains(), self.battery_now.map(|b| b.0));
        if self.saver.calm != was {
            self.reload_look();
        }
    }

    fn reload_look(&mut self) {
        self.look = theme::load();
        if self.saver.calm {
            self.look.motion.speed = 0.0;
        }
        self.look_stamp = theme::modified();
        self.refresh_look();
        self.refresh_extras();
        self.refresh_sound();
    }

    fn tile(&mut self, kind: &str) {
        let s = &self.sound;
        match kind {
            "wifi" | "wifi-off" => {
                let on = !self.wifi_now();
                self.set_wifi(on);
            }
            "bluetooth" => self.daemon.send(json!({ "cmd": "bt-power", "on": !s.bt_on })),
            "airplane" => {
                let (bt_available, bt_on) = (s.bt_available, s.bt_on);
                let going_on = self.wifi_now() || bt_on;
                self.set_wifi(!going_on);
                if bt_available {
                    self.daemon.send(json!({ "cmd": "bt-power", "on": !going_on }));
                }
            }
            "dnd" => {
                theme::set("dnd", json!(!self.look.dnd));
                self.reload_look();
            }
            "lock" => self.power("lock"),
            "mute" => {
                if self.sound.have_audio {
                    self.sound.muted = !self.sound.muted;
                    self.daemon.send(json!({ "cmd": "pa-mute", "name": self.sound.sink, "mute": self.sound.muted }));
                    self.refresh_sound();
                }
            }
            k if k.starts_with("sc:") => {
                let id = k[3..].to_string();
                if self.shortcuts.get(&id).is_some_and(|s| s.applet.is_some()) {
                    // An applet opens its panel.
                    self.applet_open = Some(id);
                    self.refresh_applet(true);
                    self.set_cc_pane("applet");
                } else {
                    self.shortcuts.press(&id);
                    self.refresh_sound();
                }
            }
            "keepawake" => {
                self.keep_awake = !self.keep_awake;
                self.daemon.send(json!({ "cmd": "idle-hold", "why": "awake", "on": self.keep_awake }));
                self.refresh_sound();
            }
            "nightlight" => {
                let on = self.night_active();
                if !self.gamma_refused {
                    // Built in: on a schedule, the tile overrides it until the next
                    // change; otherwise it is the mode.
                    let mode = theme::raw()["nightMode"].as_str().unwrap_or("off").to_string();
                    if mode == "sun" || mode == "times" {
                        self.daemon.send(json!({ "cmd": "gamma-override", "on": !on }));
                    } else {
                        theme::set("nightMode", json!(if on { "off" } else { "on" }));
                    }
                } else {
                    let (avail, _, backend) = self.night.clone();
                    if avail {
                        let t = theme::raw()["nightTemp"].as_i64().unwrap_or(3400);
                        if on {
                            extras::sh("pkill -x hyprsunset; pkill -x wlsunset; true");
                        } else {
                            extras::sh(&if backend == "wlsunset" { format!("pkill -x wlsunset; setsid -f wlsunset -T {} -t {t} >/dev/null 2>&1", t + 100) } else { format!("pkill -x hyprsunset; setsid -f hyprsunset -t {t} >/dev/null 2>&1") });
                        }
                        self.night.1 = !on;
                        self.night_at = None;
                    }
                }
                self.refresh_sound();
            }
            "gamemode" => {
                // Appearance.gameMode, the compositor's VRR, and the power profile.
                let on = !theme::raw()["gameMode"].as_bool().unwrap_or(false);
                theme::set("gameMode", json!(on));
                hypr::eval_lua(&format!("hl.config({{ misc = {{ vrr = {} }} }})", if on { 2 } else { 0 }));
                if self.can_set_profile {
                    extras::sh(&format!("powerprofilesctl set {} >/dev/null 2>&1", if on { "performance" } else { "balanced" }));
                }
                self.reload_look();
                self.refresh_sound();
            }
            "performance" => {
                let list = &s.rog_profiles;
                let at = list.iter().position(|p| *p == s.rog_profile);
                let next = at.map(|i| list[(i + 1) % list.len()]).or(list.first().copied());
                if let Some(p) = next {
                    self.daemon.send(json!({ "cmd": "rog-profile", "profile": p }));
                }
            }
            "keyboard" => self.daemon.send(json!({ "cmd": "rog-kbd-brightness", "level": (s.kbd_level + 1) % 4 })),
            _ => {}
        }
    }

    fn power(&mut self, what: &str) {
        match what {
            // The shell's own lock screen (lock.rs), at the next frame.
            "lock" => self.lock_wanted = true,
            "suspend" => {
                self.lock_wanted = true;
                extras::sh("sleep 0.5; loginctl suspend 2>/dev/null || systemctl suspend");
            }
            "logout" => hypr::dispatch("hl.dsp.exit()", "exit"),
            "reboot" => extras::sh("loginctl reboot 2>/dev/null || systemctl reboot"),
            "poweroff" => extras::sh("loginctl poweroff 2>/dev/null || systemctl poweroff"),
            _ => {}
        }
    }

    fn toggle_launcher(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, spotlight: bool) {
        let m = self.look.motion;
        if self.launcher.is_open() {
            self.close_launcher(shell, false);
            self.dock_tiles();
            return;
        }
        self.close_panel();
        let bar = self.focused_bar();
        self.focused_bar_cached = bar;
        let us = self.bars.get(bar).map(|b| self.look.screen_scale(&b.monitor)).unwrap_or(1.0);
        theme_into!(self.launcher.ui, &self.look, us);
        let raw = theme::raw();
        // The dock's pill it grows out of, if the morph is on and there is one.
        let pill = self.bars.get(bar).filter(|_| raw["launcherMorph"].as_bool().unwrap_or(true) && !self.look.taskbar && !spotlight).and_then(|b| {
            let g = b.dock_geom;
            let (w, h) = (b.dock.get_pill_width(), b.dock.get_pill_height());
            (w > 0.0 && h > 0.0).then_some(crate::launch_ui::Pill { gap: g.edge, w, h, tile: b.dock.get_tile(), icon: b.dock.get_icon_size(), pad: b.dock.get_pad_h(), left: g.left })
        });
        self.launcher.configure(&raw, us, &user_name(), pill, self.look.bar_height, spotlight);
        // The blur rules, in place before the surface maps (blur.rs).
        let mode = raw["shellBlurMode"].as_str().unwrap_or("auto").to_string();
        self.blur.sync_now(&mode);
        self.last_frame = Instant::now();
        self.launcher.open(&raw, &m, self.look.panels_grow, pill);
        self.launcher_cover_at = pill.map(|_| Instant::now() + Duration::from_millis(34));
        self.dock_hold_until = None;
        self.launcher.ui.invoke_focus_field();
        self.dock_tiles();
        self.daemon.send(json!({ "cmd": "fs-warm" }));
        if self.launcher.wants_icons {
            self.launcher.wants_icons = false;
            let list = self.launcher.entries_for_icons();
            let tx = self.icon_tx.clone();
            let mut wake = self.wake.try_clone().expect("wake");
            std::thread::spawn(move || {
                let icons = crate::launcher::entry_icons(&list, 48);
                let _ = tx.send(icons);
                let _ = std::io::Write::write_all(&mut wake, b"!");
            });
        }
        // A fresh surface each time it opens, not the last one given the
        // keyboard again: Hyprland doesn't hand the keyboard to a layer
        // surface that is already up when it asks for it afresh, so typing
        // went nowhere from the second opening on. (Quickshell's window
        // was unmapped and mapped again the same way.)
        if let Some(id) = self.launcher.surface.take() {
            shell.remove(id);
        }
        {
            {
                let output = self.bars.get(bar).map(|b| b.output.clone());
                self.launcher.surface = Some(shell.add_window(qh, self.launcher.window.clone(), output.as_ref(), &wl::Placement {
                    namespace: "hyprshell:launcher",
                    layer: Layer::Overlay,
                    anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                    width: 0,
                    height: 0,
                    exclusive: -1,
                    // All typing comes here while it's open.
                    keyboard: KeyboardInteractivity::Exclusive,
                }));
            }
        }
    }

    /// Closing the launcher. `into_dock` is the Start tile ("I am done with it, put it
    /// back where it came from"): the panel shrinks into the dock, which stays out a
    /// moment. Otherwise, with auto-hide on, the dock is going too, so the panel leaves
    /// as itself rather than shrinking into a pill that is about to vanish.
    fn close_launcher(&mut self, shell: &mut wl::Shell, into_dock: bool) {
        let m = self.look.motion;
        let away = theme::raw()["dockHide"].as_bool().unwrap_or(false) && !into_dock;
        self.launcher.close(&m, away);
        if into_dock {
            self.dock_hold_until = Some(Instant::now() + Duration::from_millis(1400));
        }
        if let Some(id) = self.launcher.surface {
            shell.set_input(id, false);
            // The keyboard back to the windows.
            shell.set_keyboard(id, KeyboardInteractivity::None);
        }
    }

    fn launcher_wants(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, w: crate::launch_ui::Wants) {
        use crate::launch_ui::Wants;
        let close = |app: &mut App, shell: &mut wl::Shell| app.close_launcher(shell, false);
        match w {
            Wants::Nothing => {}
            Wants::Close => {
                close(self, shell);
                self.dock_tiles();
            }
            Wants::CloseIntoDock => {
                self.close_launcher(shell, true);
                self.dock_tiles();
            }
            Wants::Power(k) => {
                close(self, shell);
                self.power(&k);
            }
            Wants::Repin => self.dock_tiles(),
            Wants::Command(k) => {
                close(self, shell);
                match k {
                    "theme" => self.command(shell, qh, "toggleTheme"),
                    "updates" => self.toggle_from_key(shell, qh, "updates"),
                    "timers" => self.toggle_from_key(shell, qh, "timers"),
                    "tasks" => extras::sh(
                        "command -v hyprshell-tasks >/dev/null 2>&1 && exec hyprshell-tasks; \
                         for d in \"$HOME/.local/bin\" /usr/local/bin /usr/bin; do [ -x \"$d/hyprshell-tasks\" ] && exec \"$d/hyprshell-tasks\"; done",
                    ),
                    "iconmaker" => self.open_maker(shell, qh),
                    "settings" => self.command(shell, qh, "openSettings"),
                    "displays" => self.command(shell, qh, "openSettings Displays"),
                    "sound" => self.command(shell, qh, "openSettings Sound"),
                    "network" => self.command(shell, qh, "openSettings Network"),
                    "bluetooth" => self.command(shell, qh, "openSettings Bluetooth"),
                    "keybinds" => self.command(shell, qh, "openSettings Keybinds"),
                    "wallpaper" => self.command(shell, qh, "openSettings Wallpaper"),
                    "capture" => self.command(shell, qh, "toggleCapture"),
                    "clipboard" => self.command(shell, qh, "toggleClipboard"),
                    "record" => self.command(shell, qh, "toggleRecording"),
                    "overview" => self.command(shell, qh, "toggleOverview"),
                    "osk" => self.command(shell, qh, "toggleKeyboard"),
                    "ocr" => self.command(shell, qh, "ocr"),
                    "lock" | "logout" | "suspend" | "reboot" | "poweroff" => self.power(k),
                    other => eprintln!("hyprshell-rs: the \"{other}\" command isn't in the Rust shell yet"),
                }
            }
        }
    }

    /// The polkit prompt: requests in, the user's answers out to polkit's
    /// helper, and what the helper said back.
    fn step_polkit(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        use crate::polkit::{Event, Said};
        while let Ok(ev) = self.polkit_rx.try_recv() {
            match ev {
                Event::Begin(r) => self.auth_queue.push(r),
                Event::Cancelled(cookie) => {
                    self.auth_queue.retain(|r| r.cookie != cookie);
                    if self.auth.as_ref().is_some_and(|r| r.cookie == cookie) {
                        self.end_auth(shell, false);
                    }
                }
            }
        }
        let acts: Vec<i32> = std::mem::take(&mut *self.prompt_acts.borrow_mut());
        for a in acts {
            match a {
                -1 => {
                    let Some(r) = &self.auth else { continue };
                    let pw = self.prompt.get_password().to_string();
                    if pw.is_empty() || self.prompt.get_busy() {
                        continue;
                    }
                    self.prompt.set_password("".into());
                    self.prompt.set_busy(true);
                    self.prompt.set_failed(false);
                    self.prompt.set_note("".into());
                    // Typed: the password answers, not the face.
                    self.pk_face.clear();
                    let user = r.users.get(self.auth_user).map(|u| u.0.clone()).unwrap_or_default();
                    if let Some(tx) = self.auth_pw.take() {
                        // The face attempt that is waiting gets the password.
                        let _ = tx.send(pw);
                    } else {
                        crate::polkit::attempt(user, r.cookie.clone(), crate::polkit::PwSource::Now(pw), self.said_tx.clone(), self.wake.try_clone().expect("wake"));
                    }
                }
                -2 => self.end_auth(shell, false),
                i => {
                    self.auth_user = i.max(0) as usize;
                    self.prompt.set_user(i);
                }
            }
        }
        while let Ok(said) = self.said_rx.try_recv() {
            match said {
                // Found by the face: the ring closes and the tick is drawn before the prompt goes.
                Said::Success if self.pk_face == "looking" => {
                    self.pk_face = "found".into();
                    self.pk_end_at = Some(Instant::now() + Duration::from_millis(750));
                }
                Said::Success => self.end_auth(shell, true),
                Said::Failure(m) => {
                    self.pk_face.clear();
                    self.auth_pw = None;
                    self.prompt.set_busy(false);
                    self.prompt.set_failed(true);
                    self.prompt.set_note(m.into());
                    self.prompt.invoke_take_keys();
                }
                Said::Info(m) if self.pk_face == "looking" && m.contains("recognised") => {
                    self.pk_face = "failed".into();
                    self.prompt.set_note("".into());
                    self.prompt.invoke_take_keys();
                }
                Said::Info(m) | Said::Ask(m) => {
                    // The face's own words while it looks are said by the glyph.
                    if self.pk_face != "looking" {
                        self.prompt.set_note(m.into());
                    }
                }
            }
        }
        if self.pk_end_at.is_some_and(|t| Instant::now() >= t) {
            self.pk_end_at = None;
            self.end_auth(shell, true);
        }
        self.step_polkit_face(shell);
        // The next request, when none is showing.
        if self.auth.is_none() && !self.auth_queue.is_empty() {
            let r = self.auth_queue.remove(0);
            let me = user_name();
            self.auth_user = r.users.iter().position(|u| u.0 == me).unwrap_or(0);
            let names: Vec<SharedString> = r.users.iter().map(|u| u.0.clone().into()).collect();
            self.prompt.set_users(model(names));
            self.prompt.set_user(self.auth_user as i32);
            self.prompt.set_message(r.message.clone().into());
            self.prompt.set_action(r.action.clone().into());
            self.prompt.set_password("".into());
            self.prompt.set_busy(false);
            self.prompt.set_failed(false);
            self.prompt.set_note("".into());
            // The face first, when admin prompts are set up for it: looking starts as the prompt appears.
            self.auth_pw = None;
            if crate::polkit::face_first() {
                let (ptx, prx) = std::sync::mpsc::channel::<String>();
                let user = r.users.get(self.auth_user).map(|u| u.0.clone()).unwrap_or_default();
                crate::polkit::attempt(user, r.cookie.clone(), crate::polkit::PwSource::Later(prx), self.said_tx.clone(), self.wake.try_clone().expect("wake"));
                self.auth_pw = Some(ptx);
                self.pk_face = "looking".into();
                self.pk_t0 = Instant::now();
            }
            self.auth = Some(r);
            if self.prompt_surface.is_none() {
                let bar = self.focused_bar();
                let output = self.bars.get(bar).map(|b| b.output.clone());
                self.prompt_surface = Some(shell.add_window(qh, self.prompt_window.clone(), output.as_ref(), &wl::Placement {
                    namespace: "hyprshell:polkit",
                    layer: Layer::Overlay,
                    anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                    width: 0,
                    height: 0,
                    exclusive: -1,
                    keyboard: KeyboardInteractivity::Exclusive,
                }));
            }
            self.prompt.invoke_take_keys();
        }
    }

    fn open_maker(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        if self.maker.surface.is_some() {
            return;
        }
        theme_into!(self.maker.ui, &self.look, 1.0);
        self.maker.refresh();
        let bar = self.focused_bar();
        let output = self.bars.get(bar).map(|b| b.output.clone());
        self.maker.surface = Some(shell.add_window(qh, self.maker.window.clone(), output.as_ref(), &wl::Placement {
            namespace: "hyprshell:iconmaker",
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            width: 0,
            height: 0,
            exclusive: -1,
            keyboard: KeyboardInteractivity::Exclusive,
        }));
        self.maker.ui.invoke_focus_keys();
    }

    /// Takes the window down; the drawing stays for the next opening.
    fn close_maker(&mut self, shell: &mut wl::Shell) {
        if let Some(id) = self.maker.surface.take() {
            shell.remove(id);
        }
    }

    /// Tells polkit how the request on the prompt ended, and takes it down.
    /// The admin prompt's face glyph, a frame of it: the lock screen's (lock::face_glyph), turning
    /// and sweeping while it looks, a ring and a tick when found, dimmed when not.
    fn step_polkit_face(&mut self, shell: &wl::Shell) {
        let now = Instant::now();
        let dt = now.duration_since(self.pk_last).as_secs_f64();
        self.pk_last = now;
        let m = self.look.motion;
        let fs = self.pk_face.clone();
        let [show, close, tick, dim] = &mut self.pk_springs;
        show.go(if fs.is_empty() { 0.0 } else { 1.0 }, 420.0, 0.5, &m);
        close.go(if fs == "found" { 1.0 } else { 0.0 }, 460.0, 0.4, &m);
        tick.go(if fs == "found" { 1.0 } else { 0.0 }, 560.0, 0.0, &m);
        dim.go(if fs == "failed" { 1.0 } else { 0.0 }, 360.0, 0.0, &m);
        for s in self.pk_springs.iter_mut() {
            s.step(dt, &m);
        }
        if self.prompt.get_face_state().as_str() != fs {
            self.prompt.set_face_state(fs.clone().into());
        }
        if fs.is_empty() && !self.pk_springs[0].moving {
            return;
        }
        let scale = self.prompt_surface.and_then(|id| shell.surfaces.get(id).and_then(|x| x.as_ref()).map(|sf| sf.scale)).unwrap_or(1.0);
        let px = (64.0 * scale).round().max(16.0) as u32;
        let t = now.duration_since(self.pk_t0).as_secs_f64();
        let looking = fs == "looking" && m.speed > 0.0;
        let sweep = if looking { (t % 1.6) / 1.6 * 1.4 - 0.2 } else { -1.0 };
        let turn = if looking { (t % 9.0) / 9.0 * std::f64::consts::TAU } else { 0.0 };
        let [_, close, tick, dim] = &self.pk_springs;
        let img = crate::lock::face_glyph(px, &fs, crate::lock::rgb(self.look.ink), crate::lock::rgb(self.look.accent), sweep, turn, close.value, tick.value, dim.value);
        self.prompt.set_face(img);
    }

    /// Something of the admin prompt's face to draw: a frame's time.
    fn polkit_face_busy(&self) -> bool {
        self.auth.is_some() && (self.pk_face == "looking" || self.pk_end_at.is_some() || self.pk_springs.iter().any(|s| s.moving))
    }

    fn end_auth(&mut self, shell: &mut wl::Shell, ok: bool) {
        self.pk_face.clear();
        self.pk_end_at = None;
        self.auth_pw = None;
        if let Some(r) = self.auth.take() {
            if let Ok(mut o) = self.outcomes.lock() {
                o.insert(r.cookie, ok);
            }
        }
        self.prompt.set_password("".into());
        self.prompt.set_busy(false);
        if self.auth_queue.is_empty() {
            if let Some(id) = self.prompt_surface.take() {
                shell.remove(id);
            }
        }
    }

    /// Each screen's wallpaper: drawn on a helper thread when the screen's
    /// size or the wallpaper changes, then put on its surface.
    /// The lock screen: asked for, logind's word, and each frame of it.
    fn step_lock(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, dt: f64) {
        self.sync_lock_wall(shell, qh);
        while let Ok(e) = self.logind.try_recv() {
            match e {
                "lock" => self.lock_wanted = true,
                "unlock" => self.lock.release(&self.look.motion),
                "sleep" => self.lock.sleep(true),
                "wake" => self.lock.sleep(false),
                _ => {}
            }
        }
        if std::mem::take(&mut self.lock_wanted) && !self.lock.active {
            self.close_panel();
            if !self.lock.lock(shell, qh) {
                // No session lock on this compositor: someone else's locker.
                extras::sh(if which("hyprlock") { "pidof hyprlock >/dev/null || hyprlock" } else { "loginctl lock-session" });
            }
        }
        if !self.lock.active && !self.lock.busy() {
            return;
        }
        let look = self.look.clone();
        let world = crate::lock::World {
            look: &look,
            ground: &self.ground_spec,
            battery: self.battery_now,
            net_label: if self.sound.wired && !self.sound.wifi_on { "Wired".into() } else { self.sound.net_label.clone() },
            net_icon: self.sound.net_icon,
            notes: self.notes.len(),
        };
        let new_view = |us: f32| -> Option<crate::LockView> {
            let v = crate::LockView::new().ok()?;
            theme_into!(v, &look, us);
            Some(v)
        };
        let new_arrival = || crate::Arrival::new().ok();
        self.lock.step(shell, qh, &world, dt, &new_view, &new_arrival);
    }

    /// The animated wallpapers' frames onto their surfaces, and the thread told what to draw and
    /// when the picture can't be seen (WallMotion.qml: on battery, or windows over it).
    fn sync_anim(&mut self, shell: &mut wl::Shell) {
        while let Ok(f) = self.anim.rx.try_recv() {
            if let Some(b) = self.bars.get(f.bar) {
                shell.set_picture(b.ground, f.w, f.h, |out| out.copy_from_slice(&f.px[..out.len()]));
            }
        }
        if !self.anim_dirty && self.anim_checked.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.anim_checked = Instant::now();
        self.anim_dirty = false;
        let raw = theme::raw();
        let style = raw["wallpaperStyle"].as_str().unwrap_or("gradient");
        let picture = matches!(self.ground_spec, crate::ground::Spec::Picture(_));
        let live = raw["liveWallpaper"].as_str().is_some_and(|p| !p.is_empty());
        let v3 = |c: &theme::Rgba| [c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0];
        let (tint_a, tint_b) = match &self.ground_spec {
            crate::ground::Spec::Gradient { a, b, .. } => ([a[0] as f32 / 255.0, a[1] as f32 / 255.0, a[2] as f32 / 255.0], [b[0] as f32 / 255.0, b[1] as f32 / 255.0, b[2] as f32 / 255.0]),
            _ => {
                let s = crate::ground::spec(&{ let mut r = raw.clone(); r["wallpaper"] = serde_json::Value::String(String::new()); r }, self.look.dark);
                match s {
                    crate::ground::Spec::Gradient { a, b, .. } => ([a[0] as f32 / 255.0, a[1] as f32 / 255.0, a[2] as f32 / 255.0], [b[0] as f32 / 255.0, b[1] as f32 / 255.0, b[2] as f32 / 255.0]),
                    _ => ([0.2; 3], [0.1; 3]),
                }
            }
        };
        let mons = hypr::json("j/monitors");
        let mut screens: Vec<crate::anim::Screen> = Vec::new();
        if crate::anim::is_animated(style) && !picture && !live {
            for (i, b) in self.bars.iter().enumerate() {
                let Some(p) = shell.pictures.get(b.ground) else { continue };
                let Some((w, h)) = p.pixel_size() else { continue };
                let m = mons.as_array().and_then(|a| a.iter().find(|m| m["name"] == b.monitor.as_str()));
                let origin = m.map(|m| (m["x"].as_f64().unwrap_or(0.0) as f32, m["y"].as_f64().unwrap_or(0.0) as f32)).unwrap_or((0.0, 0.0));
                screens.push(crate::anim::screen_for(&raw, self.look.dark, (tint_a, tint_b), v3(&self.look.accent), v3(&self.look.ink), (i, w, h, p.scale as f32, origin)));
            }
        }
        // Still while it can't be seen: off the mains if asked, or windows over the whole screen.
        let on_battery = self.battery_now.is_some_and(|b| !b.1);
        let hold_battery = on_battery && !raw["animOnBattery"].as_bool().unwrap_or(false);
        let pause_covered = raw["animPauseCovered"].as_bool().unwrap_or(true);
        let clients = hypr::json("j/clients");
        let still: Vec<usize> = self
            .bars
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                if hold_battery {
                    return true;
                }
                if !pause_covered {
                    return false;
                }
                let m = mons.as_array().and_then(|a| a.iter().find(|m| m["name"] == b.monitor.as_str()));
                let (mid, ws) = (m.and_then(|m| m["id"].as_i64()), m.and_then(|m| m["activeWorkspace"]["id"].as_i64()));
                clients.as_array().into_iter().flatten().any(|c| {
                    c["mapped"] != false
                        && c["hidden"] != true
                        && c["monitor"].as_i64() == mid
                        && c["workspace"]["id"].as_i64() == ws
                        && (c["floating"] != true || c["fullscreen"].as_i64().unwrap_or(0) > 0)
                })
            })
            .map(|(i, _)| i)
            .collect();
        // On the card where there is one; the screens it can't take go to the processor.
        if !screens.is_empty() {
            self.ensure_gpu();
        }
        if let Some(g) = self.gpu.as_mut().filter(|_| !self.gpu_off) {
            let mut on_card = Vec::new();
            let mut left = Vec::new();
            for s in screens {
                match self.bars.get(s.bar).and_then(|b| shell.picture_for_gpu(b.ground)) {
                    Some(id) => on_card.push((s, id)),
                    None => left.push(s),
                }
            }
            let before = std::mem::take(&mut self.gpu_bars);
            self.gpu_bars = on_card.iter().map(|o| o.0.bar).collect();
            g.set_outputs(0, on_card);
            g.set_still(still.clone());
            // A screen the card has let go of draws its still wallpaper again.
            for bar in before.into_iter().filter(|b| !self.gpu_bars.contains(b)) {
                if let Some(b) = self.bars.get_mut(bar) {
                    b.ground_done = None;
                }
            }
            screens = left;
        }
        let key = format!("{screens:?}");
        if key != self.anim_key {
            self.anim_key = key;
            self.anim.send(crate::anim::Cmd::Set(screens));
        }
        if still != self.anim_still {
            self.anim_still = still.clone();
            self.anim.send(crate::anim::Cmd::Still(still));
        }
    }

    /// The card, started the first time it is wanted; or not at all, and then the processor draws.
    fn ensure_gpu(&mut self) {
        if self.gpu.is_none() && !self.gpu_off && self.display_ptr != 0 {
            match crate::gpuwall::Gpu::new(self.display_ptr as *mut std::ffi::c_void) {
                Ok(g) => self.gpu = Some(g),
                Err(e) => {
                    eprintln!("hyprshell-rs: the animated wallpaper will use the processor: {e}");
                    self.gpu_off = true;
                }
            }
        }
    }

    /// The animated wallpaper behind the lock screen: a surface behind each lock surface, drawn on
    /// by the card, and the lock screen's own picture put away. Gone again when it unlocks.
    fn sync_lock_wall(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        let raw = theme::raw();
        let want = self.lock.active && crate::anim::wanted(&raw);
        if want {
            self.ensure_gpu();
        }
        let Some(g) = self.gpu.as_mut().filter(|_| !self.gpu_off) else { return };
        if !want {
            if !self.lock_backdrops.is_empty() {
                g.set_outputs(1, Vec::new());
                for id in std::mem::take(&mut self.lock_backdrops) {
                    shell.drop_backdrop(id);
                }
                self.lock.set_live(false);
            }
            return;
        }
        let mons = hypr::json("j/monitors");
        let tint = crate::anim::tint(&raw, self.look.dark);
        let v3 = |c: &theme::Rgba| [c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0];
        let mut list = Vec::new();
        let mut ids = Vec::new();
        for (id, name) in self.lock.surfaces() {
            let Some((oid, (w, h))) = shell.backdrop_for(qh, id) else { continue };
            let scale = shell.surfaces.get(id).and_then(|s| s.as_ref()).map(|s| s.scale as f32).unwrap_or(1.0);
            let m = mons.as_array().and_then(|a| a.iter().find(|m| m["name"] == name.as_str()));
            let origin = m.map(|m| (m["x"].as_f64().unwrap_or(0.0) as f32, m["y"].as_f64().unwrap_or(0.0) as f32)).unwrap_or((0.0, 0.0));
            list.push((crate::anim::screen_for(&raw, self.look.dark, tint, v3(&self.look.accent), v3(&self.look.ink), (id, w, h, scale, origin)), oid));
            ids.push(id);
        }
        g.set_outputs(1, list);
        self.lock_backdrops = ids;
        self.lock.set_live(!self.lock_backdrops.is_empty());
    }

    fn step_ground(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        self.sync_anim(shell);
        if let Some(g) = self.gpu.as_mut() {
            if !g.frame(&mut |group, key, child, ask| match ask {
                crate::gpuwall::Ask::Alive => shell.draws_on(group, key, child),
                crate::gpuwall::Ask::Begin => shell.may_draw(qh, group, key, child),
            })
            .is_empty()
            {
                // The card couldn't build a style's program: all of it goes to the processor.
                eprintln!("hyprshell-rs: the card couldn't draw the wallpaper; the processor will");
                if let Some(g) = self.gpu.take() {
                    g.retire();
                }
                for id in std::mem::take(&mut self.lock_backdrops) {
                    shell.drop_backdrop(id);
                }
                self.lock.set_live(false);
                self.gpu_off = true;
                self.anim_dirty = true;
                for bar in std::mem::take(&mut self.gpu_bars) {
                    if let Some(b) = self.bars.get_mut(bar) {
                        b.ground_done = None;
                    }
                }
            }
        }
        while let Ok((bar, spec, w, h, px)) = self.ground_rx.try_recv() {
            if let Some(b) = self.bars.get_mut(bar) {
                b.ground_busy = false;
                shell.set_picture(b.ground, w, h, |out| out.copy_from_slice(&px[..out.len()]));
                b.ground_done = Some((spec, w, h));
            }
        }
        let gpu_bars = self.gpu_bars.clone();
        for (i, b) in self.bars.iter_mut().enumerate() {
            let Some((w, h)) = shell.pictures.get(b.ground).and_then(|p| p.pixel_size()) else { continue };
            let want = (self.ground_spec.clone(), w, h);
            if b.ground_busy || b.ground_done.as_ref() == Some(&want) || gpu_bars.contains(&i) {
                continue;
            }
            b.ground_busy = true;
            let (tx, spec) = (self.ground_tx.clone(), self.ground_spec.clone());
            let dark = self.look.dark;
            let raw = theme::raw();
            let mut wake = self.wake.try_clone().expect("wake");
            std::thread::spawn(move || {
                // A picture that won't open falls back to the gradient.
                let px = crate::ground::draw(&spec, w, h).unwrap_or_else(|| {
                    let mut r = raw.clone();
                    r["wallpaper"] = serde_json::Value::String(String::new());
                    crate::ground::draw(&crate::ground::spec(&r, dark), w, h).unwrap_or_default()
                });
                if px.len() >= (w * h * 4) as usize {
                    let _ = tx.send((i, spec, w, h, px));
                    let _ = std::io::Write::write_all(&mut wake, b"!");
                }
            });
        }
    }

    /// The overview's surface: there while it is open, holding the keyboard.
    fn step_overview(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        match (self.overview.open, self.overview.surface) {
            (true, None) => {
                let bar = self.focused_bar();
                let output = self.bars.get(bar).map(|b| b.output.clone());
                self.overview.surface = Some(shell.add_window(qh, self.overview.window.clone(), output.as_ref(), &wl::Placement {
                    namespace: "hyprshell:overview",
                    layer: Layer::Overlay,
                    anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                    width: 0,
                    height: 0,
                    exclusive: -1,
                    keyboard: KeyboardInteractivity::Exclusive,
                }));
                self.overview.ui.invoke_take_keys();
            }
            (false, Some(id)) => {
                shell.remove(id);
                self.overview.surface = None;
            }
            _ => {}
        }
    }

    /// Alt+Tab's surface: there while it is shown, holding the keyboard.
    fn step_switcher(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        let (show, commit) = self.switcher.tick();
        if commit {
            self.switcher.commit();
        }
        let want = show && self.switcher.open;
        match (want, self.switcher.surface) {
            (true, None) => {
                let output = self.bars.iter().find(|b| b.monitor == self.switcher.monitor).or(self.bars.first()).map(|b| b.output.clone());
                self.switcher.surface = Some(shell.add_window(qh, self.switcher.window.clone(), output.as_ref(), &wl::Placement {
                    namespace: "hyprshell:switcher",
                    layer: Layer::Overlay,
                    anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                    width: 0,
                    height: 0,
                    exclusive: -1,
                    keyboard: KeyboardInteractivity::Exclusive,
                }));
                self.switcher.ui.invoke_take_keys();
            }
            (false, Some(id)) => {
                shell.remove(id);
                self.switcher.surface = None;
            }
            _ => {}
        }
    }

    /// The volume / brightness popup, shown for 1.6 s after a change.
    fn show_osd(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, kind: &str) {
        let s = &self.sound;
        let (value, muted, glyph) = match kind {
            "brightness" => match s.brightness {
                Some(b) => (b, false, "sun"),
                None => return,
            },
            "mic" => match &s.mic {
                Some((_, v, m)) => (*v, *m, if *m { "micOff" } else { "mic" }),
                None => return,
            },
            _ => {
                if !s.have_audio {
                    return;
                }
                let g = if s.muted || s.volume <= 0.001 { "volumeX" } else if s.volume < 0.5 { "volumeLow" } else { "volume" };
                (s.volume, s.muted, g)
            }
        };
        self.osd.set_glyph(crate::glyphs::glyph(glyph));
        self.osd.set_value(value as f32);
        self.osd.set_muted(muted);
        let bar = self.focused_bar();
        let g = self.bars.get(bar).map(|b| b.dock_geom).unwrap_or_default();
        let inset = if g.left { 40.0 } else { g.breadth + g.edge + 40.0 };
        self.osd.set_inset(inset);
        let m = self.look.motion;
        if self.osd_surface.is_none() {
            let output = self.bars.get(bar).map(|b| b.output.clone());
            let id = shell.add_window(qh, self.osd_window.clone(), output.as_ref(), &wl::Placement {
                namespace: "hyprshell:panel",
                layer: Layer::Overlay,
                anchor: Anchor::BOTTOM,
                width: 420,
                height: (54.0 + inset) as u32,
                exclusive: -1,
                keyboard: KeyboardInteractivity::None,
            });
            shell.set_input_rect(id, None);
            self.osd_surface = Some(id);
            self.osd_springs[0].snap(24.0);
            self.osd_springs[1].snap(0.0);
            self.osd_springs[2].snap(0.86);
        }
        // Already up (a key held down repeats this): the springs are left
        // alone, so the pill stays put and only the level moves.
        if self.osd_until.is_none() {
            self.osd_springs[0].go(0.0, 340.0, 1.0, &m);
            self.osd_springs[1].go(1.0, 160.0, 0.0, &m);
            self.osd_springs[2].go(1.0, 340.0, 1.0, &m);
        }
        self.last_frame = Instant::now();
        self.osd_until = Some(Instant::now() + Duration::from_millis(1600));
    }

    /// Each screen's number on the screen itself for a moment
    /// (MonitorMap.qml's Identify).
    fn identify(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, order: &str) {
        for (_, id) in self.ident.drain(..) {
            shell.remove(id);
        }
        let names: Vec<&str> = order.split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
        let outs: Vec<(String, WlOutput)> = self.bars.iter().map(|b| (b.monitor.clone(), b.output.clone())).collect();
        for (monitor, output) in outs {
            let Ok(w) = crate::Identify::new() else { continue };
            let Some(adapter) = crate::platform::take_adapter() else { continue };
            theme_into!(w, &self.look, 1.0);
            let n = names.iter().position(|x| *x == monitor).map(|i| (i + 1).to_string()).unwrap_or_else(|| "?".into());
            w.set_number(n.into());
            w.set_name(monitor.clone().into());
            let id = shell.add_window(qh, adapter, Some(&output), &wl::Placement {
                namespace: "hyprshell:panel",
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::LEFT,
                width: 220,
                height: 220,
                exclusive: -1,
                keyboard: KeyboardInteractivity::None,
            });
            shell.set_input_rect(id, None);
            self.ident.push((w, id));
        }
        self.ident_until = Some(Instant::now() + Duration::from_millis(2500));
        self.last_frame = Instant::now();
    }

    fn step_osd(&mut self, shell: &mut wl::Shell, dt: f64) {
        let m = self.look.motion;
        if self.osd_until.is_some_and(|t| Instant::now() >= t) {
            self.osd_until = None;
            self.osd_springs[0].go(24.0, 340.0, 1.0, &m);
            self.osd_springs[1].go(0.0, 160.0, 0.0, &m);
            self.osd_springs[2].go(0.86, 340.0, 1.0, &m);
        }
        for s in &mut self.osd_springs {
            s.step(dt, &m);
        }
        self.osd.set_rise(self.osd_springs[0].value as f32);
        self.osd.set_fade(self.osd_springs[1].value as f32);
        self.osd.set_grow(self.osd_springs[2].value as f32);
        if self.osd_until.is_none() && self.osd_springs[1].value <= 0.004 && !self.osd_springs[1].moving {
            if let Some(id) = self.osd_surface.take() {
                shell.remove(id);
            }
        }
    }

    // ── screenshots ──────────────────────────────────────────────────────

    /// `screenshot region|window|screen|all`, Print (the toolbar's place,
    /// the frozen screen for now) and Text from screen.
    fn screenshot(&mut self, _shell: &mut wl::Shell, what: &str) {
        if !self.snips.is_empty() {
            return;
        }
        let raw = theme::raw();
        let delay = raw["captureDelay"].as_u64().unwrap_or(0);
        let pointer = raw["capturePointer"].as_bool().unwrap_or(false);
        let outputs: Vec<String> = self.bars.iter().map(|b| b.monitor.clone()).collect();
        match what {
            "screen" => {
                let bar = self.focused_bar();
                let out = self.bars.get(bar).map(|b| b.monitor.clone());
                self.capture.whole(out, delay, pointer);
            }
            "all" => self.capture.whole(None, delay, pointer),
            "ocr" => {
                self.snip_kind = crate::capture::Kind::Ocr;
                self.capture.freeze(crate::capture::Kind::Ocr, outputs, 0, false);
            }
            _ => {
                self.snip_kind = crate::capture::Kind::Shot;
                let mode = if what == "window" { "window" } else { "region" };
                self.snip_mode = mode.to_string();
                self.capture.freeze(crate::capture::Kind::Shot, outputs, delay, pointer);
            }
        }
    }

    fn step_capture(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>) {
        use crate::capture::Msg;
        while let Ok(m) = self.capture.rx.try_recv() {
            match m {
                Msg::Failed(why) => {
                    crate::capture::trace(&format!("failed: {why}"));
                    self.capture.finished();
                    self.close_snips(shell);
                    crate::capture::say("Screenshot failed", &why);
                }
                Msg::Done => self.capture.finished(),
                Msg::Frozen { kind, stills, wins, mons } => {
                    self.close_snips(shell);
                    let focused = self.bars.get(self.focused_bar()).map(|b| b.monitor.clone()).unwrap_or_default();
                    let mode = if kind == crate::capture::Kind::Ocr { "region".to_string() } else { self.snip_mode.clone() };
                    for st in stills {
                        let Some(output) = self.bars.iter().find(|b| b.monitor == st.output).map(|b| b.output.clone()) else { continue };
                        let (lw, lh) = shell.output_logical(&output);
                        let Ok(v) = crate::Snipper::new() else { continue };
                        let Some(adapter) = crate::platform::take_adapter() else { continue };
                        let us = self.look.screen_scale(&st.output);
                        theme_into!(v, &self.look, us);
                        let ratio = if lw > 0 { st.pixels.width() as f32 / lw as f32 } else { 1.0 };
                        v.set_still(slint::Image::from_rgba8(st.pixels.clone()));
                        v.set_ratio(ratio);
                        v.set_ocr(kind == crate::capture::Kind::Ocr);
                        v.set_mode(mode.clone().into());
                        let here = st.output == focused;
                        v.set_focused_here(here);
                        let size = (lw as f32, lh as f32);
                        let boxes = crate::capture::boxes_on(&wins, &mons, &st.output, size);
                        v.on_window_at(move |x, y| {
                            let (x, y, w, h) = crate::capture::window_at(&boxes, x, y, size);
                            crate::SnipBox { x, y, w, h }
                        });
                        v.set_g_crop(crate::glyphs::glyph("crop"));
                        v.set_g_window(crate::glyphs::glyph("square"));
                        v.set_g_screen(crate::glyphs::glyph("monitor"));
                        v.set_g_close(crate::glyphs::glyph("x"));
                        let i = self.snips.len();
                        let q = self.snip_acts.clone();
                        v.on_take(move |x, y, w, h| q.borrow_mut().push(SnipAct::Take(i, x, y, w, h)));
                        let q = self.snip_acts.clone();
                        v.on_cancel(move || q.borrow_mut().push(SnipAct::Cancel));
                        let q = self.snip_acts.clone();
                        v.on_mode_changed(move |m| q.borrow_mut().push(SnipAct::Mode(i, m.to_string())));
                        let id = shell.add_window(qh, adapter, Some(&output), &wl::Placement {
                            namespace: "hyprshell:snip",
                            layer: Layer::Overlay,
                            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                            width: 0,
                            height: 0,
                            exclusive: -1,
                            keyboard: if here { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None },
                        });
                        let _ = v.show();
                        self.snips.push(SnipWin { view: v, id, still: st.pixels, ratio });
                    }
                    if self.snips.is_empty() {
                        self.capture.finished();
                        crate::capture::say("Screenshot failed", "The frozen screen could not be put up");
                    } else {
                        crate::capture::trace(&format!("frozen screen up on {} output(s)", self.snips.len()));
                    }
                }
            }
        }
        let acts: Vec<SnipAct> = std::mem::take(&mut *self.snip_acts.borrow_mut());
        for a in acts {
            match a {
                SnipAct::Cancel => {
                    crate::capture::trace("cancelled");
                    self.close_snips(shell);
                    self.capture.finished();
                }
                SnipAct::Mode(from, m) => {
                    self.snip_mode = m.clone();
                    for (i, s) in self.snips.iter().enumerate() {
                        if i != from {
                            s.view.set_mode(m.clone().into());
                        }
                    }
                }
                SnipAct::Take(i, x, y, w, h) => {
                    let Some(s) = self.snips.get(i) else { continue };
                    let (still, ratio) = (s.still.clone(), s.ratio);
                    self.close_snips(shell);
                    // Still busy until the cut is saved.
                    self.capture.cut(self.snip_kind, still, (x, y, w, h), ratio);
                }
            }
        }
    }

    fn close_snips(&mut self, shell: &mut wl::Shell) {
        for s in self.snips.drain(..) {
            let _ = s.view.hide();
            shell.remove(s.id);
        }
    }

    /// A line from hyprshell.cmd: what the keybinds send the shell.
    fn command(&mut self, shell: &mut wl::Shell, qh: &QueueHandle<wl::Shell>, line: &str) {
        let line = line.trim();
        let (name, arg) = line.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((line, ""));
        match name {
            "toggleLauncher" => {
                // Not during a screenshot: Super on its own is a release
                // bind, and letting go of Super+Shift+S would open the
                // launcher over the very thing the shot was of.
                if !self.snips.is_empty() || self.capture.busy || self.capture.shot_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) {
                    eprintln!("toggleLauncher ignored during a screenshot");
                } else {
                    self.toggle_launcher(shell, qh, false);
                }
            }
            // macOS's Spotlight (Super+Space there): the launcher's search, on its own.
            "toggleSpotlight" => {
                if self.snips.is_empty() && !self.capture.busy {
                    self.toggle_launcher(shell, qh, true);
                }
            }
            "screenshot" | "toggleCapture" | "ocr" => self.screenshot(shell, if name == "screenshot" { arg } else { name }),
            "altTab" => {
                match if arg.is_empty() { "next" } else { arg } {
                    "next" | "prev" => {
                        let bar = self.focused_bar();
                        let monitor = self.bars.get(bar).map(|b| b.monitor.clone()).unwrap_or_default();
                        let us = self.look.screen_scale(&monitor);
                        self.switcher.step(if arg == "prev" { -1 } else { 1 }, &theme::raw(), &monitor, us);
                        let ids = self.switcher.wanted();
                        if !ids.is_empty() {
                            self.thumbs.ask(ids);
                        }
                    }
                    "commit" => self.switcher.commit(),
                    "cancel" => self.switcher.close(),
                    "release" => self.switcher.act(crate::switch_ui::Act::Released(SharedString::from(slint::platform::Key::Alt).to_string())),
                    _ => {}
                }
                self.step_switcher(shell, qh);
            }
            "toggleOverview" => {
                if self.overview.open {
                    self.overview.close();
                } else {
                    let bar = self.focused_bar();
                    let monitor = self.bars.get(bar).map(|b| b.monitor.clone()).unwrap_or_default();
                    let us = self.look.screen_scale(&monitor);
                    let (ws, _, _, _) = slots_for(&monitor);
                    let slots: Vec<(i64, bool)> = ws.iter().map(|w| (w.id as i64, w.focused)).collect();
                    let ids = self.overview.open(&monitor, us, &slots);
                    self.thumbs.ask(ids);
                }
                self.step_overview(shell, qh);
            }
            "toggleControlCenter" => self.toggle_from_key(shell, qh, "control"),
            // "minimise ADDRESS": put a window away as the dock and the app's own button do.
            // The Command shortcuts of macOS style, and what the app menu's items do.
            "quitApp" => {
                let class = self.active_class.clone();
                if !class.is_empty() {
                    for c in self.clients.iter().filter(|c| c.class == class) {
                        crate::dock::close(&c.address);
                    }
                }
            }
            "minimiseActive" => {
                if !self.active_addr.is_empty() {
                    crate::dock::minimise(&self.active_addr.clone());
                }
            }
            "hideApp" => {
                let class = self.active_class.clone();
                if !class.is_empty() {
                    for c in self.clients.iter().filter(|c| c.class == class && !c.minimised) {
                        crate::dock::minimise(&c.address);
                    }
                }
            }
            "cycleApp" => {
                let class = self.active_class.clone();
                let mut same: Vec<&crate::dock::Client> = self.clients.iter().filter(|c| c.class == class && !c.minimised).collect();
                same.sort_by(|a, b| a.address.cmp(&b.address));
                if same.len() > 1 {
                    let at = same.iter().position(|c| c.address == self.active_addr).unwrap_or(0);
                    let next = same[(at + 1) % same.len()];
                    crate::dock::focus(&next.address, false, next.workspace);
                }
            }
            // What Settings and the keybinds ask for, as the QML shell took them.
            "reloadShell" => self.reload_shell(),
            // The theme pushed out to the other programs again: kitty, KDE and Qt, the browser,
            // Spotify, the cursor.
            "syncTheming" => {
                extras::spawn(&["hyprshell-theming", "sync"]);
            }
            "clearClipboard" => {
                self.clip.3.clear();
                self.daemon.send(json!({ "cmd": "clip-clear" }));
                self.refresh_clip();
            }
            "clearHistory" => {
                self.hist.clear();
                self.daemon.send(json!({ "cmd": "nh-clear" }));
                self.publish_history();
            }
            // "setAccent N": one of the colours by number, off the wallpaper's own.
            "setAccent" => {
                theme::set("accentFromWallpaper", json!(false));
                theme::set("accent", json!(arg.parse::<i64>().unwrap_or(0)));
            }
            "minimise" if !arg.is_empty() => crate::dock::minimise(&format!("0x{}", arg.trim_start_matches("0x"))),
            // "unminimise ADDRESS": bring it back to the workspace in view, and focus it.
            "unminimise" if !arg.is_empty() => {
                let ws = hypr::json("j/activeworkspace")["id"].as_i64().unwrap_or(1);
                crate::dock::focus(&format!("0x{}", arg.trim_start_matches("0x")), true, ws);
            }
            "editBar" => {
                if self.bar_edit {
                    self.stop_bar_edit();
                } else {
                    let bar = self.focused_bar_cached.min(self.bars.len().saturating_sub(1));
                    self.start_bar_edit(shell, qh, bar);
                }
            }
            "toggleNotifications" => self.toggle_from_key(shell, qh, "notifications"),
            "toggleCalendar" => self.toggle_from_key(shell, qh, "calendar"),
            "togglePower" => self.toggle_from_key(shell, qh, "power"),
            "toggleTimers" => self.toggle_from_key(shell, qh, "timers"),
            "toggleMedia" => self.toggle_from_key(shell, qh, "media"),
            "toggleUpdates" => self.toggle_from_key(shell, qh, "updates"),
            // "timer 10m", "timer 1h30, tea"
            "timer" => {
                let (len, label) = arg.split_once(',').map(|(a, b)| (a, b.trim())).unwrap_or((arg, ""));
                timers::add_timer(timers::parse_duration(len), label);
                let tv = timers::view();
                self.show_timers(&tv);
            }
            "pomodoro" => {
                let p = timers::view().pomo;
                match (p.active, p.running) {
                    (true, true) => timers::pomo_pause(),
                    (true, false) => timers::pomo_resume(),
                    _ => timers::pomo_start(),
                }
                let tv = timers::view();
                self.show_timers(&tv);
            }
            "openFiles" => {
                let dir = if arg.is_empty() { std::env::var("HOME").unwrap_or_default() } else { arg.to_string() };
                launcher::launch(&launcher::files_command(&dir), "");
            }
            "openMusic" => launcher::launch(&[extras::terminal(), "-e".into(), "ncmpcpp".into()], ""),
            "openTasks" => {
                let mut a = vec!["hyprshell-tasks".to_string()];
                if !arg.is_empty() {
                    a.extend(["--view".into(), arg.to_string()]);
                }
                launcher::launch(&a, "");
            }
            "composeMail" => {
                let to = if arg.is_empty() { "--compose".to_string() } else { format!("mailto:{arg}") };
                launcher::launch(&["hyprshell-mail".into(), to], "");
            }
            "setTheme" => {
                if matches!(arg, "light" | "dark" | "auto") {
                    theme::set("theme", json!(arg));
                    self.reload_look();
                }
            }
            "setWallpaper" => {
                theme::set("wallpaper", json!(arg));
                self.reload_look();
            }
            "setLiveWallpaper" => {
                theme::set("liveWallpaper", json!(arg));
                self.reload_look();
            }
            "toggleRecording" | "record" => {
                let raw = theme::raw();
                let mode = raw["captureRecordMode"].as_str().filter(|m| !m.is_empty()).unwrap_or("screen").to_string();
                let audio = raw["captureAudio"].as_str().unwrap_or("none").to_string();
                let bar = self.focused_bar();
                let out = self.bars.get(bar).map(|b| b.monitor.clone()).unwrap_or_default();
                self.close_panel();
                crate::capture::toggle_recording(&mode, &audio, &out);
            }
            "toggleKeyboard" => self.toggle_osk(shell, qh),
            "toggleClipboard" => {
                let bar = self.focused_bar();
                let x = self.bars.get(bar).map(|b| b.panel_window.size().width as f32 / b.panel_window.scale_factor() / 2.0).unwrap_or(960.0);
                self.toggle_panel(shell, qh, bar, "clipboard", x);
            }
            "snapWindow" => snap_active(arg),
            "snapLayouts" => self.toggle_from_key(shell, qh, "window"),
            "closePanels" => self.close_panel(),
            // The control center open on its Wi-Fi or Bluetooth list
            // (Settings → Network / Bluetooth).
            "showWifi" | "showBluetooth" | "showControl" => {
                if self.open.as_ref().map(|o| o.1.as_str()) != Some("control") {
                    self.toggle_from_key(shell, qh, "control");
                }
                self.set_cc_pane(match name { "showWifi" => "wifi", "showBluetooth" => "bluetooth", _ => "" });
            }
            // The password screen for a network: "askWifi <name>", or
            // "askWifi" alone for the hidden-network one.
            "askWifi" => {
                if self.open.as_ref().map(|o| o.1.as_str()) != Some("control") {
                    self.toggle_from_key(shell, qh, "control");
                }
                self.set_cc_pane("wifi");
                self.asking = arg.trim().to_string();
                self.asking_hidden = self.asking.is_empty();
                self.refresh_lists();
            }
            // Settings → Display → Identify: "identify DP-1,eDP-1", the
            // screens in the order its map numbers them.
            "identify" => self.identify(shell, qh, arg),
            // Settings → Sound: listening to a microphone, a chain tried again.
            "fxListen" | "fxRetry" => self.fx.command(name, arg),
            // The Settings app, on a page if one is named.
            "openSettings" => {
                let mut argv = vec!["hyprshell-settings"];
                if !arg.is_empty() {
                    argv.push(arg);
                }
                extras::spawn(&argv);
            }
            // Tests: a polkit request out of nothing, to type a password into.
            #[cfg(feature = "test-hooks")]
            "polkitTest" => {
                self.auth_queue.push(crate::polkit::Request {
                    cookie: "test-cookie".into(),
                    action: "org.example.test".into(),
                    message: "Authentication is needed to run a test".into(),
                    users: vec![(user_name(), 1000)],
                });
            }
            "iconMaker" => {
                self.open_maker(shell, qh);
                if !arg.is_empty() {
                    self.maker.import_path(arg);
                }
            }
            "toggleDnd" => self.act(shell, qh, Action::ToggleDnd),
            "volumeUp" => {
                self.set_volume(self.sound.volume + 0.05);
                self.show_osd(shell, qh, "volume");
            }
            "volumeDown" => {
                self.set_volume(self.sound.volume - 0.05);
                self.show_osd(shell, qh, "volume");
            }
            "volumeMute" => {
                self.act(shell, qh, Action::ToggleMute);
                self.show_osd(shell, qh, "volume");
            }
            "micMute" => {
                self.act(shell, qh, Action::ToggleMic);
                self.show_osd(shell, qh, "mic");
            }
            "brightnessUp" => {
                self.set_brightness(self.sound.brightness.unwrap_or(0.5) + 0.05);
                self.show_osd(shell, qh, "brightness");
            }
            "brightnessDown" => {
                self.set_brightness(self.sound.brightness.unwrap_or(0.5) - 0.05);
                self.show_osd(shell, qh, "brightness");
            }
            "toggleTheme" => {
                theme::set("theme", json!(if self.look.dark { "light" } else { "dark" }));
                self.reload_look();
            }
            "cycleTheme" => self.act(shell, qh, Action::CycleTheme),
            "setTheme" if ["light", "dark", "auto"].contains(&arg) => {
                theme::set("theme", json!(arg));
                self.reload_look();
            }
            "lock" => self.power("lock"),
            // Hyprland has no "minimise everything": workspace 99 is the
            // empty stash toggled in and out of (Compositor.toggleShowDesktop).
            "showDesktop" => {
                let here = hypr::json("j/activeworkspace")["id"].as_i64().unwrap_or(1);
                if here == 99 {
                    hypr::dispatch("hl.dsp.focus({ workspace = \"previous\" })", "workspace previous");
                } else {
                    hypr::dispatch("hl.dsp.focus({ workspace = 99 })", "workspace 99");
                }
            }
            "openMail" => self.act(shell, qh, Action::OpenMail),
            "checkUpdates" => {
                self.updates_checking = true;
                let _ = self.updates_now.send(());
            }
            "openTerminal" => {
                let term = extras::terminal();
                extras::spawn(&[&term]);
            }
            _ => eprintln!("hyprshell-rs: \"{line}\" isn't in the Rust shell yet"),
        }
    }
}

thread_local! {
    /// Where Super+arrows last put each window (Compositor.snapState).
    static SNAPPED: std::cell::RefCell<HashMap<String, &'static str>> = std::cell::RefCell::new(HashMap::new());
}

/// Super + an arrow, as Compositor.snapActive does it: halves, quarters,
/// maximise, and back; Down from a plain window minimises it.
fn snap_active(wh: &str) {
    let w = hypr::json("j/activewindow");
    let Some(addr) = w["address"].as_str().filter(|a| !a.is_empty()).map(str::to_string) else { return };
    let monitors = hypr::json("j/monitors");
    let mid = w["monitor"].as_i64();
    let Some(m) = monitors.as_array().and_then(|ms| ms.iter().find(|m| m["id"].as_i64() == mid)).cloned() else { return };
    let scale = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
    let swap = m["transform"].as_i64().unwrap_or(0) % 2 == 1;
    let (pw, ph) = (m["width"].as_f64().unwrap_or(1920.0), m["height"].as_f64().unwrap_or(1080.0));
    let (lw, lh) = if swap { (ph / scale, pw / scale) } else { (pw / scale, ph / scale) };
    let r: Vec<f64> = m["reserved"].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect()).unwrap_or_default();
    let res = |k: usize| r.get(k).copied().unwrap_or(0.0);
    let gap = 10.0;
    let (ax, ay) = (m["x"].as_f64().unwrap_or(0.0) + res(0) + gap, m["y"].as_f64().unwrap_or(0.0) + res(1) + gap);
    let (aw, ah) = (lw - res(0) - res(2) - 2.0 * gap, lh - res(1) - res(3) - 2.0 * gap);
    let (hw, hh) = ((aw - gap) / 2.0, (ah - gap) / 2.0);
    let rect = |k: &str| -> (f64, f64, f64, f64) {
        match k {
            "left" => (ax, ay, hw, ah),
            "right" => (ax + hw + gap, ay, hw, ah),
            "tl" => (ax, ay, hw, hh),
            "tr" => (ax + hw + gap, ay, hw, hh),
            "bl" => (ax, ay + hh + gap, hw, hh),
            _ => (ax + hw + gap, ay + hh + gap, hw, hh),
        }
    };
    let was: &str = SNAPPED.with(|s| s.borrow().get(&addr).copied()).unwrap_or(if w["fullscreen"].as_i64() == Some(1) { "max" } else { "" });
    if wh == "down" && was.is_empty() {
        crate::dock::minimise(&addr);
        return;
    }
    let next: &'static str = match (wh, was) {
        ("left", "right" | "tr" | "br") => "",
        ("left", _) => "left",
        ("right", "left" | "tl" | "bl") => "",
        ("right", _) => "right",
        ("up", "left") => "tl",
        ("up", "right") => "tr",
        ("up", "bl") => "left",
        ("up", "br") => "right",
        ("up", "tl") => "tl",
        ("up", "tr") => "tr",
        ("up", _) => "max",
        ("down", "left") => "bl",
        ("down", "right") => "br",
        ("down", "tl") => "left",
        ("down", "tr") => "right",
        ("down", "bl") => "bl",
        ("down", "br") => "br",
        ("down", _) => "",
        _ => return,
    };
    SNAPPED.with(|s| s.borrow_mut().insert(addr.clone(), next));
    if was == "max" && next != "max" {
        hypr::dispatch("hl.dsp.window.fullscreen({ mode = \"maximized\", action = \"unset\" })", "fullscreen 1");
    }
    if next == "max" {
        hypr::dispatch("hl.dsp.window.fullscreen({ mode = \"maximized\", action = \"set\" })", "fullscreen 1");
    } else if next.is_empty() {
        let (x, y) = ((aw * 0.62).round(), (ah * 0.7).round());
        hypr::dispatch("hl.dsp.window.float({ action = \"enable\" })", "setfloating");
        hypr::dispatch(&format!("hl.dsp.window.resize({{ x = {x}, y = {y} }})"), &format!("resizeactive exact {x} {y}"));
        hypr::dispatch("hl.dsp.window.center()", "centerwindow");
    } else {
        let (x, y, w, h) = rect(next);
        let (x, y, w, h) = (x.round(), y.round(), w.round(), h.round());
        hypr::dispatch("hl.dsp.window.float({ action = \"enable\" })", "setfloating");
        hypr::dispatch(&format!("hl.dsp.window.resize({{ x = {w}, y = {h} }})"), &format!("resizeactive exact {w} {h}"));
        hypr::dispatch(&format!("hl.dsp.window.move({{ x = {x}, y = {y} }})"), &format!("moveactive exact {x} {y}"));
    }
}

/// Snaps the focused window to one of the six layouts, inside the
/// monitor's free area, as WindowMenuPanel.qml does.
fn snap(i: i32) {
    const SNAPS: [(f64, f64, f64, f64); 6] =
        [(0.0, 0.0, 0.5, 1.0), (0.5, 0.0, 0.5, 1.0), (0.0, 0.0, 1.0, 0.5), (0.0, 0.5, 1.0, 0.5), (0.0, 0.0, 1.0, 1.0), (0.15, 0.12, 0.7, 0.76)];
    let Some(&(fx, fy, fw, fh)) = SNAPS.get(i as usize) else { return };
    let monitors = hypr::json("j/monitors");
    let Some(m) = monitors.as_array().and_then(|ms| ms.iter().find(|m| m["focused"] == true).or(ms.first())).cloned() else { return };
    let scale = m["scale"].as_f64().unwrap_or(1.0).max(0.1);
    let (mx, my) = (m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0));
    let (lw, lh) = (m["width"].as_f64().unwrap_or(1920.0) / scale, m["height"].as_f64().unwrap_or(1080.0) / scale);
    // [left, top, right, bottom] kept for the bar and the dock.
    let r: Vec<f64> = m["reserved"].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect()).unwrap_or_default();
    let res = |k: usize| r.get(k).copied().unwrap_or(0.0);
    let gap = 8.0;
    let (ux, uy) = (mx + res(0) + gap, my + res(1) + gap);
    let (uw, uh) = ((lw - res(0) - res(2) - gap * 2.0).max(160.0), (lh - res(1) - res(3) - gap * 2.0).max(160.0));
    let (x, y, w, h) = ((ux + uw * fx).round(), (uy + uh * fy).round(), (uw * fw).round(), (uh * fh).round());
    hypr::dispatch("hl.dsp.window.float({ action = \"enable\" })", "setfloating");
    hypr::dispatch(&format!("hl.dsp.window.resize({{ x = {w}, y = {h} }})"), &format!("resizeactive exact {w} {h}"));
    hypr::dispatch(&format!("hl.dsp.window.move({{ x = {x}, y = {y} }})"), &format!("moveactive exact {x} {y}"));
}

fn wire_bar(bar: &Bar, i: usize, q: &Queue) {
    macro_rules! on {
        ($set:ident, |$($a:ident),*| $act:expr) => {{
            let q = q.clone();
            bar.$set(move |$($a),*| q.borrow_mut().push($act));
        }};
    }
    on!(on_settings, | | Action::OpenSettingsPane("Bar".into()));
    on!(on_workspace_go, |id| Action::Workspace(id));
    on!(on_workspace_step, |d| Action::WorkspaceStep(d));
    on!(on_volume_step, |d| Action::VolumeStep(d));
    on!(on_media_prev, | | Action::Media(mpris::Cmd::Prev));
    on!(on_media_toggle, | | Action::Media(mpris::Cmd::Toggle));
    on!(on_media_next, | | Action::Media(mpris::Cmd::Next));
    on!(on_media_seek, |f| Action::Media(mpris::Cmd::Seek(f as f64)));
    on!(on_toggle_panel, |w, x| Action::TogglePanel(i, w.to_string(), x));
    on!(on_toggle_dnd, | | Action::ToggleDnd);
    on!(on_open_mail, | | Action::OpenMail);
    on!(on_tray_toggle, | | Action::TrayToggle);
    on!(on_tray_activate, |k, x| Action::TrayActivate(i, k.to_string(), x));
    on!(on_tray_secondary, |k| Action::TraySecondary(k.to_string()));
    on!(on_tray_menu, |k, x| Action::TrayMenu(i, k.to_string(), x));
    on!(on_tray_scroll, |k, d| Action::TrayScroll(k.to_string(), d));
    on!(on_app_menu, |id, label, x| Action::BarAppMenu(i, id, label.to_string(), x));
    on!(on_app_name_menu, |x| Action::BarAppMenu(i, MENU_APP, String::new(), x));
    on!(on_bar_menu, |x| Action::BarMenu(i, x));
    on!(on_edit_pointer, |k, x, y| Action::BarEditPointer(k, x, y));
    on!(on_module_width, |id, w| Action::ModuleWidth(id.to_string(), w));
    on!(on_plugin_click, |id, x| Action::PluginClick(i, id.to_string(), x));
    on!(on_plugin_secondary, |id| Action::PluginSecondary(id.to_string()));
    on!(on_plugin_scroll, |id, d| Action::PluginScroll(id.to_string(), d));
}

/// The taskbar's status area: the same buttons as the bar's right end, on the dock's window.
fn wire_taskbar(dock: &crate::Dock, i: usize, q: &Queue) {
    macro_rules! on {
        ($set:ident, |$($a:ident),*| $act:expr) => {{
            let q = q.clone();
            dock.$set(move |$($a),*| q.borrow_mut().push($act));
        }};
    }
    on!(on_volume_step, |d| Action::VolumeStep(d));
    on!(on_toggle_panel, |w, x| Action::TogglePanel(i, w.to_string(), x));
    on!(on_toggle_dnd, | | Action::ToggleDnd);
    on!(on_open_mail, | | Action::OpenMail);
    on!(on_tray_toggle, | | Action::TrayToggle);
    on!(on_tray_activate, |k, x| Action::TrayActivate(i, k.to_string(), x));
    on!(on_tray_secondary, |k| Action::TraySecondary(k.to_string()));
    on!(on_tray_menu, |k, x| Action::TrayMenu(i, k.to_string(), x));
    on!(on_tray_scroll, |k, d| Action::TrayScroll(k.to_string(), d));
    on!(on_show_desktop, | | Action::ShowDesktop);
    on!(on_settings, | | Action::OpenSettingsPane("Dock".into()));
}

fn wire_panels(p: &Panels, q: &Queue) {
    macro_rules! on {
        ($set:ident, |$($a:ident),*| $act:expr) => {{
            let q = q.clone();
            p.$set(move |$($a),*| q.borrow_mut().push($act));
        }};
    }
    on!(on_dismiss, | | Action::ClosePanel);
    on!(on_power, |a| Action::Power(a.to_string()));
    on!(on_window_act, |a| Action::WindowAct(a.to_string()));
    on!(on_window_snap, |i| Action::WindowSnap(i));
    on!(on_month_step, |d| Action::MonthStep(d));
    on!(on_month_reset, | | Action::MonthReset);
    on!(on_cycle_theme, | | Action::CycleTheme);
    on!(on_tile, |k| Action::Tile(k.to_string()));
    on!(on_palette_ptr, |k, id, x, y| Action::PalettePointer(k, id.to_string(), x, y));
    on!(on_palette_done, | | Action::PaletteDone);
    on!(on_palette_reset, | | Action::PaletteReset);
    on!(on_palette_new_plugin, | | Action::PaletteNewPlugin);
    on!(on_palette_open_folder, | | Action::PalettePluginsFolder);
    on!(on_tile_move, |a, b| Action::TileMove(a, b));
    on!(on_applet_act, |a| Action::AppletAct(a.to_string()));
    on!(on_applet_set, |a, b| Action::ToolSet(a.to_string(), b.to_string()));
    on!(on_applet_press, |i| Action::ToolPress(i));
    on!(on_tile_remove, |k| Action::TileRemove(k.to_string()));
    on!(on_tile_add, |k| Action::TileAdd(k.to_string()));
    on!(on_new_shortcut, | | Action::OpenSettingsPane("Shortcuts".into()));
    on!(on_manage_shortcuts, | | Action::OpenSettingsPane("Shortcuts".into()));
    on!(on_set_volume, |v| Action::SetVolume(v));
    on!(on_toggle_mute, | | Action::ToggleMute);
    on!(on_set_brightness, |v| Action::SetBrightness(v));
    on!(on_set_monitor, |o, v| Action::SetMonitor(o.to_string(), v));
    on!(on_set_mic, |v| Action::SetMic(v));
    on!(on_toggle_mic, | | Action::ToggleMic);
    on!(on_note_dismiss, |id| Action::NoteDismiss(id));
    on!(on_note_act, |id, k| Action::NoteAct(id, k.to_string()));
    on!(on_notes_clear, | | Action::NotesClear);
    on!(on_toggle_dnd, | | Action::ToggleDnd);
    on!(on_open_notif_settings, | | Action::OpenSettingsPane("Notifications".into()));
    on!(on_hist_search, |q| Action::HistSearch(q.to_string()));
    on!(on_hist_forget, |id| Action::HistForget(id));
    on!(on_hist_clear, | | Action::HistClear);
    on!(on_mix_set, |i, v| Action::MixSet(i, v));
    on!(on_mix_mute, |i| Action::MixMute(i));
    on!(on_mix_out, |i| Action::MixOut(i));
    on!(on_mix_eq, |i| Action::MixEq(i));
    on!(on_open_sound_settings, | | Action::OpenSettingsPane("Sound".into()));
    on!(on_open_pane_settings, |p| Action::OpenSettingsPane(p.to_string()));
    on!(on_nc_view_changed, |v| Action::NcView(v.to_string()));
    on!(on_media_prev, | | Action::Media(mpris::Cmd::Prev));
    on!(on_media_toggle, | | Action::Media(mpris::Cmd::Toggle));
    on!(on_media_next, | | Action::Media(mpris::Cmd::Next));
    on!(on_media_seek, |f| Action::Media(mpris::Cmd::Seek(f as f64)));
    on!(on_media_shuffle, | | Action::Media(mpris::Cmd::Shuffle));
    on!(on_media_loop, | | Action::Media(mpris::Cmd::Loop));
    on!(on_media_volume, |v| Action::Media(mpris::Cmd::Volume(v as f64)));
    on!(on_drive_open, |m| Action::DriveOpen(m.to_string()));
    on!(on_drive_mount, |p| Action::DriveMount(p.to_string()));
    on!(on_drive_eject, |d| Action::DriveEject(d.to_string()));
    on!(on_run_updates, | | Action::RunUpdates);
    on!(on_menu_pick, |id, sub| Action::MenuPick(id, sub));
    on!(on_menu_back, | | Action::MenuBack);
    on!(on_app_menu_pick, |k| Action::AppMenu(k.to_string()));
    on!(on_icon_edited, |q| Action::IconQuery(q.to_string()));
    on!(on_icon_pick, |n| Action::IconPick(n.to_string()));
    on!(on_show_pane, |k| Action::CcPane(k.to_string()));
    on!(on_audio_use, |o, n| Action::AudioUse(o, n.to_string()));
    on!(on_audio_on, |c, p| Action::AudioOn(c.to_string(), p.to_string()));
    on!(on_wifi, |v| Action::Wifi(v));
    on!(on_bt, |v| Action::Bt(v));
    on!(on_join, |n| Action::Join(n.to_string()));
    on!(on_desktop_pick, |k| Action::Desktop(k.to_string()));
    on!(on_clip_edited, |t| Action::Clip(ClipCmd::Edited(t.to_string())));
    on!(on_clip_choose, |i| Action::Clip(ClipCmd::Choose(i)));
    on!(on_clip_forget, |i| Action::Clip(ClipCmd::Forget(i)));
    on!(on_clip_clear, | | Action::Clip(ClipCmd::Clear));
    on!(on_timer_add, |s| Action::Timer(TimerCmd::Add(s)));
    on!(on_timer_custom, |t| Action::Timer(TimerCmd::Custom(t.to_string())));
    on!(on_timer_pause, |i| Action::Timer(TimerCmd::Pause(i)));
    on!(on_timer_resume, |i| Action::Timer(TimerCmd::Resume(i)));
    on!(on_timer_cancel, |i| Action::Timer(TimerCmd::Cancel(i)));
    on!(on_pomo_start, | | Action::Timer(TimerCmd::PomoStart));
    on!(on_pomo_pause, | | Action::Timer(TimerCmd::PomoPause));
    on!(on_pomo_resume, | | Action::Timer(TimerCmd::PomoResume));
    on!(on_pomo_skip, | | Action::Timer(TimerCmd::PomoSkip));
    on!(on_pomo_stop, | | Action::Timer(TimerCmd::PomoStop));
    on!(on_pomo_lengths, |a, b, c, d| Action::Timer(TimerCmd::Lengths(a, b, c, d)));
    on!(on_alarm_add, |h, m, d, n| Action::Timer(TimerCmd::AddAlarm(h, m, d.to_string(), n.to_string())));
    on!(on_alarm_on, |i, o| Action::Timer(TimerCmd::AlarmOn(i, o)));
    on!(on_alarm_remove, |i| Action::Timer(TimerCmd::AlarmRemove(i)));
    on!(on_set_timer_sound, |o| Action::Timer(TimerCmd::Sound(o)));
    on!(on_join_secret, |n, s| Action::JoinSecret(n.to_string(), s.to_string()));
    on!(on_ask_cancel, | | Action::AskCancel);
    on!(on_ask_hidden, | | Action::AskHidden);
    on!(on_disconnect, | | Action::Disconnect);
    on!(on_forget, |n| Action::Forget(n.to_string()));
    on!(on_device, |m| Action::Device(m.to_string()));
    on!(on_pair_answer, |a| Action::PairAnswer(a));
}

/// One output's frozen screen.
struct SnipWin {
    view: crate::Snipper,
    id: usize,
    still: slint::SharedPixelBuffer<slint::Rgba8Pixel>,
    ratio: f32,
}

/// What the frozen screen was asked, this frame.
enum SnipAct {
    Take(usize, f32, f32, f32, f32),
    Cancel,
    Mode(usize, String),
}


/// Days since 1970-01-01 of a calendar date (for the weekday).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}


/// (year, month, day, hour, minute, second) of an epoch time, in local time.
fn local_parts(t: i64) -> (i32, u32, u32, u32, u32, u32) {
    // SAFETY: localtime_r fills the tm it is given and keeps nothing.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let secs = t as libc::time_t;
    unsafe { libc::localtime_r(&secs, &mut tm) };
    (tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32, tm.tm_sec as u32)
}

#[cfg(test)]
mod cc_layout_tests {
    use super::cc_move;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_move_keeps_the_places_of_tiles_not_shown() {
        // Bluetooth is saved but not on this machine just now.
        let saved = v(&["wifi", "bluetooth", "dnd", "mute"]);
        let shown = v(&["wifi", "dnd", "mute"]);
        assert_eq!(cc_move(&saved, &shown, 2, 0), v(&["mute", "bluetooth", "wifi", "dnd"]));
        assert_eq!(cc_move(&saved, &shown, 0, 0), saved);
        assert_eq!(cc_move(&saved, &shown, 0, 9), saved);
    }
}


#[cfg(test)]
mod wifi_shown_tests {
    use super::wifi_shown;
    use std::time::{Duration, Instant};

    #[test]
    fn what_was_asked_shows_until_it_is_confirmed_or_a_while_passes() {
        let t0 = Instant::now();
        // Asked to turn on while NetworkManager still says off: shown on.
        assert!(wifi_shown(Some((true, t0)), false, t0 + Duration::from_millis(300)));
        // Asked to turn off while it still says on: shown off, so the next press turns it on.
        assert!(!wifi_shown(Some((false, t0)), true, t0 + Duration::from_secs(1)));
        // Never confirmed: back to what NetworkManager says.
        assert!(!wifi_shown(Some((true, t0)), false, t0 + Duration::from_secs(6)));
        // Nothing asked: what it says.
        assert!(wifi_shown(None, true, t0));
    }
}

/// A short, stable name for a path (FNV-1a), for files kept about it.
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}
