//! Hyprland, straight from its sockets: no `hyprctl` started per question.
//!
//! `.socket.sock` answers one request per connection ("j/workspaces" gives
//! JSON); `.socket2.sock` is a stream of events, one "name>>data" per line,
//! read on a thread of its own that wakes the main loop through a pipe.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

fn dir() -> Option<PathBuf> {
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let run = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| "/tmp".into());
    Some(run.join("hypr").join(sig))
}

/// One request: "j/workspaces", "j/activeworkspace", "j/activewindow",
/// "dispatch workspace 3". None outside Hyprland.
pub fn ask(request: &str) -> Option<String> {
    // Tests: the windows a test wrote down, there being no Hyprland to ask.
    #[cfg(feature = "test-hooks")]
    if request == "j/clients" {
        if let Some(text) = std::env::var_os("HYPRSHELL_TEST_CLIENTS").and_then(|p| std::fs::read_to_string(p).ok()) {
            return Some(text);
        }
    }
    let mut s = UnixStream::connect(dir()?.join(".socket.sock")).ok()?;
    s.write_all(request.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}

pub fn json(request: &str) -> Value {
    ask(request).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// Each event line goes to `tx`, and a byte to `wake` so the loop polling
/// the Wayland connection notices.
pub fn listen(tx: Sender<String>, mut wake: UnixStream) {
    let Some(path) = dir().map(|d| d.join(".socket2.sock")) else { return };
    std::thread::spawn(move || loop {
        if let Ok(s) = UnixStream::connect(&path) {
            for line in BufReader::new(s).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
                let _ = wake.write_all(b"!");
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    });
}

/// Runs a dispatcher. Hyprland with a Lua config (0.55 on) takes it as Lua,
/// `hl.dsp.focus({ workspace = 3 })`, and answers anything else with an
/// error; an older one takes the hyprlang words, `workspace 3`. The Lua is
/// tried first and the old words only if it was refused.
pub fn dispatch(lua: &str, legacy: &str) {
    let ok = |r: Option<String>| r.is_some_and(|t| t.trim() == "ok");
    if !ok(ask(&format!("dispatch {lua}"))) && !legacy.is_empty() {
        ask(&format!("dispatch {legacy}"));
    }
}

/// Where the pointer is, in the layout's coordinates.
pub fn cursor_pos() -> Option<(f64, f64)> {
    let t = ask("cursorpos")?;
    let (x, y) = t.trim().split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// A Lua string literal.
pub fn lua_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Runs Lua against the live config (`hyprctl eval`): changes last until the next reload.
pub fn eval_lua(code: &str) {
    let _ = std::process::Command::new("hyprctl").args(["eval", code]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}

/// A laptop's own panel: eDP, LVDS or DSI.
fn builtin(name: &str) -> bool {
    name.starts_with("eDP") || name.starts_with("LVDS") || name.starts_with("DSI")
}

/// A docked laptop: with the lid shut and another screen on, the built-in one is turned off
/// (its windows and workspaces go to the other, which Hyprland does itself); with the lid
/// open, or no other screen left, it comes back. Never turns off the only screen.
/// Returns whether it changed anything, so the shell's saved display settings can be put back.
pub fn lid_policy(closed: bool, enabled: bool) -> bool {
    let mons = json("j/monitors all");
    let Some(list) = mons.as_array() else { return false };
    let name = |m: &Value| m["name"].as_str().unwrap_or("").to_string();
    let on = |m: &Value| m["disabled"] != true;
    let others_on = list.iter().filter(|m| !builtin(&name(m)) && on(m)).count();
    let want_off = closed && enabled && others_on > 0;
    let mut changed = false;
    for m in list.iter().filter(|m| builtin(&name(m))) {
        let n = name(m);
        if want_off && on(m) {
            eval_lua(&format!("hl.monitor({{ output = {}, disabled = true }})", lua_str(&n)));
            changed = true;
        } else if !want_off && !on(m) {
            eval_lua(&format!("hl.monitor({{ output = {}, disabled = false, mode = \"preferred\", position = \"auto\", scale = \"auto\" }})", lua_str(&n)));
            changed = true;
        }
    }
    changed
}
