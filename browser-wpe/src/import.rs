//! Bringing in what another browser on this computer keeps: bookmarks, history, saved passwords, what
//! was typed into forms (and saved addresses), and cookies. Everything is read from that browser's own
//! files here; nothing is fetched or sent anywhere.
//!
//! Chromium's family (Chrome, Edge, Brave, Vivaldi, Opera, Chromium…) and Firefox's (Firefox,
//! LibreWolf, Waterfox, Floorp, Zen), installed as packages or as Flatpaks. Their databases are
//! copied before they are read: a browser that is open keeps them locked, and is not disturbed.
//!
//! Passwords: Chromium's are AES with a key kept in the login keyring (or a fixed one when it had no
//! keyring); Firefox's are NSS's, with the key in key4.db, behind the primary password if one is set.

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use hmac::{Hmac, Mac};
use rusqlite::Connection;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Chromium,
    Firefox,
}

/// One profile of another browser.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub browser: String,
    /// The profile's name, as that browser shows it (empty when it has only one).
    pub profile: String,
    pub dir: PathBuf,
    pub kind: Kind,
    /// Chromium's: how its key is named in the keyring (attribute `application`, and the label's start).
    pub app: &'static str,
    pub label_start: &'static str,
}

impl Source {
    pub fn label(&self) -> String {
        if self.profile.is_empty() {
            self.browser.clone()
        } else {
            format!("{} · {}", self.browser, self.profile)
        }
    }
}

/// What a profile has, before anything is read in full.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Counts {
    pub bookmarks: usize,
    pub history: usize,
    pub passwords: usize,
    pub forms: usize,
    pub cookies: usize,
}

/// What is to be brought in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parts {
    pub bookmarks: bool,
    pub history: bool,
    pub passwords: bool,
    pub forms: bool,
    pub cookies: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    /// Its folders, from the top: the first is the browser's own (bar, menu, other, mobile).
    pub folder: Vec<String>,
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Login {
    pub site: String,
    pub user: String,
    pub password: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormEntry {
    pub field: String,
    pub value: String,
    pub uses: u32,
    pub last: u64,
}

/// Everything read.
#[derive(Default, Debug)]
pub struct Data {
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<(String, String, u64)>,
    pub logins: Vec<Login>,
    /// Sites passwords are never to be saved for.
    pub never: Vec<String>,
    pub forms: Vec<FormEntry>,
    pub cookies: Vec<crate::engine::ImportCookie>,
    /// Passwords and cookies that could not be decrypted.
    pub unreadable_passwords: usize,
    pub unreadable_cookies: usize,
    /// Firefox's passwords are behind a primary password (none was given, or it was wrong).
    pub needs_primary: bool,
}

/// The browsers' own names for their top folders, as folder names here.
pub const BAR: &str = crate::bookmarks::FAVORITES;
const OTHER: &str = "Other bookmarks";
const MENU: &str = "Bookmarks menu";
const MOBILE: &str = "Mobile bookmarks";

/// History brought in at most (the latest).
const HISTORY_MAX: usize = 5000;

fn home() -> PathBuf {
    PathBuf::from(crate::home_var().unwrap_or_default())
}

// ── finding them ───────────────────────────────────────────────────────

/// Chromium's family: name, keyring application, the label its key has ("<this> Safe Storage"),
/// and where its profiles are (from the home folder).
const CHROMIUM: &[(&str, &str, &str, &[&str])] = &[
    ("Google Chrome", "chrome", "Chrome", &[".config/google-chrome", ".var/app/com.google.Chrome/config/google-chrome"]),
    ("Google Chrome Beta", "chrome", "Chrome", &[".config/google-chrome-beta"]),
    ("Google Chrome Dev", "chrome", "Chrome", &[".config/google-chrome-unstable", ".var/app/com.google.ChromeDev/config/google-chrome-unstable"]),
    ("Chromium", "chromium", "Chromium", &[".config/chromium", ".var/app/org.chromium.Chromium/config/chromium", ".var/app/io.github.ungoogled_software.ungoogled_chromium/config/chromium", "snap/chromium/common/chromium"]),
    ("Microsoft Edge", "microsoft-edge", "Microsoft Edge", &[".config/microsoft-edge", ".config/microsoft-edge-beta", ".config/microsoft-edge-dev", ".var/app/com.microsoft.Edge/config/microsoft-edge"]),
    ("Brave", "brave", "Brave", &[".config/BraveSoftware/Brave-Browser", ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser"]),
    ("Vivaldi", "vivaldi", "Vivaldi", &[".config/vivaldi", ".var/app/com.vivaldi.Vivaldi/config/vivaldi"]),
    ("Opera", "opera", "Opera", &[".config/opera", ".var/app/com.opera.Opera/config/opera"]),
    ("Helium", "chromium", "Chromium", &[".config/net.imput.helium"]),
    ("Thorium", "thorium", "Thorium", &[".config/thorium"]),
];

const FIREFOX: &[(&str, &[&str])] = &[
    ("Firefox", &[".mozilla/firefox", ".config/mozilla/firefox", ".var/app/org.mozilla.firefox/.mozilla/firefox", ".var/app/org.mozilla.firefox/config/mozilla/firefox", "snap/firefox/common/.mozilla/firefox"]),
    ("LibreWolf", &[".librewolf", ".var/app/io.gitlab.librewolf-community/.librewolf"]),
    ("Waterfox", &[".waterfox", ".var/app/net.waterfox.waterfox/.waterfox"]),
    ("Floorp", &[".floorp", ".var/app/one.ablaze.floorp/.floorp"]),
    ("Zen", &[".zen", ".var/app/app.zen_browser.zen/.zen"]),
];

/// Firefox-family browsers that keep one profile in a folder of their own (no profiles.ini): the
/// shell's Firefox (hyprshell-browser) among them.
const FIREFOX_SINGLE: &[(&str, &str)] = &[("Hyprshell Browser", ".local/share/hyprshell-browser/profile")];

/// The other browsers' profiles on this computer.
pub fn find() -> Vec<Source> {
    find_in(&home())
}

pub fn find_in(home: &Path) -> Vec<Source> {
    let mut out: Vec<Source> = vec![];
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for (name, app, label, dirs) in CHROMIUM {
        let mut found: Vec<(String, PathBuf)> = vec![];
        for d in dirs.iter() {
            let root = home.join(d);
            for (profile, dir) in chromium_profiles(&root) {
                let key = dir.canonicalize().unwrap_or(dir.clone());
                if seen.insert(key) {
                    found.push((profile, dir));
                }
            }
        }
        let many = found.len() > 1;
        for (profile, dir) in found {
            out.push(Source { browser: name.to_string(), profile: if many { profile } else { String::new() }, dir, kind: Kind::Chromium, app, label_start: label });
        }
    }
    for (name, dirs) in FIREFOX {
        let mut found: Vec<(String, PathBuf)> = vec![];
        for d in dirs.iter() {
            for (profile, dir) in firefox_profiles(&home.join(d)) {
                let key = dir.canonicalize().unwrap_or(dir.clone());
                if seen.insert(key) {
                    found.push((profile, dir));
                }
            }
        }
        let many = found.len() > 1;
        for (profile, dir) in found {
            out.push(Source { browser: name.to_string(), profile: if many { profile } else { String::new() }, dir, kind: Kind::Firefox, app: "", label_start: "" });
        }
    }
    for (name, d) in FIREFOX_SINGLE {
        let dir = home.join(d);
        if dir.join("places.sqlite").exists() && seen.insert(dir.canonicalize().unwrap_or(dir.clone())) {
            out.push(Source { browser: name.to_string(), profile: String::new(), dir, kind: Kind::Firefox, app: "", label_start: "" });
        }
    }
    out
}

/// A Chromium folder's profiles (with what it calls them), those that have anything in them.
fn chromium_profiles(root: &Path) -> Vec<(String, PathBuf)> {
    let has = |d: &Path| ["Bookmarks", "History", "Login Data", "Web Data"].iter().any(|f| d.join(f).exists());
    let names: HashMap<String, String> = std::fs::read_to_string(root.join("Local State"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v["profile"]["info_cache"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v["name"].as_str().unwrap_or(k).to_string())).collect()))
        .unwrap_or_default();
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(root) else { return out };
    let mut dirs: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n == "Default" || n.starts_with("Profile ")).collect();
    dirs.sort_by_key(|n| (n != "Default", n.trim_start_matches("Profile ").parse::<u32>().unwrap_or(0)));
    for d in dirs {
        let p = root.join(&d);
        if has(&p) {
            out.push((names.get(&d).cloned().unwrap_or(d), p));
        }
    }
    out
}

/// A Firefox folder's profiles: those profiles.ini names, then any other folder with history in it.
fn firefox_profiles(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = vec![];
    if let Ok(ini) = std::fs::read_to_string(root.join("profiles.ini")) {
        let (mut name, mut path, mut rel) = (String::new(), String::new(), true);
        let mut flush = |name: &mut String, path: &mut String, rel: &mut bool, out: &mut Vec<(String, PathBuf)>| {
            if !path.is_empty() {
                let p = if *rel { root.join(&*path) } else { PathBuf::from(&*path) };
                if p.join("places.sqlite").exists() {
                    out.push((if name.is_empty() { path.clone() } else { name.clone() }, p));
                }
            }
            name.clear();
            path.clear();
            *rel = true;
        };
        for line in ini.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                flush(&mut name, &mut path, &mut rel, &mut out);
            } else if let Some(v) = line.strip_prefix("Name=") {
                name = v.to_string();
            } else if let Some(v) = line.strip_prefix("Path=") {
                path = v.to_string();
            } else if let Some(v) = line.strip_prefix("IsRelative=") {
                rel = v != "0";
            }
        }
        flush(&mut name, &mut path, &mut rel, &mut out);
    }
    if let Ok(rd) = std::fs::read_dir(root) {
        let mut extra: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join("places.sqlite").exists() && !out.iter().any(|(_, o)| o == p)).collect();
        extra.sort();
        for p in extra {
            let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            // "abcd1234.default-release": the part after the dot.
            let n = n.split_once('.').map(|(_, b)| b.to_string()).unwrap_or(n);
            out.push((n, p));
        }
    }
    out
}

