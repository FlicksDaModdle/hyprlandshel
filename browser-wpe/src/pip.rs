//! Picture-in-picture: a page's video in a small window of its own that stays in front (Hyprland:
//! floated and pinned, in the corner of the screen). The tab's page is the video then, its view the
//! window's size; the tab in the browser says where it went.

use crate::engine::Cmd;
use crate::{quick, with_alpha, Browser};
use gpui::{canvas, div, img, prelude::*, px, size, App, Bounds, ClickEvent, Context, CursorStyle, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, Pixels, WeakEntity, Window, WindowBounds, WindowDecorations, WindowOptions};
use hyprshell_gpui_kit::{icons, springs::Springs, theme::Theme};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const APP_ID: &str = "hyprshell-browser-pip";

pub struct PipView {
    pub browser: WeakEntity<Browser>,
    pub id: u64,
    theme: Theme,
    hover: bool,
    hovered: Option<&'static str>,
    focus: FocusHandle,
    springs: Springs,
    bar: Rc<Cell<Bounds<Pixels>>>,
    /// A layer-shell surface: its distance from the screen's right and bottom edges, and a drag (to
    /// move it, or to size it by its corner) as it began.
    margin: (f32, f32),
    drag: Option<Drag>,
    aspect: f32,
    /// The controls: when the pointer last moved (they go after a while of none, as it plays), a
    /// seek or volume being dragged (where, 0..1), where over the seek line the pointer is.
    moved: Instant,
    hide_pending: bool,
    seeking: Option<f32>,
    seek_sent: Instant,
    vol_drag: bool,
    vol: Rc<Cell<Bounds<Pixels>>>,
    bar_at: Option<f32>,
    /// Shown until the page says otherwise (the volume as it was set, a moment ago).
    vol_set: Option<(f64, Instant)>,
    /// The page's subtitles are raised over the controls while they show.
    lifted: bool,
    /// The video cut out of the page's last picture (which picture, where).
    cut: Option<((usize, (u32, u32, u32, u32)), Arc<gpui::RenderImage>)>,
}

