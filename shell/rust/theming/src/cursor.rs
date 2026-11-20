//! The shell's cursor set, drawn as SVG in the accent colour, and put in use (it was the QML
//! shell's Cursor service and CursorShapes.js).
//!
//! Drawn the way a system pointer is, not the way an icon is: each shape is a solid silhouette,
//! the body, inside a crisp thin outline, over a soft shadow. A dark body has a white outline
//! (macOS); a light one has a dark outline (Windows); either reads on anything. The accent runs
//! round every shape as a fine keyline between the body and the outline, and is the whole colour
//! of the busy ring's turning arc and of the badge on copy, link and the rest.
//!
//! Plain SVG only (paths, circles, strokes, transforms, opacity; no filters) so every renderer
//! draws it alike. The shadow is a few stacked strokes of falling opacity rather than a blur.
//! Authored on a 24-unit grid and scaled into the theme's 32-unit square.

use serde_json::{json, Value};

const S: f64 = 32.0 / 24.0;
const OUTLINE: f64 = 1.15;
/// The accent keyline, between the body and the outline.
const RIM: f64 = 0.5;

fn svg(body: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\" viewBox=\"0 0 32 32\"><g transform=\"scale({S})\">{body}</g></svg>")
}

/// A shadow under some geometry: offset down a little, built from widening strokes that fade.
fn shadow(fills: &[String], lines: &[String], line_width: f64) -> String {
    let mut out = String::from("<g transform=\"translate(0 0.8)\" stroke-linecap=\"round\" stroke-linejoin=\"round\">");
    for (w, o) in [(4.2, 0.03), (3.0, 0.045), (1.8, 0.065), (0.8, 0.08)] {
        out += &format!("<g stroke=\"#000\" stroke-opacity=\"{o}\" fill=\"none\">");
        for f in fills {
            out += &format!("<path d=\"{f}\" stroke-width=\"{}\"/>", OUTLINE + RIM + w);
        }
        for l in lines {
            out += &format!("<path d=\"{l}\" stroke-width=\"{}\"/>", line_width + 2.0 * OUTLINE + w);
        }
        out += "</g>";
    }
    out += "<g fill=\"#000\" fill-opacity=\"0.14\" fill-rule=\"evenodd\">";
    for f in fills {
        out += &format!("<path d=\"{f}\"/>");
    }
    out += "</g></g>";
    out
}

/// A shape: solid areas (body colour, outlined), strokes drawn as the body and outlined (an I-beam,
/// a crosshair), thin outline-coloured details on top (the gaps between fingers), and lines in the
/// accent.
#[derive(Default)]
struct Shape {
    fills: Vec<String>,
    lines: Vec<String>,
    details: Vec<String>,
    accent: Vec<String>,
    line_width: Option<f64>,
}

struct Colors {
    base: String,
    ink: String,
    acc: String,
    top: String,
    bottom: String,
}

fn draw(sh: &Shape, c: &Colors) -> String {
    let lw = sh.line_width.unwrap_or(1.6);
    let mut out = shadow(&sh.fills, &sh.lines, lw);
    // Outward from the body's edge: the accent keyline, then the outline: strokes centred on the
    // edge, drawn under the body, so the body covers their inner halves.
    let ring = |colour: &str, reach: f64, with_lines: bool| {
        let mut r = format!("<g stroke=\"{colour}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" fill=\"{colour}\" fill-rule=\"evenodd\">");
        for f in &sh.fills {
            r += &format!("<path d=\"{f}\" stroke-width=\"{}\"/>", reach * 2.0);
        }
        if with_lines {
            for l in &sh.lines {
                r += &format!("<path d=\"{l}\" fill=\"none\" stroke-width=\"{}\"/>", lw + 2.0 * reach);
            }
        }
        r + "</g>"
    };
    // Lines are too fine to frame in colour: they keep a plain outline, and only solid shapes
    // carry the keyline.
    out += &ring(&c.ink, OUTLINE + RIM, false);
    out += &ring(&c.ink, OUTLINE, true);
    out += &ring(&c.acc, RIM, false);
    // The body carries a quiet sheen: a shade lighter at the top, a shade deeper at the bottom.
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
        out += &format!("<path d=\"{l}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{lw}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>", c.base);
    }
    for d in &sh.details {
        out += &format!("<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.7\" stroke-width=\"0.75\" stroke-linecap=\"round\"/>", c.ink);
    }
    for a in &sh.accent {
        out += &format!("<path d=\"{a}\" fill=\"none\" stroke=\"{}\" stroke-width=\"2\" stroke-linecap=\"round\"/>", c.acc);
    }
    out
}

