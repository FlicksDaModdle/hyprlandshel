//! Hyprshell Browser on WPE WebKit: the shell's design in GPUI, a vertical tab rail, the
//! page drawn from the frames WebKit paints.

mod engine;
mod forms;
mod import;
mod import_ui;
mod writer;
mod adblock;
mod bookmarks;
mod bookmarks_ui;
mod complete;
mod screen;
mod perf;
mod devtools;
mod downloads;
mod downloads_page;
mod dt;
mod history;
mod keys;
mod pagepdf;
mod passwords;
mod passwords_ui;
mod pdf;
mod mpris;
mod notify;
mod prefs;
mod remote;
mod settings;
mod siteinfo;
mod blocker_ui;
mod tabs_ui;
mod groups;
mod sites;
mod web;
mod hyprbind;
mod spotlight;
mod menuhost;
mod multiselect;
mod translate;
mod translate_ui;
mod sleep;
mod shot;
mod face;
mod toolbar_ui;
mod windows;
mod pip;
mod dragcard;

use engine::{Cmd, Engine, Ev, SelectItem};
use futures::StreamExt;
use gpui::{AnyWindowHandle, 
    canvas, div, img, prelude::*, px, rgb, size, App, Application, Bounds, ClickEvent, Context, CursorStyle, Entity, FocusHandle,
    FontWeight, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, RenderImage,
    ScrollWheelEvent, SharedString, Window, WindowBounds, WindowDecorations, WindowOptions,
};
use hyprshell_gpui_kit::{
    icons,
    input::{self, InputEvent, TextInput},
    springs::Springs,
    theme::{self, with_alpha, Theme},
};
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use wpe_platform::Modifiers;

/// The docked inspector: an engine view that is not in the tab list.
struct Dock {
    id: u64,
    image: Option<(Arc<RenderImage>, u32, u32)>,
    sent: Rc<Cell<(i32, i32, i32)>>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

/// The socket path of the inspector for the page open at `page_uri` ("/socket/1/1/WebPage").
fn inspector_socket(page_uri: &str, title: &str) -> Option<String> {
    inspector_target(page_uri, title).and_then(|u| u.split_once("ws=127.0.0.1:").map(|x| x.1.split_once('/').map(|y| format!("/{}", y.1)).unwrap_or_default()))
}

/// The address of the inspector for the page open at `page_uri` (with this title), from the inspector server's list.
/// Pages change their own address after loading, so the page is found by its address, then by the address
/// without its query, then by its title, and last by being the only page there is.
fn inspector_target(page_uri: &str, title: &str) -> Option<String> {
    use std::io::{Read, Write};
    let addr: std::net::SocketAddr = format!("127.0.0.1:{}", inspector_port()).parse().ok()?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(600)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(1500))).ok()?;
    s.write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").ok()?;
    let mut body = String::new();
    s.read_to_string(&mut body).ok()?;
    let between = |t: &str, a: &str, b: &str| -> Option<String> {
        let i = t.find(a)? + a.len();
        let j = t[i..].find(b)? + i;
        Some(t[i..j].to_string())
    };
    let unesc = |t: String| t.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    // (address, title, socket path), without the inspector's own pages.
    let mut rows: Vec<(String, String, String)> = vec![];
    for row in body.split("<tr>").skip(1) {
        let (Some(url), Some(sock)) = (between(row, "class=\"targeturl\">", "</div>"), between(row, "/socket/", "/WebPage")) else { continue };
        let name = between(row, "class=\"targetname\">", "</div>").unwrap_or_default();
        let url = unesc(url);
        if url.contains("/Main.html?ws=") {
            continue;
        }
        rows.push((url, unesc(name), sock));
    }
    let bare = |u: &str| u.split(['?', '#']).next().unwrap_or(u).trim_end_matches('/').to_string();
    let pick = rows
        .iter()
        .find(|r| r.0 == page_uri)
        .or_else(|| rows.iter().find(|r| bare(&r.0) == bare(page_uri)))
        .or_else(|| rows.iter().find(|r| !title.is_empty() && r.1 == title))
        .or_else(|| if rows.len() == 1 { rows.first() } else { None })?;
    Some(format!("http://127.0.0.1:{p}/Main.html?ws=127.0.0.1:{p}/socket/{}/WebPage", pick.2, p = inspector_port()))
}

/// Where WebKit's inspector is served (this machine only): 9222, or a free port when that is taken
/// (another copy of the browser with a profile of its own has it, and must not be talked to).
pub fn inspector_port() -> u16 {
    static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *PORT.get_or_init(|| {
        let free = |p: u16| std::net::TcpListener::bind(("127.0.0.1", p)).ok().and_then(|l| l.local_addr().ok()).map(|a| a.port());
        free(9222).or_else(|| free(0)).unwrap_or(9222)
    })
}

pub const BAR_H: f32 = 46.0;
const TABS_H: f32 = 40.0;
/// The tab bar in the Firefox and Chrome style: a little taller.
const TABS_H_CLASSIC: f32 = 44.0;
const SIDE_W: f32 = 232.0;
/// The width of each end of the toolbar (equal, so the address field sits in the middle).
pub const CLUSTER: f32 = 196.0;

/// The browser's whole look: Safari's, Firefox and Chrome's, or Arc and Zen's.
#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    Safari,
    Classic,
    Arc,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Layout {
    /// Safari's usual look: a tab bar under the toolbar.
    Bar,
    /// Tabs in a sidebar.
    Side,
}

/// What the command field can do with a row.
#[derive(Clone)]
enum Act {
    Go(String),
    Tab(u64),
    /// One of the browser's own pages (as `page_name` numbers them).
    Page(u8),
}

/// What Ctrl+Shift+T brings back, newest last: a tab (its address), one of the browser's own pages,
/// or a whole window (its tabs' addresses). One list for every window.
#[derive(Clone)]
pub enum Closed {
    Tab(String),
    Page(u8),
    Window(Vec<String>),
}

thread_local! {
    static CLOSED: std::cell::RefCell<Vec<Closed>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn closed_push(c: Closed) {
    CLOSED.with(|l| {
        let mut l = l.borrow_mut();
        if let Closed::Tab(u) = &c {
            l.retain(|x| !matches!(x, Closed::Tab(v) if v == u));
        }
        l.push(c);
        if l.len() > 40 {
            l.remove(0);
        }
    });
}

pub fn closed_pop() -> Option<Closed> {
    CLOSED.with(|l| l.borrow_mut().pop())
}

pub fn closed_any() -> bool {
    CLOSED.with(|l| !l.borrow().is_empty())
}

/// The browser's own pages, by number: Settings, Passwords, Downloads, History.
pub fn page_name(kind: u8) -> (&'static str, &'static str) {
    match kind {
        1 => ("Passwords", "hyprshell://passwords"),
        2 => ("Downloads", "hyprshell://downloads"),
        3 => ("History", "hyprshell://history"),
        _ => ("Settings", "hyprshell://settings"),
    }
}

/// An address for one of the browser's own pages, as typed: "about:settings", "browser://history",
/// "chrome://passwords" and the like. Also the number of the page.
pub fn internal_page(q: &str) -> Option<u8> {
    let q = q.trim().to_ascii_lowercase();
    let rest = ["about:", "browser://", "hyprshell://", "chrome://", "edge://", "brave://", "vivaldi://"].iter().find_map(|p| q.strip_prefix(p))?;
    match rest.trim_end_matches('/') {
        "settings" | "preferences" | "prefs" => Some(0),
        "passwords" | "password-manager" | "logins" => Some(1),
        "downloads" => Some(2),
        "history" => Some(3),
        _ => None,
    }
}

/// Every how many logical pixels one falls on a whole screen pixel: 3 at a scale of 1⅔ (five screen
/// pixels), 4 at 1¼, 1 at a whole scale. (Wayland's scales are 120ths.)
fn grid(scale: f32) -> u32 {
    let n = (scale * 120.0).round() as u32;
    let (mut a, mut b) = (n.max(1), 120u32);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let q = 120 / a;
    if q > 8 { 1 } else { q }
}

/// The part of `b` that begins and ends on whole screen pixels. A page's picture shown under the
/// window has to: placed between pixels it is resampled, and all its text goes soft and uneven.
fn on_pixels(b: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let q = grid(scale) as f32;
    let up = |v: f32| ((v - 0.01) / q).ceil() * q;
    let down = |v: f32| ((v + 0.01) / q).floor() * q;
    let (x, y) = (up(f32::from(b.origin.x)), up(f32::from(b.origin.y)));
    let (r, bt) = (down(f32::from(b.origin.x + b.size.width)), down(f32::from(b.origin.y + b.size.height)));
    Bounds { origin: gpui::point(px(x), px(y)), size: gpui::size(px((r - x).max(0.0)), px((bt - y).max(0.0))) }
}

#[cfg(test)]
mod pixel_tests {
    use super::*;
    #[test]
    fn pages_start_and_end_on_screen_pixels() {
        assert_eq!((grid(1.0), grid(1.5), grid(1.25), grid(5.0 / 3.0), grid(2.0)), (1, 2, 4, 3, 1));
        let b = on_pixels(Bounds { origin: gpui::point(px(0.0), px(85.0)), size: gpui::size(px(1728.0), px(995.0)) }, 5.0 / 3.0);
        assert_eq!((f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)), (87.0, 1728.0, 993.0));
    }
}

/// A pinch: the page's picture is scaled as the fingers move, and the page itself laid out at the new
/// size once, when they lift (laying it out at every movement lags far behind them).
#[derive(Clone, Copy)]
struct Pinch {
    tab: u64,
    /// The zoom it began at, and how much the picture is scaled from there.
    base: f64,
    scale: f64,
    /// Between the fingers, in the page's place.
    at: (f32, f32),
    /// Let go: Some(true) once the page has the new zoom, so its next picture replaces the scaled one.
    done: Option<bool>,
    serial: u64,
}

#[derive(Clone)]
struct Sugg {
    label: String,
    sub: String,
    act: Act,
}

/// A `<select>` waiting for a choice.
struct SelectState {
    id: u64,
    items: Vec<SelectItem>,
    x: f32,
    y: f32,
    w: f32,
}

/// An alert, confirm or prompt waiting for an answer.
struct DialogState {
    id: u64,
    kind: u8,
    message: String,
}

struct Tab {
    /// A page the browser draws itself (Settings, a PDF), with no web view behind it.
    internal: bool,
    /// An internal page that is a PDF.
    pdf: bool,
    /// Which of the browser's own pages this is: 1 Passwords, 2 Downloads (0 neither).
    page: u8,
    /// Making sound; and silenced by hand.
    audio: bool,
    muted: bool,
    /// A private tab: nothing of it is kept (no history, no saved session, cookies gone with it).
    private: bool,
    id: u64,
    pinned: bool,
    /// Last brought forward (or left): a tab out of sight long enough is put to sleep.
    seen: std::time::Instant,
    /// The group it is in.
    group: Option<u32>,
    crashed: bool,
    /// Not started yet (restored from last time): nothing runs until it is first shown.
    lazy: bool,
    image_uri: Option<String>,
    selection: bool,
    title: String,
    uri: String,
    loading: bool,
    progress: f64,
    back: bool,
    fwd: bool,
    image: Option<(Arc<RenderImage>, u32, u32)>,
    link: Option<String>,
    editable: bool,
    zoom: f64,
    /// The size last told to the page: (width, height, scale × 100).
    sent: Rc<Cell<(i32, i32, i32)>>,
    /// What the blocker stopped on the page since it was loaded (addresses).
    blocked: Vec<String>,
}

/// A tab being dragged to a new place.
struct TabDrag {
    id: u64,
    moved: bool,
    start: gpui::Point<Pixels>,
    /// Where the pointer is now.
    cur: gpui::Point<Pixels>,
    /// The place the tab has in the row (moving as it passes others), and where in it it was taken.
    slot: Bounds<Pixels>,
    grab: gpui::Point<Pixels>,
    /// Along the row (a tab bar) or down it (the sidebar).
    across: bool,
    /// Pulled out of the row: let go, it goes to another window or one of its own.
    detached: bool,
    /// Drawn over every window while out of the row (a layer surface), and how to put a place in
    /// this window on its screen: what to add, and the screen's corner. Asked once (Some(None):
    /// asked, there is no knowing).
    card: Option<AnyWindowHandle>,
    /// The window it would go into if let go now (shown a mark there), and when that was last asked.
    hint_to: Option<gpui::WeakEntity<Browser>>,
    hint_asked: std::time::Instant,
    screen: Option<Option<((f64, f64), (f64, f64))>>,
}

struct Browser {
    theme: Theme,
    theme_stamp: Option<std::time::SystemTime>,
    /// accent_changes() when the theme was last read.
    accent_seen: u64,
    springs: Springs,
    hovered: Option<String>,
    engine: Engine,
    tabs: Vec<Tab>,
    current: u64,
    /// This window's number (see windows.rs), whether it is the first one, and whether it was in front.
    wid: u64,
    primary: bool,
    /// A tab's video in picture-in-picture: the tab, its window, the window's view.
    pip: Option<(u64, gpui::AnyWindowHandle, gpui::WeakEntity<pip::PipView>)>,
    /// Where its video is on the page.
    pip_at: engine::PipAt,
    was_active: bool,
    /// When this window last read what all windows share.
    synced_at: u64,
    /// Tabs closed, newest last: address, title, when.
    closed: Vec<(String, String, u64)>,
    /// The overview of every tab, with its search.
    ov_open: bool,
    /// Tab groups; closed ones kept to reopen; the one being named; a group's menu.
    groups: Vec<groups::Group>,
    saved_groups: Vec<groups::SavedGroup>,
    g_input: Entity<TextInput>,
    g_editing: Option<u32>,
    want_g_focus: bool,
    gmenu: Option<(u32, gpui::Point<Pixels>)>,
    ov_search: Entity<TextInput>,
    want_ov_focus: bool,
    address: Entity<TextInput>,
    editing: bool,
    sel: usize,
    layout: Layout,
    pub style: Style,
    history: Vec<(String, String, u64)>,
    history_open: bool,
    h_search: Entity<TextInput>,
    menu: Option<(u64, gpui::Point<Pixels>)>,
    page_menu: Option<gpui::Point<Pixels>>,
    select: Option<SelectState>,
    dialog: Option<DialogState>,
    dialog_input: Entity<TextInput>,
    gear: bool,
    focus: FocusHandle,
    page_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The tab whose frames go to the window as they are (shown under its drawing, nothing copied),
    /// and whether one is there now (the window leaves the page's place clear for it then).
    ul_tab: Option<u64>,
    /// Two fingers pinching the page (or just let go).
    pinch: Option<Pinch>,
    ul_live: bool,
    /// A tab from another window dragged over this one: where the pointer is (where it would go).
    drop_hint: Option<gpui::Point<Pixels>>,
    /// Where it would go (found as the tabs are painted): the tabs from there on make room for it.
    drop_at: Rc<Cell<Option<usize>>>,
    /// The address field's rows, kept while what they come from is the same (asked every frame).
    sugg_memo: RefCell<Option<(u64, Vec<Sugg>)>>,
    /// The address field's text finished from a site used often.
    completion: Option<complete::Completion>,
    /// Where the address field is in the window: the suggestions drop from it.
    addr_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Where the downloads button is, for its panel to open under it.
    dl_btn: Rc<Cell<Bounds<Pixels>>>,
    /// The sidebar's width when open: narrower in a narrow window (a small tile), so the page keeps room.
    side_full: f32,
    /// The last right-click on a misspelled word: its tab and WebKit's suggestions.
    spell: Option<(u64, Vec<String>)>,
    rail_small: bool,
    toast: Option<String>,
    win: gpui::AnyWindowHandle,
    pressed: u32,
    clicks: (u32, std::time::Instant),
    want_page: bool,
    want_dialog: bool,
    media_said: bool,
    /// Find in page: open, the box, how many places, and whether the page is full screen.
    finding: bool,
    /// The tab find in page belongs to: it shows only there.
    find_tab: u64,
    /// The search engine picker, open under the address field.
    eng_menu: bool,
    /// Tabs just closed, drawn where they were while they shrink away: place in the bar, id, title, width.
    ghosts: Vec<(usize, u64, String, f32)>,
    find_input: Entity<TextInput>,
    found: Option<u32>,
    fullscreen: bool,
    /// A page asking to use something: (tab, what).
    permission: Option<(u64, String)>,
    /// What each tab plays (media.js), the one the desktop's media controls are for, and their player.
    media: HashMap<u64, mpris::Now>,
    media_tab: Option<u64>,
    mpris: mpris::Mpris,
    /// Pages' notifications on the desktop: the desktop's id → (the engine's key, the tab); and the last
    /// shown for each site and tag, which a new one with that tag replaces.
    desktop: notify::Desktop,
    notes: HashMap<u32, (u64, u64)>,
    note_tags: HashMap<(String, String), u32>,
    /// Settings: what is chosen, whether the page is showing, and its text boxes.
    prefs: prefs::Prefs,
    settings_open: bool,
    /// Settings' page: 0 General, 1 Privacy & data. What sites keep here, once asked for.
    pub s_page: u8,
    /// Settings' search: the box, what is in it (lower case), rows matched since the last section, sections shown.
    s_search: Entity<TextInput>,
    s_q: String,
    s_hits: Cell<usize>,
    s_shown: Cell<usize>,
    want_s_focus: bool,
    /// The Settings drop-down that is open.
    pub s_drop: Option<String>,
    /// Where each Settings drop-down's button is in the window, and the window's height: its list goes
    /// right under the button (over it only if there is no room below or above).
    pub dd_bounds: Rc<std::cell::RefCell<HashMap<String, Bounds<Pixels>>>>,
    pub win_h: f32,
    /// Scrolling with momentum: which view, where the pointer is, the touchpad's last speed (pixels a
    /// frame), what a mouse wheel's notches still have to travel, and whether the frames are running.
    scroll: Scroll,
    pub site_data: Option<Vec<(String, String, u64)>>,
    /// When a menu's backdrop last closed one: the click that follows must not open it again.
    pub(crate) scrim_closed: std::time::Instant,
    want_find: bool,
    want_open_palette: bool,
    want_history_focus: bool,
    /// The site-info popover: open, the page's certificate (issuer, expiry, faulty, has one), its cookie count.
    site_open: bool,
    blocker_note: String,
    blocker_asked_reload: bool,
    /// Started with --inspect: open the inspector once the page showing has loaded.
    inspect_when_loaded: bool,
    dying: Vec<(Arc<RenderImage>, std::time::Instant)>,
    /// The inspector, docked under the page: its own view, not a tab.
    dock: Option<Dock>,
    /// The inspector drawn here (dt.rs), when that is the one in use.
    dt: Option<dt::Dt>,
    dock_h: f32,
    dock_w: f32,
    dock_focus: bool,
    dock_drag: bool,
    keymap: keys::Keymap,
    /// Settings is waiting for the next key press, to give it to this action.
    capture: Option<&'static str>,
    /// Tabs opened behind the one in view (Ctrl+click), in order: the next goes after them. Forgotten
    /// when another tab is picked.
    behind: Vec<u64>,
    downloads: Vec<downloads::Dl>,
    dl_open: bool,
    dlp_open: bool,
    dl_search: Entity<TextInput>,
    bookmarks: bookmarks::Bookmarks,
    /// A bookmark's right-click menu: which, and where.
    bk_menu: Option<(String, gpui::Point<Pixels>)>,
    /// The bookmarks bar's own menu (a right click on it, not on a bookmark).
    bar_menu: Option<gpui::Point<Pixels>>,
    /// The tab strip's menu (a right click between the tabs, or under them in the sidebar).
    strip_menu: Option<gpui::Point<Pixels>>,
    /// The menus' coming and going: as last drawn, since when open, one fading out (as it was, from
    /// when), how far in this frame; drawn on a layer over the screen (its window, whether the
    /// compositor has layers, where this window is on the screen and for which menu).
    menu_last: MenuState,
    menu_open_at: std::time::Instant,
    menu_fade: Option<(MenuState, std::time::Instant)>,
    menu_v: f32,
    pub(crate) menu_host: Option<gpui::AnyWindowHandle>,
    pub(crate) menu_host_opening: bool,
    pub(crate) layer_menus: Option<bool>,
    pub(crate) menu_origin: Option<(f32, f32)>,
    menu_origin_for: MenuState,
    pub(crate) win_w: f32,
    menu_was_active: bool,
    /// The toolbar's right-click menu (Customize toolbar…), and customizing it.
    tb_menu: Option<gpui::Point<Pixels>>,
    /// Tabs selected together (Ctrl or Shift and a click); empty, or two or more.
    pub(crate) picked: Vec<u64>,
    /// A private window: every tab in it is private, nothing of it is kept, and it looks it.
    pub(crate) private_win: bool,
    /// When free memory was last looked at, for putting tabs to sleep sooner.
    pub(crate) pressure_at: Option<std::time::Instant>,
    /// Translating: each tab's languages and how far it has got; the panel; a language list open
    /// in it (true: the one to translate into); language packs being fetched.
    pub(crate) tr: HashMap<u64, translate_ui::TrTab>,
    pub(crate) tr_open: bool,
    pub(crate) tr_pick: Option<bool>,
    pub(crate) tr_dl: Option<translate_ui::TrDl>,
    pub(crate) customizing: bool,
    pdfs: HashMap<u64, pdf::PdfView>,
    pw_until: Option<std::time::Instant>,
    pw_pop: Option<passwords_ui::PwPop>,
    pw_gate: Option<passwords_ui::GateUi>,
    pw_open: bool,
    pw_items: Vec<passwords::Login>,
    pw_reveal: std::collections::HashSet<(String, String)>,
    pw_search: Entity<TextInput>,
    pw_edit: Option<passwords_ui::PwEdit>,
    pw_filter: u8,
    pw_never: std::collections::HashSet<String>,
    /// Settings → Import, once it has been shown.
    imp: Option<import_ui::ImportState>,
    pw_last: Option<(std::time::Instant, String, String, String)>,
    want_pw_focus: bool,
    tab_bounds: Rc<std::cell::RefCell<HashMap<u64, gpui::Bounds<Pixels>>>>,
    tab_drag: Option<TabDrag>,
    tab_drag_ended: std::time::Instant,
    want_pdf_focus: bool,
    bm_pop: Option<bookmarks_ui::BmPop>,
    bm_edit: Option<bookmarks_ui::BmEdit>,
    bm_form: Option<bookmarks_ui::BmForm>,
    bm_open: bool,
    bm_search: Entity<TextInput>,
    bm_new_folder: Entity<TextInput>,
    bm_creating: bool,
    bm_renaming: Option<String>,
    bm_folder: Option<String>,
    want_bm_focus: bool,
    /// Site icons by host (None: looked for on disk and not there).
    icons: std::collections::HashMap<String, Option<Arc<RenderImage>>>,
    /// The tab bar's sideways scroll (many tabs), and the tab it last brought into view.
    tabs_scroll: gpui::ScrollHandle,
    tabs_scroll_for: u64,
    site_cert: Option<(String, String, bool, bool)>,
    site_cookies: Option<u32>,
    sites: sites::Sites,
    s_home: Entity<TextInput>,
    /// Settings > Appearance: the accent colour as #rrggbb.
    s_accent: Entity<TextInput>,
    s_dir: Entity<TextInput>,
    s_custom: Entity<TextInput>,
    /// Settings, Blocking: a list's address to add, and a rule of your own.
    s_list: Entity<TextInput>,
    s_rule: Entity<TextInput>,
    /// The blocker's panel, under its shield in the address field; whether a switch in it was changed
    /// (then it offers to reload).
    shield_open: bool,
    shield_changed: bool,
    /// The pointer's shape the page in front asks for, by tab.
    page_cursor: HashMap<u64, CursorStyle>,
    shield_btn: Rc<Cell<Bounds<Pixels>>>,
}

/// Opacity for a thing that is arriving: fully there a little before it has finished moving.
fn quick(v: f32) -> f32 {
    (v * 3.0).clamp(0.0, 1.0)
}

fn mods(m: &gpui::Modifiers) -> u32 {
    let mut b = Modifiers::empty();
    if m.shift { b |= Modifiers::KEYBOARD_SHIFT }
    if m.control { b |= Modifiers::KEYBOARD_CONTROL }
    if m.alt { b |= Modifiers::KEYBOARD_ALT }
    if m.platform { b |= Modifiers::KEYBOARD_META }
    b.bits()
}

fn icon_dir() -> std::path::PathBuf {
    let home = crate::home_var().unwrap_or_default();
    std::path::Path::new(&home).join(".cache/hyprshell-browser-wpe/icons")
}

/// Red and blue exchanged: GPUI takes pictures with blue first, a PNG file has red first.
fn swap_rb(img: &mut image::RgbaImage) {
    for px in img.pixels_mut() {
        px.0.swap(0, 2);
    }
}

/// A site's icon kept on disk, ready to draw (None when there is none).
fn site_icon_image(host: &str) -> Option<Arc<RenderImage>> {
    if host.is_empty() {
        return None;
    }
    let path = icon_dir().join(format!("{}.v2.png", icon_file(host)));
    image::open(path).ok().map(|i| {
        let mut img = i.to_rgba8();
        swap_rb(&mut img);
        Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(image::Frame::new(img), 1)))
    })
}

fn icon_file(host: &str) -> String {
    host.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect()
}

pub fn config_dir() -> std::path::PathBuf {
    let home = crate::home_var().unwrap_or_default();
    std::path::Path::new(&home).join(".config/hyprshell-browser-wpe")
}

