//! The Settings page: drawn over the page area, saved to prefs.json, applied as it changes.

use crate::engine::Cmd;
use crate::prefs::{Prefs, AGENTS, ENGINES};
use crate::keys::{self, ACTS};
use crate::{theme, Browser, Layout, Style};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, SharedString};

type Els = Vec<gpui::AnyElement>;

impl Browser {
    /// Change a setting, keep it, and tell what needs telling.
    pub fn set_prefs(&mut self, f: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        let before = self.prefs.clone();
        f(&mut self.prefs);
        if self.prefs == before {
            return;
        }
        self.prefs.save();
        web::set_search(&self.prefs.search_template());
        crate::engine::set_downloads_dir(&self.prefs.downloads_dir());
        self.engine.send(Cmd::Prefs(self.prefs.engine()));
        if self.prefs.page_theme != before.page_theme {
            self.send_theme();
        }
        if self.prefs.blocker != before.blocker {
            self.blocker_asked_reload = self.prefs.blocker;
            self.start_blocker(false);
            if !self.prefs.blocker {
                self.say("Blocking is off: reload a page to apply it", cx);
            }
        }
        cx.notify();
    }

    fn s_section(&self, title: &str, rows: Els) -> gpui::AnyElement {
        let t = self.theme;
        let mut body = div().rounded(px(t.r_sm + 2.0)).bg(t.hover).flex().flex_col().overflow_hidden();
        for r in rows {
            body = body.child(r);
        }
        div().flex().flex_col().gap(px(8.0))
            .child(div().px(px(6.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(title.to_uppercase()))
            .child(body)
            .into_any_element()
    }

    fn s_row(&self, title: &str, note: &str, control: gpui::AnyElement) -> gpui::AnyElement {
        let t = self.theme;
        div().min_h(px(54.0)).px(px(16.0)).py(px(10.0)).flex().flex_wrap().items_center().gap(px(10.0)).border_b_1().border_color(t.rule)
            .child(
                div().flex_1().min_w(px(180.0)).flex().flex_col().gap(px(2.0))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(title.to_string()))
                    .children((!note.is_empty()).then(|| div().text_size(px(12.0)).text_color(t.ink3).child(note.to_string()))),
            )
            .child(control)
            .into_any_element()
    }

    fn s_switch(&mut self, id: &str, on: bool, cx: &mut Context<Self>, toggle: impl Fn(&mut Prefs, bool) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let id: SharedString = format!("sw_{id}").into();
        let kx = self.springs.get(&id, if on { 1.0 } else { 0.0 }, 240.0, 0.6) as f32;
        div().id(id).w(px(42.0)).h(px(24.0)).rounded_full().flex_none().relative().cursor(CursorStyle::PointingHand)
            .bg(theme::mix(t.sel, t.accent, kx))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.set_prefs(|p| toggle(p, !on), cx)))
            .child(div().absolute().top(px(3.0)).left(px(3.0 + 18.0 * kx)).size(px(18.0)).rounded_full().bg(if on { t.on_accent } else { t.ink2 }))
            .into_any_element()
    }

    /// Choices as pills; the one in use filled.
    fn s_choice(&mut self, id: &str, options: &[(String, bool)], cx: &mut Context<Self>, pick: impl Fn(&mut Prefs, usize) + Clone + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let mut row = div().flex().flex_wrap().p(px(3.0)).rounded(px(17.0)).bg(t.hover).gap(px(2.0)).max_w(px(420.0));
        for (i, (label, on)) in options.iter().enumerate() {
            let hid: SharedString = format!("{id}{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let pick = pick.clone();
            row = row.child(
                div().id(hid).h(px(28.0)).px(px(14.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                    .bg(if *on { t.accent } else if over { t.sel } else { gpui::rgba(0) })
                    .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if *on { t.on_accent } else { t.ink })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.set_prefs(|p| pick(p, i), cx)))
                    .child(label.clone()),
            );
        }
        row.into_any_element()
    }

    fn s_button(&mut self, id: &'static str, label: &str, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let over = self.hov(id);
        div().id(id).h(px(32.0)).px(px(16.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
            .bg(if over { t.sel } else { t.hover }).border_1().border_color(t.edge)
            .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    fn s_field(&self, input: &gpui::Entity<hyprshell_gpui_kit::input::TextInput>) -> gpui::AnyElement {
        let t = self.theme;
        div().w(px(300.0)).max_w_full().h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.ground).border_1().border_color(t.edge).flex().items_center().child(input.clone()).into_any_element()
    }


    /// A small drawing of one browser style, for choosing between them.
    fn style_preview(&self, st: Style) -> gpui::AnyElement {
        let t = self.theme;
        let line = |w: f32| div().h(px(5.0)).w(px(w)).rounded(px(2.5)).bg(t.ink3);
        let dot = || div().size(px(5.0)).rounded_full().bg(t.ink3);
        let pill = || div().flex_1().h(px(9.0)).rounded(px(4.5)).bg(t.sel);
        let tab = |on: bool| div().flex_1().h(px(11.0)).rounded(px(3.0)).bg(if on { t.sel } else { gpui::rgba(0) }).flex().items_end().justify_center().children(on.then(|| div().w_3_4().h(px(1.5)).mb(px(0.5)).rounded(px(1.0)).bg(t.accent)));
        let page = || div().flex_1().min_h_0().bg(t.ground).flex().flex_col().gap(px(5.0)).p(px(8.0)).child(line(60.0)).child(line(90.0)).child(line(40.0));
        let body = match st {
            Style::Safari => div().size_full().flex().flex_col()
                .child(div().h(px(16.0)).px(px(6.0)).flex().items_center().gap(px(4.0)).child(div().w(px(2.0)).h(px(8.0)).rounded(px(1.0)).bg(t.accent)).child(dot()).child(dot()).child(div().w(px(8.0))).child(pill()).child(div().w(px(8.0))).child(dot()).child(dot()))
                .child(div().h(px(15.0)).px(px(6.0)).pb(px(2.0)).flex().items_center().gap(px(3.0)).child(tab(true)).child(tab(false)).child(tab(false)))
                .child(page()),
            Style::Classic => div().size_full().flex().flex_col()
                .child(div().h(px(16.0)).px(px(6.0)).pt(px(5.0)).flex().items_end().gap(px(3.0)).child(div().w(px(3.0)).h(px(8.0)).mb(px(2.0)).rounded(px(1.0)).bg(t.accent)).child(tab(true)).child(tab(false)).child(tab(false)).child(div().w(px(20.0))).child(dot()).child(dot()))
                .child(div().h(px(16.0)).px(px(6.0)).bg(t.sel).flex().items_center().gap(px(4.0)).child(dot()).child(dot()).child(dot()).child(div().w(px(2.0))).child(pill()).child(dot()))
                .child(page()),
            Style::Arc => div().size_full().flex().child(
                    div().w(px(40.0)).h_full().p(px(5.0)).flex().flex_col().gap(px(4.0))
                        .child(div().flex().items_center().gap(px(3.0)).child(div().w(px(2.0)).h(px(8.0)).rounded(px(1.0)).bg(t.accent)).child(div().flex_1()).child(dot()))
                        .child(div().h(px(9.0)).rounded(px(4.5)).bg(t.sel))
                        .child(div().h(px(8.0)).rounded(px(3.0)).bg(t.sel))
                        .child(div().h(px(8.0)).rounded(px(3.0)))
                        .child(div().h(px(8.0)).rounded(px(3.0))),
                )
                .child(div().flex_1().h_full().py(px(5.0)).pr(px(5.0)).child(div().size_full().rounded(px(5.0)).bg(t.ground).border_1().border_color(t.rule).flex().flex_col().gap(px(5.0)).p(px(7.0)).child(line(50.0)).child(line(80.0)).child(line(34.0)))),
        };
        div().w_full().h(px(108.0)).rounded(px(t.r_sm)).overflow_hidden().bg(t.dialog).child(body).into_any_element()
    }

    fn style_cards(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let cur = self.style;
        let mut row = div().p(px(14.0)).flex().gap(px(12.0));
        let all = [
            (Style::Safari, "Safari", "Toolbar on top, tabs in a bar under it"),
            (Style::Classic, "Firefox and Chrome", "Tabs along the top, address bar below"),
            (Style::Arc, "Arc and Zen", "Everything in a sidebar, the page as a card"),
        ];
        for (i, (st, name, note)) in all.into_iter().enumerate() {
            let on = cur == st;
            let hid: SharedString = format!("st{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let preview = self.style_preview(st);
            row = row.child(
                div().id(hid).flex_1().min_w(px(150.0)).p(px(8.0)).rounded(px(t.r_sm + 2.0)).flex().flex_col().gap(px(8.0)).cursor(CursorStyle::PointingHand)
                    .bg(if over && !on { t.sel } else { gpui::rgba(0) })
                    .border_2().border_color(if on { t.accent } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.set_style(st, cx)))
                    .child(preview)
                    .child(
                        div().px(px(2.0)).flex().flex_col().gap(px(2.0))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(if on { t.accent } else { t.ink }).child(name))
                            .child(div().text_size(px(11.5)).text_color(t.ink3).child(note)),
                    ),
            );
        }
        row.into_any_element()
    }

    /// Close the Settings tab.

    pub fn done(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.tabs.iter().find(|t| t.internal && !t.pdf).map(|t| t.id) {
            self.close_tab(id, cx);
        }
        self.settings_open = false;
        self.want_page = true;
        cx.notify();
    }

    pub fn settings_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let p = self.prefs.clone();
        let pills = |labels: &[&str], at: usize| -> Vec<(String, bool)> { labels.iter().enumerate().map(|(i, l)| (l.to_string(), i == at)).collect() };

        let done = self.s_button("s_done", "Done", cx, |b, cx| b.done(cx));
        let mut page = div().w_full().max_w(px(760.0)).flex().flex_col().gap(px(22.0)).px(px(28.0)).py(px(24.0))
            .child(div().flex().items_center().child(div().flex_1().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Settings")).child(done));

        // Browser style.
        let cards = self.style_cards(cx);
        page = page.child(self.s_section("Browser style", vec![cards]));

        // General.
        let start = self.s_choice("g_start", &pills(&["Last session", "Home page", "New tab"], p.on_start as usize), cx, |p, i| p.on_start = i as u8);
        let newtab = self.s_choice("g_newtab", &pills(&["Start page", "Home page", "Blank"], p.new_tab as usize), cx, |p, i| p.new_tab = i as u8);
        let layout = self.layout;
        let lay = {
            let opts = pills(&["Tab bar", "Sidebar"], (layout == Layout::Side) as usize);
            let mut row = div().flex().p(px(3.0)).rounded(px(17.0)).bg(t.hover).gap(px(2.0));
            for (i, (label, on)) in opts.into_iter().enumerate() {
                let hid: SharedString = format!("g_lay{i}").into();
                row = row.child(
                    div().id(hid).h(px(28.0)).px(px(14.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                        .bg(if on { t.accent } else { gpui::rgba(0) }).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if on { t.on_accent } else { t.ink })
                        .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.set_layout(if i == 1 { Layout::Side } else { Layout::Bar }, cx)))
                        .child(label),
                );
            }
            row.into_any_element()
        };
        let bkbar = self.s_switch("bkbar", p.bookmarks_bar, cx, |p, on| p.bookmarks_bar = on);
        page = page.child(self.s_section("General", vec![
            self.s_row("When the browser opens", "", start),
            self.s_row("New tabs open with", "", newtab),
            self.s_row("Home page", "Used by the choices above; an address", self.s_field(&self.s_home)),
            self.s_row("Tabs", "A bar under the toolbar, or a sidebar", lay),
            self.s_row("Bookmarks bar", "Your bookmarks under the tabs, once you have some", bkbar),
            self.s_row("Downloads go to", &format!("Empty is {}", Prefs::default().downloads_dir()), self.s_field(&self.s_dir)),
        ]));

        // Search.
        let mut names: Vec<(String, bool)> = ENGINES.iter().map(|e| (e.1.to_string(), e.0 == p.search)).collect();
        names.push(("Other…".into(), p.search == "custom"));
        let keys: Vec<&'static str> = ENGINES.iter().map(|e| e.0).chain(std::iter::once("custom")).collect();
        let engine = self.s_choice("s_eng", &names, cx, move |p, i| p.search = keys[i].to_string());
        let sugg = self.s_switch("sugg", p.suggestions, cx, |p, on| p.suggestions = on);
        let mut rows = vec![
            self.s_row("Search engine", "What the address field and the start page search with", engine),
            self.s_row("Address suggestions", "Show tabs and pages you have visited as you type", sugg),
        ];
        if p.search == "custom" {
            rows.push(self.s_row("Search address", "Where the words go as %s, like https://example.com/?q=%s", self.s_field(&self.s_custom)));
        }
        page = page.child(self.s_section("Search", rows));

        // Appearance.
        let theme_c = self.s_choice("a_theme", &pills(&["Like the system", "Light", "Dark"], p.page_theme as usize), cx, |p, i| p.page_theme = i as u8);
        let zooms = [80u32, 90, 100, 110, 125, 150, 200];
        let zlabels: Vec<(String, bool)> = zooms.iter().map(|z| (format!("{z}%"), *z == p.zoom)).collect();
        let zoom = self.s_choice("a_zoom", &zlabels, cx, move |p, i| p.zoom = zooms[i]);
        let fonts = [0u32, 10, 12, 14, 16, 20];
        let flabels: Vec<(String, bool)> = fonts.iter().map(|f| (if *f == 0 { "Off".to_string() } else { format!("{f} px") }, *f == p.min_font)).collect();
        let minf = self.s_choice("a_font", &flabels, cx, move |p, i| p.min_font = fonts[i]);
        page = page.child(self.s_section("Appearance", vec![
            self.s_row("Websites look", "Sites that offer a dark and a light design follow this", theme_c),
            self.s_row("Page zoom", "For pages you open from now on; Ctrl + and − change one tab", zoom),
            self.s_row("Smallest text", "Text smaller than this is made larger", minf),
        ]));

        // Privacy.
        let cookies = self.s_choice("p_cookies", &pills(&["Allow all", "Not from other sites", "Block all"], p.cookies as usize), cx, |p, i| p.cookies = i as u8);
        let track = self.s_switch("track", p.tracking, cx, |p, on| p.tracking = on);
        let c_hist = self.s_button("c_hist", "Clear history", cx, |b, cx| {
            b.history.clear();
            crate::save_history(&b.history);
            b.say("History cleared", cx);
        });
        let c_cook = self.s_button("c_cook", "Clear cookies and site data", cx, |b, cx| {
            b.engine.send(Cmd::ClearData(0));
            b.say("Cookies and site data cleared", cx);
        });
        let c_cache = self.s_button("c_cache", "Clear cached files", cx, |b, cx| {
            b.engine.send(Cmd::ClearData(1));
            b.say("Cached files cleared", cx);
        });
        page = page.child(self.s_section("Privacy", vec![
            self.s_row("Cookies", "Sites use them to keep you signed in", cookies),
            self.s_row("Prevent cross-site tracking", "Limits what sites that follow you around can learn", track),
            self.s_row("History", "Pages you have visited, for suggestions", c_hist),
            self.s_row("Cookies and site data", "You will be signed out of sites", c_cook),
            self.s_row("Cached files", "Pictures and scripts kept to load pages faster", c_cache),
        ]));

        // Content blocking.
        let blk = self.s_switch("blk", p.blocker, cx, |p, on| p.blocker = on);
        let upd = self.s_button("blk_upd", "Update lists now", cx, |b, cx| {
            b.start_blocker(true);
            b.blocker_asked_reload = true;
            b.say("Updating the filter lists…", cx);
        });
        let rules = std::fs::read_to_string(crate::adblock::dir().join("compiled")).ok().and_then(|t| t.trim().parse::<usize>().ok());
        let note = match (&rules, self.blocker_note.is_empty()) {
            (Some(n), _) => format!("{n} rules from uBlock Origin's lists, EasyList and EasyPrivacy; refreshed every 5 days"),
            (None, _) => "Lists are downloaded the first time it is on".to_string(),
        };
        page = page.child(self.s_section("Content blocking", vec![
            self.s_row("Block ads and trackers", "Stops advertising and tracking requests, and hides ad boxes. Takes effect on the next page load", blk),
            self.s_row("Filter lists", &note, upd),
        ]));

        // Passwords.
        let pw_save = self.s_switch("pw_save", p.pw_save, cx, |p, on| p.pw_save = on);
        let pw_fill = self.s_switch("pw_fill", p.pw_fill, cx, |p, on| p.pw_fill = on);
        let pw_lock = self.s_switch("pw_lock", p.pw_lock, cx, |p, on| p.pw_lock = on);
        let pw_manage = self.s_button("pw_manage", "Passwords…", cx, |b, cx| b.pw_need(crate::passwords_ui::PwAction::Manager, cx));
        let lock_note = if crate::passwords::face_available() { "Your face first, or your login password if it isn't recognised. Asked again after five minutes" } else { "Your login password. (Face unlock isn't set up on this computer.) Asked again after five minutes" };
        page = page.child(self.s_section("Passwords", vec![
            self.s_row("Offer to save passwords", "Kept in your login keyring, not in a file of the browser's", pw_save),
            self.s_row("Fill in saved logins", "On a site you have a login for", pw_fill),
            self.s_row("Ask before using them", lock_note, pw_lock),
            self.s_row("Saved passwords", "See, copy, add or delete them", pw_manage),
        ]));

        // Websites.
        let js = self.s_switch("js", p.javascript, cx, |p, on| p.javascript = on);
        let img = self.s_switch("img", p.images, cx, |p, on| p.images = on);
        let pop = self.s_switch("pop", !p.popups, cx, |p, on| p.popups = !on);
        let auto = self.s_switch("auto", p.autoplay, cx, |p, on| p.autoplay = on);
        let spell = self.s_switch("spell", p.spellcheck, cx, |p, on| p.spellcheck = on);
        let langs = crate::prefs::spell_langs(&p.spell_langs);
        let missing = crate::prefs::spell_missing(&langs);
        let spell_note = if missing.is_empty() {
            format!("Misspellings underlined in text boxes; right-click one for suggestions. In {}", langs.join(", "))
        } else {
            format!("Needs a dictionary: sudo pacman -S {}", missing.iter().map(|l| format!("hunspell-{}", l.to_lowercase())).collect::<Vec<_>>().join(" "))
        };
        page = page.child(self.s_section("Websites", vec![
            self.s_row("JavaScript", "Most sites need it to work", js),
            self.s_row("Load images", "", img),
            self.s_row("Block pop-up windows", "Pages can only open a window when you click", pop),
            self.s_row("Play videos and sound by themselves", "Off: a page has to wait for you to press play", auto),
            self.s_row("Check spelling as you type", &spell_note, spell),
        ]));

        // Keyboard shortcuts: every one of them, each with as many keys as wanted.
        let reset_all = self.s_button("k_reset_all", "Reset all shortcuts", cx, |b, cx| { b.keymap.reset_all(); b.capture = None; cx.notify(); });
        page = page.child(self.s_section("Keyboard shortcuts", vec![self.s_row("Shortcuts", "Press Add, then the keys you want. Esc cancels. A key that already does something is moved to the new action.", reset_all)]));
        let mut group = "";
        let mut rows: Els = vec![];
        for act in ACTS {
            if act.group != group {
                if !rows.is_empty() {
                    page = page.child(self.s_section(group, std::mem::take(&mut rows)));
                }
                group = act.group;
            }
            let id = act.id;
            let capturing = self.capture == Some(id);
            let mut ctl = div().flex().flex_wrap().items_center().justify_end().gap(px(6.0)).max_w(px(420.0));
            for (ci, c) in self.keymap.chords(id).into_iter().enumerate() {
                let cc = c.clone();
                let xid: SharedString = format!("kx_{id}_{ci}").into();
                let xover = self.hov(&xid);
                let xid2 = xid.clone();
                ctl = ctl.child(
                    div().h(px(28.0)).pl(px(12.0)).pr(px(4.0)).rounded_full().bg(t.ground).border_1().border_color(t.edge).flex().items_center().gap(px(4.0))
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(keys::pretty(&c)))
                        .child(
                            div().id(xid).size(px(20.0)).rounded_full().flex().items_center().justify_center().text_size(px(13.0)).text_color(t.ink2).cursor(CursorStyle::PointingHand)
                                .bg(if xover { t.sel } else { gpui::rgba(0) })
                                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                    if *h { b.hovered = Some(xid2.to_string()) } else if b.hovered.as_deref() == Some(xid2.as_ref()) { b.hovered = None }
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.keymap.remove(id, &cc); cx.notify(); }))
                                .child("×"),
                        ),
                );
            }
            let aid: SharedString = format!("ka_{id}").into();
            let aover = self.hov(&aid);
            let aid2 = aid.clone();
            ctl = ctl.child(
                div().id(aid).h(px(28.0)).px(px(13.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                    .bg(if capturing { t.accent } else if aover { t.sel } else { t.hover })
                    .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if capturing { t.on_accent } else { t.ink })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(aid2.to_string()) } else if b.hovered.as_deref() == Some(aid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, w, cx| {
                        b.capture = if b.capture == Some(id) { None } else { Some(id) };
                        // The key press has to reach the window, not a text box.
                        w.focus(&b.focus);
                        cx.notify();
                    }))
                    .child(if capturing { "Press the keys…" } else { "Add" }),
            );
            if self.keymap.is_custom(id) {
                let rid: SharedString = format!("kr_{id}").into();
                let rover = self.hov(&rid);
                let rid2 = rid.clone();
                ctl = ctl.child(
                    div().id(rid).h(px(28.0)).px(px(11.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                        .bg(if rover { t.sel } else { gpui::rgba(0) }).text_size(px(12.0)).text_color(t.ink3)
                        .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                            if *h { b.hovered = Some(rid2.to_string()) } else if b.hovered.as_deref() == Some(rid2.as_ref()) { b.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.keymap.reset(id); cx.notify(); }))
                        .child("Reset"),
                );
            }
            rows.push(self.s_row(act.name, "", ctl.into_any_element()));
        }
        if !rows.is_empty() {
            page = page.child(self.s_section(group, rows));
        }

        // Advanced.
        let agents: Vec<(String, bool)> = AGENTS.iter().enumerate().map(|(i, a)| (a.0.to_string(), i == p.agent as usize)).collect();
        let agent = self.s_choice("v_agent", &agents, cx, |p, i| p.agent = i as u8);
        let dev = self.s_switch("dev", p.inspector, cx, |p, on| p.inspector = on);
        let native = self.s_switch("native", p.inspector_native, cx, |p, on| p.inspector_native = on);
        let reset = self.s_button("v_reset", "Reset settings", cx, |b, cx| {
            b.set_prefs(|p| *p = Prefs::default(), cx);
            b.s_home.update(cx, |i, cx| i.set_text("", cx));
            b.s_dir.update(cx, |i, cx| i.set_text("", cx));
            b.s_custom.update(cx, |i, cx| i.set_text("", cx));
            b.say("Settings reset", cx);
        });
        page = page.child(self.s_section("Advanced", vec![
            self.s_row("Identify as", "Some sites send a different page to a browser they do not know", agent),
            self.s_row("Developer tools", "Adds Inspect element to the right-click menu", dev),
            self.s_row("Inspector in the browser's own style", "Elements, Console and Network drawn here; off is WebKit's own inspector, with every panel", native),
            self.s_row("Start over", "Put every setting back as it was", reset),
        ]));

        let v = self.springs.enter("e:settings", 200.0, 0.65) as f32;
        div().id("settings_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(t.ground).opacity(crate::quick(v)).overflow_y_scroll().occlude().child(page.mx_auto().flex_none()).into_any_element()
    }
}

use crate::web;
