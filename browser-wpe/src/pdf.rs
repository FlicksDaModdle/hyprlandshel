//! The PDF viewer: a tab of its own, drawn with PdfCraft's renderer (through `pdf-core`). Pages scroll
//! in one column; text can be selected and copied, found, and links followed; a sidebar holds the
//! pages and the outline; the colours can be dark or sepia; locked files ask for their password.

use crate::{icons, quick, swap_rb, theme, Browser, Tab};
use gpui::{canvas, div, img, point, prelude::*, px, Bounds, ClickEvent, Context, CursorStyle, Entity, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, RenderImage, ScrollHandle, SharedString, Window};
use hyprshell_gpui_kit::input::{InputEvent, TextInput};
use pdf_core::{render as pc, Hit, OutlineRow, Reply, Req};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

const PX_PER_PT: f32 = 96.0 / 72.0;
const GAP: f32 = 12.0;
const TOOLBAR_H: f32 = 44.0;
const SIDE_W: f32 = 200.0;
const THUMB_W: f32 = 132.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Fit {
    Width,
    Page,
    Free,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Light,
    Dark,
    Sepia,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Pages,
    Outline,
}

struct Drag {
    page: usize,
    anchor: usize,
    moved: bool,
    count: u8,
    down: (f32, f32),
}

pub struct PdfView {
    pub tab: u64,
    pub path: String,
    pub uri: String,
    tx: Sender<Req>,
    ready: bool,
    failed: Option<String>,
    sizes: Vec<(f32, f32)>,
    infos: Vec<pc::PageInfo>,
    links: Vec<pc::Link>,
    outline: Vec<OutlineRow>,
    images: HashMap<usize, Arc<RenderImage>>,
    thumbs: HashMap<usize, Arc<RenderImage>>,
    asked: HashSet<(usize, i32)>,
    asked_thumb: HashSet<(usize, i32)>,
    texts: HashMap<usize, Arc<pc::PageText>>,
    asked_text: HashSet<usize>,
    zoom: f32,
    fit: Fit,
    gen: i32,
    scroll: ScrollHandle,
    side_scroll: ScrollHandle,
    bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    sel: Option<(usize, usize, usize)>,
    drag: Option<Drag>,
    click: (Instant, usize, f32, f32, u8),
    hits: Vec<Hit>,
    cur_hit: usize,
    search_id: i32,
    searching: bool,
    pub find_open: bool,
    pub find: Entity<TextInput>,
    side: Option<Side>,
    look: Look,
    password: Option<(bool, Entity<TextInput>)>,
    current: usize,
}

fn to_image(w: u32, h: u32, rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    let mut im = image::RgbaImage::from_raw(w, h, rgba)?;
    swap_rb(&mut im);
    Some(Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(image::Frame::new(im), 1))))
}

impl PdfView {
    /// What takes the keyboard when the viewer asks for it: the password, or the find field.
    pub fn focus_target(&self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        if let Some((_, input)) = &self.password {
            return Some(input.read(cx).focus_handle.clone());
        }
        self.find_open.then(|| self.find.read(cx).focus_handle.clone())
    }

    fn k(&self) -> f32 {
        self.zoom * PX_PER_PT
    }

    fn page_top(&self, page: usize) -> f32 {
        let k = self.k();
        GAP + self.sizes.iter().take(page).map(|s| s.1 * k + GAP).sum::<f32>()
    }

    /// The page at a distance down the column.
    fn page_at(&self, y: f32) -> usize {
        let k = self.k();
        let mut top = GAP;
        for (i, s) in self.sizes.iter().enumerate() {
            top += s.1 * k + GAP;
            if y < top {
                return i;
            }
        }
        self.sizes.len().saturating_sub(1)
    }

    fn viewport(&self) -> (f32, f32) {
        let b = self.scroll.bounds();
        (f32::from(b.size.width), f32::from(b.size.height))
    }

