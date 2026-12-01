//! Ad and tracker blocking. The filter lists uBlock Origin ships with (and EasyList / EasyPrivacy)
//! are downloaded, and the parts of them WebKit's content blocker can express are turned into its
//! rules. Written from uBlock Origin's documented filter syntax; no code of it is used here.
//!
//! What is turned into rules: network filters (`||host^`, plain patterns, `@@` exceptions, the
//! `$third-party`, resource-type and `$domain=` options) and element hiding (`##.selector`, also
//! per site). What is left out: anything WebKit's blocker cannot do (redirects, removing query
//! parameters, scriptlets, `:has-text()`-style selectors).

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub const LISTS: &[(&str, &str)] = &[
    ("uBlock filters", "https://ublockorigin.github.io/uAssets/filters/filters.txt"),
    ("uBlock privacy", "https://ublockorigin.github.io/uAssets/filters/privacy.txt"),
    ("uBlock badware", "https://ublockorigin.github.io/uAssets/filters/badware.txt"),
    ("uBlock unbreak", "https://ublockorigin.github.io/uAssets/filters/unbreak.txt"),
    ("EasyList", "https://ublockorigin.github.io/uAssets/thirdparties/easylist.txt"),
    ("EasyPrivacy", "https://ublockorigin.github.io/uAssets/thirdparties/easyprivacy.txt"),
];

/// WebKit takes 150,000 rules; this leaves room and keeps what is loaded small.
const MAX_RULES: usize = 125_000;

pub fn dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::Path::new(&home).join(".cache/hyprshell-browser-wpe/lists")
}

fn is_ascii(s: &str) -> bool {
    s.is_ascii() && !s.contains('\n')
}

/// An ABP/uBlock URL pattern as the regular expression WebKit wants (a small subset: no `|`).
fn to_regex(pat: &str) -> Option<String> {
    if !is_ascii(pat) {
        return None;
    }
    let mut p = pat;
    let mut out = String::new();
    if let Some(r) = p.strip_prefix("||") {
        out.push_str("^[^:/?#]+://([^/?#]*\\.)?");
        p = r;
    } else if let Some(r) = p.strip_prefix('|') {
        out.push('^');
        p = r;
    }
    let (p, end) = match p.strip_suffix('|') {
        Some(r) => (r, true),
        None => (p, false),
    };
    let chars: Vec<char> = p.chars().collect();
    let anchored_host = pat.starts_with("||");
    for (i, c) in chars.iter().enumerate() {
        match c {
            '*' => {
                // A run of * is one; none at the very start (a pattern is already looked for anywhere).
                if !out.ends_with(".*") && !(out.is_empty()) && i + 1 != chars.len() {
                    out.push_str(".*");
                }
            }
            '^' => {
                if i + 1 == chars.len() {
                    // The end of the URL cannot be matched together with a separator here; for a host
                    // the next character is "/" ":" "?" or "#" (a request URL always has a path).
                    out.push_str(if anchored_host && !out.contains("/") || anchored_host { "[/:?#]" } else { "[/:?#&=]" });
                } else {
                    out.push_str("[^a-zA-Z0-9_.%-]");
                }
            }
            '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '\\' | '$' | '|' => {
                out.push('\\');
                out.push(*c);
            }
            c if c.is_ascii_graphic() => out.push(*c),
            _ => return None,
        }
    }
    if end {
        out.push('$');
    }
    if out.is_empty() || out == "^" {
        return None;
    }
    Some(out)
}

fn map_type(name: &str) -> Option<Vec<&'static str>> {
    Some(match name {
        "script" => vec!["script"],
        "image" => vec!["image"],
        "stylesheet" | "css" => vec!["style-sheet"],
        "font" => vec!["font"],
        "media" => vec!["media"],
        "xmlhttprequest" | "xhr" => vec!["fetch"],
        "websocket" => vec!["websocket"],
        "ping" | "beacon" => vec!["ping"],
        "other" | "object" => vec!["other"],
        "subdocument" | "frame" => vec!["child-document"],
        "popup" => vec!["popup"],
        _ => return None,
    })
}

const DEFAULT_TYPES: &[&str] = &["image", "style-sheet", "script", "font", "raw", "svg-document", "media", "child-document"];
const ALL_NAMED: &[&str] = &["script", "image", "stylesheet", "font", "media", "xmlhttprequest", "websocket", "ping", "other", "subdocument"];

fn domain_list(v: &str) -> (Vec<String>, Vec<String>) {
    let mut yes = vec![];
    let mut no = vec![];
    for d in v.split(['|', ',']) {
        let d = d.trim();
        if d.is_empty() || d.contains('/') || d.ends_with(".*") || !is_ascii(d) {
            continue;
        }
        match d.strip_prefix('~') {
            Some(n) => no.push(format!("*{n}")),
            None => yes.push(format!("*{d}")),
        }
    }
    (yes, no)
}

