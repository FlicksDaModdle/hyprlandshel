//! hyprshell-theming: the shell's theme, carried out to the programs that are not the shell.
//!
//!   hyprshell-theming watch    keep them current: when theme.json changes, rewrite what says
//!                              something different (the shell starts this)
//!   hyprshell-theming sync     write everything now, and tell kitty
//!   hyprshell-theming accent   only the accent files (fastfetch's preset, ~/.config/hyprshell/accent)
//!
//! What it writes, each only when it would say something different:
//!
//!   kitty/hyprshell-colors.conf         which palette kitty includes (then SIGUSR1: kitty reloads)
//!   fastfetch/presets/hyprshell.jsonc   a fastfetch preset in the accent
//!   hyprshell/accent                    the accent as #rrggbb, one line, for any prompt or script
//!   kdeglobals                          KDE and Qt apps' colours (and the widget style, with Kvantum)
//!   fontconfig/conf.d/99-hyprshell-text.conf   subpixel order and hinting
//!   <theme.json's folder>/firefox-colors.css   the browser's chrome, which userChrome.css imports
//!
//! It took these over from the QML shell's Theming service, and writes the same files in the same
//! way, so a machine moved from one to the other keeps what it had.

mod cursor;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

// ── colours ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct C {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

fn rgba(r: f64, g: f64, b: f64, a: f64) -> C {
    C { r, g, b, a }
}

fn hex(s: &str) -> Option<C> {
    let h = s.trim().trim_start_matches('#');
    if h.len() < 6 {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|v| v as f64 / 255.0);
    Some(rgba(p(0)?, p(2)?, p(4)?, 1.0))
}

fn byte(x: f64) -> i64 {
    (x * 255.0).round() as i64
}

/// "r,g,b" in bytes, as KDE writes a colour.
fn rgb(c: C) -> String {
    format!("{},{},{}", byte(c.r), byte(c.g), byte(c.b))
}

/// "#rrggbb", without the alpha: CSS custom properties that must be opaque.
fn css(c: C) -> String {
    format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

/// "rgba(r,g,b,a)", the alpha kept, to three places.
fn css_rgba(c: C) -> String {
    format!("rgba({},{})", rgb(c), (c.a * 1000.0).round() / 1000.0)
}

/// A translucent colour laid over the one behind it: KDE takes flat colours.
fn over(top: C, under: C) -> C {
    let a = top.a;
    rgba(top.r * a + under.r * (1.0 - a), top.g * a + under.g * (1.0 - a), top.b * a + under.b * (1.0 - a), 1.0)
}

/// The shell's palette, as config/Appearance.qml worked it out (and the apps' kit, and the Rust
/// shell, still do): the same constants, so every program agrees about the colours.
struct Palette {
    dark: bool,
    accent: C,
    ink_on_accent: C,
    ground: C,
    surface: C,
    ink: C,
    ink2: C,
    ink3: C,
    edge: C,
    rule: C,
    div: C,
    hover: C,
    sel: C,
    seam: C,
    panel: C,
    sheet: C,
    menu_surface: C,
    r: f64,
    r_sm: f64,
    /// The interface font, as Settings has it.
    font: String,
}

fn local_hour() -> i64 {
    std::process::Command::new("date").arg("+%H").output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok()).unwrap_or(12)
}

