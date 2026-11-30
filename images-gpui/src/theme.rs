//! The shell's colours. The palette is read from the file the shell writes for
//! the browser (firefox-colors.css), which already holds everything the apps
//! need, and is reloaded when it changes.

use gpui::{rgb, rgba, Rgba};
use std::time::SystemTime;

#[derive(Clone, Copy)]
pub struct Theme {
    pub ground: Rgba,
    pub sheet: Rgba,
    pub dialog: Rgba,
    pub ink: Rgba,
    pub ink2: Rgba,
    pub ink3: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub edge: Rgba,
    pub rule: Rgba,
    pub hover: Rgba,
    pub sel: Rgba,
    pub r_sm: f32,
    pub dark: bool,
    pub mac_buttons: bool,
}

fn colour(v: &str) -> Option<Rgba> {
    let v = v.trim().trim_end_matches(';').trim();
    if let Some(h) = v.strip_prefix('#') {
        return u32::from_str_radix(h, 16).ok().map(rgb);
    }
    let inner = v.strip_prefix("rgba(")?.strip_suffix(')')?;
    let p: Vec<f32> = inner.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    if p.len() != 4 {
        return None;
    }
    Some(rgba(((p[0] as u32) << 24) | ((p[1] as u32) << 16) | ((p[2] as u32) << 8) | (p[3] * 255.0).round() as u32))
}

fn path() -> String {
    let base = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
    format!("{base}/hyprshell/firefox-colors.css")
}

pub fn modified() -> Option<SystemTime> {
    std::fs::metadata(path()).and_then(|m| m.modified()).ok()
}

impl Theme {
    pub fn load() -> Theme {
        let css = std::fs::read_to_string(path()).unwrap_or_default();
        let get = |name: &str, d: u32| -> Rgba {
            css.lines().find_map(|l| l.trim().strip_prefix(&format!("--hs-{name}:")).and_then(colour)).unwrap_or(rgb(d))
        };
        let num = |name: &str, d: f32| -> f32 {
            css.lines()
                .find_map(|l| l.trim().strip_prefix(&format!("--hs-{name}:")).and_then(|v| v.trim().trim_end_matches(';').trim_end_matches("px").trim().parse().ok()))
                .unwrap_or(d)
        };
        let dark = !css.contains("color-scheme: light");
        Theme {
            ground: get("frame", 0x201e1d),
            sheet: get("glass", 0x232120d4),
            dialog: rgb(if dark { 0x252322 } else { 0xfaf9f9 }),
            ink: get("ink", 0xf8f4f4),
            ink2: get("ink2", 0xbab6b6),
            ink3: get("ink3", 0x8a8686),
            accent: get("accent", 0xff563c),
            on_accent: get("on-accent", 0x201e1d),
            edge: get("edge", 0xf8f4f429),
            rule: get("rule", 0xf8f4f41a),
            hover: get("hover", 0xf8f4f417),
            sel: get("sel", 0xf8f4f424),
            r_sm: num("r-sm", 9.0),
            dark,
            mac_buttons: css.contains("hs-mac-buttons: 1"),
        }
    }
}

/// `c` with its alpha replaced.
pub fn with_alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

/// `a` towards `b` by `t` (0–1).
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}
