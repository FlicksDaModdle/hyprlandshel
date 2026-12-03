//! Several tabs at once, as Firefox has it: Ctrl+click adds a tab to the selection or takes it out,
//! Shift+click takes every tab from the open one to it; a plain click, or going to another tab, ends
//! it. The selected tabs are lit; Ctrl+W closes them all, and a right-click on one of them acts on
//! them all (close, move, pin, mute, reload, duplicate, bookmark, group).

use crate::{bookmarks, windows, Browser};
use gpui::{ClickEvent, Context, Window};

type Row = (String, Box<dyn Fn(&mut Browser, &mut Context<Browser>)>);

impl Browser {
    /// A click on a tab with Ctrl or Shift: the selection changes (true), and the open tab stays.
    pub fn tab_pick_click(&mut self, id: u64, e: &ClickEvent, _w: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = e.modifiers();
        if m.shift && !m.control {
            let pos = |x: u64| self.tabs.iter().position(|t| t.id == x);
            let (Some(a), Some(b)) = (pos(self.current), pos(id)) else { return false };
            let (lo, hi) = (a.min(b), a.max(b));
            self.picked = self.tabs[lo..=hi].iter().map(|t| t.id).collect();
            if self.picked.len() < 2 {
                self.picked.clear();
            }
            cx.notify();
            return true;
        }
        if m.control && !m.shift {
            if self.picked.is_empty() {
                self.picked.push(self.current);
            }
            if let Some(i) = self.picked.iter().position(|x| *x == id) {
                self.picked.remove(i);
                // The open tab taken out: the next of the selection opens, the rest stay picked.
                if id == self.current {
                    if let Some(&n) = self.picked.first() {
                        let keep = self.picked.clone();
                        self.select(n, cx);
                        self.picked = keep;
                    }
                }
            } else {
                self.picked.push(id);
            }
            if self.picked.len() < 2 {
                self.picked.clear();
            }
            cx.notify();
            return true;
        }
        self.picked.clear();
        false
    }

    /// The selected tabs, in the strip's order (only when `id` is one of them and there are two or more).
    pub fn picked_with(&self, id: u64) -> Option<Vec<u64>> {
        (self.picked.len() > 1 && self.picked.contains(&id)).then(|| self.tabs.iter().filter(|t| self.picked.contains(&t.id)).map(|t| t.id).collect())
    }

    /// Whether this tab is lit as selected (the open one is lit by being open).
    pub fn is_picked(&self, id: u64) -> bool {
        self.picked.len() > 1 && self.picked.contains(&id)
    }

    /// Ctrl+W with a selection: all of it.
    pub fn close_picked(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(ids) = self.picked_with(self.current) else { return false };
        self.picked.clear();
        for id in ids {
            self.close_tab(id, cx);
        }
        true
    }