/// Speeds the speed button goes through.
const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// 83 → "1:23"; 3723 → "1:02:03".
fn clock(t: f64) -> String {
    let t = t.max(0.0) as u64;
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[derive(Clone, Copy)]
struct Drag {
    resize: bool,
    /// Where the pointer was in the window, the margins and the size then.
    start: gpui::Point<Pixels>,
    margin: (f32, f32),
    size: (f32, f32),
    /// Hyprland: where the pointer was on the screen (moves are measured from there).
    screen_at: Option<(f64, f64)>,
}

/// Hyprland: the pointer's place on the screen, asked of it directly (its socket: no program started).
fn hypr_cursor() -> Option<(f64, f64)> {
    use std::io::{Read, Write};
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let dir = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let mut s = std::os::unix::net::UnixStream::connect(format!("{dir}/hypr/{sig}/.socket.sock")).ok()?;
    s.write_all(b"cursorpos").ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    let (x, y) = out.trim().split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

const EDGE: f32 = 28.0;
/// Its corners.
const RADIUS: f32 = 14.0;
/// The controls go after this long without the pointer moving, as it plays.
const HIDE_AFTER: Duration = Duration::from_millis(2500);

/// The window, for a tab whose video is `vw`×`vh`.
pub fn open(browser: WeakEntity<Browser>, id: u64, vw: f64, vh: f64, theme: Theme, cx: &mut App) -> Option<(gpui::AnyWindowHandle, WeakEntity<PipView>)> {
    let aspect = if vw > 1.0 && vh > 1.0 { (vw / vh).clamp(0.4, 3.0) } else { 16.0 / 9.0 };
    let (w, h) = if aspect >= 1.0 { (480.0, 480.0 / aspect) } else { (300.0 * aspect, 300.0) };
    let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
    let mut made: Option<WeakEntity<PipView>> = None;
    let mut layer = false;
    let win = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_min_size: Some(size(px(160.0), px(90.0))),
                window_decorations: Some(WindowDecorations::Client),
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                app_id: Some(APP_ID.into()),
                // Over every window, on every workspace, in the bottom right corner: a layer of its own
                // where the compositor has them (Hyprland, Sway…); else a window, placed by place().
                layer_shell: Some(gpui::LayerShellOptions {
                    namespace: APP_ID.into(),
                    layer: gpui::LayerShellLayer::Top,
                    anchor_bottom: true,
                    anchor_right: true,
                    margin: (0, EDGE as i32, EDGE as i32, 0),
                    keyboard: gpui::LayerShellKeyboard::OnDemand,
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("Picture-in-picture");
                let v = cx.new(|cx| PipView { browser: browser.clone(), id, theme, hover: false, hovered: None, focus: cx.focus_handle(), springs: Springs::new(), bar: Rc::new(Cell::new(Bounds::default())), margin: (EDGE, EDGE), drag: None, aspect: aspect as f32, moved: Instant::now(), hide_pending: false, seeking: None, seek_sent: Instant::now(), vol_drag: false, vol: Rc::new(Cell::new(Bounds::default())), bar_at: None, vol_set: None, lifted: false, cut: None });
                layer = window.is_layer_shell();
                window.focus(&v.read(cx).focus.clone());
                let b2 = browser.clone();
                window.on_window_should_close(cx, move |_w, cx| {
                    let _ = b2.update(cx, |b, cx| b.stop_pip(false, false, cx));
                    true
                });
                made = Some(v.downgrade());
                v
            },
        )
        .ok()?;
    if !layer {
        place(w, h, cx);
    }
    Some((win.into(), made?))
}

/// Hyprland: floated, pinned (on every workspace, over the rest) and put in the bottom right corner.
fn place(w: f64, h: f64, cx: &mut App) {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    cx.background_executor()
        .spawn(async move {
            let run = |a: &[&str]| std::process::Command::new("hyprctl").args(a).output().ok().and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok());
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(60));
                let Some(clients) = run(&["-j", "clients"]) else { return };
                let me = std::process::id() as u64;
                let Some(c) = clients.as_array().and_then(|a| a.iter().find(|c| c["class"] == APP_ID && c["pid"].as_u64() == Some(me)).cloned()) else { continue };
                let addr = c["address"].as_str().unwrap_or("").to_string();
                let mon = run(&["-j", "monitors"]).and_then(|m| m.as_array().and_then(|a| a.iter().find(|m| m["focused"] == true).cloned()));
                let (mx, my, mw, mh) = mon.map(|m| {
                    let s = m["scale"].as_f64().unwrap_or(1.0).max(0.1);
                    (m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0), m["width"].as_f64().unwrap_or(1920.0) / s, m["height"].as_f64().unwrap_or(1080.0) / s)
                }).unwrap_or((0.0, 0.0, 1920.0, 1080.0));
                let (x, y) = ((mx + mw - w - 28.0).round(), (my + mh - h - 28.0).round());
                let mut batch = String::new();
                if c["floating"] != true {
                    batch.push_str(&format!("dispatch setfloating address:{addr};"));
                }
                if c["pinned"] != true {
                    batch.push_str(&format!("dispatch pin address:{addr};"));
                }
                batch.push_str(&format!("dispatch resizewindowpixel exact {} {},address:{addr};dispatch movewindowpixel exact {x} {y},address:{addr}", w.round(), h.round()));
                let _ = std::process::Command::new("hyprctl").args(["--batch", &batch]).output();
                return;
            }
        })
        .detach();
}

impl PipView {
    fn begin_drag(&mut self, resize: bool, at: gpui::Point<Pixels>, w: &Window) {
        let vp = w.viewport_size();
        self.drag = Some(Drag { resize, start: at, margin: self.margin, size: (f32::from(vp.width), f32::from(vp.height)), screen_at: hypr_cursor() });
    }

    /// The pointer moved during a drag. Moving: the margins follow it (the window moves under the
    /// pointer, so where it is in the window stays where it was grabbed). Sizing by the bottom right
    /// corner: the size follows it, keeping the video's shape, and the margins shrink as much, so the
    /// top left corner stays put.
    fn drag_to(&mut self, at: gpui::Point<Pixels>, pressed: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.drag else { return };
        if !pressed {
            self.drag = None;
            cx.notify();
            return;
        }
        let screen = w.display(cx).or_else(|| cx.primary_display()).map(|s| s.bounds().size).map(|s| (f32::from(s.width), f32::from(s.height))).unwrap_or((4000.0, 3000.0));
        // How far the pointer has gone since the press: on Hyprland, on the screen itself; elsewhere
        // (wlroots compositors such as Sway), the pointer is told relative to where the window was
        // when the press began, so its place in the window says it.
        let (dx, dy) = match (d.screen_at, d.screen_at.and(hypr_cursor())) {
            (Some(a), Some(b)) if !d.resize => ((b.0 - a.0) as f32, (b.1 - a.1) as f32),
            _ => (f32::from(at.x - d.start.x), f32::from(at.y - d.start.y)),
        };
        if d.resize {
            let nw = (d.size.0 + dx.max(dy * self.aspect)).clamp(200.0, (screen.0 * 0.8).max(200.0));
            let nh = nw / self.aspect;
            let (gw, gh) = (nw - d.size.0, nh - d.size.1);
            self.margin = ((d.margin.0 - gw).max(0.0), (d.margin.1 - gh).max(0.0));
            w.resize(size(px(nw), px(nh)));
        } else {
            let (ww, wh) = d.size;
            self.margin = ((d.margin.0 - dx).clamp(0.0, (screen.0 - ww).max(0.0)), (d.margin.1 - dy).clamp(0.0, (screen.1 - wh).max(0.0)));
        }
        w.set_layer_margin((0, self.margin.0.round() as i32, self.margin.1.round() as i32, 0));
    }

