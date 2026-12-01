//! Addresses, and what a key press means to a page.

use gpui::Keystroke;

use std::sync::RwLock;

static TEMPLATE: RwLock<String> = RwLock::new(String::new());

/// The search address in use: `%s` where the words go.
pub fn set_search(t: &str) {
    *TEMPLATE.write().unwrap() = t.to_string();
}

fn search_for(words: &str) -> String {
    let t = TEMPLATE.read().unwrap().clone();
    let t = if t.is_empty() { "https://duckduckgo.com/?q=%s".to_string() } else { t };
    let w = escape(words);
    if t.contains("%s") { t.replace("%s", &w) } else { format!("{t}{w}") }
}

/// Whether an address is one of our searches.
pub fn is_search(url: &str) -> bool {
    let t = TEMPLATE.read().unwrap().clone();
    let t = if t.is_empty() { "https://duckduckgo.com/?q=%s".to_string() } else { t };
    url.starts_with(t.split("%s").next().unwrap_or(&t))
}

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
    search_for(t)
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

/// A site on the start page: what to call it, where it goes, and its icon as a data address (if it has one).
pub struct Tile {
    pub title: String,
    pub url: String,
    pub icon: Option<String>,
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

pub fn newtab_html(template: &str, ground: &str, ink: &str, ink3: &str, accent: &str, hover: &str, tiles: &[Tile], private: bool) -> String {
    let mut grid = String::new();
    for t in tiles {
        let letter = t.title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "·".into());
        let icon = match &t.icon {
            Some(d) => format!("<img src=\"{}\" alt=\"\">", esc(d)),
            None => format!("<span>{}</span>", esc(&letter)),
        };
        grid.push_str(&format!("<a href=\"{}\"><i>{}</i><b>{}</b></a>", esc(&t.url), icon, esc(&t.title)));
    }
    let tiles_html = if private {
        "<div id=p><b>Private browsing</b><span>Pages you open in this tab are not kept: no history, no saved session, and its cookies and site data are deleted when you close the last private tab. Sites, your network and your employer or school can still see what you visit.</span></div>".to_string()
    } else if grid.is_empty() {
        String::new()
    } else {
        format!("<div id=g>{grid}</div>")
    };
    let template_json = serde_json::to_string(template).unwrap_or_default();
    let font = crate::engine::system_fonts().0.replace('\'', "");
    format!(
        r#"<!doctype html><meta charset=utf-8><title>New tab</title>
<style>
html,body{{height:100%;margin:0;background:{ground};color:{ink};font-family:'{font}',system-ui,sans-serif}}
body{{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:28px}}
#t{{font-size:72px;font-weight:600;letter-spacing:-2px}}
#d{{color:{ink3};font-size:15px;margin-top:-18px}}
form{{width:min(560px,86vw)}}
input{{width:100%;box-sizing:border-box;height:52px;border-radius:26px;border:1px solid transparent;background:{hover};color:{ink};font:inherit;font-size:16px;padding:0 24px;outline:none;transition:border-color .15s}}
input::placeholder{{color:{ink3}}}
input:focus{{border-color:{accent}}}
#g{{display:grid;grid-template-columns:repeat(auto-fill,108px);gap:10px 14px;justify-content:center;width:min(760px,90vw);margin-top:6px}}
#g a{{display:flex;flex-direction:column;align-items:center;gap:9px;padding:14px 6px 10px;border-radius:18px;text-decoration:none;color:{ink};transition:background .15s,transform .15s}}
#g a:hover{{background:{hover};transform:translateY(-2px)}}
#g i{{width:56px;height:56px;border-radius:15px;background:{hover};display:flex;align-items:center;justify-content:center;font-style:normal;overflow:hidden}}
#g i img{{width:32px;height:32px;object-fit:contain}}
#g i span{{font-size:24px;font-weight:600;color:{ink3}}}
#p{{display:flex;flex-direction:column;gap:8px;align-items:center;text-align:center;max-width:520px;margin-top:6px;color:{ink3};font-size:13.5px;line-height:1.55}}
#p b{{color:{accent};font-size:15px;font-weight:600}}
#g b{{font-weight:500;font-size:12.5px;max-width:100px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:{ink3}}}
</style>
<div id=t></div><div id=d></div>
<form id=f><input id=q placeholder="Search or enter an address" autofocus autocomplete=off></form>
{tiles_html}
<script>
function tick(){{var n=new Date();document.getElementById('t').textContent=n.toLocaleTimeString([],{{hour:'2-digit',minute:'2-digit'}});
document.getElementById('d').textContent=n.toLocaleDateString([],{{weekday:'long',month:'long',day:'numeric'}});}}
tick();setInterval(tick,10000);
var T={{template:{template_json}}};
document.getElementById('f').onsubmit=function(e){{e.preventDefault();var v=document.getElementById('q').value.trim();if(!v)return;
if(/^[a-z]+:\/\//i.test(v)){{location.href=v;return}}
if(!/\s/.test(v)&&/[.:]/.test(v)){{location.href=(/^(localhost|127\.|192\.168\.|10\.)/.test(v)?'http://':'https://')+v;return}}
var w=encodeURIComponent(v);location.href=T.template.indexOf('%s')>=0?T.template.replace('%s',w):T.template+w;}};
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
