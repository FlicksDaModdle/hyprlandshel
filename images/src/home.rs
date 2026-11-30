//! The home page, as Windows Photos has it: every picture in the Pictures
//! folder, newest first, grouped by day, with the folders to narrow it down.
//! A click opens the viewer on that picture with the rest of the collection
//! in the filmstrip.

use crate::{backend, decode, Viewer};
use hyprshell_gpui_kit::icons;
use gpui::{
    div, img, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, ObjectFit, RenderImage, ScrollDelta,
    ScrollWheelEvent, SharedString, Window,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct Home {
    pub show: bool,
    /// The viewer was opened from here, so Esc and the back arrow return.
    pub from_home: bool,
    /// Path, modified (seconds), newest first.
    pub collection: Vec<(PathBuf, i64)>,
    pub scanned: bool,
    pub scanning: bool,
    /// Only pictures in this folder (its name), or all.
    pub filter: Option<String>,
    pub target: f32,
    pub big: HashMap<PathBuf, Arc<RenderImage>>,
    pub asked: HashSet<PathBuf>,
    pub inflight: usize,
    pub queue: VecDeque<PathBuf>,
    pub tz: i64,
}

const SIDE: f32 = 24.0;
const GAP: f32 = 6.0;
const HEAD_H: f32 = 40.0;
const TOP: f32 = 104.0;

/// Days since 1970-01-01 to (year, month, day).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];

fn day_label(day: i64, today: i64) -> String {
    match today - day {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=6 => WEEKDAYS[day.rem_euclid(7) as usize].into(),
        _ => {
            let (y, m, d) = civil(day);
            format!("{d} {} {y}", MONTHS[m as usize - 1])
        }
    }
}

fn walk(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, i64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if depth < 3 {
                walk(&p, depth + 1, out);
            }
        } else if backend::is_image(&p) {
            let m = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
            out.push((p, m));
        }
        if out.len() >= 20000 {
            return;
        }
    }
}

fn pictures_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    // The user's own setting, when there is one.
    let cfg = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
    if let Ok(s) = std::fs::read_to_string(format!("{cfg}/user-dirs.dirs")) {
        for l in s.lines() {
            if let Some(v) = l.strip_prefix("XDG_PICTURES_DIR=") {
                return PathBuf::from(v.trim().trim_matches('"').replace("$HOME", &home));
            }
        }
    }
    PathBuf::from(format!("{home}/Pictures"))
}

impl Viewer {
    pub fn go_home(&mut self, cx: &mut Context<Self>) {
        self.home.show = true;
        self.home.from_home = false;
        self.scan(cx);
        cx.notify();
    }

