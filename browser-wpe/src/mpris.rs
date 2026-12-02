//! The browser as a media player on the session bus (MPRIS), so the media keys, the shell's
//! now-playing controls and `playerctl` see what a page plays and can play, pause, skip and seek it.
//!
//! The name (org.mpris.MediaPlayer2.hyprshell_browser_wpe) is held only while some tab has media:
//! with nothing to play there is no player. What is playing comes from media.js through the engine;
//! what is asked goes back the same way (main.rs's media tab).

use futures::channel::mpsc::UnboundedSender;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

const NAME: &str = "org.mpris.MediaPlayer2.hyprshell_browser_wpe";
const PATH: &str = "/org/mpris/MediaPlayer2";

/// What the media tab plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: String,
    /// Seconds; 0 when it has no end (a live stream).
    pub duration: f64,
    /// Seconds, as of `at`.
    pub position: f64,
    pub at: Instant,
    pub rate: f64,
    pub next: bool,
    pub prev: bool,
    /// What plays is a video (it can go into picture-in-picture).
    pub video: bool,
    pub volume: f64,
    pub muted: bool,
    /// Seconds loaded ahead, from where it is.
    pub buffered: f64,
    /// It has subtitles of some kind (picture-in-picture can hide them).
    pub subs: bool,
}

impl Now {
    pub fn from_json(v: &serde_json::Value) -> Option<Now> {
        if v["has"] != true {
            return None;
        }
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Some(Now {
            playing: v["playing"] == true,
            title: s("title"),
            artist: s("artist"),
            album: s("album"),
            art: s("art"),
            duration: v["duration"].as_f64().unwrap_or(0.0).max(0.0),
            position: v["position"].as_f64().unwrap_or(0.0).max(0.0),
            at: Instant::now(),
            rate: v["rate"].as_f64().unwrap_or(1.0),
            next: v["next"] == true,
            prev: v["prev"] == true,
            video: v["video"] == true,
            volume: v["volume"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0),
            muted: v["muted"] == true,
            buffered: v["buffered"].as_f64().unwrap_or(0.0).max(0.0),
            subs: v["subs"] == true,
        })
    }
    /// Where it is now: moved on since the report while it plays.
    pub fn position_now(&self) -> f64 {
        let p = if self.playing { self.position + self.at.elapsed().as_secs_f64() * self.rate } else { self.position };
        if self.duration > 0.0 { p.min(self.duration) } else { p }
    }
    /// The same thing, apart from where it is in it.
    fn same_but_position(&self, o: &Now) -> bool {
        Now { position: 0.0, at: o.at, ..self.clone() } == Now { position: 0.0, ..o.clone() }
    }
}

/// Asked of the browser by the desktop.
#[derive(Debug, Clone)]
pub enum Ask {
    /// play, pause, toggle, stop, next, prev, seekby (seconds), seekto (seconds)
    Act(String, f64),
    Raise,
}

type Shared = Arc<Mutex<Option<Now>>>;

struct Root {
    tx: UnboundedSender<Ask>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        let _ = self.tx.unbounded_send(Ask::Raise);
    }
    fn quit(&self) {}
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> String {
        "Hyprshell Browser".into()
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        "hyprshell-browser-wpe".into()
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec![]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec![]
    }
}

struct Player {
    now: Shared,
    tx: UnboundedSender<Ask>,
}

impl Player {
    fn act(&self, a: &str, v: f64) {
        let _ = self.tx.unbounded_send(Ask::Act(a.into(), v));
    }
    fn get(&self) -> Option<Now> {
        self.now.lock().ok().and_then(|n| n.clone())
    }
}

fn track_id(n: &Now) -> OwnedValue {
    // One id per title: a new song is a new track to the controls.
    let mut h: u64 = 1469598103934665603;
    for b in n.title.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    let p = ObjectPath::try_from(format!("/org/hyprshell/browser/track/t{h:x}")).unwrap_or_else(|_| ObjectPath::from_static_str_unchecked("/org/mpris/MediaPlayer2/TrackList/NoTrack"));
    OwnedValue::try_from(Value::from(p)).unwrap_or_else(|_| OwnedValue::from(0u8))
}

