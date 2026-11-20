//! Desktop styles: Windows 11 and macOS, each a set of ordinary settings applied together.
//!
//! Nothing here is a mode of its own. A style sets window behaviour, the dock or taskbar, the top
//! bar's layout, where a window's buttons are, the shortcuts, and a few feel settings; every one
//! of them is still a setting you can change afterwards on its own page. Before a style changes
//! anything, what was there is kept (`styleSaved`), and choosing Default puts it back.

use crate::hypr;
use crate::prefs::Prefs;
use crate::rows::Ctx;
use serde_json::{json, Map, Value};

pub const STYLES: &[(&str, &str, &str)] = &[
    ("default", "Default", "Tiling windows, the floating dock and the top bar, as the shell ships"),
    (
        "windows",
        "Windows 11",
        "A taskbar along the bottom with the Start button, floating windows that snap to the edges, Windows shortcuts (Win+A quick settings, Win+I settings, Alt+F4)",
    ),
    (
        "macos",
        "macOS",
        "A menu bar with the app's menus, a dock with magnifying icons, windows with their buttons at the top left, and Command shortcuts: Super+C copies, Super+Q quits, Super+Space searches",
    ),
];

pub fn current(p: &Prefs) -> String {
    let s = p.s("desktopStyle");
    if STYLES.iter().any(|x| x.0 == s) {
        s
    } else {
        "default".into()
    }
}

/// What a style sets: theme.json keys and their values, and the shortcuts it gives.
fn bundle(id: &str) -> (Vec<(&'static str, Value)>, Vec<(&'static str, &'static str)>) {
    match id {
        "windows" => (
            vec![
                ("windowMode", json!("windows")),
                ("dockStyle", json!("taskbar")),
                ("taskbarAlign", json!("center")),
                ("windowButtons", json!("right")),
                ("dockMagnify", json!(false)),
                ("motionStyle", json!("smooth")),
                ("hyprRounding", json!(8)),
                ("hyprShadow", json!(true)),
                ("barLeft", Value::Null),
                ("barRight", Value::Null),
                ("barHidden", Value::Null),
            ],
            vec![
                ("control", "SUPER + A"),
                ("settings", "SUPER + I"),
                ("clipboard", "SUPER + V"),
                ("float", "SUPER + SHIFT + F"),
                ("close", "ALT + F4"),
            ],
        ),
        "macos" => (
            vec![
                ("windowMode", json!("macos")),
                ("dockStyle", json!("dock")),
                ("dockPosition", json!("Bottom")),
                ("dockHide", json!(false)),
                ("dockGap", json!(8)),
                ("dockSize", json!(52)),
                ("dockIcon", json!(72)),
                ("dockLabels", json!(false)),
                ("dockPreviews", json!(false)),
                ("dockMagnify", json!(true)),
                ("windowButtons", json!("left")),
                ("minimizeAnim", json!("shrink")),
                ("hyprRounding", json!(12)),
                ("hyprShadow", json!(true)),
                ("barHeight", json!(28)),
                ("barLeft", json!(["app", "appmenus", "window"])),
                ("barRight", json!(["tray", "privacy", "timers", "status", "clock", "notifications"])),
                ("barHidden", json!(["workspaces", "updates", "mail", "drives", "power"])),
                ("altTabMod", json!("SUPER")),
                ("altTabGroup", json!(true)),
                ("padNaturalScroll", json!(true)),
            ],
            vec![
                // Command is Super. Command+C, V, W and the rest go to the app (hyprland.lua), so
                // the shell's own shortcuts sit on Ctrl+Command, or on the keys a Mac uses.
                // Launchpad's key; Spotlight is Command+Space, bound in hyprland.lua's macOS block.
                ("launcher", "F4"),
                ("spotlight", "SUPER + space"),
                ("overview", "CTRL + Up"),
                ("control", "SUPER + CTRL + C"),
                ("notes", "SUPER + CTRL + N"),
                ("dnd", "SUPER + CTRL + D"),
                ("theme", "SUPER + CTRL + SHIFT + T"),
                ("reload", "SUPER + CTRL + R"),
                ("lock", "SUPER + CTRL + Q"),
                ("showdesktop", "F11"),
                ("clipboard", "SUPER + CTRL + V"),
                ("capture", "SUPER + SHIFT + 5"),
                ("screenshot", "SUPER + SHIFT + 4"),
                ("shotscreen", "SUPER + SHIFT + 3"),
                ("terminal", "SUPER + CTRL + Return"),
                ("files", "SUPER + CTRL + E"),
                ("browser", "SUPER + CTRL + B"),
                ("close", "SUPER + CTRL + W"),
                ("float", "SUPER + CTRL + G"),
                ("fullscreen", "SUPER + CTRL + F"),
                ("quit", "SUPER + Q"),
                ("minimise", "SUPER + M"),
                ("hide", "SUPER + H"),
                ("cycleapp", "SUPER + grave"),
            ],
        ),
        _ => (vec![], vec![]),
    }
}

/// Every key any style touches, so one can be put back whatever the next one is.
fn touched() -> Vec<&'static str> {
    let mut k: Vec<&'static str> = Vec::new();
    for id in ["windows", "macos"] {
        for (key, _) in bundle(id).0 {
            if !k.contains(&key) {
                k.push(key);
            }
        }
    }
    k
}

