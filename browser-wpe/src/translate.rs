//! Translating pages on this computer (Bergamot, as Firefox does it). Language packs are fetched
//! only when the person says so, from the Bergamot project's storage, checked against the hashes
//! the browser carries, and kept here; nothing of a page ever leaves the machine.

use sha2::{Digest, Sha256};

const REGISTRY: &str = include_str!("../assets/bergamot/registry.json");
const BASE: &str = "https://storage.googleapis.com/bergamot-models-sandbox/0.3.3";

/// The languages there are packs for (to and from English).
pub const LANGS: [(&str, &str); 17] = [
    ("bg", "Bulgarian"), ("cs", "Czech"), ("nl", "Dutch"), ("en", "English"), ("et", "Estonian"), ("fr", "French"),
    ("de", "German"), ("is", "Icelandic"), ("it", "Italian"), ("nb", "Norwegian Bokmål"), ("nn", "Norwegian Nynorsk"),
    ("fa", "Persian"), ("pl", "Polish"), ("pt", "Portuguese"), ("ru", "Russian"), ("es", "Spanish"), ("uk", "Ukrainian"),
];

pub fn name(code: &str) -> String {
    LANGS.iter().find(|l| l.0 == code).map(|l| l.1.to_string()).unwrap_or_else(|| code.to_uppercase())
}

pub fn dir() -> String {
    format!("{}/.local/share/hyprshell-browser-wpe/translate", crate::home_var().unwrap_or_default())
}

fn registry() -> serde_json::Value {
    serde_json::from_str(REGISTRY).unwrap_or_default()
}

/// The pack's files: (name, size, sha256).
fn files(pair: &str) -> Vec<(String, u64, String)> {
    let r = registry();
    let Some(o) = r[pair].as_object() else { return vec![] };
    o.values()
        .filter_map(|f| Some((f["name"].as_str()?.to_string(), f["size"].as_u64()?, f["expectedSha256Hash"].as_str()?.to_string())))
        .collect()
}

pub fn exists(pair: &str) -> bool {
    !files(pair).is_empty()
}

pub fn installed(pair: &str) -> bool {
    let f = files(pair);
    !f.is_empty() && f.iter().all(|(n, size, _)| std::fs::metadata(format!("{}/{pair}/{n}", dir())).is_ok_and(|m| m.len() == *size))
}

/// The packs translating `from` into `to` takes (through English when neither is English).
pub fn needed(from: &str, to: &str) -> Option<Vec<String>> {
    if from == to {
        return Some(vec![]);
    }
    let direct = format!("{from}{to}");
    if exists(&direct) {
        return Some(vec![direct]);
    }
    let (a, b) = (format!("{from}en"), format!("en{to}"));
    (exists(&a) && exists(&b)).then(|| vec![a, b])
}

pub fn missing(from: &str, to: &str) -> Option<Vec<String>> {
    needed(from, to).map(|v| v.into_iter().filter(|p| !installed(p)).collect())
}

pub fn size(pairs: &[String]) -> u64 {
    pairs.iter().flat_map(|p| files(p)).map(|f| f.1).sum()
}

/// The packs that are here, with their size.
pub fn list() -> Vec<(String, u64)> {
    let r = registry();
    let mut v: Vec<(String, u64)> = r.as_object().map(|o| o.keys().filter(|p| installed(p)).map(|p| (p.clone(), size(&[p.clone()]))).collect()).unwrap_or_default();
    v.sort();
    v
}

pub fn remove(pair: &str) {
    if pair.chars().all(|c| c.is_ascii_lowercase()) && pair.len() == 4 {
        let _ = std::fs::remove_dir_all(format!("{}/{pair}", dir()));
    }
}

/// The registry the translator reads: only the packs that are here, at hs-tr:// addresses.
pub fn local_registry() -> String {
    let r = registry();
    let mut out = serde_json::Map::new();
    if let Some(o) = r.as_object() {
        for (pair, parts) in o {
            if !installed(pair) {
                continue;
            }
            let mut m = serde_json::Map::new();
            if let Some(p) = parts.as_object() {
                for (part, f) in p {
                    let n = f["name"].as_str().unwrap_or("");
                    m.insert(part.clone(), serde_json::json!({ "name": format!("hs-tr://app/models/{pair}/{n}"), "size": f["size"] }));
                }
            }
            out.insert(pair.clone(), serde_json::Value::Object(m));
        }
    }
    serde_json::Value::Object(out).to_string()
}

/// A pack's file, for the translator (only names the registry has).
pub fn model_file(rest: &str) -> Option<Vec<u8>> {
    let (pair, name) = rest.split_once('/')?;
    files(pair).iter().find(|f| f.0 == name)?;
    std::fs::read(format!("{}/{pair}/{name}", dir())).ok()
}

