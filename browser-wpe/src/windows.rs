//! More than one window: one web engine for all of them (one set of cookies, one cache), each
//! window a browser of its own on screen, its tabs its own. What the engine says about a tab goes to
//! the window the tab is in; what is about no tab goes to the window in front.
//!
//! What all windows share (bookmarks, settings, history, downloads) is kept on disk: a window writes
//! it out when it stops being the one in front, and the one coming to the front reads it back.

use crate::engine::{self, Engine, Ev};
use crate::{Browser, Tab};
use futures::StreamExt;
use gpui::{prelude::*, px, size, App, AsyncApp, Bounds, WeakEntity, WindowBounds, WindowDecorations, WindowOptions};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TAB: AtomicU64 = AtomicU64::new(1);
static NEXT_WIN: AtomicU64 = AtomicU64::new(1);

/// A tab's number, the same nowhere else in any window.
pub fn next_tab_id() -> u64 {
    NEXT_TAB.fetch_add(1, Ordering::Relaxed)
}

pub fn next_win_id() -> u64 {
    NEXT_WIN.fetch_add(1, Ordering::Relaxed)
}

/// What a new window starts with.
pub enum Init {
    /// The first window: last time's session (its first window), or what the browser was started with.
    First,
    /// A window from last time's session.
    Restore(serde_json::Value),
    /// An empty one (a new tab, or these addresses).
    Fresh(Vec<String>, bool),
    /// Tabs moved here from another window, running as they were.
    Adopt(Vec<Tab>),
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
    static WINS: RefCell<Vec<(u64, WeakEntity<Browser>)>> = const { RefCell::new(vec![]) };
    static ACTIVE: Cell<u64> = const { Cell::new(0) };
    static PENDING: RefCell<Option<Init>> = const { RefCell::new(None) };
    /// Each window's part of the session, by window.
    static SESSION: RefCell<Vec<(u64, serde_json::Value)>> = const { RefCell::new(vec![]) };
}

