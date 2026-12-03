//! The Settings page: drawn over the page area, saved to prefs.json, applied as it changes.

use crate::engine::Cmd;
use crate::prefs::{Prefs, AGENTS, ENGINES};
use crate::keys::{self, ACTS};
use crate::{icons, theme, Browser, Layout, Style};
use gpui::{anchored, canvas, deferred, div, point, prelude::*, px, ClickEvent, Context, Corner, CursorStyle, FontWeight, MouseButton, MouseDownEvent, SharedString};

type Els = Vec<gpui::AnyElement>;

/// The All page of Settings: every page at once.
pub const ALL: u8 = 7;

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
        if self.prefs.forms != before.forms {
            self.send_forms();
        }
        if (self.prefs.accent_own, self.prefs.accent, self.prefs.neutral) != (before.accent_own, before.accent, before.neutral) {
            // Every window: the others take it up from their own clocks.
            crate::set_own_accent(&self.prefs);
            let p = self.prefs.clone();
            for (k, w) in crate::windows::all() {
                if k != self.wid {
                    let _ = w.update(cx, |b, _| b.prefs.clone_from(&p));
                }
            }
            self.reload_theme(cx);
        }
        if self.prefs.page_theme != before.page_theme {
            self.send_theme();
        }
        let nt = |p: &Prefs| (p.nt_bg, p.nt_image.clone(), p.nt_clock, p.nt_greeting, p.nt_search, p.nt_tiles, p.nt_count);
        if nt(&self.prefs) != nt(&before) {
            // Start pages already open show it at once.
            let open: Vec<(u64, bool)> = self.tabs.iter().filter(|t| !t.internal && crate::web::is_newtab(&t.uri)).map(|t| (t.id, t.private)).collect();
            for (id, private) in open {
                let page = self.start_page(private);
                self.engine.send(Cmd::Html(id, page));
            }
        }
        if (self.prefs.quick_on, &self.prefs.quick_key) != (before.quick_on, &before.quick_key) {
            let prev = before.quick_on.then(|| before.quick_key.clone());
            match crate::hyprbind::apply(prev.as_deref(), self.prefs.quick_on, &self.prefs.quick_key) {
                Ok(()) if self.prefs.quick_on && crate::hyprbind::on_hyprland() => {
                    let k = crate::hyprbind::pretty(&self.prefs.quick_key);
                    self.say(&format!("{k} opens quick search"), cx);
                }
                Ok(()) => {}
                Err(e) => self.say(&format!("Quick search's shortcut: {e}"), cx),
            }
        }
        let p = &self.prefs;
        if (p.block_popups != before.block_popups || p.block_media != before.block_media || p.block_fonts != before.block_fonts) && p.blocker {
            self.send_site_rules();
        }
        if (p.lists_off != before.lists_off || p.lists_on != before.lists_on || p.lists_custom != before.lists_custom || p.cosmetic_off != before.cosmetic_off) && p.blocker {
            self.blocker_asked_reload = true;
            self.start_blocker(false);
        }
        if self.prefs.block_off != before.block_off && self.prefs.blocker {
            self.blocker_asked_reload = true;
            self.start_blocker(false);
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

    /// Swatches of the accent colours offered, and the colour as text.
    fn accent_picker(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        const SWATCHES: [u32; 10] = [0x3d7eff, 0x0a84ff, 0x30b0c7, 0x34c759, 0x8fbf3a, 0xffb020, 0xff8a1f, 0xff563c, 0xff3b6b, 0xaf52de];
        let t = self.theme;
        let cur = self.prefs.accent;
        let mut row = div().flex().items_center().gap(px(7.0));
        for c in SWATCHES {
            let id: SharedString = format!("acc_{c:06x}").into();
            let on = c == cur;
            let over = self.hov(&id);
            let id2 = id.clone();
            row = row.child(
                div().id(id).size(px(24.0)).rounded_full().flex_none().cursor(CursorStyle::PointingHand)
                    .border_2().border_color(if on { t.ink } else if over { t.ink3 } else { gpui::rgba(0) })
                    .p(px(2.0))
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(id2.to_string()) } else if b.hovered.as_deref() == Some(id2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                        let hex = format!("#{c:06x}");
                        b.s_accent.update(cx, |i, cx| i.set_text(&hex, cx));
                        b.set_prefs(|p| p.accent = c, cx);
                    }))
                    .child(div().size_full().rounded_full().bg(gpui::rgb(c))),
            );
        }
        row = row.child(div().w(px(92.0)).flex_none().child(self.s_field(&self.s_accent)));
        row.into_any_element()
    }

    pub(crate) fn s_section(&self, title: &str, rows: Els) -> gpui::AnyElement {
        let t = self.theme;
        // Searching: a section shows only if a row of it (or its name) matches.
        let hits = self.s_hits.replace(0);
        if !self.s_q.is_empty() && hits == 0 && !title.to_lowercase().contains(&self.s_q) {
            // Takes back the page's gap it would leave.
            return div().mt(px(-22.0)).into_any_element();
        }
        self.s_shown.set(self.s_shown.get() + 1);
        let mut body = div().rounded(px(t.r_sm + 2.0)).bg(t.hover).flex().flex_col().overflow_hidden();
        for r in rows {
            body = body.child(r);
        }
        div().flex().flex_col().gap(px(8.0))
            .child(div().px(px(6.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(title.to_uppercase()))
            .child(body)
            .into_any_element()
    }

    pub(crate) fn s_row(&self, title: &str, note: &str, control: gpui::AnyElement) -> gpui::AnyElement {
        let t = self.theme;
        if !self.s_q.is_empty() {
            if !(title.to_lowercase().contains(&self.s_q) || note.to_lowercase().contains(&self.s_q)) {
                return div().into_any_element();
            }
            self.s_hits.set(self.s_hits.get() + 1);
        }
        div().min_h(px(54.0)).px(px(16.0)).py(px(10.0)).flex().flex_wrap().items_center().gap(px(10.0)).border_b_1().border_color(t.rule)
            .child(
                div().flex_1().min_w(px(180.0)).flex().flex_col().gap(px(2.0))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(title.to_string()))
                    .children((!note.is_empty()).then(|| div().text_size(px(12.0)).text_color(t.ink3).child(note.to_string()))),
            )
            .child(control)
            .into_any_element()
    }

    pub(crate) fn s_switch(&mut self, id: &str, on: bool, cx: &mut Context<Self>, toggle: impl Fn(&mut Prefs, bool) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let id: SharedString = format!("sw_{id}").into();
        let kx = self.springs.get(&id, if on { 1.0 } else { 0.0 }, 240.0, 0.6) as f32;
        div().id(id).w(px(42.0)).h(px(24.0)).rounded_full().flex_none().relative().cursor(CursorStyle::PointingHand)
            .bg(theme::mix(t.sel, t.accent, kx))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.set_prefs(|p| toggle(p, !on), cx)))
            .child(div().absolute().top(px(3.0)).left(px(3.0 + 18.0 * kx)).size(px(18.0)).rounded_full().bg(if on { t.on_accent } else { t.ink2 }))
            .into_any_element()
    }

    /// A choice: two as a segmented control, more as a drop-down list (pills wrapped onto a second
    /// line once there were more than fit).
    pub(crate) fn s_choice(&mut self, id: &str, options: &[(String, bool)], cx: &mut Context<Self>, pick: impl Fn(&mut Prefs, usize) + Clone + 'static) -> gpui::AnyElement {
        if options.len() >= 3 {
            return self.s_dropdown(id, options, cx, pick);
        }
        let t = self.theme;
        let mut row = div().flex().flex_none().p(px(3.0)).rounded(px(t.r_sm + 3.0)).bg(t.hover).gap(px(2.0));
        for (i, (label, on)) in options.iter().enumerate() {
            let hid: SharedString = format!("{id}{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let pick = pick.clone();
            let k = self.springs.get(&format!("{id}_on{i}"), if *on { 1.0 } else { 0.0 }, 200.0, 0.6) as f32;
            row = row.child(
                div().id(hid).h(px(28.0)).px(px(14.0)).rounded(px(t.r_sm)).flex().items_center().cursor(CursorStyle::PointingHand)
                    .bg(if *on || k > 0.02 { crate::with_alpha(t.accent, t.accent.a * k.clamp(0.0, 1.0)) } else if over { t.sel } else { gpui::rgba(0) })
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

    /// A drop-down: the choice in use, and the list under it when open, drawn above the page (so no
    /// section clips it). It springs open and fades; a click anywhere else closes it.
    fn s_dropdown(&mut self, id: &str, options: &[(String, bool)], cx: &mut Context<Self>, pick: impl Fn(&mut Prefs, usize) + Clone + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let open = self.s_drop.as_deref() == Some(id);
        let v = self.springs.get(&format!("dd_{id}"), if open { 1.0 } else { 0.0 }, 260.0, 0.72) as f32;
        let current = options.iter().find(|o| o.1).map(|o| o.0.clone()).unwrap_or_default();
        let bid: SharedString = format!("{id}_btn").into();
        let bid2 = bid.clone();
        let over = self.hov(&bid);
        let key = id.to_string();
        let width = 220.0;
        let cell = self.dd_bounds.clone();
        let key2 = id.to_string();
        let button = div().id(bid).relative().w(px(width)).h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(8.0)).cursor(CursorStyle::PointingHand)
            .bg(if open { t.sel } else if over { theme::mix(t.hover, t.sel, 0.6) } else { t.hover }).border_1().border_color(if open { t.accent } else { t.edge })
            .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(bid2.to_string()) } else if b.hovered.as_deref() == Some(bid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                b.s_drop = if b.s_drop.as_deref() == Some(key.as_str()) { None } else { Some(key.clone()) };
                cx.notify();
            }))
            .child(canvas(move |b, _w, _c| { cell.borrow_mut().insert(key2.clone(), b); }, |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(current))
            .child(div().flex_none().top(px(v * 1.5)).child(crate::icons::icon(if open { "chevronUp" } else { "chevronDown" }, 14.0, if open { t.accent } else { t.ink3 }, t.accent, false, false)));
        let mut wrap = div().flex().flex_col().flex_none().child(button);
        if v > 0.01 {
            // Right under the button; above it when the window has no room below.
            let list_h = options.len() as f32 * 33.0 + 12.0;
            let at = self.dd_bounds.borrow().get(id).copied();
            let (pos, corner, drop) = match at {
                Some(b) => {
                    let (top, bottom, left) = (f32::from(b.origin.y), f32::from(b.origin.y + b.size.height), f32::from(b.origin.x));
                    if bottom + 6.0 + list_h <= self.win_h - 8.0 || top - 6.0 - list_h < 8.0 {
                        (point(px(left), px(bottom + 6.0)), Corner::TopLeft, -1.0)
                    } else {
                        (point(px(left), px(top - 6.0)), Corner::BottomLeft, 1.0)
                    }
                }
                None => (point(px(0.0), px(0.0)), Corner::TopLeft, -1.0),
            };
            let mut list = div().w(px(width)).mt(px(drop * (1.0 - v) * 10.0)).p(px(5.0)).rounded(px(t.r_sm + 4.0)).bg(crate::with_alpha(t.dialog, 0.97)).border_1().border_color(t.edge)
                .shadow_lg().opacity(crate::quick(v)).flex().flex_col().gap(px(1.0)).occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()));
            for (i, (label, on)) in options.iter().enumerate() {
                let hid: SharedString = format!("{id}_o{i}").into();
                let hid2 = hid.clone();
                let rover = self.hov(&hid);
                let tint = self.springs.get(&format!("{id}_ot{i}"), if rover { 1.0 } else { 0.0 }, 120.0, 0.0) as f32;
                let pick = pick.clone();
                // Each row comes in a moment after the one above.
                let rv = ((v * 1.25) - i as f32 * 0.04).clamp(0.0, 1.0);
                list = list.child(
                    div().id(hid).h(px(32.0)).px(px(10.0)).rounded(px(t.r_sm - 1.0)).flex().items_center().gap(px(8.0)).cursor(CursorStyle::PointingHand)
                        .bg(crate::with_alpha(t.hover, t.hover.a * tint)).opacity(rv)
                        .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                            if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                            b.s_drop = None;
                            b.set_prefs(|p| pick(p, i), cx);
                            cx.notify();
                        }))
                        .child(div().flex_1().pl(px(tint * 3.0 + (1.0 - rv) * 8.0)).text_size(px(13.0)).font_weight(if *on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).text_color(if *on { t.accent } else { t.ink }).child(label.clone()))
                        .children(on.then(|| crate::icons::icon("check", 14.0, t.accent, t.accent, false, false))),
                );
            }
            wrap = wrap.child(deferred(anchored().position(pos).anchor(corner).snap_to_window_with_margin(px(8.0)).child(list)).with_priority(2));
        }
        wrap.into_any_element()
    }

    pub(crate) fn s_button(&mut self, id: &'static str, label: &str, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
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

    pub(crate) fn s_field(&self, input: &gpui::Entity<hyprshell_gpui_kit::input::TextInput>) -> gpui::AnyElement {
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
        if let Some(id) = self.tabs.iter().find(|t| t.internal && !t.pdf && t.page == 0).map(|t| t.id) {
            self.close_tab(id, cx);
        }
        self.settings_open = false;
        self.want_page = true;
        cx.notify();
    }

    /// Settings' title, Done, and the switch between its pages.
    fn settings_header(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let done = self.s_button("s_done", "Done", cx, |b, cx| b.done(cx));
        let searching = !self.s_q.is_empty();
        let mut tabs = div().flex().p(px(3.0)).rounded(px(17.0)).bg(t.hover).gap(px(2.0));
        // (Blocking came later: its number is the last, its place is after Privacy.)
        const ORDER: [(usize, &str); 8] = [(ALL as usize, "All"), (0, "General"), (1, "Appearance"), (2, "Privacy & data"), (6, "Blocking"), (3, "Websites"), (4, "Shortcuts"), (5, "Advanced")];
        let pos_of = |p: usize| ORDER.iter().position(|(i, _)| *i == p).unwrap_or(0) as f64;
        for (i, label) in ORDER {
            let on = self.s_page as usize == i;
            // The picked one's colour comes in as the last one's goes.
            let lit = self.springs.get(&format!("s_pg_on{i}"), if on { 1.0 } else { 0.0 }, 160.0, 0.0) as f32;
            let hid: SharedString = format!("s_page{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            tabs = tabs.child(
                div().id(hid).h(px(28.0)).px(px(13.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                    .bg(if lit > 0.02 { crate::with_alpha(t.accent, lit) } else if over { t.sel } else { gpui::rgba(0) })
                    .text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(if lit > 0.5 { t.on_accent } else { t.ink })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                        if b.s_page as usize != i {
                            // The new page comes in from the side it is on, from where it was.
                            let dir = if pos_of(i) > pos_of(b.s_page as usize) { 1.0 } else { -1.0 };
                            b.springs.snap("s_pg_dir", dir);
                            b.springs.snap("s_pg_in", 0.0);
                        }
                        b.s_page = i as u8;
                        if i == 2 {
                            b.engine.send(Cmd::ListSiteData);
                        }
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        div().flex().flex_col().gap(px(14.0))
            .child(div().flex().items_center().child(div().flex_1().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Settings")).child(done))
            .child(
                div().flex().flex_wrap().items_center().gap(px(10.0))
                    .child(div().flex().flex_none().child(tabs))
                    .child(
                        div().flex_1().min_w(px(160.0)).h(px(34.0)).px(px(12.0)).rounded_full().bg(t.hover).border_1().border_color(if searching { t.accent } else { t.edge }).flex().items_center().gap(px(8.0))
                            .child(icons::icon("search", 14.0, t.ink3, t.ink3, false, false))
                            .child(div().flex_1().child(self.s_search.clone())),
                    ),
            )
            .into_any_element()
    }

    /// A small label for something that stays on this computer.
    pub(crate) fn s_local(&self, label: &str) -> gpui::AnyElement {
        let t = self.theme;
        div().h(px(24.0)).px(px(10.0)).rounded_full().flex().items_center().flex_none().bg(theme::mix(t.hover, t.accent, 0.18))
            .text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink2).child(label.to_string()).into_any_element()
    }

    /// A pill with an id of its own (a list's rows each have one).
    pub(crate) fn s_pill(&mut self, id: String, label: &str, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let hid: SharedString = id.into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        div().id(hid).h(px(28.0)).px(px(13.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
            .bg(if over { t.sel } else { t.hover }).border_1().border_color(t.edge)
            .text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    /// Privacy & data: where anything goes besides the sites you visit, tracking and cookies, security,
    /// what sites keep here, and the browser's own data (filter lists, passwords).
    fn privacy_body(&mut self, page_in: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let _t = self.theme;
        let p = self.prefs.clone();
        let pills = |labels: &[&str], at: usize| -> Vec<(String, bool)> { labels.iter().enumerate().map(|(i, l)| (l.to_string(), i == at)).collect() };
        let mut page = page_in;

        // Where your data goes.
        let search_host = web::split_uri(&p.search_template()).0;
        let lists_when = std::fs::metadata(crate::adblock::dir().join("0.txt")).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| crate::history::day_label(d.as_secs()));
        let lists_note = if !p.blocker {
            "Not fetched: ad and tracker blocking is off".to_string()
        } else {
            format!(
                "From ublockorigin.github.io, {}{}",
                if p.lists_auto { "refreshed every 5 days" } else { "only when you press Update lists now" },
                lists_when.map(|w| format!(" · last fetched {}", w.to_lowercase())).unwrap_or_default()
            )
        };
        let lists_auto = self.s_switch("lists_auto", p.lists_auto, cx, |p, on| p.lists_auto = on);
        let prefetch = self.s_switch("prefetch", p.prefetch, cx, |p, on| p.prefetch = on);
        let forms_sw = self.s_switch("forms", p.forms, cx, |p, on| p.forms = on);
        let rows = vec![
            self.s_row("The websites you visit", "Pages, and what they load. Everything below is all the browser sends or keeps besides", self.s_local("Only what you open")),
            self.s_row("Searching from the address field", &format!("What you type there that isn't an address goes to {} ({search_host}). Choose the engine under General → Search", p.search_name()), self.s_local(&p.search_name())),
            self.s_row("Ad and tracker filter lists", &lists_note, lists_auto),
            self.s_row("Address suggestions", "From your history and bookmarks. Nothing you type is sent anywhere while you type", self.s_local("On this computer")),
            self.s_row("What you type in forms", "Kept on this computer to suggest under fields like them. Never passwords, card numbers or codes, never from private tabs", forms_sw),
            self.s_row("Looking sites up ahead of time", "When you point at a link, or the first suggestion is a site, its name is looked up (DNS) so the page opens sooner. Only the site's name, to the DNS server you already use; never in a private tab", prefetch),
            self.s_row("Site icons", "Taken from the pages you open, never asked of another server", self.s_local("On this computer")),
            self.s_row("Spelling", "Checked against dictionaries on this computer", self.s_local("On this computer")),
            self.s_row("Passwords", "In your login keyring, behind your face or password", self.s_local("On this computer")),
            self.s_row("Media controls and notifications", "Shown by the desktop, through this computer only", self.s_local("On this computer")),
            self.s_row("Nothing else", "No usage statistics, crash reports, update checks or sync. The browser has no account and no server of its own", self.s_local("None")),
        ];
        page = page.child(self.s_section("Where your data goes", rows));

        // Tracking and cookies.
        let cookies = self.s_choice("p_cookies", &pills(&["Allow all", "Not from other sites", "Block all"], p.cookies as usize), cx, |p, i| p.cookies = i as u8);
        let track = self.s_switch("track", p.tracking, cx, |p, on| p.tracking = on);
        let strip = self.s_switch("strip_tracking", p.strip_tracking, cx, |p, on| p.strip_tracking = on);
        let fresh = self.s_switch("fresh", p.fresh_start, cx, |p, on| p.fresh_start = on);
        page = page.child(self.s_section("Tracking and cookies", vec![
            self.s_row("Cookies", "Sites use them to keep you signed in. \"Not from other sites\" stops most tracking across sites", cookies),
            self.s_row("Prevent cross-site tracking", "Limits what sites that follow you around can learn, and removes their data after a while", track),
            self.s_row("Start each session signed out", "Cookies and site data are cleared every time the browser opens", fresh),
            self.s_row("Remove tracking tags from addresses", "utm_source, fbclid, gclid and the like come off a link before it opens, so the site can't tell where you came from", strip),
        ]));

        // Security.
        let https = self.s_switch("https_only", p.https_only, cx, |p, on| p.https_only = on);
        let rtc = self.s_switch("webrtc", p.webrtc, cx, |p, on| p.webrtc = on);
        let gl = self.s_switch("webgl", p.webgl, cx, |p, on| p.webgl = on);
        page = page.child(self.s_section("Security", vec![
            self.s_row("HTTPS-only", "Plain HTTP addresses are opened over HTTPS. A site without it says so and offers the insecure page. A link to one sends its address unencrypted once before it is upgraded", https),
            self.s_row("Video and voice calls in pages (WebRTC)", "Needed by meeting sites. Off: they can't call, and can't use it to find out about your network", rtc),
            self.s_row("3D graphics (WebGL)", "Needed by maps and games. Off: one more way of telling browsers apart is gone", gl),
        ]));

        // What sites keep here.
        let mut stored: Els = vec![];
        match self.site_data.clone() {
            None => stored.push(self.s_row("Looking…", "", div().into_any_element())),
            Some(rows) if rows.is_empty() => stored.push(self.s_row("Nothing is stored", "No site has cookies, stored data or files kept here", div().into_any_element())),
            Some(rows) => {
                let total: u64 = rows.iter().map(|r| r.2).sum();
                let all = self.s_pill("sd_all".into(), "Remove all", cx, |b, cx| {
                    b.engine.send(Cmd::ClearData(2));
                    b.site_data = Some(vec![]);
                    b.say("Every site's data removed", cx);
                });
                stored.push(self.s_row(&format!("{} sites", rows.len()), &format!("{} in all. Removing a site's data signs you out of it", crate::downloads::size(total)), all));
                for (i, (name, kinds, bytes)) in rows.into_iter().enumerate() {
                    let n2 = name.clone();
                    let rm = self.s_pill(format!("sd_rm{i}"), "Remove", cx, move |b, cx| {
                        b.engine.send(Cmd::RemoveSiteData(n2.clone()));
                        if let Some(list) = b.site_data.as_mut() {
                            list.retain(|r| r.0 != n2);
                        }
                        cx.notify();
                    });
                    let note = if bytes > 0 { format!("{kinds} · {}", crate::downloads::size(bytes)) } else { kinds };
                    stored.push(self.s_row(&name, &note, rm));
                }
            }
        }
        page = page.child(self.s_section("Stored by websites", stored));

        // What sites may use.
        let mut perms: Els = vec![];
        let decided = self.sites.all();
        if decided.is_empty() {
            perms.push(self.s_row("No site has asked yet", "Location, notifications, the camera and microphone: a site asks first, and what you answer is kept here", div().into_any_element()));
        }
        for (i, (host, kinds)) in decided.into_iter().enumerate() {
            let words: Vec<String> = kinds.iter().map(|(k, a)| {
                let name = crate::sites::KINDS.iter().find(|x| x.0 == k).map(|x| x.1).unwrap_or(k.as_str());
                format!("{name}: {}", if *a { "allowed" } else { "blocked" })
            }).collect();
            let h2 = host.clone();
            let ks: Vec<String> = kinds.iter().map(|(k, _)| k.clone()).collect();
            let reset = self.s_pill(format!("perm_rm{i}"), "Ask again", cx, move |b, cx| {
                for k in &ks {
                    b.sites.set(&h2, k, None);
                }
                b.send_note_sites();
                cx.notify();
            });
            perms.push(self.s_row(&host, &words.join(" · "), reset));
        }
        page = page.child(self.s_section("Site permissions", perms));

        // Clearing what the browser keeps.
        let c_hist = self.s_button("c_hist", "Clear history", cx, |b, cx| {
            b.history.clear();
            crate::save_history(&b.history);
            b.say("History cleared", cx);
        });
        let c_cook = self.s_button("c_cook", "Clear cookies and site data", cx, |b, cx| {
            b.engine.send(Cmd::ClearData(0));
            b.site_data = None;
            b.engine.send(Cmd::ListSiteData);
            b.say("Cookies and site data cleared", cx);
        });
        let c_forms = self.s_button("c_forms", "Clear form entries", cx, |b, cx| {
            crate::forms::with(|l| {
                l.clear();
                crate::forms::save(l);
            });
            b.send_forms();
            b.say("Form entries cleared", cx);
        });
        let c_cache = self.s_button("c_cache", "Clear cached files", cx, |b, cx| {
            b.engine.send(Cmd::ClearData(1));
            b.say("Cached files cleared", cx);
        });
        page = page.child(self.s_section("Clear", vec![
            self.s_row("History", "Pages you have visited, for suggestions", c_hist),
            self.s_row("Cookies and site data", "You will be signed out of sites", c_cook),
            self.s_row("Cached files", "Pictures and scripts kept to load pages faster", c_cache),
            self.s_row("Form entries", "What you typed into forms, kept to suggest it again", c_forms),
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


        page
    }

    /// Settings' keyboard shortcuts, a page of their own: every action, each with as many keys as wanted.
    fn shortcuts_body(&mut self, page_in: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let mut page = page_in;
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


        page
    }

    /// Settings: the page of the tab picked, or, while something is typed in its search, every
    /// setting whose name or note has it, from all of them.
    pub fn settings_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let q = self.s_search.read(cx).text().trim().to_lowercase();
        self.s_q = q.clone();
        self.s_hits.set(0);
        self.s_shown.set(0);
        let header = self.settings_header(cx);
        let outer = div().w_full().max_w(px(760.0)).flex().flex_col().gap(px(22.0)).px(px(28.0)).py(px(24.0)).child(header);
        let page = div().w_full().flex().flex_col().gap(px(22.0));
        // A search looks in the page in view only.
        let mut page = match self.s_page {
            // All: every page's settings, one after another (a search looks through them all).
            ALL => {
                let p = self.general_body(page, cx);
                let p = self.privacy_body(p, cx);
                let p = self.blocking_body(p, cx);
                self.shortcuts_body(p, cx)
            }
            2 => self.privacy_body(page, cx),
            6 => self.blocking_body(page, cx),
            4 => self.shortcuts_body(page, cx),
            _ => self.general_body(page, cx),
        };
        if !q.is_empty() && self.s_shown.get() == 0 {
            page = page.child(div().py(px(40.0)).flex().justify_center().text_size(px(13.0)).text_color(t.ink3).child(if self.s_page == ALL { "No setting matches." } else { "Nothing on this page matches." }));
        }
        // A page picked: it slides in a little from its side and fades up.
        let inn = if self.springs.value("s_pg_dir") == 0.0 { 1.0 } else { self.springs.get("s_pg_in", 1.0, 260.0, 0.85) as f32 };
        let dir = self.springs.value("s_pg_dir") as f32;
        let page = outer.child(page.relative().left(px((1.0 - inn) * 28.0 * dir)).opacity(crate::quick(inn)));
        let v = self.springs.enter("e:settings", 200.0, 0.65) as f32;
        div().id("settings_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(t.ground).opacity(crate::quick(v)).overflow_y_scroll().occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| {
                if b.s_drop.take().is_some() {
                    cx.notify();
                }
            }))
            .child(page.mx_auto().flex_none()).into_any_element()
    }

    /// The blocker's dashboard: on or off, the filter lists (uBlock Origin's, the optional ones, your
    /// own by address), your own rules, and the sites it is told to treat differently.
    fn blocking_body(&mut self, page_in: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.prefs.clone();
        let mut page = page_in;
        let blk = self.s_switch("blk", p.blocker, cx, |p, on| p.blocker = on);
        let upd = self.s_button("blk_upd", "Update lists now", cx, |b, cx| {
            b.start_blocker(true);
            b.blocker_asked_reload = true;
            b.say("Updating the filter lists…", cx);
        });
        let auto = self.s_switch("lists_auto2", p.lists_auto, cx, |p, on| p.lists_auto = on);
        let rules = std::fs::read_to_string(crate::adblock::dir().join("compiled")).ok().and_then(|t| t.trim().parse::<usize>().ok());
        let note = match rules {
            Some(n) if n >= 124_000 => format!("{n} rules in use: WebKit holds no more, so some of the lists' rules are left out. Fewer lists keeps them all"),
            Some(n) => format!("{n} rules in use, from the lists below and your filters"),
            None => "Lists are downloaded the first time it is on".to_string(),
        };
        page = page.child(self.s_section("Content blocking", vec![
            self.s_row("Block ads and trackers", "Stops advertising and tracking requests, and hides ad boxes. The shield in the address field has the switches for each site", blk),
            self.s_row("Rules", &note, upd),
            self.s_row("Refresh the lists by themselves", "Every 5 days, from where each list comes from. Off: only when you press Update lists now", auto),
        ]));

        // The lists.
        let mut rows: Els = vec![];
        for (i, (name, url)) in crate::adblock::LISTS.iter().enumerate() {
            let on = !p.lists_off.iter().any(|x| x == name);
            let n = name.to_string();
            let sw = self.s_switch(&format!("bl_{i}"), on, cx, move |p, on| {
                p.lists_off.retain(|x| *x != n);
                if !on {
                    p.lists_off.push(n.clone());
                }
            });
            rows.push(self.s_row(name, &format!("Built in · {}", crate::web::split_uri(url).0), sw));
        }
        for (i, (name, _url, what)) in crate::adblock::EXTRA.iter().enumerate() {
            let on = p.lists_on.iter().any(|x| x == name);
            let n = name.to_string();
            let sw = self.s_switch(&format!("bx_{i}"), on, cx, move |p, on| {
                p.lists_on.retain(|x| *x != n);
                if on {
                    p.lists_on.push(n.clone());
                }
            });
            rows.push(self.s_row(name, what, sw));
        }
        for (i, url) in p.lists_custom.iter().enumerate() {
            let u = url.clone();
            let rm = self.s_pill(format!("bc_rm{i}"), "Remove", cx, move |b, cx| {
                let u = u.clone();
                b.set_prefs(move |p| p.lists_custom.retain(|x| *x != u), cx);
            });
            rows.push(self.s_row(url, "Your own list, by address", rm));
        }
        let add = self.s_pill("bc_add".into(), "Add", cx, |b, cx| b.add_custom_list(cx));
        rows.push(self.s_row("Add a list", "The address of a filter list in uBlock Origin's or Adblock Plus's format", div().flex().items_center().gap(px(8.0)).child(self.s_field(&self.s_list)).child(add).into_any_element()));
        page = page.child(self.s_section("Filter lists", rows));

        // Your own rules.
        let mine = crate::adblock::my_filters();
        let mut rows: Els = vec![];
        for (i, rule) in mine.iter().enumerate() {
            let r = rule.clone();
            let rm = self.s_pill(format!("mf_rm{i}"), "Remove", cx, move |b, cx| {
                let mut m = crate::adblock::my_filters();
                m.retain(|x| *x != r);
                crate::adblock::set_my_filters(&m);
                b.start_blocker(false);
                cx.notify();
            });
            let what = if rule.contains("##") { "Hides what it names" } else if rule.starts_with("@@") { "Lets it through" } else { "Blocks requests to it" };
            rows.push(self.s_row(rule, what, rm));
        }
        let add = self.s_pill("mf_add".into(), "Add", cx, |b, cx| b.add_my_filter(cx));
        rows.push(self.s_row("Add a rule", "example.com##.ad-box hides a box · ||ads.example.com^ blocks a server · @@||example.com^ lets a site through. Block an element (in the shield) writes these for you", div().flex().items_center().gap(px(8.0)).child(self.s_field(&self.s_rule)).child(add).into_any_element()));
        page = page.child(self.s_section("My filters", rows));

        // Sites treated differently.
        let mut sites: Vec<String> = vec![];
        for v in [&p.block_off, &p.cosmetic_off, &p.block_popups, &p.block_media, &p.block_fonts, &p.no_script] {
            for s in v {
                if !sites.contains(s) {
                    sites.push(s.clone());
                }
            }
        }
        sites.sort();
        let mut rows: Els = vec![];
        if sites.is_empty() {
            rows.push(self.s_row("None yet", "Turn blocking off for a site, or one of its switches on, with the shield in the address field", div().into_any_element()));
        }
        for (i, site) in sites.iter().enumerate() {
            let has = |v: &Vec<String>| v.contains(site);
            let mut words = vec![];
            if has(&p.block_off) { words.push("blocking off"); }
            if has(&p.block_popups) { words.push("no pop-ups"); }
            if has(&p.block_media) { words.push("no media"); }
            if has(&p.cosmetic_off) { words.push("no element hiding"); }
            if has(&p.block_fonts) { words.push("no downloaded fonts"); }
            if has(&p.no_script) { words.push("no JavaScript"); }
            let s2 = site.clone();
            let rm = self.s_pill(format!("bs_rm{i}"), "Reset", cx, move |b, cx| {
                let s = s2.clone();
                b.set_prefs(move |p| {
                    for v in [&mut p.block_off, &mut p.cosmetic_off, &mut p.block_popups, &mut p.block_media, &mut p.block_fonts, &mut p.no_script] {
                        v.retain(|x| *x != s);
                    }
                }, cx);
            });
            let mut w = words.join(", ");
            if let Some(c) = w.get_mut(0..1) { c.make_ascii_uppercase(); }
            rows.push(self.s_row(site, &w, rm));
        }
        page.child(self.s_section("Sites", rows))
    }

    pub fn add_custom_list(&mut self, cx: &mut Context<Self>) {
        let url = self.s_list.read(cx).text().trim().to_string();
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            self.say("A list's address starts with https://", cx);
            return;
        }
        self.s_list.update(cx, |i, cx| i.set_text("", cx));
        let u = url.clone();
        self.set_prefs(move |p| if !p.lists_custom.contains(&u) { p.lists_custom.push(u.clone()) }, cx);
        self.say("Fetching the list…", cx);
    }

    pub fn add_my_filter(&mut self, cx: &mut Context<Self>) {
        let rule = self.s_rule.read(cx).text().trim().to_string();
        if rule.is_empty() || rule.starts_with('!') {
            return;
        }
        self.s_rule.update(cx, |i, cx| i.set_text("", cx));
        let mut m = crate::adblock::my_filters();
        if !m.contains(&rule) {
            m.push(rule);
            crate::adblock::set_my_filters(&m);
            self.start_blocker(false);
        }
        cx.notify();
    }

    /// Settings, on one of its pages ("Content blocking": the blocker's).
    pub fn open_settings_at(&mut self, what: &str, cx: &mut Context<Self>) {
        self.open_settings_tab(cx);
        self.s_page = match what {
            "Content blocking" => 6,
            _ => 0,
        };
        cx.notify();
    }

    /// A picture for the start page, from the file chooser.
    fn pick_start_picture(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
        std::thread::spawn(move || {
            let out = std::process::Command::new(crate::engine::shell_app("hyprshell-files")).arg("--pick").output().ok().filter(|o| o.status.success());
            let _ = tx.send(out.and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.trim().to_string())).filter(|p| !p.is_empty()));
        });
        cx.spawn(async move |this, cx| {
            let path = rx.await.ok().flatten();
            let _ = this.update(cx, |b, cx| match path {
                Some(p) if image::open(&p).is_ok() => b.set_prefs(|pr| pr.nt_image = p, cx),
                Some(_) => b.say("That isn't a picture the browser can open", cx),
                None => {}
            });
        })
        .detach();
    }

    /// Whether page `pg`'s settings show: in view, or every page's under All.
    fn s_show(&self, pg: u8) -> bool {
        self.s_page == pg || self.s_page == ALL
    }

    fn general_body(&mut self, page_in: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let t = self.theme;
        let p = self.prefs.clone();
        let pills = |labels: &[&str], at: usize| -> Vec<(String, bool)> { labels.iter().enumerate().map(|(i, l)| (l.to_string(), i == at)).collect() };
        let mut page = page_in;

        // Browser style.
        let cards = self.style_cards(cx);
        if self.s_show(1) {
            page = page.child(self.s_section("Browser style", vec![cards]));
        }
        if self.s_show(1) {
            let neutral = self.s_switch("neutral", p.neutral, cx, |p, on| p.neutral = on);
            page = page.child(self.s_section("Look", vec![self.s_row(
                "Shell-neutral",
                "No accent colour and no bead: greys only, so it sits as well under any desktop as under this shell",
                neutral,
            )]));
        }
        if self.s_show(1) && !p.neutral {
            let own = self.s_switch("accent_own", p.accent_own, cx, |p, on| p.accent_own = on);
            let mut rows = vec![self.s_row("Use an accent colour of its own", if p.accent_own { "Instead of the one your shell or desktop gives" } else { "Off: it follows your shell or desktop, changing when it does" }, own)];
            if p.accent_own {
                let picker = self.accent_picker(cx);
                rows.push(self.s_row("Colour", "Pick one, or type it as #rrggbb", picker));
            }
            page = page.child(self.s_section("Accent colour", rows));
        }

        // General.
        let start = self.s_choice("g_start", &pills(&["Last session", "Home page", "New tab"], p.on_start as usize), cx, |p, i| p.on_start = i as u8);
        const SLEEP: [u32; 6] = [0, 5, 15, 30, 60, 120];
        let cur_sleep = SLEEP.iter().position(|m| *m == p.sleep_after).unwrap_or(3);
        let sleep = self.s_choice("g_sleep", &pills(&["Never", "After 5 minutes", "After 15 minutes", "After 30 minutes", "After an hour", "After two hours"], cur_sleep), cx, |p, i| p.sleep_after = SLEEP[i]);
        let pressure = self.s_switch("sleep_pressure", p.sleep_pressure, cx, |p, on| p.sleep_pressure = on);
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
        if self.s_show(0) { page = page.child(self.s_section("General", vec![
            self.s_row("When the browser opens", "", start),
            self.s_row("New tabs open with", "", newtab),
            self.s_row("Put unused tabs to sleep", "A tab you haven't looked at stops running and frees its memory; it comes back, with its history, when you return. Pinned and private tabs, and pages with a form filled in, something playing or a call, stay awake", sleep),
            self.s_row("Sleep sooner when memory is short", "With little memory free, the tabs longest unseen go first (when sleeping is on)", pressure),
            self.s_row("Home page", "Used by the choices above; an address", self.s_field(&self.s_home)),
            self.s_row("Downloads go to", &format!("Empty is {}", Prefs::default().downloads_dir()), self.s_field(&self.s_dir)),
        ])); }
        if self.s_show(0) {
            let imp = self.import_section(cx);
            page = page.child(imp);
        }

        if self.s_show(0) && !p.awake_sites.is_empty() {
            let mut rows = vec![];
            for site in p.awake_sites.clone() {
                let s = site.clone();
                let pill = self.s_pill(format!("awake_{site}"), "Remove", cx, move |b, cx| {
                    let s = s.clone();
                    b.set_prefs(move |p| p.awake_sites.retain(|x| *x != s), cx);
                });
                rows.push(self.s_row(&site, "Its tabs never sleep", pill));
            }
            page = page.child(self.s_section("Always awake", rows));
        }
        if self.s_show(0) {
            let tr = self.translation_section(cx);
            page = page.child(tr);
        }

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
        if self.s_show(0) {
            page = page.child(self.s_section("Search", rows));
        }

        // Quick search: its switch and its keys (bound in Hyprland, see hyprbind.rs).
        if self.s_show(0) {
            let qs = self.s_switch("qs_on", p.quick_on, cx, |p, on| p.quick_on = on);
            let capturing = self.capture == Some("quick_search");
            let label = if capturing { "Press the keys…".to_string() } else { crate::hyprbind::pretty(&p.quick_key) };
            let over = self.hov("qs_key");
            let keyb = div().id("qs_key").h(px(32.0)).px(px(16.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                .bg(if capturing { t.accent } else if over { t.sel } else { t.hover }).border_1().border_color(t.edge)
                .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if capturing { t.on_accent } else { t.ink })
                .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some("qs_key".into()) } else if b.hov("qs_key") { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(|b, _e: &ClickEvent, w, cx| {
                    b.capture = if b.capture == Some("quick_search") { None } else { Some("quick_search") };
                    // The keys come to the window, not to a field.
                    b.focus.focus(w);
                    cx.notify();
                }))
                .child(label)
                .into_any_element();
            let note = if !crate::hyprbind::on_hyprland() {
                format!("Not on Hyprland: give this command a key in your desktop's settings: {}", crate::hyprbind::command())
            } else if !crate::hyprbind::loader_present() {
                "Hyprland's config doesn't read browser.lua, so the keys last until it reloads".to_string()
            } else if capturing {
                "With Super, Ctrl or Alt. Esc cancels".to_string()
            } else {
                "Click, then press the keys you want".to_string()
            };
            page = page.child(self.s_section("Quick search", vec![
                self.s_row("Open quick search from anywhere", "Your tabs, bookmarks and history, searched over whatever is on screen", qs),
                self.s_row("Shortcut", &note, keyb),
            ]));
        }

        // Appearance.
        let theme_c = self.s_choice("a_theme", &pills(&["Like the system", "Light", "Dark"], p.page_theme as usize), cx, |p, i| p.page_theme = i as u8);
        let zooms = [80u32, 90, 100, 110, 125, 150, 200];
        let zlabels: Vec<(String, bool)> = zooms.iter().map(|z| (format!("{z}%"), *z == p.zoom)).collect();
        let zoom = self.s_choice("a_zoom", &zlabels, cx, move |p, i| p.zoom = zooms[i]);
        let fonts = [0u32, 10, 12, 14, 16, 20];
        let flabels: Vec<(String, bool)> = fonts.iter().map(|f| (if *f == 0 { "Off".to_string() } else { format!("{f} px") }, *f == p.min_font)).collect();
        let minf = self.s_choice("a_font", &flabels, cx, move |p, i| p.min_font = fonts[i]);
        let full_sw = self.s_switch("full_addr", p.full_address, cx, |p, on| p.full_address = on);
        let full_addr = self.s_row("Show the whole address", "Off: only the site's name, as Safari has it", full_sw);
        let cust = self.s_pill("tb_cust".into(), "Customize…", cx, |b, cx| b.start_customizing(cx));
        if self.s_show(1) { page = page.child(self.s_section("Tabs and bars", vec![
            self.s_row("Tabs", "A bar under the toolbar, or a sidebar", lay),
            self.s_row("Bookmarks bar", "Your bookmarks under the tabs, once you have some", bkbar),
            full_addr,
            self.s_row("Toolbar", "Its buttons and their order; also from right-clicking the toolbar", cust),
        ])); }
        if self.s_show(1) {
            let bg = self.s_choice("nt_bg", &pills(&["Plain", "Accent glow", "Picture"], p.nt_bg as usize), cx, |p, i| p.nt_bg = i as u8);
            let clock = self.s_switch("nt_clock", p.nt_clock, cx, |p, on| p.nt_clock = on);
            let greet = self.s_switch("nt_greet", p.nt_greeting, cx, |p, on| p.nt_greeting = on);
            let search = self.s_switch("nt_search", p.nt_search, cx, |p, on| p.nt_search = on);
            let tiles = self.s_choice("nt_tiles", &pills(&["None", "Favourites", "Favourites and most visited"], p.nt_tiles as usize), cx, |p, i| p.nt_tiles = i as u8);
            const COUNTS: [u8; 4] = [6, 8, 12, 18];
            let counts: Vec<(String, bool)> = COUNTS.iter().map(|n| (n.to_string(), *n == p.nt_count)).collect();
            let count = self.s_choice("nt_count", &counts, cx, move |p, i| p.nt_count = COUNTS[i]);
            let mut rows = vec![self.s_row("Background", "Behind the clock and the search field", bg)];
            if p.nt_bg == 2 {
                let choose = self.s_pill("nt_pick".into(), "Choose…", cx, |b, cx| b.pick_start_picture(cx));
                let mut ctl = div().flex().gap(px(6.0)).child(choose);
                if !p.nt_image.is_empty() {
                    ctl = ctl.child(self.s_pill("nt_wall".into(), "Use the wallpaper", cx, |b, cx| b.set_prefs(|p| p.nt_image.clear(), cx)));
                }
                let note = if p.nt_image.is_empty() {
                    "Your shell's wallpaper".to_string()
                } else {
                    std::path::Path::new(&p.nt_image).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
                };
                rows.push(self.s_row("Picture", &note, ctl.into_any_element()));
            }
            rows.push(self.s_row("Clock", "The time, large", clock));
            rows.push(self.s_row("Greeting", "Good morning or evening, with your name and the date", greet));
            rows.push(self.s_row("Search field", "Search or go to an address from the page itself", search));
            rows.push(self.s_row("Sites", "Tiles for the sites you go to", tiles));
            if p.nt_tiles > 0 {
                rows.push(self.s_row("How many sites", "At most", count));
            }
            page = page.child(self.s_section("New tab page", rows));
        }
        if self.s_show(1) { page = page.child(self.s_section("Websites' look", vec![
            self.s_row("Websites look", "Sites that offer a dark and a light design follow this", theme_c),
            self.s_row("Page zoom", "For pages you open from now on; Ctrl + and − change one tab", zoom),
            self.s_row("Smallest text", "Text smaller than this is made larger", minf),
        ])); }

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
        if self.s_show(3) { page = page.child(self.s_section("What websites may do", vec![
            self.s_row("JavaScript", "Most sites need it to work", js),
            self.s_row("Load images", "", img),
            self.s_row("Block pop-up windows", "Pages can only open a window when you click", pop),
            self.s_row("Play videos and sound by themselves", "Off: a page has to wait for you to press play", auto),
            self.s_row("Check spelling as you type", &spell_note, spell),
        ])); }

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
        let gpu = self.s_switch("gpu_draw", p.gpu_draw, cx, |p, on| p.gpu_draw = on);
        let hwv = self.s_switch("hw_video", p.hw_video, cx, |p, on| p.hw_video = on);
        let restart = |now: bool, set: bool| if now == set { "" } else { " (after the browser is restarted)" };
        let gpu_note = format!("Pages are drawn by the graphics card. Off: by the processor, slower and warmer, for a card that draws wrongly{}", restart(crate::gpu_at_start().0, p.gpu_draw));
        let hwv_note = format!("Videos are decoded by the graphics card, which saves battery. Off: by the processor{}", restart(crate::gpu_at_start().1, p.hw_video));
        if self.s_show(5) { page = page.child(self.s_section("Graphics", vec![
            self.s_row("Hardware acceleration", &gpu_note, gpu),
            self.s_row("Hardware video decoding", &hwv_note, hwv),
        ])); }
        if self.s_show(5) { page = page.child(self.s_section("Advanced", vec![
            self.s_row("Identify as", "Some sites send a different page to a browser they do not know", agent),
            self.s_row("Developer tools", "Adds Inspect element to the right-click menu", dev),
            self.s_row("Inspector in the browser's own style", "Elements, Console and Network drawn here; off is WebKit's own inspector, with every panel", native),
            self.s_row("Start over", "Put every setting back as it was", reset),
        ])); }

        page
    }
}

use crate::web;
