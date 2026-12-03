//! Sleeping tabs: one not looked at for a while is let go (its page and web process end; the tab
//! stays, with its history and where it was scrolled), and wakes when it is shown. Pages with
//! something to lose (a form filled in, sound or video playing, a call) stay awake, as do pinned
//! tabs, private ones and sites the person exempts. Short of memory, the tabs longest unseen go
//! sooner.

use crate::engine::Cmd;
use crate::{web, Browser};
use gpui::Context;
use std::time::{Duration, Instant};

/// The share of memory still free, in percent.
fn memory_free() -> Option<u64> {
    let m = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb = |k: &str| m.lines().find(|l| l.starts_with(k))?.split_whitespace().nth(1)?.parse::<u64>().ok();
    Some(kb("MemAvailable:")? * 100 / kb("MemTotal:")?.max(1))
}

pub fn site(uri: &str) -> String {
    let h = web::split_uri(uri).0;
    h.strip_prefix("www.").unwrap_or(&h).to_string()
}

impl Browser {
    /// Could this tab be put to sleep at all (`by_hand`: the person asked)?
    pub fn can_sleep(&self, id: u64, by_hand: bool) -> bool {
        let Some(t) = self.tabs.iter().find(|t| t.id == id) else { return false };
        if t.lazy || t.private || t.internal || t.crashed || web::is_newtab(&t.uri) || t.uri.is_empty() {
            return false;
        }
        if self.dock.as_ref().is_some_and(|d| d.id == id) || self.pip.as_ref().is_some_and(|p| p.0 == id) {
            return false;
        }
        by_hand || !(t.id == self.current || t.pinned || (t.audio && !t.muted) || t.loading || self.prefs.awake_sites.contains(&site(&t.uri)))
    }

    /// Once a second: tabs out of sight for longer than Settings says are put to sleep; with little
    /// memory left, the one longest unseen (a minute at least), one every ten seconds.
    pub fn sleep_tick(&mut self, cx: &mut Context<Self>) {
        let after = self.prefs.sleep_after;
        if after == 0 {
            return;
        }
        let limit = Duration::from_secs(after as u64 * 60);
        let mut go: Vec<u64> = self.tabs.iter().filter(|t| t.seen.elapsed() >= limit && self.can_sleep(t.id, false)).map(|t| t.id).collect();
        if go.is_empty() && self.prefs.sleep_pressure && self.pressure_at.is_none_or(|t| t.elapsed() >= Duration::from_secs(10)) {
            self.pressure_at = Some(Instant::now());
            if memory_free().is_some_and(|f| f < 12) {
                let oldest = self.tabs.iter().filter(|t| t.seen.elapsed() >= Duration::from_secs(60) && self.can_sleep(t.id, false)).max_by_key(|t| t.seen.elapsed()).map(|t| t.id);
                go.extend(oldest);
            }
        }
        for id in go {
            // Not asked again until it has had its time over.
            if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                t.seen = Instant::now();
            }
            self.engine.send(Cmd::Sleep { id, force: false });
        }
        let _ = cx;
    }

    /// The person puts these to sleep. The one in view gives way to the nearest tab that is staying.
    pub fn sleep_now(&mut self, ids: Vec<u64>, cx: &mut Context<Self>) {
        self.close_menus();
        let ids: Vec<u64> = ids.into_iter().filter(|&i| self.can_sleep(i, true)).collect();
        if ids.is_empty() {
            self.say("Nothing there to put to sleep", cx);
            return;
        }
        if ids.contains(&self.current) {
            let at = self.tabs.iter().position(|t| t.id == self.current).unwrap_or(0);
            let next = self.tabs[at..].iter().chain(self.tabs[..at].iter().rev()).find(|t| !ids.contains(&t.id)).map(|t| t.id);
            match next {
                Some(n) => self.select(n, cx),
                None => self.new_tab(None, cx),
            }
        }
        self.picked.clear();
        for id in ids {
            self.engine.send(Cmd::Sleep { id, force: true });
        }
        cx.notify();
    }

    pub fn slept(&mut self, id: u64, title: String, uri: String, cx: &mut Context<Self>) {
        let current = self.current == id;
        let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) else { return };
        t.lazy = true;
        t.loading = false;
        t.audio = false;
        if !title.is_empty() {
            t.title = title;
        }
        if !uri.is_empty() {
            t.uri = uri;
        }
        self.save();
        let current = current && self.current == id;
        // Shown again while it was being put away: straight back.
        if current {
            self.select(id, cx);
        }
        cx.notify();
    }

    pub fn stayed(&mut self, asked: bool, cx: &mut Context<Self>) {
        if asked {
            self.say("A tab in a call or sharing the screen stays awake", cx);
        }
    }

    pub fn toggle_awake_site(&mut self, id: u64, cx: &mut Context<Self>) {
        self.close_menus();
        let Some(s) = self.tabs.iter().find(|t| t.id == id).map(|t| site(&t.uri)).filter(|s| !s.is_empty()) else { return };
        let on = self.prefs.awake_sites.contains(&s);
        self.say(&if on { format!("{s} may sleep again") } else { format!("{s} stays awake") }, cx);
        self.set_prefs(move |p| if on { p.awake_sites.retain(|x| *x != s) } else { p.awake_sites.push(s.clone()) }, cx);
    }
}