// ── reading databases ──────────────────────────────────────────────────

/// A database copied aside (with its write-ahead log), opened, and removed again when done.
struct Copy {
    dir: PathBuf,
    pub db: Connection,
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn open_copy(path: &Path) -> Option<Copy> {
    if !path.exists() {
        return None;
    }
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!("hyprshell-browser-import-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let to = dir.join("db");
    let ok = std::fs::copy(path, &to).is_ok();
    for ext in ["-wal", "-journal"] {
        let mut from = path.as_os_str().to_owned();
        from.push(ext);
        let mut dst = to.as_os_str().to_owned();
        dst.push(ext);
        let _ = std::fs::copy(PathBuf::from(from), PathBuf::from(dst));
    }
    let guard = |db| Copy { dir: dir.clone(), db };
    if !ok {
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }
    match Connection::open(&to) {
        Ok(db) => Some(guard(db)),
        Err(_) => {
            let _ = std::fs::remove_dir_all(&dir);
            None
        }
    }
}

fn count_q(path: &Path, sql: &str) -> usize {
    open_copy(path).and_then(|c| c.db.query_row(sql, [], |r| r.get::<_, i64>(0)).ok()).unwrap_or(0).max(0) as usize
}

/// What a profile has.
pub fn count(s: &Source) -> Counts {
    let d = &s.dir;
    match s.kind {
        Kind::Chromium => Counts {
            bookmarks: chromium_bookmarks(d).len(),
            history: count_q(&d.join("History"), "select count(*) from urls where hidden = 0 and (url like 'http%')").min(HISTORY_MAX),
            passwords: count_q(&d.join("Login Data"), "select count(*) from logins where blacklisted_by_user = 0"),
            forms: count_q(&d.join("Web Data"), "select count(*) from autofill") + chromium_addresses(d).len(),
            cookies: count_q(&chromium_cookies_path(d), "select count(*) from cookies"),
        },
        Kind::Firefox => Counts {
            bookmarks: firefox_bookmarks(d).len(),
            history: count_q(&d.join("places.sqlite"), "select count(*) from moz_places where last_visit_date is not null and hidden = 0 and url like 'http%'").min(HISTORY_MAX),
            passwords: std::fs::read_to_string(d.join("logins.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["logins"].as_array().map(|a| a.len())).unwrap_or(0),
            forms: count_q(&d.join("formhistory.sqlite"), "select count(*) from moz_formhistory"),
            cookies: count_q(&d.join("cookies.sqlite"), "select count(*) from moz_cookies"),
        },
    }
}

/// Everything asked for, read. `primary`: Firefox's primary password, when it has one.
pub fn read(s: &Source, parts: Parts, primary: Option<&str>) -> Data {
    let mut data = Data::default();
    let d = &s.dir;
    match s.kind {
        Kind::Chromium => {
            if parts.bookmarks {
                data.bookmarks = chromium_bookmarks(d);
            }
            if parts.history {
                data.history = chromium_history(d);
            }
            let keys = if parts.passwords || parts.cookies { Some(ChromeKeys::for_source(s)) } else { None };
            if let (true, Some(k)) = (parts.passwords, keys.as_ref()) {
                chromium_logins(d, k, &mut data);
            }
            if parts.forms {
                data.forms = chromium_forms(d);
            }
            if let (true, Some(k)) = (parts.cookies, keys.as_ref()) {
                chromium_cookies(d, k, &mut data);
            }
        }
        Kind::Firefox => {
            if parts.bookmarks {
                data.bookmarks = firefox_bookmarks(d);
            }
            if parts.history {
                data.history = firefox_history(d);
            }
            if parts.passwords {
                firefox_logins(d, primary.unwrap_or(""), &mut data);
            }
            if parts.forms {
                data.forms = firefox_forms(d);
            }
            if parts.cookies {
                data.cookies = firefox_cookies(d);
            }
        }
    }
    data
}

fn http(u: &str) -> bool {
    u.starts_with("http://") || u.starts_with("https://")
}

/// A site as logins are filed under it here.
fn site_of_url(u: &str) -> String {
    let rest = u.split_once("://").map(|x| x.1).unwrap_or(u);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|x| x.1).unwrap_or(host);
    let host = if host.starts_with('[') { host } else { host.split(':').next().unwrap_or("") };
    crate::passwords::site_of(host)
}

// ── Chromium ───────────────────────────────────────────────────────────

/// Chromium's times: microseconds since 1601.
fn chrome_time(t: i64) -> u64 {
    (t / 1_000_000 - 11_644_473_600).max(0) as u64
}

fn chromium_bookmarks(d: &Path) -> Vec<Bookmark> {
    let Some(v) = std::fs::read_to_string(d.join("Bookmarks")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return vec![] };
    fn walk(n: &Value, path: &mut Vec<String>, out: &mut Vec<Bookmark>) {
        for c in n["children"].as_array().into_iter().flatten() {
            match c["type"].as_str() {
                Some("url") => {
                    let url = c["url"].as_str().unwrap_or("");
                    if http(url) {
                        out.push(Bookmark { folder: path.clone(), title: c["name"].as_str().unwrap_or("").to_string(), url: url.to_string() });
                    }
                }
                Some("folder") => {
                    path.push(c["name"].as_str().unwrap_or("").to_string());
                    walk(c, path, out);
                    path.pop();
                }
                _ => {}
            }
        }
    }
    let mut out = vec![];
    for (root, name) in [("bookmark_bar", BAR), ("other", OTHER), ("synced", MOBILE)] {
        walk(&v["roots"][root], &mut vec![name.to_string()], &mut out);
    }
    out
}

fn chromium_history(d: &Path) -> Vec<(String, String, u64)> {
    let Some(c) = open_copy(&d.join("History")) else { return vec![] };
    let Ok(mut st) = c.db.prepare("select url, title, last_visit_time from urls where hidden = 0 and url like 'http%' order by last_visit_time desc limit ?1") else { return vec![] };
    let rows = st.query_map([HISTORY_MAX as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(), chrome_time(r.get::<_, i64>(2)?))));
    rows.map(|r| r.filter_map(|x| x.ok()).filter(|x| http(&x.0)).collect()).unwrap_or_default()
}

/// The keys Chromium's passwords and cookies may be encrypted with: "v10" with a fixed one, "v11" with
/// one from the keyring (or the empty one, when it found no keyring).
pub struct ChromeKeys {
    v10: Vec<[u8; 16]>,
    v11: Vec<[u8; 16]>,
}

fn chrome_key(pass: &[u8]) -> [u8; 16] {
    let mut k = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<Sha1>(pass, b"saltysalt", 1, &mut k);
    k
}

impl ChromeKeys {
    /// The keys for a browser: its secret in the login keyring first (any Chromium key there after),
    /// then the fixed and empty ones.
    fn for_source(s: &Source) -> ChromeKeys {
        let mut mine = vec![];
        let mut others = vec![];
        if let Ok(k) = std::env::var("BROWSER_TEST_CHROME_SECRET") {
            mine.push(k);
        }
        for (app, label, secret) in chrome_secrets() {
            if app == s.app || label == format!("{} Safe Storage", s.label_start) {
                mine.push(secret);
            } else {
                others.push(secret);
            }
        }
        let mut v11: Vec<[u8; 16]> = mine.iter().chain(others.iter()).map(|p| chrome_key(p.as_bytes())).collect();
        v11.push(chrome_key(b""));
        ChromeKeys { v10: vec![chrome_key(b"peanuts"), chrome_key(b"")], v11 }
    }

#[cfg(test)]
    pub fn test(secret: &str) -> ChromeKeys {
        ChromeKeys { v10: vec![chrome_key(b"peanuts")], v11: vec![chrome_key(secret.as_bytes())] }
    }

    /// The plain bytes, or None when no key opens them.
    fn decrypt(&self, blob: &[u8]) -> Option<Vec<u8>> {
        let (keys, body) = if let Some(b) = blob.strip_prefix(b"v10") {
            (&self.v10, b)
        } else if let Some(b) = blob.strip_prefix(b"v11") {
            (&self.v11, b)
        } else {
            // Very old: kept as it was.
            return Some(blob.to_vec());
        };
        for k in keys {
            let Ok(dec) = cbc::Decryptor::<aes::Aes128>::new_from_slices(k, &[b' '; 16]) else { continue };
            if let Ok(plain) = dec.decrypt_padded_vec_mut::<Pkcs7>(body) {
                return Some(plain);
            }
        }
        None
    }
}

/// The Chromium keys in the login keyring: (application, label, secret). Read only when passwords or
/// cookies are being brought in.
fn chrome_secrets() -> Vec<(String, String, String)> {
    if std::env::var_os("BROWSER_TEST_NO_KEYRING").is_some() {
        return vec![];
    }
    let mut out = vec![];
    for schema in ["chrome_libsecret_os_crypt_password_v2", "chrome_libsecret_os_crypt_password_v1"] {
        let o = std::process::Command::new("sh")
            .args(["-c", "exec secret-tool \"$@\" 2>&1", "sh", "search", "--all", "xdg:schema", schema])
            .stdin(std::process::Stdio::null())
            .output();
        let Ok(o) = o else { continue };
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        let (mut app, mut label, mut secret) = (String::new(), String::new(), None::<String>);
        let mut push = |app: &mut String, label: &mut String, secret: &mut Option<String>, out: &mut Vec<(String, String, String)>| {
            if let Some(s) = secret.take() {
                out.push((std::mem::take(app), std::mem::take(label), s));
            }
            app.clear();
            label.clear();
        };
        for line in text.lines() {
            if line.starts_with('[') && line.ends_with(']') {
                push(&mut app, &mut label, &mut secret, &mut out);
            } else if let Some(v) = line.strip_prefix("secret = ") {
                secret = Some(v.to_string());
            } else if let Some(v) = line.strip_prefix("label = ") {
                label = v.to_string();
            } else if let Some(v) = line.strip_prefix("attribute.application = ") {
                app = v.to_string();
            }
        }
        push(&mut app, &mut label, &mut secret, &mut out);
    }
    out
}

fn chromium_logins(d: &Path, keys: &ChromeKeys, data: &mut Data) {
    let Some(c) = open_copy(&d.join("Login Data")) else { return };
    let Ok(mut st) = c.db.prepare("select origin_url, username_value, password_value, blacklisted_by_user from logins order by date_last_used desc") else { return };
    let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get::<_, Option<Vec<u8>>>(2)?.unwrap_or_default(), r.get::<_, i64>(3).unwrap_or(0)))) else { return };
    for (origin, user, blob, never) in rows.filter_map(|x| x.ok()) {
        let site = site_of_url(&origin);
        if site.is_empty() {
            continue;
        }
        if never != 0 {
            data.never.push(site);
            continue;
        }
        match keys.decrypt(&blob).and_then(|p| String::from_utf8(p).ok()) {
            Some(p) if !p.is_empty() => data.logins.push(Login { site, user, password: p }),
            Some(_) => {}
            None => data.unreadable_passwords += 1,
        }
    }
}

