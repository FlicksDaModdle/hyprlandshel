//! Hyprshell Images, a trial in GPUI: open a picture and the rest of its
//! folder, step through them, zoom, pan, full screen, trash. Colours come
//! from the palette the shell writes for the browser (firefox-colors.css), so
//! it follows the theme without any theme code of its own.

use gpui::{
    actions, div, img, prelude::*, px, rgb, rgba, size, App, Application, Bounds, Context,
    FocusHandle, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Point, Render, Rgba, ScrollWheelEvent, SharedString, Window,
    WindowBounds, WindowOptions,
};
use std::path::{Path, PathBuf};

actions!(images, [Quit]);

const BAR: f32 = 40.0;
const STRIP: f32 = 76.0;

#[derive(Clone, Copy)]
struct Palette {
    ground: Rgba,
    chrome: Rgba,
    ink: Rgba,
    ink2: Rgba,
    accent: Rgba,
    on_accent: Rgba,
    hover: Rgba,
}

fn parse_colour(v: &str) -> Option<Rgba> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix('#') {
        return u32::from_str_radix(h, 16).ok().map(|n| rgb(n));
    }
    let inner = v.strip_prefix("rgba(")?.strip_suffix(')')?;
    let p: Vec<f32> = inner.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    if p.len() != 4 {
        return None;
    }
    let (r, g, b, a) = (p[0] as u32, p[1] as u32, p[2] as u32, (p[3] * 255.0).round() as u32);
    Some(rgba((r << 24) | (g << 16) | (b << 8) | a))
}

fn palette() -> Palette {
    let base = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
    let css = std::fs::read_to_string(format!("{base}/hyprshell/firefox-colors.css")).unwrap_or_default();
    let get = |name: &str, d: u32| -> Rgba {
        css.lines()
            .find_map(|l| l.trim().strip_prefix(&format!("--hs-{name}:")).and_then(|v| parse_colour(v.trim_end_matches(';'))))
            .unwrap_or(rgb(d))
    };
    Palette {
        ground: get("frame", 0x201e1d),
        chrome: get("chrome", 0x1e1c1b),
        ink: get("ink", 0xf8f4f4),
        ink2: get("ink2", 0xbab6b6),
        accent: get("accent", 0xff563c),
        on_accent: get("on-accent", 0x201e1d),
        hover: get("hover", 0x38363633),
    }
}

/// 2 before 10: digits compared as numbers, the rest without regard to case.
fn natural_key(name: &str) -> Vec<(bool, u64, String)> {
    let mut out = Vec::new();
    let mut chars = name.chars().peekable();
    while let Some(&c) = chars.peek() {
        let digit = c.is_ascii_digit();
        let mut s = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() != digit {
                break;
            }
            s.push(c);
            chars.next();
        }
        out.push(if digit { (true, s.parse().unwrap_or(0), String::new()) } else { (false, 0, s.to_lowercase()) });
    }
    out
}

fn is_image(p: &Path) -> bool {
    matches!(
        p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico" | "svg")
    )
}

