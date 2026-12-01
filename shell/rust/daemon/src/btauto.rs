//! Automatic Bluetooth connections, the computer's side of them.
//!
//! BlueZ's Trusted only lets a device connect when the device starts it. This is the computer reaching out:
//! when Bluetooth comes on, when you log in, when the computer wakes, and (for devices set so) again and
//! again for a while after a device drops. One attempt at a time, so the radio is not tied up.
//!
//! What to do is in ~/.config/hyprshell/bluetooth.json, written by Settings → Bluetooth and read here each
//! time it is needed (Settings runs its own daemon, so there is no command to tell this one):
//!
//!   { "power": "remember" | "on" | "off",     Bluetooth at login
//!     "wake": true,                           reconnect after the computer wakes
//!     "retryMins": 5,                         a device that drops: keep trying this long (0 never, -1 always)
//!     "devices": { "AA:BB:…": { "auto": "off" | "on" | "always" } } }
//!
//! A device's "auto": off, never by itself; on (the default), at the moments above; always, those and
//! also after it drops. A device you disconnect is left alone until it connects again.

use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Auto {
    Off,
    On,
    Always,
}

impl Auto {
    fn from(s: &str) -> Auto {
        match s {
            "off" => Auto::Off,
            "always" => Auto::Always,
            _ => Auto::On,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Policy {
    pub power: String,
    pub wake: bool,
    /// Minutes; 0 not at all, negative until it is back.
    pub retry_mins: i64,
    pub devices: HashMap<String, Auto>,
}

impl Default for Policy {
    fn default() -> Self {
        Policy { power: "remember".into(), wake: true, retry_mins: 5, devices: HashMap::new() }
    }
}

impl Policy {
    pub fn parse(v: &Value) -> Policy {
        let d = Policy::default();
        Policy {
            power: v["power"].as_str().filter(|s| ["remember", "on", "off"].contains(s)).map(str::to_string).unwrap_or(d.power),
            wake: v["wake"].as_bool().unwrap_or(d.wake),
            retry_mins: v["retryMins"].as_i64().unwrap_or(d.retry_mins),
            devices: v["devices"]
                .as_object()
                .map(|o| o.iter().map(|(k, x)| (k.to_uppercase(), Auto::from(x["auto"].as_str().unwrap_or("on")))).collect())
                .unwrap_or_default(),
        }
    }
    pub fn load() -> Policy {
        std::fs::read_to_string(config_path()).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).map(|v| Policy::parse(&v)).unwrap_or_default()
    }
    pub fn auto(&self, mac: &str) -> Auto {
        self.devices.get(&mac.to_uppercase()).copied().unwrap_or(Auto::On)
    }
}

fn env_dir(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(fallback))
}
pub fn config_path() -> PathBuf {
    env_dir("XDG_CONFIG_HOME", ".config").join("hyprshell/bluetooth.json")
}
/// Whether Bluetooth was last on, for "remember".
pub fn power_path() -> PathBuf {
    env_dir("XDG_STATE_HOME", ".local/state").join("hyprshell/bluetooth-power")
}
/// Made once the login's power setting is applied, so a shell restart doesn't apply it again.
pub fn session_mark() -> PathBuf {
    env_dir("XDG_RUNTIME_DIR", ".cache").join("hyprshell-bt-session")
}

/// Devices you disconnected (in the shell or in Settings, whose daemon is another process): not chased until
/// they connect again. A file in the runtime directory, so it is gone at the next login.
pub fn left_alone_path() -> PathBuf {
    env_dir("XDG_RUNTIME_DIR", ".cache").join("hyprshell-bt-left-alone")
}
pub fn left_alone() -> std::collections::HashSet<String> {
    std::fs::read_to_string(left_alone_path()).unwrap_or_default().lines().map(|l| l.trim().to_uppercase()).filter(|l| !l.is_empty()).collect()
}
pub fn set_left_alone(mac: &str, on: bool) {
    let mac = mac.to_uppercase();
    let mut set = left_alone();
    if set.contains(&mac) == on {
        return;
    }
    if on {
        set.insert(mac);
    } else {
        set.remove(&mac);
    }
    let mut v: Vec<String> = set.into_iter().collect();
    v.sort();
    let _ = std::fs::write(left_alone_path(), v.join("\n"));
}

/// A paired device, as the plan sees it.
#[derive(Clone, Debug)]
pub struct Dev {
    pub mac: String,
    pub paired: bool,
    pub connected: bool,
    pub blocked: bool,
}

#[derive(Clone, Debug)]
struct Job {
    due: Instant,
    tries: u32,
    /// After a drop: tried until then (None: until it is back).
    until: Option<Instant>,
    dropped: bool,
}

/// Who to try, and when.
#[derive(Default, Debug)]
pub struct Plan {
    jobs: HashMap<String, Job>,
}

/// Tries for a device at login, power-on or wake (it may simply be switched off).
const TRIGGER_TRIES: u32 = 2;
const TRIGGER_GAP: Duration = Duration::from_secs(20);

impl Plan {
    /// Bluetooth came on, the session began, or the computer woke: every paired device that may be.
    pub fn trigger(&mut self, devs: &[Dev], pol: &Policy, now: Instant, after: Duration, left_alone: &dyn Fn(&str) -> bool) {
        for d in devs {
            if !d.paired || d.connected || d.blocked || pol.auto(&d.mac) == Auto::Off || left_alone(&d.mac) {
                continue;
            }
            self.jobs.entry(d.mac.clone()).or_insert(Job { due: now + after, tries: 0, until: None, dropped: false });
        }
    }

