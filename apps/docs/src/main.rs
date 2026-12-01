//! Documents: PDFs (hayro, a PDF renderer in pure Rust), comic books (CBZ:
//! a zip of pictures) page by page, and e-books (EPUB) as flowing text.
//!
//! Pages are drawn on a thread of its own, only the ones on screen and
//! near it, at the screen's own scale, and let go again when they are far
//! away — a 500-page PDF costs a dozen pages of memory. Each document
//! opens where it was left.
//!
//!   hyprshell-docs [FILE]

slint::include_modules!();

use hyprshell_kit as kit;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use pdfcraft_render as pc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

const PX_PER_PT: f32 = 96.0 / 72.0;

// ── recents ─────────────────────────────────────────────────────────────

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Seen {
    path: String,
    #[serde(default)]
    page: i32,
    #[serde(default)]
    chapter: i32,
    #[serde(default)]
    fit: String,
    #[serde(default)]
    zoom: f32,
    #[serde(default)]
    opened: i64,
}

fn recent_file() -> PathBuf {
    kit::config_dir().join("hyprshell-docs/recent.json")
}
fn load_recents() -> Vec<Seen> {
    std::fs::read_to_string(recent_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
fn save_recents(r: &[Seen]) {
    let p = recent_file();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = kit::write_atomic(&p, serde_json::to_string_pretty(r).unwrap_or_default().as_bytes());
}

fn kind_of(p: &Path) -> &'static str {
    match p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("pdf") => "PDF",
        Some("cbz") | Some("zip") => "Comic",
        Some("epub") => "E-book",
        _ => "",
    }
}

// ── the renderer ────────────────────────────────────────────────────────

enum Req {
    Render { page: usize, scale: f32, gen: i32 },
    /// A small picture of a page, for the sidebar.
    Thumb { page: usize, width: f32 },
    /// The page's text, for selecting and copying.
    Text { page: usize },
    Search { query: String, id: i32 },
    Colors(pc::ReadingColors),
    Password(String),
}

/// One place a search found: the page, and a box per line of it (points, y down).
struct Hit {
    page: usize,
    rects: Vec<[f32; 4]>,
}

/// What the sidebar's outline shows: title, page, how deep it sits.
struct OutlineRow {
    title: String,
    page: usize,
    depth: i32,
}

enum Reply {
    Opened { sizes: Vec<(f32, f32)> },
    NeedsPassword { wrong: bool },
    Info { pages: Vec<pc::PageInfo>, links: Vec<pc::Link>, outline: Vec<OutlineRow> },
    Rendered { page: usize, gen: i32, w: u32, h: u32, rgba: Vec<u8> },
    Thumb { page: usize, w: u32, h: u32, rgba: Vec<u8> },
    Text { page: usize, text: Arc<pc::PageText> },
    Found { id: i32, hits: Vec<Hit>, done: bool },
    Failed(String),
}

fn flatten_outline(items: &[pc::OutlineItem], depth: i32, out: &mut Vec<OutlineRow>) {
    for i in items {
        if let Some(page) = i.page {
            out.push(OutlineRow { title: i.title.clone(), page, depth });
        }
        flatten_outline(&i.children, depth + 1, out);
    }
}

