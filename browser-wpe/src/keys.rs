//! Every shortcut the browser has, by action, with its defaults and what the person has changed:
//! `~/.config/hyprshell-browser-wpe/shortcuts.json`, as { "action": ["ctrl+t", ...] } for each one
//! that was changed (an empty list means no shortcut).

use gpui::Keystroke;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub struct Act {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    pub defaults: &'static [&'static str],
}

const fn a(id: &'static str, name: &'static str, group: &'static str, defaults: &'static [&'static str]) -> Act {
    Act { id, name, group, defaults }
}

pub const ACTS: &[Act] = &[
    a("new_tab", "New tab", "Tabs", &["ctrl+t"]),
    a("new_private_tab", "New private tab", "Tabs", &["ctrl+shift+n"]),
    a("new_window", "New window", "Tabs", &["ctrl+n"]),
    a("new_private_window", "New private window", "Tabs", &["ctrl+shift+p"]),
    a("translate", "Translate page", "Page", &["ctrl+shift+l"]),
    a("reopen_tab", "Reopen closed tab", "Tabs", &["ctrl+shift+t"]),
    a("tab_overview", "All tabs (overview and search)", "Tabs", &["ctrl+shift+a"]),
    a("close_duplicates", "Close duplicate tabs", "Tabs", &[]),
    a("close_tab", "Close tab", "Tabs", &["ctrl+w"]),
    a("next_tab", "Next tab", "Tabs", &["ctrl+tab", "ctrl+pagedown"]),
    a("prev_tab", "Previous tab", "Tabs", &["ctrl+shift+tab", "ctrl+pageup"]),
    a("pin_tab", "Pin or unpin tab", "Tabs", &[]),
    a("duplicate_tab", "Duplicate tab", "Tabs", &[]),
    a("tab_1", "Go to tab 1", "Tabs", &["ctrl+1"]),
    a("tab_2", "Go to tab 2", "Tabs", &["ctrl+2"]),
    a("tab_3", "Go to tab 3", "Tabs", &["ctrl+3"]),
    a("tab_4", "Go to tab 4", "Tabs", &["ctrl+4"]),
    a("tab_5", "Go to tab 5", "Tabs", &["ctrl+5"]),
    a("tab_6", "Go to tab 6", "Tabs", &["ctrl+6"]),
    a("tab_7", "Go to tab 7", "Tabs", &["ctrl+7"]),
    a("tab_8", "Go to tab 8", "Tabs", &["ctrl+8"]),
    a("tab_9", "Go to the last tab", "Tabs", &["ctrl+9"]),
    a("address", "Edit the address", "Navigation", &["ctrl+l", "alt+d", "f6", "ctrl+k"]),
    a("back", "Back", "Navigation", &["alt+left"]),
    a("forward", "Forward", "Navigation", &["alt+right"]),
    a("reload", "Reload", "Navigation", &["ctrl+r", "f5"]),
    a("find", "Find in page", "Page", &["ctrl+f"]),
    a("print", "Print or save as PDF", "Page", &["ctrl+p"]),
    a("shot_page", "Screenshot of the whole page", "Page", &["ctrl+shift+x"]),
    a("shot_view", "Screenshot of what's in view", "Page", &[]),
    a("save_page", "Save page", "Page", &["ctrl+s"]),
    a("pip", "Picture-in-picture", "Page", &["alt+p"]),
    a("find_next", "Find next", "Page", &["ctrl+g"]),
    a("find_prev", "Find previous", "Page", &["ctrl+shift+g"]),
    a("zoom_in", "Zoom in", "Page", &["ctrl+=", "ctrl+shift+="]),
    a("zoom_out", "Zoom out", "Page", &["ctrl+-"]),
    a("zoom_reset", "Actual size", "Page", &["ctrl+0"]),
    a("copy_address", "Copy page address", "Page", &[]),
    a("view_source", "View page source", "Page", &["ctrl+u"]),
    a("reader", "Reader view", "Page", &["ctrl+shift+r"]),
    a("open_firefox", "Open page in Firefox", "Page", &[]),
    a("inspect", "Inspect element", "Page", &["f12"]),
    a("bookmark", "Bookmark this page", "Browser", &["ctrl+d"]),
    a("bookmarks_bar", "Show or hide the bookmarks bar", "Browser", &[]),
    a("history", "History", "Browser", &["ctrl+h"]),
    a("bookmarks", "Bookmarks", "Browser", &["ctrl+shift+o"]),
    a("passwords", "Passwords", "Browser", &[]),
    a("downloads_page", "All downloads", "Browser", &["ctrl+shift+j"]),
    a("downloads", "Downloads", "Browser", &["ctrl+j"]),
    a("site_info", "Site information", "Browser", &[]),
    a("menu", "Main menu", "Browser", &[]),
    a("sidebar", "Tab bar or sidebar", "Browser", &["ctrl+b", "ctrl+shift+s"]),
    a("fullscreen", "Full screen", "Browser", &["f11"]),
    a("settings", "Settings", "Browser", &["ctrl+,"]),
];

fn path() -> std::path::PathBuf {
    let home = crate::home_var().unwrap_or_default();
    std::path::Path::new(&home).join(".config/hyprshell-browser-wpe/shortcuts.json")
}

/// A key press as a chord: "ctrl+shift+t".
pub fn chord(k: &Keystroke) -> String {
    let mut key = k.key.to_lowercase();
    let mut shift = k.modifiers.shift;
    if key == "+" {
        key = "=".into();
        shift = true;
    }
    let mut s = String::new();
    if k.modifiers.control {
        s.push_str("ctrl+");
    }
    if k.modifiers.alt {
        s.push_str("alt+");
    }
    if shift {
        s.push_str("shift+");
    }
    if k.modifiers.platform {
        s.push_str("super+");
    }
    s.push_str(&key);
    s
}

/// "ctrl+shift+t" as "Ctrl+Shift+T".
pub fn pretty(chord: &str) -> String {
    chord
        .split('+')
        .map(|p| match p {
            "ctrl" => "Ctrl".to_string(),
            "alt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "super" => "Super".to_string(),
            "pageup" => "Page Up".to_string(),
            "pagedown" => "Page Down".to_string(),
            "" => "+".to_string(),
            k if k.len() == 1 => k.to_uppercase(),
            k => {
                let mut c = k.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[derive(Default, Clone)]
pub struct Keymap {
    custom: BTreeMap<String, Vec<String>>,
}

impl Keymap {
    pub fn load() -> Keymap {
        let mut m = Keymap::default();
        let v: Value = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        for (id, list) in v.as_object().into_iter().flatten() {
            if ACTS.iter().any(|x| x.id == id) {
                m.custom.insert(id.clone(), list.as_array().into_iter().flatten().filter_map(|c| c.as_str().map(str::to_string)).collect());
            }
        }
        m
    }

    fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        crate::writer::write(p, json!(self.custom).to_string());
    }

    pub fn chords(&self, id: &str) -> Vec<String> {
        match self.custom.get(id) {
            Some(c) => c.clone(),
            None => ACTS.iter().find(|x| x.id == id).map(|x| x.defaults.iter().map(|c| c.to_string()).collect()).unwrap_or_default(),
        }
    }

    pub fn is_custom(&self, id: &str) -> bool {
        self.custom.contains_key(id)
    }

    /// What a chord does, if anything.
    pub fn action_for(&self, chord: &str) -> Option<&'static str> {
        ACTS.iter().find(|x| self.chords(x.id).iter().any(|c| c == chord)).map(|x| x.id)
    }

    /// The first shortcut of an action, as shown beside a menu entry.
    pub fn hint(&self, id: &str) -> String {
        self.chords(id).first().map(|c| pretty(c)).unwrap_or_default()
    }

    /// Give `id` another shortcut. Whatever had it loses it.
    pub fn add(&mut self, id: &str, chord: &str) {
        let others: Vec<&'static str> = ACTS.iter().filter(|x| x.id != id && self.chords(x.id).iter().any(|c| c == chord)).map(|x| x.id).collect();
        for o in others {
            let list: Vec<String> = self.chords(o).into_iter().filter(|c| c != chord).collect();
            self.custom.insert(o.to_string(), list);
        }
        let mut mine = self.chords(id);
        if !mine.iter().any(|c| c == chord) {
            mine.push(chord.to_string());
        }
        self.custom.insert(id.to_string(), mine);
        self.save();
    }

    pub fn remove(&mut self, id: &str, chord: &str) {
        let list: Vec<String> = self.chords(id).into_iter().filter(|c| c != chord).collect();
        self.custom.insert(id.to_string(), list);
        self.save();
    }

    pub fn reset(&mut self, id: &str) {
        self.custom.remove(id);
        self.save();
    }

    pub fn reset_all(&mut self) {
        self.custom.clear();
        self.save();
    }
}
