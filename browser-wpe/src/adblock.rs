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
    // uBlock's quick fixes: where its newest YouTube and anti-adblock defences go first.
    ("uBlock quick fixes", "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt"),
];

/// Lists that are off until chosen (in Settings, Content blocking): name, address, what it is for.
pub const EXTRA: &[(&str, &str, &str)] = &[
    ("uBlock cookie notices", "https://ublockorigin.github.io/uAssets/filters/annoyances-cookies.txt", "Cookie banners"),
    ("uBlock annoyances", "https://ublockorigin.github.io/uAssets/filters/annoyances-others.txt", "Newsletter pop-ups, sticky boxes, \"open in the app\""),
    ("EasyList cookie notices", "https://ublockorigin.github.io/uAssets/thirdparties/easylist-cookies.txt", "Cookie banners"),
    ("EasyList annoyances", "https://ublockorigin.github.io/uAssets/thirdparties/easylist-annoyances.txt", "Pop-ups and overlays"),
    ("EasyList social widgets", "https://ublockorigin.github.io/uAssets/thirdparties/easylist-social.txt", "Like and share buttons, which track you"),
    ("Peter Lowe's list", "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=0&mimetype=plaintext", "Ad and tracking servers"),
    ("Block outsider intrusion into LAN", "https://ublockorigin.github.io/uAssets/filters/lan-block.txt", "Sites reaching into your home network"),
    ("AdGuard Base", "https://filters.adtidy.org/extension/ublock/filters/2_without_easylist.txt", "More ads, large"),
    ("AdGuard Annoyances", "https://filters.adtidy.org/extension/ublock/filters/14.txt", "Pop-ups, widgets and notices, large"),
];

/// Your own rules ("My filters"), one a line, in the lists' own syntax.
pub fn my_filters_path() -> PathBuf {
    let home = crate::home_var().unwrap_or_default();
    let base = std::env::var("XDG_CONFIG_HOME").ok().filter(|_| !cfg!(test)).map(PathBuf::from).ok_or(()).unwrap_or_else(|_| std::path::Path::new(&home).join(".config"));
    base.join("hyprshell-browser-wpe/my-filters.txt")
}

pub fn my_filters() -> Vec<String> {
    std::fs::read_to_string(my_filters_path()).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

pub fn set_my_filters(rules: &[String]) {
    let p = my_filters_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, rules.join("\n") + "\n");
}

/// A list chosen: the file it is kept in, where it comes from, and whether it may use uBlock's
/// "trusted" scriptlets.
pub struct Chosen {
    pub file: String,
    pub name: String,
    pub url: String,
    pub trusted: bool,
}

/// The lists in use: the built-in ones not turned off, the optional ones turned on, your own addresses.
pub fn chosen(off: &[String], on: &[String], custom: &[String]) -> Vec<Chosen> {
    let mut v = vec![];
    for (i, (name, url)) in LISTS.iter().enumerate() {
        if !off.iter().any(|o| o == name) {
            v.push(Chosen { file: format!("{i}.txt"), name: name.to_string(), url: url.to_string(), trusted: trusted_list(i) });
        }
    }
    for (i, (name, url, _)) in EXTRA.iter().enumerate() {
        if on.iter().any(|o| o == name) {
            v.push(Chosen { file: format!("x{i}.txt"), name: name.to_string(), url: url.to_string(), trusted: false });
        }
    }
    for url in custom {
        let mut h: u64 = 1469598103934665603;
        for b in url.bytes() {
            h = (h ^ b as u64).wrapping_mul(1099511628211);
        }
        v.push(Chosen { file: format!("c{h:016x}.txt"), name: url.clone(), url: url.clone(), trusted: false });
    }
    v
}