/// The PDF's thread: owns the document, answers with pixels, text, search hits.
fn pdf_worker(path: PathBuf, rx: Receiver<Req>, reply: impl Fn(Reply) + Send + 'static) {
    let data = match std::fs::read(&path) {
        Ok(d) => Arc::new(d),
        Err(e) => return reply(Reply::Failed(e.to_string())),
    };
    let mut password: Option<String> = None;
    let mut wrong = false;
    let info = loop {
        match pc::inspect(data.clone(), password.as_deref()) {
            Ok(i) => break i,
            Err(pc::OpenError::NeedsPassword) | Err(pc::OpenError::WrongPassword) => {
                reply(Reply::NeedsPassword { wrong });
                loop {
                    match rx.recv() {
                        Ok(Req::Password(p)) => {
                            password = Some(p);
                            wrong = true;
                            break;
                        }
                        Ok(_) => {}
                        Err(_) => return,
                    }
                }
            }
            Err(e) => return reply(Reply::Failed(e.to_string())),
        }
    };
    let sizes: Vec<(f32, f32)> = info.pages.iter().map(|p| (p.width, p.height)).collect();
    reply(Reply::Opened { sizes });
    let mut outline = Vec::new();
    flatten_outline(&info.outline, 0, &mut outline);
    reply(Reply::Info { pages: info.pages.clone(), links: info.links.clone(), outline });
    let mut config = pc::RenderConfig::default();
    config.password = password.map(|p| Arc::from(p.as_str()));
    let mut pr = pc::PageRenderer::new(data.clone(), config.clone());
    let mut texts: HashMap<usize, Arc<pc::PageText>> = HashMap::new();
    let mut text_of = |pr: &mut pc::PageRenderer, page: usize| -> Option<Arc<pc::PageText>> {
        if let Some(t) = texts.get(&page) {
            return Some(t.clone());
        }
        let r = pr.render(pc::RenderRequest { page, kind: pc::RequestKind::Text, scale: 1.0, ..Default::default() });
        let t = r.text?;
        texts.insert(page, t.clone());
        Some(t)
    };
    let mut latest_gen = 0;
    let mut pending: Vec<Req> = Vec::new();
    loop {
        if pending.is_empty() {
            match rx.recv() {
                Ok(r) => pending.push(r),
                Err(_) => return,
            }
        }
        while let Ok(r) = rx.try_recv() {
            pending.push(r);
        }
        for r in &pending {
            if let Req::Render { gen, .. } = r {
                latest_gen = latest_gen.max(*gen);
            }
        }
        // A newer search drops the older ones; the newest page request is answered first.
        let newest_search = pending.iter().rev().find_map(|r| if let Req::Search { id, .. } = r { Some(*id) } else { None });
        let batch: Vec<Req> = std::mem::take(&mut pending);
        let mut done = HashSet::new();
        for r in batch.into_iter().rev() {
            match r {
                Req::Render { page, scale, gen } => {
                    if gen < latest_gen || !done.insert(("r", page)) {
                        continue;
                    }
                    let out = pr.render(pc::RenderRequest { page, kind: pc::RequestKind::Pixels, scale, tag: gen as u64, ..Default::default() });
                    if out.error.is_none() && out.width > 0 {
                        reply(Reply::Rendered { page, gen, w: out.width, h: out.height, rgba: out.rgba.as_ref().to_vec() });
                    }
                }
                Req::Thumb { page, width } => {
                    if !done.insert(("t", page)) {
                        continue;
                    }
                    let pw = info.pages.get(page).map(|p| p.width).unwrap_or(612.0).max(1.0);
                    let out = pr.render(pc::RenderRequest { page, kind: pc::RequestKind::Pixels, scale: width / pw, tag: 1 << 40, preview: true, ..Default::default() });
                    if out.error.is_none() && out.width > 0 {
                        reply(Reply::Thumb { page, w: out.width, h: out.height, rgba: out.rgba.as_ref().to_vec() });
                    }
                }
                Req::Text { page } => {
                    if !done.insert(("x", page)) {
                        continue;
                    }
                    if let Some(text) = text_of(&mut pr, page) {
                        reply(Reply::Text { page, text });
                    }
                }
                Req::Colors(c) => {
                    config.reading_colors = c;
                    pr = pc::PageRenderer::new(data.clone(), config.clone());
                }
                Req::Password(_) => {}
                Req::Search { query, id } => {
                    if Some(id) != newest_search {
                        continue;
                    }
                    let mut hits = Vec::new();
                    for page in 0..info.pages.len() {
                        // Anything newer waiting ends this search.
                        if let Ok(next) = rx.try_recv() {
                            let stop = matches!(next, Req::Search { .. });
                            pending.push(next);
                            if stop {
                                break;
                            }
                        }
                        let Some(t) = text_of(&mut pr, page) else { continue };
                        for range in t.find(&query) {
                            hits.push(Hit { page, rects: t.line_rects(range) });
                        }
                        if page % 16 == 15 {
                            reply(Reply::Found { id, hits: std::mem::take(&mut hits), done: false });
                        }
                    }
                    reply(Reply::Found { id, hits, done: true });
                }
            }
        }
    }
}

fn natural_key(s: &str) -> Vec<(String, u64)> {
    // "page2" before "page10".
    let mut out = Vec::new();
    let mut text = String::new();
    let mut num = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else {
            if !num.is_empty() {
                out.push((std::mem::take(&mut text), num.parse().unwrap_or(0)));
                num.clear();
            }
            text.push(c.to_ascii_lowercase());
        }
    }
    out.push((text, num.parse().unwrap_or(0)));
    out
}

fn is_picture(name: &str) -> bool {
    let n = name.to_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".gif"].iter().any(|e| n.ends_with(e)) && !n.contains("__macosx")
}

/// The renderer's thread: owns the document, answers page requests with
/// pixels. The newest request for a page wins; ones for a stale zoom are
/// skipped.
fn renderer(path: PathBuf, rx: Receiver<Req>, reply: impl Fn(Reply) + Send + 'static) {
    std::thread::spawn(move || {
        match kind_of(&path) {
            "PDF" => pdf_worker(path, rx, reply),
            "Comic" => {
                let f = match std::fs::File::open(&path) {
                    Ok(f) => f,
                    Err(e) => return reply(Reply::Failed(e.to_string())),
                };
                let mut zip = match zip::ZipArchive::new(f) {
                    Ok(z) => z,
                    Err(e) => return reply(Reply::Failed(format!("Not a comic book archive ({e})"))),
                };
                let mut names: Vec<String> = zip.file_names().filter(|n| is_picture(n)).map(|n| n.to_string()).collect();
                names.sort_by_key(|n| natural_key(n));
                if names.is_empty() {
                    return reply(Reply::Failed("No pictures inside".into()));
                }
                let decode = |zip: &mut zip::ZipArchive<std::fs::File>, name: &str| -> Option<image::RgbaImage> {
                    let mut e = zip.by_name(name).ok()?;
                    let mut buf = Vec::new();
                    e.read_to_end(&mut buf).ok()?;
                    image::load_from_memory(&buf).ok().map(|i| i.to_rgba8())
                };
                // Every page sized like the first until it is drawn.
                let first = decode(&mut zip, &names[0]);
                let (w0, h0) = first.as_ref().map(|i| (i.width() as f32, i.height() as f32)).unwrap_or((800.0, 1200.0));
                // Pixels shown at 72 per inch would be huge; a comic page
                // counts as ~8.5 inches wide.
                let k = 612.0 / w0;
                reply(Reply::Opened { sizes: vec![(w0 * k, h0 * k); names.len()] });
                while let Ok(first) = rx.recv() {
                    let mut batch = vec![first];
                    while let Ok(r) = rx.try_recv() {
                        batch.push(r);
                    }
                    let mut done = HashSet::new();
                    for (page, gen) in batch.into_iter().rev().filter_map(|r| if let Req::Render { page, gen, .. } = r { Some((page, gen)) } else { None }) {
                        if !done.insert(page) {
                            continue;
                        }
                        let Some(name) = names.get(page).cloned() else { continue };
                        if let Some(img) = decode(&mut zip, &name) {
                            let (w, h) = img.dimensions();
                            reply(Reply::Rendered { page, gen, w, h, rgba: img.into_raw() });
                        }
                    }
                }
            }
            _ => reply(Reply::Failed("Not a document this opens".into())),
        }
    });
}