/// The engine, started with the first window; what it says goes out to the windows from here.
pub fn engine(cx: &mut App) -> Engine {
    if let Some(e) = ENGINE.with(|e| e.borrow().clone()) {
        return e;
    }
    let early = engine::EARLY.lock().unwrap().take();
    let (e, rx) = early.unwrap_or_else(engine::start);
    ENGINE.with(|x| *x.borrow_mut() = Some(e.clone()));
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut rx = rx;
        while let Some(ev) = rx.next().await {
            if cx.update(|cx| route(ev, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
    e
}

fn live() -> Vec<(u64, WeakEntity<Browser>)> {
    WINS.with(|w| w.borrow().clone())
}

fn route(ev: Ev, cx: &mut App) {
    let wins = live();
    // Downloads finishing: every window that lists them.
    if let Ev::DlProgress { id, got, total } = ev {
        for (_, w) in &wins {
            let _ = w.update(cx, |b, cx| b.on_event(Ev::DlProgress { id, got, total }, cx));
        }
        return;
    }
    if let Ev::DlEnd { id, ok, why } = ev {
        for (_, w) in &wins {
            let why = why.clone();
            let _ = w.update(cx, |b, cx| b.on_event(Ev::DlEnd { id, ok, why }, cx));
        }
        return;
    }
    // What the blocker stopped: each window looks for the page among its tabs.
    if let Ev::Blocked { page, url } = ev {
        for (_, w) in &wins {
            let (page, url) = (page.clone(), url.clone());
            let _ = w.update(cx, |b, cx| b.on_event(Ev::Blocked { page, url }, cx));
        }
        return;
    }
    let owner = ev.tab().and_then(|id| wins.iter().find(|(_, w)| w.upgrade().is_some_and(|e| e.read(cx).owns(id))).map(|(_, w)| w.clone()));
    let active = ACTIVE.with(|a| a.get());
    let to = owner
        .or_else(|| wins.iter().find(|(k, _)| *k == active).map(|(_, w)| w.clone()))
        .or_else(|| wins.first().map(|(_, w)| w.clone()));
    if let Some(w) = to {
        let _ = w.update(cx, |b, cx| b.on_event(ev, cx));
    }
}

pub fn register(win: u64, b: WeakEntity<Browser>) {
    WINS.with(|w| w.borrow_mut().push((win, b)));
    if ACTIVE.with(|a| a.get()) == 0 {
        set_active(win);
    }
}

pub fn unregister(win: u64) {
    WINS.with(|w| w.borrow_mut().retain(|(k, _)| *k != win));
    SESSION.with(|s| s.borrow_mut().retain(|(k, _)| *k != win));
    if ACTIVE.with(|a| a.get()) == win {
        set_active(WINS.with(|w| w.borrow().first().map(|x| x.0).unwrap_or(0)));
    }
}

pub fn set_active(win: u64) {
    ACTIVE.with(|a| a.set(win));
}

/// How many windows there are.
pub fn count() -> usize {
    WINS.with(|w| w.borrow().len())
}

/// The other windows, each with what to call it (the page it shows).
/// The other windows of the same kind (a private window's tabs go only to private ones, and back).
/// (`mine`: whether the asking window is private. It is passed in, not read: the asking window is
/// being updated as it asks, and reading it then panics.)
pub fn others(me: u64, mine: bool, cx: &App) -> Vec<(u64, WeakEntity<Browser>, String)> {
    live()
        .into_iter()
        .filter(|(k, _)| *k != me)
        .filter_map(|(k, w)| {
            let b = w.upgrade()?;
            let b = b.read(cx);
            (b.private_win == mine).then(|| (k, w.clone(), b.window_name()))
        })
        .collect()
}

pub fn all() -> Vec<(u64, WeakEntity<Browser>)> {
    live()
}

pub fn take_pending() -> Option<Init> {
    PENDING.with(|p| p.borrow_mut().take())
}

/// This window's part of the session, then the session with every window's, written.
pub fn save_session(win: u64, part: serde_json::Value) {
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        match s.iter_mut().find(|(k, _)| *k == win) {
            Some(x) => x.1 = part,
            None => s.push((win, part)),
        }
        s.sort_by_key(|x| x.0);
    });
    write_session();
}

fn write_session() {
    let parts: Vec<serde_json::Value> = SESSION.with(|s| s.borrow().iter().map(|x| x.1.clone()).collect());
    let Some(first) = parts.first().cloned() else { return };
    // The first window's tabs at the top too: as the file was before there were windows.
    let mut v = first;
    v["windows"] = serde_json::Value::Array(parts);
    crate::writer::write(crate::session_path(), v.to_string());
}

/// A window, opened with what it is to start with.
pub fn open(init: Init, cx: &mut App) {
    PENDING.with(|p| *p.borrow_mut() = Some(init));
    let n = count() as f32;
    let mut bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
    bounds.origin.x += px(28.0 * n);
    bounds.origin.y += px(28.0 * n);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            window_min_size: Some(size(px(300.0), px(360.0))),
            window_decorations: Some(WindowDecorations::Client),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            app_id: Some("hyprshell-browser-wpe".into()),
            ..Default::default()
        },
        |window, cx| {
            let m = cx.new(|cx| {
                let mut m = Browser::new(window, cx);
                m.start(cx);
                m
            });
            register(m.read(cx).wid, m.downgrade());
            let f = m.read(cx).focus.clone();
            window.focus(&f);
            // The compositor closing it (Super+Q, the window's menu): this window, or with the last
            // one, the browser.
            let m2 = m.clone();
            window.on_window_should_close(cx, move |_w, cx| {
                m2.update(cx, |b, cx| b.window_closing(cx));
                true
            });
            m
        },
    );
    if opened.is_err() {
        PENDING.with(|p| p.borrow_mut().take());
    }
    cx.activate(true);
}

/// The window in front (as last seen).
pub fn active() -> u64 {
    ACTIVE.with(|a| a.get())
}

pub fn get(win: u64) -> Option<WeakEntity<Browser>> {
    live().into_iter().find(|(k, _)| *k == win).map(|x| x.1)
}

/// The session as it is now (after a window has gone).
pub fn rewrite_session() {
    write_session();
}

thread_local! {
    /// Each window's address in Hyprland (learnt when it comes to the front).
    static HYPR: RefCell<Vec<(u64, String)>> = const { RefCell::new(vec![]) };
}

pub fn hypr_addr(win: u64) -> Option<String> {
    HYPR.with(|h| h.borrow().iter().find(|x| x.0 == win).map(|x| x.1.clone()))
}

pub fn set_hypr_addr(win: u64, addr: String) {
    HYPR.with(|h| {
        let mut h = h.borrow_mut();
        h.retain(|x| x.0 != win && x.1 != addr);
        h.push((win, addr));
    });
}