    fn offset_y(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    fn scroll_to(&self, page: usize, y_pt: f32) {
        let (_, vh) = self.viewport();
        let y = self.page_top(page) + y_pt * self.k() - vh / 3.0;
        self.scroll.set_offset(point(px(0.0), px(-y.max(0.0))));
    }

    fn hit_rects(&self, page: usize) -> Vec<([f32; 4], bool)> {
        let mut out = vec![];
        for (i, h) in self.hits.iter().enumerate() {
            if h.page == page {
                for r in &h.rects {
                    out.push((*r, i == self.cur_hit));
                }
            }
        }
        out
    }

    fn sel_rects(&self, page: usize) -> Vec<[f32; 4]> {
        match self.sel {
            Some((p, a, b)) if p == page => self.texts.get(&page).map(|t| t.line_rects(a..b + 1)).unwrap_or_default(),
            _ => vec![],
        }
    }

    fn selected_text(&self) -> Option<String> {
        let (page, a, b) = self.sel?;
        let t = self.texts.get(&page)?;
        Some(t.text_of(a..b + 1)).filter(|s| !s.trim().is_empty())
    }
}

impl Browser {
    /// Open a PDF that is on disk in a tab of its own. The tab the page led from, if it shows nothing,
    /// makes room for it.
    pub fn open_pdf_tab(&mut self, origin: u64, path: String, uri: String, cx: &mut Context<Self>) {
        let t = self.theme;
        // The origin tab shows nothing of use when it was a blank or new tab that went straight to the file.
        let replace = self.tabs.iter().find(|x| x.id == origin).is_some_and(|x| !x.internal && (x.uri.is_empty() || x.uri == "about:blank" || x.uri == uri || crate::web::is_newtab(&x.uri)));
        let id = crate::windows::next_tab_id();
        let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let name = match name.split_once('-') { Some((d, n)) if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) => n.to_string(), _ => name };
        let at = self.tabs.iter().position(|x| x.id == origin).map(|i| i + 1).unwrap_or(self.tabs.len());
        self.tabs.insert(at, Tab { pdf: true, page: 0, audio: false, muted: false, private: false, internal: true, id, pinned: false, crashed: false, lazy: false, image_uri: None, selection: false, title: name, uri: uri.clone(), loading: true, progress: 0.0, back: false, fwd: false, image: None, link: None, editable: false, zoom: 1.0, sent: Rc::new(std::cell::Cell::new((0, 0, 0))), seen: std::time::Instant::now(), group: None, blocked: vec![] });
        let (tx, rx) = std::sync::mpsc::channel();
        let (rtx, mut rrx) = futures::channel::mpsc::unbounded::<Reply>();
        let p = std::path::PathBuf::from(&path);
        std::thread::spawn(move || {
            pdf_core::pdf_worker(p, rx, move |r| {
                let _ = rtx.unbounded_send(r);
            })
        });
        let find = cx.new(|cx| TextInput::new(cx, "Find in document", t.ink, t.ink3, t.accent, 13.0));
        cx.subscribe(&find, move |b: &mut Browser, _i, ev: &InputEvent, cx| match ev {
            InputEvent::Change => b.pdf_search(id, cx),
            InputEvent::Enter => b.pdf_step(id, 1, cx),
            _ => {}
        })
        .detach();
        self.pdfs.insert(
            id,
            PdfView {
                tab: id,
                path,
                uri,
                tx,
                ready: false,
                failed: None,
                sizes: vec![],
                infos: vec![],
                links: vec![],
                outline: vec![],
                images: HashMap::new(),
                thumbs: HashMap::new(),
                asked: HashSet::new(),
                asked_thumb: HashSet::new(),
                texts: HashMap::new(),
                asked_text: HashSet::new(),
                zoom: 1.0,
                fit: Fit::Width,
                gen: 1,
                scroll: ScrollHandle::new(),
                side_scroll: ScrollHandle::new(),
                bounds: Rc::new(RefCell::new(HashMap::new())),
                sel: None,
                drag: None,
                click: (Instant::now(), usize::MAX, 0.0, 0.0, 0),
                hits: vec![],
                cur_hit: 0,
                search_id: 0,
                searching: false,
                find_open: false,
                find,
                side: None,
                look: Look::Light,
                password: None,
                current: 0,
            },
        );
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(r) = rrx.next().await {
                if this.update(cx, |b: &mut Browser, cx| b.pdf_reply(id, r, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        self.select(id, cx);
        if replace {
            self.close_tab(origin, cx);
        }
        cx.notify();
    }

    pub fn close_pdf(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(p) = self.pdfs.remove(&id) {
            for (_, i) in p.images.into_iter().chain(p.thumbs) {
                self.drop_image(i, cx);
            }
        }
    }

    pub fn pdf_current(&self) -> bool {
        self.pdfs.contains_key(&self.current)
    }

    fn pdf_reply(&mut self, id: u64, r: Reply, cx: &mut Context<Self>) {
        let t = self.theme;
        let Some(p) = self.pdfs.get_mut(&id) else { return };
        match r {
            Reply::Failed(e) => p.failed = Some(e),
            Reply::NeedsPassword { wrong } => {
                let input = cx.new(|cx| TextInput::new(cx, "Password", t.ink, t.ink3, t.accent, 13.0).secret());
                cx.subscribe(&input, move |b: &mut Browser, i, ev: &InputEvent, cx| {
                    if let InputEvent::Enter = ev {
                        let text = i.read(cx).text();
                        b.pdf_submit_password(id, text, cx);
                    }
                })
                .detach();
                p.password = Some((wrong, input));
                self.want_pdf_focus = true;
            }
            Reply::Opened { sizes } => {
                p.sizes = sizes;
                p.ready = true;
                p.password = None;
                if let Some(tab) = self.tabs.iter_mut().find(|x| x.id == id) {
                    tab.loading = false;
                }
            }
            Reply::Info { pages, links, outline } => {
                p.infos = pages;
                p.links = links;
                p.outline = outline;
            }
            Reply::Rendered { page, gen, w, h, rgba } => {
                if gen != p.gen {
                    return;
                }
                if let Some(im) = to_image(w, h, rgba) {
                    let old = p.images.insert(page, im);
                    // Pages far from the one in view let their pixels go.
                    let cur = p.current;
                    let far: Vec<usize> = p.images.keys().copied().filter(|k| k.abs_diff(cur) > 6).collect();
                    let mut dead: Vec<Arc<RenderImage>> = far.into_iter().filter_map(|k| p.images.remove(&k)).collect();
                    dead.extend(old);
                    for d in dead {
                        self.drop_image(d, cx);
                    }
                }
            }
            Reply::Thumb { page, w, h, rgba } => {
                if let Some(im) = to_image(w, h, rgba) {
                    let old = p.thumbs.insert(page, im);
                    let cur = p.current;
                    let far: Vec<usize> = p.thumbs.keys().copied().filter(|k| k.abs_diff(cur) > 30).collect();
                    let mut dead: Vec<Arc<RenderImage>> = far.into_iter().filter_map(|k| p.thumbs.remove(&k)).collect();
                    dead.extend(old);
                    for d in dead {
                        self.drop_image(d, cx);
                    }
                }
            }
            Reply::Text { page, text } => {
                p.texts.insert(page, text);
            }
            Reply::Found { id: sid, hits, done } => {
                if sid != p.search_id {
                    return;
                }
                let first = p.hits.is_empty() && !hits.is_empty();
                p.hits.extend(hits);
                p.searching = !done;
                if first {
                    p.cur_hit = 0;
                    if let Some(h) = p.hits.first() {
                        p.scroll_to(h.page, h.rects.first().map(|r| r[1]).unwrap_or(0.0));
                    }
                }
            }
        }
        cx.notify();
    }

    fn pdf_submit_password(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
        if let Some(p) = self.pdfs.get_mut(&id) {
            p.password = None;
            let _ = p.tx.send(Req::Password(text));
        }
        cx.notify();
    }

    fn pdf_search(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(p) = self.pdfs.get_mut(&id) else { return };
        let q = p.find.read(cx).text().trim().to_string();
        p.hits.clear();
        p.cur_hit = 0;
        p.search_id += 1;
        p.searching = !q.is_empty();
        if !q.is_empty() {
            let _ = p.tx.send(Req::Search { query: q, id: p.search_id });
        }
        cx.notify();
    }

    fn pdf_step(&mut self, id: u64, d: i32, cx: &mut Context<Self>) {
        let Some(p) = self.pdfs.get_mut(&id) else { return };
        let n = p.hits.len() as i32;
        if n == 0 {
            return;
        }
        p.cur_hit = (p.cur_hit as i32 + d).rem_euclid(n) as usize;
        if let Some(h) = p.hits.get(p.cur_hit) {
            p.scroll_to(h.page, h.rects.first().map(|r| r[1]).unwrap_or(0.0));
        }
        cx.notify();
    }

    pub fn pdf_open_find(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.pdfs.get_mut(&self.current) {
            p.find_open = true;
            self.want_pdf_focus = true;
        }
        cx.notify();
    }

    fn pdf_copy(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.pdfs.get(&self.current).and_then(|p| p.selected_text()) else { return };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.say("Copied", cx);
    }

    fn pdf_look(&mut self, cx: &mut Context<Self>) {
        let cur = self.current;
        let Some(p) = self.pdfs.get_mut(&cur) else { return };
        p.look = match p.look {
            Look::Light => Look::Dark,
            Look::Dark => Look::Sepia,
            Look::Sepia => Look::Light,
        };
        let colors = match p.look {
            Look::Dark => pc::ReadingColors::WHITE_ON_BLACK,
            Look::Sepia => pc::ReadingColors::parse("custom", Some("#43362a"), Some("#f1e6cf"), None, None).unwrap_or_default(),
            Look::Light => pc::ReadingColors::default(),
        };
        let _ = p.tx.send(Req::Colors(colors));
        p.gen += 1;
        p.thumbs.clear();
        p.asked_thumb.clear();
        cx.notify();
    }

    pub fn pdf_zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        if let Some(p) = self.pdfs.get_mut(&self.current) {
            p.zoom = if factor == 0.0 { 1.0 } else { (p.zoom * factor).clamp(0.25, 5.0) };
            p.fit = Fit::Free;
            p.gen += 1;
        }
        cx.notify();
    }

    fn pdf_fit(&mut self, fit: Fit, cx: &mut Context<Self>) {
        if let Some(p) = self.pdfs.get_mut(&self.current) {
            p.fit = fit;
        }
        cx.notify();
    }

    fn pdf_goto(&mut self, page: usize, cx: &mut Context<Self>) {
        if let Some(p) = self.pdfs.get(&self.current) {
            p.scroll_to(page.min(p.sizes.len().saturating_sub(1)), 0.0);
            // The top of the page, not a third of the way down.
            let y = p.page_top(page.min(p.sizes.len().saturating_sub(1)));
            p.scroll.set_offset(point(px(0.0), px(-(y - GAP).max(0.0))));
        }
        cx.notify();
    }

    /// Send the file to the printer system (CUPS), when there is one.
    pub fn pdf_print(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.pdfs.get(&self.current) else { return };
        match std::process::Command::new("lp").arg(&p.path).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status() {
            Ok(st) if st.success() => self.say("Sent to the printer", cx),
            Ok(_) => self.say("The printer system didn't take it. Is a printer set up?", cx),
            Err(_) => self.say("No print system found (install CUPS to print)", cx),
        }
    }

    fn pdf_save(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.pdfs.get(&self.current) else { return };
        let name = std::path::Path::new(&p.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let name = match name.split_once('-') { Some((d, n)) if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) => n.to_string(), _ => name };
        let dir = {
            let d = self.prefs.downloads_dir();
            std::path::PathBuf::from(d)
        };
        let _ = std::fs::create_dir_all(&dir);
        let mut dest = dir.join(&name);
        let mut n = 1;
        while dest.exists() {
            dest = dir.join(format!("{} ({n}).pdf", name.trim_end_matches(".pdf")));
            n += 1;
        }
        match std::fs::copy(&p.path, &dest) {
            Ok(_) => self.say(&format!("Saved to {}", dest.display()), cx),
            Err(_) => self.say("Couldn't save the file", cx),
        }
    }

    /// Keys while a PDF is in view: true when this took it.
    pub fn pdf_key(&mut self, key: &str, ctrl: bool, shift: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let cur = self.current;
        let Some(p) = self.pdfs.get_mut(&cur) else { return false };
        if p.password.is_some() {
            return false;
        }
        if key == "escape" && p.find_open {
            p.find_open = false;
            self.want_page = true;
            cx.notify();
            return true;
        }
        let (_, vh) = p.viewport();
        let by = |p: &PdfView, dy: f32| {
            let y = (p.offset_y() + dy).max(0.0);
            p.scroll.set_offset(point(px(0.0), px(-y)));
        };
        match (ctrl, key) {
            (true, "c") => self.pdf_copy(cx),
            (true, "a") => {
                if let Some(p) = self.pdfs.get_mut(&cur) {
                    let page = p.current;
                    if let Some(n) = p.texts.get(&page).map(|t| t.glyphs.len()).filter(|n| *n > 0) {
                        p.sel = Some((page, 0, n - 1));
                    }
                }
            }
            (false, "down") => by(p, 60.0),
            (false, "up") => by(p, -60.0),
            (false, "pagedown") | (false, "space") if !shift => by(p, vh * 0.9),
            (false, "pageup") | (false, "space") => by(p, -vh * 0.9),
            (false, "home") => by(p, -1e9),
            (false, "end") => by(p, 1e9),
            (false, "f3") => self.pdf_step(cur, if shift { -1 } else { 1 }, cx),
            (false, "right") => {
                let c = p.current + 1;
                self.pdf_goto(c, cx)
            }
            (false, "left") => {
                let c = p.current.saturating_sub(1);
                self.pdf_goto(c, cx)
            }
            _ => return false,
        }
        let _ = window;
        cx.notify();
        true
    }

    // ── the mouse ───────────────────────────────────────────────────────

    /// Which page a point of the window is on, and where on it in points.
    fn pdf_locate(&self, pos: gpui::Point<Pixels>, clamp: bool) -> Option<(usize, f32, f32)> {
        let p = self.pdfs.get(&self.current)?;
        let k = p.k();
        let bounds = p.bounds.borrow();
        let mut best: Option<(usize, f32)> = None;
        for (page, b) in bounds.iter() {
            if b.contains(&pos) {
                return Some((*page, f32::from(pos.x - b.origin.x) / k, f32::from(pos.y - b.origin.y) / k));
            }
            let d = if pos.y < b.origin.y { f32::from(b.origin.y - pos.y) } else { f32::from(pos.y - b.bottom()).max(0.0) };
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((*page, d));
            }
        }
        if !clamp {
            return None;
        }
        let (page, _) = best?;
        let b = bounds.get(&page)?;
        Some((page, f32::from(pos.x - b.origin.x) / k, f32::from(pos.y - b.origin.y) / k))
    }