/// Chromium's address fields (its own numbers) as forms name them.
fn chrome_field(t: i64) -> Option<&'static str> {
    Some(match t {
        3 => "given-name",
        4 => "additional-name",
        5 => "family-name",
        7 => "name",
        9 => "email",
        14 => "tel",
        30 => "address-line1",
        31 => "address-line2",
        33 => "address-level2",
        34 => "address-level1",
        35 => "postal-code",
        36 => "country",
        60 => "organization",
        77 => "street-address",
        _ => return None,
    })
}

/// Saved addresses, as form entries (each part under the name forms give it).
fn chromium_addresses(d: &Path) -> Vec<FormEntry> {
    let Some(c) = open_copy(&d.join("Web Data")) else { return vec![] };
    let mut out = vec![];
    // Newer: one row a part; older: a table each.
    for (tokens, table) in [("address_type_tokens", "addresses"), ("local_addresses_type_tokens", "local_addresses")] {
        let sql = format!("select t.type, t.value, coalesce(a.use_count, 1), coalesce(a.use_date, 0) from {tokens} t left join {table} a on a.guid = t.guid");
        let Ok(mut st) = c.db.prepare(&sql) else { continue };
        let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get::<_, i64>(2).unwrap_or(1), r.get::<_, i64>(3).unwrap_or(0)))) else { continue };
        for (t, v, uses, when) in rows.filter_map(|x| x.ok()) {
            if let (Some(f), false) = (chrome_field(t), v.trim().is_empty()) {
                out.push(FormEntry { field: f.to_string(), value: v.trim().to_string(), uses: uses.max(1) as u32, last: when.max(0) as u64 });
            }
        }
    }
    if out.is_empty() {
        for (sql, fields) in [
            ("select street_address, city, state, zipcode, country_code, company_name, use_count, use_date from autofill_profiles", &["street-address", "address-level2", "address-level1", "postal-code", "country", "organization"][..]),
            ("select n.first_name, n.last_name, n.full_name, 0, 0, 0, p.use_count, p.use_date from autofill_profile_names n left join autofill_profiles p on p.guid = n.guid", &["given-name", "family-name", "name"][..]),
            ("select e.email, 0, 0, 0, 0, 0, p.use_count, p.use_date from autofill_profile_emails e left join autofill_profiles p on p.guid = e.guid", &["email"][..]),
            ("select h.number, 0, 0, 0, 0, 0, p.use_count, p.use_date from autofill_profile_phones h left join autofill_profiles p on p.guid = h.guid", &["tel"][..]),
        ] {
            let Ok(mut st) = c.db.prepare(sql) else { continue };
            let Ok(rows) = st.query_map([], |r| {
                let vals: Vec<String> = (0..6).map(|i| r.get::<_, Option<String>>(i).ok().flatten().unwrap_or_default()).collect();
                Ok((vals, r.get::<_, i64>(6).unwrap_or(1), r.get::<_, i64>(7).unwrap_or(0)))
            }) else { continue };
            for (vals, uses, when) in rows.filter_map(|x| x.ok()) {
                for (f, v) in fields.iter().zip(vals) {
                    if !v.trim().is_empty() && v != "0" {
                        out.push(FormEntry { field: f.to_string(), value: v.trim().to_string(), uses: uses.max(1) as u32, last: when.max(0) as u64 });
                    }
                }
            }
        }
    }
    out
}

