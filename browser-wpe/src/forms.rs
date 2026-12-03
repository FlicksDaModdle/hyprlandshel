//! What was typed into forms, kept on this computer to be suggested again: a field's name (or the
//! kind of thing it asks for, like "email") and what went in it, how often and when last. Never
//! passwords, card numbers or the like (forms.js leaves those out), never from a private tab.

use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub field: String,
    pub value: String,
    pub uses: u32,
    pub last: u64,
}

/// Kept at most: the least used, oldest go first.
const MAX: usize = 5000;

fn path() -> std::path::PathBuf {
    crate::config_dir().join("forms.json")
}

thread_local! {
    /// Every window's: read once, kept here.
    static STORE: std::cell::RefCell<Option<Vec<Entry>>> = const { std::cell::RefCell::new(None) };
}

/// The entries, read from disk the first time.
pub fn with<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        f(s.get_or_insert_with(load))
    })
}

pub fn load() -> Vec<Entry> {
    let v: Value = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v.as_array()
        .map(|a| a.iter().filter_map(|e| Some(Entry { field: e[0].as_str()?.to_string(), value: e[1].as_str()?.to_string(), uses: e[2].as_u64().unwrap_or(1) as u32, last: e[3].as_u64().unwrap_or(0) })).collect())
        .unwrap_or_default()
}

pub fn save(list: &[Entry]) {
    let v: Vec<Value> = list.iter().map(|e| json!([e.field, e.value, e.uses, e.last])).collect();
    crate::writer::write(path(), Value::Array(v).to_string());
}

/// One more use of `value` in `field` (a new one is added); returns whether it was new.
pub fn add(list: &mut Vec<Entry>, field: &str, value: &str, uses: u32, when: u64) -> bool {
    put(list, field, value, uses, when, false)
}

/// From another browser: what it counted, not added to what is here (importing twice counts once).
pub fn merge(list: &mut Vec<Entry>, field: &str, value: &str, uses: u32, when: u64) -> bool {
    put(list, field, value, uses, when, true)
}

fn put(list: &mut Vec<Entry>, field: &str, value: &str, uses: u32, when: u64, merge: bool) -> bool {
    let (field, value) = (field.trim(), value.trim());
    if field.is_empty() || value.is_empty() || value.len() > 200 {
        return false;
    }
    if let Some(e) = list.iter_mut().find(|e| e.field == field && e.value == value) {
        e.uses = if merge { e.uses.max(uses) } else { e.uses.saturating_add(uses.max(1)) };
        e.last = e.last.max(when);
        return false;
    }
    list.push(Entry { field: field.to_string(), value: value.to_string(), uses: uses.max(1), last: when });
    if list.len() > MAX {
        list.sort_by(|a, b| (b.uses, b.last).cmp(&(a.uses, a.last)));
        list.truncate(MAX);
    }
    true
}

/// What the engine is given to suggest from: (field, value, uses, last).
pub fn for_engine(list: &[Entry]) -> Vec<(String, String, u32, u64)> {
    list.iter().map(|e| (e.field.clone(), e.value.clone(), e.uses, e.last)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_and_counts() {
        let mut l = vec![];
        assert!(add(&mut l, "email", "a@b.c", 1, 5));
        assert!(!add(&mut l, "email", " a@b.c ", 1, 9));
        assert_eq!(l, vec![Entry { field: "email".into(), value: "a@b.c".into(), uses: 2, last: 9 }]);
        assert!(!add(&mut l, "", "x", 1, 1));
        assert!(!merge(&mut l, "email", "a@b.c", 2, 3));
        assert_eq!(l[0].uses, 2);
        assert!(!merge(&mut l, "email", "a@b.c", 5, 3));
        assert_eq!((l[0].uses, l[0].last), (5, 9));
    }
}
