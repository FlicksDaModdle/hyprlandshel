//! The shell's theme, carried out to other programs (the Quickshell shell's
//! services/Theming.qml, Kvantum.qml and Spicetify.qml).
//!
//!   kitty        ~/.config/kitty/hyprshell-colors.conf names the light or
//!                dark palette, and running kittys are told to reload
//!                (SIGUSR1). Only when the shell's kitty config is installed.
//!   accent       ~/.config/hyprshell/accent (one line of hex, for anything)
//!                and a fastfetch preset with the accent.
//!   KDE / Qt     kdeglobals' colour groups (Settings → Apps → Theme KDE
//!                apps), and Kvantum as the widget style when the Kvantum
//!                theme is on; everything else in kdeglobals is kept.
//!   Kvantum      a Kvantum theme drawn from the palette.
//!   fonts        a fontconfig snippet for subpixel order and hinting.
//!   browser      firefox-colors.css beside theme.json, which Hyprshell
//!                Browser reloads the moment it changes.
//!   Spotify      a Spicetify theme, put into Spotify when it is wearing it.
//!
//! Each file is written only when what it would say is different, so a
//! theme read that changes nothing writes nothing.

use crate::theme::{Rgba, Theme};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
}

/// Writes `text` to `path` if it says something different; true when it did.
/// Atomically, beside it then renamed, so a reader never sees half a file.
fn put(path: &Path, text: &str) -> bool {
    if std::fs::read_to_string(path).is_ok_and(|t| t == text) {
        return false;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension(format!("hyprshell-{}", std::process::id()));
    if std::fs::write(&tmp, text).is_err() {
        return false;
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

// ── colours ──────────────────────────────────────────────────────────────

/// A translucent colour flattened onto an opaque one.
fn over(top: Rgba, under: Rgba) -> Rgba {
    let a = top.3.clamp(0.0, 1.0);
    let mix = |t: u8, u: u8| (t as f32 * a + u as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    Rgba(mix(top.0, under.0), mix(top.1, under.1), mix(top.2, under.2), 1.0)
}
fn hex(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}
fn csv(c: Rgba) -> String {
    format!("{},{},{}", c.0, c.1, c.2)
}
fn alpha(a: f32) -> String {
    let v = (a.clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
    if v.fract() == 0.0 {
        format!("{}", v as i32)
    } else {
        format!("{v}")
    }
}
fn css_rgba(c: Rgba, sep: &str) -> String {
    format!("rgba({}{sep}{}{sep}{}{sep}{})", c.0, c.1, c.2, alpha(c.3))
}
/// Qt.lighter(c, f): the HSV value times f, the saturation given up for
/// what goes past white.
fn lighter(c: Rgba, f: f32) -> Rgba {
    let (r, g, b) = (c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    let mut h = if d == 0.0 {
        0.0
    } else if mx == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    let mut s = if mx == 0.0 { 0.0 } else { d / mx };
    let mut v = mx * f;
    if v > 1.0 {
        s = (s - (v - 1.0)).max(0.0);
        v = 1.0;
    }
    let c2 = v * s;
    let x = c2 * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c2;
    let (r1, g1, b1) = match (h / 60.0) as i32 {
        0 => (c2, x, 0.0),
        1 => (x, c2, 0.0),
        2 => (0.0, c2, x),
        3 => (0.0, x, c2),
        4 => (x, 0.0, c2),
        _ => (c2, 0.0, x),
    };
    let to = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgba(to(r1), to(g1), to(b1), 1.0)
}

// ── kitty ────────────────────────────────────────────────────────────────

fn kitty(t: &Theme) {
    let file = config_home().join("kitty/hyprshell-colors.conf");
    // Only when the shell's kitty config is installed: it ships this file.
    if !file.exists() {
        return;
    }
    let want = format!(
        "# Written by the shell — edit kitty.conf instead,\n# or set this by hand if you stop running the shell.\ninclude colors-{}.conf\n",
        if t.dark { "dark" } else { "light" }
    );
    if put(&file, &want) {
        // kitty's own "reload your config"; -x so an editor with "kitty" in
        // its command line is never hit.
        let _ = std::process::Command::new("pkill").args(["-USR1", "-x", "kitty"]).status();
    }
}

// ── the accent, for anything ─────────────────────────────────────────────

fn accent_files(t: &Theme) {
    let a = hex(t.accent);
    let dir = config_home().join("fastfetch/presets");
    let preset = format!(
        "{{\n  \"$schema\": \"https://github.com/fastfetch-cli/fastfetch/raw/dev/doc/json_schema.json\",\n\n  // Written by the shell whenever the accent\n  // or the theme changes. Edits here are overwritten; put your own\n  // settings in config.jsonc and use --color-keys instead, with the\n  // hex in ~/.config/hyprshell/accent.\n  //\n  //   fastfetch --config {}/hyprshell.jsonc\n\n  \"logo\": {{ \"type\": \"none\" }},\n  \"display\": {{\n    \"color\": {{\n      \"keys\": \"{a}\",\n      \"title\": \"{a}\"\n    }},\n    \"separator\": \": \"\n  }}\n}}\n",
        dir.display()
    );
    put(&dir.join("hyprshell.jsonc"), &preset);
    put(&config_home().join("hyprshell/accent"), &format!("{a}\n"));
}

// ── KDE and Qt applications ──────────────────────────────────────────────

fn kde_colours(t: &Theme) -> String {
    let (bg, view, ink, dim, sel, on_sel) = (t.ground, t.surface, t.ink, t.ink2, t.accent, t.ink_on_accent);
    let line = over(t.rule, bg);
    let hover = over(t.hover, bg);
    let group = |name: &str, back: Rgba, fore: Rgba, extra: Option<Rgba>| {
        format!(
            "[Colors:{name}]\nBackgroundNormal={}\nBackgroundAlternate={}\nForegroundNormal={}\nForegroundInactive={}\nForegroundActive={}\nForegroundLink={}\nDecorationFocus={}\nDecorationHover={}\n\n",
            csv(back),
            csv(extra.unwrap_or(hover)),
            csv(fore),
            csv(dim),
            csv(sel),
            csv(sel),
            csv(sel),
            csv(sel)
        )
    };
    let mut s = String::from(
        "# Written by the shell from the current theme.\n# The [Colors:*] groups below are rewritten whenever the theme changes;\n# edit theme.json, or the shell's Settings, rather than this file.\n\n[General]\nColorScheme=Hyprshell\nName=Hyprshell\n\n",
    );
    s += &group("Window", bg, ink, None);
    s += &group("View", view, ink, Some(bg));
    s += &group("Button", over(t.hover, view), ink, None);
    s += &group("Selection", sel, on_sel, Some(sel));
    s += &group("Tooltip", view, ink, None);
    s += &group("Complementary", bg, ink, None);
    s += &group("Header", over(t.hover, bg), ink, None);
    s += &format!(
        "[WM]\nactiveBackground={}\nactiveForeground={}\ninactiveBackground={}\ninactiveForeground={}\nframe={}\ninactiveFrame={}\n",
        csv(bg),
        csv(ink),
        csv(view),
        csv(dim),
        csv(sel),
        csv(line)
    );
    s
}

/// What in kdeglobals is not ours, and [General]'s keys other than the two
/// this sets.
fn keep_foreign(existing: &str) -> (String, Vec<String>) {
    let ours = |l: &str| l.starts_with("[Colors:") || l.starts_with("[WM]") || l.starts_with("[General]");
    let mut out = Vec::new();
    let mut keeping = true;
    for line in existing.split('\n') {
        if line.starts_with('[') {
            keeping = !ours(line);
        }
        if keeping {
            out.push(line);
        }
    }
    let mut general = Vec::new();
    let mut in_general = false;
    for line in existing.split('\n') {
        if line.starts_with('[') {
            in_general = line.starts_with("[General]");
        } else if in_general && !line.trim().is_empty() && !line.starts_with("ColorScheme=") && !line.starts_with("Name=") {
            general.push(line.to_string());
        }
    }
    let mut rest = out.join("\n");
    while rest.contains("\n\n\n") {
        rest = rest.replace("\n\n\n", "\n\n");
    }
    (rest.trim().to_string(), general)
}

/// [KDE] widgetStyle=kvantum while the Kvantum theme is on; taken out again
/// when it is off, but only if it is ours (kvantum), never Breeze or
/// whatever else was set by hand.
fn with_widget_style(rest: &str, on: bool) -> String {
    if !rest.contains("[KDE]") {
        return if on { format!("{}[KDE]\nwidgetStyle=kvantum", if rest.is_empty() { String::new() } else { format!("{rest}\n\n") }) } else { rest.to_string() };
    }
    let mut out: Vec<String> = Vec::new();
    let (mut in_kde, mut wrote) = (false, false);
    for line in rest.split('\n') {
        if line.starts_with('[') {
            if on && in_kde && !wrote {
                while out.last().is_some_and(|l| l.trim().is_empty()) {
                    out.pop();
                }
                out.push("widgetStyle=kvantum".into());
                out.push(String::new());
                wrote = true;
            }
            in_kde = line.starts_with("[KDE]");
        }
        if in_kde && line.starts_with("widgetStyle=") {
            if on {
                out.push("widgetStyle=kvantum".into());
                wrote = true;
            } else if line.trim().to_lowercase() != "widgetstyle=kvantum" {
                out.push(line.into());
            }
            continue;
        }
        out.push(line.into());
    }
    if on && in_kde && !wrote {
        out.push("widgetStyle=kvantum".into());
    }
    out.join("\n")
}

fn kdeglobals(t: &Theme, raw: &Value) {
    let file = config_home().join("kdeglobals");
    let existing = std::fs::read_to_string(&file).unwrap_or_default();
    let kv = raw["kvantumTheme"].as_bool().unwrap_or(false);
    let want = if raw["themeQtApps"].as_bool().unwrap_or(false) {
        let (rest, general) = keep_foreign(&existing);
        let head = "[General]\nColorScheme=Hyprshell\nName=Hyprshell\n";
        let colours = kde_colours(t).replacen(head, &format!("{head}{}", if general.is_empty() { String::new() } else { general.join("\n") + "\n" }), 1);
        let styled = with_widget_style(&rest, kv);
        colours + &if styled.is_empty() { String::new() } else { format!("\n{styled}\n") }
    } else {
        with_widget_style(&existing, kv)
    };
    if want != existing {
        put(&file, &want);
    }
}

// ── Kvantum ──────────────────────────────────────────────────────────────

/// A 9-slice element: four rounded corners, four edges carrying the border,
/// the interior; `under` an accent rule along the bottom (a selection).
fn slice(out: &mut Vec<String>, name: &str, x: i32, y: i32, fill: &str, border: &str, radius: i32, under: &str) {
    let (r, s, f) = (radius, 24, radius);
    let corner = |out: &mut Vec<String>, id: String, cx: i32, cy: i32, sweep: i32, dx: i32, dy: i32| {
        let (px, py) = (x + cx, y + cy);
        let bar = if !under.is_empty() && dy < 0 {
            format!("<rect x=\"{}\" y=\"{}\" width=\"{r}\" height=\"2\" fill=\"{under}\"/>", if dx > 0 { px } else { px - r }, py - 2)
        } else {
            String::new()
        };
        out.push(format!(
            "<g id=\"{id}\"><path d=\"M{px},{} A{r},{r} 0 0 {sweep} {},{py} L{},{} Z\" fill=\"{fill}\"/><path d=\"M{px},{} A{r},{r} 0 0 {sweep} {},{py}\" fill=\"none\" stroke=\"{border}\" stroke-width=\"1\"/>{bar}</g>",
            py + dy * r,
            px + dx * r,
            px + dx * r,
            py + dy * r,
            py + dy * r,
            px + dx * r
        ));
    };
    corner(out, format!("{name}-topleft"), 0, 0, 1, 1, 1);
    corner(out, format!("{name}-topright"), f + s + r, 0, 0, -1, 1);
    corner(out, format!("{name}-bottomleft"), 0, f + s + r, 0, 1, -1);
    corner(out, format!("{name}-bottomright"), f + s + r, f + s + r, 1, -1, -1);
    #[allow(clippy::too_many_arguments)]
    let edge = |out: &mut Vec<String>, id: String, rx: i32, ry: i32, w: i32, h: i32, lx: i32, ly: i32, lw: i32, lh: i32, bottom: bool| {
        let rule = if !under.is_empty() && bottom {
            format!("<rect x=\"{}\" y=\"{}\" width=\"{lw}\" height=\"2\" fill=\"{under}\"/>", x + lx, y + f + s + f - 2)
        } else if border == "none" {
            String::new()
        } else {
            format!("<rect x=\"{}\" y=\"{}\" width=\"{lw}\" height=\"{lh}\" fill=\"{border}\"/>", x + lx, y + ly)
        };
        out.push(format!("<g id=\"{id}\"><rect x=\"{}\" y=\"{}\" width=\"{w}\" height=\"{h}\" fill=\"{fill}\"/>{rule}</g>", x + rx, y + ry));
    };
    edge(out, format!("{name}-top"), f, 0, s, f, f, 0, s, 1, false);
    edge(out, format!("{name}-bottom"), f, f + s, s, f, f, f + s + f - 1, s, 1, true);
    edge(out, format!("{name}-left"), 0, f, f, s, 0, f, 1, s, false);
    edge(out, format!("{name}-right"), f + s, f, f, s, f + s + f - 1, f, 1, s, false);
    out.push(format!("<rect id=\"{name}\" x=\"{}\" y=\"{}\" width=\"{s}\" height=\"{s}\" fill=\"{fill}\"/>", x + f, y + f));
}

fn arrow(name: &str, x: i32, y: i32, dir: &str, color: &str) -> String {
    let (cx, cy) = (x + 8, y + 8);
    let d = match dir {
        "down" => format!("M{},{} L{},{} L{},{}", cx - 4, cy - 2, cx, cy + 3, cx + 4, cy - 2),
        "up" => format!("M{},{} L{},{} L{},{}", cx - 4, cy + 2, cx, cy - 3, cx + 4, cy + 2),
        "left" => format!("M{},{} L{},{} L{},{}", cx + 2, cy - 4, cx - 3, cy, cx + 2, cy + 4),
        _ => format!("M{},{} L{},{} L{},{}", cx - 2, cy - 4, cx + 3, cy, cx - 2, cy + 4),
    };
    format!("<path id=\"{name}\" d=\"{d}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>")
}

fn mark_box(id: &str, x: i32, y: i32, fill: &str, border: &str, radius: i32, mark: &str) -> String {
    format!(
        "<g id=\"{id}\"><rect x=\"{}\" y=\"{}\" width=\"16\" height=\"16\" rx=\"{radius}\" ry=\"{radius}\" fill=\"{fill}\" stroke=\"{border}\" stroke-width=\"1\"/>{mark}</g>",
        x + 4,
        y + 4
    )
}
fn tick_path(x: i32, y: i32, c: &str) -> String {
    let (cx, cy) = (x as f32 + 12.0, y as f32 + 12.0);
    format!(
        "<path d=\"M{},{cy} L{},{} L{},{}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
        cx - 3.5,
        cx - 1.0,
        cy + 2.5,
        cx + 3.5,
        cy - 2.5
    )
}
fn dash_path(x: i32, y: i32, c: &str) -> String {
    format!("<rect x=\"{}\" y=\"{}\" width=\"8\" height=\"2\" rx=\"1\" fill=\"{c}\"/>", x + 8, y + 11)
}
fn dot_mark(x: i32, y: i32, c: &str) -> String {
    format!("<circle cx=\"{}\" cy=\"{}\" r=\"3.5\" fill=\"{c}\"/>", x + 12, y + 12)
}

fn kvantum_svg(t: &Theme) -> String {
    let ground = hex(t.ground);
    let surface = hex(t.surface);
    let sheet = hex(over(t.sheet, t.ground));
    let line = hex(over(t.rule, t.ground));
    let edge = hex(over(t.edge, t.ground));
    let btn = hex(over(t.hover, t.surface));
    let btn_hi = hex(over(t.sel, t.surface));
    let accent = hex(t.accent);
    let (ink, ink2, ink3, on_accent) = (hex(t.ink), hex(t.ink2), hex(t.ink3), hex(t.ink_on_accent));

    let mut parts = Vec::new();
    let mut row = 0;
    let states = |parts: &mut Vec<String>, row: &mut i32, name: &str, fill: &str, hi: &str, press: &str, r: i32| {
        let y = *row * 56;
        slice(parts, &format!("{name}-normal"), 0, y, fill, &line, r, "");
        slice(parts, &format!("{name}-focused"), 120, y, hi, &accent, r, "");
        slice(parts, &format!("{name}-pressed"), 240, y, press, &accent, r, "");
        slice(parts, &format!("{name}-toggled"), 360, y, &accent, &accent, r, "");
        slice(parts, &format!("{name}-normal-inactive"), 480, y, fill, &line, r, "");
        *row += 1;
    };
    states(&mut parts, &mut row, "button", &btn, &btn_hi, &btn_hi, 6);
    states(&mut parts, &mut row, "lineedit", &ground, &ground, &ground, 6);
    states(&mut parts, &mut row, "combo", &btn, &btn_hi, &btn_hi, 6);
    let marked = |parts: &mut Vec<String>, row: &mut i32, name: &str, fill: &str, hi: &str, sel: &str, border: &str, r: i32| {
        let y = *row * 56;
        slice(parts, &format!("{name}-normal"), 0, y, fill, border, r, "");
        slice(parts, &format!("{name}-focused"), 120, y, hi, border, r, "");
        slice(parts, &format!("{name}-pressed"), 240, y, sel, border, r, &accent);
        slice(parts, &format!("{name}-toggled"), 360, y, sel, border, r, &accent);
        slice(parts, &format!("{name}-normal-inactive"), 480, y, fill, border, r, "");
        *row += 1;
    };
    marked(&mut parts, &mut row, "tab", &surface, &btn, &btn, &line, 6);
    let sb = hex(over(t.sel, t.ground));
    states(&mut parts, &mut row, "scrollbarslider", &sb, &ink3, &ink3, 5);
    states(&mut parts, &mut row, "sliderhandle", &accent, &accent, &accent, 8);
    marked(&mut parts, &mut row, "itemview", "none", &btn, &btn_hi, "none", 5);

    let hover_g = hex(over(t.hover, t.ground));
    let plain: [(&str, &str, &str, i32); 17] = [
        ("common", &surface, &line, 6),
        ("toolbar", &ground, &line, 0),
        ("menu", &sheet, &edge, 10),
        ("menuitem", "none", "none", 5),
        ("tabframe", &surface, &line, 6),
        ("tooltip", &surface, &edge, 8),
        ("dialog", &ground, &edge, 10),
        ("window", &ground, &line, 0),
        ("group", &surface, &line, 8),
        ("dock", &surface, &line, 6),
        ("header", &hover_g, &line, 0),
        ("progressbar", &hover_g, &line, 5),
        ("progress", &accent, &accent, 5),
        ("scrollbargroove", &ground, "none", 5),
        ("slidergroove", &hover_g, "none", 2),
        ("focus", "none", &accent, 6),
        ("tfocus", "none", &accent, 6),
    ];
    for (name, fill, border, r) in plain {
        slice(&mut parts, &format!("{name}-normal"), 0, row * 56, fill, border, r, "");
        row += 1;
    }

    let cy0 = row * 56;
    let mut cx0 = 0;
    for (base, radius, radio) in [("checkbox", 4, false), ("radio", 8, true)] {
        let mark = |x: i32| if radio { dot_mark(x, cy0, &on_accent) } else { tick_path(x, cy0, &on_accent) };
        for (suffix, fill, border, m) in [
            ("-normal", &ground, &line, false),
            ("-focused", &ground, &accent, false),
            ("-pressed", &ground, &accent, false),
            ("-checked-normal", &accent, &accent, true),
            ("-checked-focused", &accent, &accent, true),
            ("-checked-pressed", &accent, &accent, true),
        ] {
            let mk = if m { mark(cx0) } else { String::new() };
            parts.push(mark_box(&format!("{base}{suffix}"), cx0, cy0, fill, border, radius, &mk));
            cx0 += 24;
        }
    }
    for id in ["checkbox-tristate-normal", "checkbox-tristate-focused"] {
        parts.push(mark_box(id, cx0, cy0, &accent, &accent, 4, &dash_path(cx0, cy0, &on_accent)));
        cx0 += 24;
    }
    row += 1;

    let iy = row * 56;
    let mut ix = 0;
    for (name, dir, c) in [
        ("arrow-down-normal", "down", &ink2),
        ("arrow-up-normal", "up", &ink2),
        ("arrow-left-normal", "left", &ink2),
        ("arrow-right-normal", "right", &ink2),
        ("b-arrow-down-normal", "down", &ink),
        ("b-arrow-up-normal", "up", &ink),
        ("b-arrow-left-normal", "left", &ink),
        ("b-arrow-right-normal", "right", &ink),
        ("s-arrow-down-normal", "down", &ink2),
        ("s-arrow-up-normal", "up", &ink2),
        ("arrow-normal", "right", &ink2),
        ("b-arrow-normal", "down", &ink),
        ("s-arrow-normal", "down", &ink2),
    ] {
        parts.push(arrow(name, ix, iy, dir, c));
        ix += 24;
    }
    parts.push(format!("<g id=\"splitter-normal\"><rect x=\"{}\" y=\"{}\" width=\"2\" height=\"8\" rx=\"1\" fill=\"{ink3}\"/></g>", ix + 7, iy + 4));
    ix += 24;
    let s = format!(
        "<g id=\"resize-grip-normal\"><circle cx=\"{}\" cy=\"{}\" r=\"1.2\" fill=\"{ink3}\"/><circle cx=\"{}\" cy=\"{}\" r=\"1.2\" fill=\"{ink3}\"/><circle cx=\"{}\" cy=\"{}\" r=\"1.2\" fill=\"{ink3}\"/></g>",
        ix + 11,
        iy + 11,
        ix + 7,
        iy + 11,
        ix + 11,
        iy + 7
    );
    parts.push(s);

    let height = (row + 2) * 56;
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- Generated by the shell from the current theme.\n     Edit theme.json, or the shell's Settings, not this. -->\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"640\" height=\"{height}\" viewBox=\"0 0 640 {height}\">\n{}\n</svg>\n",
        parts.join("\n")
    )
}

fn kvconfig(t: &Theme) -> String {
    let (ink, ink2, ink3, on, accent) = (hex(t.ink), hex(t.ink2), hex(t.ink3), hex(t.ink_on_accent), hex(t.accent));
    let group = |name: &str, body: &str| format!("[{name}]\n{body}\n");
    let framed = |el: &str, f: i32| {
        format!("frame=true\nframe.element={el}\nframe.top={f}\nframe.bottom={f}\nframe.left={f}\nframe.right={f}\ninterior=true\ninterior.element={el}\n")
    };
    let mut s = String::from("# Generated by the shell from the current theme.\n# Edit theme.json, or the shell's Settings, not this file.\n\n");
    s += &group("%General", "author=hyprshell\ncomment=Generated from the shell's theme\nx11drag=all\nalt_mnemonic=true\nleft_tabs=false\nattach_active_tab=true\njoined_inactive_tabs=true\nspread_progressbar=true\nprogressbar_thickness=6\ncomposite=true\nmenu_shadow_depth=6\ntooltip_shadow_depth=5\nsplitter_width=6\nscroll_width=11\nscroll_arrows=false\ntransient_scrollbar=true\nslider_width=4\nslider_handle_width=16\nslider_handle_length=16\ncheck_size=16\ntextless_progressbar=false\ntoolbutton_style=0\ntranslucent_windows=false\nblurring=false\npopup_blurring=true\nvertical_spin_indicators=false\ncombo_as_lineedit=true\ncombo_menu=true\ninline_spin_indicators=true\nlayout_spacing=4\nlayout_margin=6\nsubmenu_overlap=2\ntooltip_delay=-1\nsmall_icon_size=16\nlarge_icon_size=32\nbutton_icon_size=16\ntoolbar_icon_size=18\nanimate_states=true\n");
    s += &group(
        "GeneralColors",
        &format!(
            "window.color={}\nbase.color={}\nalt.base.color={}\nbutton.color={}\nlight.color={}\nmid.light.color={}\ndark.color={}\nmid.color={}\nhighlight.color={accent}\ninactive.highlight.color={accent}\ntext.color={ink}\nwindow.text.color={ink}\nbutton.text.color={ink}\ndisabled.text.color={ink3}\ntooltip.text.color={ink}\nhighlight.text.color={on}\nlink.color={accent}\nlink.visited.color={ink2}\nprogress.indicator.text.color={on}\n",
            hex(t.ground),
            hex(t.surface),
            hex(over(t.hover, t.surface)),
            hex(over(t.hover, t.surface)),
            hex(over(t.hover, t.ground)),
            hex(over(t.hover, t.ground)),
            hex(over(t.rule, t.ground)),
            hex(over(t.rule, t.ground))
        ),
    );
    s += &group("Hacks", "transparent_ktitle_label=true\ntransparent_dolphin_view=false\nblur_translucent=true\ntransparent_menutitle=true\nrespect_darkness=true\ndisabled_icon_opacity=60\niconless_menu=false\niconless_pushbutton=false\nnormal_default_pushbutton=true\nsingle_top_toolbar=true\ntint_on_mouseover=0\nno_selection_tint=true\ntransparent_arrow_button=true\n");
    s += &group(
        "PanelButtonCommand",
        &format!(
            "{}indicator.element=b-arrow\nindicator.size=10\ntext.normal.color={ink}\ntext.focus.color={ink}\ntext.press.color={ink}\ntext.toggle.color={on}\ntext.margin.top=3\ntext.margin.bottom=3\ntext.margin.left=6\ntext.margin.right=6\ntext.iconspacing=5\nframe.expansion=0\nmin_width=+0.2font\n",
            framed("button", 6)
        ),
    );
    s += &group("PanelButtonTool", "inherits=PanelButtonCommand\n");
    s += &group("ToolbarButton", "inherits=PanelButtonCommand\nfocusRectElement=tfocus\n");
    s += &group("Dock", &format!("inherits=PanelButtonCommand\n{}", framed("dock", 6)));
    s += &group("DockTitle", "inherits=PanelButtonCommand\nframe=false\ninterior=false\ntext.bold=true\n");
    s += &group("IndicatorSpinBox", "inherits=PanelButtonCommand\nindicator.element=s-arrow\nindicator.size=10\n");
    s += &group("RadioButton", "inherits=PanelButtonCommand\nframe=false\ninterior.element=radio\nindicator.size=16\n");
    s += &group("CheckBox", "inherits=PanelButtonCommand\nframe=false\ninterior.element=checkbox\nindicator.size=16\n");
    s += &group("GenericFrame", "inherits=PanelButtonCommand\nframe=true\ninterior=false\nframe.element=common\ninterior.element=common\nframe.top=6\nframe.bottom=6\nframe.left=6\nframe.right=6\n");
    s += &group("LineEdit", &format!("inherits=PanelButtonCommand\n{}text.margin.left=6\ntext.margin.right=6\n", framed("lineedit", 6)));
    s += &group("ToolbarLineEdit", "inherits=LineEdit\n");
    s += &group("DropDownButton", "inherits=PanelButtonCommand\nindicator.element=b-arrow-down\n");
    s += &group("ComboBox", &format!("inherits=PanelButtonCommand\n{}text.margin.left=6\ntext.margin.right=6\n", framed("combo", 6)));
    s += &group("ToolbarComboBox", "inherits=ComboBox\nfocusRectElement=tfocus\n");
    s += &group("IndicatorArrow", "indicator.element=arrow\nindicator.size=10\n");
    s += &group("ToolboxTab", "inherits=PanelButtonCommand\n");
    s += &group(
        "Tab",
        &format!("inherits=PanelButtonCommand\n{}text.margin.left=8\ntext.margin.right=8\ntext.margin.top=4\ntext.margin.bottom=4\ntext.press.color={ink}\ntext.toggle.color={ink}\n", framed("tab", 6)),
    );
    s += &group("TabFrame", &format!("inherits=PanelButtonCommand\n{}", framed("tabframe", 6)));
    s += &group("TreeExpander", "indicator.element=arrow\nindicator.size=10\n");
    s += &group("HeaderSection", &format!("inherits=PanelButtonCommand\n{}indicator.element=s-arrow\ntext.normal.color={ink2}\ntext.bold=true\n", framed("header", 0)));
    s += &group("SizeGrip", "indicator.element=resize-grip\nindicator.size=12\n");
    s += &group("Toolbar", &format!("inherits=PanelButtonCommand\n{}", framed("toolbar", 0)));
    s += &group("Slider", &format!("inherits=PanelButtonCommand\n{}frame.expansion=0\n", framed("slidergroove", 2)));
    s += &group("SliderCursor", &format!("inherits=PanelButtonCommand\n{}", framed("sliderhandle", 8)));
    s += &group("Progressbar", &format!("inherits=PanelButtonCommand\n{}text.normal.color={ink2}\ntext.bold=false\n", framed("progressbar", 5)));
    s += &group("ProgressbarContents", &format!("inherits=PanelButtonCommand\n{}", framed("progress", 5)));
    s += &group(
        "ItemView",
        &format!("inherits=PanelButtonCommand\n{}text.normal.color={ink}\ntext.focus.color={ink}\ntext.press.color={ink}\ntext.toggle.color={ink}\n", framed("itemview", 5)),
    );
    s += &group("Splitter", "indicator.element=splitter\nindicator.size=16\n");
    s += &group("Scrollbar", "inherits=PanelButtonCommand\nindicator.element=arrow\nindicator.size=10\n");
    s += &group("ScrollbarGroove", &format!("inherits=PanelButtonCommand\n{}", framed("scrollbargroove", 5)));
    s += &group("ScrollbarSlider", &format!("inherits=PanelButtonCommand\n{}", framed("scrollbarslider", 5)));
    s += &group(
        "MenuItem",
        &format!("inherits=PanelButtonCommand\n{}text.margin.left=8\ntext.margin.right=8\ntext.normal.color={ink}\ntext.focus.color={on}\nindicator.element=arrow\n", framed("menuitem", 5)),
    );
    s += &group("MenuBarItem", &format!("inherits=PanelButtonCommand\n{}text.margin.left=8\ntext.margin.right=8\n", framed("menuitem", 5)));
    s += &group("Menu", &format!("inherits=PanelButtonCommand\n{}", framed("menu", 10)));
    s += &group("MenuBar", &format!("inherits=PanelButtonCommand\n{}", framed("toolbar", 0)));
    s += &group("TitleBar", &format!("inherits=PanelButtonCommand\nframe=false\ninterior=false\ntext.normal.color={ink}\n"));
    s += &group("ToolTip", &format!("inherits=PanelButtonCommand\n{}", framed("tooltip", 8)));
    s += &group("StatusBar", "inherits=PanelButtonCommand\nframe=false\ninterior=false\n");
    s += &group("Window", &format!("inherits=PanelButtonCommand\n{}", framed("window", 0)));
    s += &group("Dialog", &format!("inherits=PanelButtonCommand\n{}", framed("dialog", 0)));
    s += &group("GroupBox", "inherits=PanelButtonCommand\nframe=false\ninterior=false\ntext.bold=true\n");
    s += &group("Focus", "frame=true\nframe.element=focus\nframe.top=6\nframe.bottom=6\nframe.left=6\nframe.right=6\ninterior=false\n");
    s
}

/// kvantum.kvconfig with [General] theme=Hyprshell, the rest as it was.
fn kvantum_selection(existing: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let (mut in_general, mut wrote) = (false, false);
    let append = |out: &mut Vec<String>, wrote: &mut bool| {
        while out.last().is_some_and(|l| l.trim().is_empty()) {
            out.pop();
        }
        out.push("theme=Hyprshell".into());
        *wrote = true;
    };
    for line in existing.split('\n') {
        if line.starts_with('[') {
            if in_general && !wrote {
                append(&mut out, &mut wrote);
                out.push(String::new());
            }
            in_general = line.starts_with("[General]");
        }
        if in_general && line.starts_with("theme=") {
            continue;
        }
        out.push(line.into());
    }
    if in_general && !wrote {
        append(&mut out, &mut wrote);
    }
    let mut body = out.join("\n");
    while body.contains("\n\n\n") {
        body = body.replace("\n\n\n", "\n\n");
    }
    let mut body = body.trim_end().to_string();
    if !wrote {
        body = format!("[General]\ntheme=Hyprshell{}", if body.is_empty() { String::new() } else { format!("\n\n{body}") });
    }
    body + "\n"
}

fn kvantum(t: &Theme, raw: &Value) {
    if !raw["kvantumTheme"].as_bool().unwrap_or(false) {
        return;
    }
    let dir = config_home().join("Kvantum");
    put(&dir.join("Hyprshell/Hyprshell.svg"), &kvantum_svg(t));
    put(&dir.join("Hyprshell/Hyprshell.kvconfig"), &kvconfig(t));
    let sel = dir.join("kvantum.kvconfig");
    let want = kvantum_selection(&std::fs::read_to_string(&sel).unwrap_or_default());
    put(&sel, &want);
}

// ── text rendering ───────────────────────────────────────────────────────

fn fontconfig(raw: &Value) {
    let file = config_home().join("fontconfig/conf.d/99-hyprshell-text.conf");
    let subpixel = raw["subpixel"].as_str().unwrap_or("");
    let hinting = raw["fontHinting"].as_bool().unwrap_or(true);
    let want = if subpixel.is_empty() {
        // Left alone: emptied, which hands the decision back to fontconfig.
        if !file.exists() {
            return;
        }
        String::new()
    } else {
        format!(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\">\n<!-- Written by the shell: Settings \u{2192} Fonts \u{2192} Text rendering.\n     Delete this file, or set the subpixel order back to\n     \"Leave alone\", to hand the decision back to fontconfig. -->\n<fontconfig>\n  <match target=\"font\">\n    <edit name=\"rgba\" mode=\"assign\"><const>{subpixel}</const></edit>\n    <edit name=\"antialias\" mode=\"assign\"><bool>true</bool></edit>\n    <edit name=\"hinting\" mode=\"assign\"><bool>{hinting}</bool></edit>\n    <edit name=\"hintstyle\" mode=\"assign\"><const>{}</const></edit>\n  </match>\n</fontconfig>\n",
            if hinting { "hintslight" } else { "hintnone" }
        )
    };
    put(&file, &want);
}

// ── the browser ──────────────────────────────────────────────────────────

fn firefox(t: &Theme) {
    let Some(dir) = crate::theme::path().parent().map(Path::to_path_buf) else { return };
    let chrome = over(t.panel, t.ground);
    let menu = over(t.menu, t.ground);
    let sel_tab = over(t.sel, chrome);
    let sheet = over(t.sheet, t.ground);
    let r = |c: Rgba| css_rgba(c, ",");
    let css = format!(
        "/* Written by the shell.\n *\n * Edit userChrome.css instead; this file is rewritten whenever the\n * theme changes and anything you put here will be lost.\n *\n * Hyprshell Browser reloads this the moment it changes. Plain\n * Firefox with userChrome.css reads it once, when it starts.\n */\n:root {{\n  --hs-frame: {};\n  --hs-chrome: {};\n  --hs-sheet: {};\n  --hs-glass: {};\n  --hs-field: {};\n  --hs-menu: {};\n  --hs-sel-tab: {};\n\n  --hs-ink: {};\n  --hs-ink2: {};\n  --hs-ink3: {};\n\n  --hs-accent: {};\n  --hs-on-accent: {};\n  --hs-seam: {};\n\n  --hs-edge: {};\n  --hs-rule: {};\n  --hs-div: {};\n  --hs-hover: {};\n  --hs-sel: {};\n\n  --hs-r: {}px;\n  --hs-r-sm: {}px;\n\n  --hs-font: \"{}\";\n  --hs-mono: \"{}\";\n\n  color-scheme: {};\n}}\n",
        hex(t.ground),
        hex(chrome),
        hex(sheet),
        r(t.sheet),
        hex(t.surface),
        hex(menu),
        hex(sel_tab),
        hex(t.ink),
        hex(t.ink2),
        hex(t.ink3),
        hex(t.accent),
        hex(t.ink_on_accent),
        r(t.seam),
        r(t.edge),
        r(t.rule),
        r(t.div),
        r(t.hover),
        r(t.sel),
        t.r.round() as i32,
        t.r_sm.round() as i32,
        t.font_family,
        t.mono_family,
        if t.dark { "dark" } else { "light" }
    );
    put(&dir.join("firefox-colors.css"), &css);
}

// ── Spotify ──────────────────────────────────────────────────────────────

const SPICETIFY_CSS: &str = include_str!("../assets/spicetify/user.css");

fn spicetify(t: &Theme, raw: &Value) {
    if !raw["spotifyTheme"].as_bool().unwrap_or(true) {
        return;
    }
    let dir = config_home().join("spicetify");
    // Nothing until Spicetify is set up (spotify/install.sh).
    let Ok(conf) = std::fs::read_to_string(dir.join("config-xpui.ini")) else { return };
    let wearing = conf.lines().any(|l| {
        let l = l.trim();
        l.strip_prefix("current_theme").is_some_and(|r| r.trim_start().strip_prefix('=').is_some_and(|v| v.trim() == "Hyprshell"))
    });
    let a = t;
    let side = over(Rgba(a.surface.0, a.surface.1, a.surface.2, 0.45), a.ground);
    let card = a.surface;
    let danger = if a.dark { Rgba(0xff, 0x5a, 0x52, 1.0) } else { Rgba(0xd9, 0x3a, 0x32, 1.0) };
    let h = |c: Rgba| hex(c)[1..].to_string();
    let rows = [
        ("text", a.ink),
        ("subtext", a.ink2),
        ("main", a.ground),
        ("main-elevated", card),
        ("sidebar", side),
        ("player", side),
        ("card", card),
        ("highlight", over(a.hover, side)),
        ("highlight-elevated", over(a.sel, card)),
        ("shadow", Rgba(0, 0, 0, 1.0)),
        ("selected-row", a.ink),
        ("button", a.accent),
        ("button-active", lighter(a.accent, 1.12)),
        ("button-disabled", a.ink3),
        ("tab-active", over(a.sel, side)),
        ("notification", card),
        ("notification-error", danger),
        ("misc", a.ink3),
    ];
    let ini = format!(
        "; Written by Hyprshell from the shell's theme;\n; changes here are replaced the next time the theme changes.\n[shell]\n{}\n",
        rows.iter().map(|(k, c)| format!("{k} = {}", h(*c))).collect::<Vec<_>>().join("\n")
    );
    let r = |c: Rgba| css_rgba(c, ", ");
    let user_css = format!(
        ":root {{\n    --hs-r: {}px;\n    --hs-rsm: {}px;\n    --hs-font: \"{}\";\n    --hs-on-accent: #{};\n    --hs-edge: {};\n    --hs-rule: {};\n    --hs-hover: {};\n    --hs-sel: {};\n    --hs-accent: #{};\n    --hs-accent-soft: {};\n}}\n\n{SPICETIFY_CSS}",
        a.r,
        a.r_sm,
        a.font_family,
        h(a.ink_on_accent),
        r(a.edge),
        r(a.rule),
        r(a.hover),
        r(a.sel),
        h(a.accent),
        r(Rgba(a.accent.0, a.accent.1, a.accent.2, 0.16))
    );
    let theme = dir.join("Themes/Hyprshell");
    let changed = put(&theme.join("color.ini"), &ini) | put(&theme.join("user.css"), &user_css);
    if changed && wearing {
        // Into Spotify without restarting it, so the music doesn't stop.
        std::thread::spawn(|| {
            let _ = std::process::Command::new("sh")
                .args(["-c", "for s in spicetify \"$HOME/.spicetify/spicetify\" \"$HOME/.local/bin/spicetify\"; do command -v \"$s\" >/dev/null 2>&1 && exec \"$s\" -n refresh >/dev/null 2>&1; done; exit 0"])
                .status();
        });
    }
}

/// `sync`, on a thread of its own, when the theme says something new: the
/// files are small, but kdeglobals and Spicetify are other programs' and
/// are read first, and none of it should hold up a frame.
pub fn sync_soon(t: &Theme, raw: &Value) {
    use std::sync::Mutex;
    static LAST: Mutex<String> = Mutex::new(String::new());
    let key = format!("{}{}", t.dark, raw);
    {
        let Ok(mut last) = LAST.lock() else { return };
        if *last == key {
            return;
        }
        *last = key;
    }
    let (t, raw) = (t.clone(), raw.clone());
    std::thread::spawn(move || {
        // One at a time: a second change waits for the first to be written.
        static BUSY: Mutex<()> = Mutex::new(());
        let _g = BUSY.lock();
        sync(&t, &raw);
    });
}

/// Everything above, for this theme. Cheap when nothing changed: each file
/// is compared before it is written.
pub fn sync(t: &Theme, raw: &Value) {
    kitty(t);
    accent_files(t);
    kdeglobals(t, raw);
    kvantum(t, raw);
    fontconfig(raw);
    firefox(t);
    spicetify(t, raw);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flattening() {
        assert_eq!(hex(over(Rgba(255, 255, 255, 0.5), Rgba(0, 0, 0, 1.0))), "#808080");
        assert_eq!(css_rgba(Rgba(1, 2, 3, 0.125), ","), "rgba(1,2,3,0.125)");
        assert_eq!(css_rgba(Rgba(1, 2, 3, 1.0), ", "), "rgba(1, 2, 3, 1)");
    }

    #[test]
    fn kdeglobals_keeps_what_isnt_ours() {
        let existing = "[General]\nColorScheme=Breeze\nfont=Inter,10\n\n[Colors:Window]\nBackgroundNormal=1,2,3\n\n[KDE]\nSingleClick=false\n\n[Icons]\nTheme=Papirus\n";
        let (rest, general) = keep_foreign(existing);
        assert_eq!(general, vec!["font=Inter,10".to_string()]);
        assert!(rest.contains("[KDE]\nSingleClick=false") && rest.contains("[Icons]\nTheme=Papirus"));
        assert!(!rest.contains("Colors:Window") && !rest.contains("ColorScheme"));
    }

    #[test]
    fn widget_style_in_and_out() {
        assert_eq!(with_widget_style("", true), "[KDE]\nwidgetStyle=kvantum");
        let on = with_widget_style("[KDE]\nSingleClick=false\n\n[Icons]\nTheme=X", true);
        assert_eq!(on, "[KDE]\nSingleClick=false\nwidgetStyle=kvantum\n\n[Icons]\nTheme=X");
        // Off: ours goes, someone else's style stays.
        assert_eq!(with_widget_style(&on, false), "[KDE]\nSingleClick=false\n\n[Icons]\nTheme=X");
        assert_eq!(with_widget_style("[KDE]\nwidgetStyle=Breeze", false), "[KDE]\nwidgetStyle=Breeze");
    }

    #[test]
    fn kvantum_selection_sets_only_the_theme() {
        assert_eq!(kvantum_selection(""), "[General]\ntheme=Hyprshell\n");
        assert_eq!(kvantum_selection("[General]\ntheme=KvArc\n\n[Applications]\nX=y\n"), "[General]\ntheme=Hyprshell\n\n[Applications]\nX=y\n");
    }

    #[test]
    fn lighter_follows_qt() {
        // Pure red is already at full value: Qt gives some saturation up.
        let l = lighter(Rgba(200, 40, 20, 1.0), 1.12);
        assert!(l.0 > 200 && l.1 >= 40);
    }
}
