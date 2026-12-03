//! The translate panel: under the address field's translate button, for the page in view. It says
//! what language the page is in (as the page says, or told from its words), into which it goes,
//! and fetches a language pack only when asked (saying how big, and from where).

use crate::engine::Cmd;
use crate::translate as tr;
use crate::{quick, with_alpha, Browser};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent};
use hyprshell_gpui_kit::icons;

#[derive(Clone, PartialEq)]
pub enum Phase {
    Off,
    Working(u32, u32),
    On,
    Failed(String),
}

#[derive(Clone)]
pub struct TrTab {
    /// The page's language ('' not known).
    pub lang: String,
    pub from: String,
    pub to: String,
    pub phase: Phase,
}

/// Language packs on their way: which, how much has come of how much, what went wrong.
pub struct TrDl {
    pub pairs: Vec<String>,
    pub got: u64,
    pub total: u64,
    pub error: Option<String>,
    pub then: Option<u64>,
}

fn mb(b: u64) -> String {
    format!("{:.0} MB", (b as f64 / 1_048_576.0).max(1.0))
}

impl Browser {
    pub fn tr_target(&self) -> String {
        if self.prefs.tr_to.is_empty() { tr::system_lang() } else { self.prefs.tr_to.clone() }
    }

    /// A new page in the tab: it is no longer translated, and its language is asked again when loaded.
    pub fn tr_new_load(&mut self, id: u64) {
        if let Some(s) = self.tr.get_mut(&id) {
            s.phase = Phase::Off;
            s.lang.clear();
        }
        self.engine.send(Cmd::TranslateOff(id));
    }

    pub fn tr_page_lang(&mut self, id: u64, lang: String, sample: String, cx: &mut Context<Self>) {
        let said = tr::base(&lang);
        let told = tr::detect(&sample).map(str::to_string);
        // What the words say wins over a lang attribute that is wrong (many sites say "en" on all).
        let code = told.or_else(|| (!said.is_empty()).then_some(said)).unwrap_or_default();
        let to = self.tr_target();
        let e = self.tr.entry(id).or_insert(TrTab { lang: String::new(), from: String::new(), to: to.clone(), phase: Phase::Off });
        e.lang = code.clone();
        if e.phase == Phase::Off {
            e.from = code.clone();
            e.to = to.clone();
        }
        // Languages always translated: at once, if their packs are here.
        if !code.is_empty() && code != to && self.prefs.tr_always.contains(&code) && tr::missing(&code, &to).is_some_and(|m| m.is_empty()) {
            self.tr_go(id, cx);
        }
        cx.notify();
    }

    pub fn tr_progress(&mut self, id: u64, done: u32, total: u32, error: Option<String>, cx: &mut Context<Self>) {
        if let Some(s) = self.tr.get_mut(&id) {
            if s.phase == Phase::Off {
                return;
            }
            s.phase = match error {
                Some(e) => Phase::Failed(e),
                None if done >= total => Phase::On,
                None => Phase::Working(done, total),
            };
        }
        cx.notify();
    }

    /// The address field offers translating: a web page in a language other than the person's.
    pub fn tr_offered(&self, id: u64) -> bool {
        let Some(s) = self.tr.get(&id) else { return false };
        if s.phase != Phase::Off {
            return true;
        }
        self.prefs.tr_offer && !s.lang.is_empty() && s.lang != self.tr_target() && !self.prefs.tr_never.contains(&s.lang) && tr::needed(&s.lang, &self.tr_target()).is_some()
    }

