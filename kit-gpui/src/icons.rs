//! The shell's glyphs as SVG, made on demand: strokes two device pixels wide
//! whatever the size, the accent part drawn separately so it can take its own
//! colour.

use crate::glyphs::GLYPHS;
use gpui::{div, prelude::*, px, svg, AssetSource, Rgba, SharedString, Transformation};
use std::borrow::Cow;

pub struct Assets;

fn svg_for(name: &str, part: &str, size10: u32) -> Option<String> {
    let g = glyph(name)?;
    let size = size10 as f32 / 10.0;
    let stroke = (2.0 * 24.0 / size.max(1.0)).max(2.0);
    let path = |d: &str| format!(r#"<path d="{d}" fill="none" stroke="white" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round"/>"#);
    let mut body = String::new();
    let (dx, dy, dr) = g.dot;
    let dot = if dr > 0.0 { format!(r#"<circle cx="{dx}" cy="{dy}" r="{dr}" fill="white"/>"#) } else { String::new() };
    match part {
        "ink" => {
            if !g.ink.is_empty() { body += &path(g.ink); }
            if !g.dot_acc { body += &dot; }
        }
        "acc" => {
            if !g.acc.is_empty() { body += &path(g.acc); }
            if g.dot_acc { body += &dot; }
        }
        "fill" => {
            if !g.fill.is_empty() { body += &format!(r#"<path d="{}" fill="white"/>"#, g.fill); }
        }
        _ => return None,
    }
    Some(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">{body}</svg>"#))
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        // icon/<name>/<part>/<size × 10>.svg
        let p: Vec<&str> = path.trim_end_matches(".svg").split('/').collect();
        if p.len() == 4 && p[0] == "icon" {
            if let Ok(s) = p[3].parse::<u32>() {
                return Ok(svg_for(p[1], p[2], s).map(|s| Cow::Owned(s.into_bytes())));
            }
        }
        Ok(None)
    }
    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// One glyph: `ink` for the strokes, `accent` for the accent part (the same
/// colour when `mono`), flipped sideways when `mirrored`.
pub fn icon(name: &str, size: f32, ink: Rgba, accent: Rgba, mono: bool, mirrored: bool) -> impl IntoElement {
    let s10 = (size * 10.0).round() as u32;
    let layer = move |part: &str, c: Rgba| {
        let mut s = svg().path(SharedString::from(format!("icon/{name}/{part}/{s10}.svg"))).size(px(size)).text_color(c).absolute().top_0().left_0();
        if mirrored {
            s = s.with_transformation(Transformation::scale(gpui::size(-1.0, 1.0)));
        }
        s
    };
    let acc = if mono { ink } else { accent };
    // Only the parts the glyph has (most have one or two): fewer elements to lay out and draw.
    let (has_ink, has_acc, has_fill) = match glyph(name) {
        Some(g) => {
            let dot = g.dot.2 > 0.0;
            (!g.ink.is_empty() || (dot && !g.dot_acc), !g.acc.is_empty() || (dot && g.dot_acc), !g.fill.is_empty())
        }
        None => (false, false, false),
    };
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .when(has_ink, |d| d.child(layer("ink", ink)))
        .when(has_acc, |d| d.child(layer("acc", acc)))
        .when(has_fill, |d| d.child(layer("fill", acc)))
}

/// A glyph by its name (looked up in a map: icons are drawn every frame).
fn glyph(name: &str) -> Option<&'static crate::glyphs::Glyph> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static MAP: OnceLock<HashMap<&'static str, &'static crate::glyphs::Glyph>> = OnceLock::new();
    MAP.get_or_init(|| GLYPHS.iter().map(|g| (g.name, g)).collect()).get(name).copied()
}