fn chromium_forms(d: &Path) -> Vec<FormEntry> {
    let mut out = vec![];
    if let Some(c) = open_copy(&d.join("Web Data")) {
        if let Ok(mut st) = c.db.prepare("select name, value, count, date_last_used from autofill") {
            if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2).unwrap_or(1), r.get::<_, i64>(3).unwrap_or(0)))) {
                for (f, v, uses, when) in rows.filter_map(|x| x.ok()) {
                    out.push(FormEntry { field: f, value: v, uses: uses.max(1) as u32, last: when.max(0) as u64 });
                }
            }
        }
    }
    out.extend(chromium_addresses(d));
    out
}

fn chromium_cookies_path(d: &Path) -> PathBuf {
    let n = d.join("Network/Cookies");
    if n.exists() {
        n
    } else {
        d.join("Cookies")
    }
}

fn chromium_cookies(d: &Path, keys: &ChromeKeys, data: &mut Data) {
    let Some(c) = open_copy(&chromium_cookies_path(d)) else { return };
    // From version 24 a value starts with a hash of its site (32 bytes).
    let version: i64 = c.db.query_row("select value from meta where key = 'version'", [], |r| r.get::<_, String>(0)).ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let Ok(mut st) = c.db.prepare("select host_key, name, value, encrypted_value, path, expires_utc, is_secure, is_httponly, samesite, has_expires from cookies") else { return };
    let Ok(rows) = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            r.get::<_, Option<Vec<u8>>>(3)?.unwrap_or_default(),
            r.get::<_, String>(4).unwrap_or_else(|_| "/".into()),
            r.get::<_, i64>(5).unwrap_or(0),
            r.get::<_, i64>(6).unwrap_or(0),
            r.get::<_, i64>(7).unwrap_or(0),
            r.get::<_, i64>(8).unwrap_or(-1),
            r.get::<_, i64>(9).unwrap_or(1),
        ))
    }) else { return };
    let now = crate::now_secs() as i64;
    for (host, name, value, enc, path, expires, secure, http_only, same_site, has_expires) in rows.filter_map(|x| x.ok()) {
        let expires = if has_expires != 0 && expires > 0 { chrome_time(expires) as i64 } else { 0 };
        if expires != 0 && expires < now {
            continue;
        }
        let value = if !value.is_empty() || enc.is_empty() {
            value
        } else {
            match keys.decrypt(&enc) {
                Some(mut p) => {
                    if version >= 24 && p.len() >= 32 {
                        p.drain(..32);
                    }
                    match String::from_utf8(p) {
                        Ok(v) => v,
                        Err(_) => {
                            data.unreadable_cookies += 1;
                            continue;
                        }
                    }
                }
                None => {
                    data.unreadable_cookies += 1;
                    continue;
                }
            }
        };
        data.cookies.push(crate::engine::ImportCookie { domain: host, name, value, path, expires, secure: secure != 0, http_only: http_only != 0, same_site: same_site as i8 });
    }
}