    fn pdf_down(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some((page, x, y)) = self.pdf_locate(e.position, false) else { return };
        let Some(p) = self.pdfs.get_mut(&self.current) else { return };
        let count = {
            let c = &mut p.click;
            let again = c.0.elapsed() < Duration::from_millis(450) && c.1 == page && (c.2 - x).abs() < 4.0 && (c.3 - y).abs() < 4.0;
            let n = if again { c.4 % 3 + 1 } else { 1 };
            *c = (Instant::now(), page, x, y, n);
            n
        };
        p.sel = None;
        p.drag = None;
        if let Some(t) = p.texts.get(&page).cloned() {
            if let Some(i) = t.nearest(x, y) {
                let range = match count {
                    2 => t.word_at(i),
                    3 => t.line_at(i),
                    _ => None,
                };
                if let Some((a, b)) = range {
                    p.sel = Some((page, a, b));
                }
                p.drag = Some(Drag { page, anchor: i, moved: false, count, down: (x, y) });
            }
        }
        cx.notify();
    }

    fn pdf_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some((page, x, y)) = self.pdf_locate(e.position, true) else { return };
        let Some(p) = self.pdfs.get_mut(&self.current) else { return };
        let Some(d) = p.drag.as_mut() else { return };
        if d.page != page || d.count != 1 {
            return;
        }
        if !d.moved && (d.down.0 - x).abs() + (d.down.1 - y).abs() < 3.0 {
            return;
        }
        d.moved = true;
        let anchor = d.anchor;
        if let Some(h) = p.texts.get(&page).and_then(|t| t.nearest(x, y)) {
            p.sel = Some((page, anchor.min(h), anchor.max(h)));
        }
        cx.notify();
    }