/// Fetches the packs (on a thread of its own), telling how far it has got (bytes) as it goes.
pub fn download(pairs: Vec<String>, progress: impl Fn(u64) + Send + 'static) -> Result<(), String> {
    use std::io::Read;
    let mut got = 0u64;
    for pair in &pairs {
        let d = format!("{}/{pair}", dir());
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        for (n, size, sha) in files(pair) {
            let path = format!("{d}/{n}");
            if std::fs::metadata(&path).is_ok_and(|m| m.len() == size) {
                got += size;
                progress(got);
                continue;
            }
            let r = ureq::get(&format!("{BASE}/{pair}/{n}")).timeout(std::time::Duration::from_secs(300)).call().map_err(|e| e.to_string())?;
            let mut rd = r.into_reader();
            let mut buf = Vec::with_capacity(size as usize);
            let mut chunk = vec![0u8; 1 << 16];
            loop {
                let k = rd.read(&mut chunk).map_err(|e| e.to_string())?;
                if k == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..k]);
                got += k as u64;
                progress(got);
            }
            let hex: String = Sha256::digest(&buf).iter().map(|b| format!("{b:02x}")).collect();
            if hex != sha {
                return Err(format!("{n} didn't match what was expected"));
            }
            let tmp = format!("{path}.part");
            std::fs::write(&tmp, &buf).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// The language a page's text is in, told by its commonest short words (None: can't say).
pub fn detect(text: &str) -> Option<&'static str> {
    const WORDS: [(&str, &str); 17] = [
        ("en", "the and of to is in that it for was on are with as be this have from not by"),
        ("de", "der die und das ist nicht ein zu den von mit sich des auf für im dem eine als auch"),
        ("fr", "le la les et des est un une du que pas pour dans qui sur au avec ce sont par"),
        ("es", "el la de que y los en del se las por un para con una es no al lo como"),
        ("it", "il di che la è e non per un una del della sono con si le gli anche come nel"),
        ("pt", "o a de que e do da em um para é com não uma os no se na por mais"),
        ("nl", "de het een van en is dat niet op te zijn voor met die er aan ook als bij"),
        ("pl", "i w nie się na że z do to jest jak co ale po o tak dla są od"),
        ("cs", "a se na je že v to s z do o jsou ale jako by tak pro které jeho"),
        ("ru", "и в не на что я с он как это по но из у за то так же от"),
        ("uk", "і в не на що та з як це до у він за але її від так його був"),
        ("bg", "и на в да се не за е с от че по като са ще който това но"),
        ("et", "ja on ei et see oli ka kui mis ta aga nii või siis tema kes oma veel"),
        ("is", "og að í á er sem til með um það var ekki en af við hann þess eru"),
        ("nb", "og i det er som en på til av for å ikke med har jeg de var men"),
        ("nn", "og i det er som ein på til av for å ikkje med har eg dei var men"),
        ("fa", "و در به از که این را با است برای آن یک تا می شود هم ما"),
    ];
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).take(400).collect();
    if words.len() < 12 {
        return None;
    }
    let mut best: Option<(&str, usize)> = None;
    let mut second = 0;
    for (code, list) in WORDS {
        let set: std::collections::HashSet<&str> = list.split(' ').collect();
        let n = words.iter().filter(|w| set.contains(*w)).count();
        match best {
            Some((_, b)) if n <= b => second = second.max(n),
            _ => {
                second = best.map(|b| b.1).unwrap_or(0).max(second);
                best = Some((code, n));
            }
        }
    }
    let (code, n) = best?;
    (n * 10 >= words.len() && n > second + second / 4).then_some(code)
}

/// The person's own language, from the system (when there are packs for it), else English.
pub fn system_lang() -> String {
    let l = std::env::var("LC_MESSAGES").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let code = l.split(['_', '.', '-']).next().unwrap_or("").to_lowercase();
    if LANGS.iter().any(|x| x.0 == code) { code } else { "en".into() }
}

/// A page's language as a code there are packs for (pt-BR → pt, no → nb).
pub fn base(lang: &str) -> String {
    let b = lang.split(['-', '_']).next().unwrap_or("").to_lowercase();
    if b == "no" { "nb".into() } else { b }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects() {
        assert_eq!(detect("The quick brown fox jumps over the lazy dog and the cat is in the house that was built for the people of the town."), Some("en"));
        assert_eq!(detect("Der schnelle braune Fuchs springt über den faulen Hund, und die Katze ist nicht im Haus, das für die Leute von der Stadt gebaut wurde."), Some("de"));
        assert_eq!(detect("Le renard brun rapide saute par-dessus le chien paresseux et le chat est dans la maison qui a été construite pour les gens de la ville."), Some("fr"));
        assert_eq!(detect("hello"), None);
    }
    #[test]
    fn pairs() {
        assert_eq!(needed("de", "en"), Some(vec!["deen".to_string()]));
        assert_eq!(needed("de", "fr"), Some(vec!["deen".to_string(), "enfr".to_string()]));
        assert_eq!(needed("en", "en"), Some(vec![]));
        assert!(needed("xx", "en").is_none());
    }
}
