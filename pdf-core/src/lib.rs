//! The PDF side shared by Documents and the browser: a thread that owns one document and answers with
//! pixels, text, search hits and thumbnails (PdfCraft's renderer, https://github.com/storytold/pdfcraft).

use pdfcraft_render as pc;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::Arc;

pub use pdfcraft_render as render;

pub enum Req {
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
pub struct Hit {
    pub page: usize,
    pub rects: Vec<[f32; 4]>,
}

/// What the sidebar's outline shows: title, page, how deep it sits.
pub struct OutlineRow {
    pub title: String,
    pub page: usize,
    pub depth: i32,
}

pub enum Reply {
    Opened { sizes: Vec<(f32, f32)> },
    NeedsPassword { wrong: bool },
    Info { pages: Vec<pc::PageInfo>, links: Vec<pc::Link>, outline: Vec<OutlineRow> },
    Rendered { page: usize, gen: i32, w: u32, h: u32, rgba: Vec<u8> },
    Thumb { page: usize, w: u32, h: u32, rgba: Vec<u8> },
    Text { page: usize, text: Arc<pc::PageText> },
    Found { id: i32, hits: Vec<Hit>, done: bool },
    Failed(String),
}

pub fn flatten_outline(items: &[pc::OutlineItem], depth: i32, out: &mut Vec<OutlineRow>) {
    for i in items {
        if let Some(page) = i.page {
            out.push(OutlineRow { title: i.title.clone(), page, depth });
        }
        flatten_outline(&i.children, depth + 1, out);
    }
}

/// The PDF's thread: owns the document, answers with pixels, text, search hits.
pub fn pdf_worker(path: PathBuf, rx: Receiver<Req>, reply: impl Fn(Reply) + Send + 'static) {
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