/// The rules for the switches each site can have (pop-ups, media, fonts): a list of their own, small,
/// so a switch takes effect at once. Empty: none.
pub fn site_rules(popups: &[String], media: &[String], fonts: &[String]) -> String {
    let mut all: Vec<Value> = vec![];
    let dom = |v: &[String]| -> Vec<String> { v.iter().map(|h| format!("*{h}")).collect() };
    if !popups.is_empty() {
        all.push(json!({ "trigger": { "url-filter": ".*", "resource-type": ["popup"], "if-domain": dom(popups) }, "action": { "type": "block" } }));
    }
    if !media.is_empty() {
        all.push(json!({ "trigger": { "url-filter": ".*", "resource-type": ["media"], "if-domain": dom(media) }, "action": { "type": "block" } }));
    }
    if !fonts.is_empty() {
        all.push(json!({ "trigger": { "url-filter": "^https?://", "resource-type": ["font"], "if-domain": dom(fonts) }, "action": { "type": "block" } }));
    }
    if all.is_empty() {
        return String::new();
    }
    Value::Array(all).to_string()
}

/// What the compiled rules were made from: when it changes, they are made again.
pub fn rules_key(off: &[String], cosmetic_off: &[String], lists: &[Chosen], mine: &[String]) -> String {
    let mut h: u64 = 1469598103934665603;
    for l in mine {
        for b in l.bytes().chain(std::iter::once(b'\n')) {
            h = (h ^ b as u64).wrapping_mul(1099511628211);
        }
    }
    let names: Vec<&str> = lists.iter().map(|c| c.file.as_str()).collect();
    // ("g3": generic hiding by class and id left to the pages, and the rest looked for by them.)
    format!("g3|{}|{}|{}|{h:x}", off_key(off), off_key(cosmetic_off), names.join(","))
}

/// The servers the lists block outright (`||host^`, less those let through), for the shield's count.
static BLOCK_HOSTS: std::sync::RwLock<Option<HashSet<String>>> = std::sync::RwLock::new(None);

pub fn set_block_hosts(texts: &[String]) {
    let mut yes: HashSet<String> = HashSet::new();
    let mut no: HashSet<String> = HashSet::new();
    for t in texts {
        for l in t.lines() {
            let l = l.trim();
            let (except, rest) = match l.strip_prefix("@@") { Some(r) => (true, r), None => (false, l) };
            let Some(r) = rest.strip_prefix("||") else { continue };
            // The host alone, or with options that leave it a block of the whole server.
            let (body, opts) = r.split_once('$').unwrap_or((r, ""));
            let Some(host) = body.strip_suffix('^') else { continue };
            if host.is_empty() || host.contains(['/', '*', '|']) || opts.split(',').any(|o| !matches!(o.trim(), "" | "third-party" | "3p" | "important" | "all")) {
                continue;
            }
            if except { no.insert(host.to_ascii_lowercase()); } else { yes.insert(host.to_ascii_lowercase()); }
        }
    }
    yes.retain(|h| !no.contains(h));
    if let Ok(mut g) = BLOCK_HOSTS.write() {
        *g = Some(yes);
    }
}

/// Whether a request to this address goes to a server the lists block (or one under it).
pub fn host_blocked(url: &str) -> bool {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|x| x.1).unwrap_or(host);
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    let Ok(g) = BLOCK_HOSTS.read() else { return false };
    let Some(set) = g.as_ref() else { return false };
    let mut h = host.as_str();
    loop {
        if set.contains(h) {
            return true;
        }
        match h.split_once('.') {
            Some((_, up)) if up.contains('.') => h = up,
            _ => return false,
        }
    }
}

/// WebKit takes 150,000 rules; this leaves room and keeps what is loaded small.
const MAX_RULES: usize = 125_000;

