//! The browser's menus on a layer over the whole screen (wlr-layer-shell: Hyprland, Sway and other
//! wlroots compositors), so a menu can reach past the edge of its window instead of being cut off by
//! it. The layer is clear but for the menu; a click anywhere off the menu closes it (and goes no
//! further). It takes no keys: the browser window keeps them, so Escape and typing work as before.
//! What it shows is drawn by the browser itself, which this layer only gives room to.

use crate::{Browser, Space};
use gpui::{div, prelude::*, px, size, App, Bounds, Context, MouseButton, MouseDownEvent, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions};

const NAMESPACE: &str = "hyprshell-browser-menu";

pub struct MenuHost {
    browser: WeakEntity<Browser>,
}

/// Hyprland: no fade of its own for this layer (the menus draw their own opening and closing).
fn hypr_rule() {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = std::process::Command::new("hyprctl")
            .args(["eval", &format!("pcall(hl.layer_rule, {{ name = \"{NAMESPACE}-no-anim\", match = {{ namespace = \"^{NAMESPACE}$\" }}, no_anim = true }})")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    });
}

/// Opens the layer for the browser (out of any update of it: the layer draws it at once).
pub fn open(entity: gpui::Entity<Browser>, cx: &mut App) {
    hypr_rule();
    let weak = entity.downgrade();
    let mut layer = false;
    let observed = entity.clone();
    let win = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: size(px(1280.0), px(800.0)) })),
            titlebar: None,
            focus: false,
            show: true,
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some(NAMESPACE.into()),
            layer_shell: Some(gpui::LayerShellOptions {
                namespace: NAMESPACE.into(),
                layer: gpui::LayerShellLayer::Overlay,
                anchor_top: true,
                anchor_bottom: true,
                anchor_left: true,
                anchor_right: true,
                margin: (0, 0, 0, 0),
                keyboard: gpui::LayerShellKeyboard::None,
                exclusive_zone: -1,
                click_through: false,
            }),
            ..Default::default()
        },
        |window, cx| {
            layer = window.is_layer_shell();
            cx.new(|cx| {
                cx.observe(&observed, |_, _, cx| cx.notify()).detach();
                MenuHost { browser: weak }
            })
        },
    );
    if let (Ok(w), false) = (&win, layer) {
        // No layers here: the menus stay in the window.
        let _ = w.update(cx, |_, w, _| w.remove_window());
    }
    entity.update(cx, |b, cx| {
        b.menu_host_opening = false;
        match win {
            Ok(w) if layer => {
                b.layer_menus = Some(true);
                b.menu_host = Some(w.into());
            }
            _ => b.layer_menus = Some(false),
        }
        cx.notify();
    });
}

impl Render for MenuHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vs = window.viewport_size();
        let Some(b) = self.browser.upgrade() else {
            let h = window.window_handle();
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, w, _| w.remove_window());
            });
            return div().into_any_element();
        };
        let mine = window.window_handle();

        let (els, moving) = b.update(cx, |b, cx| {
            let (ox, oy) = b.menu_origin.unwrap_or((0.0, 0.0));
            let sp = Space { ox, oy, w: f32::from(vs.width), h: f32::from(vs.height), bw: b.win_w };
            let (els, moving) = b.draw_menus(sp, cx);
            if els.is_empty() && b.menu_host == Some(mine) {
                b.menu_host = None;
            }
            (els, moving)
        });
        if els.is_empty() {
            let h = window.window_handle();
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, w, _| w.remove_window());
            });
        } else if moving {
            window.request_animation_frame();
        }
        let close = |wb: WeakEntity<Browser>| {
            move |_e: &MouseDownEvent, _w: &mut Window, cx: &mut App| {
                let _ = wb.update(cx, |b, cx| {
                    b.close_menus();
                    b.scrim_closed = std::time::Instant::now();
                    cx.notify();
                });
            }
        };
        let wb = self.browser.clone();
        div()
            .size_full()
            .relative()
            .on_mouse_down(MouseButton::Left, close(wb.clone()))
            .on_mouse_down(MouseButton::Right, close(wb.clone()))
            .on_mouse_down(MouseButton::Middle, close(wb))
            .children(els)
            .into_any_element()
    }
}