// ── e-books ─────────────────────────────────────────────────────────────

struct Chapter {
    title: String,
    paras: Vec<(String, String)>,
}

fn read_epub(path: &Path) -> Result<Vec<Chapter>, String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let text = |zip: &mut zip::ZipArchive<std::fs::File>, name: &str| -> Option<String> {
        let mut e = zip.by_name(name).ok()?;
        let mut s = String::new();
        e.read_to_string(&mut s).ok()?;
        Some(s)
    };
    let container = text(&mut zip, "META-INF/container.xml").ok_or("Not an EPUB (no container.xml)")?;
    let opf_path = attr_of(&container, "rootfile", "full-path").ok_or("No package file named in the EPUB")?;
    let opf = text(&mut zip, &opf_path).ok_or("The EPUB's package file is missing")?;
    let base = opf_path.rsplit_once('/').map(|(b, _)| format!("{b}/")).unwrap_or_default();
    // manifest id → href, then the spine's order.
    let mut manifest = HashMap::new();
    let mut spine = Vec::new();
    let mut r = quick_xml::Reader::from_str(&opf);
    loop {
        match r.read_event() {
            Ok(quick_xml::events::Event::Empty(e)) | Ok(quick_xml::events::Event::Start(e)) => {
                let name = e.local_name();
                let get = |k: &[u8]| e.attributes().flatten().find(|a| a.key.local_name().as_ref() == k).map(|a| String::from_utf8_lossy(&a.value).to_string());
                match name.as_ref() {
                    b"item" => {
                        if let (Some(id), Some(href)) = (get(b"id"), get(b"href")) {
                            manifest.insert(id, href);
                        }
                    }
                    b"itemref" => {
                        if let Some(id) = get(b"idref") {
                            spine.push(id);
                        }
                    }
                    _ => {}
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (n, id) in spine.iter().enumerate() {
        let Some(href) = manifest.get(id) else { continue };
        let href = href.split('#').next().unwrap_or(href);
        let full = format!("{base}{}", href.replace("%20", " "));
        let Some(xhtml) = text(&mut zip, &full) else { continue };
        let paras = paragraphs(&xhtml);
        if paras.is_empty() {
            continue;
        }
        let title = paras.iter().find(|(k, _)| k != "p").map(|(_, t)| t.clone()).unwrap_or_else(|| format!("Part {}", n + 1));
        out.push(Chapter { title, paras });
    }
    if out.is_empty() {
        return Err("No readable text inside".into());
    }
    Ok(out)
}

fn attr_of(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let mut r = quick_xml::Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(quick_xml::events::Event::Empty(e)) | Ok(quick_xml::events::Event::Start(e)) if e.local_name().as_ref() == tag.as_bytes() => {
                return e.attributes().flatten().find(|a| a.key.local_name().as_ref() == attr.as_bytes()).map(|a| String::from_utf8_lossy(&a.value).to_string());
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// An XHTML chapter as headings and paragraphs of plain text.
fn paragraphs(xhtml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut r = quick_xml::Reader::from_str(xhtml);
    r.config_mut().check_end_names = false;
    let mut cur = String::new();
    let mut kind = "p".to_string();
    let mut skip = 0;
    let flush = |cur: &mut String, kind: &str, out: &mut Vec<(String, String)>| {
        let t = cur.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            out.push((kind.to_string(), t));
        }
        cur.clear();
    };
    loop {
        match r.read_event() {
            Ok(quick_xml::events::Event::Start(e)) => match e.local_name().as_ref() {
                b"script" | b"style" | b"head" => skip += 1,
                b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                    flush(&mut cur, &kind, &mut out);
                    let n = e.local_name().as_ref()[1] - b'0';
                    kind = format!("h{}", n.min(3));
                }
                b"p" | b"div" | b"li" | b"blockquote" | b"tr" | b"section" => flush(&mut cur, &kind, &mut out),
                _ => {}
            },
            Ok(quick_xml::events::Event::End(e)) => match e.local_name().as_ref() {
                b"script" | b"style" | b"head" => skip -= 1,
                b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                    flush(&mut cur, &kind, &mut out);
                    kind = "p".into();
                }
                b"p" | b"div" | b"li" | b"blockquote" | b"tr" | b"section" => flush(&mut cur, &kind, &mut out),
                _ => {}
            },
            Ok(quick_xml::events::Event::Empty(e)) if e.local_name().as_ref() == b"br" => cur.push('\n'),
            Ok(quick_xml::events::Event::Text(t)) if skip == 0 => {
                // XHTML's named entities beyond XML's five.
                let s = t
                    .unescape_with(|e| match e {
                        "nbsp" => Some(" "), "mdash" => Some("—"), "ndash" => Some("–"), "hellip" => Some("…"),
                        "rsquo" => Some("’"), "lsquo" => Some("‘"), "ldquo" => Some("“"), "rdquo" => Some("”"),
                        "copy" => Some("©"), "eacute" => Some("é"), "shy" => Some(""),
                        _ => None,
                    })
                    .map(|c| c.to_string())
                    .unwrap_or_else(|_| String::from_utf8_lossy(&t).to_string());
                cur.push_str(&s);
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    flush(&mut cur, &kind, &mut out);
    out
}

// ── the window ──────────────────────────────────────────────────────────

struct Doc {
    path: PathBuf,
    sizes: Vec<(f32, f32)>,
    tx: Option<Sender<Req>>,
    chapters: Vec<Chapter>,
}

struct App {
    ui: slint::Weak<AppWindow>,
    doc: RefCell<Option<Doc>>,
    gen: RefCell<i32>,
    zoom: RefCell<f32>,
    fit: RefCell<String>,
    held: RefCell<Vec<usize>>,
    recents: RefCell<Vec<Seen>>,
    toast_timer: slint::Timer,
    last_width: RefCell<f32>,
    pages_info: RefCell<Vec<pc::PageInfo>>,
    links: RefCell<Vec<pc::Link>>,
    texts: RefCell<HashMap<usize, Arc<pc::PageText>>>,
    asked: RefCell<HashSet<usize>>,
    /// The selected text: page, first and last glyph.
    sel: RefCell<Option<(usize, usize, usize)>>,
    drag: RefCell<Option<Drag>>,
    click: RefCell<(std::time::Instant, usize, f32, f32, u8)>,
    hits: RefCell<Vec<Hit>>,
    cur_hit: RefCell<usize>,
    search_id: RefCell<i32>,
    lit: RefCell<HashSet<usize>>,
    thumbs_held: RefCell<Vec<usize>>,
}

struct Drag {
    page: usize,
    anchor: usize,
    moved: bool,
    count: u8,
    down: (f32, f32),
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

impl App {
    fn ui(&self) -> AppWindow {
        self.ui.upgrade().unwrap()
    }
    fn toast(&self, t: &str) {
        let ui = self.ui();
        ui.global::<Docs>().set_toast(t.into());
        let w = self.ui.clone();
        self.toast_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(2600), move || {
            if let Some(ui) = w.upgrade() {
                ui.global::<Docs>().set_toast(SharedString::new());
            }
        });
    }

    fn show_recents(&self) {
        let ui = self.ui();
        let rows: Vec<Recent> = self
            .recents
            .borrow()
            .iter()
            .filter(|r| Path::new(&r.path).exists())
            .map(|r| {
                let p = Path::new(&r.path);
                let kind = kind_of(p);
                let place = p.parent().map(|d| d.to_string_lossy().replace(&kit::home().to_string_lossy().to_string(), "~")).unwrap_or_default();
                let where_ = if kind == "E-book" { format!("chapter {}", r.chapter + 1) } else { format!("page {}", r.page + 1) };
                Recent {
                    path: r.path.clone().into(),
                    name: p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into(),
                    sub: format!("{kind} · {where_} · {place} · {}", kit::when(r.opened)).into(),
                    kind: kind.into(),
                }
            })
            .collect();
        ui.global::<Docs>().set_recents(ModelRc::new(VecModel::from(rows)));
    }

    fn remember(&self) {
        let ui = self.ui();
        let g = ui.global::<Docs>();
        let Some(path) = self.doc.borrow().as_ref().map(|d| d.path.to_string_lossy().to_string()) else { return };
        let mut r = self.recents.borrow_mut();
        r.retain(|x| x.path != path);
        r.insert(0, Seen { path, page: g.get_current(), chapter: g.get_chapter(), fit: self.fit.borrow().clone(), zoom: *self.zoom.borrow(), opened: kit::now() });
        r.truncate(30);
        save_recents(&r);
    }

    fn open(self: &Rc<Self>, path: PathBuf) {
        self.remember();
        let ui = self.ui();
        let g = ui.global::<Docs>();
        let kind = kind_of(&path);
        g.set_name(path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into());
        g.set_kind(kind.into());
        let seen = self.recents.borrow().iter().find(|r| Path::new(&r.path) == path).cloned();
        if kind == "E-book" {
            g.set_mode("loading".into());
            let a = self.clone();
            let p = path.clone();
            kit::spawn(
                move || read_epub(&p),
                move |r| {
                    let ui = a.ui();
                    let g = ui.global::<Docs>();
                    match r {
                        Ok(chapters) => {
                            g.set_chapters(chapters.len() as i32);
                            *a.doc.borrow_mut() = Some(Doc { path: path.clone(), sizes: vec![], tx: None, chapters });
                            let ch = seen.map(|s| s.chapter).unwrap_or(0);
                            a.show_chapter(ch);
                            g.set_mode("text".into());
                            a.remember();
                            a.show_recents();
                        }
                        Err(e) => {
                            g.set_error(e.into());
                            g.set_mode("error".into());
                        }
                    }
                },
            );
            return;
        }
        if kind.is_empty() {
            g.set_error("Documents opens PDFs, comic books (.cbz) and e-books (.epub).".into());
            g.set_mode("error".into());
            return;
        }
        g.set_mode("loading".into());
        self.texts.borrow_mut().clear();
        self.asked.borrow_mut().clear();
        *self.sel.borrow_mut() = None;
        *self.drag.borrow_mut() = None;
        self.hits.borrow_mut().clear();
        self.lit.borrow_mut().clear();
        self.thumbs_held.borrow_mut().clear();
        self.links.borrow_mut().clear();
        self.pages_info.borrow_mut().clear();
        g.set_outline(ModelRc::default());
        g.set_thumbs(ModelRc::default());
        g.set_need_password(false);
        g.set_finding(false);
        g.set_find_status("".into());
        let (tx, rx) = channel();
        *self.doc.borrow_mut() = Some(Doc { path: path.clone(), sizes: vec![], tx: Some(tx), chapters: vec![] });
        self.held.borrow_mut().clear();
        if let Some(s) = &seen {
            *self.fit.borrow_mut() = if s.fit.is_empty() { "width".into() } else { s.fit.clone() };
            if s.zoom > 0.0 {
                *self.zoom.borrow_mut() = s.zoom;
            }
        } else {
            *self.fit.borrow_mut() = "width".into();
        }
        let start_page = seen.map(|s| s.page).unwrap_or(0);
        let w = self.ui.clone();
        renderer(path, rx, move |reply| {
            let w = w.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let _ = w;
                APP.with(|a| {
                    if let Some(a) = a.borrow().clone() {
                        a.on_reply(reply, start_page);
                    }
                });
            });
        });
    }

    fn on_reply(self: &Rc<Self>, r: Reply, start_page: i32) {
        let ui = self.ui();
        let g = ui.global::<Docs>();
        match r {
            Reply::Failed(e) => {
                g.set_error(e.into());
                g.set_mode("error".into());
            }
            Reply::NeedsPassword { wrong } => {
                g.set_wrong_password(wrong);
                g.set_need_password(true);
            }
            Reply::Info { pages, links, outline } => {
                let rows: Vec<Thumb> = pages.iter().enumerate().map(|(i, p)| Thumb { index: i as i32, image: Image::default(), ready: false, label: p.label.clone().into() }).collect();
                g.set_thumbs(ModelRc::new(VecModel::from(rows)));
                g.set_outline(ModelRc::new(VecModel::from(outline.into_iter().map(|o| Outl { title: o.title.into(), page: o.page as i32, depth: o.depth }).collect::<Vec<_>>())));
                *self.pages_info.borrow_mut() = pages;
                *self.links.borrow_mut() = links;
            }
            Reply::Thumb { page, w, h, rgba } => {
                let thumbs = g.get_thumbs();
                let Some(mut row) = thumbs.row_data(page) else { return };
                row.image = Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w, h));
                row.ready = true;
                thumbs.set_row_data(page, row);
                let cur = g.get_current().max(0) as usize;
                let mut held = self.thumbs_held.borrow_mut();
                held.retain(|p| *p != page);
                held.push(page);
                for p in held.iter().copied().filter(|p| p.abs_diff(cur) > 40).collect::<Vec<_>>() {
                    if let Some(mut r) = thumbs.row_data(p) {
                        r.image = Image::default();
                        r.ready = false;
                        thumbs.set_row_data(p, r);
                    }
                }
                held.retain(|p| p.abs_diff(cur) <= 40);
            }
            Reply::Text { page, text } => {
                self.texts.borrow_mut().insert(page, text);
            }
            Reply::Found { id, hits, done } => {
                if id != *self.search_id.borrow() {
                    return;
                }
                let first = self.hits.borrow().is_empty() && !hits.is_empty();
                self.hits.borrow_mut().extend(hits);
                self.find_status(done);
                self.refresh_highlights();
                if first {
                    *self.cur_hit.borrow_mut() = 0;
                    self.show_hit();
                }
            }
            Reply::Opened { sizes } => {
                if let Some(d) = self.doc.borrow_mut().as_mut() {
                    d.sizes = sizes;
                }
                g.set_need_password(false);
                g.set_page_count(self.doc.borrow().as_ref().map(|d| d.sizes.len()).unwrap_or(0) as i32);
                g.set_mode("pages".into());
                self.relayout();
                let page = start_page.max(0);
                let w = self.ui.clone();
                slint::Timer::single_shot(Duration::from_millis(60), move || {
                    if let Some(ui) = w.upgrade() {
                        ui.invoke_go_to(page);
                    }
                });
                self.remember();
                self.show_recents();
            }
            Reply::Rendered { page, gen, w, h, rgba } => {
                if gen != *self.gen.borrow() {
                    return;
                }
                let pages = g.get_pages();
                let Some(mut row) = pages.row_data(page) else { return };
                let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w, h);
                row.image = Image::from_rgba8(buf);
                row.ready = true;
                pages.set_row_data(page, row);
                // Pages far from the one in view let their pixels go.
                let cur = g.get_current().max(0) as usize;
                let mut held = self.held.borrow_mut();
                held.retain(|p| *p != page);
                held.push(page);
                let far: Vec<usize> = held.iter().copied().filter(|p| p.abs_diff(cur) > 6).collect();
                for p in far {
                    if let Some(mut r) = pages.row_data(p) {
                        r.image = Image::default();
                        r.ready = false;
                        pages.set_row_data(p, r);
                    }
                }
                held.retain(|p| p.abs_diff(cur) <= 6);
            }
        }
    }

    /// Sizes at the zoom (or the fit), and a new generation of renders.
    fn relayout(&self) {
        let ui = self.ui();
        let g = ui.global::<Docs>();
        let doc = self.doc.borrow();
        let Some(d) = doc.as_ref() else { return };
        if d.sizes.is_empty() {
            return;
        }
        let vw = ui.get_view_width() as f32;
        let vh = ui.get_view_height() as f32;
        let maxw = d.sizes.iter().map(|s| s.0).fold(1.0, f32::max);
        let first_h = d.sizes[0].1.max(1.0);
        let fit = self.fit.borrow().clone();
        if vw > 50.0 {
            let width_fit = (vw - 48.0) / (maxw * PX_PER_PT);
            match fit.as_str() {
                "width" => *self.zoom.borrow_mut() = width_fit.min(4.0),
                "page" => *self.zoom.borrow_mut() = width_fit.min((vh - 24.0) / (first_h * PX_PER_PT)).min(4.0),
                _ => {}
            }
        }
        let zoom = *self.zoom.borrow();
        *self.gen.borrow_mut() += 1;
        let gen = *self.gen.borrow();
        *self.last_width.borrow_mut() = vw;
        let old = g.get_pages();
        let rows: Vec<PageView> = d
            .sizes
            .iter()
            .enumerate()
            .map(|(i, (w, h))| {
                // Keep the old pixels, stretched, until the new ones come.
                let prev = old.row_data(i);
                PageView {
                    index: i as i32,
                    width: (w * PX_PER_PT * zoom).round(),
                    height: (h * PX_PER_PT * zoom).round(),
                    image: prev.as_ref().map(|p| p.image.clone()).unwrap_or_default(),
                    ready: false,
                    gen,
                    highlights: ModelRc::default(),
                }
            })
            .collect();
        g.set_pages(ModelRc::new(VecModel::from(rows)));
        g.set_zoom(zoom);
        g.set_fit(fit.into());
        drop(doc);
        self.lit.borrow_mut().clear();
        self.refresh_highlights();
    }

    fn need(&self, page: i32, gen: i32) {
        if gen != *self.gen.borrow() {
            return;
        }
        let ui = self.ui();
        let scale = *self.zoom.borrow() * PX_PER_PT * ui.window().scale_factor();
        if let Some(tx) = self.doc.borrow().as_ref().and_then(|d| d.tx.clone()) {
            let _ = tx.send(Req::Render { page: page.max(0) as usize, scale, gen });
            let page = page.max(0) as usize;
            if self.doc_is_pdf() && self.asked.borrow_mut().insert(page) {
                let _ = tx.send(Req::Text { page });
            }
        }
    }

    fn doc_is_pdf(&self) -> bool {
        self.doc.borrow().as_ref().is_some_and(|d| kind_of(&d.path) == "PDF")
    }

    fn send(&self, r: Req) {
        if let Some(tx) = self.doc.borrow().as_ref().and_then(|d| d.tx.clone()) {
            let _ = tx.send(r);
        }
    }

    fn scale(&self) -> f32 {
        *self.zoom.borrow() * PX_PER_PT
    }

    /// Selected text and find matches, drawn on the pages.
    fn refresh_highlights(&self) {
        let ui = self.ui();
        let g = ui.global::<Docs>();
        let k = self.scale();
        let mut by_page: HashMap<usize, Vec<Hl>> = HashMap::new();
        let hl = |r: &[f32; 4], kind: i32| Hl { x: r[0] * k, y: r[1] * k, w: (r[2] - r[0]) * k, h: (r[3] - r[1]) * k, kind };
        if let Some((page, a, b)) = *self.sel.borrow() {
            if let Some(t) = self.texts.borrow().get(&page) {
                for r in t.line_rects(a..b + 1) {
                    by_page.entry(page).or_default().push(hl(&r, 0));
                }
            }
        }
        let cur = *self.cur_hit.borrow();
        for (i, h) in self.hits.borrow().iter().enumerate() {
            for r in &h.rects {
                by_page.entry(h.page).or_default().push(hl(r, if i == cur { 2 } else { 1 }));
            }
        }
        g.set_has_selection(self.sel.borrow().is_some());
        let pages = g.get_pages();
        let mut lit = self.lit.borrow_mut();
        let touched: HashSet<usize> = by_page.keys().copied().chain(lit.iter().copied()).collect();
        for p in touched {
            if let Some(mut row) = pages.row_data(p) {
                row.highlights = ModelRc::new(VecModel::from(by_page.remove(&p).unwrap_or_default()));
                pages.set_row_data(p, row);
            }
        }
        *lit = self.hits.borrow().iter().map(|h| h.page).chain(self.sel.borrow().map(|s| s.0)).collect();
    }

    fn find_status(&self, done: bool) {
        let n = self.hits.borrow().len();
        let cur = *self.cur_hit.borrow();
        let text = if n == 0 { if done { "None".to_string() } else { "…".to_string() } } else { format!("{} of {}{}", cur + 1, n, if done { "" } else { "+" }) };
        self.ui().global::<Docs>().set_find_status(text.into());
    }

    fn show_hit(&self) {
        let hits = self.hits.borrow();
        let Some(h) = hits.get(*self.cur_hit.borrow()) else { return };
        let y = h.rects.first().map(|r| r[1]).unwrap_or(0.0) * self.scale();
        self.ui().invoke_scroll_to(h.page as i32, y);
    }

    fn find(&self, query: &str) {
        self.hits.borrow_mut().clear();
        *self.cur_hit.borrow_mut() = 0;
        *self.search_id.borrow_mut() += 1;
        let id = *self.search_id.borrow();
        if query.trim().is_empty() {
            self.ui().global::<Docs>().set_find_status("".into());
            self.refresh_highlights();
            return;
        }
        self.find_status(false);
        self.refresh_highlights();
        self.send(Req::Search { query: query.trim().to_string(), id });
    }

    fn find_step(&self, d: i32) {
        let n = self.hits.borrow().len();
        if n == 0 {
            return;
        }
        let cur = *self.cur_hit.borrow() as i32;
        *self.cur_hit.borrow_mut() = (cur + d).rem_euclid(n as i32) as usize;
        self.find_status(true);
        self.refresh_highlights();
        self.show_hit();
    }

    /// A press on a page: where a selection starts (a double press takes the word, a triple the line).
    fn sel_down(&self, page: usize, x: f32, y: f32) {
        if !self.doc_is_pdf() {
            return;
        }
        let k = self.scale();
        let (px, py) = (x / k, y / k);
        let count = {
            let mut c = self.click.borrow_mut();
            let again = c.0.elapsed() < Duration::from_millis(450) && c.1 == page && (c.2 - px).abs() < 4.0 && (c.3 - py).abs() < 4.0;
            let n = if again { c.4 % 3 + 1 } else { 1 };
            *c = (std::time::Instant::now(), page, px, py, n);
            n
        };
        *self.sel.borrow_mut() = None;
        *self.drag.borrow_mut() = None;
        let texts = self.texts.borrow();
        if let Some(t) = texts.get(&page) {
            if let Some(i) = t.nearest(px, py) {
                let range = match count {
                    2 => t.word_at(i),
                    3 => t.line_at(i),
                    _ => None,
                };
                if let Some((a, b)) = range {
                    *self.sel.borrow_mut() = Some((page, a, b));
                }
                *self.drag.borrow_mut() = Some(Drag { page, anchor: i, moved: false, count, down: (px, py) });
            }
        }
        drop(texts);
        self.refresh_highlights();
    }

    fn sel_move(&self, page: usize, x: f32, y: f32) {
        let k = self.scale();
        let (px, py) = (x / k, y / k);
        let mut d = self.drag.borrow_mut();
        let Some(d) = d.as_mut() else { return };
        if d.page != page || d.count != 1 {
            return;
        }
        if !d.moved && (d.down.0 - px).abs() + (d.down.1 - py).abs() < 3.0 {
            return;
        }
        d.moved = true;
        let head = self.texts.borrow().get(&page).and_then(|t| t.nearest(px, py));
        if let Some(h) = head {
            *self.sel.borrow_mut() = Some((page, d.anchor.min(h), d.anchor.max(h)));
        }
        drop(d);
        self.refresh_highlights();
    }

    /// Released: a press that did not move is a click, which follows a link.
    fn sel_up(&self, page: usize, x: f32, y: f32) {
        let Some(d) = self.drag.borrow_mut().take() else { return };
        if d.moved || d.count != 1 {
            return;
        }
        let k = self.scale();
        let (px, py) = (x / k, y / k);
        let target = {
            let infos = self.pages_info.borrow();
            let Some(info) = infos.get(page) else { return };
            let [ux, uy] = info.view_to_user(px, py);
            self.links.borrow().iter().find(|l| l.page == page && l.contains(ux, uy)).map(|l| l.target.clone())
        };
        match target {
            Some(pc::LinkTarget::Page(p, _)) => self.ui().invoke_go_to(p as i32),
            Some(pc::LinkTarget::Uri(u)) if u.starts_with("http") || u.starts_with("mailto:") => {
                let _ = std::process::Command::new("xdg-open").arg(u).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
            }
            _ => {}
        }
    }

    fn selected_text(&self) -> Option<String> {
        let (page, a, b) = (*self.sel.borrow())?;
        let texts = self.texts.borrow();
        let t = texts.get(&page)?;
        Some(t.text_of(a..b + 1)).filter(|s| !s.trim().is_empty())
    }

    fn copy_selection(&self) {
        let Some(text) = self.selected_text() else { return };
        let child = std::process::Command::new("wl-copy").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        if let Ok(mut c) = child {
            use std::io::Write;
            if let Some(mut si) = c.stdin.take() {
                let _ = si.write_all(text.as_bytes());
            }
            self.toast("Copied");
        }
    }

    fn select_page(&self) {
        let page = self.ui().global::<Docs>().get_current().max(0) as usize;
        let n = self.texts.borrow().get(&page).map(|t| t.glyphs.len()).unwrap_or(0);
        if n > 0 {
            *self.sel.borrow_mut() = Some((page, 0, n - 1));
            self.refresh_highlights();
        }
    }

    fn set_look(&self, look: &str) {
        let colors = match look {
            "dark" => pc::ReadingColors::WHITE_ON_BLACK,
            "sepia" => pc::ReadingColors::parse("custom", Some("#43362a"), Some("#f1e6cf"), None, None).unwrap_or_default(),
            _ => pc::ReadingColors::default(),
        };
        self.ui().global::<Docs>().set_look(look.into());
        self.send(Req::Colors(colors));
        self.relayout();
        // Pages in the sidebar are drawn again in the new colours.
        let g = self.ui();
        let thumbs = g.global::<Docs>().get_thumbs();
        let rows: Vec<Thumb> = thumbs.iter().map(|t| Thumb { image: Image::default(), ready: false, ..t }).collect();
        self.thumbs_held.borrow_mut().clear();
        g.global::<Docs>().set_thumbs(ModelRc::new(VecModel::from(rows)));
    }

    fn show_chapter(&self, i: i32) {
        let ui = self.ui();
        let g = ui.global::<Docs>();
        let doc = self.doc.borrow();
        let Some(d) = doc.as_ref() else { return };
        let i = i.clamp(0, d.chapters.len() as i32 - 1);
        let ch = &d.chapters[i as usize];
        g.set_chapter(i);
        g.set_chapter_title(ch.title.clone().into());
        g.set_text(ModelRc::new(VecModel::from(ch.paras.iter().map(|(k, t)| Para { kind: k.into(), text: t.into() }).collect::<Vec<_>>())));
    }
}

