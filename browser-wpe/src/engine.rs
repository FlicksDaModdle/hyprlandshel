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
use wpe_platform::{BufferExt, ClipboardExt, DisplayExt, ToplevelExt, ViewExt};
use wpe_webkit as wk;
use gio::prelude::TlsCertificateExt as _;
use wpe_webkit::{PolicyDecisionExt, WebViewExt};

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

/// A frame of a page in GPU memory, for the window to show as it is (no copy): its dmabuf's planes
/// (file descriptors of its own), and what to tell WebKit when the compositor has shown it and when it
/// is done with it. Dropped without that, both are told anyway (WebKit never waits for a lost frame).
pub struct DmaFrame {
    pub w: u32,
    pub h: u32,
    pub format: u32,
    pub modifier: u64,
    pub planes: Vec<(std::os::fd::OwnedFd, u32, u32)>,
    /// Which of WebKit's buffers it is (they are reused).
    pub key: u64,
    pub presented: UlSignal,
    pub released: UlSignal,
}

/// Told to the engine once: by `fire`, or when dropped.
pub struct UlSignal {
    tx: UnboundedSender<Cmd>,
    token: u64,
    released: bool,
    sent: bool,
}

impl UlSignal {
    pub fn fire(mut self) {
        self.send();
    }
    fn send(&mut self) {
        if !self.sent {
            self.sent = true;
            let _ = self.tx.unbounded_send(if self.released { Cmd::UlReleased(self.token) } else { Cmd::UlPresented(self.token) });
        }
    }
}

impl Drop for UlSignal {
    fn drop(&mut self) {
        self.send();
    }
}

pub enum Cmd {
    /// A picture of the page: all of it, or what is in view (Ev::Shot).
    Shot { id: u64, full: bool },
    /// Put the tab to sleep: its view is let go, its history kept (`force`: the person asked).
    Sleep { id: u64, force: bool },
    /// Translate the tab's page between these languages (the packs are here).
    Translate { id: u64, from: String, to: String },
    /// Put the tab's page back as it was.
    TranslateOff(u64),
    /// Language packs came or went: the translator starts again.
    TranslatorReset,
    /// What language the tab's page is in (Ev::PageLang).
    PageLang(u64),
    /// What was typed into forms, to suggest from: (field, value, uses, last used).
    Forms(Vec<(String, String, u32, u64)>),
    /// Cookies brought in from another browser.
    AddCookies(Vec<ImportCookie>),
    /// Generic element hiding, by the class or id each rule needs; and the sites it is off on.
    GenericHides(HashMap<String, Vec<String>>, Vec<String>, Vec<(String, Vec<String>)>),
    /// Look this site's address up (DNS) now: it is likely to be opened.
    PrefetchDns(String),
    /// The tab's frames go to the window as they are (dmabufs), or (false) as pixels.
    Underlay(u64, bool),
    /// The compositor showed a frame (WebKit may make the next); is done with one.
    UlPresented(u64),
    UlReleased(u64),
    New { id: u64, url: Option<String>, w: i32, h: i32, scale: f64, private: bool },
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
    /// An editing command on the focused part of the page: Cut, Copy, Paste, SelectAll, Undo, Redo.
    Edit(u64, &'static str),
    /// Copy or Cut, and answer with the text that was put on the clipboard.
    EditRead { id: u64, command: &'static str, reply: std::sync::mpsc::Sender<Option<String>> },
    /// Zoom after a pinch, and scroll so that what was between the fingers stays there.
    ZoomAt { id: u64, zoom: f64, dx: f64, dy: f64 },
    /// What the system clipboard holds, for the page to paste from: text, or a picture (its type and bytes).
    SetClipboard { text: String, image: Option<(&'static str, Vec<u8>)> },
    /// A choice in a `<select>` (None: dismissed).
    SelectPick(u64, Option<u32>),
    /// The answer to an alert, confirm or prompt.
    DialogAnswer { id: u64, ok: bool, text: String },
    /// Colours for the pages the browser writes itself (errors): ground, ink, quiet ink, accent.
    Theme { ground: String, ink: String, ink3: String, accent: String, dark: bool },
    /// Find in the page: search for text (empty ends the search), next, previous.
    Find { id: u64, text: String },
    FindStep { id: u64, forward: bool },
    /// Answer a permission prompt.
    Permission { id: u64, allow: bool },
    /// The inspector's look: a stylesheet built from the shell's palette.
    InspectorCss(String),
    /// Ad and tracker blocking: compile and use these rules (JSON), use the ones compiled last time, or stop.
    BlockerSet(String),
    BlockerLoad,
    BlockerOff,
    /// The rules each site's switches make (pop-ups, media, fonts), as a rule list; empty: none.
    SiteRules(String),
    /// "Block an element": the picker over the page, in this colour.
    /// `at`: start on the element at this point of the page (CSS pixels), as a right-click does.
    PickElement(u64, String, Option<(f32, f32)>),
    /// The lists' scriptlets: (WebKit's URL patterns, script), in order (adblock.rs). They replace the
    /// ones before.
    Scriptlets(Vec<(Vec<String>, String)>),
    /// Pull the article out of the page (answered with `Reader`).
    Reader(u64),
    /// The whole page as a picture and its words with their places, for making a PDF of it.
    Capture(u64),
    /// Silence a tab, or let it sound again.
    Mute(u64, bool),
    /// Put a saved login into the page's form.
    PwFill { id: u64, user: String, pass: String },
    /// A spelling suggestion picked in the window's right-click menu: the word replaces the misspelling.
    SpellPick { id: u64, word: String },
    /// The word the caret is in, selected (before a right-click: WebKit's suggestions are for a selected
    /// misspelling; the caret's own word counts as being typed).
    SelectWord(u64),
    /// The desktop's media controls, for what a page plays (media.js): play, pause, toggle, stop,
    /// next, prev, seekby (seconds), seekto (seconds).
    MediaAct { id: u64, action: String, value: f64 },
    /// A page's notification was clicked on the desktop (the page hears it), or put away there.
    NoteClicked(u64),
    NoteClose(u64),
    /// The sites that may show notifications, and those that may not (WebKit answers them itself).
    NoteSites { allow: Vec<String>, block: Vec<String> },
    /// Show this HTML in the tab, as if it were the page at `base`.
    LoadHtml { id: u64, html: String, base: String },
    /// Stop a download.
    DlCancel(u64),
    /// Download an address (a link's file, an image).
    DownloadUri(String),
    /// The page's own source text (answered with `Source`).
    ViewSource(u64),
    /// The page and everything it shows, in one file (MHTML), at this path.
    SavePage(u64, String),
    /// A script run on the page, in its own world (a bookmarklet).
    RunJs(u64, String),
    /// Picture-in-picture on (the page's video over the whole page) or off.
    Pip { id: u64, on: bool },
    /// Where the video in picture-in-picture is on its page now.
    PipRect(u64),
    /// Files dropped on the page at (x, y) in its own pixels: handed to what is under them, as a drop
    /// (or into a file field). Each: path, name, type, contents in base64.
    DropFiles { id: u64, x: f64, y: f64, files: Vec<(String, String, String, String)> },
    /// Ask about the page's connection and its cookies (answered with `SiteInfo` and `SiteCookies`).
    SiteInfo(u64),
    /// Delete the cookies the page's site has.
    ClearSiteCookies(u64),
    /// The settings that reach into the engine.
    Prefs(EnginePrefs),
    /// Forget site data: 0 cookies and site storage, 1 cached files, 2 both.
    ClearData(u8),
    /// Every site with something stored here (cookies, storage, cache), for Privacy & data.
    ListSiteData,
    /// One site's stored data, removed.
    RemoveSiteData(String),
}

/// What the Settings page changes inside the engine.
#[derive(Clone, Debug)]
pub struct EnginePrefs {
    pub javascript: bool,
    pub images: bool,
    /// Scripts may open windows without a click (off: popups are blocked).
    pub popups: bool,
    /// Video and audio start by themselves.
    pub autoplay: bool,
    /// Empty: the engine's own.
    pub user_agent: String,
    /// 0 accept all, 1 not from other sites, 2 none.
    pub cookies: u8,
    /// Intelligent tracking prevention.
    pub tracking: bool,
    pub inspector: bool,
    pub min_font: u32,
    pub spellcheck: bool,
    pub spell_langs: Vec<String>,
    /// Plain-HTTP addresses go over HTTPS instead (a site without it is offered as-is, on a page that says so).
    pub https_only: bool,
    /// Tracking tags (utm_…, fbclid…) taken off the addresses pages open.
    pub strip_tracking: bool,
    /// Links pointed at have their site looked up (DNS) ahead of time.
    pub prefetch: bool,
    /// Real-time calls in pages (WebRTC), and 3D drawing (WebGL): both can be used to fingerprint.
    pub webrtc: bool,
    pub webgl: bool,
    pub zoom: f64,
    /// Sites JavaScript is off on (and their subdomains).
    pub no_script: Vec<String>,
}

impl Default for EnginePrefs {
    fn default() -> Self {
        EnginePrefs { javascript: true, images: true, popups: false, autoplay: false, user_agent: String::new(), cookies: 1, prefetch: true, tracking: true, inspector: false, min_font: 0, zoom: 1.0, spellcheck: true, spell_langs: vec!["en_US".into()], https_only: false, strip_tracking: true, webrtc: true, webgl: true, no_script: vec![] }
    }
}

/// The system's sans, serif and monospace families, as fontconfig names them.
pub fn system_fonts() -> &'static (String, String, String) {
    use std::sync::OnceLock;
    static F: OnceLock<(String, String, String)> = OnceLock::new();
    F.get_or_init(|| {
        // The three asked at once.
        let ask = |what: &str| std::process::Command::new("fc-match").args(["-f", "%{family[0]}", what]).stdout(std::process::Stdio::piped()).spawn().ok();
        let kids = [ask("sans-serif"), ask("serif"), ask("monospace")];
        let mut out = ["sans-serif", "serif", "monospace"].map(String::from).into_iter();
        let mut got = kids.into_iter().map(|k| {
            let fallback = out.next().unwrap_or_default();
            k.and_then(|k| k.wait_with_output().ok())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|f| !f.is_empty())
                .unwrap_or(fallback)
        });
        (got.next().unwrap_or_default(), got.next().unwrap_or_default(), got.next().unwrap_or_default())
    })
}

/// Whether a page at this address may run its own JavaScript: unless it is off on its site.
fn js_for(p: &EnginePrefs, uri: &str) -> bool {
    let h = host_of(uri);
    let h = h.split(':').next().unwrap_or("");
    !p.no_script.iter().any(|s| h == s || h.ends_with(&format!(".{s}")))
}

fn apply_settings(st: &wk::Settings, p: &EnginePrefs) {
    // Text a page does not give a font for, and the generic families, follow the system.
    let (sans, serif, mono) = system_fonts();
    st.set_default_font_family(sans);
    st.set_sans_serif_font_family(sans);
    st.set_serif_font_family(serif);
    st.set_monospace_font_family(mono);
    // WebKit holds pages near 60 frames a second on faster screens unless told not to.
    if let Some(all) = wk::Settings::all_features() {
        for i in 0..all.length() {
            if let Some(f) = all.get(i) {
                let Some(n) = f.identifier() else { continue };
                if n == "PreferPageRenderingUpdatesNear60FPSEnabled" || n == "PreferPageRenderingUpdatesNear60FPS" {
                    st.set_feature_enabled(&f, false);
                }
                // Spelling checked after the keystroke is on the page, not before it.
                if n == "AsynchronousSpellCheckingEnabled" || n == "AsynchronousSpellChecking" {
                    st.set_feature_enabled(&f, true);
                }
            }
        }
    }
    st.set_enable_javascript(p.javascript);
    st.set_auto_load_images(p.images);
    st.set_javascript_can_open_windows_automatically(p.popups);
    st.set_media_playback_requires_user_gesture(!p.autoplay);
    st.set_enable_developer_extras(p.inspector);
    // For checking calls without a camera or microphone: fake devices.
    if std::env::var("BROWSER_MOCK_CAPTURE").is_ok() {
        st.set_enable_mock_capture_devices(true);
    }
    st.set_minimum_font_size(p.min_font);
    st.set_enable_webrtc(p.webrtc);
    // BROWSER_DEBUG: pages' console messages on stdout (the blocker's scriptlets say what they did).
    // Only when debugging: writing a page's console out turns what it logs into text, which runs
    // the page's own code (a trap sites use to tell whether the console is open).
    st.set_enable_write_console_messages_to_stdout(std::env::var("BROWSER_DEBUG").is_ok());
    st.set_enable_webgl(p.webgl);
    if !p.user_agent.is_empty() {
        st.set_user_agent(Some(&p.user_agent));
    } else {
        st.set_user_agent(None);
    }
    if !media_ok() {
        st.set_enable_media(false);
        st.set_enable_webaudio(false);
        st.set_enable_mediasource(false);
        st.set_enable_media_stream(false);
        st.set_enable_encrypted_media(false);
        st.set_enable_media_capabilities(false);
    }
}

static DOWNLOADS: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

/// Where downloads are saved.
pub fn set_downloads_dir(d: &str) {
    *DOWNLOADS.write().unwrap() = d.to_string();
}

extern "C" {
    fn webkit_website_data_manager_clear(m: *mut std::ffi::c_void, types: u32, timespan: i64, cancellable: *mut std::ffi::c_void, cb: *mut std::ffi::c_void, data: *mut std::ffi::c_void);
}

pub struct SelectItem {
    pub label: String,
    pub enabled: bool,
    pub selected: bool,
    /// A heading of a group, not a choice.
    pub heading: bool,
    pub indent: bool,
}

pub enum Ev {
    /// The picture asked for: width, height, stride and BGRA; None when it couldn't be taken.
    Shot { id: u64, picture: Option<(u32, u32, usize, Vec<u8>)> },
    /// The tab sleeps now; or it stays awake, being busy.
    Slept { id: u64, title: String, uri: String },
    Stayed { id: u64, asked: bool },
    /// How far translating the tab's page has got (batches of text), or what went wrong.
    Translated { id: u64, done: u32, total: u32, error: Option<String> },
    /// The language the page says it is in (may be ''), and some of its text to tell by.
    PageLang { id: u64, lang: String, sample: String },
    /// A frame of the tab's page to show as it is (it is in its window's underlay).
    Dmabuf { id: u64, frame: DmaFrame },
    /// The system lacks the GStreamer plugins pages need for audio and video: media is switched
    /// off in pages (it would crash them) until they are installed.
    MediaOff,
    /// There is a new frame in the page's slot.
    Frame(u64),
    Title(u64, String),
    Uri(u64, String),
    Loading { id: u64, loading: bool, progress: f64 },
    Nav { id: u64, back: bool, forward: bool },
    /// A page opened a window of its own; it has this id.
    Popup { id: u64, opener: u64 },
    /// A link clicked with Ctrl or the middle button (a tab behind this one), or Shift (a window).
    OpenLink { opener: u64, url: String, window: bool },
    /// The pointer is over a link and/or somewhere text can be typed.
    Hover { id: u64, link: Option<String>, editable: bool, image: Option<String>, selection: bool },
    /// A form (not in a private tab) sent these: (field, value).
    FormSave(Vec<(String, String)>),
    /// Cookies brought in: how many were taken, and how many not.
    CookiesAdded { ok: usize, failed: usize },
    /// A download: it began (name, where it is saved), how far it is, how it ended.
    DlStart { id: u64, name: String, path: String },
    /// A picture of the whole page (width, height, bytes per row, pixels blue first), and its words as JSON.
    Capture { id: u64, w: i32, h: i32, stride: usize, bgra: Vec<u8>, json: String },
    CaptureFailed { id: u64 },
    /// Whether the tab is making sound.
    Audio { id: u64, playing: bool },
    /// The page has a password field (the site).
    PwSeen { id: u64, site: String },
    /// A password was sent from a page's form.
    PwSubmit { id: u64, site: String, user: String, pass: String },
    /// Right-clicked: whether on a misspelled word, and WebKit's suggestions for it.
    Spelling { id: u64, misspelled: bool, guesses: Vec<String> },
    /// What a page plays now (media.js's report, as JSON).
    Media { id: u64, json: String },
    /// What sites keep here: (site, what kinds, bytes).
    SiteData(Vec<(String, String, u64)>),
    /// A page shows a notification: its tab, our key for it, what it says, its tag (one with the same
    /// tag replaces the last), and the page's address.
    Notify { id: u64, key: u64, title: String, body: String, tag: String, uri: String },
    /// The page took it back (or it was answered).
    NoteGone(u64),
    /// A PDF the page led to is on disk, for the viewer: the tab it came from, where it is, its address.
    PdfReady { origin: u64, path: String, uri: String },
    DlProgress { id: u64, got: u64, total: u64 },
    DlEnd { id: u64, ok: bool, why: String },
    /// Text a page copied: for the system clipboard.
    Clipboard(String),
    /// A pinch's zoom has been given to the page: its next picture is at that size.
    Zooming(u64),
    /// A `<select>` wants a menu at this rectangle (page pixels).
    Select { id: u64, items: Vec<SelectItem>, x: i32, y: i32, w: i32, h: i32 },
    SelectClosed(u64),
    /// The page's certificate: who issued it, when it ends, whether WebKit found it faulty. None for http.
    SiteInfo { id: u64, issuer: String, expires: String, faulty: bool, has_cert: bool },
    SiteCookies { id: u64, count: u32 },
    /// The article of a page, as JSON (empty when there is none).
    Reader { id: u64, json: String },
    /// The blocker is ready (or its rules were refused).
    Blocker { ok: bool, note: String },
    /// Something of a page showing `page` failed to load (`url`): the blocker's, if its server is one
    /// the lists block.
    Blocked { page: String, url: String },
    /// The pointer's shape the page asks for over what is under it (a CSS cursor name: "pointer", "text"…).
    Cursor { id: u64, name: String },
    /// The element picker ended: the selector picked (the element already hidden), or nothing.
    Picked { id: u64, selector: Option<String> },
    /// A page's source, for the view-source tab.
    Source { uri: String, text: String },
    /// A page saved (or why it was not).
    Saved { path: String, error: Option<String> },
    /// Whether the page took the files dropped on it (those it did not take are opened in tabs).
    Dropped { taken: bool, paths: Vec<String> },
    /// Picture-in-picture began: the video's own size (none: there was no video).
    /// Picture-in-picture began (or, `start` false, its video moved): where the video is on the page.
    Pip { id: u64, start: bool, at: Option<PipAt> },
    /// The site's icon, RGBA, `w` × `h`.
    Favicon { id: u64, w: u32, h: u32, rgba: Vec<u8> },
    /// The page asked to close itself (window.close()).
    CloseRequest(u64),
    /// How many places the text was found.
    Found { id: u64, count: u32 },
    /// A page went full screen or left it.
    Fullscreen(u64, bool),
    /// A page asks to use something: "location", "notifications", "camera", ...
    Permission { id: u64, what: String, origin: String },
    /// 0 alert, 1 confirm, 2 prompt, 3 leave-page confirm.
    Dialog { id: u64, kind: u8, message: String, default_text: String },
    /// The page's process died (or ran out of memory): the tab needs a reload.
    Crashed(u64),
}

impl Ev {
    /// The tab this is about, if it is about one (a popup: the tab that opened it).
    pub fn tab(&self) -> Option<u64> {
        use Ev::*;
        Some(match self {
            Dmabuf { id, .. } => *id,
            Frame(id) | Title(id, _) | Uri(id, _) | SelectClosed(id) | CloseRequest(id) | Fullscreen(id, _) | Crashed(id) => *id,
            Popup { opener, .. } | OpenLink { opener, .. } => *opener,
            PdfReady { origin, .. } => *origin,
            Loading { id, .. } | Nav { id, .. } | Hover { id, .. } | Capture { id, .. } | CaptureFailed { id } | Audio { id, .. } | PwSeen { id, .. } | PwSubmit { id, .. }
            | Spelling { id, .. } | Media { id, .. } | Notify { id, .. } | Select { id, .. } | SiteInfo { id, .. } | SiteCookies { id, .. } | Reader { id, .. }
            | Favicon { id, .. } | Found { id, .. } | Permission { id, .. } | Dialog { id, .. } | Pip { id, .. } | Picked { id, .. } | Cursor { id, .. } => *id,
            _ => return None,
        })
    }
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
    private: bool,
    view: wk::WebView,
    wpe: wp::View,
    toplevel: Option<wp::Toplevel>,
    /// Tabs that share a web process (a page and the windows it opened) have the same one.
    family: u64,
}

impl Host {
    fn private(&self) -> wk::NetworkSession {
        if let Some(s) = self.private_session.borrow().as_ref() {
            return s.clone();
        }
        let s = wk::NetworkSession::new_ephemeral();
        let p = self.prefs.borrow().clone();
        if let Some(cm) = s.cookie_manager() {
            cm.set_accept_policy(match p.cookies {
                0 => wk::CookieAcceptPolicy::Always,
                2 => wk::CookieAcceptPolicy::Never,
                _ => wk::CookieAcceptPolicy::NoThirdParty,
            });
        }
        s.set_itp_enabled(p.tracking);
        attach_downloads(&s, self.ev.clone(), self.downloads.clone(), self.dl_counter.clone());
        *self.private_session.borrow_mut() = Some(s.clone());
        s
    }
}

struct Host {
    asleep: RefCell<HashMap<u64, sleep_engine::Asleep>>,
    tr: RefCell<translate_engine::TrState>,
    display: wp::Display,
    session: wk::NetworkSession,
    tabs: RefCell<HashMap<u64, Tab>>,
    ev: UnboundedSender<Ev>,
    slots: Arc<Mutex<HashMap<u64, Slot>>>,
    next_popup: RefCell<u64>,
    /// Input within the last moment: frames come at the full rate (else half of it).
    interactive: std::cell::Cell<std::time::Instant>,
    menus: RefCell<HashMap<u64, wk::OptionMenu>>,
    /// WebKit's right-click menu over a misspelled word, kept so a suggestion picked in ours runs its item.
    spell_menus: RefCell<HashMap<u64, wk::ContextMenu>>,
    /// The scriptlet scripts in the content manager now (taken out again as a set).
    scriptlets: RefCell<Vec<wk::UserScript>>,
    /// A page made ahead, its web process already started: the next tab is it (starting a web
    /// process is most of the time a new tab takes).
    spare: RefCell<Option<wk::WebView>>,
    dialogs: RefCell<HashMap<u64, wk::ScriptDialog>>,
    permissions: RefCell<HashMap<u64, wk::PermissionRequest>>,
    /// Notifications pages have shown, by our own key, until they close.
    notes: RefCell<HashMap<u64, wk::Notification>>,
    note_counter: std::cell::Cell<u64>,
    /// HTTPS-only: sites let through over plain HTTP this session, and each tab's address that was
    /// upgraded (to offer the plain one if the secure one fails).
    http_ok: RefCell<std::collections::HashSet<String>>,
    upgraded: RefCell<HashMap<u64, String>>,
    /// Sites allowed and blocked notifications, given to each new web process when it asks.
    note_sites: Rc<RefCell<(Vec<String>, Vec<String>)>>,
    prefs: RefCell<EnginePrefs>,
    context: wk::WebContext,
    downloads: Rc<RefCell<HashMap<u64, wk::Download>>>,
    /// The inspector's stylesheet, and the content managers of the inspector views that use it.
    insp_css: RefCell<String>,
    /// The session private tabs use: nothing of it is kept; made when the first is opened.
    private_session: RefCell<Option<wk::NetworkSession>>,
    dl_counter: Rc<std::cell::Cell<u64>>,
    /// The content manager every ordinary tab shares: where the blocker's rules are put.
    ucm: wk::UserContentManager,
    filters: wk::UserContentFilterStore,
    insp_ucms: RefCell<HashMap<u64, wk::UserContentManager>>,
    theme: RefCell<(String, String, String, String)>,
}

/// The engine started early (in main, before the window), taken by the first window.
pub static EARLY: Mutex<Option<(Engine, UnboundedReceiver<Ev>)>> = Mutex::new(None);

/// In megabytes.
fn page_memory_limit() -> u32 {
    let total_mb = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok()))
        .map_or(4096, |kb| kb / 1024);
    (total_mb / 4).clamp(1024, 4096) as u32
}

