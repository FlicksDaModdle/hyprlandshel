//! Settings → Bluetooth: services/Bluetooth.qml (the adapter, its devices
//! and pairing, through the daemon's agent) and BluetoothPanel.qml's own
//! state. Pairing questions this Settings starts come to its own daemon's
//! agent, and are asked at the top of the pane.

use crate::daemon::Daemon;
use crate::{AppWindow, BtDev, Blue};
use serde_json::{json, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::collections::HashMap;

#[derive(Clone, Default, PartialEq)]
pub struct Dev {
    pub mac: String,
    pub name: String,
    pub named: bool,
    pub kind: String,
    pub connected: bool,
    pub paired: bool,
    pub battery: i64,
    pub trusted: bool,
    pub blocked: bool,
    pub can_wake: bool,
    pub wake: bool,
}

/// What the shell's daemon does by itself (shell/rust/daemon/src/btauto.rs reads the same file).
#[derive(Clone, Debug, PartialEq)]
pub struct Policy {
    /// "remember", "on" or "off": Bluetooth at login.
    pub power: String,
    pub wake: bool,
    pub retry_mins: i64,
    /// mac (upper case) → "off", "on" or "always".
    pub devices: HashMap<String, String>,
}

impl Default for Policy {
    fn default() -> Self {
        Policy { power: "remember".into(), wake: true, retry_mins: 5, devices: HashMap::new() }
    }
}

/// The choices for how long a dropped device is tried, in minutes (-1: until it is back).
pub const RETRY: [i64; 5] = [0, 1, 5, 30, -1];
pub const RETRY_LABELS: [&str; 5] = ["Don't", "1 min", "5 min", "30 min", "Until it's back"];
const POWER: [&str; 3] = ["remember", "on", "off"];
const AUTO: [&str; 3] = ["off", "on", "always"];

pub fn policy_path() -> std::path::PathBuf {
    hyprshell_kit::config_dir().join("hyprshell/bluetooth.json")
}

impl Policy {
    pub fn parse(v: &Value) -> Policy {
        let d = Policy::default();
        Policy {
            power: v["power"].as_str().filter(|s| POWER.contains(s)).map(str::to_string).unwrap_or(d.power),
            wake: v["wake"].as_bool().unwrap_or(d.wake),
            retry_mins: v["retryMins"].as_i64().unwrap_or(d.retry_mins),
            devices: v["devices"]
                .as_object()
                .map(|o| o.iter().filter_map(|(k, x)| Some((k.to_uppercase(), x["auto"].as_str().filter(|a| AUTO.contains(a))?.to_string()))).collect())
                .unwrap_or_default(),
        }
    }
    pub fn load() -> Policy {
        std::fs::read_to_string(policy_path()).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).map(|v| Policy::parse(&v)).unwrap_or_default()
    }
    pub fn to_json(&self) -> Value {
        let mut devs: Vec<(&String, &String)> = self.devices.iter().collect();
        devs.sort();
        let devices: serde_json::Map<String, Value> = devs.into_iter().map(|(k, a)| (k.clone(), json!({ "auto": a }))).collect();
        json!({ "power": self.power, "wake": self.wake, "retryMins": self.retry_mins, "devices": devices })
    }
    pub fn save(&self) {
        let p = policy_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = p.with_extension("json.new");
        if std::fs::write(&tmp, serde_json::to_string_pretty(&self.to_json()).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
    /// 0 off, 1 on (the default), 2 always.
    pub fn auto_index(&self, mac: &str) -> i32 {
        AUTO.iter().position(|a| self.devices.get(&mac.to_uppercase()).map(String::as_str).unwrap_or("on") == *a).unwrap_or(1) as i32
    }
    pub fn set_auto(&mut self, mac: &str, i: i32) {
        let a = AUTO.get(i as usize).copied().unwrap_or("on");
        if a == "on" {
            self.devices.remove(&mac.to_uppercase());
        } else {
            self.devices.insert(mac.to_uppercase(), a.to_string());
        }
    }
    pub fn power_index(&self) -> i32 {
        POWER.iter().position(|p| *p == self.power).unwrap_or(0) as i32
    }
    pub fn set_power_index(&mut self, i: i32) {
        self.power = POWER.get(i as usize).copied().unwrap_or("remember").to_string();
    }
    pub fn retry_index(&self) -> i32 {
        RETRY.iter().position(|m| *m == self.retry_mins).unwrap_or_else(|| if self.retry_mins < 0 { 4 } else { 2 }) as i32
    }
}

#[derive(Default)]
pub struct Bt {
    pub policy: Option<Policy>,
    pub available: bool,
    pub live: bool,
    pub powered: bool,
    pub discoverable: bool,
    pub discovering: bool,
    pub controller: String,
    pub devices: Vec<Dev>,
    pub errors: HashMap<String, String>,
    pub busy: HashMap<String, String>,
    /// The agent's question: { id, kind, mac, name, passkey }.
    pub request: Option<Value>,
    /// A code to show while a keyboard is typed on.
    pub display: Option<Value>,
    pub menu_mac: String,
    pub watching: bool,
    /// Nearby devices in the order they were found (new ones go at the end, so rows don't shift as
    /// devices turn up), and when each was last reported (one that drops out is kept a while).
    first_seen: HashMap<String, u64>,
    seen_count: u64,
    last_seen: HashMap<String, std::time::Instant>,
    /// The lists' rows, updated in place: replacing them rebuilt every row at each report.
    paired_rows: std::rc::Rc<VecModel<BtDev>>,
    nearby_rows: std::rc::Rc<VecModel<BtDev>>,
}

/// A device that stops being reported (searching sees it come and go) stays listed this long.
const KEEP_GONE: std::time::Duration = std::time::Duration::from_secs(30);

/// The rows as `rows`, changed in place: rows that went are taken out, new ones put in where they
/// belong, the rest updated only if something about them changed. Rows are never all rebuilt, so the
/// ones there keep their place and new ones can grow in.
fn sync_rows(model: &VecModel<BtDev>, rows: Vec<BtDev>) {
    use slint::Model;
    let mut i = 0;
    while i < model.row_count() {
        let keep = model.row_data(i).is_some_and(|m| rows.iter().any(|r| r.mac == m.mac));
        if keep {
            i += 1;
        } else {
            model.remove(i);
        }
    }
    for (i, r) in rows.into_iter().enumerate() {
        match model.row_data(i) {
            Some(cur) if cur.mac == r.mac => {
                if cur != r {
                    model.set_row_data(i, r);
                }
            }
            _ => {
                if let Some(j) = (i + 1..model.row_count()).find(|j| model.row_data(*j).is_some_and(|m| m.mac == r.mac)) {
                    model.remove(j);
                }
                model.insert(i, r);
            }
        }
    }
}

fn b_policy(ui: &AppWindow, pol: &Policy) {
    let b = ui.global::<Blue>();
    b.set_power_mode(pol.power_index());
    b.set_wake_reconnect(pol.wake);
    b.set_retry(pol.retry_index());
    b.set_retry_labels(ModelRc::new(VecModel::from(RETRY_LABELS.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>())));
}

/// Bluetooth.kindLabel.
pub fn kind_label(k: &str) -> &'static str {
    if k.contains("headset") || k.contains("headphone") {
        "Headphones"
    } else if k.contains("audio") {
        "Speaker"
    } else if k.contains("keyboard") {
        "Keyboard"
    } else if k.contains("mouse") {
        "Mouse"
    } else if k.contains("gaming") || k.contains("joystick") {
        "Controller"
    } else if k.contains("phone") {
        "Phone"
    } else if k.contains("computer") {
        "Computer"
    } else if k.contains("tablet") {
        "Tablet"
    } else {
        ""
    }
}

/// Bluetooth.glyph.
pub fn glyph(k: &str) -> &'static str {
    if k.contains("headset") || k.contains("headphone") {
        "headphones"
    } else if k.contains("audio") {
        "speaker"
    } else if k.contains("keyboard") {
        "keyboard"
    } else if k.contains("mouse") {
        "mouse"
    } else if k.contains("gaming") || k.contains("joystick") {
        "gamepad"
    } else if k.contains("computer") {
        "monitor"
    } else {
        "bluetooth"
    }
}