const KNOWN_OPTIONS: &[&str] = &[
    "third-party", "3p", "first-party", "1p", "domain", "from", "to", "match-case", "important", "all", "document", "doc", "badfilter",
    "script", "image", "stylesheet", "css", "font", "media", "xmlhttprequest", "xhr", "websocket", "ping", "beacon", "other", "object",
    "subdocument", "frame", "popup", "redirect", "redirect-rule", "removeparam", "csp", "header", "replace", "denyallow", "ipaddress",
    "cname", "permissions", "uritransform", "method", "inline-script", "inline-font", "strict1p", "strict3p", "generichide", "ghide",
    "elemhide", "ehide", "specifichide", "shide", "popunder", "rewrite", "empty", "mp4", "queryprune", "urlskip", "genericblock", "object-subrequest",
];

/// Where the options start: the last `$` after which everything is a known option.
fn split_options(body: &str) -> (&str, &str) {
    let mut at = body.len();
    while let Some(i) = body[..at].rfind('$') {
        let opts = &body[i + 1..];
        if !opts.is_empty() && opts.split(',').all(|o| {
            let name = o.split('=').next().unwrap_or("").trim_start_matches('~');
            KNOWN_OPTIONS.contains(&name)
        }) {
            return (&body[..i], opts);
        }
        at = i;
    }
    (body, "")
}

/// A network filter line as a rule, if it can be one.
fn network_rule(line: &str, bad: &HashSet<String>) -> Option<Value> {
    let (exception, body) = match line.strip_prefix("@@") {
        Some(b) => (true, b),
        None => (false, line),
    };
    if body.starts_with('/') && body.ends_with('/') && body.len() > 2 {
        return None; // a regular expression
    }
    let (pattern, options) = split_options(body);
    let mut types: Vec<&'static str> = vec![];
    let mut not_types: Vec<&str> = vec![];
    let mut third: Option<bool> = None;
    let (mut if_d, mut unless_d) = (vec![], vec![]);
    let mut case = false;
    let mut doc_exception = false;
    let mut important = false;
    let mut had_domain = false;
    for opt in options.split(',').filter(|o| !o.is_empty()) {
        let (name, value) = opt.split_once('=').map(|(a, b)| (a, Some(b))).unwrap_or((opt, None));
        let (neg, name) = match name.strip_prefix('~') {
            Some(n) => (true, n),
            None => (false, name),
        };
        match name {
            "third-party" | "3p" => third = Some(!neg),
            "first-party" | "1p" => third = Some(neg),
            "domain" | "from" => {
                had_domain = true;
                let (y, n) = domain_list(value.unwrap_or(""));
                if_d.extend(y);
                unless_d.extend(n);
            }
            "match-case" => case = true,
            "important" => important = true,
            "all" => {}
            // A redirect to a harmless stand-in is, for a blocker without stand-ins, a block.
            "redirect" => {}
            "document" | "doc" if exception => doc_exception = true,
            "badfilter" => return None,
            t => match map_type(t) {
                Some(v) if !neg => types.extend(v),
                Some(_) => not_types.push(t),
                // popunder, redirect, removeparam, csp, header, replace, denyallow, ...: not expressible.
                None => return None,
            },
        }
    }
    if bad.contains(line) {
        return None;
    }
    // "Only on these sites", where none of the sites can be named here (wildcards, regular
    // expressions): the rule would apply everywhere, which it must not.
    if had_domain && if_d.is_empty() && unless_d.is_empty() {
        return None;
    }
    let mut trigger = serde_json::Map::new();
    if doc_exception {
        // @@||site^$document: nothing is blocked on that site.
        let regex = to_regex(pattern).unwrap_or_else(|| ".*".into());
        trigger.insert("url-filter".into(), json!(regex));
        let (y, _) = domain_list(&pattern.trim_start_matches("||").trim_end_matches('^').to_string());
        if !y.is_empty() {
            trigger.insert("url-filter".into(), json!(".*"));
            trigger.insert("if-domain".into(), json!(y));
        }
        return Some(json!({ "trigger": trigger, "action": { "type": "ignore-previous-rules" } }));
    }
    let regex = to_regex(pattern)?;
    trigger.insert("url-filter".into(), json!(regex));
    if case {
        trigger.insert("url-filter-is-case-sensitive".into(), json!(true));
    }
    if types.is_empty() && !not_types.is_empty() {
        let skip: HashSet<&str> = not_types.iter().copied().collect();
        for n in ALL_NAMED {
            if !skip.contains(n) {
                if let Some(v) = map_type(n) {
                    types.extend(v);
                }
            }
        }
    }
    if !types.is_empty() {
        types.sort();
        types.dedup();
        trigger.insert("resource-type".into(), json!(types));
    } else {
        trigger.insert("resource-type".into(), json!(DEFAULT_TYPES));
    }
    match third {
        Some(true) => {
            trigger.insert("load-type".into(), json!(["third-party"]));
        }
        Some(false) => {
            trigger.insert("load-type".into(), json!(["first-party"]));
        }
        None => {}
    }
    if !if_d.is_empty() {
        trigger.insert("if-domain".into(), json!(if_d));
    } else if !unless_d.is_empty() {
        trigger.insert("unless-domain".into(), json!(unless_d));
    }
    let mut r = json!({ "trigger": trigger, "action": { "type": if exception { "ignore-previous-rules" } else { "block" } } });
    if important && !exception {
        r["important"] = json!(true);
    }
    Some(r)
}