fn saved(p: &Prefs) -> Option<Map<String, Value>> {
    serde_json::from_str::<Value>(&p.s("styleSaved")).ok().and_then(|v| v.as_object().cloned())
}

/// Puts back what was there before a style changed it.
fn restore(c: &mut Ctx) {
    let Some(s) = saved(&c.p) else { return };
    for (k, v) in s {
        if k == "keybinds" {
            c.set("keybinds", v);
        } else {
            c.set(&k, v);
        }
    }
    c.set("styleSaved", json!(""));
}

/// Applies a style, and everything that has to hear about it.
pub fn apply(c: &mut Ctx, id: &str) {
    if current(&c.p) == id {
        return;
    }
    // Back to what the user had, whichever style is on now.
    restore(c);
    if id != "default" {
        let (keys, binds) = bundle(id);
        // Kept before anything changes.
        let mut keep = Map::new();
        for k in touched() {
            keep.insert(k.into(), c.p.v[k].clone());
        }
        keep.insert("keybinds".into(), c.p.v["keybinds"].clone());
        c.set("styleSaved", json!(serde_json::to_string(&Value::Object(keep)).unwrap_or_default()));
        for (k, v) in keys {
            c.set(k, v);
        }
        // The shortcuts: its own on top of what was there, so one the user set for something
        // the style doesn't touch stays.
        let mut o = hypr::overrides(&c.p);
        for (k, a) in binds {
            o.insert(k.into(), json!(a));
        }
        c.set("keybinds", json!(serde_json::to_string(&Value::Object(o)).unwrap_or_default()));
    }
    c.set("desktopStyle", json!(id));
    applied(&c.p);
}

/// Everything outside theme.json that a style or a window-behaviour change reaches: Hyprland's
/// window mode and shortcuts, GTK apps' window buttons.
pub fn applied(p: &Prefs) {
    write_window_mode(p);
    apply_window_buttons(p);
    hypr::write_binds(p);
    // The mode is read when the config loads.
    hypr::reload();
    hypr::apply_all(p);
}

fn state_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()).map(std::path::PathBuf::from).unwrap_or_else(|| hyprshell_kit::home().join(".local/state")).join("hyprshell")
}

/// `window-mode`, which hyprland.lua reads: tiling, windows or macos.
pub fn write_window_mode(p: &Prefs) {
    let mode = match p.s("windowMode").as_str() {
        "windows" => "windows",
        "macos" => "macos",
        _ => "tiling",
    };
    let dir = state_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = hyprshell_kit::write_atomic(&dir.join("window-mode"), format!("{mode}\n").as_bytes());
}

