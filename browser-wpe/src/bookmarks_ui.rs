//! Bookmarks on screen: the popover that follows saving a page, and the manager (a tab of its own).

use crate::bookmarks::FAVORITES;
use crate::{quick, web, Browser, BAR_H};
use hyprshell_gpui_kit::{icons, theme};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, Entity, FontWeight, MouseButton, MouseDownEvent, SharedString};
use hyprshell_gpui_kit::input::{InputEvent, TextInput};
use std::time::Duration;

pub struct BmPop {
    pub url: String,
    pub name: Entity<TextInput>,
    pub folder: String,
    pub creating: bool,
    pub new_folder: Entity<TextInput>,
}

pub struct BmEdit {
    pub url: String,
    pub name: Entity<TextInput>,
    pub addr: Entity<TextInput>,
    pub folder: String,
}

impl Browser {
    fn bm_pill(&mut self, id: String, label: &str, on: bool, accent: bool, cx: &mut Context<Self>, act: impl Fn(&mut Browser, &mut Context<Browser>) + 'static) -> gpui::AnyElement {
        let t = self.theme;
        let hid: SharedString = id.into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        div().id(hid).h(px(28.0)).px(px(13.0)).rounded_full().flex().items_center().flex_none().cursor(CursorStyle::PointingHand)
            .bg(if accent { if over { theme::mix(t.accent, gpui::rgb(0x000000), 0.1) } else { t.accent } } else if on { t.sel } else if over { t.sel } else { t.hover })
            .text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if accent { t.on_accent } else { t.ink })
            .border_1().border_color(if on && !accent { t.accent } else { gpui::rgba(0) })
            .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
            .child(label.to_string())
            .into_any_element()
    }

    // ── the popover ──────────────────────────────────────────────────────

    pub fn open_bookmark_pop(&mut self, uri: &str, cx: &mut Context<Self>) {
        let t = self.theme;
        let Some(i) = self.bookmarks.find(uri) else { return };
        let (title, folder) = (self.bookmarks.items[i].title.clone(), self.bookmarks.items[i].folder.clone());
        let name = cx.new(|cx| TextInput::new(cx, "Name", t.ink, t.ink3, t.accent, 13.0));
        name.update(cx, |n, cx| {
            n.set_text(&title, cx);
            n.select_everything(cx);
        });
        cx.subscribe(&name, |b: &mut Browser, _i, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                b.close_bookmark_pop(true, cx);
            }
        })
        .detach();
        let new_folder = cx.new(|cx| TextInput::new(cx, "Folder name", t.ink, t.ink3, t.accent, 13.0));
        cx.subscribe(&new_folder, |b: &mut Browser, _i, ev: &InputEvent, cx| {
            if let InputEvent::Enter = ev {
                b.bm_create_folder_in_pop(cx);
            }
        })
        .detach();
        self.bm_pop = Some(BmPop { url: uri.to_string(), name, folder, creating: false, new_folder });
        self.want_bm_focus = true;
        self.gear = false;
        cx.notify();
    }

    fn bm_create_folder_in_pop(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.bm_pop.as_mut() else { return };
        let name = p.new_folder.read(cx).text();
        if self.bookmarks.new_folder(&name) {
            if let Some(p) = self.bm_pop.as_mut() {
                p.folder = name.trim().to_string();
                p.creating = false;
            }
        } else if let Some(p) = self.bm_pop.as_mut() {
            p.creating = false;
        }
        cx.notify();
    }

    /// Close the popover: with the name and folder as chosen, or (`keep` false) without changing them.
    pub fn close_bookmark_pop(&mut self, keep: bool, cx: &mut Context<Self>) {
        if let Some(p) = self.bm_pop.take() {
            if keep {
                if let Some(i) = self.bookmarks.find(&p.url) {
                    let name = p.name.read(cx).text();
                    let name = if name.trim().is_empty() { web::split_uri(&p.url).0 } else { name.trim().to_string() };
                    self.bookmarks.edit(i, &name, "", &p.folder);
                }
            }
        }
        self.want_page = true;
        cx.notify();
    }

    pub fn bookmark_pop_view(&mut self, ww: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let v = self.springs.enter("e:bmpop", 210.0, 0.65) as f32;
        let Some(p) = self.bm_pop.as_ref() else { return div().into_any_element() };
        let (url, name_in, folder, creating, new_in) = (p.url.clone(), p.name.clone(), p.folder.clone(), p.creating, p.new_folder.clone());
        let folders = self.bookmarks.folders.clone();
        let mut chips = div().flex().flex_wrap().gap(px(6.0));
        for (i, f) in folders.iter().enumerate() {
            let f2 = f.clone();
            let chip = self.bm_pill(format!("bpf{i}"), f, *f == folder, false, cx, move |b, cx| {
                if let Some(p) = b.bm_pop.as_mut() {
                    p.folder = f2.clone();
                }
                cx.notify();
            });
            chips = chips.child(chip);
        }
        let newf = self.bm_pill("bpnew".into(), "+ New folder", false, false, cx, |b, cx| {
            if let Some(p) = b.bm_pop.as_mut() {
                p.creating = true;
            }
            b.want_bm_focus = true;
            cx.notify();
        });
        chips = chips.child(newf);
        let u_remove = url.clone();
        let remove = self.bm_pill("bp_remove".into(), "Remove", false, false, cx, move |b, cx| {
            b.bm_pop = None;
            b.bookmarks.remove(&u_remove);
            b.say("Bookmark removed", cx);
        });
        let done = self.bm_pill("bp_done".into(), "Done", false, true, cx, |b, cx| b.close_bookmark_pop(true, cx));
        let mut col = div().flex().flex_col().gap(px(12.0))
            .child(div().text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child("Bookmark"))
            .child(div().flex().flex_col().gap(px(5.0))
                .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child("NAME"))
                .child(div().h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.ground).border_1().border_color(t.edge).flex().items_center().child(name_in)))
            .child(div().flex().flex_col().gap(px(6.0))
                .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child("FOLDER"))
                .child(chips));
        if creating {
            let make = self.bm_pill("bp_make".into(), "Create", false, true, cx, |b, cx| b.bm_create_folder_in_pop(cx));
            col = col.child(div().flex().items_center().gap(px(8.0)).child(div().flex_1().h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.ground).border_1().border_color(t.edge).flex().items_center().child(new_in)).child(make));
        }
        col = col.child(div().flex().items_center().gap(px(8.0)).pt(px(2.0)).child(remove).child(div().flex_1()).child(done));
        let fw = (ww - 2.0 * crate::CLUSTER - 24.0).clamp(200.0, 660.0);
        let left = (((ww - fw) / 2.0) + fw - 340.0).max(8.0);
        let m = div().absolute().left(px(left)).top(px(BAR_H - 4.0 + (1.0 - v) * 10.0)).w(px(332.0)).opacity(quick(v)).rounded(px(t.r_sm + 6.0)).bg(t.dialog).border_1().border_color(t.edge).p(px(14.0)).occlude().child(col);
        div().id("bp_scrim").absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.close_bookmark_pop(true, cx); b.scrim_closed = std::time::Instant::now(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.close_bookmark_pop(true, cx); b.scrim_closed = std::time::Instant::now(); }))
            .child(m)
            .into_any_element()
    }

    // ── the manager ──────────────────────────────────────────────────────

    pub fn bm_start_edit(&mut self, url: &str, cx: &mut Context<Self>) {
        let t = self.theme;
        let Some(i) = self.bookmarks.find(url) else { return };
        let it = self.bookmarks.items[i].clone();
        let name = cx.new(|cx| TextInput::new(cx, "Name", t.ink, t.ink3, t.accent, 13.0));
        name.update(cx, |n, cx| n.set_text(&it.title, cx));
        let addr = cx.new(|cx| TextInput::new(cx, "Address", t.ink, t.ink3, t.accent, 13.0));
        addr.update(cx, |n, cx| n.set_text(&it.url, cx));
        self.bm_edit = Some(BmEdit { url: it.url, name, addr, folder: it.folder });
        cx.notify();
    }

    fn bm_save_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.bm_edit.take() {
            if let Some(i) = self.bookmarks.find(&e.url) {
                let (name, addr) = (e.name.read(cx).text(), e.addr.read(cx).text());
                self.bookmarks.edit(i, name.trim(), addr.trim(), &e.folder);
            }
        }
        cx.notify();
    }

    /// Import a bookmarks file picked with the shell's file picker.
    fn bm_import(&mut self, cx: &mut Context<Self>) {
        let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
        std::thread::spawn(move || {
            let out = std::process::Command::new("hyprshell-files").arg("--pick").output().ok().filter(|o| o.status.success());
            let _ = tx.send(out.and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.trim().to_string())).filter(|p| !p.is_empty()));
        });
        cx.spawn(async move |this, cx| {
            let path = rx.await.ok().flatten();
            let _ = this.update(cx, |b, cx| match path.and_then(|p| std::fs::read_to_string(p).ok()) {
                Some(text) => {
                    let n = b.bookmarks.import_html(&text);
                    b.say(&if n == 0 { "Nothing new to import".to_string() } else { format!("Imported {n} bookmarks") }, cx);
                }
                None => b.say("No file was chosen", cx),
            });
        })
        .detach();
    }

    fn bm_export(&mut self, cx: &mut Context<Self>) {
        let home = std::env::var("HOME").unwrap_or_default();
        let dir = std::path::Path::new(&home).join("Downloads");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bookmarks.html");
        match std::fs::write(&path, self.bookmarks.export_html()) {
            Ok(_) => self.say(&format!("Saved to {}", path.display()), cx),
            Err(_) => self.say("Couldn't write the file", cx),
        }
    }

    fn bm_all_tabs(&mut self, cx: &mut Context<Self>) {
        let when = glib::DateTime::now_local().ok().and_then(|d| d.format("%b %-d, %-I:%M %p").ok()).map(|s| s.to_string()).unwrap_or_default();
        let folder = format!("Tabs {when}");
        self.bookmarks.new_folder(&folder);
        let mut n = 0;
        let pages: Vec<(String, String)> = self.tabs.iter().filter(|t| !t.private && !t.internal && t.uri.starts_with("http")).map(|t| (t.uri.clone(), t.title.clone())).collect();
        for (uri, title) in pages {
            let title = if title.is_empty() { web::split_uri(&uri).0 } else { title };
            self.bookmarks.add(&uri, &title, &folder);
            n += 1;
        }
        self.bm_folder = Some(folder);
        self.say(&format!("Saved {n} tabs"), cx);
    }

    pub fn bookmarks_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let q = self.bm_search.read(cx).text().trim().to_lowercase();
        let sel = self.bm_folder.clone();
        let folders = self.bookmarks.folders.clone();
        // Left: the folders.
        let mut side = div().w(px(230.0)).flex_none().h_full().flex().flex_col().gap(px(2.0)).p(px(12.0)).border_r_1().border_color(t.rule)
            .child(div().px(px(10.0)).pb(px(8.0)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink3).child("FOLDERS"));
        let mut entries: Vec<(Option<String>, String, usize)> = vec![(None, "All bookmarks".into(), self.bookmarks.items.len())];
        for f in &folders {
            entries.push((Some(f.clone()), f.clone(), self.bookmarks.items.iter().filter(|i| &i.folder == f).count()));
        }
        for (i, (key, label, n)) in entries.into_iter().enumerate() {
            let hid: SharedString = format!("bmf{i}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let on = key == sel;
            let k2 = key.clone();
            side = side.child(
                div().id(hid).h(px(34.0)).px(px(10.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(8.0)).cursor(CursorStyle::PointingHand)
                    .bg(if on { t.sel } else if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.bm_folder = k2.clone(); b.bm_edit = None; cx.notify(); }))
                    .child(icons::icon(if key.is_none() { "star" } else { "folder" }, 15.0, if on { t.ink } else { t.ink2 }, t.accent, false, false))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.0)).font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL }).text_color(if on { t.ink } else { t.ink2 }).child(label))
                    .child(div().text_size(px(11.5)).text_color(t.ink3).child(n.to_string())),
            );
        }
        let new_in = self.bm_new_folder.clone();
        if self.bm_creating {
            let make = self.bm_pill("bmf_make".into(), if self.bm_renaming.is_some() { "Rename" } else { "Add" }, false, true, cx, |b, cx| {
                let name = b.bm_new_folder.read(cx).text();
                if let Some(old) = b.bm_renaming.take() {
                    if b.bookmarks.rename_folder(&old, &name) {
                        b.bm_folder = Some(name.trim().to_string());
                    }
                } else if b.bookmarks.new_folder(&name) {
                    b.bm_folder = Some(name.trim().to_string());
                }
                b.bm_new_folder.update(cx, |i, cx| i.set_text("", cx));
                b.bm_creating = false;
                cx.notify();
            });
            side = side.child(div().mt(px(8.0)).flex().flex_col().gap(px(6.0)).child(div().h(px(32.0)).px(px(10.0)).rounded(px(t.r_sm)).bg(t.ground).border_1().border_color(t.edge).flex().items_center().child(new_in)).child(div().flex().justify_end().child(make)));
        } else {
            let newf = self.bm_pill("bmf_new".into(), "+ New folder", false, false, cx, |b, cx| { b.bm_creating = true; b.want_bm_focus = true; cx.notify(); });
            side = side.child(div().mt(px(8.0)).child(newf));
        }
        if let Some(f) = sel.clone().filter(|f| f != FAVORITES) {
            let (f1, f2) = (f.clone(), f.clone());
            let del = self.bm_pill("bmf_del".into(), "Delete folder", false, false, cx, move |b, cx| { b.bookmarks.delete_folder(&f1); b.bm_folder = None; cx.notify(); });
            let ren = self.bm_pill("bmf_ren".into(), "Rename…", false, false, cx, move |b, cx| {
                b.bm_new_folder.update(cx, |i, cx| i.set_text(&f2, cx));
                b.bm_renaming = Some(f2.clone());
                b.bm_creating = true;
                b.want_bm_focus = true;
                cx.notify();
            });
            side = side.child(div().mt(px(4.0)).flex().gap(px(6.0)).child(ren).child(del));
        }
        if self.bm_creating && self.bm_renaming.is_some() {
            // The "Add" button above acts as "Rename" while a folder is being renamed.
        }

        // Right: the bookmarks.
        let items: Vec<(usize, crate::bookmarks::Item)> = self
            .bookmarks
            .items
            .iter()
            .cloned()
            .enumerate()
            .filter(|(_, i)| sel.as_ref().is_none_or(|f| &i.folder == f))
            .filter(|(_, i)| q.is_empty() || i.title.to_lowercase().contains(&q) || i.url.to_lowercase().contains(&q))
            .collect();
        let editing = self.bm_edit.as_ref().map(|e| (e.url.clone(), e.name.clone(), e.addr.clone(), e.folder.clone()));
        let mut list = div().flex().flex_col().gap(px(2.0));
        if items.is_empty() {
            list = list.child(div().py(px(40.0)).flex().justify_center().text_size(px(13.0)).text_color(t.ink3).child(if q.is_empty() { "No bookmarks here yet. Press Ctrl D on a page to add one." } else { "Nothing matches." }));
        }
        let all_folders = folders.clone();
        for (idx, it) in items {
            let hid: SharedString = format!("bmr{idx}").into();
            let hid2 = hid.clone();
            let over = self.hov(&hid);
            let label = if it.title.is_empty() { web::split_uri(&it.url).0 } else { it.title.clone() };
            let initial = label.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
            if let Some((eu, name_in, addr_in, efolder)) = editing.clone().filter(|e| e.0 == it.url) {
                let mut chips = div().flex().flex_wrap().gap(px(6.0));
                for (k, f) in all_folders.iter().enumerate() {
                    let f2 = f.clone();
                    let chip = self.bm_pill(format!("bme{idx}_{k}"), f, *f == efolder, false, cx, move |b, cx| { if let Some(e) = b.bm_edit.as_mut() { e.folder = f2.clone(); } cx.notify(); });
                    chips = chips.child(chip);
                }
                let save = self.bm_pill(format!("bmsave{idx}"), "Save", false, true, cx, |b, cx| b.bm_save_edit(cx));
                let cancel = self.bm_pill(format!("bmcancel{idx}"), "Cancel", false, false, cx, |b, cx| { b.bm_edit = None; cx.notify(); });
                let _ = eu;
                list = list.child(
                    div().p(px(14.0)).rounded(px(t.r_sm + 2.0)).bg(t.dialog).border_1().border_color(t.edge).flex().flex_col().gap(px(10.0))
                        .child(div().h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.ground).border_1().border_color(t.edge).flex().items_center().child(name_in))
                        .child(div().h(px(34.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.ground).border_1().border_color(t.edge).flex().items_center().child(addr_in))
                        .child(chips)
                        .child(div().flex().gap(px(8.0)).justify_end().child(cancel).child(save)),
                );
                continue;
            }
            let (u_open, u_edit, u_del) = (it.url.clone(), it.url.clone(), it.url.clone());
            let btn = |this: &mut Browser, id: String, glyph: &'static str, cx: &mut Context<Browser>, act: Box<dyn Fn(&mut Browser, &mut Context<Browser>)>| {
                let hid: SharedString = id.into();
                let hid2 = hid.clone();
                let over = this.hov(&hid);
                div().id(hid).size(px(28.0)).rounded(px(7.0)).flex().items_center().justify_center().cursor(CursorStyle::PointingHand)
                    .bg(if over { t.sel } else { gpui::rgba(0) })
                    .on_mouse_down(MouseButton::Left, cx.listener(|_b, _e: &MouseDownEvent, _w, cx| cx.stop_propagation()))
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| act(b, cx)))
                    .child(icons::icon(glyph, 14.0, t.ink2, t.accent, false, false))
                    .into_any_element()
            };
            let up = btn(self, format!("bmu{idx}"), "chevronUp", cx, Box::new(move |b, cx| { b.bookmarks.nudge(idx, false); cx.notify(); }));
            let down = btn(self, format!("bmd{idx}"), "chevronDown", cx, Box::new(move |b, cx| { b.bookmarks.nudge(idx, true); cx.notify(); }));
            let edit = btn(self, format!("bme{idx}"), "pen", cx, Box::new(move |b, cx| b.bm_start_edit(&u_edit, cx)));
            let del = btn(self, format!("bmx{idx}"), "trash", cx, Box::new(move |b, cx| { b.bookmarks.remove(&u_del); cx.notify(); }));
            let icon = self.site_icon(&it.url, 20.0, 6.0, initial, 11.0, false);
            list = list.child(
                div().id(hid).h(px(48.0)).px(px(12.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(12.0)).cursor(CursorStyle::PointingHand)
                    .bg(if over { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.new_tab(Some(u_open.clone()), cx); }))
                    .child(icon)
                    .child(
                        div().flex_1().min_w_0().flex().flex_col()
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(label))
                            .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(11.5)).text_color(t.ink3).child(it.url.clone())),
                    )
                    .children((sel.is_none()).then(|| div().text_size(px(11.5)).text_color(t.ink3).child(it.folder.clone())))
                    .child(div().flex().items_center().children(if over { vec![up, down, edit, del] } else { vec![] })),
            );
        }
        let imp = self.bm_pill("bm_imp".into(), "Import…", false, false, cx, |b, cx| b.bm_import(cx));
        let exp = self.bm_pill("bm_exp".into(), "Export…", false, false, cx, |b, cx| b.bm_export(cx));
        let all = self.bm_pill("bm_all".into(), "Bookmark all tabs", false, false, cx, |b, cx| b.bm_all_tabs(cx));
        let title = sel.clone().unwrap_or_else(|| "All bookmarks".into());
        let search = self.bm_search.clone();
        let main = div().flex_1().min_w_0().h_full().flex().flex_col()
            .child(
                div().px(px(24.0)).pt(px(22.0)).pb(px(12.0)).flex().items_center().gap(px(8.0)).flex_wrap()
                    .child(div().flex_1().min_w(px(160.0)).text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(title))
                    .child(div().w(px(220.0)).h(px(32.0)).px(px(12.0)).rounded(px(t.r_sm)).bg(t.hover).border_1().border_color(t.edge).flex().items_center().child(search))
                    .child(all).child(imp).child(exp),
            )
            .child(div().id("bm_list").flex_1().min_h_0().overflow_y_scroll().px(px(18.0)).pb(px(24.0)).child(list));
        let v = self.springs.enter("e:bookmarks", 200.0, 0.65) as f32;
        div().id("bookmarks_pane").absolute().top(px((1.0 - v) * 24.0)).left_0().size_full().bg(t.ground).opacity(quick(v)).occlude().flex().child(side).child(main).into_any_element()
    }
}

#[allow(dead_code)]
fn _quiet() {
    let _ = Duration::from_secs(0);
}
