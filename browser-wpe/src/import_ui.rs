//! Settings → General → Import: another browser's profile picked, what it has counted, the parts
//! wanted switched on, then brought in. Also passwords from a CSV file (bookmarks files are on the
//! bookmarks page). All of it is read on this computer; nothing goes anywhere.

use crate::engine::Cmd;
use crate::import::{self, Counts, Parts, Source};
use crate::{now_secs, save_history, Browser};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, Entity, FontWeight, SharedString};
use hyprshell_gpui_kit::{input::TextInput, theme};
use std::collections::HashMap;
use std::path::PathBuf;

pub struct ImportState {
    /// None while they are being looked for.
    pub sources: Option<Vec<Source>>,
    pub pick: usize,
    pub counts: HashMap<PathBuf, Counts>,
    pub parts: Parts,
    pub busy: bool,
    /// What the last import did.
    pub result: Option<String>,
    /// The Firefox profile picked keeps its passwords behind a primary password.
    pub needs_primary: bool,
    pub primary: Entity<TextInput>,
    /// The words waiting for the cookies' count.
    pub cookies_pending: Option<Vec<String>>,
}

/// What the import thread brings back.
struct Done {
    data: import::Data,
    pw_added: usize,
    pw_failed: usize,
}

impl Browser {
    pub fn send_forms(&self) {
        let list = if self.prefs.forms { crate::forms::with(|l| crate::forms::for_engine(l)) } else { vec![] };
        self.engine.send(Cmd::Forms(list));
    }

