//! A helper for the Mail window: it keeps the HTML of recent messages and
//! answers over stdin/stdout.
//!
//!   R <id> <width> <scale> <bytes> <allow>\n<html>   draw it (allow=1 fetches
//!       pictures from the web first); replies a JSON line
//!       {"w":..,"h":..,"strips":[heights in device pixels],"blocked":n} and then the
//!       strips as raw BGRA, in order.
//!   L <id> <x> <y>\n                         the link there: a JSON line
//!       {"href":"…"} or {"href":null}.
//!
//! Nothing runs and nothing is fetched: no scripts, no network provider, so
//! pictures that live on the web stay unloaded.

use anyrender::render_to_buffer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_paint::paint_scene;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use std::collections::VecDeque;
use std::io::{BufRead, Read, Write};

const STRIP: u32 = 2048;
const MAX_H: u32 = 30000;

fn main() {
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut docs: VecDeque<(i64, f32, HtmlDocument)> = VecDeque::new();
    let mut cache: std::collections::HashMap<String, Option<String>> = Default::default();
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.first().copied() {
            Some("R") if f.len() == 6 => {
                let id: i64 = f[1].parse().unwrap_or(0);
                let width: u32 = f[2].parse().unwrap_or(600);
                let scale: f32 = f[3].parse().unwrap_or(1.0);
                let n: usize = f[4].parse().unwrap_or(0);
                let allow = f[5] == "1";
                let mut html = vec![0u8; n];
                if input.read_exact(&mut html).is_err() {
                    return;
                }
                // A default for mail that sets none: authors' own rules, coming after, win.
                let (html, blocked) = web_images(&String::from_utf8_lossy(&html), allow, &mut cache);
                let html = format!("<style>html{{font-family:system-ui,'Noto Sans',Arial,sans-serif;font-size:14px;line-height:1.45;color:#202124}}a{{color:#1a73e8}}img{{max-width:100%;height:auto}}</style>{}", html);
                let cfg = DocumentConfig { net_provider: Some(std::sync::Arc::new(DataOnly)), ..Default::default() };
                let mut doc = HtmlDocument::from_html(&html, cfg);
                // Pictures arrive as messages to the document: take them in before laying out.
                doc.handle_messages();
                let pw = (width.max(240) as f32 * scale).round() as u32;
                doc.set_viewport(Viewport::new(pw, 800, scale, ColorScheme::Light));
                doc.resolve(0.0);
                let content = doc.root_element().final_layout().size.height;
                let ph = ((content * scale).ceil() as u32).clamp(1, (MAX_H as f32 * scale) as u32);
                doc.set_viewport(Viewport::new(pw, ph, scale, ColorScheme::Light));
                doc.handle_messages();
                doc.resolve(0.0);
                let step = (STRIP as f32 * scale) as u32;
                let mut strips: Vec<Vec<u8>> = vec![];
                let mut heights = vec![];
                let mut y = 0;
                while y < ph {
                    let sh = step.min(ph - y);
                    let mut buf = render_to_buffer::<VelloCpuImageRenderer, _>(|s| paint_scene(s, &mut doc, scale as f64, pw, sh, 0, y), pw, sh);
                    for px in buf.chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                    strips.push(buf);
                    heights.push(sh);
                    y += sh;
                }
                let head = serde_json::json!({ "id": id, "w": pw, "h": ph, "strips": heights, "blocked": blocked });
                let _ = writeln!(out, "{head}");
                for s in &strips {
                    let _ = out.write_all(s);
                }
                let _ = out.flush();
                docs.retain(|d| d.0 != id);
                docs.push_back((id, scale, doc));
                while docs.len() > 6 {
                    docs.pop_front();
                }
            }
            Some("L") if f.len() == 4 => {
                let id: i64 = f[1].parse().unwrap_or(0);
                let (x, y): (f32, f32) = (f[2].parse().unwrap_or(0.0), f[3].parse().unwrap_or(0.0));
                let mut href = serde_json::Value::Null;
                if let Some((_, _, doc)) = docs.iter().find(|d| d.0 == id) {
                    if let Some(hit) = doc.hit(x, y) {
                        for nid in doc.node_chain(hit.node_id) {
                            let Some(node) = doc.get_node(nid) else { break };
                            if let Some(el) = node.element_data() {
                                if &*el.name.local == "a" {
                                    if let Some(h) = node.attr(blitz_dom::local_name!("href")) {
                                        href = serde_json::json!(h);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                let _ = writeln!(out, "{}", serde_json::json!({ "href": href }));
                let _ = out.flush();
            }
            Some("T") if f.len() == 2 => {
                let id: i64 = f[1].parse().unwrap_or(0);
                let v = match docs.iter().find(|d| d.0 == id) {
                    Some((_, scale, doc)) => text_layer(doc, *scale),
                    None => serde_json::json!({ "lines": [], "links": [] }),
                };
                let _ = writeln!(out, "{v}");
                let _ = out.flush();
            }
            _ => {}
        }
    }
}

/// Where every piece of text sits, so the window can select and copy it:
/// lines in reading order, each a list of [text, x, width, link] in CSS pixels
/// from the top-left of the message; `link` indexes `links`, or is -1.
fn text_layer(doc: &HtmlDocument, scale: f32) -> serde_json::Value {
    use parley::PositionedLayoutItem;
    let mut links: Vec<String> = vec![];
    let mut lines = vec![];
    let mut roots = vec![];
    doc.visit(|id, node| {
        if node.flags.is_inline_root() {
            roots.push(id);
        }
    });
    for (ri, rid) in roots.into_iter().enumerate() {
        let Some(node) = doc.get_node(rid) else { continue };
        let Some(el) = node.element_data() else { continue };
        let Some(data) = el.inline_layout_data.as_ref() else { continue };
        let lay = node.final_layout();
        let abs = node.absolute_position(0.0, 0.0);
        let ox = abs.x + lay.padding.left + lay.border.left + data.content_box_subpixel_offset.x;
        let oy = abs.y + lay.padding.top + lay.border.top + data.content_box_subpixel_offset.y + data.block_offset;
        for line in data.layout.lines() {
            let m = line.metrics();
            let mut cl = vec![];
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(gr) = item else { continue };
                let href = {
                    let mut found = None;
                    for nid in doc.node_chain(gr.style().brush.id) {
                        let Some(n) = doc.get_node(nid) else { break };
                        if n.element_data().is_some_and(|e| &*e.name.local == "a") {
                            found = n.attr(blitz_dom::local_name!("href")).map(str::to_string);
                            break;
                        }
                    }
                    found
                };
                let li = match href {
                    Some(h) => match links.iter().position(|x| *x == h) {
                        Some(i) => i as i64,
                        None => {
                            links.push(h);
                            links.len() as i64 - 1
                        }
                    },
                    None => -1,
                };
                let mut x = gr.offset() / scale;
                for c in gr.run().visual_clusters() {
                    let r = c.text_range();
                    let t = data.text.get(r).unwrap_or("");
                    let w = c.advance() / scale;
                    if !t.is_empty() {
                        cl.push(serde_json::json!([t, ox + x, w, li]));
                    }
                    x += w;
                }
            }
            if !cl.is_empty() {
                lines.push(serde_json::json!({ "y": oy + m.block_min_coord / scale, "h": (m.block_max_coord - m.block_min_coord) / scale, "root": ri, "c": cl }));
            }
        }
    }
    serde_json::json!({ "lines": lines, "links": links })
}

const MAX_IMAGE: u64 = 6 * 1024 * 1024;
const MAX_IMAGES: usize = 30;

/// Pictures that live on the web: with `allow`, each is fetched (no cookies, no
/// referrer, a plain agent, short timeouts, a size cap) and put in the page as a
/// data: URL; without, they are left out. Returns the page and how many were left out.
fn web_images(html: &str, allow: bool, cache: &mut std::collections::HashMap<String, Option<String>>) -> (String, usize) {
    use regex::Regex;
    let attr = Regex::new(r#"(?i)\b(src|background)\s*=\s*(["'])\s*(https?://[^"']+?)\s*(["'])"#).unwrap();
    let css = Regex::new(r#"(?i)url\(\s*(["']?)\s*(https?://[^)"']+?)\s*(["']?)\s*\)"#).unwrap();
    let mut urls: Vec<String> = vec![];
    for c in attr.captures_iter(html) {
        urls.push(c[3].replace("&amp;", "&"));
    }
    for c in css.captures_iter(html) {
        urls.push(c[2].replace("&amp;", "&"));
    }
    urls.sort();
    urls.dedup();
    if urls.is_empty() {
        return (html.to_string(), 0);
    }
    if !allow {
        // Left out: the picture's address is blanked so nothing is asked for.
        let out = attr.replace_all(html, "$1=$2$4");
        let out = css.replace_all(&out, "url()");
        return (out.to_string(), urls.len());
    }
    let todo: Vec<String> = urls.iter().filter(|u| !cache.contains_key(*u)).take(MAX_IMAGES).cloned().collect();
    let fetched: Vec<(String, Option<String>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = todo.iter().map(|u| sc.spawn(move || (u.clone(), fetch(u)))).collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    for (u, d) in fetched {
        if cache.len() > 120 {
            cache.clear();
        }
        cache.insert(u, d);
    }
    let get = |u: &str| cache.get(&u.replace("&amp;", "&")).cloned().flatten();
    let out = attr.replace_all(html, |c: &regex::Captures| match get(&c[3]) {
        Some(d) => format!("{}={}{}{}", &c[1], &c[2], d, &c[4]),
        None => format!("{}={}{}", &c[1], &c[2], &c[4]),
    });
    let out = css.replace_all(&out, |c: &regex::Captures| match get(&c[2]) {
        Some(d) => format!("url({}{}{})", &c[1], d, &c[3]),
        None => "url()".to_string(),
    });
    (out.to_string(), 0)
}

fn fetch(url: &str) -> Option<String> {
    use base64::Engine;
    use std::io::Read;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(12))
        .redirects(3)
        .user_agent("Mozilla/5.0")
        .build();
    let r = agent.get(url).call().ok()?;
    let ctype = r.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let mut buf = vec![];
    r.into_reader().take(MAX_IMAGE + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_IMAGE || buf.is_empty() {
        return None;
    }
    let mime = if ctype.starts_with("image/") {
        ctype
    } else if buf.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png".into()
    } else if buf.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg".into()
    } else if buf.starts_with(b"GIF8") {
        "image/gif".into()
    } else if buf.len() > 12 && &buf[8..12] == b"WEBP" {
        "image/webp".into()
    } else {
        return None;
    };
    Some(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&buf)))
}

/// The only resources a message may load are the ones inside it: data: URLs
/// (embedded pictures, and web pictures fetched beforehand). Everything else,
/// stylesheets and fonts from the web included, is refused.
struct DataOnly;

impl NetProvider for DataOnly {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        use base64::Engine;
        let url = request.url.as_str().to_string();
        let Some(rest) = url.strip_prefix("data:") else {
            return handler.error(url, "not loaded".into());
        };
        let Some((meta, data)) = rest.split_once(',') else {
            return handler.error(url, "bad data URL".into());
        };
        let bytes = if meta.ends_with(";base64") {
            base64::engine::general_purpose::STANDARD.decode(data.trim().as_bytes()).ok()
        } else {
            Some(percent_decode(data))
        };
        match bytes {
            Some(b) => handler.bytes(url, Bytes::from(b)),
            None => handler.error(url, "bad data URL".into()),
        }
    }
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}