    /// The part `r` (x, y, w, h in its pixels) of the page's picture, as a picture of its own; kept
    /// while the same frame shows.
    fn cut(&mut self, ri: &Arc<gpui::RenderImage>, iw: u32, ih: u32, r: (u32, u32, u32, u32)) -> Option<Arc<gpui::RenderImage>> {
        let key = (Arc::as_ptr(ri) as usize, r);
        if let Some((k, c)) = &self.cut {
            if *k == key {
                return Some(c.clone());
            }
        }
        let sz = ri.size(0);
        let (fw, fh) = (sz.width.0.max(0) as u32, sz.height.0.max(0) as u32);
        let _ = (iw, ih);
        let (x, y) = (r.0.min(fw.saturating_sub(1)), r.1.min(fh.saturating_sub(1)));
        let (w, h) = (r.2.min(fw - x).max(1), r.3.min(fh - y).max(1));
        // The whole picture is the video already: as it is.
        let out = if x == 0 && y == 0 && w == fw && h == fh {
            ri.clone()
        } else {
            let bytes = ri.as_bytes(0)?;
            let stride = fw as usize * 4;
            let mut buf = Vec::with_capacity(w as usize * h as usize * 4);
            for row in y..y + h {
                let start = row as usize * stride + x as usize * 4;
                buf.extend_from_slice(bytes.get(start..start + w as usize * 4)?);
            }
            let frame = image::Frame::new(image::RgbaImage::from_raw(w, h, buf)?);
            Arc::new(gpui::RenderImage::new(smallvec::smallvec![frame]))
        };
        self.cut = Some((key, out.clone()));
        Some(out)
    }

    fn act(&self, action: &str, value: f64, cx: &mut Context<Self>) {
        let (id, a) = (self.id, action.to_string());
        let _ = self.browser.update(cx, |b, _cx| b.engine.send(Cmd::MediaAct { id, action: a, value }));
    }

