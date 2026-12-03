//! The blocker's own button in the address field, and its panel (as uBlock Origin's popup has it): on
//! or off for the site, what it stopped on the page and from where, the site's switches (pop-ups,
//! media, element hiding, fonts, JavaScript), the element picker, and the way to the lists and rules.

use crate::engine::Cmd;
use crate::prefs::Prefs;
use crate::{adblock, icons, quick, web, with_alpha, Browser, BAR_H};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent, SharedString};
use std::time::Duration;

/// A site's switches: the list it is kept in, its glyph, its short name, and what it does.
type Field = fn(&mut Prefs) -> &mut Vec<String>;
const SWITCHES: &[(Field, &str, &str, &str)] = &[
    (|p| &mut p.block_popups, "popup", "Pop-ups", "No pop-up windows open from this site"),
    (|p| &mut p.block_media, "film", "Media", "No video or audio loads on this site"),
    (|p| &mut p.cosmetic_off, "eyeOff", "No hiding", "Ad boxes are not hidden here (for a page that breaks)"),
    (|p| &mut p.block_fonts, "fontType", "Fonts", "No downloaded fonts: the system's are used"),
    (|p| &mut p.no_script, "code", "JavaScript", "No scripts run on this site"),
];

/// The name a site's switches are kept under: its host, without "www." or a port.
pub fn site_key(uri: &str) -> String {
    let host = web::split_uri(uri).0;
    let host = if host.starts_with('[') { host } else { host.split(':').next().unwrap_or("").to_string() };
    host.strip_prefix("www.").unwrap_or(&host).to_ascii_lowercase()
}

/// A request's host, for the list of where blocked requests went.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let h = rest.split(['/', '?', '#']).next().unwrap_or("");
    let h = h.rsplit_once('@').map(|x| x.1).unwrap_or(h);
    h.split(':').next().unwrap_or("").to_string()
}

impl Browser {
    pub fn toggle_shield(&mut self, cx: &mut Context<Self>) {
        if self.scrim_closed.elapsed() < Duration::from_millis(300) {
            return;
        }
        self.shield_open = !self.shield_open;
        self.shield_changed = false;
        cx.notify();
    }

    /// What the button shows: how many requests were stopped on the page (none when blocking is off there).
    pub fn shield_count(&self) -> Option<usize> {
        let tab = self.tabs.iter().find(|x| x.id == self.current)?;
        if !self.prefs.blocker || self.prefs.block_off.contains(&site_key(&tab.uri)) || tab.blocked.is_empty() {
            return None;
        }
        Some(tab.blocked.len())
    }

    /// Blocking for the site: on or off (kept as the site's name, as the panel of the site has it).
    fn shield_site_off(&self, site: &str) -> bool {
        self.prefs.block_off.iter().any(|s| s == site || site.strip_prefix("www.") == Some(s.as_str()) || format!("www.{site}") == *s)
    }

    pub fn pick_element(&mut self, cx: &mut Context<Self>) {
        self.pick_element_at(None, cx);
    }

    /// The picker, started on the element at `at` (in the page, CSS pixels) when given.
    pub fn pick_element_at(&mut self, at: Option<(f32, f32)>, cx: &mut Context<Self>) {
        self.shield_open = false;
        let a = self.theme.accent;
        let hex = format!("#{:02x}{:02x}{:02x}", (a.r * 255.0) as u8, (a.g * 255.0) as u8, (a.b * 255.0) as u8);
        self.engine.send(Cmd::PickElement(self.current, hex, at));
        self.say(if at.is_some() { "Enter or click to block it · ↑↓ wider/narrower · Esc to stop" } else { "Click what to block · Esc to stop" }, cx);
        cx.notify();
    }

    /// The picker's answer: a rule of your own, for this site, kept with your filters.
    pub fn picked(&mut self, id: u64, selector: Option<String>, cx: &mut Context<Self>) {
        let Some(sel) = selector else { return };
        let Some(uri) = self.tabs.iter().find(|x| x.id == id).map(|x| x.uri.clone()) else { return };
        let site = site_key(&uri);
        if site.is_empty() {
            return;
        }
        let rule = format!("{site}##{sel}");
        let mut mine = adblock::my_filters();
        if !mine.contains(&rule) {
            mine.push(rule);
            adblock::set_my_filters(&mine);
        }
        self.start_blocker(false);
        self.say(&format!("Blocked on {site}. Undo it under Settings, My filters"), cx);
    }

