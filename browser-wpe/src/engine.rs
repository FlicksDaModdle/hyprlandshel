//! WPE WebKit on a thread of its own (it wants a GLib main loop): pages are told what to
//! do over one channel and report over another. Their pixels are not sent through it:
//! the latest frame of each page waits in a slot, so a slow window never builds a queue.

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use futures::StreamExt;
use glib::prelude::*;
use glib::translate::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use wpe_platform as wp;
use wpe_platform::{BufferExt, DisplayExt, ToplevelExt, ViewExt};
use wpe_webkit as wk;
use wpe_webkit::WebViewExt;

extern "C" {
    fn wpe_display_headless_new() -> *mut wp::ffi::WPEDisplay;
}

/// A painted page: BGRA, `w` × `h` device pixels.
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

pub type Slot = Arc<Mutex<Option<Frame>>>;

pub enum Cmd {
    New { id: u64, url: Option<String>, w: i32, h: i32, scale: f64 },
    Close(u64),
    Load(u64, String),
    Html(u64, String),
    Back(u64),
    Forward(u64),
    Reload(u64),
    Stop(u64),
    Resize { id: u64, w: i32, h: i32, scale: f64 },
    Move { id: u64, x: f64, y: f64, mods: u32 },
    Button { id: u64, down: bool, button: u32, x: f64, y: f64, mods: u32, count: u32 },
    Scroll { id: u64, x: f64, y: f64, dx: f64, dy: f64, mods: u32 },
    Key { id: u64, down: bool, keyval: u32, keycode: u32, mods: u32 },
    Focus(u64, bool),
    Zoom(u64, f64),
    /// Shown or not: a page that is not shown stops painting.
    Visible(u64, bool),
}

pub enum Ev {
    /// There is a new frame in the page's slot.
    Frame(u64),
    Title(u64, String),
    Uri(u64, String),
    Loading { id: u64, loading: bool, progress: f64 },
    Nav { id: u64, back: bool, forward: bool },
    /// A page opened a window of its own; it has this id.
    Popup { id: u64, opener: u64 },
    /// The pointer is over a link and/or somewhere text can be typed.
    Hover { id: u64, link: Option<String>, editable: bool },
    Download(String),
    /// The page's process died (or ran out of memory): the tab needs a reload.
    Crashed(u64),
}

#[derive(Clone)]
pub struct Engine {
    tx: UnboundedSender<Cmd>,
    pub slots: Arc<Mutex<HashMap<u64, Slot>>>,
}

impl Engine {
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.unbounded_send(c);
    }
    /// The latest frame a page painted, if there is one not yet taken.
    pub fn take_frame(&self, id: u64) -> Option<Frame> {
        let slot = self.slots.lock().unwrap().get(&id).cloned()?;
        let f = slot.lock().unwrap().take();
        f
    }
}

struct Tab {
    view: wk::WebView,
    wpe: wp::View,
    toplevel: Option<wp::Toplevel>,
}

struct Host {
    display: wp::Display,
    session: wk::NetworkSession,
    tabs: RefCell<HashMap<u64, Tab>>,
    ev: UnboundedSender<Ev>,
    slots: Arc<Mutex<HashMap<u64, Slot>>>,
    next_popup: RefCell<u64>,
}

pub fn start() -> (Engine, UnboundedReceiver<Ev>) {
    let (tx, rx) = unbounded::<Cmd>();
    let (ev_tx, ev_rx) = unbounded::<Ev>();
    let slots: Arc<Mutex<HashMap<u64, Slot>>> = Arc::new(Mutex::new(HashMap::new()));
    let slots2 = slots.clone();
    std::thread::spawn(move || {
        let ctx = glib::MainContext::new();
        let _g = ctx.acquire().ok();
        ctx.with_thread_default(|| {
            let display: wp::Display = unsafe { from_glib_full(wpe_display_headless_new()) };
            if let Err(e) = DisplayExt::connect(&display) {
                eprintln!("engine: no display: {e}");
                return;
            }
            display.set_primary();
            let home = std::env::var("HOME").unwrap_or_default();
            let data = format!("{home}/.local/share/hyprshell-browser-wpe/data");
            let cache = format!("{home}/.cache/hyprshell-browser-wpe");
            let _ = std::fs::create_dir_all(&data);
            let _ = std::fs::create_dir_all(&cache);
            let session = wk::NetworkSession::new(Some(&data), Some(&cache));
            let host = Rc::new(Host { display, session, tabs: RefCell::new(HashMap::new()), ev: ev_tx, slots: slots2, next_popup: RefCell::new(1 << 40) });
            let h = host.clone();
            ctx.spawn_local(async move {
                let mut rx = rx;
                while let Some(c) = rx.next().await {
                    handle(&h, c);
                }
            });
            glib::MainLoop::new(Some(&ctx), false).run();
        });
    });
    (Engine { tx, slots }, ev_rx)
}

/// Run `f` once after `d`, on this thread's own main context (not GLib's default one).
fn after(d: std::time::Duration, f: impl FnOnce() + 'static) {
    glib::MainContext::ref_thread_default().spawn_local(async move {
        glib::timeout_future(d).await;
        f();
    });
}