pub fn start_early() {
    *EARLY.lock().unwrap() = Some(start());
}

pub fn start() -> (Engine, UnboundedReceiver<Ev>) {
    let (tx, rx) = unbounded::<Cmd>();
    let (ev_tx, ev_rx) = unbounded::<Ev>();
    let self_tx = tx.clone();
    let slots: Arc<Mutex<HashMap<u64, Slot>>> = Arc::new(Mutex::new(HashMap::new()));
    let slots2 = slots.clone();
    std::thread::spawn(move || {
        let ctx = glib::MainContext::new();
        let _g = ctx.acquire().ok();
        ctx.with_thread_default(|| {
            UL_CMD.with(|c| *c.borrow_mut() = Some(self_tx.clone()));
            let display: wp::Display = unsafe { from_glib_full(wpe_display_headless_new()) };
            if let Err(e) = DisplayExt::connect(&display) {
                eprintln!("engine: no display: {e}");
                return;
            }
            display.set_primary();
            let hz = crate::screen::monitor_rate();
            if hz > 60 {
                crate::screen::add(&display, hz);
            }
            let home = crate::home_var().unwrap_or_default();
            let data = format!("{home}/.local/share/hyprshell-browser-wpe/data");
            let cache = format!("{home}/.cache/hyprshell-browser-wpe");
            let _ = std::fs::create_dir_all(&data);
            let _ = std::fs::create_dir_all(&cache);
            let session = wk::NetworkSession::new(Some(&data), Some(&cache));
            // Cookies kept on disk: without this WebKit holds them only while it runs, and every
            // start was signed out of every site.
            if let Some(cm) = session.cookie_manager() {
                cm.set_persistent_storage(&format!("{data}/cookies.sqlite"), wk::CookiePersistentStorage::Sqlite);
            }
            if let Some(m) = session.website_data_manager() {
                m.set_favicons_enabled(true);
            }
            // WebKit's browser caches (resources in memory, pages kept for Back and Forward, which then
            // come back at once), let go of as memory gets short.
            let mut mp = wk::MemoryPressureSettings::new();
            // A quarter of the memory for each page before they are made to let things go (a low limit
            // had busy pages throwing away their compiled code every few seconds).
            mp.set_memory_limit(page_memory_limit());
            mp.set_poll_interval(5.0);
            mp.set_conservative_threshold(0.45);
            mp.set_strict_threshold(0.65);
            let context = wk::WebContext::builder().memory_pressure_settings(&mp).build();
            context.set_cache_model(wk::CacheModel::WebBrowser);
            let dls: Rc<RefCell<HashMap<u64, wk::Download>>> = Rc::new(RefCell::new(HashMap::new()));
            let dl_counter = Rc::new(std::cell::Cell::new(0u64));
            attach_downloads(&session, ev_tx.clone(), dls.clone(), dl_counter.clone());
            let note_sites: Rc<RefCell<(Vec<String>, Vec<String>)>> = Rc::new(RefCell::new((vec![], vec![])));
            {
                let ns = note_sites.clone();
                context.connect_initialize_notification_permissions(move |c| set_note_sites(c, &ns.borrow()));
            }
            let host = Rc::new(Host { asleep: RefCell::new(HashMap::new()), tr: RefCell::new(Default::default()), private_session: RefCell::new(None), dl_counter, ucm: wk::UserContentManager::new(), filters: wk::UserContentFilterStore::new(&format!("{data}/filters")), insp_css: RefCell::new(String::new()), insp_ucms: RefCell::new(HashMap::new()), downloads: dls, display, session, tabs: RefCell::new(HashMap::new()), ev: ev_tx, slots: slots2, next_popup: RefCell::new(1 << 40), interactive: std::cell::Cell::new(std::time::Instant::now() - std::time::Duration::from_secs(10)), menus: RefCell::new(HashMap::new()), spell_menus: RefCell::new(HashMap::new()), scriptlets: RefCell::new(vec![]), spare: RefCell::new(None), dialogs: RefCell::new(HashMap::new()), permissions: RefCell::new(HashMap::new()), notes: RefCell::new(HashMap::new()), note_counter: std::cell::Cell::new(0), http_ok: RefCell::new(Default::default()), upgraded: RefCell::new(HashMap::new()), note_sites: note_sites.clone(), prefs: RefCell::new(EnginePrefs::default()), context, theme: RefCell::new(("#201e1d".into(), "#f8f4f4".into(), "#8a8686".into(), "#ff563c".into())) });
            // Login forms: a script in a world of its own, and where its messages arrive.
            {
                let ucm = host.ucm.clone();
                ucm.add_script(&wk::UserScript::for_world(include_str!("passwords.js"), wk::UserContentInjectedFrames::TopFrame, wk::UserScriptInjectionTime::End, "hs-pw", &[], &[]));
                ucm.register_script_message_handler("hsPw", Some("hs-pw"));
                let h = host.clone();
                ucm.connect_script_message_received(Some("hsPw"), move |_m, value| {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&value.to_str()) else { return };
                    let href = v["href"].as_str().unwrap_or("");
                    let clean = |u: &str| u.split('#').next().unwrap_or("").to_string();
                    // Which tab it is: the one showing that address; one that is private is left out.
                    let tabs = h.tabs.borrow();
                    let hits: Vec<(u64, bool)> = tabs.iter().filter(|(_, t)| t.view.uri().is_some_and(|u| clean(&u) == clean(href))).map(|(id, t)| (*id, t.private)).collect();
                    let Some((id, _)) = hits.iter().find(|(_, p)| !*p).copied() else { return };
                    let site = v["site"].as_str().unwrap_or("").to_string();
                    match v["t"].as_str() {
                        Some("seen") => {
                            let _ = h.ev.unbounded_send(Ev::PwSeen { id, site });
                        }
                        Some("submit") => {
                            let _ = h.ev.unbounded_send(Ev::PwSubmit { id, site, user: v["user"].as_str().unwrap_or("").to_string(), pass: v["pass"].as_str().unwrap_or("").to_string() });
                        }
                        _ => {}
                    }
                });
            }
            // Form entries: suggested under fields, and kept when a form sends them.
            {
                let ucm = host.ucm.clone();
                ucm.add_script(&wk::UserScript::for_world(include_str!("forms.js"), wk::UserContentInjectedFrames::AllFrames, wk::UserScriptInjectionTime::End, "hs-forms", &[], &[]));
                ucm.register_script_message_handler_with_reply("hsForms", Some("hs-forms"));
                let h = host.clone();
                ucm.connect_script_message_with_reply_received(Some("hsForms"), move |_m, value, reply| {
                    let v: serde_json::Value = serde_json::from_str(&value.to_str()).unwrap_or_default();
                    let mut answer = String::from("null");
                    match v["t"].as_str() {
                        Some("ask") => {
                            let keys: Vec<String> = v["k"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                            let items = form_suggestions(&keys, v["p"].as_str().unwrap_or(""));
                            let th = h.theme.borrow().clone();
                            answer = serde_json::json!({ "items": items, "theme": [th.0, th.1, th.2, th.3] }).to_string();
                        }
                        Some("save") => {
                            // Not from a private tab (the page's address tells which tab sent it).
                            let href = v["h"].as_str().unwrap_or("");
                            let clean = |u: &str| u.split('#').next().unwrap_or("").to_string();
                            let tabs = h.tabs.borrow();
                            let hits: Vec<bool> = tabs.values().filter(|t| t.view.uri().is_some_and(|u| clean(&u) == clean(href))).map(|t| t.private).collect();
                            if !hits.is_empty() && !hits.iter().any(|p| *p) {
                                let e: Vec<(String, String)> = v["e"].as_array().map(|a| a.iter().filter_map(|x| Some((x[0].as_str()?.to_string(), x[1].as_str()?.to_string()))).collect()).unwrap_or_default();
                                let _ = h.ev.unbounded_send(Ev::FormSave(e));
                            }
                        }
                        _ => {}
                    }
                    if let Some(c) = value.context() {
                        reply.return_value(&wpe_java_script_core::Value::new_string(&c, Some(&answer)));
                    }
                    true
                });
            }
            // Generic element hiding, asked for by the page as its classes and ids appear.
            {
                let ucm = host.ucm.clone();
                ucm.add_script(&wk::UserScript::for_world(include_str!("cosmetic.js"), wk::UserContentInjectedFrames::AllFrames, wk::UserScriptInjectionTime::Start, "hs-cos", &[], &[]));
                ucm.register_script_message_handler_with_reply("hsCos", Some("hs-cos"));
                ucm.connect_script_message_with_reply_received(Some("hsCos"), move |_m, value, reply| {
                    let v: serde_json::Value = serde_json::from_str(&value.to_str()).unwrap_or_default();
                    let keys: Vec<String> = v["k"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                    let href = v["h"].as_str().unwrap_or("");
                    let css = if v["lazy"].as_bool() == Some(true) { lazy_json(href) } else { generic_css(href, &keys) };
                    let ctx = value.context();
                    if let Some(c) = ctx {
                        reply.return_value(&wpe_java_script_core::Value::new_string(&c, Some(&css)));
                    }
                    true
                });
            }
            // What failed to load on a page, for the blocker's count (in a world of its own).
            {
                let ucm = host.ucm.clone();
                ucm.add_script(&wk::UserScript::for_world(include_str!("blocked.js"), wk::UserContentInjectedFrames::TopFrame, wk::UserScriptInjectionTime::Start, "hs-blk", &[], &[]));
                ucm.register_script_message_handler("hsBlk", Some("hs-blk"));
                let h = host.clone();
                ucm.connect_script_message_received(Some("hsBlk"), move |_m, value| {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&value.to_str()) else { return };
                    let url = v["url"].as_str().unwrap_or("").to_string();
                    let page = v["href"].as_str().unwrap_or("").to_string();
                    let _ = h.ev.unbounded_send(Ev::Blocked { page, url });
                });
            }
            // What pages play, for the desktop's media controls: a script in the page's own world (it
            // has to see the handlers the site gives navigator.mediaSession), from the start.
            {
                let ucm = host.ucm.clone();
                ucm.add_script(&wk::UserScript::new(include_str!("media.js"), wk::UserContentInjectedFrames::TopFrame, wk::UserScriptInjectionTime::Start, &[], &[]));
                ucm.register_script_message_handler("hsMedia", None);
                let h = host.clone();
                ucm.connect_script_message_received(Some("hsMedia"), move |_m, value| {
                    let json = value.to_str().to_string();
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) else { return };
                    let clean = |u: &str| u.split('#').next().unwrap_or("").to_string();
                    let href = clean(v["href"].as_str().unwrap_or(""));
                    let tabs = h.tabs.borrow();
                    for (id, t) in tabs.iter() {
                        if t.view.uri().is_some_and(|u| clean(&u) == href) {
                            let _ = h.ev.unbounded_send(Ev::Media { id: *id, json: json.clone() });
                        }
                    }
                });
            }
            translate_engine::register(&host);
            host.ucm.add_script(&wk::UserScript::for_world(sleep_engine::TYPED, wk::UserContentInjectedFrames::TopFrame, wk::UserScriptInjectionTime::Start, "hs-sleep", &[], &[]));
            // The first tab's web process starts now, while the window is still being made.
            make_spare(&host);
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

/// BROWSER_TIMING: when each stage of opening a page happens (wall clock, ms).
pub fn tl(what: &str) {
    if std::env::var_os("BROWSER_TIMING").is_some() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() % 100000;
        eprintln!("TL {t} {what}");
    }
}

const INSPECTOR_MENUS: &str = r#"(() => {
    const H = window.InspectorFrontendHost;
    if (!H || H.__hsMenus) return;
    H.__hsMenus = true;
    H.dispatchEventAsContextMenuEvent = function (ev) {
        const t = ev.target;
        if (!t || !t.dispatchEvent) return;
        t.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, composed: true, clientX: ev.clientX, clientY: ev.clientY, screenX: ev.screenX, screenY: ev.screenY, button: 2 }));
    };
})();"#;