pub fn dir() -> PathBuf {
    let home = crate::home_var().unwrap_or_default();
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

/// What a generic hiding selector needs on the page to match: the class or id it starts with
/// (".ad-banner > div" needs class ad-banner), or None (it could match anything: kept in WebKit's rules).
pub fn generic_key(sel: &str) -> Option<String> {
    let s = sel.trim();
    let (kind, rest) = match s.as_bytes().first()? {
        b'.' => ('.', &s[1..]),
        b'#' => ('#', &s[1..]),
        _ => return None,
    };
    let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    // A selector list (a, b) would need each part: kept whole in WebKit's rules then.
    if name.is_empty() || s.contains(',') {
        return None;
    }
    Some(format!("{kind}{name}"))
}

/// The hiding selectors that could match on any page but need no class or id to (`a[href^=…]`,
/// `div[id^=…]`, and those for every site but a few), with the sites they are not for. They are not
/// WebKit's: as style rules they are checked against every element of every page at each style change
/// (and one that reads an attribute makes every change of it a style change). The page looks for
/// them now and then instead, and only those it finds become style rules (cosmetic.js).
pub fn generic_lazy(texts: &[String]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    for t in texts {
        for line in t.lines() {
            let line = line.trim();
            if line.starts_with('!') || line.contains("#@#") {
                continue;
            }
            let Some(i) = line.find("##") else { continue };
            let (domains, sel) = (&line[..i], &line[i + 2..]);
            if !plain_selector(sel) || !seen.insert(line.to_string()) {
                continue;
            }
            if domains.is_empty() {
                if generic_key(sel).is_none() {
                    out.push((sel.to_string(), vec![]));
                }
            } else if lazy_domains(domains) {
                let not: Vec<String> = domains.split(',').map(|d| d.trim().trim_start_matches('~').to_string()).filter(|d| !d.is_empty()).collect();
                out.push((sel.to_string(), not));
            }
        }
    }
    out
}

/// "~a.com,~b.com": for every site but those.
fn lazy_domains(domains: &str) -> bool {
    domains.split(',').all(|d| d.trim().starts_with('~'))
}

/// The generic hiding selectors that start with a class or id, by it ("." or "#" and the name).
pub fn generic_keyed(texts: &[String]) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for t in texts {
        for line in t.lines() {
            let line = line.trim();
            let Some(sel) = line.strip_prefix("##") else { continue };
            if !plain_selector(sel) || !seen.insert(sel) {
                continue;
            }
            if let Some(k) = generic_key(sel) {
                map.entry(k).or_default().push(sel.to_string());
            }
        }
    }
    map
}

#[cfg(test)]
/// All the lists' text into one rule list (JSON) and how many rules it has.
pub fn convert(texts: &[String]) -> (String, usize) {
    convert_with(texts, &[])
}

#[cfg(test)]
/// The rules, with blocking left off on the sites in `off` (and their subdomains): one rule at the very
/// end tells WebKit to forget every rule before it on those sites' pages.
pub fn convert_with(texts: &[String], off: &[String]) -> (String, usize) {
    convert_full(texts, off, &[])
}

/// The same, with element hiding left off on the sites in `cosmetic_off`: the hiding rules come first,
/// then one rule that forgets them on those sites, then the blocking ones.
pub fn convert_full(texts: &[String], off: &[String], cosmetic_off: &[String]) -> (String, usize) {
    let (blocks, hides, exceptions, important) = convert_lists(texts);
    let room = MAX_RULES.saturating_sub(exceptions.len() + hides.len() + important.len() + 2);
    let mut all = hides;
    if !cosmetic_off.is_empty() {
        let domains: Vec<String> = cosmetic_off.iter().map(|h| format!("*{h}")).collect();
        all.push(json!({ "trigger": { "url-filter": ".*", "if-domain": domains }, "action": { "type": "ignore-previous-rules" } }));
    }
    all.extend(blocks.into_iter().take(room));
    // Exceptions come after: they cancel what is before them.
    all.extend(exceptions);
    // "Important" blocks win over exceptions: they come after them.
    all.extend(important);
    if !off.is_empty() {
        let domains: Vec<String> = off.iter().map(|h| format!("*{h}")).collect();
        all.push(json!({ "trigger": { "url-filter": ".*", "if-domain": domains }, "action": { "type": "ignore-previous-rules" } }));
    }
    let n = all.len();
    (Value::Array(all).to_string(), n)
}

/// Sites blocking is off on, as kept with the compiled rules: when it changes, they are made again.
pub fn off_key(off: &[String]) -> String {
    let mut v = off.to_vec();
    v.sort();
    v.join(",")
}

type Parts = (Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>);

/// The lists' rules: blocks, element hiding, exceptions, and "important" blocks.
fn convert_lists(texts: &[String]) -> Parts {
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
                } else if lazy_domains(domains) {
                    // Looked for by the page (generic_lazy).
                    continue;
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
    // Generic hiding is not WebKit's: the page asks for the rules its classes and ids call for
    // (generic_keyed), and looks for the rest itself (generic_lazy).
    generic.clear();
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
    (blocks, hides, exceptions, important)
}