/// Which side a window's buttons are on, for apps that draw their own title bar by GTK's
/// setting (GTK 3 and 4 apps, Firefox): ours read `windowButtons` themselves.
pub fn apply_window_buttons(p: &Prefs) {
    let layout = if p.s("windowButtons") == "left" { "close,minimize,maximize:" } else { "appmenu:minimize,maximize,close" };
    let cfg = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(std::path::PathBuf::from).unwrap_or_else(|| hyprshell_kit::home().join(".config"));
    for dir in ["gtk-3.0", "gtk-4.0"] {
        let path = cfg.join(dir).join("settings.ini");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let line = format!("gtk-decoration-layout={layout}");
        let mut out: Vec<String> = Vec::new();
        let (mut replaced, mut in_settings) = (false, false);
        for l in text.lines() {
            let t = l.trim();
            if t.starts_with('[') {
                if in_settings && !replaced {
                    out.push(line.clone());
                    replaced = true;
                }
                in_settings = t == "[Settings]";
            }
            if in_settings && t.starts_with("gtk-decoration-layout") {
                if !replaced {
                    out.push(line.clone());
                    replaced = true;
                }
                continue;
            }
            out.push(l.to_string());
        }
        if !replaced {
            if !text.contains("[Settings]") {
                out.push("[Settings]".into());
            }
            out.push(line.clone());
        }
        let body = out.join("\n") + "\n";
        if body != text {
            let _ = std::fs::create_dir_all(cfg.join(dir));
            let _ = hyprshell_kit::write_atomic(&path, body.as_bytes());
        }
    }
    // GNOME-style apps and portals read it from dconf.
    let _ = std::process::Command::new("gsettings")
        .args(["set", "org.gnome.desktop.wm.preferences", "button-layout", layout])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_only_touches_keys_that_are_listed_to_be_put_back() {
        for id in ["windows", "macos"] {
            for (k, _) in bundle(id).0 {
                assert!(touched().contains(&k), "{k} would not be restored");
            }
        }
    }

    #[test]
    fn the_command_shortcuts_dont_collide_with_each_other() {
        let (_, binds) = bundle("macos");
        let mut seen = std::collections::HashSet::new();
        for (k, a) in binds {
            assert!(seen.insert(a), "{k} reuses {a}");
        }
    }

    /// The keys hyprland.lua gives to Command in macOS mode (it takes them from anything else).
    fn command_keys() -> Vec<String> {
        let mut v: Vec<String> = "a c v x z s f n t o p w r b i u k l g y d e j".split(' ').map(|k| format!("SUPER + {k}")).collect();
        v.extend("z t n w p r b k g l".split(' ').map(|k| format!("SUPER + SHIFT + {k}")));
        v.extend((1..=9).map(|i| format!("SUPER + {i}")));
        v.extend(["bracketleft", "bracketright", "left", "right", "up", "down", "BackSpace"].iter().map(|k| format!("SUPER + {k}")));
        v
    }

    #[test]
    fn the_macos_shortcuts_leave_the_command_keys_to_the_apps() {
        for (k, a) in bundle("macos").1 {
            assert!(!command_keys().iter().any(|c| c.eq_ignore_ascii_case(a)), "{k} on {a} would be taken by Command+key");
        }
    }

    #[test]
    fn the_generated_binds_let_go_of_replaced_keys_before_binding_any() {
        let mut o = Map::new();
        for (k, a) in bundle("macos").1 {
            o.insert(k.into(), json!(a));
        }
        let p = Prefs { v: json!({ "keybinds": serde_json::to_string(&Value::Object(o)).unwrap() }) };
        let body = hypr::binds_body(&p);
        let lines: Vec<&str> = body.lines().collect();
        let last_unbind = lines.iter().rposition(|l| l.starts_with("pcall(hl.unbind"));
        let first_bind = lines.iter().position(|l| l.starts_with("hl.bind(") && l.contains("-- "));
        assert!(last_unbind.is_some() && first_bind.is_some());
        assert!(last_unbind < first_bind, "an unbind comes after a bind");
        // The control center moved off Super+C, and the launcher's tap is let go.
        assert!(body.contains("pcall(hl.unbind, \"SUPER + C\")"));
        assert!(body.contains("pcall(hl.unbind, \"SUPER + Super_L\")"));
        assert!(body.contains("hl.bind(\"SUPER + Q\""));
        // No key bound twice.
        let mut keys = std::collections::HashSet::new();
        for l in body.lines().filter(|l| l.starts_with("hl.bind(\"")) {
            let k = l.split('"').nth(1).unwrap().to_string();
            assert!(keys.insert(k.clone()), "{k} is bound twice");
        }
    }

    #[test]
    fn every_shortcut_a_style_sets_is_a_real_action() {
        for id in ["windows", "macos"] {
            for (k, _) in bundle(id).1 {
                assert!(hypr::ACTIONS.iter().any(|a| a.key == k), "no action {k}");
            }
        }
    }
}
