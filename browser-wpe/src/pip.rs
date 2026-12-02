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
}

/// The window, for a tab whose video is `vw`×`vh`.
pub fn open(browser: WeakEntity<Browser>, id: u64, vw: f64, vh: f64, theme: Theme, cx: &mut App) -> Option<(gpui::AnyWindowHandle, WeakEntity<PipView>)> {
    let aspect = if vw > 1.0 && vh > 1.0 { (vw / vh).clamp(0.4, 3.0) } else { 16.0 / 9.0 };
    let (w, h) = if aspect >= 1.0 { (480.0, 480.0 / aspect) } else { (300.0 * aspect, 300.0) };
    let bounds = Bounds::centered(None, size(px(w as f32), px(h as f32)), cx);
    let mut made: Option<WeakEntity<PipView>> = None;
    let win = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_min_size: Some(size(px(160.0), px(90.0))),
                window_decorations: Some(WindowDecorations::Client),
                app_id: Some(APP_ID.into()),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("Picture-in-picture");
                let v = cx.new(|cx| PipView { browser: browser.clone(), id, theme, hover: false, hovered: None, focus: cx.focus_handle(), springs: Springs::new(), bar: Rc::new(Cell::new(Bounds::default())) });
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
    place(w, h, cx);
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
            .on_mouse_down(MouseButton::Left, cx.listener(|_v, e: &MouseDownEvent, w, _cx| {
                if e.click_count == 1 { w.start_window_move() }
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
                    .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, w, cx| { cx.stop_propagation(); w.start_window_resize(gpui::ResizeEdge::BottomRight); })
                    .child(div().absolute().right(px(4.0)).bottom(px(4.0)).size(px(7.0)).border_r_2().border_b_2().border_color(with_alpha(gpui::rgb(0xffffff).into(), 0.7))),
            );
            root = root.child(overlay);
        }
        if self.springs.any_moving() {
            window.request_animation_frame();
        }
        root.into_any_element()
    }
}