    fn shield_switch(&mut self, i: usize, site: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let (field, glyph, label, _) = SWITCHES[i];
        let mut p = self.prefs.clone();
        let on = field(&mut p).iter().any(|s| s == site);
        let id: SharedString = format!("sh_sw{i}").into();
        let over = self.hov(&id);
        let s2 = site.to_string();
        let id2 = id.clone();
        div().id(id).flex_1().h(px(54.0)).rounded(px(t.r_sm.min(12.0))).flex().flex_col().items_center().justify_center().gap(px(4.0)).cursor(CursorStyle::PointingHand)
            .bg(if on { with_alpha(t.accent, 0.18) } else if over { t.hover } else { gpui::rgba(0) })
            .when(on, |d| d.border_1().border_color(with_alpha(t.accent, 0.55)))
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(id2.to_string()) } else if b.hov(&id2) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                let s = s2.clone();
                b.set_prefs(move |p| {
                    let v = field(p);
                    if let Some(k) = v.iter().position(|x| *x == s) {
                        v.remove(k);
                    } else {
                        v.push(s.clone());
                    }
                }, cx);
                b.shield_changed = true;
                cx.notify();
            }))
            .child(icons::icon(glyph, 17.0, if on { t.accent } else { t.ink2 }, t.accent, false, false))
            .child(div().text_size(px(10.5)).font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).text_color(if on { t.accent } else { t.ink2 }).child(label))
            .into_any_element()
    }

    fn shield_action(&mut self, id: &'static str, glyph: &str, label: &str, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let over = self.hov(id);
        div().id(id).h(px(36.0)).px(px(12.0)).rounded(px(t.r_sm.min(12.0))).flex().items_center().gap(px(10.0)).cursor(CursorStyle::PointingHand)
            .bg(if over { t.hover } else { gpui::rgba(0) })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(icons::icon(glyph, 15.0, t.ink2, t.accent, false, false))
            .child(div().text_size(px(13.0)).text_color(t.ink).child(label.to_string()))
            .into_any_element()
    }

    pub fn shield_view(&mut self, ww: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let v = self.springs.enter("e:shield", 210.0, 0.65) as f32;
        let (uri, blocked) = self.tabs.iter().find(|x| x.id == self.current).map(|x| (x.uri.clone(), x.blocked.clone())).unwrap_or_default();
        let site = site_key(&uri);
        let everywhere = self.prefs.blocker;
        let off_here = self.shield_site_off(&site);
        let on = everywhere && !off_here;
        let rr = (t.r_sm + 8.0).min(18.0);

        // The site, and the switch for it.
        let power_over = self.hov("sh_power");
        let s2 = site.clone();
        let power = div().id("sh_power").size(px(44.0)).flex_none().rounded_full().flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
            .bg(if on { t.accent } else if power_over { t.sel } else { t.hover })
            .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                if *h { b.hovered = Some("sh_power".into()) } else if b.hov("sh_power") { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                let s = s2.clone();
                if !b.prefs.blocker {
                    b.set_prefs(|p| p.blocker = true, cx);
                } else if b.shield_site_off(&s) {
                    b.set_prefs(move |p| p.block_off.retain(|x| *x != s && *x != format!("www.{s}")), cx);
                } else {
                    b.set_prefs(move |p| p.block_off.push(s.clone()), cx);
                }
                b.shield_changed = true;
                cx.notify();
            }))
            .child(icons::icon("power", 20.0, if on { t.on_accent } else { t.ink2 }, if on { t.on_accent } else { t.ink2 }, false, false));
        let state = if !everywhere { "Blocking is off everywhere" } else if off_here { "Off on this site" } else { "Blocking ads and trackers" };
        let head = div().flex().items_center().gap(px(12.0)).px(px(10.0)).pt(px(8.0)).pb(px(10.0))
            .child(
                div().flex_1().min_w_0().flex().flex_col().gap(px(1.0))
                    .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).overflow_hidden().whitespace_nowrap().text_ellipsis().child(if site.is_empty() { "This page".to_string() } else { site.clone() }))
                    .child(div().text_size(px(12.0)).text_color(if on { t.accent } else { t.ink3 }).child(state)),
            )
            .child(power);

        // What was stopped, and where it was going.
        let mut by_host: Vec<(String, usize)> = vec![];
        for u in &blocked {
            let h = host_of(u);
            match by_host.iter_mut().find(|x| x.0 == h) {
                Some(x) => x.1 += 1,
                None => by_host.push((h, 1)),
            }
        }
        by_host.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let n = if on { blocked.len() } else { 0 };
        let mut stats = div().flex().flex_col().px(px(10.0)).pb(px(8.0))
            .child(
                div().flex().items_end().gap(px(8.0))
                    .child(div().text_size(px(26.0)).font_weight(FontWeight::BOLD).text_color(if n > 0 { t.ink } else { t.ink3 }).child(format!("{n}")))
                    .child(div().pb(px(5.0)).text_size(px(12.5)).text_color(t.ink2).child(match (n, by_host.len()) {
                        (1, _) => "request blocked on this page".to_string(),
                        (_, 1) => "requests blocked, to 1 site".to_string(),
                        (_, k) if n > 0 => format!("requests blocked, to {k} sites"),
                        _ => "requests blocked on this page".to_string(),
                    })),
            );
        if on {
            for (h, k) in by_host.iter().take(6) {
                stats = stats.child(
                    div().h(px(22.0)).flex().items_center().gap(px(8.0))
                        .child(div().size(px(5.0)).rounded_full().bg(t.accent).flex_none())
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink2).child(h.clone()))
                        .child(div().text_size(px(12.0)).text_color(t.ink3).child(format!("{k}"))),
                );
            }
            if by_host.len() > 6 {
                stats = stats.child(div().h(px(20.0)).pl(px(13.0)).text_size(px(11.5)).text_color(t.ink3).child(format!("and {} more", by_host.len() - 6)));
            }
        }

        // The site's switches; the one under the pointer says what it does.
        let mut row = div().flex().gap(px(4.0)).px(px(4.0));
        for i in 0..SWITCHES.len() {
            row = row.child(self.shield_switch(i, &site, cx));
        }
        let what = (0..SWITCHES.len()).find(|i| self.hov(&format!("sh_sw{i}"))).map(|i| SWITCHES[i].3).unwrap_or("Switches for this site only");
        let switches = div().flex().flex_col().gap(px(6.0)).py(px(6.0))
            .child(row)
            .child(div().px(px(10.0)).h(px(16.0)).text_size(px(11.5)).text_color(t.ink3).child(what));

        let changed = self.shield_changed;
        let cid = self.current;
        let reload_over = self.hov("sh_reload");
        let reload = changed.then(|| {
            div().id("sh_reload").mx(px(6.0)).mb(px(4.0)).h(px(34.0)).rounded_full().flex().items_center().justify_center().gap(px(8.0)).cursor(CursorStyle::PointingHand)
                .bg(if reload_over { with_alpha(t.accent, 0.85) } else { t.accent })
                .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some("sh_reload".into()) } else if b.hov("sh_reload") { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                    b.engine.send(Cmd::Reload(cid));
                    b.shield_open = false;
                    cx.notify();
                }))
                .child(icons::icon("rotateCw", 14.0, t.on_accent, t.on_accent, false, false))
                .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent).child("Reload to apply"))
        });
        let pick = self.shield_action("sh_pick", "crosshair", "Block an element…", cx, |b, cx| b.pick_element(cx));
        let lists = self.shield_action("sh_lists", "settings", "Filter lists and my filters", cx, |b, cx| {
            b.shield_open = false;
            b.open_settings_at("Content blocking", cx);
        });
        let web_page = uri.starts_with("http");
        let col = div().flex().flex_col()
            .child(head)
            .child(div().h(px(1.0)).mx(px(10.0)).bg(t.rule))
            .child(stats)
            .child(div().h(px(1.0)).mx(px(10.0)).bg(t.rule))
            .child(switches)
            .children(reload)
            .child(div().h(px(1.0)).mx(px(10.0)).mb(px(4.0)).bg(t.rule))
            .children((web_page && on).then_some(pick))
            .child(lists);

        let w = 340.0;
        let b = self.shield_btn.get();
        let (left, top) = if f32::from(b.size.width) > 0.0 {
            ((f32::from(b.origin.x) + f32::from(b.size.width) / 2.0 - w / 2.0).clamp(8.0, (ww - w - 8.0).max(8.0)), f32::from(b.origin.y) + f32::from(b.size.height) + 8.0)
        } else {
            ((ww - w - 60.0).max(8.0), BAR_H - 6.0)
        };
        let m = div().absolute().left(px(left)).top(px(top + (1.0 - v) * 10.0)).w(px(w)).opacity(quick(v)).rounded(px(rr)).bg(t.dialog).border_1().border_color(with_alpha(t.ink, 0.12)).shadow_lg().p(px(6.0)).occlude()
            .child(crate::accent_edge(&t, rr))
            .child(col);
        div().id("sh_scrim").absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.shield_open = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.shield_open = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .child(m)
            .into_any_element()
    }
}
