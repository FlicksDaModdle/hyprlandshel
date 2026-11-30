//! Settings → Fonts' picker: the installed families (from fontconfig), the
//! search over them, and what shows.

use crate::prefs::Prefs;
use crate::{AppWindow, FontPick, FontRow};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::sync::{Mutex, OnceLock};

/// Most rows drawn at once: each is set in its own typeface.
const SHOWN: usize = 60;

static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
static QUERY: Mutex<String> = Mutex::new(String::new());

/// Every installed family once, sorted without regard to case.
pub fn families() -> &'static [String] {
    FAMILIES.get_or_init(|| {
        let out = std::process::Command::new("fc-list").args([":", "family"]).output().map(|o| o.stdout).unwrap_or_default();
        let mut v: Vec<String> = String::from_utf8_lossy(&out)
            .lines()
            // "Family A,Family B": the first name is the one to use.
            .map(|l| l.split(',').next().unwrap_or("").trim().to_string())
            .filter(|n| !n.is_empty() && !n.starts_with('.'))
            .collect();
        v.sort_by_key(|n| n.to_lowercase());
        v.dedup_by_key(|n| n.to_lowercase());
        v
    })
}

pub fn set_query(q: &str) {
    *QUERY.lock().unwrap() = q.trim().to_lowercase();
}

/// Matches for the current search: every word of it has to be in the name.
fn matching() -> Vec<&'static String> {
    let q = QUERY.lock().unwrap().clone();
    let words: Vec<&str> = q.split_whitespace().collect();
    families().iter().filter(|n| {
        let l = n.to_lowercase();
        words.iter().all(|w| l.contains(w))
    }).collect()
}

pub fn publish(ui: &AppWindow, p: &Prefs) {
    let g = ui.global::<FontPick>();
    let cur = {
        let c = p.s("uiFont");
        if c.is_empty() { "Inter".to_string() } else { c }
    };
    let all = matching();
    // The chosen one first when nothing is being searched, so it is in view.
    let mut shown: Vec<&String> = all.iter().copied().collect();
    if QUERY.lock().unwrap().is_empty() {
        if let Some(i) = shown.iter().position(|n| n.eq_ignore_ascii_case(&cur)) {
            let c = shown.remove(i);
            shown.insert(0, c);
        }
    }
    g.set_total(families().len() as i32);
    g.set_matching(all.len() as i32);
    g.set_current(cur.clone().into());
    let rows: Vec<FontRow> = shown.into_iter().take(SHOWN).map(|n| FontRow { name: n.clone().into(), active: n.eq_ignore_ascii_case(&cur) }).collect();
    g.set_shown(ModelRc::new(VecModel::from(rows)));
}