#[cfg(test)]
/// Fetch the lists that are missing or old, into the cache; returns each list's text, and whether any changed.
pub fn fetch_lists(max_age: Duration) -> (Vec<String>, bool) {
    let all = chosen(&[], &[], &[]);
    let (t, c) = fetch_chosen(max_age, &all);
    (t.into_iter().map(|x| x.1).collect(), c)
}

/// How old a list may get before it is fetched again (`most`: when none is nearer). uBlock's quick
/// fixes are where sites that find the blocker (YouTube above all) are answered, often within hours.
fn refresh_after(c: &Chosen, most: Duration) -> Duration {
    // Refreshing off: nothing is fetched that is there.
    if most > Duration::from_secs(365 * 86400) {
        return most;
    }
    let hours = if c.name == "uBlock quick fixes" { 8 } else if c.name.starts_with("uBlock ") { 24 } else { 120 };
    most.min(Duration::from_secs(hours * 3600))
}

fn old(c: &Chosen, most: Duration) -> bool {
    let age = std::fs::metadata(dir().join(&c.file)).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
    !age.is_some_and(|a| a < refresh_after(c, most))
}

/// Whether any of the lists is due.
pub fn due(lists: &[Chosen]) -> bool {
    lists.iter().any(|c| old(c, Duration::from_secs(5 * 86400)))
}

/// The chosen lists that are missing or old, fetched into the cache; each list's text (with whether it
/// is trusted), and whether any changed.
pub fn fetch_chosen(max_age: Duration, lists: &[Chosen]) -> (Vec<(bool, String)>, bool) {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let mut texts = vec![];
    let mut changed = false;
    for c in lists {
        let path = d.join(&c.file);
        if old(c, max_age) {
            match ureq::get(&c.url).timeout(Duration::from_secs(40)).call().and_then(|r| r.into_string().map_err(|e| e.into())) {
                Ok(body) if body.len() > 200 => {
                    let _ = std::fs::write(&path, &body);
                    changed = true;
                }
                _ => eprintln!("blocker: could not fetch {}", c.name),
            }
        }
        if let Ok(t) = std::fs::read_to_string(&path) {
            texts.push((c.trusted, t));
        }
    }
    (texts, changed)
}

// ── scriptlets (`##+js(...)`) ───────────────────────────────────────────

/// The lists that may use the "trusted" scriptlets (which rewrite what a site's server sends): uBlock
/// Origin's own (the first four and its quick fixes), as uBlock itself allows only them.
fn trusted_list(i: usize) -> bool {
    i < 4 || LISTS.get(i).is_some_and(|l| l.0 == "uBlock quick fixes")
}

/// The lists' short names for scriptlets, and the name each section of scriptlets.js has.
fn canonical(name: &str) -> &str {
    match name {
        "set" | "set-constant" => "set-constant",
        "aopr" | "abort-on-property-read" => "abort-on-property-read",
        "aopw" | "abort-on-property-write" => "abort-on-property-write",
        "acs" | "abort-current-script" | "abort-current-inline-script" | "acis" => "abort-current-script",
        "aost" | "abort-on-stack-trace" => "abort-on-stack-trace",
        "aeld" | "addEventListener-defuser" | "ael" => "addEventListener-defuser",
        "nostif" | "no-setTimeout-if" | "setTimeout-defuser" => "no-setTimeout-if",
        "nosiif" | "no-setInterval-if" | "setInterval-defuser" => "no-setInterval-if",
        "nano-stb" | "nano-setTimeout-booster" => "nano-setTimeout-booster",
        "nano-sib" | "nano-setInterval-booster" => "nano-setInterval-booster",
        "nowoif" | "no-window-open-if" | "window.open-defuser" => "no-window-open-if",
        "ra" | "remove-attr" => "remove-attr",
        "rmnt" | "remove-node-text" => "remove-node-text",
        "rpnt" | "replace-node-text" | "trusted-rpnt" | "trusted-replace-node-text" => "replace-node-text",
        "no-xhr-if" | "prevent-xhr" => "no-xhr-if",
        "no-fetch-if" | "prevent-fetch" | "trusted-prevent-fetch" => "no-fetch-if",
        "cookie-remover" | "remove-cookie" => "remove-cookie",
        "trusted-rpfr" | "trusted-replace-fetch-response" => "trusted-replace-fetch-response",
        "trusted-replace-xhr-response" => "trusted-replace-xhr-response",
        "json-prune-xhr" => "json-prune-xhr-response",
        other => other,
    }
}

