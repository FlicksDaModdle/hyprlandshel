//! Bookmarks, in folders: `~/.config/hyprshell-browser-wpe/bookmarks.json`. The first folder, Favorites,
//! is the one shown in the bar under the tabs. Import and export use the HTML file every browser has.

use serde_json::{json, Value};

pub const FAVORITES: &str = "Favorites";

fn path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::Path::new(&home).join(".config/hyprshell-browser-wpe/bookmarks.json")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub url: String,
    pub title: String,
    pub folder: String,
    /// Typed in the address bar, opens it ("%s" in its address is what follows the keyword).
    pub keyword: String,
}

#[derive(Clone, Debug)]
pub struct Bookmarks {
    pub folders: Vec<String>,
    pub items: Vec<Item>,
}

impl Default for Bookmarks {
    fn default() -> Self {
        Bookmarks { folders: vec![FAVORITES.to_string()], items: vec![] }
    }
}

fn unesc(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&#x27;", "'").replace("&amp;", "&")
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl Bookmarks {
    pub fn load() -> Bookmarks {
        let v: Value = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        Bookmarks::from_json(&v)
    }

    pub fn from_json(v: &Value) -> Bookmarks {
        let mut b = Bookmarks::default();
        // The first version of this file was a plain list: all of it was Favorites.
        let (items, folders) = match v {
            Value::Array(a) => (Some(a.clone()), None),
            Value::Object(_) => (v["items"].as_array().cloned(), v["folders"].as_array().cloned()),
            _ => (None, None),
        };
        for f in folders.into_iter().flatten() {
            if let Some(f) = f.as_str().filter(|f| !f.trim().is_empty()) {
                if !b.folders.iter().any(|x| x == f) {
                    b.folders.push(f.to_string());
                }
            }
        }
        for e in items.into_iter().flatten() {
            let Some(url) = e["url"].as_str() else { continue };
            let folder = e["folder"].as_str().filter(|f| !f.is_empty()).unwrap_or(FAVORITES).to_string();
            if !b.folders.contains(&folder) {
                b.folders.push(folder.clone());
            }
            b.items.push(Item { url: url.to_string(), title: e["title"].as_str().unwrap_or("").to_string(), folder, keyword: e["keyword"].as_str().unwrap_or("").to_string() });
        }
        b
    }

    pub fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let v = json!({ "folders": self.folders, "items": self.items.iter().map(|i| json!({ "url": i.url, "title": i.title, "folder": i.folder, "keyword": i.keyword })).collect::<Vec<_>>() });
        crate::writer::write(p, v.to_string());
    }

    pub fn has(&self, url: &str) -> bool {
        self.items.iter().any(|i| i.url == url)
    }

    pub fn find(&self, url: &str) -> Option<usize> {
        self.items.iter().position(|i| i.url == url)
    }

    /// Everything, as (address, title): for suggestions.
    pub fn all(&self) -> Vec<(String, String)> {
        self.items.iter().map(|i| (i.url.clone(), i.title.clone())).collect()
    }

    /// The bookmark a keyword opens.
    pub fn by_keyword(&self, kw: &str) -> Option<&Item> {
        let kw = kw.trim().to_lowercase();
        if kw.is_empty() {
            return None;
        }
        self.items.iter().find(|i| i.keyword.to_lowercase() == kw)
    }

    pub fn set_keyword(&mut self, index: usize, kw: &str) {
        if let Some(i) = self.items.get_mut(index) {
            i.keyword = kw.trim().to_string();
        }
        self.save();
    }

    /// What is in the bar.
    pub fn favorites(&self) -> Vec<Item> {
        self.items.iter().filter(|i| i.folder == FAVORITES).cloned().collect()
    }

    pub fn add(&mut self, url: &str, title: &str, folder: &str) {
        if let Some(i) = self.find(url) {
            self.items[i].title = title.to_string();
            self.items[i].folder = folder.to_string();
        } else {
            self.items.push(Item { url: url.to_string(), title: title.to_string(), folder: folder.to_string(), keyword: String::new() });
        }
        if !self.folders.iter().any(|f| f == folder) {
            self.folders.push(folder.to_string());
        }
        self.save();
    }

    /// Added without writing the file (many at once: `save` after). Whether it was new.
    pub fn add_quiet(&mut self, url: &str, title: &str, folder: &str) -> bool {
        if self.find(url).is_some() {
            return false;
        }
        self.items.push(Item { url: url.to_string(), title: title.to_string(), folder: folder.to_string(), keyword: String::new() });
        if !self.folders.iter().any(|f| f == folder) {
            self.folders.push(folder.to_string());
        }
        true
    }

    /// Change one: its name, address and folder.
    pub fn edit(&mut self, index: usize, title: &str, url: &str, folder: &str) {
        let Some(i) = self.items.get_mut(index) else { return };
        i.title = title.to_string();
        if !url.trim().is_empty() {
            i.url = url.trim().to_string();
        }
        i.folder = folder.to_string();
        if !self.folders.iter().any(|f| f == folder) {
            self.folders.push(folder.to_string());
        }
        self.save();
    }

    pub fn remove(&mut self, url: &str) {
        self.items.retain(|i| i.url != url);
        self.save();
    }

    pub fn remove_at(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
            self.save();
        }
    }

    /// Move an item one place earlier or later among those in its folder.
    pub fn nudge(&mut self, index: usize, later: bool) {
        let Some(me) = self.items.get(index) else { return };
        let folder = me.folder.clone();
        let mates: Vec<usize> = self.items.iter().enumerate().filter(|(_, i)| i.folder == folder).map(|(n, _)| n).collect();
        let Some(pos) = mates.iter().position(|n| *n == index) else { return };
        let other = if later { mates.get(pos + 1) } else { pos.checked_sub(1).and_then(|p| mates.get(p)) };
        if let Some(o) = other {
            self.items.swap(index, *o);
            self.save();
        }
    }

    pub fn new_folder(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || self.folders.iter().any(|f| f.eq_ignore_ascii_case(name)) {
            return false;
        }
        self.folders.push(name.to_string());
        self.save();
        true
    }

    pub fn rename_folder(&mut self, from: &str, to: &str) -> bool {
        let to = to.trim();
        if from == FAVORITES || to.is_empty() || self.folders.iter().any(|f| f.eq_ignore_ascii_case(to)) {
            return false;
        }
        for f in &mut self.folders {
            if f == from {
                *f = to.to_string();
            }
        }
        for i in &mut self.items {
            if i.folder == from {
                i.folder = to.to_string();
            }
        }
        self.save();
        true
    }

    /// Deleting a folder deletes what is in it.
    pub fn delete_folder(&mut self, name: &str) {
        if name == FAVORITES {
            return;
        }
        self.folders.retain(|f| f != name);
        self.items.retain(|i| i.folder != name);
        self.save();
    }

    /// The HTML bookmarks file that Firefox, Chrome and Safari all read and write.
    pub fn export_html(&self) -> String {
        let mut o = String::from("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n");
        for f in &self.folders {
            o.push_str(&format!("    <DT><H3>{}</H3>\n    <DL><p>\n", esc(f)));
            for i in self.items.iter().filter(|i| &i.folder == f) {
                o.push_str(&format!("        <DT><A HREF=\"{}\">{}</A>\n", esc(&i.url), esc(if i.title.is_empty() { &i.url } else { &i.title })));
            }
            o.push_str("    </DL><p>\n");
        }
        o.push_str("</DL><p>\n");
        o
    }

    /// Read such a file; how many bookmarks were new. Nested folders are joined ("Work / Docs"), and the
    /// bars other browsers call Bookmarks Toolbar or Bookmarks bar become Favorites.
    pub fn import_html(&mut self, text: &str) -> usize {
        let lower = text.to_ascii_lowercase();
        let mut stack: Vec<String> = vec![];
        let mut pending: Option<String> = None;
        let mut added = 0;
        let mut at = 0;
        while let Some(rel) = lower[at..].find('<') {
            let start = at + rel;
            let Some(end_rel) = lower[start..].find('>') else { break };
            let end = start + end_rel;
            let tag = &lower[start + 1..end];
            let raw_tag = &text[start + 1..end];
            at = end + 1;
            if tag.starts_with("h3") {
                let close = lower[at..].find("</h3>").map(|c| at + c).unwrap_or(text.len());
                pending = Some(unesc(text[at..close].trim()));
                at = close;
            } else if tag.starts_with("dl") {
                stack.push(pending.take().unwrap_or_default());
            } else if tag.starts_with("/dl") {
                stack.pop();
            } else if tag.starts_with("a ") || tag == "a" {
                let close = lower[at..].find("</a>").map(|c| at + c).unwrap_or(text.len());
                let label = unesc(text[at..close].trim());
                let href = raw_tag.to_ascii_lowercase().find("href=\"").map(|h| {
                    let s = h + 6;
                    let e = raw_tag[s..].find('"').map(|e| s + e).unwrap_or(raw_tag.len());
                    unesc(&raw_tag[s..e])
                });
                at = close;
                let Some(url) = href.filter(|u| u.starts_with("http")) else { continue };
                let names: Vec<&str> = stack.iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect();
                let folder = match names.as_slice() {
                    [] => FAVORITES.to_string(),
                    [f] if ["bookmarks toolbar", "bookmarks bar", "favorites bar", "favorites"].contains(&f.to_lowercase().as_str()) => FAVORITES.to_string(),
                    [first, rest @ ..] if ["bookmarks toolbar", "bookmarks bar", "favorites bar", "favorites"].contains(&first.to_lowercase().as_str()) && !rest.is_empty() => rest.join(" / "),
                    all => all.join(" / "),
                };
                if !self.has(&url) {
                    if !self.folders.contains(&folder) {
                        self.folders.push(folder.clone());
                    }
                    self.items.push(Item { url, title: label, folder, keyword: String::new() });
                    added += 1;
                }
            }
        }
        if added > 0 {
            self.save();
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_flat_list_becomes_favorites() {
        let v: Value = serde_json::from_str(r#"[{"url":"https://a.test/","title":"A"},{"url":"https://b.test/","title":"B"}]"#).unwrap();
        let b = Bookmarks::from_json(&v);
        assert_eq!(b.items.len(), 2);
        assert!(b.items.iter().all(|i| i.folder == FAVORITES));
        assert_eq!(b.folders, vec![FAVORITES.to_string()]);
    }

    #[test]
    fn folders_and_order() {
        let mut b = Bookmarks::default();
        b.add("https://a.test/", "A", FAVORITES);
        b.add("https://b.test/", "B", "Work");
        b.add("https://c.test/", "C", FAVORITES);
        assert_eq!(b.favorites().len(), 2);
        b.nudge(2, false);
        assert_eq!(b.items[0].url, "https://c.test/");
        assert!(b.rename_folder("Work", "Projects"));
        assert_eq!(b.items.iter().find(|i| i.url == "https://b.test/").unwrap().folder, "Projects");
        assert!(!b.rename_folder(FAVORITES, "x"));
        b.delete_folder("Projects");
        assert!(!b.has("https://b.test/"));
    }

    #[test]
    fn export_then_import_round_trip() {
        let mut a = Bookmarks::default();
        a.add("https://a.test/?x=1&y=2", "A & B <tag>", FAVORITES);
        a.add("https://b.test/", "Bee", "Reading");
        let html = a.export_html();
        let mut b = Bookmarks::default();
        assert_eq!(b.import_html(&html), 2);
        assert_eq!(b.items.iter().find(|i| i.folder == "Reading").unwrap().title, "Bee");
        assert_eq!(b.items.iter().find(|i| i.folder == FAVORITES).unwrap().title, "A & B <tag>");
        assert!(b.has("https://a.test/?x=1&y=2"));
    }

    #[test]
    fn other_browsers_files() {
        let firefox = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p>
<DT><H3 ADD_DATE="1" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks Toolbar</H3><DL><p>
<DT><A HREF="https://one.test/" ADD_DATE="2">One</A>
<DT><H3>Sub</H3><DL><p><DT><A HREF="https://two.test/">Two</A></DL><p>
</DL><p>
<DT><H3>Other Bookmarks</H3><DL><p><DT><A HREF="https://three.test/">Three</A></DL><p></DL><p>"#;
        let mut b = Bookmarks::default();
        assert_eq!(b.import_html(firefox), 3);
        assert_eq!(b.items.iter().find(|i| i.url == "https://one.test/").unwrap().folder, FAVORITES);
        assert_eq!(b.items.iter().find(|i| i.url == "https://two.test/").unwrap().folder, "Sub");
        assert_eq!(b.items.iter().find(|i| i.url == "https://three.test/").unwrap().folder, "Other Bookmarks");
        assert_eq!(b.import_html(firefox), 0); // nothing is added twice
    }
}
