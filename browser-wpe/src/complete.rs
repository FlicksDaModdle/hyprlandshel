//! Finishing an address as it is typed, from the sites visited often: "you" becomes "youtube.com", with
//! the added part selected. All on this computer, from history and bookmarks.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Visits counted for each address (history keeps only the latest visit of each).
static COUNTS: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
/// A second report of the same load (its title arriving) is not another visit.
const SAME_VISIT: u64 = 60;

fn path() -> PathBuf {
    crate::config_dir().join("visits.json")
}

fn counts() -> &'static Mutex<HashMap<String, u32>> {
    COUNTS.get_or_init(|| Mutex::new(std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()))
}

fn write(c: &HashMap<String, u32>) {
    crate::writer::write(path(), serde_json::to_string(c).unwrap_or_default());
}

/// `url` was visited; it was last visited at `before` (None: it was not in history).
pub fn visited(url: &str, before: Option<u64>, now: u64) {
    let Ok(mut c) = counts().lock() else { return };
    match before {
        None => {
            c.insert(url.to_string(), 1);
        }
        Some(t) if now.saturating_sub(t) >= SAME_VISIT => *c.entry(url.to_string()).or_insert(1) += 1,
        Some(_) => return,
    }
    write(&c);
}

/// History changed: counts of what is no longer in it go too (clearing history clears these).
pub fn keep_only(history: &[(String, String, u64)]) {
    let Ok(mut c) = counts().lock() else { return };
    let have: std::collections::HashSet<&str> = history.iter().map(|h| h.0.as_str()).collect();
    let n = c.len();
    c.retain(|u, _| have.contains(u.as_str()));
    if c.len() != n {
        write(&c);
    }
}

pub fn count_of(url: &str) -> u32 {
    counts().lock().ok().and_then(|c| c.get(url).copied()).unwrap_or(1)
}

/// A visit counts for less the longer ago it was.
fn recency(at: u64, now: u64) -> f64 {
    match now.saturating_sub(at) / 86400 {
        _ if at == 0 => 0.15,
        0..=3 => 1.0,
        4..=13 => 0.7,
        14..=30 => 0.5,
        31..=89 => 0.3,
        _ => 0.15,
    }
}

/// How much an address is used.
pub fn score(url: &str, at: u64, now: u64) -> f64 {
    f64::from(count_of(url)) * recency(at, now)
}

/// "https://www.example.com/a" as ("https://", "www.", "example.com/a").
fn parts(url: &str) -> Option<(&str, &str, &str)> {
    let at = url.find("://")? + 3;
    let (scheme, rest) = url.split_at(at);
    if scheme != "https://" && scheme != "http://" {
        return None;
    }
    let www = if rest.starts_with("www.") { 4 } else { 0 };
    Some((scheme, &rest[..www], &rest[www..]))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    /// What was typed.
    pub typed: String,
    /// What the field shows: the typed text and the rest of the address.
    pub full: String,
    /// Where Enter goes.
    pub url: String,
}

struct Site {
    score: f64,
    visits: u32,
    marked: bool,
    /// The address its pages are most used under (with or without "www.", "http" or "https").
    origin: (f64, String),
}

/// The address `typed` is the start of, if one is used often enough. `visits` is (address, times
/// visited, last visit); `marked` the bookmarked addresses.
pub fn find(typed: &str, visits: &[(&str, u32, u64)], marked: &[&str], now: u64) -> Option<Completion> {
    if typed.is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    let low = typed.to_ascii_lowercase();
    // "https://" and "www." typed out are left as they are.
    let mut skip = 0;
    for p in ["https://", "http://"] {
        if low.starts_with(p) {
            skip = p.len();
        }
    }
    if low[skip..].starts_with("www.") {
        skip += 4;
    }
    let want = &low[skip..];
    if want.is_empty() {
        return None;
    }
    // With a slash typed it is a page being named; without, a site.
    let paged = want.contains('/');
    let mut sites: HashMap<String, Site> = HashMap::new();
    let all = visits.iter().map(|&(u, n, at)| (u, n, f64::from(n) * recency(at, now), false)).chain(marked.iter().map(|&u| (u, 0, 2.0, true)));
    for (url, n, worth, is_mark) in all {
        let Some((scheme, www, rest)) = parts(url) else { continue };
        let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let host = rest[..host_end].to_ascii_lowercase();
        let key = if paged { format!("{host}{}", &rest[host_end..]) } else { host };
        let head = key.get(..want.len());
        // A path's capitals matter; a host's do not.
        let hit = if paged { head.is_some_and(|h| h.eq_ignore_ascii_case(want)) } else { key.starts_with(want) };
        if !hit {
            continue;
        }
        let origin = if paged { url.to_string() } else { format!("{scheme}{www}{}/", &rest[..host_end]) };
        let s = sites.entry(key).or_insert(Site { score: 0.0, visits: 0, marked: false, origin: (-1.0, String::new()) });
        s.score += worth;
        s.visits += n;
        s.marked |= is_mark;
        if worth > s.origin.0 {
            s.origin = (worth, origin);
        }
    }
    let (key, site) = sites
        .into_iter()
        .filter(|(_, s)| s.marked || s.visits >= 2)
        .max_by(|a, b| a.1.score.total_cmp(&b.1.score).then_with(|| b.0.len().cmp(&a.0.len())).then_with(|| b.0.cmp(&a.0)))?;
    let rest = key.get(want.len()..)?;
    Some(Completion { typed: typed.to_string(), full: format!("{typed}{rest}"), url: site.origin.1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: u64 = 100 * 86400;

    #[test]
    fn finishes_the_most_used_site() {
        let v = [("https://www.youtube.com/watch?v=1", 3, NOW), ("https://www.youtube.com/", 9, NOW), ("https://yoga.example/", 4, NOW)];
        let c = find("yo", &v, &[], NOW).unwrap();
        assert_eq!((c.full.as_str(), c.url.as_str()), ("youtube.com", "https://www.youtube.com/"));
        assert_eq!(find("YOG", &v, &[], NOW).unwrap().full, "YOGa.example");
        assert_eq!(find("www.you", &v, &[], NOW).unwrap().full, "www.youtube.com");
        assert_eq!(find("https://you", &v, &[], NOW).unwrap().full, "https://youtube.com");
    }

    #[test]
    fn leaves_the_rest_alone() {
        let v = [("https://once.example/", 1, NOW), ("https://github.com/a/Repo", 5, NOW)];
        assert!(find("once", &v, &[], NOW).is_none());
        assert!(find("two words", &v, &[], NOW).is_none());
        assert!(find("hub", &v, &[], NOW).is_none());
        assert!(find("https://", &v, &[], NOW).is_none());
        assert!(find("é", &v, &[], NOW).is_none());
        assert_eq!(find("once", &v, &["http://once.example/"], NOW).unwrap().url, "http://once.example/");
        let c = find("github.com/a/r", &v, &[], NOW).unwrap();
        assert_eq!((c.full.as_str(), c.url.as_str()), ("github.com/a/repo", "https://github.com/a/Repo"));
    }

    #[test]
    fn old_visits_count_for_less() {
        let v = [("https://news-old.example/", 10, 1), ("https://news-new.example/", 3, NOW)];
        assert_eq!(find("news", &v, &[], NOW).unwrap().full, "news-new.example");
    }
}
