//! Saved logins. They live in the login keyring (the Secret Service, as `secret-tool` reaches it), not in a file
//! of the browser's: each is an item with the attributes service, site and user, and the password as its secret.
//!
//! Before the browser fills or shows one, it can ask for your face (the shell's face unlock, through PAM) or your
//! login password. That lock is the browser's own: the keyring itself is open for anything else that runs as you.

use std::io::{BufRead, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};

const SERVICE: &str = "hyprshell-browser";

#[derive(Clone, Debug, PartialEq)]
pub struct Login {
    pub site: String,
    pub user: String,
    pub password: String,
    pub modified: String,
}

/// A site as logins are filed under it: its host, lower case, without a leading `www.`.
pub fn site_of(host: &str) -> String {
    let h = host.trim().to_lowercase();
    h.strip_prefix("www.").map(str::to_string).unwrap_or(h)
}

/// What `secret-tool search --all` printed.
pub fn parse(out: &str) -> Vec<Login> {
    let mut logins = vec![];
    let mut cur: Option<Login> = None;
    for line in out.lines() {
        if line.starts_with('[') && line.ends_with(']') {
            if let Some(l) = cur.take() {
                logins.push(l);
            }
            cur = Some(Login { site: String::new(), user: String::new(), password: String::new(), modified: String::new() });
        } else if let Some(l) = cur.as_mut() {
            if let Some(v) = line.strip_prefix("secret = ") {
                l.password = v.to_string();
            } else if let Some(v) = line.strip_prefix("modified = ") {
                l.modified = v.to_string();
            } else if let Some(v) = line.strip_prefix("attribute.site = ") {
                l.site = v.to_string();
            } else if let Some(v) = line.strip_prefix("attribute.user = ") {
                l.user = v.to_string();
            }
        }
    }
    if let Some(l) = cur {
        logins.push(l);
    }
    logins.retain(|l| !l.site.is_empty());
    logins
}

