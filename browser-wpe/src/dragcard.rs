//! A tab pulled out of the row, drawn over every window as it is dragged (a layer surface: on Hyprland,
//! Sway and other wlroots compositors). Clicks go through it, it takes no keys; the browser window the
//! drag began in keeps the pointer and moves the card to follow it on the screen. It looks just as the
//! tab did, lifted, and is held where the tab was taken.

use crate::with_alpha;
use gpui::{div, img, prelude::*, px, size, AnyWindowHandle, App, Bounds, Context, FontWeight, RenderImage, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions};
use hyprshell_gpui_kit::{icons, theme::Theme};
use std::sync::Arc;

/// Room around the tab for its shadow.
const PAD: f32 = 12.0;

/// What the tab shows before its title.
#[derive(Clone)]
pub enum Icon {
    Image(Arc<RenderImage>),
    /// One of the browser's own pages, or a private tab: a glyph on the accent.
    Glyph(&'static str, bool),
    Letter(String),
}

/// How the tab looked in its row.
#[derive(Clone)]
pub struct Look {
    pub size: (f32, f32),
    /// Where in it the pointer took it.
    pub grab: (f32, f32),
    pub radius: f32,
    pub pad_x: f32,
    pub gap: f32,
    pub icon: Icon,
    pub icon_size: f32,
    pub icon_radius: f32,
    /// None for a pinned tab (its icon only).
    pub title: Option<String>,
    pub title_px: f32,
    pub centered: bool,
    /// The bar under an open tab: from its left and right.
    pub underline: Option<(f32, f32)>,
    pub close: bool,
    pub border: bool,
    pub bg: gpui::Rgba,
}

pub struct Card {
    look: Look,
    theme: Theme,
}

impl Render for Card {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let (t, l) = (self.theme, &self.look);
        let icon = match &l.icon {
            Icon::Image(ri) => div().size(px(l.icon_size)).flex_none().rounded(px(l.icon_radius)).overflow_hidden().child(img(ri.clone()).size(px(l.icon_size))).into_any_element(),
            Icon::Glyph(g, on_accent) => div().size(px(l.icon_size)).flex_none().rounded(px(l.icon_radius)).bg(with_alpha(t.accent, 0.22)).flex().items_center().justify_center()
                .child(icons::icon(g, l.icon_size * 0.64, if *on_accent { t.accent } else { t.ink2 }, t.accent, false, false)).into_any_element(),
            Icon::Letter(c) => div().size(px(l.icon_size)).flex_none().rounded(px(l.icon_radius)).bg(t.hover).flex().items_center().justify_center()
                .text_size(px(l.icon_size * 0.6)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(c.clone()).into_any_element(),
        };
        let tab = div().relative().w(px(l.size.0)).h(px(l.size.1)).rounded(px(l.radius)).bg(l.bg).when(l.border, |e| e.border_1().border_color(with_alpha(t.ink, 0.12))).shadow_md()
            .flex().items_center().when(l.centered, |e| e.justify_center()).gap(px(l.gap)).px(px(l.pad_x))
            .children(l.underline.map(|(a, b)| div().absolute().left(px(a)).right(px(b)).bottom(px(2.0)).h(px(3.0)).rounded(px(1.5)).bg(t.accent)))
            .child(icon)
            .children(l.title.clone().map(|s| div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(l.title_px)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(s)))
            .children(l.close.then(|| div().size(px(18.0)).flex_none().flex().items_center().justify_center().child(icons::icon("x", 11.0, t.ink2, t.accent, false, false))));
        div().size_full().p(px(PAD)).child(tab)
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
pub fn hypr(cmd: &str) -> Option<String> {
    use std::io::{Read, Write};
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let dir = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let mut s = std::os::unix::net::UnixStream::connect(format!("{dir}/hypr/{sig}/.socket.sock")).ok()?;
    s.write_all(cmd.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

fn margin(at: (f64, f64), grab: (f32, f32)) -> (i32, i32, i32, i32) {
    (((at.1 as f32) - grab.1 - PAD).round().max(0.0) as i32, 0, 0, ((at.0 as f32) - grab.0 - PAD).round().max(0.0) as i32)
}

/// The card, held at `grab` under this place on the output (None where the compositor has no layers).
pub fn open(look: Look, theme: Theme, at: (f64, f64), cx: &mut App) -> Option<(AnyWindowHandle, (f32, f32))> {
    let grab = look.grab;
    let sz = size(px(look.size.0 + 2.0 * PAD), px(look.size.1 + 2.0 * PAD));
    let mut layer = false;
    let win = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: sz })),
                titlebar: None,
                focus: false,
                show: true,
                window_background: WindowBackgroundAppearance::Transparent,
                app_id: Some("hyprshell-browser-drag".into()),
                layer_shell: Some(gpui::LayerShellOptions {
                    namespace: "hyprshell-browser-drag".into(),
                    layer: gpui::LayerShellLayer::Overlay,
                    anchor_top: true,
                    anchor_left: true,
                    margin: margin(at, grab),
                    keyboard: gpui::LayerShellKeyboard::None,
                    click_through: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                layer = window.is_layer_shell();
                cx.new(|_| Card { look, theme })
            },
        )
        .ok()?;
    if !layer {
        let _ = win.update(cx, |_, w, _| w.remove_window());
        return None;
    }
    Some((win.into(), grab))
}

pub fn move_to(win: AnyWindowHandle, at: (f64, f64), grab: (f32, f32), cx: &mut App) {
    let _ = win.update(cx, |_, w, _| w.set_layer_margin(margin(at, grab)));
}

pub fn close(win: AnyWindowHandle, cx: &mut App) {
    let _ = win.update(cx, |_, w, _| w.remove_window());
}