/// Selectors WebKit's own CSS can take; the procedural ones (uBlock's extras) are left out.
fn plain_selector(s: &str) -> bool {
    const NO: &[&str] = &[":has-text(", ":xpath(", ":matches-css", ":matches-media", ":matches-path", ":min-text-length", ":upward(", ":remove(", ":style(", ":others(", ":watch-attr", ":-abp-", ":contains(", ":nth-ancestor", ":matches-attr", ":not(:has-text", "+js(", ":is(:has-text", ":shadow(", ":spath("];
    is_ascii(s) && !s.is_empty() && !s.starts_with('^') && !NO.iter().any(|n| s.contains(n)) && !s.contains('{')
}

/// All the lists' text into one rule list (JSON) and how many rules it has.
pub fn convert(texts: &[String]) -> (String, usize) {
    let mut bad: HashSet<String> = HashSet::new();
    for t in texts {
        for l in t.lines() {
            if let Some(b) = l.trim().strip_suffix("badfilter") {
                if let Some(b) = b.strip_suffix('$').or(b.strip_suffix(",")) {
                    bad.insert(b.to_string());
                }
            }
        }
    }
    let mut blocks: Vec<Value> = vec![];
    let mut important: Vec<Value> = vec![];
    let mut exceptions: Vec<Value> = vec![];
    let mut generic: Vec<String> = vec![];
    let mut by_site: HashMap<String, (Vec<String>, Vec<String>, Vec<String>)> = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    for t in texts {
        for raw in t.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('!') || line.starts_with('[') || !seen.insert(line.to_string()) {
                continue;
            }
            if let Some(i) = line.find("##") {
                // Element hiding. (#@# exceptions, #?# and #$# are not handled.)
                let (domains, sel) = (&line[..i], &line[i + 2..]);
                if !plain_selector(sel) || domains.contains("#@#") {
                    continue;
                }
                if domains.is_empty() {
                    generic.push(sel.to_string());
                } else {
                    let (y, n) = domain_list(domains);
                    if y.is_empty() && n.is_empty() {
                        continue;
                    }
                    let key = format!("{y:?}|{n:?}");
                    let e = by_site.entry(key).or_insert_with(|| (y.clone(), n.clone(), vec![]));
                    e.2.push(sel.to_string());
                }
                continue;
            }
            if line.contains("#@#") || line.contains("#?#") || line.contains("#$#") || line.contains("#%#") || line.contains("##+js") {
                continue;
            }
            if let Some(r) = network_rule(line, &bad) {
                if r["action"]["type"] == "ignore-previous-rules" {
                    exceptions.push(r);
                } else if r.get("important").is_some() {
                    let mut r = r;
                    r.as_object_mut().map(|o| o.remove("important"));
                    important.push(r);
                } else {
                    blocks.push(r);
                }
            }
        }
    }
    // Element hiding, many selectors to a rule.
    let mut hides: Vec<Value> = vec![];
    for chunk in generic.chunks(120) {
        hides.push(json!({ "trigger": { "url-filter": ".*" }, "action": { "type": "css-display-none", "selector": chunk.join(", ") } }));
    }
    for (y, n, sels) in by_site.values() {
        for chunk in sels.chunks(60) {
            let mut trig = serde_json::Map::new();
            trig.insert("url-filter".into(), json!(".*"));
            if !y.is_empty() {
                trig.insert("if-domain".into(), json!(y));
            } else {
                trig.insert("unless-domain".into(), json!(n));
            }
            hides.push(json!({ "trigger": trig, "action": { "type": "css-display-none", "selector": chunk.join(", ") } }));
        }
    }
    // Exceptions come last: they cancel what is before them.
    let room = MAX_RULES.saturating_sub(exceptions.len() + hides.len() + important.len());
    blocks.truncate(room);
    let mut all = blocks;
    all.extend(hides);
    all.extend(exceptions);
    // "Important" blocks win over exceptions: they come after them.
    all.extend(important);
    let n = all.len();
    (Value::Array(all).to_string(), n)
}

