//! The Downloads page: everything downloaded, by day, searchable, with what can be done to each file.
//! The small list under the toolbar button stays for the downloads of the moment.

use crate::downloads::{open, size, Dl};
use crate::engine::Cmd;
use crate::history::{clock, day_label};
use crate::{downloads, icons, quick, Browser};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, SharedString};

/// A picture for what kind of file it is.
fn glyph_of(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|e| e.1.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif" => "image",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "film",
        "mp3" | "flac" | "ogg" | "wav" | "m4a" | "opus" => "music",
        "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar" | "bz2" | "deb" | "rpm" | "pkg" | "appimage" => "package",
        "pdf" | "doc" | "docx" | "odt" | "txt" | "md" | "epub" => "doc",
        _ => "file",
    }
}

fn folder_of(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = path.rsplit_once('/').map(|x| x.0).unwrap_or("");
    if !home.is_empty() && dir.starts_with(&home) { format!("~{}", &dir[home.len()..]) } else { dir.to_string() }
}

impl Browser {
    fn dlp_pill(&mut self, id: String, label: &str, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let hid: SharedString = id.into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        div().id(hid).h(px(28.0)).px(px(12.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
            .bg(if over { t.sel } else { t.hover }).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink)
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    pub fn downloads_page(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let q = self.dl_search.read(cx).text().trim().to_lowercase();
        let rows: Vec<Dl> = self
            .downloads
            .iter()
            .rev()
            .filter(|d| q.is_empty() || d.name.to_lowercase().contains(&q) || d.path.to_lowercase().contains(&q))
            .map(|d| Dl { id: d.id, name: d.name.clone(), path: d.path.clone(), got: d.got, total: d.total, state: d.state, why: d.why.clone(), when: d.when })
            .collect();
        let total_n = self.downloads.len();
        let mut list = div().flex().flex_col();
        if rows.is_empty() {
            list = list.child(div().py(px(60.0)).flex().justify_center().text_size(px(13.0)).text_color(t.ink3).child(if total_n == 0 { "Nothing downloaded yet." } else { "Nothing matches." }));
        }
        let mut last_day = String::new();
        for d in rows {
            let day = if d.state == 0 { "Now".to_string() } else { day_label(d.when) };
            if day != last_day {
                list = list.child(div().pt(px(16.0)).pb(px(6.0)).px(px(6.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child(day.to_uppercase()));
                last_day = day;
            }
            let id = d.id;
            let missing = d.state == 1 && !std::path::Path::new(&d.path).exists();
            let status = match d.state {
                0 if d.total > 0 => format!("{} of {}", size(d.got), size(d.total)),
                0 => format!("{}…", size(d.got)),
                1 => format!("{} · {} · {}", size(d.got.max(d.total)), clock(d.when), folder_of(&d.path)),
                _ => format!("Failed{}", if d.why.is_empty() { String::new() } else { format!(": {}", d.why) }),
            };
            let frac = if d.state == 1 { 1.0 } else if d.total > 0 { (d.got as f32 / d.total as f32).clamp(0.0, 1.0) } else { 0.0 };
            let mut actions = div().flex().items_center().gap(px(6.0));
            if d.state == 0 {
                actions = actions.child(self.dlp_pill(format!("dlp_cancel{id}"), "Cancel", cx, move |b, cx| {
                    b.engine.send(Cmd::DlCancel(id));
                    if let Some(x) = b.downloads.iter_mut().find(|x| x.id == id) {
                        x.state = 2;
                        x.why = "stopped".into();
                    }
                    cx.notify();
                }));
            } else if d.state == 1 && !missing {
                let (p1, p2, p3, p4) = (d.path.clone(), d.path.rsplit_once('/').map(|x| x.0.to_string()).unwrap_or_default(), d.path.clone(), d.path.clone());
                actions = actions
                    .child(self.dlp_pill(format!("dlp_open{id}"), "Open", cx, move |_b, _cx| open(&p1)))
                    .child(self.dlp_pill(format!("dlp_dir{id}"), "Show in folder", cx, move |_b, _cx| open(&p2)))
                    .child(self.dlp_pill(format!("dlp_copy{id}"), "Copy path", cx, move |b, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(p3.clone()));
                        b.say("Path copied", cx);
                    }))
                    .child(self.dlp_pill(format!("dlp_trash{id}"), "Move to trash", cx, move |b, cx| {
                        let ok = std::process::Command::new("gio").args(["trash", &p4]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
                        b.say(if ok { "Moved to the trash" } else { "Couldn't move it to the trash" }, cx);
                        cx.notify();
                    }));
            }
            actions = actions.child(self.dlp_pill(format!("dlp_rm{id}"), "Remove", cx, move |b, cx| {
                b.downloads.retain(|x| x.id != id);
                downloads::save(&b.downloads);
                cx.notify();
            }));
            let hid: SharedString = format!("dlp_row{id}").into();
            let over = self.hov(&hid);
            let hid2 = hid.clone();
            list = list.child(
                div().id(hid).px(px(12.0)).py(px(10.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(14.0)).bg(if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .child(div().size(px(36.0)).flex_none().rounded(px(8.0)).bg(t.sel).flex().items_center().justify_center().child(icons::icon(glyph_of(&d.name), 18.0, if d.state == 2 || missing { t.ink3 } else { t.ink2 }, t.accent, false, false)))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().gap(px(3.0))
                            .child(
                                div().flex().items_center().gap(px(8.0))
                                    .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(if missing { t.ink3 } else { t.ink }).child(d.name.clone()))
                                    .children(missing.then(|| div().flex_none().px(px(7.0)).py(px(1.0)).rounded_full().bg(t.hover).text_size(px(10.5)).text_color(t.ink3).child("Moved or deleted"))),
                            )
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).text_color(t.ink3).child(status))
                            .children((d.state == 0).then(|| div().h(px(4.0)).w_full().rounded(px(2.0)).bg(t.hover).child(div().h_full().w(gpui::relative(frac)).rounded(px(2.0)).bg(t.accent)))),
                    )
                    .child(actions),
            );
        }
        let clear = self.dlp_pill("dlp_clear".into(), "Clear the list", cx, |b, cx| {
            b.downloads.retain(|d| d.state == 0);
            downloads::save(&b.downloads);
            cx.notify();
        });
        let folder = self.dlp_pill("dlp_folder".into(), "Open downloads folder", cx, |b, _cx| {
            let d = b.prefs.downloads_dir();
            let _ = std::fs::create_dir_all(&d);
            open(&d);
        });
        let search = self.dl_search.clone();
        let head = div().px(px(24.0)).pt(px(22.0)).pb(px(8.0)).flex().items_center().gap(px(8.0)).flex_wrap()
            .child(div().flex_1().min_w(px(160.0)).text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Downloads"))
            .child(div().w(px(240.0)).h(px(32.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).border_1().border_color(t.edge).flex().items_center().child(search))
            .child(folder)
            .child(clear);
        let body = div().id("dlp_list").flex_1().min_h_0().overflow_y_scroll().px(px(18.0)).pb(px(24.0)).child(list);
        let v = self.springs.enter("e:dlpage", 200.0, 0.65) as f32;
        div().id("downloads_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(t.ground).opacity(quick(v)).occlude().flex().flex_col().child(head).child(body).into_any_element()
    }
}