fn deliver(host: &Rc<Host>, id: u64, buf: &wp::Buffer) {
    if let Ok(bytes) = buf.import_to_pixels() {
        let (w, h) = (buf.width() as u32, buf.height() as u32);
        let mut data = bytes.to_vec();
        for px in data.chunks_exact_mut(4) {
            px[3] = 255;
        }
        if let Some(slot) = host.slots.lock().unwrap().get(&id).cloned() {
            *slot.lock().unwrap() = Some(Frame { w, h, data });
        }
        let _ = host.ev.unbounded_send(Ev::Frame(id));
    }
}

fn tab_view(host: &Rc<Host>, related: Option<&wk::WebView>) -> wk::WebView {
    let mut b = glib::Object::builder::<wk::WebView>().property("network-session", &host.session).property("display", &host.display);
    if let Some(r) = related {
        b = b.property("related-view", r);
    }
    b.build()
}

fn wire(host: &Rc<Host>, id: u64, view: &wk::WebView) -> Tab {
    let wpe = view.wpe_view().expect("a WPE view");
    let toplevel = wpe.toplevel();
    // Pixels: at most a copy every 16 ms, always of the newest frame, so a page that paints
    // faster than the screen (or never stops animating) costs what the screen can show.
    {
        let h = host.clone();
        let latest: Rc<RefCell<Option<wp::Buffer>>> = Rc::new(RefCell::new(None));
        let scheduled = Rc::new(std::cell::Cell::new(false));
        let last = Rc::new(std::cell::Cell::new(std::time::Instant::now() - std::time::Duration::from_millis(100)));
        wpe.connect_buffer_rendered(move |_v, buf| {
            *latest.borrow_mut() = Some(buf.clone());
            if scheduled.get() {
                return;
            }
            scheduled.set(true);
            let wait = std::time::Duration::from_millis(16).saturating_sub(last.get().elapsed());
            let (h, latest, scheduled, last) = (h.clone(), latest.clone(), scheduled.clone(), last.clone());
            after(wait, move || {
                scheduled.set(false);
                last.set(std::time::Instant::now());
                let Some(buf) = latest.borrow_mut().take() else { return };
                // The window has not taken the last one yet: it can wait for this one instead.
                let Some(slot) = h.slots.lock().unwrap().get(&id).cloned() else { return };
                if slot.lock().unwrap().is_some() {
                    *latest.borrow_mut() = Some(buf);
                    scheduled.set(true);
                    let (latest, scheduled, h2) = (latest.clone(), scheduled.clone(), h.clone());
                    after(std::time::Duration::from_millis(8), move || {
                        scheduled.set(false);
                        if let Some(buf) = latest.borrow_mut().take() {
                            deliver(&h2, id, &buf);
                        }
                    });
                    return;
                }
                deliver(&h, id, &buf);
            });
        });
    }
    let send = |host: &Rc<Host>| host.ev.clone();
    {
        let tx = send(host);
        view.connect_title_notify(move |v| {
            let _ = tx.unbounded_send(Ev::Title(id, v.title().map(|s| s.to_string()).unwrap_or_default()));
        });
        let tx = send(host);
        view.connect_uri_notify(move |v| {
            let _ = tx.unbounded_send(Ev::Uri(id, v.uri().map(|s| s.to_string()).unwrap_or_default()));
            let _ = tx.unbounded_send(Ev::Nav { id, back: v.can_go_back(), forward: v.can_go_forward() });
        });
        let tx = send(host);
        view.connect_estimated_load_progress_notify(move |v| {
            let _ = tx.unbounded_send(Ev::Loading { id, loading: v.is_loading(), progress: v.estimated_load_progress() });
        });
        let tx = send(host);
        view.connect_is_loading_notify(move |v| {
            let _ = tx.unbounded_send(Ev::Loading { id, loading: v.is_loading(), progress: v.estimated_load_progress() });
            let _ = tx.unbounded_send(Ev::Nav { id, back: v.can_go_back(), forward: v.can_go_forward() });
        });
        let tx = send(host);
        view.connect_web_process_terminated(move |_v, _reason| {
            let _ = tx.unbounded_send(Ev::Crashed(id));
        });
        let tx = send(host);
        view.connect_mouse_target_changed(move |_v, hit, _mods| {
            let link = if hit.context_is_link() { hit.link_uri().map(|s| s.to_string()) } else { None };
            let _ = tx.unbounded_send(Ev::Hover { id, link, editable: hit.context_is_editable() });
        });
        // A page opening a window of its own: a tab, joined to its opener.
        let h = host.clone();
        view.connect_create(move |wv, _action| {
            let pid = {
                let mut n = h.next_popup.borrow_mut();
                *n += 1;
                *n
            };
            let new = tab_view(&h, Some(wv));
            h.slots.lock().unwrap().insert(pid, Arc::new(Mutex::new(None)));
            let tab = wire(&h, pid, &new);
            h.tabs.borrow_mut().insert(pid, tab);
            let _ = h.ev.unbounded_send(Ev::Popup { id: pid, opener: id });
            new
        });
    }
    Tab { view: view.clone(), wpe, toplevel }
}

