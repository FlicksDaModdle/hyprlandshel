//! Quick search's shortcut, bound in Hyprland. The bind lives in `~/.config/hypr/browser.lua`,
//! which this writes whole (the shell's hyprland.lua reads it before binds.lua, so a key set in the
//! shell's Keybinds wins), and is put in place at once through `hyprctl eval`.

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The flag a bind of ours runs with: how one is told from anyone else's.
const FLAG: &str = "--quick-search";

pub fn on_hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

fn file() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config/hypr/browser.lua")
}

/// This program, as Hyprland can start it (the binary, not a wrapper that may not be on its path).
pub fn command() -> String {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().trim_end_matches(" (deleted)").to_string()).unwrap_or_else(|_| "hyprshell-browser-wpe".into());
    format!("'{}' {FLAG}", exe.replace('\'', r"'\''"))
}

/// Whether the shell's hyprland.lua reads browser.lua (without it the bind lasts until a reload).
pub fn loader_present() -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    std::fs::read_to_string(PathBuf::from(home).join(".config/hypr/hyprland.lua")).is_ok_and(|s| s.contains("browser.lua"))
}

fn lua_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// "SUPER + SHIFT + K" as Hyprland lists it: the modifier mask and the key.
fn parse(combo: &str) -> (u64, String) {
    let mut mask = 0;
    let mut key = String::new();
    for part in combo.split('+').map(|p| p.trim().to_uppercase()) {
        match part.as_str() {
            "SHIFT" => mask |= 1,
            "CTRL" | "CONTROL" => mask |= 4,
            "ALT" => mask |= 8,
            "SUPER" | "WIN" | "LOGO" | "MOD4" => mask |= 64,
            "" => {}
            k => key = k.to_string(),
        }
    }
    (mask, key)
}

/// What else, if anything, has those keys in Hyprland now (`ours`, the keys quick search has now,
/// aside: Hyprland's Lua binds don't list their command, so ours can't be told by it).
pub fn taken_by(combo: &str, ours: Option<&str>) -> Option<String> {
    if !on_hyprland() {
        return None;
    }
    let (mask, key) = parse(combo);
    if ours.is_some_and(|o| parse(o) == (mask, key.clone())) {
        return None;
    }
    let out = Command::new("hyprctl").args(["binds", "-j"]).stderr(Stdio::null()).output().ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    v.as_array()?.iter().find_map(|b| {
        let same = b["modmask"].as_u64() == Some(mask) && b["key"].as_str().is_some_and(|k| k.to_uppercase() == key);
        let arg = b["arg"].as_str().unwrap_or("");
        (same && !arg.contains(FLAG)).then(|| {
            let readable = !arg.is_empty() && arg.parse::<f64>().is_err();
            let what = b["description"].as_str().filter(|d| !d.is_empty()).unwrap_or(if readable { arg } else { "another shortcut" });
            what.chars().take(60).collect()
        })
    })
}

fn eval(code: &str) -> bool {
    Command::new("hyprctl").args(["eval", code]).stderr(Stdio::null()).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "ok")
}

/// Write browser.lua and bind at once: `prev` (ours, if it was bound) goes, `key` comes when `on`.
pub fn apply(prev: Option<&str>, on: bool, key: &str) -> Result<(), String> {
    let mut lua = String::from(
        "-- Written by the browser (Settings → General → Quick search); changed there, not here.\n\
         -- The shell's hyprland.lua reads it before binds.lua.\n",
    );
    if on {
        lua += &format!("hl.bind({}, hl.dsp.exec_cmd({}))\n", lua_str(key), lua_str(&command()));
    }
    let p = file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(&p, lua).map_err(|e| format!("couldn't write {}: {e}", p.display()))?;
    if !on_hyprland() {
        return Ok(());
    }
    if let Some(prev) = prev {
        eval(&format!("pcall(hl.unbind, {})", lua_str(prev)));
    }
    if on && !eval(&format!("hl.bind({}, hl.dsp.exec_cmd({}))", lua_str(key), lua_str(&command()))) {
        return Err("Hyprland didn't take the shortcut".into());
    }
    Ok(())
}

/// A key press as Hyprland spells it ("SUPER + SHIFT + K"); None without Super, Ctrl or Alt (a
/// shortcut on a bare key would take that key from every app).
pub fn combo(k: &gpui::Keystroke) -> Option<String> {
    let m = &k.modifiers;
    if !(m.platform || m.control || m.alt) {
        return None;
    }
    let key = match k.key.as_str() {
        "space" => "SPACE".to_string(),
        "enter" => "RETURN".to_string(),
        "tab" => "TAB".to_string(),
        "backspace" => "BACKSPACE".to_string(),
        "escape" | "shift" | "control" | "alt" | "platform" | "super" | "" => return None,
        "," => "COMMA".to_string(),
        "." => "PERIOD".to_string(),
        "/" => "SLASH".to_string(),
        ";" => "SEMICOLON".to_string(),
        "-" => "MINUS".to_string(),
        "=" => "EQUAL".to_string(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k if k.starts_with('f') && k[1..].parse::<u8>().is_ok() => k.to_uppercase(),
        k => k.to_string(),
    };
    let mut parts = vec![];
    if m.platform {
        parts.push("SUPER");
    }
    if m.control {
        parts.push("CTRL");
    }
    if m.alt {
        parts.push("ALT");
    }
    if m.shift {
        parts.push("SHIFT");
    }
    Some(format!("{} + {key}", parts.join(" + ")))
}

/// "SUPER + K" as it reads in Settings: "Super + K".
pub fn pretty(combo: &str) -> String {
    combo
        .split('+')
        .map(|p| {
            let p = p.trim();
            match p {
                "SUPER" => "Super".to_string(),
                "CTRL" => "Ctrl".to_string(),
                "ALT" => "Alt".to_string(),
                "SHIFT" => "Shift".to_string(),
                "SPACE" => "Space".to_string(),
                "RETURN" => "Enter".to_string(),
                p => p.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_and_quotes() {
        assert_eq!(parse("SUPER + SHIFT + k"), (65, "K".into()));
        assert_eq!(parse("CTRL + ALT + SPACE"), (12, "SPACE".into()));
        assert_eq!(lua_str("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(pretty("SUPER + SHIFT + K"), "Super + Shift + K");
    }
}