    pub fn tr_toggle_panel(&mut self, cx: &mut Context<Self>) {
        let id = self.current;
        let uri = self.tabs.iter().find(|t| t.id == id).map(|t| t.uri.clone()).unwrap_or_default();
        if !uri.starts_with("http") && !uri.starts_with("file:") {
            self.say("Translating is for web pages", cx);
            return;
        }
        self.tr_open = !self.tr_open;
        self.tr_pick = None;
        if self.tr_open {
            let to = self.tr_target();
            let e = self.tr.entry(id).or_insert(TrTab { lang: String::new(), from: String::new(), to: to.clone(), phase: Phase::Off });
            if e.from.is_empty() {
                e.from = if e.lang.is_empty() { if to == "en" { "de".into() } else { "en".into() } } else { e.lang.clone() };
            }
            if e.to.is_empty() {
                e.to = to;
            }
            self.engine.send(Cmd::PageLang(id));
        }
        cx.notify();
    }

    /// Translate the tab now (its packs are here), or fetch them first when the person has said so.
    pub fn tr_go(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(s) = self.tr.get_mut(&id) else { return };
        if s.from == s.to {
            return;
        }
        match tr::missing(&s.from, &s.to) {
            None => {
                s.phase = Phase::Failed(format!("{} to {} can't be translated", tr::name(&s.from), tr::name(&s.to)));
            }
            Some(m) if !m.is_empty() => {
                // Not without asking (the panel shows what it would fetch).
                self.tr_open = true;
            }
            Some(_) => {
                s.phase = Phase::Working(0, 1);
                let (from, to) = (s.from.clone(), s.to.clone());
                self.engine.send(Cmd::Translate { id, from, to });
            }
        }
        cx.notify();
    }

    pub fn tr_original(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(s) = self.tr.get_mut(&id) {
            s.phase = Phase::Off;
        }
        self.engine.send(Cmd::TranslateOff(id));
        cx.notify();
    }