pub fn metadata(n: &Now) -> HashMap<String, OwnedValue> {
    let mut m = HashMap::new();
    let s = |x: &str| OwnedValue::try_from(Value::from(x.to_string())).unwrap_or_else(|_| OwnedValue::from(0u8));
    m.insert("mpris:trackid".into(), track_id(n));
    m.insert("xesam:title".into(), s(&n.title));
    if !n.artist.is_empty() {
        m.insert("xesam:artist".into(), OwnedValue::try_from(Value::from(vec![n.artist.clone()])).unwrap_or_else(|_| OwnedValue::from(0u8)));
    }
    if !n.album.is_empty() {
        m.insert("xesam:album".into(), s(&n.album));
    }
    if !n.art.is_empty() {
        m.insert("mpris:artUrl".into(), s(&n.art));
    }
    if n.duration > 0.0 {
        m.insert("mpris:length".into(), OwnedValue::from((n.duration * 1e6) as i64));
    }
    m
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.act("next", 0.0);
    }
    fn previous(&self) {
        self.act("prev", 0.0);
    }
    fn pause(&self) {
        self.act("pause", 0.0);
    }
    fn play_pause(&self) {
        self.act("toggle", 0.0);
    }
    fn stop(&self) {
        self.act("stop", 0.0);
    }
    fn play(&self) {
        self.act("play", 0.0);
    }
    /// Microseconds, forward or back.
    fn seek(&self, offset: i64) {
        self.act("seekby", offset as f64 / 1e6);
    }
    fn set_position(&self, _track: ObjectPath<'_>, position: i64) {
        self.act("seekto", position as f64 / 1e6);
    }
    fn open_uri(&self, _uri: String) {}

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        match self.get() {
            Some(n) if n.playing => "Playing",
            Some(_) => "Paused",
            None => "Stopped",
        }
        .into()
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.get().map(|n| metadata(&n)).unwrap_or_default()
    }
    #[zbus(property)]
    fn position(&self) -> i64 {
        self.get().map(|n| (n.position_now() * 1e6) as i64).unwrap_or(0)
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.get().map(|n| n.rate).unwrap_or(1.0)
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.25
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        4.0
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.get().is_some_and(|n| n.next)
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.get().is_some()
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.get().is_some()
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.get().is_some()
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.get().is_some_and(|n| n.duration > 0.0)
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

pub struct Mpris {
    now: Shared,
    tx: UnboundedSender<Ask>,
    conn: Option<zbus::blocking::Connection>,
    /// Gave up on the bus (none, or the name taken): not tried again each report.
    failed: bool,
}

impl Mpris {
    pub fn new(tx: UnboundedSender<Ask>) -> Mpris {
        Mpris { now: Arc::new(Mutex::new(None)), tx, conn: None, failed: false }
    }

    /// What the media tab plays now (None: nothing has media): the player appears, changes or goes.
    pub fn set(&mut self, now: Option<Now>) {
        let before = self.now.lock().ok().and_then(|n| n.clone());
        if let Ok(mut n) = self.now.lock() {
            *n = now.clone();
        }
        let Some(now) = now else {
            // Nothing to play: no player.
            self.conn = None;
            return;
        };
        if self.conn.is_none() {
            if self.failed {
                return;
            }
            match self.connect() {
                Ok(c) => self.conn = Some(c),
                Err(e) => {
                    eprintln!("browser: media controls unavailable: {e}");
                    self.failed = true;
                }
            }
            return;
        }
        let Some(conn) = &self.conn else { return };
        let Ok(iface) = conn.object_server().interface::<_, Player>(PATH) else { return };
        let changed = before.as_ref().is_none_or(|b| !b.same_but_position(&now));
        // A jump (a seek, or the next track starting) beyond what playing would explain.
        let jumped = before.as_ref().is_some_and(|b| (b.position_now() - now.position).abs() > 1.5);
        zbus::block_on(async {
            let e = iface.signal_emitter();
            let p = iface.get();
            if changed {
                let _ = p.playback_status_changed(e).await;
                let _ = p.metadata_changed(e).await;
                let _ = p.rate_changed(e).await;
                let _ = p.can_go_next_changed(e).await;
                let _ = p.can_seek_changed(e).await;
            }
            if jumped {
                let _ = Player::seeked(e, (now.position * 1e6) as i64).await;
            }
        });
    }

    fn connect(&self) -> zbus::Result<zbus::blocking::Connection> {
        // HYPRSHELL_MPRIS_BUS: another bus for the player alone (tests keep it off the desktop's).
        let builder = match std::env::var("HYPRSHELL_MPRIS_BUS") {
            Ok(addr) if !addr.is_empty() => zbus::blocking::connection::Builder::address(addr.as_str())?,
            _ => zbus::blocking::connection::Builder::session()?,
        };
        builder
            .name(NAME)?
            .serve_at(PATH, Root { tx: self.tx.clone() })?
            .serve_at(PATH, Player { now: self.now.clone(), tx: self.tx.clone() })?
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reports_become_metadata() {
        let n = Now::from_json(&json!({ "has": true, "playing": true, "title": "Song", "artist": "Band", "art": "https://x/a.jpg", "duration": 200.5, "position": 10, "next": true })).unwrap();
        let m = metadata(&n);
        assert_eq!(<&str>::try_from(&*m["xesam:title"]).unwrap(), "Song");
        assert_eq!(i64::try_from(&*m["mpris:length"]).unwrap(), 200_500_000);
        assert!(m.contains_key("mpris:trackid") && m.contains_key("mpris:artUrl") && m.contains_key("xesam:artist"));
        assert!(!m.contains_key("xesam:album"));
        assert!(Now::from_json(&json!({ "has": false })).is_none());
        // Playing moves on; paused stays.
        assert!(n.position_now() >= 10.0);
        let p = Now { playing: false, ..n.clone() };
        assert_eq!(p.position_now(), 10.0);
        assert!(n.same_but_position(&Now { position: 99.0, ..n.clone() }));
        assert!(!n.same_but_position(&Now { title: "Other".into(), ..n.clone() }));
    }
}
