//! Quick search: the address field over everything, from anywhere (a shortcut of the compositor's runs
//! `hyprshell-browser-wpe --quick-search`). A layer surface over the whole screen, a panel near the top
//! of it: what was typed searched or opened, and the open tabs of every window, bookmarks and history
//! that match. Enter opens it in the browser window last used (Shift+Enter in a window of its own); a
//! tab is brought forward where it is. Esc, or a click outside, puts it away.

use crate::{web, windows, with_alpha, Browser};
use gpui::{div, img, prelude::*, px, size, AnyWindowHandle, App, Bounds, ClickEvent, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton, RenderImage, SharedString, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions};
use hyprshell_gpui_kit::input::{InputEvent, TextInput};
use hyprshell_gpui_kit::{icons, theme::Theme};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const PANEL_W: f32 = 680.0;
const ROW_H: f32 = 48.0;
const MAX_ROWS: usize = 8;

#[derive(Clone, PartialEq)]
pub enum Act {
    /// Open this address.
    Go(String),
    /// Bring this tab forward: (window, tab).
    Tab(u64, u64),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Top,
    Tab,
    Bookmark,
    History,
}

#[derive(Clone)]
struct Row {
    label: String,
    sub: String,
    /// For its icon.
    uri: String,
    kind: Kind,
    act: Act,
    private: bool,
}

/// What it searches, taken from the windows as it opens.
#[derive(Default)]
struct Snap {
    /// (window, tab, title, address, private), the window last used first.
    tabs: Vec<(u64, u64, String, String, bool)>,
    bookmarks: Vec<(String, String)>,
    /// Newest first.
    history: Vec<(String, String, u64)>,
    suggestions: bool,
    search_name: String,
}

thread_local! {
    static OPEN: RefCell<Option<AnyWindowHandle>> = const { RefCell::new(None) };
}

pub struct Spotlight {
    input: gpui::Entity<TextInput>,
    focus: FocusHandle,
    theme: Theme,
    snap: Snap,
    rows: Vec<Row>,
    sel: usize,
    icons: HashMap<String, Option<Arc<RenderImage>>>,
    hovered: Option<usize>,
    /// A row was run: the window is going (a second Enter does nothing).
    ran: bool,
}

/// Open it, or put it away when it is open (the same shortcut does both).
pub fn toggle(cx: &mut App) {
    if let Some(w) = OPEN.with(|o| o.borrow_mut().take()) {
        let _ = w.update(cx, |_, w, _| w.remove_window());
        if windows::count() == 0 {
            cx.quit();
        }
        return;
    }
    let snap = snapshot(cx);
    let theme = crate::load_theme();
    let mut ok = false;
    let win = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: size(px(1280.0), px(800.0)) })),
            titlebar: None,
            focus: true,
            show: true,
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("hyprshell-browser-quick".into()),
            layer_shell: Some(gpui::LayerShellOptions {
                namespace: "hyprshell-browser-quick".into(),
                layer: gpui::LayerShellLayer::Overlay,
                anchor_top: true,
                anchor_bottom: true,
                anchor_left: true,
                anchor_right: true,
                keyboard: gpui::LayerShellKeyboard::Exclusive,
                exclusive_zone: -1,
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| {
            ok = window.is_layer_shell();
            let t = theme;
            let input = cx.new(|cx| TextInput::new(cx, "Search or enter an address", t.ink, t.ink3, t.accent, 21.0));
            let view = cx.new(|cx| {
                let mut s = Spotlight { input: input.clone(), focus: cx.focus_handle(), theme, snap, rows: vec![], sel: 0, icons: HashMap::new(), hovered: None, ran: false };
                s.refresh("");
                cx.subscribe(&input, |s: &mut Spotlight, i, ev: &InputEvent, cx| match ev {
                    InputEvent::Change => {
                        let q = i.read(cx).text();
                        s.refresh(&q);
                        cx.notify();
                    }
                    InputEvent::Enter => s.run(false, cx),
                })
                .detach();
                s
            });
            window.focus(&input.read(cx).focus_handle.clone());
            view
        },
    );
    match win {
        Ok(w) if ok => OPEN.with(|o| *o.borrow_mut() = Some(w.into())),
        Ok(w) => {
            // No layers here (not a wlroots compositor): nothing to show it in.
            let _ = w.update(cx, |_, w, _| w.remove_window());
            if windows::count() == 0 {
                cx.quit();
            }
        }
        Err(_) => {}
    }
}