/// A cookie from another browser. `expires`: Unix seconds, 0 for one that ends with the session;
/// `same_site`: -1 not said, 0 none, 1 lax, 2 strict.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportCookie {
    pub domain: String,
    pub name: String,
    pub value: String,
    pub path: String,
    pub expires: i64,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: i8,
}

fn add_cookies(host: &Rc<Host>, list: Vec<ImportCookie>) {
    let Some(cm) = host.session.cookie_manager() else {
        let _ = host.ev.unbounded_send(Ev::CookiesAdded { ok: 0, failed: list.len() });
        return;
    };
    let total = list.len();
    let done = Rc::new(std::cell::Cell::new((0usize, 0usize)));
    if total == 0 {
        let _ = host.ev.unbounded_send(Ev::CookiesAdded { ok: 0, failed: 0 });
        return;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    for c in list {
        let max_age = if c.expires == 0 { -1 } else { (c.expires - now).clamp(1, i32::MAX as i64) as i32 };
        let mut k = soup::Cookie::new(&c.name, &c.value, &c.domain, if c.path.is_empty() { "/" } else { &c.path }, max_age);
        k.set_secure(c.secure);
        k.set_http_only(c.http_only);
        match c.same_site {
            0 => k.set_same_site_policy(soup::SameSitePolicy::None),
            1 => k.set_same_site_policy(soup::SameSitePolicy::Lax),
            2 => k.set_same_site_policy(soup::SameSitePolicy::Strict),
            _ => {}
        }
        let (d, tx) = (done.clone(), host.ev.clone());
        cm.add_cookie(&k, gio::Cancellable::NONE, move |r| {
            let (mut ok, mut bad) = d.get();
            if r.is_ok() { ok += 1 } else { bad += 1 }
            d.set((ok, bad));
            if ok + bad == total {
                let _ = tx.unbounded_send(Ev::CookiesAdded { ok, failed: bad });
            }
        });
    }
}

thread_local! {
    /// What was typed into forms (Cmd::Forms), to suggest from.
    static FORMS: RefCell<Vec<(String, String, u32, u64)>> = const { RefCell::new(vec![]) };
}

/// Suggestions for a field known by `keys` (the most telling first), starting with what is in it.
fn form_suggestions(keys: &[String], typed: &str) -> Vec<String> {
    let t = typed.trim().to_lowercase();
    FORMS.with(|f| {
        let f = f.borrow();
        let mut hits: Vec<(usize, u32, u64, &str)> = f
            .iter()
            .filter_map(|(field, value, uses, last)| {
                let rank = keys.iter().position(|k| k.eq_ignore_ascii_case(field))?;
                (value.to_lowercase().starts_with(&t)).then_some((rank, *uses, *last, value.as_str()))
            })
            .collect();
        hits.sort_by(|a, b| (a.0, b.1, b.2).cmp(&(b.0, a.1, a.2)));
        let mut out: Vec<String> = vec![];
        for h in hits {
            if !out.iter().any(|o| o == h.3) {
                out.push(h.3.to_string());
            }
            if out.len() >= 6 {
                break;
            }
        }
        out
    })
}

thread_local! {
    /// Generic hiding rules by the class or id they need, and the sites hiding is off on.
    static GENERIC: RefCell<(HashMap<String, Vec<String>>, Vec<String>)> = RefCell::new(Default::default());
    /// The generic hiding rules the page looks for itself, with the sites each is not for.
    static LAZY: RefCell<Vec<(String, Vec<String>)>> = const { RefCell::new(vec![]) };
}

/// The rules a page on `href` looks for itself, as a JSON list (none where hiding is off).
fn lazy_json(href: &str) -> String {
    let host = host_of(href);
    let on = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    if GENERIC.with(|g| g.borrow().1.iter().any(|d| on(d))) {
        return "[]".into();
    }
    LAZY.with(|l| {
        let l = l.borrow();
        let list: Vec<&str> = l.iter().filter(|(_, not)| !not.iter().any(|d| on(d))).map(|(s, _)| s.as_str()).collect();
        serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
    })
}

/// The hiding rules a page's classes and ids call for, as a style sheet (each rule on its own: one
/// WebKit cannot read leaves the others standing).
fn generic_css(href: &str, keys: &[String]) -> String {
    let host = host_of(href);
    GENERIC.with(|g| {
        let g = g.borrow();
        if g.1.iter().any(|d| host == *d || host.ends_with(&format!(".{d}"))) {
            return String::new();
        }
        let mut css = String::new();
        for k in keys {
            if let Some(list) = g.0.get(k) {
                for sel in list {
                    css.push_str(sel);
                    css.push_str("{display:none!important}\n");
                }
            }
        }
        css
    })
}

thread_local! {
    /// Sites looked up lately (not asked again for a while).
    static LOOKED_UP: RefCell<std::collections::VecDeque<(String, std::time::Instant)>> = RefCell::new(Default::default());
}

/// A site's address looked up (DNS) ahead of being opened, once in a while at most.
fn prefetch(host: &Rc<Host>, name: &str) {
    if name.is_empty() || !name.contains('.') || name.parse::<std::net::IpAddr>().is_ok() || !host.prefs.borrow().prefetch {
        return;
    }
    let fresh = LOOKED_UP.with(|l| {
        let mut l = l.borrow_mut();
        l.retain(|(_, t)| t.elapsed() < std::time::Duration::from_secs(60));
        if l.iter().any(|(n, _)| n == name) {
            return false;
        }
        l.push_back((name.to_string(), std::time::Instant::now()));
        while l.len() > 128 {
            l.pop_front();
        }
        true
    });
    if fresh {
        host.session.prefetch_dns(name);
    }
}

/// Run `f` once after `d`, on this thread's own main context (not GLib's default one).
/// A spare page made in a moment, when there is none (not at once: the tab just opened goes first).
fn spare_later(host: &Rc<Host>) {
    let h = host.clone();
    after(std::time::Duration::from_millis(1500), move || {
        make_spare(&h);
    });
}

fn make_spare(h: &Rc<Host>) {
    if h.spare.borrow().is_some() || std::env::var_os("BROWSER_NO_SPARE").is_some() {
        return;
    }
    let v = tab_view(h, None, Some(&h.ucm), &h.session);
    // Its web process started without loading anything (a load would be a step Back to).
    v.evaluate_javascript("0", None, None, gio::Cancellable::NONE, |_| {});
    *h.spare.borrow_mut() = Some(v);
}

thread_local! {
    /// Tabs just given a new size, with the newest asked for since.
    static RESIZING: RefCell<HashMap<u64, Option<(i32, i32, f64)>>> = RefCell::new(HashMap::new());
}

fn resize(host: &Rc<Host>, id: u64, w: i32, h: i32, scale: f64) {
    let tl = host.tabs.borrow().get(&id).and_then(|t| t.toplevel.clone());
    if let Some(tl) = tl {
        if (tl.scale() - scale).abs() > 1e-6 {
            tl.scale_changed(scale);
        }
        tl.resize(w.max(1), h.max(1));
    }
}

fn resize_later(host: Rc<Host>, id: u64) {
    after(std::time::Duration::from_millis(50), move || {
        match RESIZING.with(|m| m.borrow_mut().get_mut(&id).and_then(Option::take)) {
            Some((w, h, scale)) => {
                resize(&host, id, w, h, scale);
                resize_later(host, id);
            }
            None => {
                RESIZING.with(|m| m.borrow_mut().remove(&id));
            }
        }
    });
}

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
        // The X byte of each pixel becomes opaque (a word at a time, which the compiler vectorises).
        for px in data.chunks_exact_mut(4096) {
            for wd in px.chunks_exact_mut(4) {
                wd[3] = 255;
            }
        }
        let tail = data.len() - data.len() % 4096;
        for wd in data[tail..].chunks_exact_mut(4) {
            wd[3] = 255;
        }
        if let Some(slot) = host.slots.lock().unwrap().get(&id).cloned() {
            *slot.lock().unwrap() = Some(Frame { w, h, data });
        }
        let _ = host.ev.unbounded_send(Ev::Frame(id));
    }
}

/// The page's icon, once WebKit has it (it loads after the page does, so a few tries).
fn fetch_favicon(host: &Rc<Host>, id: u64, uri: String) {
    if !uri.starts_with("http") {
        return;
    }
    let Some(db) = host.session.website_data_manager().and_then(|m| m.favicon_database()) else { return };
    let tx = host.ev.clone();
    glib::MainContext::ref_thread_default().spawn_local(async move {
        for wait in [300u32, 1200, 3500, 8000] {
            glib::timeout_future(std::time::Duration::from_millis(wait as u64)).await;
            let Ok(list) = db.page_icons_future(&uri).await else { continue };
            // The largest up to 128 px, else the smallest there is.
            let mut best: Option<wk::Image> = None;
            for i in 0..list.length() {
                if let Some(img) = list.get(i) {
                    let better = match &best {
                        None => true,
                        Some(b) => {
                            let (w, bw) = (img.width(), b.width());
                            if bw > 128 { w < bw } else if w <= 128 { w > bw } else { false }
                        }
                    };
                    if better {
                        best = Some(img);
                    }
                }
            }
            if let Some(img) = best {
                if let Some(bytes) = img.as_bytes() {
                    let (w, h, stride) = (img.width().max(0) as usize, img.height().max(0) as usize, img.stride() as usize);
                    let mut rgba = Vec::with_capacity(w * h * 4);
                    for y in 0..h {
                        for x in 0..w {
                            let o = y * stride + x * 4;
                            if o + 3 < bytes.len() {
                                // RGBA, premultiplied.
                                let (r, g, b, a) = (bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]);
                                let un = |c: u8| if a == 0 || a == 255 { c } else { ((c as u32 * 255) / a as u32).min(255) as u8 };
                                rgba.extend_from_slice(&[un(r), un(g), un(b), a]);
                            }
                        }
                    }
                    let _ = tx.unbounded_send(Ev::Favicon { id, w: w as u32, h: h as u32, rgba });
                    return;
                }
            }
        }
    });
}

/// A page the browser writes itself when a load fails.
fn error_page(theme: &(String, String, String, String), title: &str, detail: &str, uri: &str) -> String {
    let (ground, ink, ink3, accent) = theme;
    let esc = |x: &str| x.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<!doctype html><meta charset=utf-8><title>{t}</title>
<style>html,body{{height:100%;margin:0;background:{ground};color:{ink};font-family:Inter,system-ui,sans-serif}}
body{{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;text-align:center;padding:0 24px}}
h1{{font-size:24px;font-weight:600;margin:0}}p{{margin:0;color:{ink3};max-width:520px;line-height:1.5}}
code{{color:{ink};word-break:break-all}}
button{{margin-top:14px;height:38px;padding:0 22px;border:0;border-radius:19px;background:{accent};color:{ground};font:inherit;font-weight:600;cursor:pointer}}</style>
<h1>{t}</h1><p>{d}</p><p><code>{u}</code></p><button onclick="location.href='{ju}'">Try again</button>"#,
        t = esc(title),
        d = esc(detail),
        u = esc(uri),
        ju = uri.replace('\'', "%27").replace('\\', "%5C"),
    )
}

/// Whether GStreamer can make an audio sink (what every page with media asks for first).
/// What the first page needs found out (fonts, whether media can play), started now, beside the
/// window's own start, so it is known by the time the engine asks.
pub fn warm_up() {
    std::thread::spawn(|| {
        system_fonts();
    });
    std::thread::spawn(|| {
        media_ok();
    });
}

fn media_ok() -> bool {
    use std::sync::OnceLock;
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| std::process::Command::new("gst-inspect-1.0").arg("autoaudiosink").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false))
}

/// Downloads started in this session: where they go, and the events the list in the window follows.
/// Set just before a PDF response is turned into a download: the tab and address it belongs to.
static PDF_NEXT: Mutex<Option<(u64, String)>> = Mutex::new(None);

fn pdf_cache_dir() -> std::path::PathBuf {
    let home = crate::home_var().unwrap_or_default();
    std::path::Path::new(&home).join(".cache/hyprshell/pdf")
}

fn attach_downloads(session: &wk::NetworkSession, ev: UnboundedSender<Ev>, dls: Rc<RefCell<HashMap<u64, wk::Download>>>, counter: Rc<std::cell::Cell<u64>>) {
    session.connect_download_started(move |_s, download| {
        counter.set(counter.get() + 1);
        let did = counter.get();
        dls.borrow_mut().insert(did, download.clone());
        // A PDF for the viewer goes to the cache, not to Downloads, and is not listed.
        if let Some((origin, uri)) = PDF_NEXT.lock().unwrap().take() {
            let path = Rc::new(RefCell::new(String::new()));
            let p1 = path.clone();
            download.connect_decide_destination(move |d, suggested| {
                let dir = pdf_cache_dir();
                let _ = std::fs::create_dir_all(&dir);
                // Old ones go: a week is plenty.
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for e in rd.flatten() {
                        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > std::time::Duration::from_secs(7 * 86400)) {
                            let _ = std::fs::remove_file(e.path());
                        }
                    }
                }
                let name = if suggested.is_empty() { "document.pdf".to_string() } else { suggested.replace('/', "_") };
                let dest = dir.join(format!("{did}-{name}"));
                *p1.borrow_mut() = dest.to_string_lossy().to_string();
                d.set_destination(&dest.to_string_lossy());
                true
            });
            let (e, dls2) = (ev.clone(), dls.clone());
            download.connect_finished(move |_d| {
                dls2.borrow_mut().remove(&did);
                let _ = e.unbounded_send(Ev::PdfReady { origin, path: path.borrow().clone(), uri: uri.clone() });
            });
            let dls3 = dls.clone();
            download.connect_failed(move |_d, _err| {
                dls3.borrow_mut().remove(&did);
            });
            return;
        }
        download.connect_decide_destination(|d, suggested| {
            let dir = {
                let d = DOWNLOADS.read().unwrap().clone();
                if d.is_empty() { format!("{}/Downloads", crate::home_var().unwrap_or_default()) } else { d }
            };
            let _ = std::fs::create_dir_all(&dir);
            let name = if suggested.is_empty() { "download".to_string() } else { suggested.replace('/', "_") };
            let mut path = std::path::PathBuf::from(&dir).join(&name);
            let mut n = 1;
            while path.exists() {
                let (stem, ext) = match name.rsplit_once('.') {
                    Some((s, e)) => (s.to_string(), format!(".{e}")),
                    None => (name.clone(), String::new()),
                };
                path = std::path::PathBuf::from(&dir).join(format!("{stem} ({n}){ext}"));
                n += 1;
            }
            d.set_destination(&path.to_string_lossy());
            true
        });
        let e1 = ev.clone();
        download.connect_created_destination(move |_d, dest| {
            let _ = e1.unbounded_send(Ev::DlStart { id: did, name: dest.rsplit('/').next().unwrap_or("").to_string(), path: dest.to_string() });
        });
        let e_p = ev.clone();
        download.connect_received_data(move |d, _len| {
            let total = d.response().map(|r| r.content_length()).unwrap_or(0);
            let _ = e_p.unbounded_send(Ev::DlProgress { id: did, got: d.received_data_length(), total });
        });
        let e2 = ev.clone();
        let dls2 = dls.clone();
        download.connect_finished(move |_d| {
            dls2.borrow_mut().remove(&did);
            let _ = e2.unbounded_send(Ev::DlEnd { id: did, ok: true, why: String::new() });
        });
        let e3 = ev.clone();
        download.connect_failed(move |_d, err| {
            let _ = e3.unbounded_send(Ev::DlEnd { id: did, ok: false, why: err.to_string() });
        });
    });

}

