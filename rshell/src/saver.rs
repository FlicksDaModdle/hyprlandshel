//! Battery saver (it was the QML shell's PowerSaver service): the expensive, decorative parts of
//! the desktop switched off while it is on — on battery, below a charge, always, or never, as
//! Settings → Power says. What it can do, each its own setting:
//!
//!   blur        Hyprland's blur behind translucent windows and the shell's panels, the costliest
//!               thing the compositor draws
//!   shadows     the soft shadow under every window
//!   opacity     inactive windows drawn fully opaque, which also lets a fullscreen app be scanned
//!               straight out
//!   animations  Hyprland's own window animations
//!   still       the shell's own transitions made instant (theme::set_calm)
//!   profile     the power profile put on "power-saver", and put back afterwards
//!
//! The compositor's own values are read before anything is changed and are what it gets back, so
//! whatever hyprland.lua (or you) set is restored, not an idea of the defaults here.

use crate::{hypr, sys};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Want {
    pub blur: bool,
    pub shadows: bool,
    pub opacity: bool,
    pub animations: bool,
}

#[derive(Clone, Copy)]
struct Original {
    blur: bool,
    shadows: bool,
    opacity: f64,
    animations: bool,
}

pub struct Saver {
    original: Option<Original>,
    applied: Want,
    profile_before: Option<String>,
    was_calm: bool,
}

/// Is it on: on battery, below a charge on battery, always, or never.
pub fn active(raw: &Value, on_battery: bool, percent: i32) -> bool {
    match raw["saverMode"].as_str().unwrap_or("battery") {
        "always" => true,
        "never" => false,
        "low" => on_battery && percent as f64 <= raw["saverBelow"].as_f64().unwrap_or(20.0),
        _ => on_battery,
    }
}

/// What should be off right now.
pub fn want(raw: &Value, active: bool) -> Want {
    let on = |k: &str, d: bool| active && raw[k].as_bool().unwrap_or(d);
    Want { blur: on("saverBlur", true), shadows: on("saverShadows", true), opacity: on("saverOpacity", true), animations: on("saverAnimations", false) }
}

