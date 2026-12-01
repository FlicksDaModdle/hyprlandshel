//! A web page as a proper PDF, made here: the page's own words as text in its fonts, its boxes and borders as
//! shapes, its links as links. Pictures (images, svg, canvas, background images) are cut from a snapshot of
//! the page. The page is laid out by the browser; this reads where everything ended up (see the capture in
//! the engine) and draws it again, cut into A4 pages.

use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, FillRule, Stroke};
use krilla::text::{Font, TextDirection};
use krilla::Document;
use krilla::action::{Action, LinkAction};
use serde_json::Value;
use std::collections::HashMap;

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MAX_PAGES: usize = 400;
/// The most height a single picture is cut to, in page pixels.
const MAX_CUT: f64 = 12000.0;

type Rgba = [f64; 4];

fn rgba(v: &Value) -> Option<Rgba> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?, a.get(3).and_then(|x| x.as_f64()).unwrap_or(1.0)])
}

fn fill(c: Rgba) -> Fill {
    Fill { paint: rgb::Color::new(c[0] as u8, c[1] as u8, c[2] as u8).into(), opacity: NormalizedF32::new(c[3].clamp(0.0, 1.0) as f32).unwrap_or(NormalizedF32::ONE), rule: FillRule::NonZero }
}

fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Option<krilla::geom::Path> {
    let mut pb = PathBuilder::new();
    pb.push_rect(Rect::from_xywh(x, y, w, h)?);
    pb.finish()
}

/// A rectangle with rounded corners.
fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<krilla::geom::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    if r < 0.5 {
        return rect_path(x, y, w, h);
    }
    let k = 0.5523 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

// ── fonts ───────────────────────────────────────────────────────────────

struct Fonts {
    db: fontdb::Database,
    generic: HashMap<&'static str, String>,
    cache: HashMap<(String, u16, bool), Option<Font>>,
}