/// The tab's web process ends with it, and its memory is free at once (WebKit would keep it by for
/// another page), unless a window it opened, or its opener, lives in it too.
fn end_process(host: &Rc<Host>, id: u64) {
    let view = {
        let tabs = host.tabs.borrow();
        let Some(t) = tabs.get(&id) else { return };
        if tabs.iter().any(|(k, o)| *k != id && o.family == t.family) {
            return;
        }
        t.view.clone()
    };
    view.terminate_web_process();
}

fn tab_view(host: &Rc<Host>, related: Option<&wk::WebView>, ucm: Option<&wk::UserContentManager>, session: &wk::NetworkSession) -> wk::WebView {
    let mut b = glib::Object::builder::<wk::WebView>().property("network-session", session).property("web-context", &host.context).property("display", &host.display);
    if let Some(r) = related {
        b = b.property("related-view", r);
    }
    if let Some(u) = ucm {
        b = b.property("user-content-manager", u);
    }
    // The settings object goes in before the page exists: with the media plugins missing the web
    // process dies as soon as anything looks at media.
    let st = wk::Settings::new();
    apply_settings(&st, &host.prefs.borrow());
    b = b.property("settings", &st);
    if !media_ok() {
        let _ = host.ev.unbounded_send(Ev::MediaOff);
    }
    let view = b.build();
    view.set_zoom_level(host.prefs.borrow().zoom);
    view
}

// ── the pointer's shape ─────────────────────────────────────────────────
//
// WebKit tells its view which cursor the page wants (CSS `cursor`, a link's hand, text's I-beam); a
// headless view does nothing with it. Its class is given a function of ours that sends it on.

thread_local! {
    /// Each view (by its address) and its tab; and where to tell the shapes.
    static CURSOR_VIEWS: RefCell<HashMap<usize, u64>> = RefCell::new(HashMap::new());
    static CURSOR_TX: RefCell<Option<UnboundedSender<Ev>>> = const { RefCell::new(None) };
}

unsafe extern "C" fn cursor_from_name(view: *mut wp::ffi::WPEView, name: *const std::os::raw::c_char) {
    if name.is_null() {
        return;
    }
    let name = std::ffi::CStr::from_ptr(name).to_string_lossy().to_string();
    let Some(id) = CURSOR_VIEWS.with(|m| m.borrow().get(&(view as usize)).copied()) else { return };
    CURSOR_TX.with(|t| {
        if let Some(tx) = t.borrow().as_ref() {
            let _ = tx.unbounded_send(Ev::Cursor { id, name });
        }
    });
}

// ── frames as they are ──────────────────────────────────────────────────
//
// The view's class is given a render_buffer of ours. For the tab its window shows, WebKit's buffer (a
// dmabuf, drawn on the GPU) goes to the window to put on the screen as it is, under the window's own
// drawing: nothing is copied. WebKit is told the frame is done when the compositor asks for the next
// one, and has the buffer back when the compositor is done with it. Every other view (or a buffer in
// memory, drawing on the CPU) goes the headless view's own way, as pixels.

type RenderFn = unsafe extern "C" fn(*mut wp::ffi::WPEView, *mut wp::ffi::WPEBuffer, *const wp::ffi::WPERectangle, std::os::raw::c_uint, *mut *mut glib::ffi::GError) -> glib::ffi::gboolean;

struct Held {
    view: wp::View,
    buf: wp::Buffer,
    rendered: bool,
}

thread_local! {
    /// Views (by address): their tab, and whether its frames go as they are.
    static UL_VIEWS: RefCell<HashMap<usize, (u64, bool)>> = RefCell::new(HashMap::new());
    static UL_ORIG: std::cell::Cell<Option<RenderFn>> = const { std::cell::Cell::new(None) };
    static UL_HELD: RefCell<HashMap<u64, Held>> = RefCell::new(HashMap::new());
    /// Each tab's newest picture shown as it is.
    static SHOWN: RefCell<HashMap<u64, wp::Buffer>> = RefCell::new(HashMap::new());
    static UL_NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    static UL_CMD: RefCell<Option<UnboundedSender<Cmd>>> = const { RefCell::new(None) };
}

unsafe extern "C" fn render_buffer_hook(view: *mut wp::ffi::WPEView, buffer: *mut wp::ffi::WPEBuffer, damage: *const wp::ffi::WPERectangle, n: std::os::raw::c_uint, err: *mut *mut glib::ffi::GError) -> glib::ffi::gboolean {
    use glib::translate::from_glib_none;
    let on = UL_VIEWS.with(|m| m.borrow().get(&(view as usize)).copied());
    let tx = UL_CMD.with(|c| c.borrow().clone());
    let ev = CURSOR_TX.with(|t| t.borrow().clone());
    if let (Some((id, true)), Some(tx), Some(ev)) = (on, tx, ev) {
        let buf: wp::Buffer = from_glib_none(buffer);
        if let Some(d) = buf.downcast_ref::<wp::BufferDMABuf>() {
            let mut planes = vec![];
            let mut ok = true;
            for i in 0..d.n_planes() {
                let fd = libc::dup(d.fd(i));
                if fd < 0 {
                    ok = false;
                    break;
                }
                planes.push((<std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd), d.offset(i), d.stride(i)));
            }
            if ok && !planes.is_empty() {
                // Which buffer: its address, and the file under its first plane (an address can be reused).
                let mut st: libc::stat = std::mem::zeroed();
                libc::fstat(std::os::fd::AsRawFd::as_raw_fd(&planes[0].0), &mut st);
                let (w, h) = (buf.width() as u32, buf.height() as u32);
                let key = (buffer as u64) ^ (st.st_ino as u64).rotate_left(29) ^ ((w as u64) << 48) ^ ((h as u64) << 32);
                let token = UL_NEXT.with(|c| { let t = c.get(); c.set(t + 1); t });
                let wview: wp::View = from_glib_none(view);
                UL_HELD.with(|m| m.borrow_mut().insert(token, Held { view: wview, buf: buf.clone(), rendered: false }));
                let frame = DmaFrame {
                    w, h, format: d.format(), modifier: d.modifier(), planes, key,
                    presented: UlSignal { tx: tx.clone(), token, released: false, sent: false },
                    released: UlSignal { tx, token, released: true, sent: false },
                };
                let _ = ev.unbounded_send(Ev::Dmabuf { id, frame });
                return glib::ffi::GTRUE;
            }
        }
    }
    match UL_ORIG.with(|o| o.get()) {
        Some(f) => f(view, buffer, damage, n, err),
        None => glib::ffi::GFALSE,
    }
}

/// The compositor showed the frame: WebKit may make the next one.
fn ul_presented(token: u64) {
    let h = UL_HELD.with(|m| m.borrow_mut().get_mut(&token).filter(|h| !h.rendered).map(|h| { h.rendered = true; (h.view.clone(), h.buf.clone()) }));
    if let Some((v, b)) = h {
        v.buffer_rendered(&b);
    }
}

/// The compositor is done with the buffer: WebKit has it back (told it was shown first, if not yet).
fn ul_released(token: u64) {
    let Some(h) = UL_HELD.with(|m| m.borrow_mut().remove(&token)) else { return };
    if !h.rendered {
        h.view.buffer_rendered(&h.buf);
    }
    h.view.buffer_released(&h.buf);
}

fn ul_watch(id: u64, wpe: &wp::View) {
    use glib::translate::ToGlibPtr;
    let ptr: *mut wp::ffi::WPEView = wpe.to_glib_none().0;
    UL_VIEWS.with(|m| m.borrow_mut().insert(ptr as usize, (id, false)));
    unsafe {
        let inst = ptr as *mut glib::gobject_ffi::GTypeInstance;
        let klass = (*inst).g_class as *mut wp::ffi::WPEViewClass;
        if !klass.is_null() && (*klass).render_buffer != Some(render_buffer_hook) {
            UL_ORIG.with(|o| o.set((*klass).render_buffer));
            (*klass).render_buffer = Some(render_buffer_hook);
        }
    }
}

/// Whether the tab's frames go as they are (and when its last pixels were taken, then: a copy now
/// and then is kept for its thumbnail).
fn ul_on(id: u64) -> bool {
    UL_VIEWS.with(|m| m.borrow().values().any(|(i, on)| *i == id && *on))
}

/// The view's class sends the shapes on (once for the class), and this view is known as the tab's.
fn watch_cursor(host: &Rc<Host>, id: u64, wpe: &wp::View) {
    use glib::translate::ToGlibPtr;
    CURSOR_TX.with(|t| {
        if t.borrow().is_none() {
            *t.borrow_mut() = Some(host.ev.clone());
        }
    });
    let ptr: *mut wp::ffi::WPEView = wpe.to_glib_none().0;
    CURSOR_VIEWS.with(|m| m.borrow_mut().insert(ptr as usize, id));
    ul_watch(id, wpe);
    unsafe {
        let inst = ptr as *mut glib::gobject_ffi::GTypeInstance;
        let klass = (*inst).g_class as *mut wp::ffi::WPEViewClass;
        if !klass.is_null() && (*klass).set_cursor_from_name != Some(cursor_from_name) {
            (*klass).set_cursor_from_name = Some(cursor_from_name);
        }
    }
    // Forgotten with the view.
    wpe.connect_destroy_notify_cursor(ptr as usize);
}

trait ForgetCursor {
    fn connect_destroy_notify_cursor(&self, key: usize);
}

impl ForgetCursor for wp::View {
    fn connect_destroy_notify_cursor(&self, key: usize) {
        use glib::prelude::ObjectExt;
        // Run when the view is finalized: it is no longer the tab's.
        unsafe {
            self.set_data("hs-cursor-key", ForgetOnDrop(key));
        }
    }
}

struct ForgetOnDrop(usize);
impl Drop for ForgetOnDrop {
    fn drop(&mut self) {
        let k = self.0;
        let _ = CURSOR_VIEWS.try_with(|m| m.borrow_mut().remove(&k));
        let _ = UL_VIEWS.try_with(|m| m.borrow_mut().remove(&k));
    }
}

