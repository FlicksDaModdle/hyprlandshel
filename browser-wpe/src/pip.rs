//! Picture-in-picture: a page's video in a small window of its own that stays in front (Hyprland:
//! floated and pinned, in the corner of the screen). The tab's page is the video then, its view the
//! window's size; the tab in the browser says where it went.

use crate::engine::Cmd;
use crate::{quick, with_alpha, Browser};
use gpui::{canvas, div, img, prelude::*, px, size, App, Bounds, ClickEvent, Context, CursorStyle, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit, Pixels, WeakEntity, Window, WindowBounds, WindowDecorations, WindowOptions};
use hyprshell_gpui_kit::{icons, springs::Springs, theme::Theme};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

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
                let v = cx.new(|cx| PipView { browser: browser.clone(), id, theme, hover: false, hovered: None, focus: cx.focus_handle(), springs: Springs::new(), bar: Rc::new(Cell::new(Bounds::default())), margin: (EDGE, EDGE), drag: None, aspect: aspect as f32 });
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

    fn act(&self, action: &str, value: f64, cx: &mut Context<Self>) {
        let (id, a) = (self.id, action.to_string());
        let _ = self.browser.update(cx, |b, _cx| b.engine.send(Cmd::MediaAct { id, action: a, value }));
    }

    fn button(&mut self, key: &'static str, icon: &'static str, size: f32, cx: &mut Context<Self>, run: impl Fn(&mut PipView, &mut Window, &mut Context<PipView>) + 'static) -> gpui::AnyElement {
        let over = self.hovered == Some(key);
        let d = size + 16.0;
        div().id(key).size(px(d)).rounded(px(d / 2.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
            .bg(if over { gpui::rgba(0xffffff38) } else { gpui::rgba(0x0000_0066) })
            .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| cx.stop_propagation())
            .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                if *h { v.hovered = Some(key) } else if v.hovered == Some(key) { v.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |v, _e: &ClickEvent, w, cx| run(v, w, cx)))
            .child(icons::icon(icon, size, gpui::rgb(0xffffff).into(), gpui::rgb(0xffffff).into(), false, false))
            .into_any_element()
    }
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
        let show = self.springs.get("show", if self.hover || !playing { 1.0 } else { 0.0 }, 160.0, 0.0) as f32;
        let vp = window.viewport_size();
        let (ww, wh) = (f32::from(vp.width), f32::from(vp.height));
        let mut root = div().id("pip").size_full().relative().bg(gpui::rgb(0x000000)).overflow_hidden().rounded(px(10.0)).track_focus(&self.focus)
            .on_hover(cx.listener(|v, h: &bool, _w, cx| { v.hover = *h; cx.notify(); }))
            .on_mouse_move(cx.listener(|v, _e: &gpui::MouseMoveEvent, _w, cx| { if !v.hover { v.hover = true; cx.notify(); } }))
            // Dragged anywhere: the window moves.
            .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, w, cx| {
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
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| match e.keystroke.key.as_str() {
                "space" | "k" => v.act("toggle", 0.0, cx),
                "left" | "j" => v.act("seekby", -10.0, cx),
                "right" | "l" => v.act("seekby", 10.0, cx),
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
                let (pw, ph) = (iw as f32 / at.dpr as f32 * k, ih as f32 / at.dpr as f32 * k);
                root = root.child(
                    div().absolute().left(px((ww - bw) / 2.0)).top(px((wh - bh) / 2.0)).w(px(bw)).h(px(bh)).overflow_hidden()
                        .child(img(ri).absolute().left(px(-x * k)).top(px(-y * k)).w(px(pw)).h(px(ph)).object_fit(ObjectFit::Fill)),
                );
            }
        }
        if show > 0.01 {
            let back = self.button("pip_back", "cornerDownLeft", 15.0, cx, |v, w, cx| {
                let _ = v.browser.update(cx, |b, cx| b.stop_pip(true, true, cx));
                w.remove_window();
            });
            let close = self.button("pip_close", "x", 15.0, cx, |v, w, cx| {
                let _ = v.browser.update(cx, |b, cx| b.stop_pip(false, true, cx));
                w.remove_window();
            });
            let small = ww < 260.0 || wh < 150.0;
            let rew = self.button("pip_rew", "skipBack", 16.0, cx, |v, _w, cx| v.act("seekby", -10.0, cx));
            let play = self.button("pip_play", if playing { "pause" } else { "play" }, if small { 18.0 } else { 24.0 }, cx, |v, _w, cx| v.act("toggle", 0.0, cx));
            let fwd = self.button("pip_fwd", "skipForward", 16.0, cx, |v, _w, cx| v.act("seekby", 10.0, cx));
            let frac = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) as f32 } else { 0.0 };
            let bar_cell = self.bar.clone();
            let over_bar = self.hovered == Some("pip_bar");
            let mut overlay = div().absolute().size_full().opacity(quick(show))
                // A shade at the top and bottom, so the buttons read over any picture.
                .child(div().absolute().top_0().left_0().right_0().h(px(56.0)).bg(gpui::linear_gradient(180.0, gpui::linear_color_stop(gpui::rgba(0x0000_0099), 0.0), gpui::linear_color_stop(gpui::rgba(0x0000_0000), 1.0))))
                .child(div().absolute().bottom_0().left_0().right_0().h(px(64.0)).bg(gpui::linear_gradient(0.0, gpui::linear_color_stop(gpui::rgba(0x0000_0099), 0.0), gpui::linear_color_stop(gpui::rgba(0x0000_0000), 1.0))))
                .child(div().absolute().top(px(8.0)).left(px(8.0)).child(back))
                .child(div().absolute().top(px(8.0)).right(px(8.0)).child(close))
                .child(div().absolute().size_full().flex().items_center().justify_center().gap(px(if small { 8.0 } else { 18.0 })).children((!small).then_some(rew)).child(play).children((!small).then_some(fwd)));
            // Where it is: a line along the bottom, a click there to go.
            if dur > 0.0 {
                overlay = overlay.child(
                    div().id("pip_bar").absolute().left(px(14.0)).right(px(14.0)).bottom(px(10.0)).h(px(14.0)).flex().items_center().cursor(CursorStyle::PointingHand)
                        .on_hover(cx.listener(|v, h: &bool, _w, cx| { if *h { v.hovered = Some("pip_bar") } else if v.hovered == Some("pip_bar") { v.hovered = None } cx.notify(); }))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, _w, cx| {
                            cx.stop_propagation();
                            let b = v.bar.get();
                            let w = f32::from(b.size.width).max(1.0);
                            let f = (f32::from(e.position.x - b.origin.x) / w).clamp(0.0, 1.0) as f64;
                            v.act("seekto", f * dur, cx);
                        }))
                        .child(canvas(move |bd, _w, _c| bar_cell.set(bd), |_, _, _, _| {}).absolute().size_full())
                        .child(div().w_full().h(px(if over_bar { 5.0 } else { 3.0 })).rounded(px(3.0)).bg(gpui::rgba(0xffffff40))
                            .child(div().h_full().w(gpui::relative(frac)).rounded(px(3.0)).bg(t.accent))),
                );
            }
            // The corner to make it bigger or smaller by.
            overlay = overlay.child(
                div().id("pip_grip").absolute().right_0().bottom_0().size(px(18.0)).cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        if w.is_layer_shell() {
                            v.begin_drag(true, e.position, w);
                            cx.notify();
                        } else {
                            w.start_window_resize(gpui::ResizeEdge::BottomRight);
                        }
                    }))
                    .child(div().absolute().right(px(4.0)).bottom(px(4.0)).size(px(7.0)).border_r_2().border_b_2().border_color(with_alpha(gpui::rgb(0xffffff).into(), 0.7))),
            );
            root = root.child(overlay);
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