/// Bluetooth.explain: BlueZ's errors as something to do about them.
pub fn explain(name: &str, message: &str) -> String {
    let both = format!("{name}{message}");
    if name.contains("AuthenticationFailed") {
        return "The device refused to pair. Put it in pairing mode and try again — and if it was paired with another computer (or with Windows on this one), remove that pairing on the device first.".into();
    }
    if name.contains("AuthenticationCanceled") {
        return "Pairing was cancelled on the device, or nobody answered in time.".into();
    }
    if name.contains("AuthenticationRejected") {
        return "The pairing was declined.".into();
    }
    if name.contains("AuthenticationTimeout") {
        return "The device didn't answer in time. Put it in pairing mode and try again.".into();
    }
    if name.contains("ConnectionAttemptFailed") || ["page-timeout", "Host is down", "le-connection-abort"].iter().any(|m| message.contains(m)) {
        return "Couldn't reach it. Make sure it's switched on and nearby.".into();
    }
    if message.contains("profile-unavailable") {
        return "It paired, but nothing here can use it. For headphones and speakers, PipeWire's Bluetooth support has to be installed (wireplumber with libspa-bluetooth).".into();
    }
    if ["rfkill", "Not Powered", "NotReady"].iter().any(|m| both.contains(m)) {
        return "Bluetooth is switched off or blocked — airplane mode, or the laptop's radio key.".into();
    }
    if name.contains("InProgress") {
        return "Already working on it.".into();
    }
    if name.contains("DoesNotExist") {
        return "That device is gone — scan again.".into();
    }
    if message.is_empty() {
        name.into()
    } else {
        message.into()
    }
}