    fn imp_scan(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<(Vec<Source>, HashMap<PathBuf, Counts>)>();
        std::thread::spawn(move || {
            let found = import::find();
            let counts = found.iter().map(|s| (s.dir.clone(), import::count(s))).collect();
            let _ = tx.send((found, counts));
        });
        cx.spawn(async move |this, cx| {
            if let Ok((found, counts)) = rx.await {
                let _ = this.update(cx, |b, cx| {
                    if let Some(st) = b.imp.as_mut() {
                        // The one with the most in it first.
                        let pick = found.iter().enumerate().max_by_key(|(_, s)| counts.get(&s.dir).map(|c: &Counts| c.bookmarks + c.history + c.passwords).unwrap_or(0)).map(|(i, _)| i).unwrap_or(0);
                        st.sources = Some(found);
                        st.counts = counts;
                        st.pick = pick;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// A switch for one part (not one of the settings: kept only while the page is open).
    fn imp_toggle(&mut self, id: &str, on: bool, cx: &mut Context<Self>, flip: impl Fn(&mut Parts) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let id: SharedString = format!("imp_{id}").into();
        let kx = self.springs.get(&id, if on { 1.0 } else { 0.0 }, 240.0, 0.6) as f32;
        div().id(id).w(px(42.0)).h(px(24.0)).rounded_full().flex_none().relative().cursor(CursorStyle::PointingHand)
            .bg(theme::mix(t.sel, t.accent, kx))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                if let Some(st) = b.imp.as_mut() {
                    flip(&mut st.parts);
                    st.result = None;
                }
                cx.notify();
            }))
            .child(div().absolute().top(px(3.0)).left(px(3.0 + 18.0 * kx)).size(px(18.0)).rounded_full().bg(if on { t.on_accent } else { t.ink2 }))
            .into_any_element()
    }

    pub fn import_section(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        if self.imp.is_none() {
            let primary = cx.new(|cx| TextInput::new(cx, "Primary password", t.ink, t.ink3, t.accent, 13.0).secret());
            self.imp = Some(ImportState {
                sources: None,
                pick: 0,
                counts: HashMap::new(),
                parts: Parts { bookmarks: true, history: true, passwords: true, forms: true, cookies: false },
                busy: false,
                result: None,
                needs_primary: false,
                primary,
                cookies_pending: None,
            });
            self.imp_scan(cx);
        }
        let st = self.imp.as_ref().unwrap();
        let (sources, pick, parts, busy, result, needs_primary, primary) = (st.sources.clone(), st.pick, st.parts, st.busy, st.result.clone(), st.needs_primary, st.primary.clone());
        let counts = st.counts.clone();
        let mut rows = vec![];
        let from_file = {
            let csv = self.s_pill("imp_csv".into(), "Passwords (CSV)…", cx, |b, cx| b.imp_csv(cx));
            let html = self.s_pill("imp_html".into(), "Bookmarks (HTML)…", cx, |b, cx| b.bm_import(cx));
            div().flex().gap(px(6.0)).flex_wrap().child(html).child(csv).into_any_element()
        };
        match sources.as_deref() {
            None => rows.push(self.s_row("Looking for other browsers…", "", div().into_any_element())),
            Some([]) => rows.push(self.s_row("No other browsers found", "Looked for Chrome, Edge, Brave, Vivaldi, Opera, Chromium, Firefox, LibreWolf, Waterfox, Floorp and Zen, installed or as Flatpaks", div().into_any_element())),
            Some(list) => {
                let src = list[pick.min(list.len() - 1)].clone();
                let c = counts.get(&src.dir).copied().unwrap_or_default();
                // Which one.
                let mut pills = div().flex().flex_wrap().gap(px(6.0)).max_w(px(460.0)).justify_end();
                for (i, s) in list.iter().enumerate() {
                    let on = i == pick;
                    let hid: SharedString = format!("imp_src{i}").into();
                    let over = self.hov(&hid);
                    let hid2 = hid.clone();
                    pills = pills.child(
                        div().id(hid).h(px(28.0)).px(px(13.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
                            .bg(if on { t.accent } else if over { t.sel } else { t.hover }).border_1().border_color(if on { t.accent } else { t.edge })
                            .text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(if on { t.on_accent } else { t.ink })
                            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                                if let Some(st) = b.imp.as_mut() {
                                    if !st.busy {
                                        st.pick = i;
                                        st.result = None;
                                        st.needs_primary = false;
                                    }
                                }
                                cx.notify();
                            }))
                            .child(s.label()),
                    );
                }
                rows.push(self.s_row("From", "Read from its files on this computer. It can stay open; nothing in it is changed", pills.into_any_element()));
                let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
                let sw = self.imp_toggle("bm", parts.bookmarks, cx, |p| p.bookmarks = !p.bookmarks);
                rows.push(self.s_row("Bookmarks", &format!("{} · the bookmarks bar's go to Favorites, folders keep their names", plural(c.bookmarks, "bookmark", "bookmarks")), sw));
                let sw = self.imp_toggle("hist", parts.history, cx, |p| p.history = !p.history);
                rows.push(self.s_row("History", &format!("{}, the latest kept", plural(c.history, "page", "pages")), sw));
                let sw = self.imp_toggle("pw", parts.passwords, cx, |p| p.passwords = !p.passwords);
                rows.push(self.s_row("Passwords", &format!("{} · into your login keyring, behind the same lock as the ones you save here", plural(c.passwords, "saved login", "saved logins")), sw));
                let sw = self.imp_toggle("forms", parts.forms, cx, |p| p.forms = !p.forms);
                rows.push(self.s_row("Form entries and addresses", &format!("{} · suggested under fields like the ones they were typed into", plural(c.forms, "entry", "entries")), sw));
                let sw = self.imp_toggle("ck", parts.cookies, cx, |p| p.cookies = !p.cookies);
                rows.push(self.s_row("Cookies", &format!("{} · keeps you signed in to the sites you were signed in to there", plural(c.cookies, "cookie", "cookies")), sw));
                if needs_primary {
                    rows.push(self.s_row("Primary password", &format!("{} keeps its passwords behind one. It is used only to read them here", src.browser), self.s_field(&primary)));
                }
                let any = parts.bookmarks || parts.history || parts.passwords || parts.forms || parts.cookies;
                let go: gpui::AnyElement = if busy {
                    self.s_local("Importing…")
                } else if any {
                    let hid: SharedString = "imp_go".into();
                    let over = self.hov("imp_go");
                    div().id(hid).h(px(32.0)).px(px(18.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
                        .bg(if over { theme::mix(t.accent, t.ink, 0.12) } else { t.accent })
                        .text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent)
                        .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                            if *h { b.hovered = Some("imp_go".into()) } else if b.hov("imp_go") { b.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| b.imp_run(cx)))
                        .child(format!("Import from {}", src.browser))
                        .into_any_element()
                } else {
                    div().into_any_element()
                };
                let note = result.unwrap_or_else(|| "What is already here stays; nothing is added twice".into());
                rows.push(self.s_row("Bring it in", &note, go));
            }
        }
        rows.push(self.s_row("From a file", "A bookmarks file (HTML) any browser exports, or passwords exported as CSV by a browser or password manager", from_file));
        self.s_section("Import from another browser", rows)
    }

    fn imp_run(&mut self, cx: &mut Context<Self>) {
        let Some(st) = self.imp.as_mut() else { return };
        let Some(src) = st.sources.as_ref().and_then(|l| l.get(st.pick)).cloned() else { return };
        if st.busy {
            return;
        }
        st.busy = true;
        st.result = None;
        let parts = st.parts;
        let primary = st.primary.read(cx).text();
        let (tx, rx) = futures::channel::oneshot::channel::<Done>();
        std::thread::spawn(move || {
            let mut data = import::read(&src, parts, (!primary.is_empty()).then_some(primary.as_str()));
            let logins = std::mem::take(&mut data.logins);
            let (added, failed) = store_logins(&logins);
            let _ = tx.send(Done { data, pw_added: added, pw_failed: failed });
        });
        cx.spawn(async move |this, cx| {
            if let Ok(done) = rx.await {
                let _ = this.update(cx, |b, cx| b.imp_apply(done, parts, cx));
            }
        })
        .detach();
        cx.notify();
    }

    fn imp_apply(&mut self, done: Done, parts: Parts, cx: &mut Context<Self>) {
        let Done { data, pw_added, pw_failed } = done;
        let mut said: Vec<String> = vec![];
        let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
        if parts.bookmarks {
            let mut added = 0;
            for bm in &data.bookmarks {
                let folder = match bm.folder.len() {
                    0 => import::BAR.to_string(),
                    1 => bm.folder[0].clone(),
                    _ => bm.folder[1..].join(" / "),
                };
                let title = if bm.title.trim().is_empty() { crate::web::split_uri(&bm.url).0 } else { bm.title.clone() };
                if self.bookmarks.add_quiet(&bm.url, &title, &folder) {
                    added += 1;
                }
            }
            if added > 0 {
                self.bookmarks.save();
            }
            said.push(n(added, "bookmark", "bookmarks"));
        }
        if parts.history {
            let have: std::collections::HashSet<String> = self.history.iter().map(|h| h.0.clone()).collect();
            let mut added = 0;
            for h in data.history {
                if !have.contains(&h.0) {
                    self.history.push(h);
                    added += 1;
                }
            }
            self.history.sort_by_key(|h| std::cmp::Reverse(h.2));
            self.history.truncate(crate::HISTORY_KEEP);
            save_history(&self.history);
            said.push(format!("{} of history", n(added, "page", "pages")));
        }
        if parts.passwords {
            let mut s = n(pw_added, "password", "passwords");
            if !data.never.is_empty() {
                for site in &data.never {
                    self.pw_never.insert(site.clone());
                }
                crate::passwords_ui::store_never(&self.pw_never);
            }
            if data.needs_primary {
                s += if self.imp.as_ref().is_some_and(|st| st.needs_primary) { " (the primary password was wrong)" } else { " (they need its primary password: type it above, then import again)" };
            } else if data.unreadable_passwords > 0 {
                s += &format!(" ({} couldn't be read)", data.unreadable_passwords);
            }
            if pw_failed > 0 {
                // Read, but the keyring would not take them (locked, or its file unwritable).
                s += &format!(" ({pw_failed} couldn't be saved: your login keyring refused them; is it unlocked?)");
            }
            said.push(s);
        }
        if parts.forms {
            let now = now_secs();
            let added = crate::forms::with(|l| {
                let mut k = 0;
                for e in &data.forms {
                    if crate::forms::merge(l, &e.field, &e.value, e.uses, if e.last == 0 { now } else { e.last }) {
                        k += 1;
                    }
                }
                crate::forms::save(l);
                k
            });
            self.send_forms();
            said.push(n(added, "form entry", "form entries"));
        }
        let needs_primary = data.needs_primary;
        let cookies = data.cookies;
        let unreadable_cookies = data.unreadable_cookies;
        if let Some(st) = self.imp.as_mut() {
            st.needs_primary = needs_primary;
            if parts.cookies && !cookies.is_empty() {
                // The rest is said when the engine has taken them.
                st.cookies_pending = Some(said);
                self.engine.send(Cmd::AddCookies(cookies));
                cx.notify();
                return;
            }
            if parts.cookies {
                said.push(if unreadable_cookies > 0 { format!("no cookies ({unreadable_cookies} couldn't be read)") } else { "no cookies".into() });
            }
            st.busy = false;
            st.result = Some(format!("Imported {}", list_words(&said)));
        }
        cx.notify();
    }

    pub fn import_cookies_done(&mut self, ok: usize, failed: usize, cx: &mut Context<Self>) {
        let Some(st) = self.imp.as_mut() else { return };
        let Some(mut said) = st.cookies_pending.take() else { return };
        said.push(if failed > 0 { format!("{ok} cookies ({failed} not taken)") } else { format!("{ok} cookies") });
        st.busy = false;
        st.result = Some(format!("Imported {}", list_words(&said)));
        cx.notify();
    }

    /// Passwords from a CSV file picked with the shell's file picker.
    fn imp_csv(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<(usize, usize, usize)>>();
        std::thread::spawn(move || {
            let out = std::process::Command::new(crate::engine::shell_app("hyprshell-files")).arg("--pick").output().ok().filter(|o| o.status.success());
            let path = out.and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.trim().to_string())).filter(|p| !p.is_empty());
            let res = path.and_then(|p| std::fs::read_to_string(p).ok()).map(|text| {
                let logins = import::logins_from_csv(&text);
                let (added, failed) = store_logins(&logins);
                (logins.len(), added, failed)
            });
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = rx.await.ok().flatten();
            let _ = this.update(cx, |b, cx| match res {
                None => b.say("No file was chosen", cx),
                Some((0, _, _)) => b.say("No passwords found in that file (it needs url, username and password columns)", cx),
                Some((_, added, failed)) => {
                    let mut s = format!("Imported {added} password{}", if added == 1 { "" } else { "s" });
                    if failed > 0 {
                        s += &format!("; {failed} couldn't be saved to the keyring");
                    }
                    b.say(&s, cx);
                }
            });
        })
        .detach();
    }
}

/// "a, b and c".
fn list_words(parts: &[String]) -> String {
    match parts {
        [] => "nothing".into(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Into the login keyring, leaving out what is there already: (added or changed, failed).
fn store_logins(logins: &[import::Login]) -> (usize, usize) {
    if logins.is_empty() {
        return (0, 0);
    }
    let have = crate::passwords::all();
    let (mut added, mut failed) = (0, 0);
    let mut done: std::collections::HashSet<(String, String)> = Default::default();
    for l in logins {
        // The same site and user twice: the first (the latest used, as they are read) wins.
        if !done.insert((l.site.clone(), l.user.clone())) {
            continue;
        }
        if have.iter().any(|h| h.site == l.site && h.user == l.user && h.password == l.password) {
            continue;
        }
        if crate::passwords::save(&l.site, &l.user, &l.password) {
            added += 1;
        } else {
            failed += 1;
        }
    }
    (added, failed)
}
