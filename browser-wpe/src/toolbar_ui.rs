//! The toolbar, made to measure (as Firefox has it): right-click it, Customize toolbar…, and its
//! items are dragged about — moved along it, taken off to the palette under it, or brought onto it
//! from there. The address field moves like the rest (it can't be taken off). The bead at its start,
//! and the main menu and the window's buttons at its end, stay where they are.

use crate::{with_alpha, Browser, Style};
use gpui::{div, prelude::*, px, Context, CursorStyle, FontWeight, Window};
use hyprshell_gpui_kit::{icons, theme::Theme};

/// What can be on the toolbar: its name, icon and label.
pub const ITEMS: [(&str, &str, &str); 13] = [
    ("side", "panelsTopLeft", "Sidebar"),
    ("back", "chevronLeft", "Back"),
    ("fwd", "chevronRight", "Forward"),
    ("reload", "rotateCw", "Reload"),
    ("address", "search", "Address field"),
    ("downloads", "downloadTray", "Downloads"),
    ("history", "timer", "History"),
    ("bookmarks", "list", "Bookmarks"),
    ("passwords", "key", "Passwords"),
    ("settings", "settings", "Settings"),
    ("newtab", "newTab", "New tab"),
    ("private", "shield", "New private tab"),
    ("space", "", "Flexible space"),
];

pub fn item(id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    ITEMS.iter().find(|i| i.0 == id).copied()
}

pub fn defaults(style: Style) -> Vec<String> {
    let ids: &[&str] = match style {
        Style::Classic => &["side", "back", "fwd", "reload", "address", "downloads"],
        // Arc: the row over the address field, then the field (anything after it: a row under it).
        Style::Arc => &["back", "fwd", "reload", "space", "downloads", "address"],
        _ => &["side", "back", "fwd", "address", "downloads"],
    };
    ids.iter().map(|s| s.to_string()).collect()
}

/// An item being dragged: what it is, and where on the toolbar it was (None: from the palette).
#[derive(Clone)]
pub struct TbDrag {
    pub id: String,
    pub from: Option<usize>,
}

/// The picture under the pointer as an item is dragged.
pub struct Ghost {
    icon: &'static str,
    label: &'static str,
    theme: Theme,
}

impl Render for Ghost {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div().h(px(32.0)).px(px(10.0)).rounded(px(t.r_sm)).bg(t.dialog).border_1().border_color(with_alpha(t.accent, 0.7)).shadow_md()
            .flex().items_center().gap(px(7.0))
            .children((!self.icon.is_empty()).then(|| icons::icon(self.icon, 15.0, t.ink2, t.accent, false, false)))
            .child(div().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink).child(self.label))
    }
}

impl Browser {
    /// The toolbar's items for this style, in order (the address field always among them).
    pub fn toolbar_items(&self) -> Vec<String> {
        let saved = match self.style {
            Style::Classic => &self.prefs.toolbar_classic,
            Style::Arc => &self.prefs.toolbar_arc,
            _ => &self.prefs.toolbar_safari,
        };
        let mut v: Vec<String> = if saved.is_empty() { defaults(self.style) } else { saved.iter().filter(|i| item(i).is_some()).cloned().collect() };
        if !v.iter().any(|i| i == "address") {
            v.push("address".into());
        }
        v
    }

    fn set_toolbar(&mut self, v: Vec<String>, cx: &mut Context<Self>) {
        let style = self.style;
        let v = if v == defaults(style) { vec![] } else { v };
        self.set_prefs(move |p| match style {
            Style::Classic => p.toolbar_classic = v,
            Style::Arc => p.toolbar_arc = v,
            _ => p.toolbar_safari = v,
        }, cx);
    }

    /// An item dropped on the toolbar: before `at` (None: at its end).
    pub fn tb_drop(&mut self, d: &TbDrag, at: Option<usize>, cx: &mut Context<Self>) {
        let mut v = self.toolbar_items();
        let mut at = at.unwrap_or(v.len());
        if let Some(from) = d.from {
            if from < v.len() {
                v.remove(from);
                if from < at {
                    at -= 1;
                }
            }
        } else if d.id != "space" && v.iter().any(|i| *i == d.id) {
            return;
        }
        v.insert(at.min(v.len()), d.id.clone());
        self.set_toolbar(v, cx);
    }

    /// An item dropped on the palette: off the toolbar (not the address field).
    pub fn tb_remove(&mut self, d: &TbDrag, cx: &mut Context<Self>) {
        let Some(from) = d.from else { return };
        if d.id == "address" {
            return;
        }
        let mut v = self.toolbar_items();
        if from < v.len() {
            v.remove(from);
            self.set_toolbar(v, cx);
        }
    }

    pub fn start_customizing(&mut self, cx: &mut Context<Self>) {
        self.close_menus();
        self.customizing = true;
        cx.notify();
    }