fn folder_images(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_file() && is_image(p)).collect())
        .unwrap_or_default();
    v.sort_by_key(|p| natural_key(&p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
    v
}

struct Viewer {
    files: Vec<PathBuf>,
    at: usize,
    /// Pixels on screen per picture pixel, or None to fit the window.
    scale: Option<f32>,
    /// Where the picture's centre is, from the middle of the area.
    pan: Point<Pixels>,
    drag: Option<Point<Pixels>>,
    focus: FocusHandle,
    pal: Palette,
    toast: Option<SharedString>,
}

impl Viewer {
    fn new(start: &Path, cx: &mut Context<Self>) -> Self {
        let (dir, file) = if start.is_dir() { (start.to_path_buf(), None) } else { (start.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(".")), Some(start.to_path_buf())) };
        let files = folder_images(&dir);
        let at = file.and_then(|f| files.iter().position(|p| p.file_name() == f.file_name())).unwrap_or(0);
        Viewer { files, at, scale: None, pan: Point::default(), drag: None, focus: cx.focus_handle(), pal: palette(), toast: None }
    }

    fn current(&self) -> Option<&PathBuf> {
        self.files.get(self.at)
    }

    fn natural(&self) -> (f32, f32) {
        self.current().and_then(|p| imagesize::size(p).ok()).map(|s| (s.width as f32, s.height as f32)).unwrap_or((1.0, 1.0))
    }

    fn go(&mut self, to: usize, cx: &mut Context<Self>) {
        if self.files.is_empty() {
            return;
        }
        self.at = to.min(self.files.len() - 1);
        self.scale = None;
        self.pan = Point::default();
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.files.len() as isize;
        if n > 0 {
            self.go((self.at as isize + by).clamp(0, n - 1) as usize, cx);
        }
    }

    fn area(&self, window: &Window) -> (f32, f32) {
        let v = window.viewport_size();
        let fs = window.is_fullscreen();
        (f32::from(v.width), (f32::from(v.height) - if fs { 0.0 } else { BAR + STRIP }).max(1.0))
    }

    fn fit_scale(&self, window: &Window) -> f32 {
        let (aw, ah) = self.area(window);
        let (w, h) = self.natural();
        (aw / w).min(ah / h).min(1.0).max(0.01)
    }

    fn eff_scale(&self, window: &Window) -> f32 {
        self.scale.unwrap_or_else(|| self.fit_scale(window))
    }

    fn zoom(&mut self, factor: f32, about: Option<Point<Pixels>>, window: &Window, cx: &mut Context<Self>) {
        let old = self.eff_scale(window);
        let new = (old * factor).clamp(0.02, 40.0);
        // Keep the point under the pointer where it is.
        if let Some(p) = about {
            let (aw, ah) = self.area(window);
            let top = if window.is_fullscreen() { 0.0 } else { BAR };
            let (cx0, cy0) = (aw / 2.0 + f32::from(self.pan.x), ah / 2.0 + f32::from(self.pan.y));
            let (px_, py_) = (f32::from(p.x), f32::from(p.y) - top);
            let k = new / old;
            self.pan = Point::new(px(px_ - (px_ - cx0) * k - aw / 2.0), px(py_ - (py_ - cy0) * k - ah / 2.0));
        }
        self.scale = Some(new);
        cx.notify();
    }

    fn trash(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.current().cloned() else { return };
        let ok = std::process::Command::new("gio").arg("trash").arg(&p).status().is_ok_and(|s| s.success());
        if ok {
            self.files.remove(self.at);
            let at = self.at.min(self.files.len().saturating_sub(1));
            self.go(at, cx);
            self.toast = Some("Moved to the bin".into());
        } else {
            self.toast = Some("Couldn't move it to the bin".into());
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.toast = None;
        let ctrl = e.keystroke.modifiers.control;
        match e.keystroke.key.as_str() {
            "right" | "pagedown" | "space" => self.step(1, cx),
            "left" | "pageup" => self.step(-1, cx),
            "home" => self.go(0, cx),
            "end" => self.go(usize::MAX, cx),
            "+" | "=" if !ctrl => self.zoom(1.25, None, window, cx),
            "-" if !ctrl => self.zoom(0.8, None, window, cx),
            "0" => {
                self.scale = None;
                self.pan = Point::default();
                cx.notify();
            }
            "1" => {
                self.scale = Some(1.0);
                self.pan = Point::default();
                cx.notify();
            }
            "f11" | "f" => {
                window.toggle_fullscreen();
                cx.notify();
            }
            "delete" => self.trash(cx),
            "escape" => {
                if window.is_fullscreen() {
                    window.toggle_fullscreen();
                } else {
                    cx.quit();
                }
            }
            "q" if ctrl => cx.quit(),
            _ => {}
        }
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let fs = window.is_fullscreen();
        let (aw, ah) = self.area(window);
        let (nw, nh) = self.natural();
        let s = self.eff_scale(window);
        let (w, h) = (nw * s, nh * s);
        let left = aw / 2.0 + f32::from(self.pan.x) - w / 2.0;
        let top = ah / 2.0 + f32::from(self.pan.y) - h / 2.0;
        let name = self.current().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "No pictures here".into());
        let count = if self.files.is_empty() { String::new() } else { format!("{} of {}", self.at + 1, self.files.len()) };
        let pct = format!("{}%", (s * 100.0).round() as i32);

        let canvas = div()
            .id("canvas")
            .relative()
            .flex_1()
            .overflow_hidden()
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, window, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(20.0)).y);
                this.zoom((dy / 240.0).exp(), Some(e.position), window, cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                if e.click_count == 2 {
                    if this.scale.is_some() {
                        this.scale = None;
                        this.pan = Point::default();
                    } else {
                        this.zoom(2.0 / this.fit_scale(window).max(0.01) * this.fit_scale(window), Some(e.position), window, cx);
                        this.scale = Some((this.fit_scale(window) * 2.0).max(1.0));
                    }
                    cx.notify();
                } else {
                    this.drag = Some(e.position);
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                if let (Some(from), Some(MouseButton::Left)) = (this.drag, e.pressed_button) {
                    this.pan = Point::new(this.pan.x + (e.position.x - from.x), this.pan.y + (e.position.y - from.y));
                    this.drag = Some(e.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _e: &MouseUpEvent, _w, _cx| this.drag = None))
            .children(self.current().map(|p| {
                img(p.clone()).absolute().left(px(left)).top(px(top)).w(px(w)).h(px(h)).object_fit(ObjectFit::Fill)
            }));

        let chip = |label: String| div().px_3().py_1().rounded_md().bg(pal.hover).text_color(pal.ink2).text_sm().child(label);

        let bar = div()
            .h(px(BAR))
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .bg(pal.chrome)
            .text_color(pal.ink)
            .child(div().w(px(3.0)).h(px(16.0)).rounded_sm().bg(pal.accent))
            .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(name))
            .child(div().text_sm().text_color(pal.ink2).child(count))
            .child(div().flex_1())
            .child(chip(pct));

        let strip = div()
            .h(px(STRIP))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .bg(pal.chrome)
            .overflow_hidden()
            .children(self.files.iter().enumerate().skip(self.at.saturating_sub(8)).take(17).map(|(i, p)| {
                let on = i == self.at;
                div()
                    .id(("thumb", i))
                    .size(px(56.0))
                    .rounded_md()
                    .overflow_hidden()
                    .border_2()
                    .border_color(if on { pal.accent } else { rgba(0) })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _e, _w, cx| this.go(i, cx)))
                    .child(img(p.clone()).size_full().object_fit(ObjectFit::Cover))
            }));

        let mut root = div()
            .key_context("Images")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| this.key(e, window, cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(pal.ground)
            .font_family("Inter");
        if !fs {
            root = root.child(bar);
        }
        root = root.child(canvas);
        if !fs {
            root = root.child(strip);
        }
        if let Some(t) = self.toast.clone() {
            root = root.child(div().absolute().bottom(px(STRIP + 16.0)).left_0().right_0().flex().justify_center().child(
                div().px_4().py_2().rounded_lg().bg(pal.accent).text_color(pal.on_accent).text_sm().child(t),
            ));
        }
        root
    }
}

fn main() {
    let arg = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    Application::new().run(move |cx: &mut App| {
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        let bounds = Bounds::centered(None, size(px(1100.0), px(720.0)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), app_id: Some("hyprshell-images".into()), ..Default::default() },
            |window, cx| {
                let v = cx.new(|cx| Viewer::new(&arg, cx));
                window.focus(&v.read(cx).focus);
                v
            },
        )
        .unwrap();
        cx.activate(true);
    });
}