// ── Firefox ────────────────────────────────────────────────────────────

fn firefox_bookmarks(d: &Path) -> Vec<Bookmark> {
    let Some(c) = open_copy(&d.join("places.sqlite")) else { return vec![] };
    let Ok(mut st) = c.db.prepare("select b.id, b.type, b.parent, coalesce(b.title, ''), coalesce(p.url, ''), coalesce(b.guid, ''), b.position from moz_bookmarks b left join moz_places p on b.fk = p.id order by b.parent, b.position") else { return vec![] };
    let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))) else { return vec![] };
    let rows: Vec<(i64, i64, i64, String, String, String)> = rows.filter_map(|x| x.ok()).collect();
    let by_id: HashMap<i64, &(i64, i64, i64, String, String, String)> = rows.iter().map(|r| (r.0, r)).collect();
    let root_name = |guid: &str| match guid {
        "toolbar_____" => Some(BAR),
        "menu________" => Some(MENU),
        "unfiled_____" => Some(OTHER),
        "mobile______" => Some(MOBILE),
        _ => None,
    };
    let mut out = vec![];
    for r in &rows {
        if r.1 != 1 || !http(&r.4) {
            continue;
        }
        // Up through its folders to one of the browser's own (tags and anything else are left out).
        let mut path = vec![];
        let mut at = r.2;
        let mut top = None;
        for _ in 0..64 {
            let Some(p) = by_id.get(&at) else { break };
            if let Some(n) = root_name(&p.5) {
                top = Some(n);
                break;
            }
            path.push(p.3.clone());
            at = p.2;
        }
        let Some(top) = top else { continue };
        path.push(top.to_string());
        path.reverse();
        out.push(Bookmark { folder: path, title: r.3.clone(), url: r.4.clone() });
    }
    out
}

fn firefox_history(d: &Path) -> Vec<(String, String, u64)> {
    let Some(c) = open_copy(&d.join("places.sqlite")) else { return vec![] };
    let Ok(mut st) = c.db.prepare("select url, coalesce(title, ''), last_visit_date from moz_places where last_visit_date is not null and hidden = 0 and url like 'http%' order by last_visit_date desc limit ?1") else { return vec![] };
    let rows = st.query_map([HISTORY_MAX as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, (r.get::<_, i64>(2)? / 1_000_000).max(0) as u64)));
    rows.map(|r| r.filter_map(|x| x.ok()).filter(|x| http(&x.0)).collect()).unwrap_or_default()
}