fn snapshot(cx: &App) -> Snap {
    let mut s = Snap { suggestions: true, ..Default::default() };
    let active = windows::active();
    let mut wins = windows::all();
    wins.sort_by_key(|(k, _)| *k != active);
    let mut first = true;
    for (k, w) in wins {
        let Some(b) = w.upgrade() else { continue };
        let b: &Browser = b.read(cx);
        // The tab in view in the window last used comes first, the rest by when they were last seen.
        let mut tabs: Vec<_> = b.tabs.iter().filter(|t| !t.internal).collect();
        tabs.sort_by_key(|t| (t.id != b.current, std::cmp::Reverse(t.seen)));
        for t in tabs {
            s.tabs.push((k, t.id, Browser::label_of(t), t.uri.clone(), t.private));
        }
        if first {
            first = false;
            s.bookmarks = b.bookmarks.all();
            s.history = b.history.clone();
            s.history.sort_by_key(|h| std::cmp::Reverse(h.2));
            s.suggestions = b.prefs.suggestions;
            s.search_name = b.prefs.search_name();
        }
    }
    if s.search_name.is_empty() {
        // No window open (started by the shortcut): what is on disk.
        let p = crate::prefs::Prefs::load();
        s.suggestions = p.suggestions;
        s.search_name = p.search_name();
        s.history = crate::load_history();
        s.history.sort_by_key(|h| std::cmp::Reverse(h.2));
        s.bookmarks = crate::bookmarks::Bookmarks::load().all();
    }
    s
}

impl Spotlight {
    fn refresh(&mut self, q: &str) {
        self.rows = rows_for(&self.snap, q);
        self.sel = 0;
        self.hovered = None;
    }

    /// Put away; with no browser window (started by the shortcut), the browser goes too.
    fn close(&mut self, cx: &mut Context<Self>) {
        let w = OPEN.with(|o| o.borrow_mut().take());
        cx.defer(move |cx| {
            if let Some(w) = w {
                let _ = w.update(cx, |_, w, _| w.remove_window());
            }
            if windows::count() == 0 {
                cx.quit();
            }
        });
    }