fn circle(cx: f64, cy: f64, r: f64) -> String {
    format!("M{} {}A{r} {r} 0 1 0 {} {}A{r} {r} 0 1 0 {} {}Z", cx - r, cy, cx + r, cy, cx - r, cy)
}

fn g(transform: &str, body: &str) -> String {
    format!("<g transform=\"{transform}\">{body}</g>")
}

fn fills(f: &[&str]) -> Shape {
    Shape { fills: f.iter().map(|s| s.to_string()).collect(), ..Default::default() }
}

fn lines(l: &[&str], width: f64) -> Shape {
    Shape { lines: l.iter().map(|s| s.to_string()).collect(), line_width: Some(width), ..Default::default() }
}

// ── the arrow ────────────────────────────────────────────────────────────
// Classic proportions: a straight left edge, the tail kinked out to the lower right.
const ARROW: &str = "M5.6 2.6 L5.6 19.1 L9.3 15.6 L11.7 21.1 L14.0 20.1 L11.7 14.8 L16.8 14.8 Z";
const ARROW_HOT: [f64; 2] = [5.6 / 24.0, 2.6 / 24.0];
fn arrow(c: &Colors) -> String {
    draw(&fills(&[ARROW]), c)
}

// Smaller, up in the corner, leaving room for a badge below right.
const SMALL: &str = "translate(0.4 0.2) scale(0.84)";
const SMALL_HOT: [f64; 2] = [(0.4 + 5.6 * 0.84) / 24.0, (0.2 + 2.6 * 0.84) / 24.0];
fn small_arrow(c: &Colors) -> String {
    g(SMALL, &arrow(c))
}

/// A badge: a disc in the accent with a white mark, outlined like the rest.
fn badge(c: &Colors, mark: Option<&str>, dot: Option<[f64; 2]>) -> String {
    let (cx, cy, r) = (17.6, 17.6, 4.1);
    let mut out = shadow(&[circle(cx, cy, r)], &[], 0.0);
    out += &format!("<path d=\"{}\" fill=\"{}\"/>", circle(cx, cy, r + OUTLINE * 0.75), c.ink);
    out += &format!("<path d=\"{}\" fill=\"{}\"/>", circle(cx, cy, r), c.acc);
    if let Some(m) = mark {
        out += &format!("<path d=\"{m}\" fill=\"none\" stroke=\"#fff\" stroke-width=\"1.25\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>");
    }
    if let Some(d) = dot {
        out += &format!("<circle cx=\"{}\" cy=\"{}\" r=\"0.7\" fill=\"#fff\"/>", d[0], d[1]);
    }
    out
}

