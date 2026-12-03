//! The face being looked for, drawn as the shell's lock screen and login screen draw it
//! (rshell/src/lock.rs, face_glyph): a lens of three arcs around a face in dots, the lens turning
//! and a band of light sweeping down while it looks; closing into a ring with a tick when it finds
//! you; dimmed, in the accent, when it doesn't.

use gpui::RenderImage;
use std::sync::Arc;

#[allow(clippy::too_many_arguments)]
fn svg(state: &str, ink: (u8, u8, u8), accent: (u8, u8, u8), sweep: f64, turn: f64, close: f64, tick: f64, dim: f64) -> String {
    let s = 100.0;
    let col = if matches!(state, "found" | "failed") { accent } else { ink };
    let c = format!("rgb({},{},{})", col.0, col.1, col.2);
    let lw = 4.5;
    let r = s / 2.0 - lw;
    let gap = (1.0 - close.clamp(0.0, 1.0)) * 0.55;
    let tau = std::f64::consts::TAU;
    let mut out = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{s}' height='{s}' viewBox='0 0 {s} {s}'>");
    for i in 0..3 {
        let a0 = turn + i as f64 * tau / 3.0 + gap / 2.0;
        let a1 = turn + (i + 1) as f64 * tau / 3.0 - gap / 2.0;
        let (x0, y0) = (50.0 + r * a0.cos(), 50.0 + r * a0.sin());
        let (x1, y1) = (50.0 + r * a1.cos(), 50.0 + r * a1.sin());
        let large = if a1 - a0 > std::f64::consts::PI { 1 } else { 0 };
        out += &format!("<path d='M {x0:.2} {y0:.2} A {r} {r} 0 {large} 1 {x1:.2} {y1:.2}' fill='none' stroke='{c}' stroke-width='{lw}' stroke-linecap='round'/>");
    }
    out += &format!("<circle cx='50' cy='50' r='{:.2}' fill='none' stroke='{c}' stroke-width='{:.2}' opacity='{:.3}'/>", r - lw * 1.6, lw * 0.5, 0.22 * (1.0 - tick));
    let fade = 1.0 - tick;
    if fade > 0.01 {
        let step = 0.075;
        let mut y = 0.2;
        while y <= 0.86 {
            let mut x = 0.2;
            while x <= 0.8 {
                let (hx, hy) = ((x - 0.5) / 0.17, (y - 0.42) / 0.2);
                let head = hx * hx + hy * hy <= 1.0;
                let (sx, sy) = ((x - 0.5) / 0.31, (y - 0.92) / 0.22);
                let shoulders = y > 0.68 && sx * sx + sy * sy <= 1.0;
                if (head || shoulders) && (x - 0.5f64).hypot(y - 0.5) < 0.36 {
                    let mut a = 0.35;
                    if sweep > -0.5 {
                        let t = (y - sweep) / 0.09;
                        a = 0.28 + 0.72 * (-t * t).exp();
                    } else if dim < 0.01 {
                        a = 0.75;
                    }
                    a *= (1.0 - 0.6 * dim) * fade;
                    out += &format!("<circle cx='{:.2}' cy='{:.2}' r='2.2' fill='{c}' opacity='{a:.3}'/>", x * s, y * s);
                }
                x += step;
            }
            y += step;
        }
    }
    if tick > 0.01 {
        let (p0, p1, p2) = ((33.0f64, 52.0f64), (45.0f64, 64.0f64), (68.0f64, 39.0f64));
        let l1 = (p1.0 - p0.0).hypot(p1.1 - p0.1);
        let l2 = (p2.0 - p1.0).hypot(p2.1 - p1.1);
        let mut d = tick.min(1.0) * (l1 + l2);
        let mut path = format!("M {} {} ", p0.0, p0.1);
        if d <= l1 {
            path += &format!("L {:.2} {:.2}", p0.0 + (p1.0 - p0.0) * d / l1, p0.1 + (p1.1 - p0.1) * d / l1);
        } else {
            d -= l1;
            path += &format!("L {} {} L {:.2} {:.2}", p1.0, p1.1, p1.0 + (p2.0 - p1.0) * d / l2, p1.1 + (p2.1 - p1.1) * d / l2);
        }
        out += &format!("<path d='{path}' fill='none' stroke='{c}' stroke-width='{:.2}' stroke-linecap='round' stroke-linejoin='round'/>", lw * 1.3);
    }
    out += "</svg>";
    out
}

fn rgb8(c: gpui::Rgba) -> (u8, u8, u8) {
    ((c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8)
}

/// One frame of it, `px` pixels square.
#[allow(clippy::too_many_arguments)]
pub fn image(px: u32, state: &str, ink: gpui::Rgba, accent: gpui::Rgba, sweep: f64, turn: f64, close: f64, tick: f64, dim: f64) -> Option<Arc<RenderImage>> {
    let data = svg(state, rgb8(ink), rgb8(accent), sweep, turn, close, tick, dim);
    let tree = resvg::usvg::Tree::from_str(&data, &resvg::usvg::Options::default()).ok()?;
    let mut pm = resvg::tiny_skia::Pixmap::new(px, px)?;
    let k = px as f32 / 100.0;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    // Premultiplied RGBA from the renderer; the window wants BGRA, as the site icons give it.
    let mut img = image::RgbaImage::new(px, px);
    for (o, p) in img.pixels_mut().zip(pm.pixels()) {
        let c = p.demultiply();
        *o = image::Rgba([c.blue(), c.green(), c.red(), c.alpha()]);
    }
    Some(Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(image::Frame::new(img), 1))))
}

/// Where the sweep and the turn are, `t` seconds into looking (the lock screen's timing).
pub fn motion(t: f64) -> (f64, f64) {
    ((t % 1.6) / 1.6 * 1.4 - 0.2, (t % 9.0) / 9.0 * std::f64::consts::TAU)
}
