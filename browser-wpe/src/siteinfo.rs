//! The site-info popover, under the lock at the left of the address field: the connection,
//! the certificate, the site's cookies, and what the site may use.

use crate::engine::Cmd;
use crate::sites::KINDS;
use crate::{icons, quick, web, Browser, BAR_H};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent, SharedString};
use std::time::Duration;

impl Browser {
    pub fn toggle_site_info(&mut self, cx: &mut Context<Self>) {
        if self.scrim_closed.elapsed() < Duration::from_millis(300) {
            return;
        }
        self.site_open = !self.site_open;
        self.gear = false;
        self.site_cert = None;
        self.site_cookies = None;
        if self.site_open {
            self.engine.send(Cmd::SiteInfo(self.current));
        }
        cx.notify();
    }

    fn si_pill(&mut self, id: &str, label: &str, on: bool, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let hid: SharedString = id.to_string().into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        div().id(hid).h(px(26.0)).px(px(11.0)).rounded_full().flex().items_center().cursor(CursorStyle::PointingHand)
            .bg(if on { t.accent } else if over { t.sel } else { gpui::rgba(0) })
            .text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(if on { t.on_accent } else { t.ink })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    pub fn site_view(&mut self, ww: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let v = self.springs.enter("e:site", 210.0, 0.65) as f32;
        let uri = self.tabs.iter().find(|x| x.id == self.current).map(|x| x.uri.clone()).unwrap_or_default();
        let host = web::split_uri(&uri).0;
        let secure = uri.starts_with("https://");
        let zoom = self.tabs.iter().find(|x| x.id == self.current).map(|x| (x.zoom * 100.0).round() as i32).unwrap_or(100);
        let (issuer, expires, faulty, has_cert) = self.site_cert.clone().unwrap_or_default();
        let (headline, note) = if !secure {
            ("Connection is not secure".to_string(), "Anything you send to this site can be read by others on the network.".to_string())
        } else if faulty {
            ("Certificate has a problem".to_string(), "The site's certificate was not fully trusted.".to_string())
        } else {
            ("Connection is secure".to_string(), "What you send to this site is encrypted.".to_string())
        };
        let row = |title: &str, body: gpui::AnyElement| {
            div().min_h(px(40.0)).py(px(6.0)).flex().items_center().gap(px(10.0))
                .child(div().w(px(112.0)).flex_none().text_size(px(12.5)).text_color(t.ink2).child(title.to_string()))
                .child(div().flex_1().flex().justify_end().child(body))
                .into_any_element()
        };
        let mut col = div().flex().flex_col()
            .child(
                div().flex().items_center().gap(px(10.0)).pb(px(8.0))
                    .child(div().size(px(34.0)).rounded_full().bg(t.hover).flex().items_center().justify_center().child(icons::icon(if secure && !faulty { "lock" } else { "globe" }, 17.0, if secure && !faulty { t.accent } else { t.ink2 }, t.ink2, false, false)))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col()
                            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).overflow_hidden().whitespace_nowrap().text_ellipsis().child(host.clone()))
                            .child(div().text_size(px(12.0)).text_color(t.ink3).child(headline)),
                    ),
            )
            .child(div().text_size(px(12.0)).text_color(t.ink3).pb(px(8.0)).child(note))
            .child(div().h(px(1.0)).bg(t.rule));
        if secure {
            let detail = if has_cert && !issuer.is_empty() {
                format!("Issued by {issuer}{}", if expires.is_empty() { String::new() } else { format!(", valid until {expires}") })
            } else {
                "Loading…".to_string()
            };
            col = col.child(row("Certificate", div().text_size(px(12.0)).text_color(t.ink).max_w(px(180.0)).child(detail).into_any_element()));
        }
        // Cookies.
        let clear = self.si_pill("si_clear", "Clear", false, cx, |b, _cx| b.engine.send(Cmd::ClearSiteCookies(b.current)));
        col = col.child(row(
            "Cookies",
            div().flex().items_center().gap(px(10.0))
                .child(div().text_size(px(12.0)).text_color(t.ink).child(match self.site_cookies { Some(0) => "None".to_string(), Some(n) => format!("{n} from this site"), None => "…".to_string() }))
                .children((self.site_cookies.unwrap_or(0) > 0).then_some(clear))
                .into_any_element(),
        ));
        // Zoom.
        let reset = self.si_pill("si_zoom", "Reset", false, cx, |b, cx| { b.zoom(0.0); cx.notify(); });
        col = col.child(row("Zoom", div().flex().items_center().gap(px(10.0)).child(div().text_size(px(12.0)).text_color(t.ink).child(format!("{zoom}%"))).children((zoom != 100).then_some(reset)).into_any_element()));
        // Ad and tracker blocking, for this site: off for one that breaks with it.
        if self.prefs.blocker && !host.is_empty() {
            // The site, not its port: the rules know sites by name.
            let site = if host.starts_with('[') { host.clone() } else { host.split(':').next().unwrap_or("").to_string() };
            let off = self.prefs.block_off.contains(&site);
            let (h1, h2) = (site.clone(), site.clone());
            let on_p = self.si_pill("si_blk_on", "On", !off, cx, move |b, cx| {
                b.set_prefs(|p| p.block_off.retain(|x| *x != h1), cx);
                b.say("Blocking is back on here: reload the page", cx);
            });
            let off_p = self.si_pill("si_blk_off", "Off", off, cx, move |b, cx| {
                let h = h2.clone();
                b.set_prefs(|p| if !p.block_off.contains(&h) { p.block_off.push(h.clone()) }, cx);
                b.say("Blocking is off on this site: reload the page", cx);
            });
            col = col.child(row("Ad blocking", div().flex().p(px(2.0)).rounded_full().bg(t.hover).gap(px(1.0)).child(on_p).child(off_p).into_any_element()));
        }
        col = col.child(div().h(px(1.0)).bg(t.rule)).child(div().pt(px(8.0)).pb(px(2.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child("ALLOWED TO USE"));
        // What the site may use: ask, allow or block, kept per site.
        for (kind, label) in KINDS {
            let cur = self.sites.get(&host, kind);
            let (h1, h2, h3) = (host.clone(), host.clone(), host.clone());
            let k = *kind;
            let ask = self.si_pill(&format!("si_{kind}_a"), "Ask", cur.is_none(), cx, move |b, cx| { b.sites.set(&h1, k, None); b.send_note_sites(); cx.notify(); });
            let allow = self.si_pill(&format!("si_{kind}_y"), "Allow", cur == Some(true), cx, move |b, cx| { b.sites.set(&h2, k, Some(true)); b.send_note_sites(); cx.notify(); });
            let block = self.si_pill(&format!("si_{kind}_n"), "Block", cur == Some(false), cx, move |b, cx| { b.sites.set(&h3, k, Some(false)); b.send_note_sites(); cx.notify(); });
            col = col.child(row(label, div().flex().p(px(2.0)).rounded_full().bg(t.hover).gap(px(1.0)).child(ask).child(allow).child(block).into_any_element()));
        }
        // Under the address field, wherever the browser's style has it.
        let ab = self.addr_bounds.get();
        let (left, top) = if f32::from(ab.size.width) > 50.0 {
            (f32::from(ab.origin.x), f32::from(ab.origin.y) + f32::from(ab.size.height) + 6.0)
        } else {
            let fw = (ww - 2.0 * crate::CLUSTER - 24.0).clamp(200.0, 660.0);
            (((ww - fw) / 2.0).max(8.0), BAR_H - 6.0)
        };
        let left = left.min(ww - 388.0).max(8.0);
        let m = div().absolute().left(px(left)).top(px(top + (1.0 - v) * 10.0)).w(px(380.0)).opacity(quick(v)).rounded(px(t.r_sm + 6.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(14.0)).occlude().child(col);
        div().id("si_scrim").absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.site_open = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.site_open = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .child(m)
            .into_any_element()
    }
}