impl Bt {
    /// While the Bluetooth pane is up: the state, and looking for devices.
    pub fn watch(&mut self, d: &mut Daemon, on: bool) {
        if self.watching == on {
            return;
        }
        self.watching = on;
        if on {
            d.send(json!({ "cmd": "bt-hello" }));
        }
        self.sync_scan(d);
    }

    fn sync_scan(&mut self, d: &mut Daemon) {
        if !self.powered {
            return;
        }
        if self.watching != self.discovering {
            d.send(json!({ "cmd": "bt-scan", "on": self.watching }));
        }
    }

    pub fn event(&mut self, d: &mut Daemon, ev: &Value) -> bool {
        match ev["ev"].as_str() {
            Some("ready") => {
                self.live = ev["modules"]["agent"] == true;
                true
            }
            Some("bt") => {
                self.live = true;
                self.available = ev["available"] == true;
                let a = &ev["adapter"];
                let was_powered = self.powered;
                self.powered = a["powered"] == true;
                self.discoverable = a["discoverable"] == true;
                self.discovering = a["discovering"] == true;
                self.controller = a["name"].as_str().unwrap_or("").to_string();
                let mut out: Vec<Dev> = ev["devices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|v| {
                        let mac = v["mac"].as_str().unwrap_or("").to_string();
                        Dev {
                            name: v["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(&mac).to_string(),
                            mac,
                            named: v["named"] == true,
                            kind: v["icon"].as_str().unwrap_or("").to_string(),
                            connected: v["connected"] == true,
                            paired: v["paired"] == true,
                            battery: v["battery"].as_i64().unwrap_or(-1),
                            trusted: v["trusted"] == true,
                            blocked: v["blocked"] == true,
                            can_wake: v["canWake"] == true,
                            wake: v["wakeAllowed"] == true,
                        }
                    })
                    .collect();
                let now = std::time::Instant::now();
                for dv in &out {
                    self.last_seen.insert(dv.mac.clone(), now);
                    if !self.first_seen.contains_key(&dv.mac) {
                        self.seen_count += 1;
                        self.first_seen.insert(dv.mac.clone(), self.seen_count);
                    }
                }
                // Nearby devices that dropped out of the report a moment ago stay (searching sees
                // them come and go); paired ones are always reported, so a missing one was removed.
                for old in &self.devices {
                    if !old.paired && !out.iter().any(|x| x.mac == old.mac) && self.last_seen.get(&old.mac).is_some_and(|t| now.duration_since(*t) < KEEP_GONE) {
                        out.push(old.clone());
                    }
                }
                let order = |dv: &Dev| self.first_seen.get(&dv.mac).copied().unwrap_or(u64::MAX);
                out.sort_by(|x, y| {
                    (y.connected, y.paired).cmp(&(x.connected, x.paired)).then_with(|| if x.paired { x.name.cmp(&y.name) } else { order(x).cmp(&order(y)) })
                });
                let changed = out != self.devices;
                self.devices = out;
                if self.powered && !was_powered {
                    self.sync_scan(d);
                }
                // Only a change anyone can see is drawn (signal strength alone changes nothing here).
                changed || self.powered != was_powered
            }
            Some("bt-busy") => {
                let mac = ev["mac"].as_str().unwrap_or("").to_string();
                if !mac.is_empty() {
                    self.busy.insert(mac.clone(), ev["op"].as_str().unwrap_or("").to_string());
                    self.errors.remove(&mac);
                }
                true
            }
            Some("bt-done") => {
                let mac = ev["mac"].as_str().unwrap_or("").to_string();
                self.busy.remove(&mac);
                // Pairing stops the search; with the pane open, it picks up again.
                if self.busy.is_empty() {
                    self.discovering = false;
                    self.sync_scan(d);
                }
                if self.display.as_ref().is_some_and(|x| x["mac"] == mac.as_str()) {
                    self.display = None;
                }
                if self.request.as_ref().is_some_and(|x| x["mac"] == mac.as_str()) {
                    self.request = None;
                }
                true
            }
            Some("bt-error") => {
                let e = ev["error"].as_str().unwrap_or("");
                if e.contains("AlreadyExists") || e.contains("AlreadyConnected") {
                    return false;
                }
                if let Some(mac) = ev["mac"].as_str() {
                    self.errors.insert(mac.to_string(), explain(e, ev["message"].as_str().unwrap_or("")));
                }
                true
            }
            Some("bt-request") => {
                self.request = Some(ev.clone());
                true
            }
            Some("bt-display") => {
                self.display = Some(ev.clone());
                true
            }
            Some("bt-cancel") => {
                self.request = None;
                self.display = None;
                true
            }
            Some("exited") => {
                self.request = None;
                self.display = None;
                self.busy.clear();
                self.live = false;
                true
            }
            _ => false,
        }
    }

