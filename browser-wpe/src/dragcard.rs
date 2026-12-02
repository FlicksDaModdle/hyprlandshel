//! A tab pulled out of the row, drawn over every window as it is dragged (a layer surface: on Hyprland,
//! Sway and other wlroots compositors). Clicks go through it, it takes no keys; the browser window the
//! drag began in keeps the pointer and moves the card to follow it on the screen.

use crate::with_alpha;
use gpui::{div, prelude::*, px, size, AnyWindowHandle, App, Bounds, Context, FontWeight, Window, WindowBounds, WindowOptions};
use hyprshell_gpui_kit::theme::Theme;

/// The card's size, with room around it for its shadow.
const W: f32 = 236.0;
const H: f32 = 52.0;
const PAD: f32 = 8.0;
/// Where the pointer sits on the card.
const GRAB: (f32, f32) = (24.0, 18.0);

pub struct Card {
    title: String,
    initial: String,
    private: bool,
    theme: Theme,
}

impl Render for Card {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let badge = if self.private { t.ink } else { t.accent };
        div().size_full().p(px(PAD)).child(
            div().size_full().rounded(px(t.r_sm + 2.0)).bg(t.dialog).border_1().border_color(with_alpha(t.accent, 0.6)).shadow_md().px(px(10.0)).flex().items_center().gap(px(8.0))
                .child(div().size(px(16.0)).rounded(px(4.0)).bg(with_alpha(badge, 0.22)).flex().items_center().justify_center().text_size(px(9.5)).font_weight(FontWeight::BOLD).text_color(badge).child(self.initial.clone()))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(self.title.clone())),
        )
    }
}

/// Where the screen is from the window the drag is in: what to add to a place in the window to have it
/// on the screen, and the corner of the screen (output) it is on. Asked once, as the card comes out.
pub fn screen_of(local: (f64, f64)) -> Option<((f64, f64), (f64, f64))> {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let cur = hypr("cursorpos")?;
        let (x, y) = cur.trim().split_once(',')?;
        let (x, y): (f64, f64) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
        let mons: serde_json::Value = serde_json::from_str(&hypr("j/monitors")?).ok()?;
        let m = mons.as_array()?.iter().find(|m| m["focused"].as_bool() == Some(true))?;
        return Some(((x - local.0, y - local.1), (m["x"].as_f64()?, m["y"].as_f64()?)));
    }
    if std::env::var_os("SWAYSOCK").is_some() {
        let run = |a: &str| -> Option<serde_json::Value> { serde_json::from_slice(&std::process::Command::new("swaymsg").args(["-r", "-t", a]).output().ok()?.stdout).ok() };
        let tree = run("get_tree")?;
        fn focused(n: &serde_json::Value) -> Option<&serde_json::Value> {
            if n["focused"].as_bool() == Some(true) {
                return Some(n);
            }
            n["nodes"].as_array().into_iter().chain(n["floating_nodes"].as_array()).flatten().find_map(focused)
        }
        let n = focused(&tree)?;
        let (r, wr) = (&n["rect"], &n["window_rect"]);
        let origin = (r["x"].as_f64()? + wr["x"].as_f64().unwrap_or(0.0), r["y"].as_f64()? + wr["y"].as_f64().unwrap_or(0.0));
        let outs = run("get_outputs")?;
        let o = outs.as_array()?.iter().find(|o| o["focused"].as_bool() == Some(true))?;
        return Some((origin, (o["rect"]["x"].as_f64()?, o["rect"]["y"].as_f64()?)));
    }
    None
}

/// Hyprland, asked on its socket (no program started).
fn hypr(cmd: &str) -> Option<String> {
    use std::io::{Read, Write};
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let dir = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let mut s = std::os::unix::net::UnixStream::connect(format!("{dir}/hypr/{sig}/.socket.sock")).ok()?;
    s.write_all(cmd.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

fn margin(at: (f64, f64)) -> (i32, i32, i32, i32) {
    (((at.1 as f32) - GRAB.1 - PAD).round().max(0.0) as i32, 0, 0, ((at.0 as f32) - GRAB.0 - PAD).round().max(0.0) as i32)
}

/// The card, at this place on the output (None where the compositor has no layers).
pub fn open(title: String, initial: String, private: bool, theme: Theme, at: (f64, f64), cx: &mut App) -> Option<AnyWindowHandle> {
    let mut layer = false;
    let win = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: size(px(W), px(H)) })),
                titlebar: None,
                focus: false,
                show: true,
                app_id: Some("hyprshell-browser-drag".into()),
                layer_shell: Some(gpui::LayerShellOptions {
                    namespace: "hyprshell-browser-drag".into(),
                    layer: gpui::LayerShellLayer::Overlay,
                    anchor_top: true,
                    anchor_left: true,
                    margin: margin(at),
                    keyboard: gpui::LayerShellKeyboard::None,
                    click_through: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                layer = window.is_layer_shell();
                cx.new(|_| Card { title, initial, private, theme })
            },
        )
        .ok()?;
    if !layer {
        let _ = win.update(cx, |_, w, _| w.remove_window());
        return None;
    }
    Some(win.into())
}

pub fn move_to(win: AnyWindowHandle, at: (f64, f64), cx: &mut App) {
    let _ = win.update(cx, |_, w, _| w.set_layer_margin(margin(at)));
}

pub fn close(win: AnyWindowHandle, cx: &mut App) {
    let _ = win.update(cx, |_, w, _| w.remove_window());
}