fn main() {
    kit::init("hyprshell-docs");
    let ui = AppWindow::new().expect("window");
    kit::setup!(ui, "hyprshell-docs");
    let app = Rc::new(App {
        ui: ui.as_weak(),
        doc: RefCell::new(None),
        gen: RefCell::new(0),
        zoom: RefCell::new(1.0),
        fit: RefCell::new("width".into()),
        held: RefCell::new(Vec::new()),
        recents: RefCell::new(load_recents()),
        toast_timer: slint::Timer::default(),
        last_width: RefCell::new(0.0),
        pages_info: RefCell::new(Vec::new()),
        links: RefCell::new(Vec::new()),
        texts: RefCell::new(HashMap::new()),
        asked: RefCell::new(HashSet::new()),
        sel: RefCell::new(None),
        drag: RefCell::new(None),
        click: RefCell::new((std::time::Instant::now(), usize::MAX, 0.0, 0.0, 0)),
        hits: RefCell::new(Vec::new()),
        cur_hit: RefCell::new(0),
        search_id: RefCell::new(0),
        lit: RefCell::new(HashSet::new()),
        thumbs_held: RefCell::new(Vec::new()),
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    app.show_recents();

    let g = ui.global::<Docs>();
    let a = app.clone();
    g.on_need(move |p, gen| a.need(p, gen));
    let a = app.clone();
    g.on_open_recent(move |p| {
        let p = PathBuf::from(p.as_str());
        if p.exists() {
            a.open(p);
        } else {
            a.toast("That file has moved or gone");
        }
    });
    let a = app.clone();
    g.on_forget_recent(move |p| {
        a.recents.borrow_mut().retain(|r| r.path != p.as_str());
        save_recents(&a.recents.borrow());
        a.show_recents();
    });
    let a = app.clone();
    g.on_open_dialog(move || {
        let b = a.clone();
        kit::spawn(
            || kit::portal::open_file("Open a document", &[("Documents", &["*.pdf", "*.PDF", "*.cbz", "*.epub"]), ("All files", &["*"])]),
            move |p| {
                if let Some(p) = p {
                    b.open(p);
                }
            },
        );
    });
    let a = app.clone();
    g.on_zoom_by(move |f| {
        let z = (*a.zoom.borrow() * f).clamp(0.2, 6.0);
        *a.zoom.borrow_mut() = z;
        *a.fit.borrow_mut() = "none".into();
        let cur = a.ui().global::<Docs>().get_current();
        a.relayout();
        let w = a.ui.clone();
        slint::Timer::single_shot(Duration::from_millis(30), move || {
            if let Some(ui) = w.upgrade() {
                ui.invoke_go_to(cur);
            }
        });
    });
    let a = app.clone();
    g.on_set_fit(move |f| {
        *a.fit.borrow_mut() = f.to_string();
        let cur = a.ui().global::<Docs>().get_current();
        a.relayout();
        let w = a.ui.clone();
        slint::Timer::single_shot(Duration::from_millis(30), move || {
            if let Some(ui) = w.upgrade() {
                ui.invoke_go_to(cur);
            }
        });
    });
    let a = app.clone();
    g.on_need_thumb(move |p| {
        let scale = a.ui().window().scale_factor();
        a.send(Req::Thumb { page: p.max(0) as usize, width: 148.0 * scale });
    });
    let a = app.clone();
    g.on_find(move |q| a.find(q.as_str()));
    let a = app.clone();
    g.on_find_step(move |d| a.find_step(d));
    let a = app.clone();
    g.on_submit_password(move |p| {
        a.ui().global::<Docs>().set_need_password(false);
        a.send(Req::Password(p.to_string()));
    });
    let a = app.clone();
    g.on_set_look(move |l| a.set_look(l.as_str()));
    let a = app.clone();
    g.on_sel_down(move |p, x, y| a.sel_down(p.max(0) as usize, x, y));
    let a = app.clone();
    g.on_sel_move(move |p, x, y| a.sel_move(p.max(0) as usize, x, y));
    let a = app.clone();
    g.on_sel_up(move |p, x, y| a.sel_up(p.max(0) as usize, x, y));
    let a = app.clone();
    g.on_copy_selection(move || a.copy_selection());
    let a = app.clone();
    g.on_select_page(move || a.select_page());
    let a = app.clone();
    g.on_close(move || {
        a.remember();
        *a.doc.borrow_mut() = None;
        let ui = a.ui();
        let g = ui.global::<Docs>();
        g.set_need_password(false);
        g.set_mode("start".into());
    });
    let a = app.clone();
    g.on_scrolled(move |_| a.remember());
    let a = app.clone();
    g.on_go_chapter(move |i| {
        a.show_chapter(i);
        a.remember();
    });

    // A window resized while fitted re-fits.
    let a = app.clone();
    let watch = slint::Timer::default();
    watch.start(slint::TimerMode::Repeated, Duration::from_millis(300), move || {
        let ui = a.ui();
        if ui.global::<Docs>().get_mode() != "pages" || *a.fit.borrow() == "none" {
            return;
        }
        let w = ui.get_view_width() as f32;
        if (w - *a.last_width.borrow()).abs() > 2.0 {
            let cur = ui.global::<Docs>().get_current();
            a.relayout();
            ui.invoke_go_to(cur);
        }
    });

    if let Some(arg) = std::env::args().nth(1) {
        let p = kit::portal::uri_to_path(&arg).unwrap_or_else(|| PathBuf::from(&arg));
        let a = app.clone();
        slint::Timer::single_shot(Duration::from_millis(50), move || a.open(p));
    }

    let a = app.clone();
    ui.window().on_close_requested(move || {
        a.remember();
        slint::CloseRequestResponse::HideWindow
    });
    ui.run().expect("run");
    app.remember();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn natural_order() {
        let mut v = vec!["p10.jpg", "p2.jpg", "p1.jpg"];
        v.sort_by_key(|n| natural_key(n));
        assert_eq!(v, ["p1.jpg", "p2.jpg", "p10.jpg"]);
    }
    #[test]
    fn xhtml() {
        let p = paragraphs("<html><head><title>x</title></head><body><h1>One</h1><p>Hello <b>there</b>&nbsp;you.</p><p>Two</p></body></html>");
        assert_eq!(p, vec![("h1".into(), "One".into()), ("p".into(), "Hello there you.".into()), ("p".into(), "Two".into())]);
    }
}