    pub fn answer(&mut self, d: &mut Daemon, accept: bool, value: &str) {
        let Some(r) = self.request.take() else { return };
        d.send(json!({ "cmd": "bt-reply", "id": r["id"], "accept": accept, "value": value }));
    }
    pub fn set_powered(&mut self, d: &mut Daemon, on: bool) {
        self.powered = on;
        d.send(json!({ "cmd": "bt-power", "on": on }));
    }
    pub fn set_discoverable(&mut self, d: &mut Daemon, on: bool) {
        self.discoverable = on;
        d.send(json!({ "cmd": "bt-discoverable", "on": on }));
    }
    pub fn scan(&mut self, d: &mut Daemon) {
        if self.powered {
            d.send(json!({ "cmd": "bt-scan", "on": true }));
        }
    }
    pub fn pair(&mut self, d: &mut Daemon, mac: &str) {
        self.errors.remove(mac);
        d.send(json!({ "cmd": "bt-pair", "mac": mac }));
    }
    pub fn cancel_pairing(&mut self, d: &mut Daemon, mac: &str) {
        if self.request.as_ref().is_some_and(|r| r["mac"] == mac) {
            self.answer(d, false, "");
        }
        d.send(json!({ "cmd": "bt-cancel", "mac": mac }));
    }
    pub fn remove(&mut self, d: &mut Daemon, mac: &str) {
        self.errors.remove(mac);
        d.send(json!({ "cmd": "bt-remove", "mac": mac }));
    }
    pub fn connect(&mut self, d: &mut Daemon, mac: &str) {
        self.errors.remove(mac);
        d.send(json!({ "cmd": "bt-connect", "mac": mac }));
    }
    pub fn disconnect(&mut self, d: &mut Daemon, mac: &str) {
        self.errors.remove(mac);
        d.send(json!({ "cmd": "bt-disconnect", "mac": mac }));
    }

