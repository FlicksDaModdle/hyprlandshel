//! Tab groups: tabs kept together under a name and a colour, folded away when not needed, kept with
//! the session; a group that is closed is kept too (All tabs brings it back).

use crate::{icons, Browser};
use gpui::{div, prelude::*, px, ClickEvent, Context, CursorStyle, FontWeight, MouseButton, MouseDownEvent, Rgba, SharedString};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: u32,
    pub name: String,
    pub color: u8,
    pub collapsed: bool,
}

/// A closed group, kept to bring back: its name, colour and pages (address, title).
#[derive(Clone, Debug)]
pub struct SavedGroup {
    pub name: String,
    pub color: u8,
    pub tabs: Vec<(String, String)>,
}

pub const COLORS: &[(&str, u32)] = &[
    ("Grey", 0x9aa0a6),
    ("Blue", 0x7fa8f5),
    ("Red", 0xf07b72),
    ("Yellow", 0xf5c94c),
    ("Green", 0x6cc28a),
    ("Pink", 0xf582c0),
    ("Purple", 0xb987f5),
    ("Cyan", 0x5fcfe0),
    ("Orange", 0xf59f5c),
];

pub fn color(c: u8) -> Rgba {
    gpui::rgb(COLORS[c as usize % COLORS.len()].1)
}

fn saved_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::Path::new(&home).join(".config/hyprshell-browser-wpe/groups.json")
}

pub fn load_saved() -> Vec<SavedGroup> {
    let v: Value = std::fs::read_to_string(saved_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|g| SavedGroup {
                    name: g["name"].as_str().unwrap_or("").to_string(),
                    color: g["color"].as_u64().unwrap_or(0) as u8,
                    tabs: g["tabs"].as_array().map(|t| t.iter().filter_map(|x| Some((x["url"].as_str()?.to_string(), x["title"].as_str().unwrap_or("").to_string()))).collect()).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn store_saved(s: &[SavedGroup]) {
    let v: Vec<Value> = s.iter().map(|g| json!({ "name": g.name, "color": g.color, "tabs": g.tabs.iter().map(|(u, t)| json!({ "url": u, "title": t })).collect::<Vec<_>>() })).collect();
    if let Some(d) = saved_path().parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(saved_path(), Value::Array(v).to_string());
}

pub fn groups_json(g: &[Group]) -> Value {
    Value::Array(g.iter().map(|g| json!({ "id": g.id, "name": g.name, "color": g.color, "collapsed": g.collapsed })).collect())
}

pub fn groups_from(v: &Value) -> Vec<Group> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|g| Some(Group { id: g["id"].as_u64()? as u32, name: g["name"].as_str().unwrap_or("").to_string(), color: g["color"].as_u64().unwrap_or(0) as u8, collapsed: g["collapsed"].as_bool().unwrap_or(false) }))
                .collect()
        })
        .unwrap_or_default()
}

impl Browser {
    pub fn group(&self, g: u32) -> Option<&Group> {
        self.groups.iter().find(|x| x.id == g)
    }

    pub fn group_label(&self, g: u32) -> String {
        match self.group(g) {
            Some(x) if !x.name.trim().is_empty() => x.name.clone(),
            Some(x) => COLORS[x.color as usize % COLORS.len()].0.to_string() + " group",
            None => String::new(),
        }
    }

    /// The members of a group sit together, where its first one is; a group with none left goes.
    pub fn normalize_groups(&mut self) {
        let mut order: Vec<usize> = vec![];
        let mut placed = std::collections::HashSet::new();
        for i in 0..self.tabs.len() {
            if placed.contains(&i) {
                continue;
            }
            match self.tabs[i].group {
                Some(g) if !self.tabs[i].pinned => {
                    for j in i..self.tabs.len() {
                        if self.tabs[j].group == Some(g) && !self.tabs[j].pinned && placed.insert(j) {
                            order.push(j);
                        }
                    }
                }
                _ => {
                    placed.insert(i);
                    order.push(i);
                }
            }
        }
        let mut old: Vec<Option<crate::Tab>> = std::mem::take(&mut self.tabs).into_iter().map(Some).collect();
        self.tabs = order.into_iter().filter_map(|i| old[i].take()).collect();
        let used: std::collections::HashSet<u32> = self.tabs.iter().filter_map(|t| t.group).collect();
        self.groups.retain(|g| used.contains(&g.id));
    }