    /// The right-click menu for a tab in a selection.
    pub fn picked_rows(&self, ids: Vec<u64>, cx: &Context<Self>) -> Vec<Row> {
        let n = ids.len();
        let all_pinned = ids.iter().all(|i| self.tabs.iter().any(|t| t.id == *i && t.pinned));
        let all_muted = ids.iter().all(|i| self.tabs.iter().any(|t| t.id == *i && t.muted));
        let mut rows: Vec<Row> = vec![];
        let v = ids.clone();
        rows.push((format!("Reload {n} tabs"), Box::new(move |b, _cx| {
            for id in &v {
                b.engine.send(crate::engine::Cmd::Reload(*id));
            }
        })));
        let v = ids.clone();
        rows.push((if all_pinned { format!("Unpin {n} tabs") } else { format!("Pin {n} tabs") }, Box::new(move |b, cx| {
            for id in &v {
                if b.tabs.iter().any(|t| t.id == *id && t.pinned == all_pinned) {
                    b.toggle_pin(*id, cx);
                }
            }
        })));
        let v = ids.clone();
        rows.push((if all_muted { format!("Unmute {n} tabs") } else { format!("Mute {n} tabs") }, Box::new(move |b, cx| {
            for id in &v {
                if b.tabs.iter().any(|t| t.id == *id && t.muted == all_muted) {
                    b.toggle_mute(*id, cx);
                }
            }
        })));
        let v = ids.clone();
        rows.push((format!("Duplicate {n} tabs"), Box::new(move |b, cx| {
            for id in &v {
                b.duplicate(*id, cx);
            }
        })));
        let v = ids.clone();
        rows.push((format!("Put {n} tabs to sleep"), Box::new(move |b, cx| b.sleep_now(v.clone(), cx))));
        let v = ids.clone();
        rows.push((format!("Bookmark {n} tabs"), Box::new(move |b, cx| {
            let mut added = 0;
            for id in &v {
                let Some(t) = b.tabs.iter().find(|t| t.id == *id) else { continue };
                if t.internal || crate::web::is_newtab(&t.uri) || b.bookmarks.has(&t.uri) {
                    continue;
                }
                let title = if t.title.is_empty() { crate::web::split_uri(&t.uri).0 } else { t.title.clone() };
                let uri = t.uri.clone();
                b.bookmarks.add(&uri, &title, bookmarks::FAVORITES);
                added += 1;
            }
            b.say(&if added == 0 { "They're bookmarked already".to_string() } else { format!("{added} bookmarked in Favorites") }, cx);
        })));
        rows.push(("-".into(), Box::new(|_b, _cx| {})));
        // Out of this window: to a new one together, or to another.
        if ids.len() < self.tabs.len() {
            let v = ids.clone();
            rows.push((format!("Move {n} tabs to new window"), Box::new(move |b, cx| b.move_picked_out(v.clone(), cx))));
        }
        for (_k, w, name) in windows::others(self.wid, self.private_win, cx) {
            let v = ids.clone();
            rows.push((format!("Move {n} tabs to “{name}”"), Box::new(move |b, cx| {
                for id in &v {
                    b.move_tab(*id, Some(w.clone()), cx);
                }
            })));
        }
        let v = ids.clone();
        rows.push((format!("Add {n} tabs to new group"), Box::new(move |b, cx| {
            let gid = b.groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
            if let Some((first, rest)) = v.split_first() {
                b.new_group(*first, cx);
                for id in rest {
                    b.add_to_group(*id, gid, cx);
                }
            }
        })));
        for g in self.groups.clone() {
            let label = self.group_label(g.id);
            let v = ids.clone();
            rows.push((format!("Add {n} tabs to “{label}”"), Box::new(move |b, cx| {
                for id in &v {
                    b.add_to_group(*id, g.id, cx);
                }
            })));
        }
        rows.push(("-".into(), Box::new(|_b, _cx| {})));
        let v = ids.clone();
        rows.push((format!("Close {n} tabs"), Box::new(move |b, cx| {
            b.picked.clear();
            for id in &v {
                b.close_tab(*id, cx);
            }
        })));
        rows
    }

    /// The selected tabs into a window of their own, together, in their order.
    fn move_picked_out(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        if ids.len() >= self.tabs.len() {
            return;
        }
        self.picked.clear();
        if self.pip.as_ref().is_some_and(|p| ids.contains(&p.0)) {
            self.stop_pip(false, true, cx);
        }
        if ids.contains(&self.current) {
            let ix = self.tabs.iter().position(|t| t.id == self.current).unwrap_or(0);
            let next = self.tabs.iter().skip(ix).chain(self.tabs.iter().take(ix).rev()).find(|t| !ids.contains(&t.id)).map(|t| t.id);
            if let Some(n) = next {
                self.select(n, cx);
            }
        }
        let mut moved = vec![];
        for id in &ids {
            if let Some(i) = self.tabs.iter().position(|t| t.id == *id) {
                let mut t = self.tabs.remove(i);
                t.group = None;
                t.pinned = false;
                moved.push(t);
            }
        }
        self.normalize_groups();
        self.sync_out();
        self.save();
        cx.defer(move |cx| windows::open(windows::Init::Adopt(moved), cx));
        cx.notify();
    }
}