fn fc_match(pattern: &str) -> Option<String> {
    let out = std::process::Command::new("fc-match").args(["-f", "%{family[0]}", pattern]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

impl Fonts {
    fn new() -> Fonts {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut generic = HashMap::new();
        for g in ["sans-serif", "serif", "monospace"] {
            if let Some(n) = fc_match(g) {
                generic.insert(g, n);
            }
        }
        Fonts { db, generic, cache: HashMap::new() }
    }

    /// The font for a CSS family list, weight and slant.
    fn get(&mut self, families: &str, weight: u32, italic: bool) -> Option<Font> {
        let wb = (weight.clamp(100, 900) / 100 * 100) as u16;
        let key = (families.to_string(), wb, italic);
        if let Some(f) = self.cache.get(&key) {
            return f.clone();
        }
        let mut names: Vec<String> = vec![];
        for f in families.split(',') {
            let f = f.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
            let low = f.to_lowercase();
            let name = match low.as_str() {
                "serif" | "ui-serif" => self.generic.get("serif").cloned(),
                "monospace" | "ui-monospace" => self.generic.get("monospace").cloned(),
                "sans-serif" | "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" | "cursive" | "fantasy" => self.generic.get("sans-serif").cloned(),
                _ if f.is_empty() => None,
                _ => Some(f),
            };
            if let Some(n) = name {
                names.push(n);
            }
        }
        if let Some(n) = self.generic.get("sans-serif") {
            names.push(n.clone());
        }
        let style = if italic { fontdb::Style::Italic } else { fontdb::Style::Normal };
        let mut found = None;
        for n in &names {
            let q = fontdb::Query { families: &[fontdb::Family::Name(n)], weight: fontdb::Weight(wb), stretch: fontdb::Stretch::Normal, style };
            if let Some(id) = self.db.query(&q) {
                found = Some(id);
                break;
            }
        }
        let font = found.and_then(|id| self.db.with_face_data(id, |data, index| Font::new(data.to_vec().into(), index)).flatten());
        self.cache.insert(key, font.clone());
        font
    }
}

// ── the page ────────────────────────────────────────────────────────────

enum Item {
    Box { x: f32, y: f32, w: f32, h: f32, bg: Rgba, radius: f32, borders: [Option<[f64; 5]>; 4] },
    Picture { x: f32, y: f32, w: f32, h: f32 },
    Text { text: String, x: f32, y: f32, w: f32, h: f32, family: String, size: f32, weight: u32, italic: bool, color: Rgba, deco: u8 },
    Link { x: f32, y: f32, w: f32, h: f32, href: String },
}

impl Item {
    fn span(&self) -> (f32, f32) {
        match self {
            Item::Box { y, h, .. } | Item::Picture { y, h, .. } | Item::Text { y, h, .. } | Item::Link { y, h, .. } => (*y, *y + *h),
        }
    }
}

fn parse(v: &Value) -> Vec<Item> {
    let f = |a: &Vec<Value>, i: usize| a.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32;
    let mut out = vec![];
    for it in v["items"].as_array().into_iter().flatten() {
        let Some(a) = it.as_array() else { continue };
        match a.first().and_then(|k| k.as_str()) {
            Some("b") => {
                let bg = a.get(5).and_then(rgba).unwrap_or([0.0; 4]);
                let mut borders = [None, None, None, None];
                if let Some(bs) = a.get(7).and_then(|b| b.as_array()) {
                    for (i, b) in bs.iter().take(4).enumerate() {
                        borders[i] = b.as_array().filter(|b| b.len() >= 5).map(|b| [b[0].as_f64().unwrap_or(0.0), b[1].as_f64().unwrap_or(0.0), b[2].as_f64().unwrap_or(0.0), b[3].as_f64().unwrap_or(0.0), b[4].as_f64().unwrap_or(1.0)]);
                    }
                }
                out.push(Item::Box { x: f(a, 1), y: f(a, 2), w: f(a, 3), h: f(a, 4), bg, radius: f(a, 6), borders });
            }
            Some("i") => out.push(Item::Picture { x: f(a, 1), y: f(a, 2), w: f(a, 3), h: f(a, 4) }),
            Some("t") => out.push(Item::Text {
                text: a.get(1).and_then(|t| t.as_str()).unwrap_or("").to_string(),
                x: f(a, 2),
                y: f(a, 3),
                w: f(a, 4),
                h: f(a, 5),
                family: a.get(6).and_then(|t| t.as_str()).unwrap_or("").to_string(),
                size: f(a, 7),
                weight: f(a, 8) as u32,
                italic: f(a, 9) > 0.5,
                color: a.get(10).and_then(rgba).unwrap_or([0.0, 0.0, 0.0, 1.0]),
                deco: f(a, 11) as u8,
            }),
            Some("l") => out.push(Item::Link { x: f(a, 1), y: f(a, 2), w: f(a, 3), h: f(a, 4), href: a.get(5).and_then(|t| t.as_str()).unwrap_or("").to_string() }),
            _ => {}
        }
    }
    out
}

/// A cut of the snapshot as a JPEG: the rectangle is in page pixels, `r` is picture pixels per page pixel.
fn cut(w: i32, h: i32, stride: usize, bgra: &[u8], r: f64, x: f32, y: f32, cw: f32, ch: f32) -> Option<Vec<u8>> {
    let x0 = ((x as f64 * r).floor() as i32).clamp(0, w);
    let y0 = ((y as f64 * r).floor() as i32).clamp(0, h);
    let x1 = (((x + cw) as f64 * r).ceil() as i32).clamp(0, w);
    let y1 = (((y + ch.min(MAX_CUT as f32)) as f64 * r).ceil() as i32).clamp(0, h);
    if x1 - x0 < 2 || y1 - y0 < 2 {
        return None;
    }
    let mut rgb = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 3) as usize);
    for yy in y0..y1 {
        let row = &bgra[yy as usize * stride + x0 as usize * 4..yy as usize * stride + x1 as usize * 4];
        for px in row.chunks_exact(4) {
            let a = px[3] as u16;
            rgb.push((px[2] as u16 + 255 - a).min(255) as u8);
            rgb.push((px[1] as u16 + 255 - a).min(255) as u8);
            rgb.push((px[0] as u16 + 255 - a).min(255) as u8);
        }
    }
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 88).encode(&rgb, (x1 - x0) as u32, (y1 - y0) as u32, image::ExtendedColorType::Rgb8).ok()?;
    Some(jpg)
}