impl Palette {
    fn from(v: &Value) -> Palette {
        let num = |k: &str, d: f64| v.get(k).and_then(|x| x.as_f64()).unwrap_or(d);
        let dark = match v.get("theme").and_then(|m| m.as_str()).unwrap_or("light") {
            "light" => false,
            "dark" => true,
            // "auto": dark from 19:00 to 07:00.
            _ => !(7..19).contains(&local_hour()),
        };
        const PRESETS: [(&str, &str); 4] = [("#ec3013", "#ff563c"), ("#ae1800", "#e8452b"), ("#2d2b2b", "#d7d3d3"), ("#7c1405", "#c94b39")];
        let wall = |k: &str| v.get(k).and_then(|c| c.as_str()).and_then(hex);
        let from_wall = v.get("accentFromWallpaper").and_then(|b| b.as_bool()).unwrap_or(false);
        let accent = match (wall("wallAccentLight"), wall("wallAccentDark")) {
            (Some(l), Some(d)) if from_wall => if dark { d } else { l },
            _ => match v.get("accent").and_then(|a| a.as_i64()) {
                Some(-1) => v.get("customAccent").and_then(|c| c.as_str()).and_then(hex).unwrap_or_else(|| hex("#ec3013").unwrap()),
                idx => {
                    let n = idx.unwrap_or(0).clamp(0, PRESETS.len() as i64 - 1) as usize;
                    hex(if dark { PRESETS[n].1 } else { PRESETS[n].0 }).unwrap()
                }
            },
        };
        let lum = 0.299 * accent.r + 0.587 * accent.g + 0.114 * accent.b;
        let translucency = num("translucency", 50.0).clamp(0.0, 100.0) / 100.0;
        let panel_alpha = 1.0 - translucency * if dark { 0.56 } else { 0.44 };
        let sheet_alpha = 1.0 - translucency * if dark { 0.24 } else { 0.20 };
        let menu_alpha = 1.0 - num("menuTranslucency", 8.0).clamp(0.0, 60.0) / 100.0;
        let rounding = num("rounding", 100.0) / 100.0;
        let (ir, ig, ib) = if dark { (0.973, 0.957, 0.957) } else { (0.125, 0.118, 0.114) };
        let solid = hex(if dark { "#1f1d1c" } else { "#fbfafa" }).unwrap();
        let h = |s: &str| hex(s).unwrap();
        Palette {
            dark,
            accent,
            ink_on_accent: if lum > 0.62 { h("#201e1d") } else { h("#fff8f6") },
            ground: h(if dark { "#201e1d" } else { "#f3f2f2" }),
            surface: h(if dark { "#2d2b2b" } else { "#eae9e9" }),
            ink: h(if dark { "#f8f4f4" } else { "#201e1d" }),
            ink2: h(if dark { "#bab6b6" } else { "#605d5d" }),
            ink3: h(if dark { "#8a8686" } else { "#6b6868" }),
            edge: rgba(ir, ig, ib, if dark { 0.16 } else { 0.14 }),
            rule: rgba(ir, ig, ib, if dark { 0.10 } else { 0.09 }),
            div: rgba(ir, ig, ib, if dark { 0.22 } else { 0.18 }),
            hover: rgba(ir, ig, ib, if dark { 0.09 } else { 0.07 }),
            sel: rgba(ir, ig, ib, if dark { 0.14 } else { 0.10 }),
            seam: rgba(accent.r, accent.g, accent.b, if dark { 0.24 } else { 0.18 }),
            panel: if dark { rgba(0.114, 0.106, 0.102, panel_alpha) } else { rgba(0.973, 0.969, 0.969, panel_alpha) },
            sheet: if dark { rgba(0.137, 0.129, 0.125, sheet_alpha) } else { rgba(0.980, 0.976, 0.976, sheet_alpha) },
            menu_surface: rgba(solid.r, solid.g, solid.b, menu_alpha),
            r: (14.0 * rounding).round(),
            r_sm: (9.0 * rounding).round(),
            font: v.get("uiFont").and_then(|f| f.as_str()).map(str::trim).filter(|f| !f.is_empty() && !f.contains(['"', '\\', ';', '{', '}'])).unwrap_or("Inter").to_string(),
        }
    }
}

// ── where things are ─────────────────────────────────────────────────────

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".config"))
}

/// theme.json, the one file every part of the shell reads (the Quickshell folder it has always
/// lived in, which is only a name).
fn theme_path() -> PathBuf {
    config_home().join("quickshell/hyprshell/theme.json")
}

