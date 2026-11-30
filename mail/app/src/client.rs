//! The line to hyprshell-maild: JSON a line at a time over its Unix socket.
//! `call` sends a command and gives back what the answer will be; whatever the
//! service announces on its own arrives as an event.

use futures::channel::{mpsc, oneshot};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

pub type Answer = Result<Value, String>;

pub struct Client {
    writer: Mutex<UnixStream>,
    next: Mutex<u64>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Answer>>>>,
}

pub fn socket_path() -> String {
    if let Ok(p) = std::env::var("HYPRSHELL_MAIL_SOCKET") {
        if !p.is_empty() {
            return p;
        }
    }
    format!("{}/hyprshell-mail.sock", std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into()))
}

/// Connects, starting the service first if nothing answers. The events come
/// out of the second half.
pub fn connect() -> Option<(Client, mpsc::UnboundedReceiver<(String, Value)>)> {
    let path = socket_path();
    let mut stream = UnixStream::connect(&path).ok();
    if stream.is_none() {
        // Not running: start it (it carries on after the window closes).
        let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("hyprshell-maild"))).filter(|p| p.is_file());
        let mut cmd = std::process::Command::new(exe.unwrap_or_else(|| "hyprshell-maild".into()));
        if std::env::var_os("HYPRSHELL_MAIL_SOCKET").is_some() {
            cmd.arg("--socket").arg(&path);
        }
        let _ = cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            stream = UnixStream::connect(&path).ok();
            if stream.is_some() {
                break;
            }
        }
    }
    let stream = stream?;
    let reader = BufReader::new(stream.try_clone().ok()?);
    let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Answer>>>> = Arc::new(Mutex::new(HashMap::new()));
    let (tx, rx) = mpsc::unbounded();
    let p2 = pending.clone();
    std::thread::spawn(move || {
        for line in reader.lines() {
            let Ok(line) = line else { break };
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if let Some(rid) = v.get("rid").and_then(|r| r.as_u64()) {
                if let Some(s) = p2.lock().unwrap().remove(&rid) {
                    let _ = s.send(if v["ok"] == true { Ok(v["result"].clone()) } else { Err(v["error"].as_str().unwrap_or("Something went wrong").to_string()) });
                }
            } else if let Some(name) = v.get("event").and_then(|e| e.as_str()) {
                let _ = tx.unbounded_send((name.to_string(), v));
            }
        }
        // The service went away: anything waiting is told so.
        for (_, s) in p2.lock().unwrap().drain() {
            let _ = s.send(Err("The mail service stopped".into()));
        }
    });
    Some((Client { writer: Mutex::new(stream), next: Mutex::new(1), pending }, rx))
}

impl Client {
    pub fn call(&self, cmd: &str, args: Value) -> oneshot::Receiver<Answer> {
        let (tx, rx) = oneshot::channel();
        let rid = {
            let mut n = self.next.lock().unwrap();
            let r = *n;
            *n += 1;
            r
        };
        let mut req = json!({ "rid": rid, "cmd": cmd });
        if let (Some(o), Some(a)) = (req.as_object_mut(), args.as_object()) {
            for (k, v) in a {
                o.insert(k.clone(), v.clone());
            }
        }
        self.pending.lock().unwrap().insert(rid, tx);
        let line = format!("{req}\n");
        if self.writer.lock().unwrap().write_all(line.as_bytes()).is_err() {
            if let Some(s) = self.pending.lock().unwrap().remove(&rid) {
                let _ = s.send(Err("The mail service stopped".into()));
            }
        }
        rx
    }
}