    fn pol(&mut self) -> &mut Policy {
        self.policy.get_or_insert_with(Policy::load)
    }
    pub fn set_auto(&mut self, d: &mut Daemon, mac: &str, i: i32) {
        self.pol().set_auto(mac, i);
        self.pol().save();
        // Connecting by itself needs the device to be let in when it comes back on its own too.
        if i >= 1 && self.devices.iter().any(|x| x.mac.eq_ignore_ascii_case(mac) && !x.trusted) {
            self.flag(d, "bt-trust", mac, true);
        }
    }
    pub fn set_power_mode(&mut self, i: i32) {
        self.pol().set_power_index(i);
        self.pol().save();
    }
    pub fn set_wake_reconnect(&mut self, on: bool) {
        self.pol().wake = on;
        self.pol().save();
    }
    pub fn set_retry(&mut self, i: i32) {
        self.pol().retry_mins = RETRY.get(i as usize).copied().unwrap_or(5);
        self.pol().save();
    }
    /// bt-trust, bt-block or bt-wake. The device's row shows it at once; BlueZ's word follows.
    pub fn flag(&mut self, dm: &mut Daemon, cmd: &str, mac: &str, on: bool) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.mac.eq_ignore_ascii_case(mac)) {
            match cmd {
                "bt-trust" => d.trusted = on,
                "bt-block" => d.blocked = on,
                _ => d.wake = on,
            }
        }
        self.errors.remove(mac);
        dm.send(json!({ "cmd": cmd, "mac": mac, "on": on }));
    }

    pub fn publish(&self, ui: &AppWindow) {
        let pol = self.policy.clone().unwrap_or_else(Policy::load);
        b_policy(ui, &pol);
        let b = ui.global::<Blue>();
        b.set_available(self.available);
        b.set_live(self.live);
        b.set_powered(self.powered);
        b.set_discoverable(self.discoverable);
        b.set_discovering(self.discovering);
        let connected: Vec<&str> = self.devices.iter().filter(|d| d.connected).map(|d| d.name.as_str()).collect();
        b.set_sub(
            if !self.powered {
                "Turn it on to use or add devices".to_string()
            } else if !connected.is_empty() {
                format!("Connected to {}", connected.join(", "))
            } else if !self.controller.is_empty() {
                format!("Shows up as \u{201c}{}\u{201d}", self.controller)
            } else {
                String::new()
            }
            .into(),
        );
        let row = |d: &Dev, paired: bool| {
            let op = self.busy.get(&d.mac).cloned().unwrap_or_default();
            let err = self.errors.get(&d.mac).cloned().unwrap_or_default();
            let sub = if paired {
                match op.as_str() {
                    "connect" => "Connecting…".to_string(),
                    "disconnect" => "Disconnecting…".into(),
                    "pair" => "Pairing…".into(),
                    _ if !err.is_empty() => "Didn't connect — see below".into(),
                    _ if d.blocked => "Blocked — it can't connect".into(),
                    _ => [
                        if d.connected { "Connected".to_string() } else if pol.auto_index(&d.mac) == 0 { "Not connected · only when you ask".into() } else { "Not connected".into() },
                        if d.battery >= 0 { format!("Battery {}%", d.battery) } else { String::new() },
                        kind_label(&d.kind).to_string(),
                    ]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                }
            } else if !op.is_empty() {
                "Pairing…".into()
            } else if !err.is_empty() {
                "Didn't pair — see below".into()
            } else {
                kind_label(&d.kind).into()
            };
            BtDev {
                mac: d.mac.clone().into(),
                name: d.name.clone().into(),
                glyph: glyph(&d.kind).into(),
                connected: d.connected,
                sub: sub.into(),
                busy: !op.is_empty(),
                err: if op.is_empty() { err.into() } else { SharedString::new() },
                menu: self.menu_mac == d.mac,
                auto: pol.auto_index(&d.mac),
                trusted: d.trusted,
                blocked: d.blocked,
                can_wake: d.can_wake,
                wake: d.wake,
            }
        };
        let paired: Vec<BtDev> = self.devices.iter().filter(|d| d.paired).map(|d| row(d, true)).collect();
        let nearby: Vec<BtDev> = self.devices.iter().filter(|d| !d.paired && d.named).map(|d| row(d, false)).collect();
        sync_rows(&self.paired_rows, paired);
        sync_rows(&self.nearby_rows, nearby);
        b.set_paired(ModelRc::from(self.paired_rows.clone()));
        b.set_nearby(ModelRc::from(self.nearby_rows.clone()));
        b.set_unnamed(self.devices.iter().filter(|d| !d.paired && !d.named).count() as i32);
        // The question at the top.
        let (title, line, code, kind, ask) = match (&self.request, &self.display) {
            (Some(r), _) => {
                let name = r["name"].as_str().unwrap_or("");
                let k = r["kind"].as_str().unwrap_or("");
                (
                    match k {
                        "confirm" => format!("Pair with {name}?"),
                        "pin" => format!("Enter the PIN for {name}"),
                        "passkey" => format!("Enter the code shown on {name}"),
                        "authorize" => format!("{name} wants to pair with this computer"),
                        "service" => format!("{name} wants to connect"),
                        _ => String::new(),
                    },
                    match k {
                        "confirm" => "Make sure the device shows the same code, then pair.",
                        "pin" => "Often 0000 or 1234 — or the one in its manual or on its screen.",
                        "passkey" => "Six digits, shown on the device's screen.",
                        "authorize" | "service" => "Allow it only if you started this from the device.",
                        _ => "",
                    }
                    .to_string(),
                    if k == "confirm" { r["passkey"].as_str().map(str::to_string).unwrap_or_else(|| r["passkey"].to_string()) } else { String::new() },
                    k.to_string(),
                    true,
                )
            }
            (None, Some(dp)) => (
                format!("Type this code on {}", dp["name"].as_str().unwrap_or("")),
                format!("Then press Enter on {}.", if dp["kind"] == "pin" { "it" } else { "the keyboard" }),
                dp["code"].as_str().map(str::to_string).unwrap_or_else(|| dp["code"].to_string()),
                "display".to_string(),
                false,
            ),
            _ => (String::new(), String::new(), String::new(), String::new(), false),
        };
        b.set_q_title(title.into());
        b.set_q_line(line.into());
        let code = code.trim_matches('"').to_string();
        b.set_q_len(code.chars().count() as i32);
        b.set_q_code(code.into());
        b.set_q_kind(kind.into());
        b.set_q_ask(ask);
        b.set_q_entered(self.display.as_ref().and_then(|d| d["entered"].as_i64()).map(|v| v as i32).unwrap_or(-1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_round_trips_in_the_daemons_shape() {
        let mut p = Policy::default();
        p.set_auto("aa:bb:cc", 2);
        p.set_auto("DD", 0);
        p.set_auto("EE", 1);
        p.set_power_index(1);
        p.retry_mins = RETRY[4];
        let v = p.to_json();
        assert_eq!(v["devices"]["AA:BB:CC"]["auto"], "always");
        assert_eq!(v["devices"]["DD"]["auto"], "off");
        assert!(v["devices"].get("EE").is_none(), "the default isn't written");
        assert_eq!(v["power"], "on");
        assert_eq!(v["retryMins"], -1);
        let back = Policy::parse(&v);
        assert_eq!(back, p);
        assert_eq!((back.auto_index("aa:bb:cc"), back.auto_index("dd"), back.auto_index("zz")), (2, 0, 1));
        assert_eq!(back.retry_index(), 4);
    }
}
