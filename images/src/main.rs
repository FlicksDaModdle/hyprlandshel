//! Hyprshell Images, in GPUI: the picture and the rest of its folder, a
//! filmstrip, zoom and pan, turning, info, copy, trash, full screen — the
//! viewer of ../images, drawn the same way.
//!
//!   hyprshell-images [FILE…]    open these (or a folder: its first picture)

mod backend;
mod decode;
mod home;

use gpui::{
    div, img, prelude::*, px, rgb, rgba, size, App, Application, Bounds, ClickEvent, Context, CursorStyle, ExternalPaths,
    FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point,
    Render, RenderImage, ScrollDelta, ScrollWheelEvent, SharedString, Window, WindowBounds, WindowDecorations, WindowOptions,
};
use hyprshell_gpui_kit::{icons, springs::Springs, theme};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use theme::{mix, with_alpha, Theme};

static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// HYPRSHELL_IMAGES_TIMING=1 prints how long each stage of start-up took.
fn mark(what: &str) {
    if std::env::var_os("HYPRSHELL_IMAGES_TIMING").is_some() {
        eprintln!("{:>5} ms  {what}", START.get().map(|t| t.elapsed().as_millis()).unwrap_or(0));
    }
}

const BAR: f32 = 46.0;

// ── one picture's place on the stage ─────────────────────────────────────
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Hidden,
    Shown,
    Leaving,
}

struct Loaded {
    image: Arc<RenderImage>,
    w: u32,
    h: u32,
    animated: bool,
    format: String,
}

struct Slot {
    path: Option<PathBuf>,
    loaded: Option<Loaded>,
    failed: bool,
    token: u64,
    dir: i32,
    phase: Phase,
    fitted: bool,
    /// Fit was asked for: a picture smaller than the window is enlarged to it too (as it opens, one
    /// is shown no larger than it is).
    fill: bool,
    zoom: f32,
    pan: (f32, f32),
    rot: i32,
    glide: bool,
}

impl Slot {
    fn new() -> Slot {
        Slot { path: None, loaded: None, failed: false, token: 0, dir: 0, phase: Phase::Hidden, fitted: true, fill: false, zoom: 1.0, pan: (0.0, 0.0), rot: 0, glide: false }
    }
    fn reset(&mut self) {
        self.glide = false;
        self.fitted = true;
        self.fill = false;
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
        self.rot = 0;
    }
    fn nat(&self) -> (f32, f32) {
        self.loaded.as_ref().map(|l| (l.w as f32, l.h as f32)).unwrap_or((0.0, 0.0))
    }
}

struct Viewer {
    first_frame: bool,
    home: home::Home,
    files: Vec<PathBuf>,
    index: Option<usize>,
    slots: [Slot; 2],
    front: usize,
    token: u64,
    info_open: bool,
    more_open: bool,
    more_items: Vec<(&'static str, &'static str, std::rc::Rc<dyn Fn(&mut Viewer, &mut Window, &mut Context<Viewer>)>, bool)>,
    toast: Option<(String, u64)>,
    /// The last thing said, kept while the toast slides away.
    toast_last: String,
    last_move: Instant,
    stage_hover: bool,
    bar_hover: bool,
    strip_hover: bool,
    hovered: Option<String>,
    pressed: Option<String>,
    drag: Option<(f32, f32)>,
    swipe: f32,
    title_press: Option<(f32, f32)>,
    theme: Theme,
    theme_stamp: Option<std::time::SystemTime>,
    thumbs: HashMap<PathBuf, Arc<RenderImage>>,
    thumbs_asked: HashSet<PathBuf>,
    springs: Springs,
    focus: FocusHandle,
    /// The stage's size as last drawn, for what the keys do between frames.
    stage: (f32, f32),
    scale_factor: f32,
}

impl Viewer {
    fn new(cx: &mut Context<Self>) -> Viewer {
        Viewer {
            first_frame: false,
            home: home::Home::default(),
            files: Vec::new(),
            index: None,
            slots: [Slot::new(), Slot::new()],
            front: 0,
            token: 0,
            info_open: false,
            more_open: false,
            more_items: vec![],
            toast: None,
            toast_last: String::new(),
            last_move: Instant::now() - Duration::from_secs(60),
            stage_hover: false,
            bar_hover: false,
            strip_hover: false,
            hovered: None,
            pressed: None,
            drag: None,
            swipe: 0.0,
            title_press: None,
            theme: Theme::load(),
            theme_stamp: theme::modified(),
            thumbs: HashMap::new(),
            thumbs_asked: HashSet::new(),
            springs: Springs::new(),
            focus: cx.focus_handle(),
            stage: (1000.0, 600.0),
            scale_factor: 1.0,
        }
    }

    fn cur(&self) -> &Slot {
        &self.slots[self.front]
    }
    fn cur_mut(&mut self) -> &mut Slot {
        let f = self.front;
        &mut self.slots[f]
    }
    fn current(&self) -> Option<&PathBuf> {
        self.index.and_then(|i| self.files.get(i))
    }

