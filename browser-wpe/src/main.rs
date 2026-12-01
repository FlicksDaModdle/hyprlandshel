//! Hyprshell Browser on WPE WebKit: the shell's design in GPUI, a vertical tab rail, the
//! page drawn from the frames WebKit paints.

mod engine;
mod web;

use engine::{Cmd, Engine, Ev};
use futures::StreamExt;
use gpui::{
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
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use wpe_platform::Modifiers;

const BAR: f32 = 46.0;
const RAIL: f32 = 236.0;
const RAIL_SMALL: f32 = 62.0;

struct Tab {
    id: u64,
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
}

struct Browser {
    theme: Theme,
    theme_stamp: Option<std::time::SystemTime>,
    springs: Springs,
    hovered: Option<String>,
    engine: Engine,
    tabs: Vec<Tab>,
    current: u64,
    next_id: u64,
    closed: Vec<String>,
    address: Entity<TextInput>,
    editing: bool,
    focus: FocusHandle,
    page_bounds: Rc<Cell<Bounds<Pixels>>>,
    rail_small: bool,
    toast: Option<String>,
    win: gpui::AnyWindowHandle,
    pressed: u32,
    clicks: (u32, std::time::Instant),
}

fn mods(m: &gpui::Modifiers) -> u32 {
    let mut b = Modifiers::empty();
    if m.shift { b |= Modifiers::KEYBOARD_SHIFT }
    if m.control { b |= Modifiers::KEYBOARD_CONTROL }
    if m.alt { b |= Modifiers::KEYBOARD_ALT }
    if m.platform { b |= Modifiers::KEYBOARD_META }
    b.bits()
}

impl Browser {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Browser {
        let theme = Theme::load();
        let address = cx.new(|cx| TextInput::new(cx, "Search or enter an address", theme.ink, theme.ink3, theme.accent, 13.5));
        let (engine, rx) = engine::start();
        let me = Browser {
            theme,
            theme_stamp: theme::modified(),
            springs: Springs::new(),
            hovered: None,
            engine: engine.clone(),
            tabs: vec![],
            current: 0,
            next_id: 1,
            closed: vec![],
            address,
            editing: false,
            focus: cx.focus_handle(),
            page_bounds: Rc::new(Cell::new(Bounds::default())),
            rail_small: false,
            toast: None,
            win: window.window_handle(),
            pressed: 0,
            clicks: (0, std::time::Instant::now()),
        };
        // What the engine says.
        cx.spawn(async move |this, cx| {
            let mut rx = rx;
            while let Some(ev) = rx.next().await {
                let alive = this.update(cx, |b: &mut Browser, cx| b.on_event(ev, cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        // The palette, followed once a second.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(1000)).await;
            let ok = this.update(cx, |b: &mut Browser, cx| {
                let s = theme::modified();
                if s != b.theme_stamp {
                    b.theme_stamp = s;
                    b.theme = Theme::load();
                    cx.notify();
                }
            });
            if ok.is_err() {
                break;
            }
        })
        .detach();
        me
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity();
        self.address.update(cx, |_, _| {});
        cx.subscribe(&self.address, |b: &mut Browser, _a, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                let uri = web::normalize(&b.address.read(cx).text());
                b.editing = false;
                if !uri.is_empty() {
                    b.engine.send(Cmd::Load(b.current, uri));
                }
                cx.notify();
            }
        })
        .detach();
        let _ = me;
        // What was open, or one new tab.
        let saved: Option<serde_json::Value> = std::fs::read_to_string(session_path()).ok().and_then(|t| serde_json::from_str(&t).ok());
        let urls: Vec<String> = saved.as_ref().and_then(|v| v["tabs"].as_array()).map(|a| a.iter().filter_map(|u| u.as_str().map(str::to_string)).collect()).unwrap_or_default();
        if let Ok(u) = std::env::var("BROWSER_START") {
            self.new_tab(Some(u), cx);
        } else if urls.is_empty() {
            self.new_tab(None, cx);
        } else {
            for u in urls {
                self.new_tab(Some(u), cx);
            }
        }
    }

    fn cur(&mut self) -> Option<&mut Tab> {
        let id = self.current;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn new_tab(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        let b = self.page_bounds.get();
        let (w, h) = if f32::from(b.size.width) > 100.0 { (f32::from(b.size.width) as i32, f32::from(b.size.height) as i32) } else { (1000, 700) };
        self.engine.send(Cmd::New { id, url: url.clone(), w, h, scale: 1.0 });
        if url.is_none() {
            let t = &self.theme;
            let c = |r: gpui::Rgba| format!("#{:02x}{:02x}{:02x}", (r.r * 255.0) as u8, (r.g * 255.0) as u8, (r.b * 255.0) as u8);
            self.engine.send(Cmd::Html(id, web::newtab_html(&c(t.ground), &c(t.ink), &c(t.ink3), &c(t.accent), &format!("rgba({},{},{},0.09)", (t.ink.r * 255.0) as u8, (t.ink.g * 255.0) as u8, (t.ink.b * 255.0) as u8))));
        }
        self.tabs.push(Tab { id, title: String::new(), uri: url.unwrap_or_default(), loading: false, progress: 0.0, back: false, fwd: false, image: None, link: None, editable: false, zoom: 1.0, sent: Rc::new(Cell::new((0, 0, 0))) });
        self.select(id, cx);
        self.save();
    }

    fn select(&mut self, id: u64, cx: &mut Context<Self>) {
        let old = self.current;
        if old != 0 && old != id {
            self.engine.send(Cmd::Focus(old, false));
            self.engine.send(Cmd::Visible(old, false));
        }
        self.current = id;
        self.engine.send(Cmd::Visible(id, true));
        self.engine.send(Cmd::Focus(id, true));
        self.editing = false;
        cx.notify();
    }

    fn close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else { return };
        let t = self.tabs.remove(ix);
        if !web::is_newtab(&t.uri) {
            self.closed.push(t.uri.clone());
        }
        if let Some((old, _, _)) = t.image {
            self.drop_image(old, cx);
        }
        self.engine.send(Cmd::Close(id));
        if self.tabs.is_empty() {
            self.save();
            cx.quit();
            return;
        }
        if self.current == id {
            let next = self.tabs.get(ix).or_else(|| self.tabs.get(ix.saturating_sub(1))).map(|t| t.id).unwrap_or(0);
            self.select(next, cx);
        }
        self.save();
        cx.notify();
    }

    fn drop_image(&mut self, img: Arc<RenderImage>, cx: &mut Context<Self>) {
        let win = self.win;
        let _ = cx.update_window(win, move |_, w, _| w.drop_image(img));
    }

    fn save(&self) {
        let urls: Vec<&String> = self.tabs.iter().map(|t| &t.uri).filter(|u| !web::is_newtab(u)).collect();
        if let Some(d) = session_path().parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(session_path(), serde_json::json!({ "tabs": urls }).to_string());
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

    fn on_event(&mut self, ev: Ev, cx: &mut Context<Self>) {
        match ev {
            Ev::Frame(id) => {
                if std::env::var("BROWSER_DEBUG").is_ok() {
                    use std::sync::atomic::{AtomicU64, Ordering};
                    static N: AtomicU64 = AtomicU64::new(0);
                    static T: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
                    let n = N.fetch_add(1, Ordering::Relaxed) + 1;
                    let mut t = T.lock().unwrap();
                    let now = std::time::Instant::now();
                    let start = t.get_or_insert(now);
                    if now.duration_since(*start).as_secs() >= 2 {
                        eprintln!("frames/2s: {n}");
                        N.store(0, Ordering::Relaxed);
                        *t = Some(now);
                    }
                }
                let Some(f) = self.engine.take_frame(id) else { return };
                if std::env::var("BROWSER_DEBUG").is_ok() {
                    let mut h: u64 = 1469598103934665603;
                    for i in (0..f.data.len()).step_by(4099) {
                        h = (h ^ f.data[i] as u64).wrapping_mul(1099511628211);
                    }
                    eprintln!("frame {}x{} sum {h:x}", f.w, f.h);
                }
                if std::env::var("BROWSER_NOIMG").is_ok() {
                    return;
                }
                let Some(img) = image::RgbaImage::from_raw(f.w, f.h, f.data) else { return };
                let ri = Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(image::Frame::new(img), 1)));
                let old = self.tabs.iter_mut().find(|t| t.id == id).and_then(|t| t.image.replace((ri, f.w, f.h)));
                if let Some((old, _, _)) = old {
                    self.drop_image(old, cx);
                }
            }
            Ev::Title(id, t) => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.title = t;
                }
            }
            Ev::Uri(id, u) => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.uri = u;
                }
                self.save();
            }
            Ev::Loading { id, loading, progress } => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.loading = loading;
                    tab.progress = progress;
                }
            }
            Ev::Nav { id, back, forward } => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.back = back;
                    tab.fwd = forward;
                }
            }
            Ev::Hover { id, link, editable } => {
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.link = link;
                    tab.editable = editable;
                }
            }
            Ev::Popup { id, .. } => {
                self.next_id = self.next_id.max(1);
                self.tabs.push(Tab { id, title: String::new(), uri: String::new(), loading: true, progress: 0.0, back: false, fwd: false, image: None, link: None, editable: false, zoom: 1.0, sent: Rc::new(Cell::new((0, 0, 0))) });
                self.select(id, cx);
            }
            Ev::Download(name) => self.say(&format!("Downloaded {name}"), cx),
        }
        cx.notify();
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
            .child(icons::icon(glyph, 17.0, ink, ink, true, false))
    }

    fn rail(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let small = self.rail_small;
        let w = self.springs.get("rail_w", if small { RAIL_SMALL as f64 } else { RAIL as f64 }, 200.0, 0.55) as f32;
        let mut col = div().flex().flex_col().gap(px(2.0));
        let tabs: Vec<(u64, String, bool, bool)> = self
            .tabs
            .iter()
            .map(|x| {
                let shown = if !x.title.is_empty() { x.title.clone() } else if web::is_newtab(&x.uri) { "New tab".to_string() } else { web::split_uri(&x.uri).0 };
                (x.id, shown, x.loading, x.id == self.current)
            })
            .collect();
        for (id, title, loading, active) in tabs {
            let hid = format!("tab{id}");
            let over = self.hov(&hid);
            let tint = self.springs.get(&format!("tt_{id}"), if over { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
            let act = self.springs.get(&format!("ta_{id}"), if active { 1.0 } else { 0.0 }, 190.0, 0.7) as f32;
            let bg = if act * t.sel.a >= tint * t.hover.a { with_alpha(t.sel, t.sel.a * act.clamp(0.0, 1.0)) } else { with_alpha(t.hover, t.hover.a * tint) };
            let hid2 = hid.clone();
            let initial = title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
            let close_over = self.hov(&format!("x{id}"));
            col = col.child(
                div().id(SharedString::from(hid.clone())).h(px(38.0)).px(px(if small { 0.0 } else { 8.0 })).rounded(px(t.r_sm)).bg(bg).relative().flex().items_center().gap(px(10.0)).cursor(CursorStyle::PointingHand)
                    .when(small, |d| d.justify_center())
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.clone()) } else if b.hovered.as_deref() == Some(hid2.as_str()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.select(id, cx)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |b, _e: &MouseDownEvent, _w, cx| b.close_tab(id, cx)))
                    .children((act > 0.02).then(|| div().absolute().left(px(-8.0)).top(px(9.0 + 10.0 * (1.0 - act))).w(px(3.0)).h(px(20.0 * act.max(0.0))).rounded(px(2.0)).bg(t.accent)))
                    .child(
                        div().size(px(20.0)).flex_none().rounded(px(6.0)).bg(if loading { with_alpha(t.accent, 0.35) } else { t.hover }).flex().items_center().justify_center()
                            .text_size(px(11.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(initial),
                    )
                    .children((!small).then(|| div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(if loading { t.ink2 } else { t.ink }).child(title.clone())))
                    .children((!small && over).then(|| {
                        div().id(SharedString::from(format!("x{id}"))).size(px(24.0)).flex_none().rounded(px(6.0)).bg(if close_over { t.sel } else { gpui::rgba(0) }).flex().items_center().justify_center()
                            .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                let k = format!("x{id}");
                                if *h { b.hovered = Some(k) } else if b.hov(&k) { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.close_tab(id, cx)))
                            .child(icons::icon("x", 13.0, t.ink2, t.ink2, true, false))
                    })),
            );
        }
        let new_over = self.hov("newtab");
        let new_tint = self.springs.get("newtab_t", if new_over { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
        div().w(px(w)).h_full().flex_none().border_r_1().border_color(t.rule).p(px(8.0)).flex().flex_col().gap(px(6.0)).overflow_hidden()
            .child(
                div().id("newtab").h(px(38.0)).px(px(if small { 0.0 } else { 8.0 })).rounded(px(t.r_sm)).bg(with_alpha(t.hover, t.hover.a * new_tint)).flex().items_center().gap(px(10.0)).cursor(CursorStyle::PointingHand)
                    .when(small, |d| d.justify_center())
                    .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some("newtab".into()) } else if b.hov("newtab") { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| b.new_tab(None, cx)))
                    .child(div().w(px(20.0)).flex_none().flex().justify_center().child(icons::icon("plus", 17.0, t.ink2, t.ink2, true, false)))
                    .children((!small).then(|| div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink2).child("New tab"))),
            )
            .child(div().id("tabs").flex_1().min_h_0().overflow_y_scroll().child(col))
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let ctrl = k.modifiers.control;
        let shift = k.modifiers.shift;
        let alt = k.modifiers.alt;
        let key = k.key.as_str();
        // The browser's own keys.
        let id = self.current;
        let mut handled = true;
        match (ctrl, shift, alt, key) {
            (true, false, false, "t") => self.new_tab(None, cx),
            (true, true, false, "t") => {
                if let Some(u) = self.closed.pop() {
                    self.new_tab(Some(u), cx);
                }
            }
            (true, false, false, "w") => self.close_tab(id, cx),
            (true, false, false, "l") | (false, false, true, "d") | (false, false, false, "f6") => self.edit_address(window, cx),
            (true, false, false, "r") | (false, false, false, "f5") => self.engine.send(Cmd::Reload(id)),
            (false, false, true, "left") => self.engine.send(Cmd::Back(id)),
            (false, false, true, "right") => self.engine.send(Cmd::Forward(id)),
            (true, false, false, "tab") | (true, false, false, "pagedown") => self.step(1, cx),
            (true, true, false, "tab") | (true, false, false, "pageup") => self.step(-1, cx),
            (true, false, false, "b") => self.rail_small = !self.rail_small,
            (true, _, false, "=") | (true, _, false, "+") => self.zoom(0.1),
            (true, false, false, "-") => self.zoom(-0.1),
            (true, false, false, "0") => self.zoom(0.0),
            (false, false, false, "escape") if self.editing => {
                self.editing = false;
                window.focus(&self.focus);
            }
            _ => handled = false,
        }
        if handled {
            cx.notify();
            return;
        }
        // Anything else is for the page, when it has the keyboard.
        if self.editing || !self.focus.is_focused(window) {
            return;
        }
        if let Some(keyval) = web::keyval(k) {
            self.engine.send(Cmd::Key { id, down: true, keyval, keycode: 0, mods: mods(&k.modifiers) });
        }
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

    fn zoom(&mut self, by: f64) {
        let id = self.current;
        if let Some(t) = self.cur() {
            t.zoom = if by == 0.0 { 1.0 } else { (t.zoom + by).clamp(0.3, 5.0) };
            let z = t.zoom;
            self.engine.send(Cmd::Zoom(id, z));
        }
    }

    fn edit_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let uri = self.cur().map(|t| t.uri.clone()).unwrap_or_default();
        let text = if web::is_newtab(&uri) { String::new() } else { uri };
        self.address.update(cx, |a, cx| a.set_text(&text, cx));
        self.editing = true;
        window.focus(&self.address.read(cx).focus_handle.clone());
        cx.notify();
    }
}