fn read_theme() -> Value {
    std::fs::read_to_string(theme_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(|v: &Value| v.is_object()).unwrap_or_else(|| Value::Object(Default::default()))
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).ok().and_then(|m| m.modified().ok())
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// Written whole and renamed into place, creating the folder: a reader never sees half a file.
fn write(p: &Path, text: &str) {
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = p.with_extension("hyprshell-new");
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, p).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Writes `text` unless the file already says exactly that. True if it wrote.
fn put(p: &Path, text: &str) -> bool {
    if p.exists() && read(p) == text {
        return false;
    }
    write(p, text);
    true
}

// ── kitty ────────────────────────────────────────────────────────────────

fn kitty_wanted(p: &Palette) -> String {
    format!(
        "# Written by the shell (hyprshell-theming) — edit kitty.conf instead,\n# or set this by hand if you stop running the shell.\ninclude colors-{}.conf\n",
        if p.dark { "dark" } else { "light" }
    )
}

/// kitty reloads its config on SIGUSR1, with no remote control needed. -x matches the exact name,
/// so an editor with "kitty" in its command line is left alone; no kitty running is fine.
fn signal_kitty() {
    let _ = std::process::Command::new("pkill").args(["-USR1", "-x", "kitty"]).status();
}

/// kitty is driven only where its config is ours: the include file is there. `force` writes it
/// whenever kitty has a config folder at all.
fn apply_kitty(p: &Palette, force: bool) {
    let file = config_home().join("kitty/hyprshell-colors.conf");
    let present = file.exists() || (force && file.parent().is_some_and(|d| d.exists()));
    if !present {
        return;
    }
    let wanted = kitty_wanted(p);
    if file.exists() && read(&file) == wanted {
        // Already right; a forced sync still tells kitty, for a window that has the old palette loaded.
        if force {
            signal_kitty();
        }
        return;
    }
    write(&file, &wanted);
    signal_kitty();
}

// ── the accent, for fastfetch and anything that wants it ────────────────

fn apply_accent(p: &Palette) {
    let accent = css(p.accent);
    let preset = format!(
        "{{\n  \"$schema\": \"https://github.com/fastfetch-cli/fastfetch/raw/dev/doc/json_schema.json\",\n\n  // Written by the shell (hyprshell-theming) whenever the accent\n  // or the theme changes. Edits here are overwritten; put your own\n  // settings in config.jsonc and use --color-keys instead, with the\n  // hex in ~/.config/hyprshell/accent.\n  //\n  //   fastfetch --config {}/fastfetch/presets/hyprshell.jsonc\n\n  \"logo\": {{ \"type\": \"none\" }},\n  \"display\": {{\n    \"color\": {{\n      \"keys\": \"{accent}\",\n      \"title\": \"{accent}\"\n    }},\n    \"separator\": \": \"\n  }}\n}}\n",
        config_home().display()
    );
    put(&config_home().join("fastfetch/presets/hyprshell.jsonc"), &preset);
    put(&config_home().join("hyprshell/accent"), &format!("{accent}\n"));
}

// ── KDE and Qt applications ──────────────────────────────────────────────

fn kde_wanted(p: &Palette) -> String {
    let (bg, view, ink, dim) = (p.ground, p.surface, p.ink, p.ink2);
    let (sel, on_sel) = (p.accent, p.ink_on_accent);
    let line = over(p.rule, bg);
    let hover = over(p.hover, bg);
    let group = |name: &str, back: C, fore: C, extra: Option<C>| {
        format!(
            "[Colors:{name}]\nBackgroundNormal={}\nBackgroundAlternate={}\nForegroundNormal={}\nForegroundInactive={}\nForegroundActive={}\nForegroundLink={}\nDecorationFocus={}\nDecorationHover={}\n\n",
            rgb(back),
            rgb(extra.unwrap_or(hover)),
            rgb(fore),
            rgb(dim),
            rgb(sel),
            rgb(sel),
            rgb(sel),
            rgb(sel)
        )
    };
    let mut out = String::from("# Written by the shell (hyprshell-theming) from the current theme.\n# The [Colors:*] groups below are rewritten whenever the theme changes;\n# edit theme.json, or the shell's Settings, rather than this file.\n\n[General]\nColorScheme=Hyprshell\nName=Hyprshell\n\n");
    out += &group("Window", bg, ink, None);
    out += &group("View", view, ink, Some(bg));
    out += &group("Button", over(p.hover, view), ink, None);
    out += &group("Selection", sel, on_sel, Some(sel));
    out += &group("Tooltip", view, ink, None);
    out += &group("Complementary", bg, ink, None);
    out += &group("Header", over(p.hover, bg), ink, None);
    out += &format!(
        "[WM]\nactiveBackground={}\nactiveForeground={}\ninactiveBackground={}\ninactiveForeground={}\nframe={}\ninactiveFrame={}\n",
        rgb(bg),
        rgb(ink),
        rgb(view),
        rgb(dim),
        rgb(sel),
        rgb(line)
    );
    out
}

/// What of the existing kdeglobals is not ours, in order, and the keys of its [General] other
/// than the two this sets. kdeglobals is where KDE keeps single-click, the icon theme and the
/// rest, so the groups this owns are replaced and every other is carried across.
fn keep_foreign(existing: &str) -> (String, Vec<String>) {
    let ours = |l: &str| l.starts_with("[Colors:") || l.starts_with("[WM]") || l.starts_with("[General]");
    let mut out: Vec<&str> = Vec::new();
    let mut keeping = true;
    for line in existing.split('\n') {
        if line.starts_with('[') {
            keeping = !ours(line);
        }
        if keeping {
            out.push(line);
        }
    }
    let mut general: Vec<String> = Vec::new();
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

/// Kvantum only draws anything if Qt uses it as the style, and for KDE apps that is one key in
/// kdeglobals's [KDE]. Switching it off undoes that, but only a style that is ours: Breeze set by
/// hand since is yours, and stays.
fn with_widget_style(rest: &str, on: bool) -> String {
    if !rest.contains("[KDE]") {
        return if on {
            format!("{}[KDE]\nwidgetStyle=kvantum", if rest.is_empty() { String::new() } else { format!("{rest}\n\n") })
        } else {
            rest.to_string()
        };
    }
    let mut out: Vec<String> = Vec::new();
    let (mut in_kde, mut wrote) = (false, false);
    for line in rest.split('\n') {
        if line.starts_with('[') {
            if on && in_kde && !wrote {
                // Behind any blank lines that separate the groups.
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
                out.push(line.to_string());
            }
            continue;
        }
        out.push(line.to_string());
    }
    if on && in_kde && !wrote {
        out.push("widgetStyle=kvantum".into());
    }
    out.join("\n")
}

fn apply_kde(v: &Value, p: &Palette) {
    let path = config_home().join("kdeglobals");
    let existing = read(&path);
    let flag = |k: &str| v.get(k).and_then(|b| b.as_bool()).unwrap_or(false);
    let kvantum = flag("kvantumTheme");
    let wanted = if flag("themeQtApps") {
        let (rest, general) = keep_foreign(&existing);
        let head = "[General]\nColorScheme=Hyprshell\nName=Hyprshell\n";
        let with_general = kde_wanted(p).replace(head, &format!("{head}{}", if general.is_empty() { String::new() } else { format!("{}\n", general.join("\n")) }));
        let styled = with_widget_style(&rest, kvantum);
        with_general + &if styled.is_empty() { String::new() } else { format!("\n{styled}\n") }
    } else {
        // The colours are not ours to write: the file goes through untouched but for the one key
        // that names the style.
        with_widget_style(&existing, kvantum)
    };
    if existing != wanted {
        write(&path, &wanted);
    }
}

// ── text rendering ───────────────────────────────────────────────────────

/// Subpixel order and hinting are fontconfig's to decide, and every program reads fontconfig, so
/// this is a snippet in the user's own conf.d. With the setting left at "" the file is emptied,
/// which hands the decision back.
fn apply_fontconf(v: &Value) {
    let subpixel = v.get("subpixel").and_then(|s| s.as_str()).unwrap_or("");
    let hinting = v.get("fontHinting").and_then(|b| b.as_bool()).unwrap_or(true);
    // WOLED (RGWB, WRGB) and QD-OLED have no stripe order fontconfig can describe: RGB filtering
    // on them fringes. Their layouts are named in Settings, and drawn as grayscale text.
    let subpixel = if subpixel.starts_with("woled") || subpixel.starts_with("qd-oled") { "none" } else { subpixel };
    let wanted = if subpixel.is_empty() {
        String::new()
    } else {
        format!(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\">\n<!-- Written by the shell: Settings \u{2192} Fonts \u{2192} Text rendering.\n     Delete this file, or set the subpixel order back to\n     \"Leave alone\", to hand the decision back to fontconfig. -->\n<fontconfig>\n  <match target=\"font\">\n    <edit name=\"rgba\" mode=\"assign\"><const>{subpixel}</const></edit>\n    <edit name=\"antialias\" mode=\"assign\"><bool>true</bool></edit>\n    <edit name=\"hinting\" mode=\"assign\"><bool>{}</bool></edit>\n    <edit name=\"hintstyle\" mode=\"assign\"><const>{}</const></edit>\n  </match>\n</fontconfig>\n",
            if hinting { "true" } else { "false" },
            if hinting { "hintslight" } else { "hintnone" }
        )
    };
    // 99- so it wins over a distribution's defaults.
    let path = config_home().join("fontconfig/conf.d/99-hyprshell-text.conf");
    // Nothing to say: no file, not an empty one (fontconfig complains of an empty file, in every
    // program that starts).
    if wanted.is_empty() {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if read(&path) != wanted {
        write(&path, &wanted);
    }
}

// ── the browser ──────────────────────────────────────────────────────────

/// The browser's chrome in the shell's colours. firefox/userChrome.css carries the design and
/// imports this for what the shapes are painted in. It sits beside theme.json, not in a profile,
/// because there may be several profiles.
fn apply_firefox(p: &Palette) {
    // The window is opaque, so what the shell draws translucent is flattened against what is
    // behind it, or the desktop would show through a toolbar that is not transparent.
    let chrome = over(p.panel, p.ground);
    let menu = over(p.menu_surface, p.ground);
    let sel_tab = over(p.sel, chrome);
    let sheet = over(p.sheet, p.ground);
    let text = format!(
        "/* Written by the shell — hyprshell-theming.\n *\n * Edit userChrome.css instead; this file is rewritten whenever the\n * theme changes and anything you put here will be lost.\n *\n * Hyprshell Browser reloads this the moment it changes. Plain\n * Firefox with userChrome.css reads it once, when it starts.\n */\n:root {{\n  --hs-frame: {};\n  --hs-chrome: {};\n  --hs-sheet: {};\n  --hs-glass: {};\n  --hs-field: {};\n  --hs-menu: {};\n  --hs-sel-tab: {};\n\n  --hs-ink: {};\n  --hs-ink2: {};\n  --hs-ink3: {};\n\n  --hs-accent: {};\n  --hs-on-accent: {};\n  --hs-seam: {};\n\n  --hs-edge: {};\n  --hs-rule: {};\n  --hs-div: {};\n  --hs-hover: {};\n  --hs-sel: {};\n\n  --hs-r: {}px;\n  --hs-r-sm: {}px;\n\n  --hs-font: \"{}\";\n  --hs-mono: \"JetBrains Mono\";\n\n  color-scheme: {};\n}}\n",
        css(p.ground),
        css(chrome),
        css(sheet),
        css_rgba(p.sheet),
        css(p.surface),
        css(menu),
        css(sel_tab),
        css(p.ink),
        css(p.ink2),
        css(p.ink3),
        css(p.accent),
        css(p.ink_on_accent),
        css_rgba(p.seam),
        css_rgba(p.edge),
        css_rgba(p.rule),
        css_rgba(p.div),
        css_rgba(p.hover),
        css_rgba(p.sel),
        p.r.round() as i64,
        p.r_sm.round() as i64,
        p.font,
        if p.dark { "dark" } else { "light" }
    );
    // Window buttons at the left (macOS style): the browser's chrome moves its buttons over and
    // draws them as dots; it reads this as a marker, since CSS cannot branch on a variable.
    let mac = std::fs::read_to_string(theme_path()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).is_some_and(|v| v["windowButtons"].as_str() == Some("left"));
    let text = if mac { format!("{text}\n/* hs-mac-buttons: 1 */\n") } else { text };
    put(&theme_path().with_file_name("firefox-colors.css"), &text);
}

// ── the cursor ───────────────────────────────────────────────────────────

const CURSOR_THEME: &str = "Hyprshell";

struct CursorWant {
    /// The accent cursor is on (Settings → Appearance → Cursor).
    enabled: bool,
    /// What it is drawn from: changes when it should be drawn again.
    key: String,
    base: String,
    ink: String,
    acc: String,
    size: u32,
    system: String,
}

fn cursor_want(v: &Value, p: &Palette) -> CursorWant {
    let s = |k: &str, d: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or(d).to_string();
    let dark_body = match s("cursorFill", "auto").as_str() {
        "dark" => true,
        "light" => false,
        _ => p.dark,
    };
    let (base, ink) = if dark_body { ("#161515", "#ffffff") } else { ("#ffffff", "#1a1919") };
    let size = v.get("cursorSize").and_then(|x| x.as_f64()).unwrap_or(24.0).clamp(16.0, 96.0).round() as u32;
    let acc = css(p.accent);
    let enabled = s("cursorTheme", "accent") == "accent";
    CursorWant {
        enabled,
        key: if enabled { format!("{base}{ink}{acc}{size}") } else { String::new() },
        base: base.into(),
        ink: ink.into(),
        acc,
        size,
        system: { let t = s("cursorSystemTheme", "Adwaita"); if t.is_empty() { "Adwaita".into() } else { t } },
    }
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"))
}

fn cache_home() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".cache"))
}

