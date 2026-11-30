//! A helper for the Mail window: it keeps the HTML of recent messages and
//! answers over stdin/stdout.
//!
//!   R <id> <width> <scale> <bytes>\n<html>   draw it; replies a JSON line
//!       {"w":..,"h":..,"strips":[heights in device pixels]} and then the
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
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.first().copied() {
            Some("R") if f.len() == 5 => {
                let id: i64 = f[1].parse().unwrap_or(0);
                let width: u32 = f[2].parse().unwrap_or(600);
                let scale: f32 = f[3].parse().unwrap_or(1.0);
                let n: usize = f[4].parse().unwrap_or(0);
                let mut html = vec![0u8; n];
                if input.read_exact(&mut html).is_err() {
                    return;
                }
                // A default for mail that sets none: authors' own rules, coming after, win.
                let html = format!("<style>html{{font-family:system-ui,'Noto Sans',Arial,sans-serif;font-size:14px;line-height:1.45;color:#202124}}a{{color:#1a73e8}}img{{max-width:100%;height:auto}}</style>{}", String::from_utf8_lossy(&html));
                let mut doc = HtmlDocument::from_html(&html, DocumentConfig::default());
                let pw = (width.max(240) as f32 * scale).round() as u32;
                doc.set_viewport(Viewport::new(pw, 800, scale, ColorScheme::Light));
                doc.resolve(0.0);
                let content = doc.root_element().final_layout().size.height;
                let ph = ((content * scale).ceil() as u32).clamp(1, (MAX_H as f32 * scale) as u32);
                doc.set_viewport(Viewport::new(pw, ph, scale, ColorScheme::Light));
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
                let head = serde_json::json!({ "id": id, "w": pw, "h": ph, "strips": heights });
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
            _ => {}
        }
    }
}