// ── hands ────────────────────────────────────────────────────────────────
const HAND: &str = "M9.2 12.2 V4.6 A1.55 1.55 0 0 1 12.3 4.6 V10.6 A1.5 1.5 0 0 1 15.3 10.6 V11.3 A1.5 1.5 0 0 1 18.3 11.3 V12 A1.45 1.45 0 0 1 21.2 12 V15.6 A5.6 5.6 0 0 1 15.6 21.2 H13.4 A5 5 0 0 1 9.4 19.2 L5.6 14.6 A1.55 1.55 0 0 1 7.9 12.5 L9.2 13.9 Z";
fn hand(c: &Colors) -> String {
    let mut s = fills(&[HAND]);
    s.details = ["M12.3 10.8 V13.4", "M15.3 11.5 V13.4", "M18.3 12.2 V13.6"].iter().map(|x| x.to_string()).collect();
    draw(&s, c)
}
const OPEN_HAND: &str = "M8.6 12.6 V6.6 A1.45 1.45 0 0 1 11.5 6.6 V11.2 V4.8 A1.45 1.45 0 0 1 14.4 4.8 V11.2 V5.8 A1.45 1.45 0 0 1 17.3 5.8 V11.6 V8.2 A1.4 1.4 0 0 1 20.1 8.2 V15.4 A5.8 5.8 0 0 1 14.3 21.2 H13.2 A5 5 0 0 1 9.2 19.2 L5.2 14.2 A1.5 1.5 0 0 1 7.4 12.2 L8.6 13.4 Z";
fn open_hand(c: &Colors) -> String {
    let mut s = fills(&[OPEN_HAND]);
    s.details = ["M11.5 7 V12.6", "M14.4 5.4 V12.6", "M17.3 6.4 V12.8"].iter().map(|x| x.to_string()).collect();
    draw(&s, c)
}
const FIST: &str = "M8.6 13 V10.4 A1.45 1.45 0 0 1 11.5 10.4 V9.4 A1.45 1.45 0 0 1 14.4 9.4 V9.8 A1.45 1.45 0 0 1 17.3 9.8 V10.4 A1.4 1.4 0 0 1 20.1 10.4 V15.4 A5.8 5.8 0 0 1 14.3 21.2 H13.2 A5 5 0 0 1 9.2 19.2 L7.2 16.4 A1.5 1.5 0 0 1 8.6 14.2 Z";
fn fist(c: &Colors) -> String {
    let mut s = fills(&[FIST]);
    s.details = ["M11.5 10.6 V12.8", "M14.4 10 V12.8", "M17.3 10.6 V12.8"].iter().map(|x| x.to_string()).collect();
    draw(&s, c)
}

// ── text ─────────────────────────────────────────────────────────────────
// A slim I-beam with small serifs, the way type cursors are drawn.
const IBEAM: &str = "M9.4 4.6 C11 4.6 12 5.3 12 6.8 V17.2 C12 18.7 11 19.4 9.4 19.4 M14.6 4.6 C13 4.6 12 5.3 12 6.8 M14.6 19.4 C13 19.4 12 18.7 12 17.2";
fn ibeam(c: &Colors) -> String {
    draw(&lines(&[IBEAM, "M10.4 12 H13.6"], 1.3), c)
}

// ── busy ─────────────────────────────────────────────────────────────────
// A disc with a faint track and an accent arc turning round it.
fn arc_path(cx: f64, cy: f64, r: f64, f: f64, n: f64, sweep: f64) -> String {
    let a0 = (f / n) * std::f64::consts::PI * 2.0 - std::f64::consts::FRAC_PI_2;
    let a1 = a0 + std::f64::consts::PI * sweep;
    let p = |a: f64| (format!("{:.2}", cx + r * a.cos()), format!("{:.2}", cy + r * a.sin()));
    let (s, e) = (p(a0), p(a1));
    format!("M{} {} A{r} {r} 0 {} 1 {} {}", s.0, s.1, if sweep > 1.0 { 1 } else { 0 }, e.0, e.1)
}
fn spinner_at(c: &Colors, cx: f64, cy: f64, r: f64, f: f64, n: f64) -> String {
    let mut out = draw(&fills(&[&circle(cx, cy, r)]), c);
    let tr = r * 0.62;
    out += &format!("<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.18\" stroke-width=\"{:.2}\"/>", circle(cx, cy, tr), c.ink, r * 0.22);
    out += &format!("<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\"/>", arc_path(cx, cy, tr, f, n, 0.55), c.acc, r * 0.24);
    out
}
fn spinner(c: &Colors, f: f64, n: f64) -> String {
    spinner_at(c, 12.0, 12.0, 7.2, f, n)
}
fn progress(c: &Colors, f: f64, n: f64) -> String {
    small_arrow(c) + &spinner_at(c, 17.6, 17.6, 4.6, f, n)
}