    /// A device that was connected is not, and nobody here asked for that.
    pub fn dropped(&mut self, mac: &str, pol: &Policy, now: Instant) {
        if pol.auto(mac) != Auto::Always || pol.retry_mins == 0 {
            return;
        }
        let until = (pol.retry_mins > 0).then(|| now + Duration::from_secs(pol.retry_mins as u64 * 60));
        self.jobs.insert(mac.to_string(), Job { due: now + Duration::from_secs(3), tries: 0, until, dropped: true });
    }

    /// The device to try now, if one is due.
    pub fn take_due(&mut self, now: Instant) -> Option<String> {
        let mac = self.jobs.iter().filter(|(_, j)| j.due <= now).min_by_key(|(_, j)| j.due).map(|(m, _)| m.clone())?;
        // Not due again until it has been answered.
        if let Some(j) = self.jobs.get_mut(&mac) {
            j.due = now + Duration::from_secs(3600);
        }
        Some(mac)
    }

    /// How a try went.
    pub fn result(&mut self, mac: &str, ok: bool, now: Instant) {
        if ok {
            self.jobs.remove(mac);
            return;
        }
        let Some(j) = self.jobs.get_mut(mac) else { return };
        j.tries += 1;
        if j.dropped {
            if j.until.is_some_and(|u| now >= u) {
                self.jobs.remove(mac);
                return;
            }
            // 5 s, 10, 20, 40, then each minute.
            j.due = now + Duration::from_secs((5u64 << j.tries.saturating_sub(1).min(4)).min(60));
        } else if j.tries >= TRIGGER_TRIES {
            self.jobs.remove(mac);
        } else {
            j.due = now + TRIGGER_GAP;
        }
    }

    pub fn forget(&mut self, mac: &str) {
        self.jobs.remove(mac);
    }
    pub fn clear(&mut self) {
        self.jobs.clear();
    }
    /// Devices no longer set to be tried (Settings changed) are dropped from the plan.
    pub fn prune(&mut self, pol: &Policy) {
        self.jobs.retain(|m, j| match pol.auto(m) {
            Auto::Off => false,
            Auto::On => !j.dropped,
            Auto::Always => true,
        });
    }
    pub fn next_wait(&self, now: Instant) -> Option<Duration> {
        self.jobs.values().map(|j| j.due.saturating_duration_since(now)).min()
    }
    pub fn has(&self, mac: &str) -> bool {
        self.jobs.contains_key(mac)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dev(mac: &str, connected: bool) -> Dev {
        Dev { mac: mac.into(), paired: true, connected, blocked: false }
    }

    #[test]
    fn policy_reads_and_defaults() {
        let p = Policy::parse(&json!({ "power": "on", "retryMins": -1, "devices": { "aa:bb": { "auto": "always" }, "CC": { "auto": "off" } } }));
        assert_eq!(p.power, "on");
        assert!(p.wake);
        assert_eq!(p.auto("AA:BB"), Auto::Always);
        assert_eq!(p.auto("cc"), Auto::Off);
        assert_eq!(p.auto("DD"), Auto::On);
        assert_eq!(Policy::parse(&json!({ "power": "sometimes" })).power, "remember");
    }

    #[test]
    fn trigger_tries_twice_and_skips_what_it_should() {
        let p = Policy::parse(&json!({ "devices": { "OFF": { "auto": "off" } } }));
        let t = Instant::now();
        let mut plan = Plan::default();
        let mut b = dev("B", false);
        b.blocked = true;
        plan.trigger(&[dev("A", false), dev("C", true), dev("OFF", false), b, dev("LEFT", false)], &p, t, Duration::ZERO, &|m| m == "LEFT");
        assert!(plan.has("A") && !plan.has("C") && !plan.has("OFF") && !plan.has("B") && !plan.has("LEFT"));
        assert_eq!(plan.take_due(t).as_deref(), Some("A"));
        assert_eq!(plan.take_due(t), None);
        plan.result("A", false, t);
        assert_eq!(plan.take_due(t + TRIGGER_GAP).as_deref(), Some("A"));
        plan.result("A", false, t + TRIGGER_GAP);
        assert!(!plan.has("A"));
    }

    #[test]
    fn drops_retry_with_backoff_until_the_time_is_up() {
        let p = Policy::parse(&json!({ "retryMins": 1, "devices": { "A": { "auto": "always" }, "B": { "auto": "on" } } }));
        let t = Instant::now();
        let mut plan = Plan::default();
        plan.dropped("B", &p, t);
        assert!(!plan.has("B"), "only 'always' devices are chased after a drop");
        plan.dropped("A", &p, t);
        assert_eq!(plan.take_due(t), None);
        let t1 = t + Duration::from_secs(3);
        assert_eq!(plan.take_due(t1).as_deref(), Some("A"));
        plan.result("A", false, t1);
        assert_eq!(plan.next_wait(t1), Some(Duration::from_secs(5)));
        plan.result("A", false, t1);
        assert_eq!(plan.next_wait(t1), Some(Duration::from_secs(10)));
        plan.result("A", false, t + Duration::from_secs(61));
        assert!(!plan.has("A"));
        plan.dropped("A", &p, t);
        plan.result("A", true, t);
        assert!(!plan.has("A"));
    }

    #[test]
    fn settings_changes_prune_the_plan() {
        let t = Instant::now();
        let mut plan = Plan::default();
        let always = Policy::parse(&json!({ "devices": { "A": { "auto": "always" } } }));
        plan.dropped("A", &always, t);
        plan.trigger(&[dev("B", false)], &always, t, Duration::ZERO, &|_| false);
        plan.prune(&Policy::parse(&json!({ "devices": { "A": { "auto": "on" }, "B": { "auto": "off" } } })));
        assert!(!plan.has("A") && !plan.has("B"));
    }
}
