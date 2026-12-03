//! One browser, however many times it is started: links from other apps (the default browser's
//! `hyprshell-browser-wpe %u`, `xdg-open`, a click in Mail) open as tabs in the window already running.
//!
//! The first browser listens on a socket in the runtime directory. A later one finds it there, hands
//! over what it was asked to open (one JSON line: `{"urls": [...], "private": bool}`), waits for the
//! answer and exits.

use futures::channel::mpsc::{unbounded, UnboundedReceiver};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    /// Addresses as given: web addresses, file:// ones, or plain paths turned into file:// ones.
    pub urls: Vec<String>,
    pub private: bool,
    /// In a window of its own.
    pub new_window: bool,
    /// The quick search over everything (or put away when it is there), not a window.
    pub quick: bool,
}

impl Ask {
    /// The command line, without the program's own name.
    pub fn from_args(args: &[String], cwd: &Path) -> Ask {
        let mut ask = Ask::default();
        for a in args {
            match a.as_str() {
                "--private-window" | "--private" | "--incognito" => ask.private = true,
                "--new-window" => ask.new_window = true,
                "--quick-search" => ask.quick = true,
                "--new-tab" | "--" | "" => {}
                s if s.starts_with('-') => {}
                s => ask.urls.push(to_url(s, cwd)),
            }
        }
        ask
    }
    fn to_json(&self) -> Value {
        json!({ "urls": self.urls, "private": self.private, "newWindow": self.new_window, "quick": self.quick })
    }
    fn from_json(v: &Value) -> Ask {
        Ask {
            urls: v["urls"].as_array().map(|a| a.iter().filter_map(|u| u.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            private: v["private"] == true,
            new_window: v["newWindow"] == true,
            quick: v["quick"] == true,
        }
    }
}

/// A file on this machine is opened by its file:// address; anything else is passed on as it is (the
/// address field's rules then make it a web address or a search).
fn to_url(s: &str, cwd: &Path) -> String {
    if s.contains("://") || s.starts_with("about:") || s.starts_with("data:") || s.starts_with("mailto:") {
        return s.to_string();
    }
    let p = if Path::new(s).is_absolute() { PathBuf::from(s) } else { cwd.join(s) };
    if p.exists() {
        let p = p.canonicalize().unwrap_or(p);
        return format!("file://{}", encode_path(&p.to_string_lossy()));
    }
    s.to_string()
}

fn encode_path(p: &str) -> String {
    let mut out = String::new();
    for b in p.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    dir.join("hyprshell-browser-wpe.sock")
}

/// Another browser is running: it is handed the ask (true), and this one should go.
pub fn hand_over(ask: &Ask) -> bool {
    let Ok(mut s) = UnixStream::connect(socket_path()) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    if writeln!(s, "{}", ask.to_json()).is_err() {
        return false;
    }
    let mut line = String::new();
    BufReader::new(&s).read_line(&mut line).is_ok() && line.trim() == "ok"
}

/// The first browser: what later ones hand over, as they come.
pub fn listen() -> UnboundedReceiver<Ask> {
    let (tx, rx) = unbounded();
    let path = socket_path();
    // A socket left by a browser that crashed answers nobody: taken over.
    if UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(listener) = UnixListener::bind(&path) else { return rx };
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let mut line = String::new();
            let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
            if BufReader::new(&conn).read_line(&mut line).is_err() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if tx.unbounded_send(Ask::from_json(&v)).is_err() {
                return;
            }
            let _ = (&conn).write_all(b"ok\n");
        }
    });
    rx
}

/// The window brought forward (Hyprland's own dispatcher: a link from elsewhere is a reason to).
pub fn raise() {
    let _ = std::process::Command::new("hyprctl")
        .args(["dispatch", "focuswindow", "class:^(hyprshell-browser-wpe)$"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_other_apps_send() {
        let dir = std::env::temp_dir();
        let f = dir.join("hs remote test.html");
        std::fs::write(&f, "x").unwrap();
        let args: Vec<String> = ["--new-window", "https://example.com/a?b=c", "hs remote test.html", "--private-window", "example.org", "--inspect"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let a = Ask::from_args(&args, &dir);
        assert!(a.private);
        assert_eq!(a.urls[0], "https://example.com/a?b=c");
        assert!(a.urls[1].starts_with("file:///") && a.urls[1].ends_with("hs%20remote%20test.html"), "{}", a.urls[1]);
        assert_eq!(a.urls[2], "example.org");
        assert_eq!(a.urls.len(), 3);
        assert_eq!(Ask::from_json(&a.to_json()), a);
        let _ = std::fs::remove_file(f);
    }
}