/// The rule's arguments: split at commas not escaped with "\", trimmed, quotes taken off.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&',') {
            cur.push(',');
            chars.next();
        } else if c == ',' {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out.into_iter()
        .map(|a| {
            let a = a.trim().to_string();
            let q = a.len() >= 2 && ((a.starts_with('\'') && a.ends_with('\'')) || (a.starts_with('"') && a.ends_with('"')));
            if q { a[1..a.len() - 1].to_string() } else { a }
        })
        .collect()
}

/// scriptlets.js, cut at its `//@name` lines.
fn library() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut name = String::new();
    let mut body = String::new();
    for line in include_str!("scriptlets.js").lines() {
        if let Some(n) = line.strip_prefix("//@") {
            if !name.is_empty() {
                map.insert(std::mem::take(&mut name), std::mem::take(&mut body));
            }
            name = n.trim().to_string();
            body.clear();
        } else if !name.is_empty() {
            body.push_str(line);
            body.push('\n');
        }
    }
    if !name.is_empty() {
        map.insert(name, body);
    }
    map
}

/// One scriptlet rule: where (hosts; names of the "example.*" kind; hosts left out), what, and with what.
#[derive(Clone, Debug, PartialEq)]
pub struct Scriptlet {
    pub hosts: Vec<String>,
    pub entities: Vec<String>,
    pub not: Vec<String>,
    pub name: String,
    pub args: Vec<String>,
}

#[cfg(test)]
/// The `##+js(...)` rules of the lists (in LISTS order) that scriptlets.js can run, with the lists'
/// exceptions (`#@#+js(...)`) taken out. Rules for every site are left out: too broad to run blind.
pub fn scriptlet_rules(texts: &[String]) -> Vec<Scriptlet> {
    let t: Vec<(bool, String)> = texts.iter().enumerate().map(|(i, t)| (trusted_list(i), t.clone())).collect();
    scriptlet_rules_t(&t)
}

/// The same, each list saying whether it may use the trusted scriptlets.
pub fn scriptlet_rules_t(texts: &[(bool, String)]) -> Vec<Scriptlet> {
    let lib = library();
    let mut rules = vec![];
    let mut off: HashSet<(String, String)> = HashSet::new();
    let mut all_off: HashSet<String> = HashSet::new();
    for (trusted, t) in texts.iter() {
        for line in t.lines() {
            let line = line.trim();
            let (exception, sep) = if line.contains("#@#+js(") { (true, "#@#+js(") } else if line.contains("##+js(") { (false, "##+js(") } else { continue };
            let Some((domains, rest)) = line.split_once(sep) else { continue };
            let Some(inner) = rest.strip_suffix(')') else { continue };
            let args = split_args(inner);
            let name = canonical(args.first().map(String::as_str).unwrap_or("")).to_string();
            if exception {
                for d in domains.split(',').map(str::trim).filter(|d| !d.is_empty()) {
                    if inner.trim().is_empty() {
                        all_off.insert(d.to_string());
                    } else {
                        off.insert((d.to_string(), format!("{name}|{}", args[1..].join("|"))));
                    }
                }
                continue;
            }
            if name.is_empty() || !lib.contains_key(&name) || (name.starts_with("trusted-") && !*trusted) || domains.trim().is_empty() {
                continue;
            }
            let (mut hosts, mut entities, mut not) = (vec![], vec![], vec![]);
            for d in domains.split(',').map(str::trim).filter(|d| !d.is_empty()) {
                if let Some(n) = d.strip_prefix('~') {
                    not.push(n.to_string());
                } else if let Some(e) = d.strip_suffix(".*") {
                    entities.push(e.to_string());
                } else {
                    hosts.push(d.to_string());
                }
            }
            if hosts.is_empty() && entities.is_empty() {
                continue;
            }
            rules.push(Scriptlet { hosts, entities, not, name, args: args[1..].to_vec() });
        }
    }
    for r in &mut rules {
        let key = format!("{}|{}", r.name, r.args.join("|"));
        r.hosts.retain(|h| !all_off.contains(h) && !off.contains(&(h.clone(), key.clone())));
    }
    rules.retain(|r| !r.hosts.is_empty() || !r.entities.is_empty());
    rules
}