    /// The pointer moved: the controls show, and go again a while after it stops.
    fn touched(&mut self, cx: &mut Context<Self>) {
        self.moved = Instant::now();
        if !self.hover {
            self.hover = true;
        }
        cx.notify();
        if !self.hide_pending {
            self.hide_pending = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    let done = this.update(cx, |v, cx| {
                        if v.moved.elapsed() > HIDE_AFTER {
                            v.hide_pending = false;
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    });
                    if done.unwrap_or(true) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    fn frac_in(b: Bounds<Pixels>, x: Pixels) -> f32 {
        (f32::from(x - b.origin.x) / f32::from(b.size.width).max(1.0)).clamp(0.0, 1.0)
    }

    /// Seeking by the line: to where the pointer is (sent now and then while dragged, and at the end).
    fn seek_drag(&mut self, x: Pixels, end: bool, dur: f64, cx: &mut Context<Self>) {
        let f = Self::frac_in(self.bar.get(), x);
        self.seeking = Some(f);
        if end || self.seek_sent.elapsed() > Duration::from_millis(150) {
            self.seek_sent = Instant::now();
            self.act("seekto", f as f64 * dur, cx);
        }
        if end {
            self.seeking = None;
        }
        cx.notify();
    }

    fn set_volume(&mut self, v: f64, cx: &mut Context<Self>) {
        let v = v.clamp(0.0, 1.0);
        self.vol_set = Some((v, Instant::now()));
        self.act("volume", v, cx);
        cx.notify();
    }

    fn volume_now(&self, reported: f64) -> f64 {
        match self.vol_set {
            Some((v, at)) if at.elapsed() < Duration::from_millis(900) => v,
            _ => reported,
        }
    }

    /// A small labelled pill (speed, subtitles): glass, the accent when `on` or under the pointer.
    fn chip(&mut self, key: &'static str, label: &str, on: bool, cx: &mut Context<Self>, run: impl Fn(&mut PipView, &mut Window, &mut Context<PipView>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let over = self.hovered == Some(key);
        let (bg, ink) = if on { (t.accent, t.on_accent) } else if over { (with_alpha(t.accent, 0.32), WHITE) } else { (gpui::rgba(0xffffff1c), WHITE) };
        div().id(key).h(px(22.0)).min_w(px(32.0)).px(px(8.0)).rounded(px(11.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
            .bg(bg)
            .text_size(px(11.0)).font_weight(gpui::FontWeight::BOLD).text_color(ink)
            .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| cx.stop_propagation())
            .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                if *h { v.hovered = Some(key) } else if v.hovered == Some(key) { v.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |v, _e: &ClickEvent, w, cx| run(v, w, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    /// A round button: `Look::Glass` (frosted, over the picture), `Bare` (just the icon until the
    /// pointer is on it) or `Accent` (filled with it, glowing: play and pause).
    fn button(&mut self, key: &'static str, icon: &'static str, size: f32, look: Look, cx: &mut Context<Self>, run: impl Fn(&mut PipView, &mut Window, &mut Context<PipView>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let over = self.hovered == Some(key);
        let lift = self.springs.get(&format!("b:{key}"), if over { 1.0 } else { 0.0 }, 150.0, 0.0) as f32;
        let d = match look { Look::Accent => size + 24.0, _ => size + 15.0 };
        let (bg, ink) = match look {
            Look::Accent => (mix(t.accent, gpui::rgb(0xffffff).into(), 0.14 * lift), t.on_accent),
            Look::Glass => (mix(gpui::rgba(0x1010_1270), with_alpha(t.accent, 0.92), lift), WHITE),
            Look::Bare => (gpui::rgba(((0x30 as f32 * lift) as u32).min(0xff) | 0xffffff00), WHITE),
        };
        let mut b = div().id(key).size(px(d)).rounded(px(d / 2.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand).bg(bg)
            .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| cx.stop_propagation())
            .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                if *h { v.hovered = Some(key) } else if v.hovered == Some(key) { v.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |v, _e: &ClickEvent, w, cx| run(v, w, cx)))
            .child(icons::icon(icon, size, ink, ink, false, false));
        match look {
            Look::Accent => b = b.shadow(vec![glow(t.accent, 0.45 + 0.25 * lift, 18.0)]),
            Look::Glass => b = b.border_1().border_color(gpui::rgba(0xffffff1a)),
            Look::Bare => {}
        }
        b.into_any_element()
    }
}

#[derive(Clone, Copy)]
enum Look {
    Glass,
    Bare,
    Accent,
}

const WHITE: gpui::Rgba = gpui::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

fn mix(a: gpui::Rgba, b: gpui::Rgba, k: f32) -> gpui::Rgba {
    let k = k.clamp(0.0, 1.0);
    gpui::Rgba { r: a.r + (b.r - a.r) * k, g: a.g + (b.g - a.g) * k, b: a.b + (b.b - a.b) * k, a: a.a + (b.a - a.a) * k }
}

/// A soft light of `c` around a thing.
fn glow(c: gpui::Rgba, alpha: f32, blur: f32) -> gpui::BoxShadow {
    gpui::BoxShadow { color: with_alpha(c, alpha).into(), offset: gpui::point(px(0.0), px(0.0)), blur_radius: px(blur), spread_radius: px(0.0) }
}

impl Render for PipView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.springs.step();

        let id = self.id;
        let Some(browser) = self.browser.upgrade() else {
            return div().size_full().bg(gpui::rgb(0x000000)).into_any_element();
        };
        let b = browser.read(cx);
        let image = b.tabs.iter().find(|t| t.id == id).and_then(|t| t.image.clone());
        let at = b.pip_at;
        let now = b.media.get(&id).cloned();
        let t = self.theme;
        let playing = now.as_ref().is_some_and(|n| n.playing);
        let (pos, dur) = now.as_ref().map(|n| (n.position_now(), n.duration)).unwrap_or((0.0, 0.0));
        let (volume, muted, rate, buffered, subs, prev, next, title) = now.as_ref().map(|n| (n.volume, n.muted, n.rate, n.buffered, n.subs, n.prev, n.next, n.title.clone())).unwrap_or((1.0, false, 1.0, 0.0, false, false, false, String::new()));
        let volume = self.volume_now(volume);
        let busy = self.seeking.is_some() || self.vol_drag || self.drag.is_some();
        // The pointer gone from the window (said by the window: the elements may not hear it leave).
        if self.hover && !busy && !window.is_window_hovered() {
            self.hover = false;
            self.hovered = None;
            self.bar_at = None;
        }
        let want = std::env::var_os("PIP_SHOW").is_some() || !playing || busy || (self.hover && (self.moved.elapsed() < HIDE_AFTER || self.hovered.is_some()));
        let show = self.springs.get("show", if want { 1.0 } else { 0.0 }, 160.0, 0.0) as f32;
        if want != self.lifted {
            self.lifted = want;
            // The controls take about 80 px of the bottom.
            let wh = f32::from(window.viewport_size().height).max(1.0);
            self.act("subslift", if want { (60.0 / wh).min(0.4) as f64 } else { 0.0 }, cx);
        }
        let vp = window.viewport_size();
        let (ww, wh) = (f32::from(vp.width), f32::from(vp.height));
        let mut root = div().id("pip").size_full().relative().bg(gpui::rgb(0x000000)).overflow_hidden().rounded(px(RADIUS)).track_focus(&self.focus)
            .when(!want && playing, |e| e.cursor(CursorStyle::None))
            .on_hover(cx.listener(|v, h: &bool, _w, cx| { v.hover = *h; if *h { v.touched(cx) } else { cx.notify() } }))
            .on_mouse_move(cx.listener(|v, _e: &gpui::MouseMoveEvent, _w, cx| v.touched(cx)))
            // The wheel: louder, quieter.
            .on_scroll_wheel(cx.listener(move |v, e: &gpui::ScrollWheelEvent, _w, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(16.0)).y);
                if dy.abs() < 0.5 {
                    return;
                }
                let now = v.browser.upgrade().and_then(|b| b.read(cx).media.get(&v.id).map(|n| n.volume)).unwrap_or(1.0);
                let cur = v.volume_now(now);
                v.set_volume(cur + if dy > 0.0 { 0.05 } else { -0.05 }, cx);
                v.touched(cx);
            }))
            // Dragged anywhere: the window moves.
            .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, w, cx| {
                if e.click_count == 2 {
                    let _ = v.browser.update(cx, |b, cx| b.stop_pip(true, true, cx));
                    w.remove_window();
                    return;
                }
                if e.click_count != 1 {
                    return;
                }
                if w.is_layer_shell() {
                    v.begin_drag(false, e.position, w);
                    cx.notify();
                } else {
                    w.start_window_move()
                }
            }))
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| match e.keystroke.key.as_str() {
                "space" | "k" => v.act("toggle", 0.0, cx),
                "left" => v.act("seekby", -5.0, cx),
                "right" => v.act("seekby", 5.0, cx),
                "j" => v.act("seekby", -10.0, cx),
                "l" => v.act("seekby", 10.0, cx),
                "up" => v.set_volume(volume + 0.05, cx),
                "down" => v.set_volume(volume - 0.05, cx),
                "m" => v.act("mute", 0.0, cx),
                "c" => v.act("subs", 0.0, cx),
                "<" | "," => v.act("rate", SPEEDS.iter().rev().find(|s| **s < rate - 0.01).copied().unwrap_or(SPEEDS[0]), cx),
                ">" | "." => v.act("rate", SPEEDS.iter().find(|s| **s > rate + 0.01).copied().unwrap_or(SPEEDS[SPEEDS.len() - 1]), cx),
                "escape" => {
                    let _ = v.browser.update(cx, |b, cx| b.stop_pip(false, true, cx));
                    w.remove_window();
                }
                _ => {}
            }));
        // The video's part of the page, as big as the window lets it be (its shape kept).
        if let Some((ri, iw, ih)) = image {
            let (x, y, w, h) = (at.x as f32, at.y as f32, at.w as f32, at.h as f32);
            if w > 1.0 && h > 1.0 {
                let k = (ww / w).min(wh / h);
                let (bw, bh) = (w * k, h * k);
                // Just the video, cut out of the page's picture, so it can be drawn with round corners
                // (an element clips only to a square box): round where it meets the window's corners.
                let d = at.dpr as f32;
                let r = ((x * d).round().max(0.0) as u32, (y * d).round().max(0.0) as u32, (w * d).round() as u32, (h * d).round() as u32);
                let round = if bw >= ww - 1.5 && bh >= wh - 1.5 { RADIUS } else { 0.0 };
                if let Some(cut) = self.cut(&ri, iw, ih, r) {
                    root = root.child(img(cut).absolute().left(px((ww - bw) / 2.0)).top(px((wh - bh) / 2.0)).w(px(bw)).h(px(bh)).rounded(px(round)).object_fit(ObjectFit::Fill));
                }
            }
        }
        if show > 0.01 {
            let small = ww < 320.0 || wh < 180.0;
            let tiny = ww < 230.0 || wh < 130.0;
            let back = self.button("pip_back", "cornerDownLeft", 13.0, Look::Glass, cx, |v, w, cx| {
                let _ = v.browser.update(cx, |b, cx| b.stop_pip(true, true, cx));
                w.remove_window();
            });
            let close = self.button("pip_close", "x", 13.0, Look::Glass, cx, |v, w, cx| {
                let _ = v.browser.update(cx, |b, cx| b.stop_pip(false, true, cx));
                w.remove_window();
            });
            let big = if small { 18.0 } else { 24.0 };
            let play = self.button("pip_play", if playing { "pause" } else { "play" }, big, Look::Accent, cx, |v, _w, cx| v.act("toggle", 0.0, cx));
            let rise = (1.0 - show) * 8.0;
            let mut middle = div().absolute().size_full().flex().items_center().justify_center().gap(px(if small { 8.0 } else { 18.0 }))
                .pb(px(if tiny { 0.0 } else { 18.0 }));
            if !tiny {
                if prev && !small {
                    middle = middle.child(self.button("pip_prev", "prev", 14.0, Look::Bare, cx, |v, _w, cx| v.act("prev", 0.0, cx)));
                }
                middle = middle.child(self.button("pip_rew", "skipBack", 16.0, Look::Bare, cx, |v, _w, cx| v.act("seekby", -10.0, cx)));
            }
            middle = middle.child(play);
            if !tiny {
                middle = middle.child(self.button("pip_fwd", "skipForward", 16.0, Look::Bare, cx, |v, _w, cx| v.act("seekby", 10.0, cx)));
                if next && !small {
                    middle = middle.child(self.button("pip_next", "next", 14.0, Look::Bare, cx, |v, _w, cx| v.act("next", 0.0, cx)));
                }
            }
            let mut overlay = div().absolute().size_full().opacity(quick(show))
                // Shades at the top and bottom, so the controls read over any picture.
                .child(div().absolute().top_0().left_0().right_0().h(px(72.0)).bg(gpui::linear_gradient(180.0, gpui::linear_color_stop(gpui::rgba(0x0000_0090), 0.0), gpui::linear_color_stop(gpui::rgba(0x0000_0000), 1.0))))
                .child(div().absolute().bottom_0().left_0().right_0().h(px(if tiny { 56.0 } else { 120.0 })).bg(gpui::linear_gradient(0.0, gpui::linear_color_stop(gpui::rgba(0x0000_00a8), 0.0), gpui::linear_color_stop(gpui::rgba(0x0000_0000), 1.0))))
                .child(div().absolute().top(px(10.0 - rise)).left(px(10.0)).right(px(10.0)).flex().items_center().gap(px(9.0))
                    .child(back)
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(WHITE).child(if small { String::new() } else { title }))
                    .child(close))
                .child(middle);
            // Where it is: the line (what is loaded, what has played, a knob), the time under the
            // pointer over it; pressed and dragged, it seeks.
            let mut seek: Option<gpui::AnyElement> = None;
            if dur > 0.0 {
                let played = self.seeking.unwrap_or((pos / dur).clamp(0.0, 1.0) as f32);
                let loaded = (buffered / dur).clamp(0.0, 1.0) as f32;
                let bar_cell = self.bar.clone();
                let active = self.hovered == Some("pip_bar") || self.seeking.is_some();
                let grow = self.springs.get("seekgrow", if active { 1.0 } else { 0.0 }, 140.0, 0.0) as f32;
                let th = 3.0 + 2.0 * grow;
                let bw = f32::from(self.bar.get().size.width).max(1.0);
                let mut bar = div().id("pip_bar").relative().flex_1().min_w(px(40.0)).h(px(18.0)).flex().items_center().cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(|v, h: &bool, _w, cx| { if *h { v.hovered = Some("pip_bar") } else { if v.hovered == Some("pip_bar") { v.hovered = None } v.bar_at = None } cx.notify(); }))
                    .on_mouse_move(cx.listener(|v, e: &gpui::MouseMoveEvent, _w, cx| { v.bar_at = Some(Self::frac_in(v.bar.get(), e.position.x)); cx.notify(); }))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation();
                        v.seek_drag(e.position.x, false, dur, cx);
                    }))
                    .child(canvas(move |bd, _w, _c| bar_cell.set(bd), |_, _, _, _| {}).absolute().size_full())
                    .child(div().relative().w_full().h(px(th)).rounded(px(3.0)).bg(gpui::rgba(0xffffff26))
                        .child(div().absolute().left_0().top_0().h_full().w(gpui::relative(loaded)).rounded(px(3.0)).bg(gpui::rgba(0xffffff33)))
                        .child(div().absolute().left_0().top_0().h_full().w(gpui::relative(played)).rounded(px(3.0)).bg(t.accent).shadow(vec![glow(t.accent, 0.55, 8.0)])));
                // The knob: small, larger with a white ring while the line is in use.
                let k = 8.0 + 5.0 * grow;
                bar = bar.child(div().absolute().top(px(9.0 - k / 2.0)).left(px(played * bw - k / 2.0)).size(px(k)).rounded(px(k / 2.0)).bg(t.accent)
                    .border(px(2.0 * grow)).border_color(WHITE).shadow(vec![glow(t.accent, 0.6, 10.0)]));
                if let Some(f) = self.seeking.or(self.bar_at) {
                    let label = clock(f as f64 * dur);
                    let lw = 7.5 * label.len() as f32 + 16.0;
                    bar = bar.child(div().absolute().bottom(px(22.0)).left(px(f * bw - lw / 2.0)).w(px(lw)).py(px(3.0)).rounded(px(7.0)).bg(t.accent).flex().justify_center()
                        .shadow(vec![glow(t.accent, 0.5, 12.0)])
                        .text_size(px(11.0)).font_weight(gpui::FontWeight::BOLD).text_color(t.on_accent).child(label));
                }
                seek = Some(bar.into_any_element());
            }
            if tiny {
                // Only the line, along the bottom.
                if let Some(bar) = seek {
                    overlay = overlay.child(div().absolute().left(px(10.0)).right(px(10.0)).bottom(px(4.0 - rise)).flex().child(bar));
                }
            } else {
                // The bar along the bottom: a frosted capsule with the time, the line, and on the
                // right subtitles, speed and volume.
                let shown = self.seeking.map(|f| f as f64 * dur).unwrap_or(pos);
                let mut cap = div().absolute().left(px(10.0)).right(px(10.0)).bottom(px(10.0 - rise)).h(px(38.0)).rounded(px(19.0))
                    .bg(gpui::rgba(0x0e0e_1099)).border_1().border_color(gpui::rgba(0xffffff17)).shadow(vec![gpui::BoxShadow { color: gpui::hsla(0.0, 0.0, 0.0, 0.35), offset: gpui::point(px(0.0), px(4.0)), blur_radius: px(16.0), spread_radius: px(0.0) }])
                    .pl(px(14.0)).pr(px(5.0)).flex().items_center().gap(px(10.0))
                    .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| cx.stop_propagation());
                let time = |s: String| div().flex_none().text_size(px(11.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(WHITE).child(s);
                match seek {
                    Some(bar) => {
                        cap = cap.child(time(clock(shown))).child(bar);
                        if !small {
                            cap = cap.child(div().flex_none().text_size(px(11.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(gpui::rgba(0xffffffa0)).child(clock(dur)));
                        }
                    }
                    None => {
                        let live = playing && dur <= 0.0;
                        cap = cap.child(div().flex().items_center().gap(px(6.0))
                            .when(live, |e| e.child(div().size(px(7.0)).rounded(px(4.0)).bg(t.accent).shadow(vec![glow(t.accent, 0.8, 8.0)])))
                            .child(time(if live { "Live".into() } else { clock(pos) })))
                            .child(div().flex_1());
                    }
                }
                if subs && !small {
                    cap = cap.child(self.chip("pip_subs", "CC", false, cx, |v, _w, cx| v.act("subs", 0.0, cx)));
                }
                if !small {
                    let speed = if (rate - rate.round()).abs() < 0.01 { format!("{}×", rate.round() as i64) } else { format!("{rate}×") };
                    let fast = (rate - 1.0).abs() > 0.01;
                    cap = cap.child(self.chip("pip_rate", &speed, fast, cx, move |v, _w, cx| {
                        let to = SPEEDS.iter().find(|s| **s > rate + 0.01).copied().unwrap_or(SPEEDS[0]);
                        v.act("rate", to, cx);
                    }));
                }
                let vol_icon = if muted || volume < 0.01 { "volumeX" } else if volume < 0.5 { "volumeLow" } else { "volume" };
                let mut vol = div().flex_none().flex().items_center().gap(px(2.0)).child(self.button("pip_mute", vol_icon, 13.0, Look::Bare, cx, |v, _w, cx| v.act("mute", 0.0, cx)));
                if !small {
                    let vc = self.vol.clone();
                    let level = if muted { 0.0 } else { volume as f32 };
                    vol = vol.child(
                        div().id("pip_vol").w(px(56.0)).h(px(18.0)).mr(px(9.0)).relative().flex().items_center().cursor(CursorStyle::PointingHand)
                            .on_hover(cx.listener(|v, h: &bool, _w, cx| { if *h { v.hovered = Some("pip_vol") } else if v.hovered == Some("pip_vol") { v.hovered = None } cx.notify(); }))
                            .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                v.vol_drag = true;
                                let f = Self::frac_in(v.vol.get(), e.position.x);
                                v.set_volume(f as f64, cx);
                            }))
                            .child(canvas(move |bd, _w, _c| vc.set(bd), |_, _, _, _| {}).absolute().size_full())
                            .child(div().relative().w_full().h(px(3.0)).rounded(px(2.0)).bg(gpui::rgba(0xffffff30))
                                .child(div().absolute().left_0().top_0().h_full().w(gpui::relative(level)).rounded(px(2.0)).bg(t.accent)))
                            .child(div().absolute().top(px(4.5)).left(px(level * 56.0 - 4.5)).size(px(9.0)).rounded(px(4.5)).bg(WHITE)),
                    );
                }
                cap = cap.child(vol);
                overlay = overlay.child(cap);
            }
            // The corner to make it bigger or smaller by.
            overlay = overlay.child(
                div().id("pip_grip").absolute().right_0().bottom_0().size(px(14.0)).cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        if w.is_layer_shell() {
                            v.begin_drag(true, e.position, w);
                            cx.notify();
                        } else {
                            w.start_window_resize(gpui::ResizeEdge::BottomRight);
                        }
                    })),
            );
            root = root.child(overlay);
        }
        // A thin ring of the accent round it, brighter while the controls show.
        root = root.child(div().absolute().size_full().rounded(px(RADIUS)).border_1().border_color(with_alpha(t.accent, 0.22 + 0.38 * show)));
        // Seeking or setting the volume by dragging: followed outside the line too, until let go.
        if self.seeking.is_some() || self.vol_drag {
            let me = cx.entity().downgrade();
            root = root.child(canvas(|_, _, _| {}, move |_, _, window, _cx| {
                let m = me.clone();
                window.on_mouse_event(move |e: &gpui::MouseMoveEvent, _phase, _window, cx| {
                    let _ = m.update(cx, |v, cx| {
                        if v.vol_drag {
                            let f = Self::frac_in(v.vol.get(), e.position.x);
                            v.set_volume(f as f64, cx);
                        } else {
                            v.seek_drag(e.position.x, false, dur, cx);
                        }
                    });
                });
                let m = me.clone();
                window.on_mouse_event(move |e: &gpui::MouseUpEvent, _phase, _window, cx| {
                    let _ = m.update(cx, |v, cx| {
                        if v.vol_drag {
                            v.vol_drag = false;
                            cx.notify();
                        } else if v.seeking.is_some() {
                            v.seek_drag(e.position.x, true, dur, cx);
                        }
                    });
                });
            }).absolute().size_full());
        }
        if self.springs.any_moving() {
            window.request_animation_frame();
        }
        // A drag: the pointer followed wherever it goes (outside the window too), until let go.
        if self.drag.is_some() {
            let me = cx.entity().downgrade();
            root = root.child(canvas(|_, _, _| {}, move |_, _, window, _cx| {
                let m = me.clone();
                window.on_mouse_event(move |e: &gpui::MouseMoveEvent, _phase, window, cx| {
                    let _ = m.update(cx, |v, cx| v.drag_to(e.position, e.pressed_button == Some(MouseButton::Left), window, cx));
                });
                let m = me.clone();
                window.on_mouse_event(move |_e: &gpui::MouseUpEvent, _phase, _window, cx| {
                    let _ = m.update(cx, |v, cx| { v.drag = None; cx.notify(); });
                });
            }).absolute().size_full());
        }
        root.into_any_element()
    }
}
