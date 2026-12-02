//! What the bar reads from the system directly: the battery, from /sys,
//! without a process or a D-Bus round trip.

use std::fs;

pub struct Battery {
    pub percent: i32,
    pub charging: bool,
}

pub fn battery() -> Option<Battery> {
    for e in fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let p = e.path();
        if fs::read_to_string(p.join("type")).ok()?.trim() != "Battery" {
            continue;
        }
        let percent = fs::read_to_string(p.join("capacity")).ok()?.trim().parse().ok()?;
        let status = fs::read_to_string(p.join("status")).unwrap_or_default();
        // "Not charging" is what a battery held at its charge limit says while the charger is in: plugged
        // in all the same (the bar showed it as if on battery).
        let charging = match status.trim() {
            "Charging" | "Full" => true,
            "Not charging" => mains_online(),
            _ => false,
        };
        return Some(Battery { percent, charging });
    }
    None
}

/// A mains supply (the charger) says it is online.
fn mains_online() -> bool {
    fs::read_dir("/sys/class/power_supply").ok().into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        fs::read_to_string(p.join("type")).unwrap_or_default().trim() == "Mains" && fs::read_to_string(p.join("online")).unwrap_or_default().trim() == "1"
    })
}

/// Is the machine running on its battery (no mains supply is online), and the charge.
pub fn power() -> (bool, i32) {
    let Some(b) = battery() else { return (false, 100) };
    let mut mains_online = false;
    if let Ok(dir) = fs::read_dir("/sys/class/power_supply") {
        for e in dir.flatten() {
            let p = e.path();
            if fs::read_to_string(p.join("type")).unwrap_or_default().trim() == "Mains" && fs::read_to_string(p.join("online")).unwrap_or_default().trim() == "1" {
                mains_online = true;
            }
        }
    }
    (!mains_online && !b.charging, b.percent)
}

/// Whether the computer is on mains power: a mains supply that says it is
/// online. A desktop with no battery and no such supply counts as on mains.
pub fn on_mains() -> bool {
    let Ok(dir) = fs::read_dir("/sys/class/power_supply") else { return true };
    let mut saw_mains = false;
    let mut saw_battery = false;
    for e in dir.flatten() {
        let p = e.path();
        match fs::read_to_string(p.join("type")).unwrap_or_default().trim() {
            "Mains" | "USB" => {
                saw_mains = true;
                if fs::read_to_string(p.join("online")).is_ok_and(|o| o.trim() == "1") {
                    return true;
                }
            }
            "Battery" => saw_battery = true,
            _ => {}
        }
    }
    // No mains supply listed: going by the battery, if there is one.
    if !saw_mains {
        return !saw_battery || battery().is_some_and(|b| b.charging);
    }
    false
}