    /// The row picked: in the window last used, or a window of its own.
    fn run(&mut self, new_window: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(self.sel).cloned() else { return };
        if std::mem::replace(&mut self.ran, true) {
            return;
        }
        let w = OPEN.with(|o| o.borrow_mut().take());
        cx.defer(move |cx| {
            if let Some(w) = w {
                let _ = w.update(cx, |_, w, _| w.remove_window());
            }
            go(row.act, new_window, cx);
        });
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.rows.len() as isize;
        if n > 0 {
            self.sel = ((self.sel as isize + by).rem_euclid(n)) as usize;
            cx.notify();
        }
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        match k.key.as_str() {
            "escape" => self.close(cx),
            "down" => self.step(1, cx),
            "up" => self.step(-1, cx),
            "tab" => self.step(if k.modifiers.shift { -1 } else { 1 }, cx),
            "n" if k.modifiers.control => self.step(1, cx),
            "p" if k.modifiers.control => self.step(-1, cx),
            "enter" if k.modifiers.shift => self.run(true, cx),
            "enter" => self.run(false, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn icon(&mut self, row: &Row, sz: f32) -> gpui::AnyElement {
        let t = self.theme;
        let tile = |d: gpui::Div| d.size(px(sz)).flex_none().rounded(px(sz * 0.28));
        if row.private {
            return tile(div()).bg(with_alpha(t.accent, 0.2)).flex().items_center().justify_center().child(icons::icon("lock", sz * 0.55, t.accent, t.accent, false, false)).into_any_element();
        }
        if row.uri.is_empty() {
            // A search: the magnifier on the accent.
            return tile(div()).bg(with_alpha(t.accent, 0.2)).flex().items_center().justify_center().child(icons::icon("search", sz * 0.55, t.accent, t.accent, false, false)).into_any_element();
        }
        let host = web::split_uri(&row.uri).0;
        let ri = self.icons.entry(host.clone()).or_insert_with(|| crate::site_icon_image(&host)).clone();
        match ri {
            Some(ri) => tile(div()).overflow_hidden().child(img(ri).size(px(sz))).into_any_element(),
            None => {
                let letter = host.trim_start_matches("www.").chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
                tile(div()).bg(t.hover).flex().items_center().justify_center().text_size(px(sz * 0.46)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink2).child(letter).into_any_element()
            }
        }
    }
}

/// Do what a row says, in the browser: the window last used, or one of its own (or the first, when
/// none is open yet).
pub fn go(act: Act, new_window: bool, cx: &mut App) {
    if windows::count() == 0 {
        let url = match act {
            Act::Go(u) => u,
            Act::Tab(..) => return,
        };
        crate::set_late_ask(crate::remote::Ask { urls: vec![url], ..Default::default() });
        windows::open(windows::Init::First, cx);
        return;
    }
    match act {
        Act::Go(url) => {
            if new_window {
                windows::open(windows::Init::Fresh(vec![url], false), cx);
                crate::remote::raise();
                return;
            }
            let active = windows::active();
            let all = windows::all();
            let Some((k, w)) = all.iter().find(|(k, _)| *k == active).or(all.first()).cloned() else { return };
            let _ = w.update(cx, |b, cx| {
                b.new_tab(Some(url), cx);
                cx.notify();
            });
            raise_window(k);
        }
        Act::Tab(k, id) => {
            let Some((_, w)) = windows::all().into_iter().find(|(x, _)| *x == k) else { return };
            let _ = w.update(cx, |b, cx| {
                b.select(id, cx);
                cx.notify();
            });
            raise_window(k);
        }
    }
}

/// That window brought forward (by its address on Hyprland; any of the browser's elsewhere).
fn raise_window(k: u64) {
    match windows::hypr_addr(k) {
        Some(a) => {
            let _ = std::process::Command::new("hyprctl").args(["dispatch", "focuswindow", &format!("address:{a}")]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        }
        None => crate::remote::raise(),
    }
}

impl Render for Spotlight {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let rows = self.rows.clone();
        let mut list = div().flex().flex_col().px(px(8.0)).pb(px(8.0));
        let mut last_kind: Option<Kind> = None;
        for (i, row) in rows.iter().enumerate() {
            // A quiet heading where the kind of rows changes.
            if last_kind != Some(row.kind) && row.kind != Kind::Top {
                let name = match row.kind {
                    Kind::Tab => "Open tabs",
                    Kind::Bookmark => "Bookmarks",
                    Kind::History => "Recently visited",
                    Kind::Top => "",
                };
                list = list.child(div().px(px(12.0)).pt(px(10.0)).pb(px(4.0)).text_size(px(11.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(name.to_uppercase()));
            }
            last_kind = Some(row.kind);
            let on = i == self.sel;
            let hover = self.hovered == Some(i);
            let icon = self.icon(row, 28.0);
            let hint = match row.kind {
                Kind::Tab => "Switch to tab",
                Kind::Top if row.uri.is_empty() => "Search",
                _ => "Open",
            };
            let id: SharedString = format!("q{i}").into();
            list = list.child(
                div().id(id).h(px(ROW_H)).px(px(12.0)).rounded(px(12.0)).flex().items_center().gap(px(12.0))
                    .bg(if on { with_alpha(t.accent, 0.16) } else if hover { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |s, h: &bool, _w, cx| {
                        s.hovered = if *h { Some(i) } else if s.hovered == Some(i) { None } else { s.hovered };
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |s, e: &ClickEvent, _w, cx| {
                        s.sel = i;
                        s.run(e.modifiers().shift, cx);
                    }))
                    .child(icon)
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().gap(px(1.0))
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(14.5)).font_weight(if row.kind == Kind::Top { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).text_color(t.ink).child(row.label.clone()))
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink3).child(row.sub.clone())),
                    )
                    .when(on, |d| d.child(
                        div().flex_none().flex().items_center().gap(px(6.0)).text_size(px(12.0)).text_color(t.ink2)
                            .child(hint)
                            .child(div().h(px(20.0)).px(px(6.0)).rounded(px(6.0)).bg(t.hover).flex().items_center().text_size(px(11.0)).child("↵")),
                    )),
            );
        }
        let has_rows = !rows.is_empty();
        let field = div().h(px(62.0)).px(px(20.0)).flex().items_center().gap(px(14.0))
            .child(icons::icon("search", 20.0, t.ink3, t.accent, false, false))
            .child(div().flex_1().min_w_0().child(self.input.clone()))
            .child(div().flex_none().h(px(22.0)).px(px(7.0)).rounded(px(6.0)).border_1().border_color(t.edge).flex().items_center().text_size(px(11.0)).text_color(t.ink3).child("esc"));
        let foot = div().h(px(34.0)).px(px(20.0)).border_t_1().border_color(t.rule).flex().items_center().gap(px(16.0)).text_size(px(11.5)).text_color(t.ink3)
            .child("↑↓ move")
            .child("↵ open")
            .child("⇧↵ new window")
            .child(div().flex_1())
            .child("Quick search");
        let panel = div().id("panel").w(px(PANEL_W)).max_w(gpui::relative(0.92)).rounded(px(20.0)).bg(t.dialog).border_1().border_color(t.edge).shadow_lg().overflow_hidden().flex().flex_col()
            .on_mouse_down(MouseButton::Left, |_e, _w, cx| cx.stop_propagation())
            .child(field)
            .when(has_rows, |d| d.child(div().h(px(1.0)).bg(t.rule)).child(list.pt(px(4.0))))
            .child(foot);
        div().id("quick").size_full().track_focus(&self.focus).bg(gpui::rgba(0x00000033))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _w, cx| s.key(e, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|s, _e, _w, cx| s.close(cx)))
            .flex().flex_col().items_center()
            .child(div().h(gpui::relative(0.2)))
            .child(panel)
    }
}

/// The rows for what is typed.
fn rows_for(s: &Snap, q: &str) -> Vec<Row> {
    let ql = q.trim().to_lowercase();
    let mut out: Vec<Row> = vec![];
    if !ql.is_empty() {
        let url = web::normalize(q.trim());
        let searching = web::is_search(&url);
        out.push(Row {
            label: if searching { q.trim().to_string() } else { web::split_uri(&url).0 },
            sub: if searching { format!("Search {}", s.search_name) } else { url.clone() },
            uri: if searching { String::new() } else { url.clone() },
            kind: Kind::Top,
            act: Act::Go(url),
            private: false,
        });
    }
    let hit = |title: &str, uri: &str| ql.is_empty() || title.to_lowercase().contains(&ql) || uri.to_lowercase().contains(&ql);
    let mut open: HashSet<&str> = HashSet::new();
    for (w, id, title, uri, private) in &s.tabs {
        open.insert(uri.as_str());
        if hit(title, uri) && !(ql.is_empty() && out.len() >= 5) {
            out.push(Row { label: title.clone(), sub: web::split_uri(uri).0, uri: uri.clone(), kind: Kind::Tab, act: Act::Tab(*w, *id), private: *private });
        }
    }
    if s.suggestions {
        if !ql.is_empty() {
            for (u, title) in s.bookmarks.iter().filter(|(u, t)| hit(t, u)).take(3) {
                out.push(Row { label: if title.is_empty() { web::split_uri(u).0 } else { title.clone() }, sub: web::split_uri(u).0, uri: u.clone(), kind: Kind::Bookmark, act: Act::Go(u.clone()), private: false });
            }
        }
        // Recent pages: those that match, or with nothing typed the latest few.
        // One row a page: the same title on the same site is the same page (a search's address
        // gains extras as it loads), and a page open in a tab is listed as the tab.
        let key = |u: &str, t: &str| if t.is_empty() { u.to_string() } else { format!("{}\n{t}", web::split_uri(u).0) };
        let mut seen: HashSet<String> = s.tabs.iter().filter(|t| !t.4).map(|t| key(&t.3, &t.2)).collect();
        let want = if ql.is_empty() { 3 } else { 5 };
        for (u, title, _) in s.history.iter().filter(|(u, t, _)| !open.contains(u.as_str()) && !web::is_newtab(u) && hit(t, u)).filter(|h| seen.insert(key(&h.0, &h.1))).take(want) {
            out.push(Row { label: if title.is_empty() { web::split_uri(u).0 } else { title.clone() }, sub: web::split_uri(u).0, uri: u.clone(), kind: Kind::History, act: Act::Go(u.clone()), private: false });
        }
    }
    out.truncate(MAX_ROWS);
    out
}
