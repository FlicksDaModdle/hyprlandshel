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
/// The key's place on the keyboard (an XKB keycode, as a US keyboard has it): what a page reads as
/// `event.code` ("ArrowUp", "KeyM", "Space"), which many video players go by. 0: not known.
pub fn hw_keycode(k: &Keystroke) -> u32 {
    let key = k.key.as_str();
    const ROWS: [(&str, u32); 4] = [("1234567890-=", 10), ("qwertyuiop[]", 24), ("asdfghjkl;'`", 38), ("zxcvbnm,./", 52)];
    if key.chars().count() == 1 {
        let c = key.chars().next().unwrap().to_ascii_lowercase();
        if c == '\\' {
            return 51;
        }
        for (row, first) in ROWS {
            if let Some(i) = row.chars().position(|x| x == c) {
                return first + i as u32;
            }
        }
        // A shifted character: the key it is on.
        let base = match c {
            '!' => '1', '@' => '2', '#' => '3', '$' => '4', '%' => '5', '^' => '6', '&' => '7', '*' => '8', '(' => '9', ')' => '0',
            '_' => '-', '+' => '=', '{' => '[', '}' => ']', ':' => ';', '"' => '\'', '~' => '`', '<' => ',', '>' => '.', '?' => '/', '|' => '\\',
            _ => return 0,
        };
        if base == '\\' {
            return 51;
        }
        for (row, first) in ROWS {
            if let Some(i) = row.chars().position(|x| x == base) {
                return first + i as u32;
            }
        }
        return 0;
    }
    match key {
        "escape" => 9,
        "backspace" => 22,
        "tab" => 23,
        "enter" => 36,
        "space" => 65,
        "f1" => 67, "f2" => 68, "f3" => 69, "f4" => 70, "f5" => 71, "f6" => 72, "f7" => 73, "f8" => 74, "f9" => 75, "f10" => 76, "f11" => 95, "f12" => 96,
        "home" => 110,
        "up" => 111,
        "pageup" => 112,
        "left" => 113,
        "right" => 114,
        "end" => 115,
        "down" => 116,
        "pagedown" => 117,
        "insert" => 118,
        "delete" => 119,
        _ => 0,
    }
}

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

/// The reader view of an article: calm type on the browser's own colours, a column to read in.
/// Scripts of the article cannot run (a policy lets only this page's own little script through).
pub fn reader_html(title: &str, byline: &str, site: &str, content: &str, dir: &str, ground: &str, ink: &str, ink2: &str, ink3: &str, accent: &str, hover: &str, rule: &str) -> String {
    let font = crate::engine::system_fonts().clone();
    let esc_t = esc(title);
    let meta = [site, byline].iter().filter(|x| !x.trim().is_empty()).map(|x| esc(x.trim())).collect::<Vec<_>>().join(" · ");
    format!(
        r##"<!doctype html><meta charset=utf-8><title>{esc_t}</title>
<meta http-equiv="Content-Security-Policy" content="script-src 'nonce-hsreader'; object-src 'none'; frame-src 'none'; base-uri 'self'">
<style>
html{{background:{ground};color:{ink}}}
body{{margin:0;font-family:'{sans}',system-ui,sans-serif;font-size:19px;line-height:1.75}}
body.serif{{font-family:'{serif}',Georgia,serif}}
#bar{{position:fixed;top:14px;right:18px;display:flex;gap:6px;z-index:5}}
#bar button{{height:32px;min-width:36px;padding:0 12px;border-radius:16px;border:0;background:{hover};color:{ink2};font:600 13px/1 system-ui,sans-serif;cursor:pointer}}
#bar button:hover{{background:{rule};color:{ink}}}
main{{max-width:690px;margin:0 auto;padding:72px 24px 120px}}
h1.t{{font-size:2.0em;line-height:1.2;letter-spacing:-0.01em;margin:0 0 10px;font-weight:700}}
.m{{color:{ink3};font-size:0.78em;margin-bottom:34px;padding-bottom:22px;border-bottom:1px solid {rule}}}
article img,article video{{max-width:100%;height:auto;border-radius:10px}}
article figure{{margin:1.6em 0}} article figcaption{{color:{ink3};font-size:.8em;margin-top:8px}}
article a{{color:{accent}}}
article h1,article h2,article h3{{line-height:1.3;margin:1.8em 0 .6em}}
article p,article ul,article ol{{margin:0 0 1.15em}}
article blockquote{{margin:1.4em 0;padding:2px 0 2px 20px;border-left:3px solid {accent};color:{ink2}}}
article pre{{overflow:auto;padding:14px 16px;background:{hover};border-radius:10px;font-size:.82em;line-height:1.55}}
article code{{font-family:'{mono}',monospace;font-size:.9em}}
article table{{border-collapse:collapse;max-width:100%;display:block;overflow:auto}} article td,article th{{border:1px solid {rule};padding:6px 10px}}
</style>
<div id=bar><button id=sm title="Smaller text">A−</button><button id=lg title="Larger text">A+</button><button id=ff title="Serif or sans">Aa</button></div>
<main dir="{dir}"><h1 class=t>{esc_t}</h1><div class=m>{meta}</div><article>{content}</article></main>
<script nonce="hsreader">
var s=19,b=document.body;
document.getElementById('sm').onclick=function(){{s=Math.max(13,s-1);b.style.fontSize=s+'px'}};
document.getElementById('lg').onclick=function(){{s=Math.min(30,s+1);b.style.fontSize=s+'px'}};
document.getElementById('ff').onclick=function(){{b.classList.toggle('serif')}};
</script>"##,
        sans = font.0.replace('\'', ""),
        serif = font.1.replace('\'', ""),
        mono = font.2.replace('\'', ""),
        dir = if dir == "rtl" { "rtl" } else { "ltr" },
    )
}