    /// A new group holding this tab, with its name being typed.
    pub fn new_group(&mut self, tab: u64, cx: &mut Context<Self>) {
        let id = self.groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        let used: Vec<u8> = self.groups.iter().map(|g| g.color).collect();
        let color = (1..COLORS.len() as u8).find(|c| !used.contains(c)).unwrap_or(id as u8 % COLORS.len() as u8);
        self.groups.push(Group { id, name: String::new(), color, collapsed: false });
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
            t.pinned = false;
            t.group = Some(id);
        }
        self.normalize_groups();
        self.save();
        self.rename_group(id, cx);
    }

    pub fn add_to_group(&mut self, tab: u64, g: u32, cx: &mut Context<Self>) {
        // Next to the group's last tab.
        let Some(from) = self.tabs.iter().position(|t| t.id == tab) else { return };
        let mut t = self.tabs.remove(from);
        t.group = Some(g);
        t.pinned = false;
        let at = self.tabs.iter().rposition(|x| x.group == Some(g)).map(|i| i + 1).unwrap_or(self.tabs.len());
        self.tabs.insert(at, t);
        if let Some(gr) = self.groups.iter_mut().find(|x| x.id == g) {
            gr.collapsed = false;
        }
        self.normalize_groups();
        self.save();
        cx.notify();
    }

    /// Out of its group, just after it.
    pub fn remove_from_group(&mut self, tab: u64, cx: &mut Context<Self>) {
        let Some(from) = self.tabs.iter().position(|t| t.id == tab) else { return };
        let Some(g) = self.tabs[from].group else { return };
        let mut t = self.tabs.remove(from);
        t.group = None;
        let at = self.tabs.iter().rposition(|x| x.group == Some(g)).map(|i| i + 1).unwrap_or(from.min(self.tabs.len()));
        self.tabs.insert(at, t);
        self.normalize_groups();
        self.save();
        cx.notify();
    }

    pub fn toggle_group(&mut self, g: u32, cx: &mut Context<Self>) {
        let mut folded = false;
        if let Some(gr) = self.groups.iter_mut().find(|x| x.id == g) {
            gr.collapsed = !gr.collapsed;
            folded = gr.collapsed;
        }
        // Folding away the group the tab in view is in: the nearest tab outside it comes forward.
        if folded && self.tabs.iter().any(|t| t.id == self.current && t.group == Some(g)) {
            let ix = self.tabs.iter().position(|t| t.id == self.current).unwrap_or(0);
            let next = self.tabs[ix..].iter().find(|t| t.group != Some(g)).or_else(|| self.tabs[..ix].iter().rev().find(|t| t.group != Some(g))).map(|t| t.id);
            match next {
                Some(n) => self.select(n, cx),
                None => {
                    self.new_tab(None, cx);
                }
            }
        }
        self.save();
        cx.notify();
    }

    pub fn ungroup(&mut self, g: u32, cx: &mut Context<Self>) {
        for t in self.tabs.iter_mut().filter(|t| t.group == Some(g)) {
            t.group = None;
        }
        self.groups.retain(|x| x.id != g);
        self.save();
        cx.notify();
    }

    pub fn recolor_group(&mut self, g: u32, c: u8, cx: &mut Context<Self>) {
        if let Some(gr) = self.groups.iter_mut().find(|x| x.id == g) {
            gr.color = c;
        }
        self.save();
        cx.notify();
    }

    /// Its tabs close; the group is kept to bring back from All tabs.
    pub fn close_group(&mut self, g: u32, cx: &mut Context<Self>) {
        let Some(gr) = self.group(g).cloned() else { return };
        let tabs: Vec<(u64, String, String, bool)> = self.tabs.iter().filter(|t| t.group == Some(g)).map(|t| (t.id, t.uri.clone(), t.title.clone(), t.private)).collect();
        let pages: Vec<(String, String)> = tabs.iter().filter(|(_, u, _, p)| !p && !crate::web::is_newtab(u)).map(|(_, u, t, _)| (u.clone(), t.clone())).collect();
        if !pages.is_empty() {
            self.saved_groups.retain(|s| s.name != gr.name || gr.name.is_empty());
            self.saved_groups.insert(0, SavedGroup { name: gr.name.clone(), color: gr.color, tabs: pages });
            self.saved_groups.truncate(30);
            store_saved(&self.saved_groups);
        }
        for (id, ..) in tabs {
            self.close_tab(id, cx);
        }
        self.groups.retain(|x| x.id != g);
        self.save();
        self.say(&format!("“{}” closed: All tabs (Ctrl+Shift+A) brings it back", self.group_label_of(&gr)), cx);
    }

    fn group_label_of(&self, g: &Group) -> String {
        if g.name.trim().is_empty() { format!("{} group", COLORS[g.color as usize % COLORS.len()].0) } else { g.name.clone() }
    }

    /// A kept group, open again: its pages in tabs of a group of its own (they load when shown).
    pub fn reopen_group(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.saved_groups.len() {
            return;
        }
        let s = self.saved_groups.remove(i);
        store_saved(&self.saved_groups);
        let id = self.groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        self.groups.push(Group { id, name: s.name, color: s.color, collapsed: false });
        let mut first = None;
        for (u, title) in s.tabs {
            self.lazy_tab(u, title, false);
            if let Some(t) = self.tabs.last_mut() {
                t.group = Some(id);
                first.get_or_insert(t.id);
            }
        }
        self.normalize_groups();
        if let Some(f) = first {
            self.select(f, cx);
        }
        self.save();
        cx.notify();
    }

    pub fn rename_group(&mut self, g: u32, cx: &mut Context<Self>) {
        let name = self.group(g).map(|x| x.name.clone()).unwrap_or_default();
        self.g_input.update(cx, |i, cx| i.set_text(&name, cx));
        self.g_editing = Some(g);
        self.want_g_focus = true;
        self.editing = false;
        cx.notify();
    }

    pub fn finish_rename(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(g) = self.g_editing.take() else { return };
        if keep {
            let name = self.g_input.read(cx).text().trim().to_string();
            if let Some(gr) = self.groups.iter_mut().find(|x| x.id == g) {
                gr.name = name;
            }
            self.save();
        }
        self.want_page = true;
        cx.notify();
    }

    /// The group's chip in the tab bar: its colour and name (and how many it holds, folded); a click
    /// folds it, a right click is its menu.
    pub fn group_chip(&mut self, g: u32, h: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(gr) = self.group(g).cloned() else { return div().into_any_element() };
        let c = color(gr.color);
        let n = self.tabs.iter().filter(|x| x.group == Some(g)).count();
        let hid: SharedString = format!("grp{g}").into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        let mut chip = div().id(hid).h(px(h)).flex_none().px(px(9.0)).rounded(px((t.r_sm - 2.0).max(4.0))).flex().items_center().gap(px(6.0)).cursor(CursorStyle::PointingHand)
            .bg(crate::with_alpha(c, if over { 0.34 } else { 0.22 }))
            .on_hover(cx.listener(move |b, hv: &bool, _w, cx| {
                if *hv { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { if b.g_editing != Some(g) { b.toggle_group(g, cx) } }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |b, e: &MouseDownEvent, _w, cx| { b.editing = false; b.gmenu = Some((g, e.position)); cx.notify(); }));
        chip = chip.child(div().size(px(8.0)).rounded_full().bg(c));
        if self.g_editing == Some(g) {
            chip = chip.child(div().w(px(120.0)).child(self.g_input.clone()));
        } else {
            if !gr.name.trim().is_empty() {
                chip = chip.child(div().max_w(px(140.0)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(gr.name.clone()));
            }
            if gr.collapsed {
                chip = chip.child(div().text_size(px(11.0)).font_weight(FontWeight::MEDIUM).text_color(t.ink2).child(format!("{n}")));
            }
        }
        chip.into_any_element()
    }

    /// The group's row in the sidebar: colour, name, how many, and the fold arrow.
    pub fn group_header(&mut self, g: u32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let Some(gr) = self.group(g).cloned() else { return div().into_any_element() };
        let c = color(gr.color);
        let n = self.tabs.iter().filter(|x| x.group == Some(g)).count();
        let hid: SharedString = format!("grh{g}").into();
        let hid2 = hid.clone();
        let over = self.hov(&hid);
        let name = self.group_label(g);
        let mut row = div().id(hid).h(px(32.0)).px(px(8.0)).rounded(px(t.r_sm)).flex().items_center().gap(px(9.0)).cursor(CursorStyle::PointingHand)
            .bg(if over { t.hover } else { gpui::rgba(0) })
            .on_hover(cx.listener(move |b, hv: &bool, _w, cx| {
                if *hv { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                cx.notify();
            }))
            .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { if b.g_editing != Some(g) { b.toggle_group(g, cx) } }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |b, e: &MouseDownEvent, _w, cx| { b.editing = false; b.gmenu = Some((g, e.position)); cx.notify(); }))
            .child(div().w(px(20.0)).flex().justify_center().child(div().size(px(10.0)).rounded_full().bg(c)));
        if self.g_editing == Some(g) {
            row = row.child(div().flex_1().child(self.g_input.clone()));
        } else {
            row = row
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.ink).child(name))
                .child(div().text_size(px(11.5)).text_color(t.ink3).child(format!("{n}")))
                .child(icons::icon(if gr.collapsed { "chevronRight" } else { "chevronDown" }, 13.0, t.ink3, t.ink3, false, false));
        }
        row.into_any_element()
    }

    /// A group's menu: name, colour (a row of swatches), a new tab in it, ungroup, close.
    pub fn group_menu(&mut self, g: u32, x: f32, y: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = self.theme;
        let cur = self.group(g).map(|x| x.color).unwrap_or(0);
        let mut swatches = div().flex().gap(px(4.0)).px(px(10.0)).py(px(8.0));
        for (i, _) in COLORS.iter().enumerate() {
            let c = i as u8;
            let sid: SharedString = format!("gsw{i}").into();
            swatches = swatches.child(
                div().id(sid).size(px(18.0)).rounded_full().bg(color(c)).cursor(CursorStyle::PointingHand)
                    .border_2().border_color(if c == cur { t.ink } else { gpui::rgba(0) })
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| b.recolor_group(g, c, cx))),
            );
        }
        type Act = Box<dyn Fn(&mut Browser, &mut Context<Browser>)>;
        let rows: Vec<(&str, &str, Act)> = vec![
            ("pen", "Rename group", Box::new(move |b, cx| b.rename_group(g, cx))),
            ("plus", "New tab in group", Box::new(move |b, cx| {
                b.new_tab(None, cx);
                let id = b.current;
                b.add_to_group(id, g, cx);
            })),
            ("layout", "Ungroup", Box::new(move |b, cx| b.ungroup(g, cx))),
            ("x", "Close group", Box::new(move |b, cx| b.close_group(g, cx))),
        ];
        let mut m = div().absolute().left(px(x)).top(px(y)).w(px(crate::MENU_W)).rounded(px((t.r_sm + 8.0).min(18.0))).bg(t.dialog).border_1().border_color(crate::with_alpha(t.ink, 0.12)).shadow_lg().p(px(5.0)).flex().flex_col().occlude()
            .child(crate::accent_edge(&t, (t.r_sm + 8.0).min(18.0)))
            .child(swatches).child(div().h(px(1.0)).mx(px(8.0)).my(px(4.0)).bg(t.rule));
        for (i, (icon, label, run)) in rows.into_iter().enumerate() {
            let hid: SharedString = format!("gm{i}").into();
            let hid2 = hid.clone();
            let run = std::rc::Rc::new(run);
            m = m.child(
                div().id(hid.clone()).h(px(crate::MENU_ROW)).px(px(10.0)).rounded(px(t.r_sm.min(10.0))).flex().items_center().gap(px(9.0)).text_size(px(13.0)).text_color(t.ink).cursor(CursorStyle::PointingHand)
                    .bg(if self.hov(&hid) { t.hover } else { gpui::rgba(0) })
                    .on_hover(cx.listener(move |b, hv: &bool, _w, cx| {
                        if *hv { b.hovered = Some(hid2.to_string()) } else if b.hovered.as_deref() == Some(hid2.as_ref()) { b.hovered = None }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |b, _e: &ClickEvent, _w, cx| { b.gmenu = None; run(b, cx); }))
                    .child(icons::icon(icon, 15.0, t.ink2, t.accent, false, false))
                    .child(label.to_string()),
            );
        }
        div().id("gm_scrim").absolute().size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.gmenu = None; b.scrim_closed = std::time::Instant::now(); cx.notify(); }))
            .on_mouse_down(MouseButton::Right, cx.listener(|b, _e: &MouseDownEvent, _w, cx| { b.gmenu = None; cx.notify(); }))
            .child(m)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_round_trip() {
        let g = vec![Group { id: 3, name: "Work".into(), color: 2, collapsed: true }];
        assert_eq!(groups_from(&groups_json(&g)), g);
    }
}