/// The logins with these attributes, asked of the Secret Service itself: each item read on its own, so
/// one the keyring cannot give (a broken or vanished entry) is passed over instead of taking every
/// other with it, as `secret-tool search` does. None when the service cannot be reached at all.
fn dbus_search(extra: &[&str]) -> Option<Vec<Login>> {
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    const DEST: &str = "org.freedesktop.secrets";
    const SVC: &str = "org.freedesktop.Secret.Service";
    const ITEM: &str = "org.freedesktop.Secret.Item";
    let conn = zbus::blocking::Connection::session().ok()?;
    let svc = zbus::blocking::Proxy::new(&conn, DEST, "/org/freedesktop/secrets", SVC).ok()?;
    let mut attrs: HashMap<&str, &str> = HashMap::new();
    attrs.insert("service", SERVICE);
    for kv in extra.chunks(2) {
        if let [k, v] = kv {
            attrs.insert(k, v);
        }
    }
    let (unlocked, _locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = svc.call("SearchItems", &(attrs,)).ok()?;
    // Secrets handed over as they are ("plain"): on the session bus, to this process only.
    let (_out, session): (OwnedValue, OwnedObjectPath) = svc.call("OpenSession", &("plain", Value::from(""))).ok()?;
    let mut out = vec![];
    for path in unlocked {
        let Ok(item) = zbus::blocking::Proxy::new(&conn, DEST, path.as_str(), ITEM) else { continue };
        let Ok(a) = item.get_property::<HashMap<String, String>>("Attributes") else { continue };
        let Ok(secret) = item.call::<_, _, (OwnedObjectPath, Vec<u8>, Vec<u8>, String)>("GetSecret", &(&session,)) else { continue };
        let Ok(password) = String::from_utf8(secret.2) else { continue };
        let when = item.get_property::<u64>("Modified").unwrap_or(0);
        let modified = glib::DateTime::from_unix_local(when as i64).ok().and_then(|d| d.format("%Y-%m-%d %H:%M:%S").ok()).map(|g| g.to_string()).unwrap_or_default();
        let site = a.get("site").cloned().unwrap_or_default();
        if site.is_empty() {
            continue;
        }
        out.push(Login { site, user: a.get("user").cloned().unwrap_or_default(), password, modified });
    }
    if let Ok(s) = zbus::blocking::Proxy::new(&conn, DEST, session.as_str(), "org.freedesktop.Secret.Session") {
        let _ = s.call::<_, _, ()>("Close", &());
    }
    Some(out)
}

fn search(extra: &[&str]) -> Vec<Login> {
    if let Some(l) = dbus_search(extra) {
        return l;
    }
    // The tool prints an item's words on stdout and its attributes on stderr: both go through one pipe, in order.
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "exec secret-tool \"$@\" 2>&1", "sh", "search", "--all", "service", SERVICE]).args(extra).stdin(Stdio::null());
    cmd.output().ok().map(|o| parse(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// Every saved login, by site then user.
pub fn all() -> Vec<Login> {
    let mut l = search(&[]);
    l.sort_by(|a, b| (a.site.as_str(), a.user.as_str()).cmp(&(b.site.as_str(), b.user.as_str())));
    l
}

pub fn for_site(site: &str) -> Vec<Login> {
    let mut l = search(&["site", site]);
    l.sort_by(|a, b| b.modified.cmp(&a.modified));
    l
}

/// Save one (the same site and user is replaced). The password goes to the tool on its stdin.
pub fn save(site: &str, user: &str, password: &str) -> bool {
    if site.is_empty() || password.is_empty() || password.contains('\n') {
        return false;
    }
    let label = if user.is_empty() { format!("Password for {site}") } else { format!("{user} at {site}") };
    let Ok(mut child) = Command::new("secret-tool").args(["store", "--label", &label, "service", SERVICE, "site", site, "user", user]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(password.as_bytes());
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

pub fn remove(site: &str, user: &str) {
    let _ = Command::new("secret-tool").args(["clear", "service", SERVICE, "site", site, "user", user]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// A new password: letters, digits and a few signs, from the system's random numbers.
pub fn generate(len: usize) -> String {
    const SET: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789-_.!?#";
    let mut buf = vec![0u8; len.max(8)];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut buf)).is_err() {
        return String::new();
    }
    // Rejection of the biased top of the byte range keeps every sign equally likely.
    let limit = 256 - 256 % SET.len();
    let mut out = String::new();
    let mut extra = vec![0u8; 64];
    let mut i = 0;
    while out.len() < buf.len() {
        if i >= buf.len() {
            if std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut extra)).is_err() {
                return String::new();
            }
            buf = extra.clone();
            i = 0;
        }
        let b = buf[i] as usize;
        i += 1;
        if b < limit {
            out.push(SET[b % SET.len()] as char);
        }
    }
    out.truncate(len.max(8));
    out
}

// ── the lock ────────────────────────────────────────────────────────────

pub enum Gate {
    /// Words from the face check ("Your face isn't in view of the camera").
    Info(String),
    Done(bool),
}

fn shell_binary() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("HYPRSHELL_RS").map(std::path::PathBuf::from).filter(|p| p.exists()) {
        return Some(p);
    }
    let home = crate::home_var().unwrap_or_default();
    [std::path::Path::new(&home).join(".local/share/hyprshell/rust/bin/hyprshell-rs"), std::path::PathBuf::from("/usr/local/bin/hyprshell-rs"), std::path::PathBuf::from("/usr/bin/hyprshell-rs")].into_iter().find(|p| p.exists())
}

/// Whether the shell's face unlock is there to ask.
pub fn face_available() -> bool {
    if let Ok(f) = std::env::var("BROWSER_TEST_FACE") {
        return !f.is_empty();
    }
    shell_binary().is_some() && std::path::Path::new("/etc/pam.d/hyprshell-lock").exists()
}

fn user() -> String {
    std::env::var("USER").unwrap_or_default()
}

/// Ask PAM: your face (`password` None, service `hyprshell-lock`) or your login password (service `login`). The
/// answer comes on the channel. A face that is not found ends the wait after 15 seconds.
pub fn ask(password: Option<String>) -> Receiver<Gate> {
    let (tx, rx) = channel();
    // Tests: BROWSER_TEST_FACE=found or missed stands in for the camera (the face only: a password
    // is still checked for real), so a test never looks through this machine's camera.
    if let (None, Ok(f)) = (&password, std::env::var("BROWSER_TEST_FACE")) {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            let _ = tx.send(Gate::Done(f == "found"));
        });
        return rx;
    }
    std::thread::spawn(move || {
        let Some(bin) = shell_binary() else {
            let _ = tx.send(Gate::Done(false));
            return;
        };
        let service = if password.is_some() { "login" } else { "hyprshell-lock" };
        let Ok(mut child) = Command::new(bin).args(["--pam-helper", service, &user()]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
            let _ = tx.send(Gate::Done(false));
            return;
        };
        let mut stdin = child.stdin.take();
        let stdout = child.stdout.take();
        // A face that never comes: the helper is ended.
        let pid = child.id();
        let (done_tx, done_rx) = channel::<()>();
        std::thread::spawn(move || {
            if done_rx.recv_timeout(std::time::Duration::from_secs(15)).is_err() {
                let _ = Command::new("kill").arg(pid.to_string()).status();
            }
        });
        let mut ok = false;
        if let Some(out) = stdout {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                match v["ev"].as_str() {
                    Some("prompt") => {
                        // Only a password is ever typed in; a face has nothing to answer.
                        let answer = password.clone().unwrap_or_default();
                        if let Some(si) = stdin.as_mut() {
                            let _ = writeln!(si, "{answer}");
                            let _ = si.flush();
                        }
                    }
                    Some("info") => {
                        let msg = v["msg"].as_str().unwrap_or("").trim_matches('\u{200b}').trim().to_string();
                        if !msg.is_empty() {
                            let _ = tx.send(Gate::Info(msg));
                        }
                    }
                    Some("done") => {
                        ok = v["ok"].as_bool().unwrap_or(false);
                        break;
                    }
                    _ => {}
                }
            }
        }
        let _ = done_tx.send(());
        drop(stdin);
        let _ = child.wait();
        let _ = tx.send(Gate::Done(ok));
    });
    rx
}