    fn say(&mut self, text: &str, cx: &mut Context<Self>) {
        self.token += 1;
        let t = self.token;
        self.toast = Some((text.to_string(), t));
        self.toast_last = text.to_string();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2200)).await;
            let _ = this.update(cx, |v, cx| {
                if v.toast.as_ref().is_some_and(|(_, k)| *k == t) {
                    v.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── the folder ───────────────────────────────────────────────────────
    fn open_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.wake(cx);
        let list = backend::siblings(path);
        if list.is_empty() {
            self.say("No pictures there", cx);
            return;
        }
        let at = list.iter().position(|p| p == path).unwrap_or(0);
        self.files = list;
        self.home.show = false;
        self.home.from_home = false;
        self.show(at, 0, cx);
    }

    fn open_many(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.wake(cx);
        if paths.len() > 1 {
            self.files = paths.into_iter().filter(|p| backend::is_image(p)).collect();
            self.home.show = false;
            self.home.from_home = false;
            self.show(0, 0, cx);
        } else if let Some(p) = paths.first() {
            self.open_path(&p.clone(), cx);
        }
    }

    fn back_idx(&self) -> usize {
        1 - self.front
    }

    /// The next picture goes into the slot not on show; once it has loaded it
    /// slides in over the old one.
    fn show(&mut self, i: usize, dir: i32, cx: &mut Context<Self>) {
        if self.files.is_empty() {
            self.index = None;
            return;
        }
        let i = i.min(self.files.len() - 1);
        self.index = Some(i);
        let b = self.back_idx();
        self.token += 1;
        let token = self.token;
        {
            let s = &mut self.slots[b];
            s.loaded = None;
            s.failed = false;
            s.reset();
            s.phase = Phase::Hidden;
            s.token = token;
            s.dir = dir;
            s.path = Some(self.files[i].clone());
        }
        self.springs.snap(&format!("fade{b}"), 0.0);
        self.springs.snap(&format!("slide{b}"), 0.0);
        let path = self.files[i].clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx.background_executor().spawn(async move { decode::load(&path) }).await;
            let _ = this.update(cx, |v, cx| v.loaded(b, token, loaded, cx));
        })
        .detach();
        self.ask_thumbs(cx);
        cx.notify();
    }

    fn loaded(&mut self, b: usize, token: u64, l: Option<decode::Loaded>, cx: &mut Context<Self>) {
        if self.slots[b].token != token {
            return;
        }
        mark("picture decoded");
        match l {
            Some(l) => {
                self.slots[b].loaded = Some(Loaded { image: l.image, w: l.w, h: l.h, animated: l.animated, format: l.format });
            }
            None => self.slots[b].failed = true,
        }
        if b == self.back_idx() {
            self.swap_in(cx);
        }
        cx.notify();
    }

    fn swap_in(&mut self, _cx: &mut Context<Self>) {
        let old = self.front;
        let new = 1 - old;
        self.front = new;
        let dir = self.slots[new].dir as f64;
        self.springs.snap(&format!("slide{new}"), dir * 36.0);
        self.springs.snap(&format!("fade{new}"), 0.0);
        self.slots[new].phase = Phase::Shown;
        self.slots[old].phase = if self.slots[old].path.is_some() { Phase::Leaving } else { Phase::Hidden };
        self.slots[old].dir = self.slots[new].dir;
    }

    fn step(&mut self, by: i32, cx: &mut Context<Self>) {
        let n = self.files.len() as i32;
        if n < 2 {
            return;
        }
        let at = self.index.unwrap_or(0) as i32;
        self.show(((at + by + n) % n) as usize, by, cx);
    }

    fn ask_thumbs(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.index else { return };
        let lo = at.saturating_sub(12);
        let hi = (at + 13).min(self.files.len());
        let want: Vec<PathBuf> = self.files[lo..hi].iter().filter(|p| !self.thumbs.contains_key(*p) && !self.thumbs_asked.contains(*p)).cloned().collect();
        for p in want {
            self.thumbs_asked.insert(p.clone());
            let q = p.clone();
            cx.spawn(async move |this, cx| {
                let t = cx.background_executor().spawn(async move { decode::thumb(&q, 104) }).await;
                let _ = this.update(cx, |v, cx| {
                    if let Some(t) = t {
                        v.thumbs.insert(p, t);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    // ── zoom ─────────────────────────────────────────────────────────────
    fn actual(&self) -> f32 {
        1.0 / self.scale_factor.max(1.0)
    }

    fn fit_for(&self, s: &Slot) -> f32 {
        let (w, h) = s.nat();
        if w <= 0.0 || h <= 0.0 {
            return 1.0;
        }
        let most = if s.fill { f32::MAX } else { self.actual() };
        most.min(self.stage.0 / w).min(self.stage.1 / h)
    }

    /// The zoom button: fit the window, or the picture's own size.
    fn toggle_fit(&mut self) {
        if self.cur().loaded.is_none() {
            return;
        }
        let (own, filled) = (self.actual(), { let (w, h) = self.cur().nat(); (self.stage.0 / w.max(1.0)).min(self.stage.1 / h.max(1.0)) });
        let small = filled > own * 1.001;
        if self.cur().fitted && (self.cur().fill || !small) {
            let s = self.cur_mut();
            s.fill = false;
            // A small picture's own size is how it opened.
            if small {
                s.glide = true;
                s.fitted = true;
                s.pan = (0.0, 0.0);
            } else {
                self.actual_size(None);
            }
        } else {
            self.fit();
        }
    }

    fn mag(&self, s: &Slot) -> f32 {
        if s.fitted { self.fit_for(s) } else { s.zoom }
    }

    fn zoom_target(&self, s: &Slot) -> f32 {
        if s.fitted { self.fit_for(s) } else { s.zoom }
    }

    fn set_pan(&mut self, x: f32, y: f32) {
        let (sw, sh) = self.stage;
        let (nw, nh) = self.cur().nat();
        let z = self.zoom_target(self.cur());
        let (w, h) = (nw * z, nh * z);
        let (mx, my) = (((w - sw) / 2.0).max(0.0), ((h - sh) / 2.0).max(0.0));
        let s = self.cur_mut();
        s.pan = (x.clamp(-mx, mx), y.clamp(-my, my));
    }

    /// `z` about the point (sx, sy) of the stage, or its middle.
    fn zoom_to(&mut self, z: f32, at: Option<(f32, f32)>, glide: bool) {
        if self.cur().loaded.is_none() {
            return;
        }
        let fit = self.fit_for(self.cur());
        let z = z.clamp(fit, (self.actual() * 16.0).max(fit));
        let (cx_, cy_) = (self.stage.0 / 2.0, self.stage.1 / 2.0);
        let (px_, py_) = at.unwrap_or((cx_, cy_));
        let old = self.mag(self.cur());
        let k = z / old.max(1e-6);
        let (pan_x, pan_y) = self.cur().pan;
        let nx = px_ - cx_ - (px_ - cx_ - pan_x) * k;
        let ny = py_ - cy_ - (py_ - cy_ - pan_y) * k;
        {
            let s = self.cur_mut();
            s.glide = glide;
            s.fitted = (z - fit).abs() < 1e-4;
            s.zoom = z;
        }
        self.set_pan(nx, ny);
    }

    fn zoom_by(&mut self, f: f32, at: Option<(f32, f32)>, glide: bool) {
        let m = self.mag(self.cur());
        self.zoom_to(m * f, at, glide);
    }

    fn fit(&mut self) {
        let s = self.cur_mut();
        s.glide = true;
        s.fitted = true;
        s.fill = true;
        s.pan = (0.0, 0.0);
    }

    fn actual_size(&mut self, at: Option<(f32, f32)>) {
        let a = self.actual();
        self.zoom_to(a, at, true);
    }

    fn turn(&mut self, deg: i32, cx: &mut Context<Self>) {
        let f = self.front;
        let Some(l) = self.slots[f].loaded.as_ref() else { return };
        let q = (deg / 90).rem_euclid(4);
        let src = decode::Loaded { image: l.image.clone(), w: l.w, h: l.h, animated: l.animated, format: l.format.clone() };
        if let Some(n) = decode::turned(&src, q) {
            self.slots[f].loaded = Some(Loaded { image: n.image, w: n.w, h: n.h, animated: n.animated, format: n.format });
            self.slots[f].rot += deg;
            self.slots[f].glide = true;
            if self.slots[f].fitted {
                self.slots[f].pan = (0.0, 0.0);
            } else {
                let (x, y) = self.slots[f].pan;
                self.set_pan(-y * (deg.signum() as f32), x * (deg.signum() as f32));
            }
        } else if self.slots[f].loaded.as_ref().is_some_and(|l| l.animated) {
            self.say("Moving pictures can't be turned", cx);
        }
        cx.notify();
    }

    fn trash_current(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.current().cloned() else { return };
        let name = backend::info(&p).name;
        if !backend::trash(&p) {
            self.say("Couldn't move it to the bin", cx);
            return;
        }
        let at = self.index.unwrap_or(0);
        self.files.remove(at);
        if self.files.is_empty() {
            self.index = None;
            self.slots = [Slot::new(), Slot::new()];
        } else {
            self.show(at.min(self.files.len() - 1), 1, cx);
        }
        self.say(&format!("Moved “{name}” to the bin"), cx);
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        let start = self.current().and_then(|p| p.parent().map(Path::to_path_buf));
        cx.spawn(async move |this, cx| {
            let got = cx.background_executor().spawn(async move { backend::pick(start.as_deref()) }).await;
            if let Some(p) = got {
                let _ = this.update(cx, |v, cx| v.open_path(&p, cx));
            }
        })
        .detach();
    }

    fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.toggle_fullscreen();
        cx.notify();
    }

    /// Something was done with the pointer: the controls show, and go again after a few seconds.
    fn wake(&mut self, cx: &mut Context<Self>) {
        self.last_move = Instant::now();
        let t = self.last_move;
        cx.spawn(async move |this, cx| {
            for wait in [2300u64, 800] {
                cx.background_executor().timer(Duration::from_millis(wait)).await;
                let _ = this.update(cx, |v, cx| {
                    if v.last_move == t {
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Whether the title bar and the filmstrip are out of the picture's way: nothing has moved for a
    /// while, and none of the controls is in use.
    fn put_away(&self) -> bool {
        self.current().is_some()
            && !self.home.show
            && !self.info_open
            && !self.more_open
            && !(self.stage_hover && self.strip_hover)
            && !self.bar_hover
            && self.drag.is_none()
            && self.last_move.elapsed() >= Duration::from_millis(3000)
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let (ctrl, shift) = (m.control, m.shift);
        // On the home page the picture keys do nothing; the rest still do.
        if self.home.show && !matches!(e.keystroke.key.as_str(), "f" | "f11" | "escape" | "o" | "w" | "q") {
            return;
        }
        match e.keystroke.key.as_str() {
            "right" | "pagedown" | "space" | "down" if !ctrl => self.step(1, cx),
            "left" | "pageup" | "backspace" | "up" if !ctrl => self.step(-1, cx),
            "home" => self.show(0, -1, cx),
            "end" => self.show(usize::MAX, 1, cx),
            "+" | "=" | "plus" if !ctrl => self.zoom_by(1.25, None, true),
            "-" | "minus" if !ctrl => self.zoom_by(0.8, None, true),
            "0" => self.fit(),
            "1" => self.actual_size(None),
            "r" if !ctrl => self.turn(if shift { -90 } else { 90 }, cx),
            "f" | "f11" if !ctrl => self.toggle_fullscreen(window, cx),
            "i" if !ctrl => self.info_open = !self.info_open,
            "delete" => self.trash_current(cx),
            "escape" => {
                if window.is_fullscreen() {
                    self.toggle_fullscreen(window, cx);
                } else if self.home.show {
                    cx.quit();
                } else if !self.cur().fitted {
                    self.fit();
                } else if self.home.from_home {
                    self.go_home(cx);
                } else {
                    cx.quit();
                }
            }
            "c" if ctrl => {
                if let Some(p) = self.current().cloned() {
                    if backend::copy_image(&p) {
                        self.say("Picture copied", cx);
                    }
                }
            }
            "o" if ctrl => self.pick(cx),
            "w" | "q" if ctrl => cx.quit(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ── mouse ────────────────────────────────────────────────────────────
    fn stage_top(&mut self, window: &Window) -> f32 {
        let away = window.is_fullscreen() || self.put_away();
        let y = self.springs.get("bar_y", if away { -(BAR as f64) } else { 0.0 }, 360.0, if away { 0.0 } else { 0.8 }) as f32;
        y + BAR
    }

    fn rel(&self, p: Point<Pixels>, top: f32) -> (f32, f32) {
        (f32::from(p.x), f32::from(p.y) - top)
    }

    fn wheel(&mut self, e: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.cur().loaded.is_none() {
            return;
        }
        let top = self.stage_top(window);
        let at = self.rel(e.position, top);
        let ctrl = e.modifiers.control;
        match e.delta {
            ScrollDelta::Pixels(p) if !ctrl => {
                // Two fingers move about a zoomed picture; on a whole one, a
                // sideways swipe turns the page.
                let (dx, dy) = (f32::from(p.x), f32::from(p.y));
                if !self.cur().fitted {
                    self.cur_mut().glide = false;
                    let (px_, py_) = self.cur().pan;
                    self.set_pan(px_ + dx, py_ + dy);
                } else {
                    self.swipe += dx;
                    if self.swipe.abs() > 140.0 {
                        let d = if self.swipe > 0.0 { -1 } else { 1 };
                        self.step(d, cx);
                        self.swipe = 0.0;
                    }
                }
            }
            d => {
                let dy = match d {
                    ScrollDelta::Lines(l) => l.y * 40.0,
                    ScrollDelta::Pixels(p) => f32::from(p.y) * 2.0,
                };
                let f = 1.0018_f32.powf(dy);
                let trackpad = matches!(d, ScrollDelta::Pixels(_));
                self.zoom_by(f, Some(at), !trackpad);
            }
        }
        cx.notify();
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let top = self.stage_top(window);
        let at = self.rel(e.position, top);
        if e.click_count == 2 {
            if self.cur().loaded.is_none() {
                self.pick(cx);
                return;
            }
            if self.cur().fitted {
                let fit = self.fit_for(self.cur());
                let a = self.actual();
                self.zoom_to(if fit < a * 0.999 { a } else { fit * 2.0 }, Some(at), true);
            } else {
                self.fit();
            }
            cx.notify();
        } else {
            self.drag = Some(at);
        }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let top = self.stage_top(window);
        let at = self.rel(e.position, top);
        self.stage_hover = true;
        if let (Some(from), Some(MouseButton::Left)) = (self.drag, e.pressed_button) {
            self.cur_mut().glide = false;
            let (px_, py_) = self.cur().pan;
            self.set_pan(px_ + at.0 - from.0, py_ + at.1 - from.1);
            self.drag = Some(at);
        }
    }

    fn chrome_shown(&self) -> bool {
        self.stage_hover && self.last_move.elapsed() < Duration::from_millis(2200)
    }

    // ── bits of the interface ────────────────────────────────────────────
    fn hov(&self, id: &str) -> bool {
        self.hovered.as_deref() == Some(id)
    }
    fn prs(&self, id: &str) -> bool {
        self.pressed.as_deref() == Some(id)
    }

    /// A glyph button for the title bar.
    #[allow(clippy::too_many_arguments)]
    fn tool(&mut self, id: &'static str, glyph: &'static str, enabled: bool, danger: bool, checked: bool, mirrored: bool, cx: &mut Context<Self>, act: impl Fn(&mut Viewer, &mut Window, &mut Context<Viewer>) + 'static) -> impl IntoElement {
        let t = self.theme;
        let over = self.hov(id) && enabled;
        let tint = self.springs.get(&format!("tint_{id}"), if checked || over { 1.0 } else { 0.0 }, 220.0, 0.0) as f32;
        let scale = self.springs.get(&format!("press_{id}"), if self.prs(id) && enabled { 0.9 } else { 1.0 }, 260.0, 1.0) as f32;
        let bg = if checked { with_alpha(t.sel, t.sel.a * tint) } else if danger { with_alpha(t.accent, tint) } else { with_alpha(t.hover, t.hover.a * tint) };
        let ink = if over && danger { t.on_accent } else if checked { t.accent } else { t.ink2 };
        let size = 17.0 * scale;
        div()
            .id(id)
            .size(px(32.0))
            .flex_none()
            .rounded(px(t.r_sm))
            .bg(bg)
            .opacity(if enabled { 1.0 } else { 0.4 })
            .flex()
            .items_center()
            .justify_center()
            .cursor(if enabled { CursorStyle::PointingHand } else { CursorStyle::Arrow })
            .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                if *h { v.hovered = Some(id.into()) } else if v.hov(id) { v.hovered = None }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                v.pressed = Some(id.into());
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                v.pressed = None;
                cx.notify();
            }))
            .on_click(cx.listener(move |v, _e: &ClickEvent, w, cx| {
                if enabled {
                    act(v, w, cx);
                    cx.notify();
                }
            }))
            .child(icons::icon(glyph, size, ink, ink, true, mirrored))
    }
}

fn kb_or_mb(bytes: u64) -> String {
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 { format!("{} KB", kb.round() as i64) } else { format!("{:.1} MB", kb / 1024.0) }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.first_frame {
            self.first_frame = true;
            mark("first frame");
        }
        let moving = self.springs.step();
        self.scale_factor = window.scale_factor();
        let fs = window.is_fullscreen();
        let t = self.theme;
        let vp = window.viewport_size();
        let (ww, wh) = (f32::from(vp.width), f32::from(vp.height));
        let has = self.current().is_some();
        let n = self.files.len();

        // Geometry: the bar slides away in full screen and when nothing moves, the info panel in and out.
        let away = self.put_away();
        let bar_y = self.springs.get("bar_y", if fs || away { -(BAR as f64) } else { 0.0 }, 360.0, if fs || away { 0.0 } else { 0.8 }) as f32;
        let stage_top = bar_y + BAR;
        let info_w = self.springs.get("info_w", if self.info_open && has && !self.home.show { 280.0 } else { 0.0 }, 380.0, 0.5) as f32;
        let (sw, sh) = ((ww - info_w).max(1.0), (wh - stage_top).max(1.0));
        self.stage = (sw, sh);

        let title = match self.current().filter(|_| !self.home.show) {
            Some(p) => format!("{} — Images", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
            None => "Images".into(),
        };
        window.set_window_title(&title);
        let name = if self.home.show { "Photos".to_string() } else { self.current().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Images".into()) };

        // ── the two slots ────────────────────────────────────────────────
        let mut slot_els = Vec::new();
        for k in 0..2usize {
            let (phase, fitted, zoom, pan, glide, dir) = {
                let s = &self.slots[k];
                (s.phase, s.fitted, s.zoom, s.pan, s.glide, s.dir)
            };
            let Some(l) = self.slots[k].loaded.as_ref() else { continue };
            let image = l.image.clone();
            let (nw, nh) = (l.w as f32, l.h as f32);
            let fit = self.fit_for(&self.slots[k]);
            let mag = if fitted { fit } else { zoom };
            let (tw, th) = ((nw * mag) as f64, (nh * mag) as f64);
            let leaving = phase == Phase::Leaving;
            let slide_to = if leaving { -(dir as f64) * 24.0 } else { 0.0 };
            let fade_to = if phase == Phase::Shown { 1.0 } else { 0.0 };
            let slide = self.springs.get(&format!("slide{k}"), slide_to, 380.0, if leaving { 0.0 } else { 0.9 }) as f32;
            let fade = self.springs.get(&format!("fade{k}"), fade_to, if leaving { 200.0 } else { 170.0 }, 0.0) as f32;
            let (fw, fh, fx, fy) = if glide {
                let w = self.springs.get(&format!("w{k}"), tw, 340.0, 0.5);
                let h = self.springs.get(&format!("h{k}"), th, 340.0, 0.5);
                let x = self.springs.get(&format!("x{k}"), (sw as f64 - tw) / 2.0 + pan.0 as f64, 340.0, 0.5);
                let y = self.springs.get(&format!("y{k}"), (sh as f64 - th) / 2.0 + pan.1 as f64, 340.0, 0.5);
                (w as f32, h as f32, x as f32, y as f32)
            } else {
                let w = self.springs.track(&format!("w{k}"), tw);
                let h = self.springs.track(&format!("h{k}"), th);
                let x = self.springs.track(&format!("x{k}"), (sw as f64 - tw) / 2.0 + pan.0 as f64);
                let y = self.springs.track(&format!("y{k}"), (sh as f64 - th) / 2.0 + pan.1 as f64);
                (w as f32, h as f32, x as f32, y as f32)
            };
            if leaving && fade <= 0.004 && !self.springs.map.get(&format!("fade{k}")).is_some_and(|s| s.0.moving) {
                // Gone: let the next picture load into this slot afresh.
                self.slots[k].path = None;
                self.slots[k].loaded = None;
                self.slots[k].phase = Phase::Hidden;
                self.slots[k].reset();
                continue;
            }
            slot_els.push(
                div().absolute().size_full().opacity(fade.clamp(0.0, 1.0)).child(
                    img(image).id(SharedString::from(format!("pic{k}"))).absolute().left(px(fx + slide)).top(px(fy)).w(px(fw)).h(px(fh)).object_fit(ObjectFit::Fill),
                ),
            );
        }
        let failed = self.cur().failed;
        let as_opened = self.cur().fitted && !self.cur().fill && (self.mag(self.cur()) - self.actual()).abs() < 1e-4;
        let zoom_text = if !has || self.home.show { "—".to_string() } else if self.cur().fitted && !as_opened { "Fit".to_string() } else { format!("{}", (self.mag(self.cur()) / self.actual() * 100.0).round() as i32) + "%" };

        // ── the stage ────────────────────────────────────────────────────
        let chrome = self.chrome_shown();
        let strip_wanted = n > 1 && !away && (!fs || self.strip_hover || chrome);
        let mut stage = div()
            .id("stage")
            .absolute()
            .left_0()
            .top(px(stage_top))
            .w(px(sw))
            .h(px(sh))
            .overflow_hidden()
            .cursor(if !has || self.cur().fitted { CursorStyle::Arrow } else if self.drag.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .on_scroll_wheel(cx.listener(|v, e: &ScrollWheelEvent, w, cx| v.wheel(e, w, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, w, cx| v.mouse_down(e, w, cx)))
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, w, cx| v.mouse_move(e, w, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _e: &MouseUpEvent, _w, _cx| v.drag = None))
            .on_hover(cx.listener(|v, h: &bool, _w, cx| {
                v.stage_hover = *h;
                if !*h {
                    v.drag = None;
                }
                cx.notify();
            }))
            .on_drop(cx.listener(|v, p: &ExternalPaths, _w, cx| {
                if let Some(first) = p.paths().first() {
                    v.open_path(&first.clone(), cx);
                }
            }));
        for el in slot_els {
            stage = stage.child(el);
        }
        if failed && has {
            stage = stage.child(div().absolute().size_full().flex().items_center().justify_center().text_size(px(14.0)).text_color(t.ink3).child("This picture can't be opened"));
        }

        // ← and → at the sides, while the pointer is about.
        if n > 1 {
            for (side, dir) in [(0usize, -1i32), (1, 1)] {
                let id = if dir < 0 { "side_l" } else { "side_r" };
                let over = self.hov(id);
                let op = self.springs.get(&format!("op_{id}"), if over || chrome { 1.0 } else { 0.0 }, 220.0, 0.0) as f32;
                let sc = self.springs.get(&format!("sc_{id}"), if self.prs(id) { 0.9 } else { 1.0 }, 260.0, 1.0) as f32;
                let d = 44.0 * sc;
                let x = if side == 0 { 16.0 + (44.0 - d) / 2.0 } else { sw - 44.0 - 16.0 + (44.0 - d) / 2.0 };
                stage = stage.child(
                    div()
                        .id(id)
                        .absolute()
                        .left(px(x))
                        .top(px(sh / 2.0 - d / 2.0))
                        .size(px(d))
                        .rounded_full()
                        .bg(rgba(if over { 0x0000008c } else { 0x00000059 }))
                        .border_1()
                        .border_color(rgba(0xffffff1f))
                        .opacity(op)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(CursorStyle::PointingHand)
                        .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                            if *h { v.hovered = Some(id.into()) } else if v.hov(id) { v.hovered = None }
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                            v.pressed = Some(id.into());
                            cx.stop_propagation();
                            cx.notify();
                        }))
                        .on_mouse_up(MouseButton::Left, cx.listener(move |v, _e, _w, cx| {
                            v.pressed = None;
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |v, _e: &ClickEvent, _w, cx| v.step(dir, cx)))
                        .child(icons::icon(if dir < 0 { "chevronLeft" } else { "chevronRight" }, 20.0 * sc, rgb(0xffffff), rgb(0xffffff), true, false)),
                );
            }
        }

        // Nothing open.
        if !has {
            let over = self.hov("open_btn");
            let open_bg = if over { mix(t.accent, rgb(0x000000), 0.08) } else { t.accent };
            stage = stage.child(
                div().absolute().size_full().flex().flex_col().items_center().justify_center().gap(px(14.0))
                    .child(div().size(px(76.0)).rounded_full().bg(t.hover).flex().items_center().justify_center().child(icons::icon("image", 34.0, t.ink2, t.accent, false, false)))
                    .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("No picture open"))
                    .child(div().text_size(px(13.0)).text_color(t.ink3).child("Open one, or drop it here"))
                    .child(
                        div().id("open_btn").h(px(36.0)).px(px(16.0)).rounded_full().bg(open_bg).flex().items_center().cursor(CursorStyle::PointingHand)
                            .text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent).child("Open…")
                            .on_hover(cx.listener(|v, h: &bool, _w, cx| {
                                if *h { v.hovered = Some("open_btn".into()) } else if v.hov("open_btn") { v.hovered = None }
                                cx.notify();
                            }))
                            .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, _w, cx| cx.stop_propagation()))
                            .on_click(cx.listener(|v, _e: &ClickEvent, _w, cx| v.pick(cx))),
                    ),
            );
        }

        // ── the filmstrip ────────────────────────────────────────────────
        let strip_h = 68.0;
        let content_w = if n > 0 { n as f32 * 52.0 + (n as f32 - 1.0) * 6.0 } else { 0.0 };
        let strip_w = (sw - 40.0).min(content_w + 16.0).max(0.0);
        let strip_y = self.springs.get("strip_y", if strip_wanted { (sh - strip_h - 14.0) as f64 } else { (sh + 8.0) as f64 }, 400.0, if strip_wanted { 0.8 } else { 0.0 }) as f32;
        if n > 1 {
            let view_w = strip_w - 16.0;
            let at = self.index.unwrap_or(0) as f32;
            let want_off = (at * 58.0 + 26.0 - view_w / 2.0).clamp(0.0, (content_w - view_w).max(0.0));
            let off = self.springs.get("thumbs_off", want_off as f64, 260.0, 0.0) as f32;
            let mut thumbs = div().relative().w_full().h(px(52.0)).overflow_hidden();
            for (i, p) in self.files.iter().enumerate() {
                let x = i as f32 * 58.0 - off;
                if x > view_w + 8.0 || x < -60.0 {
                    continue;
                }
                let on = Some(i) == self.index;
                let id = format!("th{i}");
                let over = self.hov(&id);
                let sc = self.springs.get(&format!("thsc{i}"), if on { 1.0 } else if over { 0.97 } else { 0.9 }, 300.0, 1.0) as f32;
                let side = 52.0 * sc;
                let inset = if on { 3.0 } else { 0.0 };
                let id2 = id.clone();
                let mut cell = div()
                    .id(SharedString::from(id.clone()))
                    .absolute()
                    .left(px(x + (52.0 - side) / 2.0))
                    .top(px(8.0 - 8.0 + (52.0 - side) / 2.0))
                    .size(px(side))
                    .rounded(px(10.0))
                    .bg(t.hover)
                    .overflow_hidden()
                    .opacity(if on { 1.0 } else { 0.75 })
                    .cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                        if *h { v.hovered = Some(id2.clone()) } else if v.hovered.as_deref() == Some(id2.as_str()) { v.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |v, _e: &ClickEvent, _w, cx| {
                        let cur = v.index.unwrap_or(0);
                        v.show(i, if i > cur { 1 } else { -1 }, cx);
                    }));
                if on {
                    cell = cell.border_2().border_color(t.accent);
                }
                if let Some(tm) = self.thumbs.get(p) {
                    cell = cell.child(div().size_full().p(px(inset)).child(img(tm.clone()).size_full().object_fit(ObjectFit::Cover).rounded(px(if on { 7.0 } else { 10.0 }))));
                }
                thumbs = thumbs.child(cell);
            }
            let bg = if fs { rgba(0x141414cc) } else { t.dialog };
            stage = stage.child(
                div()
                    .id("strip")
                    .absolute()
                    .left(px((sw - strip_w) / 2.0))
                    .top(px(strip_y))
                    .w(px(strip_w))
                    .h(px(strip_h))
                    .rounded(px(18.0))
                    .bg(bg)
                    .border_1()
                    .border_color(t.edge)
                    .p(px(7.0))
                    .on_hover(cx.listener(|v, h: &bool, _w, cx| {
                        v.strip_hover = *h;
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, _w, cx| cx.stop_propagation()))
                    .on_scroll_wheel(cx.listener(|_v, _e: &ScrollWheelEvent, _w, cx| cx.stop_propagation()))
                    .child(thumbs),
            );
        }

        // ── the title bar ────────────────────────────────────────────────
        let active = window.is_window_active();
        let mac = t.mac_buttons;
        let mut tools = div().flex().items_center().gap(px(2.0));
        let enabled = has && !self.home.show;
        let narrow = ww < 780.0;
        if narrow {
            // What fits stays, most useful first; the rest wait behind a "…".
            type Act = std::rc::Rc<dyn Fn(&mut Viewer, &mut Window, &mut Context<Viewer>)>;
            let items: Vec<(&'static str, &'static str, &'static str, bool, bool, bool, Act)> = vec![
                ("t_info", "info", "Info", self.info_open, false, false, std::rc::Rc::new(|v, _w, _c| v.info_open = !v.info_open)),
                ("t_trash", "trash", "Move to the bin", false, true, false, std::rc::Rc::new(|v, _w, c| v.trash_current(c))),
                ("t_cw", "rotateCw", "Turn right", false, false, false, std::rc::Rc::new(|v, _w, c| v.turn(90, c))),
                ("t_zin", "plus", "Zoom in", false, false, false, std::rc::Rc::new(|v, _w, _c| v.zoom_by(1.25, None, true))),
                ("t_zout", "minus", "Zoom out", false, false, false, std::rc::Rc::new(|v, _w, _c| v.zoom_by(0.8, None, true))),
                ("t_ccw", "rotateCw", "Turn left", false, false, true, std::rc::Rc::new(|v, _w, c| v.turn(-90, c))),
                ("t_copy", "file", "Copy the picture", false, false, false, std::rc::Rc::new(|v, _w, c| {
                    if let Some(p) = v.current().cloned() {
                        if backend::copy_image(&p) { v.say("Picture copied", c) }
                    }
                })),
                ("t_folder", "folder", "Show in the folder", false, false, false, std::rc::Rc::new(|v, _w, _c| {
                    if let Some(p) = v.current() { backend::show_in_folder(p) }
                })),
                ("t_wall", "monitor", "Set as the wallpaper", false, false, false, std::rc::Rc::new(|v, _w, c| {
                    if let Some(p) = v.current().cloned() {
                        v.say(if backend::set_wallpaper(&p) { "Set as the wallpaper" } else { "The shell isn't running" }, c);
                    }
                })),
                ("t_full", "eye", "Full screen", false, false, false, std::rc::Rc::new(|v, w, c| v.toggle_fullscreen(w, c))),
            ];
            let usable = |id: &str| id == "t_full" || enabled;
            let win_w = if mac { 0.0 } else { 3.0 * 34.0 };
            let avail = ww - 24.0 - win_w - 118.0 - if mac { 96.0 } else { 0.0 };
            let fit = ((avail / 34.0).floor() as usize).saturating_sub(1).min(items.len());
            let (shown, rest) = items.split_at(fit);
            // Back to the order they have across a wide bar.
            let order = ["t_zout", "t_zin", "t_ccw", "t_cw", "t_copy", "t_folder", "t_wall", "t_info", "t_trash", "t_full"];
            let mut shown: Vec<_> = shown.to_vec();
            shown.sort_by_key(|i| order.iter().position(|o| *o == i.0).unwrap_or(99));
            for (id, glyph, _label, checked, danger, mirrored, act) in shown {
                let act = act.clone();
                tools = tools.child(self.tool(id, glyph, usable(id), danger, checked && self.info_open || (checked && id != "t_info"), mirrored, cx, move |v, w, c| act(v, w, c)));
            }
            if !rest.is_empty() {
                tools = tools.child(self.tool("t_more", "m_more", true, false, self.more_open, false, cx, |v, _w, c| { v.more_open = !v.more_open; c.notify(); }));
            }
            self.more_items = rest.iter().map(|i| (i.0, i.2, i.6.clone(), usable(i.0))).collect();
            if !mac {
                tools = tools
                    .child(self.tool("t_min", "minus", true, false, false, false, cx, |_v, w, _c| w.minimize_window()))
                    .child(self.tool("t_max", "square", true, false, false, false, cx, |_v, w, _c| w.zoom_window()))
                    .child(self.tool("t_close", "x", true, true, false, false, cx, |_v, _w, c| c.quit()));
            }
        } else {
            self.more_open = false;
            self.more_items.clear();
        let enabled = has && !self.home.show;
        tools = tools
            .child(self.tool("t_zout", "minus", enabled, false, false, false, cx, |v, _w, _c| v.zoom_by(0.8, None, true)));
        let zt_over = self.hov("t_zoom");
        let zt_tint = self.springs.get("tint_t_zoom", if zt_over { 1.0 } else { 0.0 }, 220.0, 0.0) as f32;
        tools = tools.child(
            div().id("t_zoom").h(px(32.0)).px(px(9.0)).rounded(px(t.r_sm)).bg(with_alpha(t.hover, t.hover.a * zt_tint)).flex().items_center().cursor(CursorStyle::PointingHand)
                .text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink2).child(zoom_text)
                .on_hover(cx.listener(|v, h: &bool, _w, cx| {
                    if *h { v.hovered = Some("t_zoom".into()) } else if v.hov("t_zoom") { v.hovered = None }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, _w, cx| cx.stop_propagation()))
                .on_click(cx.listener(|v, _e: &ClickEvent, _w, cx| {
                    v.toggle_fit();
                    cx.notify();
                })),
        );
        let gap = |w: f32| div().w(px(w)).h(px(1.0)).flex_none();
        tools = tools
            .child(self.tool("t_zin", "plus", enabled, false, false, false, cx, |v, _w, _c| v.zoom_by(1.25, None, true)))
            .child(gap(8.0))
            .child(self.tool("t_ccw", "rotateCw", enabled, false, false, true, cx, |v, _w, c| v.turn(-90, c)))
            .child(self.tool("t_cw", "rotateCw", enabled, false, false, false, cx, |v, _w, c| v.turn(90, c)))
            .child(gap(8.0))
            .child(self.tool("t_copy", "file", enabled, false, false, false, cx, |v, _w, c| {
                if let Some(p) = v.current().cloned() {
                    if backend::copy_image(&p) { v.say("Picture copied", c) }
                }
            }))
            .child(self.tool("t_folder", "folder", enabled, false, false, false, cx, |v, _w, _c| {
                if let Some(p) = v.current() { backend::show_in_folder(p) }
            }))
            .child(self.tool("t_wall", "monitor", enabled, false, false, false, cx, |v, _w, c| {
                if let Some(p) = v.current().cloned() {
                    v.say(if backend::set_wallpaper(&p) { "Set as the wallpaper" } else { "The shell isn't running" }, c);
                }
            }))
            .child(self.tool("t_info", "info", enabled, false, self.info_open, false, cx, |v, _w, _c| v.info_open = !v.info_open))
            .child(self.tool("t_trash", "trash", enabled, true, false, false, cx, |v, _w, c| v.trash_current(c)))
            .child(gap(8.0))
            .child(self.tool("t_full", "eye", true, false, false, false, cx, |v, w, c| v.toggle_fullscreen(w, c)))
            .child(gap(6.0));
        if !mac {
            tools = tools
                .child(self.tool("t_min", "minus", true, false, false, false, cx, |_v, w, _c| w.minimize_window()))
                .child(self.tool("t_max", "square", true, false, false, false, cx, |_v, w, _c| w.zoom_window()))
                .child(self.tool("t_close", "x", true, true, false, false, cx, |_v, _w, c| c.quit()));
        }

        }

        // What the title may have: the window, less the tools and the rest of the left side.
        let tools_w = if narrow { 150.0 } else { 524.0 } - if mac { 96.0 } else { 0.0 };
        let name_max = (ww - 14.0 - 10.0 - 12.0 - tools_w - 80.0 - if mac { 63.0 } else { 0.0 }).max(40.0);
        let mut left = div().flex().items_center().gap(px(11.0)).flex_1().min_w_0().overflow_hidden();
        if mac {
            let over = self.hov("mac");
            let dots = [("x", t.accent, t.on_accent), ("minus", t.ink2, t.ground), ("square", t.ink3, t.ground)];
            let mut row = div().id("mac").relative().w(px(58.0)).h(px(30.0)).flex_none().mr(px(5.0))
                .on_hover(cx.listener(|v, h: &bool, _w, cx| {
                    if *h { v.hovered = Some("mac".into()) } else if v.hov("mac") { v.hovered = None }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, _w, cx| cx.stop_propagation()))
                .on_click(cx.listener(|_v, e: &ClickEvent, w, cx| {
                    let x = f32::from(e.position().x);
                    let _ = x;
                    cx.notify();
                    let _ = w;
                }));
            for (i, (g, c, ink)) in dots.into_iter().enumerate() {
                let id = format!("mac{i}");
                row = row.child(
                    div().id(SharedString::from(id)).absolute().left(px(i as f32 * 22.0)).top(px(8.0)).size(px(14.0)).rounded_full().bg(c).border_1().border_color(t.edge)
                        .flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(move |_v, _e: &ClickEvent, w, cx| match i {
                            0 => cx.quit(),
                            1 => w.minimize_window(),
                            _ => w.zoom_window(),
                        }))
                        .children(over.then(|| icons::icon(g, 8.0, ink, ink, true, false))),
                );
            }
            left = left.child(row);
        }
        if self.home.from_home && !self.home.show {
            left = left.child(self.tool("t_back", "chevronLeft", true, false, false, false, cx, |v, _w, c| v.go_home(c)));
        }
        left = left
            .child(div().w(px(3.0)).h(px(16.0)).flex_none().rounded(px(2.0)).bg(if active { t.accent } else { t.ink3 }))
            .child(icons::icon("image", 20.0, t.ink2, t.accent, false, false))
            .child(div().max_w(px(name_max)).flex_shrink().overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(name.clone()));
        if n > 1 && !self.home.show && ww >= 560.0 {
            left = left.child(div().flex_none().text_size(px(12.0)).text_color(t.ink3).child(format!("{} of {}", self.index.unwrap_or(0) + 1, n)));
        }

        let bar = div()
            .id("bar")
            .on_hover(cx.listener(|v, h: &bool, _w, cx| {
                v.bar_hover = *h;
                v.wake(cx);
            }))
            .absolute()
            .left_0()
            .top(px(bar_y))
            .w_full()
            .h(px(BAR))
            .flex()
            .items_center()
            .px(px(14.0))
            .pr(px(10.0))
            .gap(px(12.0))
            .border_b_1()
            .border_color(t.rule)
            .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, _w, _cx| {
                if e.click_count == 2 {
                    v.title_press = None;
                } else {
                    v.title_press = Some((f32::from(e.position.x), f32::from(e.position.y)));
                }
            }))
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, w, _cx| {
                if let (Some((px_, py_)), Some(MouseButton::Left)) = (v.title_press, e.pressed_button) {
                    if (f32::from(e.position.x) - px_).abs() >= 4.0 || (f32::from(e.position.y) - py_).abs() >= 4.0 {
                        v.title_press = None;
                        w.start_window_move();
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _e: &MouseUpEvent, _w, _cx| v.title_press = None))
            .on_click(cx.listener(|_v, e: &ClickEvent, w, _cx| {
                if e.click_count() == 2 {
                    w.zoom_window();
                }
            }))
            .child(left)
            .child(tools);

        // ── info ─────────────────────────────────────────────────────────
        let mut info_el = div().absolute().right_0().top(px(stage_top)).h(px(sh)).w(px(info_w)).overflow_hidden().border_l_1().border_color(t.rule);
        if let (Some(p), Some(l)) = (self.current().cloned(), self.cur().loaded.as_ref()) {
            let i = backend::info(&p);
            let mp = l.w as f64 * l.h as f64 / 1e6;
            let rows: Vec<(&str, String, bool)> = vec![
                ("Name", i.name.clone(), false),
                ("Dimensions", format!("{} × {}{}", l.w, l.h, if mp >= 0.1 { format!("  ·  {mp:.1} MP") } else { String::new() }), false),
                ("Size", kb_or_mb(i.bytes), false),
                ("Type", format!("{}{}", l.format, if l.animated { ", animated" } else { "" }), false),
                ("Modified", i.modified.clone(), false),
                ("Folder", i.folder.clone(), true),
            ];
            let mut col = div().absolute().left(px(20.0)).top(px(16.0)).w(px(240.0)).flex().flex_col().gap(px(14.0))
                .child(div().text_size(px(15.0)).line_height(px(18.0)).font_weight(FontWeight::BOLD).text_color(t.ink).child("Info"));
            for (k, v, copy) in rows {
                let hover = copy && self.hov("info_folder");
                // Wrapped anywhere, as the original does: a break allowed between any two characters.
                let spaced: String = v.chars().flat_map(|c| [c, '\u{200b}']).collect();
                let mut val = div().id(SharedString::from(format!("info_{k}"))).w(px(240.0)).text_size(px(14.0)).line_height(px(16.0)).text_color(if hover { t.accent } else { t.ink }).child(spaced);
                if copy {
                    let path = p.display().to_string();
                    val = val
                        .cursor(CursorStyle::PointingHand)
                        .on_hover(cx.listener(|v, h: &bool, _w, cx| {
                            if *h { v.hovered = Some("info_folder".into()) } else if v.hov("info_folder") { v.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |v, _e: &ClickEvent, _w, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
                            v.say("Path copied", cx);
                        }));
                }
                col = col.child(
                    div().flex().flex_col().gap(px(3.0))
                        .child(div().text_size(px(11.0)).line_height(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(k.to_uppercase()))
                        .child(val),
                );
            }
            info_el = info_el.child(col);
        }

        // ── a word about what just happened ──────────────────────────────
        let shown = self.toast.is_some();
        let toast_y = self.springs.get("toast_y", if shown { (wh - 34.0 - if strip_wanted { 96.0 } else { 24.0 }) as f64 } else { (wh + 10.0) as f64 }, 400.0, if shown { 0.8 } else { 0.0 }) as f32;
        let toast_text = self.toast_last.clone();
        let toast = div().absolute().left_0().w(px(sw)).top(px(toast_y)).flex().justify_center().child(
            div().h(px(34.0)).px(px(14.0)).rounded(px(17.0)).bg(t.dialog).border_1().border_color(t.edge).flex().items_center()
                .text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(toast_text),
        );

        let more_el = (self.more_open && !self.more_items.is_empty()).then(|| {
            let mut m = div().absolute().right(px(10.0)).top(px(stage_top - 2.0)).w(px(210.0)).rounded(px(t.r_sm + 4.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(6.0)).flex().flex_col().occlude();
            for (i, (id, label, act, ok)) in self.more_items.clone().into_iter().enumerate() {
                let hid = format!("more_{id}");
                let hid2 = hid.clone();
                m = m.child(
                    div().id(SharedString::from(hid.clone())).h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).flex().items_center().text_size(px(13.0)).text_color(t.ink).opacity(if ok { 1.0 } else { 0.4 })
                        .bg(if self.hov(&hid) && ok { t.hover } else { gpui::rgba(0) }).cursor(if ok { CursorStyle::PointingHand } else { CursorStyle::Arrow })
                        .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                            if *h { v.hovered = Some(hid2.clone()) } else if v.hovered.as_deref() == Some(hid2.as_str()) { v.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |v, _e: &ClickEvent, w, c| {
                            if ok {
                                v.more_open = false;
                                act(v, w, c);
                            }
                            c.notify();
                        }))
                        .child(label),
                );
                let _ = i;
            }
            m
        });
        let home_show = self.home.show;
        let home_el = home_show.then(|| self.home_stage(window, cx, ww, (wh - stage_top).max(1.0), stage_top));
        let home_el = home_el.map(IntoElement::into_any_element).unwrap_or_else(|| div().into_any_element());

        // The window's own colour: the sheet, or near black in full screen.
        let tint = self.springs.get("root_tint", if fs { 1.0 } else { 0.0 }, 300.0, 0.0) as f32;
        let bg = mix(t.sheet, rgb(0x0d0c0c), tint);

        // A moving picture needs a frame after each frame.
        let playing = self.slots.iter().any(|s| s.phase == Phase::Shown && s.loaded.as_ref().is_some_and(|l| l.animated));
        if playing || moving || self.springs.map.values().any(|(s, _)| s.moving) {
            window.request_animation_frame();
        }

        div()
            .id("root")
            .on_mouse_move(cx.listener(|v, _e: &MouseMoveEvent, _w, cx| v.wake(cx)))
            .key_context("Images")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| v.key(e, w, cx)))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(bg)
            .text_color(t.ink)
            .font_family("Inter")
            .child(if home_show { home_el } else { stage.into_any_element() })
            .child(info_el)
            .child(bar)
            .child(toast)
            .children(more_el)
    }
}

/// Vulkan's loader opens every driver it finds, and an NVIDIA one that has
/// nothing to drive still costs a couple of hundred milliseconds (and wakes the
/// card on a laptop). So when there is a Mesa GPU (AMD or Intel) the drivers
/// are narrowed to the matching ones, as the shell's own start script does.
/// Anything the user set themselves is left alone.
fn quick_vulkan() {
    if std::env::var_os("VK_DRIVER_FILES").is_some() || std::env::var_os("VK_ICD_FILENAMES").is_some() {
        return;
    }
    let mut want: Vec<&str> = Vec::new();
    let mut other = false;
    if let Ok(rd) = std::fs::read_dir("/sys/class/drm") {
        for e in rd.flatten() {
            if !e.file_name().to_string_lossy().starts_with("renderD") {
                continue;
            }
            let uevent = std::fs::read_to_string(e.path().join("device/uevent")).unwrap_or_default();
            match uevent.lines().find_map(|l| l.strip_prefix("DRIVER=")).unwrap_or("") {
                "amdgpu" | "radeon" => want.push("radeon_icd"),
                "i915" | "xe" => want.push("intel_icd"),
                _ => other = true,
            }
        }
    }
    // Only when a Mesa GPU is there to use; otherwise the loader's own choice stands.
    if want.is_empty() {
        let _ = other;
        return;
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let dirs = ["/usr/share/vulkan/icd.d".to_string(), "/etc/vulkan/icd.d".to_string(), "/usr/local/share/vulkan/icd.d".to_string(), format!("{home}/.local/share/vulkan/icd.d")];
    let mut found: Vec<String> = Vec::new();
    for d in &dirs {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.ends_with(".json") && want.iter().any(|w| n.starts_with(w)) {
                    found.push(e.path().display().to_string());
                }
            }
        }
    }
    if !found.is_empty() {
        found.sort();
        found.dedup();
        std::env::set_var("VK_DRIVER_FILES", found.join(":"));
    }
}

fn main() {
    START.get_or_init(Instant::now);
    quick_vulkan();
    mark("main");
    let mut files: Vec<PathBuf> = Vec::new();
    for a in std::env::args().skip(1) {
        if a.starts_with('-') {
            continue;
        }
        let a = a.strip_prefix("file://").map(str::to_string).unwrap_or(a);
        if let Ok(p) = std::fs::canonicalize(&a) {
            files.push(p);
        }
    }
    Application::new().with_assets(icons::Assets).run(move |cx: &mut App| {
        mark("application running");
        let bounds = Bounds::centered(None, size(px(1100.0), px(760.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_min_size: Some(size(px(300.0), px(300.0))),
                window_decorations: Some(WindowDecorations::Client),
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                app_id: Some("hyprshell-images".into()),
                ..Default::default()
            },
            |window, cx| {
                mark("window created");
                let v = cx.new(|cx| {
                    let mut v = Viewer::new(cx);
                    // Follow the theme: the palette file is looked at once a second.
                    cx.spawn(async move |this, cx| loop {
                        cx.background_executor().timer(Duration::from_millis(1000)).await;
                        let ok = this.update(cx, |v, cx| {
                            let m = theme::modified();
                            if m != v.theme_stamp {
                                v.theme_stamp = m;
                                v.theme = Theme::load();
                                cx.notify();
                            }
                        });
                        if ok.is_err() {
                            break;
                        }
                    })
                    .detach();
                    v
                });
                v.update(cx, |v, cx| {
                    if files.is_empty() {
                        v.go_home(cx);
                    } else {
                        v.open_many(files.clone(), cx);
                    }
                });
                window.focus(&v.read(cx).focus);
                // The title bar's mark follows whether the window has the keyboard.
                v.update(cx, |_v, cx| {
                    cx.observe_window_activation(window, |_v, _w, cx| cx.notify()).detach();
                });
                v
            },
        )
        .unwrap();
        cx.activate(true);
    });
}