fn wire(host: &Rc<Host>, id: u64, view: &wk::WebView, private: bool) -> Tab {
    let wpe = view.wpe_view().expect("a WPE view");
    watch_cursor(host, id, &wpe);
    let toplevel = wpe.toplevel();
    if let Some(t) = &toplevel {
        crate::screen::place(t);
    }
    // Pixels: at most a copy every 16 ms, always of the newest frame, so a page that paints
    // faster than the screen (or never stops animating) costs what the screen can show.
    {
        let h = host.clone();
        let latest: Rc<RefCell<Option<wp::Buffer>>> = Rc::new(RefCell::new(None));
        let scheduled = Rc::new(std::cell::Cell::new(false));
        let last = Rc::new(std::cell::Cell::new(std::time::Instant::now() - std::time::Duration::from_millis(100)));
        wpe.connect_buffer_rendered(move |_v, buf| {
            // Shown as it is: nothing is copied. (A copy, even one a second, is the whole page read
            // back from the graphics card with input waiting meanwhile.) The newest is only
            // remembered, and copied when the tab stops being shown so: for its thumbnail, and as
            // it was.
            if ul_on(id) {
                SHOWN.with(|m| m.borrow_mut().insert(id, buf.clone()));
                return;
            }
            *latest.borrow_mut() = Some(buf.clone());
            if scheduled.get() {
                return;
            }
            scheduled.set(true);
            let every = if h.interactive.get().elapsed() < std::time::Duration::from_millis(900) { 16 } else { 33 };
            let wait = std::time::Duration::from_millis(every).saturating_sub(last.get().elapsed());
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
        view.connect_is_playing_audio_notify({
            let tx = tx.clone();
            move |v| {
                let _ = tx.unbounded_send(Ev::Audio { id, playing: v.is_playing_audio() });
            }
        });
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
        let hh = host.clone();
        view.connect_is_loading_notify(move |v| {
            if !v.is_loading() {
                fetch_favicon(&hh, id, v.uri().map(|u| u.to_string()).unwrap_or_default());
            }
            let _ = tx.unbounded_send(Ev::Loading { id, loading: v.is_loading(), progress: v.estimated_load_progress() });
            let _ = tx.unbounded_send(Ev::Nav { id, back: v.can_go_back(), forward: v.can_go_forward() });
        });
        // WebKit's own right-click menu is never shown (the window draws its own), but over a misspelled
        // word it holds the suggestions: they are passed on, and the menu kept to run the one picked.
        let h = host.clone();
        view.connect_context_menu(move |_v, menu, _hit| {
            use wk::ContextMenuAction as A;
            if std::env::var("BROWSER_DEBUG").is_ok() {
                eprintln!("context menu: {:?}", menu.items().iter().map(|it| (it.stock_action(), it.title().map(|t| t.to_string()))).collect::<Vec<_>>());
            }
            let mut guesses = vec![];
            let mut misspelled = false;
            for it in menu.items() {
                match it.stock_action() {
                    A::SpellingGuess => {
                        misspelled = true;
                        if let Some(t) = it.title() {
                            guesses.push(t.to_string());
                        }
                    }
                    A::NoGuessesFound | A::IgnoreSpelling | A::LearnSpelling => misspelled = true,
                    _ => {}
                }
            }
            if misspelled {
                h.spell_menus.borrow_mut().insert(id, menu.clone());
            } else {
                h.spell_menus.borrow_mut().remove(&id);
            }
            let _ = h.ev.unbounded_send(Ev::Spelling { id, misspelled, guesses });
            true
        });
        let h = host.clone();
        // HTTPS-only, for what the page itself goes to (a link, a redirect): this is said for the page
        // and never for its frames. The plain request has gone out by now; its page is not shown.
        let hu = host.clone();
        let t0 = Rc::new(std::cell::Cell::new(std::time::Instant::now()));
        let timing = std::env::var_os("BROWSER_TIMING").is_some();
        if timing {
            let t1 = t0.clone();
            view.connect_is_loading_notify(move |v| {
                if !v.is_loading() {
                    eprintln!("timing finished {} ms {}", t1.get().elapsed().as_millis(), v.uri().unwrap_or_default());
                }
            });
            let t2 = t0.clone();
            if let Some(w) = view.wpe_view() {
                let painted = Rc::new(std::cell::Cell::new(false));
                let (t3, p2) = (t2.clone(), painted.clone());
                view.connect_load_changed(move |_v, ev| {
                    if ev != wk::LoadEvent::Started { tl(&format!("load {ev:?}")); }
                    if ev == wk::LoadEvent::Started {
                        tl("load started");
                        t3.set(std::time::Instant::now());
                        p2.set(false);
                    }
                });
                w.connect_buffer_rendered(move |_w, _b| {
                    if !painted.get() {
                        painted.set(true);
                        tl("first frame");
                        eprintln!("timing first-frame {} ms", t2.get().elapsed().as_millis());
                    }
                });
            }
        }
        view.connect_load_changed(move |v, ev| {
            if !matches!(ev, wk::LoadEvent::Started | wk::LoadEvent::Redirected) {
                // The secure page has started to arrive: the upgrade worked. (Not on Finished: a
                // load stopped for the upgrade says so too, with the secure address already shown.)
                if ev == wk::LoadEvent::Committed && v.uri().is_some_and(|u| u.starts_with("https://")) {
                    hu.upgraded.borrow_mut().remove(&id);
                }
                return;
            }
            let Some(uri) = v.uri().map(|u| u.to_string()) else { return };
            // The page's own scripts, as the site is allowed them: set before the page is parsed (the
            // browser's own, in worlds of their own, still run).
            if let Some(st) = v.settings() {
                let js = js_for(&hu.prefs.borrow(), &uri);
                if st.enables_javascript_markup() != js {
                    st.set_enable_javascript_markup(js);
                }
            }
            if uri.contains(ALLOW_HTTP) {
                hu.http_ok.borrow_mut().insert(host_of(&uri));
                return;
            }
            // Upgraded, and the site sends it straight back to plain HTTP: it has no HTTPS to give
            // (upgrading again would go round for ever).
            let came_back = uri.starts_with("http://") && hu.upgraded.borrow().get(&id).is_some_and(|u| host_of(u) == host_of(&uri));
            if came_back {
                let secure = format!("https://{}", &uri["http://".len()..]);
                if let Some(page) = no_https_page(&hu, id, &secure) {
                    v.stop_loading();
                    v.load_alternate_html(&page, &secure, None);
                }
                return;
            }
            let up = upgrade_for(&hu, id, &uri);
            if up != uri {
                v.stop_loading();
                v.load_uri(&up);
            }
        });
        view.connect_load_failed(move |v, _ev, uri, err| {
            // Stopping a load, or a page replacing it, is not a failure to show.
            if std::env::var_os("BROWSER_DEBUG").is_some() {
                eprintln!("load failed {uri}: {}", err.message());
            }
            if err.matches(wk::NetworkError::Cancelled) || err.matches(wk::PolicyError::FrameLoadInterruptedByPolicyChange) {
                return false;
            }
            // A site's service worker starting up as the page is asked for (YouTube's, the first visit
            // after the browser starts): WebKit drops the request it preloaded for it. Asked again it
            // loads, so it is asked again, once, instead of showing an error.
            if err.message().to_ascii_lowercase().contains("preloader") {
                thread_local! {
                    static RETRIED: RefCell<HashMap<u64, std::time::Instant>> = RefCell::new(HashMap::new());
                }
                let again = RETRIED.with(|r| {
                    let mut r = r.borrow_mut();
                    let fresh = r.get(&id).map_or(true, |t| t.elapsed() > std::time::Duration::from_secs(10));
                    if fresh {
                        r.insert(id, std::time::Instant::now());
                    }
                    fresh
                });
                if again {
                    // Past the worker: from the site itself (a hard reload), a moment later.
                    let v = v.clone();
                    // (On this thread's own loop: the engine's; a plain timeout would wait on one that never runs.)
                    glib::MainContext::ref_thread_default().spawn_local(async move {
                        glib::timeout_future(std::time::Duration::from_millis(300)).await;
                        if std::env::var_os("BROWSER_DEBUG").is_some() {
                            eprintln!("preloader retry: view at {:?}", v.uri());
                        }
                        v.reload_bypass_cache()
                    });
                    return true;
                }
            }
            if let Some(page) = no_https_page(&h, id, uri) {
                v.load_alternate_html(&page, uri, None);
                return true;
            }
            let page = error_page(&h.theme.borrow(), "This page can't be opened", err.message(), uri);
            v.load_alternate_html(&page, uri, None);
            true
        });
        let h = host.clone();
        view.connect_load_failed_with_tls_errors(move |v, uri, _cert, _errs| {
            if let Some(page) = no_https_page(&h, id, uri) {
                v.load_alternate_html(&page, uri, None);
                return true;
            }
            let page = error_page(&h.theme.borrow(), "The connection isn't private", "The site's certificate can't be trusted, so the page was not opened.", uri);
            v.load_alternate_html(&page, uri, None);
            true
        });
        let tx0 = host.ev.clone();
        view.connect_close(move |_| {
            let _ = tx0.unbounded_send(Ev::CloseRequest(id));
        });
        let tx0 = host.ev.clone();
        view.connect_enter_fullscreen(move |_| {
            let _ = tx0.unbounded_send(Ev::Fullscreen(id, true));
            true
        });
        let tx0 = host.ev.clone();
        view.connect_leave_fullscreen(move |_| {
            let _ = tx0.unbounded_send(Ev::Fullscreen(id, false));
            true
        });
        // <input type=file>: the shell's own file picker.
        view.connect_run_file_chooser(|_v, req| {
            let req = req.clone();
            let multiple = req.selects_multiple();
            let (tx, rx) = futures::channel::oneshot::channel::<Vec<String>>();
            std::thread::spawn(move || {
                let mut cmd = std::process::Command::new(crate::engine::shell_app("hyprshell-files"));
                cmd.arg("--pick");
                if multiple {
                    cmd.arg("--multiple");
                }
                let out = cmd.output().ok().filter(|o| o.status.success());
                let paths = out.map(|o| picked_paths(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default();
                let _ = tx.send(paths);
            });
            glib::MainContext::ref_thread_default().spawn_local(async move {
                match rx.await {
                    Ok(paths) if !paths.is_empty() => {
                        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
                        req.select_files(&refs);
                    }
                    _ => req.cancel(),
                }
            });
            true
        });
        // A page's notification: shown on the desktop by the window (main.rs), kept here for its click.
        let h = host.clone();
        view.connect_show_notification(move |v, n| {
            let key = h.note_counter.get() + 1;
            h.note_counter.set(key);
            h.notes.borrow_mut().insert(key, n.clone());
            let tx = h.ev.clone();
            let h2 = h.clone();
            n.connect_closed(move |_n| {
                h2.notes.borrow_mut().remove(&key);
                let _ = tx.unbounded_send(Ev::NoteGone(key));
            });
            let s = |o: Option<glib::GString>| o.map(|g| g.to_string()).unwrap_or_default();
            let _ = h.ev.unbounded_send(Ev::Notify { id, key, title: s(n.title()), body: s(n.body()), tag: s(n.tag()), uri: s(v.uri()) });
            true
        });
        // A page asks to use location, notifications, the camera...: the window asks the person.
        let h = host.clone();
        view.connect_permission_request(move |_v, req| {
            use wpe_webkit::PermissionRequestExt;
            let what = if req.is::<wk::GeolocationPermissionRequest>() {
                "your location"
            } else if req.is::<wk::NotificationPermissionRequest>() {
                "send notifications"
            } else if req.is::<wk::UserMediaPermissionRequest>() {
                "your camera or microphone"
            } else {
                req.deny();
                return true;
            };
            h.permissions.borrow_mut().insert(id, req.clone());
            let _ = h.ev.unbounded_send(Ev::Permission { id, what: what.to_string(), origin: String::new() });
            true
        });
        if let Some(fc) = view.find_controller() {
            let tx0 = host.ev.clone();
            fc.connect_counted_matches(move |_c, n| {
                let _ = tx0.unbounded_send(Ev::Found { id, count: n });
            });
            let tx0 = host.ev.clone();
            fc.connect_failed_to_find_text(move |_c| {
                let _ = tx0.unbounded_send(Ev::Found { id, count: 0 });
            });
        }
        // A file the engine cannot show, or one the site marks as an attachment, is a download.
        let h = host.clone();
        view.connect_decide_policy(move |v, decision, kind| {
            use wpe_webkit::PolicyDecisionType as K;
            // A link clicked with Ctrl or the middle button opens in a tab, with Shift in a window,
            // as the browser does it (the page stays as it is).
            if matches!(kind, K::NavigationAction | K::NewWindowAction) {
                if let Some(mut act) = decision.downcast_ref::<wk::NavigationPolicyDecision>().and_then(|d| d.navigation_action()) {
                    if act.navigation_type() == wk::NavigationType::LinkClicked {
                        let m = act.modifiers();
                        let ctrl = m & (wp::Modifiers::KEYBOARD_CONTROL.bits() | wp::Modifiers::KEYBOARD_META.bits()) != 0;
                        let shift = m & wp::Modifiers::KEYBOARD_SHIFT.bits() != 0;
                        let middle = act.mouse_button() == 2;
                        let uri = act.request().and_then(|r| r.uri()).map(|u| u.to_string()).unwrap_or_default();
                        if (ctrl || shift || middle) && !uri.is_empty() && !uri.starts_with("javascript:") {
                            decision.ignore();
                            let _ = h.ev.unbounded_send(Ev::OpenLink { opener: id, url: uri, window: shift && !ctrl && !middle });
                            return true;
                        }
                    }
                }
            }
            // A page opened with tracking tags on its address opens without them (plain GETs only:
            // a form's POST is left as it is).
            if kind == K::NavigationAction && h.prefs.borrow().strip_tracking {
                if let Some(mut act) = decision.downcast_ref::<wk::NavigationPolicyDecision>().and_then(|d| d.navigation_action()) {
                    if let Some(req) = act.request() {
                        let uri = req.uri().map(|u| u.to_string()).unwrap_or_default();
                        let get = req.http_method().map_or(true, |m| m.eq_ignore_ascii_case("GET"));
                        let clean = strip_tracking(&uri);
                        if get && clean != uri {
                            decision.ignore();
                            v.load_uri(&clean);
                            return true;
                        }
                    }
                }
                return false;
            }
            if kind != K::Response {
                return false;
            }
            let Some(resp) = decision.downcast_ref::<wk::ResponsePolicyDecision>() else { return false };
            let attachment = resp
                .response()
                .and_then(|r| r.http_headers())
                .and_then(|h| h.one("Content-Disposition").map(|v| v.to_ascii_lowercase()))
                .is_some_and(|v| v.trim_start().starts_with("attachment"));
            let is_pdf = resp.response().and_then(|r| r.mime_type()).is_some_and(|m| matches!(m.to_ascii_lowercase().as_str(), "application/pdf" | "application/x-pdf"));
            if is_pdf && !attachment {
                // Shown in the browser's own viewer, once it is here.
                let uri = resp.request().and_then(|r| r.uri()).map(|u| u.to_string()).unwrap_or_default();
                *PDF_NEXT.lock().unwrap() = Some((id, uri));
                decision.download();
                return true;
            }
            // A page, whatever WebKit makes of how it came (YouTube's comes from its service worker
            // with no type, and was saved as a download instead of shown): shown, unless the site
            // says it is a file.
            let mime = resp.response().and_then(|r| r.mime_type()).map(|m| m.to_ascii_lowercase()).unwrap_or_default();
            if std::env::var_os("BROWSER_DEBUG").is_some() {
                eprintln!("response {} mime={mime:?} supported={} attachment={attachment}", resp.request().and_then(|r| r.uri()).unwrap_or_default(), resp.is_mime_type_supported());
            }
            let page_like = mime.is_empty() || mime.starts_with("text/") || mime.contains("html") || mime.contains("xml") || mime.contains("json") || mime.contains("javascript");
            if !attachment && page_like && !resp.is_mime_type_supported() {
                decision.use_();
                return true;
            }
            if attachment || !resp.is_mime_type_supported() {
                // Nothing to save: an empty answer (204, 205, no body), or one that failed. Sites send
                // these as they go (YouTube did on every visit), and each became an empty "download".
                let r = resp.response();
                let status = r.as_ref().map(|r| r.status_code()).unwrap_or(200);
                let empty = status == 204 || status == 205 || status >= 400 || r.as_ref().is_some_and(|r| r.content_length() == 0 && r.http_headers().and_then(|h| h.one("Content-Length")).is_some());
                // In a frame inside the page, only what it says is a file is one; anything else it can't
                // show is left out, as other browsers do, not saved.
                if empty || (!resp.is_main_frame_main_resource() && !attachment) {
                    decision.ignore();
                    return true;
                }
                decision.download();
                return true;
            }
            false
        });
        let h = host.clone();
        view.connect_show_option_menu(move |_v, menu, rect| {
            let mut items = vec![];
            for i in 0..menu.n_items() {
                if let Some(mut it) = menu.item(i) {
                    items.push(SelectItem {
                        label: it.label().map(|l| l.to_string()).unwrap_or_default(),
                        enabled: it.is_enabled(),
                        selected: it.is_selected(),
                        heading: it.is_group_label(),
                        indent: it.is_group_child(),
                    });
                }
            }
            h.menus.borrow_mut().insert(id, menu.clone());
            let _ = h.ev.unbounded_send(Ev::Select { id, items, x: rect.x(), y: rect.y(), w: rect.width(), h: rect.height() });
            let h2 = h.clone();
            menu.connect_close(move |_| {
                h2.menus.borrow_mut().remove(&id);
                let _ = h2.ev.unbounded_send(Ev::SelectClosed(id));
            });
            true
        });
        let h = host.clone();
        view.connect_script_dialog(move |_v, dialog| {
            use wpe_webkit::ScriptDialogType as T;
            let kind = match dialog.dialog_type() {
                T::Alert => 0,
                T::Confirm => 1,
                T::Prompt => 2,
                _ => 3,
            };
            let message = dialog.message().map(|m| m.to_string()).unwrap_or_default();
            let default_text = dialog.prompt_get_default_text().map(|m| m.to_string()).unwrap_or_default();
            h.dialogs.borrow_mut().insert(id, dialog.clone());
            let _ = h.ev.unbounded_send(Ev::Dialog { id, kind, message, default_text });
            true
        });
        let tx = send(host);
        view.connect_web_process_terminated(move |_v, reason| {
            // (Ended by us, as the tab is put to sleep or closed.)
            if reason == wk::WebProcessTerminationReason::TerminatedByApi {
                return;
            }
            let _ = tx.unbounded_send(Ev::Crashed(id));
        });
        let tx = send(host);
        let hp = host.clone();
        view.connect_mouse_target_changed(move |_v, hit, _mods| {
            let link = if hit.context_is_link() { hit.link_uri().map(|s| s.to_string()) } else { None };
            // The link's site, looked up before it is clicked (not from a private tab).
            if let Some(l) = link.as_deref().filter(|_| !private && hp.prefs.borrow().prefetch) {
                if l.starts_with("http") {
                    prefetch(&hp, &host_of(l));
                }
            }
            let image = if hit.context_is_image() { hit.image_uri().map(|s| s.to_string()) } else { None };
            let _ = tx.unbounded_send(Ev::Hover { id, link, editable: hit.context_is_editable(), image, selection: hit.context_is_selection() });
        });
        // A page opening a window of its own: a tab, joined to its opener.
        let h = host.clone();
        view.connect_create(move |wv, _action| {
            let pid = {
                let mut n = h.next_popup.borrow_mut();
                *n += 1;
                *n
            };
            let hu = h.ucm.clone();
            // A window a private tab opens is private too.
            let session = if private { h.private() } else { h.session.clone() };
            let new = tab_view(&h, Some(wv), Some(&hu), &session);
            h.slots.lock().unwrap().insert(pid, Arc::new(Mutex::new(None)));
            let mut tab = wire(&h, pid, &new, private);
            tab.family = h.tabs.borrow().get(&id).map(|t| t.family).unwrap_or(pid);
            h.tabs.borrow_mut().insert(pid, tab);
            let _ = h.ev.unbounded_send(Ev::Popup { id: pid, opener: id });
            new
        });
    }
    Tab { private, view: view.clone(), wpe, toplevel, family: id }
}

fn handle(host: &Rc<Host>, c: Cmd) {
    if std::env::var("BROWSER_DEBUG").is_ok() {
        let name = match &c {
            Cmd::New { .. } => "New", Cmd::Close(_) => "Close", Cmd::Load(..) => "Load", Cmd::Html(..) => "Html", Cmd::Back(_) => "Back",
            Cmd::Forward(_) => "Forward", Cmd::Reload(_) => "Reload", Cmd::Stop(_) => "Stop", Cmd::Resize { .. } => "Resize", Cmd::Move { .. } => "Move",
            Cmd::Forms(_) => "Forms", Cmd::AddCookies(_) => "AddCookies", Cmd::GenericHides(..) => "GenericHides", Cmd::PrefetchDns(_) => "PrefetchDns", Cmd::Underlay(..) => "Underlay", Cmd::UlPresented(_) => "UlPresented", Cmd::UlReleased(_) => "UlReleased",
            Cmd::Button { .. } => "Button", Cmd::Scroll { .. } => "Scroll", Cmd::Key { .. } => "Key", Cmd::Focus(..) => "Focus", Cmd::Zoom(..) => "Zoom", Cmd::Visible(..) => "Visible", Cmd::Edit(..) => "Edit", Cmd::SetClipboard { .. } => "SetClipboard", Cmd::ZoomAt { .. } => "ZoomAt", Cmd::EditRead { .. } => "EditRead", Cmd::SelectPick(..) => "SelectPick", Cmd::DialogAnswer { .. } => "DialogAnswer", Cmd::Theme { .. } => "Theme", Cmd::Find { .. } => "Find", Cmd::FindStep { .. } => "FindStep", Cmd::Permission { .. } => "Permission", Cmd::Prefs(_) => "Prefs", Cmd::DlCancel(_) => "DlCancel", Cmd::Reader(_) => "Reader", Cmd::Capture(_) => "Capture", Cmd::Mute(..) => "Mute", Cmd::PwFill { .. } => "PwFill", Cmd::SpellPick { .. } => "SpellPick", Cmd::SelectWord(_) => "SelectWord", Cmd::MediaAct { .. } => "MediaAct", Cmd::NoteClicked(_) => "NoteClicked", Cmd::NoteClose(_) => "NoteClose", Cmd::NoteSites { .. } => "NoteSites", Cmd::LoadHtml { .. } => "LoadHtml", Cmd::BlockerSet(_) => "BlockerSet", Cmd::BlockerLoad => "BlockerLoad", Cmd::BlockerOff => "BlockerOff", Cmd::SiteRules(_) => "SiteRules", Cmd::PickElement(..) => "PickElement", Cmd::Scriptlets(_) => "Scriptlets", Cmd::InspectorCss(_) => "InspectorCss", Cmd::DownloadUri(_) => "DownloadUri", Cmd::SavePage(..) => "SavePage", Cmd::RunJs(..) => "RunJs", Cmd::Translate { .. } => "Translate", Cmd::TranslateOff(_) => "TranslateOff", Cmd::TranslatorReset => "TranslatorReset", Cmd::PageLang(_) => "PageLang", Cmd::Sleep { .. } => "Sleep", Cmd::Shot { .. } => "Shot", Cmd::Pip { .. } => "Pip", Cmd::PipRect(_) => "PipRect", Cmd::DropFiles { .. } => "DropFiles", Cmd::ViewSource(_) => "ViewSource", Cmd::SiteInfo(_) => "SiteInfo", Cmd::ClearSiteCookies(_) => "ClearSiteCookies", Cmd::ClearData(_) => "ClearData", Cmd::ListSiteData => "ListSiteData", Cmd::RemoveSiteData(_) => "RemoveSiteData",
        };
        eprintln!("cmd {name}");
    }
    let tab = |id: u64| host.tabs.borrow().get(&id).map(|t| (t.view.clone(), t.wpe.clone(), t.toplevel.clone()));
    let now = (glib::monotonic_time() / 1000) as u32;
    if matches!(c, Cmd::Move { .. } | Cmd::Button { .. } | Cmd::Scroll { .. } | Cmd::Key { .. } | Cmd::Resize { .. } | Cmd::Load(..) | Cmd::Back(_) | Cmd::Forward(_) | Cmd::Reload(_)) {
        host.interactive.set(std::time::Instant::now());
    }
    match c {
        Cmd::New { id, url, w, h, scale, private } => {
            tl("engine New");
            // The inspector is a page of its own, served by the engine: it gets the shell's look.
            let inspector = url.as_deref().is_some_and(|u| u.contains("/Main.html?ws="));
            let ucm = inspector.then(|| {
                let m = wk::UserContentManager::new();
                m.add_style_sheet(&wk::UserStyleSheet::new(&host.insp_css.borrow(), wk::UserContentInjectedFrames::AllFrames, wk::UserStyleLevel::Author, &[], &[]));
                // Served this way the inspector talks to a stand-in host whose menus opened by a click
                // (the » for the tabs that do not fit, the console's filters…) wait for a right-click
                // event that never comes: given one, its own menu shows.
                m.add_script(&wk::UserScript::new(INSPECTOR_MENUS, wk::UserContentInjectedFrames::TopFrame, wk::UserScriptInjectionTime::End, &[], &[]));
                host.insp_ucms.borrow_mut().insert(id, m.clone());
                m
            });
            let shared = host.ucm.clone();
            let session = if private { host.private() } else { host.session.clone() };
            let spare = if private || inspector { None } else { host.spare.borrow_mut().take() };
            let view = spare.unwrap_or_else(|| tab_view(host, None, ucm.as_ref().or(Some(&shared)), &session));
            spare_later(host);
            host.slots.lock().unwrap().insert(id, Arc::new(Mutex::new(None)));
            let t = wire(host, id, &view, private);
            if let Some(tl) = &t.toplevel {
                tl.scale_changed(scale);
                tl.resize(w.max(1), h.max(1));
            }
            t.wpe.focus_in();
            tl("engine view made");
            host.tabs.borrow_mut().insert(id, t);
            // A tab that slept comes back with its history; any other loads its address.
            if sleep_engine::revive(host, id, &view) {
                return;
            }
            match url {
                Some(u) => view.load_uri(&upgrade_for(host, id, &u)),
                None => view.load_html("<body style='background:#201e1d'></body>", None),
            }
        }
        Cmd::Sleep { id, force } => sleep_engine::sleep(host, id, force),
        Cmd::Close(id) => {
            end_process(host, id);
            host.asleep.borrow_mut().remove(&id);
            host.insp_ucms.borrow_mut().remove(&id);
            host.tabs.borrow_mut().remove(&id);
            host.slots.lock().unwrap().remove(&id);
        }
        Cmd::Load(id, u) => {
            if let Some((v, _, _)) = tab(id) {
                v.load_uri(&upgrade_for(host, id, &u));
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
        // A window being dragged by its corner asks for a new size many times a second, and laying a
        // large page out takes longer than that: the first is given at once, then the newest every
        // little while, and the last always.
        Cmd::Resize { id, w, h, scale } => {
            if RESIZING.with(|m| m.borrow().contains_key(&id)) {
                RESIZING.with(|m| m.borrow_mut().insert(id, Some((w, h, scale))));
            } else {
                resize(host, id, w, h, scale);
                RESIZING.with(|m| m.borrow_mut().insert(id, None));
                resize_later(host.clone(), id);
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
        Cmd::Edit(id, command) => {
            if let Some((v, _, _)) = tab(id) {
                v.execute_editing_command(command);
                if command == "Copy" || command == "Cut" {
                    let h = host.clone();
                    after(std::time::Duration::from_millis(80), move || {
                        if std::env::var("BROWSER_DEBUG").is_ok() {
                            eprintln!("clipboard read: has_clipboard={} text={:?}", h.display.clipboard().is_some(), h.display.clipboard().and_then(|c| c.content()).and_then(|c| c.text()));
                        }
                        if let Some(text) = h.display.clipboard().and_then(|c| c.content()).and_then(|c| c.text()) {
                            let _ = h.ev.unbounded_send(Ev::Clipboard(text.to_string()));
                        }
                    });
                }
            }
        }
        Cmd::EditRead { id, command, reply } => {
            match tab(id) {
                Some((v, _, _)) => {
                    v.execute_editing_command(command);
                    let h = host.clone();
                    after(std::time::Duration::from_millis(25), move || {
                        let text = h.display.clipboard().and_then(|c| c.content()).and_then(|c| c.text()).map(|t| t.to_string());
                        let _ = reply.send(text);
                    });
                }
                None => {
                    let _ = reply.send(None);
                }
            }
        }
        Cmd::SetClipboard { text, image } => {
            if let Some(c) = host.display.clipboard() {
                let content = wp::ClipboardContent::new();
                match image {
                    Some((kind, bytes)) => {
                        content.set_bytes(kind, &glib::Bytes::from_owned(bytes));
                        if !text.is_empty() {
                            content.set_text(&text);
                        }
                    }
                    None => content.set_text(&text),
                }
                c.set_content(Some(&content));
            }
        }
        Cmd::SelectPick(id, pick) => {
            let m = host.menus.borrow_mut().remove(&id);
            if let Some(m) = m {
                match pick {
                    Some(i) => m.activate_item(i),
                    None => m.close(),
                }
            }
        }
        Cmd::DialogAnswer { id, ok, text } => {
            let d = host.dialogs.borrow_mut().remove(&id);
            if let Some(d) = d {
                use wpe_webkit::ScriptDialogType as T;
                match d.dialog_type() {
                    T::Confirm | T::BeforeUnloadConfirm => d.confirm_set_confirmed(ok),
                    T::Prompt => {
                        if ok {
                            d.prompt_set_text(&text);
                        } else {
                            d.confirm_set_confirmed(false);
                        }
                    }
                    _ => {}
                }
                d.close();
            }
        }
        Cmd::SiteInfo(id) => {
            if let Some((v, _, _)) = tab(id) {
                let (mut issuer, mut expires, mut faulty, mut has_cert) = (String::new(), String::new(), false, false);
                if let Some((cert, flags)) = v.tls_info() {
                    has_cert = true;
                    faulty = !flags.is_empty();
                    let dn = cert.issuer_name().map(|s| s.to_string()).unwrap_or_default();
                    // "C=GB,O=Sectigo Limited,CN=…": the organisation reads best; else the common name.
                    let part = |k: &str| dn.split(',').find_map(|p| p.trim().strip_prefix(k).map(str::to_string));
                    issuer = part("O=").or_else(|| part("CN=")).unwrap_or(dn.clone());
                    expires = cert.not_valid_after().and_then(|d| d.format("%b %-d, %Y").ok()).map(|s| s.to_string()).unwrap_or_default();
                }
                let _ = host.ev.unbounded_send(Ev::SiteInfo { id, issuer, expires, faulty, has_cert });
                if let (Some(uri), Some(cm)) = (v.uri(), v.network_session().and_then(|s| s.cookie_manager())) {
                    let tx = host.ev.clone();
                    glib::MainContext::ref_thread_default().spawn_local(async move {
                        let n = cm.cookies_future(&uri).await.map(|c| c.len() as u32).unwrap_or(0);
                        let _ = tx.unbounded_send(Ev::SiteCookies { id, count: n });
                    });
                }
            }
        }
        Cmd::ClearSiteCookies(id) => {
            if let Some((v, _, _)) = tab(id) {
                if let (Some(uri), Some(cm)) = (v.uri(), v.network_session().and_then(|s| s.cookie_manager())) {
                    let tx = host.ev.clone();
                    glib::MainContext::ref_thread_default().spawn_local(async move {
                        if let Ok(list) = cm.cookies_future(&uri).await {
                            for c in list.iter() {
                                let _ = cm.delete_cookie_future(c).await;
                            }
                        }
                        let n = cm.cookies_future(&uri).await.map(|c| c.len() as u32).unwrap_or(0);
                        let _ = tx.unbounded_send(Ev::SiteCookies { id, count: n });
                    });
                }
            }
        }
        Cmd::ViewSource(id) => {
            if let Some((v, _, _)) = tab(id) {
                if let Some(res) = v.main_resource() {
                    let tx = host.ev.clone();
                    let uri = v.uri().map(|u| u.to_string()).unwrap_or_default();
                    glib::MainContext::ref_thread_default().spawn_local(async move {
                        if let Ok(bytes) = res.data_future().await {
                            let _ = tx.unbounded_send(Ev::Source { uri, text: String::from_utf8_lossy(&bytes).to_string() });
                        }
                    });
                }
            }
        }
        Cmd::DownloadUri(uri) => {
            let _ = host.session.download_uri(&uri);
        }
        Cmd::DropFiles { id, x, y, files } => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                let paths: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
                let list = serde_json::Value::Array(files.iter().map(|f| serde_json::json!({ "n": f.1, "t": f.2, "d": f.3 })).collect());
                let script = format!("const F={list},X={x},Y={y};{DROP_JS}");
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let taken = match v.call_async_javascript_function_future(&script, None, None, None).await {
                        Ok(val) => val.to_str().as_str() == "taken",
                        Err(_) => false,
                    };
                    let _ = tx.unbounded_send(Ev::Dropped { taken, paths });
                });
            }
        }
        Cmd::Pip { id, on } => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let script = format!("window.__hsMedia?String(window.__hsMedia('{}',0)||''):''", if on { "pip" } else { "unpip" });
                    let r = v.evaluate_javascript_future(&script, None, None).await.map(|x| x.to_str().to_string()).unwrap_or_default();
                    if on {
                        let _ = tx.unbounded_send(Ev::Pip { id, start: true, at: PipAt::parse(&r) });
                    }
                });
            }
        }
        Cmd::PrefetchDns(h) => prefetch(host, &h),
        Cmd::Forms(list) => FORMS.with(|f| *f.borrow_mut() = list),
        Cmd::AddCookies(list) => add_cookies(host, list),
        Cmd::GenericHides(map, off, lazy) => {
            GENERIC.with(|g| *g.borrow_mut() = (map, off));
            LAZY.with(|l| *l.borrow_mut() = lazy);
        }
        Cmd::Underlay(id, on) => {
            if let Some(buf) = SHOWN.with(|m| m.borrow_mut().remove(&id)).filter(|_| !on) {
                deliver(host, id, &buf);
            }
            UL_VIEWS.with(|m| {
                for (i, o) in m.borrow_mut().values_mut() {
                    if *i == id {
                        *o = on;
                    }
                }
            });
        }
        Cmd::UlPresented(token) => ul_presented(token),
        Cmd::UlReleased(token) => ul_released(token),
        Cmd::PipRect(id) => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let r = v.evaluate_javascript_future("window.__hsMedia?String(window.__hsMedia('piprect',0)||''):''", None, None).await.map(|x| x.to_str().to_string()).unwrap_or_default();
                    if let Some(at) = PipAt::parse(&r) {
                        let _ = tx.unbounded_send(Ev::Pip { id, start: false, at: Some(at) });
                    }
                });
            }
        }
        Cmd::PickElement(id, accent, at) => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                let start = at.map(|(x, y)| format!("[{x}, {y}]")).unwrap_or_else(|| "null".into());
                let body = include_str!("picker.js").replace("ACCENT", &format!("{accent:?}")).replace("START_AT", &start);
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let r = v.call_async_javascript_function_future(&body, None, Some("hs-picker"), None).await;
                    let selector = r.ok().filter(|x| x.is_string()).map(|x| x.to_str().to_string()).filter(|s| !s.is_empty());
                    let _ = tx.unbounded_send(Ev::Picked { id, selector });
                });
            }
        }
        Cmd::Translate { id, from, to } => translate_engine::start(host, id, from, to),
        Cmd::TranslateOff(id) => translate_engine::stop(host, id),
        Cmd::TranslatorReset => translate_engine::reset(host),
        Cmd::PageLang(id) => translate_engine::page_lang(host, id),
        Cmd::RunJs(id, code) => {
            if let Some((v, _, _)) = tab(id) {
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let _ = v.evaluate_javascript_future(&format!("void(function(){{{code}\n}})()"), None, None).await;
                });
            }
        }
        Cmd::SavePage(id, path) => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                let p2 = path.clone();
                v.save_to_file(&gio::File::for_path(&path), wk::SaveMode::Mhtml, None::<&gio::Cancellable>, move |r| {
                    let _ = tx.unbounded_send(Ev::Saved { path: p2, error: r.err().map(|e| e.to_string()) });
                });
            }
        }
        Cmd::InspectorCss(css) => {
            // Inspectors already open take the new look as well.
            for m in host.insp_ucms.borrow().values() {
                m.remove_all_style_sheets();
                m.add_style_sheet(&wk::UserStyleSheet::new(&css, wk::UserContentInjectedFrames::AllFrames, wk::UserStyleLevel::Author, &[], &[]));
            }
            *host.insp_css.borrow_mut() = css;
        }
        Cmd::BlockerSet(json) => {
            let h = host.clone();
            glib::MainContext::ref_thread_default().spawn_local(async move {
                let bytes = glib::Bytes::from_owned(json.into_bytes());
                let t0 = std::time::Instant::now();
                match h.filters.save_future("ads", &bytes).await {
                    Ok(f) => {
                        h.ucm.remove_filter_by_id("ads");
                        h.ucm.add_filter(&f);
                        let _ = h.ev.unbounded_send(Ev::Blocker { ok: true, note: format!("compiled in {:.1} s", t0.elapsed().as_secs_f32()) });
                    }
                    Err(e) => {
                        let _ = h.ev.unbounded_send(Ev::Blocker { ok: false, note: e.to_string() });
                    }
                }
            });
        }
        Cmd::BlockerLoad => {
            let h = host.clone();
            glib::MainContext::ref_thread_default().spawn_local(async move {
                match h.filters.load_future("ads").await {
                    Ok(f) => {
                        h.ucm.remove_filter_by_id("ads");
                        h.ucm.add_filter(&f);
                        let _ = h.ev.unbounded_send(Ev::Blocker { ok: true, note: "loaded".into() });
                    }
                    Err(e) => {
                        let _ = h.ev.unbounded_send(Ev::Blocker { ok: false, note: e.to_string() });
                    }
                }
            });
        }
        Cmd::SiteRules(json) => {
            host.ucm.remove_filter_by_id("site");
            if !json.is_empty() {
                let h = host.clone();
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let bytes = glib::Bytes::from_owned(json.into_bytes());
                    match h.filters.save_future("site", &bytes).await {
                        Ok(f) => {
                            h.ucm.remove_filter_by_id("site");
                            h.ucm.add_filter(&f);
                        }
                        Err(e) => eprintln!("blocker: site rules refused: {e}"),
                    }
                });
            }
        }
        Cmd::BlockerOff => {
            host.ucm.remove_filter_by_id("ads");
            for sc in host.scriptlets.borrow_mut().drain(..) {
                host.ucm.remove_script(&sc);
            }
        }
        Cmd::Scriptlets(list) => {
            // In every frame, before any of the page's own scripts, in the page's own world.
            for sc in host.scriptlets.borrow_mut().drain(..) {
                host.ucm.remove_script(&sc);
            }
            let mut added = vec![];
            for (allow, js) in list {
                let pats: Vec<&str> = allow.iter().map(String::as_str).collect();
                let sc = wk::UserScript::new(&js, wk::UserContentInjectedFrames::AllFrames, wk::UserScriptInjectionTime::Start, &pats, &[]);
                host.ucm.add_script(&sc);
                added.push(sc);
            }
            if std::env::var("BROWSER_DEBUG").is_ok() {
                eprintln!("scriptlets: {} scripts", added.len());
            }
            *host.scriptlets.borrow_mut() = added;
        }
        Cmd::SelectWord(id) => {
            if let Some((v, _, _)) = tab(id) {
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let _ = v.evaluate_javascript_future(SELECT_WORD_JS, None, None).await;
                });
            }
        }
        Cmd::SpellPick { id, word } => {
            // The suggestion's own item, as WebKit's menu would run it: it replaces the misspelled word.
            let menu = host.spell_menus.borrow_mut().remove(&id);
            let item = menu.and_then(|m| m.items().into_iter().find(|it| it.stock_action() == wk::ContextMenuAction::SpellingGuess && it.title().is_some_and(|t| t == word.as_str())));
            match item.and_then(|it| it.gaction().map(|a| (a, it.gaction_target()))) {
                Some((a, target)) => {
                    if std::env::var("BROWSER_DEBUG").is_ok() {
                        eprintln!("spell: running the suggestion's action");
                    }
                    gio::prelude::ActionExt::activate(&a, target.as_ref());
                }
                None => {
                    if std::env::var("BROWSER_DEBUG").is_ok() {
                        eprintln!("spell: no action on the item; replacing the word from the page");
                    }
                    if let Some((v, _, _)) = tab(id) {
                        let w = serde_json::Value::String(word).to_string();
                        let script = format!("(()=>{{const s=getSelection();if(s&&s.isCollapsed)try{{s.modify('move','backward','word');s.modify('extend','forward','word')}}catch(e){{}}document.execCommand('insertText',false,{w})}})()");
                        glib::MainContext::ref_thread_default().spawn_local(async move {
                            let _ = v.evaluate_javascript_future(&script, None, None).await;
                        });
                    }
                }
            }
        }
        Cmd::PwFill { id, user, pass } => {
            if let Some((v, _, _)) = tab(id) {
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let q = |s: &str| serde_json::Value::String(s.to_string()).to_string();
                    let script = format!("window.__hsFill?window.__hsFill({},{}):0", q(&user), q(&pass));
                    let _ = v.evaluate_javascript_future(&script, Some("hs-pw"), None).await;
                });
            }
        }
        Cmd::NoteClicked(key) => {
            if let Some(n) = host.notes.borrow().get(&key) {
                n.clicked();
            }
        }
        Cmd::NoteClose(key) => {
            let n = host.notes.borrow_mut().remove(&key);
            if let Some(n) = n {
                n.close();
            }
        }
        Cmd::NoteSites { allow, block } => {
            // Kept for WebKit to ask for (initialize-notification-permissions, as each web process
            // starts): giving it unasked, before it has made its notification provider, crashes it.
            *host.note_sites.borrow_mut() = (allow, block);
        }
        Cmd::MediaAct { id, action, value } => {
            if let Some((v, _, _)) = tab(id) {
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let a = serde_json::Value::String(action).to_string();
                    let script = format!("window.__hsMedia?window.__hsMedia({a},{}):0", if value.is_finite() { value } else { 0.0 });
                    let _ = v.evaluate_javascript_future(&script, None, None).await;
                });
            }
        }
        Cmd::Mute(id, m) => {
            if let Some((v, _, _)) = tab(id) {
                v.set_is_muted(m);
            }
        }
        Cmd::Shot { id, full } => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    let region = if full { wk::SnapshotRegion::FullDocument } else { wk::SnapshotRegion::Visible };
                    let picture = v.snapshot_future(region, wk::SnapshotOptions::empty()).await.ok().and_then(|img| {
                        let bytes = img.as_bytes()?.to_vec();
                        Some((img.width() as u32, img.height() as u32, img.stride() as usize, bytes))
                    });
                    let _ = tx.unbounded_send(Ev::Shot { id, picture });
                });
            }
        }
        Cmd::Capture(id) => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    // Every word that shows, where it is on the page.
                    const JS: &str = r##"(function(){try{