/// ("side" or "top", whether the sidebar is folded to icons).
fn load_settings() -> (String, bool) {
    let v: Option<serde_json::Value> = std::fs::read_to_string(config_dir().join("settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
    let v = v.unwrap_or_default();
    (v["layout"].as_str().unwrap_or("bar").to_string(), v["folded"].as_bool().unwrap_or(false))
}

fn load_style() -> Style {
    let v: Option<serde_json::Value> = std::fs::read_to_string(config_dir().join("settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
    match v.unwrap_or_default()["style"].as_str() {
        Some("classic") => Style::Classic,
        Some("arc") => Style::Arc,
        _ => Style::Safari,
    }
}

fn save_settings(layout: Layout, folded: bool, style: Style) {
    let _ = std::fs::create_dir_all(config_dir());
    let style = match style {
        Style::Safari => "safari",
        Style::Classic => "classic",
        Style::Arc => "arc",
    };
    crate::writer::write(config_dir().join("settings.json"), serde_json::json!({ "layout": if layout == Layout::Side { "side" } else { "bar" }, "folded": folded, "style": style }).to_string());
}

/// (address, title, when it was last visited: seconds since 1970, 0 if not known)
fn load_history() -> Vec<(String, String, u64)> {
    let v: Option<serde_json::Value> = std::fs::read_to_string(config_dir().join("history.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
    v.and_then(|v| v.as_array().map(|a| a.iter().filter_map(|e| Some((e[0].as_str()?.to_string(), e[1].as_str().unwrap_or("").to_string(), e[2].as_u64().unwrap_or(0)))).collect())).unwrap_or_default()
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn save_history(h: &[(String, String, u64)]) {
    complete::keep_only(h);
    writer::write(config_dir().join("history.json"), serde_json::to_string(h).unwrap_or_default());
}

static GPU_AT_START: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();

/// Drawing and video decoding by the graphics card, as they were when the browser started.
pub fn gpu_at_start() -> (bool, bool) {
    GPU_AT_START.get().copied().unwrap_or((true, true))
}

thread_local! {
    /// The accent chosen in Settings (None: the shell's), and a count of its changes, so every
    /// window takes it up.
    static OWN_ACCENT: Cell<(Option<u32>, bool, u64)> = const { Cell::new((None, false, 0)) };
}

fn set_own_accent(p: &prefs::Prefs) {
    let want = p.accent_own.then_some(p.accent);
    OWN_ACCENT.with(|a| {
        let (cur, neutral, n) = a.get();
        if cur != want || neutral != p.neutral {
            a.set((want, p.neutral, n + 1));
        }
    });
}

fn accent_changes() -> u64 {
    OWN_ACCENT.with(|a| a.get().2)
}

/// The shell-neutral look is on (no accent, no bead).
pub fn neutral() -> bool {
    OWN_ACCENT.with(|a| a.get().1)
}

/// The shell's colours, with the accent of the browser's own when one is chosen.
fn load_theme() -> Theme {
    let mut t = Theme::load();
    if neutral() {
        // Greys only: what is picked or on is the ink's colour, a step back from it.
        let dark = 0.299 * t.ground.r + 0.587 * t.ground.g + 0.114 * t.ground.b < 0.5;
        t.accent = if dark { gpui::rgb(0xe4e4e4) } else { gpui::rgb(0x3b3b3b) };
        t.on_accent = if dark { gpui::rgb(0x1a1a1a) } else { gpui::rgb(0xffffff) };
    } else if let Some(c) = OWN_ACCENT.with(|a| a.get().0) {
        t.accent = gpui::rgb(c);
        // Writing on it: dark on a light colour, white on a deep one.
        let l = 0.299 * t.accent.r + 0.587 * t.accent.g + 0.114 * t.accent.b;
        t.on_accent = if l > 0.62 { gpui::rgb(0x1c1b1a) } else { gpui::rgb(0xffffff) };
    }
    t
}

/// The user's first name, for the start page's greeting (the passwd entry's full name; nothing if
/// there is none).
fn first_name() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|p| p.lines().find(|l| l.split(':').next() == Some(user.as_str())).map(|l| l.split(':').nth(4).unwrap_or("").to_string()))
        .and_then(|g| g.split(',').next().and_then(|n| n.split_whitespace().next()).map(str::to_string))
        .unwrap_or_default()
}

/// The start page's picture: the one chosen, else the shell's wallpaper (or the last photo it had),
/// made small once (kept in the cache) and given as a data address.
fn start_picture(chosen: &str) -> Option<String> {
    thread_local! {
        static LAST: std::cell::RefCell<Option<(String, std::time::SystemTime, String)>> = const { std::cell::RefCell::new(None) };
    }
    let path = if !chosen.trim().is_empty() {
        chosen.trim().to_string()
    } else {
        let home = crate::home_var().unwrap_or_default();
        let v: serde_json::Value = std::fs::read_to_string(format!("{home}/.config/hyprshell/theme.json")).ok().and_then(|s| serde_json::from_str(&s).ok())?;
        ["wallpaper", "wallpaperLast"].iter().filter_map(|k| v[*k].as_str()).find(|p| !p.is_empty() && std::path::Path::new(p).is_file())?.to_string()
    };
    let when = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
    if let Some(hit) = LAST.with(|l| l.borrow().as_ref().filter(|(p, w, _)| *p == path && *w == when).map(|(_, _, d)| d.clone())) {
        return Some(hit);
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&path, when).hash(&mut h);
    let home = crate::home_var().unwrap_or_default();
    let dir = std::path::Path::new(&home).join(".cache/hyprshell-browser-wpe");
    let small = dir.join(format!("start-{:016x}.jpg", h.finish()));
    if !small.is_file() {
        let img = image::open(&path).ok()?.thumbnail(2560, 1600).to_rgb8();
        let _ = std::fs::create_dir_all(&dir);
        let mut out = std::io::BufWriter::new(std::fs::File::create(&small).ok()?);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 84).encode_image(&img).ok()?;
    }
    let data = format!("data:image/jpeg;base64,{}", base64(&std::fs::read(&small).ok()?));
    LAST.with(|l| *l.borrow_mut() = Some((path, when, data.clone())));
    Some(data)
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    out
}

/// The home folder. In tests, a throwaway one of the test run's own: a test that saves (bookmarks,
/// settings…) must never write over the user's files, as one did.
pub fn home_var() -> Result<String, std::env::VarError> {
    #[cfg(test)]
    {
        static DIR: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        return Ok(DIR
            .get_or_init(|| {
                let d = std::env::temp_dir().join(format!("hyprshell-browser-test-{}", std::process::id()));
                let _ = std::fs::create_dir_all(&d);
                d.to_string_lossy().to_string()
            })
            .clone());
    }
    #[allow(unreachable_code)]
    std::env::var("HOME")
}

fn session_path() -> std::path::PathBuf {
    let home = crate::home_var().unwrap_or_default();
    std::path::Path::new(&home).join(".local/share/hyprshell-browser-wpe/session.json")
}

impl Browser {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Browser {
        set_own_accent(&prefs::Prefs::load());
        let theme = load_theme();
        let address = cx.new(|cx| TextInput::new(cx, "Search or enter an address", theme.ink, theme.ink3, theme.accent, 15.0));
        let dialog_input = cx.new(|cx| TextInput::new(cx, "", theme.ink, theme.ink3, theme.accent, 14.0));
        let h_search = cx.new(|cx| TextInput::new(cx, "Search history", theme.ink, theme.ink3, theme.accent, 13.0));
        let s_search = cx.new(|cx| TextInput::new(cx, "Search settings", theme.ink, theme.ink3, theme.accent, 13.0));
        let g_input = cx.new(|cx| TextInput::new(cx, "Name this group", theme.ink, theme.ink3, theme.accent, 12.5));
        let ov_search = cx.new(|cx| TextInput::new(cx, "Search tabs", theme.ink, theme.ink3, theme.accent, 13.0));
        let find_input = cx.new(|cx| TextInput::new(cx, "Find in page", theme.ink, theme.ink3, theme.accent, 13.0));
        writer::flush();
        let prefs = prefs::Prefs::load();
        let (media_tx, mut media_rx) = futures::channel::mpsc::unbounded::<mpris::Ask>();
        let (desktop, mut note_rx) = notify::Desktop::start();
        web::set_search(&prefs.search_template());
        engine::set_downloads_dir(&prefs.downloads_dir());
        let mk = |cx: &mut Context<Self>, hint: &str| cx.new(|cx| TextInput::new(cx, hint, theme.ink, theme.ink3, theme.accent, 13.0));
        let (s_home, s_dir, s_custom) = (mk(cx, "https://example.com"), mk(cx, "~/Downloads"), mk(cx, "https://example.com/?q=%s"));
        let bm_search = mk(cx, "Search bookmarks");
        let (s_list, s_rule) = (mk(cx, "https://example.com/filters.txt"), mk(cx, "example.com##.ad-box"));
        let pw_search = mk(cx, "Search passwords");
        let dl_search = mk(cx, "Search downloads");
        let bm_new_folder = mk(cx, "Folder name");
        let engine = windows::engine(cx);
        let me = Browser {
            prefs,
            settings_open: false,
            s_page: 0,
            s_search,
            s_q: String::new(),
            s_hits: Cell::new(0),
            s_shown: Cell::new(0),
            want_s_focus: false,
            s_drop: None,
            dd_bounds: Rc::new(std::cell::RefCell::new(HashMap::new())),
            win_h: 800.0,
            scroll: Scroll::default(),
            site_data: None,
            scrim_closed: std::time::Instant::now() - Duration::from_secs(5),
            want_find: false,
            want_open_palette: false,
            want_history_focus: false,
            site_open: false,
            blocker_note: String::new(),
            blocker_asked_reload: false,
            inspect_when_loaded: std::env::args().any(|a| a == "--inspect"),
            dying: vec![],
            dock: None,
            dt: None,
            dock_h: 320.0,
            dock_w: 560.0,
            dock_focus: false,
            dock_drag: false,
            keymap: keys::Keymap::load(),
            capture: None,
            behind: vec![],
            downloads: downloads::load(),
            dl_open: false,
            dlp_open: false,
            dl_search,
            bookmarks: bookmarks::Bookmarks::load(),
            bk_menu: None,
            menu_last: MenuState::default(),
            menu_open_at: std::time::Instant::now(),
            menu_fade: None,
            menu_v: 1.0,
            menu_host: None,
            menu_host_opening: false,
            layer_menus: None,
            menu_origin: None,
            menu_origin_for: MenuState::default(),
            win_w: 0.0,
            menu_was_active: false,
            tb_menu: None,
            picked: vec![],
            private_win: false,
            pressure_at: None,
            tr: HashMap::new(),
            tr_open: false,
            tr_pick: None,
            tr_dl: None,
            customizing: false,
            bar_menu: None,
            strip_menu: None,
            pdfs: HashMap::new(),
            pw_until: None,
            pw_pop: None,
            pw_gate: None,
            pw_open: false,
            pw_items: vec![],
            pw_reveal: Default::default(),
            pw_search,
            pw_edit: None,
            pw_filter: 0,
            pw_never: passwords_ui::load_never(),
            imp: None,
            pw_last: None,
            want_pw_focus: false,
            tab_bounds: Rc::new(std::cell::RefCell::new(HashMap::new())),
            tab_drag: None,
            tab_drag_ended: std::time::Instant::now() - Duration::from_secs(5),
            want_pdf_focus: false,
            bm_pop: None,
            bm_edit: None,
            bm_form: None,
            bm_open: false,
            bm_search,
            bm_new_folder,
            bm_creating: false,
            bm_renaming: None,
            bm_folder: None,
            want_bm_focus: false,
            icons: std::collections::HashMap::new(),
            tabs_scroll: gpui::ScrollHandle::new(),
            tabs_scroll_for: 0,
            site_cert: None,
            site_cookies: None,
            sites: sites::Sites::load(),
            s_home,
            s_accent: cx.new(|cx| TextInput::new(cx, "#3d7eff", theme.ink, theme.ink3, theme.accent, 13.0)),
            s_dir,
            s_custom,
            s_list,
            s_rule,
            shield_open: false,
            shield_changed: false,
            page_cursor: HashMap::new(),
            shield_btn: Rc::new(Cell::new(Bounds::default())),
            theme,
            theme_stamp: theme::modified(),
            accent_seen: accent_changes(),
            springs: Springs::new(),
            hovered: None,
            engine: engine.clone(),
            tabs: vec![],
            current: 0,
            wid: windows::next_win_id(),
            primary: false,
            pip: None,
            pip_at: engine::PipAt::default(),
            was_active: false,
            synced_at: now_secs(),
            closed: vec![],
            ov_open: false,
            groups: vec![],
            saved_groups: groups::load_saved(),
            g_input,
            g_editing: None,
            want_g_focus: false,
            gmenu: None,
            ov_search,
            want_ov_focus: false,
            address,
            editing: false,
            sel: 0,
            layout: if load_style() == Style::Arc || load_settings().0 == "side" { Layout::Side } else { Layout::Bar },
            style: load_style(),
            history: load_history(),
            history_open: false,
            h_search,
            menu: None,
            page_menu: None,
            select: None,
            dialog: None,
            dialog_input,
            gear: false,
            focus: cx.focus_handle(),
            page_bounds: Rc::new(Cell::new(Bounds::default())),
            ul_tab: None,
            pinch: None,
            ul_live: false,
            drop_hint: None,
            drop_at: Rc::new(Cell::new(None)),
            sugg_memo: RefCell::new(None),
            completion: None,
            addr_bounds: Rc::new(Cell::new(Bounds::default())),
            dl_btn: Rc::new(Cell::new(Bounds::default())),
            side_full: SIDE_W,
            spell: None,
            rail_small: load_settings().1,
            toast: None,
            win: window.window_handle(),
            pressed: 0,
            clicks: (0, std::time::Instant::now()),
            want_page: false,
            want_dialog: false,
            media_said: false,
            finding: false,
            find_tab: 0,
            eng_menu: false,
            ghosts: vec![],
            find_input,
            found: None,
            fullscreen: false,
            permission: None,
            media: HashMap::new(),
            media_tab: None,
            mpris: mpris::Mpris::new(media_tx),
            desktop,
            notes: HashMap::new(),
            note_tags: HashMap::new(),
        };
        // The desktop, about pages' notifications: clicked, or put away.
        cx.spawn(async move |this, cx| {
            while let Some(said) = note_rx.next().await {
                if this.update(cx, |b: &mut Browser, cx| b.note_said(said, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // The media keys and the shell's controls, asking.
        cx.spawn(async move |this, cx| {
            while let Some(ask) = media_rx.next().await {
                if this.update(cx, |b: &mut Browser, cx| b.media_ask(ask, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(1000)).await;
            let ok = this.update(cx, |b: &mut Browser, cx| {
                b.media_tick();
                b.sleep_tick(cx);
                // Passwords lock again when their five minutes are up: off the screen and out of memory,
                // not only the next time something is drawn.
                if b.pw_until.is_some_and(|t| t <= std::time::Instant::now()) {
                    b.pw_until = None;
                    b.pw_items.clear();
                    cx.notify();
                }
                if let Some((id, _, _)) = b.pip {
                    b.engine.send(Cmd::PipRect(id));
                }
                let s = theme::modified();
                if s != b.theme_stamp || accent_changes() != b.accent_seen {
                    b.theme_stamp = s;
                    b.reload_theme(cx);
                }
            });
            if ok.is_err() {
                break;
            }
        })
        .detach();
        me
    }

    /// The Web Inspector in the shell's colours: its own variables, set from the palette.
    fn inspector_css(&self) -> String {
        let c = |r: gpui::Rgba| format!("rgba({},{},{},{:.3})", (r.r * 255.0).round() as u8, (r.g * 255.0).round() as u8, (r.b * 255.0).round() as u8, r.a);
        let t = &self.theme;
        let mut css = format!(
            ":root:root{{--hs-ground:{g};--hs-dialog:{dl};--hs-ink:{ink};--hs-ink2:{ink2};--hs-ink3:{ink3};--hs-accent:{ac};--hs-on:{on};--hs-hover:{hv};--hs-sel:{sl};--hs-rule:{ru};--hs-edge:{ed};}}",
            g = c(t.ground), dl = c(t.dialog), ink = c(t.ink), ink2 = c(t.ink2), ink3 = c(t.ink3), ac = c(t.accent), on = c(t.on_accent), hv = c(t.hover), sl = c(t.sel), ru = c(t.rule), ed = c(t.edge)
        );
        // Surfaces, text, lines, selection, buttons and panels; the syntax colours stay WebKit's own,
        // which follow light or dark.
        css.push_str(":root:root{\
--background-color:var(--hs-ground)!important;--background-color-content:var(--hs-ground)!important;--background-color-intermediate:var(--hs-dialog)!important;\
--background-color-unfocused:var(--hs-ground)!important;--background-color-alternate:var(--hs-hover)!important;--background-color-selected:var(--hs-sel)!important;--background-color-pressed:var(--hs-hover)!important;\
--panel-background-color:var(--hs-dialog)!important;--panel-background-color-light:var(--hs-dialog)!important;\
--text-color:var(--hs-ink)!important;--text-color-active:var(--hs-ink)!important;--text-color-secondary:var(--hs-ink3)!important;--text-color-tertiary:color-mix(in srgb,var(--hs-ink3) 70%,transparent)!important;--text-color-quaternary:var(--hs-rule)!important;\
--text-color-gray-dark:var(--hs-ink2)!important;--text-color-gray-medium:var(--hs-ink3)!important;--console-secondary-text-color:var(--hs-ink3)!important;\
--separator-color:var(--hs-rule)!important;--border-color:var(--hs-edge)!important;--border-color-secondary:var(--hs-rule)!important;\
--selected-background-color:var(--hs-accent)!important;--selected-foreground-color:var(--hs-on)!important;--selected-secondary-text-color:color-mix(in srgb,var(--hs-on) 75%,transparent)!important;\
--selected-background-color-active:var(--hs-accent)!important;--selected-background-color-hover:color-mix(in srgb,var(--hs-accent) 45%,transparent)!important;--selected-background-color-unfocused:var(--hs-sel)!important;\
--glyph-color:var(--hs-ink2)!important;--glyph-color-pressed:var(--hs-ink)!important;--glyph-color-disabled:var(--hs-ink3)!important;--glyph-color-active:var(--hs-accent)!important;--glyph-color-active-pressed:var(--hs-accent)!important;\
--button-background-color:var(--hs-hover)!important;--button-background-color-hover:var(--hs-sel)!important;--button-background-color-pressed:var(--hs-sel)!important;\
--link-text-color:var(--hs-accent)!important;--breakpoint-color:var(--hs-accent)!important;--gray-background-color:var(--hs-ink3)!important;\
--timeline-even-background-color:var(--hs-dialog)!important;\
}\
");
        // The shapes: a stylesheet of its own. BROWSER_INSPECTOR_CSS=file reads it from disk instead, to try changes without rebuilding.
        match std::env::var("BROWSER_INSPECTOR_CSS").ok().and_then(|p| std::fs::read_to_string(p).ok()) {
            Some(f) => css.push_str(&f),
            None => css.push_str(include_str!("inspector.css")),
        }
        css
    }

    /// The colours read again (the shell's changed, or the accent chosen here), given to the pages
    /// and the text boxes.
    /// A private window's look: its chrome tinted violet (as private windows are in other browsers),
    /// the accent kept.
    fn private_look(&mut self) {
        if !self.private_win {
            return;
        }
        let violet = rgb(if self.theme.dark { 0x6d4bd8 } else { 0x7a5ce6 });
        let k = if self.theme.dark { 0.20 } else { 0.12 };
        self.theme.ground = theme::mix(self.theme.ground, violet, k);
        self.theme.sheet = theme::mix(self.theme.sheet, violet, k);
        self.theme.dialog = theme::mix(self.theme.dialog, violet, k * 0.6);
    }

    fn reload_theme(&mut self, cx: &mut Context<Self>) {
        self.accent_seen = accent_changes();
        self.theme = load_theme();
        self.private_look();
        let a = self.theme.accent;
        for i in [&self.address, &self.dialog_input, &self.h_search, &self.s_search, &self.g_input, &self.ov_search, &self.find_input, &self.s_home, &self.s_dir, &self.s_custom, &self.s_accent] {
            i.update(cx, |i, cx| {
                i.accent = a;
                cx.notify();
            });
        }
        self.send_theme();
        cx.notify();
    }

    fn send_theme(&self) {
        self.engine.send(Cmd::InspectorCss(self.inspector_css()));
        let c = |r: gpui::Rgba| format!("#{:02x}{:02x}{:02x}", (r.r * 255.0) as u8, (r.g * 255.0) as u8, (r.b * 255.0) as u8);
        let t = &self.theme;
        self.engine.send(Cmd::Theme { ground: c(t.ground), ink: c(t.ink), ink3: c(t.ink3), accent: c(t.accent), dark: match self.prefs.page_theme { 1 => false, 2 => true, _ => (0.299 * t.ground.r + 0.587 * t.ground.g + 0.114 * t.ground.b) < 0.5 } });
    }

    /// Open find in page, or search again for what is in the box.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finding && self.find_tab != self.current {
            // It moves to this tab; the other one's matches stop being marked.
            self.engine.send(Cmd::Find { id: self.find_tab, text: String::new() });
            self.found = None;
        }
        if !self.find_here() {
            self.springs.snap("find_v", 0.0);
        }
        self.finding = true;
        self.find_tab = self.current;
        self.find_input.update(cx, |i, cx| i.select_everything(cx));
        window.focus(&self.find_input.read(cx).focus_handle.clone());
        cx.notify();
    }

    /// Find in page is open on the tab in view.
    fn find_here(&self) -> bool {
        self.finding && self.find_tab == self.current
    }

    fn close_find(&mut self, cx: &mut Context<Self>) {
        self.finding = false;
        self.found = None;
        self.engine.send(Cmd::Find { id: self.find_tab, text: String::new() });
        self.want_page = true;
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let init = windows::take_pending().unwrap_or(windows::Init::First);
        self.primary = matches!(init, windows::Init::First);
        self.engine.send(Cmd::Prefs(self.prefs.engine()));
        self.send_forms();
        // Tests: a drop, made up (HS_TEST_DROP="x,y,path|path…"; with BROWSER_DEBUG only).
        if let (Ok(spec), Ok(_)) = (std::env::var("HS_TEST_DROP"), std::env::var("BROWSER_DEBUG")) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(6)).await;
                let mut it = spec.splitn(3, ',');
                let x: f32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                let y: f32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                let paths: Vec<std::path::PathBuf> = it.next().unwrap_or("").split('|').map(std::path::PathBuf::from).collect();
                let _ = this.update(cx, |b: &mut Browser, cx| b.dropped(paths, gpui::point(px(x), px(y)), cx));
            })
            .detach();
        }
        // Tests: a pinch, made up (HS_TEST_PINCH="x,y,step,count"; with BROWSER_DEBUG only).
        if let (Ok(spec), Ok(_)) = (std::env::var("HS_TEST_PINCH"), std::env::var("BROWSER_DEBUG")) {
            let v: Vec<f32> = spec.split(',').filter_map(|v| v.parse().ok()).collect();
            if let [x, y, step, count] = v[..] {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(6)).await;
                    for i in 0..=count as u32 {
                        let last = i == count as u32;
                        if last {
                            // Held, to be looked at.
                            cx.background_executor().timer(Duration::from_secs(3)).await;
                        }
                        let _ = this.update(cx, |b: &mut Browser, cx| {
                            let e = ScrollWheelEvent {
                                position: gpui::point(px(x), px(y)),
                                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(if last { 0.0 } else { step }))),
                                modifiers: gpui::Modifiers { control: true, function: true, ..Default::default() },
                                touch_phase: if last { gpui::TouchPhase::Ended } else { gpui::TouchPhase::Moved },
                            };
                            b.scroll_zoom(&e, cx);
                        });
                        cx.background_executor().timer(Duration::from_millis(60)).await;
                    }
                })
                .detach();
            }
        }
        // Lists that fall due while the browser stays open are fetched then too.
        if self.primary {
            cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(3600)).await;
                let alive = this.update(cx, |b: &mut Browser, _cx| {
                    let p = &b.prefs;
                    if p.blocker && p.lists_auto && adblock::due(&adblock::chosen(&p.lists_off, &p.lists_on, &p.lists_custom)) {
                        b.start_blocker(false);
                    }
                });
                if alive.is_err() {
                    break;
                }
            })
            .detach();
        }
        // Privacy & data → "Start each session signed out": before any page loads.
        if self.prefs.fresh_start && self.primary {
            self.engine.send(Cmd::ClearData(0));
        }
        self.send_note_sites();
        if self.primary {
            self.start_blocker(false);
        }
        if std::env::var("BROWSER_SETTINGS").is_ok() {
            self.open_settings_tab(cx);
        }
        self.send_theme();
        let (h, d, c) = (self.prefs.homepage.clone(), self.prefs.downloads.clone(), self.prefs.search_custom.clone());
        self.s_home.update(cx, |i, cx| i.set_text(&h, cx));
        self.s_dir.update(cx, |i, cx| i.set_text(&d, cx));
        self.s_custom.update(cx, |i, cx| i.set_text(&c, cx));
        let hex = format!("#{:06x}", self.prefs.accent);
        self.s_accent.update(cx, |i, cx| i.set_text(&hex, cx));
        cx.subscribe(&self.s_accent, |b: &mut Browser, i, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::Enter) {
                let t = i.read(cx).text();
                let h = t.trim().trim_start_matches('#');
                let full = match h.len() {
                    3 => h.chars().flat_map(|c| [c, c]).collect::<String>(),
                    6 => h.to_string(),
                    _ => return,
                };
                if let Ok(c) = u32::from_str_radix(&full, 16) {
                    b.set_prefs(|p| p.accent = c, cx);
                }
            }
        })
        .detach();
        for (which, input) in [(0, self.s_home.clone()), (1, self.s_dir.clone()), (2, self.s_custom.clone())] {
            cx.subscribe(&input, move |b: &mut Browser, i, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let text = i.read(cx).text();
                    b.set_prefs(|p| match which { 0 => p.homepage = text.trim().to_string(), 1 => p.downloads = text, _ => p.search_custom = text.trim().to_string() }, cx);
                }
            })
            .detach();
        }
        cx.subscribe(&self.bm_search, |_b: &mut Browser, _i, _ev: &InputEvent, cx| cx.notify()).detach();
        cx.subscribe(&self.s_list, |b: &mut Browser, _i, ev: &InputEvent, cx| if let InputEvent::Enter = ev { b.add_custom_list(cx) }).detach();
        cx.subscribe(&self.s_rule, |b: &mut Browser, _i, ev: &InputEvent, cx| if let InputEvent::Enter = ev { b.add_my_filter(cx) }).detach();
        cx.subscribe(&self.s_search, |_b: &mut Browser, _i, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&self.g_input, |b: &mut Browser, _i, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                b.finish_rename(true, cx);
            }
        })
        .detach();
        cx.subscribe(&self.ov_search, |_b: &mut Browser, _i, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&self.h_search, |_b: &mut Browser, _i, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&self.find_input, |b: &mut Browser, _i, ev: &InputEvent, cx| match ev {
            InputEvent::Change => {
                let text = b.find_input.read(cx).text();
                b.engine.send(Cmd::Find { id: b.current, text });
                cx.notify();
            }
            InputEvent::Enter => {
                b.engine.send(Cmd::FindStep { id: b.current, forward: true });
            }
        })
        .detach();
        cx.subscribe(&self.dialog_input, |b: &mut Browser, _a, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                b.answer_dialog(true, cx);
            }
        })
        .detach();
        cx.subscribe(&self.address, |b: &mut Browser, _a, ev: &InputEvent, cx| match ev {
            InputEvent::Enter => b.pick(cx),
            InputEvent::Change => {
                b.sel = 0;
                b.finish_address(cx);
                // The first suggestion's site, looked up before Enter is pressed (it comes from history
                // and bookmarks: what is typed is not sent).
                if b.prefs.prefetch && !b.cur().is_some_and(|t| t.private) {
                    if let Some(Act::Go(u)) = b.suggestions(cx).into_iter().next().map(|s| s.act) {
                        if u.starts_with("http") {
                            let h = web::split_uri(&u).0;
                            b.engine.send(Cmd::PrefetchDns(h));
                        }
                    }
                }
                cx.notify();
            }
        })
        .detach();
        let first = match init {
            windows::Init::First => true,
            windows::Init::Restore(v) => {
                self.restore_window(&v, cx);
                false
            }
            windows::Init::Fresh(urls, private) => {
                if private {
                    self.private_win = true;
                    self.private_look();
                }
                if urls.is_empty() {
                    self.new_tab_in(None, private, cx);
                    self.want_open_palette = true;
                }
                for u in urls {
                    self.new_tab_in(Some(u), private, cx);
                }
                false
            }
            windows::Init::Adopt(tabs) => {
                // Private tabs taken out on their own make a private window.
                if !tabs.is_empty() && tabs.iter().all(|t| t.private) {
                    self.private_win = true;
                    self.private_look();
                }
                let pick = tabs.last().map(|t| t.id).unwrap_or(0);
                self.tabs.extend(tabs);
                self.select(pick, cx);
                self.save();
                false
            }
        };
        if !first {
            return;
        }
        // What was open (pins first), or one new tab.
        let saved: Option<serde_json::Value> = std::fs::read_to_string(session_path()).ok().and_then(|t| serde_json::from_str(&t).ok());
        let has_tabs = saved.as_ref().and_then(|v| v["tabs"].as_array()).is_some_and(|a| !a.is_empty());
        // Started to open something (a link from another app): that instead of the home page or an empty tab.
        let asked = start_ask().is_some_and(|a| !a.urls.is_empty());
        if let Ok(u) = std::env::var("BROWSER_START") {
            self.new_tab(Some(u), cx);
        } else if self.prefs.on_start == 1 && !self.prefs.homepage.trim().is_empty() {
            if !asked {
                let home = web::normalize(self.prefs.homepage.trim());
                self.new_tab(Some(home), cx);
            }
        } else if self.prefs.on_start == 2 || !has_tabs {
            if !asked {
                self.new_tab(None, cx);
            }
        } else if let Some(v) = saved {
            // The first window here; the others of last time in windows of their own.
            let wins: Vec<serde_json::Value> = v["windows"].as_array().cloned().unwrap_or_default();
            match wins.first() {
                Some(w0) => self.restore_window(w0, cx),
                None => self.restore_window(&v, cx),
            }
            for w in wins.into_iter().skip(1) {
                cx.defer(move |cx| windows::open(windows::Init::Restore(w), cx));
            }
        }
        // What it was started to open (a link from another app): tabs of their own, after the session's.
        if let Some(ask) = start_ask() {
            if !ask.urls.is_empty() {
                self.open_ask(ask, cx);
            }
        }
        // Later browsers hand theirs over here.
        if let Some(mut rx) = INBOX.lock().ok().and_then(|mut i| i.take()) {
            cx.spawn(async move |this, cx| {
                while let Some(ask) = rx.next().await {
                    if this.update(cx, |b: &mut Browser, cx| b.open_ask(ask, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    /// A window's tabs from last time: every tab listed, only the one you were on started.
    fn restore_window(&mut self, v: &serde_json::Value, cx: &mut Context<Self>) {
        let entries: Vec<(String, bool, String, Option<u32>)> = v["tabs"]
            .as_array()
            .map(|a| a.iter().filter_map(|u| if let Some(s) = u.as_str() { Some((s.to_string(), false, String::new(), None)) } else { Some((u["url"].as_str()?.to_string(), u["pinned"].as_bool().unwrap_or(false), u["title"].as_str().unwrap_or("").to_string(), u["group"].as_u64().map(|g| g as u32))) }).collect())
            .unwrap_or_default();
        if entries.is_empty() {
            self.new_tab(None, cx);
            return;
        }
        let current_url = v["current"].as_str().map(str::to_string);
        self.groups = groups::groups_from(&v["groups"]);
        for (u, pinned, title, group) in entries {
            self.lazy_tab(u, title, pinned);
            if let Some(t) = self.tabs.last_mut() {
                t.group = group.filter(|g| self.groups.iter().any(|x| x.id == *g));
            }
        }
        self.normalize_groups();
        let pick = self.tabs.iter().find(|t| Some(&t.uri) == current_url.as_ref()).or_else(|| self.tabs.last()).map(|t| t.id).unwrap_or(0);
        self.select(pick, cx);
    }

    /// Whether this tab (or docked inspector) is in this window.
    fn owns(&self, id: u64) -> bool {
        self.tabs.iter().any(|t| t.id == id) || self.dock.as_ref().is_some_and(|d| d.id == id)
    }

    /// What to call this window, among the others: the page it shows.
    fn window_name(&self) -> String {
        let t = self.tabs.iter().find(|t| t.id == self.current);
        let n = self.tabs.len();
        let title = t.map(|t| if t.title.is_empty() { web::split_uri(&t.uri).0 } else { t.title.clone() }).unwrap_or_default();
        let title: String = if title.chars().count() > 34 { format!("{}…", title.chars().take(33).collect::<String>()) } else { title };
        if n > 1 { format!("{title} (+{})", n - 1) } else { title }
    }

    /// This window comes to the front: the one that was there writes out what all windows share, and
    /// this one reads it (keeping what its own pages added to the history meanwhile).
    fn activated(&mut self, cx: &mut Context<Self>) {
        // Hyprland's name for this window, to find it again when a tab is dropped on it.
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            let wid = self.wid;
            cx.spawn(async move |_this, cx| {
                let out = cx.background_executor().spawn(async { dragcard::hypr("j/activewindow") }).await;
                if let Some(v) = out.and_then(|o| serde_json::from_str::<serde_json::Value>(&o).ok()) {
                    if v["pid"].as_u64() == Some(std::process::id() as u64) {
                        if let Some(a) = v["address"].as_str() {
                            windows::set_hypr_addr(wid, a.to_string());
                        }
                    }
                }
            })
            .detach();
        }
        let prev = windows::active();
        if prev != self.wid {
            if let Some(w) = windows::get(prev) {
                let _ = w.update(cx, |b, _cx| b.sync_out());
            }
        }
        windows::set_active(self.wid);
        if windows::count() < 2 || prev == self.wid {
            return;
        }
        // What the other window wrote is on disk before it is read.
        writer::flush();
        let since = self.synced_at;
        let mine: Vec<(String, String, u64)> = self.history.iter().filter(|h| h.2 > since).cloned().collect();
        self.history = load_history();
        for h in mine {
            if !self.history.iter().any(|x| x.0 == h.0 && x.2 == h.2) {
                self.history.push(h);
            }
        }
        // Newest first, as it is kept (remember puts a visit at the front; the oldest are let go).
        self.history.sort_by_key(|h| std::cmp::Reverse(h.2));
        self.bookmarks = bookmarks::Bookmarks::load();
        self.prefs = prefs::Prefs::load();
        self.keymap = keys::Keymap::load();
        self.saved_groups = groups::load_saved();
        let running: Vec<downloads::Dl> = self.downloads.iter().filter(|d| d.state == 0).cloned().collect();
        self.downloads = downloads::load();
        for d in running {
            match self.downloads.iter_mut().find(|x| x.id == d.id) {
                Some(x) => *x = d,
                None => self.downloads.push(d),
            }
        }
        self.synced_at = now_secs();
        cx.notify();
    }

    /// What all windows share, written out (by the window that was in front).
    fn sync_out(&mut self) {
        save_history(&self.history);
        downloads::save(&self.downloads);
        self.save();
        self.synced_at = now_secs();
    }

    /// This window closed by itself, the others staying; with the last one, the browser goes.
    fn window_closing(&mut self, cx: &mut Context<Self>) {
        if windows::count() > 1 {
            self.close_window_only(cx);
        } else {
            self.save();
            save_history(&self.history);
            let _ = std::fs::remove_file(remote::socket_path());
            exit_soon(cx.background_executor());
        }
    }

    fn close_window_only(&mut self, cx: &mut Context<Self>) {
        // A window closed while others stay: Ctrl+Shift+T brings it back whole.
        let urls: Vec<String> = self.tabs.iter().filter(|t| !t.private && (!t.internal || t.pdf) && !web::is_newtab(&t.uri) && !t.uri.is_empty()).map(|t| t.uri.clone()).collect();
        if !urls.is_empty() {
            closed_push(Closed::Window(urls));
        }
        self.stop_pip(false, true, cx);
        if windows::active() == self.wid {
            save_history(&self.history);
            downloads::save(&self.downloads);
        }
        for t in &self.tabs {
            if !t.internal {
                self.engine.send(Cmd::Close(t.id));
            }
        }
        self.tabs.clear();
        windows::unregister(self.wid);
        windows::rewrite_session();
    }

    /// The window's own close button (or its last tab closed): this window; the last one, the browser.
    fn close_window(&mut self, cx: &mut Context<Self>) {
        if windows::count() < 2 {
            return self.close_and_quit(cx);
        }
        self.close_window_only(cx);
        let win = self.win;
        cx.defer(move |cx| {
            let _ = win.update(cx, |_, w, _| w.remove_window());
        });
    }

    /// A new window: an empty tab in it.
    fn new_window(&mut self, cx: &mut Context<Self>) {
        self.sync_out();
        cx.defer(|cx| windows::open(windows::Init::Fresh(vec![], false), cx));
    }

    /// A private window: tabs that keep nothing (no history, cookies or cache past the window).
    fn new_private_window(&mut self, cx: &mut Context<Self>) {
        self.sync_out();
        cx.defer(|cx| windows::open(windows::Init::Fresh(vec![], true), cx));
    }

    /// A tab taken out of this window: into another (`to`), or into a window of its own. It keeps
    /// running as it was.
    fn move_tab(&mut self, id: u64, to: Option<gpui::WeakEntity<Browser>>, cx: &mut Context<Self>) {
        self.move_tab_at(id, to, None, cx);
    }

    /// As move_tab; dropped at a point in the other window, it goes in among its tabs there.
    fn move_tab_at(&mut self, id: u64, to: Option<gpui::WeakEntity<Browser>>, at: Option<gpui::Point<Pixels>>, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else { return };
        // Private and ordinary windows keep their tabs apart.
        if let Some(w) = to.as_ref().and_then(|w| w.upgrade()) {
            if w.read(cx).private_win != self.private_win {
                self.say(if self.private_win { "A private tab can't go into an ordinary window" } else { "A tab can't go into a private window" }, cx);
                return;
            }
        }
        if self.pip.as_ref().is_some_and(|p| p.0 == id) {
            self.stop_pip(false, true, cx);
        }
        if to.is_none() && self.tabs.len() == 1 {
            return;
        }
        let mut tab = self.tabs.remove(ix);
        tab.group = None;
        tab.pinned = false;
        if self.finding && self.find_tab == id {
            self.finding = false;
        }
        self.normalize_groups();
        if self.current == id {
            let next = self.tabs.get(ix).or_else(|| self.tabs.get(ix.saturating_sub(1))).map(|t| t.id);
            if let Some(n) = next {
                self.select(n, cx);
            }
        }
        self.sync_out();
        let empty = self.tabs.is_empty();
        match to.and_then(|w| w.upgrade()) {
            Some(w) => {
                w.update(cx, |b, cx| {
                    let side = b.layout == Layout::Side;
                    let bounds = b.tab_bounds.borrow().clone();
                    let place = at.and_then(|p| b.tabs.iter().position(|t| !t.pinned && bounds.get(&t.id).is_some_and(|r| if side { p.y < r.center().y } else { p.x < r.center().x })));
                    match place {
                        Some(i) => b.tabs.insert(i, tab),
                        None => b.tabs.push(tab),
                    }
                    b.select(id, cx);
                    b.save();
                    let win = b.win;
                    cx.defer(move |cx| {
                        let _ = win.update(cx, |_, w, _| w.activate_window());
                    });
                });
            }
            None => {
                cx.defer(move |cx| windows::open(windows::Init::Adopt(vec![tab]), cx));
            }
        }
        if empty {
            self.close_window(cx);
        }
        cx.notify();
    }

    /// The desktop about a page's notification: a click brings its tab forward and tells the page;
    /// putting it away tells the page too.
    fn note_said(&mut self, said: notify::Said, cx: &mut Context<Self>) {
        match said {
            notify::Said::Clicked(d) => {
                if let Some(&(key, tab)) = self.notes.get(&d) {
                    if self.tabs.iter().any(|t| t.id == tab) {
                        self.select(tab, cx);
                    }
                    remote::raise();
                    self.engine.send(Cmd::NoteClicked(key));
                }
            }
            notify::Said::Closed(d) => {
                if let Some((key, _)) = self.notes.remove(&d) {
                    self.engine.send(Cmd::NoteClose(key));
                }
                self.note_tags.retain(|_, v| *v != d);
            }
        }
    }

    /// The sites that may (or may not) show notifications, told to the engine: they are not asked again.
    fn send_note_sites(&self) {
        self.engine.send(Cmd::NoteSites { allow: self.sites.hosts("notifications", true), block: self.sites.hosts("notifications", false) });
    }

    /// The tab the media controls are for: the one they were on if it still has media, unless another
    /// plays and it doesn't; else one that plays, else the one shown, else any.
    fn media_publish(&mut self) {
        let keep = self.media_tab.filter(|id| self.media.contains_key(id));
        let playing = |id: &u64| self.media.get(id).is_some_and(|n| n.playing);
        let pick = match keep {
            Some(k) if playing(&k) => Some(k),
            _ => {
                let any_playing = if playing(&self.current) { Some(self.current) } else { self.media.iter().find(|(_, n)| n.playing).map(|(id, _)| *id) };
                any_playing.or(keep).or_else(|| self.media.contains_key(&self.current).then_some(self.current)).or_else(|| self.media.keys().next().copied())
            }
        };
        self.media_tab = pick;
        self.mpris.set(pick.and_then(|id| self.media.get(&id).cloned()));
    }

    /// Closed (or stopped) tabs take their media with them.
    fn media_tick(&mut self) {
        let before = self.media.len();
        let live: std::collections::HashSet<u64> = self.tabs.iter().filter(|t| !t.lazy && !t.crashed).map(|t| t.id).collect();
        self.media.retain(|id, _| live.contains(id));
        if self.media.len() != before {
            self.media_publish();
        }
    }

    fn media_ask(&mut self, ask: mpris::Ask, cx: &mut Context<Self>) {
        let Some(id) = self.media_tab else { return };
        match ask {
            mpris::Ask::Act(action, value) => self.engine.send(Cmd::MediaAct { id, action, value }),
            mpris::Ask::Raise => {
                self.select(id, cx);
                remote::raise();
            }
        }
    }

    /// Links from elsewhere, each in a tab of its own (a private one when asked); with none, a new tab.
    /// The window comes forward.
    fn open_ask(&mut self, ask: remote::Ask, cx: &mut Context<Self>) {
        engine::tl("ui ask");
        if ask.quick {
            cx.defer(spotlight::toggle);
            return;
        }
        if ask.new_window && !self.tabs.is_empty() {
            let urls: Vec<String> = ask.urls.iter().map(|u| if u.contains("://") || u.starts_with("about:") || u.starts_with("data:") { u.clone() } else { web::normalize(u) }).collect();
            let private = ask.private;
            cx.defer(move |cx| windows::open(windows::Init::Fresh(urls, private), cx));
            return;
        }
        if ask.urls.is_empty() {
            self.new_tab_in(None, ask.private, cx);
        }
        for u in ask.urls {
            let url = if u.contains("://") || u.starts_with("about:") || u.starts_with("data:") { u } else { web::normalize(&u) };
            self.new_tab_in(Some(url), ask.private, cx);
        }
        remote::raise();
        cx.notify();
    }

    fn cur(&mut self) -> Option<&mut Tab> {
        let id = self.current;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// A tab from last time: named and listed, but nothing of it runs until it is first shown.
    fn lazy_tab(&mut self, url: String, title: String, pinned: bool) {
        let id = windows::next_tab_id();
        self.tabs.push(Tab { private: false, internal: false, pdf: false, page: 0, audio: false, muted: false, id, pinned, crashed: false, lazy: true, image_uri: None, selection: false, title, uri: url, loading: false, progress: 0.0, back: false, fwd: false, image: None, link: None, editable: false, zoom: 1.0, sent: Rc::new(Cell::new((0, 0, 0))), seen: std::time::Instant::now(), group: None, blocked: vec![] });
    }

    /// Start a tab that was waiting.
    fn wake(&mut self, id: u64) {
        let b = self.page_bounds.get();
        let (w, h) = if f32::from(b.size.width) > 100.0 { (f32::from(b.size.width) as i32, f32::from(b.size.height) as i32) } else { (1000, 700) };
        let mut url = None;
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id && t.lazy) {
            t.lazy = false;
            t.loading = true;
            url = Some(t.uri.clone());
        }
        if let Some(u) = url {
            self.engine.send(Cmd::New { id, url: Some(u), w, h, scale: 1.0, private: false });
        }
    }

    fn new_tab(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        self.new_tab_in(url, false, cx);
    }

    /// Settings, in a tab of its own: the one that is open, or a new one.
    fn open_settings_tab(&mut self, cx: &mut Context<Self>) {
        self.gear = false;
        if let Some(t) = self.tabs.iter().find(|t| t.internal && !t.pdf && t.page == 0) {
            let id = t.id;
            self.select(id, cx);
            return;
        }
        let id = windows::next_tab_id();
        self.tabs.push(Tab { private: false, internal: true, pdf: false, page: 0, audio: false, muted: false, id, pinned: false, crashed: false, lazy: false, image_uri: None, selection: false, title: "Settings".into(), uri: "hyprshell://settings".into(), loading: false, progress: 0.0, back: false, fwd: false, image: None, link: None, editable: false, zoom: 1.0, sent: Rc::new(Cell::new((0, 0, 0))), seen: std::time::Instant::now(), group: None, blocked: vec![] });
        self.select(id, cx);
    }

    /// One of the browser's own pages, asked for in the address field: in this tab, in place of what
    /// it showed (that page can be brought back with Ctrl+Shift+T); where the page is open already in
    /// another tab, that one (and an empty new tab it was asked from goes).
    pub fn page_here(&mut self, kind: u8, cx: &mut Context<Self>) {
        let cur = self.current;
        let Some(ix) = self.tabs.iter().position(|t| t.id == cur) else { return self.open_page_tab(kind, cx) };
        let here = &self.tabs[ix];
        if here.internal && !here.pdf && here.page == kind {
            return;
        }
        let blank = !here.internal && web::is_newtab(&here.uri);
        let elsewhere = self.tabs.iter().any(|t| t.internal && !t.pdf && t.page == kind);
        self.open_page_tab(kind, cx);
        let new = self.current;
        if elsewhere {
            if blank {
                self.close_tab(cur, cx);
                self.ghosts.retain(|g| g.1 != cur);
                self.select(new, cx);
            }
            return;
        }
        if let Some(ni) = self.tabs.iter().position(|t| t.id == new) {
            let mut t = self.tabs.remove(ni);
            t.group = self.tabs.get(ix).and_then(|x| x.group);
            self.tabs.insert(ix.min(self.tabs.len()), t);
        }
        self.close_tab(cur, cx);
        self.ghosts.retain(|g| g.1 != cur);
        self.select(new, cx);
        self.save();
    }

    /// One of the browser's own pages in a tab of its own (the one that is open, or a new one).
    pub fn open_page_tab(&mut self, kind: u8, cx: &mut Context<Self>) {
        self.gear = false;
        self.dl_open = false;
        if kind == 0 {
            return self.open_settings_tab(cx);
        }
        if kind == 3 {
            self.want_history_focus = true;
        }
        if let Some(t) = self.tabs.iter().find(|t| t.internal && !t.pdf && t.page == kind) {
            let id = t.id;
            self.select(id, cx);
            return;
        }
        let (title, uri) = page_name(kind);
        let id = windows::next_tab_id();
        self.tabs.push(Tab { private: false, internal: true, pdf: false, page: kind, audio: false, muted: false, id, pinned: false, crashed: false, lazy: false, image_uri: None, selection: false, title: title.into(), uri: uri.into(), loading: false, progress: 0.0, back: false, fwd: false, image: None, link: None, editable: false, zoom: 1.0, sent: Rc::new(Cell::new((0, 0, 0))), seen: std::time::Instant::now(), group: None, blocked: vec![] });
        self.select(id, cx);
    }

    fn new_private_tab(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        self.new_tab_in(url, true, cx);
    }

    /// A link opened with Ctrl or the middle button: a tab just after `after` (and after the others
    /// opened from it so far, in the order they were opened), in its group; the one in view stays.
    pub fn open_behind(&mut self, url: String, private: bool, after: u64, cx: &mut Context<Self>) {
        let keep = self.current;
        let chain = std::mem::take(&mut self.behind);
        self.new_tab_in(Some(url), private, cx);
        let new = self.current;
        let group = self.tabs.iter().find(|t| t.id == after).and_then(|t| t.group);
        if let Some(ni) = self.tabs.iter().position(|t| t.id == new) {
            let mut t = self.tabs.remove(ni);
            t.group = group;
            let at = self.tabs.iter().position(|t| t.id == after).map(|i| i + 1).unwrap_or(self.tabs.len());
            // Past the ones already opened from it (they follow it, not yet looked at).
            let mut at = at;
            while self.tabs.get(at).is_some_and(|x| chain.contains(&x.id)) {
                at += 1;
            }
            self.tabs.insert(at.min(self.tabs.len()), t);
        }
        if keep != 0 && keep != new {
            self.select(keep, cx);
        }
        self.behind = chain;
        self.behind.retain(|x| self.tabs.iter().any(|t| t.id == *x));
        self.behind.push(new);
        self.save();
        cx.notify();
    }

    fn new_tab_in(&mut self, url: Option<String>, private: bool, cx: &mut Context<Self>) {
        // In a private window every tab is private.
        let private = private || self.private_win;
        // A bookmarklet has no page of its own: it runs on the one in view.
        if let Some(u) = url.as_ref().filter(|u| u.starts_with("javascript:")) {
            return self.run_bookmarklet(&u.clone(), cx);
        }
        let id = windows::next_tab_id();
        let b = self.page_bounds.get();
        let (w, h) = if f32::from(b.size.width) > 100.0 { (f32::from(b.size.width) as i32, f32::from(b.size.height) as i32) } else { (1000, 700) };
        // A new tab with no address: the home page if that is what Settings says, else the start page or nothing.
        let home = self.prefs.homepage.trim().to_string();
        let url = if url.is_none() && self.prefs.new_tab == 1 && !home.is_empty() && !private { Some(web::normalize(&home)) } else { url };
        self.engine.send(Cmd::New { id, url: url.clone(), w, h, scale: 1.0, private });
        if url.is_none() {
            let t = &self.theme;
            let c = |r: gpui::Rgba| format!("#{:02x}{:02x}{:02x}", (r.r * 255.0) as u8, (r.g * 255.0) as u8, (r.b * 255.0) as u8);
            let page = if self.prefs.new_tab == 2 && !private {
                format!("<!doctype html><title>New tab</title><body style='background:{}'></body>", c(t.ground))
            } else {
                self.start_page(private)
            };
            self.engine.send(Cmd::Html(id, page));
        }
        let zoom = self.prefs.zoom as f64 / 100.0;
        self.tabs.push(Tab { private: false, internal: false, pdf: false, page: 0, audio: false, muted: false, id, pinned: false, crashed: false, lazy: false, image_uri: None, selection: false, title: String::new(), uri: url.unwrap_or_default(), loading: false, progress: 0.0, back: false, fwd: false, image: None, link: None, editable: false, zoom, sent: Rc::new(Cell::new((0, 0, 0))), seen: std::time::Instant::now(), group: None, blocked: vec![] });
        if let Some(t) = self.tabs.last_mut() {
            t.private = private;
        }
        self.select(id, cx);
        self.save();
    }

    fn select(&mut self, id: u64, cx: &mut Context<Self>) {
        self.stop_scroll();
        // Going to another tab ends a selection (multiselect.rs keeps it where it moves the open tab).
        self.picked.clear();
        if id != self.current {
            self.behind.clear();
        }
        self.eng_menu = false;
        self.wake(id);
        let old = self.current;
        if old != 0 && old != id {
            self.engine.send(Cmd::Focus(old, false));
            // In picture-in-picture it goes on being drawn.
            if self.pip.as_ref().is_none_or(|p| p.0 != old) {
                self.engine.send(Cmd::Visible(old, false));
            }
        }
        self.current = id;
        let now = std::time::Instant::now();
        for t in self.tabs.iter_mut().filter(|t| t.id == id || t.id == old) {
            t.seen = now;
        }
        self.settings_open = self.tabs.iter().any(|t| t.id == id && t.internal && !t.pdf && t.page == 0);
        let page = self.tabs.iter().find(|t| t.id == id).map(|t| t.page).unwrap_or(0);
        self.pw_open = page == 1;
        self.dlp_open = page == 2;
        self.history_open = page == 3 && self.tabs.iter().any(|t| t.id == id && t.internal);
        self.engine.send(Cmd::Visible(id, true));
        self.engine.send(Cmd::Focus(id, true));
        self.editing = false;
        self.want_page = true;
        cx.notify();
    }

    fn close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.pip.as_ref().is_some_and(|p| p.0 == id) {
            self.stop_pip(false, true, cx);
        }
        // In the tab bar, it shrinks away where it was while the others slide over.
        if self.layout == Layout::Bar {
            if let Some(b) = self.tab_bounds.borrow().get(&id) {
                let title = Self::label_of(&self.tabs[ix]);
                self.ghosts.push((ix, id, title, f32::from(b.size.width)));
                self.springs.snap(&format!("gh{id}"), 1.0);
            }
        }
        self.tab_bounds.borrow_mut().remove(&id);
        let t = self.tabs.remove(ix);
        if t.internal {
            closed_push(if t.pdf { Closed::Tab(t.uri.clone()) } else { Closed::Page(t.page) });
            // Nothing was running for it.
            self.close_pdf(id, cx);
            if t.page == 1 {
                // What was shown of the passwords goes with the page.
                self.pw_items.clear();
                self.pw_reveal.clear();
                self.pw_edit = None;
            }
            if self.tabs.is_empty() {
                self.new_tab(None, cx);
            }
            if self.current == id {
                let next = self.tabs.get(ix).or_else(|| self.tabs.get(ix.saturating_sub(1))).map(|t| t.id).unwrap_or(0);
                self.select(next, cx);
            }
            cx.notify();
            return;
        }
        if !web::is_newtab(&t.uri) {
            if !t.private {
                // (The window's last tab: the window itself is what comes back, below.)
                if !self.tabs.is_empty() || windows::count() < 2 {
                    closed_push(Closed::Tab(t.uri.clone()));
                } else {
                    closed_push(Closed::Window(vec![t.uri.clone()]));
                }
                self.closed.retain(|(u, _, _)| *u != t.uri);
                self.closed.push((t.uri.clone(), t.title.clone(), now_secs()));
                if self.closed.len() > 25 {
                    self.closed.remove(0);
                }
            }
        }
        if let Some((old, _, _)) = t.image {
            self.drop_image(old, cx);
        }
        self.engine.send(Cmd::Close(id));
        if self.tabs.is_empty() {
            self.close_window(cx);
            return;
        }
        if self.current == id {
            let next = self.tabs.get(ix).or_else(|| self.tabs.get(ix.saturating_sub(1))).map(|t| t.id).unwrap_or(0);
            self.select(next, cx);
        }
        self.save();
        cx.notify();
    }

    /// Frames that were replaced are freed a moment later, not at once: one that is still being
    /// drawn would lose its texture (two views, the page and the inspector, make that likely).
    fn drop_image(&mut self, img: Arc<RenderImage>, cx: &mut Context<Self>) {
        self.dying.push((img, std::time::Instant::now()));
        let now = std::time::Instant::now();
        let mut ready = vec![];
        self.dying.retain(|(i, t)| {
            if now.duration_since(*t) > Duration::from_millis(250) {
                ready.push(i.clone());
                false
            } else {
                true
            }
        });
        if !ready.is_empty() {
            if let Some((_, pw, _)) = self.pip {
                let r2 = ready.clone();
                let _ = cx.update_window(pw, move |_, w, _| {
                    for i in r2 {
                        let _ = w.drop_image(i);
                    }
                });
            }
            let win = self.win;
            let _ = cx.update_window(win, move |_, w, _| {
                for i in ready {
                    w.drop_image(i);
                }
            });
        }
    }

    fn save(&self) {
        // A private window is not part of the session.
        if self.private_win {
            return;
        }
        let tabs: Vec<serde_json::Value> = self.tabs.iter().filter(|t| !t.private && !t.internal && !web::is_newtab(&t.uri)).map(|t| serde_json::json!({ "url": t.uri, "pinned": t.pinned, "title": t.title, "group": t.group })).collect();
        let current = self.tabs.iter().find(|t| t.id == self.current).map(|t| t.uri.clone()).unwrap_or_default();
        windows::save_session(self.wid, serde_json::json!({ "tabs": tabs, "current": current, "groups": groups::groups_json(&self.groups) }));
    }

    /// Closing as the person sees it: what is kept is written, the window goes off the screen at once,
    /// and the process ends a moment later (the system takes a second or two to take a process with
    /// pages open apart, which the window used to wait out).
    fn close_and_quit(&mut self, cx: &mut Context<Self>) {
        for (k, w) in windows::all() {
            if k != self.wid {
                let _ = w.update(cx, |b, _cx| b.save());
            }
        }
        self.save();
        save_history(&self.history);
        for w in cx.windows() {
            let _ = w.update(cx, |_, window, _| window.remove_window());
        }
        let _ = std::fs::remove_file(remote::socket_path());
        exit_soon(cx.background_executor());
    }

    /// Closing: what is kept is written, then the browser goes at once. Taking WebKit and its processes
    /// down in order took seconds with a few pages open, the window waiting all that time; its web
    /// and network processes end by themselves when this one has gone.
    fn quit_now(&self) -> ! {
        if std::env::var("BROWSER_DEBUG").is_ok() {
            eprintln!("quit at {:?}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis());
        }
        self.save();
        save_history(&self.history);
        let _ = std::fs::remove_file(remote::socket_path());
        exit_now()
    }

    fn say(&mut self, text: &str, cx: &mut Context<Self>) {
        self.toast = Some(text.to_string());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2400)).await;
            let _ = this.update(cx, |b: &mut Browser, cx| {
                b.toast = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn remember(&mut self, url: &str, title: &str) {
        if web::is_newtab(url) {
            return;
        }
        let now = now_secs();
        complete::visited(url, self.history.iter().find(|h| h.0 == url).map(|h| h.2), now);
        if let Some(i) = self.history.iter().position(|(u, _, _)| u == url) {
            let (u, t, _) = self.history.remove(i);
            self.history.insert(0, (u, if title.is_empty() { t } else { title.to_string() }, now_secs()));
        } else {
            self.history.insert(0, (url.to_string(), title.to_string(), now_secs()));
        }
        self.history.truncate(HISTORY_KEEP);
        save_history(&self.history);
    }

    fn on_event(&mut self, ev: Ev, cx: &mut Context<Self>) {
        match ev {
            Ev::Dmabuf { id, frame } => {
                // Not the tab shown as it is (any more): dropped, which gives WebKit its buffer back.
                if self.ul_tab != Some(id) {
                    return;
                }
                let bounds = self.page_bounds.get();
                if bounds.size.width <= px(1.0) {
                    return;
                }
                // The page's first picture at a pinch's new size takes the scaled one's place.
                if self.pinch.is_some_and(|p| p.tab == id && p.done == Some(true)) {
                    self.pinch_over(false, cx);
                }
                let crate::engine::DmaFrame { w, h, format, modifier, planes, key, presented, released } = frame;
                let gf = gpui::DmabufFrame { width: w, height: h, format, modifier, planes, key, on_release: Some(Box::new(move || released.fire())) };
                let win = self.win;
                cx.defer(move |cx| {
                    let _ = win.update(cx, |_, w, _| w.underlay_show(bounds, gf, Box::new(move || presented.fire())));
                });
                // The window draws again only when the page's place first clears; after that a frame
                // goes to the compositor without the window being drawn at all.
                if !self.ul_live {
                    self.ul_live = true;
                    cx.notify();
                }
                return;
            }
            Ev::Zooming(id) => {
                if let Some(p) = self.pinch.as_mut().filter(|p| p.tab == id && p.done.is_some()) {
                    p.done = Some(true);
                }
                return;
            }
            Ev::Frame(id) => {
                if !self.ul_live && self.pinch.is_some_and(|p| p.tab == id && p.done == Some(true)) {
                    self.pinch_over(false, cx);
                }
                if let Some((_, _, v)) = self.pip.as_ref().filter(|p| p.0 == id) {
                    let _ = v.update(cx, |_, cx| cx.notify());
                }
                let Some(f) = self.engine.take_frame(id) else { return };
                let Some(img) = image::RgbaImage::from_raw(f.w, f.h, f.data) else { return };
                let ri = Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(image::Frame::new(img), 1)));
                if self.dock.as_ref().is_some_and(|d| d.id == id) {
                    let old = self.dock.as_mut().and_then(|d| d.image.replace((ri, f.w, f.h)));
                    if let Some((old, _, _)) = old {
                        self.drop_image(old, cx);
                    }
                    cx.notify();
                    return;
                }
                let old = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.image.replace((ri, f.w, f.h)));
                if let Some((old, _, _)) = old {
                    self.drop_image(old, cx);
                }
            }
            Ev::Title(id, t) => {
                let mut uri = String::new();
                let mut private = false;
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.title = t.clone();
                    uri = tab.uri.clone();
                    private = tab.private;
                }
                if !private && !uri.is_empty() && !t.is_empty() {
                    self.remember(&uri, &t);
                }
            }
            Ev::Uri(id, u) => {
                let mut title = String::new();
                let mut private = false;
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.uri = u.clone();
                    title = tab.title.clone();
                    private = tab.private;
                }
                if !private {
                    self.remember(&u, &title);
                }
                self.save();
            }
            Ev::Loading { id, loading, progress } => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    // A new load: what was blocked counts from here.
                    if loading && !tab.loading {
                        tab.blocked.clear();
                    }
                    let finished = !loading && tab.loading;
                    let started = loading && !tab.loading;
                    let web = tab.uri.starts_with("http") && !tab.internal;
                    tab.loading = loading;
                    tab.progress = progress;
                    if started {
                        self.tr_new_load(id);
                    }
                    if finished && web {
                        self.engine.send(Cmd::PageLang(id));
                    }
                }
                if !loading && id == self.current && self.inspect_when_loaded && self.prefs.inspector {
                    self.inspect_when_loaded = false;
                    self.toggle_inspector(cx);
                }
            }
            Ev::Picked { id, selector } => self.picked(id, selector, cx),
            Ev::Slept { id, title, uri } => self.slept(id, title, uri, cx),
            Ev::Stayed { asked, .. } => self.stayed(asked, cx),
            Ev::PageLang { id, lang, sample } => self.tr_page_lang(id, lang, sample, cx),
            Ev::Translated { id, done, total, error } => self.tr_progress(id, done, total, error, cx),
            Ev::Cursor { id, name } => {
                let c = css_cursor(&name);
                if self.page_cursor.insert(id, c) != Some(c) && id == self.current {
                    cx.notify();
                }
            }
            Ev::Blocked { page, url } => {
                if !adblock::host_blocked(&url) {
                    return;
                }
                let mut mine = false;
                for t in self.tabs.iter_mut().filter(|t| t.uri == page) {
                    if t.blocked.len() < 2000 {
                        t.blocked.push(url.clone());
                    }
                    mine |= t.id == self.current;
                }
                if mine {
                    cx.notify();
                }
            }
            Ev::Nav { id, back, forward } => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.back = back;
                    tab.fwd = forward;
                }
            }
            Ev::FormSave(entries) => {
                if self.prefs.forms {
                    let now = now_secs();
                    forms::with(|l| {
                        for (f, v) in &entries {
                            forms::add(l, f, v, 1, now);
                        }
                        forms::save(l);
                    });
                    self.send_forms();
                }
            }
            Ev::CookiesAdded { ok, failed } => self.import_cookies_done(ok, failed, cx),
            Ev::Hover { id, link, editable, image, selection } => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.link = link;
                    tab.editable = editable;
                    tab.image_uri = image;
                    tab.selection = selection;
                }
            }
            Ev::PwSeen { id, site } => self.pw_seen(id, site, cx),
            Ev::SiteData(rows) => {
                self.site_data = Some(rows);
            }
            Ev::Spelling { id, misspelled, guesses } => {
                if std::env::var("BROWSER_DEBUG").is_ok() {
                    eprintln!("spelling {id}: misspelled={misspelled} {guesses:?}");
                }
                self.spell = misspelled.then_some((id, guesses));
            }
            Ev::Notify { id, key, title, body, tag, uri } => {
                let host = web::split_uri(&uri).0;
                let (summary, text) = notify::words(&title, &body, &host);
                let replaces = if tag.is_empty() { 0 } else { self.note_tags.get(&(host.clone(), tag.clone())).copied().unwrap_or(0) };
                let shown = self.desktop.show(replaces, &summary, &text);
                if shown != 0 {
                    self.notes.retain(|d, _| *d != shown);
                    self.notes.insert(shown, (key, id));
                    if !tag.is_empty() {
                        self.note_tags.insert((host, tag), shown);
                    }
                }
            }
            Ev::NoteGone(key) => {
                if let Some(d) = self.notes.iter().find(|(_, v)| v.0 == key).map(|(d, _)| *d) {
                    self.notes.remove(&d);
                    self.desktop.close(d);
                }
            }
            Ev::Media { id, json } => {
                if std::env::var("BROWSER_DEBUG").is_ok() {
                    eprintln!("media {id}: {json}");
                }
                match serde_json::from_str::<serde_json::Value>(&json).ok().and_then(|v| mpris::Now::from_json(&v)) {
                    Some(n) => {
                        // A tab that starts playing takes the controls.
                        if n.playing && !self.media.get(&id).is_some_and(|o| o.playing) {
                            self.media_tab = Some(id);
                        }
                        self.media.insert(id, n);
                    }
                    None => {
                        self.media.remove(&id);
                    }
                }
                self.media_publish();
            }
            Ev::PwSubmit { id, site, user, pass } => self.pw_submitted(id, site, user, pass, cx),
            Ev::Audio { id, playing } => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.audio = playing;
                }
            }
            Ev::CaptureFailed { .. } => self.say("Couldn't make a PDF of this page", cx),
            Ev::Shot { id, picture } => self.finish_shot(id, picture, cx),
            Ev::Capture { id, w, h, stride, bgra, json } => self.finish_capture(id, w, h, stride, bgra, json, cx),
            Ev::PdfReady { origin, path, uri } => {
                if !path.is_empty() {
                    self.open_pdf_tab(origin, path, uri, cx);
                }
            }
            Ev::Pip { id, start, at } => match at {
                Some(a) if start => {
                    self.pip_at = a;
                    self.open_pip(id, a.vw, a.vh, cx);
                }
                Some(a) => {
                    if self.pip.as_ref().is_some_and(|p| p.0 == id) && a != self.pip_at {
                        self.pip_at = a;
                        if let Some((_, _, v)) = &self.pip {
                            let _ = v.update(cx, |_, cx| cx.notify());
                        }
                    }
                }
                None => self.say("There's no video on this page", cx),
            },
            Ev::Dropped { taken, paths } => {
                if taken {
                    self.say(if paths.len() == 1 { "Handed the file to the page" } else { "Handed the files to the page" }, cx);
                } else {
                    for p in paths {
                        self.new_tab(Some(format!("file://{p}")), cx);
                    }
                }
                cx.notify();
            }
            Ev::Saved { path, error } => {
                match error {
                    None => {
                        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        // In the list with the downloads: its own id, out of the engine's way.
                        let id = (1u64 << 39) + (now_secs() % (1 << 30)) * 64 + (self.downloads.len() as u64 % 64);
                        self.downloads.push(downloads::Dl { id, name: name.clone(), path, got: size, total: size, state: 1, why: String::new(), when: now_secs() });
                        downloads::save(&self.downloads);
                        self.dl_open = true;
                        self.gear = false;
                        self.say(&format!("Saved as {name}"), cx);
                    }
                    Some(e) => self.say(&format!("Couldn't save the page: {e}"), cx),
                }
                cx.notify();
            }
            Ev::DlStart { id, name, path } => {
                self.downloads.push(downloads::Dl { id, name, path, got: 0, total: 0, state: 0, why: String::new(), when: now_secs() });
                // The list opens, as Safari's does, so the start is seen.
                self.dl_open = true;
                self.gear = false;
                cx.notify();
            }
            Ev::DlProgress { id, got, total } => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    d.got = got;
                    d.total = total;
                }
            }
            Ev::DlEnd { id, ok, why } => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    if d.state == 0 {
                        d.state = if ok { 1 } else { 2 };
                        d.why = why;
                    }
                }
                downloads::save(&self.downloads);
            }
            Ev::Clipboard(text) => {
                if std::env::var("BROWSER_DEBUG").is_ok() {
                    eprintln!("writing {} bytes to the system clipboard", text.len());
                }
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            }
            Ev::Select { id, items, x, y, w, .. } => {
                if id == self.current {
                    self.select = Some(SelectState { id, items, x: x as f32, y: y as f32, w: w as f32 });
                }
            }
            Ev::SelectClosed(id) => {
                if self.select.as_ref().is_some_and(|s| s.id == id) {
                    self.select = None;
                }
            }
            Ev::Dialog { id, kind, message, default_text } => {
                self.dialog_input.update(cx, |i, cx| i.set_text(&default_text, cx));
                self.dialog = Some(DialogState { id, kind, message });
                self.want_dialog = true;
            }
            Ev::OpenLink { opener, url, window } => {
                let private = self.tabs.iter().any(|t| t.id == opener && t.private);
                if window {
                    cx.defer(move |cx| windows::open(windows::Init::Fresh(vec![url], private), cx));
                } else {
                    self.open_behind(url, private, opener, cx);
                }
            }
            Ev::Popup { id, .. } => {
                self.tabs.push(Tab { private: false, internal: false, pdf: false, page: 0, audio: false, muted: false, id, pinned: false, crashed: false, lazy: false, image_uri: None, selection: false, title: String::new(), uri: String::new(), loading: true, progress: 0.0, back: false, fwd: false, image: None, link: None, editable: false, zoom: 1.0, sent: Rc::new(Cell::new((0, 0, 0))), seen: std::time::Instant::now(), group: None, blocked: vec![] });
                self.select(id, cx);
            }
            Ev::Favicon { id, w, h, rgba } => {
                let host = self.tabs.iter().find(|x| x.id == id).map(|x| web::split_uri(&x.uri).0).unwrap_or_default();
                if host.is_empty() {
                    return;
                }
                let Some(img) = image::RgbaImage::from_raw(w, h, rgba) else { return };
                // Kept at 32 px: it is drawn at 16 to 20.
                let img = if w != 32 || h != 32 { image::imageops::resize(&img, 32, 32, image::imageops::FilterType::Lanczos3) } else { img };
                let dir = icon_dir();
                let _ = std::fs::create_dir_all(&dir);
                let mut png = img.clone();
                swap_rb(&mut png);
                let _ = png.save(dir.join(format!("{}.v2.png", icon_file(&host))));
                let ri = Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(image::Frame::new(img), 1)));
                if let Some(Some(old)) = self.icons.insert(host, Some(ri)) {
                    self.drop_image(old, cx);
                }
            }
            Ev::Reader { id, json } => {
                let Some(base) = self.tabs.iter().find(|x| x.id == id).map(|x| x.uri.clone()) else { return };
                let v: serde_json::Value = serde_json::from_str(&json).unwrap_or(serde_json::Value::Null);
                let content = v["content"].as_str().unwrap_or("");
                if content.is_empty() || v["length"].as_u64().unwrap_or(0) < 300 {
                    self.say("There's no article here for reader view", cx);
                    return;
                }
                let t = &self.theme;
                let c = |r: gpui::Rgba| format!("rgba({},{},{},{:.3})", (r.r * 255.0).round() as u8, (r.g * 255.0).round() as u8, (r.b * 255.0).round() as u8, r.a);
                let page = web::reader_html(
                    v["title"].as_str().unwrap_or(""), v["byline"].as_str().unwrap_or(""), v["site"].as_str().unwrap_or(&web::split_uri(&base).0), content, v["dir"].as_str().unwrap_or(""),
                    &c(t.ground), &c(t.ink), &c(t.ink2), &c(t.ink3), &c(t.accent), &c(t.hover), &c(t.rule),
                );
                self.engine.send(Cmd::LoadHtml { id, html: page, base });
            }
            Ev::Blocker { ok, note } => {
                let marker = adblock::dir().join("compiled");
                if ok {
                    self.blocker_note = note.clone();
                    if self.blocker_asked_reload {
                        self.blocker_asked_reload = false;
                        self.say("Blocking is on: reload a page to apply it", cx);
                    }
                } else {
                    // What was compiled is gone or refused: start over next time.
                    let _ = std::fs::remove_file(&marker);
                    self.blocker_note = format!("failed: {note}");
                }
                eprintln!("blocker: {}", self.blocker_note);
            }
            Ev::Source { uri, text } => {
                // A new tab holding the text, in the browser's own colours.
                let c = |r: gpui::Rgba| format!("#{:02x}{:02x}{:02x}", (r.r * 255.0) as u8, (r.g * 255.0) as u8, (r.b * 255.0) as u8);
                let t = &self.theme;
                let body = web::source_html(&text);
                let (tag, attr, val, note) = if t.dark { ("#ff8f7a", "#f0c674", "#9fd6a0", "#8a8a8a") } else { ("#b5321f", "#8a5a00", "#2a7a33", "#888888") };
                let page = format!(
                    "<!doctype html><meta charset=utf-8><title>Source of {h}</title><style>html{{background:{g};color:{i}}}body{{margin:0;padding:14px 0;font:13px/1.55 'Noto Sans Mono',monospace;counter-reset:l}}\
                     .l{{display:flex;min-height:1.55em;white-space:pre-wrap;word-break:break-all;tab-size:4;padding-right:22px}}.l>span{{flex:1;min-width:0}}.l:hover{{background:{hv}}}\
                     .l::before{{counter-increment:l;content:counter(l);flex:none;width:4.5em;padding-right:1.2em;text-align:right;color:{i3};user-select:none}}\
                     .t{{color:{tag}}}.a{{color:{attr}}}.v{{color:{val}}}.c{{color:{note};font-style:italic}}.d{{color:{i3}}}</style>{body}",
                    h = web::split_uri(&uri).0, g = c(t.ground), i = c(t.ink), i3 = c(t.ink3), hv = format!("{}0f", c(t.ink))
                );
                self.new_tab(Some("about:blank".into()), cx);
                let id = self.current;
                self.engine.send(Cmd::Html(id, page));
            }
            Ev::SiteInfo { id, issuer, expires, faulty, has_cert } => {
                if id == self.current {
                    self.site_cert = Some((issuer, expires, faulty, has_cert));
                }
            }
            Ev::SiteCookies { id, count } => {
                if id == self.current {
                    self.site_cookies = Some(count);
                }
            }
            Ev::CloseRequest(id) => self.close_tab(id, cx),
            Ev::Found { id, count } => {
                if id == self.current {
                    self.found = Some(count);
                }
            }
            Ev::Fullscreen(id, on) => {
                if id == self.current {
                    self.fullscreen = on;
                    let win = self.win;
                    let _ = cx.update_window(win, |_, w, _| {
                        if w.is_fullscreen() != on {
                            w.toggle_fullscreen();
                        }
                    });
                }
            }
            Ev::Permission { id, what, .. } => {
                let host = self.tabs.iter().find(|x| x.id == id).map(|x| web::split_uri(&x.uri).0).unwrap_or_default();
                match self.sites.get(&host, sites::kind_of(&what)) {
                    // Decided before for this site: no question.
                    Some(allow) => self.engine.send(Cmd::Permission { id, allow }),
                    None if id == self.current => self.permission = Some((id, what)),
                    None => self.engine.send(Cmd::Permission { id, allow: false }),
                }
            }
            Ev::MediaOff => {
                if !self.media_said {
                    self.media_said = true;
                    self.say("Audio and video are off: install gst-plugins-base and gst-plugins-good", cx);
                }
            }
            Ev::Crashed(id) => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.loading = false;
                    tab.crashed = true;
                }
                self.say("That page stopped working. Reload it to try again.", cx);
            }
        }
        cx.notify();
    }

    // ── the command field ────────────────────────────────────────────────
    fn open_palette(&mut self, prefill: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.address.update(cx, |a, cx| {
            a.set_text(prefill, cx);
            a.select_everything(cx);
        });
        self.editing = true;
        self.completion = None;
        self.sel = 0;
        self.menu = None;
        self.gear = false;
        window.focus(&self.address.read(cx).focus_handle.clone());
        cx.notify();
    }

    fn close_palette(&mut self, cx: &mut Context<Self>) {
        self.editing = false;
        self.want_page = true;
        cx.notify();
    }

    fn open_current_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let uri = self.cur().map(|t| t.uri.clone()).unwrap_or_default();
        let text = if web::is_newtab(&uri) { String::new() } else { uri };
        self.open_palette(&text, window, cx);
    }

    /// Finish what is being typed from a site used often.
    fn finish_address(&mut self, cx: &mut Context<Self>) {
        self.completion = None;
        if !self.prefs.suggestions {
            return;
        }
        let Some(typed) = self.address.read(cx).typed_at_end() else { return };
        // A bookmark's keyword and the browser's own pages mean what they say.
        if self.bookmarks.by_keyword(&typed).is_some() || internal_page(&typed).is_some() {
            return;
        }
        let visits: Vec<(&str, u32, u64)> = self.history.iter().map(|(u, _, at)| (u.as_str(), complete::count_of(u), *at)).collect();
        let marked: Vec<&str> = self.bookmarks.items.iter().map(|i| i.url.as_str()).collect();
        let Some(c) = complete::find(&typed, &visits, &marked, now_secs()) else { return };
        let rest = c.full[typed.len()..].to_string();
        if !rest.is_empty() {
            self.address.update(cx, |a, cx| a.complete(&rest, cx));
        }
        self.completion = Some(c);
    }

    /// The rows under the field: what it would do, then tabs and pages that match.
    fn suggestions(&self, cx: &Context<Self>) -> Vec<Sugg> {
        use std::hash::{Hash, Hasher};
        let q = self.address.read(cx).text();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let done = self.completion.as_ref().filter(|c| c.full == q);
        (&q, done.map(|c| &c.typed), self.current, self.prefs.suggestions, self.history.len(), self.history.last().map(|x| x.2), self.bookmarks.items.len()).hash(&mut h);
        for t in &self.tabs {
            (t.id, &t.title, &t.uri).hash(&mut h);
        }
        let key = h.finish();
        if let Some((k, rows)) = self.sugg_memo.borrow().as_ref() {
            if *k == key {
                return rows.clone();
            }
        }
        // Completed: Enter goes to the site, and the rest of the list is about what was typed.
        let rows = match done {
            Some(c) => {
                let mut rows = self.make_suggestions(c.typed.clone());
                let title = self.history.iter().find(|h| h.0 == c.url).map(|h| h.1.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| web::split_uri(&c.url).0);
                rows.retain(|r| !matches!(&r.act, Act::Go(u) if u.trim_end_matches('/') == c.url.trim_end_matches('/')));
                rows.insert(0, Sugg { label: title, sub: c.url.clone(), act: Act::Go(c.url.clone()) });
                rows.truncate(9);
                rows
            }
            None => self.make_suggestions(q),
        };
        *self.sugg_memo.borrow_mut() = Some((key, rows.clone()));
        rows
    }

    fn make_suggestions(&self, q: String) -> Vec<Sugg> {
        let ql = q.trim().to_lowercase();
        let mut out = vec![];
        if !ql.is_empty() {
            let url = web::normalize(&q);
            let searching = web::is_search(&url);
            // A bookmark's keyword (and what follows it, for its "%s") opens it.
            let mut words = q.trim().splitn(2, char::is_whitespace);
            let (kw, rest) = (words.next().unwrap_or(""), words.next().unwrap_or("").trim());
            if let Some(it) = self.bookmarks.by_keyword(kw) {
                let to = if it.url.contains("%s") { it.url.replace("%s", &glib::uri_escape_string(rest, None::<&str>, false)) } else { it.url.clone() };
                let name = if it.title.is_empty() { web::split_uri(&it.url).0 } else { it.title.clone() };
                out.push(Sugg { label: if rest.is_empty() { name } else { format!("{name}: {rest}") }, sub: format!("Keyword “{}”", it.keyword), act: Act::Go(to) });
            }
            // The browser's own pages: by address ("about:settings"), or by a word of their name.
            if let Some(k) = internal_page(&q) {
                let (name, _) = page_name(k);
                out.push(Sugg { label: name.to_string(), sub: format!("Open the browser's {}", name.to_lowercase()), act: Act::Page(k) });
            } else {
                out.push(Sugg { label: if searching { format!("Search for “{}”", q.trim()) } else { format!("Go to {}", web::split_uri(&url).0) }, sub: if searching { self.prefs.search_name() } else { url.clone() }, act: Act::Go(url) });
                if ql.len() >= 3 && !ql.contains(' ') && !ql.contains('.') {
                    for k in [0u8, 1, 2, 3] {
                        let (name, _) = page_name(k);
                        if name.to_lowercase().starts_with(&ql) {
                            out.push(Sugg { label: name.to_string(), sub: format!("about:{}", name.to_lowercase()), act: Act::Page(k) });
                        }
                    }
                }
            }
        }
        for t in &self.tabs {
            let title = if t.title.is_empty() { web::split_uri(&t.uri).0 } else { t.title.clone() };
            if ql.is_empty() || title.to_lowercase().contains(&ql) || t.uri.to_lowercase().contains(&ql) {
                if t.id != self.current || !ql.is_empty() {
                    out.push(Sugg { label: title, sub: "Switch to this tab".into(), act: Act::Tab(t.id) });
                }
            }
        }
        if !ql.is_empty() && self.prefs.suggestions {
            for (u, title) in self.bookmarks.all().iter().filter(|(u, title)| u.to_lowercase().contains(&ql) || title.to_lowercase().contains(&ql)).take(3) {
                out.push(Sugg { label: if title.is_empty() { web::split_uri(u).0 } else { title.clone() }, sub: format!("Bookmark · {u}"), act: Act::Go(u.clone()) });
            }
            // Sites that start with it first, then the most used; each page once.
            let mut seen: HashSet<&str> = HashSet::new();
            let mut hits: Vec<&(String, String, u64)> = self.history.iter().filter(|(u, title, _)| !self.tabs.iter().any(|t| &t.uri == u) && (u.to_lowercase().contains(&ql) || title.to_lowercase().contains(&ql))).collect();
            let now = now_secs();
            let rank = |h: &(String, String, u64)| (web::split_uri(&h.0).0.to_lowercase().starts_with(&ql), complete::score(&h.0, h.2, now));
            hits.sort_by(|a, b| {
                let (a, b) = (rank(a), rank(b));
                b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1))
            });
            for (u, title, _) in hits.into_iter().filter(|h| seen.insert(h.0.as_str())).take(5) {
                out.push(Sugg { label: if title.is_empty() { web::split_uri(u).0 } else { title.clone() }, sub: u.clone(), act: Act::Go(u.clone()) });
            }
        }
        out.truncate(9);
        out
    }

    /// Load an address in the tab in view; a page of the browser's own (Settings, a PDF) has no web view to
    /// load it into, so it opens in a new tab.
    /// The page is captured: make the PDF off the main thread, save it in Downloads and open it in the viewer.
    fn finish_capture(&mut self, id: u64, w: i32, h: i32, stride: usize, bgra: Vec<u8>, json: String, cx: &mut Context<Self>) {
        let uri = self.tabs.iter().find(|t| t.id == id).map(|t| t.uri.clone()).unwrap_or_default();
        let dir = std::path::PathBuf::from(self.prefs.downloads_dir());
        let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
        std::thread::spawn(move || {
            let made = pagepdf::build(w, h, stride, &bgra, &json).and_then(|(title, pdf)| {
                let _ = std::fs::create_dir_all(&dir);
                let stem: String = title.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
                let stem = if stem.is_empty() { "page".to_string() } else { stem.chars().take(80).collect() };
                let mut path = dir.join(format!("{stem}.pdf"));
                let mut n = 1;
                while path.exists() {
                    path = dir.join(format!("{stem} ({n}).pdf"));
                    n += 1;
                }
                std::fs::write(&path, pdf).ok()?;
                Some(path.to_string_lossy().to_string())
            });
            let _ = tx.send(made);
        });
        cx.spawn(async move |this, cx| {
            let path = rx.await.ok().flatten();
            let _ = this.update(cx, |b: &mut Browser, cx| match path {
                Some(p) => {
                    b.say(&format!("Saved to {p}"), cx);
                    b.open_pdf_tab(id, p, uri, cx);
                }
                None => b.say("Couldn't make a PDF of this page", cx),
            });
        })
        .detach();
    }

    /// Dropped from another app: links open (on the page, in its tab; elsewhere, in new tabs); files
    /// dropped on a page go to it first (an upload), and those it does not take open in tabs.
    fn dropped(&mut self, paths: Vec<std::path::PathBuf>, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let pb = self.page_bounds.get();
        let on_page = pb.contains(&at) && !self.settings_open && !self.ov_open && !self.history_open && !self.bm_open && !self.pw_open && !self.dlp_open && !self.pdf_current();
        let (links, files): (Vec<String>, Vec<std::path::PathBuf>) = {
            let mut l = vec![];
            let mut f = vec![];
            for p in paths {
                let s = p.to_string_lossy().to_string();
                if s.starts_with("http://") || s.starts_with("https://") { l.push(s) } else { f.push(p) }
            }
            (l, f)
        };
        let id = self.current;
        let web_page = self.tabs.iter().any(|t| t.id == id && !t.internal && !t.lazy && t.uri.starts_with("http"));
        for (i, l) in links.into_iter().enumerate() {
            if on_page && i == 0 && web_page {
                self.engine.send(Cmd::Load(id, l));
            } else {
                self.new_tab(Some(l), cx);
            }
        }
        if files.is_empty() {
            cx.notify();
            return;
        }
        if on_page && web_page {
            // Read here (not too large), handed over in the page's own pixels.
            const MAX: u64 = 40 << 20;
            let mut list = vec![];
            for p in &files {
                let small = std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX);
                if !small {
                    continue;
                }
                if let Ok(bytes) = std::fs::read(p) {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    list.push((p.to_string_lossy().to_string(), name.clone(), mime_of(&name).to_string(), glib::base64_encode(&bytes).to_string()));
                }
            }
            if list.len() == files.len() {
                let zoom = self.tabs.iter().find(|t| t.id == id).map(|t| t.zoom).unwrap_or(1.0).max(0.1);
                let x = f64::from(f32::from(at.x - pb.origin.x)) / zoom;
                let y = f64::from(f32::from(at.y - pb.origin.y)) / zoom;
                self.engine.send(Cmd::DropFiles { id, x, y, files: list });
                return;
            }
        }
        for p in files {
            self.new_tab(Some(format!("file://{}", p.to_string_lossy())), cx);
        }
    }

    /// A right click on the tab strip (not on a tab, a group or a bookmark) opens its menu.
    fn strip_menu_on(&mut self, d: gpui::Stateful<gpui::Div>, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        d.on_mouse_down(MouseButton::Right, cx.listener(|b, e: &MouseDownEvent, _w, cx| {
            if b.menu.is_none() && b.gmenu.is_none() && b.bk_menu.is_none() && b.bar_menu.is_none() {
                b.editing = false;
                b.strip_menu = Some(e.position);
                cx.notify();
            }
        }))
    }

    /// The tab strip's menu, as Firefox has it.
    fn strip_rows(&mut self) -> Vec<(String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>)> {
        type Row = (String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>);
        let off = |on: bool, s: &str| if on { s.to_string() } else { format!("~{s}") };
        let id = self.current;
        let web_page = self.tabs.iter().any(|x| x.id == id && !x.internal && !web::is_newtab(&x.uri) && !x.uri.is_empty());
        let marked = self.tabs.iter().any(|x| x.id == id && self.bookmarks.has(&x.uri));
        let side = self.layout == Layout::Side;
        let bar = self.prefs.bookmarks_bar;
        let mut rows: Vec<Row> = vec![
            ("New tab".into(), Box::new(|b, cx| b.new_tab(None, cx))),
            ("-".into(), Box::new(|_b, _cx| {})),
            ("Reload selected tab".into(), Box::new(move |b, _cx| b.engine.send(Cmd::Reload(id)))),
            (off(web_page, if marked { "Edit bookmark…" } else { "Bookmark selected tab…" }), Box::new(move |b, cx| {
                let (uri, title) = b.cur().map(|x| (x.uri.clone(), x.title.clone())).unwrap_or_default();
                if b.bookmarks.has(&uri) { b.open_bm_form(Some(&uri), "", "", cx) } else { b.open_bm_form(None, &uri, &title, cx) }
            })),
            (off(closed_any(), "Reopen closed tab"), Box::new(|b, cx| b.reopen_closed(cx))),
            ("All tabs…".into(), Box::new(|b, cx| b.open_overview(cx))),
            (off(!self.duplicates().is_empty(), "Close duplicate tabs"), Box::new(|b, cx| b.close_duplicates(cx))),
            ("-".into(), Box::new(|_b, _cx| {})),
        ];
        // Arc and Zen keep their tabs in the sidebar.
        if self.style != Style::Arc {
            rows.push((if side { "Turn off vertical tabs".into() } else { "Turn on vertical tabs".into() }, Box::new(move |b, cx| b.set_layout(if side { Layout::Bar } else { Layout::Side }, cx))));
        }
        let what = if self.style == Style::Arc { "favorites" } else { "the bookmarks bar" };
        rows.push((format!("{} {what}", if bar { "Hide" } else { "Show" }), Box::new(move |b, cx| b.set_prefs(|p| p.bookmarks_bar = !bar, cx))));
        rows.push(("-".into(), Box::new(|_b, _cx| {})));
        rows.push(("Customize…".into(), Box::new(|b, cx| b.open_settings_tab(cx))));
        rows
    }

    /// Picture-in-picture for this tab's video (or, already, back to the tab).
    fn toggle_pip(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.pip.as_ref().is_some_and(|p| p.0 == id) {
            return self.stop_pip(true, true, cx);
        }
        if self.pip.is_some() {
            self.stop_pip(false, true, cx);
        }
        self.engine.send(Cmd::Pip { id, on: true });
    }

    fn open_pip(&mut self, id: u64, w: f64, h: f64, cx: &mut Context<Self>) {
        if !self.tabs.iter().any(|t| t.id == id) {
            return;
        }
        let me = cx.entity().downgrade();
        let theme = self.theme;
        // Opened outside this update: the new window reads this browser as it is first drawn.
        cx.defer(move |cx| {
            let opened = pip::open(me.clone(), id, w, h, theme, cx);
            let _ = me.update(cx, |b, cx| {
                match opened {
                    Some((win, view)) => {
                        b.pip = Some((id, win, view));
                        b.engine.send(Cmd::Visible(id, true));
                    }
                    None => b.engine.send(Cmd::Pip { id, on: false }),
                }
                cx.notify();
            });
        });
    }

    /// Picture-in-picture over: the video back in its page (and, `back`, that tab in front). `close`:
    /// the small window too (not when it is closing by itself).
    fn stop_pip(&mut self, back: bool, close: bool, cx: &mut Context<Self>) {
        let Some((id, win, _)) = self.pip.take() else { return };
        self.engine.send(Cmd::Pip { id, on: false });
        if id != self.current {
            self.engine.send(Cmd::Visible(id, false));
        }
        if close {
            cx.defer(move |cx| {
                let _ = win.update(cx, |_, w, _| w.remove_window());
            });
        }
        if back && self.tabs.iter().any(|t| t.id == id) {
            self.select(id, cx);
            let me = self.win;
            cx.defer(move |cx| {
                let _ = me.update(cx, |_, w, _| w.activate_window());
            });
        }
        cx.notify();
    }

    /// A bookmarklet: its script, run on the page in view (as if it were the page's own).
    fn run_bookmarklet(&mut self, u: &str, cx: &mut Context<Self>) {
        let id = self.current;
        let web_page = self.tabs.iter().any(|t| t.id == id && !t.internal && !t.pdf && !web::is_newtab(&t.uri) && !t.uri.is_empty());
        if !web_page {
            self.say("Bookmarklets run on a web page", cx);
            return;
        }
        let code = &u["javascript:".len()..];
        let code = glib::uri_unescape_string(code, None::<&str>).map(|g| g.to_string()).unwrap_or_else(|| code.to_string());
        self.engine.send(Cmd::RunJs(id, code));
        self.editing = false;
        self.want_page = true;
        cx.notify();
    }

    /// The page as it is, with its pictures and styles, in one file in Downloads (named after its
    /// title); it shows in the downloads list.
    fn save_page(&mut self, cx: &mut Context<Self>) {
        let id = self.current;
        let Some(tab) = self.tabs.iter().find(|t| t.id == id) else { return };
        if tab.pdf {
            self.say("Use the PDF's own Save (in its toolbar)", cx);
            return;
        }
        if tab.internal || web::is_newtab(&tab.uri) || !tab.uri.starts_with("http") && !tab.uri.starts_with("file") {
            self.say("This page can't be saved", cx);
            return;
        }
        let base = if tab.title.trim().is_empty() { web::split_uri(&tab.uri).0 } else { tab.title.trim().to_string() };
        let clean: String = base.chars().map(|c| if c == '/' || c == '\\' || c.is_control() || ":*?\"<>|".contains(c) { '_' } else { c }).collect::<String>().trim().chars().take(80).collect();
        let clean = if clean.is_empty() { "page".to_string() } else { clean };
        let dir = std::path::PathBuf::from(self.prefs.downloads_dir());
        let _ = std::fs::create_dir_all(&dir);
        let mut path = dir.join(format!("{clean}.mhtml"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{clean} ({n}).mhtml"));
            n += 1;
        }
        self.say("Saving the page…", cx);
        self.engine.send(Cmd::SavePage(id, path.to_string_lossy().to_string()));
    }

    fn print_page(&mut self, cx: &mut Context<Self>) {
        if self.pdf_current() {
            self.pdf_print(cx);
            return;
        }
        let id = self.current;
        if self.tabs.iter().any(|t| t.id == id && t.internal) || self.tabs.iter().any(|t| t.id == id && web::is_newtab(&t.uri)) {
            return;
        }
        self.say("Making a PDF of this page…", cx);
        self.engine.send(Cmd::Capture(id));
    }

    fn tab_drag_start(&mut self, id: u64, pos: gpui::Point<Pixels>) {
        let slot = self.tab_bounds.borrow().get(&id).copied().unwrap_or(Bounds { origin: pos, size: gpui::size(px(1.0), px(1.0)) });
        let pinned_tile = self.layout == Layout::Side && self.tabs.iter().any(|t| t.id == id && t.pinned);
        let across = self.layout == Layout::Bar || pinned_tile;
        self.tab_drag = Some(TabDrag { id, moved: false, start: pos, cur: pos, slot, grab: pos - slot.origin, across, detached: false, card: None, screen: None, hint_to: None, hint_asked: std::time::Instant::now() });
    }

    /// A press that dragged a tab and let go is not a click on it.
    fn dragged_recently(&self) -> bool {
        self.tab_drag.as_ref().is_some_and(|d| d.moved) || self.tab_drag_ended.elapsed() < Duration::from_millis(250)
    }

    /// Where the tabs are on screen, for dragging: each tab reports its place in the row (without the
    /// offset it is drawn at while it moves).
    fn drag_probe(&self, id: u64, off: (f32, f32)) -> impl IntoElement {
        let map = self.tab_bounds.clone();
        canvas(move |mut b: Bounds<Pixels>, _w, _c| {
            b.origin.x -= px(off.0);
            b.origin.y -= px(off.1);
            map.borrow_mut().insert(id, b);
        }, |_, _, _, _| {}).absolute().size_full()
    }

    /// Where a tab is drawn, away from its place: the one being dragged under the pointer; the others
    /// sliding to their new places. And whether it is the one lifted (drawn over the rest).
    fn tab_offset(&mut self, id: u64) -> ((f32, f32), bool) {
        if let Some(d) = self.tab_drag.as_ref().filter(|d| d.id == id && d.moved) {
            if d.detached {
                return ((0.0, 0.0), false);
            }
            let want = d.cur - d.grab - d.slot.origin;
            let (wx, wy) = (f32::from(want.x), f32::from(want.y));
            // Across the row it follows; the other way it gives a little, as a hint it can come out.
            let damp = |v: f32| (v * 0.3).clamp(-14.0, 14.0);
            let (x, y) = if d.across { (wx, damp(wy)) } else { (damp(wx), wy) };
            self.springs.snap(&format!("tx{id}"), x as f64);
            self.springs.snap(&format!("ty{id}"), y as f64);
            return ((x, y), true);
        }
        // A tab coming from another window: the ones from where it would go part to make room for it.
        let (gx, gy) = match (self.drop_hint, self.drop_at.get(), self.tabs.iter().position(|t| t.id == id)) {
            (Some(_), Some(at), Some(i)) if i >= at && !self.tabs[i].pinned => if self.layout == Layout::Side { (0.0, DROP_GAP_SIDE) } else { (DROP_GAP, 0.0) },
            _ => (0.0, 0.0),
        };
        let x = self.springs.get(&format!("tx{id}"), gx as f64, 330.0, 0.82) as f32;
        let y = self.springs.get(&format!("ty{id}"), gy as f64, 330.0, 0.82) as f32;
        ((x, y), false)
    }

    fn tab_drag_move(&mut self, pos: gpui::Point<Pixels>, pressed: Option<MouseButton>, cx: &mut Context<Self>) {
        let Some(d) = self.tab_drag.as_mut() else { return };
        if pressed != Some(MouseButton::Left) {
            self.drag_hint(true, cx);
            if let Some(c) = self.tab_drag.take().and_then(|d| d.card) {
                dragcard::close(c, cx);
            }
            cx.notify();
            return;
        }
        d.cur = pos;
        if !d.moved {
            let dx = f32::from(pos.x - d.start.x).abs();
            let dy = f32::from(pos.y - d.start.y).abs();
            if dx + dy < 6.0 {
                return;
            }
            d.moved = true;
        }
        // Pulled away from the row.
        let c = d.slot.center();
        let off = if d.across { f32::from(pos.y - c.y).abs() } else { f32::from(pos.x - c.x).abs() - f32::from(d.slot.size.width) / 2.0 };
        let can_go = self.tabs.len() > 1 || windows::count() > 1;
        let d = self.tab_drag.as_mut().unwrap();
        d.detached = can_go && off > if d.across { 58.0 } else { 50.0 };
        if d.detached {
            self.drag_card(cx);
            self.drag_hint(false, cx);
            cx.notify();
            return;
        }
        if let Some(c) = d.card.take() {
            dragcard::close(c, cx);
        }
        let id = d.id;
        self.drag_hint(true, cx);
        let d = self.tab_drag.as_mut().unwrap();
        // Its middle over another tab: they change places, the other sliding over.
        let mid = d.cur - d.grab + gpui::point(d.slot.size.width / 2.0, d.slot.size.height / 2.0);
        let target = self.tab_bounds.borrow().iter().find(|(tid, b)| **tid != id && b.contains(&mid)).map(|(t, b)| (*t, *b));
        let (Some((to_id, tb)), Some(from)) = (target, self.tabs.iter().position(|t| t.id == id)) else { cx.notify(); return };
        let Some(to) = self.tabs.iter().position(|t| t.id == to_id) else { return };
        if self.tabs[from].pinned != self.tabs[to].pinned {
            cx.notify();
            return;
        }
        let d = self.tab_drag.as_mut().unwrap();
        let across = d.across;
        let (sw, sh) = (f32::from(d.slot.size.width), f32::from(d.slot.size.height));
        let right = to > from;
        // The ones passed each move by the dragged tab's place.
        let shift = if across { sw + 3.0 } else { sh + 2.0 };
        let passed: Vec<u64> = if right { self.tabs[from + 1..=to].iter().map(|t| t.id).collect() } else { self.tabs[to..from].iter().map(|t| t.id).collect() };
        // Its new place: where the one it passed began (or ended).
        if across {
            d.slot.origin.x = if right { tb.origin.x + tb.size.width - px(sw) } else { tb.origin.x };
            if self.layout == Layout::Side {
                d.slot.origin.y = tb.origin.y;
            }
        } else {
            d.slot.origin.y = if right { tb.origin.y + tb.size.height - px(sh) } else { tb.origin.y };
        }
        for p in passed {
            let key = if across { format!("tx{p}") } else { format!("ty{p}") };
            let now = self.springs.value(&key) as f32;
            self.springs.snap(&key, (now + if right { shift } else { -shift }) as f64);
        }
        let group = self.tabs[to].group;
        let mut tab = self.tabs.remove(from);
        tab.group = group;
        self.tabs.insert(to, tab);
        self.normalize_groups();
        self.save();
        cx.notify();
    }

    /// The card of the tab pulled out, over every window: made as it comes out, then kept under the
    /// pointer.
    fn drag_card(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.tab_drag.as_mut() else { return };
        let local = (f32::from(d.cur.x) as f64, f32::from(d.cur.y) as f64);
        let screen = *d.screen.get_or_insert_with(|| dragcard::screen_of(local));
        let Some((off, corner)) = screen else { return };
        let at = (local.0 + off.0 - corner.0, local.1 + off.1 - corner.1);
        let grab = (f32::from(d.grab.x), f32::from(d.grab.y));
        if let Some(c) = d.card {
            dragcard::move_to(c, at, grab, cx);
            return;
        }
        let (id, slot) = (d.id, (f32::from(d.slot.size.width), f32::from(d.slot.size.height)));
        let Some(look) = self.card_look(id, slot, grab) else { return };
        let card = dragcard::open(look, self.theme, at, cx).map(|c| c.0);
        if let Some(d) = self.tab_drag.as_mut() {
            d.card = card;
            if card.is_none() {
                d.screen = Some(None);
            }
        }
    }

    /// The window the dragged tab would go into is shown where (asked now and then as it moves); `off`:
    /// it is over no window now (back in its row, or let go).
    fn drag_hint(&mut self, off: bool, cx: &mut Context<Self>) {
        let Some(d) = self.tab_drag.as_mut() else { return };
        let target = if off {
            None
        } else {
            if d.hint_asked.elapsed() < std::time::Duration::from_millis(45) {
                return;
            }
            d.hint_asked = std::time::Instant::now();
            self.window_under_pointer(cx)
        };
        let Some(d) = self.tab_drag.as_mut() else { return };
        let old = d.hint_to.take();
        if let Some((w, _)) = &target {
            d.hint_to = Some(w.clone());
        }
        if let Some(o) = old {
            if target.as_ref().is_none_or(|(w, _)| w.entity_id() != o.entity_id()) {
                let _ = o.update(cx, |b, cx| {
                    b.drop_hint = None;
                    b.drop_at.set(None);
                    cx.notify();
                });
            }
        }
        if let Some((w, at)) = target {
            let _ = w.update(cx, |b, cx| {
                if b.drop_hint != Some(at) {
                    b.drop_hint = Some(at);
                    cx.notify();
                }
            });
        }
    }

    /// The mark of where an incoming tab goes (as move_tab_at puts it): the tabs part there (see
    /// tab_offset) and a slim line of the accent stands in the gap, softly lit. Placed when the tabs'
    /// places are known (as it is painted).
    fn drop_mark(&mut self, at: gpui::Point<Pixels>) -> gpui::AnyElement {
        let t = self.theme;
        let side = self.layout == Layout::Side;
        let tabs: Vec<(u64, bool)> = self.tabs.iter().map(|x| (x.id, x.pinned)).collect();
        let map = self.tab_bounds.clone();
        let cell = self.drop_at.clone();
        let v = quick(self.springs.enter("e:drophint", 240.0, 0.0) as f32);
        // How far the gap has opened (the tabs after it slide on springs).
        let open = self.tabs.get(self.drop_at.get().unwrap_or(usize::MAX)).map(|x| {
            let k = if side { format!("ty{}", x.id) } else { format!("tx{}", x.id) };
            self.springs.value(&k) as f32
        });
        canvas(|_, _, _| {}, move |_, _, window, _| {
            let bounds = map.borrow();
            let place = tabs.iter().position(|(id, pinned)| !pinned && bounds.get(id).is_some_and(|r| if side { at.y < r.center().y } else { at.x < r.center().x }));
            if cell.get() != place {
                cell.set(place);
                window.refresh();
            }
            let r = match place {
                Some(i) => bounds.get(&tabs[i].0).copied().map(|r| (r, false)),
                None => tabs.iter().rev().filter(|(_, p)| !p).find_map(|(id, _)| bounds.get(id).copied()).map(|r| (r, true)),
            };
            let Some((r, after)) = r else { return };
            let gap = if after { 0.0 } else { open.unwrap_or(0.0).max(0.0) };
            // The middle of the room between the tab before and the one after.
            let line = if side {
                let y = if after { r.origin.y + r.size.height + px(1.0) } else { r.origin.y - px(1.0) + px(gap / 2.0) };
                Bounds { origin: gpui::point(r.origin.x + px(10.0), y - px(1.0)), size: gpui::size(r.size.width - px(20.0), px(2.0)) }
            } else {
                let x = if after { r.origin.x + r.size.width + px(1.5) } else { r.origin.x - px(1.5) + px(gap / 2.0) };
                let inset = r.size.height * 0.2;
                Bounds { origin: gpui::point(x - px(1.0), r.origin.y + inset), size: gpui::size(px(2.0), r.size.height - inset * 2.0) }
            };
            let halo = Bounds { origin: line.origin - gpui::point(px(3.0), px(3.0)), size: line.size + gpui::size(px(6.0), px(6.0)) };
            window.paint_quad(gpui::fill(halo, with_alpha(t.accent, 0.16 * v)).corner_radii(px(5.0)));
            window.paint_quad(gpui::fill(line, with_alpha(t.accent, 0.95 * v)).corner_radii(px(1.0)));
        })
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    /// How a tab looks in its row, lifted (for the card of it dragged over the screen).
    fn card_look(&mut self, id: u64, size: (f32, f32), grab: (f32, f32)) -> Option<dragcard::Look> {
        let t = self.theme;
        let tab = self.tabs.iter().find(|x| x.id == id)?;
        let title = Self::label_of(tab);
        let (uri, private, internal, pinned) = (tab.uri.clone(), tab.private, tab.internal, tab.pinned);
        let active = id == self.current;
        let side = self.layout == Layout::Side;
        let icon = if internal {
            let glyph = if self.pdfs.values().any(|p| p.uri == uri) { "file" } else if uri.contains("//passwords") { "lock" } else if uri.contains("//downloads") { "download" } else if uri.contains("//history") { "timer" } else { "settings" };
            dragcard::Icon::Glyph(glyph, false)
        } else if private {
            dragcard::Icon::Glyph("lock", true)
        } else {
            let host = web::split_uri(&uri).0;
            match (!host.is_empty()).then(|| self.icons.get(&host).cloned().flatten()).flatten() {
                Some(ri) => dragcard::Icon::Image(ri),
                None => dragcard::Icon::Letter(title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into())),
            }
        };
        let bg = lifted_bg(&t);
        Some(if side && pinned {
            dragcard::Look { size, grab, radius: t.r_sm + 2.0, pad_x: 0.0, gap: 0.0, icon, icon_size: 26.0, icon_radius: 7.0, title: None, title_px: 0.0, centered: true, underline: None, close: false, border: true, bg }
        } else if side {
            let small = size.0 < 60.0;
            dragcard::Look { size, grab, radius: t.r_sm, pad_x: if small { 0.0 } else { 8.0 }, gap: 10.0, icon, icon_size: 16.0, icon_radius: 4.0, title: (!small).then_some(title), title_px: 12.5, centered: small, underline: None, close: !small, border: false, bg }
        } else {
            dragcard::Look { size, grab, radius: t.r_sm - 1.0, pad_x: 10.0, gap: 7.0, icon, icon_size: 16.0, icon_radius: 4.0, title: (!pinned).then_some(title), title_px: 12.0, centered: pinned, underline: active.then_some(if pinned { (7.0, 7.0) } else { (9.0, 9.0) }), close: !pinned, border: true, bg }
        })
    }

    fn tab_drag_end(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_hint(true, cx);
        let Some(mut d) = self.tab_drag.take() else { return };
        if let Some(c) = d.card.take() {
            dragcard::close(c, cx);
        }
        if !d.moved {
            return;
        }
        self.tab_drag_ended = std::time::Instant::now();
        self.hovered = None;
        if !d.detached {
            // It settles into its place.
            cx.notify();
            return;
        }
        let id = d.id;
        // Over another of these windows (Hyprland says where windows are): into its tabs there.
        if let Some((w, at)) = self.window_under_pointer(cx) {
            self.move_tab_at(id, Some(w), Some(at), cx);
            return;
        }
        let _ = pos;
        // Anywhere else: a window of its own.
        if self.tabs.len() > 1 {
            self.move_tab(id, None, cx);
        }
        cx.notify();
    }

    /// Another window of this browser under the pointer, and where in it (Hyprland only: it knows
    /// where windows are; a window does not, on Wayland).
    fn window_under_pointer(&self, cx: &mut Context<Self>) -> Option<(gpui::WeakEntity<Browser>, gpui::Point<Pixels>)> {
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        // Asked on Hyprland's socket (no programs started: this is asked as the pointer moves too).
        let run = |a: &[&str]| -> Option<serde_json::Value> { serde_json::from_str(&dragcard::hypr(&format!("j/{}", a[1]))?).ok() };
        let cur = run(&["-j", "cursorpos"])?;
        let clients = run(&["-j", "clients"])?;
        let monitors = run(&["-j", "monitors"])?;
        let (cx_, cy) = (cur["x"].as_f64()?, cur["y"].as_f64()?);
        let shown: Vec<i64> = monitors.as_array()?.iter().flat_map(|m| [m["activeWorkspace"]["id"].as_i64(), m["specialWorkspace"]["id"].as_i64()]).flatten().filter(|i| *i != 0).collect();
        let others = windows::others(self.wid, self.private_win, cx);
        hypr_pick(&clients, &shown, (cx_, cy), &others.iter().filter_map(|(k, _, _)| Some((*k, windows::hypr_addr(*k)?))).collect::<Vec<_>>())
            .and_then(|(k, at)| others.into_iter().find(|o| o.0 == k).map(|o| (o.1, gpui::point(px(at.0 as f32), px(at.1 as f32)))))
    }

    fn toggle_mute(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.muted = !t.muted;
            self.engine.send(Cmd::Mute(id, t.muted));
        }
        cx.notify();
    }

    /// The speaker on a tab that is making sound (or was silenced): a click mutes or unmutes it.
    fn audio_btn(&mut self, id: u64, size: f32, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let tab = self.tabs.iter().find(|x| x.id == id)?;
        if !(tab.audio || tab.muted) {
            return None;
        }
        let muted = tab.muted;
        let t = self.theme;
        let hid: SharedString = format!("au{id}").into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        Some(
            div().id(hid).size(px(size + 8.0)).flex_none().rounded(px((t.r_sm - 4.0).clamp(0.0, 10.0))).bg(if over { t.sel } else { gpui::rgba(0) }).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.toggle_mute(id, cx)))
                .child(icons::icon(if muted { "volumeX" } else { "volume" }, size, if muted { t.ink3 } else { t.ink2 }, t.accent, false, false))
                .into_any_element(),
        )
    }

    /// A link or bookmark clicked: Ctrl (or Super) opens it in a tab behind this one, Shift in a new
    /// window, a plain click here.
    fn open_with(&mut self, u: String, m: &gpui::Modifiers, cx: &mut Context<Self>) {
        if u.starts_with("javascript:") || !(m.control || m.platform || m.shift) {
            return self.go_current(u, cx);
        }
        let private = self.tabs.iter().any(|t| t.id == self.current && t.private);
        if m.control || m.platform {
            let after = self.current;
            self.open_behind(u, private, after, cx);
        } else {
            cx.defer(move |cx| windows::open(windows::Init::Fresh(vec![u], private), cx));
        }
    }

    fn go_current(&mut self, u: String, cx: &mut Context<Self>) {
        if u.starts_with("javascript:") {
            return self.run_bookmarklet(&u, cx);
        }
        if let Some(k) = internal_page(&u) {
            return self.page_here(k, cx);
        }
        if self.tabs.iter().any(|t| t.id == self.current && t.internal) {
            self.new_tab(Some(u), cx);
        } else {
            self.engine.send(Cmd::Load(self.current, u));
        }
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        let rows = self.suggestions(cx);
        let Some(row) = rows.get(self.sel.min(rows.len().saturating_sub(1))) else {
            self.close_palette(cx);
            return;
        };
        match row.act.clone() {
            Act::Go(u) => {
                if !u.is_empty() {
                    self.go_current(u, cx);
                }
            }
            Act::Tab(id) => self.select(id, cx),
            Act::Page(k) => self.page_here(k, cx),
        }
        self.close_palette(cx);
    }

    // ── tab actions ──────────────────────────────────────────────────────
    fn toggle_pin(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
            t.pinned = !t.pinned;
        }
        // Pinned tabs come first, in the order they were pinned.
        let pins: Vec<Tab> = {
            let mut p = vec![];
            let mut i = 0;
            while i < self.tabs.len() {
                if self.tabs[i].pinned && i >= p.len() + 0 && false {
                    i += 1;
                } else {
                    i += 1;
                }
            }
            let _ = &mut p;
            p
        };
        let _ = pins;
        self.tabs.sort_by_key(|t| !t.pinned);
        self.menu = None;
        self.save();
        cx.notify();
    }

    fn duplicate(&mut self, id: u64, cx: &mut Context<Self>) {
        let uri = self.tabs.iter().find(|t| t.id == id).map(|t| t.uri.clone());
        self.menu = None;
        if let Some(u) = uri {
            self.new_tab(Some(u), cx);
        }
    }

    fn close_others(&mut self, id: u64, cx: &mut Context<Self>) {
        let others: Vec<u64> = self.tabs.iter().filter(|t| t.id != id && !t.pinned).map(|t| t.id).collect();
        self.menu = None;
        for o in others {
            self.close_tab(o, cx);
        }
        self.select(id, cx);
    }

    /// An editing command on the page; the system clipboard goes in first for a paste, and a
    /// copy's text comes back out (see Ev::Clipboard).
    fn edit(&mut self, cmd: &'static str, cx: &mut Context<Self>) {
        let id = self.input_target();
        if cmd == "Paste" {
            let item = cx.read_from_clipboard();
            let image = item.as_ref().and_then(|c| {
                c.entries().iter().find_map(|e| match e {
                    gpui::ClipboardEntry::Image(i) => Some((i.format.mime_type(), i.bytes.clone())),
                    _ => None,
                })
            });
            let text = item.and_then(|c| c.text()).unwrap_or_default();
            self.engine.send(Cmd::SetClipboard { text, image });
        }
        if cmd == "Copy" || cmd == "Cut" {
            // The compositor only takes a clipboard write made while handling the key press, so
            // wait (briefly) for the page's answer here.
            let (tx, rx) = std::sync::mpsc::channel();
            self.engine.send(Cmd::EditRead { id, command: cmd, reply: tx });
            if let Ok(Some(text)) = rx.recv_timeout(Duration::from_millis(250)) {
                if !text.is_empty() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }
            }
            return;
        }
        self.engine.send(Cmd::Edit(id, cmd));
    }

    /// Answer the alert, confirm or prompt that is up.
    fn answer_dialog(&mut self, ok: bool, cx: &mut Context<Self>) {
        let Some(d) = self.dialog.take() else { return };
        let text = self.dialog_input.read(cx).text();
        self.engine.send(Cmd::DialogAnswer { id: d.id, ok, text });
        self.want_page = true;
        cx.notify();
    }

    pub fn set_style(&mut self, st: Style, cx: &mut Context<Self>) {
        let was = self.style;
        self.style = st;
        if st == Style::Arc {
            self.layout = Layout::Side;
        } else if was == Style::Arc {
            self.layout = Layout::Bar;
        }
        self.gear = false;
        save_settings(self.layout, self.rail_small, self.style);
        cx.notify();
    }

    fn set_layout(&mut self, l: Layout, cx: &mut Context<Self>) {
        // The Arc style is always a sidebar.
        self.layout = if self.style == Style::Arc { Layout::Side } else { l };
        self.gear = false;
        save_settings(self.layout, self.rail_small, self.style);
        cx.notify();
    }

    fn fold(&mut self, cx: &mut Context<Self>) {
        self.rail_small = !self.rail_small;
        save_settings(self.layout, self.rail_small, self.style);
        cx.notify();
    }

    fn step(&mut self, by: i32, cx: &mut Context<Self>) {
        let n = self.tabs.len() as i32;
        if n == 0 {
            return;
        }
        let at = self.tabs.iter().position(|t| t.id == self.current).unwrap_or(0) as i32;
        let id = self.tabs[((at + by).rem_euclid(n)) as usize].id;
        self.select(id, cx);
    }

    /// Bookmark the page, or take its bookmark away.
    fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.iter().find(|x| x.id == self.current) else { return };
        if web::is_newtab(&t.uri) {
            return;
        }
        let title = if t.title.is_empty() { web::split_uri(&t.uri).0 } else { t.title.clone() };
        let uri = t.uri.clone();
        // Saved at once (in Favorites); the popover is for naming it and choosing where it goes.
        if !self.bookmarks.has(&uri) {
            self.bookmarks.add(&uri, &title, bookmarks::FAVORITES);
        }
        self.open_bookmark_pop(&uri, cx);
    }

    /// The frame round an inspector: a handle to resize it, a title bar with the switch and close,
    /// whichever way it sits (under the page or beside it).
    fn dock_chrome(&self, pane: gpui::AnyElement, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let close_over = self.hov("dock_x");
        let side_over = self.hov("dock_side");
        let right = self.prefs.dock_right;
        let header = div().h(px(28.0)).flex_none().px(px(12.0)).flex().items_center().gap(px(6.0)).bg(t.dialog)
            .child(div().flex_1().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink2).child(if self.dt.is_some() { "Inspector" } else { "Web Inspector" }))
            .child(
                div().id("dock_side").h(px(22.0)).px(px(9.0)).rounded(px(5.0)).flex().items_center().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink2).cursor(CursorStyle::PointingHand)
                    .bg(if side_over { t.sel } else { gpui::rgba(0) })
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("dock_side".into()) } else if b.hov("dock_side") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { let r = !b.prefs.dock_right; b.set_prefs(|p| p.dock_right = r, cx); }))
                    .child(if right { "Move to bottom" } else { "Move to right" }),
            )
            .child(
                div().id("dock_x").size(px(22.0)).rounded(px(5.0)).flex().items_center().justify_center().text_size(px(14.0)).text_color(t.ink2).cursor(CursorStyle::PointingHand)
                    .bg(if close_over { t.sel } else { gpui::rgba(0) })
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("dock_x".into()) } else if b.hov("dock_x") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| b.close_dock(cx)))
                    .child("×"),
            );
        if right {
            // Beside the page: a handle at the left edge, the title bar over the view.
            div().h_full().w(px(self.dock_w)).flex_none().flex().flex_row().border_l_1().border_color(t.rule)
                .child(div().id("dock_handle").h_full().w(px(5.0)).flex_none().cursor(CursorStyle::ResizeColumn)
                    .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.dock_drag = true; cx.notify(); })))
                .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(header).child(pane))
                .into_any_element()
        } else {
            div().w_full().h(px(self.dock_h + 33.0)).flex_none().flex().flex_col().border_t_1().border_color(t.rule)
                .child(div().id("dock_handle").w_full().h(px(5.0)).flex_none().cursor(CursorStyle::ResizeRow)
                    .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.dock_drag = true; cx.notify(); })))
                .child(header)
                .child(pane)
                .into_any_element()
        }
    }

    /// The sites on the start page: bookmarks first, then the ones visited last, each once, with their icons.
    /// The start page, as Settings → Appearance → New tab page has it.
    fn start_page(&self, private: bool) -> String {
        let t = &self.theme;
        let c = |r: gpui::Rgba| format!("#{:02x}{:02x}{:02x}", (r.r * 255.0) as u8, (r.g * 255.0) as u8, (r.b * 255.0) as u8);
        let p = &self.prefs;
        let tiles = if private || p.nt_tiles == 0 { vec![] } else { self.start_tiles() };
        let image = (p.nt_bg == 2).then(|| start_picture(&p.nt_image)).flatten();
        let (ground, ink, ink3, accent) = (c(t.ground), c(t.ink), c(t.ink3), c(t.accent));
        web::newtab_html(&web::NewTab {
            template: &p.search_template(),
            ground: &ground,
            ink: &ink,
            ink3: &ink3,
            accent: &accent,
            tiles: &tiles,
            private,
            bg: p.nt_bg,
            image,
            clock: p.nt_clock,
            greeting: p.nt_greeting.then(first_name),
            search: p.nt_search,
            dark: 0.299 * t.ground.r + 0.587 * t.ground.g + 0.114 * t.ground.b < 0.5,
        })
    }

    fn start_tiles(&self) -> Vec<web::Tile> {
        fn data_icon(host: &str) -> Option<String> {
            let bytes = std::fs::read(icon_dir().join(format!("{}.v2.png", icon_file(host)))).ok()?;
            const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::from("data:image/png;base64,");
            for c in bytes.chunks(3) {
                let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
                out.push(A[(n >> 18) as usize & 63] as char);
                out.push(A[(n >> 12) as usize & 63] as char);
                out.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
                out.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
            }
            Some(out)
        }
        let mut tiles: Vec<web::Tile> = vec![];
        let mut hosts: Vec<String> = vec![];
        let max = self.prefs.nt_count as usize;
        let mut add = |title: &str, url: &str, tiles: &mut Vec<web::Tile>| {
            let host = web::split_uri(url).0;
            if host.is_empty() || hosts.contains(&host) || tiles.len() >= max || !url.starts_with("http") {
                return;
            }
            hosts.push(host.clone());
            let name = if title.trim().is_empty() || title.len() > 40 { host.clone() } else { title.split(['|', '–', '—', '-']).next().unwrap_or(title).trim().to_string() };
            tiles.push(web::Tile { title: if name.is_empty() { host.clone() } else { name }, url: url.to_string(), icon: data_icon(&host) });
        };
        let mut ordered = self.bookmarks.favorites();
        ordered.extend(self.bookmarks.items.iter().filter(|i| i.folder != bookmarks::FAVORITES).cloned());
        for i in &ordered {
            add(&i.title, &i.url, &mut tiles);
        }
        if self.prefs.nt_tiles == 2 {
            for (u, t, _) in &self.history {
                add(t, u, &mut tiles);
            }
        }
        tiles
    }

    /// Ask the page for its article; the answer opens the reader view.
    fn start_reader(&mut self, cx: &mut Context<Self>) {
        let uri = self.tabs.iter().find(|x| x.id == self.current).map(|x| x.uri.clone()).unwrap_or_default();
        if !uri.starts_with("http") {
            self.say("Reader view is for web pages", cx);
            return;
        }
        self.say("Opening reader view…", cx);
        self.engine.send(Cmd::Reader(self.current));
    }

    /// Send an address to Firefox: for sites that need what this browser does not have (paid streaming's DRM).
    fn open_in_firefox(&mut self, uri: &str, cx: &mut Context<Self>) {
        if !uri.starts_with("http") {
            self.say("Nothing to open: this page has no web address", cx);
            return;
        }
        match std::process::Command::new("firefox").arg(uri).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
            Ok(_) => self.say("Opening in Firefox…", cx),
            Err(_) => self.say("Firefox isn't installed", cx),
        }
    }

    /// Get the filter lists (when they are old), turn them into rules, and give them to the engine. A thread of its own: it downloads.
    /// The rules of each site's switches (pop-ups, media, fonts), as they are now.
    fn send_site_rules(&self) {
        let json = if self.prefs.blocker { adblock::site_rules(&self.prefs.block_popups, &self.prefs.block_media, &self.prefs.block_fonts) } else { String::new() };
        self.engine.send(Cmd::SiteRules(json));
    }

    fn start_blocker(&self, force: bool) {
        self.send_site_rules();
        if !self.prefs.blocker {
            self.engine.send(Cmd::BlockerOff);
            self.engine.send(Cmd::GenericHides(Default::default(), vec![], vec![]));
            return;
        }
        let engine = self.engine.clone();
        // Refreshed by itself as each list needs (a few hours to five days), unless that is off (then only when asked, or when a
        // list is missing).
        let max_age = if force || self.prefs.lists_auto { Duration::from_secs(5 * 86400) } else { Duration::from_secs(u64::MAX / 4) };
        let off = self.prefs.block_off.clone();
        let cosmetic_off = self.prefs.cosmetic_off.clone();
        let lists = adblock::chosen(&self.prefs.lists_off, &self.prefs.lists_on, &self.prefs.lists_custom);
        std::thread::spawn(move || {
            let dir = adblock::dir();
            let marker = dir.join("compiled");
            if force {
                let _ = std::fs::remove_file(&marker);
                for c in &lists {
                    let _ = std::fs::remove_file(dir.join(&c.file));
                }
            }
            let (mut texts, changed) = adblock::fetch_chosen(max_age, &lists);
            let mine = adblock::my_filters();
            if !mine.is_empty() {
                texts.push((false, mine.join("\n")));
            }
            {
                let plain: Vec<String> = texts.iter().map(|t| t.1.clone()).collect();
                adblock::set_block_hosts(&plain);
            }
            // What the rules were last made from (the lists, your filters, the sites that are left
            // alone): a change makes them again.
            let key_path = dir.join("off");
            let key = adblock::rules_key(&off, &cosmetic_off, &lists, &mine);
            let same = std::fs::read_to_string(&key_path).unwrap_or_default() == key;
            // The scriptlets (YouTube's ads, anti-adblock walls): made again when the lists change.
            // None on the sites blocking or element hiding is off on.
            let scripts = if changed || !same || adblock::load_scripts().is_none() {
                let mut none: Vec<String> = off.clone();
                none.extend(cosmetic_off.iter().cloned());
                let s = adblock::scriptlet_scripts_off(&adblock::scriptlet_rules_t(&texts), &none);
                adblock::save_scripts(&s);
                s
            } else {
                adblock::load_scripts().unwrap_or_default()
            };
            if !texts.is_empty() {
                engine.send(Cmd::Scriptlets(scripts));
                let plain: Vec<String> = texts.iter().map(|t| t.1.clone()).collect();
                let mut none: Vec<String> = off.clone();
                none.extend(cosmetic_off.iter().cloned());
                engine.send(Cmd::GenericHides(adblock::generic_keyed(&plain), none, adblock::generic_lazy(&plain)));
            }
            if texts.is_empty() || (!changed && same && marker.exists()) {
                engine.send(Cmd::BlockerLoad);
                return;
            }
            let plain: Vec<String> = texts.into_iter().map(|t| t.1).collect();
            let (json, n) = adblock::convert_full(&plain, &off, &cosmetic_off);
            let _ = std::fs::write(&marker, format!("{n}"));
            let _ = std::fs::write(&key_path, &key);
            engine.send(Cmd::BlockerSet(json));
        });
    }

    /// Which view the keyboard is for: the page, or the inspector when that was clicked last.
    fn input_target(&self) -> u64 {
        match (&self.dock, self.dock_focus) {
            (Some(d), true) => d.id,
            _ => self.current,
        }
    }

    fn close_dock(&mut self, cx: &mut Context<Self>) {
        self.close_native_inspector(cx);
        if let Some(d) = self.dock.take() {
            self.engine.send(Cmd::Close(d.id));
            if let Some((ri, _, _)) = d.image {
                self.drop_image(ri, cx);
            }
        }
        self.dock_focus = false;
        self.want_page = true;
        cx.notify();
    }

    /// Turn developer tools on and start the browser again: tabs come back as they were, and the
    /// inspector opens on the page that is showing (`--inspect`).
    fn enable_devtools_and_restart(&mut self, cx: &mut Context<Self>) {
        self.say("Turning on developer tools: restarting…", cx);
        self.prefs.inspector = true;
        self.prefs.save();
        self.save();
        if let Ok(exe) = std::env::current_exe() {
            if std::process::Command::new(exe).arg("--inspect").spawn().is_ok() {
                cx.spawn(async move |_this, cx| {
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                    let _ = cx.update(|cx| cx.quit());
                })
                .detach();
            }
        }
    }

    /// Open the inspector under the page (or close it, if it is there).
    fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        if self.dock.is_some() || self.dt.is_some() {
            self.close_dock(cx);
            return;
        }
        if !self.prefs.inspector {
            // Developer tools are switched on when the browser starts, so: turn them on, start again
            // with the same tabs, and open the inspector on the page that was showing.
            self.enable_devtools_and_restart(cx);
            return;
        }
        let uri = self.tabs.iter().find(|x| x.id == self.current).map(|x| x.uri.clone()).unwrap_or_default();
        let title = self.tabs.iter().find(|x| x.id == self.current).map(|x| x.title.clone()).unwrap_or_default();
        if self.prefs.inspector_native {
            let Some(socket) = inspector_socket(&uri, &title) else {
                self.say("Couldn't reach the inspector for this page", cx);
                return;
            };
            self.open_native_inspector(socket, cx);
            return;
        }
        let Some(url) = inspector_target(&uri, &title) else {
            self.say("Couldn't reach the inspector for this page", cx);
            return;
        };
        let id = windows::next_tab_id();
        let b = self.page_bounds.get();
        let w = if f32::from(b.size.width) > 100.0 { f32::from(b.size.width) as i32 } else { 1000 };
        self.engine.send(Cmd::New { id, url: Some(url), w, h: self.dock_h as i32, scale: 1.0, private: false });
        self.dock = Some(Dock { id, image: None, sent: Rc::new(Cell::new((0, 0, 0))), bounds: Rc::new(Cell::new(Bounds::default())) });
        self.dock_focus = true;
        self.engine.send(Cmd::Focus(id, true));
        cx.notify();
    }

    /// The picture scaled by the pinch under way, or put back (`now`: at once, else with the next one).
    fn pinch_show(&self, zoom: Option<(f32, f32, f32)>, now: bool, cx: &mut Context<Self>) {
        let win = self.win;
        cx.defer(move |cx| {
            let _ = win.update(cx, |_, w, _| w.underlay_zoom(zoom, now));
        });
    }

    fn pinch_over(&mut self, now: bool, cx: &mut Context<Self>) {
        if self.pinch.take().is_some() {
            self.pinch_show(None, now, cx);
            cx.notify();
        }
    }

    /// Two fingers on the touchpad (Control+Function from the windowing: e^(pixels / 300) as they move).
    fn pinch_zoom(&mut self, e: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let id = self.current;
        if matches!(e.touch_phase, gpui::TouchPhase::Ended) {
            let Some(mut p) = self.pinch.filter(|p| p.tab == id && p.done.is_none()) else { return };
            let mut z = p.base * p.scale;
            // Near 100% it settles on 100%.
            if (z - 1.0).abs() < 0.04 {
                z = 1.0;
            }
            let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
            t.zoom = z;
            if (z - p.base).abs() < 1e-3 {
                self.pinch_over(true, cx);
                return;
            }
            let moved = |at: f32| f64::from(at) / p.base - f64::from(at) / z;
            self.engine.send(Cmd::ZoomAt { id, zoom: z, dx: moved(p.at.0), dy: moved(p.at.1) });
            self.say(&format!("Zoom {}%", (z * 100.0).round()), cx);
            p.done = Some(false);
            self.pinch = Some(p);
            // Should no picture come, the scaled one does not stay.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(700)).await;
                let _ = this.update(cx, |b: &mut Browser, cx| {
                    if b.pinch.is_some_and(|q| q.serial == p.serial && q.done.is_some()) {
                        b.pinch_over(true, cx);
                    }
                });
            })
            .detach();
            return;
        }
        let gpui::ScrollDelta::Pixels(d) = e.delta else { return };
        let Some(base) = self.cur().filter(|t| !t.internal).map(|t| t.zoom) else { return };
        let mut p = match self.pinch.filter(|p| p.tab == id && p.done.is_none()) {
            Some(p) => p,
            None => {
                self.stop_scroll();
                let o = self.page_bounds.get().origin;
                let serial = self.pinch.map_or(1, |q| q.serial + 1);
                Pinch { tab: id, base, scale: 1.0, at: (f32::from(e.position.x - o.x), f32::from(e.position.y - o.y)), done: None, serial }
            }
        };
        let z = (p.base * p.scale * (f64::from(f32::from(d.y)) / 300.0).exp()).clamp(0.3, 5.0);
        p.scale = z / p.base;
        self.pinch = Some(p);
        self.pinch_show(Some((p.scale as f32, p.at.0, p.at.1)), true, cx);
        self.say(&format!("Zoom {}%", (z * 100.0).round()), cx);
        cx.notify();
    }

    /// Zoom from Control and the wheel or touchpad (a tenth a notch, or so much a stroke), or a pinch.
    fn scroll_zoom(&mut self, e: &ScrollWheelEvent, cx: &mut Context<Self>) {
        if e.modifiers.function {
            self.pinch_zoom(e, cx);
            return;
        }
        let factor = match e.delta {
            gpui::ScrollDelta::Pixels(p) => (f64::from(f32::from(p.y)) / 600.0).exp(),
            gpui::ScrollDelta::Lines(l) if l.y > 0.0 => 1.1,
            gpui::ScrollDelta::Lines(l) if l.y < 0.0 => 1.0 / 1.1,
            _ => 1.0,
        };
        if (factor - 1.0).abs() < 1e-4 {
            return;
        }
        let id = self.current;
        let Some(t) = self.cur() else { return };
        if t.internal {
            return;
        }
        let z = (t.zoom * factor).clamp(0.3, 5.0);
        t.zoom = z;
        self.engine.send(Cmd::Zoom(id, z));
        self.say(&format!("Zoom {}%", (z * 100.0).round()), cx);
    }

    fn zoom(&mut self, by: f64) {
        let id = self.current;
        if let Some(t) = self.cur() {
            t.zoom = if by == 0.0 { 1.0 } else { (t.zoom + by).clamp(0.3, 5.0) };
            let z = t.zoom;
            self.engine.send(Cmd::Zoom(id, z));
        }
    }

    // ── interface pieces ─────────────────────────────────────────────────
    fn hov(&self, id: &str) -> bool {
        self.hovered.as_deref() == Some(id)
    }

    fn tool(&mut self, id: &'static str, glyph: &'static str, enabled: bool, danger: bool, on: bool, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Window, &mut Context<Browser>) + 'static) -> impl IntoElement {
        let t = self.theme;
        let over = self.hov(id) && enabled;
        let tint = self.springs.get(&format!("tint_{id}"), if over || on { 1.0 } else { 0.0 }, 130.0, 0.0) as f32;
        let bg = if on { with_alpha(t.sel, t.sel.a * tint) } else if danger { with_alpha(t.accent, tint) } else { with_alpha(t.hover, t.hover.a * tint) };
        let ink = if over && danger { t.on_accent } else if on { t.accent } else { t.ink2 };
        div()
            .id(id)
            .size(px(32.0))
            .flex_none()
            .rounded(px(t.r_sm))
            .bg(bg)
            .opacity(if enabled { 1.0 } else { 0.35 })
            .flex()
            .items_center()
            .justify_center()
            .cursor(if enabled { CursorStyle::PointingHand } else { CursorStyle::Arrow })
            .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, w, cx| {
                if enabled {
                    act(b, w, cx);
                }
            }))
            .child(icons::icon(glyph, 17.0, ink, if enabled && !danger { t.accent } else { ink }, false, false))
    }

    /// The window's buttons: always at the top right.
    fn window_buttons(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div().flex().items_center().gap(px(2.0))
            // A private window says so, beside its buttons.
            .children(self.private_win.then(|| {
                let t = self.theme;
                div().h(px(24.0)).px(px(9.0)).mr(px(6.0)).rounded_full().flex().items_center().gap(px(5.0)).flex_none()
                    .bg(with_alpha(rgb(0x7a5ce6), 0.22)).border_1().border_color(with_alpha(rgb(0x9b84f0), 0.45))
                    .child(icons::icon("shield", 12.0, t.ink, t.accent, false, false))
                    .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Private"))
            }))
            .child(self.tool("t_min", "minus", true, false, false, cx, |_b, w, _c| w.minimize_window()))
            .child(self.tool("t_max", "square", true, false, false, cx, |_b, w, _c| w.zoom_window()))
            .child(self.tool("t_close", "x", true, true, false, cx, |b, _w, c| b.close_window(c)))
            .into_any_element()
    }

    fn dbtn_like(&mut self, id: &'static str, label: &str, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> impl IntoElement {
        let t = self.theme;
        let over = self.hov(id);
        div().id(id).h(px(36.0)).px(px(18.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
            .bg(if over { theme::mix(t.accent, rgb(0x000000), 0.08) } else { t.accent }).text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent)
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
    }

    /// A tab's icon: the site's, or for a private tab a lock, so it can be told apart.
    fn tab_icon(&mut self, private: bool, internal: bool, uri: &str, size: f32, radius: f32, letter: String, text_px: f32, loading: bool) -> gpui::AnyElement {
        if internal {
            let t = self.theme;
            let glyph = if self.pdfs.values().any(|p| p.uri == uri) { "file" } else if uri.contains("//passwords") { "lock" } else if uri.contains("//downloads") { "download" } else if uri.contains("//history") { "timer" } else { "settings" };
            return div().size(px(size)).flex_none().rounded(px(radius)).bg(with_alpha(t.accent, 0.22)).flex().items_center().justify_center()
                .child(icons::icon(glyph, size * 0.66, t.ink2, t.accent, false, false))
                .into_any_element();
        }
        if private {
            let t = self.theme;
            return div().size(px(size)).flex_none().rounded(px(radius)).bg(with_alpha(t.accent, 0.22)).flex().items_center().justify_center()
                .child(icons::icon("lock", size * 0.62, t.accent, t.accent, false, false))
                .into_any_element();
        }
        self.site_icon(uri, size, radius, letter, text_px, loading)
    }

    /// The site's icon at `size`, or its first letter in the same box.
    fn site_icon(&mut self, uri: &str, size: f32, radius: f32, letter: String, text_px: f32, loading: bool) -> gpui::AnyElement {
        let t = self.theme;
        let host = web::split_uri(uri).0;
        let ri = if host.is_empty() {
            None
        } else {
            self.icons
                .entry(host.clone())
                .or_insert_with(|| {
                    let path = icon_dir().join(format!("{}.v2.png", icon_file(&host)));
                    image::open(path).ok().map(|i| {
                        let mut img = i.to_rgba8();
                        swap_rb(&mut img);
                        Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(image::Frame::new(img), 1)))
                    })
                })
                .clone()
        };
        match ri {
            Some(ri) => div().size(px(size)).flex_none().rounded(px(radius)).overflow_hidden().opacity(if loading { 0.6 } else { 1.0 }).child(img(ri).size(px(size))).into_any_element(),
            None => div().size(px(size)).flex_none().rounded(px(radius)).bg(if loading { with_alpha(t.accent, 0.4) } else { t.hover }).flex().items_center().justify_center().text_size(px(text_px)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(letter).into_any_element(),
        }
    }

    fn label_of(t: &Tab) -> String {
        if !t.title.is_empty() { t.title.clone() } else if web::is_newtab(&t.uri) { "New tab".to_string() } else { web::split_uri(&t.uri).0 }
    }

    /// A pinned tab: a small tile with the first letter.
    fn pin_tile(&mut self, id: u64, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(tab) = self.tabs.iter().find(|x| x.id == id) else { return div().into_any_element() };
        let label = Self::label_of(tab);
        let loading = tab.loading;
        let tab_uri = tab.uri.clone();
        let tab_private = tab.private;
        let tab_internal = tab.internal;
        let active = id == self.current;
        let hid = format!("pin{id}");
        let over = self.hov(&hid) && !self.tab_drag.as_ref().is_some_and(|d| d.moved);
        let tint = self.springs.get(&format!("tt_{id}"), if over { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
        let act = self.springs.get(&format!("ta_{id}"), if active { 1.0 } else { 0.0 }, 190.0, 0.7) as f32;
        let picked_on = self.springs.get(&format!("tp_{id}"), if self.is_picked(id) { 1.0 } else { 0.0 }, 150.0, 0.0) as f32;
        let bg = theme::mix(solid_tab_bg(&t, act.max(0.7 * picked_on), tint), t.accent, 0.14 * picked_on);
        let hid2 = hid.clone();
        let initial = label.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        let (off, lifted) = self.tab_offset(id);
        let out = self.tab_drag.as_ref().is_some_and(|d| d.id == id && d.detached);
        let el = div().id(SharedString::from(hid)).size(px(44.0)).flex_none().rounded(px(t.r_sm + 2.0)).bg(bg).left(px(off.0)).top(px(off.1)).when(out, |e| e.opacity(0.3)).border_1().border_color(if active { with_alpha(t.accent, 0.55 * act) } else { t.rule })
            .flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
            .relative()
            .on_mouse_down(MouseButton::Left, cx.listener(move |b, e: &MouseDownEvent, _w, cx| { b.tab_drag_start(id, e.position); cx.notify(); }))
            .child(self.drag_probe(id, off))
            .text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(if loading { t.ink2 } else { t.ink })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.clone()) } else if b.hovered.as_deref() == Some(hid2.as_str()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, e: &ClickEvent, w, cx| { if !b.dragged_recently() && !b.tab_pick_click(id, e, w, cx) { b.select(id, cx) } }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |b, e: &MouseDownEvent, _w, cx| {
                b.editing = false; b.menu = Some((id, e.position));
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |b, _e: &MouseDownEvent, _w, cx| b.close_tab(id, cx)))
            .child(self.tab_icon(tab_private, tab_internal, &tab_uri, 26.0, 7.0, initial, 14.0, loading))
            .children(self.audio_btn(id, 11.0, cx).map(|a| div().absolute().right(px(-2.0)).top(px(-2.0)).child(a)));
        if lifted { gpui::deferred(el.bg(lifted_bg(&t)).shadow_md()).with_priority(1).into_any_element() } else { el.into_any_element() }
    }

    /// A tab row in the sidebar; icon only when it is folded.
    fn tab_row(&mut self, id: u64, small: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(tab) = self.tabs.iter().find(|x| x.id == id) else { return div().into_any_element() };
        let title = Self::label_of(tab);
        let host = if web::is_newtab(&tab.uri) { String::new() } else { web::split_uri(&tab.uri).0 };
        let tab_uri = tab.uri.clone();
        let tab_private = tab.private;
        let tab_internal = tab.internal;
        let loading = tab.loading;
        let lazy = tab.lazy;
        let active = id == self.current;
        let hid = format!("tab{id}");
        let over = self.hov(&hid) && !self.tab_drag.as_ref().is_some_and(|d| d.moved);
        let tint = self.springs.get(&format!("tt_{id}"), if over { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
        let act = self.springs.get(&format!("ta_{id}"), if active { 1.0 } else { 0.0 }, 190.0, 0.7) as f32;
        let picked_on = self.springs.get(&format!("tp_{id}"), if self.is_picked(id) { 1.0 } else { 0.0 }, 150.0, 0.0) as f32;
        let bg = theme::mix(solid_tab_bg(&t, act.max(0.7 * picked_on), tint), t.accent, 0.14 * picked_on);
        let hid2 = hid.clone();
        let initial = title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        let close_over = self.hov(&format!("x{id}"));
        let (off, lifted) = self.tab_offset(id);
        let out = self.tab_drag.as_ref().is_some_and(|d| d.id == id && d.detached);
        let el = div().id(SharedString::from(hid)).h(px(38.0)).px(px(if small { 0.0 } else { 8.0 })).rounded(px(t.r_sm)).bg(if lifted { lifted_bg(&t) } else { bg }).relative().left(px(off.0)).top(px(off.1)).when(out, |e| e.opacity(0.3)).when(lifted, |e| e.shadow_md()).flex().items_center().gap(px(10.0)).cursor(CursorStyle::PointingHand)
            .when(small, |d| d.justify_center())
            .on_mouse_down(MouseButton::Left, cx.listener(move |b, e: &MouseDownEvent, _w, cx| { b.tab_drag_start(id, e.position); cx.notify(); }))
            .child(self.drag_probe(id, off))
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.clone()) } else if b.hovered.as_deref() == Some(hid2.as_str()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, e: &ClickEvent, w, cx| {
                if b.dragged_recently() || b.tab_pick_click(id, e, w, cx) {
                    return;
                }
                // The tab you are on: a click edits its address.
                if b.current == id && e.click_count() == 1 && !small {
                    b.open_current_address(w, cx);
                } else {
                    b.select(id, cx);
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |b, e: &MouseDownEvent, _w, cx| {
                b.editing = false; b.menu = Some((id, e.position));
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |b, _e: &MouseDownEvent, _w, cx| b.close_tab(id, cx)))
            .children((act > 0.02).then(|| div().absolute().left(px(-8.0)).top(px(9.0 + 10.0 * (1.0 - act))).w(px(3.0)).h(px(20.0 * act.max(0.0))).rounded(px(2.0)).bg(t.accent)))
            .child(self.tab_icon(tab_private, tab_internal, &tab_uri, 20.0, 6.0, initial, 11.0, loading))
            .children((!small).then(|| {
                div().flex_1().min_w_0().flex().flex_col().justify_center()
                    .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(if loading || !active { t.ink2 } else { t.ink }).opacity(if lazy { 0.6 } else { 1.0 }).child(title.clone()))
                    .children(((active && false) && !host.is_empty()).then(|| div().child(host.clone())))
            }))
            .children(if small { None } else { self.audio_btn(id, 14.0, cx) })
            .children((!small && (over || close_over)).then(|| {
                div().id(SharedString::from(format!("x{id}"))).size(px(24.0)).flex_none().rounded(px((t.r_sm - 3.0).clamp(0.0, 12.0))).bg(if close_over { t.sel } else { gpui::rgba(0) }).flex().items_center().justify_center()
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        let k = format!("x{id}");
                        if *h { b.hovered = Some(k) } else if b.hov(&k) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.close_tab(id, cx)))
                    .child(icons::icon("x", 13.0, t.ink2, t.accent, false, false))
            }))
            ;
        if lifted { gpui::deferred(el).with_priority(1).into_any_element() } else { el.into_any_element() }
    }

    /// Safari's toolbar: sidebar, back and forward on the left; the address field in the middle,
    /// host centred with a lock, reload inside it; new tab, settings and the window's buttons at the right.
    fn toolbar(&mut self, ww: f32, active: bool, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let (can_back, can_fwd, loading, uri, crashed) = self.tabs.iter().find(|x| x.id == self.current).map(|x| (x.back, x.fwd, x.loading, x.uri.clone(), x.crashed)).unwrap_or((false, false, false, String::new(), false));
        let _ = crashed;
        let cid = self.current;
        let side = self.layout == Layout::Side;
        let wb = self.window_buttons(cx);
        // A page of the browser's own (Settings, a PDF) shows its name, not the address it came from.
        let (internal, is_pdf, own_name) = self.tabs.iter().find(|x| x.id == self.current).map(|x| (x.internal, x.pdf, x.title.clone())).unwrap_or((false, false, String::new()));
        let (host, _rest) = if internal { (own_name, String::new()) } else if web::is_newtab(&uri) { (String::new(), String::new()) } else if uri.starts_with("file://") {
            // A file: its name.
            let name = uri.rsplit('/').next().unwrap_or("").to_string();
            (glib::uri_unescape_string(name.as_str(), None::<&str>).map(|g| g.to_string()).unwrap_or(name), String::new())
        } else if self.prefs.full_address {
            // The whole address (without the https:// every page has).
            let full = uri.strip_prefix("https://").unwrap_or(&uri).to_string();
            (glib::uri_unescape_string(full.as_str(), None::<&str>).map(|g| g.to_string()).unwrap_or(full), String::new())
        } else { web::split_uri(&uri) };
        let secure = uri.starts_with("https://");
        let over = self.hov("addr");
        let tint = self.springs.get("addr_t", if over { 1.0 } else { 0.0 }, 140.0, 0.0) as f32;
        let style = self.style;
        let fw = (ww - 2.0 * CLUSTER - 24.0).clamp(220.0, 760.0);
        let reload_over = self.hov("addr_reload");
        // Typing happens in the field itself: it stays where it is, and the suggestions drop from it.
        let editing = self.editing;
        let addr_cell = self.addr_bounds.clone();
        // What sits inside the field at each end, so the address is kept clear of it in a narrow field.
        let shows_host = !editing && !host.is_empty();
        // Searching (typing, or a new tab): the engine it searches with, at the left, to change.
        let shows_engine = editing || host.is_empty();
        let pad_l = if shows_engine { 62.0 } else if shows_host && !internal { 32.0 } else { 12.0 };
        let engine_name = crate::prefs::ENGINES.iter().find(|e| e.0 == self.prefs.search).map(|e| e.1.to_string()).unwrap_or_else(|| "your search engine".into());
        let hint = format!("Search with {engine_name} or enter address");
        if self.address.read(cx).placeholder.as_ref() != hint {
            let h2 = hint.clone();
            self.address.update(cx, |i, _| i.placeholder = h2.into());
        }
        let engine_home = crate::prefs::ENGINES.iter().find(|e| e.0 == self.prefs.search).map(|e| e.2.split("/search").next().unwrap_or(e.2).split('?').next().unwrap_or("").to_string()).unwrap_or_default();
        let engine_letter = engine_name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "S".into());
        let engine_icon = self.site_icon(&engine_home, 16.0, 4.0, engine_letter, 9.5, false);
        let eng_over = self.hov("addr_eng");
        let eng_on = self.eng_menu;
        // The blocker's shield: on web pages.
        let shows_shield = shows_host && !internal && uri.starts_with("http");
        let shows_reader = shows_host && !internal && uri.starts_with("http") && style != Style::Arc;
        let star_r = if style == Style::Safari { 32.0 } else { 4.0 };
        let reader_r = star_r + 28.0;
        let shows_tr = shows_host && !internal && !editing && self.tr_offered(self.current);
        let tr_r = reader_r + if shows_reader { 28.0 } else { 0.0 };
        let shield_r = tr_r + if shows_tr { 28.0 } else { 0.0 };
        let zoom_r = shield_r + if shows_shield { 30.0 } else { 2.0 };
        let icons_r = [shows_tr, shows_reader, shows_host && (!internal || is_pdf), style == Style::Safari && !editing, shows_shield]
            .iter()
            .filter(|x| **x)
            .count() as f32;
        let zoomed = self.tabs.iter().find(|x| x.id == self.current).is_some_and(|x| (x.zoom * 100.0).round() as i32 != 100);
        // A narrow field drops the zoom badge (the menu has zoom too), and a new tab never shows it.
        let zoom_badge = zoomed && !editing && !host.is_empty() && fw >= 380.0;
        let pad_r = 8.0 + icons_r * 28.0 + if zoom_badge { 52.0 } else { 0.0 };
        // The page's zoom, shown while it is not 100%; a click puts it back.
        let zoom_pct = self.tabs.iter().find(|x| x.id == self.current).map(|x| (x.zoom * 100.0).round() as i32).unwrap_or(100);
        let zoom_over = self.hov("addr_zoom");
        // Rounder than the rest, outlined: faintly at rest (brighter under the pointer), in the accent while typing.
        let field = div().id("addr").relative().h(px(34.0)).w(px(fw)).flex_none().overflow_hidden().rounded(px((t.r_sm + 6.0).min(17.0))).bg(if editing { t.sheet } else { theme::mix(t.hover, t.sel, tint * 0.7) })
            .when(editing, |d| d.border_2().border_color(t.accent))
            .when(!editing, |d| d.border_1().border_color(with_alpha(t.ink, 0.13 + 0.09 * tint)))
            .pl(px(pad_l)).pr(px(pad_r))
            .flex().items_center().justify_center().gap(px(7.0)).cursor(CursorStyle::IBeam)
            .child(canvas(move |b, _w, _c| addr_cell.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
            .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                if *h { b.hovered = Some("addr".into()) } else if b.hov("addr") { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(|b, _e: &ClickEvent, w, cx| {
                if !b.editing {
                    b.open_current_address(w, cx);
                }
            }))
            .children(shows_engine.then(|| {
                div().absolute().left(px(4.0)).top_0().bottom_0().flex().items_center().gap(px(8.0))
                    .child(
                        div().id("addr_eng").h(px(26.0)).pl(px(6.0)).pr(px(4.0)).rounded(px((t.r_sm + 2.0).min(13.0))).flex().items_center().gap(px(3.0)).cursor(CursorStyle::PointingHand)
                            .bg(if eng_over || eng_on { t.sel } else { gpui::rgba(0) })
                            .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                            .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                                if *h { b.hovered = Some("addr_eng".into()) } else if b.hov("addr_eng") { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { cx.stop_propagation(); b.eng_menu = !b.eng_menu; cx.notify(); }))
                            .child(engine_icon)
                            .child(icons::icon("chevronDown", 12.0, t.ink2, t.ink2, false, false)),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(t.rule))
            }))
            .child(if editing {
                div().absolute().left(px(62.0)).right(px(10.0)).top_0().bottom_0().flex().items_center()
                    .child(div().flex_1().min_w_0().child(self.address.clone()))
                    .into_any_element()
            } else if host.is_empty() {
                div().absolute().left(px(62.0)).right(px(10.0)).top_0().bottom_0().flex().items_center()
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.5)).text_color(t.ink3).child(hint.clone()))
                    .into_any_element()
            } else {
                div().min_w_0().flex().items_center().gap(px(7.0)).overflow_hidden()
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(host.clone()))
                    .into_any_element()
            })
            .children(zoom_badge.then(|| {
                div().id("addr_zoom").absolute().right(px(zoom_r)).top(px(4.0)).h(px(24.0)).px(px(8.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().cursor(CursorStyle::PointingHand)
                    .bg(if zoom_over { t.sel } else { gpui::rgba(0) }).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.accent)
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("addr_zoom".into()) } else if b.hov("addr_zoom") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { b.zoom(0.0); cx.notify(); }))
                    .child(format!("{zoom_pct}%"))
            }))
            .children((!editing && !host.is_empty() && !internal).then(|| {
                let on = self.site_open;
                let over = self.hov("addr_info");
                div().id("addr_info").absolute().left(px(4.0)).top(px(4.0)).size(px(24.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                    .bg(if on || over { t.sel } else { gpui::rgba(0) })
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("addr_info".into()) } else if b.hov("addr_info") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| b.toggle_site_info(cx)))
                    .child(icons::icon(if secure { "lock" } else { "globe" }, 14.0, if secure { t.ink2 } else { t.accent }, t.ink2, false, false))
            }))
            .children((!editing && !host.is_empty() && !internal && uri.starts_with("http") && style != Style::Arc).then(|| {
                let over = self.hov("addr_reader");
                div().id("addr_reader").absolute().right(px(reader_r)).top(px(4.0)).size(px(24.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                    .bg(if over { t.sel } else { gpui::rgba(0) })
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("addr_reader".into()) } else if b.hov("addr_reader") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| b.start_reader(cx)))
                    .child(icons::icon("file", 14.0, t.ink2, t.accent, false, false))
            }))
            .children(shows_tr.then(|| {
                let over = self.hov("addr_tr");
                let on = self.tr_open || self.tr.get(&self.current).is_some_and(|s| s.phase != translate_ui::Phase::Off);
                div().id("addr_tr").absolute().right(px(tr_r)).top(px(4.0)).size(px(24.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                    .bg(if self.tr_open || over { t.sel } else { gpui::rgba(0) })
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("addr_tr".into()) } else if b.hov("addr_tr") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { cx.stop_propagation(); b.tr_toggle_panel(cx); }))
                    .child(icons::icon("translate", 15.0, if on { t.accent } else { t.ink2 }, t.accent, false, false))
            }))
            .children(shows_shield.then(|| {
                let over = self.hov("addr_shield");
                let on = self.shield_open;
                let count = self.shield_count();
                let off = !self.prefs.blocker || self.prefs.block_off.contains(&blocker_ui::site_key(&uri));
                let cell = self.shield_btn.clone();
                div().id("addr_shield").absolute().right(px(shield_r)).top(px(4.0)).size(px(24.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                    .bg(if on || over { t.sel } else { gpui::rgba(0) })
                    .child(canvas(move |b, _w, _c| cell.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("addr_shield".into()) } else if b.hov("addr_shield") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { cx.stop_propagation(); b.toggle_shield(cx); }))
                    .child(icons::icon("shield", 14.0, if off { t.ink3 } else if count.is_some() { t.accent } else { t.ink2 }, t.accent, false, false))
                    .children(count.map(|n| {
                        div().absolute().right(px(-3.0)).bottom(px(0.0)).h(px(11.0)).min_w(px(11.0)).px(px(2.5)).rounded_full().bg(t.accent).flex().items_center().justify_center()
                            .text_size(px(8.0)).font_weight(FontWeight::BOLD).text_color(t.on_accent)
                            .child(if n > 99 { "99+".to_string() } else { n.to_string() })
                    }))
            }))
            .children((!editing && !host.is_empty() && (!internal || is_pdf)).then(|| {
                let marked = self.bookmarks.has(&uri);
                let over = self.hov("addr_star");
                div().id("addr_star").absolute().right(px(if style == Style::Safari { 32.0 } else { 4.0 })).top(px(4.0)).size(px(24.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                    .bg(if over { t.sel } else { gpui::rgba(0) })
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("addr_star".into()) } else if b.hov("addr_star") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| b.toggle_bookmark(cx)))
                    .child(icons::icon("star", 14.0, if marked { t.accent } else { t.ink2 }, t.accent, false, false))
            }))
            // Firefox, Chrome and Arc keep reload outside the field.
            .children((style == Style::Safari && !editing).then(||
                div().id("addr_reload").absolute().right(px(4.0)).top(px(4.0)).size(px(24.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                    .bg(if reload_over { t.sel } else { gpui::rgba(0) })
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("addr_reload".into()) } else if b.hov("addr_reload") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                        b.engine.send(Cmd::Reload(cid));
                        cx.notify();
                    }))
                    .child(icons::icon(if loading { "x" } else { "rotateCw" }, 14.0, t.ink2, t.accent, false, false))));
        let field = match style {
            Style::Safari => field,
            Style::Classic => field.w_full().justify_start().pl(px(34.0)),
            Style::Arc => field.w_full(),
        };
        // The bead: the shell's mark. The neutral look keeps its room and leaves it out.
        // The neutral look leaves it out, room and all.
        let bead = (!neutral()).then(|| div().w(px(3.0)).h(px(16.0)).flex_none().mx(px(5.0)).rounded(px(2.0)).bg(if active { t.accent } else { t.ink3 }).into_any_element());
        let tg_side = self.tool("t_side", "panelsTopLeft", true, false, side, cx, |b, _w, cx| { let l = if b.layout == Layout::Side { Layout::Bar } else { Layout::Side }; b.set_layout(l, cx); }).into_any_element();
        let back = self.tool("t_back", "chevronLeft", can_back, false, false, cx, move |b, _w, _c| b.engine.send(Cmd::Back(cid))).into_any_element();
        let fwd = self.tool("t_fwd", "chevronRight", can_fwd, false, false, cx, move |b, _w, _c| b.engine.send(Cmd::Forward(cid))).into_any_element();
        let reload = self.tool("t_reload", "rotateCw", true, false, false, cx, move |b, _w, _c| b.engine.send(Cmd::Reload(cid))).into_any_element();
        // Downloads, always there; a line; the menu.
        let dl_cell = self.dl_btn.clone();
        let dl = Some(div().relative().flex_none().child(self.tool("t_dl", "downloadTray", true, false, self.dl_open, cx, |b, _w, cx| b.toggle_downloads(cx)))
            .child(canvas(move |b, _w, _c| dl_cell.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full()).into_any_element());
        let gear_btn = self.tool("t_gear", "menuAccent", true, false, self.gear, cx, |b, _w, cx| {
            if b.scrim_closed.elapsed() > Duration::from_millis(300) {
                b.gear = !b.gear;
            }
            b.menu = None;
            cx.notify();
        });
        let gear = div().flex().flex_none().items_center().child(div().w(px(1.0)).h(px(18.0)).mx(px(5.0)).bg(t.rule)).child(gear_btn).into_any_element();
        let drag = |d: gpui::Stateful<gpui::Div>, cx: &mut Context<Self>| {
            d.on_mouse_down(MouseButton::Left, cx.listener(|b, e: &MouseDownEvent, w, _cx| {
                // Customizing: a press on the toolbar starts dragging an item, not the window.
                if b.customizing {
                    return;
                }
                if e.click_count == 2 { w.zoom_window() } else { w.start_window_move() }
            }))
            // Right-click: Customize toolbar… (as Firefox has it).
            .on_mouse_down(MouseButton::Right, cx.listener(|b, e: &MouseDownEvent, _w, cx| {
                b.close_menus();
                b.tb_menu = Some(e.position);
                cx.notify();
            }))
        };
        // The items, in the order they are set to (Settings, History and the rest as asked for).
        let items = self.toolbar_items();
        let customizing = self.customizing;
        let mut field = Some(field);
        let (mut back, mut fwd, mut reload, mut tg_side, mut dl) = (Some(back), Some(fwd), Some(reload), Some(tg_side), dl);
        let mut els: Vec<(String, gpui::AnyElement)> = vec![];
        for (i, id) in items.iter().enumerate() {
            let el: Option<gpui::AnyElement> = if customizing {
                Some(self.tb_slot(i, id, cx))
            } else {
                match id.as_str() {
                    "side" => tg_side.take(),
                    "back" => back.take(),
                    "fwd" => fwd.take(),
                    "reload" => reload.take(),
                    "downloads" => dl.take(),
                    "address" => field.take().map(|f| f.into_any_element()),
                    "space" => Some(div().flex_1().min_w(px(8.0)).into_any_element()),
                    "history" => Some(self.tool("t_hist", "timer", true, false, self.history_open, cx, |b, _w, cx| b.open_page_tab(3, cx)).into_any_element()),
                    "bookmarks" => Some(self.tool("t_bms", "list", true, false, self.bm_open, cx, |b, _w, cx| { b.bm_open = !b.bm_open; b.want_bm_focus = b.bm_open; b.want_page = !b.bm_open; cx.notify(); }).into_any_element()),
                    "passwords" => Some(self.tool("t_pw", "key", true, false, self.pw_open, cx, |b, _w, cx| b.pw_need(passwords_ui::PwAction::Manager, cx)).into_any_element()),
                    "settings" => Some(self.tool("t_set", "settings", true, false, self.settings_open, cx, |b, _w, cx| b.open_settings_tab(cx)).into_any_element()),
                    "newtab" => Some(self.tool("t_nt", "newTab", true, false, false, cx, |b, w, cx| { b.new_tab(None, cx); b.open_palette("", w, cx); }).into_any_element()),
                    "private" => Some(self.tool("t_priv", "shield", true, false, false, cx, |b, w, cx| { b.new_private_tab(None, cx); b.open_palette("", w, cx); }).into_any_element()),
                    _ => None,
                }
            };
            if let Some(el) = el {
                els.push((id.clone(), el));
            }
        }
        // Customizing: past the last item, a place to drop one at the end.
        let end_drop = customizing.then(|| {
            let theme = t;
            // Arc: a line under the field (dropped there, an item goes under it).
            let arc = style == Style::Arc;
            div().id("tb_end").h(px(32.0)).flex_none().rounded(px(t.r_sm)).border_1().border_color(with_alpha(t.ink, 0.12))
                .when(!arc, |d| d.w(px(36.0)))
                .when(arc, |d| d.w_full().flex().items_center().justify_center().text_size(px(11.0)).text_color(t.ink3).child("Drop here to put it under the field"))
                .drag_over::<toolbar_ui::TbDrag>(move |s, _d, _w, _cx| s.border_color(theme.accent).bg(with_alpha(theme.accent, 0.12)))
                .on_drop(cx.listener(|b, d: &toolbar_ui::TbDrag, _w, cx| b.tb_drop(d, None, cx)))
                .into_any_element()
        });
        match style {
            // Safari: the field in the middle, what comes before it at the left, after it at the right.
            // A narrow window (a small tile): the ends only as wide as their buttons, the field the rest.
            Style::Safari => {
                let narrow = ww < 2.0 * CLUSTER + 320.0;
                let tiny = ww < 520.0;
                let has_bead = bead.is_some();
                let mut left = div().flex_none().flex().items_center().gap(px(2.0)).children(bead).children(has_bead.then(|| div().w(px(4.0))));
                let mut right = div().flex_none().flex().items_center().justify_end().gap(px(2.0));
                let mut mid: Option<gpui::AnyElement> = None;
                for (id, el) in els {
                    if id == "address" {
                        mid = Some(el);
                    } else if mid.is_none() {
                        left = left.child(el);
                    } else {
                        right = right.child(el);
                    }
                }
                right = right.children(end_drop).child(gear).child(div().w(px(if tiny { 2.0 } else { 6.0 }))).child(wb);
                let mid = mid.unwrap_or_else(|| div().into_any_element());
                let (left, right) = if narrow { (left, right) } else { (left.min_w(px(CLUSTER)), right.min_w(px(CLUSTER))) };
                let middle = if narrow || customizing { div().flex_1().min_w_0().flex().child(mid) } else { div().flex_1().flex().justify_center().child(mid) };
                drag(div().id("bar"), cx).h(px(BAR_H)).flex_none().flex().items_center().gap(px(4.0)).px(px(if tiny { 6.0 } else { 10.0 })).border_b_1().border_color(t.rule)
                    .child(left).child(middle).child(right)
                    .into_any_element()
            }
            Style::Classic => {
                // With a tab bar the window's buttons and the bead are in the strip of tabs above.
                let strip = !side;
                let mut row = drag(div().id("bar"), cx).h(px(BAR_H)).flex_none().flex().items_center().gap(px(2.0)).px(px(10.0)).border_b_1().border_color(t.rule)
                    .children(bead.filter(|_| !strip));
                for (id, el) in els {
                    row = if id == "address" && !customizing { row.child(div().flex_1().min_w_0().px(px(8.0)).child(el)) } else { row.child(el) };
                }
                row.children(end_drop).child(gear)
                    .children((!strip).then(|| div().flex().items_center().child(div().w(px(6.0))).child(wb)))
                    .into_any_element()
            }
            // Arc and Zen: the sidebar holds the browser's own controls, the address and the favourite
            // sites; the window's buttons stay at the top right, over the page (render's arc_top).
            // The items before the address field in the row over it (the menu at its end), the field on a
            // line of its own, and any after it in a row under it.
            Style::Arc => {
                let _ = wb;
                let favs = self.arc_favorites(cx);
                let mut top = drag(div().id("bar").min_h(px(44.0)).flex().flex_wrap().items_center().gap(px(2.0)), cx).children(bead);
                let mut mid: Option<gpui::AnyElement> = None;
                let mut below = div().flex().flex_wrap().items_center().gap(px(2.0)).pt(px(4.0));
                let mut any_below = false;
                for (id, el) in els {
                    if id == "address" {
                        mid = Some(el);
                    } else if mid.is_none() {
                        top = top.child(el);
                    } else {
                        below = below.child(el);
                        any_below = true;
                    }
                }
                let top = top.child(gear);
                if let Some(e) = end_drop {
                    below = below.child(e);
                    any_below = true;
                }
                let mid = mid.map(|f| div().pt(px(2.0)).flex().child(f));
                div().flex().flex_col().px(px(8.0)).pb(px(8.0))
                    .child(top)
                    .children(mid)
                    .children(any_below.then_some(below))
                    .children(favs)
                    .into_any_element()
            }
        }
    }

    /// A scroll from the touchpad or the wheel, with momentum (see `Scroll`).
    fn scroll_input(&mut self, id: u64, x: f64, y: f64, e: &ScrollWheelEvent, cx: &mut Context<Self>) {
        // Control and a scroll, or two fingers pinched on the touchpad: the page zooms.
        if e.modifiers.control && !e.modifiers.alt {
            self.scroll_zoom(e, cx);
            return;
        }
        let m = mods(&e.modifiers);
        let sc = &mut self.scroll;
        if sc.id != id {
            *sc = Scroll::default();
        }
        sc.id = id;
        sc.at = (x, y);
        sc.mods = m;
        let now = std::time::Instant::now();
        match e.delta {
            gpui::ScrollDelta::Pixels(p) => {
                let (dx, dy) = (f64::from(f32::from(p.x)) / 2.5, f64::from(f32::from(p.y)) / 2.5);
                if matches!(e.touch_phase, gpui::TouchPhase::Ended) {
                    // Fingers up: glide on if it was moving (and recently).
                    let fresh = sc.last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(80));
                    sc.gliding = fresh && (sc.v.0.abs() > 0.8 || sc.v.1.abs() > 0.8);
                } else {
                    sc.gliding = false;
                    sc.wheel = (0.0, 0.0);
                    // Speed in pixels a 16 ms frame, smoothed over the last few events.
                    let dt = sc.last.map(|t| now.duration_since(t).as_secs_f64() * 1000.0).unwrap_or(16.0).clamp(4.0, 50.0);
                    let inst = (dx * 16.0 / dt, dy * 16.0 / dt);
                    sc.v = (sc.v.0 * 0.4 + inst.0 * 0.6, sc.v.1 * 0.4 + inst.1 * 0.6);
                    sc.last = Some(now);
                    self.engine.send(Cmd::Scroll { id, x, y, dx, dy, mods: m });
                }
            }
            gpui::ScrollDelta::Lines(l) => {
                // A notch: a little over two lines of text, travelled over a few frames.
                sc.gliding = false;
                sc.wheel.0 += f64::from(l.x) * 20.0 / 2.5;
                sc.wheel.1 += f64::from(l.y) * 20.0 / 2.5;
            }
        }
        self.run_scroll(cx);
    }

    /// The frames for gliding and wheel travel, while there is any.
    fn run_scroll(&mut self, cx: &mut Context<Self>) {
        let sc = &self.scroll;
        let busy = sc.gliding || sc.wheel.0.abs() > 0.3 || sc.wheel.1.abs() > 0.3;
        if !busy || sc.running {
            return;
        }
        self.scroll.running = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let more = this.update(cx, |b: &mut Browser, _cx| b.scroll_frame()).unwrap_or(false);
            if !more {
                let _ = this.update(cx, |b: &mut Browser, _cx| b.scroll.running = false);
                break;
            }
        })
        .detach();
    }

    /// One frame: a share of the wheel's travel, and the glide slowing down. False once it is still.
    fn scroll_frame(&mut self) -> bool {
        let sc = &mut self.scroll;
        let (mut dx, mut dy) = (0.0, 0.0);
        if sc.wheel.0.abs() > 0.3 || sc.wheel.1.abs() > 0.3 {
            let k = 0.28;
            let (sx, sy) = (sc.wheel.0 * k, sc.wheel.1 * k);
            let (sx, sy) = (if sc.wheel.0.abs() < 1.0 { sc.wheel.0 } else { sx }, if sc.wheel.1.abs() < 1.0 { sc.wheel.1 } else { sy });
            sc.wheel.0 -= sx;
            sc.wheel.1 -= sy;
            dx += sx;
            dy += sy;
        }
        if sc.gliding {
            // Friction: a flick at speed glides about a third of a second to a second.
            sc.v = (sc.v.0 * 0.95, sc.v.1 * 0.95);
            dx += sc.v.0;
            dy += sc.v.1;
            if sc.v.0.abs() < 0.25 && sc.v.1.abs() < 0.25 {
                sc.gliding = false;
                sc.v = (0.0, 0.0);
            }
        }
        if dx != 0.0 || dy != 0.0 {
            let (id, (x, y), m) = (sc.id, sc.at, sc.mods);
            self.engine.send(Cmd::Scroll { id, x, y, dx, dy, mods: m });
        }
        self.scroll.gliding || self.scroll.wheel.0.abs() > 0.3 || self.scroll.wheel.1.abs() > 0.3
    }

    /// A click or a new tab stops a glide.
    fn stop_scroll(&mut self) {
        self.scroll.gliding = false;
        self.scroll.wheel = (0.0, 0.0);
        self.scroll.v = (0.0, 0.0);
    }

    /// Arc's favourites: the bookmarks bar's sites as icon tiles in the sidebar, four to a row.
    fn arc_favorites(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = self.theme;
        let favs = self.bookmarks.favorites();
        if !self.prefs.bookmarks_bar || favs.is_empty() {
            return None;
        }
        let tile_w = ((self.side_full - 16.0 - 18.0) / 4.0).floor();
        let mut grid = div().id("arc_favs").pt(px(10.0)).flex().flex_wrap().gap(px(6.0))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, e: &MouseDownEvent, _w, cx| {
                if b.bk_menu.is_none() {
                    b.editing = false;
                    b.bar_menu = Some(e.position);
                    cx.notify();
                }
            }));
        for (i, item) in favs.into_iter().enumerate() {
            let (url, title) = (item.url, item.title);
            let label = if title.is_empty() { web::split_uri(&url).0 } else { title.clone() };
            let initial = label.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
            let hid: SharedString = format!("af{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let tint = self.springs.get(&format!("af_t{i}"), if over { 1.0 } else { 0.0 }, 140.0, 0.0) as f32;
            let (u1, u2, u3) = (url.clone(), url.clone(), url.clone());
            grid = grid.child(
                div().id(hid).w(px(tile_w)).h(px(40.0)).rounded(px(t.r_sm)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                    .bg(theme::mix(t.hover, t.sel, tint))
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, e: &ClickEvent, _w, cx| b.open_with(u1.clone(), &e.modifiers(), cx)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |b, _e: &MouseDownEvent, _w, cx| { let after = b.current; b.open_behind(u2.clone(), false, after, cx) }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |b, e: &MouseDownEvent, _w, cx| {
                        b.editing = false; b.bk_menu = Some((u3.clone(), e.position));
                        cx.notify();
                    }))
                    .child(self.site_icon(&url, 18.0, 5.0, initial, 10.0, false)),
            );
        }
        Some(grid.into_any_element())
    }

    /// Safari's tab bar: flat, equal-width tabs under the toolbar; pinned ones compact at the left.
    /// Bookmarks as a row under the tabs.
    fn bookmarks_bar(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let favs = self.bookmarks.favorites();
        let want = self.prefs.bookmarks_bar && !favs.is_empty();
        let h = self.springs.get("bkbar_h", if want { 30.0 } else { 0.0 }, 200.0, 0.5) as f32;
        if h < 1.0 {
            return div().into_any_element();
        }
        let mut row = div().id("bkbar").h(px(30.0)).flex().items_center().gap(px(2.0)).px(px(8.0))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, e: &MouseDownEvent, _w, cx| {
                if b.bk_menu.is_none() {
                    b.editing = false;
                    b.bar_menu = Some(e.position);
                    cx.notify();
                }
            }));
        for (i, item) in favs.into_iter().enumerate() {
            let (url, title) = (item.url, item.title);
            let u3 = url.clone();
            let hid: SharedString = format!("bk{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let (u1, u2) = (url.clone(), url.clone());
            let label = if title.is_empty() { web::split_uri(&url).0 } else { title.clone() };
            let initial = label.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
            row = row.child(
                div().id(hid).h(px(24.0)).px(px(9.0)).rounded(px(t.r_sm - 1.0)).flex().items_center().gap(px(6.0)).flex_none().max_w(px(190.0)).cursor(CursorStyle::PointingHand)
                    .bg(if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, e: &ClickEvent, _w, cx| {
                        let id = b.current;
                        if b.tabs.iter().any(|x| x.id == id) {
                            b.open_with(u1.clone(), &e.modifiers(), cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |b, _e: &MouseDownEvent, _w, cx| { let after = b.current; b.open_behind(u2.clone(), false, after, cx) }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |b, e: &MouseDownEvent, _w, cx| {
                        b.editing = false; b.bk_menu = Some((u3.clone(), e.position));
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(self.site_icon(&url, 14.0, 4.0, initial, 8.5, false))
                    .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink2).child(label)),
            );
        }
        div().h(px(h)).overflow_hidden().border_b_1().border_color(t.rule).child(row).into_any_element()
    }

    /// Closed tabs still shrinking away, at their place in the bar (those past the end at the end).
    fn ghosts_at(&mut self, mut row: gpui::Div, pos: usize, end: bool, classic: bool) -> gpui::Div {
        let t = self.theme;
        let here: Vec<(u64, String, f32)> = self.ghosts.iter().filter(|g| if end { g.0 >= pos } else { g.0 == pos }).map(|g| (g.1, g.2.clone(), g.3)).collect();
        for (id, title, w) in here {
            let v = self.springs.get(&format!("gh{id}"), 0.0, 190.0, 0.0) as f32;
            if v < 0.02 {
                self.ghosts.retain(|g| g.1 != id);
                continue;
            }
            row = row.child(
                div().h(px(if classic { TABS_H_CLASSIC - 9.0 } else { 31.0 })).w(px(w * v)).flex_none().overflow_hidden().opacity(v * v).px(px(10.0)).flex().items_center()
                    .child(div().whitespace_nowrap().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink2).child(title)),
            );
        }
        row
    }

    fn tabbar(&mut self, active_win: bool, win_w: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let classic = self.style == Style::Classic;
        let want = self.layout == Layout::Bar;
        let bar_h = if classic { TABS_H_CLASSIC } else { TABS_H };
        let h = self.springs.get("tabbar_h", if want { bar_h as f64 } else { 0.0 }, 200.0, 0.5) as f32;
        if h < 1.0 {
            return div().into_any_element();
        }
        let ids: Vec<(u64, bool, Option<u32>)> = self.tabs.iter().map(|x| (x.id, x.pinned, x.group)).collect();
        let mut row = div().h(px(bar_h)).flex().items_center().gap(px(3.0)).px(px(8.0));
        // How wide a tab may be: the row's room shared out, so however many there are, they all fit
        // beside the new-tab button (and, in the classic style, the window's buttons and a bit of
        // strip to drag the window by). Narrow, a tab is its icon only.
        let gap = if self.drop_hint.is_some() && self.drop_at.get().is_some() { DROP_GAP } else { 0.0 };
        let tab_w = {
            let mut shown = 0usize;
            let mut pins = 0usize;
            let mut chips = 0usize;
            let mut last: Option<u32> = None;
            for (id, pinned, group) in ids.iter() {
                if *group != last {
                    if group.is_some() {
                        chips += 1;
                    }
                    last = *group;
                }
                let folded = group.is_some_and(|g| self.group(g).is_some_and(|x| x.collapsed));
                if folded && *id != self.current {
                    continue;
                }
                if *pinned { pins += 1 } else { shown += 1 }
            }
            let reserved = 16.0 + 36.0 + if classic { 23.0 + 110.0 + 48.0 } else { 0.0 } + pins as f32 * 43.0 + chips as f32 * 34.0;
            let room = (win_w - reserved - gap).max(0.0);
            if shown == 0 { 190.0 } else { (room / shown as f32 - 3.0).clamp(30.0, 190.0) }
        };
        let narrow = tab_w < 64.0;
        let mut last_group: Option<u32> = None;
        if classic {
            row = row.pl(px(10.0)).children((!neutral()).then(|| div().w(px(3.0)).h(px(16.0)).flex_none().mx(px(5.0)).rounded(px(2.0)).bg(if active_win { t.accent } else { t.ink3 })));
        }
        let n_tabs = ids.len();
        let mut strip = div().h_full().flex().flex_none().items_center().gap(px(3.0));
        for (pos, (id, pinned, group)) in ids.into_iter().enumerate() {
            strip = self.ghosts_at(strip, pos, false, classic);
            // A group starts: its chip; a folded one shows only that (and the tab in view, if in it).
            if group != last_group {
                if let Some(g) = group {
                    let chip = self.group_chip(g, if classic { 26.0 } else { 24.0 }, cx);
                    strip = strip.child(div().flex_none().pl(px(if last_group.is_some() || row_has_tabs(&self.tabs, id) { 4.0 } else { 0.0 })).child(chip));
                }
                last_group = group;
            }
            let folded = group.is_some_and(|g| self.group(g).is_some_and(|x| x.collapsed));
            if folded && id != self.current {
                continue;
            }
            let gcolor = group.and_then(|g| self.group(g)).map(|x| groups::color(x.color));
            let Some(tab) = self.tabs.iter().find(|x| x.id == id) else { continue };
            let title = Self::label_of(tab);
            let tab_uri = tab.uri.clone();
        let tab_private = tab.private;
        let tab_internal = tab.internal;
            let loading = tab.loading;
            let lazy = tab.lazy;
            let active = id == self.current;
            let hid = format!("tab{id}");
            let over = self.hov(&hid) && !self.tab_drag.as_ref().is_some_and(|d| d.moved);
            let tint = self.springs.get(&format!("tt_{id}"), if over { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
            let act = self.springs.get(&format!("ta_{id}"), if active { 1.0 } else { 0.0 }, 190.0, 0.7) as f32;
            let picked_on = self.springs.get(&format!("tp_{id}"), if self.is_picked(id) { 1.0 } else { 0.0 }, 150.0, 0.0) as f32;
        let bg = theme::mix(solid_tab_bg(&t, act.max(0.7 * picked_on), tint), t.accent, 0.14 * picked_on);
            let hid2 = hid.clone();
            let initial = title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
            let close_over = self.hov(&format!("x{id}"));
            let mut el = div().id(SharedString::from(hid)).relative().h(px(if classic { TABS_H_CLASSIC - 9.0 } else { 31.0 })).rounded(px(t.r_sm - 1.0)).bg(bg).flex().items_center().justify_center().gap(px(7.0)).px(px(if narrow && !pinned { 4.0 } else { 10.0 })).cursor(CursorStyle::PointingHand)
                .children((act > 0.02).then(|| {
                    // The open tab's line: along its whole width, out from the middle as it opens.
                    let inset = if pinned || narrow { 7.0 } else { 9.0 };
                    let half = (if pinned { 40.0 } else { tab_w }) / 2.0 - inset;
                    let side = inset + (1.0 - act.clamp(0.0, 1.0)) * half.max(0.0);
                    div().absolute().left(px(side)).right(px(side)).bottom(px(2.0)).h(px(3.0)).rounded(px(1.5)).bg(t.accent).opacity(act.clamp(0.0, 1.0).sqrt())
                }))
                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some(hid2.clone()) } else if b.hovered.as_deref() == Some(hid2.as_str()) { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |b, e: &ClickEvent, w, cx| {
                    if b.dragged_recently() || b.tab_pick_click(id, e, w, cx) {
                        return;
                    }
                    if b.current == id && e.click_count() == 1 {
                        b.open_current_address(w, cx);
                    } else {
                        b.select(id, cx);
                    }
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |b, e: &MouseDownEvent, _w, cx| {
                    b.editing = false; b.menu = Some((id, e.position));
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |b, _e: &MouseDownEvent, _w, cx| b.close_tab(id, cx)));
            // A new tab opens out from nothing, the ones after it sliding along.
            let born = self.springs.enter(&format!("tb{id}"), 230.0, 0.0) as f32;
            let grow = born.clamp(0.0, 1.0);
            el = el.opacity(quick(born));
            // In a group: a line of its colour along the tab's top.
            if let Some(c) = gcolor {
                el = el.child(div().absolute().left(px(6.0)).right(px(6.0)).top(px(1.0)).h(px(2.0)).rounded(px(1.0)).bg(c));
            }
            let (off, lifted) = self.tab_offset(id);
            let out = self.tab_drag.as_ref().is_some_and(|d| d.id == id && d.detached);
            el = el.left(px(off.0)).top(px(off.1)).when(out, |e| e.opacity(0.3)).when(lifted, |e| e.bg(lifted_bg(&t)).border_1().border_color(with_alpha(t.ink, 0.12)).shadow_md());
            el = el.on_mouse_down(MouseButton::Left, cx.listener(move |b, e: &MouseDownEvent, _w, cx| { b.tab_drag_start(id, e.position); cx.notify(); })).child(self.drag_probe(id, off));
            el = if pinned { el.w(px(40.0 * grow)).flex_none() } else { el.w(px(tab_w * grow)).flex_none() };
            if grow < 0.999 {
                el = el.overflow_hidden();
            }
            el = el.child(self.tab_icon(tab_private, tab_internal, &tab_uri, 16.0, 4.0, initial, 9.5, loading));
            if !pinned && !narrow {
                el = el.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(if active { t.ink } else { t.ink2 }).opacity(if lazy { 0.6 } else { 1.0 }).child(title))
                    .children(self.audio_btn(id, 12.0, cx))
                    .children((over || close_over || active).then(|| {
                        div().id(SharedString::from(format!("x{id}"))).size(px(18.0)).flex_none().rounded(px((t.r_sm - 4.0).clamp(0.0, 9.0))).bg(if close_over { t.sel } else { gpui::rgba(0) }).flex().items_center().justify_center()
                            .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                let k = format!("x{id}");
                                if *h { b.hovered = Some(k) } else if b.hov(&k) { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.close_tab(id, cx)))
                            .child(icons::icon("x", 11.0, t.ink2, t.accent, false, false))
                    }));
            }
            strip = strip.child(if lifted { gpui::deferred(el).with_priority(1).into_any_element() } else { el.into_any_element() });
        }
        strip = self.ghosts_at(strip, n_tabs, true, classic);
        // The tabs scroll sideways when even at their narrowest they do not fit (the wheel too); the
        // open one is brought into view when it changes.
        let sh = self.tabs_scroll.clone();
        if self.tabs_scroll_for != self.current {
            if let Some(b) = self.tab_bounds.borrow().get(&self.current).copied() {
                let view = sh.bounds();
                if view.size.width > px(0.0) {
                    let mut off = sh.offset();
                    if b.origin.x + b.size.width > view.origin.x + view.size.width {
                        off.x -= b.origin.x + b.size.width - (view.origin.x + view.size.width) + px(8.0);
                    } else if b.origin.x < view.origin.x {
                        off.x += view.origin.x - b.origin.x + px(8.0);
                    }
                    off.x = off.x.min(px(0.0));
                    sh.set_offset(off);
                    self.tabs_scroll_for = self.current;
                }
            }
        }
        // Room at the end for the tabs that part for an incoming one (they would be cut off).
        if gap > 0.0 {
            strip = strip.child(div().flex_none().w(px(gap)).h_full());
        }
        let sh2 = sh.clone();
        row = row.child(
            div().id("tabs_scroll").flex_shrink().min_w_0().h_full().overflow_x_scroll().track_scroll(&sh)
                .on_scroll_wheel(move |e: &gpui::ScrollWheelEvent, _w, cx| {
                    let d = e.delta.pixel_delta(px(20.0));
                    if f32::from(d.x).abs() < f32::from(d.y).abs() {
                        let mut off = sh2.offset();
                        let max = sh2.max_offset().width;
                        off.x = (off.x + d.y).clamp(-max, px(0.0));
                        sh2.set_offset(off);
                        cx.stop_propagation();
                    }
                })
                .child(strip),
        );
        // New tab: right after the last tab, and not pushed along as tabs share the row.
        let plus = self.tool("t_newtab", "newTab", true, false, false, cx, |b, w, cx| { b.new_tab(None, cx); b.open_palette("", w, cx); });
        row = row.child(plus);
        if classic {
            let wb = self.window_buttons(cx);
            row = row
                .child(div().id("strip_drag").flex_1().h_full().on_mouse_down(MouseButton::Left, cx.listener(|_b, e: &MouseDownEvent, w, _cx| {
                    if e.click_count == 2 { w.zoom_window() } else { w.start_window_move() }
                })))
                .child(wb);
            return self.strip_menu_on(div().id("tabstrip").h(px(h)).flex_none().overflow_hidden().child(row), cx).into_any_element();
        }
        self.strip_menu_on(div().id("tabstrip").h(px(h)).flex_none().overflow_hidden().border_b_1().border_color(t.rule).child(row), cx).into_any_element()
    }

    /// The tab sidebar (Safari's sidebar): pinned tiles, the tabs, a "+ New tab" row.
    fn sidebar(&mut self, header: Option<gpui::AnyElement>, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let want = self.layout == Layout::Side;
        let full = self.side_full;
        let w = self.springs.get("side_w", if want { full as f64 } else { 0.0 }, 200.0, 0.55) as f32;
        if w < 1.0 {
            return div().into_any_element();
        }
        let pins: Vec<u64> = self.tabs.iter().filter(|x| x.pinned).map(|x| x.id).collect();
        let loose: Vec<u64> = self.tabs.iter().filter(|x| !x.pinned).map(|x| x.id).collect();
        let mut pin_row = div().flex().flex_wrap().gap(px(6.0)).pb(px(8.0));
        for id in pins.iter() {
            let tile = self.pin_tile(*id, cx);
            pin_row = pin_row.child(tile);
        }
        let mut list = div().flex().flex_col().gap(px(2.0));
        // Groups: a header, then their tabs under it (unless folded), set in by a line of their colour.
        let mut last_group: Option<u32> = None;
        for id in loose {
            let group = self.tabs.iter().find(|x| x.id == id).and_then(|x| x.group);
            if group != last_group {
                if let Some(g) = group {
                    let h = self.group_header(g, cx);
                    list = list.child(div().pt(px(4.0)).child(h));
                }
                last_group = group;
            }
            let row = self.tab_row(id, false, cx);
            match group.and_then(|g| self.group(g)).cloned() {
                Some(g) if g.collapsed && id != self.current => {}
                Some(g) => list = list.child(div().ml(px(14.0)).pl(px(8.0)).border_l_2().border_color(with_alpha(groups::color(g.color), 0.7)).child(row)),
                None => list = list.child(row),
            }
        }
        let new_over = self.hov("newtab");
        let new_tint = self.springs.get("newtab_t", if new_over { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
        list = list.child(
            div().id("newtab").h(px(34.0)).px(px(8.0)).rounded(px(t.r_sm)).bg(with_alpha(t.hover, t.hover.a * new_tint)).flex().items_center().gap(px(10.0)).cursor(CursorStyle::PointingHand)
                .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some("newtab".into()) } else if b.hov("newtab") { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(|b, _e: &ClickEvent, w, cx| {
                    b.new_tab(None, cx);
                    b.open_palette("", w, cx);
                }))
                .child(div().w(px(20.0)).flex_none().flex().justify_center().child(icons::icon("newTab", 16.0, t.ink3, t.accent, false, false)))
                .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink3).child("New tab")),
        );
        div().w(px(w)).h_full().flex_none().overflow_hidden().border_r_1().border_color(t.rule).child(
            div().w(px(full)).h_full().p(px(8.0)).flex().flex_col()
                .children(header.map(|h| div().mx(px(-8.0)).mt(px(-8.0)).child(h)))
                .children((!pins.is_empty()).then(|| pin_row))
                .child(self.strip_menu_on(div().id("tabs").flex_1().min_h_0().overflow_y_scroll().child(list), cx)),
        )
        .into_any_element()
    }

    /// The address field, open: it grows in place over the toolbar and lists tabs and pages below.
    fn palette(&mut self, ww: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let v = self.springs.enter("e:palette", 190.0, 0.7) as f32;
        let rows = self.suggestions(cx);
        let sel = self.sel.min(rows.len().saturating_sub(1));
        // Under the field, as wide as it (it is measured as it is drawn); centred at the top until it has been.
        let ab = self.addr_bounds.get();
        let measured = f32::from(ab.size.width) > 50.0;
        let fw = (ww - 2.0 * CLUSTER - 24.0).clamp(220.0, 760.0);
        let (left, top, width) = if measured {
            (f32::from(ab.origin.x), f32::from(ab.origin.y) + f32::from(ab.size.height) + 6.0, f32::from(ab.size.width).max(320.0).min(ww - 16.0))
        } else {
            ((ww - fw) / 2.0, BAR_H, fw)
        };
        let left = left.min(ww - width - 8.0).max(8.0);
        let mut list = div().flex().flex_col().p(px(6.0)).gap(px(2.0));
        for (i, r) in rows.iter().enumerate() {
            let on = i == sel;
            let hid = format!("sg{i}");
            list = list.child(
                div().id(SharedString::from(hid)).h(px(42.0)).px(px(10.0)).rounded(px(t.r_sm)).bg(if on { t.sel } else { gpui::rgba(0) }).flex().items_center().gap(px(11.0)).cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h {
                            b.sel = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                        b.sel = i;
                        b.pick(cx);
                    }))
                    .child(icons::icon(match r.act { Act::Go(_) => "search", Act::Tab(_) => "globe", Act::Page(_) => "settings" }, 15.0, if on { t.accent } else { t.ink3 }, t.accent, false, false))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().justify_center()
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(r.label.clone()))
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.0)).text_color(t.ink3).child(r.sub.clone())),
                    ),
            );
        }
        // A click anywhere but the field and the list closes it; the field above stays live for typing.
        let field_click = move |p: gpui::Point<Pixels>| measured && ab.contains(&p);
        div().id("palette_scrim").absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(move |b, e: &MouseDownEvent, _w, cx| {
                if !field_click(e.position) {
                    b.close_palette(cx);
                }
            }))
            .children((!rows.is_empty()).then(|| {
                div().absolute().left(px(left)).top(px(top - (1.0 - v) * 8.0)).w(px(width)).opacity((v * 3.5).clamp(0.0, 1.0)).rounded(px(t.r_sm + 6.0)).bg(t.dialog).border_1().border_color(t.edge).overflow_hidden().flex().flex_col().occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .child(list)
            }))
            .into_any_element()
    }

    /// The main menu, under the hamburger: what Safari's menus hold that this browser can do, shortcuts at the right.
    fn hamburger(&mut self, sp: Space, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let ww = sp.bw;
        let v = self.menu_v;
        let side = self.layout == Layout::Side;
        let zoom = self.tabs.iter().find(|x| x.id == self.current).map(|x| (x.zoom * 100.0).round() as i32).unwrap_or(100);
        type Act = Box<dyn Fn(&mut Browser, &mut Context<Browser>)>;
        enum It {
            Row(&'static str, String, String, Act),
            Sep,
            Zoom,
        }
        let items: Vec<It> = vec![
            It::Row("newTab", "New tab".into(), self.keymap.hint("new_tab"), Box::new(|b, cx| { b.new_tab(None, cx); b.want_open_palette = true; })),
            It::Row("shield", "New private tab".into(), self.keymap.hint("new_private_tab"), Box::new(|b, cx| { b.new_private_tab(None, cx); b.want_open_palette = true; })),
            It::Row("layout", "New window".into(), self.keymap.hint("new_window"), Box::new(|b, cx| b.new_window(cx))),
            It::Row("shield", "New private window".into(), self.keymap.hint("new_private_window"), Box::new(|b, cx| b.new_private_window(cx))),
            It::Row("refresh", "Reopen closed tab".into(), self.keymap.hint("reopen_tab"), Box::new(|b, cx| b.reopen_closed(cx))),
            It::Row("grid", "All tabs".into(), self.keymap.hint("tab_overview"), Box::new(|b, cx| b.open_overview(cx))),
            It::Row("key", "Passwords".into(), self.keymap.hint("passwords"), Box::new(|b, cx| b.pw_need(passwords_ui::PwAction::Manager, cx))),
            It::Row("download", "Downloads".into(), self.keymap.hint("downloads_page"), Box::new(|b, cx| b.open_page_tab(2, cx))),
            It::Row("list", "Bookmarks".into(), self.keymap.hint("bookmarks"), Box::new(|b, cx| { b.bm_open = true; b.want_bm_focus = true; cx.notify(); })),
            It::Row("timer", "History".into(), self.keymap.hint("history"), Box::new(|b, cx| b.open_page_tab(3, cx))),
            It::Row("star", "Bookmark this page".into(), self.keymap.hint("bookmark"), Box::new(|b, cx| b.toggle_bookmark(cx))),
            It::Row("panels", if self.prefs.bookmarks_bar { "Hide the bookmarks bar".into() } else { "Show the bookmarks bar".into() }, self.keymap.hint("bookmarks_bar"), Box::new(|b, cx| { let on = !b.prefs.bookmarks_bar; b.set_prefs(|p| p.bookmarks_bar = on, cx); })),
            It::Sep,
            It::Zoom,
            It::Row("doc", "Reader view".into(), self.keymap.hint("reader"), Box::new(|b, cx| b.start_reader(cx))),
            It::Row("globe", "Open page in Firefox".into(), self.keymap.hint("open_firefox"), Box::new(|b, cx| { let u = b.tabs.iter().find(|x| x.id == b.current).map(|x| x.uri.clone()).unwrap_or_default(); b.open_in_firefox(&u, cx); })),
            It::Row("downloadTray", "Save page".into(), self.keymap.hint("save_page"), Box::new(|b, cx| b.save_page(cx))),
            It::Row("file", "Print or save as PDF…".into(), self.keymap.hint("print"), Box::new(|b, cx| b.print_page(cx))),
            It::Row("camera", "Screenshot of the whole page".into(), self.keymap.hint("shot_page"), Box::new(|b, cx| b.screenshot(true, cx))),
            It::Row("crop", "Screenshot of what's in view".into(), self.keymap.hint("shot_view"), Box::new(|b, cx| b.screenshot(false, cx))),
            It::Row("pip", if self.pip.as_ref().is_some_and(|p| p.0 == self.current) { "Back from picture-in-picture".into() } else { "Picture-in-picture".into() }, self.keymap.hint("pip"), Box::new(|b, cx| { let id = b.current; b.toggle_pip(id, cx); })),
            It::Row("search", "Find in page…".into(), self.keymap.hint("find"), Box::new(|b, _cx| b.want_find = true)),
            It::Row("translate", "Translate page…".into(), self.keymap.hint("translate"), Box::new(|b, cx| b.tr_toggle_panel(cx))),
            It::Sep,
            It::Row("panelsTopLeft", if side { "Show the tab bar".into() } else { "Show the tab sidebar".into() }, self.keymap.hint("sidebar"), Box::new(move |b, cx| b.set_layout(if side { Layout::Bar } else { Layout::Side }, cx))),
            It::Sep,
            It::Row("settings", "Settings…".into(), self.keymap.hint("settings"), Box::new(|b, cx| b.open_settings_tab(cx))),
        ];
        // Under its button: at the right of the toolbar; under the tab strip in the Firefox and Chrome
        // style; in the sidebar, at its top, for Arc.
        let (mx, my) = match self.style {
            Style::Arc => ((self.side_full - 272.0 - 8.0).max(8.0), 44.0),
            Style::Classic if self.layout == Layout::Bar => (ww - 288.0, TABS_H_CLASSIC + BAR_H - 4.0),
            _ => (ww - 288.0, BAR_H - 4.0),
        };
        // Its height: rows, lines, the zoom row, padding and border.
        let tall = items.iter().map(|it| match it { It::Row(..) => 34.0, It::Sep => 11.0, It::Zoom => 40.0 }).sum::<f32>() + 14.0;
        let (mx, mut my) = (mx + sp.ox, my + sp.oy);
        // No room under its button before the screen's bottom (a window low on the screen): over the
        // button, or as high as it fits.
        if my + tall > sp.h - 8.0 {
            let over = my - BAR_H - tall + 2.0;
            my = if over >= 8.0 { over } else { (sp.h - tall - 8.0).max(8.0) };
        }
        let mut m = div().absolute().left(px(mx)).top(px(my + (1.0 - v) * 10.0)).w(px(272.0)).opacity(quick(v)).rounded(px((t.r_sm + 8.0).min(18.0))).bg(t.dialog).border_1().border_color(with_alpha(t.ink, 0.12)).shadow_lg().p(px(6.0)).flex().flex_col().occlude()
            .child(accent_edge(&t, (t.r_sm + 8.0).min(18.0)));
        for (i, it) in items.into_iter().enumerate() {
            match it {
                It::Sep => m = m.child(div().h(px(1.0)).mx(px(8.0)).my(px(5.0)).bg(t.rule)),
                It::Zoom => {
                    let mk = |id: &'static str, label: &'static str, by: f64, this: &mut Browser, cx: &mut Context<Browser>| {
                        let over = this.hov(id);
                        div().id(id).w(px(38.0)).h(px(28.0)).rounded(px(t.r_sm)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                            .bg(if over { t.sel } else { t.hover }).text_size(px(14.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
                            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.zoom(by); cx.notify(); }))
                            .child(label)
                    };
                    let minus = mk("hz_minus", "−", -0.1, self, cx);
                    let plus = mk("hz_plus", "+", 0.1, self, cx);
                    let reset_over = self.hov("hz_reset");
                    m = m.child(
                        div().h(px(40.0)).px(px(10.0)).flex().items_center().gap(px(6.0))
                            .child(div().w(px(26.0)).flex_none().child(icons::icon("monitor", 15.0, t.ink2, t.accent, false, false)))
                            .child(div().flex_1().text_size(px(13.0)).text_color(t.ink).child("Zoom"))
                            .child(minus)
                            .child(
                                div().id("hz_reset").min_w(px(52.0)).h(px(28.0)).rounded(px(t.r_sm)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                                    .bg(if reset_over { t.sel } else { gpui::rgba(0) }).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
                                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                                        if *h { b.hovered = Some("hz_reset".into()) } else if b.hov("hz_reset") { b.hovered = None }
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { b.zoom(0.0); cx.notify(); }))
                                    .child(format!("{zoom}%")),
                            )
                            .child(plus),
                    );
                }
                It::Row(icon, label, keys, run) => {
                    let hid: SharedString = format!("hm{i}").into();
                    let hid2 = hid.clone();
                    let run = Rc::new(run);
                    m = m.child(
                        div().id(hid.clone()).h(px(34.0)).px(px(10.0)).rounded(px(t.r_sm)).flex().items_center().cursor(CursorStyle::PointingHand)
                            .bg(if self.hov(&hid) { t.hover } else { gpui::rgba(0) })
                            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                                b.gear = false;
                                run(b, cx);
                                cx.notify();
                            }))
                            .child(div().w(px(26.0)).flex_none().child(icons::icon(icon, 15.0, t.ink2, t.accent, false, false)))
                            .child(div().flex_1().text_size(px(13.0)).text_color(t.ink).child(label))
                            .child(div().text_size(px(11.5)).text_color(t.ink3).child(keys)),
                    );
                }
            }
        }
        div().id("hm_scrim").absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.gear = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.gear = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .child(m)
            .into_any_element()
    }

    /// The menus (a tab's, the strip's, the engine's, a bookmark's, the page's, and the main one), in
    /// `sp`: the browser window itself, or the whole screen when they are drawn on a layer over it.
    fn menus(&mut self, sp: Space, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let at = |p: gpui::Point<Pixels>| gpui::point(p.x + px(sp.ox), p.y + px(sp.oy));
        let mut out: Vec<gpui::AnyElement> = vec![];
        if let Some(pos) = self.tb_menu.map(at) {
            let rows: Vec<(String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>)> = vec![
                ("Customize toolbar…".into(), Box::new(|b, cx| b.start_customizing(cx))),
            ];
            let y = f32::from(pos.y).min(sp.h - menu_height(&rows) - 8.0).max(8.0);
            out.push(self.menu_rows(rows, f32::from(pos.x).min(sp.w - MENU_W - 8.0), y, "tbm_", cx));
        }
        if let Some(pos) = self.strip_menu.map(at) {
            let rows = self.strip_rows();
            let y = f32::from(pos.y).min(sp.h - menu_height(&rows) - 8.0).max(8.0);
            out.push(self.menu_rows(rows, f32::from(pos.x).min(sp.w - MENU_W - 8.0), y, "sm_", cx));
        }
        if let Some((ids, pos)) = self.menu.and_then(|(i, p)| self.picked_with(i).map(|v| (v, at(p)))) {
            let rows = self.picked_rows(ids, cx);
            let y = f32::from(pos.y).min(sp.h - menu_height(&rows) - 8.0).max(8.0);
            out.push(self.menu_rows(rows, f32::from(pos.x).min(sp.w - MENU_W - 8.0), y, "tmm_", cx));
        } else if let Some((id, pos)) = self.menu.map(|(i, p)| (i, at(p))) {
            let pinned = self.tabs.iter().find(|x| x.id == id).map(|x| x.pinned).unwrap_or(false);
            let muted = self.tabs.iter().find(|x| x.id == id).map(|x| x.muted).unwrap_or(false);
            let rows: Vec<(String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>)> = vec![
                (if pinned { "Unpin tab".into() } else { "Pin tab".into() }, Box::new(move |b, cx| b.toggle_pin(id, cx))),
                (if muted { "Unmute tab".into() } else { "Mute tab".into() }, Box::new(move |b, cx| b.toggle_mute(id, cx))),
                ("Duplicate".into(), Box::new(move |b, cx| b.duplicate(id, cx))),
            ];
            let mut rows = rows;
            // Into a window of its own, or one of the others.
            if self.tabs.len() > 1 {
                rows.push(("Move to new window".into(), Box::new(move |b, cx| b.move_tab(id, None, cx))));
            }
            for (_k, w, name) in windows::others(self.wid, self.private_win, cx) {
                rows.push((format!("Move to “{name}”"), Box::new(move |b, cx| b.move_tab(id, Some(w.clone()), cx))));
            }
            // Groups: into a new one or one there is, or out of its own.
            let in_group = self.tabs.iter().find(|x| x.id == id).and_then(|x| x.group);
            let mut rows = rows;
            rows.push(("-".into(), Box::new(|_b, _cx| {})));
            match in_group {
                Some(_) => rows.push(("Remove from group".into(), Box::new(move |b, cx| b.remove_from_group(id, cx)))),
                None => {
                    rows.push(("Add to new group".into(), Box::new(move |b, cx| b.new_group(id, cx))));
                    for g in self.groups.clone() {
                        let label = self.group_label(g.id);
                        rows.push((format!("Add to “{label}”"), Box::new(move |b, cx| b.add_to_group(id, g.id, cx))));
                    }
                }
            }
            rows.push(("-".into(), Box::new(|_b, _cx| {})));
            if self.can_sleep(id, true) {
                rows.push(("Put to sleep".into(), Box::new(move |b, cx| b.sleep_now(vec![id], cx))));
            }
            if self.tabs.iter().any(|t| t.id != id && self.can_sleep(t.id, false)) {
                rows.push(("Put other tabs to sleep".into(), Box::new(move |b, cx| {
                    let ids = b.tabs.iter().filter(|t| t.id != id && b.can_sleep(t.id, false)).map(|t| t.id).collect();
                    b.sleep_now(ids, cx);
                })));
            }
            if let Some(s) = self.tabs.iter().find(|x| x.id == id && x.uri.starts_with("http") && !x.private).map(|x| sleep::site(&x.uri)) {
                let label = if self.prefs.awake_sites.contains(&s) { format!("Let {s} sleep") } else { format!("Never put {s} to sleep") };
                rows.push((label, Box::new(move |b, cx| b.toggle_awake_site(id, cx))));
            }
            rows.push(("-".into(), Box::new(|_b, _cx| {})));
            rows.extend::<Vec<(String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>)>>(vec![
                ("Close other tabs".into(), Box::new(move |b, cx| b.close_others(id, cx))),
                ("Close duplicate tabs".into(), Box::new(move |b, cx| b.close_duplicates(cx))),
                ("Close".into(), Box::new(move |b, cx| b.close_tab(id, cx))),
            ]);
            let y = f32::from(pos.y).min(sp.h - menu_height(&rows) - 8.0).max(8.0);
            out.push(self.menu_rows(rows, f32::from(pos.x).min(sp.w - MENU_W - 8.0), y, "tm_", cx));
        }
        if self.eng_menu {
            // The engine to search with: the same choice as in Settings → General.
            let cur = self.prefs.search.clone();
            let mut rows: Vec<(String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>)> = crate::prefs::ENGINES
                .iter()
                .map(|e| {
                    let key = e.0;
                    (format!("{}{}", e.1, if e.0 == cur { "   ✓" } else { "" }), Box::new(move |b: &mut Browser, cx: &mut Context<Browser>| {
                        b.set_prefs(|p| p.search = key.to_string(), cx);
                    }) as Box<dyn Fn(&mut Browser, &mut Context<Browser>)>)
                })
                .collect();
            rows.push(("-".into(), Box::new(|_b, _cx| {})));
            rows.push(("Search settings…".into(), Box::new(|b, cx| { b.open_settings_tab(cx); b.s_page = 0; })));
            let ab = self.addr_bounds.get();
            let n = menu_height(&rows);
            out.push(self.menu_rows(rows, (f32::from(ab.origin.x) + sp.ox).max(8.0), {
                let below = f32::from(ab.origin.y) + sp.oy + f32::from(ab.size.height) + 6.0;
                if below + n > sp.h - 8.0 { (f32::from(ab.origin.y) + sp.oy - n - 6.0).max(8.0) } else { below }
            }, "em_", cx));
        }
        // A bookmark's menu, and the bar's (as Firefox has them).
        if self.bk_menu.is_some() || self.bar_menu.is_some() {
            type Row = (String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>);
            let clip = cx.read_from_clipboard().and_then(|c| c.text()).map(|t| t.trim().to_string()).filter(|t| (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace));
            let mut rows: Vec<Row> = vec![];
            let pos = if let Some((url, pos)) = self.bk_menu.clone() {
                let (u1, u2, u3, u4, u5, u6) = (url.clone(), url.clone(), url.clone(), url.clone(), url.clone(), url.clone());
                rows.push(("Open in new tab".into(), Box::new(move |b, cx| b.new_tab(Some(u1.clone()), cx))));
                rows.push(("Open in new private tab".into(), Box::new(move |b, cx| b.new_private_tab(Some(u2.clone()), cx))));
                rows.push(("-".into(), Box::new(|_b, _cx| {})));
                rows.push(("Edit bookmark…".into(), Box::new(move |b, cx| b.open_bm_form(Some(&u3), "", "", cx))));
                rows.push(("Delete bookmark".into(), Box::new(move |b, cx| { b.bookmarks.remove(&u4); cx.notify(); })));
                rows.push(("-".into(), Box::new(|_b, _cx| {})));
                rows.push(("Cut".into(), Box::new(move |b, cx| { cx.write_to_clipboard(gpui::ClipboardItem::new_string(u5.clone())); b.bookmarks.remove(&u5); cx.notify(); })));
                rows.push(("Copy".into(), Box::new(move |_b, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(u6.clone())))));
                at(pos)
            } else {
                let favs: Vec<String> = self.bookmarks.favorites().into_iter().map(|i| i.url).collect();
                rows.push((format!("{}Open all {}", if favs.is_empty() { "~" } else { "" }, if self.style == Style::Arc { "favorites" } else { "bookmarks" }), Box::new(move |b, cx| { for u in &favs { b.new_tab(Some(u.clone()), cx); } })));
                rows.push(("-".into(), Box::new(|_b, _cx| {})));
                at(self.bar_menu.unwrap_or_default())
            };
            // Paste: an address on the clipboard, as a bookmark on the bar.
            match clip {
                Some(u) => rows.push(("Paste".into(), Box::new(move |b, cx| { let title = web::split_uri(&u).0; b.bookmarks.add(&u, &title, crate::bookmarks::FAVORITES); cx.notify(); }))),
                None => rows.push(("~Paste".into(), Box::new(|_b, _cx| {}))),
            }
            rows.push(("-".into(), Box::new(|_b, _cx| {})));
            let can_mark = self.cur().is_some_and(|x| !x.internal && !web::is_newtab(&x.uri) && !x.uri.is_empty());
            // A new one: this page's address and name to start with (or nothing, on a page of our own).
            rows.push(("Add bookmark…".into(), Box::new(move |b, cx| {
                let (uri, title) = if can_mark { b.cur().map(|x| (x.uri.clone(), x.title.clone())).unwrap_or_default() } else { Default::default() };
                let uri = if b.bookmarks.has(&uri) { String::new() } else { uri };
                let title = if uri.is_empty() { String::new() } else { title };
                b.open_bm_form(None, &uri, &title, cx);
            })));
            rows.push(("Add folder…".into(), Box::new(|b, cx| { b.bm_open = true; b.bm_creating = true; b.want_bm_focus = true; cx.notify(); })));
            rows.push(("-".into(), Box::new(|_b, _cx| {})));
            rows.push((if self.style == Style::Arc { "Hide favorites".into() } else { "Hide the bookmarks bar".into() }, Box::new(|b, cx| b.set_prefs(|p| p.bookmarks_bar = false, cx))));
            rows.push(("Manage bookmarks".into(), Box::new(|b, cx| { b.bm_open = true; b.want_bm_focus = true; cx.notify(); })));
            let n = menu_height(&rows);
            let y = f32::from(pos.y).min(sp.h - n).max(8.0);
            out.push(self.menu_rows(rows, f32::from(pos.x).min(sp.w - MENU_W - 8.0), y, "bm_", cx));
        }
        if self.gear {
            out.push(self.hamburger(sp, cx));
        }
        if let Some(pos) = self.page_menu {
            let tab = self.tabs.iter().find(|x| x.id == self.current);
            let (link, image, editable, selection, back, fwd) = match tab {
                Some(x) => (x.link.clone(), x.image_uri.clone(), x.editable, x.selection, x.back, x.fwd),
                None => (None, None, false, false, false, false),
            };
            let id = self.current;
            type Row = (String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>);
            // As Firefox has it: back, forward, reload and the bookmark star in a row of their own at the top.
            let mut rows: Vec<Row> = vec![("@nav".into(), Box::new(|_b, _cx| {})), ("-".into(), Box::new(|_b, _cx| {}))];
            // A video on the page: into a window of its own.
            if self.media.get(&id).is_some_and(|m| m.video) {
                rows.push(("Picture-in-picture".into(), Box::new(move |b, cx| b.toggle_pip(id, cx))));
                rows.push(("-".into(), Box::new(|_b, _cx| {})));
            }
            if !link.is_some() && !editable && self.tabs.iter().any(|x| x.id == self.current && x.uri.starts_with("http") && !x.internal) {
                rows.push(("Save page".into(), Box::new(|b, cx| b.save_page(cx))));
            }
            let _ = (back, fwd);
            let sep = |rows: &mut Vec<Row>| {
                if rows.last().is_some_and(|r| r.0 != "-") {
                    rows.push(("-".into(), Box::new(|_b, _cx| {})));
                }
            };
            let page_uri = self.tabs.iter().find(|x| x.id == id).map(|x| x.uri.clone()).unwrap_or_default();
            let engine_name = self.prefs.search_name();
            if let Some(l) = link {
                let (l2, l3) = (l.clone(), l.clone());
                rows.push(("Open link in a new tab".into(), Box::new(move |b, cx| b.new_tab(Some(l.clone()), cx))));
                let l5 = l2.clone();
                rows.push(("Open link in a private tab".into(), Box::new(move |b, cx| b.new_private_tab(Some(l5.clone()), cx))));
                rows.push(("Download linked file".into(), Box::new(move |b, _cx| b.engine.send(Cmd::DownloadUri(l3.clone())))));
                let l4 = l2.clone();
                rows.push(("Open link in Firefox".into(), Box::new(move |b, cx| b.open_in_firefox(&l4, cx))));
                rows.push(("Copy link address".into(), Box::new(move |_b, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(l2.clone())))));
                sep(&mut rows);
            }
            if let Some(i) = image {
                let (i2, i3) = (i.clone(), i.clone());
                rows.push(("Open image in a new tab".into(), Box::new(move |b, cx| b.new_tab(Some(i.clone()), cx))));
                rows.push(("Save image".into(), Box::new(move |b, _cx| b.engine.send(Cmd::DownloadUri(i3.clone())))));
                rows.push(("Copy image address".into(), Box::new(move |_b, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(i2.clone())))));
                sep(&mut rows);
            }
            if editable {
                // A misspelled word: WebKit's suggestions first (they arrive a moment after the click).
                if let Some((sid, guesses)) = self.spell.clone().filter(|s| s.0 == id) {
                    if guesses.is_empty() {
                        rows.push(("No spelling suggestions".into(), Box::new(|_b, _cx| {})));
                    }
                    for g in guesses.into_iter().take(6) {
                        let word = g.clone();
                        rows.push((g, Box::new(move |b, cx| {
                            b.engine.send(Cmd::SpellPick { id: sid, word: word.clone() });
                            b.spell = None;
                            cx.notify();
                        })));
                    }
                    sep(&mut rows);
                }
                rows.push(("Cut".into(), Box::new(|b, cx| b.edit("Cut", cx))));
                rows.push(("Copy".into(), Box::new(|b, cx| b.edit("Copy", cx))));
                rows.push(("Paste".into(), Box::new(|b, cx| b.edit("Paste", cx))));
                rows.push(("Select all".into(), Box::new(|b, cx| b.edit("SelectAll", cx))));
            } else {
                if selection {
                    rows.push(("Copy".into(), Box::new(|b, cx| b.edit("Copy", cx))));
                    rows.push((format!("Search {engine_name} for the selection"), Box::new(|b, cx| {
                        // Copied first, then read back: the text is on the clipboard a moment later.
                        b.edit("Copy", cx);
                        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
                        if !text.is_empty() {
                            b.new_tab(Some(web::normalize(&text)), cx);
                        }
                    })));
                }
                rows.push(("Select all".into(), Box::new(|b, cx| b.edit("SelectAll", cx))));
            }
            if !web::is_newtab(&page_uri) {
                sep(&mut rows);
                let u1 = page_uri.clone();
                rows.push(("Copy page address".into(), Box::new(move |_b, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(u1.clone())))));
                let internal = self.tabs.iter().any(|x| x.id == id && x.internal);
                if page_uri.starts_with("http") {
                    let u3 = page_uri.clone();
                    rows.push(("Open page in Firefox".into(), Box::new(move |b, cx| b.open_in_firefox(&u3, cx))));
                }
                if !internal && (page_uri.starts_with("http") || page_uri.starts_with("file:")) {
                    rows.push(("View page source".into(), Box::new(move |b, _cx| b.engine.send(Cmd::ViewSource(id)))));
                    rows.push(("Screenshot of the whole page".into(), Box::new(|b, cx| b.screenshot(true, cx))));
                    rows.push(("Screenshot of what's in view".into(), Box::new(|b, cx| b.screenshot(false, cx))));
                    // As uBlock Origin has it: the picker, on what was right-clicked.
                    let o = self.page_bounds.get().origin;
                    let zoom = self.tabs.iter().find(|x| x.id == id).map(|x| x.zoom).unwrap_or(1.0).max(0.1) as f32;
                    let at = ((f32::from(pos.x) - f32::from(o.x)) / zoom, (f32::from(pos.y) - f32::from(o.y)) / zoom);
                    rows.push(("Block element…".into(), Box::new(move |b, cx| b.pick_element_at(Some(at), cx))));
                }
                rows.push(("Inspect element".into(), Box::new(|b, cx| b.toggle_inspector(cx))));
            }
            let n = menu_height(&rows);
            let x = (f32::from(pos.x) + sp.ox).min(sp.w - MENU_W - 8.0).max(8.0);
            let y = (f32::from(pos.y) + sp.oy).min(sp.h - (n + 24.0)).max(8.0);
            out.push(self.menu_rows(rows, x, y, "pm_", cx));
            if self.page_menu.is_none() {
                self.page_menu = None;
            }
        }
        out
    }

    fn menu_state(&self) -> MenuState {
        MenuState { strip: self.strip_menu, menu: self.menu, eng: self.eng_menu, bk: self.bk_menu.clone(), bar: self.bar_menu, gear: self.gear, page: self.page_menu, tb: self.tb_menu }
    }

    fn set_menu_state(&mut self, m: MenuState) {
        self.strip_menu = m.strip;
        self.menu = m.menu;
        self.eng_menu = m.eng;
        self.bk_menu = m.bk;
        self.bar_menu = m.bar;
        self.gear = m.gear;
        self.page_menu = m.page;
        self.tb_menu = m.tb;
    }

    pub(crate) fn close_menus(&mut self) {
        self.set_menu_state(MenuState::default());
    }

    /// The menus as drawn now, opening or closing: what to draw, how far in (1: open), and whether it
    /// is going away.
    fn menu_frame(&mut self) -> Option<(MenuState, f32, Option<f32>)> {
        let now = self.menu_state();
        let t = std::time::Instant::now();
        if now.any() {
            if now != self.menu_last {
                self.menu_open_at = t;
                self.menu_last = now.clone();
            }
            self.menu_fade = None;
            let k = (t.duration_since(self.menu_open_at).as_secs_f32() / MENU_OPEN).min(1.0);
            return Some((now, menu_curve(k), None));
        }
        if self.menu_last.any() {
            self.menu_fade = Some((std::mem::take(&mut self.menu_last), t));
        }
        let (m, since) = self.menu_fade.clone()?;
        // The opening, played backwards.
        let k = t.duration_since(since).as_secs_f32() / MENU_CLOSE;
        if k >= 1.0 {
            self.menu_fade = None;
            return None;
        }
        Some((m, menu_curve(1.0 - k), Some(1.0)))
    }

    /// The menus as they are this frame (an opening one coming in, a closed one fading out), and
    /// whether they are still moving.
    fn draw_menus(&mut self, sp: Space, cx: &mut Context<Self>) -> (Vec<gpui::AnyElement>, bool) {
        let Some((m, v, fading)) = self.menu_frame() else {
            return (vec![], false);
        };
        let real = self.menu_state();
        if fading.is_some() {
            self.set_menu_state(m);
        }
        self.menu_v = v;
        let els = self.menus(sp, cx);
        if fading.is_some() {
            self.set_menu_state(real);
        }
        self.menu_v = 1.0;
        let moving = fading.is_some() || v < 1.0;
        (els, moving)
    }

    /// Where this window is on its screen (output), for a menu drawn on a layer over it: from the
    /// pointer, when it is over the window; else from where the compositor has the window.
    fn screen_origin(window: &Window) -> Option<(f32, f32)> {
        if window.is_window_hovered() {
            let m = window.mouse_position();
            if let Some(((ox, oy), (mx, my))) = dragcard::screen_of((f32::from(m.x) as f64, f32::from(m.y) as f64)) {
                return Some(((ox - mx) as f32, (oy - my) as f32));
            }
        }
        let w: serde_json::Value = serde_json::from_str(&dragcard::hypr("j/activewindow")?).ok()?;
        let mons: serde_json::Value = serde_json::from_str(&dragcard::hypr("j/monitors")?).ok()?;
        let mon = mons.as_array()?.iter().find(|m| m["id"].as_i64() == w["monitor"].as_i64())?;
        Some(((w["at"][0].as_f64()? - mon["x"].as_f64()?) as f32, (w["at"][1].as_f64()? - mon["y"].as_f64()?) as f32))
    }

    /// The menus this frame: on a layer over the screen where the compositor has layers (so they
    /// can reach past the window's edge), else in the window.
    fn place_menus(&mut self, window: &mut Window, ww: f32, wh: f32, overlays: &mut Vec<gpui::AnyElement>, cx: &mut Context<Self>) {
        self.win_w = ww;
        let wanted = self.menu_state().any() || self.menu_fade.is_some() || self.menu_last.any();
        let can = self.layer_menus != Some(false) && (std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() || std::env::var_os("SWAYSOCK").is_some());
        if can && wanted {
            let now = self.menu_state();
            if now.any() && now != self.menu_origin_for {
                self.menu_origin_for = now;
                self.menu_origin = Self::screen_origin(window);
            }
            if self.menu_origin.is_some() {
                if self.menu_host.is_none() && !self.menu_host_opening {
                    self.menu_host_opening = true;
                    let me = cx.entity();
                    cx.defer(move |cx| menuhost::open(me, cx));
                }
                if let Some(h) = self.menu_host {
                    let _ = h.update(cx, |_, w, _| w.refresh());
                }
                // Away from this window (another window, workspace): the menus close.
                let active = window.is_window_active();
                if self.menu_was_active && !active && self.menu_state().any() {
                    self.close_menus();
                }
                self.menu_was_active = active;
                return;
            }
        }
        if !self.menu_state().any() {
            self.menu_origin_for = MenuState::default();
        }
        if self.menu_host.is_some() {
            return;
        }
        let (els, moving) = self.draw_menus(Space { ox: 0.0, oy: 0.0, w: ww, h: wh, bw: ww }, cx);
        overlays.extend(els);
        if moving {
            window.request_animation_frame();
        }
    }

    fn menu_rows(&mut self, rows: Vec<(String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>)>, x: f32, y: f32, prefix: &'static str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let _ = prefix;
        let v = self.menu_v;
        let mut m = div().absolute().left(px(x)).top(px(y + (1.0 - v) * 10.0)).w(px(MENU_W)).opacity((v * 3.5).clamp(0.0, 1.0)).rounded(px((t.r_sm + 8.0).min(18.0))).bg(t.dialog).border_1().border_color(with_alpha(t.ink, 0.12)).shadow_lg().p(px(5.0)).flex().flex_col().occlude()
            .child(accent_edge(&t, (t.r_sm + 8.0).min(18.0)));
        for (i, (label, run)) in rows.into_iter().enumerate() {
            // A row called "-" is a line between groups.
            if label == "-" {
                m = m.child(div().h(px(1.0)).mx(px(6.0)).my(px(4.0)).bg(t.rule));
                continue;
            }
            // "@nav": the page's back, forward, reload and bookmark, as a row of icons.
            if label == "@nav" {
                let (back, fwd, uri) = self.cur().map(|x| (x.back, x.fwd, x.uri.clone())).unwrap_or((false, false, String::new()));
                let id = self.current;
                let marked = self.bookmarks.has(&uri);
                let can_mark = !uri.is_empty() && !web::is_newtab(&uri);
                type Go = fn(&mut Browser, u64, &mut Context<Browser>);
                let items: [(&'static str, &'static str, bool, bool, Go); 4] = [
                    ("pn_back", "chevronLeft", back, false, |b, id, _cx| b.engine.send(Cmd::Back(id))),
                    ("pn_fwd", "chevronRight", fwd, false, |b, id, _cx| b.engine.send(Cmd::Forward(id))),
                    ("pn_reload", "rotateCw", true, false, |b, id, _cx| b.engine.send(Cmd::Reload(id))),
                    ("pn_star", "star", can_mark, marked, |b, _id, cx| b.toggle_bookmark(cx)),
                ];
                let mut row = div().h(px(34.0)).flex().items_center().justify_around();
                for (hid, icon, on, lit, go) in items {
                    let over = on && self.hov(hid);
                    let ink = if !on { with_alpha(t.ink3, 0.5) } else if lit { t.accent } else { t.ink2 };
                    row = row.child(
                        div().id(hid).size(px(30.0)).rounded(px((t.r_sm).min(18.0))).flex().items_center().justify_center()
                            .when(on, |d| d.cursor(CursorStyle::PointingHand))
                            .bg(if over { t.hover } else { gpui::rgba(0) })
                            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                if *h { b.hovered = Some(hid.into()) } else if b.hov(hid) { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                                if !on {
                                    return;
                                }
                                b.menu = None; b.gear = false; b.page_menu = None; b.bk_menu = None; b.bar_menu = None; b.strip_menu = None; b.gmenu = None; b.eng_menu = false;
                                go(b, id, cx);
                                cx.notify();
                            }))
                            .child(icons::icon(icon, 15.0, ink, if lit { t.accent } else { ink }, false, false)),
                    );
                }
                m = m.child(row);
                continue;
            }
            // A row starting "~" is there but can't be used now.
            if let Some(l) = label.strip_prefix('~') {
                m = m.child(div().h(px(MENU_ROW)).px(px(12.0)).flex().items_center().text_size(px(13.0)).text_color(with_alpha(t.ink3, 0.75)).child(l.to_string()));
                continue;
            }
            let hid: SharedString = format!("{prefix}{i}").into();
            let hid2 = hid.clone();
            let run = Rc::new(run);
            m = m.child(
                div().id(hid.clone()).h(px(MENU_ROW)).px(px(12.0)).rounded(px((t.r_sm).min(10.0))).flex().items_center().text_size(px(13.0)).text_color(t.ink).cursor(CursorStyle::PointingHand)
                    .bg(if self.hov(&hid) { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                        b.menu = None;
                        b.gear = false;
                        b.page_menu = None; b.bk_menu = None; b.bar_menu = None; b.strip_menu = None; b.gmenu = None; b.eng_menu = false;
                        run(b, cx);
                    }))
                    .child(label),
            );
        }
        div().id(SharedString::from(format!("{prefix}_scrim"))).absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.menu = None; b.gear = false; b.page_menu = None; b.bk_menu = None; b.bar_menu = None; b.strip_menu = None; b.gmenu = None; b.eng_menu = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.menu = None; b.gear = false; b.page_menu = None; b.bk_menu = None; b.bar_menu = None; b.strip_menu = None; b.gmenu = None; b.eng_menu = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .child(m)
            .into_any_element()
    }

    /// What each named shortcut does.
    fn run_action(&mut self, act: &str, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.current;
        match act {
            "new_window" => self.new_window(cx),
            "new_private_window" => self.new_private_window(cx),
            "translate" => self.tr_toggle_panel(cx),
            "new_tab" => {
                self.new_tab(None, cx);
                self.open_palette("", window, cx);
            }
            "reopen_tab" => self.reopen_closed(cx),
            "tab_overview" => {
                if self.ov_open { self.close_overview(cx) } else { self.open_overview(cx) }
            }
            "close_duplicates" => self.close_duplicates(cx),
            "new_private_tab" => {
                self.new_private_tab(None, cx);
                self.open_palette("", window, cx);
            }
            "close_tab" => {
                if !self.close_picked(cx) {
                    self.close_tab(id, cx);
                }
            }
            "next_tab" => self.step(1, cx),
            "prev_tab" => self.step(-1, cx),
            "pin_tab" => self.toggle_pin(id, cx),
            "duplicate_tab" => self.duplicate(id, cx),
            "address" => self.open_current_address(window, cx),
            "back" => self.engine.send(Cmd::Back(id)),
            "forward" => self.engine.send(Cmd::Forward(id)),
            "reload" => self.engine.send(Cmd::Reload(id)),
            "print" => self.print_page(cx),
            "shot_page" => self.screenshot(true, cx),
            "shot_view" => self.screenshot(false, cx),
            "save_page" => self.save_page(cx),
            "pip" => {
                let id = self.current;
                self.toggle_pip(id, cx);
            }
            "passwords" => self.pw_need(passwords_ui::PwAction::Manager, cx),
            "downloads_page" => self.open_page_tab(2, cx),
            "find" if self.pdf_current() => self.pdf_open_find(cx),
            "zoom_in" if self.pdf_current() => self.pdf_zoom(1.15, cx),
            "zoom_out" if self.pdf_current() => self.pdf_zoom(1.0 / 1.15, cx),
            "zoom_reset" if self.pdf_current() => self.pdf_zoom(0.0, cx),
            "find" if self.settings_open => self.want_s_focus = true,
            "find" if self.ov_open => window.focus(&self.ov_search.read(cx).focus_handle.clone()),
            "find" if self.history_open => window.focus(&self.h_search.read(cx).focus_handle.clone()),
            "find" if self.bm_open => window.focus(&self.bm_search.read(cx).focus_handle.clone()),
            "find" if self.pw_open => window.focus(&self.pw_search.read(cx).focus_handle.clone()),
            "find" if self.dlp_open => window.focus(&self.dl_search.read(cx).focus_handle.clone()),
            "find" => self.open_find(window, cx),
            "find_next" => self.engine.send(Cmd::FindStep { id, forward: true }),
            "find_prev" => self.engine.send(Cmd::FindStep { id, forward: false }),
            "zoom_in" => self.zoom(0.1),
            "zoom_out" => self.zoom(-0.1),
            "zoom_reset" => self.zoom(0.0),
            "copy_address" => {
                if let Some(t) = self.tabs.iter().find(|x| x.id == id) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(t.uri.clone()));
                }
            }
            "view_source" => self.engine.send(Cmd::ViewSource(id)),
            "reader" => self.start_reader(cx),
            "open_firefox" => {
                let uri = self.tabs.iter().find(|x| x.id == id).map(|x| x.uri.clone()).unwrap_or_default();
                self.open_in_firefox(&uri, cx);
            }
            "inspect" => self.toggle_inspector(cx),
            "bookmark" => self.toggle_bookmark(cx),
            "bookmarks_bar" => {
                let on = !self.prefs.bookmarks_bar;
                self.set_prefs(|p| p.bookmarks_bar = on, cx);
            }
            "history" => self.toggle_history(window, cx),
            "bookmarks" => { self.bm_open = !self.bm_open; self.want_bm_focus = self.bm_open; self.want_page = !self.bm_open; }
            "downloads" => self.toggle_downloads(cx),
            "site_info" => self.toggle_site_info(cx),
            "menu" => {
                self.gear = !self.gear;
                cx.notify();
            }
            "sidebar" => {
                let l = if self.layout == Layout::Side { Layout::Bar } else { Layout::Side };
                self.set_layout(l, cx);
            }
            "fullscreen" => window.toggle_fullscreen(),
            "settings" => {
                if self.settings_open {
                    self.done(cx);
                } else {
                    self.open_settings_tab(cx);
                }
            }
            d if d.starts_with("tab_") => {
                let n = d[4..].parse::<usize>().unwrap_or(1).saturating_sub(1);
                // 9 is the last tab, as in other browsers.
                let n = if n == 8 { self.tabs.len().saturating_sub(1) } else { n };
                if let Some(t) = self.tabs.get(n.min(self.tabs.len().saturating_sub(1))) {
                    let tid = t.id;
                    self.select(tid, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let ctrl = k.modifiers.control;
        let shift = k.modifiers.shift;
        let alt = k.modifiers.alt;
        let key = k.key.as_str();
        let id = self.current;
        if std::env::var("BROWSER_DEBUG").is_ok() {
            eprintln!("key {:?} ctrl={ctrl} shift={shift} finding={} editing={}", k.key, self.finding, self.editing);
        }
        if key == "escape" && self.customizing {
            self.customizing = false;
            cx.notify();
            return;
        }
        // Escape closes whichever menu is open (the main one, a right-click one, the engine's).
        if key == "escape" && self.menu_state().any() {
            self.close_menus();
            self.gmenu = None;
            cx.notify();
            return;
        }
        if self.g_editing.is_some() {
            if key == "escape" {
                self.finish_rename(true, cx);
            }
            return;
        }
        // Settings asked for quick search's keys: Hyprland's, for the whole desktop.
        if self.capture == Some("quick_search") {
            if key == "escape" {
                self.capture = None;
            } else if let Some(c) = hyprbind::combo(k) {
                self.capture = None;
                let ours = self.prefs.quick_on.then(|| self.prefs.quick_key.clone());
                match hyprbind::taken_by(&c, ours.as_deref()) {
                    Some(other) => self.say(&format!("{} is taken already ({other})", hyprbind::pretty(&c)), cx),
                    None => self.set_prefs(|p| {
                        p.quick_key = c;
                        p.quick_on = true;
                    }, cx),
                }
            } else if !matches!(key, "shift" | "control" | "alt" | "platform" | "super" | "") {
                self.say("Use Super, Ctrl or Alt with the key", cx);
            }
            cx.notify();
            return;
        }
        // Settings asked for a shortcut: this key press is it (Esc cancels).
        if let Some(act) = self.capture {
            if key == "escape" {
                self.capture = None;
            } else {
                let c = keys::chord(k);
                self.keymap.add(act, &c);
                self.capture = None;
            }
            cx.notify();
            return;
        }
        if self.pdf_current() && !self.editing && self.dialog.is_none() && !self.bm_open && !self.history_open && !self.ov_open && self.bm_pop.is_none() && !self.dl_open && !self.site_open && !self.shield_open {
            let find_focused = self.pdfs.get(&id).is_some_and(|p| p.find_open);
            if (find_focused && key == "escape") || self.focus.is_focused(window) {
                if self.pdf_key(key, ctrl, shift, window, cx) {
                    return;
                }
            }
        }
        if key == "escape" && self.pw_gate.is_some() {
            self.pw_gate = None;
            cx.notify();
            return;
        }
        if key == "escape" && self.pw_pop.is_some() {
            self.pw_pop = None;
            cx.notify();
            return;
        }
        if key == "escape" && self.pw_open && self.pw_edit.is_some() {
            self.pw_edit = None;
            cx.notify();
            return;
        }
        if key == "escape" && self.dl_open {
            self.dl_open = false;
            cx.notify();
            return;
        }
        if key == "escape" && self.shield_open {
            self.shield_open = false;
            cx.notify();
            return;
        }
        if key == "escape" && self.site_open {
            self.site_open = false;
            cx.notify();
            return;
        }
        if key == "tab" && self.bm_form.is_some() {
            if let Some(f) = self.bm_form.as_mut() {
                let order: &[u8] = if f.creating { &[0, 1, 3, 2] } else { &[0, 1, 2] };
                let at = f.focus.and_then(|x| order.iter().position(|o| *o == x)).unwrap_or(0);
                let n = order.len();
                let next = if e.keystroke.modifiers.shift { (at + n - 1) % n } else { (at + 1) % n };
                f.want = Some(order[next]);
            }
            cx.notify();
            return;
        }
        if key == "escape" && self.bm_form.is_some() {
            self.close_bm_form(cx);
            return;
        }
        if key == "escape" && self.bm_pop.is_some() {
            self.close_bookmark_pop(true, cx);
            return;
        }
        if key == "escape" && self.bm_open {
            if self.bm_edit.is_some() { self.bm_edit = None; } else if self.bm_creating { self.bm_creating = false; self.bm_renaming = None; } else { self.bm_open = false; self.want_page = true; }
            cx.notify();
            return;
        }
        if key == "escape" && self.ov_open {
            self.close_overview(cx);
            return;
        }
        if key == "escape" && self.history_open {
            let id = self.current;
            self.close_tab(id, cx);
            return;
        }
        if key == "escape" && self.settings_open && !self.s_q.is_empty() {
            self.s_search.update(cx, |i, cx| i.set_text("", cx));
            cx.notify();
            return;
        }
        if key == "escape" && self.settings_open {
            self.done(cx);
            return;
        }
        if self.find_here() && (key == "escape" || (key == "enter" && shift)) {
            if key == "escape" {
                self.close_find(cx);
            } else {
                self.engine.send(Cmd::FindStep { id, forward: false });
            }
            return;
        }
        if self.dialog.is_some() {
            let kind = self.dialog.as_ref().map(|d| d.kind).unwrap_or(0);
            match key {
                "escape" => self.answer_dialog(false, cx),
                "enter" if kind != 2 => self.answer_dialog(true, cx),
                _ => {}
            }
            return;
        }
        // The command field has the keyboard: move through its rows.
        if self.editing {
            let n = self.suggestions(cx).len();
            match key {
                "down" => self.sel = (self.sel + 1).min(n.saturating_sub(1)),
                "up" => self.sel = self.sel.saturating_sub(1),
                "escape" => self.close_palette(cx),
                _ => {}
            }
            if matches!(key, "down" | "up" | "escape") {
                cx.notify();
                return;
            }
        }
        if key == "escape" && (self.select.is_some() || self.page_menu.is_some() || self.menu.is_some() || self.bk_menu.is_some() || self.bar_menu.is_some() || self.strip_menu.is_some() || self.gmenu.is_some()) {
            if let Some(sel) = self.select.take() {
                self.engine.send(Cmd::SelectPick(sel.id, None));
            }
            self.page_menu = None; self.menu = None; self.bk_menu = None; self.bar_menu = None; self.strip_menu = None; self.gmenu = None;
            cx.notify();
            return;
        }
        let mut handled = true;
        match self.keymap.action_for(&keys::chord(k)) {
            Some(act) => self.run_action(act, window, cx),
            _ => handled = false,
        }
        if handled {
            cx.notify();
            return;
        }
        // Anything else is for the page, when it has the keyboard.
        if self.editing || !self.focus.is_focused(window) || self.dialog.is_some() || self.settings_open || self.history_open || self.ov_open || self.bm_open || self.bm_pop.is_some() || self.bm_form.is_some() || self.pw_open || self.pw_gate.is_some() {
            return;
        }
        if ctrl && !alt {
            let edit = match (shift, key) {
                (false, "c") => Some("Copy"),
                (false, "x") => Some("Cut"),
                (false, "a") => Some("SelectAll"),
                (false, "z") => Some("Undo"),
                (true, "z") | (false, "y") => Some("Redo"),
                (false, "v") | (true, "v") => Some("Paste"),
                _ => None,
            };
            if let Some(cmd) = edit {
                self.edit(cmd, cx);
                return;
            }
        }
        if let Some(keyval) = web::keyval(k) {
            let target = self.input_target();
            self.engine.send(Cmd::Key { id: target, down: true, keyval, keycode: web::hw_keycode(k), mods: mods(&k.modifiers) });
        }
    }
}

impl Browser {
    fn render_all(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let moving = self.springs.step();
        self.tab_bounds.borrow_mut().clear();
        let in_front = window.is_window_active();
        if in_front != self.was_active {
            self.was_active = in_front;
            if in_front {
                self.activated(cx);
            }
        }
        let t = self.theme;
        window.set_window_title(if self.private_win { "Private — Hyprshell Browser" } else { "Hyprshell Browser" });
        let vp = window.viewport_size();
        let (ww, wh) = (f32::from(vp.width), f32::from(vp.height));
        self.win_h = wh;
        let scale = window.scale_factor();
        if self.want_dialog {
            self.want_dialog = false;
            if self.dialog.as_ref().is_some_and(|d| d.kind == 2) {
                window.focus(&self.dialog_input.read(cx).focus_handle.clone());
            } else {
                window.focus(&self.focus);
            }
        }
        if self.want_pdf_focus {
            self.want_pdf_focus = false;
            let h = self.pdfs.get(&self.current).and_then(|p| p.focus_target(cx));
            if let Some(h) = h {
                window.focus(&h);
            }
        }
        if self.want_pw_focus {
            self.want_pw_focus = false;
            let h = if let Some(g) = &self.pw_gate {
                (!g.face).then(|| g.input.read(cx).focus_handle.clone())
            } else if self.pw_open {
                Some(match &self.pw_edit { Some(a) => a.site.read(cx).focus_handle.clone(), None => self.pw_search.read(cx).focus_handle.clone() })
            } else {
                None
            };
            if let Some(h) = h {
                window.focus(&h);
            }
        }
        if let Some(f) = self.bm_form.as_mut() {
            let fields = [f.name.read(cx).focus_handle.clone(), f.url.read(cx).focus_handle.clone(), f.keyword.read(cx).focus_handle.clone(), f.new_folder.read(cx).focus_handle.clone()];
            if let Some(i) = f.want.take() {
                window.focus(&fields[i as usize]);
            }
            f.focus = fields.iter().position(|h| h.is_focused(window)).map(|i| i as u8);
        }
        if self.want_bm_focus {
            self.want_bm_focus = false;
            let h = if let Some(p) = &self.bm_pop {
                Some(if p.creating { p.new_folder.read(cx).focus_handle.clone() } else { p.name.read(cx).focus_handle.clone() })
            } else if self.bm_creating {
                Some(self.bm_new_folder.read(cx).focus_handle.clone())
            } else if self.bm_open {
                Some(self.bm_search.read(cx).focus_handle.clone())
            } else {
                None
            };
            if let Some(h) = h {
                window.focus(&h);
            }
        }
        if self.want_s_focus {
            self.want_s_focus = false;
            window.focus(&self.s_search.read(cx).focus_handle.clone());
        }
        if self.want_g_focus {
            self.want_g_focus = false;
            window.focus(&self.g_input.read(cx).focus_handle.clone());
        }
        if self.want_ov_focus {
            self.want_ov_focus = false;
            window.focus(&self.ov_search.read(cx).focus_handle.clone());
        }
        if self.want_history_focus {
            self.want_history_focus = false;
            window.focus(&self.h_search.read(cx).focus_handle.clone());
        }
        if self.want_open_palette {
            self.want_open_palette = false;
            self.open_palette("", window, cx);
        }
        if self.want_find {
            self.want_find = false;
            self.run_action("find", window, cx);
        }
        if self.want_page && !self.editing && self.dialog.is_none() {
            self.want_page = false;
            window.focus(&self.focus);
        }

        let tab = self.tabs.iter().find(|x| x.id == self.current);
        let (loading, progress, image, link, editable, sent, cid) = match tab {
            Some(x) => (x.loading, x.progress, x.image.clone(), x.link.clone(), x.editable, Some(x.sent.clone()), x.id),
            None => (false, 0.0, None, None, false, None, 0),
        };
        // Its video in picture-in-picture: the page is there, not here.
        let in_pip = self.pip.as_ref().is_some_and(|p| p.0 == cid);
        let (image, sent) = if in_pip { (None, None) } else { (image, sent) };
        // The page's frames shown as they are (under the window's drawing), where the compositor can and
        // the page is drawn on the GPU; else (or in picture-in-picture) as pixels the window draws.
        let web_tab = self.tabs.iter().any(|x| x.id == cid && !x.internal && !x.pdf && !x.uri.is_empty());
        let want_ul = (web_tab && !in_pip && gpu_at_start().0 && std::env::var_os("BROWSER_NO_UNDERLAY").is_none() && window.underlay_supported()).then_some(cid);
        if want_ul != self.ul_tab {
            if let Some(old) = self.ul_tab {
                self.engine.send(Cmd::Underlay(old, false));
            }
            window.underlay_hide(false);
            self.ul_live = false;
            self.pinch = None;
            if let Some(n) = want_ul {
                self.engine.send(Cmd::Underlay(n, true));
            }
            self.ul_tab = want_ul;
        }
        let ul_live = self.ul_live;
        let image = if ul_live { None } else { image };
        let engine = self.engine.clone();
        let bounds_cell = self.page_bounds.clone();

        // The page.
        // As the page asks (a button's hand, a slider's arrows); before it has said, from what is under the pointer.
        let cursor = self.page_cursor.get(&cid).copied().unwrap_or(if link.is_some() { CursorStyle::PointingHand } else if editable { CursorStyle::IBeam } else { CursorStyle::Arrow });
        let (b1, b2, b3, b4) = (bounds_cell.clone(), bounds_cell.clone(), bounds_cell.clone(), bounds_cell.clone());
        let (b5, b6) = (bounds_cell.clone(), bounds_cell.clone());
        let local = |b: &Bounds<Pixels>, p: gpui::Point<Pixels>| (f64::from(f32::from(p.x - b.origin.x)), f64::from(f32::from(p.y - b.origin.y)));
        let mut page = div().id("page").size_full().relative().overflow_hidden().when(!ul_live, |e| e.bg(t.ground)).cursor(cursor).track_focus(&self.focus)
            // Where the page is: its frames, shown under the window, go there.
            // The picture is on whole screen pixels; the sliver round it that leaves is painted as ground.
            .when(ul_live, |e| {
                let ground = t.ground;
                e.child(canvas(
                    |b: Bounds<Pixels>, window: &mut Window, _cx| {
                        let p = on_pixels(b, window.scale_factor());
                        window.underlay_move(p);
                        p
                    },
                    move |b: Bounds<Pixels>, p: Bounds<Pixels>, window: &mut Window, _cx| {
                        let rect = |x: Pixels, y: Pixels, w: Pixels, h: Pixels| Bounds { origin: gpui::point(x, y), size: gpui::size(w, h) };
                        let (br, bb, pr, pb) = (b.origin.x + b.size.width, b.origin.y + b.size.height, p.origin.x + p.size.width, p.origin.y + p.size.height);
                        for r in [
                            rect(b.origin.x, b.origin.y, b.size.width, p.origin.y - b.origin.y),
                            rect(b.origin.x, pb, b.size.width, bb - pb),
                            rect(b.origin.x, p.origin.y, p.origin.x - b.origin.x, p.size.height),
                            rect(pr, p.origin.y, br - pr, p.size.height),
                        ] {
                            if r.size.width > px(0.0) && r.size.height > px(0.0) {
                                window.paint_quad(gpui::fill(r, ground));
                            }
                        }
                    },
                ).absolute().size_full())
            })
            .on_mouse_move(cx.listener(move |b, e: &MouseMoveEvent, _w, _cx| {
                let (x, y) = local(&b1.get(), e.position);
                let mut m = mods(&e.modifiers);
                if e.pressed_button == Some(MouseButton::Left) { m |= Modifiers::POINTER_BUTTON1.bits() }
                b.engine.send(Cmd::Move { id: b.current, x, y, mods: m });
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |b, e: &MouseDownEvent, w, cx| {
                w.focus(&b.focus);
                if b.dock_focus {
                    b.dock_focus = false;
                    if let Some(d) = &b.dock {
                        b.engine.send(Cmd::Focus(d.id, false));
                    }
                    b.engine.send(Cmd::Focus(b.current, true));
                }
                b.editing = false;
                b.menu = None;
                b.gear = false;
                let (x, y) = local(&b2.get(), e.position);
                b.stop_scroll();
                b.engine.send(Cmd::Button { id: b.current, down: true, button: 1, x, y, mods: mods(&e.modifiers) | Modifiers::POINTER_BUTTON1.bits(), count: e.click_count as u32 });
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |b, e: &MouseUpEvent, _w, _cx| {
                let (x, y) = local(&b3.get(), e.position);
                b.engine.send(Cmd::Button { id: b.current, down: false, button: 1, x, y, mods: mods(&e.modifiers), count: 0 });
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |b, e: &MouseDownEvent, w, cx| {
                w.focus(&b.focus);
                b.editing = false;
                b.menu = None;
                b.gear = false;
                b.page_menu = Some(e.position);
                // The page hears the click too: a site's own right-click, and WebKit's menu, whose
                // spelling suggestions come back (the menu itself is never shown).
                b.spell = None;
                let (x, y) = local(&b5.get(), e.position);
                // In a text box with nothing selected, the caret goes where you clicked first, as a click
                // would put it: WebKit's suggestions are for the misspelled word the caret is in.
                let (editable, selection) = b.tabs.iter().find(|t| t.id == b.current).map(|t| (t.editable, t.selection)).unwrap_or((false, false));
                if editable && !selection && b.prefs.spellcheck {
                    b.engine.send(Cmd::Button { id: b.current, down: true, button: 1, x, y, mods: Modifiers::POINTER_BUTTON1.bits(), count: 1 });
                    b.engine.send(Cmd::Button { id: b.current, down: false, button: 1, x, y, mods: 0, count: 0 });
                    b.engine.send(Cmd::SelectWord(b.current));
                }
                b.engine.send(Cmd::Button { id: b.current, down: true, button: 3, x, y, mods: mods(&e.modifiers) | Modifiers::POINTER_BUTTON3.bits(), count: 1 });
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Right, cx.listener(move |b, e: &MouseUpEvent, _w, _cx| {
                let (x, y) = local(&b6.get(), e.position);
                b.engine.send(Cmd::Button { id: b.current, down: false, button: 3, x, y, mods: mods(&e.modifiers), count: 0 });
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |b, e: &MouseDownEvent, _w, _cx| {
                let (x, y) = local(&b4.get(), e.position);
                b.engine.send(Cmd::Button { id: b.current, down: true, button: 2, x, y, mods: mods(&e.modifiers), count: 1 });
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(|b, e: &MouseUpEvent, _w, _cx| {
                b.engine.send(Cmd::Button { id: b.current, down: false, button: 2, x: 0.0, y: 0.0, mods: mods(&e.modifiers), count: 0 });
            }))
            .on_scroll_wheel(cx.listener(move |b, e: &ScrollWheelEvent, _w, cx| {
                let o = b.page_bounds.get();
                let (x, y) = local(&o, e.position);
                let id = b.current;
                b.scroll_input(id, x, y, e, cx);
            }));
        let pinch = self.pinch.filter(|p| p.tab == cid);
        if let Some((ri, pw, ph)) = image {
            let (f, x, y) = pinch.map_or((1.0, 0.0, 0.0), |p| (p.scale as f32, p.at.0, p.at.1));
            page = page.child(img(ri).absolute().left(px(x * (1.0 - f))).top(px(y * (1.0 - f))).w(px(pw as f32 / scale * f)).h(px(ph as f32 / scale * f)));
        }
        // Pinched smaller, the picture under the window leaves a margin: plain ground.
        if let Some(p) = pinch.filter(|p| ul_live && p.scale < 1.0) {
            let (f, b) = (p.scale as f32, bounds_cell.get().size);
            let (w, h) = (f32::from(b.width), f32::from(b.height));
            let (l, tp) = ((p.at.0 * (1.0 - f)).round(), (p.at.1 * (1.0 - f)).round());
            let (r, bt) = (l + (w * f).round(), tp + (h * f).round());
            for (x, y, mw, mh) in [(0.0, 0.0, w, tp), (0.0, bt, w, h - bt), (0.0, tp, l, bt - tp), (r, tp, w - r, bt - tp)] {
                page = page.child(div().absolute().left(px(x)).top(px(y)).w(px(mw.max(0.0))).h(px(mh.max(0.0))).bg(t.ground));
            }
        }
        if let Some(sent) = sent {
            let e2 = engine.clone();
            page = page.child(
                canvas(
                    move |b: Bounds<Pixels>, window: &mut Window, _cx| {
                        let s = window.scale_factor();
                        let b = if want_ul.is_some() { on_pixels(b, s) } else { b };
                        bounds_cell.set(b);
                        let want = (f32::from(b.size.width).round() as i32, f32::from(b.size.height).round() as i32, (s * 100.0).round() as i32);
                        if want.0 > 0 && want.1 > 0 && sent.get() != want {
                            sent.set(want);
                            e2.send(Cmd::Resize { id: cid, w: want.0, h: want.1, scale: s as f64 });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        if in_pip {
            let back = self.dbtn_like("pip_return", "Play it here", cx, |b, cx| b.stop_pip(true, true, cx));
            page = page.child(
                div().absolute().size_full().bg(t.ground).occlude().flex().flex_col().items_center().justify_center().gap(px(14.0))
                    .child(icons::icon("pip", 40.0, t.ink3, t.accent, false, false))
                    .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Playing in picture-in-picture"))
                    .child(back),
            );
        }
        let crashed = self.tabs.iter().find(|x| x.id == self.current).map(|x| x.crashed).unwrap_or(false);
        if crashed {
            let reload = self.dbtn_like("crash_reload", "Reload the page", cx, move |b, cx| {
                if let Some(tb) = b.tabs.iter_mut().find(|x| x.id == cid) {
                    tb.crashed = false;
                }
                b.engine.send(Cmd::Reload(cid));
                cx.notify();
            });
            page = page.child(
                div().absolute().size_full().bg(t.ground).flex().flex_col().items_center().justify_center().gap(px(14.0))
                    .child(div().text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("This page stopped working"))
                    .child(div().text_size(px(13.0)).text_color(t.ink3).child("Something on it crashed. The rest of the browser is fine."))
                    .child(reload),
            );
        }
        let fade = self.springs.get("load_a", if loading && progress < 1.0 { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
        // Idle: parked at 0 (no spring left running), so nothing redraws while the page just sits.
        let shown = if loading { self.springs.get("load_w", progress as f64, 150.0, 0.0) as f32 } else if fade < 0.02 { self.springs.track("load_w", 0.0) as f32 } else { self.springs.get("load_w", 1.0, 150.0, 0.0) as f32 };
        let load_line = div().absolute().top_0().left_0().h(px(2.0)).w(px(ww * shown.clamp(0.0, 1.0))).bg(t.accent).opacity(fade);
        // Find in page, at the page's top right.
        let mut page_overlays: Vec<gpui::AnyElement> = vec![];
        if self.settings_open {
            page_overlays.push(self.settings_view(cx));
        }
        if self.customizing {
            page_overlays.push(self.customize_panel(cx));
        }
        if self.pdf_current() {
            page_overlays.push(self.pdf_view(window, cx));
        }
        if self.history_open {
            page_overlays.push(self.history_view(cx));
        }
        if self.ov_open {
            page_overlays.push(self.overview_view(cx));
        }
        if self.bm_open {
            page_overlays.push(self.bookmarks_view(cx));
        }
        if self.pw_open {
            page_overlays.push(self.passwords_view(cx));
        }
        if self.dlp_open {
            page_overlays.push(self.downloads_page(cx));
        }
        if let Some(p) = self.translate_panel(cx) {
            page_overlays.push(p);
        }
        let fv = self.springs.get("find_v", if self.find_here() { 1.0 } else { 0.0 }, 200.0, 0.0) as f32;
        if fv > 0.01 && self.find_tab == self.current {
            let input = self.find_input.clone();
            let count = match self.found {
                Some(0) => "No matches".to_string(),
                Some(n) => format!("{n} found"),
                None => String::new(),
            };
            let fid = self.find_tab;
            page_overlays.push(
                div().absolute().top(px(10.0 - (1.0 - fv) * 14.0)).right(px(16.0)).opacity(quick(fv)).h(px(40.0)).px(px(10.0)).rounded(px(t.r_sm + 4.0)).bg(t.dialog).border_1().border_color(t.edge).flex().items_center().gap(px(8.0)).occlude()
                    .child(icons::icon("search", 15.0, t.ink3, t.accent, false, false))
                    .child(div().w(px(180.0)).child(input))
                    .child(div().min_w(px(64.0)).text_size(px(12.0)).text_color(t.ink3).child(count))
                    .child(self.tool("f_prev", "chevronUp", true, false, false, cx, move |b, _w, _c| b.engine.send(Cmd::FindStep { id: fid, forward: false })))
                    .child(self.tool("f_next", "chevronDown", true, false, false, cx, move |b, _w, _c| b.engine.send(Cmd::FindStep { id: fid, forward: true })))
                    .child(self.tool("f_close", "x", true, false, false, cx, |b, _w, cx| b.close_find(cx)))
                    .into_any_element(),
            );
        }
        if let Some((pid, what)) = self.permission.clone() {
            let host = web::split_uri(&self.tabs.iter().find(|x| x.id == pid).map(|x| x.uri.clone()).unwrap_or_default()).0;
            let kind = sites::kind_of(&what);
            let host_a = host.clone();
            let allow = self.dbtn_like("perm_allow", "Allow", cx, move |b, cx| {
                b.permission = None;
                b.sites.set(&host_a, kind, Some(true));
                b.engine.send(Cmd::Permission { id: pid, allow: true });
                b.send_note_sites();
                cx.notify();
            });
            let host_b = host.clone();
            let block = div().id("perm_block").h(px(36.0)).px(px(18.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand).bg(t.hover)
                .text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink)
                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                    b.permission = None;
                    b.sites.set(&host_b, kind, Some(false));
                    b.engine.send(Cmd::Permission { id: pid, allow: false });
                    b.send_note_sites();
                    cx.notify();
                }))
                .child("Block");
            page_overlays.push(
                div().absolute().top(px(10.0 - (1.0 - self.springs.enter("e:perm", 220.0, 0.6) as f32) * 16.0)).left_0().w_full().flex().justify_center().child(
                    div().h(px(52.0)).px(px(18.0)).rounded(px(t.r_sm + 6.0)).bg(t.dialog).border_1().border_color(t.edge).flex().items_center().gap(px(14.0)).occlude()
                        .child(div().text_size(px(13.0)).text_color(t.ink).child(format!("{host} wants to use {what}")))
                        .child(div().flex().gap(px(8.0)).child(block).child(allow)),
                )
                .into_any_element(),
            );
        }

        // The page runs edge to edge under the toolbar (and tab bar), beside the sidebar when it is open.
        // The inspector, under the page: a handle to drag, a title bar, then its own view.
        let native_block = self.dt.is_some().then(|| {
            let pane = div().id("dock").w_full().flex_1().min_h_0().relative().overflow_hidden().bg(t.ground).child(self.dt_view(cx));
            self.dock_chrome(pane.into_any_element(), cx)
        });
        let dock_block = native_block.or_else(|| self.dock.as_ref().map(|d| {
            let (did, dbounds, dsent) = (d.id, d.bounds.clone(), d.sent.clone());
            let (c1, c2, c3) = (dbounds.clone(), dbounds.clone(), dbounds.clone());
            let e3 = engine.clone();
            let mut pane = div().id("dock").w_full().flex_1().min_h_0().relative().overflow_hidden().bg(t.ground)
                .on_mouse_move(cx.listener(move |b, e: &MouseMoveEvent, _w, _cx| {
                    let (x, y) = local(&c1.get(), e.position);
                    let mut m = mods(&e.modifiers);
                    if e.pressed_button == Some(MouseButton::Left) { m |= Modifiers::POINTER_BUTTON1.bits() }
                    b.engine.send(Cmd::Move { id: did, x, y, mods: m });
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(move |b, e: &MouseDownEvent, w, cx| {
                    w.focus(&b.focus);
                    if !b.dock_focus {
                        b.dock_focus = true;
                        b.engine.send(Cmd::Focus(b.current, false));
                        b.engine.send(Cmd::Focus(did, true));
                    }
                    b.editing = false;
                    b.menu = None;
                    b.gear = false;
                    let (x, y) = local(&c2.get(), e.position);
                    b.engine.send(Cmd::Button { id: did, down: true, button: 1, x, y, mods: mods(&e.modifiers) | Modifiers::POINTER_BUTTON1.bits(), count: e.click_count as u32 });
                    cx.notify();
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(move |b, e: &MouseUpEvent, _w, _cx| {
                    let (x, y) = local(&c3.get(), e.position);
                    b.engine.send(Cmd::Button { id: did, down: false, button: 1, x, y, mods: mods(&e.modifiers), count: 0 });
                }))
                .on_scroll_wheel(cx.listener(move |b, e: &ScrollWheelEvent, _w, _cx| {
                    let o = b.dock.as_ref().map(|d| d.bounds.get()).unwrap_or_default();
                    let (x, y) = local(&o, e.position);
                    let dl = e.delta.pixel_delta(px(20.0));
                    b.engine.send(Cmd::Scroll { id: did, x, y, dx: f64::from(f32::from(dl.x)) / 2.5, dy: f64::from(f32::from(dl.y)) / 2.5, mods: mods(&e.modifiers) });
                }));
            if let Some((ri, pw, ph)) = d.image.clone() {
                pane = pane.child(img(ri).absolute().top_0().left_0().w(px(pw as f32 / scale)).h(px(ph as f32 / scale)));
            }
            pane = pane.child(
                canvas(
                    move |b: Bounds<Pixels>, window: &mut Window, _cx| {
                        dbounds.set(b);
                        let s = window.scale_factor();
                        let want = (f32::from(b.size.width).round() as i32, f32::from(b.size.height).round() as i32, (s * 100.0).round() as i32);
                        if want.0 > 0 && want.1 > 0 && dsent.get() != want {
                            dsent.set(want);
                            e3.send(Cmd::Resize { id: did, w: want.0, h: want.1, scale: s as f64 });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
            self.dock_chrome(pane.into_any_element(), cx)
        }));
        let dock_right = self.prefs.dock_right && (self.dock.is_some() || self.dt.is_some());
        let top = if dock_right {
            div().h_full().flex_1().min_w_0().relative().overflow_hidden().child(page).child(load_line)
        } else {
            div().w_full().flex_1().min_h_0().relative().overflow_hidden().child(page).child(load_line)
        };
        let mut column = if dock_right { div().size_full().flex().flex_row().child(top) } else { div().size_full().flex().flex_col().child(top) };
        if let Some(block) = dock_block {
            column = column.child(block);
        }
        let page_box = div().flex_1().min_w_0().h_full().relative().overflow_hidden()
            .on_mouse_move(cx.listener(move |b, e: &MouseMoveEvent, _w, cx| {
                if b.dock_drag {
                    if e.pressed_button == Some(MouseButton::Left) {
                        if b.prefs.dock_right {
                            b.dock_w = (ww - f32::from(e.position.x)).clamp(280.0, (ww - 300.0).max(280.0));
                        } else {
                            b.dock_h = (wh - f32::from(e.position.y) - 33.0).clamp(120.0, (wh - 260.0).max(120.0));
                        }
                        cx.notify();
                    } else {
                        b.dock_drag = false;
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|b, _e: &MouseUpEvent, _w, cx| {
                if b.dock_drag {
                    b.dock_drag = false;
                    cx.notify();
                }
            }))
            .child(column)
            .children(page_overlays);

        let toast_v = self.springs.get("toast_v", if self.toast.is_some() { 1.0 } else { 0.0 }, 200.0, 0.6) as f32;
        let toast = self.toast.clone().map(|m| {
            div().absolute().left_0().w(px(ww)).top(px(wh - 58.0 + (1.0 - toast_v) * 16.0)).opacity(quick(toast_v)).flex().justify_center().child(
                div().h(px(34.0)).px(px(14.0)).rounded(px(17.0)).bg(t.dialog).border_1().border_color(t.edge).flex().items_center().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(m),
            )
        });

        let arc = self.style == Style::Arc;
        let bar = self.toolbar(ww, window.is_window_active(), cx);
        let tabbar = self.tabbar(window.is_window_active(), f32::from(window.viewport_size().width), cx);
        let bkbar = self.bookmarks_bar(cx);
        let (toolbar, header) = if arc { (div().into_any_element(), Some(bar)) } else { (bar, None) };
        self.side_full = (ww * 0.34).clamp(170.0, SIDE_W);
        let side = self.sidebar(header, cx);
        let page_box = if arc {
            // A slim strip over the page to move the window by, with its buttons at the right.
            let top = div().id("arc_top").h(px(40.0)).flex_none().flex().items_center().justify_end().pr(px(4.0))
                .on_mouse_down(MouseButton::Left, cx.listener(|_b, e: &MouseDownEvent, w, _cx| {
                    if e.click_count == 2 { w.zoom_window() } else { w.start_window_move() }
                }))
                .child(self.window_buttons(cx));
            div().flex_1().min_w_0().h_full().flex().flex_col().pr(px(8.0)).pb(px(8.0))
                .child(top)
                .child(div().flex_1().min_h_0().flex().child(page_box.rounded(px(10.0)).border_1().border_color(t.rule)))
                .into_any_element()
        } else {
            page_box.into_any_element()
        };
        let body = if self.fullscreen {
            div().flex_1().min_h_0().flex().child(page_box).into_any_element()
        } else {
            if self.style == Style::Classic {
                div().flex_1().min_h_0().flex().flex_col().child(tabbar).child(toolbar).child(bkbar).child(div().flex_1().min_h_0().flex().child(side).child(page_box)).into_any_element()
            } else {
                // (Arc keeps its favourites in the sidebar, not as a bar across the window.)
                div().flex_1().min_h_0().flex().flex_col().child(toolbar).child(tabbar).children((!arc).then_some(bkbar)).child(div().flex_1().min_h_0().flex().child(side).child(page_box)).into_any_element()
            }
        };

        // Menus: a tab's, the settings'.
        let mut overlays: Vec<gpui::AnyElement> = vec![];
        // A tab dragged here from another window: where it goes.
        if let Some(at) = self.drop_hint {
            overlays.push(self.drop_mark(at));
        }
        // A tab pulled out of the row: a card of it under the pointer.
        if let Some((id, cur)) = self.tab_drag.as_ref().filter(|d| d.detached && d.card.is_none()).map(|d| (d.id, d.cur)) {
            if let Some(tab) = self.tabs.iter().find(|x| x.id == id) {
                let title = Self::label_of(tab);
                let (uri, private, internal, loading) = (tab.uri.clone(), tab.private, tab.internal, tab.loading);
                let initial = title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
                let v = self.springs.enter("e:tabcard", 260.0, 0.6) as f32;
                overlays.push(
                    div().absolute().left(px(f32::from(cur.x) - 24.0)).top(px(f32::from(cur.y) - 18.0)).w(px(220.0)).h(px(36.0)).opacity(quick(v)).rounded(px(t.r_sm + 2.0))
                        .bg(t.dialog).border_1().border_color(with_alpha(t.accent, 0.6)).shadow_lg().px(px(10.0)).flex().items_center().gap(px(8.0))
                        .child(self.tab_icon(private, internal, &uri, 16.0, 4.0, initial, 9.5, loading))
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(title))
                        .into_any_element(),
                );
            }
        }
        if let Some((g, pos)) = self.gmenu {
            overlays.push(self.group_menu(g, f32::from(pos.x).min(ww - 240.0), f32::from(pos.y), cx));
        }
        if self.bm_pop.is_some() {
            overlays.push(self.bookmark_pop_view(ww, cx));
        }
        if self.bm_form.is_some() {
            overlays.push(self.bm_form_view(ww, wh, cx));
        }
        if self.pw_pop.is_some() {
            overlays.push(self.pw_pop_view(ww, cx));
        }
        if self.site_open {
            overlays.push(self.site_view(ww, cx));
        }
        if self.shield_open {
            overlays.push(self.shield_view(ww, cx));
        }
        if self.dl_open {
            overlays.push(self.downloads_view(ww, cx));
        }
        self.place_menus(window, ww, wh, &mut overlays, cx);
        if let Some(sel) = &self.select {
            let o = self.page_bounds.get().origin;
            let (id, x, y, w) = (sel.id, f32::from(o.x) + sel.x, f32::from(o.y) + sel.y, sel.w);
            let items: Vec<(String, bool, bool, bool, bool)> = sel.items.iter().map(|i| (i.label.clone(), i.enabled, i.selected, i.heading, i.indent)).collect();
            let mut list = div().flex().flex_col().p(px(6.0)).max_h(px(320.0)).overflow_hidden();
            for (i, (label, enabled, selected, heading, indent)) in items.into_iter().enumerate() {
                let hid = SharedString::from(format!("sel{i}"));
                let hid2 = hid.clone();
                let on = self.hov(&hid);
                let row = div().id(hid).h(px(32.0)).px(px(12.0)).pl(px(if indent { 26.0 } else { 12.0 })).rounded(px(t.r_sm)).flex().items_center().gap(px(8.0)).text_size(px(13.0))
                    .text_color(if heading { t.ink3 } else if enabled { t.ink } else { t.ink3 }).font_weight(if heading { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .bg(if on && enabled && !heading { t.hover } else if selected { with_alpha(t.sel, t.sel.a * 0.7) } else { gpui::rgba(0) })
                    .when(enabled && !heading, |d| d.cursor(CursorStyle::PointingHand))
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                        if enabled && !heading {
                            b.select = None;
                            b.engine.send(Cmd::SelectPick(id, Some(i as u32)));
                            cx.notify();
                        }
                    }))
                    .child(label);
                list = list.child(row);
            }
            let panel = div().absolute().left(px(x)).top(px(y)).min_w(px(w.max(180.0))).rounded(px(t.r_sm + 4.0)).bg(t.dialog).border_1().border_color(t.edge).occlude().child(list);
            overlays.push(
                div().id("select_scrim").absolute().size_full()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |b, _e: &MouseDownEvent, _w, cx| {
                        b.select = None;
                        b.engine.send(Cmd::SelectPick(id, None));
                        cx.notify();
                    }))
                    .child(panel)
                    .into_any_element(),
            );
        }
        if let Some(d) = &self.dialog {
            let (id, kind, message) = (d.id, d.kind, d.message.clone());
            let host = web::split_uri(&self.tabs.iter().find(|x| x.id == id).map(|x| x.uri.clone()).unwrap_or_default()).0;
            let input = self.dialog_input.clone();
            let ok = self.dbtn_like("dlg_ok", if kind == 3 { "Leave" } else { "OK" }, cx, move |b, cx| b.answer_dialog(true, cx));
            let cancel = (kind != 0).then(|| {
                div().id("dlg_cancel").h(px(36.0)).px(px(18.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand).bg(t.hover)
                    .text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink)
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.answer_dialog(false, cx)))
                    .child("Cancel")
            });
            let v = self.springs.enter("e:dialog", 190.0, 0.7) as f32;
            overlays.push(
                div().id("dlg_scrim").absolute().size_full().occlude().bg(gpui::rgba((0x66 as f32 * (v * 3.5).clamp(0.0, 1.0)) as u32)).flex().items_center().justify_center()
                    .child(
                        div().w(px(420.0)).relative().top(px((1.0 - v) * 30.0)).opacity((v * 3.5).clamp(0.0, 1.0)).rounded(px(t.r_sm + 10.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(22.0)).flex().flex_col().gap(px(14.0))
                            .child(div().text_size(px(12.0)).text_color(t.ink3).child(host))
                            .child(div().text_size(px(15.0)).text_color(t.ink).child(message))
                            .children((kind == 2).then(|| div().h(px(36.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).border_1().border_color(t.accent).flex().items_center().child(div().flex_1().child(input))))
                            .child(div().flex().justify_end().gap(px(8.0)).children(cancel).child(ok)),
                    )
                    .into_any_element(),
            );
        }
        if self.editing {
            overlays.push(self.palette(ww, cx));
        }
        if self.pw_gate.is_some() {
            overlays.push(self.pw_gate_view(cx));
        }

        let root = div()
            .key_context("Browser")
            // Files and links dropped from other apps.
            .on_drop(cx.listener(|b, paths: &gpui::ExternalPaths, w, cx| b.dropped(paths.paths().to_vec(), w.mouse_position(), cx)))
            // A tab being dragged: followed wherever the pointer goes, out of the window too.
            .children(self.tab_drag.is_some().then(|| {
                let me = cx.entity().downgrade();
                canvas(|_, _, _| {}, move |_, _, window, _cx| {
                    let m1 = me.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _w, cx| {
                        if phase == gpui::DispatchPhase::Bubble {
                            let _ = m1.update(cx, |b, cx| b.tab_drag_move(e.position, e.pressed_button, cx));
                        }
                    });
                    let m2 = me.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, _w, cx| {
                        if phase == gpui::DispatchPhase::Bubble && e.button == MouseButton::Left {
                            let _ = m2.update(cx, |b, cx| b.tab_drag_end(e.position, cx));
                        }
                    });
                }).absolute().size_0()
            }))
            .on_key_down(cx.listener(|b, e: &KeyDownEvent, w, cx| b.key(e, w, cx)))
            .on_key_up(cx.listener(|b, e: &KeyUpEvent, w, _cx| {
                if b.editing || !b.focus.is_focused(w) {
                    return;
                }
                if let Some(keyval) = web::keyval(&e.keystroke) {
                    let target = b.input_target();
                    b.engine.send(Cmd::Key { id: target, down: false, keyval, keycode: web::hw_keycode(&e.keystroke), mods: mods(&e.keystroke.modifiers) });
                }
            }))
            .relative()
            .size_full()
            .overflow_hidden()
            .when(!ul_live, |e| e.bg(t.sheet))
            // The page shown under the window: its background everywhere but there.
            .when(ul_live, |e| {
                let pb = self.page_bounds.clone();
                let sheet = t.sheet;
                e.child(canvas(|_, _, _| {}, move |b: Bounds<Pixels>, _, window, _| {
                    let hole = pb.get();
                    let (l, tp) = (b.origin.x, b.origin.y);
                    let (r, bt) = (b.origin.x + b.size.width, b.origin.y + b.size.height);
                    let (hl, ht) = (hole.origin.x.max(l), hole.origin.y.max(tp));
                    let (hr, hb) = ((hole.origin.x + hole.size.width).min(r), (hole.origin.y + hole.size.height).min(bt));
                    let rect = |x0: Pixels, y0: Pixels, x1: Pixels, y1: Pixels| Bounds { origin: gpui::point(x0, y0), size: gpui::size((x1 - x0).max(px(0.0)), (y1 - y0).max(px(0.0))) };
                    for q in [rect(l, tp, r, ht), rect(l, hb, r, bt), rect(l, ht, hl, hb), rect(hr, ht, r, hb)] {
                        if q.size.width > px(0.0) && q.size.height > px(0.0) {
                            window.paint_quad(gpui::fill(q, sheet));
                        }
                    }
                }).absolute().size_full())
            })
            .text_color(t.ink)
            .font_family("Inter")
            .flex()
            .flex_col()
            .child(body)
            .children(toast)
            .children(overlays);
        // The unlock's face, scanning.
        let face_looking = self.pw_gate.as_ref().is_some_and(|g| g.face_state == "looking");
        if moving || face_looking || self.springs.any_moving() {
            window.request_animation_frame();
        }
        root
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = perf::start();
        let el = self.render_all(window, cx).into_any_element();
        perf::frame(t0);
        el
    }
}

/// Scrolling that carries on: a touchpad flick glides to a stop after the fingers lift, and a wheel's
/// notch is travelled over a few frames instead of in one jump.
#[derive(Default)]
struct Scroll {
    id: u64,
    at: (f64, f64),
    mods: u32,
    /// Pixels a frame, from the last touchpad movements.
    v: (f64, f64),
    last: Option<std::time::Instant>,
    /// Still to travel from a wheel.
    wheel: (f64, f64),
    /// Gliding after a flick.
    gliding: bool,
    running: bool,
}

/// Visits kept (the history page shows the latest 300; suggestions look through them all).
pub const HISTORY_KEEP: usize = 5000;

/// How far the tabs part for one coming from another window (the tab bar; the sidebar).
const DROP_GAP: f32 = 22.0;
const DROP_GAP_SIDE: f32 = 12.0;

/// The process ends a moment from now (once the window has been taken off the screen), on a timer
/// of its own: not the browser's, which goes with the window.
fn exit_soon(ex: &gpui::BackgroundExecutor) {
    let ex2 = ex.clone();
    ex.spawn(async move {
        ex2.timer(Duration::from_millis(80)).await;
        exit_now();
    })
    .detach();
}

/// The process ends now. Everything kept is written first; the libraries' own exit handlers (which
/// wait on WebKit's processes) are skipped.
fn exit_now() -> ! {
    use std::io::Write;
    writer::flush();
    if std::env::var("BROWSER_DEBUG").is_ok() {
        eprintln!("exit at {:?}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis());
    }
    let _ = std::io::stderr().flush();
    unsafe { libc::_exit(0) }
}

/// What this browser was started to open, and the handovers from later ones (see remote.rs).
static START: std::sync::OnceLock<remote::Ask> = std::sync::OnceLock::new();
/// What the first window is to open when it was not known at start (the quick search, started with
/// no window, picked an address): in place of START's.
static LATE: std::sync::Mutex<Option<remote::Ask>> = std::sync::Mutex::new(None);

fn set_late_ask(a: remote::Ask) {
    if let Ok(mut l) = LATE.lock() {
        *l = Some(a);
    }
}

/// What the browser was started to open.
fn start_ask() -> Option<remote::Ask> {
    LATE.lock().ok().and_then(|l| l.clone()).or_else(|| START.get().cloned())
}
static INBOX: std::sync::Mutex<Option<futures::channel::mpsc::UnboundedReceiver<remote::Ask>>> = std::sync::Mutex::new(None);

fn main() {
    // A browser already running opens it instead: this one is done.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ask = remote::Ask::from_args(&args, &std::env::current_dir().unwrap_or_default());
    if remote::hand_over(&ask) {
        return;
    }
    let _ = START.set(ask);
    engine::warm_up();
    if let Ok(mut i) = INBOX.lock() {
        *i = Some(remote::listen());
    }
    // The graphics card, as the settings say (read once: the engine's processes take it when they start).
    let p0 = prefs::Prefs::load();
    let _ = GPU_AT_START.set((p0.gpu_draw, p0.hw_video));
    #[allow(unused_unsafe)]
    unsafe {
        // The engine's link to screen readers is left off: its library crashed the browser
        // (spi_register_object_to_path, from WebKit, 2026-12-05). BROWSER_ACCESSIBILITY=1 turns it on.
        if std::env::var_os("BROWSER_ACCESSIBILITY").is_none() {
            std::env::set_var("NO_AT_BRIDGE", "1");
        }
        if !p0.gpu_draw {
            std::env::set_var("WEBKIT_SKIA_ENABLE_CPU_RENDERING", "1");
        }
        if !p0.hw_video {
            // GStreamer's VA-API decoders put last, so the processor's are picked.
            let va = ["vah264dec", "vah265dec", "vavp8dec", "vavp9dec", "vaav1dec", "vampeg2dec", "vavp9alphadecodebin", "vavp8alphadecodebin", "vaapih264dec", "vaapih265dec", "vaapivp9dec", "vaapiav1dec", "nvh264dec", "nvh265dec", "nvav1dec", "nvvp9dec"];
            let mut r: Vec<String> = std::env::var("GST_PLUGIN_FEATURE_RANK").ok().filter(|s| !s.is_empty()).into_iter().collect();
            r.extend(va.iter().map(|d| format!("{d}:NONE")));
            std::env::set_var("GST_PLUGIN_FEATURE_RANK", r.join(","));
        }
    }
    // Developer tools: WebKit's inspector served on this machine only, for "Inspect element".
    if prefs::Prefs::load().inspector {
        #[allow(unused_unsafe)]
        unsafe {
            std::env::set_var("WEBKIT_INSPECTOR_HTTP_SERVER", format!("127.0.0.1:{}", inspector_port()));
        }
    }
    engine::start_early();
    Application::new().with_assets(icons::Assets).run(move |cx: &mut App| {
        input::bind_keys(cx);
        if START.get().is_some_and(|a| a.quick) {
            // Started by the quick search's shortcut: only it, until it opens something. Later asks
            // (the shortcut again, links) come here until there is a window to take them.
            if let Some(mut rx) = INBOX.lock().ok().and_then(|mut i| i.take()) {
                cx.spawn(async move |cx| {
                    while let Some(ask) = rx.next().await {
                        let _ = cx.update(|cx| {
                            if ask.quick {
                                spotlight::toggle(cx);
                            } else if windows::count() == 0 {
                                set_late_ask(ask);
                                windows::open(windows::Init::First, cx);
                            } else {
                                let active = windows::active();
                                let all = windows::all();
                                if let Some((_, w)) = all.iter().find(|(k, _)| *k == active).or(all.first()) {
                                    let _ = w.update(cx, |b, cx| b.open_ask(ask, cx));
                                }
                            }
                        });
                    }
                })
                .detach();
            }
            spotlight::toggle(cx);
            return;
        }
        windows::open(windows::Init::First, cx);
    });
}

/// Whether any tab comes before this one in the bar (a group's chip then keeps a little room).
fn row_has_tabs(tabs: &[Tab], id: u64) -> bool {
    tabs.first().is_some_and(|t| t.id != id)
}

/// A popup's top edge in the accent, as the Firefox skin draws it: a thick line that follows the
/// rounded corners, bright for its first stretch at the left and dim for the rest.
/// A CSS cursor name as the window's pointer shape (the nearest there is).
fn css_cursor(name: &str) -> CursorStyle {
    match name {
        "pointer" | "hand" => CursorStyle::PointingHand,
        "text" => CursorStyle::IBeam,
        "vertical-text" => CursorStyle::IBeamCursorForVerticalLayout,
        "crosshair" | "cell" => CursorStyle::Crosshair,
        "grab" => CursorStyle::OpenHand,
        "grabbing" | "move" | "all-scroll" => CursorStyle::ClosedHand,
        "not-allowed" | "no-drop" => CursorStyle::OperationNotAllowed,
        "col-resize" => CursorStyle::ResizeColumn,
        "row-resize" => CursorStyle::ResizeRow,
        "ew-resize" | "e-resize" | "w-resize" => CursorStyle::ResizeLeftRight,
        "ns-resize" | "n-resize" | "s-resize" => CursorStyle::ResizeUpDown,
        "nesw-resize" | "ne-resize" | "sw-resize" => CursorStyle::ResizeUpRightDownLeft,
        "nwse-resize" | "nw-resize" | "se-resize" => CursorStyle::ResizeUpLeftDownRight,
        "alias" => CursorStyle::DragLink,
        "copy" => CursorStyle::DragCopy,
        "context-menu" => CursorStyle::ContextualMenu,
        "none" => CursorStyle::None,
        _ => CursorStyle::Arrow,
    }
}

pub fn accent_edge(t: &Theme, r: f32) -> gpui::Div {
    let r = r.max(3.0);
    // Each line is the top of a whole rounded outline, cut off a little under the corners: it follows
    // them round to the sides instead of thinning out before it gets there.
    let ring = |c: gpui::Rgba| div().absolute().top_0().left_0().h(px(2.0 * r + 12.0)).rounded(px(r)).border_t(px(3.0)).border_l(px(1.5)).border_r(px(1.5)).border_color(c);
    div().absolute().top(px(-1.0)).left(px(-1.0)).right(px(-1.0)).h(px(r + 4.0)).overflow_hidden()
        .child(ring(with_alpha(t.accent, 0.32)).right_0())
        .child(div().absolute().top_0().left_0().w(px(r + 52.0)).h_full().overflow_hidden().child(ring(t.accent).w(px(2.0 * r + 400.0))))
}

/// A file's type from its name, for a page given it by a drop.
fn mime_of(name: &str) -> &'static str {
    match name.rsplit('.').next().map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("txt") | Some("md") => "text/plain",
        Some("html") | Some("htm") => "text/html",
        Some("csv") => "text/csv",
        Some("json") => "application/json",
        Some("zip") => "application/zip",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        Some("doc") => "application/msword",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// The right-click menus: their width and the height of a row.
pub const MENU_W: f32 = 224.0;
pub const MENU_ROW: f32 = 29.0;

/// How tall a menu of these rows is (to keep it in the window).
/// How long a menu takes to open, and to close (its opening played backwards).
const MENU_OPEN: f32 = 0.22;
const MENU_CLOSE: f32 = 0.18;

/// A menu's way in, 0 to 1 over `k`: out, a touch past and back (as the springs had it).
fn menu_curve(k: f32) -> f32 {
    if k >= 1.0 {
        return 1.0;
    }
    let (c1, c3) = (0.9f32, 1.9f32);
    (1.0 + c3 * (k - 1.0).powi(3) + c1 * (k - 1.0).powi(2)).max(0.0)
}

/// Where menus are drawn: offset from the window to there, its size, the window's width.
#[derive(Clone, Copy, Default)]
pub(crate) struct Space {
    pub ox: f32,
    pub oy: f32,
    pub w: f32,
    pub h: f32,
    pub bw: f32,
}

/// Which menu is open, and where.
#[derive(Clone, PartialEq, Default)]
pub(crate) struct MenuState {
    strip: Option<gpui::Point<Pixels>>,
    menu: Option<(u64, gpui::Point<Pixels>)>,
    eng: bool,
    bk: Option<(String, gpui::Point<Pixels>)>,
    bar: Option<gpui::Point<Pixels>>,
    gear: bool,
    page: Option<gpui::Point<Pixels>>,
    tb: Option<gpui::Point<Pixels>>,
}

impl MenuState {
    fn any(&self) -> bool {
        self.strip.is_some() || self.menu.is_some() || self.eng || self.bk.is_some() || self.bar.is_some() || self.gear || self.page.is_some() || self.tb.is_some()
    }
}

fn menu_height<T>(rows: &[(String, T)]) -> f32 {
    rows.iter().map(|r| if r.0 == "-" { 9.0 } else if r.0 == "@nav" { 34.0 } else { MENU_ROW }).sum::<f32>() + 12.0
}

/// Of Hyprland's windows (`clients`), the one under the pointer among these (window, address), on a
/// workspace that shows; with where the pointer is in it.
fn hypr_pick(clients: &serde_json::Value, shown: &[i64], at: (f64, f64), ours: &[(u64, String)]) -> Option<(u64, (f64, f64))> {
    let mut best: Option<(i64, u64, (f64, f64))> = None;
    for c in clients.as_array()? {
        let addr = c["address"].as_str().unwrap_or("");
        let Some((k, _)) = ours.iter().find(|(_, a)| a == addr) else { continue };
        if !c["mapped"].as_bool().unwrap_or(true) || c["hidden"].as_bool().unwrap_or(false) {
            continue;
        }
        if !shown.contains(&c["workspace"]["id"].as_i64().unwrap_or(i64::MIN)) {
            continue;
        }
        let (x, y) = (c["at"][0].as_f64()?, c["at"][1].as_f64()?);
        let (w, h) = (c["size"][0].as_f64()?, c["size"][1].as_f64()?);
        if at.0 < x || at.1 < y || at.0 >= x + w || at.1 >= y + h {
            continue;
        }
        // The one in front: the most recently focused.
        let order = c["focusHistoryID"].as_i64().unwrap_or(i64::MAX);
        if best.as_ref().is_none_or(|b| order < b.0) {
            best = Some((order, *k, (at.0 - x, at.1 - y)));
        }
    }
    best.map(|b| (b.1, b.2))
}

#[cfg(test)]
mod hypr_tests {
    #[test]
    fn picks_the_window_under_the_pointer() {
        let clients = serde_json::json!([
            {"address": "0xa", "mapped": true, "hidden": false, "workspace": {"id": 1}, "at": [0, 0], "size": [600, 800], "focusHistoryID": 1},
            {"address": "0xb", "mapped": true, "hidden": false, "workspace": {"id": 1}, "at": [600, 0], "size": [600, 800], "focusHistoryID": 0},
            {"address": "0xc", "mapped": true, "hidden": false, "workspace": {"id": 2}, "at": [600, 0], "size": [600, 800], "focusHistoryID": 2},
        ]);
        let ours = vec![(1, "0xa".to_string()), (2, "0xb".to_string()), (3, "0xc".to_string())];
        assert_eq!(super::hypr_pick(&clients, &[1], (700.0, 50.0), &ours), Some((2, (100.0, 50.0))));
        assert_eq!(super::hypr_pick(&clients, &[1], (100.0, 50.0), &ours), Some((1, (100.0, 50.0))));
        assert_eq!(super::hypr_pick(&clients, &[2], (100.0, 50.0), &ours), None);
        assert_eq!(super::hypr_pick(&clients, &[1], (100.0, 50.0), &ours[1..]), None);
    }
}

/// A tab being dragged: the selected tab's colour laid over the popups' solid one, so what it
/// passes over does not show through.
/// A tab's own colour: solid (the wallpaper and its blur never show through a tab), the selected one's
/// fading in as it is picked, a hovered one's as the pointer comes.
fn solid_tab_bg(t: &Theme, act: f32, tint: f32) -> gpui::Rgba {
    let on = |o: gpui::Rgba| {
        let (b, a) = (t.dialog, o.a.clamp(0.0, 1.0));
        gpui::Rgba { r: b.r * (1.0 - a) + o.r * a, g: b.g * (1.0 - a) + o.g * a, b: b.b * (1.0 - a) + o.b * a, a: 1.0 }
    };
    if act >= tint {
        with_alpha(on(t.sel), act.clamp(0.0, 1.0))
    } else {
        with_alpha(on(t.hover), tint.clamp(0.0, 1.0))
    }
}

fn lifted_bg(t: &Theme) -> gpui::Rgba {
    let (b, o) = (t.dialog, t.sel);
    let a = o.a.clamp(0.0, 1.0);
    gpui::Rgba { r: b.r * (1.0 - a) + o.r * a, g: b.g * (1.0 - a) + o.g * a, b: b.b * (1.0 - a) + o.b * a, a: 1.0 }
}