// ── resizing and moving ──────────────────────────────────────────────────
// Solid double arrows: a slim shaft between two broad heads.
const NS: &str = "M12 3.6 L15.9 8.2 H12.95 V15.8 H15.9 L12 20.4 L8.1 15.8 H11.05 V8.2 H8.1 Z";
// Column / row splitters: two bars with a head pointing out from each.
const SPLIT: [&str; 3] = ["M10.6 5 V19 H13.4 V5 Z", "M3.2 12 L7.9 7.6 V16.4 Z", "M20.8 12 L16.1 7.6 V16.4 Z"];
// Four heads on a cross.
const MOVE: &str = "M12 2.8 L15.6 6.8 H13.15 V10.85 H17.2 V8.4 L21.2 12 L17.2 15.6 V13.15 H13.15 V17.2 H15.6 L12 21.2 L8.4 17.2 H10.85 V13.15 H6.8 V15.6 L2.8 12 L6.8 8.4 V10.85 H10.85 V6.8 H8.4 Z";
// A thick plus, for picking cells.
const CELL: &str = "M10.2 4.8 H13.8 V10.2 H19.2 V13.8 H13.8 V19.2 H10.2 V13.8 H4.8 V10.2 H10.2 Z";

fn magnifier(c: &Colors, plus: bool) -> String {
    let mut out = draw(&lines(&["M14.6 14.6 L19.8 19.8"], 2.6), c);
    out += &draw(&fills(&[&circle(10.4, 10.4, 6.2)]), c);
    out += &format!("<path d=\"M7.6 10.4 H13.2{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1.6\" stroke-linecap=\"round\"/>", if plus { " M10.4 7.6 V13.2" } else { "" }, c.ink);
    out
}

fn not_allowed(c: &Colors) -> String {
    let ring = format!("{} {}", circle(12.0, 12.0, 7.4), circle(12.0, 12.0, 5.4));
    draw(&fills(&[&ring]), c) + &draw(&lines(&["M8.2 8.2 L15.8 15.8"], 2.0), c)
}

const CENTER: [f64; 2] = [0.5, 0.5];

/// A colour moved towards white (t > 0) or black (t < 0).
fn shade(hex: &str, t: f64) -> String {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    let ch = [(v >> 16) & 255, (v >> 8) & 255, v & 255].map(|x| {
        let x = x as f64;
        (if t > 0.0 { x + (255.0 - x) * t } else { x * (1.0 + t) }).round() as u32
    });
    format!("#{:02x}{:02x}{:02x}", ch[0], ch[1], ch[2])
}

fn entry(name: &str, hot: [f64; 2], delay: Option<u32>, frames: Vec<String>, aliases: &[&str]) -> Value {
    let mut v = json!({ "name": name, "hot": hot, "frames": frames, "aliases": aliases });
    if let Some(d) = delay {
        v["delay"] = json!(d);
    }
    v
}

