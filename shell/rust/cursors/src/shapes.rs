//! The shell's cursor set, drawn as SVG (what services/CursorShapes.js did
//! for the Quickshell shell, line for line).
//!
//! Drawn the way a system pointer is, not the way an icon is: each shape is
//! a solid silhouette — the body — inside a crisp, thin outline, over a soft
//! shadow. Dark is a near-black body with a white outline; light is a white
//! body with a dark outline. The accent runs round every shape as a fine
//! keyline between the body and the outline, and is the whole colour of
//! the busy ring's turning arc and of the badge on copy, link and the rest.
//!
//! Plain SVG only — paths, circles, strokes, transforms, opacity, no
//! filters — so every renderer draws it alike. Authored on a 24-unit grid
//! and scaled into the theme's 32-unit square.

use serde_json::{json, Value};

const S: f64 = 32.0 / 24.0;
const OUTLINE: f64 = 1.15;
const RIM: f64 = 0.5;

/// A number as JavaScript prints it: the shortest form that reads back
/// the same, which is also what Rust's Display gives.
fn n(v: f64) -> String {
    format!("{v}")
}

fn svg(body: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\" viewBox=\"0 0 32 32\"><g transform=\"scale({})\">{body}</g></svg>", n(S))
}

#[derive(Clone)]
struct Colours {
    base: String,
    ink: String,
    acc: String,
    top: String,
    bottom: String,
}

#[derive(Default)]
struct Shape<'a> {
    fills: Vec<String>,
    lines: Vec<&'a str>,
    line_width: Option<f64>,
    details: Vec<&'a str>,
}

/// A shadow under some geometry: offset down a little, built from widening
/// strokes that fade.
fn shadow(fills: &[String], lines: &[&str], line_width: f64) -> String {
    let mut out = String::from("<g transform=\"translate(0 0.8)\" stroke-linecap=\"round\" stroke-linejoin=\"round\">");
    for (w, o) in [(4.2, 0.03), (3.0, 0.045), (1.8, 0.065), (0.8, 0.08)] {
        out += &format!("<g stroke=\"#000\" stroke-opacity=\"{}\" fill=\"none\">", n(o));
        for f in fills {
            out += &format!("<path d=\"{f}\" stroke-width=\"{}\"/>", n(OUTLINE + RIM + w));
        }
        for l in lines {
            out += &format!("<path d=\"{l}\" stroke-width=\"{}\"/>", n(line_width + 2.0 * OUTLINE + w));
        }
        out += "</g>";
    }
    out += "<g fill=\"#000\" fill-opacity=\"0.14\" fill-rule=\"evenodd\">";
    for f in fills {
        out += &format!("<path d=\"{f}\"/>");
    }
    out + "</g></g>"
}

fn draw(sh: &Shape, c: &Colours) -> String {
    let lw = sh.line_width.unwrap_or(1.6);
    let mut out = shadow(&sh.fills, &sh.lines, lw);
    let ring = |colour: &str, reach: f64, with_lines: bool| {
        let mut r = format!("<g stroke=\"{colour}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" fill=\"{colour}\" fill-rule=\"evenodd\">");
        for f in &sh.fills {
            r += &format!("<path d=\"{f}\" stroke-width=\"{}\"/>", n(reach * 2.0));
        }
        if with_lines {
            for l in &sh.lines {
                r += &format!("<path d=\"{l}\" fill=\"none\" stroke-width=\"{}\"/>", n(lw + 2.0 * reach));
            }
        }
        r + "</g>"
    };
    out += &ring(&c.ink, OUTLINE + RIM, false);
    out += &ring(&c.ink, OUTLINE, true);
    out += &ring(&c.acc, RIM, false);
    if !sh.fills.is_empty() {
        out += &format!(
            "<defs><linearGradient id=\"sheen\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></linearGradient></defs>",
            c.top, c.bottom
        );
        for f in &sh.fills {
            out += &format!("<path d=\"{f}\" fill=\"url(#sheen)\" fill-rule=\"evenodd\"/>");
        }
    }
    for l in &sh.lines {
        out += &format!("<path d=\"{l}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>", c.base, n(lw));
    }
    for d in &sh.details {
        out += &format!("<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.7\" stroke-width=\"0.75\" stroke-linecap=\"round\"/>", c.ink);
    }
    out
}