fn handle(host: &Rc<Host>, c: Cmd) {
    if std::env::var("BROWSER_DEBUG").is_ok() {
        let name = match &c {
            Cmd::New { .. } => "New", Cmd::Close(_) => "Close", Cmd::Load(..) => "Load", Cmd::Html(..) => "Html", Cmd::Back(_) => "Back",
            Cmd::Forward(_) => "Forward", Cmd::Reload(_) => "Reload", Cmd::Stop(_) => "Stop", Cmd::Resize { .. } => "Resize", Cmd::Move { .. } => "Move",
            Cmd::Button { .. } => "Button", Cmd::Scroll { .. } => "Scroll", Cmd::Key { .. } => "Key", Cmd::Focus(..) => "Focus", Cmd::Zoom(..) => "Zoom", Cmd::Visible(..) => "Visible",
        };
        eprintln!("cmd {name}");
    }
    let tab = |id: u64| host.tabs.borrow().get(&id).map(|t| (t.view.clone(), t.wpe.clone(), t.toplevel.clone()));
    let now = (glib::monotonic_time() / 1000) as u32;
    match c {
        Cmd::New { id, url, w, h, scale } => {
            let view = tab_view(host, None);
            host.slots.lock().unwrap().insert(id, Arc::new(Mutex::new(None)));
            let t = wire(host, id, &view);
            if let Some(tl) = &t.toplevel {
                tl.scale_changed(scale);
                tl.resize(w.max(1), h.max(1));
            }
            t.wpe.focus_in();
            host.tabs.borrow_mut().insert(id, t);
            match url {
                Some(u) => view.load_uri(&u),
                None => view.load_html("<body style='background:#201e1d'></body>", None),
            }
        }
        Cmd::Close(id) => {
            host.tabs.borrow_mut().remove(&id);
            host.slots.lock().unwrap().remove(&id);
        }
        Cmd::Load(id, u) => {
            if let Some((v, _, _)) = tab(id) {
                v.load_uri(&u);
            }
        }
        Cmd::Html(id, html) => {
            if let Some((v, _, _)) = tab(id) {
                v.load_html(&html, None);
            }
        }
        Cmd::Back(id) => {
            if let Some((v, _, _)) = tab(id) {
                v.go_back();
            }
        }
        Cmd::Forward(id) => {
            if let Some((v, _, _)) = tab(id) {
                v.go_forward();
            }
        }
        Cmd::Reload(id) => {
            if let Some((v, _, _)) = tab(id) {
                if v.is_loading() { v.stop_loading() } else { v.reload() }
            }
        }
        Cmd::Stop(id) => {
            if let Some((v, _, _)) = tab(id) {
                v.stop_loading();
            }
        }
        Cmd::Resize { id, w, h, scale } => {
            if let Some((_, _, Some(tl))) = tab(id) {
                if (tl.scale() - scale).abs() > 1e-6 {
                    tl.scale_changed(scale);
                }
                tl.resize(w.max(1), h.max(1));
            }
        }
        Cmd::Move { id, x, y, mods } => {
            if let Some((_, wv, _)) = tab(id) {
                wv.event(&wp::Event::pointer_move_new(wp::EventType::PointerMove, &wv, wp::InputSource::Mouse, now, wp::Modifiers::from_bits_truncate(mods), x, y, 0.0, 0.0));
            }
        }
        Cmd::Button { id, down, button, x, y, mods, count } => {
            if let Some((_, wv, _)) = tab(id) {
                let m = wp::Modifiers::from_bits_truncate(mods);
                let ev = wp::Event::pointer_button_new(if down { wp::EventType::PointerDown } else { wp::EventType::PointerUp }, &wv, wp::InputSource::Mouse, now, m, button, x, y, if down { count } else { 0 });
                wv.event(&ev);
            }
        }
        Cmd::Scroll { id, x, y, dx, dy, mods } => {
            if let Some((_, wv, _)) = tab(id) {
                wv.event(&wp::Event::scroll_new(&wv, wp::InputSource::Mouse, now, wp::Modifiers::from_bits_truncate(mods), dx, dy, true, false, x, y));
            }
        }
        Cmd::Key { id, down, keyval, keycode, mods } => {
            if let Some((_, wv, _)) = tab(id) {
                let ev = wp::Event::keyboard_new(if down { wp::EventType::KeyboardKeyDown } else { wp::EventType::KeyboardKeyUp }, &wv, wp::InputSource::Keyboard, now, wp::Modifiers::from_bits_truncate(mods), keycode, keyval);
                wv.event(&ev);
            }
        }
        Cmd::Focus(id, on) => {
            if let Some((_, wv, _)) = tab(id) {
                if on { wv.focus_in() } else { wv.focus_out() }
            }
        }
        Cmd::Visible(id, on) => {
            if let Some((_, wv, _)) = tab(id) {
                wv.set_visible(on);
            }
        }
        Cmd::Zoom(id, z) => {
            if let Some((v, _, _)) = tab(id) {
                v.set_zoom_level(z);
            }
        }
    }
}