fn firefox_forms(d: &Path) -> Vec<FormEntry> {
    let Some(c) = open_copy(&d.join("formhistory.sqlite")) else { return vec![] };
    let Ok(mut st) = c.db.prepare("select fieldname, value, timesUsed, lastUsed from moz_formhistory") else { return vec![] };
    let rows = st.query_map([], |r| Ok(FormEntry { field: r.get(0)?, value: r.get(1)?, uses: r.get::<_, i64>(2).unwrap_or(1).max(1) as u32, last: (r.get::<_, i64>(3).unwrap_or(0) / 1_000_000).max(0) as u64 }));
    rows.map(|r| r.filter_map(|x| x.ok()).collect()).unwrap_or_default()
}

fn firefox_cookies(d: &Path) -> Vec<crate::engine::ImportCookie> {
    let Some(c) = open_copy(&d.join("cookies.sqlite")) else { return vec![] };
    let Ok(mut st) = c.db.prepare("select host, name, value, path, expiry, isSecure, isHttpOnly, sameSite from moz_cookies") else { return vec![] };
    let now = crate::now_secs() as i64;
    let rows = st.query_map([], |r| {
        let mut exp = r.get::<_, i64>(4).unwrap_or(0);
        // Newer versions keep milliseconds.
        if exp > 100_000_000_000 {
            exp /= 1000;
        }
        Ok(crate::engine::ImportCookie {
            domain: r.get(0)?,
            name: r.get(1)?,
            value: r.get(2)?,
            path: r.get(3)?,
            expires: exp,
            secure: r.get::<_, i64>(5).unwrap_or(0) != 0,
            http_only: r.get::<_, i64>(6).unwrap_or(0) != 0,
            same_site: match r.get::<_, i64>(7).unwrap_or(0) {
                1 => 1,
                2 => 2,
                _ => 0,
            },
        })
    });
    rows.map(|r| r.filter_map(|x| x.ok()).filter(|c| c.expires == 0 || c.expires > now).collect()).unwrap_or_default()
}

