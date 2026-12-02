//! What was decided for each site: location, notifications, camera and microphone.
//! Kept in `~/.config/hyprshell-browser-wpe/sites.json`, as { "host": { "location": "allow" } }.

use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const KINDS: &[(&str, &str)] = &[("location", "Location"), ("notifications", "Notifications"), ("media", "Camera and microphone")];

fn path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::Path::new(&home).join(".config/hyprshell-browser-wpe/sites.json")
}

#[derive(Default, Clone)]
pub struct Sites {
    map: BTreeMap<String, BTreeMap<String, bool>>,
}

impl Sites {
    pub fn load() -> Sites {
        let mut s = Sites::default();
        let v: Value = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        if let Some(o) = v.as_object() {
            for (host, kinds) in o {
                for (k, d) in kinds.as_object().into_iter().flatten() {
                    match d.as_str() {
                        Some("allow") => s.map.entry(host.clone()).or_default().insert(k.clone(), true),
                        Some("block") => s.map.entry(host.clone()).or_default().insert(k.clone(), false),
                        _ => None,
                    };
                }
            }
        }
        s
    }

    /// Every site with a decision, and its decisions (kind, allowed).
    pub fn all(&self) -> Vec<(String, Vec<(String, bool)>)> {
        self.map.iter().map(|(h, m)| (h.clone(), m.iter().map(|(k, a)| (k.clone(), *a)).collect())).collect()
    }

    /// The sites decided one way for a kind: allowed (true) or blocked (false).
    pub fn hosts(&self, kind: &str, allow: bool) -> Vec<String> {
        self.map.iter().filter(|(_, m)| m.get(kind) == Some(&allow)).map(|(h, _)| h.clone()).collect()
    }

    /// Allowed, blocked, or not decided (ask).
    pub fn get(&self, host: &str, kind: &str) -> Option<bool> {
        self.map.get(host).and_then(|m| m.get(kind)).copied()
    }

    pub fn set(&mut self, host: &str, kind: &str, allow: Option<bool>) {
        match allow {
            Some(a) => {
                self.map.entry(host.to_string()).or_default().insert(kind.to_string(), a);
            }
            None => {
                if let Some(m) = self.map.get_mut(host) {
                    m.remove(kind);
                    if m.is_empty() {
                        self.map.remove(host);
                    }
                }
            }
        }
        self.save();
    }

    fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let mut o = serde_json::Map::new();
        for (h, kinds) in &self.map {
            let k: serde_json::Map<String, Value> = kinds.iter().map(|(k, a)| (k.clone(), json!(if *a { "allow" } else { "block" }))).collect();
            o.insert(h.clone(), Value::Object(k));
        }
        let _ = std::fs::write(p, Value::Object(o).to_string());
    }
}

/// The kind of permission a request's wording stands for.
pub fn kind_of(what: &str) -> &'static str {
    if what.contains("location") {
        "location"
    } else if what.contains("notification") {
        "notifications"
    } else {
        "media"
    }
}