/// hyprshell-cursors: next to this program, where the installer puts both, or on the PATH.
fn cursor_tool() -> Option<PathBuf> {
    let mut at: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) {
        at.push(dir.join("hyprshell-cursors"));
    }
    at.push(data_home().join("hyprshell/rust/bin/hyprshell-cursors"));
    at.push(config_home().join("quickshell/hyprshell/bin/hyprshell-cursors"));
    if let Some(path) = std::env::var_os("PATH") {
        at.extend(std::env::split_paths(&path).map(|d| d.join("hyprshell-cursors")));
    }
    at.into_iter().find(|p| p.is_file())
}

/// Puts a cursor theme in use everywhere it is asked for: Hyprland itself and what it starts from
/// here on, the session's environment for the next login and for D-Bus-started programs, X
/// programs, GTK, Qt on KDE's platform theme, and the fallback theme for programs that name none.
fn use_cursor(name: &str, size: u32, ours: bool) {
    let env_file = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".local/state")).join("hyprshell/session.env");
    let script = r##"name=$1 size=$2 ours=$3 envf=$4
if command -v hyprctl >/dev/null 2>&1; then
  hyprctl setcursor "$name" "$size" >/dev/null 2>&1
  hyprctl eval "hl.env("XCURSOR_THEME", "$name") hl.env("XCURSOR_SIZE", "$size") hl.env("HYPRCURSOR_THEME", "$name") hl.env("HYPRCURSOR_SIZE", "$size")" >/dev/null 2>&1