var d=document.documentElement,b=document.body||d;
var W=Math.max(d.scrollWidth,b.scrollWidth),H=Math.max(d.scrollHeight,b.scrollHeight);
var sx=window.scrollX,sy=window.scrollY,out=[],cap=60000;
function col(s,k){var m=/rgba?\(([^)]+)\)/.exec(s);if(!m)return null;var p=m[1].split(/[ ,\/]+/).filter(Boolean).map(parseFloat);var a=p.length>3?p[3]:1;return [p[0]|0,p[1]|0,p[2]|0,a*(k===undefined?1:k)];}
var opm=new WeakMap();
function opac(el){if(!el||el.nodeType!==1)return 1;var v=opm.get(el);if(v!==undefined)return v;var o=parseFloat(getComputedStyle(el).opacity);if(isNaN(o))o=1;v=o*opac(el.parentElement);opm.set(el,v);return v;}
var clm=new WeakMap();
function clip(el){if(!el||el===d||el===b)return null;var v=clm.get(el);if(v!==undefined)return v;var cs=getComputedStyle(el);var own=(cs.overflowX!=='visible'||cs.overflowY!=='visible')?el.getBoundingClientRect():null;var up=clip(el.parentElement);if(own&&up){var l=Math.max(own.left,up.left),t=Math.max(own.top,up.top),r=Math.min(own.right,up.right),bt=Math.min(own.bottom,up.bottom);v={left:l,top:t,right:r,bottom:bt};}else v=own||up;clm.set(el,v);return v;}
function inside(r,c){return !c||(r.right>c.left&&r.left<c.right&&r.bottom>c.top&&r.top<c.bottom);}
function bw(cs,s){var st=cs['border'+s+'Style'];if(st==='none'||st==='hidden')return null;var w=parseFloat(cs['border'+s+'Width']);if(!(w>0))return null;var c=col(cs['border'+s+'Color']);return c?[w].concat(c):null;}
function vis(el){try{return el.checkVisibility?el.checkVisibility({visibilityProperty:true,opacityProperty:true}):true;}catch(e){return true;}}
var bg=col(getComputedStyle(b).backgroundColor);if(!bg||bg[3]===0)bg=col(getComputedStyle(d).backgroundColor);if(!bg||bg[3]===0)bg=[255,255,255,1];
var tw=document.createTreeWalker(b,NodeFilter.SHOW_ELEMENT|NodeFilter.SHOW_TEXT);var n=b,r=document.createRange();
while(n&&out.length<cap){
 if(n.nodeType===1){
  var tag=n.tagName.toLowerCase();
  if(!/^(script|style|noscript|template|head|meta|link)$/.test(tag)&&!(tag!=='svg'&&n.closest('svg'))&&vis(n)){
   var q=n.getBoundingClientRect();
   if(q.width>0&&q.height>0&&inside(q,clip(n.parentElement))){
    var cs=getComputedStyle(n);var o=opac(n);
    var x=q.left+sx,y=q.top+sy;
    if(/^(img|svg|canvas|video|iframe)$/.test(tag)){out.push(['i',x,y,q.width,q.height]);}
    else{
     var bgc=col(cs.backgroundColor,o);var hasimg=cs.backgroundImage&&cs.backgroundImage!=='none'&&n!==b&&n!==d;
     if(hasimg){out.push(['i',x,y,q.width,q.height]);}
     else{
      var bd=[bw(cs,'Top'),bw(cs,'Right'),bw(cs,'Bottom'),bw(cs,'Left')];
      var hasb=bd[0]||bd[1]||bd[2]||bd[3];
      if((bgc&&bgc[3]>0&&n!==b)||hasb){var rad=parseFloat(cs.borderTopLeftRadius)||0;if(hasb)bd=bd.map(function(e){return e?[e[0],e[1],e[2],e[3],e[4]*o]:null;});out.push(['b',x,y,q.width,q.height,(bgc&&n!==b)?bgc:[0,0,0,0],rad,bd]);}
     }
    }
    if(tag==='a'&&n.href&&/^https?:|^mailto:/.test(n.href)){var rs=n.getClientRects();for(var i=0;i<rs.length;i++){var rr=rs[i];if(rr.width>0&&rr.height>0)out.push(['l',rr.left+sx,rr.top+sy,rr.width,rr.height,n.href]);}}
   }
  }
 } else if(n.nodeType===3){
  var t=n.nodeValue,el=n.parentElement;
  if(t&&t.trim()&&el&&!/^(script|style|noscript|template)$/.test(el.tagName.toLowerCase())&&!el.closest('svg')&&vis(el)){
   var cs2=getComputedStyle(el),o2=opac(el),c2=col(cs2.color,o2),cl=clip(el);
   if(c2&&c2[3]>0){
    var tt=cs2.textTransform,fam=cs2.fontFamily,fs=parseFloat(cs2.fontSize),fw=parseInt(cs2.fontWeight)||400,it=(cs2.fontStyle==='italic'||cs2.fontStyle==='oblique')?1:0;
    var dl=cs2.textDecorationLine;var deco=dl.indexOf('underline')>=0?1:(dl.indexOf('line-through')>=0?2:0);
    var re=/\S+/g,m;
    while((m=re.exec(t))&&out.length<cap){
     r.setStart(n,m.index);r.setEnd(n,m.index+m[0].length);var wq=r.getBoundingClientRect();
     if(wq.width<1||wq.height<1||!inside(wq,cl))continue;
     var wt=m[0];if(tt==='uppercase')wt=wt.toUpperCase();else if(tt==='lowercase')wt=wt.toLowerCase();else if(tt==='capitalize')wt=wt.charAt(0).toUpperCase()+wt.slice(1);
     out.push(['t',wt,wq.left+sx,wq.top+sy,wq.width,wq.height,fam,fs,fw,it,c2,deco]);
    }
   }
  }
 }
 n=tw.nextNode();
}
return JSON.stringify({w:W,h:H,title:document.title||'',bg:bg,items:out});}catch(e){return '';}})()"##;
                    let json = match v.evaluate_javascript_future(JS, None, None).await {
                        Ok(val) => val.to_str().to_string(),
                        Err(_) => String::new(),
                    };
                    match v.snapshot_future(wk::SnapshotRegion::FullDocument, wk::SnapshotOptions::empty()).await {
                        Ok(img) => {
                            let bytes = img.as_bytes().map(|b| b.to_vec()).unwrap_or_default();
                            if bytes.is_empty() || json.is_empty() {
                                let _ = tx.unbounded_send(Ev::CaptureFailed { id });
                            } else {
                                let _ = tx.unbounded_send(Ev::Capture { id, w: img.width(), h: img.height(), stride: img.stride() as usize, bgra: bytes, json });
                            }
                        }
                        Err(_) => {
                            let _ = tx.unbounded_send(Ev::CaptureFailed { id });
                        }
                    }
                });
            }
        }
        Cmd::Reader(id) => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    // Run in a world of its own: the page cannot see the extractor.
                    let script = format!(
                        "{}\n;(function(){{try{{var c=document.cloneNode(true);var a=new Readability(c).parse();return a?JSON.stringify({{title:a.title||'',byline:a.byline||'',site:a.siteName||'',content:a.content||'',length:a.length||0,lang:a.lang||'',dir:a.dir||''}}):''}}catch(e){{return ''}}}})()",
                        include_str!("Readability.js")
                    );
                    let json = match v.evaluate_javascript_future(&script, Some("hs-reader"), None).await {
                        Ok(val) => val.to_str().to_string(),
                        Err(_) => String::new(),
                    };
                    let _ = tx.unbounded_send(Ev::Reader { id, json });
                });
            }
        }
        Cmd::LoadHtml { id, html, base } => {
            if let Some((v, _, _)) = tab(id) {
                v.load_html(&html, Some(&base));
            }
        }
        Cmd::DlCancel(id) => {
            if let Some(d) = host.downloads.borrow().get(&id) {
                d.cancel();
            }
        }
        Cmd::Prefs(p) => {
            // The spare page takes the settings as the tabs do.
            if let Some(v) = host.spare.borrow().as_ref() {
                if let Some(st) = v.settings() {
                    apply_settings(&st, &p);
                }
                v.set_zoom_level(p.zoom);
            }
            // Spelling, for the whole context: enchant's dictionaries (hunspell-en_us and the like).
            host.context.set_spell_checking_enabled(p.spellcheck);
            let langs: Vec<&str> = p.spell_langs.iter().map(String::as_str).collect();
            host.context.set_spell_checking_languages(&langs);
            if std::env::var("BROWSER_DEBUG").is_ok() {
                eprintln!("spell: enabled={} languages={:?} (asked {:?})", host.context.is_spell_checking_enabled(), host.context.spell_checking_languages(), langs);
            }
            for t in host.tabs.borrow().values() {
                if let Some(st) = t.view.settings() {
                    apply_settings(&st, &p);
                    if let Some(u) = t.view.uri() {
                        st.set_enable_javascript_markup(js_for(&p, &u));
                    }
                }
            }
            if let Some(cm) = host.session.cookie_manager() {
                cm.set_accept_policy(match p.cookies {
                    0 => wk::CookieAcceptPolicy::Always,
                    2 => wk::CookieAcceptPolicy::Never,
                    _ => wk::CookieAcceptPolicy::NoThirdParty,
                });
            }
            host.session.set_itp_enabled(p.tracking);
            if let Some(ps) = host.private_session.borrow().as_ref() {
                ps.set_itp_enabled(p.tracking);
                if let Some(cm) = ps.cookie_manager() {
                    cm.set_accept_policy(match p.cookies {
                        0 => wk::CookieAcceptPolicy::Always,
                        2 => wk::CookieAcceptPolicy::Never,
                        _ => wk::CookieAcceptPolicy::NoThirdParty,
                    });
                }
            }
            *host.prefs.borrow_mut() = p;
        }
        Cmd::ClearData(what) => {
            if let Some(m) = host.session.website_data_manager() {
                let types = match what {
                    0 => wk::WebsiteDataTypes::COOKIES | wk::WebsiteDataTypes::LOCAL_STORAGE | wk::WebsiteDataTypes::SESSION_STORAGE | wk::WebsiteDataTypes::INDEXEDDB_DATABASES,
                    1 => wk::WebsiteDataTypes::MEMORY_CACHE | wk::WebsiteDataTypes::DISK_CACHE,
                    _ => wk::WebsiteDataTypes::ALL,
                };
                use glib::translate::{IntoGlib, ToGlibPtr};
                unsafe {
                    let ptr: *mut wpe_webkit::ffi::WebKitWebsiteDataManager = m.to_glib_none().0;
                    webkit_website_data_manager_clear(ptr as *mut _, types.into_glib(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
                }
            }
        }
        Cmd::ListSiteData => {
            let Some(m) = host.session.website_data_manager() else { return };
            let tx = host.ev.clone();
            glib::MainContext::ref_thread_default().spawn_local(async move {
                let all = m.fetch_future(wk::WebsiteDataTypes::ALL).await.unwrap_or_default();
                let mut rows: Vec<(String, String, u64)> = all
                    .iter()
                    .map(|d| {
                        let t = d.types();
                        let mut kinds = vec![];
                        if t.contains(wk::WebsiteDataTypes::COOKIES) {
                            kinds.push("cookies");
                        }
                        if t.intersects(wk::WebsiteDataTypes::LOCAL_STORAGE | wk::WebsiteDataTypes::SESSION_STORAGE | wk::WebsiteDataTypes::INDEXEDDB_DATABASES) {
                            kinds.push("stored data");
                        }
                        if t.intersects(wk::WebsiteDataTypes::DISK_CACHE | wk::WebsiteDataTypes::MEMORY_CACHE) {
                            kinds.push("cache");
                        }
                        if t.intersects(wk::WebsiteDataTypes::SERVICE_WORKER_REGISTRATIONS) {
                            kinds.push("offline worker");
                        }
                        if kinds.is_empty() {
                            kinds.push("other data");
                        }
                        (d.name().map(|n| n.to_string()).unwrap_or_default(), kinds.join(", "), d.size(wk::WebsiteDataTypes::ALL))
                    })
                    .filter(|r| !r.0.is_empty())
                    .collect();
                rows.sort_by(|a, b| a.0.cmp(&b.0));
                let _ = tx.unbounded_send(Ev::SiteData(rows));
            });
        }
        Cmd::RemoveSiteData(name) => {
            let Some(m) = host.session.website_data_manager() else { return };
            let tx = host.ev.clone();
            glib::MainContext::ref_thread_default().spawn_local(async move {
                let all = m.fetch_future(wk::WebsiteDataTypes::ALL).await.unwrap_or_default();
                let hits: Vec<wk::WebsiteData> = all.into_iter().filter(|d| d.name().is_some_and(|n| n == name.as_str())).collect();
                if hits.is_empty() {
                    return;
                }
                // The binding has no remove: WebKit's own call, with the GList it takes (which it
                // copies before returning).
                use glib::translate::{IntoGlib, ToGlibPtr};
                unsafe {
                    let mut list: *mut glib::ffi::GList = std::ptr::null_mut();
                    for d in &hits {
                        let p: *mut wpe_webkit::ffi::WebKitWebsiteData = d.to_glib_none().0;
                        list = glib::ffi::g_list_append(list, p as glib::ffi::gpointer);
                    }
                    let mp: *mut wpe_webkit::ffi::WebKitWebsiteDataManager = m.to_glib_none().0;
                    wpe_webkit::ffi::webkit_website_data_manager_remove(mp, wk::WebsiteDataTypes::ALL.into_glib(), list, std::ptr::null_mut(), None, std::ptr::null_mut());
                    glib::ffi::g_list_free(list);
                }
                let _ = tx;
            });
        }
        Cmd::Theme { ground, ink, ink3, accent, dark } => {
            // Pages see prefers-color-scheme follow the shell's light or dark.
            if let Some(st) = host.display.settings() {
                let _ = st.set_boolean("/wpe-platform/dark-mode", dark, wp::SettingsSource::Application);
            }
            *host.theme.borrow_mut() = (ground, ink, ink3, accent);
        }
        Cmd::Find { id, text } => {
            if let Some((v, _, _)) = tab(id) {
                if let Some(fc) = v.find_controller() {
                    if text.is_empty() {
                        fc.search_finish();
                    } else {
                        // Case-insensitive, wrapping around, with the matches counted.
                        fc.search(&text, 1 | 16, 1000);
                        fc.count_matches(&text, 1 | 16, 1000);
                    }
                }
            }
        }
        Cmd::FindStep { id, forward } => {
            if let Some((v, _, _)) = tab(id) {
                if let Some(fc) = v.find_controller() {
                    if forward { fc.search_next() } else { fc.search_previous() }
                }
            }
        }
        Cmd::Permission { id, allow } => {
            let r = host.permissions.borrow_mut().remove(&id);
            if let Some(r) = r {
                use wpe_webkit::PermissionRequestExt;
                if allow { r.allow() } else { r.deny() }
            }
        }
        Cmd::Visible(id, on) => {
            if let Some((_, wv, _)) = tab(id) {
                wv.set_visible(on);
            }
        }
        Cmd::ZoomAt { id, zoom, dx, dy } => {
            if let Some((v, _, _)) = tab(id) {
                let tx = host.ev.clone();
                glib::MainContext::ref_thread_default().spawn_local(async move {
                    // Where it is scrolled to is read first, and set once the page is laid out at the new
                    // size: moved before that, the move is shrunk along with everything else.
                    let before = v.evaluate_javascript_future("scrollX+','+scrollY", None, None).await.ok().map(|x| x.to_str().to_string());
                    v.set_zoom_level(zoom);
                    if let Some((x, y)) = before.as_deref().and_then(|s| s.split_once(',')).and_then(|(x, y)| Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?))) {
                        let script = format!("await new Promise(r=>{{requestAnimationFrame(()=>requestAnimationFrame(r));setTimeout(r,150)}});scrollTo({{left:{},top:{},behavior:'instant'}})", x + dx, y + dy);
                        let _ = v.call_async_javascript_function_future(&script, None, None, None).await;
                    }
                    let _ = tx.unbounded_send(Ev::Zooming(id));
                });
            }
        }
        Cmd::Zoom(id, z) => {
            if let Some((v, _, _)) = tab(id) {
                v.set_zoom_level(z);
            }
        }
    }
}