/// Fetch the lists that are missing or old, into the cache; returns each list's text, and whether any changed.
pub fn fetch_lists(max_age: Duration) -> (Vec<String>, bool) {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let mut texts = vec![];
    let mut changed = false;
    for (i, (name, url)) in LISTS.iter().enumerate() {
        let path = d.join(format!("{i}.txt"));
        let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age < max_age);
        if !fresh {
            match ureq::get(url).timeout(Duration::from_secs(40)).call().and_then(|r| r.into_string().map_err(|e| e.into())) {
                Ok(body) if body.len() > 1000 => {
                    let _ = std::fs::write(&path, &body);
                    changed = true;
                }
                _ => eprintln!("blocker: could not fetch {name}"),
            }
        }
        if let Ok(t) = std::fs::read_to_string(&path) {
            texts.push(t);
        }
    }
    (texts, changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(line: &str) -> Value {
        network_rule(line, &HashSet::new()).expect(line)
    }

    /// Needs the network: `cargo test --release real_lists -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_lists() {
        let (texts, _) = fetch_lists(Duration::from_secs(86400 * 30));
        let t0 = std::time::Instant::now();
        let (json, n) = convert(&texts);
        eprintln!("{} lists, {} rules, {} KB of JSON, converted in {:?}", texts.len(), n, json.len() / 1024, t0.elapsed());
        std::fs::write("/tmp/blocklist-test.json", json).unwrap();
        assert!(n > 20_000);
    }

    #[test]
    fn host_filters() {
        let r = rule("||ads.example.com^");
        assert_eq!(r["trigger"]["url-filter"], "^[^:/?#]+://([^/?#]*\\.)?ads\\.example\\.com[/:?#]");
        assert_eq!(r["action"]["type"], "block");
    }

    #[test]
    fn options() {
        let r = rule("||track.net^$third-party,script,domain=a.com|~b.com");
        assert_eq!(r["trigger"]["load-type"][0], "third-party");
        assert_eq!(r["trigger"]["resource-type"][0], "script");
        assert_eq!(r["trigger"]["if-domain"][0], "*a.com");
        let r = rule("/banner/*/img^$image,~third-party");
        assert_eq!(r["trigger"]["load-type"][0], "first-party");
        assert!(r["trigger"]["url-filter"].as_str().unwrap().contains("banner"));
    }

    #[test]
    fn exceptions_and_unsupported() {
        assert_eq!(rule("@@||good.com^$script")["action"]["type"], "ignore-previous-rules");
        // A redirect to a stand-in is a block here; one that only applies if another rule blocked is left out.
        assert_eq!(rule("||x.com^$redirect=noopjs")["action"]["type"], "block");
        assert!(network_rule("||x.com^$script,redirect-rule=noopjs", &HashSet::new()).is_none());
        // Sites that cannot be named: no rule, not a rule for every site.
        assert!(network_rule("@@||x.com^$script,domain=shop.*", &HashSet::new()).is_none());
        assert!(network_rule("||x.com^$removeparam=utm", &HashSet::new()).is_none());
        assert!(network_rule("/ads[0-9]+/", &HashSet::new()).is_none());
    }

    #[test]
    fn cosmetic_and_whole_list() {
        let text = "! comment\n##.ad-banner\nexample.com##.sidebar-ad\nexample.org##.x:has-text(sponsored)\n||doubleclick.net^\n@@||doubleclick.net^$domain=ok.com\n".to_string();
        let (json, n) = convert(&[text]);
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(n, 4); // block, generic hide, site hide, exception
        let kinds: Vec<&str> = v.as_array().unwrap().iter().map(|r| r["action"]["type"].as_str().unwrap()).collect();
        assert_eq!(kinds.last(), Some(&"ignore-previous-rules"));
        assert!(kinds.contains(&"css-display-none"));
    }
}

#[cfg(test)]
mod sizes {
    use super::*;
    #[test]
    #[ignore]
    fn per_list() {
        let (texts, _) = fetch_lists(Duration::from_secs(86400 * 30));
        for (i, t) in texts.iter().enumerate() {
            let (_, n) = convert(&[t.clone()]);
            eprintln!("{:<16} {} rules (capped at {MAX_RULES})", LISTS[i].0, n);
        }
    }
}