#[cfg(test)]
mod tests {
    /// The real keyring, read-only: how many logins are listed (counts only).
    #[test]
    #[ignore]
    fn probe_keyring() {
        let all = super::all();
        let empty = all.iter().filter(|l| l.password.is_empty()).count();
        let dated = all.iter().filter(|l| !l.modified.is_empty()).count();
        println!("PROBE listed={} empty_pw={} dated={}", all.len(), empty, dated);
    }

    use super::*;

    #[test]
    fn reads_secret_tool_output() {
        let out = "[/12]\nlabel = bob at example.test\nsecret = p@ss word!\ncreated = 2026-12-01 18:37:23\nmodified = 2026-12-01 18:40:00\nschema = org.freedesktop.Secret.Generic\nattribute.site = example.test\nattribute.user = bob smith\nattribute.service = hyprshell-browser\n\n[/13]\nlabel = x\nsecret = two\nattribute.site = other.test\nattribute.user = \n";
        let l = parse(out);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].site.as_str(), l[0].user.as_str(), l[0].password.as_str()), ("example.test", "bob smith", "p@ss word!"));
        assert_eq!(l[1].site, "other.test");
        assert_eq!(l[0].modified, "2026-12-01 18:40:00");
    }

    #[test]
    fn sites_are_filed_without_www() {
        assert_eq!(site_of("WWW.Example.com"), "example.com");
        assert_eq!(site_of("accounts.example.com"), "accounts.example.com");
    }

    #[test]
    fn generated_passwords_differ_and_have_the_length() {
        let a = generate(20);
        let b = generate(20);
        assert_eq!(a.len(), 20);
        assert_ne!(a, b);
    }
}

