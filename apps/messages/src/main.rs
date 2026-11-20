//! Messages: the iPhone's iMessages and texts, in the shell's own window.
//!
//! The phone side — Bluetooth, the iPhone's message service, contacts — is
//! the BlueFerry backend (the `blueferry` package, a user service on the
//! session bus as io.weirdware.BlueFerry). This is only a window onto it:
//! it asks for the conversations, sends what you type, and looks again when
//! the backend says something changed.
//!
//!     hyprshell-messages --demo     the window with made-up conversations

slint::include_modules!();

use hyprshell_kit as kit;
use serde_json::Value;
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

const DEST: &str = "io.weirdware.BlueFerry";
const PATH: &str = "/io/weirdware/BlueFerry";
const MESSAGES: &str = "io.weirdware.BlueFerry.Messages1";

fn demo() -> bool {
    std::env::args().any(|a| a == "--demo")
}

// ── the backend ──────────────────────────────────────────────────────────

fn bus() -> Result<&'static zbus::blocking::Connection, String> {
    static C: OnceLock<zbus::blocking::Connection> = OnceLock::new();
    if let Some(c) = C.get() {
        return Ok(c);
    }
    let c = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    Ok(C.get_or_init(|| c))
}

fn proxy() -> Result<zbus::blocking::Proxy<'static>, String> {
    zbus::blocking::Proxy::new(bus()?, DEST, PATH, MESSAGES).map_err(|e| e.to_string())
}

/// What a failed call says, in words: the backend not being there is by far
/// the likeliest thing.
fn plain(e: zbus::Error) -> String {
    let t = e.to_string();
    if t.contains("ServiceUnknown") || t.contains("NameHasNoOwner") || t.contains("not provided") {
        "The BlueFerry service isn't running. Install the blueferry package, pair your iPhone with `blueferry pair-setup`, and start it with `systemctl --user enable --now blueferry`.".into()
    } else if let zbus::Error::MethodError(_, Some(msg), _) = &e {
        msg.clone()
    } else {
        t
    }
}

#[derive(Clone, Default)]
struct Thread {
    key: String,
    name: String,
    group: bool,
    unread: bool,
    starred: bool,
    reply_ready: bool,
    last: i64,
    snippet: String,
    messages: Vec<Message>,
}

#[derive(Clone, Default)]
struct Message {
    text: String,
    mine: bool,
    at: i64,
    sender: String,
}

/// Seconds since 1970 from "2026-11-19T21:01:15.110926+00:00".
fn epoch(s: &str) -> i64 {
    let b = s.as_bytes();
    let n = |a: usize, l: usize| s.get(a..a + l).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    if b.len() < 19 {
        return 0;
    }
    let (y, m, d, hh, mm, ss) = (n(0, 4), n(5, 2), n(8, 2), n(11, 2), n(14, 2), n(17, 2));
    // Days from civil (Howard Hinnant's algorithm).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut t = days * 86400 + hh * 3600 + mm * 60 + ss;
    // A zone offset after the seconds: +HH:MM or -HH:MM.
    if let Some(i) = s[19..].find(['+', '-']) {
        let z = &s[19 + i..];
        let sign = if z.starts_with('-') { -1 } else { 1 };
        let off = z.get(1..3).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0) * 3600 + z.get(4..6).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0) * 60;
        t -= sign * off;
    }
    t
}

