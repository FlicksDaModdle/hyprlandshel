//! Addresses, and what a key press means to a page.

use gpui::Keystroke;

pub const SEARCH: &str = "https://duckduckgo.com/?q=";

fn escape(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// What was typed, as an address: a URL as it is, a host made one, anything else searched.
pub fn normalize(input: &str) -> String {
    let t = input.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.contains("://") || t.starts_with("about:") || t.starts_with("file:") || t.starts_with("data:") {
        return t.to_string();
    }
    let looks_host = !t.contains(' ') && (t.contains('.') || t.starts_with("localhost") || t.contains(':'));
    if looks_host {
        let local = t.starts_with("localhost") || t.starts_with("127.") || t.starts_with("192.168.") || t.starts_with("10.");
        return format!("{}://{t}", if local { "http" } else { "https" });
    }
    format!("{SEARCH}{}", escape(t))
}

/// "https://www.example.com/a/b?c" as ("example.com", "/a/b?c").
pub fn split_uri(uri: &str) -> (String, String) {
    let rest = uri.split_once("://").map(|x| x.1).unwrap_or(uri);
    let (host, path) = match rest.find(|c| c == '/' || c == '?' || c == '#') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host = host.trim_start_matches("www.");
    let path = if path == "/" { "" } else { path };
    (host.to_string(), path.to_string())
}

pub fn is_newtab(uri: &str) -> bool {
    uri.is_empty() || uri.starts_with("hyprshell://") || uri == "about:blank"
}

pub fn newtab_html(ground: &str, ink: &str, ink3: &str, accent: &str, hover: &str) -> String {
    format!(
        r#"<!doctype html><meta charset=utf-8><title>New tab</title>
<style>
html,body{{height:100%;margin:0;background:{ground};color:{ink};font-family:Inter,system-ui,sans-serif}}
body{{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:28px}}
#t{{font-size:72px;font-weight:600;letter-spacing:-2px}}
#d{{color:{ink3};font-size:15px;margin-top:-18px}}
form{{width:min(560px,86vw)}}
input{{width:100%;box-sizing:border-box;height:52px;border-radius:26px;border:1px solid transparent;background:{hover};color:{ink};font:inherit;font-size:16px;padding:0 24px;outline:none;transition:border-color .15s}}
input::placeholder{{color:{ink3}}}
input:focus{{border-color:{accent}}}
</style>
<div id=t></div><div id=d></div>
<form action="https://duckduckgo.com/" method=get><input name=q placeholder="Search or enter an address" autofocus autocomplete=off></form>
<script>
function tick(){{var n=new Date();document.getElementById('t').textContent=n.toLocaleTimeString([],{{hour:'2-digit',minute:'2-digit'}});
document.getElementById('d').textContent=n.toLocaleDateString([],{{weekday:'long',month:'long',day:'numeric'}});}}
tick();setInterval(tick,10000);
</script>"#
    )
}

/// The X keysym for a key press.
pub fn keyval(k: &Keystroke) -> Option<u32> {
    let named = match k.key.as_str() {
        "enter" => 0xff0d,
        "backspace" => 0xff08,
        "tab" => 0xff09,
        "escape" => 0xff1b,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "delete" => 0xffff,
        "insert" => 0xff63,
        "space" => 0x20,
        f if f.starts_with('f') && f[1..].parse::<u32>().is_ok() => 0xffbd + f[1..].parse::<u32>().unwrap(),
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    let ch = k.key_char.as_deref().and_then(|c| c.chars().next()).or_else(|| {
        let mut it = k.key.chars();
        match (it.next(), it.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        }
    })?;
    let cp = ch as u32;
    Some(if cp < 0x100 { cp } else { 0x0100_0000 + cp })
}