    pub fn scan(&mut self, cx: &mut Context<Self>) {
        if self.home.scanning {
            return;
        }
        self.home.scanning = true;
        cx.spawn(async move |this, cx| {
            let (list, tz) = cx
                .background_executor()
                .spawn(async move {
                    let mut v = Vec::new();
                    walk(&pictures_dir(), 0, &mut v);
                    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    // Local time: the offset from UTC, as `date` says it.
                    let tz = std::process::Command::new("date").arg("+%z").output().ok().and_then(|o| {
                        let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                        let sign = if s.starts_with('-') { -1 } else { 1 };
                        let n: i64 = s.trim_start_matches(['+', '-']).parse().ok()?;
                        Some(sign * ((n / 100) * 3600 + (n % 100) * 60))
                    });
                    (v, tz.unwrap_or(0))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.home.collection = list;
                v.home.tz = tz;
                v.home.scanned = true;
                v.home.scanning = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// What the home page shows: the collection, narrowed to a folder if one is chosen.
    fn shown(&self) -> Vec<(PathBuf, i64)> {
        match &self.home.filter {
            None => self.home.collection.clone(),
            Some(f) => self.home.collection.iter().filter(|(p, _)| p.parent().and_then(|d| d.file_name()).is_some_and(|n| n.to_string_lossy() == f.as_str())).cloned().collect(),
        }
    }

    pub fn open_from_home(&mut self, list: Vec<PathBuf>, at: usize, cx: &mut Context<Self>) {
        self.files = list;
        self.home.show = false;
        self.home.from_home = true;
        self.show(at, 0, cx);
    }

    fn pump_big(&mut self, cx: &mut Context<Self>) {
        while self.home.inflight < 5 {
            let Some(p) = self.home.queue.pop_front() else { break };
            if self.home.big.contains_key(&p) {
                continue;
            }
            self.home.inflight += 1;
            let q = p.clone();
            cx.spawn(async move |this, cx| {
                let t = cx.background_executor().spawn(async move { decode::thumb(&q, 320) }).await;
                let _ = this.update(cx, |v, cx| {
                    v.home.inflight -= 1;
                    if let Some(t) = t {
                        v.home.big.insert(p, t);
                    }
                    v.pump_big(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn want_big(&mut self, visible: Vec<PathBuf>, cx: &mut Context<Self>) {
        // Those on screen first; far-off ones let go when there are many.
        let keep: HashSet<&PathBuf> = visible.iter().collect();
        if self.home.big.len() > 500 {
            self.home.big.retain(|p, _| keep.contains(p));
            self.home.asked.retain(|p| keep.contains(p));
        }
        self.home.queue.retain(|p| keep.contains(p));
        for p in visible {
            if !self.home.big.contains_key(&p) && self.home.asked.insert(p.clone()) {
                self.home.queue.push_back(p);
            }
        }
        self.pump_big(cx);
    }

    fn home_wheel(&mut self, e: &ScrollWheelEvent, max: f32, cx: &mut Context<Self>) {
        let dy = match e.delta {
            ScrollDelta::Lines(l) => l.y * 50.0,
            ScrollDelta::Pixels(p) => f32::from(p.y),
        };
        self.home.target = (self.home.target - dy).clamp(0.0, max.max(0.0));
        cx.notify();
    }

    /// The home page, filling the stage.
    pub fn home_stage(&mut self, window: &mut Window, cx: &mut Context<Self>, sw: f32, sh: f32, stage_top: f32) -> impl IntoElement {
        let t = self.theme;
        let _ = window;
        let shown = self.shown();

        // The day each picture belongs to, in local time.
        let today = (SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + self.home.tz).div_euclid(86400);
        let days: Vec<i64> = shown.iter().map(|(_, m)| (m + self.home.tz).div_euclid(86400)).collect();

        // Layout: a heading per day, then rows of tiles.
        let avail = (sw - SIDE * 2.0).max(100.0);
        let cols = (((avail + GAP) / (170.0 + GAP)).floor() as usize).max(2);
        let tile = (avail - GAP * (cols as f32 - 1.0)) / cols as f32;
        enum Row {
            Head(String, usize),
            Tiles(usize, usize),
        }
        let mut rows: Vec<(f32, f32, Row)> = Vec::new();
        let mut y = 0.0;
        let mut i = 0;
        while i < shown.len() {
            let day = days[i];
            let mut j = i;
            while j < shown.len() && days[j] == day {
                j += 1;
            }
            rows.push((y, HEAD_H, Row::Head(day_label(day, today), j - i)));
            y += HEAD_H;
            let mut k = i;
            while k < j {
                let e = (k + cols).min(j);
                rows.push((y, tile + GAP, Row::Tiles(k, e)));
                y += tile + GAP;
                k = e;
            }
            y += 10.0;
            i = j;
        }
        let view_h = (sh - TOP).max(1.0);
        let max_scroll = (y + 16.0 - view_h).max(0.0);
        self.home.target = self.home.target.clamp(0.0, max_scroll);
        let scroll = self.springs.get("home_scroll", self.home.target as f64, 200.0, 0.0) as f32;

        let mut visible_paths = Vec::new();
        let mut content = div().absolute().left_0().top(px(TOP)).w(px(sw)).h(px(view_h)).overflow_hidden();
        for (ry, rh, row) in &rows {
            if ry + rh < scroll - 160.0 || *ry > scroll + view_h + 160.0 {
                continue;
            }
            match row {
                Row::Head(label, n) => {
                    content = content.child(
                        div().absolute().left(px(SIDE)).top(px(ry - scroll)).h(px(HEAD_H)).flex().items_end().gap(px(10.0)).pb(px(8.0))
                            .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(label.clone()))
                            .child(div().text_size(px(12.0)).text_color(t.ink3).child(format!("{n}"))),
                    );
                }
                Row::Tiles(a, b) => {
                    for idx in *a..*b {
                        let (p, _) = &shown[idx];
                        let c = (idx - a) as f32;
                        let x = SIDE + c * (tile + GAP);
                        let id = format!("hp{idx}");
                        let over = self.hov(&id);
                        visible_paths.push(p.clone());
                        let list: Vec<PathBuf> = shown.iter().map(|(p, _)| p.clone()).collect();
                        let id2 = id.clone();
                        let mut cell = div()
                            .id(SharedString::from(id.clone()))
                            .absolute()
                            .left(px(x))
                            .top(px(ry - scroll))
                            .size(px(tile))
                            .rounded(px(10.0))
                            .bg(t.hover)
                            .overflow_hidden()
                            .cursor(CursorStyle::PointingHand)
                            .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                                if *h { v.hovered = Some(id2.clone()) } else if v.hovered.as_deref() == Some(id2.as_str()) { v.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |v, _e: &ClickEvent, _w, cx| v.open_from_home(list.clone(), idx, cx)));
                        if let Some(im) = self.home.big.get(p) {
                            cell = cell.child(img(im.clone()).size_full().object_fit(ObjectFit::Cover).rounded(px(10.0)));
                        }
                        if over {
                            cell = cell.child(div().absolute().size_full().bg(gpui::rgba(0xffffff18)).border_2().border_color(t.accent).rounded(px(10.0)));
                        }
                        content = content.child(cell);
                    }
                }
            }
        }
        self.want_big(visible_paths, cx);

        // The scroll bar.
        if max_scroll > 0.0 {
            let bar_h = (view_h * view_h / (y + 16.0)).max(36.0);
            let bar_y = TOP + (view_h - bar_h) * (scroll / max_scroll);
            content = content.child(div().absolute().left(px(sw - 8.0)).top(px(bar_y - TOP)).w(px(4.0)).h(px(bar_h)).rounded_full().bg(t.sel));
        }

        // The header: the title, the folders, Open.
        let mut folders: Vec<String> = Vec::new();
        for (p, _) in &self.home.collection {
            if let Some(n) = p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()) {
                if !folders.contains(&n) {
                    folders.push(n);
                }
            }
        }
        folders.truncate(8);
        let chip = |label: String, on: bool, id: String, filter: Option<String>, cx: &mut Context<Self>| {
            let over = self.hov(&id);
            let id2 = id.clone();
            div()
                .id(SharedString::from(id))
                .h(px(30.0))
                .px(px(14.0))
                .rounded_full()
                .flex()
                .items_center()
                .bg(if on { t.accent } else if over { t.sel } else { t.hover })
                .text_color(if on { t.on_accent } else { t.ink })
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .cursor(CursorStyle::PointingHand)
                .on_hover(cx.listener(move |v, h: &bool, _w, cx| {
                    if *h { v.hovered = Some(id2.clone()) } else if v.hovered.as_deref() == Some(id2.as_str()) { v.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |v, _e: &ClickEvent, _w, cx| {
                    v.home.filter = filter.clone();
                    v.home.target = 0.0;
                    cx.notify();
                }))
                .child(label)
        };
        let mut chips = div().flex().items_center().gap(px(8.0)).child(chip("All photos".into(), self.home.filter.is_none(), "hc_all".into(), None, cx));
        for (i, f) in folders.iter().enumerate() {
            chips = chips.child(chip(f.clone(), self.home.filter.as_deref() == Some(f.as_str()), format!("hc{i}"), Some(f.clone()), cx));
        }
        let open_over = self.hov("hc_open");
        let header = div().absolute().left_0().top_0().w(px(sw)).h(px(TOP)).px(px(SIDE)).pt(px(18.0)).flex().flex_col().gap(px(14.0))
            .child(
                div().flex().items_baseline().gap(px(12.0))
                    .child(div().text_size(px(26.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Photos"))
                    .child(div().text_size(px(13.0)).text_color(t.ink3).child(if self.home.scanned { format!("{} pictures", shown.len()) } else { "Looking…".into() }))
                    .child(div().flex_1())
                    .child(
                        div().id("hc_open").h(px(32.0)).px(px(16.0)).rounded_full().flex().items_center().gap(px(8.0))
                            .bg(if open_over { t.sel } else { t.hover }).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).cursor(CursorStyle::PointingHand)
                            .on_hover(cx.listener(|v, h: &bool, _w, cx| {
                                if *h { v.hovered = Some("hc_open".into()) } else if v.hov("hc_open") { v.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(|v, _e: &ClickEvent, _w, cx| v.pick(cx)))
                            .child(icons::icon("folder", 16.0, t.ink2, t.accent, false, false))
                            .child("Open…"),
                    ),
            )
            .child(chips);

        let mut stage = div()
            .id("home")
            .absolute()
            .left_0()
            .top(px(stage_top))
            .w(px(sw))
            .h(px(sh))
            .overflow_hidden()
            .on_scroll_wheel(cx.listener(move |v, e: &ScrollWheelEvent, _w, cx| v.home_wheel(e, max_scroll, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|_v, _e, _w, _cx| {}))
            .child(content)
            .child(header);
        if self.home.scanned && shown.is_empty() {
            stage = stage.child(
                div().absolute().left_0().top(px(TOP)).w(px(sw)).h(px(view_h)).flex().flex_col().items_center().justify_center().gap(px(10.0))
                    .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("No pictures yet"))
                    .child(div().text_size(px(13.0)).text_color(t.ink3).child("Pictures in your Pictures folder show up here. Use Open… to look at one from anywhere.")),
            );
        }
        stage
    }
}
