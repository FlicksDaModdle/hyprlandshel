//! The history page: what was visited, searchable, by day, with clearing by how far back.

use crate::engine::Cmd;
use crate::{now_secs, quick, save_history, web, Browser};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, SharedString, Window};

pub fn day_label(secs: u64) -> String {
    if secs == 0 {
        return "Earlier".into();
    }
    let Ok(d) = glib::DateTime::from_unix_local(secs as i64) else { return "Earlier".into() };
    let Ok(now) = glib::DateTime::now_local() else { return "Earlier".into() };
    let key = |x: &glib::DateTime| (x.year(), x.day_of_year());
    let yesterday = now.add_days(-1).ok();
    if key(&d) == key(&now) {
        "Today".into()
    } else if yesterday.as_ref().is_some_and(|y| key(&d) == key(y)) {
        "Yesterday".into()
    } else {
        d.format("%A, %B %-d").map(|s| s.to_string()).unwrap_or_else(|_| "Earlier".into())
    }
}

pub fn clock(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    glib::DateTime::from_unix_local(secs as i64).ok().and_then(|d| d.format("%-I:%M %p").ok()).map(|s| s.to_string()).unwrap_or_default()
}

impl Browser {
    /// History, a tab of its own: opened (or brought forward), or closed when it is the one in view.
    pub fn toggle_history(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.history_open {
            let id = self.current;
            self.close_tab(id, cx);
        } else {
            self.open_page_tab(3, cx);
        }
        cx.notify();
    }

    /// A visit picked in History: it takes the History tab's place (as in other browsers).
    fn history_go(&mut self, url: String, cx: &mut Context<Self>) {
        let hist = self.current;
        let at = self.tabs.iter().position(|t| t.id == hist);
        self.new_tab(Some(url), cx);
        let new = self.current;
        if let (Some(at), Some(ni)) = (at, self.tabs.iter().position(|t| t.id == new)) {
            let t = self.tabs.remove(ni);
            self.tabs.insert(at.min(self.tabs.len()), t);
        }
        if let Some(ix) = self.tabs.iter().position(|t| t.id == hist) {
            // Gone without a trace: not a tab to bring back.
            self.tabs.remove(ix);
            self.tab_bounds.borrow_mut().remove(&hist);
        }
        self.history_open = false;
        self.want_page = true;
        self.save();
        cx.notify();
    }

    /// Forget visits newer than `since` seconds ago (0: all of them).
    fn clear_history_since(&mut self, since: u64, cx: &mut Context<Self>) {
        let now = now_secs();
        if since == 0 {
            self.history.clear();
        } else {
            self.history.retain(|(_, _, t)| *t == 0 || now.saturating_sub(*t) > since);
        }
        save_history(&self.history);
        cx.notify();
    }

    pub fn history_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let q = self.h_search.read(cx).text().trim().to_lowercase();
        let rows: Vec<(usize, String, String, u64)> = self
            .history
            .iter()
            .enumerate()
            .filter(|(_, (u, title, _))| q.is_empty() || u.to_lowercase().contains(&q) || title.to_lowercase().contains(&q))
            .take(300)
            .map(|(i, (u, title, at))| (i, u.clone(), title.clone(), *at))
            .collect();

        let pill = |this: &mut Browser, id: &'static str, label: &str, since: u64, cx: &mut Context<Browser>| {
            let over = this.hov(id);
            div().id(id).h(px(28.0)).px(px(13.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
                .bg(if over { t.sel } else { t.hover }).text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
                .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                    if *h { b.hovered = Some(id.into()) } else if b.hov(id) { b.hovered = None }
                    cx.notify();
                }))
                .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.clear_history_since(since, cx)))
                .child(label.to_string())
        };
        let p1 = pill(self, "hc_hour", "Last hour", 3600, cx);
        let p2 = pill(self, "hc_day", "Today", 86_400, cx);
        let p3 = pill(self, "hc_all", "All time", 0, cx);
        let done_over = self.hov("h_done");
        let done = div().id("h_done").h(px(32.0)).px(px(16.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
            .bg(if done_over { t.sel } else { t.hover }).border_1().border_color(t.edge).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
            .on_hover(cx.listener(|b, h: &bool, _w, cx| {
                if *h { b.hovered = Some("h_done".into()) } else if b.hov("h_done") { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { let id = b.current; b.close_tab(id, cx); }))
            .child("Done");

        let mut page = div().w_full().max_w(px(760.0)).flex().flex_col().gap(px(14.0)).px(px(28.0)).py(px(24.0))
            .child(div().flex().items_center().child(div().flex_1().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("History")).child(done))
            .child(
                div().flex().items_center().gap(px(8.0))
                    .child(div().flex_1().h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).border_1().border_color(t.edge).flex().items_center().child(self.h_search.clone()))
                    .child(div().text_size(px(12.0)).text_color(t.ink3).child("Clear"))
                    .child(p1).child(p2).child(p3),
            );

        if rows.is_empty() {
            page = page.child(div().py(px(40.0)).flex().justify_center().text_size(px(13.0)).text_color(t.ink3).child(if q.is_empty() { "Nothing visited yet." } else { "Nothing matches." }));
        }
        let mut last_day = String::new();
        let mut list = div().flex().flex_col();
        for (i, url, title, at) in rows {
            let day = day_label(at);
            if day != last_day {
                list = list.child(div().pt(px(14.0)).pb(px(6.0)).px(px(8.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(day.to_uppercase()));
                last_day = day;
            }
            let hid: SharedString = format!("hr{i}").into();
            let (hid2, xid): (SharedString, SharedString) = (hid.clone(), format!("hx{i}").into());
            let over = self.hov(&hid);
            let xover = self.hov(&xid);
            let (u1, u2) = (url.clone(), url.clone());
            let label = if title.is_empty() { web::split_uri(&url).0 } else { title.clone() };
            let initial = label.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
            let xid2 = xid.clone();
            list = list.child(
                div().id(hid).h(px(44.0)).px(px(8.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(12.0)).cursor(CursorStyle::PointingHand)
                    .bg(if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.history_go(u1.clone(), cx)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |b, _e: &gpui::MouseDownEvent, _w, cx| { let id = b.current; b.open_behind(u2.clone(), false, id, cx); }))
                    .child(self.site_icon(&url, 18.0, 5.0, initial, 10.0, false))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col()
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(label))
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.5)).text_color(t.ink3).child(web::split_uri(&url).0)),
                    )
                    .child(div().text_size(px(11.5)).text_color(t.ink3).child(clock(at)))
                    .child(
                        div().id(xid).size(px(24.0)).rounded(px(6.0)).flex().items_center().justify_center().text_size(px(14.0)).text_color(t.ink2).cursor(CursorStyle::PointingHand)
                            .bg(if xover { t.sel } else { gpui::rgba(0) })
                            .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &gpui::MouseDownEvent, _w, cx| cx.stop_propagation()))
                            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                                if *h { b.hovered = Some(xid2.to_string()) } else if b.hovered.as_deref() == Some(xid2.as_ref()) { b.hovered = None }
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| {
                                b.history.retain(|(u, _, _)| u != &url);
                                save_history(&b.history);
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            );
        }
        page = page.child(list);
        let v = self.springs.enter("e:history", 200.0, 0.65) as f32;
        div().id("history_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(t.ground).opacity(quick(v)).overflow_y_scroll().occlude().child(page.mx_auto().flex_none()).into_any_element()
    }
}