#[cfg(test)]
/// The scripts to run, in order: for each site, a few lines that leave its rules for the runner (WebKit
/// matches it by the patterns); then the runner, on every page, which holds the scriptlets once and
/// runs what was left for it (and the "example.*" rules, checking the site itself). What is left is
/// taken away before the page's own scripts run, so a page never sees it.
pub fn scriptlet_scripts(rules: &[Scriptlet]) -> Vec<(Vec<String>, String)> {
    scriptlet_scripts_off(rules, &[])
}

/// The same, run nowhere on the sites in `off`.
pub fn scriptlet_scripts_off(rules: &[Scriptlet], off: &[String]) -> Vec<(Vec<String>, String)> {
    let lib = library();
    let mut by_host: std::collections::BTreeMap<String, Vec<&Scriptlet>> = Default::default();
    let mut by_entity: Vec<&Scriptlet> = vec![];
    for r in rules {
        for h in &r.hosts {
            by_host.entry(h.clone()).or_default().push(r);
        }
        if !r.entities.is_empty() {
            by_entity.push(r);
        }
    }
    let row = |r: &Scriptlet, ents: bool| json!([r.name, r.args, r.not, if ents { json!(r.entities) } else { json!([]) }]);
    let mut out = vec![];
    for (host, list) in &by_host {
        let rows: Vec<Value> = list.iter().map(|r| row(r, false)).collect();
        out.push((
            vec![format!("*://{host}/*"), format!("*://*.{host}/*")],
            format!("(window[{KEY:?}] = window[{KEY:?}] || []).push(...{});", Value::Array(rows)),
        ));
    }
    let mut runner = String::from("(() => {\nconst q = window[");
    runner.push_str(&format!("{KEY:?}] || [];\ntry {{ delete window[{KEY:?}]; }} catch (e) {{}}\n"));
    let ent_rows: Vec<Value> = by_entity.iter().map(|r| row(r, true)).collect();
    runner.push_str(&format!("q.push(...{});\n", Value::Array(ent_rows)));
    // HS_SCRIPTLET_DEBUG when the scripts are made: they say in the console what they run and change.
    let debug = std::env::var("HS_SCRIPTLET_DEBUG").is_ok();
    runner.push_str(&format!("const DEBUG = {debug};\nif (DEBUG) console.log('[hs-scriptlet] ' + location.hostname + ': ' + q.length + ' rules');\n"));
    // In debug, on YouTube's own page: whether its player is showing an ad, every few seconds.
    runner.push_str("if (DEBUG && location.hostname === 'www.youtube.com' && window.top === window) setInterval(() => { const p = document.querySelector('#movie_player'); console.log('[hs-scriptlet] yt player=' + !!p + ' ad-showing=' + !!document.querySelector('.ad-showing') + ' ad-interrupting=' + !!document.querySelector('.ad-interrupting') + ' t=' + (document.querySelector('video') ? Math.round(document.querySelector('video').currentTime) : -1)); }, 4000);\n");
    runner.push_str(&format!("const OFF = {};\nif (OFF.some((d) => location.hostname === d || location.hostname.endsWith('.' + d))) return;\n", json!(off)));
    runner.push_str("if (!q.length) return;\ntry {\n");
    runner.push_str(lib.get("helpers").map(String::as_str).unwrap_or(""));
    runner.push_str("const S = {};\n");
    let mut names: Vec<&String> = lib.keys().filter(|k| k.as_str() != "helpers").collect();
    names.sort();
    for n in names {
        runner.push_str(&format!("S[{}] = {};\n", json!(n), lib[n].trim_end().trim_end_matches(';')));
    }
    runner.push_str(
        "const host = location.hostname;\n\
         const under = (d) => host === d || host.endsWith('.' + d);\n\
         const entity = (e) => new RegExp('(^|\\\\.)' + e.replace(/[.*+?^${}()|[\\]\\\\]/g, '\\\\$&') + '\\\\.[^.]+(\\\\.[^.]+)?$').test(host);\n\
         for (const [n, a, not, ents] of q) {\n\
           if (!S[n] || not.some(under)) continue;\n\
           if (ents.length && !ents.some(entity)) continue;\n\
           try { S[n](...a); if (DEBUG) console.log('[hs-scriptlet] ' + n + ' ' + JSON.stringify(a).slice(0, 120)); } catch (e) { if (DEBUG) console.log('[hs-scriptlet] failed ' + n + ': ' + e); }\n\
         }\n} catch (e) { if (DEBUG) console.log('[hs-scriptlet] runner failed: ' + e); }\n})();\n",
    );
    out.push((vec!["*://*/*".to_string()], runner));
    out
}