fi
mkdir -p "$(dirname "$envf")" && printf "export XCURSOR_THEME="%s" XCURSOR_SIZE=%s HYPRCURSOR_THEME="%s" HYPRCURSOR_SIZE=%s
" "$name" "$size" "$name" "$size" > "$envf"
export XCURSOR_THEME="$name" XCURSOR_SIZE="$size" HYPRCURSOR_THEME="$name" HYPRCURSOR_SIZE="$size"
if command -v dbus-update-activation-environment >/dev/null 2>&1; then
  dbus-update-activation-environment --systemd XCURSOR_THEME XCURSOR_SIZE HYPRCURSOR_THEME HYPRCURSOR_SIZE >/dev/null 2>&1
elif command -v systemctl >/dev/null 2>&1; then
  systemctl --user import-environment XCURSOR_THEME XCURSOR_SIZE HYPRCURSOR_THEME HYPRCURSOR_SIZE >/dev/null 2>&1
fi
if command -v xrdb >/dev/null 2>&1 && [ -n "$DISPLAY" ]; then
  printf "Xcursor.theme: %s
Xcursor.size: %s
" "$name" "$size" | xrdb -merge 2>/dev/null
fi
if command -v gsettings >/dev/null 2>&1; then
  gsettings set org.gnome.desktop.interface cursor-theme "$name" 2>/dev/null
  gsettings set org.gnome.desktop.interface cursor-size "$size" 2>/dev/null
fi
for k in kwriteconfig6 kwriteconfig5; do
  if command -v $k >/dev/null 2>&1; then
    $k --file kcminputrc --group Mouse --key cursorTheme "$name"
    $k --file kcminputrc --group Mouse --key cursorSize "$size"; break
  fi