    /// The person said yes: the packs are fetched (on a thread), then the tab is translated.
    pub fn tr_download(&mut self, pairs: Vec<String>, then: Option<u64>, cx: &mut Context<Self>) {
        if self.tr_dl.as_ref().is_some_and(|d| d.error.is_none()) {
            return;
        }
        let total = tr::size(&pairs);
        self.tr_dl = Some(TrDl { pairs: pairs.clone(), got: 0, total, error: None, then });
        let (tx, rx) = futures::channel::mpsc::unbounded::<Result<u64, String>>();
        std::thread::spawn(move || {
            let t2 = tx.clone();
            let r = tr::download(pairs, move |g| {
                let _ = t2.unbounded_send(Ok(g));
            });
            let _ = tx.unbounded_send(match r { Ok(()) => Ok(u64::MAX), Err(e) => Err(e) });
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            let mut rx = rx;
            let mut last = std::time::Instant::now() - std::time::Duration::from_secs(1);
            while let Some(m) = rx.next().await {
                let fin = !matches!(m, Ok(g) if g != u64::MAX);
                if !fin && last.elapsed().as_millis() < 120 {
                    continue;
                }
                last = std::time::Instant::now();
                let ok = this.update(cx, |b: &mut Browser, cx| {
                    match m {
                        Ok(u64::MAX) => {
                            let then = b.tr_dl.take().and_then(|d| d.then);
                            b.engine.send(Cmd::TranslatorReset);
                            if let Some(id) = then {
                                b.tr_go(id, cx);
                            }
                        }
                        Ok(g) => {
                            if let Some(d) = b.tr_dl.as_mut() {
                                d.got = g;
                            }
                        }
                        Err(e) => {
                            if let Some(d) = b.tr_dl.as_mut() {
                                d.error = Some(e);
                            }
                        }
                    }
                    cx.notify();
                });
                if ok.is_err() || fin {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn tr_lang_btn(&mut self, which: bool, code: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let id = if which { "tr_to_btn" } else { "tr_from_btn" };
        let over = self.hov(id);
        let open = self.tr_pick == Some(which);
        div().id(id).flex_1().min_w_0().h(px(34.0)).px(px(11.0)).rounded(px(t.r_sm)).flex().items_center().justify_between().cursor(CursorStyle::PointingHand)
            .bg(if open || over { t.sel } else { t.hover }).border_1().border_color(if open { with_alpha(t.accent, 0.6) } else { t.edge })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                b.tr_pick = if b.tr_pick == Some(which) { None } else { Some(which) };
                cx.notify();
            }))
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(tr::name(code)))
            .child(icons::icon("chevronDown", 13.0, t.ink3, t.accent, false, false))
            .into_any_element()
    }

    /// The panel, in the page's top right corner, under the button.
    pub fn translate_panel(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let t = self.theme;
        let id = self.current;
        let v = self.springs.get("tr_v", if self.tr_open { 1.0 } else { 0.0 }, 240.0, 0.0) as f32;
        if v < 0.01 {
            return None;
        }
        let s = self.tr.get(&id).cloned()?;
        let here = s.lang.clone();
        let mut body = div().flex().flex_col().gap(px(12.0));
        if let Some(which) = self.tr_pick {
            // The list of languages, in place of the rest.
            let mut list = div().id("tr_list").max_h(px(300.0)).overflow_y_scroll().flex().flex_col().gap(px(1.0));
            let cur = if which { s.to.clone() } else { s.from.clone() };
            for (code, nm) in tr::LANGS {
                let rid = gpui::SharedString::from(format!("tr_l_{}{code}", which as u8));
                let over = self.hov(&rid);
                let on = cur == code;
                let rid2 = rid.clone();
                let detected = !which && code == here;
                list = list.child(
                    div().id(rid.clone()).h(px(32.0)).px(px(10.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().justify_between().cursor(CursorStyle::PointingHand)
                        .bg(if over { t.sel } else { gpui::rgba(0) })
                        .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                            if *h { b.hovered = Some(rid2.to_string()) } else if b.hovered.as_deref() == Some(rid2.as_ref()) { b.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                            let id = b.current;
                            let was_on = b.tr.get(&id).is_some_and(|s| s.phase != Phase::Off);
                            if let Some(s) = b.tr.get_mut(&id) {
                                if which { s.to = code.to_string() } else { s.from = code.to_string() }
                            }
                            b.tr_pick = None;
                            // Already translated: again, into what was picked.
                            if was_on {
                                b.tr_go(id, cx);
                            }
                            cx.notify();
                        }))
                        .child(div().flex().items_center().gap(px(8.0))
                            .child(div().text_size(px(13.0)).text_color(t.ink).font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).child(nm))
                            .children(detected.then(|| div().text_size(px(11.0)).text_color(t.ink3).child("this page"))))
                        .children(on.then(|| icons::icon("check", 14.0, t.accent, t.accent, false, false))),
                );
            }
            body = body.child(list);
        } else {
            let from_btn = self.tr_lang_btn(false, &s.from, cx);
            let to_btn = self.tr_lang_btn(true, &s.to, cx);
            body = body.child(div().flex().items_center().gap(px(8.0)).child(from_btn).child(icons::icon("chevronRight", 14.0, t.ink3, t.accent, false, false)).child(to_btn));
            let missing = tr::missing(&s.from, &s.to);
            let note = |txt: String| div().text_size(px(12.0)).line_height(px(17.0)).text_color(t.ink2).child(txt);
            if let Some(d) = self.tr_dl.as_ref() {
                let f = if d.total > 0 { (d.got as f32 / d.total as f32).clamp(0.0, 1.0) } else { 0.0 };
                if let Some(e) = d.error.clone() {
                    let pairs = d.pairs.clone();
                    body = body.child(note(format!("The language pack couldn't be fetched: {e}")))
                        .child(div().flex().justify_end().child(self.dbtn_like("tr_retry", "Try again", cx, move |b, cx| {
                            b.tr_dl = None;
                            b.tr_download(pairs.clone(), Some(b.current), cx);
                        })));
                } else {
                    body = body.child(note(format!("Fetching the language pack… {} of {}", mb(d.got), mb(d.total))))
                        .child(div().h(px(5.0)).w_full().rounded_full().bg(t.hover).child(div().h_full().w(gpui::relative(f)).rounded_full().bg(t.accent)));
                }
            } else if s.from == s.to {
                body = body.child(note("Pick the language the page is in, and the one to translate it into.".into()));
            } else if missing.is_none() {
                body = body.child(note(format!("There is no pack for {} to {}.", tr::name(&s.from), tr::name(&s.to))));
            } else if let Some(m) = missing.filter(|m| !m.is_empty()) {
                let size = tr::size(&m);
                let names: Vec<String> = m.iter().map(|p| format!("{} → {}", tr::name(&p[..2]), tr::name(&p[2..]))).collect();
                body = body
                    .child(note(format!("This needs the {} language pack{} ({}). It is fetched once from the Bergamot project's storage (on Google Cloud), then kept here: translating happens on this computer, and nothing of the page is sent anywhere.", names.join(" and "), if m.len() > 1 { "s" } else { "" }, mb(size))))
                    .child(div().flex().justify_end().child(self.dbtn_like("tr_fetch", "Fetch and translate", cx, move |b, cx| {
                        b.tr_download(m.clone(), Some(b.current), cx);
                    })));
            } else {
                match s.phase.clone() {
                    Phase::Off => {
                        body = body.child(div().flex().justify_end().child(self.dbtn_like("tr_go", "Translate", cx, |b, cx| { let id = b.current; b.tr_go(id, cx); })));
                    }
                    Phase::Working(d, n) => {
                        let f = if n > 0 { d as f32 / n as f32 } else { 0.0 };
                        body = body.child(note("Translating on this computer…".into()))
                            .child(div().h(px(5.0)).w_full().rounded_full().bg(t.hover).child(div().h_full().w(gpui::relative(f.max(0.04))).rounded_full().bg(t.accent)))
                            .child(div().flex().justify_end().child(self.s_pill("tr_orig".into(), "Show original", cx, |b, cx| { let id = b.current; b.tr_original(id, cx); })));
                    }
                    Phase::On => {
                        body = body.child(note(format!("Translated from {} on this computer.", tr::name(&s.from))))
                            .child(div().flex().justify_end().child(self.s_pill("tr_orig".into(), "Show original", cx, |b, cx| { let id = b.current; b.tr_original(id, cx); })));
                    }
                    Phase::Failed(e) => {
                        body = body.child(note(format!("Translating stopped: {e}")))
                            .child(div().flex().justify_end().child(self.dbtn_like("tr_again", "Try again", cx, |b, cx| { let id = b.current; b.tr_go(id, cx); })));
                    }
                }
            }
            // For this language from now on.
            if !s.from.is_empty() && s.from != s.to {
                let lang = s.from.clone();
                let always = self.prefs.tr_always.contains(&lang);
                let never = self.prefs.tr_never.contains(&lang);
                let (l1, l2) = (lang.clone(), lang.clone());
                let a = self.tr_check("tr_always", &format!("Always translate {}", tr::name(&lang)), always, cx, move |b, cx| {
                    let l = l1.clone();
                    b.set_prefs(move |p| {
                        if !p.tr_always.contains(&l) { p.tr_always.push(l.clone()) } else { p.tr_always.retain(|x| *x != l) }
                        p.tr_never.retain(|x| *x != l);
                    }, cx);
                });
                let n = self.tr_check("tr_never", &format!("Never offer for {}", tr::name(&lang)), never, cx, move |b, cx| {
                    let l = l2.clone();
                    b.set_prefs(move |p| {
                        if !p.tr_never.contains(&l) { p.tr_never.push(l.clone()) } else { p.tr_never.retain(|x| *x != l) }
                        p.tr_always.retain(|x| *x != l);
                    }, cx);
                });
                body = body.child(div().h(px(1.0)).bg(t.edge)).child(div().flex().flex_col().gap(px(2.0)).child(a).child(n));
            }
        }
        let close = self.tool("tr_close", "x", true, false, false, cx, |b, _w, cx| {
            b.tr_open = false;
            cx.notify();
        });
        Some(
            div().absolute().top(px(10.0 - (1.0 - v) * 12.0)).right(px(16.0)).w(px(340.0)).opacity(quick(v)).p(px(14.0)).rounded(px(t.r_sm + 6.0)).bg(t.dialog).border_1().border_color(t.edge).shadow_lg().occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                .flex().flex_col().gap(px(12.0))
                .child(div().flex().items_center().justify_between()
                    .child(div().flex().items_center().gap(px(8.0))
                        .child(icons::icon("translate", 16.0, t.ink2, t.accent, false, false))
                        .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(if self.tr_pick == Some(true) { "Translate into" } else if self.tr_pick == Some(false) { "The page is in" } else { "Translate this page" })))
                    .child(close))
                .child(body)
                .into_any_element(),
        )
    }

    /// Settings: the language pages go into, whether translating is offered, and the packs here.
    pub(crate) fn translation_section(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = self.prefs.clone();
        let mut names: Vec<(String, bool)> = vec![(format!("The system's ({})", tr::name(&tr::system_lang())), p.tr_to.is_empty())];
        names.extend(tr::LANGS.iter().map(|l| (l.1.to_string(), p.tr_to == l.0)));
        let into = self.s_choice("s_tr_to", &names, cx, |p, i| p.tr_to = if i == 0 { String::new() } else { tr::LANGS[i - 1].0.to_string() });
        let offer = self.s_switch("tr_offer", p.tr_offer, cx, |p, on| p.tr_offer = on);
        let mut rows = vec![
            self.s_row("Translate pages into", "Translating happens on this computer", into),
            self.s_row("Offer to translate", "A button in the address field on pages in another language; the main menu always has it", offer),
        ];
        for (title, list, always) in [("Always translated", p.tr_always.clone(), true), ("Never offered", p.tr_never.clone(), false)] {
            for code in list {
                let c = code.clone();
                let pill = self.s_pill(format!("tr_rm_{}{code}", always as u8), "Remove", cx, move |b, cx| {
                    let c = c.clone();
                    b.set_prefs(move |p| if always { p.tr_always.retain(|x| *x != c) } else { p.tr_never.retain(|x| *x != c) }, cx);
                });
                rows.push(self.s_row(&tr::name(&code), title, pill));
            }
        }
        for (pair, size) in tr::list() {
            let q = pair.clone();
            let pill = self.s_pill(format!("tr_del_{pair}"), "Delete", cx, move |b, cx| {
                tr::remove(&q);
                b.engine.send(Cmd::TranslatorReset);
                cx.notify();
            });
            rows.push(self.s_row(&format!("{} → {}", tr::name(&pair[..2]), tr::name(&pair[2..])), &format!("Language pack, {}", mb(size)), pill));
        }
        self.s_section("Translation", rows)
    }

    fn tr_check(&mut self, id: &'static str, label: &str, on: bool, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let over = self.hov(id);
        div().id(id).h(px(30.0)).px(px(6.0)).rounded(px(t.r_sm - 2.0)).flex().items_center().gap(px(9.0)).cursor(CursorStyle::PointingHand)
            .bg(if over { t.hover } else { gpui::rgba(0) })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(div().size(px(16.0)).rounded(px(4.0)).flex().items_center().justify_center().border_1()
                .border_color(if on { t.accent } else { t.ink3 }).bg(if on { t.accent } else { gpui::rgba(0) })
                .children(on.then(|| icons::icon("check", 12.0, t.on_accent, t.on_accent, false, false))))
            .child(div().text_size(px(12.5)).text_color(t.ink).child(label.to_string()))
            .into_any_element()
    }
}
