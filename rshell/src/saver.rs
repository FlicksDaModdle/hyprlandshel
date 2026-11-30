//! Battery saver (services/PowerSaver.qml): the expensive, decorative parts
//! of the desktop switched off while it is on — on battery, below a charge,
//! always, or never, as Settings → Power says. Each its own setting:
//!
//!   blur        Hyprland's blur behind translucent windows and panels
//!   shadows     the soft shadow under every window
//!   opacity     inactive windows drawn fully opaque
//!   animations  Hyprland's own window animations
//!   still       the shell's own motion made instant (`calm`)
//!   profile     power-profiles-daemon put on power-saver, and put back
//!
//! Hyprland's own values are read before anything is changed, and are what
//! it gets back: whatever hyprland.lua (or you) set is restored, not this
//! file's idea of the defaults.

use serde_json::Value;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Want {
    pub blur: bool,
    pub shadows: bool,
    pub opacity: bool,
    pub animations: bool,
}

#[derive(Clone, Copy, Debug)]
struct Original {
    blur: bool,
    shadows: bool,
    opacity: f64,
    animations: bool,
}

#[derive(Default)]
pub struct Saver {
    original: Option<Original>,
    applied: Want,
    profile_before: Option<String>,
    profile_on: bool,
    /// The shell's own motion held still.
    pub calm: bool,
    active: bool,
}

/// Whether it should be on: the mode, the mains and the charge.
pub fn active(raw: &Value, on_mains: bool, charge: Option<i32>) -> bool {
    match raw["saverMode"].as_str().unwrap_or("battery") {
        "always" => true,
        "never" => false,
        "low" => !on_mains && charge.is_some_and(|c| c <= raw["saverBelow"].as_i64().unwrap_or(30) as i32),
        _ => !on_mains,
    }
}

/// What should be off right now.
pub fn wanted(raw: &Value, active: bool) -> Want {
    let on = |k: &str, d: bool| active && raw[k].as_bool().unwrap_or(d);
    Want { blur: on("saverBlur", true), shadows: on("saverShadows", true), opacity: on("saverOpacity", true), animations: on("saverAnimations", false) }
}

/// The Lua that takes the compositor from `applied` to `want`; None when
/// nothing changes.
fn lua(want: Want, applied: Want, o: Original) -> Option<String> {
    let mut deco = Vec::new();
    let mut top = Vec::new();
    if want.blur != applied.blur {
        deco.push(format!("blur = {{ enabled = {} }}", if want.blur { false } else { o.blur }));
    }
    if want.shadows != applied.shadows {
        deco.push(format!("shadow = {{ enabled = {} }}", if want.shadows { false } else { o.shadows }));
    }
    if want.opacity != applied.opacity {
        deco.push(format!("inactive_opacity = {}", if want.opacity { 1.0 } else { o.opacity }));
    }
    if !deco.is_empty() {
        top.push(format!("decoration = {{ {} }}", deco.join(", ")));
    }
    if want.animations != applied.animations {
        top.push(format!("animations = {{ enabled = {} }}", if want.animations { false } else { o.animations }));
    }
    (!top.is_empty()).then(|| format!("hl.config({{ {} }})", top.join(", ")))
}

/// Hyprland's current values, before anything here changes them; its
/// config's own values where it won't say.
fn read_original() -> Original {
    let get = |opt: &str| -> Option<f64> {
        let out = std::process::Command::new("hyprctl").args(["-j", "getoption", opt]).output().ok()?;
        let v: Value = serde_json::from_slice(&out.stdout).ok()?;
        v["int"].as_f64().or_else(|| v["float"].as_f64()).or_else(|| v["bool"].as_bool().map(|b| if b { 1.0 } else { 0.0 }))
    };
    Original {
        blur: get("decoration:blur:enabled").unwrap_or(1.0) != 0.0,
        shadows: get("decoration:shadow:enabled").unwrap_or(1.0) != 0.0,
        opacity: get("decoration:inactive_opacity").unwrap_or(0.97),
        animations: get("animations:enabled").unwrap_or(1.0) != 0.0,
    }
}

fn profile_now() -> Option<String> {
    let out = std::process::Command::new("powerprofilesctl").arg("get").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}
fn set_profile(p: &str) {
    let _ = std::process::Command::new("powerprofilesctl").args(["set", p]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}

impl Saver {
    /// Once a second, and on every theme read.
    pub fn sync(&mut self, raw: &Value, on_mains: bool, charge: Option<i32>) {
        let active = active(raw, on_mains, charge);
        let want = wanted(raw, active);
        let any = want != Want::default();
        if any && self.original.is_none() {
            self.original = Some(read_original());
        }
        if let Some(o) = self.original {
            if let Some(code) = lua(want, self.applied, o) {
                eprintln!("battery saver: {code}");
                crate::hypr::eval_lua(&code);
            }
            self.applied = want;
            // All back as it was: read afresh next time (hyprland.lua may
            // have been edited meanwhile).
            if !any {
                self.original = None;
            }
        }
        self.calm = active && raw["saverStill"].as_bool().unwrap_or(false);

        // The power profile: put back only if it is still the one set here;
        // one picked by hand meanwhile is a decision, and stays.
        let profile = active && raw["saverProfile"].as_bool().unwrap_or(false);
        if profile != self.profile_on {
            self.profile_on = profile;
            if profile {
                if let Some(now) = profile_now().filter(|p| p != "power-saver") {
                    set_profile("power-saver");
                    self.profile_before = Some(now);
                }
            } else if let Some(before) = self.profile_before.take() {
                if profile_now().as_deref() == Some("power-saver") {
                    set_profile(&before);
                }
            }
        }
        self.active = active;
    }

    /// Hyprland reloaded its config: its own values are underneath again.
    pub fn reloaded(&mut self) {
        self.original = None;
        self.applied = Want::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn when_it_is_on() {
        let raw = json!({});
        assert!(active(&raw, false, Some(80)));
        assert!(!active(&raw, true, Some(80)));
        let low = json!({ "saverMode": "low", "saverBelow": 20 });
        assert!(!active(&low, false, Some(50)));
        assert!(active(&low, false, Some(20)));
        assert!(!active(&low, true, Some(5)));
        assert!(active(&json!({ "saverMode": "always" }), true, None));
    }

    #[test]
    fn hyprland_gets_its_own_values_back() {
        let o = Original { blur: true, shadows: false, opacity: 0.9, animations: true };
        let on = Want { blur: true, shadows: true, opacity: true, animations: false };
        assert_eq!(lua(on, Want::default(), o).unwrap(), "hl.config({ decoration = { blur = { enabled = false }, shadow = { enabled = false }, inactive_opacity = 1 } })");
        assert_eq!(lua(Want::default(), on, o).unwrap(), "hl.config({ decoration = { blur = { enabled = true }, shadow = { enabled = false }, inactive_opacity = 0.9 } })");
        assert!(lua(on, on, o).is_none());
    }
}