    /// One item as it sits on the toolbar while customizing: draggable, and a place to drop another
    /// before it.
    pub fn tb_slot(&mut self, i: usize, id: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some((id, icon, label)) = item(id) else { return div().into_any_element() };
        let theme = t;
        let base = div().id(gpui::SharedString::from(format!("tbs{i}"))).h(px(32.0)).rounded(px(t.r_sm)).flex().items_center().justify_center().cursor(CursorStyle::OpenHand)
            .border_1().border_color(with_alpha(t.ink, 0.22)).bg(t.hover)
            .drag_over::<TbDrag>(move |s, _d, _w, _cx| s.border_color(theme.accent).border_l_2())
            .on_drag(TbDrag { id: id.to_string(), from: Some(i) }, move |_d, _at, _w, cx| cx.new(|_| Ghost { icon, label, theme }))
            .on_drop(cx.listener(move |b, d: &TbDrag, _w, cx| b.tb_drop(d, Some(i), cx)));
        match id {
            "address" => base.flex_1().min_w(px(120.0)).gap(px(7.0))
                .child(icons::icon("search", 14.0, t.ink3, t.accent, false, false))
                .child(div().text_size(px(12.5)).text_color(t.ink3).child("Address field"))
                .into_any_element(),
            "space" => base.flex_1().min_w(px(14.0)).into_any_element(),
            _ => base.w(px(32.0)).child(icons::icon(icon, 15.0, t.ink2, t.accent, false, false)).into_any_element(),
        }
    }

    /// Under the toolbar while customizing: what can be put on it, Restore defaults and Done.
    pub fn customize_panel(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let on: Vec<String> = self.toolbar_items();
        let v = self.springs.enter("e:customize", 220.0, 0.7) as f32;
        let mut grid = div().flex().flex_wrap().gap(px(10.0));
        for (id, icon, label) in ITEMS {
            if id != "space" && on.iter().any(|i| i == id) {
                continue;
            }
            let theme = t;
            let hid = gpui::SharedString::from(format!("tbp_{id}"));
            let over = self.hov(&hid);
            grid = grid.child(
                div().id(hid.clone()).w(px(104.0)).h(px(78.0)).rounded(px(t.r_sm + 2.0)).flex().flex_col().items_center().justify_center().gap(px(8.0)).cursor(CursorStyle::OpenHand)
                    .bg(if over { t.sel } else { t.hover }).border_1().border_color(with_alpha(t.ink, 0.08))
                    .on_hover(cx.listener(move |b, h: &bool, _w, cx| {
                        if *h { b.hovered = Some(hid.to_string()) } else if b.hovered.as_deref() == Some(hid.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_drag(TbDrag { id: id.to_string(), from: None }, move |_d, _at, _w, cx| cx.new(|_| Ghost { icon, label, theme }))
                    .child(if icon.is_empty() {
                        div().w(px(34.0)).h(px(18.0)).rounded(px(4.0)).border_1().border_color(t.ink3).into_any_element()
                    } else {
                        icons::icon(icon, 18.0, t.ink2, t.accent, false, false).into_any_element()
                    })
                    .child(div().text_size(px(11.5)).text_color(t.ink2).text_center().child(label)),
            );
        }
        let reset = self.s_pill("tb_reset".into(), "Restore defaults", cx, |b, cx| {
            let d = crate::toolbar_ui::defaults(b.style);
            b.set_toolbar(d, cx);
        });
        let done = self.s_pill("tb_done".into(), "Done", cx, |b, cx| {
            b.customizing = false;
            cx.notify();
        });
        let theme = t;
        div().id("tb_panel").absolute().top(px((1.0 - v) * 16.0)).left_0().size_full().opacity(crate::quick(v)).bg(t.ground).occlude().overflow_y_scroll()
            .drag_over::<TbDrag>(move |s, _d, _w, _cx| s.bg(hyprshell_gpui_kit::theme::mix(theme.ground, theme.accent, 0.06)))
            .on_drop(cx.listener(|b, d: &TbDrag, _w, cx| b.tb_remove(d, cx)))
            .child(
                div().max_w(px(760.0)).mx_auto().px(px(28.0)).py(px(26.0)).flex().flex_col().gap(px(16.0))
                    .child(div().flex().items_center().justify_between()
                        .child(div().text_size(px(20.0)).font_weight(FontWeight::BOLD).text_color(t.ink).child("Customize toolbar"))
                        .child(div().flex().gap(px(8.0)).child(reset).child(done)))
                    .child(div().text_size(px(13.0)).text_color(t.ink2).child("Drag items onto the toolbar above, or along it to move them. Drag one down here to take it off."))
                    .child(grid),
            )
            .into_any_element()
    }
}
