//! Every tab at once: a grid of what each one shows, a search over their titles and addresses,
//! tabs closed lately to bring back, duplicates closed in one go; and tabs put to sleep when they
//! have not been looked at for a while (nothing of them runs until they are shown again).

use crate::engine::Cmd;
use crate::{icons, now_secs, quick, web, Browser};
use gpui::{div, img, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, ObjectFit, SharedString};
use std::time::Duration;

impl Browser {
    pub fn open_overview(&mut self, cx: &mut Context<Self>) {
        self.ov_search.update(cx, |i, cx| i.set_text("", cx));
        self.ov_open = true;
        self.want_ov_focus = true;
        self.gear = false;
        cx.notify();
    }

    pub fn close_overview(&mut self, cx: &mut Context<Self>) {
        self.ov_open = false;
        self.want_page = true;
        cx.notify();
    }

    /// The last tab closed, back where it was.
    pub fn reopen_closed(&mut self, cx: &mut Context<Self>) {
        match crate::closed_pop() {
            Some(crate::Closed::Tab(u)) => {
                self.closed.retain(|(x, _, _)| *x != u);
                self.new_tab(Some(u), cx);
            }
            Some(crate::Closed::Page(k)) => self.open_page_tab(k, cx),
            Some(crate::Closed::Window(urls)) => {
                cx.defer(move |cx| crate::windows::open(crate::windows::Init::Fresh(urls, false), cx));
            }
            None => {}
        }
    }

    /// Tabs showing the same page as one before them go (a pinned or the current one is kept).
    pub fn duplicates(&self) -> Vec<u64> {
        let mut keep: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
        let key = |u: &str| u.split('#').next().unwrap_or(u).trim_end_matches('/').to_string();
        // Pinned and current tabs are seen first, so they are the ones kept.
        let mut order: Vec<&crate::Tab> = self.tabs.iter().filter(|t| !t.internal && !web::is_newtab(&t.uri) && !t.uri.is_empty()).collect();
        order.sort_by_key(|t| (!t.pinned, t.id != self.current));
        let mut out = vec![];
        for t in order {
            let k = format!("{}{}", if t.private { "p:" } else { "" }, key(&t.uri));
            if keep.contains_key(&k) {
                out.push(t.id);
            } else {
                keep.insert(k, t.id);
            }
        }
        out
    }

    pub fn close_duplicates(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        let d = self.duplicates();
        let n = d.len();
        for id in d {
            self.close_tab(id, cx);
        }
        self.say(&match n { 0 => "No duplicate tabs".to_string(), 1 => "1 duplicate tab closed".to_string(), n => format!("{n} duplicate tabs closed") }, cx);
    }

    /// Once a second: tabs out of sight for longer than Settings says are put to sleep. Not the one
    /// in view, a pinned one, one playing sound, a private one (it would lose what it holds), one
    /// still loading, or one of the browser's own pages.
    pub fn sleep_tick(&mut self, cx: &mut Context<Self>) {
        let after = self.prefs.sleep_after;
        if after == 0 {
            return;
        }
        let limit = Duration::from_secs(after as u64 * 60);
        let cur = self.current;
        let docked = self.dock.as_ref().map(|d| d.id);
        let mut slept = false;
        for t in self.tabs.iter_mut() {
            if t.id == cur || t.lazy || t.pinned || t.audio || t.private || t.internal || t.loading || t.crashed || Some(t.id) == docked || t.seen.elapsed() < limit {
                continue;
            }
            self.engine.send(Cmd::Close(t.id));
            t.lazy = true;
            t.back = false;
            t.fwd = false;
            slept = true;
        }
        if slept {
            cx.notify();
        }
    }

