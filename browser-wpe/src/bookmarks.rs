//! Bookmarks, in the order they were added: `~/.config/hyprshell-browser-wpe/bookmarks.json`.

use serde_json::{json, Value};

fn path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::Path::new(&home).join(".config/hyprshell-browser-wpe/bookmarks.json")
}

#[derive(Default, Clone)]
pub struct Bookmarks {
    /// (address, title)
    pub list: Vec<(String, String)>,
}

impl Bookmarks {
    pub fn load() -> Bookmarks {
        let v: Value = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        Bookmarks { list: v.as_array().into_iter().flatten().filter_map(|e| Some((e["url"].as_str()?.to_string(), e["title"].as_str().unwrap_or("").to_string()))).collect() }
    }

    pub fn has(&self, url: &str) -> bool {
        self.list.iter().any(|(u, _)| u == url)
    }

    /// Adds the page or takes it out; whether it is bookmarked now.
    pub fn toggle(&mut self, url: &str, title: &str) -> bool {
        let now = if let Some(i) = self.list.iter().position(|(u, _)| u == url) {
            self.list.remove(i);
            false
        } else {
            self.list.push((url.to_string(), title.to_string()));
            true
        };
        self.save();
        now
    }

    pub fn remove(&mut self, url: &str) {
        self.list.retain(|(u, _)| u != url);
        self.save();
    }

    fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let v: Vec<Value> = self.list.iter().map(|(u, t)| json!({ "url": u, "title": t })).collect();
        let _ = std::fs::write(p, Value::Array(v).to_string());
    }
}
