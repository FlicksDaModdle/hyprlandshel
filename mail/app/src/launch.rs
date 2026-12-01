//! How the window is started: `hyprshell-mail`, `--compose`, `--account=ID`, `mailto:…`; and a
//! second launch handing its arguments to the window that is already open.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

fn socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("HYPRSHELL_MAIL_UI_SOCKET") {
        return p.into();
    }
    let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(dir).join("hyprshell-mail-ui.sock")
}

/// If a window is already open, give it these arguments and say so.
pub fn forward(args: &[String]) -> bool {
    let Ok(mut s) = UnixStream::connect(socket_path()) else { return false };
    let line = args.join("\u{1f}") + "\n";
    s.write_all(line.as_bytes()).is_ok()
}

/// Listen for later launches; each sends its arguments down `tx`.
pub fn listen(tx: futures::channel::mpsc::UnboundedSender<Vec<String>>) {
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else { return };
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let mut line = String::new();
            if BufReader::new(conn).read_line(&mut line).is_ok() {
                let args: Vec<String> = line.trim_end_matches('\n').split('\u{1f}').filter(|a| !a.is_empty()).map(str::to_string).collect();
                let _ = tx.unbounded_send(args);
            }
        }
    });
}

/// What the arguments ask for: a new message (with whatever a mailto: link filled in),
/// on this account if one was named.
#[derive(Default, Debug)]
pub struct Launch {
    pub compose: Option<Value>,
    pub account: Option<String>,
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 + 1 && i + 2 <= b.len() - 1 + 0 {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// "mailto:a@x.test,b@y.test?cc=c@z.test&subject=Hi%20there&body=Text".
fn mailto(url: &str) -> Value {
    let rest = url.trim_start_matches("mailto:").trim_start_matches("MAILTO:");
    let (to, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut to = percent_decode(to);
    let (mut cc, mut bcc, mut subject, mut body) = (String::new(), String::new(), String::new(), String::new());
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else { continue };
        let v = percent_decode(v);
        match k.to_ascii_lowercase().as_str() {
            "to" => {
                if !to.is_empty() {
                    to.push(',');
                }
                to.push_str(&v)
            }
            "cc" => cc = v,
            "bcc" => bcc = v,
            "subject" => subject = v,
            "body" => body = v,
            _ => {}
        }
    }
    json!({ "to": to, "cc": cc, "bcc": bcc, "subject": subject, "text": body })
}

pub fn parse(args: &[String]) -> Launch {
    let mut l = Launch::default();
    for a in args {
        if a == "--compose" {
            l.compose.get_or_insert_with(|| json!({}));
        } else if let Some(id) = a.strip_prefix("--account=") {
            l.account = Some(id.to_string());
        } else if a.to_ascii_lowercase().starts_with("mailto:") {
            l.compose = Some(mailto(a));
        }
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mailto_fields() {
        let l = parse(&["mailto:a@x.test,b@y.test?cc=c@z.test&subject=Hi%20there&body=Line%201%0ALine%202".to_string()]);
        let c = l.compose.unwrap();
        assert_eq!(c["to"], "a@x.test,b@y.test");
        assert_eq!(c["cc"], "c@z.test");
        assert_eq!(c["subject"], "Hi there");
        assert_eq!(c["text"], "Line 1\nLine 2");
    }

    #[test]
    fn flags() {
        let l = parse(&["--compose".to_string(), "--account=a2".to_string()]);
        assert!(l.compose.is_some());
        assert_eq!(l.account.as_deref(), Some("a2"));
        assert!(parse(&[]).compose.is_none());
    }
}
