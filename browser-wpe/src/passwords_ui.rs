//! Saved logins on screen: the prompt to save one, the prompt to fill one, the face-or-password check before
//! either is used, and the page that lists them.

use crate::engine::Cmd;
use crate::passwords::{self, Gate, Login};
use crate::{quick, Browser, BAR_H};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, Entity, FontWeight, MouseButton, MouseDownEvent, SharedString};
use hyprshell_gpui_kit::{icons, input::{InputEvent, TextInput}, theme};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// How long a check lasts before the next one is asked for.
const UNLOCKED_FOR: Duration = Duration::from_secs(300);

pub enum PwPop {
    /// Offer to keep a login the page just sent.
    Save { site: String, user: String, pass: String, update: bool },
    /// Offer to put a saved login into the page's form.
    Fill { tab: u64, site: String, logins: Vec<Login> },
}

/// What waits for the check.
#[derive(Clone)]
pub enum PwAction {
    Fill { tab: u64, user: String, pass: String },
    Manager,
}

pub struct GateUi {
    pub pending: PwAction,
    pub info: String,
    /// A face is being looked for; else the password is asked.
    pub face: bool,
    pub wrong: bool,
    /// The password is being checked.
    pub busy: bool,
    /// Your face: "looking", "found", "failed", or "" (not tried); and since when it looks.
    pub face_state: &'static str,
    pub face_t0: Instant,
    pub input: Entity<TextInput>,
}

/// The shell's own colours for its dialogs (its polkit prompt), from the theme file it writes:
/// the panel behind them, the accent's tint behind the lock and the card's rounding.
fn shell_dialog_look(t: &hyprshell_gpui_kit::theme::Theme) -> (gpui::Rgba, gpui::Rgba, f32) {
    let base = std::env::var("XDG_CONFIG_HOME").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| format!("{}/.config", crate::home_var().unwrap_or_default()));
    let css = std::fs::read_to_string(format!("{base}/hyprshell/firefox-colors.css")).unwrap_or_default();
    let val = |k: &str| css.lines().find_map(|l| l.trim().strip_prefix(&format!("--hs-{k}:")).map(|v| v.trim().trim_end_matches(';').trim().to_string()));
    let colour = |v: &str| -> Option<gpui::Rgba> {
        if let Some(h) = v.strip_prefix('#') {
            let n = u32::from_str_radix(h, 16).ok()?;
            return Some(if h.len() == 8 { gpui::rgba(n) } else { gpui::rgb(n) });
        }
        let inner = v.strip_prefix("rgba(").or_else(|| v.strip_prefix("rgb("))?.trim_end_matches(')');
        let p: Vec<f32> = inner.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (p.len() >= 3).then(|| gpui::Rgba { r: p[0] / 255.0, g: p[1] / 255.0, b: p[2] / 255.0, a: p.get(3).copied().unwrap_or(1.0) })
    };
    let panel = val("chrome").and_then(|v| colour(&v)).unwrap_or(t.dialog);
    let seam = val("seam").and_then(|v| colour(&v)).unwrap_or(crate::with_alpha(t.accent, if t.dark { 0.24 } else { 0.18 }));
    let r = val("r").and_then(|v| v.trim_end_matches("px").trim().parse().ok()).unwrap_or(14.0);
    (panel, seam, r)
}

/// The form on the page's right: a login being edited, or a new one.
pub struct PwEdit {
    pub orig: Option<(String, String)>,
    pub site: Entity<TextInput>,
    pub user: Entity<TextInput>,
    pub pass: Entity<TextInput>,
}

fn never_path() -> std::path::PathBuf {
    let home = crate::home_var().unwrap_or_default();
    std::path::Path::new(&home).join(".config/hyprshell-browser-wpe/passwords-never.json")
}

pub fn load_never() -> HashSet<String> {
    std::fs::read_to_string(never_path()).ok().and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok()).map(|v| v.into_iter().collect()).unwrap_or_default()
}

pub fn store_never(set: &HashSet<String>) {
    let p = never_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut v: Vec<&String> = set.iter().collect();
    v.sort();
    crate::writer::write(p, serde_json::to_string(&v).unwrap_or_default());
}

impl Browser {
    fn pw_unlocked(&self) -> bool {
        !self.prefs.pw_lock || self.pw_until.is_some_and(|t| t > Instant::now())
    }