/// A line for Settings to say what it is doing.
pub fn summary(raw: &Value, active: bool) -> String {
    let below = raw["saverBelow"].as_f64().unwrap_or(20.0);
    if !active {
        return match raw["saverMode"].as_str().unwrap_or("battery") {
            "never" => "Off".into(),
            "always" => "On".into(),
            "low" => format!("Comes on below {below}% on battery"),
            _ => "Comes on when you unplug".into(),
        };
    }
    let flag = |k: &str, d: bool| raw[k].as_bool().unwrap_or(d);
    let what: Vec<&str> = [
        (flag("saverBlur", true), "blur"),
        (flag("saverShadows", true), "shadows"),
        (flag("saverOpacity", true), "see-through windows"),
        (flag("saverAnimations", false), "window animations"),
        (flag("saverStill", false), "shell motion"),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .map(|(_, n)| *n)
    .collect();
    let mut s = "On".to_string();
    if !what.is_empty() {
        s += &format!(" — no {}", what.join(", "));
    }
    if flag("saverProfile", false) {
        s += if what.is_empty() { " — power saver profile" } else { "; power saver profile" };
    }
    s
}

fn get_option(name: &str) -> Option<Value> {
    let out = std::process::Command::new("hyprctl").args(["-j", "getoption", name]).output().ok()?;
    serde_json::from_slice(&out.stdout).ok()
}

fn number(v: &Option<Value>, fallback: f64) -> f64 {
    let Some(v) = v else { return fallback };
    if let Some(i) = v["int"].as_i64() {
        i as f64
    } else if let Some(f) = v["float"].as_f64() {
        f
    } else if let Some(b) = v["bool"].as_bool() {
        b as i32 as f64
    } else {
        fallback
    }
}

impl Saver {
    pub fn new() -> Saver {
        Saver { original: None, applied: Want::default(), profile_before: None, was_calm: false }
    }

    /// A reload puts hyprland.lua's values back underneath: start over from those.
    pub fn reloaded(&mut self) {
        self.original = None;
        self.applied = Want::default();
    }

    /// Looked at every second: works out whether it is on and sets the compositor, the power
    /// profile and the shell's calm to match. True when the shell's own calm changed, so the look
    /// is to be read again.
    pub fn tick(&mut self, raw: &Value) -> bool {
        let (on_battery, percent) = sys::power();
        let is_active = active(raw, on_battery, percent);
        let w = want(raw, is_active);
        self.sync_compositor(w);
        self.sync_profile(is_active && raw["saverProfile"].as_bool().unwrap_or(false));
        let calm = is_active && raw["saverStill"].as_bool().unwrap_or(false);
        crate::theme::set_calm(calm);
        let changed = calm != self.was_calm;
        self.was_calm = calm;
        changed
    }

    fn sync_compositor(&mut self, w: Want) {
        let any = w.blur || w.shadows || w.opacity || w.animations;
        if any && self.original.is_none() {
            self.original = Some(Original {
                blur: number(&get_option("decoration:blur:enabled"), 1.0) != 0.0,
                shadows: number(&get_option("decoration:shadow:enabled"), 1.0) != 0.0,
                opacity: number(&get_option("decoration:inactive_opacity"), 0.97),
                animations: number(&get_option("animations:enabled"), 1.0) != 0.0,
            });
        }
        let Some(o) = self.original else { return };
        if w == self.applied {
            if !any {
                self.original = None;
            }
            return;
        }
        let mut deco: Vec<String> = Vec::new();
        if w.blur != self.applied.blur {
            deco.push(format!("blur = {{ enabled = {} }}", if w.blur { false } else { o.blur }));
        }
        if w.shadows != self.applied.shadows {
            deco.push(format!("shadow = {{ enabled = {} }}", if w.shadows { false } else { o.shadows }));
        }
        if w.opacity != self.applied.opacity {
            deco.push(format!("inactive_opacity = {}", if w.opacity { 1.0 } else { o.opacity }));
        }
        let mut lua = String::from("hl.config({ ");
        if !deco.is_empty() {
            lua += &format!("decoration = {{ {} }}, ", deco.join(", "));
        }
        if w.animations != self.applied.animations {
            lua += &format!("animations = {{ enabled = {} }}, ", if w.animations { false } else { o.animations });
        }
        lua += "})";
        hypr::eval_lua(&lua);
        self.applied = w;
        // Everything is back as it was: forget it, so the next time reads the values fresh.
        if !any {
            self.original = None;
        }
    }

    /// Only put back if it is still the one set here: a profile picked by hand meanwhile is a
    /// decision, and stays.
    fn sync_profile(&mut self, wanted: bool) {
        let get = || std::process::Command::new("powerprofilesctl").arg("get").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let set = |p: &str| {
            let _ = std::process::Command::new("powerprofilesctl").args(["set", p]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        };
        if wanted {
            if self.profile_before.is_none() {
                let now = get();
                if !now.is_empty() && now != "power-saver" {
                    self.profile_before = Some(now);
                    set("power-saver");
                }
            }
        } else if let Some(before) = self.profile_before.take() {
            if get() == "power-saver" {
                set(&before);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn it_comes_on_as_the_mode_says() {
        let on = |mode: &str, batt: bool, pct: i32| active(&json!({ "saverMode": mode, "saverBelow": 25 }), batt, pct);
        assert!(on("battery", true, 90) && !on("battery", false, 90));
        assert!(on("always", false, 90) && !on("never", true, 5));
        assert!(on("low", true, 20) && !on("low", true, 60) && !on("low", false, 10));
    }

    #[test]
    fn only_the_chosen_things_go_off_and_only_while_it_is_on() {
        let raw = json!({ "saverBlur": true, "saverShadows": false, "saverOpacity": true, "saverAnimations": false });
        assert_eq!(want(&raw, true), Want { blur: true, shadows: false, opacity: true, animations: false });
        assert_eq!(want(&raw, false), Want::default());
    }

    #[test]
    fn the_summary_says_what_is_switched_off() {
        let raw = json!({ "saverMode": "battery", "saverBlur": true, "saverShadows": false, "saverOpacity": false, "saverAnimations": false, "saverStill": true, "saverProfile": true });
        assert_eq!(summary(&raw, true), "On — no blur, shell motion; power saver profile");
        assert_eq!(summary(&raw, false), "Comes on when you unplug");
    }
}