    fn pdf_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(p) = self.pdfs.get_mut(&self.current) else { return };
        let Some(d) = p.drag.take() else { return };
        if d.moved || d.count != 1 {
            return;
        }
        let Some((page, x, y)) = self.pdf_locate(e.position, false) else { return };
        let Some(p) = self.pdfs.get(&self.current) else { return };
        let target = p.infos.get(page).and_then(|info| {
            let [ux, uy] = info.view_to_user(x, y);
            p.links.iter().find(|l| l.page == page && l.contains(ux, uy)).map(|l| l.target.clone())
        });
        match target {
            Some(pc::LinkTarget::Page(to, _)) => self.pdf_goto(to, cx),
            Some(pc::LinkTarget::Uri(u)) if u.starts_with("http") => self.new_tab(Some(u), cx),
            _ => {}
        }
    }

    // ── the picture ─────────────────────────────────────────────────────

    fn pdf_btn(&mut self, id: String, label: &str, on: bool, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let hid: SharedString = id.into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        div().id(hid).h(px(28.0)).px(px(12.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
            .bg(if on { t.sel } else if over { t.hover } else { gpui::rgba(0) })
            .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if on { t.ink } else { t.ink2 })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    pub fn pdf_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let tab = self.current;
        let sf = window.scale_factor();
        let ww = f32::from(window.viewport_size().width);
        let Some(p) = self.pdfs.get_mut(&tab) else { return div().into_any_element() };

        // Fit, then what is in view is asked for.
        let side_w = if p.side.is_some() { SIDE_W } else { 0.0 };
        let (mut vw, vh) = p.viewport();
        if vw < 50.0 {
            vw = ww - side_w;
        }
        if p.ready && !p.sizes.is_empty() && p.fit != Fit::Free && vw > 50.0 {
            let maxw = p.sizes.iter().map(|s| s.0).fold(1.0, f32::max);
            let width_fit = (vw - 56.0) / (maxw * PX_PER_PT);
            let want = match p.fit {
                Fit::Page => width_fit.min((vh.max(300.0) - 2.0 * GAP) / (p.sizes[0].1 * PX_PER_PT)),
                _ => width_fit,
            }
            .clamp(0.25, 5.0);
            if (want - p.zoom).abs() > 0.002 {
                // Keep the place in the document through the change.
                let frac = if p.sizes.is_empty() { 0.0 } else { p.offset_y() / p.page_top(p.sizes.len()).max(1.0) };
                p.zoom = want;
                p.gen += 1;
                let total = p.page_top(p.sizes.len());
                p.scroll.set_offset(point(px(0.0), px(-(frac * total))));
            }
        }
        let k = p.k();
        if p.ready {
            let y = p.offset_y();
            p.current = p.page_at(y + vh / 3.0);
            let cur = p.current;
            let mut page = p.page_at((y - 600.0).max(0.0));
            while page < p.sizes.len() && p.page_top(page) < y + vh + 600.0 {
                if p.asked.insert((page, p.gen)) {
                    let _ = p.tx.send(Req::Render { page, scale: k * sf, gen: p.gen });
                }
                if p.asked_text.insert(page) {
                    let _ = p.tx.send(Req::Text { page });
                }
                page += 1;
            }
            if p.side == Some(Side::Pages) {
                for page in cur.saturating_sub(8)..(cur + 12).min(p.sizes.len()) {
                    if p.asked_thumb.insert((page, p.gen)) {
                        let _ = p.tx.send(Req::Thumb { page, width: THUMB_W * sf });
                    }
                }
            }
        }

        // A locked file takes the keyboard for its password until it is given.
        if let Some((_, input)) = &p.password {
            let h = input.read(cx).focus_handle.clone();
            if !h.is_focused(window) {
                window.focus(&h);
            }
        }
        let (n_pages, current, zoom, fit, look, find_open, side, searching) = (p.sizes.len(), p.current, p.zoom, p.fit, p.look, p.find_open, p.side, p.searching);
        let find_in = p.find.clone();
        let has_sel = p.sel.is_some();
        let (n_hits, cur_hit) = (p.hits.len(), p.cur_hit);
        let scroll = p.scroll.clone();
        let side_scroll = p.side_scroll.clone();
        let failed = p.failed.clone();
        let password = p.password.clone();
        let ready = p.ready;

        // Pages.
        let mut col = div().flex().flex_col().gap(px(GAP)).py(px(GAP)).min_w_full();
        let maxw = self.pdfs.get(&tab).map(|p| p.sizes.iter().map(|s| s.0).fold(0.0, f32::max)).unwrap_or(0.0) * k + 2.0 * GAP;
        for i in 0..n_pages {
            let Some(p) = self.pdfs.get(&tab) else { break };
            let (pw, ph) = (p.sizes[i].0 * k, p.sizes[i].1 * k);
            let image = p.images.get(&i).cloned();
            let sel = p.sel_rects(i);
            let hits = p.hit_rects(i);
            let map = p.bounds.clone();
            let mut pg = div().relative().w(px(pw)).h(px(ph)).flex_none().bg(match look { Look::Dark => gpui::rgb(0x000000), Look::Sepia => gpui::rgb(0xf1e6cf), Look::Light => gpui::rgb(0xffffff) }).overflow_hidden().shadow_md();
            if let Some(im) = image {
                pg = pg.child(img(im).absolute().top_0().left_0().w(px(pw)).h(px(ph)));
            }
            for r in hits {
                pg = pg.child(div().absolute().left(px(r.0[0] * k)).top(px(r.0[1] * k)).w(px((r.0[2] - r.0[0]) * k)).h(px((r.0[3] - r.0[1]) * k)).bg(if r.1 { gpui::rgba(0xff8a0099) } else { gpui::rgba(0xffd54a70) }));
            }
            for r in sel {
                pg = pg.child(div().absolute().left(px(r[0] * k)).top(px(r[1] * k)).w(px((r[2] - r[0]) * k)).h(px((r[3] - r[1]) * k)).bg(theme::with_alpha(t.accent, 0.35)));
            }
            pg = pg.child(canvas(move |b, _w, _c| { map.borrow_mut().insert(i, b); }, |_, _, _, _| {}).absolute().size_full());
            col = col.child(div().w(px(maxw.max(vw))).flex().justify_center().child(pg));
        }
        let pages = div().id("pdf_pages").flex_1().min_w_0().h_full().overflow_scroll().track_scroll(&scroll).cursor(CursorStyle::IBeam)
            .on_scroll_wheel(cx.listener(|_b, _e, _w, cx| cx.notify()))
            .on_mouse_down(MouseButton::Left, cx.listener(|b, e: &MouseDownEvent, _w, cx| b.pdf_down(e, cx)))
            .on_mouse_move(cx.listener(|b, e: &MouseMoveEvent, _w, cx| b.pdf_move(e, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|b, e: &MouseUpEvent, _w, cx| b.pdf_up(e, cx)))
            .child(col);

        // The sidebar.
        let sidebar = side.map(|which| {
            let outline_len = self.pdfs.get(&tab).map(|p| p.outline.len()).unwrap_or(0);
            let tabs = div().flex().gap(px(4.0)).p(px(8.0)).child(self.pdf_btn("pdf_s_pages".into(), "Pages", which == Side::Pages, cx, |b, cx| { if let Some(p) = b.pdfs.get_mut(&b.current) { p.side = Some(Side::Pages); } cx.notify(); }))
                .children((outline_len > 0).then(|| self.pdf_btn("pdf_s_out".into(), "Outline", which == Side::Outline, cx, |b, cx| { if let Some(p) = b.pdfs.get_mut(&b.current) { p.side = Some(Side::Outline); } cx.notify(); })));
            let mut list = div().id("pdf_side_list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&side_scroll).flex().flex_col().items_center().gap(px(6.0)).px(px(8.0)).pb(px(10.0));
            if which == Side::Pages {
                for i in 0..n_pages {
                    let Some(p) = self.pdfs.get(&tab) else { break };
                    let ph = p.sizes[i].1 / p.sizes[i].0.max(1.0) * THUMB_W;
                    let image = p.thumbs.get(&i).cloned();
                    let on = i == current;
                    let hid: SharedString = format!("pdf_th{i}").into();
                    let mut th = div().w(px(THUMB_W)).h(px(ph)).flex_none().bg(gpui::rgb(0xffffff)).border_2().border_color(if on { t.accent } else { gpui::rgba(0) }).rounded(px(3.0)).overflow_hidden();
                    if let Some(im) = image {
                        th = th.child(img(im).w(px(THUMB_W)).h(px(ph)));
                    }
                    list = list.child(
                        div().id(hid).flex().flex_col().items_center().gap(px(2.0)).cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.pdf_goto(i, cx)))
                            .child(th)
                            .child(div().text_size(px(11.0)).text_color(if on { t.accent } else { t.ink3 }).child(format!("{}", i + 1))),
                    );
                }
            } else {
                let rows: Vec<(String, usize, i32)> = self.pdfs.get(&tab).map(|p| p.outline.iter().map(|o| (o.title.clone(), o.page, o.depth)).collect()).unwrap_or_default();
                list = list.items_start().gap(px(1.0));
                for (i, (title, page, depth)) in rows.into_iter().enumerate() {
                    let hid: SharedString = format!("pdf_ol{i}").into();
                    let hid2 = hid.clone();
                    let over = self.hov(&hid);
                    list = list.child(
                        div().id(hid).w_full().h(px(30.0)).pl(px(8.0 + depth as f32 * 14.0)).pr(px(6.0)).rounded(px(t.r_sm)).flex().items_center().cursor(CursorStyle::PointingHand)
                            .bg(if over { t.hover } else { gpui::rgba(0) })
                            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.pdf_goto(page, cx)))
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).text_color(if page == current { t.accent } else { t.ink2 }).child(title)),
                    );
                }
            }
            div().w(px(SIDE_W)).h_full().flex_none().flex().flex_col().border_r_1().border_color(t.rule).bg(t.ground).child(tabs).child(list)
        });

        // The strip across the top.
        let tg = self.tool("pdf_t_side", "panelsTopLeft", true, false, side.is_some(), cx, |b, _w, cx| {
            if let Some(p) = b.pdfs.get_mut(&b.current) {
                p.side = if p.side.is_some() { None } else { Some(Side::Pages) };
            }
            cx.notify();
        }).into_any_element();
        let prev = self.tool("pdf_t_prev", "chevronLeft", current > 0, false, false, cx, |b, _w, cx| { let c = b.pdfs.get(&b.current).map(|p| p.current).unwrap_or(0); b.pdf_goto(c.saturating_sub(1), cx) }).into_any_element();
        let next = self.tool("pdf_t_next", "chevronRight", current + 1 < n_pages, false, false, cx, |b, _w, cx| { let c = b.pdfs.get(&b.current).map(|p| p.current).unwrap_or(0); b.pdf_goto(c + 1, cx) }).into_any_element();
        let zout = self.tool("pdf_t_zout", "minus", true, false, false, cx, |b, _w, cx| b.pdf_zoom(1.0 / 1.15, cx)).into_any_element();
        let zin = self.tool("pdf_t_zin", "plus", true, false, false, cx, |b, _w, cx| b.pdf_zoom(1.15, cx)).into_any_element();
        let wfit = self.pdf_btn("pdf_fit_w".into(), "Width", fit == Fit::Width, cx, |b, cx| b.pdf_fit(Fit::Width, cx));
        let pfit = self.pdf_btn("pdf_fit_p".into(), "Page", fit == Fit::Page, cx, |b, cx| b.pdf_fit(Fit::Page, cx));
        let find_btn = self.tool("pdf_t_find", "search", true, false, find_open, cx, |b, _w, cx| {
            if let Some(p) = b.pdfs.get_mut(&b.current) {
                p.find_open = !p.find_open;
                if p.find_open { b.want_pdf_focus = true; } else { b.want_page = true; }
            }
            cx.notify();
        }).into_any_element();
        let copy_btn = self.tool("pdf_t_copy", "clipboard", has_sel, false, false, cx, |b, _w, cx| b.pdf_copy(cx)).into_any_element();
        let look_btn = self.tool("pdf_t_look", match look { Look::Light => "sun", Look::Dark => "moon", Look::Sepia => "sunMoon" }, true, false, look != Look::Light, cx, |b, _w, cx| b.pdf_look(cx)).into_any_element();
        let save_btn = self.tool("pdf_t_save", "download", true, false, false, cx, |b, _w, cx| b.pdf_save(cx)).into_any_element();
        let print_btn = self.tool("pdf_t_print", "file", true, false, false, cx, |b, _w, cx| b.pdf_print(cx)).into_any_element();
        let strip = div().h(px(TOOLBAR_H)).flex_none().flex().items_center().gap(px(2.0)).px(px(10.0)).border_b_1().border_color(t.rule)
            .child(tg).child(div().w(px(8.0))).child(prev)
            .child(div().min_w(px(64.0)).flex().justify_center().text_size(px(12.5)).text_color(t.ink2).child(if ready { format!("{} / {}", current + 1, n_pages) } else { "…".into() }))
            .child(next).child(div().w(px(10.0))).child(zout)
            .child(div().min_w(px(46.0)).flex().justify_center().text_size(px(12.0)).text_color(t.ink2).child(format!("{}%", (zoom * 100.0).round() as i32)))
            .child(zin).child(div().w(px(8.0))).child(wfit).child(pfit)
            .child(div().flex_1()).child(find_btn).child(copy_btn).child(look_btn).child(print_btn).child(save_btn);

        // Find, at the top right of the pages.
        let finder = find_open.then(|| {
            let status = if n_hits == 0 { if searching { "…".to_string() } else if find_in.read(cx).text().trim().is_empty() { String::new() } else { "None".into() } } else { format!("{} of {}{}", cur_hit + 1, n_hits, if searching { "+" } else { "" }) };
            let up = self.tool("pdf_f_up", "chevronUp", n_hits > 0, false, false, cx, |b, _w, cx| { let c = b.current; b.pdf_step(c, -1, cx) }).into_any_element();
            let down = self.tool("pdf_f_down", "chevronDown", n_hits > 0, false, false, cx, |b, _w, cx| { let c = b.current; b.pdf_step(c, 1, cx) }).into_any_element();
            let close = self.tool("pdf_f_x", "x", true, false, false, cx, |b, _w, cx| { if let Some(p) = b.pdfs.get_mut(&b.current) { p.find_open = false; } b.want_page = true; cx.notify(); }).into_any_element();
            div().absolute().top(px(8.0)).right(px(24.0)).w(px(360.0)).h(px(46.0)).rounded(px(t.r_sm + 2.0)).bg(t.dialog).border_1().border_color(t.edge).shadow_lg().flex().items_center().gap(px(4.0)).px(px(8.0)).occlude()
                .child(div().flex_1().h(px(32.0)).px(px(10.0)).rounded(px(t.r_sm)).bg(t.ground).flex().items_center().child(find_in.clone()))
                .child(div().min_w(px(48.0)).flex().justify_center().text_size(px(12.0)).text_color(t.ink3).child(status))
                .child(up).child(down).child(close)
        });

        let body = div().flex_1().min_h_0().flex().relative()
            .children(sidebar)
            .child(pages)
            .children(finder);

        // A page that would not come.
        let notice = failed.map(|e| {
            div().absolute().top(px(TOOLBAR_H)).left_0().right_0().bottom_0().flex().items_center().justify_center().bg(t.ground).child(
                div().flex().flex_col().items_center().gap(px(8.0))
                    .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("This PDF couldn't be opened"))
                    .child(div().text_size(px(12.5)).text_color(t.ink3).child(e)),
            )
        });

        // A locked file.
        let lock = password.map(|(wrong, input)| {
            let tab_id = tab;
            let open = self.pdf_btn("pdf_pw_open".into(), "Open", false, cx, move |b, cx| {
                let text = b.pdfs.get(&tab_id).and_then(|p| p.password.as_ref().map(|(_, i)| i.read(cx).text())).unwrap_or_default();
                b.pdf_submit_password(tab_id, text, cx);
            });
            div().absolute().size_full().bg(gpui::rgba(0x00000099)).flex().items_center().justify_center().occlude().child(
                div().w(px(360.0)).p(px(20.0)).rounded(px(t.r_sm + 4.0)).bg(t.dialog).border_1().border_color(t.edge).flex().flex_col().gap(px(12.0))
                    .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("This file is locked"))
                    .child(div().text_size(px(12.5)).text_color(if wrong { t.accent } else { t.ink3 }).child(if wrong { "That password didn't work. Try again." } else { "Type its password to open it." }))
                    .child(div().h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.ground).border_1().border_color(t.edge).flex().items_center().child(input))
                    .child(div().flex().justify_end().child(open)),
            )
        });

        let v = self.springs.enter("e:pdf", 200.0, 0.65) as f32;
        div().id("pdf_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(match look { Look::Dark => gpui::rgb(0x141312), Look::Sepia => gpui::rgb(0x2a2420), Look::Light => t.ground }).opacity(quick(v)).occlude().flex().flex_col()
            .child(strip).child(body).children(notice).children(lock)
            .into_any_element()
    }
}

#[allow(dead_code)]
fn _icons() {
    let _ = icons::icon;
}
