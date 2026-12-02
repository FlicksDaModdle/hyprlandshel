//! Pages' notifications on the desktop: org.freedesktop.Notifications, which the shell shows. A click
//! brings the page's tab forward and tells the page; putting one away tells the page too.

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use std::collections::HashMap;
use zbus::zvariant::Value;

const DEST: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// What the desktop said about one of ours (by the desktop's own id).
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    Clicked(u32),
    /// Put away by the person (or timed out, or closed by us).
    Closed(u32),
}

pub struct Desktop {
    conn: Option<zbus::blocking::Connection>,
}

impl Desktop {
    /// The session bus, and the desktop's answers as they come.
    pub fn start() -> (Desktop, UnboundedReceiver<Said>) {
        let (tx, rx) = unbounded();
        // HYPRSHELL_NOTIFY_BUS: another bus (tests keep their notifications off the desktop's).
        let conn = match std::env::var("HYPRSHELL_NOTIFY_BUS") {
            Ok(addr) if !addr.is_empty() => zbus::blocking::connection::Builder::address(addr.as_str()).and_then(|b| b.build()).ok(),
            _ => zbus::blocking::Connection::session().ok(),
        };
        if let Some(c) = &conn {
            listen(c.clone(), tx);
        }
        (Desktop { conn }, rx)
    }

    /// Shown (or the one `replaces` replaced): the desktop's id for it, 0 if there is no desktop.
    pub fn show(&self, replaces: u32, summary: &str, body: &str) -> u32 {
        let Some(c) = &self.conn else { return 0 };
        let mut hints: HashMap<&str, Value> = HashMap::new();
        hints.insert("desktop-entry", Value::from("hyprshell-browser-wpe"));
        hints.insert("category", Value::from("im.received"));
        let actions = vec!["default", "Open"];
        let r = c.call_method(Some(DEST), PATH, Some(DEST), "Notify", &("Hyprshell Browser", replaces, "hyprshell-browser", summary, body, actions, hints, -1i32));
        r.ok().and_then(|m| m.body().deserialize::<u32>().ok()).unwrap_or(0)
    }

    pub fn close(&self, id: u32) {
        if let Some(c) = &self.conn {
            let _ = c.call_method(Some(DEST), PATH, Some(DEST), "CloseNotification", &(id,));
        }
    }
}

fn listen(conn: zbus::blocking::Connection, tx: UnboundedSender<Said>) {
    std::thread::spawn(move || {
        let Ok(rule) = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(DEST).map(|b| b.path(PATH)).and_then(|b| b).map(|b| b.build()) else { return };
        let Ok(iter) = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(64)) else { return };
        for m in iter.flatten() {
            let member = m.header().member().map(|s| s.to_string()).unwrap_or_default();
            let said = match member.as_str() {
                "ActionInvoked" => m.body().deserialize::<(u32, String)>().ok().map(|(id, _)| Said::Clicked(id)),
                "NotificationClosed" => m.body().deserialize::<(u32, u32)>().ok().map(|(id, _)| Said::Closed(id)),
                _ => None,
            };
            if let Some(s) = said {
                if tx.unbounded_send(s).is_err() {
                    return;
                }
            }
        }
    });
}

/// The words: the page's title, then its site above what it says (as other browsers show it).
pub fn words(title: &str, body: &str, host: &str) -> (String, String) {
    let summary = if title.trim().is_empty() { host.to_string() } else { title.trim().to_string() };
    let body = match (host.is_empty(), body.trim().is_empty()) {
        (true, _) => body.trim().to_string(),
        (false, true) => host.to_string(),
        (false, false) => format!("{host}\n{}", body.trim()),
    };
    (summary, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_name_the_site() {
        assert_eq!(words("New message", "Hi there", "chat.example"), ("New message".into(), "chat.example\nHi there".into()));
        assert_eq!(words("", "", "chat.example"), ("chat.example".into(), "chat.example".into()));
        assert_eq!(words("T", " b ", ""), ("T".into(), "b".into()));
    }
}
