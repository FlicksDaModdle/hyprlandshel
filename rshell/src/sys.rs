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
        let charging = matches!(status.trim(), "Charging" | "Full");
        return Some(Battery { percent, charging });
    }
    None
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