fn firefox_logins(d: &Path, primary: &str, data: &mut Data) {
    // Sites it was told never to save for.
    if let Some(c) = open_copy(&d.join("permissions.sqlite")) {
        if let Ok(mut st) = c.db.prepare("select origin from moz_perms where type = 'login-saving' and permission = 2") {
            if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
                data.never.extend(rows.filter_map(|x| x.ok()).map(|o| site_of_url(&o)).filter(|s| !s.is_empty()));
            }
        }
    }
    let Some(v) = std::fs::read_to_string(d.join("logins.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return };
    let logins = v["logins"].as_array().cloned().unwrap_or_default();
    if logins.is_empty() {
        return;
    }
    let key = match nss_key(&d.join("key4.db"), primary.as_bytes()) {
        Ok(k) => k,
        Err(NssError::Primary) => {
            data.needs_primary = true;
            data.unreadable_passwords = logins.len();
            return;
        }
        Err(NssError::Other) => {
            data.unreadable_passwords = logins.len();
            return;
        }
    };
    for l in logins {
        let site = site_of_url(l["hostname"].as_str().unwrap_or(""));
        let user = l["encryptedUsername"].as_str().and_then(|e| nss_decrypt_field(&key, e));
        let pass = l["encryptedPassword"].as_str().and_then(|e| nss_decrypt_field(&key, e));
        match (user, pass) {
            (Some(u), Some(p)) if !site.is_empty() && !p.is_empty() => data.logins.push(Login { site, user: u, password: p }),
            _ => data.unreadable_passwords += 1,
        }
    }
}

// ── NSS (Firefox's passwords) ─────────────────────────────────────────

/// Just enough DER to read NSS's records.
#[derive(Debug)]
enum Der<'a> {
    Seq(Vec<Der<'a>>),
    Oid(String),
    Bytes(&'a [u8]),
    Int(&'a [u8]),
    Other,
}

impl<'a> Der<'a> {
    fn parse(b: &'a [u8]) -> Option<(Der<'a>, &'a [u8])> {
        let tag = *b.first()?;
        let (len, head) = {
            let l0 = *b.get(1)? as usize;
            if l0 < 0x80 {
                (l0, 2)
            } else {
                let n = l0 & 0x7f;
                if n == 0 || n > 4 {
                    return None;
                }
                let mut l = 0usize;
                for i in 0..n {
                    l = (l << 8) | *b.get(2 + i)? as usize;
                }
                (l, 2 + n)
            }
        };
        let body = b.get(head..head + len)?;
        let rest = &b[head + len..];
        let v = match tag {
            0x30 => {
                let mut items = vec![];
                let mut r = body;
                while !r.is_empty() {
                    let (x, nr) = Der::parse(r)?;
                    items.push(x);
                    r = nr;
                }
                Der::Seq(items)
            }
            0x06 => {
                let mut parts = vec![];
                let first = *body.first()? as u64;
                parts.push(first / 40);
                parts.push(first % 40);
                let mut acc = 0u64;
                for &x in &body[1..] {
                    acc = (acc << 7) | (x & 0x7f) as u64;
                    if x & 0x80 == 0 {
                        parts.push(acc);
                        acc = 0;
                    }
                }
                Der::Oid(parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("."))
            }
            0x04 => Der::Bytes(body),
            0x02 => Der::Int(body),
            _ => Der::Other,
        };
        Some((v, rest))
    }
    fn at(&self, i: usize) -> Option<&Der<'a>> {
        match self {
            Der::Seq(v) => v.get(i),
            _ => None,
        }
    }
    fn oid(&self) -> Option<&str> {
        match self {
            Der::Oid(s) => Some(s),
            _ => None,
        }
    }
    fn bytes(&self) -> Option<&'a [u8]> {
        match self {
            Der::Bytes(b) => Some(b),
            _ => None,
        }
    }
    fn int(&self) -> Option<u64> {
        match self {
            Der::Int(b) if b.len() <= 8 => Some(b.iter().fold(0u64, |a, x| (a << 8) | *x as u64)),
            _ => None,
        }
    }
}

const OID_PBES2: &str = "1.2.840.113549.1.5.13";
const OID_PBE_SHA1_3DES: &str = "1.2.840.113549.1.12.5.1.3";
const OID_HMAC_SHA256: &str = "1.2.840.113549.2.9";
const OID_AES256_CBC: &str = "2.16.840.1.101.3.4.1.42";
const OID_3DES_CBC: &str = "1.2.840.113549.3.7";

fn hmac_sha1(key: &[u8], data: &[u8]) -> [u8; 20] {
    let mut m = Hmac::<Sha1>::new_from_slice(key).expect("hmac key");
    m.update(data);
    m.finalize().into_bytes().into()
}

/// The (primary) password hashed with the database's salt: SHA-1 of both in older databases; newer
/// NSS uses the hash as long as the salt (SHA-384 with a 48-byte salt). Each is tried, likeliest first.
fn nss_prehashes(global_salt: &[u8], password: &[u8]) -> Vec<Vec<u8>> {
    let all: Vec<Vec<u8>> = vec![
        Sha1::new().chain_update(global_salt).chain_update(password).finalize().to_vec(),
        sha2::Sha256::new().chain_update(global_salt).chain_update(password).finalize().to_vec(),
        sha2::Sha384::new().chain_update(global_salt).chain_update(password).finalize().to_vec(),
        sha2::Sha512::new().chain_update(global_salt).chain_update(password).finalize().to_vec(),
    ];
    let mut out: Vec<Vec<u8>> = all.iter().filter(|h| h.len() == global_salt.len()).cloned().collect();
    out.extend(all.into_iter().filter(|h| h.len() != global_salt.len()));
    out
}

/// A record encrypted with a key made from the (primary) password: SEQ { SEQ { algorithm, params }, data }.
/// `k`: the password hashed with the salt (nss_prehashes).
fn nss_pbe(der: &Der, global_salt: &[u8], k: &[u8]) -> Option<Vec<u8>> {
    let algo = der.at(0)?;
    let ct = der.at(1)?.bytes()?;
    match algo.at(0)?.oid()? {
        OID_PBES2 => {
            let p = algo.at(1)?;
            let kdf = p.at(0)?.at(1)?;
            let salt = kdf.at(0)?.bytes()?;
            let iter = kdf.at(1)?.int()? as u32;
            // The key's length and the hash are optional (AES-256 and SHA-256 in practice).
            let mut key_len = 32usize;
            let mut sha256 = true;
            for i in 2..4 {
                match kdf.at(i) {
                    Some(Der::Int(_)) => key_len = kdf.at(i)?.int()? as usize,
                    Some(Der::Seq(_)) => sha256 = kdf.at(i)?.at(0)?.oid()? == OID_HMAC_SHA256,
                    _ => {}
                }
            }
            let cipher = p.at(1)?;
            if cipher.at(0)?.oid()? != OID_AES256_CBC {
                return None;
            }
            let iv_tail = cipher.at(1)?.bytes()?;
            let mut iv = vec![0x04, 0x0e];
            iv.extend_from_slice(iv_tail);
            let _ = global_salt;
            let mut key = vec![0u8; key_len];
            if sha256 {
                pbkdf2::pbkdf2_hmac::<sha2::Sha256>(k, salt, iter, &mut key);
            } else {
                pbkdf2::pbkdf2_hmac::<Sha1>(k, salt, iter, &mut key);
            }
            if iv.len() != 16 || key.len() != 32 {
                return None;
            }
            cbc::Decryptor::<aes::Aes256>::new_from_slices(&key, &iv).ok()?.decrypt_padded_vec_mut::<Pkcs7>(ct).ok()
        }
        OID_PBE_SHA1_3DES => {
            let p = algo.at(1)?;
            let entry_salt = p.at(0)?.bytes()?;
            let hp = k;
            let mut pes = entry_salt.to_vec();
            pes.resize(20.max(entry_salt.len()), 0);
            let chp = Sha1::new().chain_update(hp).chain_update(entry_salt).finalize();
            let k1 = hmac_sha1(&chp, &[&pes[..], entry_salt].concat());
            let tk = hmac_sha1(&chp, &pes);
            let k2 = hmac_sha1(&chp, &[&tk[..], entry_salt].concat());
            let k: Vec<u8> = [&k1[..], &k2[..]].concat();
            let (key, iv) = (&k[..24], &k[k.len() - 8..]);
            cbc::Decryptor::<des::TdesEde3>::new_from_slices(key, iv).ok()?.decrypt_padded_vec_mut::<Pkcs7>(ct).ok()
        }
        _ => None,
    }
}

enum NssError {
    /// The primary password is needed (or was wrong).
    Primary,
    Other,
}

/// The key Firefox's logins are encrypted with, from key4.db.
fn nss_key(path: &Path, password: &[u8]) -> Result<Vec<u8>, NssError> {
    let c = open_copy(path).ok_or(NssError::Other)?;
    let (salt, check): (Vec<u8>, Vec<u8>) = c.db.query_row("select item1, item2 from metadata where id = 'password'", [], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|_| NssError::Other)?;
    let (der, _) = Der::parse(&check).ok_or(NssError::Other)?;
    let k = nss_prehashes(&salt, password).into_iter().find(|k| nss_pbe(&der, &salt, k).is_some_and(|p| p.starts_with(b"password-check"))).ok_or(NssError::Primary)?;
    let mut st = c.db.prepare("select a11, a102 from nssPrivate").map_err(|_| NssError::Other)?;
    let rows: Vec<(Vec<u8>, Vec<u8>)> = st.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<Vec<u8>>>(1)?.unwrap_or_default()))).map_err(|_| NssError::Other)?.filter_map(|x| x.ok()).collect();
    const KEY_ID: [u8; 16] = [0xf8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    let pick = rows.iter().find(|r| r.1 == KEY_ID).or(rows.first()).ok_or(NssError::Other)?;
    let (der, _) = Der::parse(&pick.0).ok_or(NssError::Other)?;
    nss_pbe(&der, &salt, &k).ok_or(NssError::Other)
}