fn session_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::Path::new(&home).join(".local/share/hyprshell-browser-wpe/session.json")
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let moving = self.springs.step();
        let t = self.theme;
        window.set_window_title("Hyprshell Browser");
        let vp = window.viewport_size();
        let (ww, wh) = (f32::from(vp.width), f32::from(vp.height));
        let scale = window.scale_factor();

        let tab = self.tabs.iter().find(|x| x.id == self.current);
        let (title, uri, loading, progress, can_back, can_fwd, image, link, editable, sent, cid) = match tab {
            Some(x) => (x.title.clone(), x.uri.clone(), x.loading, x.progress, x.back, x.fwd, x.image.clone(), x.link.clone(), x.editable, Some(x.sent.clone()), x.id),
            None => (String::new(), String::new(), false, 0.0, false, false, None, None, false, None, 0),
        };
        let _ = title;
        let engine = self.engine.clone();
        let bounds_cell = self.page_bounds.clone();

        // The address: host in full ink and the rest quieter, until clicked.
        let focused = self.editing;
        let (host, rest) = if web::is_newtab(&uri) { (String::new(), String::new()) } else { web::split_uri(&uri) };
        let secure = uri.starts_with("https://");
        let addr_tint = self.springs.get("addr_t", if focused { 1.0 } else if self.hov("addr") { 0.5 } else { 0.0 }, 140.0, 0.0) as f32;
        let address = div().id("addr").h(px(32.0)).w(px((ww * 0.5).clamp(180.0, 640.0))).flex_shrink().min_w_0().px(px(14.0)).rounded_full().bg(theme::mix(t.hover, t.sel, addr_tint * 0.6)).border_1().border_color(if focused { t.accent } else { gpui::rgba(0) })
            .flex().items_center().gap(px(9.0)).cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
            .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                if *h { b.hovered = Some("addr".into()) } else if b.hov("addr") { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(|b, _e: &ClickEvent, w, cx| b.edit_address(w, cx)))
            .child(icons::icon(if secure { "shield" } else if host.is_empty() { "search" } else { "globe" }, 16.0, if secure { t.accent } else { t.ink3 }, t.accent, !secure, false))
            .child(if focused {
                div().flex_1().min_w_0().child(self.address.clone()).into_any_element()
            } else if host.is_empty() {
                div().flex_1().min_w_0().text_size(px(13.5)).text_color(t.ink3).child("Search or enter an address").into_any_element()
            } else {
                div().flex_1().min_w_0().flex().items_center().overflow_hidden().whitespace_nowrap()
                    .child(div().flex_none().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(host))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().text_size(px(13.5)).text_color(t.ink3).child(rest))
                    .into_any_element()
            });

        let bar = div().id("bar").h(px(BAR)).flex_none().flex().items_center().px(px(14.0)).pr(px(10.0)).gap(px(6.0)).border_b_1().border_color(t.rule)
            .on_mouse_down(MouseButton::Left, cx.listener(|_b, e: &MouseDownEvent, w, _cx| {
                if e.click_count == 2 { w.zoom_window() } else { w.start_window_move() }
            }))
            .child(div().w(px(3.0)).h(px(16.0)).flex_none().rounded(px(2.0)).bg(if window.is_window_active() { t.accent } else { t.ink3 }).mr(px(6.0)))
            .child(self.tool("t_rail", "panelsTopLeft", true, false, !self.rail_small, cx, |b, _w, cx| { b.rail_small = !b.rail_small; cx.notify(); }))
            .child(self.tool("t_back", "chevronLeft", can_back, false, false, cx, move |b, _w, _c| b.engine.send(Cmd::Back(cid))))
            .child(self.tool("t_fwd", "chevronRight", can_fwd, false, false, cx, move |b, _w, _c| b.engine.send(Cmd::Forward(cid))))
            .child(self.tool("t_reload", if loading { "x" } else { "rotateCw" }, true, false, false, cx, move |b, _w, _c| b.engine.send(Cmd::Reload(cid))))
            .child(div().flex_1())
            .child(address)
            .child(div().flex_1())
            .child(self.tool("t_min", "minus", true, false, false, cx, |_b, w, _c| w.minimize_window()))
            .child(self.tool("t_max", "square", true, false, false, cx, |_b, w, _c| w.zoom_window()))
            .child(self.tool("t_close", "x", true, true, false, cx, |_b, _w, c| c.quit()));

        // The page.
        let cursor = if link.is_some() { CursorStyle::PointingHand } else if editable { CursorStyle::IBeam } else { CursorStyle::Arrow };
        let (b1, b2, b3, b4) = (bounds_cell.clone(), bounds_cell.clone(), bounds_cell.clone(), bounds_cell.clone());
        let local = |b: &Bounds<Pixels>, p: gpui::Point<Pixels>| (f64::from(f32::from(p.x - b.origin.x)), f64::from(f32::from(p.y - b.origin.y)));
        let e1 = engine.clone();
        let mut page = div().id("page").flex_1().min_w_0().h_full().relative().overflow_hidden().bg(t.ground).cursor(cursor).track_focus(&self.focus)
            .on_mouse_move(cx.listener(move |b, e: &MouseMoveEvent, _w, _cx| {
                let (x, y) = local(&b1.get(), e.position);
                let mut m = mods(&e.modifiers);
                if e.pressed_button == Some(MouseButton::Left) { m |= Modifiers::POINTER_BUTTON1.bits() }
                b.engine.send(Cmd::Move { id: b.current, x, y, mods: m });
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |b, e: &MouseDownEvent, w, cx| {
                w.focus(&b.focus);
                if b.editing {
                    b.editing = false;
                }
                let (x, y) = local(&b2.get(), e.position);
                b.engine.send(Cmd::Button { id: b.current, down: true, button: 1, x, y, mods: mods(&e.modifiers) | Modifiers::POINTER_BUTTON1.bits(), count: e.click_count as u32 });
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |b, e: &MouseUpEvent, _w, _cx| {
                let (x, y) = local(&b3.get(), e.position);
                b.engine.send(Cmd::Button { id: b.current, down: false, button: 1, x, y, mods: mods(&e.modifiers), count: 0 });
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(move |b, e: &MouseDownEvent, _w, _cx| {
                let (x, y) = local(&b4.get(), e.position);
                b.engine.send(Cmd::Button { id: b.current, down: true, button: 2, x, y, mods: mods(&e.modifiers), count: 1 });
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(|b, e: &MouseUpEvent, _w, _cx| {
                b.engine.send(Cmd::Button { id: b.current, down: false, button: 2, x: 0.0, y: 0.0, mods: mods(&e.modifiers), count: 0 });
            }))
            .on_scroll_wheel(cx.listener(move |b, e: &ScrollWheelEvent, _w, _cx| {
                let o = b.page_bounds.get();
                let (x, y) = local(&o, e.position);
                let d = e.delta.pixel_delta(px(20.0));
                // The page wants what the pointer sees: pixels, up positive.
                b.engine.send(Cmd::Scroll { id: b.current, x, y, dx: f64::from(f32::from(d.x)) / 2.5, dy: f64::from(f32::from(d.y)) / 2.5, mods: mods(&e.modifiers) });
            }));
        if let Some((ri, pw, ph)) = image {
            page = page.child(img(ri).absolute().top_0().left_0().w(px(pw as f32 / scale)).h(px(ph as f32 / scale)));
        }
        // Tell the page how big it is, once the layout has said.
        if let Some(sent) = sent {
            let e2 = engine.clone();
            page = page.child(
                canvas(
                    move |b: Bounds<Pixels>, window: &mut Window, _cx| {
                        bounds_cell.set(b);
                        let s = window.scale_factor();
                        let want = (f32::from(b.size.width).round() as i32, f32::from(b.size.height).round() as i32, (s * 100.0).round() as i32);
                        if want.0 > 0 && want.1 > 0 && sent.get() != want && std::env::var("BROWSER_NORESIZE").is_err() {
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
        let _ = e1;
        let load_line = div().absolute().top_0().left_0().h(px(2.0)).w(px(ww * progress as f32)).bg(t.accent).opacity(if loading && progress < 1.0 { 1.0 } else { 0.0 });
        let page_box = div().flex_1().min_w_0().h_full().relative().child(page).child(load_line);

        if moving {
            window.request_animation_frame();
        }
        let toast = self.toast.clone().map(|m| {
            div().absolute().left_0().w(px(ww)).top(px(wh - 58.0)).flex().justify_center().child(
                div().h(px(34.0)).px(px(14.0)).rounded(px(17.0)).bg(t.dialog).border_1().border_color(t.edge).flex().items_center().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(m),
            )
        });
        let rail = self.rail(cx);
        let root = div()
            .key_context("Browser")
            .on_key_down(cx.listener(|b, e: &KeyDownEvent, w, cx| b.key(e, w, cx)))
            .on_key_up(cx.listener(|b, e: &KeyUpEvent, w, _cx| {
                if b.editing || !b.focus.is_focused(w) {
                    return;
                }
                if let Some(keyval) = web::keyval(&e.keystroke) {
                    b.engine.send(Cmd::Key { id: b.current, down: false, keyval, keycode: 0, mods: mods(&e.keystroke.modifiers) });
                }
            }))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.sheet)
            .text_color(t.ink)
            .font_family("Inter")
            .flex()
            .flex_col()
            .child(bar)
            .child(div().flex_1().min_h_0().flex().child(rail).child(page_box))
            .children(toast);
        if self.springs.any_moving() {
            window.request_animation_frame();
        }
        root
    }
}

fn main() {
    Application::new().with_assets(icons::Assets).run(move |cx: &mut App| {
        input::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_min_size: Some(size(px(300.0), px(360.0))),
                window_decorations: Some(WindowDecorations::Client),
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                app_id: Some("hyprshell-browser-wpe".into()),
                ..Default::default()
            },
            |window, cx| {
                let m = cx.new(|cx| {
                    let mut m = Browser::new(window, cx);
                    m.start(cx);
                    m
                });
                let f = m.read(cx).focus.clone();
                window.focus(&f);
                m
            },
        )
        .expect("a window");
        cx.activate(true);
    });
}