fn circle(cx: f64, cy: f64, r: f64) -> String {
    format!(
        "M{} {}A{} {} 0 1 0 {} {}A{} {} 0 1 0 {} {}Z",
        n(cx - r),
        n(cy),
        n(r),
        n(r),
        n(cx + r),
        n(cy),
        n(r),
        n(r),
        n(cx - r),
        n(cy)
    )
}
fn g(transform: &str, body: &str) -> String {
    format!("<g transform=\"{transform}\">{body}</g>")
}
fn fills(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

const ARROW: &str = "M5.6 2.6 L5.6 19.1 L9.3 15.6 L11.7 21.1 L14.0 20.1 L11.7 14.8 L16.8 14.8 Z";
fn arrow(c: &Colours) -> String {
    draw(&Shape { fills: fills(&[ARROW]), ..Default::default() }, c)
}
const SMALL: &str = "translate(0.4 0.2) scale(0.84)";
fn small_arrow(c: &Colours) -> String {
    g(SMALL, &arrow(c))
}

fn badge(c: &Colours, mark: &str, dot: Option<(f64, f64)>) -> String {
    let (cx, cy, r) = (17.6, 17.6, 4.1);
    let mut out = shadow(&[circle(cx, cy, r)], &[], 0.0);
    out += &format!("<path d=\"{}\" fill=\"{}\"/>", circle(cx, cy, r + OUTLINE * 0.75), c.ink);
    out += &format!("<path d=\"{}\" fill=\"{}\"/>", circle(cx, cy, r), c.acc);
    if !mark.is_empty() {
        out += &format!("<path d=\"{mark}\" fill=\"none\" stroke=\"#fff\" stroke-width=\"1.25\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>");
    }
    if let Some((x, y)) = dot {
        out += &format!("<circle cx=\"{}\" cy=\"{}\" r=\"0.7\" fill=\"#fff\"/>", n(x), n(y));
    }
    out
}

const HAND: &str = "M9.2 12.2 V4.6 A1.55 1.55 0 0 1 12.3 4.6 V10.6 A1.5 1.5 0 0 1 15.3 10.6 V11.3 A1.5 1.5 0 0 1 18.3 11.3 V12 A1.45 1.45 0 0 1 21.2 12 V15.6 A5.6 5.6 0 0 1 15.6 21.2 H13.4 A5 5 0 0 1 9.4 19.2 L5.6 14.6 A1.55 1.55 0 0 1 7.9 12.5 L9.2 13.9 Z";
const OPEN_HAND: &str = "M8.6 12.6 V6.6 A1.45 1.45 0 0 1 11.5 6.6 V11.2 V4.8 A1.45 1.45 0 0 1 14.4 4.8 V11.2 V5.8 A1.45 1.45 0 0 1 17.3 5.8 V11.6 V8.2 A1.4 1.4 0 0 1 20.1 8.2 V15.4 A5.8 5.8 0 0 1 14.3 21.2 H13.2 A5 5 0 0 1 9.2 19.2 L5.2 14.2 A1.5 1.5 0 0 1 7.4 12.2 L8.6 13.4 Z";
const FIST: &str = "M8.6 13 V10.4 A1.45 1.45 0 0 1 11.5 10.4 V9.4 A1.45 1.45 0 0 1 14.4 9.4 V9.8 A1.45 1.45 0 0 1 17.3 9.8 V10.4 A1.4 1.4 0 0 1 20.1 10.4 V15.4 A5.8 5.8 0 0 1 14.3 21.2 H13.2 A5 5 0 0 1 9.2 19.2 L7.2 16.4 A1.5 1.5 0 0 1 8.6 14.2 Z";
const IBEAM: &str = "M9.4 4.6 C11 4.6 12 5.3 12 6.8 V17.2 C12 18.7 11 19.4 9.4 19.4 M14.6 4.6 C13 4.6 12 5.3 12 6.8 M14.6 19.4 C13 19.4 12 18.7 12 17.2";
fn ibeam(c: &Colours) -> String {
    draw(&Shape { lines: vec![IBEAM, "M10.4 12 H13.6"], line_width: Some(1.3), ..Default::default() }, c)
}

fn arc_path(cx: f64, cy: f64, r: f64, f: usize, frames: usize, sweep: f64) -> String {
    use std::f64::consts::PI;
    let a0 = (f as f64 / frames as f64) * PI * 2.0 - PI / 2.0;
    let a1 = a0 + PI * sweep;
    let p = |a: f64| (format!("{:.2}", cx + r * a.cos()), format!("{:.2}", cy + r * a.sin()));
    let (s, e) = (p(a0), p(a1));
    format!("M{} {} A{} {} 0 {} 1 {} {}", s.0, s.1, n(r), n(r), if sweep > 1.0 { 1 } else { 0 }, e.0, e.1)
}
fn spinner_at(c: &Colours, cx: f64, cy: f64, r: f64, f: usize, frames: usize) -> String {
    let mut out = draw(&Shape { fills: vec![circle(cx, cy, r)], ..Default::default() }, c);
    let tr = r * 0.62;
    out += &format!("<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.18\" stroke-width=\"{:.2}\"/>", circle(cx, cy, tr), c.ink, r * 0.22);
    out += &format!("<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\"/>", arc_path(cx, cy, tr, f, frames, 0.55), c.acc, r * 0.24);
    out
}

const NS: &str = "M12 3.6 L15.9 8.2 H12.95 V15.8 H15.9 L12 20.4 L8.1 15.8 H11.05 V8.2 H8.1 Z";
const SPLIT: [&str; 3] = ["M10.6 5 V19 H13.4 V5 Z", "M3.2 12 L7.9 7.6 V16.4 Z", "M20.8 12 L16.1 7.6 V16.4 Z"];
const MOVE: &str = "M12 2.8 L15.6 6.8 H13.15 V10.85 H17.2 V8.4 L21.2 12 L17.2 15.6 V13.15 H13.15 V17.2 H15.6 L12 21.2 L8.4 17.2 H10.85 V13.15 H6.8 V15.6 L2.8 12 L6.8 8.4 V10.85 H10.85 V6.8 H8.4 Z";
const CELL: &str = "M10.2 4.8 H13.8 V10.2 H19.2 V13.8 H13.8 V19.2 H10.2 V13.8 H4.8 V10.2 H10.2 Z";

fn magnifier(c: &Colours, plus: bool) -> String {
    let mut out = draw(&Shape { lines: vec!["M14.6 14.6 L19.8 19.8"], line_width: Some(2.6), ..Default::default() }, c);
    out += &draw(&Shape { fills: vec![circle(10.4, 10.4, 6.2)], ..Default::default() }, c);
    out += &format!(
        "<path d=\"M7.6 10.4 H13.2{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1.6\" stroke-linecap=\"round\"/>",
        if plus { " M10.4 7.6 V13.2" } else { "" },
        c.ink
    );
    out
}
fn not_allowed(c: &Colours) -> String {
    let ring = format!("{} {}", circle(12.0, 12.0, 7.4), circle(12.0, 12.0, 5.4));
    let mut out = draw(&Shape { fills: vec![ring], ..Default::default() }, c);
    out += &draw(&Shape { lines: vec!["M8.2 8.2 L15.8 15.8"], line_width: Some(2.0), ..Default::default() }, c);
    out
}

/// A colour moved towards white (t > 0) or black (t < 0).
fn shade(hex: &str, t: f64) -> String {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    let ch = [(v >> 16) & 255, (v >> 8) & 255, v & 255].map(|x| {
        let x = x as f64;
        (if t > 0.0 { x + (255.0 - x) * t } else { x * (1.0 + t) }).round() as u8
    });
    format!("#{:02x}{:02x}{:02x}", ch[0], ch[1], ch[2])
}

/// The whole set, as the spec `hyprshell-cursors` builds a theme from:
/// `base` the body, `ink` the outline and details, `acc` the accent.
pub fn shapes(base: &str, ink: &str, acc: &str) -> Vec<Value> {
    let dark = u32::from_str_radix(base.trim_start_matches('#'), 16).unwrap_or(0) < 0x808080;
    let c = Colours {
        base: base.into(),
        ink: ink.into(),
        acc: acc.into(),
        top: if dark { shade(base, 0.12) } else { base.into() },
        bottom: if dark { shade(base, -0.35) } else { shade(base, -0.09) },
    };
    let frames = 20;
    let spin: Vec<String> = (0..frames).map(|f| svg(&spinner_at(&c, 12.0, 12.0, 7.2, f, frames))).collect();
    let prog: Vec<String> = (0..frames).map(|f| svg(&(small_arrow(&c) + &spinner_at(&c, 17.6, 17.6, 4.6, f, frames)))).collect();
    let center = json!([0.5, 0.5]);
    let small_hot = json!([(0.4 + 5.6 * 0.84) / 24.0, (0.2 + 2.6 * 0.84) / 24.0]);
    let one = |name: &str, hot: &Value, frame: String, aliases: &[&str]| json!({ "name": name, "hot": hot, "frames": [frame], "aliases": aliases });
    let ns = |rot: &str| {
        let body = draw(&Shape { fills: fills(&[NS]), ..Default::default() }, &c);
        svg(&if rot.is_empty() { body } else { g(rot, &body) })
    };
    let hand = draw(&Shape { fills: fills(&[HAND]), details: vec!["M12.3 10.8 V13.4", "M15.3 11.5 V13.4", "M18.3 12.2 V13.6"], ..Default::default() }, &c);
    let open = draw(&Shape { fills: fills(&[OPEN_HAND]), details: vec!["M11.5 7 V12.6", "M14.4 5.4 V12.6", "M17.3 6.4 V12.8"], ..Default::default() }, &c);
    let fist = draw(&Shape { fills: fills(&[FIST]), details: vec!["M11.5 10.6 V12.8", "M14.4 10 V12.8", "M17.3 10.6 V12.8"], ..Default::default() }, &c);
    let split = draw(&Shape { fills: fills(&SPLIT), ..Default::default() }, &c);
    let with_badge = |mark: &str, dot: Option<(f64, f64)>| svg(&(small_arrow(&c) + &badge(&c, mark, dot)));
    vec![
        one("default", &json!([5.6 / 24.0, 2.6 / 24.0]), svg(&arrow(&c)), &["left_ptr", "arrow", "top_left_arrow", "left_arrow"]),
        one("pointer", &json!([10.75 / 24.0, 3.1 / 24.0]), svg(&hand), &["hand", "hand1", "hand2", "pointing_hand", "9d800788f1b08800ae810202380a0822", "e29285e634086352946a0e7090d73106"]),
        one("text", &center, svg(&ibeam(&c)), &["xterm", "ibeam"]),
        one("vertical-text", &center, svg(&g("rotate(90 12 12)", &ibeam(&c))), &[]),
        json!({ "name": "wait", "hot": center, "delay": 40, "frames": spin, "aliases": ["watch"] }),
        json!({ "name": "progress", "hot": small_hot, "delay": 40, "frames": prog,
                "aliases": ["left_ptr_watch", "half-busy", "08e8e1c95fe2fc01f976f1e063a24ccd", "3ecb610c1bf2410f44200f48c40d3599"] }),
        one(
            "crosshair",
            &center,
            svg(&draw(&Shape { lines: vec!["M12 3.8 V9.6", "M12 14.4 V20.2", "M3.8 12 H9.6", "M14.4 12 H20.2"], line_width: Some(1.4), ..Default::default() }, &c)),
            &["cross", "tcross", "cross_reverse", "diamond_cross"],
        ),
        one("cell", &center, svg(&draw(&Shape { fills: fills(&[CELL]), ..Default::default() }, &c)), &["plus"]),
        one("move", &center, svg(&draw(&Shape { fills: fills(&[MOVE]), ..Default::default() }, &c)), &["fleur", "size_all", "all-scroll", "dnd-move", "4498f0e0c1937ffe01fd06f973665830", "9081237383d90e509aa00f00170e968f"]),
        one("grab", &center, svg(&open), &["openhand", "5aca4d189052212118709018842178c0", "9141b49c8149039304290b508d208c40"]),
        one("grabbing", &center, svg(&fist), &["closedhand", "dnd-none", "208530c400c041818281048008011002", "fcf21c00b30f7e3f83fe0dfd12e71cff"]),
        one("ns-resize", &center, ns(""), &["n-resize", "s-resize", "top_side", "bottom_side", "sb_v_double_arrow", "v_double_arrow", "size_ver", "00008160000006810000408080010102"]),
        one("ew-resize", &center, ns("rotate(90 12 12)"), &["e-resize", "w-resize", "left_side", "right_side", "sb_h_double_arrow", "h_double_arrow", "size_hor", "028006030e0e7ebffc7f7070c0600140"]),
        one("nwse-resize", &center, ns("rotate(-45 12 12)"), &["nw-resize", "se-resize", "top_left_corner", "bottom_right_corner", "bd_double_arrow", "size_fdiag", "c7088f0f3e6c8088236ef8e1e3e70000"]),
        one("nesw-resize", &center, ns("rotate(45 12 12)"), &["ne-resize", "sw-resize", "top_right_corner", "bottom_left_corner", "fd_double_arrow", "size_bdiag", "fcf1c3c7cd4491d801f1e1c78f100000"]),
        one("col-resize", &center, svg(&split), &["split_h", "14fef782d02440884392942c11205230"]),
        one("row-resize", &center, svg(&g("rotate(90 12 12)", &split)), &["split_v", "2870a09082c103050810ffdffffe0204"]),
        one("not-allowed", &center, svg(&not_allowed(&c)), &["crossed_circle", "forbidden", "circle", "03b6e0fcb3499374a867c041f52298f0"]),
        one("no-drop", &small_hot, with_badge("M15.9 15.9 L19.3 19.3 M19.3 15.9 L15.9 19.3", None), &["dnd-no-drop"]),
        one(
            "help",
            &small_hot,
            with_badge("M16.2 16.5 A1.45 1.45 0 1 1 18.5 17.6 C17.9 18 17.6 18.3 17.6 18.8", Some((17.6, 20.3))),
            &["question_arrow", "whats_this", "left_ptr_help", "d9ce0ab605698f320427677b458ad60b", "5c6cd98b3f3ebcb1f9c7f1c204630408"],
        ),
        one("copy", &small_hot, with_badge("M17.6 15.5 V19.7 M15.5 17.6 H19.7", None), &["dnd-copy", "1081e37283d90000800003c07f3ef6bf", "6407b0e94181790501fd1e167b474872", "b66166c04f8c3109214a4fbd64a50fc8"]),
        one("alias", &small_hot, with_badge("M15.8 19.4 L19.2 16 M16.8 15.8 H19.4 V18.4", None), &["dnd-link", "link", "640fb0e74195791501fd1ed57b41487f", "3085a0e285430894940527032f8b26df", "a2a266d0498c3104214a47bd64ab0fc8"]),
        one("context-menu", &small_hot, with_badge("M15.7 16.3 H19.5 M15.7 18.9 H19.5", None), &[]),
        one("zoom-in", &json!([10.4 / 24.0, 10.4 / 24.0]), svg(&magnifier(&c, true)), &[]),
        one("zoom-out", &json!([10.4 / 24.0, 10.4 / 24.0]), svg(&magnifier(&c, false)), &[]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_as_javascript_does() {
        assert_eq!(n(2.0), "2");
        assert_eq!(n(1.65), "1.65");
        assert_eq!(n(32.0 / 24.0), "1.3333333333333333");
        assert_eq!(circle(12.0, 12.0, 7.2), "M4.8 12A7.2 7.2 0 1 0 19.2 12A7.2 7.2 0 1 0 4.8 12Z");
    }

    #[test]
    fn the_whole_set() {
        let s = shapes("#161515", "#ffffff", "#ec3013");
        assert_eq!(s.len(), 25);
        assert_eq!(s[0]["name"], "default");
        assert_eq!(s[4]["frames"].as_array().unwrap().len(), 20);
        // Every frame is SVG a renderer can read.
        for sh in &s {
            for f in sh["frames"].as_array().unwrap() {
                let f = f.as_str().unwrap();
                assert!(f.starts_with("<svg") && f.ends_with("</svg>"));
                assert!(resvg::usvg::Tree::from_str(f, &resvg::usvg::Options::default()).is_ok(), "{}", sh["name"]);
            }
        }
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn dump_for_comparison() {
    if let Some(p) = std::env::var_os("CURSOR_DUMP") {
        std::fs::write(p, serde_json::to_string(&shapes("#161515", "#ffffff", "#ec3013")).unwrap()).unwrap();
    }
}