fn parse(text: &str) -> Vec<Thread> {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let list = match &v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.get("threads").and_then(|t| t.as_array()).cloned().unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut out: Vec<Thread> = list
        .iter()
        .map(|t| {
            let s = |k: &str| t[k].as_str().unwrap_or("").to_string();
            let mut messages: Vec<Message> = t["messages"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|m| Message {
                            text: m["body"].as_str().unwrap_or("").to_string(),
                            mine: m["outgoing"].as_bool().unwrap_or(false),
                            at: epoch(m["timestamp"].as_str().unwrap_or("")),
                            sender: m["sender"].as_str().unwrap_or("").to_string(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            messages.sort_by_key(|m| m.at);
            let key = s("key");
            let name = {
                let n = s("name");
                if n.is_empty() { key.clone() } else { n }
            };
            let snippet = messages.last().map(|m| format!("{}{}", if m.mine { "You: " } else { "" }, m.text.replace('\n', " "))).unwrap_or_default();
            Thread {
                key,
                name,
                group: t["is_group"].as_bool().unwrap_or(false),
                unread: t["unread"].as_bool().unwrap_or(false),
                starred: t["starred"].as_bool().unwrap_or(false),
                reply_ready: t["reply_ready"].as_bool().unwrap_or(true),
                last: epoch(&s("last_ts")).max(messages.last().map(|m| m.at).unwrap_or(0)),
                snippet,
                messages,
            }
        })
        .collect();
    out.sort_by(|a, b| b.last.cmp(&a.last));
    out
}

fn fetch() -> Result<Vec<Thread>, String> {
    if demo() {
        return Ok(demo_threads());
    }
    let p = proxy()?;
    let healthy: bool = p.call("IsHealthy", &()).map_err(plain)?;
    if !healthy {
        return Err("BlueFerry is running but not healthy. Run `blueferry doctor` in a terminal to see what it needs.".into());
    }
    let text: String = p.call("ListThreads", &(200u32,)).map_err(plain)?;
    Ok(parse(&text))
}

fn send_to(key: &str, body: &str) -> Result<(), String> {
    if demo() {
        return Ok(());
    }
    let p = proxy()?;
    let _: String = p.call("SendToThread", &(key, body, false)).map_err(plain)?;
    Ok(())
}

fn send_new(to: &str, body: &str) -> Result<(), String> {
    if demo() {
        return Ok(());
    }
    let p = proxy()?;
    let _: String = p.call("Send", &(to, body)).map_err(plain)?;
    Ok(())
}

fn mark_read(key: &str) {
    if demo() {
        return;
    }
    let key = key.to_string();
    std::thread::spawn(move || {
        if let Ok(p) = proxy() {
            let _: Result<u32, _> = p.call("MarkThreadRead", &(key.as_str(),));
        }
    });
}

fn set_star(key: &str, on: bool) {
    if demo() {
        return;
    }
    let key = key.to_string();
    std::thread::spawn(move || {
        if let Ok(p) = proxy() {
            let _: Result<bool, _> = p.call("SetThreadStarred", &(key.as_str(), on));
        }
    });
}

/// Calls `wake` (on its own thread) whenever the backend says the history
/// changed, so a new message shows without waiting for the next look.
fn listen(wake: impl Fn() + Send + 'static) {
    if demo() {
        return;
    }
    std::thread::spawn(move || {
        let Ok(c) = bus() else { return };
        let Ok(rule) = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("io.weirdware.BlueFerry.Events1").and_then(|b| b.member("HistoryChanged")).map(|b| b.build()) else { return };
        let Ok(it) = zbus::blocking::MessageIterator::for_match_rule(rule, c, Some(8)) else { return };
        for _ in it {
            wake();
        }
    });
}

// ── what is on screen ────────────────────────────────────────────────────

fn tint(name: &str) -> slint::Color {
    let h = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) % 360;
    // HSV at a soft, even saturation.
    let (s, v) = (0.55f32, 0.85f32);
    let (c, hh) = (v * s, h as f32 / 60.0);
    let x = c * (1.0 - (hh % 2.0 - 1.0).abs());
    let (r, g, b) = match hh as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    slint::Color::from_rgb_u8(((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8)
}

fn initial(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "#".into())
}

/// "Friday, 14 Nov" over a message that begins a new day.
fn day_label(at: i64) -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (y, m, d, _, _, wd) = kit::local(at);
    let (ny, nm, nd, ..) = kit::local(kit::now());
    if (y, m, d) == (ny, nm, nd) {
        return "Today".into();
    }
    if (y, m, d) == { let (a, b, c, ..) = kit::local(kit::now() - 86400); (a, b, c) } {
        return "Yesterday".into();
    }
    let base = format!("{}, {d} {}", DAYS[wd as usize % 7], MONTHS[(m as usize + 11) % 12]);
    if y == ny { base } else { format!("{base} {y}") }
}

struct App {
    ui: slint::Weak<AppWindow>,
    threads: RefCell<Vec<Thread>>,
    rows: Rc<VecModel<ThreadRow>>,
    msgs: Rc<VecModel<Msg>>,
    /// Which thread's messages are in `msgs`, and how many: it is only
    /// rebuilt (and the view sent to the bottom) when that changes.
    shown: RefCell<(String, usize)>,
    bottom: std::cell::Cell<i32>,
}

impl App {
    fn ui(&self) -> AppWindow {
        self.ui.upgrade().expect("window")
    }

    fn visible(&self) -> Vec<Thread> {
        let q = self.ui().global::<Msgs>().get_search().to_lowercase();
        self.threads
            .borrow()
            .iter()
            .filter(|t| q.is_empty() || t.name.to_lowercase().contains(&q) || t.messages.iter().any(|m| m.text.to_lowercase().contains(&q)))
            .cloned()
            .collect()
    }

    fn paint(&self) {
        let ui = self.ui();
        let g = ui.global::<Msgs>();
        let rows: Vec<ThreadRow> = self
            .visible()
            .iter()
            .map(|t| ThreadRow {
                key: t.key.clone().into(),
                name: t.name.clone().into(),
                initial: initial(&t.name).into(),
                snippet: t.snippet.clone().into(),
                when: if t.last > 0 { kit::when(t.last) } else { String::new() }.into(),
                unread: t.unread,
                starred: t.starred,
                group: t.group,
                tint: tint(&t.name),
            })
            .collect();
        self.rows.set_vec(rows);

        let cur = g.get_current().to_string();
        let th = self.threads.borrow().iter().find(|t| t.key == cur).cloned();
        match th {
            Some(t) => {
                g.set_current_name(t.name.clone().into());
                g.set_current_group(t.group);
                g.set_current_starred(t.starred);
                g.set_reply_ready(t.reply_ready);
                let want = (t.key.clone(), t.messages.len());
                if *self.shown.borrow() != want {
                    let mut out = Vec::with_capacity(t.messages.len());
                    let mut prev: Option<&Message> = None;
                    for m in &t.messages {
                        let (y, mo, d, hh, mi, _) = kit::local(m.at);
                        let day = match prev {
                            Some(p) if { let (a, b, c, ..) = kit::local(p.at); (a, b, c) == (y, mo, d) } => String::new(),
                            _ => day_label(m.at),
                        };
                        let first = day != "" || prev.is_none_or(|p| p.mine != m.mine || p.sender != m.sender || m.at - p.at > 300);
                        out.push(Msg {
                            text: m.text.clone().into(),
                            mine: m.mine,
                            time: format!("{hh:02}:{mi:02}").into(),
                            day: day.into(),
                            first,
                            sender: m.sender.clone().into(),
                        });
                        prev = Some(m);
                    }
                    self.msgs.set_vec(out);
                    *self.shown.borrow_mut() = want;
                    self.bottom.set(self.bottom.get() + 1);
                    g.set_bottom_request(self.bottom.get());
                }
            }
            None => {
                if !cur.is_empty() {
                    g.set_current("".into());
                }
                self.msgs.set_vec(Vec::new());
                *self.shown.borrow_mut() = (String::new(), 0);
            }
        }
    }

    fn load(self: &Rc<Self>) {
        let app = self.clone();
        kit::spawn(fetch, move |r| {
            let ui = app.ui();
            let g = ui.global::<Msgs>();
            match r {
                Ok(t) => {
                    g.set_problem("".into());
                    *app.threads.borrow_mut() = t;
                    // What is open and has come in unread is read, as you are looking at it.
                    let cur = g.get_current().to_string();
                    let unread = app.threads.borrow().iter().any(|t| t.key == cur && t.unread);
                    if unread && ui.window().is_visible() {
                        mark_read(&cur);
                        for t in app.threads.borrow_mut().iter_mut().filter(|t| t.key == cur) {
                            t.unread = false;
                        }
                    }
                    app.paint();
                }
                Err(e) => {
                    g.set_problem_title("Messages can't reach your iPhone".into());
                    g.set_problem(e.into());
                }
            }
        });
    }
}

fn main() {
    // `--check`: ask the backend and say how many, nothing of what was said.
    if std::env::args().any(|a| a == "--check") {
        match fetch() {
            Ok(t) => {
                println!("ok: {} conversations, {} messages, {} unread", t.len(), t.iter().map(|t| t.messages.len()).sum::<usize>(), t.iter().filter(|t| t.unread).count());
                if let Some(t) = t.first() {
                    println!("newest: {} messages, last at epoch {} (now {})", t.messages.len(), t.last, kit::now());
                }
            }
            Err(e) => {
                println!("failed: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    kit::init("hyprshell-messages");
    let ui = AppWindow::new().expect("window");
    kit::setup!(ui, "hyprshell-messages");

    let rows = Rc::new(VecModel::<ThreadRow>::default());
    let msgs = Rc::new(VecModel::<Msg>::default());
    let g = ui.global::<Msgs>();
    g.set_threads(ModelRc::from(rows.clone()));
    g.set_messages(ModelRc::from(msgs.clone()));

    let app = Rc::new(App {
        ui: ui.as_weak(),
        threads: RefCell::new(Vec::new()),
        rows,
        msgs,
        shown: RefCell::new((String::new(), 0)),
        bottom: std::cell::Cell::new(0),
    });

    {
        let a = app.clone();
        g.on_pick(move |key| {
            let ui = a.ui();
            let g = ui.global::<Msgs>();
            g.set_composing(false);
            g.set_current(key.clone());
            g.set_status("".into());
            *a.shown.borrow_mut() = (String::new(), 0);
            let was = a.threads.borrow().iter().any(|t| t.key == key.as_str() && t.unread);
            if was {
                mark_read(key.as_str());
                for t in a.threads.borrow_mut().iter_mut().filter(|t| t.key == key.as_str()) {
                    t.unread = false;
                }
            }
            a.paint();
        });
    }
    {
        let a = app.clone();
        g.on_search_edited(move |_| a.paint());
    }
    {
        let a = app.clone();
        g.on_refresh(move || a.load());
    }
    {
        let a = app.clone();
        g.on_new_message(move || {
            let ui = a.ui();
            let g = ui.global::<Msgs>();
            g.set_composing(true);
            g.set_to("".into());
            g.set_draft("".into());
            g.set_status("".into());
        });
    }
    {
        let a = app.clone();
        g.on_toggle_star(move || {
            let ui = a.ui();
            let g = ui.global::<Msgs>();
            let key = g.get_current().to_string();
            let on = !g.get_current_starred();
            set_star(&key, on);
            for t in a.threads.borrow_mut().iter_mut().filter(|t| t.key == key) {
                t.starred = on;
            }
            a.paint();
        });
    }
    {
        let a = app.clone();
        g.on_send(move || {
            let ui = a.ui();
            let g = ui.global::<Msgs>();
            let body = g.get_draft().trim().to_string();
            if body.is_empty() || g.get_sending() {
                return;
            }
            let composing = g.get_composing();
            let to = g.get_to().trim().to_string();
            if composing && to.is_empty() {
                g.set_status("Say who it's for first.".into());
                return;
            }
            let key = g.get_current().to_string();
            g.set_sending(true);
            g.set_status("Sending…".into());
            let (k2, t2, b2) = (key, to, body.clone());
            let app = a.clone();
            kit::spawn(
                move || if composing { send_new(&t2, &b2) } else { send_to(&k2, &b2) },
                move |r| {
                    let ui = app.ui();
                    let g = ui.global::<Msgs>();
                    g.set_sending(false);
                    match r {
                        Ok(()) => {
                            g.set_draft("".into());
                            g.set_status("".into());
                            if g.get_composing() {
                                g.set_composing(false);
                            }
                            // The phone takes a moment to report what it sent.
                            let a2 = app.clone();
                            Timer::single_shot(Duration::from_millis(1200), move || a2.load());
                        }
                        Err(e) => g.set_status(format!("Not sent: {e}").into()),
                    }
                },
            );
        });
    }

    app.load();
    // The backend says when something changed; this is only so a missed
    // signal doesn't leave the window stale for long.
    let poll = Timer::default();
    {
        let a = app.clone();
        poll.start(TimerMode::Repeated, Duration::from_secs(20), move || a.load());
    }
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    listen(move || { let _ = tx.send(()); });
    {
        // Signals arrive on a thread of their own; hand them to the UI thread.
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                // A burst of signals is one look.
                std::thread::sleep(Duration::from_millis(250));
                while rx.try_recv().is_ok() {}
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        ui.invoke_wake();
                    }
                });
            }
        });
    }
    {
        let a = app.clone();
        ui.on_wake(move || a.load());
    }
    let _ = (SharedString::new(), g.get_threads().row_count());
    ui.run().expect("run");
}

