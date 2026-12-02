//! The downloads list: a popover under the toolbar's download button, opened when one starts.

use crate::engine::Cmd;
use crate::{downloads, icons, quick, with_alpha, Browser, BAR_H};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent, SharedString};
use std::time::Duration;

#[derive(Clone)]
pub struct Dl {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub got: u64,
    pub total: u64,
    /// 0 running, 1 finished, 2 failed (or stopped)
    pub state: u8,
    pub why: String,
    /// When it started: seconds since 1970.
    pub when: u64,
}

fn store_path() -> std::path::PathBuf {
    crate::config_dir().join("downloads.json")
}

/// What was downloaded before: finished ones, kept in a file so the full page still has them.
pub fn load() -> Vec<Dl> {
    let v: Option<serde_json::Value> = std::fs::read_to_string(store_path()).ok().and_then(|t| serde_json::from_str(&t).ok());
    v.and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            Some(Dl {
                // Ids of this run count up from 1; these sit far above them.
                id: (1u64 << 40) + i as u64,
                name: e["name"].as_str()?.to_string(),
                path: e["path"].as_str()?.to_string(),
                got: e["size"].as_u64().unwrap_or(0),
                total: e["size"].as_u64().unwrap_or(0),
                state: 1,
                why: String::new(),
                when: e["when"].as_u64().unwrap_or(0),
            })
        })
        .collect()
}

/// Keep the finished ones (the newest 400).
pub fn save(list: &[Dl]) {
    let done: Vec<&Dl> = list.iter().filter(|d| d.state == 1).collect();
    let skip = done.len().saturating_sub(400);
    let v: Vec<serde_json::Value> = done.into_iter().skip(skip).map(|d| serde_json::json!({ "name": d.name, "path": d.path, "size": d.got.max(d.total), "when": d.when })).collect();
    let _ = std::fs::create_dir_all(crate::config_dir());
    let _ = std::fs::write(store_path(), serde_json::Value::Array(v).to_string());
}

pub fn size(b: u64) -> String {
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

pub fn open(path: &str) {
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
        // As Firefox has it: the downloads (or a line saying there are none), then the way to all of them.
        let mut col = div().flex().flex_col();
        let none = self.downloads.iter().all(|d| d.id >= (1u64 << 40));
        if none {
            col = col.child(div().px(px(14.0)).py(px(22.0)).text_size(px(13.5)).text_color(t.ink).child("No downloads yet."));
        }
        let items: Vec<(u64, String, String, u64, u64, u8, String)> = self.downloads.iter().rev().take(6).map(|d| (d.id, d.name.clone(), d.path.clone(), d.got, d.total, d.state, d.why.clone())).collect();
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
            actions = actions.child(self.dl_pill(&format!("dl_rm{id}"), "×", cx, move |b, cx| { b.downloads.retain(|d| d.id != id); downloads::save(&b.downloads); cx.notify(); }));
            col = col.child(
                div().px(px(14.0)).py(px(10.0)).flex().flex_col().gap(px(6.0))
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
        let finished = self.downloads.iter().any(|d| d.state != 0 && d.id < (1u64 << 40));
        let all_over = self.hov("dl_all");
        let clear_over = self.hov("dl_clear");
        col = col
            .child(div().h(px(1.0)).mx(px(14.0)).my(px(4.0)).bg(t.rule))
            .child(
                div().flex().items_center().gap(px(4.0))
                    .child(
                        div().id("dl_all").flex_1().h(px(38.0)).px(px(14.0)).rounded(px(t.r_sm.min(12.0))).flex().items_center().gap(px(10.0)).cursor(CursorStyle::PointingHand)
                            .bg(if all_over { t.hover } else { gpui::rgba(0) })
                            .on_hover(cx.listener(|b, h: &bool, _w, cx| { if *h { b.hovered = Some("dl_all".into()) } else if b.hov("dl_all") { b.hovered = None } cx.notify(); }))
                            .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { b.dl_open = false; b.open_page_tab(2, cx); }))
                            .child(icons::icon("downloadTray", 15.0, t.ink2, t.accent, false, false))
                            .child(div().text_size(px(13.5)).text_color(t.ink).child("Show all downloads")),
                    )
                    .children(finished.then(|| {
                        div().id("dl_clear").h(px(38.0)).px(px(14.0)).rounded(px(t.r_sm.min(12.0))).flex().items_center().cursor(CursorStyle::PointingHand)
                            .bg(if clear_over { t.hover } else { gpui::rgba(0) })
                            .on_hover(cx.listener(|b, h: &bool, _w, cx| { if *h { b.hovered = Some("dl_clear".into()) } else if b.hov("dl_clear") { b.hovered = None } cx.notify(); }))
                            .on_click(cx.listener(|b, _e: &ClickEvent, _w, cx| { b.downloads.retain(|d| d.state == 0); downloads::save(&b.downloads); cx.notify(); }))
                            .child(div().text_size(px(12.5)).text_color(t.ink2).child("Clear finished"))
                    })),
            );
        // Under its button, its right edge lined up with the button's.
        let b = self.dl_btn.get();
        let (left, top) = if f32::from(b.size.width) > 0.0 {
            ((f32::from(b.origin.x) + f32::from(b.size.width) + 8.0 - 404.0).clamp(8.0, (ww - 412.0).max(8.0)), f32::from(b.origin.y) + f32::from(b.size.height) + 6.0)
        } else {
            ((ww - 428.0).max(8.0), BAR_H - 6.0)
        };
        let m = div().absolute().left(px(left)).top(px(top + (1.0 - v) * 10.0)).w(px(404.0)).max_h(px(520.0)).opacity(quick(v)).rounded(px((t.r_sm + 8.0).min(18.0))).bg(t.dialog).border_1().border_color(with_alpha(t.ink, 0.12)).shadow_lg().p(px(6.0)).occlude()
            .child(crate::accent_edge(&t, (t.r_sm + 8.0).min(18.0)))
            .child(col);
        div().id("dl_scrim").absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.dl_open = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.dl_open = false; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .child(m)
            .into_any_element()
    }
}