/// Where a site's scripts leave its rules for the runner (gone before the page's own scripts run).
const KEY: &str = "__hs_scriptlets_7f3a";

/// The scripts as kept between runs, next to the compiled rules, with a fingerprint of the scriptlets
/// they were made from: a browser with new scriptlets makes them again (not only when the lists change).
pub fn save_scripts(scripts: &[(Vec<String>, String)]) {
    let v: Vec<Value> = scripts.iter().map(|(a, js)| json!({ "allow": a, "js": js })).collect();
    let _ = std::fs::write(dir().join("scriptlets.json"), json!({ "made_from": made_from(), "scripts": v }).to_string());
}

fn made_from() -> String {
    let mut h: u64 = 1469598103934665603;
    for b in include_str!("scriptlets.js").bytes().chain(env!("CARGO_PKG_VERSION").bytes()) {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    // The generator's own shape counts too.
    format!("{h:016x}-2")
}

pub fn load_scripts() -> Option<Vec<(Vec<String>, String)>> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(dir().join("scriptlets.json")).ok()?).ok()?;
    if v["made_from"].as_str() != Some(made_from().as_str()) {
        return None;
    }
    Some(
        v["scripts"]
            .as_array()?
            .iter()
            .filter_map(|x| Some((x["allow"].as_array()?.iter().filter_map(|a| a.as_str().map(str::to_string)).collect(), x["js"].as_str()?.to_string())))
            .collect(),
    )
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
        let text = "! comment\n##.ad-banner\n##div[data-ad]\n~skip.com##.everywhere-ad\nexample.com##.sidebar-ad\nexample.org##.x:has-text(sponsored)\n||doubleclick.net^\n@@||doubleclick.net^$domain=ok.com\n".to_string();
        let (json, n) = convert(&[text.clone()]);
        let v: Value = serde_json::from_str(&json).unwrap();
        // block, site hide, exception; :has-text is not WebKit's, and generic hiding is the page's.
        assert_eq!(n, 3);
        assert!(!json.contains("data-ad") && !json.contains("everywhere-ad"));
        let lazy = generic_lazy(&[text.clone()]);
        assert!(lazy.contains(&("div[data-ad]".to_string(), vec![])));
        assert!(lazy.contains(&(".everywhere-ad".to_string(), vec!["skip.com".to_string()])));
        assert!(!lazy.iter().any(|l| l.0 == ".ad-banner" || l.0 == ".sidebar-ad"));
        let kinds: Vec<&str> = v.as_array().unwrap().iter().map(|r| r["action"]["type"].as_str().unwrap()).collect();
        assert_eq!(kinds.last(), Some(&"ignore-previous-rules"));
        assert!(kinds.contains(&"css-display-none"));
        // Generic hiding by a class or an id is not a WebKit rule (it would be matched on every page):
        // the page asks for it by the classes and ids it has.
        assert!(!json.contains(".ad-banner"));
        assert_eq!(generic_keyed(&[text]).get(".ad-banner").map(|v| v.as_slice()), Some(&[".ad-banner".to_string()][..]));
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

    #[test]
    fn scriptlet_rules_and_scripts() {
        let ublock = "www.youtube.com,m.youtube.com##+js(set, ytInitialPlayerResponse.adPlacements, undefined)\nwww.youtube.com##+js(trusted-rpfr, '\"adSlots\"', '\"no_ads\"', player?)\nexample.com,~sub.example.com##+js(aopr, adblock\\, maybe)\nfoo.*##+js(nowoif)\n##+js(set, everywhere, true)\nexample.com#@#+js(aopr, adblock\\, maybe)\nbar.com##+js(unknown-thing)".to_string();
        let easylist = "evil.com##+js(trusted-rpfr, a, b, c)\nads.com##+js(acs, document.write, ad)".to_string();
        let texts = vec![ublock, String::new(), String::new(), String::new(), easylist];
        let rules = scriptlet_rules(&texts);
        let names: Vec<(&str, Vec<&str>)> = rules.iter().map(|r| (r.name.as_str(), r.hosts.iter().map(String::as_str).collect())).collect();
        assert!(names.contains(&("set-constant", vec!["www.youtube.com", "m.youtube.com"])));
        assert!(names.contains(&("trusted-replace-fetch-response", vec!["www.youtube.com"])));
        assert!(names.contains(&("abort-current-script", vec!["ads.com"])));
        // Trusted from EasyList refused; every-site and unknown rules left out; the exception took
        // example.com out of the aopr rule (leaving nothing).
        assert!(!rules.iter().any(|r| r.hosts.contains(&"evil.com".to_string())));
        assert!(!rules.iter().any(|r| r.args.first().is_some_and(|a| a == "everywhere")));
        assert!(!rules.iter().any(|r| r.name == "abort-on-property-read"));
        let ent = rules.iter().find(|r| r.name == "no-window-open-if").unwrap();
        assert_eq!(ent.entities, vec!["foo".to_string()]);
        let yt = rules.iter().find(|r| r.name == "trusted-replace-fetch-response").unwrap();
        assert_eq!(yt.args, vec!["\"adSlots\"".to_string(), "\"no_ads\"".to_string(), "player?".to_string()]);
        let scripts = scriptlet_scripts(&rules);
        let (allow, js) = scripts.iter().find(|(a, _)| a.iter().any(|p| p.contains("www.youtube.com"))).unwrap();
        assert_eq!(allow, &vec!["*://www.youtube.com/*".to_string(), "*://*.www.youtube.com/*".to_string()]);
        assert!(js.contains("set-constant") && js.contains("trusted-replace-fetch-response") && js.len() < 400);
        // The runner last, everywhere, with the library and the entity rule.
        let (allow, runner) = scripts.last().unwrap();
        assert_eq!(allow, &vec!["*://*/*".to_string()]);
        assert!(runner.contains("S[\"no-window-open-if\"]") && runner.contains("\"foo\""));
        assert_eq!(split_args(r#"aopr, a\, b, 'c d'"#), vec!["aopr", "a, b", "c d"]);
    }

    /// HS_DUMP_SCRIPTLETS=dir: the scripts made from the downloaded lists, written there (for checking).
    #[test]
    #[ignore]
    fn dump_scriptlets_from_the_lists() {
        let Ok(out) = std::env::var("HS_DUMP_SCRIPTLETS") else { return };
        let texts: Vec<String> = (0..LISTS.len()).map(|i| std::fs::read_to_string(dir().join(format!("{i}.txt"))).unwrap_or_default()).collect();
        let rules = scriptlet_rules(&texts);
        let scripts = scriptlet_scripts(&rules);
        std::fs::create_dir_all(&out).unwrap();
        for (i, (allow, js)) in scripts.iter().enumerate() {
            std::fs::write(format!("{out}/{i}.js"), format!("// {}\n{js}", allow.join(" "))).unwrap();
        }
        eprintln!("{} rules, {} scripts, {} bytes", rules.len(), scripts.len(), scripts.iter().map(|s| s.1.len()).sum::<usize>());
    }
}