/// One of logins.json's fields: base64 of SEQ { key id, SEQ { cipher, iv }, data }.
fn nss_decrypt_field(key: &[u8], b64: &str) -> Option<String> {
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    let (der, _) = Der::parse(&raw)?;
    let algo = der.at(1)?;
    let iv = algo.at(1)?.bytes()?;
    let ct = der.at(2)?.bytes()?;
    let plain = match algo.at(0)?.oid()? {
        OID_3DES_CBC => cbc::Decryptor::<des::TdesEde3>::new_from_slices(key.get(..24)?, iv).ok()?.decrypt_padded_vec_mut::<Pkcs7>(ct).ok()?,
        OID_AES256_CBC => cbc::Decryptor::<aes::Aes256>::new_from_slices(key.get(..32)?, iv).ok()?.decrypt_padded_vec_mut::<Pkcs7>(ct).ok()?,
        _ => return None,
    };
    String::from_utf8(plain).ok()
}

// ── passwords from a file ──────────────────────────────────────────────

/// Passwords exported as CSV by any browser or password manager: the columns are found by their names
/// (url/origin/hostname/website, username/login, password).
pub fn logins_from_csv(text: &str) -> Vec<Login> {
    let rows = csv_rows(text);
    let Some(head) = rows.first() else { return vec![] };
    let col = |names: &[&str]| head.iter().position(|h| names.contains(&h.trim().to_lowercase().as_str()));
    let (Some(u), Some(p)) = (col(&["url", "origin", "origin_url", "hostname", "website", "login_uri", "site", "web site"]), col(&["password", "login_password"])) else { return vec![] };
    let user = col(&["username", "user", "login", "login_username", "email", "user name"]);
    rows[1..]
        .iter()
        .filter_map(|r| {
            let url = r.get(u)?.trim();
            let site = site_of_url(if url.contains("://") { url.to_string() } else { format!("https://{url}") }.as_str());
            let pass = r.get(p)?.to_string();
            (!site.is_empty() && !pass.is_empty()).then(|| Login { site, user: user.and_then(|i| r.get(i)).cloned().unwrap_or_default(), password: pass })
        })
        .collect()
}

/// RFC 4180: quoted fields, doubled quotes, line breaks inside quotes.
fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let mut row = vec![];
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else {
            match c {
                '"' => quoted = true,
                ',' => row.push(std::mem::take(&mut field)),
                '\r' => {}
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                _ => field.push(c),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|r| !(r.len() == 1 && r[0].is_empty()));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_columns_by_name() {
        let t = "name,url,username,password,note\nEx,https://www.example.com/login,me,\"p,w\"\"x\",\nBad,,u,p,\n";
        let l = logins_from_csv(t);
        assert_eq!(l, vec![Login { site: "example.com".into(), user: "me".into(), password: "p,w\"x".into() }]);
    }

    #[test]
    fn chrome_v10_round_trip() {
        use aes::cipher::BlockEncryptMut;
        let k = chrome_key(b"peanuts");
        let ct = cbc::Encryptor::<aes::Aes128>::new_from_slices(&k, &[b' '; 16]).unwrap().encrypt_padded_vec_mut::<Pkcs7>(b"hunter2");
        let blob = [b"v10".as_slice(), &ct].concat();
        assert_eq!(ChromeKeys::test("x").decrypt(&blob).unwrap(), b"hunter2");
    }

    /// IMPORT_TEST_HOME=dir (else the real home): what is found and read. Details (titles, users,
    /// passwords) only with IMPORT_TEST_SHOW, meant for made-up test profiles.
    #[test]
    #[ignore]
    fn probe_home() {
        let h = std::env::var("IMPORT_TEST_HOME").map(PathBuf::from).unwrap_or_else(|_| home());
        let show = std::env::var_os("IMPORT_TEST_SHOW").is_some();
        let all = Parts { bookmarks: true, history: true, passwords: true, forms: true, cookies: true };
        for s in find_in(&h) {
            println!("SOURCE {} ({:?}) {}", s.label(), s.kind, s.dir.display());
            println!("  counts {:?}", count(&s));
            let primary = std::env::var("IMPORT_TEST_PRIMARY").ok();
            let d = read(&s, all, primary.as_deref());
            println!("  read: bookmarks={} history={} logins={} never={} forms={} cookies={} unreadable_pw={} unreadable_ck={} needs_primary={}", d.bookmarks.len(), d.history.len(), d.logins.len(), d.never.len(), d.forms.len(), d.cookies.len(), d.unreadable_passwords, d.unreadable_cookies, d.needs_primary);
            // What the keyring would refuse (counts only).
            let empty_site = d.logins.iter().filter(|l| l.site.is_empty()).count();
            let empty_pw = d.logins.iter().filter(|l| l.password.is_empty()).count();
            let newline = d.logins.iter().filter(|l| l.password.contains('\n')).count();
            let site_scheme = d.logins.iter().filter(|l| l.site.contains("://")).count();
            println!("  logins: empty_site={empty_site} empty_pw={empty_pw} newline={newline} site_has_scheme={site_scheme}");
            if show {
                for b in &d.bookmarks { println!("    BM {:?} {:?} {}", b.folder, b.title, b.url); }
                for x in &d.history { println!("    H {} {:?} {}", x.0, x.1, x.2); }
                for l in &d.logins { println!("    PW {} {:?} {:?}", l.site, l.user, l.password); }
                println!("    NEVER {:?}", d.never);
                for f in &d.forms { println!("    F {} = {:?} x{} @{}", f.field, f.value, f.uses, f.last); }
                for c in &d.cookies { println!("    C {:?}", c); }
            }
        }
    }

    #[test]
    fn sites() {
        assert_eq!(site_of_url("https://user@www.Example.com:8443/x?y"), "example.com");
        assert_eq!(site_of_url("android://abc@com.app/"), "com.app");
    }
}
