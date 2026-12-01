//! A web page as a PDF, made here: the page's picture cut into A4 pages, with its words laid over it as
//! invisible text in the places they were, so the PDF can be searched and copied from.

use serde_json::Value;

const PAGE_W: f64 = 595.28;
const PAGE_H: f64 = 841.89;
const MAX_PAGES: usize = 300;

/// How wide a word is in Helvetica, in ems, near enough to scale it to its box.
fn em_width(c: char) -> f64 {
    match c {
        'i' | 'j' | 'l' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | ' ' => 0.26,
        'f' | 't' | 'r' | 'I' | '(' | ')' | '[' | ']' | '-' => 0.33,
        'm' | 'M' | 'W' | 'w' => 0.85,
        'A'..='Z' => 0.68,
        '0'..='9' => 0.556,
        _ => 0.54,
    }
}

fn pdf_string(s: &str) -> Vec<u8> {
    let mut out = vec![b'('];
    for c in s.chars() {
        let b = if (c as u32) < 256 && (c as u32) >= 32 { c as u32 as u8 } else { b'?' };
        if matches!(b, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out.push(b')');
    out
}

struct Writer {
    buf: Vec<u8>,
    offsets: Vec<usize>,
}

impl Writer {
    fn new() -> Writer {
        Writer { buf: b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec(), offsets: vec![] }
    }

    /// Objects are numbered from 1 in the order they are added.
    fn add(&mut self, dict: &str, stream: Option<&[u8]>) -> usize {
        self.offsets.push(self.buf.len());
        let id = self.offsets.len();
        self.buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        match stream {
            Some(data) => {
                self.buf.extend_from_slice(format!("<< {dict} /Length {} >>\nstream\n", data.len()).as_bytes());
                self.buf.extend_from_slice(data);
                self.buf.extend_from_slice(b"\nendstream\n");
            }
            None => self.buf.extend_from_slice(format!("<< {dict} >>\n").as_bytes()),
        }
        self.buf.extend_from_slice(b"endobj\n");
        id
    }

    fn finish(mut self, root: usize, info: usize) -> Vec<u8> {
        let xref = self.buf.len();
        self.buf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", self.offsets.len() + 1).as_bytes());
        for o in &self.offsets {
            self.buf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        self.buf.extend_from_slice(format!("trailer\n<< /Size {} /Root {root} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n", self.offsets.len() + 1).as_bytes());
        self.buf
    }
}

/// The picture (blue first, `stride` bytes a row, `w` × `h`) and the page's words as the engine sent them
/// ({w, h, title, runs: [[text, x, y, width, height]]} in the page's own pixels) become a PDF: its title and bytes.
pub fn build(w: i32, h: i32, stride: usize, bgra: &[u8], json: &str) -> Option<(String, Vec<u8>)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let cw = v["w"].as_f64()?.max(1.0);
    let ch = v["h"].as_f64()?.max(1.0);
    let title = v["title"].as_str().unwrap_or("").to_string();
    if w <= 0 || h <= 0 || bgra.len() < stride * h as usize {
        return None;
    }
    let runs: Vec<(&str, f64, f64, f64, f64)> = v["runs"].as_array()?.iter().filter_map(|r| Some((r[0].as_str()?, r[1].as_f64()?, r[2].as_f64()?, r[3].as_f64()?, r[4].as_f64()?))).collect();
    let r = w as f64 / cw; // picture pixels to a page pixel
    let s = PAGE_W / cw; // points to a page pixel
    let slice_css = PAGE_H / s;
    let pages = ((ch / slice_css).ceil() as usize).clamp(1, MAX_PAGES);

    let mut pdf = Writer::new();
    // 1 catalog, 2 pages, 3 font, 4 info are placed first so their numbers are known.
    let catalog = pdf.add("/Type /Catalog /Pages 2 0 R", None);
    let pages_id = pdf.add("", None); // replaced below
    let font = pdf.add("/Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding", None);
    let ascii_title: String = title.chars().filter(|c| c.is_ascii() && *c != '(' && *c != ')' && *c != '\\').take(120).collect();
    let info = pdf.add(&format!("/Title ({ascii_title}) /Producer (Hyprshell Browser)"), None);
    let mut kids = vec![];
    let mut page_objs = vec![];
    for i in 0..pages {
        let y0 = (i as f64 * slice_css * r).round() as i32;
        let y1 = (((i + 1) as f64 * slice_css * r).round() as i32).min(h);
        if y1 <= y0 {
            break;
        }
        let sh = (y1 - y0) as u32;
        let mut rgb = Vec::with_capacity(w as usize * sh as usize * 3);
        for y in y0..y1 {
            let row = &bgra[y as usize * stride..y as usize * stride + w as usize * 4];
            for px in row.chunks_exact(4) {
                // Premultiplied over white.
                let a = px[3] as u16;
                rgb.push((px[2] as u16 + 255 - a).min(255) as u8);
                rgb.push((px[1] as u16 + 255 - a).min(255) as u8);
                rgb.push((px[0] as u16 + 255 - a).min(255) as u8);
            }
        }
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 85).encode(&rgb, w as u32, sh, image::ExtendedColorType::Rgb8).ok()?;
        let img_h_pt = sh as f64 / r * s;
        let img = pdf.add(&format!("/Type /XObject /Subtype /Image /Width {w} /Height {sh} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"), Some(&jpg));
        let mut content = format!("q {PAGE_W:.2} 0 0 {img_h_pt:.2} 0 {:.2} cm /Im0 Do Q\nBT 3 Tr\n", PAGE_H - img_h_pt).into_bytes();
        let (top, bottom) = (i as f64 * slice_css, (i + 1) as f64 * slice_css);
        for (text, x, y, rw, rh) in &runs {
            if *y < top || *y >= bottom {
                continue;
            }
            let hpt = rh * s;
            let fs = (hpt * 0.8).max(1.0);
            let natural: f64 = text.chars().map(em_width).sum::<f64>() * fs;
            let tz = if natural > 0.0 { (rw * s / natural * 100.0).clamp(10.0, 400.0) } else { 100.0 };
            let baseline = PAGE_H - ((y - top) * s + hpt * 0.8);
            content.extend_from_slice(format!("/F1 {fs:.2} Tf {tz:.1} Tz 1 0 0 1 {:.2} {:.2} Tm ", x * s, baseline).as_bytes());
            content.extend_from_slice(&pdf_string(text));
            content.extend_from_slice(b" Tj\n");
        }
        content.extend_from_slice(b"ET\n");
        let c = pdf.add("", Some(&content));
        let page = pdf.add(&format!("/Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {PAGE_W:.2} {PAGE_H:.2}] /Resources << /XObject << /Im0 {img} 0 R >> /Font << /F1 {font} 0 R >> >> /Contents {c} 0 R"), None);
        kids.push(page);
        page_objs.push(page);
    }
    // The pages object, now that its children are known: written over the empty one by rebuilding it last.
    let kids_s: String = kids.iter().map(|k| format!("{k} 0 R")).collect::<Vec<_>>().join(" ");
    let mut out = pdf;
    let at = out.offsets[pages_id - 1];
    // The placeholder is the same place in the file; replace it in place with a longer body by appending a new
    // object and pointing the table at it.
    let _ = at;
    out.offsets[pages_id - 1] = out.buf.len();
    out.buf.extend_from_slice(format!("{pages_id} 0 obj\n<< /Type /Pages /Count {} /Kids [{kids_s}] >>\nendobj\n", kids.len()).as_bytes());
    Some((title, out.finish(catalog, info)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_a_pdf_with_text() {
        // 2×2 white picture, two words.
        let bgra = vec![255u8; 2 * 2 * 4];
        let json = r#"{"w":100,"h":100,"title":"T (x)","runs":[["Hello",10,10,40,12],["wörld",60,10,30,12]]}"#;
        let (title, pdf) = build(2, 2, 8, &bgra, json).unwrap();
        assert_eq!(title, "T (x)");
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.starts_with("%PDF-1.4"));
        assert!(s.contains("/Type /Pages /Count 1"));
        assert!(s.contains("(Hello) Tj"));
        assert!(s.contains("(w?rld) Tj") || s.contains("(w\u{f6}rld) Tj") || s.contains("rld) Tj"));
        assert!(s.trim_end().ends_with("%%EOF"));
    }
}
