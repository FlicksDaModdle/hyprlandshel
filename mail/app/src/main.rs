//! Hyprshell Mail, the window, in GPUI: the rail of mailboxes, the list of
//! conversations and the reader, over hyprshell-maild.

mod client;
mod compose;
mod fmt;
mod htmlview;
mod launch;
mod settings;
mod setup;
mod ui;

use client::{Answer, Client};
use gpui::{
    div, prelude::*, px, rgb, rgba, size, uniform_list, App, Application, Bounds, ClickEvent, Context, CursorStyle, Entity, FocusHandle,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render, ScrollHandle, SharedString,
    UniformListScrollHandle, Window, WindowBounds, WindowDecorations, WindowOptions,
};
use hyprshell_gpui_kit::{
    icons,
    input::{self, InputEvent, TextInput},
    springs::Springs,
    theme::{self, with_alpha, Theme},
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn theme_mix_between(a: gpui::Rgba, b: gpui::Rgba, t: f32) -> gpui::Rgba {
    theme::mix(a, b, t)
}

pub fn theme_mix(c: gpui::Rgba) -> gpui::Rgba {
    theme::mix(c, rgb(0x000000), 0.08)
}

/// What a toast can offer to do.
#[derive(Clone)]
pub enum ToastAction {
    Undo(i64),
    Cancel(i64),
}

/// Where the keyboard goes next in the compose window.
#[derive(Clone, Copy)]
pub enum Focus {
    To,
    Cc,
    Bcc,
    Subject,
    Body,
    SetupEmail,
}

const BAR: f32 = 46.0;
const RAIL: f32 = 232.0;
const RAIL_COMPACT: f32 = 60.0;
const LIST: f32 = 392.0;
const ROW: f32 = 78.0;

#[derive(Clone, PartialEq)]
struct Place {
    view: String,
    account: String,
    folder: String,
}

struct Mail {
    /// What the launch asked for, until the accounts are known.
    pending_launch: Option<Vec<String>>,
    win: gpui::AnyWindowHandle,
    /// A tile too narrow for the full rail: icons only.
    compact: bool,
    /// The one account shown, and whether the account menu is open.
    current: String,
    acct_menu: bool,
    /// An open menu in the reader: "" none, "move", "more".
    reader_menu: &'static str,
    /// The window's logical width, and what fits: the rail may hide behind a button, and
    /// when the list and a reader do not both fit only one of them shows.
    win_w: f32,
    rail_open: bool,
    single: bool,
    /// Messages whose web pictures were asked for.
    html_allow: std::collections::HashSet<i64>,
    /// Selected text in a formatted message: which one, where it began, where it is now.
    html_sel: Option<(i64, htmlview::Pos, htmlview::Pos)>,
    html_drag: bool,
    html_down: Option<(f32, f32)>,
    html_over_link: bool,
    /// Formatted messages drawn so far, by message and width.
    html: HashMap<(i64, u32), htmlview::Rendered>,
    html_pending: std::collections::HashSet<(i64, u32)>,
    html_helper: htmlview::Html,
    html_bounds: HashMap<i64, std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>>,
    html_scale: f32,
    /// The width formatted mail is drawn at, from the window.
    html_width: u32,
    /// Open compose menu: 0 none, 1 templates, 2 send later.
    menu: u8,
    snooze_menu: bool,
    later_input: Entity<TextInput>,
    invite_answers: HashMap<i64, String>,
    tpl: Option<settings::TplState>,
    person: Option<settings::PersonState>,
    oauth_app: Option<settings::ClientState>,
    contacts: Vec<Value>,
    templates: Vec<Value>,
    setup: Option<setup::SetupState>,
    oauth_clients: Value,
    compose: Option<compose::ComposeState>,
    settings: Value,
    drafts: Vec<Value>,
    outbox: Vec<Value>,
    focus_request: Option<Focus>,
    toast_action: Option<ToastAction>,
    client: Option<Client>,
    theme: Theme,
    theme_stamp: Option<std::time::SystemTime>,
    tz: i64,
    accounts: Vec<Value>,
    folders: Vec<Value>,
    unread: i64,
    by_account: HashMap<String, i64>,
    place: Place,
    query: String,
    items: Vec<Value>,
    total: i64,
    open: Option<i64>,
    thread: Vec<Value>,
    bodies: HashMap<i64, Value>,
    expanded: HashSet<i64>,
    search: Entity<TextInput>,
    list_scroll: UniformListScrollHandle,
    reader_scroll: ScrollHandle,
    focus: FocusHandle,
    hovered: Option<String>,
    toast: Option<(String, u64)>,
    toast_last: String,
    token: u64,
    springs: Springs,
}

impl Mail {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Mail {
        let t = Theme::load();
        let search = cx.new(|cx| TextInput::new(cx, "Search mail", t.ink, t.ink3, t.accent, 13.0));
        cx.subscribe(&search, |m: &mut Mail, input, ev: &InputEvent, cx| match ev {
            InputEvent::Enter => {
                m.query = input.read(cx).text().trim().to_string();
                m.load_list(cx);
            }
            InputEvent::Change => {
                if input.read(cx).text().trim().is_empty() && !m.query.is_empty() {
                    m.query.clear();
                    m.load_list(cx);
                }
            }
        })
        .detach();
        let _ = window;
        let later_input = cx.new(|cx| TextInput::new(cx, "2026-12-24 09:00", t.ink, t.ink3, t.accent, 13.0));
        Mail {
            pending_launch: None,
            win: window.window_handle(),
            compact: false,
            current: String::new(),
            acct_menu: false,
            reader_menu: "",
            win_w: 1400.0,
            rail_open: false,
            single: false,
            html_allow: Default::default(),
            html_sel: None,
            html_drag: false,
            html_down: None,
            html_over_link: false,
            html: HashMap::new(),
            html_pending: Default::default(),
            html_helper: htmlview::Html::start(),
            html_bounds: HashMap::new(),
            html_scale: 1.0,
            html_width: 640,
            menu: 0,
            snooze_menu: false,
            later_input,
            invite_answers: HashMap::new(),
            tpl: None,
            person: None,
            oauth_app: None,
            contacts: vec![],
            templates: vec![],
            setup: None,
            oauth_clients: json!({}),
            compose: None,
            settings: json!({}),
            drafts: vec![],
            outbox: vec![],
            focus_request: None,
            toast_action: None,
            client: None,
            theme: t,
            theme_stamp: theme::modified(),
            tz: fmt::tz_offset(),
            accounts: vec![],
            folders: vec![],
            unread: 0,
            by_account: HashMap::new(),
            place: Place { view: "inbox".into(), account: String::new(), folder: String::new() },
            query: String::new(),
            items: vec![],
            total: 0,
            open: None,
            thread: vec![],
            bodies: HashMap::new(),
            expanded: HashSet::new(),
            search,
            list_scroll: UniformListScrollHandle::new(),
            reader_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            hovered: None,
            toast: None,
            toast_last: String::new(),
            token: 0,
            springs: Springs::new(),
        }
    }

    // ── the service ──────────────────────────────────────────────────────
    /// The line to the service (off the main thread: it may have to start it),
    /// its events, and the theme, followed once a second.
    fn start(&mut self, cx: &mut Context<Self>) {
        // The line to the service, off the main thread: it may have to start it.
        cx.spawn(async move |this, cx| {
            let conn = cx.background_executor().spawn(async { client::connect() }).await;
            let Some((client, mut events)) = conn else { return };
            let _ = this.update(cx, |m: &mut Mail, cx| {
                m.client = Some(client);
                m.load_meta(cx);
                m.load_list(cx);
                cx.notify();
            });
            use futures::StreamExt;
            while let Some((name, data)) = events.next().await {
                let _ = this.update(cx, |m: &mut Mail, cx| match name.as_str() {
                    "changed" | "unread" => {
                        m.load_meta(cx);
                        m.load_list(cx);
                    }
                    "oauth" => m.on_oauth(&data, cx),
                    _ => {}
                });
            }
        })
        .detach();
        // The theme, followed once a second.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(1000)).await;
            let ok = this.update(cx, |m: &mut Mail, cx| {
                let s = theme::modified();
                if s != m.theme_stamp {
                    m.theme_stamp = s;
                    m.theme = Theme::load();
                    cx.notify();
                }
            });
            if ok.is_err() {
                break;
            }
        })
        .detach();
    }

    fn call(&self, cmd: &str, args: Value, cx: &mut Context<Self>, then: impl FnOnce(&mut Mail, Answer, &mut Context<Mail>) + 'static) {
        let Some(c) = &self.client else { return };
        let rx = c.call(cmd, args);
        cx.spawn(async move |this, cx| {
            let a = rx.await.unwrap_or_else(|_| Err("The mail service stopped".into()));
            let _ = this.update(cx, |m, cx| then(m, a, cx));
        })
        .detach();
    }

    fn say(&mut self, text: &str, cx: &mut Context<Self>) {
        self.say_with(text, None, cx);
    }

    fn say_with(&mut self, text: &str, action: Option<ToastAction>, cx: &mut Context<Self>) {
        self.token += 1;
        let t = self.token;
        let keep = if action.is_some() { 8000 } else { 2600 };
        self.toast_action = action;
        self.toast = Some((text.to_string(), t));
        self.toast_last = text.to_string();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(keep)).await;
            let _ = this.update(cx, |m, cx| {
                if m.toast.as_ref().is_some_and(|(_, k)| *k == t) {
                    m.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fail(&mut self, a: &Answer, cx: &mut Context<Self>) -> bool {
        if let Err(e) = a {
            let e = e.clone();
            self.say(&e, cx);
            true
        } else {
            false
        }
    }

    fn load_meta(&mut self, cx: &mut Context<Self>) {
        self.call("accounts.list", json!({}), cx, |m, a, cx| {
            if let Ok(Value::Array(v)) = a {
                m.accounts = v;
                m.pick_account(cx);
                cx.notify();
            }
        });
        self.call("folders", json!({}), cx, |m, a, cx| {
            if let Ok(Value::Array(v)) = a {
                m.folders = v;
                cx.notify();
            }
        });
        self.call("settings.get", json!({}), cx, |m, a, cx| {
            if let Ok(v) = a {
                m.settings = v;
                m.pick_account(cx);
                cx.notify();
            }
        });
        self.load_side(cx);
        self.call("status", json!({}), cx, |m, a, cx| {
            if let Ok(v) = a {
                m.unread = v["unread"].as_i64().unwrap_or(0);
                m.by_account = v["byAccount"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0))).collect()).unwrap_or_default();
                cx.notify();
            }
        });
    }

    /// The account being viewed: the remembered one if it still exists, else the first.
    fn current_account(&self) -> String {
        let has = |id: &str| self.accounts.iter().any(|a| a["id"].as_str() == Some(id));
        if has(&self.current) {
            return self.current.clone();
        }
        if let Some(id) = self.settings["viewAccount"].as_str().filter(|id| has(id)) {
            return id.to_string();
        }
        self.accounts.first().and_then(|a| a["id"].as_str()).unwrap_or("").to_string()
    }

    /// Once accounts and settings are known: show the current one's inbox.
    fn pick_account(&mut self, cx: &mut Context<Self>) {
        if self.accounts.is_empty() {
            return;
        }
        let want = self.current_account();
        if self.place.view != "settings" && self.place.account != want && self.query.is_empty() {
            let v = self.place.view.clone();
            let f = if self.place.account.is_empty() { self.place.folder.clone() } else { String::new() };
            self.current = want.clone();
            self.place = Place { view: v, account: want, folder: f };
            self.load_list(cx);
        }
        self.current = self.current_account();
        if let Some(a) = self.pending_launch.take() {
            self.apply_launch(a, cx);
        }
        cx.notify();
    }

    /// A launch's arguments: a new message from a mailto: link or --compose, on the account asked for.
    fn apply_launch(&mut self, args: Vec<String>, cx: &mut Context<Self>) {
        let l = launch::parse(&args);
        if self.accounts.is_empty() {
            self.pending_launch = Some(args);
            return;
        }
        if let Some(a) = l.account.as_deref().filter(|a| self.accounts.iter().any(|x| x["id"].as_str() == Some(a))) {
            self.current = a.to_string();
            self.set_setting("viewAccount", json!(a), cx);
        }
        if let Some(mut c) = l.compose {
            c["account"] = json!(self.current_account());
            self.compose_from_request(&c, cx);
        }
        // Whoever launched it wants to see it.
        let win = self.win;
        let _ = cx.update_window(win, |_, w, _| w.activate_window());
        cx.notify();
    }

    fn switch_account(&mut self, id: &str, cx: &mut Context<Self>) {
        self.acct_menu = false;
        self.compose = None;
        self.go("inbox", id, "", cx);
    }

    /// The account at the top of the rail, and a way to change it. Mail arriving in the
    /// others still notifies; here it shows as a count.
    fn switcher(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let cur = self.current_account();
        let acct = self.accounts.iter().find(|a| a["id"].as_str() == Some(cur.as_str())).cloned().unwrap_or(json!({}));
        let name = acct["name"].as_str().filter(|n| !n.is_empty()).or(acct["email"].as_str()).unwrap_or("No account").to_string();
        let email = acct["email"].as_str().unwrap_or("").to_string();
        let others: i64 = self.by_account.iter().filter(|(k, _)| **k != cur).map(|(_, v)| *v).sum();
        let over = self.hov("rv_acct");
        let compact = self.compact;
        div().id("rv_acct").h(px(54.0)).mx(px(8.0)).mt(px(8.0)).px(px(if compact { 0.0 } else { 10.0 })).when(compact, |d| d.justify_center()).relative().rounded(px(t.r_sm)).flex_none().flex().items_center().gap(px(10.0)).cursor(CursorStyle::PointingHand)
            .bg(if over || self.acct_menu { t.hover } else { gpui::rgba(0) })
            .on_hover(cx.listener(|m, h: &bool, _w, cx| {
                if *h { m.hovered = Some("rv_acct".into()) } else if m.hov("rv_acct") { m.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(|m, _e: &ClickEvent, _w, cx| { m.acct_menu = !m.acct_menu; cx.notify(); }))
            .child(
                div().size(px(32.0)).flex_none().rounded_full().bg(fmt::hue(&email.to_lowercase())).flex().items_center().justify_center()
                    .text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xffffff)).child(name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()),
            )
            .children((!compact).then(|| {
                div().flex_1().min_w_0().flex().flex_col()
                    .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(name.clone()))
                    .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.5)).text_color(t.ink3).child(email.clone()))
            }))
            .children((compact && others > 0).then(|| div().absolute().top(px(8.0)).right(px(8.0)).size(px(9.0)).rounded_full().bg(t.accent)))
            .children((!compact && others > 0).then(|| div().min_w(px(20.0)).h(px(18.0)).px(px(6.0)).rounded_full().bg(t.accent).flex().items_center().justify_center().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent).child(if others > 99 { "99+".to_string() } else { others.to_string() })))
            .children((!compact).then(|| icons::icon("chevronDown", 14.0, t.ink3, t.ink3, true, false)))
            .into_any_element()
    }

    /// The menu the switcher opens: each account with what is unread in it.
    fn acct_menu_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let cur = self.current_account();
        let mut rows: Vec<(String, std::rc::Rc<dyn Fn(&mut Mail, &mut Context<Mail>)>)> = vec![];
        for a in self.accounts.clone() {
            let id = a["id"].as_str().unwrap_or("").to_string();
            let name = a["name"].as_str().filter(|n| !n.is_empty()).or(a["email"].as_str()).unwrap_or("").to_string();
            let n = self.by_account.get(&id).copied().unwrap_or(0);
            let label = format!("{}{}{}", if id == cur { "✓ " } else { "" }, name, if n > 0 { format!("   {n}") } else { String::new() });
            rows.push((label, std::rc::Rc::new(move |m: &mut Mail, cx: &mut Context<Mail>| m.switch_account(&id, cx))));
        }
        rows.push(("+ Add an account…".into(), std::rc::Rc::new(|m: &mut Mail, cx: &mut Context<Mail>| { m.acct_menu = false; m.open_setup(None, cx) })));
        let menu = self.popup("am_", rows, cx);
        div().absolute().top(px(BAR + 62.0)).left(px(10.0)).child(menu).into_any_element()
    }

    fn load_side(&mut self, cx: &mut Context<Self>) {
        self.call("drafts.list", json!({}), cx, |m, a, cx| {
            if let Ok(Value::Array(v)) = a {
                m.drafts = v;
                cx.notify();
            }
        });
        self.call("templates.list", json!({}), cx, |m, a, cx| {
            if let Ok(Value::Array(v)) = a {
                m.templates = v;
                cx.notify();
            }
        });
        self.call("outbox.list", json!({}), cx, |m, a, cx| {
            if let Ok(Value::Array(v)) = a {
                m.outbox = v;
                cx.notify();
            }
        });
    }

    fn load_list(&mut self, cx: &mut Context<Self>) {
        let p = self.place.clone();
        let q = self.query.clone();
        let (cmd, args) = if q.is_empty() {
            ("list", json!({ "view": p.view, "account": p.account, "folder": p.folder, "limit": 300 }))
        } else {
            ("search", json!({ "query": q, "limit": 300 }))
        };
        self.call(cmd, args, cx, move |m, a, cx| {
            if m.place != p || m.query != q {
                return;
            }
            if let Ok(v) = a {
                m.items = v["items"].as_array().cloned().unwrap_or_default();
                m.total = v["total"].as_i64().unwrap_or(m.items.len() as i64);
                if m.open.is_some_and(|id| !m.items.iter().any(|i| i["id"].as_i64() == Some(id))) {
                    // What was open is no longer in the list (archived, moved): the next one.
                }
                cx.notify();
            }
        });
    }

    fn go(&mut self, view: &str, account: &str, folder: &str, cx: &mut Context<Self>) {
        // One account at a time: a view with no account means the current one.
        let account = if account.is_empty() && view != "settings" { self.current_account() } else { account.to_string() };
        if !account.is_empty() && self.current != account {
            self.current = account.clone();
            self.set_setting("viewAccount", json!(account), cx);
        }
        self.acct_menu = false;
        self.place = Place { view: view.into(), account, folder: folder.into() };
        self.query.clear();
        self.search.update(cx, |s, cx| s.set_text("", cx));
        self.open = None;
        self.thread.clear();
        self.load_list(cx);
        cx.notify();
    }

    fn open_conv(&mut self, id: i64, cx: &mut Context<Self>) {
        // Reading something else: what was being written is kept as a draft.
        if self.compose.is_some() {
            self.close_compose(cx);
        }
        self.open = Some(id);
        self.thread.clear();
        self.expanded.clear();
        self.call("thread", json!({ "id": id }), cx, move |m, a, cx| {
            if m.open != Some(id) {
                return;
            }
            if let Ok(Value::Array(v)) = a {
                m.thread = v;
                // The newest is open, the older ones folded.
                if let Some(last) = m.thread.last().and_then(|x| x["id"].as_i64()) {
                    m.expanded.insert(last);
                }
                let ids: Vec<i64> = m.thread.iter().filter_map(|x| x["id"].as_i64()).collect();
                let last = ids.last().copied();
                for mid in ids {
                    let mark = Some(mid) == last;
                    m.call("get", json!({ "id": mid, "markRead": mark }), cx, move |m, a, cx| {
                        if let Ok(v) = a {
                            m.bodies.insert(mid, v);
                            cx.notify();
                        }
                    });
                }
                cx.notify();
            }
        });
        cx.notify();
    }

    fn act(&mut self, cmd: &str, extra: Value, ok_text: Option<&str>, cx: &mut Context<Self>) {
        let Some(id) = self.open else { return };
        let mut args = json!({ "ids": [id], "thread": true });
        if let (Some(o), Some(e)) = (args.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                o.insert(k.clone(), v.clone());
            }
        }
        let text = ok_text.map(str::to_string);
        // Moving it away: the next conversation comes up in its place.
        let moves = matches!(cmd, "archive" | "trash" | "spam" | "deleteForever" | "snooze" | "move");
        let at = self.items.iter().position(|i| i["id"].as_i64() == Some(id));
        self.call(cmd, args, cx, move |m, a, cx| {
            if m.fail(&a, cx) {
                return;
            }
            if let Some(t) = &text {
                m.say(t, cx);
            }
            if moves {
                if let Some(at) = at {
                    if at < m.items.len() {
                        m.items.remove(at);
                    }
                    let next = m.items.get(at.min(m.items.len().saturating_sub(1))).and_then(|i| i["id"].as_i64());
                    match next {
                        Some(n) => m.open_conv(n, cx),
                        None => {
                            m.open = None;
                            m.thread.clear();
                        }
                    }
                }
            }
            m.load_meta(cx);
            m.load_list(cx);
        });
    }

    fn step(&mut self, by: i32, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let at = self.open.and_then(|id| self.items.iter().position(|i| i["id"].as_i64() == Some(id)));
        let next = match at {
            Some(a) => (a as i32 + by).clamp(0, self.items.len() as i32 - 1) as usize,
            None => 0,
        };
        if let Some(id) = self.items[next]["id"].as_i64() {
            self.open_conv(id, cx);
            self.list_scroll.scroll_to_item(next, gpui::ScrollStrategy::Center);
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let search_focused = self.search.read(cx).focus_handle.is_focused(window);
        let ctrl = e.keystroke.modifiers.control;
        let k = e.keystroke.key.as_str();
        if ctrl && self.compose.is_none() && !search_focused && self.setup.is_none() && self.tpl.is_none() && self.person.is_none() && self.oauth_app.is_none() {
            if k == "c" {
                if let Some((id, a, b)) = self.html_sel {
                    if let Some(r) = self.html.get(&(id, self.html_width)) {
                        let text = r.text(a, b);
                        if !text.is_empty() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                            self.say("Copied", cx);
                        }
                    }
                    return;
                }
            } else if k == "a" {
                if let Some((id, _, _)) = self.html_sel.or_else(|| self.open.map(|o| (o, (0, 0), (0, 0)))) {
                    if let Some(r) = self.html.get(&(id, self.html_width)) {
                        let (a, b) = r.all();
                        self.html_sel = Some((id, a, b));
                        cx.notify();
                    }
                    return;
                }
            }
        }
        // Writing: the boxes take the keys; Ctrl+Enter sends.
        if self.compose.is_some() {
            if k == "tab" {
                let c = self.compose.as_ref().unwrap();
                let mut order: Vec<(Focus, FocusHandle)> = vec![(Focus::To, c.to.read(cx).focus_handle.clone())];
                if c.show_cc {
                    order.push((Focus::Cc, c.cc.read(cx).focus_handle.clone()));
                    order.push((Focus::Bcc, c.bcc.read(cx).focus_handle.clone()));
                }
                order.push((Focus::Subject, c.subject.read(cx).focus_handle.clone()));
                order.push((Focus::Body, c.body.read(cx).focus_handle.clone()));
                let at = order.iter().position(|(_, h)| h.is_focused(window)).unwrap_or(order.len() - 1);
                let n = order.len();
                let next = if e.keystroke.modifiers.shift { (at + n - 1) % n } else { (at + 1) % n };
                self.focus_request = Some(order[next].0);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if ctrl && k == "enter" {
                self.send_compose(cx);
                cx.stop_propagation();
            } else if k == "escape" {
                if self.compose.as_ref().is_some_and(|c| c.account_menu) {
                    if let Some(c) = &mut self.compose {
                        c.account_menu = false;
                    }
                    cx.notify();
                }
            } else if ctrl && (k == "q" || k == "w") {
                cx.quit();
            }
            return;
        }
        if search_focused {
            if k == "escape" {
                self.search.update(cx, |s, cx| s.set_text("", cx));
                if !self.query.is_empty() {
                    self.query.clear();
                    self.load_list(cx);
                }
                window.focus(&self.focus);
            }
            return;
        }
        match k {
            "j" | "down" if !ctrl => self.step(1, cx),
            "k" | "up" if !ctrl => self.step(-1, cx),
            "e" => self.act("archive", json!({}), Some("Archived"), cx),
            "#" | "delete" => self.act("trash", json!({}), Some("Moved to the bin"), cx),
            "s" => {
                let on = !self.items.iter().find(|i| i["id"].as_i64() == self.open).is_some_and(|i| i["anyFlagged"] == true || i["flagged"] == true);
                self.act("flag", json!({ "flag": "flagged", "value": on }), None, cx);
            }
            "u" => {
                let seen = self.items.iter().find(|i| i["id"].as_i64() == self.open).is_some_and(|i| i["seen"] == true && i["unreadCount"].as_i64().unwrap_or(0) == 0);
                self.act("flag", json!({ "flag": "seen", "value": !seen }), None, cx);
            }
            "/" => window.focus(&self.search.read(cx).focus_handle),
            "c" if !ctrl => self.new_message(cx),
            "r" if !ctrl => self.reply(false, cx),
            "a" if !ctrl => self.reply(true, cx),
            "f" if !ctrl => self.forward(cx),
            "r" if ctrl => {
                self.call("sync", json!({}), cx, |m, a, cx| {
                    if !m.fail(&a, cx) {
                        m.say("Checking for mail", cx);
                    }
                });
            }
            "escape" => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.search.update(cx, |s, cx| s.set_text("", cx));
                    self.load_list(cx);
                } else if self.open.is_some() {
                    self.open = None;
                    self.thread.clear();
                } else {
                    cx.quit();
                }
            }
            "q" | "w" if ctrl => cx.quit(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn hov(&self, id: &str) -> bool {
        self.hovered.as_deref() == Some(id)
    }

    fn avatar(&self, name: &str, email: &str, size: f32) -> impl IntoElement {
        div()
            .size(px(size))
            .flex_none()
            .rounded_full()
            .bg(fmt::hue(&if email.is_empty() { name.to_lowercase() } else { email.to_lowercase() }))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px((size * 0.38).round()))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(0xffffff))
            .child(fmt::initials(name, email))
    }

    /// A glyph button.
    #[allow(clippy::too_many_arguments)]
    fn tool(&mut self, id: &'static str, glyph: &'static str, danger: bool, on: bool, cx: &mut Context<Self>, act: impl Fn(&mut Mail, &mut Window, &mut Context<Mail>) + 'static) -> impl IntoElement {
        let t = self.theme;
        let over = self.hov(id);
        let tint = self.springs.get(&format!("tint_{id}"), if over || on { 1.0 } else { 0.0 }, 130.0, 0.0) as f32;
        let bg = if on { with_alpha(t.sel, t.sel.a * tint) } else if danger { with_alpha(t.accent, tint) } else { with_alpha(t.hover, t.hover.a * tint) };
        let ink = if over && danger { t.on_accent } else if on { t.accent } else { t.ink2 };
        div()
            .id(id)
            .size(px(32.0))
            .flex_none()
            .rounded(px(t.r_sm))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::PointingHand)
            // In the title bar a press would start moving the window and swallow the click.
            .on_mouse_down(MouseButton::Left, cx.listener(|_m, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
            .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                if *h { m.hovered = Some(id.into()) } else if m.hov(id) { m.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |m, _e: &ClickEvent, w, cx| {
                act(m, w, cx);
                cx.notify();
            }))
            .child(icons::icon(glyph, 17.0, ink, ink, true, false))
    }

    // ── the rail ─────────────────────────────────────────────────────────
    fn rail_row(&mut self, id: String, glyph: &'static str, label: String, count: i64, active: bool, view: String, account: String, folder: String, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let over = self.hov(&id);
        let id2 = id.clone();
        let compact = self.compact;
        let tint = self.springs.get(&format!("rt_{id}"), if over { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
        let act = self.springs.get(&format!("ra_{id}"), if active { 1.0 } else { 0.0 }, 190.0, 0.7) as f32;
        let bg = if act * t.sel.a >= tint * t.hover.a { with_alpha(t.sel, t.sel.a * act.clamp(0.0, 1.0)) } else { with_alpha(t.hover, t.hover.a * tint) };
        div()
            .id(SharedString::from(id))
            .h(px(34.0))
            .mx(px(8.0))
            .px(px(if compact { 0.0 } else { 12.0 }))
            .rounded(px(t.r_sm))
            .bg(bg)
            .relative()
            .flex()
            .items_center()
            .when(compact, |d| d.justify_center())
            .gap(px(11.0))
            .cursor(CursorStyle::PointingHand)
            .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                if *h { m.hovered = Some(id2.clone()) } else if m.hovered.as_deref() == Some(id2.as_str()) { m.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| m.go(&view, &account, &folder, cx)))
            .children((act > 0.02).then(|| div().absolute().left(px(-8.0)).top(px(8.0 + 9.0 * (1.0 - act))).w(px(3.0)).h(px(18.0 * act.max(0.0))).rounded(px(2.0)).bg(t.accent)))
            .child(icons::icon(glyph, 17.0, t.ink2, t.accent, true, false))
            .children((!compact).then(|| div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(13.0)).font_weight(if active || count > 0 { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).text_color(t.ink).child(label)))
            .children((!compact && count > 0).then(|| div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(if active { t.accent } else { t.ink3 }).child(count.to_string())))
            // Icons only: a dot says there is something unread.
            .children((compact && count > 0).then(|| div().absolute().top(px(6.0)).right(px(10.0)).size(px(8.0)).rounded_full().bg(t.accent)))
    }

    fn rail(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let mut col = div().flex().flex_col().gap(px(1.0)).py(px(10.0));
        let p = self.place.clone();
        let views: [(&str, &'static str, &str); 10] = [
            ("inbox", "m_inbox", "Inbox"),
            ("flagged", "m_flag", "Flagged"),
            ("snoozed", "m_clock", "Snoozed"),
            ("drafts", "m_pencil", "Drafts"),
            ("sent", "m_send", "Sent"),
            ("outbox", "m_calendar", "Scheduled"),
            ("archive", "m_archive", "Archive"),
            ("attachments", "m_paperclip", "Attachments"),
            ("junk", "m_alert", "Junk"),
            ("trash", "m_trash", "Bin"),
        ];
        let cur = self.current_account();
        for (v, g, l) in views {
            let count = match v {
                "inbox" => self.by_account.get(&cur).copied().unwrap_or(0),
                "drafts" => self.drafts.iter().filter(|d| d["account"].as_str() == Some(cur.as_str())).count() as i64,
                "outbox" => self.outbox.iter().filter(|d| d["account"].as_str() == Some(cur.as_str())).count() as i64,
                _ => 0,
            };
            if v == "outbox" && count == 0 {
                continue;
            }
            let active = p.view == v && p.folder.is_empty() && p.account == cur && self.query.is_empty();
            col = col.child(self.rail_row(format!("rv_{v}"), g, l.into(), count, active, v.into(), cur.clone(), String::new(), cx));
        }
        // This account's own folders (the usual ones are above).
        let own: Vec<Value> = self.folders.iter().filter(|f| f["account"].as_str() == Some(cur.as_str()) && f["selectable"] != false && f["role"].as_str().unwrap_or("").is_empty()).cloned().collect();
        if !own.is_empty() {
            col = col.child(div().h(px(1.0)).mx(px(20.0)).my(px(8.0)).bg(t.rule));
        }
        for f in own {
            let path = f["path"].as_str().unwrap_or("").to_string();
            let delim = f["delim"].as_str().filter(|d| !d.is_empty()).unwrap_or("/").to_string();
            let depth = path.split(delim.as_str()).count().saturating_sub(1);
            let fname = f["name"].as_str().unwrap_or(&path).to_string();
            let active = p.account == cur && p.folder == path && self.query.is_empty();
            let unread = f["unread"].as_i64().unwrap_or(0);
            let row = self.rail_row(format!("rf_{cur}_{path}"), "m_folder", fname, unread, active, "folder".into(), cur.clone(), path, cx);
            col = col.child(div().pl(px(if self.compact { 0.0 } else { 12.0 * depth as f32 })).child(row));
        }
        let settings_row = {
            let settings_active = p.view == "settings";
            let compact = self.compact;
            div().id("rv_settings").h(px(36.0)).mx(px(8.0)).my(px(8.0)).px(px(if compact { 0.0 } else { 12.0 })).when(compact, |d| d.justify_center()).rounded(px(t.r_sm)).bg(if settings_active { t.sel } else if self.hov("rv_settings") { t.hover } else { gpui::rgba(0) }).flex().items_center().gap(px(11.0)).cursor(CursorStyle::PointingHand)
                .on_hover(cx.listener(|m, h: &bool, _w, cx| {
                    if *h { m.hovered = Some("rv_settings".into()) } else if m.hov("rv_settings") { m.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(|m, _e: &ClickEvent, _w, cx| m.open_settings(cx)))
                .child(icons::icon("settings", 17.0, t.ink2, t.accent, true, false))
                .children((!compact).then(|| div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child("Settings")))
        };
        let compact = self.compact;
        let compose = div().id("rv_compose").h(px(40.0)).mx(px(if compact { 10.0 } else { 10.0 })).mt(px(12.0)).mb(px(4.0)).rounded(px(t.r_sm)).flex_none().flex().items_center().justify_center().gap(px(9.0)).cursor(CursorStyle::PointingHand)
            .bg(if self.hov("rv_compose") { crate::theme_mix(t.accent) } else { t.accent }).text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent)
            .on_hover(cx.listener(|m, h: &bool, _w, cx| {
                if *h { m.hovered = Some("rv_compose".into()) } else if m.hov("rv_compose") { m.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(|m, _e: &ClickEvent, _w, cx| m.new_message(cx)))
            .child(icons::icon("m_pencil", 17.0, t.on_accent, t.on_accent, true, false))
            .children((!compact).then(|| div().child("Compose")));
        let switcher = self.switcher(cx);
        div().id("rail").w(px(if self.compact { RAIL_COMPACT } else { RAIL })).h_full().flex_none().border_r_1().border_color(t.rule).flex().flex_col()
            .child(switcher)
            .child(compose)
            .child(div().id("rail_scroll").flex_1().min_h_0().overflow_y_scroll().child(col))
            .child(div().flex_none().border_t_1().border_color(t.rule).child(settings_row))
    }

    // ── the list ─────────────────────────────────────────────────────────
    fn list(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let n = self.items.len();
        let title = if !self.query.is_empty() {
            format!("Search: {}", self.query)
        } else if !self.place.folder.is_empty() {
            self.folders.iter().find(|f| f["path"].as_str() == Some(self.place.folder.as_str()) && f["account"].as_str() == Some(self.place.account.as_str())).and_then(|f| f["name"].as_str().map(str::to_string)).unwrap_or_default()
        } else {
            match self.place.view.as_str() {
                "inbox" => "Inbox",
                "flagged" => "Starred",
                "snoozed" => "Snoozed",
                "drafts" => "Drafts",
                "sent" => "Sent",
                "outbox" => "Outbox",
                "archive" => "Archive",
                "junk" => "Junk",
                "trash" => "Bin",
                v => v,
            }
            .to_string()
        };
        let sent_view = matches!(self.place.view.as_str(), "sent" | "drafts");
        let local = self.local_rows(cx);
        let outbox_view = self.place.view == "outbox";
        div().when(self.single, |d| d.flex_1().min_w_0()).when(!self.single, |d| d.w(px(LIST)).flex_none()).h_full().border_r_1().border_color(t.rule).flex().flex_col()
            .child(
                div().h(px(54.0)).flex_none().px(px(20.0)).flex().items_center().gap(px(10.0))
                    .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(title))
                    .child(div().text_size(px(12.0)).text_color(t.ink3).child(if self.total > 0 { format!("{}", self.total) } else { String::new() })),
            )
            .children((!local.is_empty()).then(|| div().flex_none().max_h(px(ROW * 5.0)).flex().flex_col().children(local)))
            .child(if outbox_view {
                div().flex_1().into_any_element()
            } else if n == 0 {
                div().flex_1().flex().items_center().justify_center().text_size(px(13.0)).text_color(t.ink3).child(if self.query.is_empty() { "Nothing here" } else { "No mail matches" }).into_any_element()
            } else {
                
                uniform_list("conversations", n, cx.processor(move |this: &mut Mail, range: std::ops::Range<usize>, _window, cx| {
                    range.map(|ix| this.row(ix, sent_view, cx)).collect::<Vec<_>>()
                }))
                .track_scroll(self.list_scroll.clone())
                .flex_1()
                .into_any_element()
            })
    }

    /// Drafts kept here, and mail waiting in the outbox: rows of their own.
    fn local_rows(&mut self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let t = self.theme;
        let mut out: Vec<gpui::AnyElement> = vec![];
        if self.place.view == "drafts" && self.place.folder.is_empty() {
            for (i, d) in self.drafts.clone().into_iter().enumerate() {
                let p = &d["draft"];
                let to = p["to"].as_array().and_then(|a| a.first()).map(|x| x["name"].as_str().filter(|s| !s.is_empty()).or(x["email"].as_str()).unwrap_or("").to_string()).unwrap_or_default();
                let subject = p["subject"].as_str().filter(|s| !s.is_empty()).unwrap_or("(no subject)").to_string();
                let snippet = p["body"].as_str().unwrap_or("").lines().find(|l| !l.trim().is_empty() && !l.starts_with("--")).unwrap_or("").to_string();
                let hid = format!("draft{i}");
                let hid2 = hid.clone();
                let over = self.hov(&hid);
                let when = fmt::short_date(d["updated"].as_i64().unwrap_or(0), self.tz);
                let dd = d.clone();
                out.push(
                    div().id(SharedString::from(hid.clone())).h(px(ROW)).px(px(6.0)).py(px(2.0)).child(
                        div().id(SharedString::from(format!("{hid}in"))).size_full().relative().rounded(px(t.r_sm)).bg(if over { t.hover } else { gpui::rgba(0) }).cursor(CursorStyle::PointingHand)
                            .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                                if *h { m.hovered = Some(hid2.clone()) } else if m.hovered.as_deref() == Some(hid2.as_str()) { m.hovered = None }
                                cx.notify();
                            }))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |m, _e: &MouseDownEvent, _w, cx| m.open_draft(&dd, cx)))
                            .child(div().absolute().left(px(12.0)).top(px(12.0)).size(px(34.0)).rounded_full().bg(t.sel).flex().items_center().justify_center().child(icons::icon("file", 18.0, t.ink2, t.accent, false, false)))
                            .child(
                                div().absolute().left(px(58.0)).right(px(12.0)).top(px(9.0)).bottom(px(6.0)).flex().flex_col().gap(px(2.0))
                                    .child(div().flex().items_baseline().gap(px(8.0))
                                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(if to.is_empty() { "Draft".to_string() } else { format!("To: {to}") }))
                                        .child(div().flex_none().text_size(px(11.5)).text_color(t.accent).child(format!("Draft · {when}"))))
                                    .child(div().flex().child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).text_color(t.ink).child(subject)))
                                    .child(div().flex().child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink3).child(snippet))),
                            ),
                    ).into_any_element(),
                );
            }
        }
        if self.place.view == "outbox" {
            for (i, o) in self.outbox.clone().into_iter().enumerate() {
                let id = o["id"].as_i64().unwrap_or(0);
                let summary = o["summary"].as_str().unwrap_or("").to_string();
                let err = o["error"].as_str().unwrap_or("").to_string();
                let at = o["sendAt"].as_i64().unwrap_or(0);
                let status = if !err.is_empty() { err.clone() } else if at > crate::now() { format!("Sends {}", fmt::long_date(at, self.tz)) } else { "Sending…".to_string() };
                let (b1, b2) = (format!("ob_now{i}"), format!("ob_cancel{i}"));
                let btn = |this: &mut Mail, hid: String, label: &'static str, cx: &mut Context<Mail>, act: Box<dyn Fn(&mut Mail, &mut Context<Mail>)>| {
                    let hid2 = hid.clone();
                    div().id(SharedString::from(hid.clone())).h(px(28.0)).px(px(12.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                        .bg(if this.hov(&hid) { t.sel } else { t.hover }).text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
                        .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                            if *h { m.hovered = Some(hid2.clone()) } else if m.hovered.as_deref() == Some(hid2.as_str()) { m.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| act(m, cx)))
                        .child(label)
                };
                let now_btn = btn(self, b1, "Send now", cx, Box::new(move |m, cx| m.call("outbox.sendNow", json!({ "id": id }), cx, |m, a, cx| { if !m.fail(&a, cx) { m.say("Sending…", cx); } })));
                let cancel_btn = btn(self, b2, "Take back", cx, Box::new(move |m, cx| m.call("outbox.cancel", json!({ "id": id }), cx, |m, a, cx| { if let Ok(q) = a { if !q.is_null() { m.compose_from_request(&q, cx); } } })));
                out.push(
                    div().min_h(px(ROW)).px(px(20.0)).py(px(10.0)).flex().flex_col().gap(px(6.0)).border_b_1().border_color(t.rule)
                        .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(summary))
                        .child(div().text_size(px(12.0)).text_color(if err.is_empty() { t.ink3 } else { t.accent }).child(status))
                        .child(div().flex().gap(px(8.0)).child(now_btn).child(cancel_btn))
                        .into_any_element(),
                );
            }
        }
        out
    }

    fn row(&mut self, ix: usize, sent_view: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let m = self.items[ix].clone();
        let id = m["id"].as_i64().unwrap_or(0);
        let unread = m["unreadCount"].as_i64().unwrap_or(0) > 0 || m["seen"] == false;
        let opened = self.open == Some(id);
        let over = self.hov(&format!("row{id}"));
        let (who, email) = if sent_view {
            let to = m["to"].as_array().and_then(|a| a.first()).cloned().unwrap_or(json!({}));
            let nm = to["name"].as_str().filter(|s| !s.is_empty()).or(to["email"].as_str()).unwrap_or("(no recipient)").to_string();
            (format!("To: {nm}"), to["email"].as_str().unwrap_or("").to_string())
        } else {
            (m["fromName"].as_str().filter(|s| !s.is_empty()).or(m["fromAddr"].as_str()).unwrap_or("(unknown)").to_string(), m["fromAddr"].as_str().unwrap_or("").to_string())
        };
        let count = m["count"].as_i64().unwrap_or(1);
        let when = match m["snoozedUntil"].as_i64() {
            Some(u) => format!("⏰ {}", fmt::short_date(u, self.tz)),
            None => fmt::short_date(m["sortDate"].as_i64().filter(|d| *d > 0).unwrap_or(m["date"].as_i64().unwrap_or(0)), self.tz),
        };
        let flagged = m["anyFlagged"] == true || m["flagged"] == true;
        let hid = format!("row{id}");
        let hid2 = hid.clone();
        // The first rows spring in, each a little slower than the one above.
        let rise = if ix < 10 {
            let key = format!("e:lrow_{}_{}_{}_{}", self.place.account, self.place.view, self.place.folder, id);
            (1.0 - self.springs.enter(&key, 150.0 + ix as f64 * 24.0, 0.75) as f32) * 22.0
        } else {
            0.0
        };
        div()
            .id(("row", ix))
            .relative()
            .top(px(rise))
            .h(px(ROW))
            .px(px(6.0))
            .py(px(2.0))
            .child(
                div().id(("rowin", ix)).size_full().relative().rounded(px(t.r_sm)).bg({
                    let tint = self.springs.get(&format!("lr_{id}"), if over { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
                    let sel = self.springs.get(&format!("ls_{id}"), if opened { 1.0 } else { 0.0 }, 170.0, 0.4) as f32;
                    if sel * t.sel.a >= tint * t.hover.a { with_alpha(t.sel, t.sel.a * sel.clamp(0.0, 1.0)) } else { with_alpha(t.hover, t.hover.a * tint) }
                }).cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                        if *h { m.hovered = Some(hid2.clone()) } else if m.hovered.as_deref() == Some(hid2.as_str()) { m.hovered = None }
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |m, _e: &MouseDownEvent, _w, cx| m.open_conv(id, cx)))
                    .children(unread.then(|| div().absolute().left(px(3.0)).top(px(35.0)).size(px(4.0)).rounded_full().bg(t.accent)))
                    .child(div().absolute().left(px(12.0)).top(px(12.0)).child(self.avatar(&who.replace("To: ", ""), &email, 34.0)))
                    .child(
                        div().absolute().left(px(58.0)).right(px(12.0)).top(px(9.0)).bottom(px(6.0)).flex().flex_col().gap(px(2.0))
                            .child(
                                div().flex().items_baseline().gap(px(8.0))
                                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(if unread { FontWeight::BOLD } else { FontWeight::MEDIUM }).text_color(t.ink).child(format!("{who}{}", if count > 1 { format!("  {count}") } else { String::new() })))
                                    .child(div().flex_none().text_size(px(11.5)).font_weight(if unread { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).text_color(if unread { t.accent } else { t.ink3 }).child(when)),
                            )
                            .child(
                                div().flex().items_center().gap(px(6.0))
                                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).font_weight(if unread { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).text_color(t.ink).child(m["subject"].as_str().filter(|s| !s.is_empty()).unwrap_or("(no subject)").to_string()))
                                    .children(m["attachments"].as_bool().unwrap_or(false).then(|| icons::icon("file", 14.0, t.ink3, t.accent, false, false)))
                                    .children(flagged.then(|| icons::icon("star", 14.0, t.accent, t.accent, true, false))),
                            )
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink3).child(m["snippet"].as_str().unwrap_or("").to_string())),
                    ),
            )
    }

    // ── the reader ───────────────────────────────────────────────────────
    fn body_text(&self, b: &Value) -> String {
        let text = b["text"].as_str().unwrap_or("").trim().to_string();
        let html = b["html"].as_str().unwrap_or("");
        if !html.trim().is_empty() {
            if let Ok(s) = html2text::config::plain_no_decorate().string_from_read(html.as_bytes(), 90) {
                // The converter marks headings with # and links with [ ]: not wanted here.
                let s: String = s.lines().map(|l| l.trim_start_matches('#').trim_start().replace(['[', ']'], "")).collect::<Vec<_>>().join("\n");
                let s = s.trim().to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
        text
    }

    fn card(&mut self, msg: &Value, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let id = msg["id"].as_i64().unwrap_or(0);
        let open = self.expanded.contains(&id);
        let name = msg["fromName"].as_str().unwrap_or("").to_string();
        let email = msg["fromAddr"].as_str().unwrap_or("").to_string();
        let when = fmt::long_date(msg["date"].as_i64().unwrap_or(0), self.tz);
        let to: Vec<String> = msg["to"].as_array().map(|a| a.iter().map(|x| x["name"].as_str().filter(|s| !s.is_empty()).or(x["email"].as_str()).unwrap_or("").to_string()).collect()).unwrap_or_default();
        let body = self.bodies.get(&id).cloned();
        let reader_ok = (if self.single { self.win_w - if self.compact { RAIL_COMPACT } else { RAIL } } else { self.win_w - if self.compact { RAIL_COMPACT } else { RAIL } - LIST }) >= 520.0;
        let hid = format!("card{id}");
        let hid2 = hid.clone();
        let mut card = div().id(SharedString::from(hid)).w_full().rounded(px(t.r_sm + 4.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(if reader_ok { 16.0 } else { 12.0 })).flex().flex_col().gap(px(12.0));
        let head = div().flex().items_center().gap(px(12.0)).cursor(CursorStyle::PointingHand)
            .on_mouse_down(MouseButton::Left, cx.listener(move |m, _e: &MouseDownEvent, _w, cx| {
                if m.expanded.contains(&id) { m.expanded.remove(&id); } else { m.expanded.insert(id); }
                cx.notify();
            }))
            .child(self.avatar(&name, &email, 36.0))
            .child(
                div().flex_1().min_w_0().flex().flex_col()
                    .child(div().flex().items_baseline().gap(px(8.0))
                        .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(if name.is_empty() { email.clone() } else { name.clone() }))
                        .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink3).child(if name.is_empty() { String::new() } else { format!("<{email}>") })))
                    .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink3).child(if open { format!("to {}", to.join(", ")) } else { msg["snippet"].as_str().unwrap_or("").to_string() })),
            )
            .children((reader_ok).then(|| div().flex_none().text_size(px(12.0)).text_color(t.ink3).child(when.clone())))
            .children((open && reader_ok).then(|| self.tool("c_reply", "m_reply", false, false, cx, |m, _w, cx| m.reply(false, cx))))
            .children(open.then(|| self.tool("c_more", "m_more", false, self.reader_menu == "more", cx, |m, _w, cx| { m.reader_menu = if m.reader_menu == "more" { "" } else { "more" }; m.snooze_menu = false; cx.notify(); })));
        let _ = hid2;
        card = card.child(head);
        if open {
            match &body {
                None => card = card.child(div().text_size(px(13.0)).text_color(t.ink3).child("Loading…")),
                Some(b) => {
                    let html = b["html"].as_str().unwrap_or("");
                    let key = (id, self.html_width);
                    let formatted = htmlview::worth_rendering(html);
                    if formatted && !self.html.contains_key(&key) && self.html_pending.insert(key) {
                        let allow = self.html_allow.contains(&id) || b["remoteAllowed"] == true;
                        // At once without the web pictures; with them, as they arrive.
                        let rx = self.html_helper.render(id, self.html_width, self.html_scale, html.to_string(), false);
                        let rx2 = allow.then(|| self.html_helper.render(id, self.html_width, self.html_scale, html.to_string(), true));
                        cx.spawn(async move |this, cx| {
                            let r = rx.await.ok().flatten();
                            let _ = this.update(cx, |m: &mut Mail, cx| {
                                if let Some(mut r) = r {
                                    r.partial = rx2.is_some();
                                    m.html.insert(key, r);
                                }
                                if !allow {
                                    m.html_pending.remove(&key);
                                }
                                cx.notify();
                            });
                            if let Some(rx2) = rx2 {
                                let r = rx2.await.ok().flatten();
                                let _ = this.update(cx, |m: &mut Mail, cx| {
                                    m.html_pending.remove(&key);
                                    if let Some(r) = r {
                                        m.html.insert(key, r);
                                    } else if let Some(p) = m.html.get_mut(&key) {
                                        p.partial = false;
                                    }
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    }
                    let text = self.body_text(b);
                    let drawn = self.html.get(&key).is_some();
                    let mut col = div().flex().flex_col().text_size(px(14.0)).line_height(px(21.0)).text_color(t.ink);
                    for line in text.lines() {
                        let quoted = line.trim_start().starts_with('>');
                        col = col.child(if line.trim().is_empty() {
                            div().h(px(10.0))
                        } else {
                            div().text_color(if quoted { t.ink3 } else { t.ink }).child(line.to_string())
                        });
                    }
                    if drawn && self.html.get(&key).is_some_and(|r| r.blocked > 0 && !r.partial) && !self.html_allow.contains(&id) {
                        let from = msg["fromAddr"].as_str().unwrap_or("").to_string();
                        let load = self.dbtn(&format!("img_load{id}"), "Load pictures", false, cx, move |m, cx| {
                            m.html_allow.insert(id);
                            m.html.retain(|k, _| k.0 != id);
                            cx.notify();
                        });
                        let always = self.dbtn(&format!("img_always{id}"), &format!("Always from {}", from.rsplit('@').next().unwrap_or(&from)), false, cx, {
                            let from = from.clone();
                            move |m, cx| {
                                let mut list: Vec<String> = m.settings["remoteImages"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                                let domain = from.rsplit('@').next().unwrap_or(&from).to_string();
                                if !domain.is_empty() && !list.contains(&domain) {
                                    list.push(domain);
                                }
                                m.set_setting("remoteImages", json!(list), cx);
                                m.html_allow.insert(id);
                                m.html.retain(|k, _| k.0 != id);
                                cx.notify();
                            }
                        });
                        card = card.child(
                            div().flex().items_center().gap(px(10.0)).flex_wrap()
                                .child(div().text_size(px(12.5)).text_color(t.ink3).child("Pictures from the web are hidden."))
                                .child(load).child(always),
                        );
                    }
                    card = card.child(if drawn {
                        self.html_pane(id, cx)
                    } else {
                        col.into_any_element()
                    });
                    if b["invite"].is_object() {
                        card = card.child(self.invite_card(id, b, cx));
                    }
                    if let Some(atts) = b["attachments"].as_array() {
                        if !atts.is_empty() {
                            let mut row = div().flex().flex_wrap().gap(px(8.0));
                            for a in atts {
                                let index = a["index"].as_i64().unwrap_or(0);
                                let nm = a["name"].as_str().unwrap_or("attachment").to_string();
                                let sz = fmt::size(a["size"].as_i64().unwrap_or(0));
                                let aid = format!("att{id}_{index}");
                                let over = self.hov(&aid);
                                let aid2 = aid.clone();
                                row = row.child(
                                    div().id(SharedString::from(aid)).h(px(36.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(if over { t.sel } else { t.sel }).border_1().border_color(if over { t.accent } else { t.edge })
                                        .flex().items_center().gap(px(8.0)).cursor(CursorStyle::PointingHand)
                                        .on_hover(cx.listener(move |m, h: &bool, _w, cx| {
                                            if *h { m.hovered = Some(aid2.clone()) } else if m.hovered.as_deref() == Some(aid2.as_str()) { m.hovered = None }
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| {
                                            m.call("part.save", json!({ "id": id, "index": index }), cx, |m, a, cx| match a {
                                                Ok(v) => {
                                                    let path = v.as_str().map(str::to_string).or_else(|| v["path"].as_str().map(str::to_string));
                                                    if let Some(p) = path {
                                                        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
                                                    }
                                                }
                                                Err(e) => m.say(&e, cx),
                                            });
                                        }))
                                        .child(icons::icon("file", 16.0, t.ink2, t.accent, false, false))
                                        .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(nm))
                                        .child(div().text_size(px(11.5)).text_color(t.ink3).child(sz)),
                                );
                            }
                            card = card.child(row);
                        }
                    }
                }
            }
        }
        card
    }

    /// A formatted message: its picture, with the text on it selectable and its links live.
    fn html_pane(&mut self, id: i64, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let key = (id, self.html_width);
        let Some(r) = self.html.get(&key) else { return div().into_any_element() };
        let (w, h, strips) = (r.w, r.h, r.strips.clone());
        let rects = match self.html_sel {
            Some((m, a, b)) if m == id && a != b => r.rects(a, b),
            _ => vec![],
        };
        let bounds = self.html_bounds.entry(id).or_default().clone();
        let local = move |bounds: &std::cell::Cell<gpui::Bounds<gpui::Pixels>>, p: gpui::Point<gpui::Pixels>| {
            let o = bounds.get().origin;
            (f32::from(p.x - o.x), f32::from(p.y - o.y))
        };
        let (b1, b2, b3) = (bounds.clone(), bounds.clone(), bounds.clone());
        let mut pane = div().id(SharedString::from(format!("html{id}"))).relative().w(px(w)).h(px(h)).flex_none().rounded(px(t.r_sm)).overflow_hidden().bg(rgb(0xffffff))
            .cursor(if self.html_over_link { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .on_mouse_down(MouseButton::Left, cx.listener(move |m, e: &MouseDownEvent, w, cx| {
                w.focus(&m.focus);
                let (x, y) = local(&b1, e.position);
                let Some(r) = m.html.get(&(id, m.html_width)) else { return };
                let Some(p) = r.pos_at(x, y) else { return };
                m.html_down = Some((x, y));
                match e.click_count {
                    1 => {
                        m.html_sel = Some((id, p, p));
                        m.html_drag = true;
                    }
                    2 => {
                        let (a, b) = r.word_at(p);
                        m.html_sel = Some((id, a, b));
                    }
                    _ => {
                        let (a, b) = r.block_at(p);
                        m.html_sel = Some((id, a, b));
                    }
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(move |m, e: &MouseMoveEvent, _w, cx| {
                let (x, y) = local(&b2, e.position);
                let Some(r) = m.html.get(&(id, m.html_width)) else { return };
                if m.html_drag {
                    if let (Some(p), Some((sid, a, _))) = (r.pos_at(x, y), m.html_sel) {
                        if sid == id {
                            m.html_sel = Some((id, a, p));
                            cx.notify();
                        }
                    }
                    return;
                }
                let over = r.link_at(x, y).is_some();
                if over != m.html_over_link {
                    m.html_over_link = over;
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |m, e: &MouseUpEvent, _w, cx| {
                m.html_drag = false;
                let (x, y) = local(&b3, e.position);
                // A click that did not drag follows a link.
                let moved = m.html_down.map(|(dx, dy)| (dx - x).abs() > 3.0 || (dy - y).abs() > 3.0).unwrap_or(true);
                if !moved {
                    if let Some(href) = m.html.get(&(id, m.html_width)).and_then(|r| r.link_at(x, y)).map(str::to_string) {
                        if href.starts_with("http://") || href.starts_with("https://") || href.starts_with("mailto:") {
                            let _ = std::process::Command::new("xdg-open").arg(href).spawn();
                        }
                    }
                    if let Some((sid, a, b)) = m.html_sel {
                        if sid == id && a == b {
                            m.html_sel = None;
                        }
                    }
                }
                cx.notify();
            }));
        for (img_data, sh) in strips {
            pane = pane.child(gpui::img(img_data).w(px(w)).h(px(sh)).flex_none());
        }
        for (x, y, rw, rh) in rects {
            pane = pane.child(div().absolute().left(px(x)).top(px(y)).w(px(rw)).h(px(rh)).bg(gpui::rgba(0x1a73e84d)));
        }
        pane.child(gpui::canvas(move |b, _w, _cx| bounds.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full()).into_any_element()
    }

    fn invite_card(&mut self, id: i64, b: &Value, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let ev = &b["invite"];
        let cancelled = ev["method"] == "CANCEL" || ev["status"] == "CANCELLED";
        let me = self.accounts.iter().find(|a| a["id"] == b["summary"]["account"]).and_then(|a| a["email"].as_str()).unwrap_or("").to_lowercase();
        let mine = self.invite_answers.get(&id).cloned().or_else(|| b["inviteResponse"].as_str().map(str::to_string)).or_else(|| {
            ev["attendees"].as_array().and_then(|a| a.iter().find(|x| x["email"].as_str().unwrap_or("").to_lowercase() == me)).and_then(|x| x["status"].as_str()).filter(|s| *s != "NEEDS-ACTION").map(str::to_string)
        }).unwrap_or_default();
        let start = ev["start"].as_i64().unwrap_or(0);
        let when = fmt::event_when(start, ev["end"].as_i64().unwrap_or(start), ev["allDay"] == true, self.tz);
        let (mon, day) = {
            let d = (start + self.tz).div_euclid(86400);
            let (_, m, dd) = fmt::civil(d);
            (["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"][m as usize - 1], dd)
        };
        let status = match mine.as_str() { "ACCEPTED" | "accept" => "You're going.", "TENTATIVE" | "tentative" => "You might go.", "DECLINED" | "decline" => "You declined.", _ => "Going?" };
        let mut btns = div().flex().items_center().gap(px(8.0)).child(div().text_size(px(12.5)).text_color(t.ink2).mr(px(6.0)).child(status));
        if !cancelled {
            for (key, label, resp, active) in [("iv_yes", "Yes", "accept", matches!(mine.as_str(), "ACCEPTED" | "accept")), ("iv_maybe", "Maybe", "tentative", matches!(mine.as_str(), "TENTATIVE" | "tentative")), ("iv_no", "No", "decline", matches!(mine.as_str(), "DECLINED" | "decline"))] {
                btns = btns.child(self.dbtn(&format!("{key}{id}"), label, active, cx, move |m, cx| {
                    m.call("invite.respond", json!({ "id": id, "response": resp }), cx, move |m, a, cx| {
                        if m.fail(&a, cx) {
                            return;
                        }
                        m.invite_answers.insert(id, resp.to_string());
                        m.say(if resp == "decline" { "Declined: the organiser has been told" } else { "Answer sent: it's in your calendar" }, cx);
                    });
                }));
            }
        }
        let organiser = ev["organizer"]["name"].as_str().filter(|s| !s.is_empty()).or(ev["organizer"]["email"].as_str()).map(|o| format!("From {o} · {} invited", ev["attendees"].as_array().map(|a| a.len()).unwrap_or(0)));
        div().p(px(14.0)).rounded(px(t.r_sm)).bg(t.sel).border_1().border_color(t.rule).flex().gap(px(14.0))
            .child(
                div().w(px(52.0)).h(px(58.0)).flex_none().rounded(px(t.r_sm)).bg(t.accent).flex().flex_col().items_center().justify_center()
                    .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent).child(mon))
                    .child(div().text_size(px(20.0)).font_weight(FontWeight::BOLD).text_color(t.on_accent).child(day.to_string())),
            )
            .child(
                div().flex_1().min_w_0().flex().flex_col().gap(px(4.0))
                    .child(div().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(format!("{}{}", if cancelled { "Cancelled: " } else { "" }, ev["summary"].as_str().filter(|s| !s.is_empty()).unwrap_or("Invitation"))))
                    .child(div().text_size(px(12.0)).text_color(t.ink2).child(when))
                    .children(ev["location"].as_str().filter(|s| !s.is_empty()).map(|l| div().text_size(px(12.0)).text_color(t.ink2).child(l.to_string())))
                    .children(organiser.map(|o| div().text_size(px(11.5)).text_color(t.ink3).child(o)))
                    .child(div().mt(px(6.0)).child(btns)),
            )
            .into_any_element()
    }

    fn reader(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let Some(id) = self.open else {
            return div().flex_1().h_full().flex().flex_col().items_center().justify_center().gap(px(12.0))
                .child(div().size(px(76.0)).rounded_full().bg(t.hover).flex().items_center().justify_center().child(icons::icon("mail", 34.0, t.ink2, t.accent, false, false)))
                .child(div().text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Nothing open"))
                .child(div().text_size(px(13.0)).text_color(t.ink3).child("Pick a conversation to read it"))
                .into_any_element();
        };
        let subject = self.thread.last().and_then(|m| m["subject"].as_str()).filter(|s| !s.is_empty()).unwrap_or("(no subject)").to_string();
        let item = self.items.iter().find(|i| i["id"].as_i64() == Some(id)).cloned().unwrap_or(json!({}));
        let starred = item["anyFlagged"] == true || item["flagged"] == true;
        let unread = item["unreadCount"].as_i64().unwrap_or(0) > 0;
        let rail_w = if self.compact { RAIL_COMPACT } else { RAIL };
        let tight = (if self.single { self.win_w - rail_w } else { self.win_w - rail_w - LIST }) < 600.0;
        let toolbar = div().flex_1().min_w_0().flex().items_center().gap(px(2.0))
            .children(self.single.then(|| self.tool("a_back", "chevronLeft", false, false, cx, |m, _w, cx| { m.open = None; m.thread.clear(); m.snooze_menu = false; cx.notify(); })))
            .children(self.single.then(|| div().w(px(8.0))))
            .child(self.tool("a_archive", "m_archive", false, false, cx, |m, _w, cx| m.act("archive", json!({}), Some("Archived"), cx)))
            .child(self.tool("a_trash", "m_trash", true, false, cx, |m, _w, cx| m.act("trash", json!({}), Some("Moved to the bin"), cx)))
            .child(self.tool("a_spam", "m_alert", false, false, cx, |m, _w, cx| m.act("spam", json!({}), Some("Marked as junk"), cx)))
            .child(div().w(px(14.0)))
            .children((!tight).then(|| self.tool("a_unread", "mail", false, unread, cx, move |m, _w, cx| m.act("flag", json!({ "flag": "seen", "value": unread }), None, cx))))
            .child(self.tool("a_star", "m_flag", false, starred, cx, move |m, _w, cx| m.act("flag", json!({ "flag": "flagged", "value": !starred }), None, cx)))
            .child(self.tool("a_snooze", "m_clock", false, self.snooze_menu, cx, |m, _w, cx| { m.snooze_menu = !m.snooze_menu; m.reader_menu = ""; cx.notify(); }))
            .child(self.tool("a_move", "m_folder", false, self.reader_menu == "move", cx, |m, _w, cx| { m.reader_menu = if m.reader_menu == "move" { "" } else { "move" }; m.snooze_menu = false; cx.notify(); }));
        // Narrow: reply all and forward move into the "…" on the message.
        let replies = div().flex().flex_none().items_center().gap(px(2.0))
            .child(self.tool("p_reply", "m_reply", false, false, cx, |m, _w, cx| m.reply(false, cx)))
            .children((!tight).then(|| self.tool("p_replyall", "m_replyAll", false, false, cx, |m, _w, cx| m.reply(true, cx))))
            .children((!tight).then(|| self.tool("p_forward", "m_forward", false, false, cx, |m, _w, cx| m.forward(cx))));
        let msgs: Vec<Value> = self.thread.clone();
        let enter = self.enter(&format!("read_{id}"));
        let mut cards = div().flex().flex_col().gap(px(10.0)).px(px(24.0)).pb(px(30.0)).relative().top(px((1.0 - enter) * 26.0)).opacity(Mail::quick(enter))
            .child(div().pt(px(16.0)).pb(px(4.0)).text_size(px(20.0)).line_height(px(26.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(subject.clone()));
        for m in &msgs {
            cards = cards.child(self.card(m, cx));
        }
        let snoozed = item["snoozedUntil"].as_i64().is_some();
        let snooze_el = if self.snooze_menu {
            let menu = self.later_menu("sn_", cx, |m, at, cx| {
                m.snooze_menu = false;
                let when = format!("{}, {}", fmt::short_date(at, m.tz), fmt::clock(at, m.tz));
                m.act("snooze", json!({ "until": at }), Some(&format!("Snoozed until {when}")), cx);
            });
            let mut wrap = div().absolute().top(px(60.0)).right(px(24.0)).flex().flex_col().gap(px(6.0)).child(menu);
            if snoozed {
                wrap = wrap.child(self.dbtn("sn_un", "Bring it back now", false, cx, |m, cx| { m.snooze_menu = false; m.act("unsnooze", json!({ "thread": false }), Some("Back in your inbox"), cx); }));
            }
            Some(wrap.into_any_element())
        } else {
            None
        };
        let menu_el = match self.reader_menu {
            "move" => {
                let acct = item["account"].as_str().unwrap_or("").to_string();
                let rows: Vec<(String, std::rc::Rc<dyn Fn(&mut Mail, &mut Context<Mail>)>)> = self.folders.iter()
                    .filter(|f| f["account"].as_str() == Some(acct.as_str()) && f["selectable"] != false)
                    .map(|f| {
                        let path = f["path"].as_str().unwrap_or("").to_string();
                        let name = f["name"].as_str().unwrap_or(&path).to_string();
                        let label = name.clone();
                        (label, std::rc::Rc::new(move |m: &mut Mail, cx: &mut Context<Mail>| {
                            m.reader_menu = "";
                            m.act("move", json!({ "to": path }), Some(&format!("Moved to {name}")), cx);
                        }) as std::rc::Rc<dyn Fn(&mut Mail, &mut Context<Mail>)>)
                    })
                    .collect();
                let menu = self.popup("mv_", rows, cx);
                Some(div().absolute().top(px(54.0)).left(px(150.0)).child(menu).into_any_element())
            }
            "more" => {
                let rows: Vec<(String, std::rc::Rc<dyn Fn(&mut Mail, &mut Context<Mail>)>)> = vec![
                    ("Reply all".into(), std::rc::Rc::new(|m: &mut Mail, cx: &mut Context<Mail>| { m.reader_menu = ""; m.reply(true, cx) })),
                    ("Forward".into(), std::rc::Rc::new(|m: &mut Mail, cx: &mut Context<Mail>| { m.reader_menu = ""; m.forward(cx) })),
                    ("Mark as unread".into(), std::rc::Rc::new(|m: &mut Mail, cx: &mut Context<Mail>| { m.reader_menu = ""; m.act("flag", json!({ "flag": "seen", "value": false }), None, cx) })),
                ];
                let menu = self.popup("mo_", rows, cx);
                Some(div().absolute().top(px(128.0)).right(px(34.0)).child(menu).into_any_element())
            }
            _ => None,
        };
        div().flex_1().min_w_0().h_full().flex().flex_col().relative()
            .child(div().h(px(56.0)).flex_none().px(px(12.0)).flex().items_center().gap(px(8.0)).border_b_1().border_color(t.rule).child(toolbar).child(replies))
            .child(div().id("reader").flex_1().overflow_y_scroll().track_scroll(&self.reader_scroll).child(cards))
            .children(snooze_el)
            .children(menu_el)
            .into_any_element()
    }
}

impl Render for Mail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let moving = self.springs.step();
        let t = self.theme;
        window.set_window_title("Mail");
        let vp = window.viewport_size();
        let (ww, wh) = (f32::from(vp.width), f32::from(vp.height));
        self.win_w = ww;
        let show_rail = true;
        self.compact = ww < 680.0;
        let rail_w = if self.compact { RAIL_COMPACT } else { RAIL };
        self.single = ww - rail_w - LIST < 440.0;
        {
            let rw = if ww < 680.0 { RAIL_COMPACT } else { RAIL };
            let reader_w = if self.single { ww - rw } else { ww - rw - LIST };
            let w = (((reader_w - 48.0 - 34.0).max(240.0) / 8.0).floor() * 8.0) as u32;
            self.html_scale = window.scale_factor();
            if w != self.html_width {
                self.html_width = w;
                if self.html.len() > 24 {
                    self.html.clear();
                }
            }
        }

        let tools = div().flex().items_center().gap(px(2.0))
            .child(self.tool("t_sync", "refresh", false, false, cx, |m, _w, cx| {
                m.call("sync", json!({}), cx, |m, a, cx| {
                    if !m.fail(&a, cx) {
                        m.say("Checking for mail", cx);
                    }
                });
            }))
            .child(div().w(px(6.0)))
            .child(self.tool("t_min", "minus", false, false, cx, |_m, w, _c| w.minimize_window()))
            .child(self.tool("t_max", "square", false, false, cx, |_m, w, _c| w.zoom_window()))
            .child(self.tool("t_close", "x", true, false, cx, |_m, _w, c| c.quit()));
        let focused = self.search.read(cx).focus_handle.is_focused(window);
        let bar = div()
            .id("bar")
            .h(px(BAR))
            .flex_none()
            .flex()
            .items_center()
            .px(px(14.0))
            .pr(px(10.0))
            .gap(px(12.0))
            .border_b_1()
            .border_color(t.rule)
            .on_mouse_down(MouseButton::Left, cx.listener(|_m, e: &MouseDownEvent, w, _cx| {
                if e.click_count == 2 {
                    w.zoom_window();
                } else {
                    w.start_window_move();
                }
            }))
            .child(div().w(px(3.0)).h(px(16.0)).flex_none().rounded(px(2.0)).bg(if window.is_window_active() { t.accent } else { t.ink3 }))
            .child(icons::icon("mail", 20.0, t.ink2, t.accent, false, false))
            .children((ww >= 760.0).then(|| div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Mail")))
            .child(div().flex_1())
            .child(
                div().w(px((ww * 0.32).clamp(110.0, 340.0))).flex_shrink().min_w_0().h(px(32.0)).px(px(12.0)).rounded_full().bg(t.hover).border_1().border_color(if focused { t.accent } else { gpui::rgba(0) }).flex().items_center().gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, cx.listener(|_m, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .child(icons::icon("search", 16.0, t.ink3, t.ink3, true, false))
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .child(div().flex_1())
            .child(tools);

        let toast_y = self.springs.get("toast_y", if self.toast.is_some() { (wh - 34.0 - 24.0) as f64 } else { (wh + 10.0) as f64 }, 400.0, if self.toast.is_some() { 0.8 } else { 0.0 }) as f32;
        let toast = div().absolute().left_0().w(px(ww)).top(px(toast_y)).flex().justify_center().child(
            div().h(px(34.0)).px(px(14.0)).rounded(px(17.0)).bg(t.dialog).border_1().border_color(t.edge).flex().items_center()
                .gap(px(14.0)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(self.toast_last.clone())
                .children(self.toast.is_some().then(|| self.toast_action.clone()).flatten().map(|a| {
                    div().id("toast_act").text_color(t.accent).cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(move |m, _e: &ClickEvent, _w, cx| {
                            let (ToastAction::Undo(id) | ToastAction::Cancel(id)) = a.clone();
                            m.toast = None;
                            m.call("outbox.cancel", json!({ "id": id }), cx, |m, a, cx| {
                                if let Ok(q) = a {
                                    if !q.is_null() {
                                        m.compose_from_request(&q, cx);
                                    }
                                }
                            });
                            cx.notify();
                        }))
                        .child(if matches!(self.toast_action, Some(ToastAction::Cancel(_))) { "Cancel" } else { "Undo" })
                })),
        );
        if moving {
            window.request_animation_frame();
        }
        let connected = self.client.is_some();
        let rail = self.rail(cx);
        let list = self.list(cx);
        let reader = if self.compose.is_some() { self.compose_view(window, cx) } else { self.reader(cx).into_any_element() };
        if let (Some(Focus::SetupEmail), Some(st)) = (self.focus_request, &self.setup) {
            self.focus_request = None;
            window.focus(&st.email.read(cx).focus_handle.clone());
        }
        if let (Some(f), Some(c)) = (self.focus_request.take(), &self.compose) {
            let h = match f {
                Focus::To => c.to.read(cx).focus_handle.clone(),
                Focus::Cc => c.cc.read(cx).focus_handle.clone(),
                Focus::Bcc => c.bcc.read(cx).focus_handle.clone(),
                Focus::Subject => c.subject.read(cx).focus_handle.clone(),
                Focus::Body | Focus::SetupEmail => c.body.read(cx).focus_handle.clone(),
            };
            window.focus(&h);
        }
        let root = div()
            .key_context("Mail")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|m, e: &KeyDownEvent, w, cx| m.key(e, w, cx)))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(t.sheet)
            .text_color(t.ink)
            .font_family("Inter")
            .flex()
            .flex_col()
            .child(bar)
            .child(if connected && self.place.view == "settings" {
                let pane = self.settings_view(cx);
                div().flex_1().min_h_0().flex().children(show_rail.then_some(rail)).child(pane).into_any_element()
            } else if connected {
                // Narrow: a reader or the list, not both; the rail on request.
                let reading = self.open.is_some() || self.compose.is_some();
                let mut row = div().flex_1().min_h_0().flex().children(show_rail.then_some(rail));
                if !self.single {
                    row = row.child(list).child(reader);
                } else if reading {
                    let v = self.enter(&format!("slide_{}", self.open.unwrap_or(0)));
                    row = row.child(div().flex_1().min_w_0().h_full().flex().relative().left(px((1.0 - v) * 110.0)).opacity(Mail::quick(v)).child(reader));
                } else {
                    row = row.child(list);
                }
                row.into_any_element()
            } else {
                div().flex_1().flex().items_center().justify_center().text_size(px(14.0)).text_color(t.ink3).child("Starting the mail service…").into_any_element()
            })
            .child(toast)
            .children(self.acct_menu.then(|| self.acct_menu_view(cx)))
            .children(self.setup.is_some().then(|| self.setup_view(window, cx)))
            .children(self.tpl.is_some().then(|| self.tpl_view(window, cx)))
            .children(self.person.is_some().then(|| self.person_view(window, cx)))
            .children(self.oauth_app.is_some().then(|| self.client_view(window, cx)));
        if self.springs.any_moving() {
            window.request_animation_frame();
        }
        root
    }
}

fn main() {
    // A window is already open: give it what we were asked and go.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if launch::forward(&args) {
        return;
    }
    let (launch_tx, launch_rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
    launch::listen(launch_tx);
    let launch_rx = std::cell::RefCell::new(Some(launch_rx));
    Application::new().with_assets(icons::Assets).run(move |cx: &mut App| {
        input::bind_keys(cx);
        hyprshell_gpui_kit::textarea::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1240.0), px(780.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_min_size: Some(size(px(300.0), px(360.0))),
                window_decorations: Some(WindowDecorations::Client),
                window_background: gpui::WindowBackgroundAppearance::Transparent,
                app_id: Some("hyprshell-mail".into()),
                ..Default::default()
            },
            |window, cx| {
                let rx = launch_rx.borrow_mut().take();
                let first = args.clone();
                let m = cx.new(|cx| {
                    let mut m = Mail::new(window, cx);
                    m.start(cx);
                    if first.iter().any(|a| a == "--compose" || a.starts_with("--account=") || a.to_ascii_lowercase().starts_with("mailto:")) {
                        m.pending_launch = Some(first.clone());
                    }
                    // Later launches arrive here.
                    if let Some(rx) = rx {
                        cx.spawn(async move |this, cx| {
                            use futures::StreamExt;
                            let mut rx = rx;
                            while let Some(a) = rx.next().await {
                                if this.update(cx, |m: &mut Mail, cx| m.apply_launch(a, cx)).is_err() {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    m
                });
                window.focus(&m.read(cx).focus);
                m
            },
        )
        .unwrap();
        cx.activate(true);
    });
}