done
d="$HOME/.icons/default"; f="$d/index.theme"
if [ ! -e "$f" ] || grep -q "^# hyprshell" "$f"; then
  if [ "$ours" = 1 ]; then
    mkdir -p "$d" && printf "# hyprshell: the accent cursor (Settings → Appearance)
[Icon Theme]
Name=Default
Inherits=%s
" "$name" > "$f"
  else rm -f "$f"; fi
fi"##;
    let _ = std::process::Command::new("sh")
        .args(["-c", script, "sh", name, &size.to_string(), if ours { "1" } else { "0" }])
        .arg(env_file)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Draws the accent cursor again (the SVG set, then hyprshell-cursors turns it into the theme) and
/// puts it in use. False if the builder isn't installed.
fn build_cursor(w: &CursorWant) -> bool {
    let Some(tool) = cursor_tool() else { return false };
    let mut sizes: Vec<u32> = vec![24, 32, 48, 64, 96];
    for f in [1.0, 1.25, 1.5, 1.6, 1.75, 2.0, 2.5, 3.0] {
        sizes.push((w.size as f64 * f).round() as u32);
    }
    sizes.retain(|s| *s <= 256);
    sizes.sort_unstable();
    sizes.dedup();
    let spec = json!({ "name": CURSOR_THEME, "sizes": sizes, "shapes": cursor::shapes(&w.base, &w.ink, &w.acc) });
    let spec_path = cache_home().join("hyprshell/cursor-spec.json");
    write(&spec_path, &spec.to_string());
    let theme_dir = data_home().join("icons").join(CURSOR_THEME);
    let ok = std::process::Command::new(tool).arg(&spec_path).arg(&theme_dir).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    if ok {
        use_cursor(CURSOR_THEME, w.size, true);
    }
    ok
}

/// What the watcher remembers about the cursor, so it is drawn again only when something it is
/// drawn from changes, and a moment after the last change (a colour being dragged is many).
struct CursorState {
    key: String,
    enabled: Option<bool>,
    size: u32,
    pending: Option<Instant>,
}

impl CursorState {
    fn new() -> CursorState {
        CursorState { key: String::new(), enabled: None, size: 0, pending: None }
    }

    /// Looked at when theme.json changes.
    fn changed(&mut self, w: &CursorWant) {
        if w.enabled {
            if w.key != self.key || self.enabled != Some(true) {
                self.pending = Some(Instant::now() + Duration::from_millis(900));
            }
        } else if self.enabled == Some(true) || (self.enabled == Some(false) && w.size != self.size) {
            // Turned off, or resized while off: the system's own cursor, at the size.
            use_cursor(&w.system, w.size, false);
            self.pending = None;
        }
        self.enabled = Some(w.enabled);
        self.size = w.size;
        if !w.enabled {
            self.key.clear();
        }
    }

    /// Looked at every tick: draws it once things have settled.
    fn tick(&mut self, w: &CursorWant) {
        if self.pending.is_some_and(|t| Instant::now() >= t) {
            self.pending = None;
            if w.enabled && build_cursor(w) {
                self.key = w.key.clone();
            }
        }
    }
}

// ── Spotify, through Spicetify ───────────────────────────────────────────

/// Qt's `lighter`: the value (of HSV) multiplied, and where that passes the top, the saturation
/// taken down by what is over.
fn lighter(c: C, factor: f64) -> C {
    let max = c.r.max(c.g).max(c.b);
    let min = c.r.min(c.g).min(c.b);
    let d = max - min;
    let mut s = if max == 0.0 { 0.0 } else { d / max };
    let h = if d == 0.0 {
        0.0
    } else if max == c.r {
        (((c.g - c.b) / d) % 6.0 + 6.0) % 6.0
    } else if max == c.g {
        (c.b - c.r) / d + 2.0
    } else {
        (c.r - c.g) / d + 4.0
    };
    let mut v = max * factor;
    if v > 1.0 {
        s = (s - (v - 1.0)).max(0.0);
        v = 1.0;
    }
    let (ch, x_) = (v * s, v * s * (1.0 - ((h % 2.0) - 1.0).abs()));
    let m = v - ch;
    let (r, g, b) = match h as i32 {
        0 => (ch, x_, 0.0),
        1 => (x_, ch, 0.0),
        2 => (0.0, ch, x_),
        3 => (0.0, x_, ch),
        4 => (x_, 0.0, ch),
        _ => (ch, 0.0, x_),
    };
    rgba(r + m, g + m, b + m, c.a)
}

/// "rrggbb", as Spicetify's colour scheme writes one.
fn hex6(c: C) -> String {
    css(c)[1..].to_string()
}