/// The snapshot (blue first, `stride` bytes a row, `w` × `h`) and what the page's layout holds, as the engine sent
/// it, become a PDF: its title and bytes.
pub fn build(w: i32, h: i32, stride: usize, bgra: &[u8], json: &str) -> Option<(String, Vec<u8>)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let cw = v["w"].as_f64()?.max(1.0);
    let ch = v["h"].as_f64()?.max(1.0);
    let title = v["title"].as_str().unwrap_or("").to_string();
    if w <= 0 || h <= 0 || bgra.len() < stride * h as usize {
        return None;
    }
    let bg = v.get("bg").and_then(rgba).unwrap_or([255.0, 255.0, 255.0, 1.0]);
    let items = parse(&v);
    let r = w as f64 / cw; // snapshot pixels to a page pixel
    // The pages show the width the words take, with a margin, not the whole width of the window.
    let (mut tx0, mut tx1) = (f64::MAX, 0.0f64);
    for it in &items {
        if let Item::Text { x, w: tw, .. } = it {
            tx0 = tx0.min(*x as f64);
            tx1 = tx1.max((*x + *tw) as f64);
        }
    }
    let pad = 28.0;
    let (x0, vw) = if tx1 > tx0 { let x0 = (tx0 - pad).max(0.0); (x0, ((tx1 + pad).min(cw) - x0).max(320.0).min(cw - x0)) } else { (0.0, cw) };
    let s = PAGE_W as f64 / vw; // points to a page pixel
    let slice = PAGE_H as f64 / s; // page pixels per PDF page
    let pages = ((ch / slice).ceil() as usize).clamp(1, MAX_PAGES);
    let mut fonts = Fonts::new();
    let mut doc = Document::new();
    doc.set_metadata(Metadata::new().title(title.clone()).producer("Hyprshell Browser".to_string()));
    for i in 0..pages {
        let top = i as f64 * slice;
        let bottom = top + slice;
        let mut page = doc.start_page_with(PageSettings::from_wh(PAGE_W, PAGE_H)?);
        let mut links: Vec<(Rect, String)> = vec![];
        {
            let mut surf = page.surface();
            surf.set_fill(Some(fill(bg)));
            surf.draw_path(&rect_path(0.0, 0.0, PAGE_W, PAGE_H)?);
            surf.push_transform(&Transform::from_row(s as f32, 0.0, 0.0, s as f32, -(x0 * s) as f32, -(top * s) as f32));
            surf.push_clip_path(&rect_path(x0 as f32, top as f32, vw as f32, slice as f32)?, &FillRule::NonZero);
            for it in &items {
                let (y0, y1) = it.span();
                if (y1 as f64) < top || (y0 as f64) > bottom {
                    continue;
                }
                match it {
                    Item::Box { x, y, w: bw, h: bh, bg: c, radius, borders } => {
                        if c[3] > 0.0 {
                            if let Some(p) = round_rect(*x, *y, *bw, *bh, *radius) {
                                surf.set_stroke(None);
                                surf.set_fill(Some(fill(*c)));
                                surf.draw_path(&p);
                            }
                        }
                        let same = borders.iter().all(|b| b.is_some()) && borders.windows(2).all(|p| p[0] == p[1]);
                        if same {
                            if let Some(b) = borders[0] {
                                if let Some(p) = round_rect(*x + b[0] as f32 / 2.0, *y + b[0] as f32 / 2.0, *bw - b[0] as f32, *bh - b[0] as f32, (*radius - b[0] as f32 / 2.0).max(0.0)) {
                                    surf.set_fill(None);
                                    surf.set_stroke(Some(Stroke { paint: rgb::Color::new(b[1] as u8, b[2] as u8, b[3] as u8).into(), width: b[0] as f32, opacity: NormalizedF32::new(b[4].clamp(0.0, 1.0) as f32).unwrap_or(NormalizedF32::ONE), ..Default::default() }));
                                    surf.draw_path(&p);
                                    surf.set_stroke(None);
                                }
                            }
                        } else {
                            // Each side that has a border: a strip.
                            let sides = [(0usize, *x, *y, *bw, 0.0f32), (1, *x + *bw, *y, 0.0, *bh), (2, *x, *y + *bh, *bw, 0.0), (3, *x, *y, 0.0, *bh)];
                            for (i, sx, sy, sw, sh) in sides {
                                if let Some(b) = borders[i] {
                                    let t = b[0] as f32;
                                    let (rx, ry, rw, rh) = match i {
                                        0 => (sx, sy, sw, t),
                                        2 => (sx, sy - t, sw, t),
                                        1 => (sx - t, sy, t, sh),
                                        _ => (sx, sy, t, sh),
                                    };
                                    if let Some(p) = rect_path(rx, ry, rw, rh) {
                                        surf.set_fill(Some(fill([b[1], b[2], b[3], b[4]])));
                                        surf.draw_path(&p);
                                    }
                                }
                            }
                        }
                    }
                    Item::Picture { x, y, w: pw, h: ph } => {
                        if let Some(jpg) = cut(w, h, stride, bgra, r, *x, *y, *pw, *ph) {
                            if let Ok(img) = krilla::image::Image::from_jpeg(jpg.into(), true) {
                                if let Some(size) = Size::from_wh(*pw, (*ph).min(MAX_CUT as f32)) {
                                    surf.push_transform(&Transform::from_translate(*x, *y));
                                    surf.draw_image(img, size);
                                    surf.pop();
                                }
                            }
                        }
                    }
                    Item::Text { text, x, y, w: tw, h: th, family, size, weight, italic, color, deco } => {
                        let Some(font) = fonts.get(family, *weight, *italic) else { continue };
                        let baseline = *y + *th * 0.8;
                        surf.set_stroke(None);
                        surf.set_fill(Some(fill(*color)));
                        surf.draw_text(Point::from_xy(*x, baseline), font, *size, text, false, TextDirection::Auto);
                        if *deco > 0 {
                            let thick = (*size / 14.0).max(0.6);
                            let ly = if *deco == 1 { baseline + *size * 0.12 } else { baseline - *size * 0.3 };
                            if let Some(p) = rect_path(*x, ly, *tw, thick) {
                                surf.draw_path(&p);
                            }
                        }
                    }
                    Item::Link { x, y, w: lw, h: lh, href } => {
                        if let Some(rc) = Rect::from_xywh(((*x as f64 - x0) * s) as f32, ((*y as f64 - top) * s) as f32, (*lw as f64 * s) as f32, (*lh as f64 * s) as f32) {
                            links.push((rc, href.clone()));
                        }
                    }
                }
            }
            surf.pop();
            surf.pop();
            surf.finish();
        }
        for (rc, href) in links {
            page.add_annotation(Annotation::new_link(LinkAnnotation::new(rc, Target::Action(Action::Link(LinkAction::new(href)))), None));
        }
        page.finish();
    }
    let bytes = doc.finish().ok()?;
    Some((title, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_a_real_pdf() {
        let bgra = vec![255u8; 4 * 4 * 4];
        let json = r#"{"w":200,"h":100,"title":"Test","bg":[255,255,255,1],"items":[
            ["b",10,10,100,40,[200,220,255,1],6,[[2,0,0,0,1],[2,0,0,0,1],[2,0,0,0,1],[2,0,0,0,1]]],
            ["t","Hello",20,20,40,14,"sans-serif",14,400,0,[0,0,0,1],0],
            ["i",120,10,40,40],
            ["l",20,20,40,14,"https://example.com/"]]}"#;
        let (title, pdf) = build(4, 4, 16, &bgra, json).expect("a pdf");
        assert_eq!(title, "Test");
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.windows(4).any(|w| w == b"/URI"));
        assert!(pdf.len() > 800);
    }
}
