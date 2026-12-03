//! What Settings changes, kept in `~/.config/hyprshell-browser-wpe/prefs.json`.

use serde_json::{json, Value};

/// (key, name, address with the search words put where `%s` is, or after it if there is none)
pub const ENGINES: &[(&str, &str, &str)] = &[
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q=%s"),
    ("google", "Google", "https://www.google.com/search?q=%s"),
    ("bing", "Bing", "https://www.bing.com/search?q=%s"),
    ("brave", "Brave Search", "https://search.brave.com/search?q=%s"),
    ("startpage", "Startpage", "https://www.startpage.com/do/search?q=%s"),
    ("ecosia", "Ecosia", "https://www.ecosia.org/search?q=%s"),
    ("kagi", "Kagi", "https://kagi.com/search?q=%s"),
    ("wikipedia", "Wikipedia", "https://en.wikipedia.org/w/index.php?search=%s"),
];

/// (name, user-agent string; empty is WebKit's own)
pub const AGENTS: &[(&str, &str)] = &[
    ("Default", ""),
    ("Safari", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15"),
    ("Chrome", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36"),
    ("Firefox", "Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    pub search: String,
    pub search_custom: String,
    pub suggestions: bool,
    pub homepage: String,
    /// 0 the start page, 1 the home page, 2 blank
    pub new_tab: u8,
    /// 0 what was open, 1 the home page, 2 a new tab
    pub on_start: u8,
    /// Tabs not looked at for this many minutes are put to sleep (0: never).
    pub sleep_after: u32,
    /// Short of memory, tabs sleep sooner; and the sites whose tabs never sleep.
    pub sleep_pressure: bool,
    pub awake_sites: Vec<String>,
    pub downloads: String,
    /// 0 follow the system, 1 light, 2 dark
    pub page_theme: u8,
    pub zoom: u32,
    pub min_font: u32,
    pub javascript: bool,
    pub images: bool,
    pub popups: bool,
    pub autoplay: bool,
    /// Misspellings underlined in text boxes, with suggestions on right-click.
    pub spellcheck: bool,
    /// Spelling languages, as "en_US, de_DE"; empty: the system's.
    pub spell_langs: String,
    /// Plain-HTTP addresses go over HTTPS (Privacy & data → Security).
    pub https_only: bool,
    pub webrtc: bool,
    pub webgl: bool,
    /// Each session starts with no cookies or site data (cleared as the browser opens).
    pub fresh_start: bool,
    /// The ad-block lists are fetched again by themselves every few days (off: only when asked).
    pub lists_auto: bool,
    /// Sites ad and tracker blocking is off on (the site's panel switches it).
    pub block_off: Vec<String>,
    /// Built-in filter lists turned off (by name).
    pub lists_off: Vec<String>,
    /// Optional filter lists turned on (by name).
    pub lists_on: Vec<String>,
    /// Filter lists of your own, by address.
    pub lists_custom: Vec<String>,
    /// Sites boxes are not hidden on (element hiding and scriptlets off).
    pub cosmetic_off: Vec<String>,
    /// Sites no pop-up windows open from.
    pub block_popups: Vec<String>,
    /// Sites no video or audio loads on.
    pub block_media: Vec<String>,
    /// Sites no downloaded fonts load on.
    pub block_fonts: Vec<String>,
    /// Sites JavaScript is off on.
    pub no_script: Vec<String>,
    /// Tracking tags (utm_…, fbclid, gclid…) taken off addresses before they are opened.
    pub strip_tracking: bool,
    /// Sites' addresses looked up (DNS) ahead of time: a link pointed at, the first suggestion.
    pub prefetch: bool,
    /// What is typed into forms is kept and suggested again.
    pub forms: bool,
    /// An accent colour of the browser's own instead of the shell's.
    pub accent_own: bool,
    /// Quick search from anywhere: on, and the keys for it (Hyprland's spelling, "SUPER + K").
    pub quick_on: bool,
    /// The shell-neutral look: no accent colour (greys only) and no bead, at home under any desktop.
    pub neutral: bool,
    /// The address field shows the whole address, not only the site's name.
    pub full_address: bool,
    /// Translating pages: the language they go into ('' the system's), whether a page in another is
    /// offered, the languages always translated, and those never offered.
    pub tr_to: String,
    pub tr_offer: bool,
    pub tr_always: Vec<String>,
    pub tr_never: Vec<String>,
    /// The toolbar's items in order, for the Safari and the Firefox and Chrome styles (empty: the
    /// style's own).
    pub toolbar_safari: Vec<String>,
    pub toolbar_classic: Vec<String>,
    pub toolbar_arc: Vec<String>,
    /// The start page: its background (0 plain, 1 a glow of the accent, 2 a picture), the picture
    /// (empty: the shell's wallpaper), and what is on it.
    pub nt_bg: u8,
    pub nt_image: String,
    pub nt_clock: bool,
    pub nt_greeting: bool,
    pub nt_search: bool,
    /// Sites: 0 none, 1 favourites, 2 favourites then the most visited; at most `nt_count` of them.
    pub nt_tiles: u8,
    pub nt_count: u8,
    pub quick_key: String,
    /// That colour, 0xRRGGBB.
    pub accent: u32,
    pub agent: u8,
    /// 0 accept all, 1 not from other sites, 2 none
    pub cookies: u8,
    pub tracking: bool,
    pub inspector: bool,
    pub link_new_tab_in_back: bool,
    pub bookmarks_bar: bool,
    /// The inspector beside the page, not under it.
    pub dock_right: bool,
    /// The inspector drawn in the browser's own style, not WebKit's page.
    pub inspector_native: bool,
    /// Ads and trackers blocked.
    pub blocker: bool,
    /// Pages drawn with the graphics card (off: the processor); videos decoded by it. Both read when
    /// the browser starts.
    pub gpu_draw: bool,
    pub hw_video: bool,
    /// Offer to save logins; fill saved ones; ask for the face or password before using them.
    pub pw_save: bool,
    pub pw_fill: bool,
    pub pw_lock: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            search: "duckduckgo".into(),
            search_custom: String::new(),
            suggestions: true,
            homepage: String::new(),
            new_tab: 0,
            on_start: 0,
            sleep_after: 30,
            sleep_pressure: true,
            awake_sites: vec![],
            downloads: String::new(),
            page_theme: 0,
            zoom: 100,
            min_font: 0,
            javascript: true,
            images: true,
            popups: false,
            autoplay: false,
            spellcheck: true,
            spell_langs: String::new(),
            https_only: false,
            webrtc: true,
            webgl: true,
            fresh_start: false,
            lists_auto: true,
            block_off: vec![],
            lists_off: vec![],
            lists_on: vec![],
            lists_custom: vec![],
            cosmetic_off: vec![],
            block_popups: vec![],
            block_media: vec![],
            block_fonts: vec![],
            no_script: vec![],
            strip_tracking: true,
            prefetch: true,
            forms: true,
            accent_own: false,
            quick_on: false,
            neutral: false,
            full_address: false,
            tr_to: String::new(),
            tr_offer: true,
            tr_always: vec![],
            tr_never: vec![],
            toolbar_safari: vec![],
            toolbar_classic: vec![],
            toolbar_arc: vec![],
            nt_bg: 1,
            nt_image: String::new(),
            nt_clock: true,
            nt_greeting: true,
            nt_search: true,
            nt_tiles: 2,
            nt_count: 12,
            quick_key: "SUPER + K".into(),
            accent: 0x3d7eff,
            agent: 0,
            cookies: 1,
            tracking: true,
            inspector: true,
            link_new_tab_in_back: false,
            bookmarks_bar: true,
            dock_right: false,
            inspector_native: false,
            blocker: true,
            gpu_draw: true,
            hw_video: true,
            pw_save: true,
            pw_fill: true,
            pw_lock: true,
        }
    }
}

fn path() -> std::path::PathBuf {
    let home = crate::home_var().unwrap_or_default();
    std::path::Path::new(&home).join(".config/hyprshell-browser-wpe/prefs.json")
}

impl Prefs {
    pub fn load() -> Prefs {
        let d = Prefs::default();
        let Some(v) = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return d };
        let s = |k: &str, x: &str| v[k].as_str().unwrap_or(x).to_string();
        let b = |k: &str, x: bool| v[k].as_bool().unwrap_or(x);
        let n = |k: &str, x: u64| v[k].as_u64().unwrap_or(x);
        Prefs {
            search: s("search", &d.search),
            search_custom: s("searchCustom", ""),
            suggestions: b("suggestions", d.suggestions),
            homepage: s("homepage", ""),
            new_tab: n("newTab", 0).min(2) as u8,
            on_start: n("onStart", 0).min(2) as u8,
            sleep_after: n("sleepAfter", 30).min(24 * 60) as u32,
            sleep_pressure: b("sleepPressure", d.sleep_pressure),
            awake_sites: v["awakeSites"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            downloads: s("downloads", ""),
            page_theme: n("pageTheme", 0).min(2) as u8,
            zoom: n("zoom", 100).clamp(50, 300) as u32,
            min_font: n("minFont", 0).min(40) as u32,
            javascript: b("javascript", d.javascript),
            images: b("images", d.images),
            popups: b("popups", d.popups),
            autoplay: b("autoplay", d.autoplay),
            spellcheck: b("spellcheck", d.spellcheck),
            spell_langs: s("spellLangs", ""),
            https_only: b("httpsOnly", d.https_only),
            webrtc: b("webrtc", d.webrtc),
            webgl: b("webgl", d.webgl),
            fresh_start: b("freshStart", d.fresh_start),
            lists_auto: b("listsAuto", d.lists_auto),
            block_off: v["blockOff"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            lists_off: v["listsOff"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            lists_on: v["listsOn"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            lists_custom: v["listsCustom"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            cosmetic_off: v["cosmeticOff"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            block_popups: v["blockPopups"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            block_media: v["blockMedia"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            block_fonts: v["blockFonts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            no_script: v["noScript"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            strip_tracking: b("stripTracking", d.strip_tracking),
            prefetch: b("prefetch", d.prefetch),
            forms: b("forms", d.forms),
            accent_own: b("accentOwn", d.accent_own),
            quick_on: b("quickOn", d.quick_on),
            neutral: b("neutral", d.neutral),
            full_address: b("fullAddress", d.full_address),
            tr_to: v["trTo"].as_str().unwrap_or("").to_string(),
            tr_offer: b("trOffer", d.tr_offer),
            tr_always: v["trAlways"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            tr_never: v["trNever"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            toolbar_safari: v["toolbarSafari"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            toolbar_arc: v["toolbarArc"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            toolbar_classic: v["toolbarClassic"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            nt_bg: n("ntBg", d.nt_bg as u64).min(2) as u8,
            nt_image: s("ntImage", ""),
            nt_clock: b("ntClock", d.nt_clock),
            nt_greeting: b("ntGreeting", d.nt_greeting),
            nt_search: b("ntSearch", d.nt_search),
            nt_tiles: n("ntTiles", d.nt_tiles as u64).min(2) as u8,
            nt_count: n("ntCount", d.nt_count as u64).clamp(4, 24) as u8,
            quick_key: s("quickKey", &d.quick_key),
            accent: n("accent", d.accent as u64).min(0xffffff) as u32,
            agent: n("agent", 0).min(AGENTS.len() as u64 - 1) as u8,
            cookies: n("cookies", 1).min(2) as u8,
            tracking: b("tracking", d.tracking),
            inspector: b("inspector", d.inspector),
            link_new_tab_in_back: b("linkInBack", d.link_new_tab_in_back),
            bookmarks_bar: b("bookmarksBar", d.bookmarks_bar),
            dock_right: b("dockRight", d.dock_right),
            inspector_native: b("inspectorNative", d.inspector_native),
            blocker: b("blocker", d.blocker),
            gpu_draw: b("gpuDraw", d.gpu_draw),
            hw_video: b("hwVideo", d.hw_video),
            pw_save: b("pwSave", d.pw_save),
            pw_fill: b("pwFill", d.pw_fill),
            pw_lock: b("pwLock", d.pw_lock),
        }
    }

    pub fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let v = json!({
            "search": self.search, "searchCustom": self.search_custom, "suggestions": self.suggestions,
            "homepage": self.homepage, "newTab": self.new_tab, "onStart": self.on_start, "sleepAfter": self.sleep_after, "downloads": self.downloads,
            "pageTheme": self.page_theme, "zoom": self.zoom, "minFont": self.min_font,
            "javascript": self.javascript, "images": self.images, "popups": self.popups, "autoplay": self.autoplay, "spellcheck": self.spellcheck, "spellLangs": self.spell_langs, "httpsOnly": self.https_only, "webrtc": self.webrtc, "webgl": self.webgl, "freshStart": self.fresh_start, "listsAuto": self.lists_auto, "blockOff": self.block_off,  "stripTracking": self.strip_tracking, "prefetch": self.prefetch, "forms": self.forms,
            "agent": self.agent, "cookies": self.cookies, "tracking": self.tracking, "inspector": self.inspector,
            "linkInBack": self.link_new_tab_in_back, "bookmarksBar": self.bookmarks_bar, "dockRight": self.dock_right, "inspectorNative": self.inspector_native, "blocker": self.blocker, "gpuDraw": self.gpu_draw, "hwVideo": self.hw_video, "pwSave": self.pw_save, "pwFill": self.pw_fill, "pwLock": self.pw_lock,
        });
        let mut v = v;
        v["accentOwn"] = json!(self.accent_own);
        v["quickOn"] = json!(self.quick_on);
        v["neutral"] = json!(self.neutral);
        v["fullAddress"] = json!(self.full_address);
        v["trTo"] = json!(self.tr_to);
        v["sleepPressure"] = json!(self.sleep_pressure);
        v["awakeSites"] = json!(self.awake_sites);
        v["trOffer"] = json!(self.tr_offer);
        v["trAlways"] = json!(self.tr_always);
        v["trNever"] = json!(self.tr_never);
        v["toolbarSafari"] = json!(self.toolbar_safari);
        v["toolbarClassic"] = json!(self.toolbar_classic);
        v["toolbarArc"] = json!(self.toolbar_arc);
        v["ntBg"] = json!(self.nt_bg);
        v["ntImage"] = json!(self.nt_image);
        v["ntClock"] = json!(self.nt_clock);
        v["ntGreeting"] = json!(self.nt_greeting);
        v["ntSearch"] = json!(self.nt_search);
        v["ntTiles"] = json!(self.nt_tiles);
        v["ntCount"] = json!(self.nt_count);
        v["quickKey"] = json!(self.quick_key);
        v["accent"] = json!(self.accent);
        for (k, list) in [("listsOff", &self.lists_off), ("listsOn", &self.lists_on), ("listsCustom", &self.lists_custom), ("cosmeticOff", &self.cosmetic_off), ("blockPopups", &self.block_popups), ("blockMedia", &self.block_media), ("blockFonts", &self.block_fonts), ("noScript", &self.no_script)] {
            v[k] = json!(list);
        }
        crate::writer::write(p, v.to_string());
    }

    /// Where a search goes; `%s` marks the words.
    pub fn search_template(&self) -> String {
        if self.search == "custom" && self.search_custom.contains("://") {
            return self.search_custom.clone();
        }
        ENGINES.iter().find(|e| e.0 == self.search).unwrap_or(&ENGINES[0]).2.to_string()
    }

    pub fn search_name(&self) -> String {
        if self.search == "custom" {
            return "your search".into();
        }
        ENGINES.iter().find(|e| e.0 == self.search).unwrap_or(&ENGINES[0]).1.to_string()
    }

    pub fn downloads_dir(&self) -> String {
        if self.downloads.trim().is_empty() {
            format!("{}/Downloads", crate::home_var().unwrap_or_default())
        } else {
            self.downloads.trim().replace('~', &crate::home_var().unwrap_or_default())
        }
    }

    pub fn engine(&self) -> crate::engine::EnginePrefs {
        crate::engine::EnginePrefs {
            javascript: self.javascript,
            images: self.images,
            popups: self.popups,
            autoplay: self.autoplay,
            spellcheck: self.spellcheck,
            spell_langs: spell_langs(&self.spell_langs),
            https_only: self.https_only,
            strip_tracking: self.strip_tracking,
            prefetch: self.prefetch,
            webrtc: self.webrtc,
            webgl: self.webgl,
            user_agent: AGENTS[self.agent as usize].1.to_string(),
            cookies: self.cookies,
            tracking: self.tracking,
            inspector: self.inspector,
            min_font: self.min_font,
            zoom: self.zoom as f64 / 100.0,
            no_script: self.no_script.clone(),
        }
    }
}

/// The spelling languages: those given, else the system's (LANG, as "en_US").
pub fn spell_langs(given: &str) -> Vec<String> {
    let list: Vec<String> = given.split([',', ' ']).map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    if !list.is_empty() {
        return list;
    }
    let lang = std::env::var("LC_ALL").ok().filter(|v| !v.is_empty()).or_else(|| std::env::var("LANG").ok()).unwrap_or_default();
    let code = lang.split(['.', '@']).next().unwrap_or("").to_string();
    if code.is_empty() || code == "C" || code == "POSIX" { vec!["en_US".into()] } else { vec![code] }
}

/// The spelling languages with no dictionary for enchant to find (hunspell's, in the system's folder
/// or the person's own).
pub fn spell_missing(langs: &[String]) -> Vec<String> {
    let home = crate::home_var().unwrap_or_default();
    let dirs = ["/usr/share/hunspell".to_string(), "/usr/share/myspell/dicts".to_string(), format!("{home}/.config/enchant/hunspell")];
    langs.iter().filter(|l| !dirs.iter().any(|d| std::path::Path::new(&format!("{d}/{l}.dic")).exists())).cloned().collect()
}