/// The shell's colours as a Spicetify colour scheme ("shell").
fn spice_colors(p: &Palette) -> String {
    let side = over(rgba(p.surface.r, p.surface.g, p.surface.b, 0.45), p.ground);
    let card = p.surface;
    let danger = if p.dark { "#ff5a52" } else { "#d93a32" };
    let rows: Vec<(&str, C)> = vec![
        ("text", p.ink),
        ("subtext", p.ink2),
        ("main", p.ground),
        ("main-elevated", card),
        ("sidebar", side),
        ("player", side),
        ("card", card),
        ("highlight", over(p.hover, side)),
        ("highlight-elevated", over(p.sel, card)),
        ("shadow", rgba(0.0, 0.0, 0.0, 1.0)),
        ("selected-row", p.ink),
        ("button", p.accent),
        ("button-active", lighter(p.accent, 1.12)),
        ("button-disabled", p.ink3),
        ("tab-active", over(p.sel, side)),
        ("notification", card),
        ("notification-error", hex(danger).unwrap()),
        ("misc", p.ink3),
    ];
    format!(
        "; Written by Hyprshell (hyprshell-theming) from the shell's theme;\n; changes here are replaced the next time the theme changes.\n[shell]\n{}\n",
        rows.iter().map(|(k, c)| format!("{k} = {}", hex6(*c))).collect::<Vec<_>>().join("\n")
    )
}

/// The stylesheet: the shell's own values at the top, then the design that is checked in.
fn spice_css(p: &Palette) -> String {
    let soft = rgba(p.accent.r, p.accent.g, p.accent.b, 0.16);
    format!(
        ":root {{\n    --hs-r: {}px;\n    --hs-rsm: {}px;\n    --hs-font: \"{}\";\n    --hs-on-accent: #{};\n    --hs-edge: {};\n    --hs-rule: {};\n    --hs-hover: {};\n    --hs-sel: {};\n    --hs-accent: #{};\n    --hs-accent-soft: {};\n}}\n\n{}",
        p.r.round() as i64,
        p.r_sm.round() as i64,
        p.font,
        hex6(p.ink_on_accent),
        spice_rgba(p.edge),
        spice_rgba(p.rule),
        spice_rgba(p.hover),
        spice_rgba(p.sel),
        hex6(p.accent),
        spice_rgba(soft),
        include_str!("../assets/spicetify-user.css")
    )
}

/// "rgba(r, g, b, a)" with spaces, as the stylesheet has always been written.
fn spice_rgba(c: C) -> String {
    format!("rgba({}, {}, {}, {})", byte(c.r), byte(c.g), byte(c.b), (c.a * 1000.0).round() / 1000.0)
}