    pub fn overview_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let q = self.ov_search.read(cx).text().trim().to_lowercase();
        let hit = |title: &str, uri: &str| q.is_empty() || title.to_lowercase().contains(&q) || uri.to_lowercase().contains(&q);
        let rows: Vec<(u64, String, String, bool, bool, bool, bool, Option<u32>)> = self
            .tabs
            .iter()
            .filter(|x| hit(&x.title, &x.uri))
            .map(|x| (x.id, x.title.clone(), x.uri.clone(), x.pinned, x.lazy, x.audio && !x.muted, x.private, x.group))
            .collect();
        let images: std::collections::HashMap<u64, (std::sync::Arc<gpui::RenderImage>, u32, u32)> = self.tabs.iter().filter_map(|x| x.image.clone().map(|i| (x.id, i))).collect();
        let dups = self.duplicates().len();
        let asleep = self.tabs.iter().filter(|x| x.lazy).count();

        let pill = |this: &mut Browser, id: &'static str, label: String, cx: &mut Context<Browser>, run: fn(&mut Browser, &mut Context<Browser>)| {
            let over = this.hov(id);
            div().id(id).h(px(32.0)).px(px(14.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                .bg(if over { t.sel } else { t.hover }).border_1().border_color(t.edge).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| run(b, cx)))
                .child(label)
        };
        let done = pill(self, "ov_done", "Done".into(), cx, |b, cx| b.close_overview(cx));
        let dup_pill = (dups > 0).then(|| pill(self, "ov_dups", if dups == 1 { "Close 1 duplicate".into() } else { format!("Close {dups} duplicates") }, cx, |b, cx| b.close_duplicates(cx)));

        let count = self.tabs.len();
        let sub = match asleep {
            0 => format!("{count} open"),
            n => format!("{count} open · {n} asleep"),
        };
        let mut page = div().w_full().max_w(px(1180.0)).flex().flex_col().gap(px(16.0)).px(px(28.0)).py(px(24.0))
            .child(
                div().flex().items_center().gap(px(10.0))
                    .child(div().flex_1().flex().items_baseline().gap(px(10.0))
                        .child(div().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Tabs"))
                        .child(div().text_size(px(12.5)).text_color(t.ink3).child(sub)))
                    .children(dup_pill)
                    .child(done),
            )
            .child(
                div().h(px(36.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).border_1().border_color(t.edge).flex().items_center().gap(px(8.0))
                    .child(icons::icon("search", 15.0, t.ink3, t.ink3, false, false))
                    .child(div().flex_1().child(self.ov_search.clone())),
            );

        if rows.is_empty() {
            page = page.child(div().py(px(30.0)).flex().justify_center().text_size(px(13.0)).text_color(t.ink3).child("No tab matches."));
        }
        // The grid: as many columns as fit.
        let mut grid = div().flex().flex_wrap().gap(px(14.0));
        for (id, title, uri, pinned, lazy, playing, private, group) in rows {
            let cid: SharedString = format!("ov{id}").into();
            let xid: SharedString = format!("ovx{id}").into();
            let (cid2, xid2) = (cid.clone(), xid.clone());
            let over = self.hov(&cid) || self.hov(&xid);
            let xover = self.hov(&xid);
            let current = id == self.current;
            let host = web::split_uri(&uri).0;
            let label = if title.trim().is_empty() { if host.is_empty() { "New tab".to_string() } else { host.clone() } } else { title.clone() };
            let initial = label.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
            let icon = self.site_icon(&uri, 16.0, 4.0, initial.clone(), 9.0, false);
            let thumb = match images.get(&id) {
                // The page's top, the card's width across (as it was read).
                Some((ri, w, h)) => {
                    let cw = 224.0f32;
                    let ch = (cw * *h as f32 / (*w).max(1) as f32).max(148.0);
                    div().size_full().opacity(if lazy { 0.6 } else { 1.0 }).child(img(ri.clone()).w(px(cw)).h(px(ch)).object_fit(ObjectFit::Fill)).into_any_element()
                }
                None => div().size_full().flex().items_center().justify_center()
                    .child(div().size(px(44.0)).rounded(px(12.0)).bg(t.sel).flex().items_center().justify_center().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink2).child(initial))
                    .into_any_element(),
            };
            let mut badges = div().absolute().left(px(8.0)).top(px(8.0)).flex().gap(px(4.0));
            let badge = |name: &'static str, text: &'static str| {
                div().h(px(22.0)).px(px(7.0)).rounded_full().bg(t.dialog).border_1().border_color(t.edge).flex().items_center().gap(px(4.0))
                    .child(icons::icon(name, 12.0, t.ink2, t.accent, false, false))
                    .child(div().text_size(px(11.0)).text_color(t.ink2).child(text))
            };
            if pinned { badges = badges.child(badge("star", "Pinned")); }
            if private { badges = badges.child(badge("shield", "Private")); }
            if playing { badges = badges.child(badge("volume", "Playing")); }
            if lazy { badges = badges.child(badge("moon", "Asleep")); }
            if let Some(g) = group.and_then(|g| self.group(g)).cloned() {
                let name = self.group_label(g.id);
                badges = badges.child(
                    div().h(px(22.0)).px(px(8.0)).rounded_full().bg(t.dialog).border_1().border_color(crate::groups::color(g.color)).flex().items_center().gap(px(5.0))
                        .child(div().size(px(8.0)).rounded_full().bg(crate::groups::color(g.color)))
                        .child(div().max_w(px(110.0)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.0)).text_color(t.ink).child(name)),
                );
            }
            let close = div().id(xid).absolute().right(px(8.0)).top(px(8.0)).size(px(24.0)).rounded_full().flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                .bg(if xover { t.sel } else { t.dialog }).border_1().border_color(t.edge).opacity(if over { 1.0 } else { 0.0 })
                .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &gpui::MouseDownEvent, _w, cx| cx.stop_propagation()))
                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some(xid2.to_string()) } else if b.hovered.as_deref() == Some(xid2.as_ref()) { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { cx.stop_propagation(); b.close_tab(id, cx); cx.notify(); }))
                .child(icons::icon("x", 12.0, t.ink, t.ink, false, false));
            grid = grid.child(
                div().id(cid).w(px(236.0)).flex().flex_col().gap(px(8.0)).p(px(6.0)).rounded(px(t.r_sm + 6.0)).cursor(CursorStyle::PointingHand)
                    .bg(if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(cid2.to_string()) } else if b.hovered.as_deref() == Some(cid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.ov_open = false; b.select(id, cx); }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |b, _e: &gpui::MouseDownEvent, _w, cx| b.close_tab(id, cx)))
                    .child(
                        div().relative().w_full().h(px(148.0)).rounded(px(t.r_sm + 2.0)).overflow_hidden().bg(t.hover)
                            .border_2().border_color(if current { t.accent } else { t.edge })
                            .child(thumb)
                            .child(badges)
                            .child(close),
                    )
                    .child(
                        div().px(px(2.0)).flex().items_center().gap(px(8.0))
                            .child(icon)
                            .child(div().flex_1().min_w_0().flex().flex_col()
                                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(label))
                                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.0)).text_color(t.ink3).child(host))),
                    ),
            );
        }
        page = page.child(grid);

        // Groups closed, kept to open again.
        let kept: Vec<(usize, String, u8, usize)> = self.saved_groups.iter().enumerate()
            .filter(|(_, g)| q.is_empty() || g.name.to_lowercase().contains(&q) || g.tabs.iter().any(|(u, ti)| hit(ti, u)))
            .map(|(i, g)| (i, if g.name.is_empty() { format!("{} group", crate::groups::COLORS[g.color as usize % crate::groups::COLORS.len()].0) } else { g.name.clone() }, g.color, g.tabs.len()))
            .collect();
        if !kept.is_empty() {
            page = page.child(div().pt(px(10.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child("CLOSED GROUPS"));
            let mut list = div().flex().flex_wrap().gap(px(8.0));
            for (i, name, color, n) in kept {
                let gid: SharedString = format!("ovg{i}").into();
                let fid: SharedString = format!("ovgf{i}").into();
                let (gid2, fid2) = (gid.clone(), fid.clone());
                let over = self.hov(&gid) || self.hov(&fid);
                let fover = self.hov(&fid);
                list = list.child(
                    div().id(gid).h(px(38.0)).pl(px(12.0)).pr(px(6.0)).rounded_full().flex().items_center().gap(px(8.0)).cursor(CursorStyle::PointingHand)
                        .bg(if over { t.sel } else { t.hover }).border_1().border_color(t.edge)
                        .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                            if *h { b.hovered = Some(gid2.to_string()) } else if b.hovered.as_deref() == Some(gid2.as_ref()) { b.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.ov_open = false; b.reopen_group(i, cx); }))
                        .child(div().size(px(10.0)).rounded_full().bg(crate::groups::color(color)))
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(name))
                        .child(div().text_size(px(11.5)).text_color(t.ink3).child(if n == 1 { "1 tab".to_string() } else { format!("{n} tabs") }))
                        // Forget it.
                        .child(
                            div().id(fid).size(px(24.0)).rounded_full().flex().items_center().justify_center().bg(if fover { t.dialog } else { gpui::rgba(0) })
                                .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &gpui::MouseDownEvent, _w, cx| cx.stop_propagation()))
                                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                    if *h { b.hovered = Some(fid2.to_string()) } else if b.hovered.as_deref() == Some(fid2.as_ref()) { b.hovered = None }
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                                    cx.stop_propagation();
                                    if i < b.saved_groups.len() {
                                        b.saved_groups.remove(i);
                                        crate::groups::store_saved(&b.saved_groups);
                                    }
                                    cx.notify();
                                }))
                                .child(icons::icon("x", 11.0, t.ink2, t.ink2, false, false)),
                        ),
                );
            }
            page = page.child(list);
        }

        // Closed lately, newest first.
        let closed: Vec<(usize, String, String, u64)> = self.closed.iter().enumerate().rev().filter(|(_, (u, ti, _))| hit(ti, u)).map(|(i, (u, ti, at))| (i, u.clone(), ti.clone(), *at)).collect();
        if !closed.is_empty() {
            page = page.child(div().pt(px(10.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child("RECENTLY CLOSED"));
            let mut list = div().flex().flex_col();
            let now = now_secs();
            for (i, url, title, at) in closed {
                let rid: SharedString = format!("ovc{i}").into();
                let rid2 = rid.clone();
                let over = self.hov(&rid);
                let label = if title.is_empty() { web::split_uri(&url).0 } else { title.clone() };
                let initial = label.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
                let ago = match now.saturating_sub(at) {
                    s if s < 60 => "just now".to_string(),
                    s if s < 3600 => format!("{} min ago", s / 60),
                    s if s < 86_400 => format!("{} h ago", s / 3600),
                    _ => crate::history::day_label(at),
                };
                let u = url.clone();
                list = list.child(
                    div().id(rid).h(px(42.0)).px(px(8.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(12.0)).cursor(CursorStyle::PointingHand)
                        .bg(if over { t.hover } else { gpui::rgba(0) })
                        .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                            if *h { b.hovered = Some(rid2.to_string()) } else if b.hovered.as_deref() == Some(rid2.as_ref()) { b.hovered = None }
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                            b.closed.retain(|(x, _, _)| *x != u);
                            b.ov_open = false;
                            b.new_tab(Some(u.clone()), cx);
                        }))
                        .child(self.site_icon(&url, 18.0, 5.0, initial, 10.0, false))
                        .child(div().flex_1().min_w_0().flex().flex_col()
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(label))
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.5)).text_color(t.ink3).child(web::split_uri(&url).0)))
                        .child(div().text_size(px(11.5)).text_color(t.ink3).child(ago)),
                );
            }
            page = page.child(list);
        }

        let v = self.springs.enter("e:overview", 200.0, 0.65) as f32;
        div().id("overview_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(t.ground).opacity(quick(v)).overflow_y_scroll().occlude().child(page.mx_auto().flex_none()).into_any_element()
    }
}