// ── demo ─────────────────────────────────────────────────────────────────

fn demo_threads() -> Vec<Thread> {
    let now = kit::now();
    let m = |text: &str, mine: bool, ago: i64, sender: &str| Message { text: text.into(), mine, at: now - ago, sender: sender.into() };
    let t = |key: &str, name: &str, group: bool, unread: bool, messages: Vec<Message>| {
        let last = messages.last().map(|m| m.at).unwrap_or(0);
        let snippet = messages.last().map(|m| format!("{}{}", if m.mine { "You: " } else { "" }, m.text)).unwrap_or_default();
        Thread { key: key.into(), name: name.into(), group, unread, starred: false, reply_ready: true, last, snippet, messages }
    };
    vec![
        t("a", "Maya Chen", false, true, vec![m("Are we still on for Saturday?", false, 4000, "Maya Chen"), m("Yes! Same place as last time?", true, 3800, ""), m("Perfect. I'll bring the camera too 📷", false, 300, "Maya Chen")]),
        t("b", "Flat 4B", true, false, vec![m("Bins go out tonight", false, 90000, "Sam"), m("On it", true, 89000, ""), m("Thanks both", false, 88000, "Priya")]),
        t("c", "+1 415 555 0134", false, false, vec![m("Your code is 482913", false, 200000, "+1 415 555 0134")]),
    ]
}