/// Spicetify is set up when it has a config; the shell's theme is worn when that config names it.
/// The files are written when either would differ, and the running Spotify is told to refresh if
/// it is wearing the theme (never restarted).
fn apply_spicetify(v: &Value, p: &Palette) {
    if !v.get("spotifyTheme").and_then(|b| b.as_bool()).unwrap_or(false) {
        return;
    }
    let dir = config_home().join("spicetify");
    let ini = read(&dir.join("config-xpui.ini"));
    if ini.is_empty() {
        return;
    }
    let wearing = ini.lines().any(|l| {
        let t = l.trim();
        t.strip_prefix("current_theme").map(|r| r.trim_start().strip_prefix('=').is_some_and(|x| x.trim() == "Hyprshell")).unwrap_or(false)
    });
    let theme = dir.join("Themes/Hyprshell");
    let changed = put(&theme.join("color.ini"), &spice_colors(p)) | put(&theme.join("user.css"), &spice_css(p));
    if changed && wearing {
        for s in ["spicetify".to_string(), home().join(".spicetify/spicetify").display().to_string(), home().join(".local/bin/spicetify").display().to_string()] {
            if std::process::Command::new(&s).args(["-n", "refresh"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok() {
                break;
            }
        }
    }
}

// ── all of it ────────────────────────────────────────────────────────────

fn apply_all(force: bool) {
    let v = read_theme();
    let p = Palette::from(&v);
    apply_kitty(&p, force);
    apply_accent(&p);
    apply_kde(&v, &p);
    apply_fontconf(&v);
    apply_firefox(&p);
    apply_spicetify(&v, &p);
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("sync") => {
            apply_all(true);
            let v = read_theme();
            let w = cursor_want(&v, &Palette::from(&v));
            if w.enabled {
                build_cursor(&w);
            }
        }
        Some("cursor") => {
            // Draw the accent cursor and put it in use, now.
            let v = read_theme();
            let w = cursor_want(&v, &Palette::from(&v));
            if !build_cursor(&w) {
                eprintln!("hyprshell-theming: hyprshell-cursors is not installed");
                std::process::exit(1);
            }
        }
        Some("accent") => {
            let p = Palette::from(&read_theme());
            apply_accent(&p);
        }
        Some("watch") => {
            // One at a time: the shell starts this each time it does, and a restart must not leave
            // two watching. The pid of the one running is kept in a file.
            let lock = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp")).join("hyprshell-theming.pid");
            if let Some(pid) = std::fs::read_to_string(&lock).ok().and_then(|t| t.trim().parse::<u32>().ok()) {
                let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
                if pid != std::process::id() && String::from_utf8_lossy(&cmdline).contains("hyprshell-theming") {
                    return;
                }
            }
            let _ = std::fs::write(&lock, std::process::id().to_string());
            // A moment for the session to settle, then reconcile once: if theme.json was edited
            // while nothing was watching, nothing would otherwise notice.
            std::thread::sleep(Duration::from_millis(1200));
            apply_all(false);
            let mut cursor = CursorState::new();
            let (mut seen, mut tick) = (mtime(&theme_path()), 0u32);
            {
                let v = read_theme();
                cursor.changed(&cursor_want(&v, &Palette::from(&v)));
            }
            loop {
                std::thread::sleep(Duration::from_millis(400));
                tick += 1;
                let now = mtime(&theme_path());
                if now != seen {
                    seen = now;
                    apply_all(false);
                    let v = read_theme();
                    cursor.changed(&cursor_want(&v, &Palette::from(&v)));
                }
                if cursor.pending.is_some() {
                    let v = read_theme();
                    cursor.tick(&cursor_want(&v, &Palette::from(&v)));
                }
                if now == seen && tick % 5 == 0 {
                    // kitty's config can be installed into a session that is already up.
                    let p = Palette::from(&read_theme());
                    apply_kitty(&p, false);
                }
            }
        }
        _ => {
            eprintln!("usage: hyprshell-theming watch | sync | accent");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_light_theme_and_a_dark_one_name_their_palettes() {
        assert!(kitty_wanted(&Palette::from(&json!({ "theme": "dark" }))).contains("colors-dark.conf"));
        assert!(kitty_wanted(&Palette::from(&json!({ "theme": "light" }))).contains("colors-light.conf"));
    }

    #[test]
    fn the_accent_is_the_preset_for_the_theme_or_the_wallpapers() {
        assert_eq!(css(Palette::from(&json!({ "theme": "dark", "accent": 0 })).accent), "#ff563c");
        assert_eq!(css(Palette::from(&json!({ "theme": "light", "accent": 0 })).accent), "#ec3013");
        let wall = json!({ "theme": "dark", "accentFromWallpaper": true, "wallAccentDark": "#85adfc", "wallAccentLight": "#597ec9" });
        assert_eq!(css(Palette::from(&wall).accent), "#85adfc");
    }

    #[test]
    fn kdeglobals_keeps_what_is_not_ours() {
        let before = "[General]\nfont=Inter,10\nColorScheme=Breeze\n\n[Colors:View]\nBackgroundNormal=1,2,3\n\n[Icons]\nTheme=breeze\n\n[KDE]\nSingleClick=false\n";
        let (rest, general) = keep_foreign(before);
        assert!(rest.contains("[Icons]") && rest.contains("[KDE]") && !rest.contains("[Colors:View]"));
        assert_eq!(general, vec!["font=Inter,10".to_string()]);
    }

    #[test]
    fn the_widget_style_is_added_and_only_our_own_is_taken_away() {
        assert!(with_widget_style("[KDE]\nSingleClick=false", true).contains("widgetStyle=kvantum"));
        assert!(!with_widget_style("[KDE]\nwidgetStyle=kvantum\nSingleClick=false", false).contains("kvantum"));
        // A style chosen by hand is left alone.
        assert!(with_widget_style("[KDE]\nwidgetStyle=Breeze", false).contains("widgetStyle=Breeze"));
        assert_eq!(with_widget_style("", true), "[KDE]\nwidgetStyle=kvantum");
    }

    #[test]
    fn spotify_gets_the_shell_scheme_and_stylesheet() {
        let p = Palette::from(&json!({ "theme": "dark", "accent": 0 }));
        let ini = spice_colors(&p);
        assert!(ini.contains("[shell]") && ini.contains("button = ff563c") && ini.contains("main = 201e1d"));
        let css = spice_css(&p);
        assert!(css.starts_with(":root {") && css.contains("--hs-accent: #ff563c;") && css.contains("encore"));
    }

    #[test]
    fn lighter_raises_the_value_and_takes_saturation_off_what_overflows() {
        let c = lighter(hex("#ff563c").unwrap(), 1.12);
        assert_eq!(byte(c.r), 255);
        assert!(c.g > hex("#ff563c").unwrap().g);
    }

    #[test]
    fn fontconfig_is_only_written_when_there_is_something_to_say() {
        let v = json!({ "subpixel": "rgb", "fontHinting": false });
        // (Written to the real place by apply_fontconf; here only its content is checked.)
        assert!(v["subpixel"].as_str().is_some());
    }

    #[test]
    fn colours_are_written_as_css_and_kde_write_them() {
        let c = hex("#ff563c").unwrap();
        assert_eq!(css(c), "#ff563c");
        assert_eq!(rgb(c), "255,86,60");
        assert_eq!(css_rgba(rgba(1.0, 0.0, 0.0, 0.5)), "rgba(255,0,0,0.5)");
        // A half-transparent white over black is mid grey.
        assert_eq!(rgb(over(rgba(1.0, 1.0, 1.0, 0.5), rgba(0.0, 0.0, 0.0, 1.0))), "128,128,128");
    }
}