/// Notification permissions, given to WebKit when it asks for them (as a web process starts).
fn set_note_sites(c: &wk::WebContext, sites: &(Vec<String>, Vec<String>)) {
    // Decisions are kept by host: both of its origins.
    let origins = |hosts: &[String]| -> Vec<wk::SecurityOrigin> {
        // (kept without "www.": the site with it is the same one)
        // (only for a name: "www." on an address or with a port makes an origin WebKit crashes on)
        let named = |h: &str| !h.contains(':') && h.chars().any(|c| c.is_ascii_alphabetic());
        hosts
            .iter()
            .flat_map(|h| if named(h) { vec![h.clone(), format!("www.{h}")] } else { vec![h.clone()] })
            .flat_map(|h| ["https", "http"].map(|scheme| wk::SecurityOrigin::for_uri(&format!("{scheme}://{h}"))))
            .filter(|o| o.host().is_some_and(|h| !h.is_empty()))
            .collect()
    };
    let (a, b) = (origins(&sites.0), origins(&sites.1));
    // The binding hands WebKit an array where it reads a GList (and crashes): the lists are made here.
    unsafe {
        let list = |v: &[wk::SecurityOrigin]| -> *mut glib::ffi::GList {
            let mut l: *mut glib::ffi::GList = std::ptr::null_mut();
            for o in v {
                let p: *mut wpe_webkit::ffi::WebKitSecurityOrigin = o.to_glib_none().0;
                l = glib::ffi::g_list_append(l, p as glib::ffi::gpointer);
            }
            l
        };
        let (la, lb) = (list(&a), list(&b));
        let ctx: *mut wpe_webkit::ffi::WebKitWebContext = c.to_glib_none().0;
        wpe_webkit::ffi::webkit_web_context_initialize_notification_permissions(ctx, la, lb);
        // Transfer none: the lists are ours to free; the origins are freed with `a` and `b`.
        glib::ffi::g_list_free(la);
        glib::ffi::g_list_free(lb);
    }
}