/// A page's source as lines for the view-source tab, HTML coloured: tags, attribute names, values,
/// comments and the doctype each in a class of their own (t, a, v, c, d), one `div.l` a line.
pub fn source_html(text: &str) -> String {
    let mut lines: Vec<String> = vec![String::new()];
    let mut put = |cls: &str, s: &str| {
        for (k, part) in s.split('\n').enumerate() {
            if k > 0 {
                lines.push(String::new());
            }
            if part.is_empty() {
                continue;
            }
            let e = part.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            let l = lines.last_mut().unwrap();
            if cls.is_empty() {
                l.push_str(&e);
            } else {
                l.push_str(&format!("<span class={cls}>{e}</span>"));
            }
        }
    };
    let b = text.as_bytes();
    let mut i = 0;
    // Inside <script> or <style>: plain text until its end tag.
    let mut raw: Option<&str> = None;
    while i < b.len() {
        if let Some(end) = raw {
            let rest = &text[i..];
            let at = rest.to_ascii_lowercase().find(&format!("</{end}")).unwrap_or(rest.len());
            put("", &rest[..at]);
            i += at;
            raw = None;
            continue;
        }
        if b[i] != b'<' {
            let at = text[i..].find('<').map(|x| i + x).unwrap_or(b.len());
            put("", &text[i..at]);
            i = at;
            continue;
        }
        if text[i..].starts_with("<!--") {
            let at = text[i + 4..].find("-->").map(|x| i + 4 + x + 3).unwrap_or(b.len());
            put("c", &text[i..at]);
            i = at;
            continue;
        }
        if text[i..].starts_with("<!") || text[i..].starts_with("<?") {
            let at = text[i..].find('>').map(|x| i + x + 1).unwrap_or(b.len());
            put("d", &text[i..at]);
            i = at;
            continue;
        }
        // A tag: its name, then attributes up to the '>' (quotes respected).
        let mut j = i + 1;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b"/-:_!".contains(&b[j])) {
            j += 1;
        }
        let name = text[i + 1..j].trim_start_matches('/').to_ascii_lowercase();
        let closing = text[i + 1..j].starts_with('/');
        if j == i + 1 {
            put("", "<");
            i += 1;
            continue;
        }
        put("t", &text[i..j]);
        i = j;
        while i < b.len() && b[i] != b'>' {
            let c = b[i];
            if c == b'"' || c == b'\'' {
                let at = text[i + 1..].find(c as char).map(|x| i + 1 + x + 1).unwrap_or(b.len());
                put("v", &text[i..at]);
                i = at;
            } else if c.is_ascii_whitespace() || c == b'=' || c == b'/' {
                let mut k = i;
                while k < b.len() && (b[k].is_ascii_whitespace() || b[k] == b'=' || b[k] == b'/') {
                    k += 1;
                }
                put(if text[i..k].contains('/') { "t" } else { "" }, &text[i..k]);
                i = k;
            } else {
                let mut k = i;
                while k < b.len() && !b[k].is_ascii_whitespace() && !b"=>\"'".contains(&b[k]) && !(b[k] == b'/' && b.get(k + 1) == Some(&b'>')) {
                    k += 1;
                }
                let prev_eq = text[..i].trim_end().ends_with('=');
                put(if prev_eq { "v" } else { "a" }, &text[i..k.max(i + 1)]);
                i = k.max(i + 1);
            }
        }
        if i < b.len() {
            put("t", ">");
            i += 1;
        }
        if !closing && (name == "script" || name == "style") {
            raw = Some(if name == "script" { "script" } else { "style" });
        }
    }
    if lines.last().is_some_and(|l| l.is_empty()) && lines.len() > 1 {
        lines.pop();
    }
    let mut out = String::with_capacity(text.len() * 2);
    for l in lines {
        // The text in an element of its own: in the flex row, bare runs of spaces would be dropped.
        out.push_str("<div class=l><span>");
        out.push_str(&l);
        out.push_str("</span></div>");
    }
    out
}

#[cfg(test)]
mod source_tests {
    #[test]
    fn colours_html() {
        let h = super::source_html("<!doctype html>\n<a href=\"x\" id=y>t &amp;</a><!-- c --><script>if (a<b) x()</script>");
        assert!(h.starts_with("<div class=l><span><span class=d>&lt;!doctype html&gt;</span></span></div><div class=l><span><span class=t>&lt;a</span>"));
        assert!(h.contains("<span class=a>href</span>=<span class=v>\"x\"</span>"));
        assert!(h.contains("<span class=v>y</span>"));
        assert!(super::source_html("<a target=_blank>").contains("<span class=v>_blank</span>"), "{}", super::source_html("<a target=_blank>"));
        assert!(h.contains("t &amp;amp;"));
        assert!(h.contains("<span class=c>&lt;!-- c --&gt;</span>"));
        assert!(h.contains("if (a&lt;b) x()"));
    }
}