    /// Run `action` once the face or password has been checked (at once when it was lately).
    pub fn pw_need(&mut self, action: PwAction, cx: &mut Context<Self>) {
        if self.pw_unlocked() {
            self.pw_run(action, cx);
            return;
        }
        let t = self.theme;
        let input = cx.new(|cx| TextInput::new(cx, "", t.ink, t.ink3, t.accent, 13.0).secret());
        cx.subscribe(&input, |b: &mut Browser, i, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                let text = i.read(cx).text();
                b.pw_try_password(text, cx);
            }
        })
        .detach();
        let face = passwords::face_available();
        let info = if face { "Your face or your password is needed to unlock your saved passwords." } else { "Your password is needed to unlock your saved passwords." };
        self.pw_gate = Some(GateUi { pending: action, info: info.into(), face, wrong: false, busy: false, face_state: if face { "looking" } else { "" }, face_t0: Instant::now(), input });
        if face {
            self.pw_start_face(cx);
        }
        // The password can be typed while the face is looked for, as in the shell's admin prompt.
        self.want_pw_focus = true;
        cx.notify();
    }

    fn pw_start_face(&mut self, cx: &mut Context<Self>) {
        let rx = passwords::ask(None);
        let (tx, mut frx) = futures::channel::mpsc::unbounded::<Gate>();
        std::thread::spawn(move || {
            while let Ok(m) = rx.recv() {
                let done = matches!(m, Gate::Done(_));
                let _ = tx.unbounded_send(m);
                if done {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(m) = frx.next().await {
                let alive = this.update(cx, |b: &mut Browser, cx| b.pw_gate_event(m, cx)).unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// One thing from the check; false when nothing is waiting for it any more.
    fn pw_gate_event(&mut self, m: Gate, cx: &mut Context<Self>) -> bool {
        let Some(g) = self.pw_gate.as_mut() else { return false };
        match m {
            // What the face check says as it goes is said by the glyph.
            Gate::Info(_) => {}
            Gate::Done(true) if g.face_state == "looking" => {
                // Found: the ring closes and the tick is drawn, then it opens.
                g.face_state = "found";
                self.pw_until = Some(Instant::now() + UNLOCKED_FOR);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(750)).await;
                    let _ = this.update(cx, |b: &mut Browser, cx| {
                        if let Some(g) = b.pw_gate.take() {
                            b.pw_run(g.pending, cx);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Gate::Done(true) => {
                self.pw_until = Some(Instant::now() + UNLOCKED_FOR);
                if let Some(g) = self.pw_gate.take() {
                    self.pw_run(g.pending, cx);
                }
            }
            Gate::Done(false) => {
                g.face = false;
                if g.face_state == "looking" {
                    g.face_state = "failed";
                }
                self.want_pw_focus = true;
            }
        }
        cx.notify();
        self.pw_gate.is_some()
    }

    fn pw_try_password(&mut self, text: String, cx: &mut Context<Self>) {
        if text.is_empty() || self.pw_gate.as_ref().is_some_and(|g| g.busy) {
            return;
        }
        if let Some(g) = self.pw_gate.as_mut() {
            g.busy = true;
            // Typed: the password answers, not the face.
            g.face_state = "";
        }
        cx.notify();
        let rx = passwords::ask(Some(text));
        cx.spawn(async move |this, cx| {
            let ok = cx
                .background_executor()
                .spawn(async move {
                    let mut ok = false;
                    while let Ok(m) = rx.recv() {
                        if let Gate::Done(v) = m {
                            ok = v;
                            break;
                        }
                    }
                    ok
                })
                .await;
            let _ = this.update(cx, |b: &mut Browser, cx| {
                if ok {
                    b.pw_until = Some(Instant::now() + UNLOCKED_FOR);
                    if let Some(g) = b.pw_gate.take() {
                        b.pw_run(g.pending, cx);
                    }
                } else if let Some(g) = b.pw_gate.as_mut() {
                    g.wrong = true;
                    g.busy = false;
                    g.input.update(cx, |i, cx| i.set_text("", cx));
                    b.want_pw_focus = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pw_run(&mut self, action: PwAction, cx: &mut Context<Self>) {
        match action {
            PwAction::Fill { tab, user, pass } => {
                self.engine.send(Cmd::PwFill { id: tab, user, pass });
                self.pw_pop = None;
            }
            PwAction::Manager => {
                self.pw_items = passwords::all();
                self.pw_reveal.clear();
                self.pw_edit = None;
                self.open_page_tab(1, cx);
                self.want_pw_focus = true;
            }
        }
        cx.notify();
    }

    /// A page has a password field.
    pub fn pw_seen(&mut self, id: u64, site: String, cx: &mut Context<Self>) {
        if !self.prefs.pw_fill || id != self.current || site.is_empty() {
            return;
        }
        let logins = passwords::for_site(&site);
        if logins.is_empty() {
            return;
        }
        if self.pw_unlocked() && logins.len() == 1 {
            let l = logins[0].clone();
            self.pw_run(PwAction::Fill { tab: id, user: l.user, pass: l.password }, cx);
        } else {
            self.pw_pop = Some(PwPop::Fill { tab: id, site, logins });
            cx.notify();
        }
    }

    /// A password was sent from a page: offer to keep it.
    pub fn pw_submitted(&mut self, id: u64, site: String, user: String, pass: String, cx: &mut Context<Self>) {
        if !self.prefs.pw_save || site.is_empty() || pass.is_empty() || self.pw_never.contains(&site) {
            return;
        }
        if self.tabs.iter().any(|t| t.id == id && t.private) {
            return;
        }
        // The same thing twice in a moment (the click and the submit) is one.
        if self.pw_last.as_ref().is_some_and(|(t, s, u, p)| t.elapsed() < Duration::from_secs(4) && *s == site && *u == user && *p == pass) {
            return;
        }
        self.pw_last = Some((Instant::now(), site.clone(), user.clone(), pass.clone()));
        let existing = passwords::for_site(&site);
        if existing.iter().any(|l| l.user == user && l.password == pass) {
            return;
        }
        let update = existing.iter().any(|l| l.user == user);
        self.pw_pop = Some(PwPop::Save { site, user, pass, update });
        cx.notify();
    }

    fn pw_pill(&mut self, id: String, label: &str, accent: bool, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let hid: SharedString = id.into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        div().id(hid).h(px(28.0)).px(px(13.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
            .bg(if accent { if over { theme::mix(t.accent, gpui::rgb(0x000000), 0.1) } else { t.accent } } else if over { t.sel } else { t.hover })
            .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if accent { t.on_accent } else { t.ink })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    // ── the prompts ─────────────────────────────────────────────────────

    pub fn pw_pop_view(&mut self, ww: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let v = self.springs.enter("e:pwpop", 210.0, 0.65) as f32;
        let Some(pop) = self.pw_pop.as_ref() else { return div().into_any_element() };
        let mut col = div().flex().flex_col().gap(px(10.0));
        match pop {
            PwPop::Save { site, user, pass, update } => {
                let (site, user, pass, update) = (site.clone(), user.clone(), pass.clone(), *update);
                let (s1, u1, p1) = (site.clone(), user.clone(), pass.clone());
                let s2 = site.clone();
                let save = self.pw_pill("pw_save".into(), if update { "Update" } else { "Save" }, true, cx, move |b, cx| {
                    if passwords::save(&s1, &u1, &p1) {
                        b.say("Saved to your keyring", cx);
                    } else {
                        b.say("Couldn't save to the keyring", cx);
                    }
                    b.pw_pop = None;
                    cx.notify();
                });
                let later = self.pw_pill("pw_later".into(), "Not now", false, cx, |b, cx| { b.pw_pop = None; cx.notify(); });
                let never = self.pw_pill("pw_never".into(), "Never for this site", false, cx, move |b, cx| {
                    b.pw_never.insert(s2.clone());
                    store_never(&b.pw_never);
                    b.pw_pop = None;
                    cx.notify();
                });
                col = col
                    .child(div().flex().items_center().gap(px(8.0)).child(icons::icon("lock", 16.0, t.ink2, t.accent, false, false)).child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(if update { "Update this password?" } else { "Save this password?" })))
                    .child(div().text_size(px(12.5)).text_color(t.ink2).child(format!("{} at {}", if user.is_empty() { "No username".to_string() } else { user }, site)))
                    .child(div().text_size(px(12.0)).text_color(t.ink3).child(format!("It goes in your keyring. Password: {}", "•".repeat(pass.chars().count().min(14)))))
                    .child(div().flex().gap(px(6.0)).flex_wrap().child(save).child(later).child(never));
            }
            PwPop::Fill { tab, site, logins } => {
                let (tab, site, logins) = (*tab, site.clone(), logins.clone());
                col = col.child(div().flex().items_center().gap(px(8.0)).child(icons::icon("lock", 16.0, t.ink2, t.accent, false, false)).child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(format!("Saved login for {site}"))));
                let locked = !self.pw_unlocked();
                col = col.child(div().text_size(px(12.0)).text_color(t.ink3).child(if locked { "Your face or password is asked first." } else { "Pick one to fill in." }));
                for (i, l) in logins.iter().enumerate() {
                    let (user, pass) = (l.user.clone(), l.password.clone());
                    let label = if l.user.is_empty() { "No username".to_string() } else { l.user.clone() };
                    let pill = self.pw_pill(format!("pw_fill{i}"), &label, i == 0, cx, move |b, cx| b.pw_need(PwAction::Fill { tab, user: user.clone(), pass: pass.clone() }, cx));
                    col = col.child(pill);
                }
                let close = self.pw_pill("pw_fill_x".into(), "Not now", false, cx, |b, cx| { b.pw_pop = None; cx.notify(); });
                col = col.child(div().flex().child(close));
            }
        }
        let left = (ww - 340.0 - 16.0).max(8.0);
        div().id("pw_scrim").absolute().size_full()
            .child(div().absolute().left(px(left)).top(px(BAR_H - 6.0 + (1.0 - v) * 10.0)).w(px(332.0)).opacity(quick(v)).rounded(px(t.r_sm + 6.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(14.0)).occlude().child(col))
            .into_any_element()
    }

    /// The check before a saved login is used: drawn as the shell's polkit prompt is (polkit.slint),
    /// so asking for the password looks the same wherever it is asked.
    pub fn pw_gate_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(g) = self.pw_gate.as_ref() else { return div().into_any_element() };
        let (info, wrong, busy, input, face_state, face_t0) = (g.info.clone(), g.wrong, g.busy, g.input.clone(), g.face_state, g.face_t0);
        // The password field stays through every state of the face, as in the shell's admin prompt.
        let face = false;
        let (panel, seam, radius) = shell_dialog_look(&t);
        let user = std::env::var("USER").unwrap_or_default();
        let v = self.springs.enter("e:pwgate", 240.0, 0.8) as f32;
        // The polkit prompt's buttons: 32 high, square-ish, semibold.
        let button = |b: &mut Browser, id: &'static str, label: String, primary: bool, active: bool, cx: &mut Context<Browser>, act: fn(&mut Browser, &mut Context<Browser>)| {
            let over = b.hov(id) && active;
            div().id(id).h(px(32.0)).px(px(14.0)).flex_none().rounded(px(t.r_sm)).flex().items_center().cursor(if active { CursorStyle::PointingHand } else { CursorStyle::Arrow })
                .opacity(if active { 1.0 } else { 0.6 })
                .bg(if primary { if over { theme::mix(t.accent, gpui::rgb(0x000000), 0.1) } else { t.accent } } else if over { t.sel } else { t.hover })
                .text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(if primary { t.on_accent } else { t.ink })
                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| if active { act(b, cx) }))
                .child(label)
                .into_any_element()
        };
        let cancel = button(self, "pwg_cancel", "Cancel".into(), false, true, cx, |b, cx| { b.pw_gate = None; cx.notify(); });
        let open = button(self, "pwg_open", if busy { "Checking…".into() } else { "Unlock".into() }, true, !busy, cx, |b, cx| {
            let text = b.pw_gate.as_ref().map(|g| g.input.read(cx).text()).unwrap_or_default();
            b.pw_try_password(text, cx);
        });
        let again = (passwords::face_available() && matches!(face_state, "" | "failed")).then(|| button(self, "pwg_face", "Use my face".into(), false, !busy, cx, |b, cx| {
            if let Some(g) = b.pw_gate.as_mut() {
                g.face = true;
                g.wrong = false;
                g.face_state = "looking";
                g.face_t0 = Instant::now();
            }
            b.pw_start_face(cx);
            cx.notify();
        }));
        let header = div().flex().items_center().gap(px(12.0))
            .child(div().size(px(36.0)).flex_none().rounded_full().bg(seam).flex().items_center().justify_center().child(icons::icon("lock", 20.0, t.ink, t.accent, false, false)))
            .child(div().flex().flex_col().gap(px(2.0))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Authentication required"))
                .children((!user.is_empty()).then(|| div().text_size(px(12.0)).text_color(t.ink3).child(format!("As {user}")))));
        // The face, as the lock screen draws it: its springs, and a frame of it.
        let close = self.springs.get("pwf_close", if face_state == "found" { 1.0 } else { 0.0 }, 460.0, 0.4);
        let tick = self.springs.get("pwf_tick", if face_state == "found" { 1.0 } else { 0.0 }, 560.0, 0.0);
        let dim = self.springs.get("pwf_dim", if face_state == "failed" { 1.0 } else { 0.0 }, 360.0, 0.0);
        let shown = self.springs.get("pwf_show", if face_state.is_empty() { 0.0 } else { 1.0 }, 420.0, 0.5) as f32;
        let face_block = (!face_state.is_empty() || shown > 0.02).then(|| {
            let (sweep, turn) = if face_state == "looking" { crate::face::motion(face_t0.elapsed().as_secs_f64()) } else { (-1.0, 0.0) };
            let state = if face_state.is_empty() { "failed" } else { face_state };
            let img = crate::face::image(128, state, t.ink, t.accent, sweep, turn, close, tick, dim);
            let words = match face_state {
                "looking" => "Looking for your face…",
                "found" => "Recognised",
                _ => "Not recognised · type your password",
            };
            div().flex().flex_col().items_center().gap(px(8.0)).pt(px(4.0)).pb(px(2.0)).opacity(shown.clamp(0.0, 1.0))
                .child(div().size(px(64.0)).children(img.map(|i| gpui::img(i).size(px(64.0)))))
                .child(div().text_size(px(12.0)).font_weight(if face_state == "looking" { FontWeight::MEDIUM } else { FontWeight::SEMIBOLD }).text_color(if face_state == "looking" { t.ink3 } else { t.accent }).child(words))
        });
        let field = (!face).then(|| {
            div().flex().flex_col().gap(px(6.0))
                .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink2).child("Password"))
                .child(div().h(px(36.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).border_2().border_color(t.accent).flex().items_center().child(input))
        });
        let note = wrong.then(|| div().text_size(px(12.0)).text_color(t.accent).child("That wasn't right. Try again."));
        let footer = div().h(px(32.0)).flex().items_center().gap(px(8.0))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(10.5)).text_color(t.ink3).child("Saved passwords · login keyring"))
            .children(again)
            .child(cancel)
            .children((!face).then_some(open));
        let message = info;
        div().id("pwg_scrim").absolute().size_full().bg(gpui::rgba(0x0000004d)).opacity(crate::quick(v)).flex().items_center().justify_center().occlude()
            .child(
                div().w(px(420.0)).pt(px(24.0)).pb(px(20.0)).px(px(22.0)).rounded(px(radius)).bg(panel).border_1().border_color(t.edge).flex().flex_col().gap(px(12.0))
                    .relative().top(px((1.0 - v) * 8.0))
                    .child(header)
                    .children(face_block)
                    .child(div().text_size(px(13.0)).text_color(t.ink2).child(message))
                    .children(field)
                    .children(note)
                    .child(footer),
            )
            .into_any_element()
    }

    // ── the page that lists them ────────────────────────────────────────

    fn pw_edit_form(&mut self, existing: Option<Login>, cx: &mut Context<Self>) {
        let t = self.theme;
        let mk = |cx: &mut Context<Self>, hint: &str, text: &str| {
            let i = cx.new(|cx| TextInput::new(cx, hint, t.ink, t.ink3, t.accent, 13.0));
            i.update(cx, |i, cx| i.set_text(text, cx));
            i
        };
        let (site, user, pass, orig) = match &existing {
            Some(l) => (l.site.clone(), l.user.clone(), l.password.clone(), Some((l.site.clone(), l.user.clone()))),
            None => (String::new(), String::new(), String::new(), None),
        };
        self.pw_edit = Some(PwEdit { orig, site: mk(cx, "Website (example.com)", &site), user: mk(cx, "Username", &user), pass: mk(cx, "Password", &pass) });
        self.want_pw_focus = existing.is_none();
        cx.notify();
    }

    fn pw_import(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
        std::thread::spawn(move || {
            let out = std::process::Command::new(crate::engine::shell_app("hyprshell-files")).arg("--pick").output().ok().filter(|o| o.status.success());
            let _ = tx.send(out.and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.trim().to_string())).filter(|p| !p.is_empty()));
        });
        cx.spawn(async move |this, cx| {
            let path = rx.await.ok().flatten();
            let _ = this.update(cx, |b, cx| match path.and_then(|p| std::fs::read_to_string(p).ok()) {
                Some(text) => {
                    let n = import_csv(&text);
                    b.pw_items = passwords::all();
                    b.say(&if n == 0 { "Nothing to import in that file".to_string() } else { format!("Imported {n} passwords") }, cx);
                }
                None => b.say("No file was chosen", cx),
            });
        })
        .detach();
    }

    fn pw_export(&mut self, cx: &mut Context<Self>) {
        let dir = std::path::PathBuf::from(self.prefs.downloads_dir());
        let _ = std::fs::create_dir_all(&dir);
        let mut path = dir.join("hyprshell-passwords.csv");
        let mut n = 1;
        while path.exists() {
            path = dir.join(format!("hyprshell-passwords ({n}).csv"));
            n += 1;
        }
        let mut out = String::from("name,url,username,password\n");
        for l in &self.pw_items {
            out.push_str(&format!("{},{},{},{}\n", csv_field(&l.site), csv_field(&format!("https://{}/", l.site)), csv_field(&l.user), csv_field(&l.password)));
        }
        match std::fs::write(&path, out) {
            Ok(_) => self.say(&format!("Saved {} (plain text: keep it safe)", path.display()), cx),
            Err(_) => self.say("Couldn't write the file", cx),
        }
    }

    pub fn passwords_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let v = self.springs.enter("e:passwords", 200.0, 0.65) as f32;
        // Asked again when the check has run out.
        if !self.pw_unlocked() {
            let unlock = self.pw_pill("pw_unlock".into(), "Unlock", true, cx, |b, cx| b.pw_need(PwAction::Manager, cx));
            return div().id("passwords_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(t.ground).opacity(quick(v)).occlude().flex().items_center().justify_center().child(
                div().flex().flex_col().items_center().gap(px(12.0))
                    .child(icons::icon("lock", 34.0, t.ink2, t.accent, false, false))
                    .child(div().text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Your passwords are locked"))
                    .child(div().text_size(px(13.0)).text_color(t.ink3).child("Your face or password is asked before they show."))
                    .child(unlock),
            ).into_any_element();
        }
        // The checkup.
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for l in &self.pw_items {
            *counts.entry(l.password.as_str()).or_default() += 1;
        }
        let reused = |l: &Login| counts.get(l.password.as_str()).copied().unwrap_or(0) > 1;
        let n_reused = self.pw_items.iter().filter(|l| reused(l)).count();
        let n_weak = self.pw_items.iter().filter(|l| is_weak(&l.password)).count();
        let q = self.pw_search.read(cx).text().trim().to_lowercase();
        let filter = self.pw_filter;
        let items: Vec<(usize, Login, bool, bool)> = self
            .pw_items
            .iter()
            .cloned()
            .enumerate()
            .filter(|(_, l)| q.is_empty() || l.site.to_lowercase().contains(&q) || l.user.to_lowercase().contains(&q))
            .map(|(i, l)| { let r = reused(&l); let w = is_weak(&l.password); (i, l, r, w) })
            .filter(|(_, _, r, w)| match filter { 1 => *r, 2 => *w, _ => true })
            .collect();
        let selected = self.pw_edit.as_ref().and_then(|e| e.orig.clone());
        let mut list = div().flex().flex_col().gap(px(2.0));
        if items.is_empty() {
            list = list.child(div().py(px(50.0)).flex().justify_center().text_size(px(13.0)).text_color(t.ink3).child(if self.pw_items.is_empty() { "No saved passwords yet. Sign in to a site and the browser will offer to keep it." } else { "Nothing matches." }));
        }
        for (idx, l, r, w) in items {
            let key = (l.site.clone(), l.user.clone());
            let on = selected.as_ref() == Some(&key);
            let hid: SharedString = format!("pwrow{idx}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let l2 = l.clone();
            let badge = |text: &'static str, bad: bool| div().flex_none().px(px(7.0)).py(px(1.0)).rounded_full().bg(if bad { theme::with_alpha(t.accent, 0.22) } else { t.hover }).text_size(px(10.5)).text_color(if bad { t.accent } else { t.ink3 }).child(text);
            list = list.child(
                div().id(hid).h(px(52.0)).px(px(14.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(12.0)).cursor(CursorStyle::PointingHand)
                    .bg(if on { t.sel } else if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.pw_edit_form(Some(l2.clone()), cx)))
                    .child(div().size(px(32.0)).flex_none().rounded(px(8.0)).bg(t.sel).flex().items_center().justify_center().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink2).child(l.site.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col()
                            .child(div().flex().items_center().gap(px(8.0)).child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(l.site.clone())).children(r.then(|| badge("Reused", true))).children(w.then(|| badge("Weak", true))))
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink3).child(if l.user.is_empty() { "No username".to_string() } else { l.user.clone() })),
                    )
                    .child(div().w(px(110.0)).text_size(px(11.5)).text_color(t.ink3).child(l.modified.split(' ').next().unwrap_or("").to_string())),
            );
        }
        // Filters.
        let chip = |this: &mut Browser, id: &str, label: String, f: u8, cx: &mut Context<Browser>| {
            let on = this.pw_filter == f;
            let hid: SharedString = id.to_string().into();
            let hid2 = hid.clone();
            let over = this.hov(&hid);
            div().id(hid).h(px(28.0)).px(px(13.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                .bg(if on { t.sel } else if over { t.hover } else { gpui::rgba(0) }).border_1().border_color(if on { t.accent } else { t.rule })
                .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if on { t.ink } else { t.ink2 })
                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.pw_filter = f; cx.notify(); }))
                .child(label)
                .into_any_element()
        };
        let total = self.pw_items.len();
        let c_all = chip(self, "pwf0", format!("All {total}"), 0, cx);
        let c_re = chip(self, "pwf1", format!("Reused {n_reused}"), 1, cx);
        let c_weak = chip(self, "pwf2", format!("Weak {n_weak}"), 2, cx);
        let add_btn = self.pw_pill("pw_add".into(), "Add…", false, cx, |b, cx| b.pw_edit_form(None, cx));
        let imp = self.pw_pill("pw_imp".into(), "Import…", false, cx, |b, cx| b.pw_import(cx));
        let exp = self.pw_pill("pw_exp".into(), "Export…", false, cx, |b, cx| b.pw_export(cx));
        let lock = self.pw_pill("pw_lock".into(), "Lock now", false, cx, |b, cx| {
            b.pw_until = None;
            b.pw_items.clear();
            b.pw_edit = None;
            cx.notify();
        });
        let search = self.pw_search.clone();
        let head = div().px(px(24.0)).pt(px(22.0)).pb(px(10.0)).flex().items_center().gap(px(8.0)).flex_wrap()
            .child(div().flex_1().min_w(px(160.0)).flex().flex_col().gap(px(2.0))
                .child(div().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Passwords"))
                .child(div().text_size(px(12.0)).text_color(t.ink3).child("Kept in your login keyring, behind your face or password")))
            .child(div().w(px(220.0)).h(px(32.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).border_1().border_color(t.edge).flex().items_center().child(search))
            .child(add_btn).child(imp).child(exp).child(lock);
        let chips = div().px(px(24.0)).pb(px(10.0)).flex().items_center().gap(px(8.0)).child(c_all).child(c_re).child(c_weak);
        let list_pane = div().id("pw_list").flex_1().min_w_0().h_full().overflow_y_scroll().px(px(18.0)).pb(px(24.0)).child(list);
        let mut cols = div().flex_1().min_h_0().flex().child(list_pane);
        // The form for the one picked, or a new one.
        if let Some(e) = self.pw_edit.as_ref() {
            let (site, user, pass, orig) = (e.site.clone(), e.user.clone(), e.pass.clone(), e.orig.clone());
            let gen = self.pw_pill("pw_gen".into(), "Make one up", false, cx, |b, cx| {
                if let Some(e) = b.pw_edit.as_ref() {
                    let g = passwords::generate(20);
                    e.pass.update(cx, |i, cx| i.set_text(&g, cx));
                }
            });
            let save = self.pw_pill("pw_edit_save".into(), "Save", true, cx, |b, cx| {
                let Some(e) = b.pw_edit.as_ref() else { return };
                let (s, u, p) = (passwords::site_of(&e.site.read(cx).text()), e.user.read(cx).text().trim().to_string(), e.pass.read(cx).text());
                let orig = e.orig.clone();
                if passwords::save(&s, &u, &p) {
                    // Renamed: the old one goes.
                    if let Some((os, ou)) = orig {
                        if os != s || ou != u {
                            passwords::remove(&os, &ou);
                        }
                    }
                    b.pw_items = passwords::all();
                    b.pw_edit = None;
                    b.say("Saved to your keyring", cx);
                } else {
                    b.say("Needs a website and a password", cx);
                }
            });
            let close = self.pw_pill("pw_edit_x".into(), "Close", false, cx, |b, cx| { b.pw_edit = None; cx.notify(); });
            let (cu, cp, os) = (user.clone(), pass.clone(), site.clone());
            let copy_u = self.pw_pill("pw_cu".into(), "Copy username", false, cx, move |b, cx| { let u = cu.read(cx).text(); cx.write_to_clipboard(gpui::ClipboardItem::new_string(u)); b.say("Username copied", cx); });
            let copy_p = self.pw_pill("pw_cp".into(), "Copy password", false, cx, move |b, cx| { let p = cp.read(cx).text(); cx.write_to_clipboard(gpui::ClipboardItem::new_string(p)); b.say("Password copied", cx); });
            let open_site = self.pw_pill("pw_os".into(), "Open site", false, cx, move |b, cx| { let s = os.read(cx).text(); if !s.trim().is_empty() { b.new_tab(Some(format!("https://{}/", s.trim())), cx); } });
            let field = |label: &str, i: Entity<TextInput>| div().flex().flex_col().gap(px(5.0)).child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(label.to_uppercase())).child(div().h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.ground).border_1().border_color(t.edge).flex().items_center().child(i));
            let mut form = div().w(px(360.0)).h_full().flex_none().border_l_1().border_color(t.rule).p(px(18.0)).flex().flex_col().gap(px(14.0))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(if orig.is_some() { "Edit login" } else { "New login" }))
                .child(field("Website", site)).child(field("Username", user)).child(field("Password", pass))
                .child(div().flex().gap(px(8.0)).flex_wrap().child(gen).child(copy_u).child(copy_p).child(open_site));
            if let Some((os, ou)) = orig.clone() {
                let del = self.pw_pill("pw_del".into(), "Delete", false, cx, move |b, cx| {
                    passwords::remove(&os, &ou);
                    b.pw_items = passwords::all();
                    b.pw_edit = None;
                    b.say("Deleted", cx);
                });
                form = form.child(div().flex().gap(px(8.0)).child(del).child(div().flex_1()).child(close).child(save));
            } else {
                form = form.child(div().flex().gap(px(8.0)).child(div().flex_1()).child(close).child(save));
            }
            cols = cols.child(form);
        }
        div().id("passwords_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(t.ground).opacity(quick(v)).occlude().flex().flex_col().child(head).child(chips).child(cols).into_any_element()
    }
}

fn is_weak(p: &str) -> bool {
    let low = p.to_lowercase();
    const COMMON: &[&str] = &["password", "123456", "12345678", "qwerty", "letmein", "welcome", "admin", "iloveyou", "abc123", "monkey", "dragon", "111111", "123123", "passw0rd", "secret"];
    p.chars().count() < 8 || COMMON.iter().any(|c| low.contains(c)) || p.chars().all(|c| c.is_ascii_digit()) && p.len() < 12 || p.chars().collect::<std::collections::HashSet<_>>().len() <= 2
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// Rows of a CSV file, fields unquoted.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let mut row = vec![];
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                if row.iter().any(|f| !f.is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            ('\r', false) => {}
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// Passwords from a file Chrome, Firefox or Safari wrote (or this browser's own): how many were new.
fn import_csv(text: &str) -> usize {
    let rows = parse_csv(text);
    let Some(head) = rows.first() else { return 0 };
    let col = |names: &[&str]| head.iter().position(|h| names.contains(&h.trim().to_lowercase().as_str()));
    let (Some(ci_url), Some(ci_pass)) = (col(&["url", "origin", "website", "login_uri", "name"]), col(&["password", "login_password"])) else { return 0 };
    let ci_user = col(&["username", "login", "user", "login_username"]);
    let mut n = 0;
    for r in rows.iter().skip(1) {
        let (Some(url), Some(pass)) = (r.get(ci_url), r.get(ci_pass)) else { continue };
        let user = ci_user.and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let host = url.trim().trim_start_matches("https://").trim_start_matches("http://").split(['/', '?', '#']).next().unwrap_or("");
        let host = host.split('@').last().unwrap_or(host);
        let site = passwords::site_of(host);
        if site.is_empty() || pass.is_empty() {
            continue;
        }
        if passwords::save(&site, &user, pass) {
            n += 1;
        }
    }
    n
}

#[allow(dead_code)]
fn _unused(_: MouseDownEvent) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_quoted_csv() {
        let rows = parse_csv("name,url,username,password\nx.test,\"https://x.test/a,b\",bob,\"pa\"\"ss,1\"\r\n\n");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], vec!["x.test", "https://x.test/a,b", "bob", "pa\"ss,1"]);
        assert_eq!(csv_field("pa\"ss,1"), "\"pa\"\"ss,1\"");
    }

    #[test]
    fn weak_and_strong() {
        assert!(is_weak("password1"));
        assert!(is_weak("abc"));
        assert!(is_weak("1234567890"));
        assert!(!is_weak("Tr0ub4dor&3-long-Passphrase"));
    }
}