/// The word around the caret, selected: in a text field by its own selection, elsewhere by the document's.
const SELECT_WORD_JS: &str = r#"(() => {
  const el = document.activeElement;
  if (el && (el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && /^(text|search|email|url|)$/.test(el.type)))) {
    const v = el.value, w = /[\p{L}\p{M}\p{N}'’]/u;
    if (el.selectionStart !== el.selectionEnd) return;
    let a = el.selectionStart, b = a;
    while (a > 0 && w.test(v[a - 1])) a--;
    while (b < v.length && w.test(v[b])) b++;
    if (b > a) el.setSelectionRange(a, b);
    return;
  }
  const s = getSelection();
  if (s && s.isCollapsed) { try { s.modify('move', 'backward', 'word'); s.modify('extend', 'forward', 'word'); } catch (e) {} }
})()"#;

// ── HTTPS-only ──────────────────────────────────────────────────────────

/// On a plain-HTTP address (after the "#"), lets that site through for the rest of the session.
const ALLOW_HTTP: &str = "#hs-allow-http";

/// The host of an address, lower case, without its port.
fn host_of(uri: &str) -> String {
    let rest = uri.split_once("://").map(|x| x.1).unwrap_or(uri);
    let hostport = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = if hostport.starts_with('[') { hostport.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() } else { hostport.rsplit_once(':').map(|x| x.0.to_string()).unwrap_or_else(|| hostport.to_string()) };
    host.to_ascii_lowercase()
}

/// A machine on this network (or this one): HTTPS is not to be expected of it.
pub fn is_local(host: &str) -> bool {
    let h = host.trim_end_matches('.');
    if h.is_empty() || h == "localhost" || !h.contains('.') && !h.starts_with('[') {
        return true;
    }
    if [".localhost", ".local", ".lan", ".internal", ".home.arpa", ".test"].iter().any(|s| h.ends_with(s)) {
        return true;
    }
    if h.starts_with("[::1]") || h.starts_with("[fe80") || h.starts_with("[fc") || h.starts_with("[fd") {
        return true;
    }
    match h.split('.').map(|p| p.parse::<u8>()).collect::<Result<Vec<u8>, _>>() {
        Ok(o) if o.len() == 4 => o[0] == 10 || o[0] == 127 || (o[0] == 192 && o[1] == 168) || (o[0] == 172 && (16..32).contains(&o[1])) || (o[0] == 169 && o[1] == 254),
        _ => false,
    }
}

/// The address to load, with HTTPS-only on: a plain-HTTP one on the internet goes over HTTPS (and is
/// remembered, to offer it back if that fails).
fn upgrade_for(host: &Host, id: u64, uri: &str) -> String {
    if !host.prefs.borrow().https_only || !uri.starts_with("http://") || uri.contains(ALLOW_HTTP) {
        return uri.to_string();
    }
    let h = host_of(uri);
    if is_local(&h) || host.http_ok.borrow().contains(&h) {
        return uri.to_string();
    }
    host.upgraded.borrow_mut().insert(id, uri.to_string());
    if std::env::var("BROWSER_DEBUG").is_ok() {
        eprintln!("https-only: {uri} upgraded");
    }
    format!("https://{}", &uri["http://".len()..])
}

/// The secure address this tab was upgraded to failed: a page saying so, with the plain one on offer.
fn no_https_page(host: &Host, id: u64, uri: &str) -> Option<String> {
    if std::env::var("BROWSER_DEBUG").is_ok() {
        eprintln!("https-only: {uri} failed; upgraded from {:?}", host.upgraded.borrow().get(&id));
    }
    let plain = host.upgraded.borrow().get(&id).cloned()?;
    if host_of(&plain) != host_of(uri) {
        return None;
    }
    host.upgraded.borrow_mut().remove(&id);
    let (ground, ink, ink3, accent) = &*host.theme.borrow();
    let esc = |x: &str| x.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let go = format!("{}{ALLOW_HTTP}", plain.split('#').next().unwrap_or(&plain)).replace('\'', "%27").replace('\\', "%5C");
    Some(format!(
        r#"<!doctype html><meta charset=utf-8><title>Not secure</title>
<style>html,body{{height:100%;margin:0;background:{ground};color:{ink};font-family:Inter,system-ui,sans-serif}}
body{{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;text-align:center;padding:0 24px}}
h1{{font-size:24px;font-weight:600;margin:0}}p{{margin:0;color:{ink3};max-width:540px;line-height:1.5}}code{{color:{ink};word-break:break-all}}
button{{margin-top:14px;height:38px;padding:0 22px;border:0;border-radius:19px;background:{accent};color:{ground};font:inherit;font-weight:600;cursor:pointer}}</style>
<h1>This site has no secure connection</h1><p>HTTPS-only is on, and <code>{h}</code> doesn't offer HTTPS. On the plain page, anyone on the network can see and change what you send and receive.</p>
<button onclick="location.href='{go}'">Open the insecure page</button><p style="font-size:13px">It is let through for this site until the browser closes.</p>"#,
        h = esc(&host_of(&plain)),
    ))
}

// ── tracking tags ───────────────────────────────────────────────────────

/// Tags sites add to addresses to follow who clicked what, from where (taken off when the browser
/// opens an address, and off links as they are clicked). Exact names, and prefixes ending in "_".
pub const TRACKING: &[&str] = &[
    "utm_", "fbclid", "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "msclkid", "mc_cid", "mc_eid", "yclid", "_ga", "_gl", "igshid", "igsh", "twclid", "ttclid",
    "li_fat_id", "_hsenc", "_hsmi", "__hssc", "__hstc", "__hsfp", "hsCtaTracking", "mkt_tok", "oly_anon_id", "oly_enc_id", "vero_id", "wickedid", "rb_clickid", "s_cid",
    "ef_id", "srsltid", "epik", "pk_campaign", "pk_kwd", "piwik_campaign", "piwik_kwd", "matomo_campaign", "matomo_kwd",
];

fn tracking_name(name: &str) -> bool {
    TRACKING.iter().any(|t| if t.ends_with('_') && t.len() > 1 { name.starts_with(t) } else { name == *t })
}

/// The address without its tracking tags (the rest of its query, and its fragment, as they were).
pub fn strip_tracking(url: &str) -> String {
    let (base, frag) = match url.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (url, None),
    };
    let Some((path, query)) = base.split_once('?') else { return url.to_string() };
    if !url.starts_with("http") {
        return url.to_string();
    }
    let kept: Vec<&str> = query.split('&').filter(|kv| !kv.is_empty() && !tracking_name(kv.split('=').next().unwrap_or(""))).collect();
    let mut out = path.to_string();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}

#[path = "translate_engine.rs"]
mod translate_engine;

#[path = "sleep_engine.rs"]
mod sleep_engine;

#[cfg(test)]
mod tracking_tests {
    use super::*;

    #[test]
    fn tags_come_off_and_the_rest_stays() {
        assert_eq!(strip_tracking("https://a.test/p?id=3&utm_source=x&utm_medium=y&fbclid=Z"), "https://a.test/p?id=3");
        assert_eq!(strip_tracking("https://a.test/p?utm_campaign=a#sec"), "https://a.test/p#sec");
        assert_eq!(strip_tracking("https://a.test/p?q=utm_source&gclid=1&page=2"), "https://a.test/p?q=utm_source&page=2");
        assert_eq!(strip_tracking("https://a.test/p?_ga=1&_gallery=2"), "https://a.test/p?_gallery=2");
        assert_eq!(strip_tracking("https://a.test/plain"), "https://a.test/plain");
        assert_eq!(strip_tracking("file:///x?utm_source=1"), "file:///x?utm_source=1");
    }
}


/// Files dropped from another app, handed to the page as its own drag would: entered, held over, and
/// dropped. Many pages only draw their drop area once something is dragged in, so what is under the
/// pointer is looked at again after a moment.
const DROP_JS: &str = r#"try{
const files=F.map(function(f){const b=atob(f.d);const a=new Uint8Array(b.length);for(let i=0;i<b.length;i++)a[i]=b.charCodeAt(i);return new File([a],f.n,{type:f.t});});
const dt=new DataTransfer();files.forEach(function(f){dt.items.add(f);});
const at=function(){let e=document.elementFromPoint(X,Y)||document.body;
while(e.shadowRoot){const i=e.shadowRoot.elementFromPoint(X,Y);if(!i||i===e)break;e=i;}
return e.tagName==='LABEL'&&e.control?e.control:e;};
const fire=function(n,e){const ev=new DragEvent(n,{bubbles:true,cancelable:true,composed:true,clientX:X,clientY:Y,dataTransfer:dt});e.dispatchEvent(ev);return ev;};
let el=at();fire('dragenter',el);
for(let i=0;i<6;i++){
if(el.tagName==='INPUT'&&el.type==='file'){el.files=dt.files;el.dispatchEvent(new Event('input',{bubbles:true}));el.dispatchEvent(new Event('change',{bubbles:true}));return 'taken';}
const wanted=fire('dragover',el).defaultPrevented;
await new Promise(function(r){setTimeout(r,70);});
const now=at();
if(now!==el){fire('dragenter',now);fire('dragleave',el);el=now;continue;}
if(wanted){fire('drop',el);return 'taken';}
if(i>1)break;
}
fire('dragleave',el);return 'no';
}catch(e){return 'no';}"#;

/// Where a video is on its page (CSS pixels, as the page is in view), the page's pixel ratio, and
/// the video's own size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PipAt {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub dpr: f64,
    pub vw: f64,
    pub vh: f64,
}

impl PipAt {
    pub fn parse(s: &str) -> Option<PipAt> {
        let j: serde_json::Value = serde_json::from_str(s).ok()?;
        let f = |k: &str| j[k].as_f64();
        let at = PipAt { x: f("x")?, y: f("y")?, w: f("w")?, h: f("h")?, dpr: f("dpr").unwrap_or(1.0).max(0.1), vw: f("vw").unwrap_or(16.0), vh: f("vh").unwrap_or(9.0) };
        (at.w > 1.0 && at.h > 1.0).then_some(at)
    }
}

/// One of the shell's programs (hyprshell-files…), found where it is installed even when the
/// desktop started the browser without ~/.local/bin on its PATH (as Hyprland's exec does).
/// The files the picker printed, one a line, as WebKit takes them: paths, not "file://" addresses (given
/// one of those it hands the page an empty file that cannot be read).
fn picked_paths(out: &str) -> Vec<String> {
    out.lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect()
}

pub fn shell_app(name: &str) -> std::path::PathBuf {
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(h) = std::env::var_os("HOME") {
        let h = std::path::PathBuf::from(h);
        dirs.push(h.join(".local/bin"));
        dirs.push(h.join(".local/share/hyprshell/rust/bin"));
    }
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        dirs.push(d);
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file()).unwrap_or_else(|| name.into())
}

#[cfg(test)]
mod upload_tests {
    #[test]
    fn picked_files_are_paths() {
        assert_eq!(super::picked_paths("/home/a/my pic.png\n\n/tmp/b#1.jpg\n"), ["/home/a/my pic.png", "/tmp/b#1.jpg"]);
    }
}
