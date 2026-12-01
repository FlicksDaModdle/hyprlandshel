//! The downloads list: a popover under the toolbar's download button, opened when one starts.

use crate::engine::Cmd;
use crate::{icons, quick, Browser, BAR_H};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent, SharedString};
use std::time::Duration;

pub struct Dl {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub got: u64,
    pub total: u64,
    /// 0 running, 1 finished, 2 failed (or stopped)
    pub state: u8,
    pub why: String,
}

fn size(b: u64) -> String {
    let f = b as f64;
    if f >= 1e9 {
        format!("{:.1} GB", f / 1e9)
    } else if f >= 1e6 {
        format!("{:.1} MB", f / 1e6)
    } else if f >= 1e3 {
        format!("{:.0} KB", f / 1e3)
    } else {
        format!("{b} B")
    }
}

fn open(path: &str) {
    let _ = std::process::Command::new("xdg-open").arg(path).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

impl Browser {
    pub fn toggle_downloads(&mut self, cx: &mut Context<Self>) {
        if self.scrim_closed.elapsed() < Duration::from_millis(300) {
            return;
        }
        self.dl_open = !self.dl_open;
        self.gear = false;
        self.site_open = false;
        cx.notify();
    }

    fn dl_pill(&mut self, id: &str, label: &str, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let hid: SharedString = id.to_string().into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        div().id(hid).h(px(26.0)).px(px(11.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
            .bg(if over { t.sel } else { t.hover }).text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    pub fn downloads_view(&mut self, ww: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let v = self.springs.enter("e:downloads", 210.0, 0.65) as f32;
        let mut col = div().flex().flex_col().child(
            div().flex().items_center().pb(px(8.0))
                .child(div().flex_1().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Downloads"))
                .child(self.dl_pill("dl_clear", "Clear finished", cx, |b, cx| { b.downloads.retain(|d| d.state == 0); if b.downloads.is_empty() { b.dl_open = false; } cx.notify(); })),
        );
        let items: Vec<(u64, String, String, u64, u64, u8, String)> = self.downloads.iter().rev().map(|d| (d.id, d.name.clone(), d.path.clone(), d.got, d.total, d.state, d.why.clone())).collect();
        for (id, name, path, got, total, state, why) in items {
            let status = match state {
                0 if total > 0 => format!("{} of {}", size(got), size(total)),
                0 => format!("{}…", size(got)),
                1 => format!("{} · finished", size(got.max(total))),
                _ => format!("Failed{}", if why.is_empty() { String::new() } else { format!(": {why}") }),
            };
            let frac = if state == 1 { 1.0 } else if total > 0 { (got as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
            let mut actions = div().flex().items_center().gap(px(6.0));
            if state == 0 {
                actions = actions.child(self.dl_pill(&format!("dl_cancel{id}"), "Cancel", cx, move |b, cx| {
                    b.engine.send(Cmd::DlCancel(id));
                    if let Some(d) = b.downloads.iter_mut().find(|d| d.id == id) { d.state = 2; d.why = "stopped".into(); }
                    cx.notify();
                }));
            } else if state == 1 {
                let p1 = path.clone();
                let p2 = path.rsplit_once('/').map(|x| x.0.to_string()).unwrap_or_default();
                actions = actions
                    .child(self.dl_pill(&format!("dl_open{id}"), "Open", cx, move |_b, _cx| open(&p1)))
                    .child(self.dl_pill(&format!("dl_dir{id}"), "Show in folder", cx, move |_b, _cx| open(&p2)));
            }
            actions = actions.child(self.dl_pill(&format!("dl_rm{id}"), "×", cx, move |b, cx| { b.downloads.retain(|d| d.id != id); if b.downloads.is_empty() { b.dl_open = false; } cx.notify(); }));
            col = col.child(
                div().py(px(9.0)).border_t_1().border_color(t.rule).flex().flex_col().gap(px(6.0))
                    .child(
                        div().flex().items_center().gap(px(10.0))
                            .child(icons::icon("download", 16.0, if state == 2 { t.ink3 } else { t.accent }, t.ink3, false, false))
                            .child(div().flex_1().min_w_0().flex().flex_col()
                                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(name))
                                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.5)).text_color(t.ink3).child(status))),
                    )
                    .children((state == 0).then(|| div().h(px(3.0)).rounded(px(2.0)).bg(t.hover).child(div().h_full().rounded(px(2.0)).bg(t.accent).w(gpui::relative(if total > 0 { frac } else { 0.06 })))))
                    .child(div().flex().justify_end().child(actions)),
            );
        }
        let m = div().absolute().left(px((ww - 428.0).max(8.0))).top(px(BAR_H - 6.0 + (1.0 - v) * 10.0)).w(px(404.0)).max_h(px(520.0)).overflow_hidden().opacity(quick(v)).rounded(px(t.r_sm + 6.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(14.0)).occlude().child(col);
        div().id("dl_scrim").absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.dl_open = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.dl_open = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .child(m)
            .into_any_element()
    }
}