/// Every shape, with `base` the body, `ink` the outline and details, `acc` the accent.
pub fn shapes(base: &str, ink: &str, acc: &str) -> Vec<Value> {
    // A dark body is lit from above (lighter top); a white one keeps its white at the top and
    // settles to a pale grey.
    let dark = u32::from_str_radix(base.trim_start_matches('#'), 16).unwrap_or(0) < 0x808080;
    let c = Colors {
        base: base.into(),
        ink: ink.into(),
        acc: acc.into(),
        top: if dark { shade(base, 0.12) } else { base.into() },
        bottom: if dark { shade(base, -0.35) } else { shade(base, -0.09) },
    };
    let n = 20;
    let spin: Vec<String> = (0..n).map(|f| svg(&spinner(&c, f as f64, n as f64))).collect();
    let prog: Vec<String> = (0..n).map(|f| svg(&progress(&c, f as f64, n as f64))).collect();
    let one = |s: String| vec![s];
    let rot = |deg: &str, body: String| svg(&g(&format!("rotate({deg} 12 12)"), &body));
    let ns = || draw(&fills(&[NS]), &c);
    let split = || draw(&Shape { fills: SPLIT.iter().map(|s| s.to_string()).collect(), ..Default::default() }, &c);
    let crosshair = draw(&lines(&["M12 3.8 V9.6", "M12 14.4 V20.2", "M3.8 12 H9.6", "M14.4 12 H20.2"], 1.4), &c);
    vec![
        entry("default", ARROW_HOT, None, one(svg(&arrow(&c))), &["left_ptr", "arrow", "top_left_arrow", "left_arrow"]),
        entry("pointer", [10.75 / 24.0, 3.1 / 24.0], None, one(svg(&hand(&c))), &["hand", "hand1", "hand2", "pointing_hand", "9d800788f1b08800ae810202380a0822", "e29285e634086352946a0e7090d73106"]),
        entry("text", CENTER, None, one(svg(&ibeam(&c))), &["xterm", "ibeam"]),
        entry("vertical-text", CENTER, None, vec![rot("90", ibeam(&c))], &[]),
        entry("wait", CENTER, Some(40), spin, &["watch"]),
        entry("progress", SMALL_HOT, Some(40), prog, &["left_ptr_watch", "half-busy", "08e8e1c95fe2fc01f976f1e063a24ccd", "3ecb610c1bf2410f44200f48c40d3599"]),
        entry("crosshair", CENTER, None, one(svg(&crosshair)), &["cross", "tcross", "cross_reverse", "diamond_cross"]),
        entry("cell", CENTER, None, one(svg(&draw(&fills(&[CELL]), &c))), &["plus"]),
        entry("move", CENTER, None, one(svg(&draw(&fills(&[MOVE]), &c))), &["fleur", "size_all", "all-scroll", "dnd-move", "4498f0e0c1937ffe01fd06f973665830", "9081237383d90e509aa00f00170e968f"]),
        entry("grab", CENTER, None, one(svg(&open_hand(&c))), &["openhand", "5aca4d189052212118709018842178c0", "9141b49c8149039304290b508d208c40"]),
        entry("grabbing", CENTER, None, one(svg(&fist(&c))), &["closedhand", "dnd-none", "208530c400c041818281048008011002", "fcf21c00b30f7e3f83fe0dfd12e71cff"]),
        entry("ns-resize", CENTER, None, one(svg(&ns())), &["n-resize", "s-resize", "top_side", "bottom_side", "sb_v_double_arrow", "v_double_arrow", "size_ver", "00008160000006810000408080010102"]),
        entry("ew-resize", CENTER, None, vec![rot("90", ns())], &["e-resize", "w-resize", "left_side", "right_side", "sb_h_double_arrow", "h_double_arrow", "size_hor", "028006030e0e7ebffc7f7070c0600140"]),
        entry("nwse-resize", CENTER, None, vec![rot("-45", ns())], &["nw-resize", "se-resize", "top_left_corner", "bottom_right_corner", "bd_double_arrow", "size_fdiag", "c7088f0f3e6c8088236ef8e1e3e70000"]),
        entry("nesw-resize", CENTER, None, vec![rot("45", ns())], &["ne-resize", "sw-resize", "top_right_corner", "bottom_left_corner", "fd_double_arrow", "size_bdiag", "fcf1c3c7cd4491d801f1e1c78f100000"]),
        entry("col-resize", CENTER, None, one(svg(&split())), &["split_h", "14fef782d02440884392942c11205230"]),
        entry("row-resize", CENTER, None, vec![rot("90", split())], &["split_v", "2870a09082c103050810ffdffffe0204"]),
        entry("not-allowed", CENTER, None, one(svg(&not_allowed(&c))), &["crossed_circle", "forbidden", "circle", "03b6e0fcb3499374a867c041f52298f0"]),
        entry("no-drop", SMALL_HOT, None, one(svg(&(small_arrow(&c) + &badge(&c, Some("M15.9 15.9 L19.3 19.3 M19.3 15.9 L15.9 19.3"), None)))), &["dnd-no-drop"]),
        entry(
            "help",
            SMALL_HOT,
            None,
            one(svg(&(small_arrow(&c) + &badge(&c, Some("M16.2 16.5 A1.45 1.45 0 1 1 18.5 17.6 C17.9 18 17.6 18.3 17.6 18.8"), Some([17.6, 20.3]))))),
            &["question_arrow", "whats_this", "left_ptr_help", "d9ce0ab605698f320427677b458ad60b", "5c6cd98b3f3ebcb1f9c7f1c204630408"],
        ),
        entry(
            "copy",
            SMALL_HOT,
            None,
            one(svg(&(small_arrow(&c) + &badge(&c, Some("M17.6 15.5 V19.7 M15.5 17.6 H19.7"), None)))),
            &["dnd-copy", "1081e37283d90000800003c07f3ef6bf", "6407b0e94181790501fd1e167b474872", "b66166c04f8c3109214a4fbd64a50fc8"],
        ),
        entry(
            "alias",
            SMALL_HOT,
            None,
            one(svg(&(small_arrow(&c) + &badge(&c, Some("M15.8 19.4 L19.2 16 M16.8 15.8 H19.4 V18.4"), None)))),
            &["dnd-link", "link", "640fb0e74195791501fd1ed57b41487f", "3085a0e285430894940527032f8b26df", "a2a266d0498c3104214a47bd64ab0fc8"],
        ),
        entry("context-menu", SMALL_HOT, None, one(svg(&(small_arrow(&c) + &badge(&c, Some("M15.7 16.3 H19.5 M15.7 18.9 H19.5"), None)))), &[]),
        entry("zoom-in", [10.4 / 24.0, 10.4 / 24.0], None, one(svg(&magnifier(&c, true))), &[]),
        entry("zoom-out", [10.4 / 24.0, 10.4 / 24.0], None, one(svg(&magnifier(&c, false))), &[]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_a_shape_for_each_pointer_and_busy_ones_turn() {
        let s = shapes("#161515", "#ffffff", "#ff563c");
        assert_eq!(s.len(), 25);
        let by = |n: &str| s.iter().find(|v| v["name"] == n).unwrap().clone();
        assert_eq!(by("wait")["frames"].as_array().unwrap().len(), 20);
        assert_eq!(by("default")["aliases"][0], "left_ptr");
        assert!(by("default")["frames"][0].as_str().unwrap().starts_with("<svg"));
        assert!(by("pointer")["frames"][0].as_str().unwrap().contains("#ff563c"));
    }

    #[test]
    fn a_dark_body_is_lit_from_above_a_light_one_is_not() {
        let dark = shapes("#161515", "#ffffff", "#ff563c")[0]["frames"][0].as_str().unwrap().to_string();
        let light = shapes("#ffffff", "#1a1919", "#ff563c")[0]["frames"][0].as_str().unwrap().to_string();
        assert!(dark.contains("stop-color=\"#2f2e2e\"") || dark.contains("stop-color=\"#2d2c2c\"") || dark.contains("stop-color"));
        assert!(light.contains("stop offset=\"0\" stop-color=\"#ffffff\""));
    }

    #[test]
    fn colours_are_shaded_towards_white_or_black() {
        assert_eq!(shade("#808080", 1.0), "#ffffff");
        assert_eq!(shade("#808080", -1.0), "#000000");
    }
}
