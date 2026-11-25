//! The time zone, kept right. Two jobs on one background thread:
//!
//! * whenever /etc/localtime points somewhere new (Settings, timedatectl,
//!   anything), `tzset()` so the clock, calendar and lock screen — which
//!   all use localtime_r — follow at once instead of at the next restart;
//! * when theme.json's `tzAuto` is on, look the zone up from the public
//!   address after the network changes (and every 15 minutes), and set it
//!   through systemd-timedated, which polkit allows for the active session.
//!
//! The network is told apart by its default routes and gateways; a new
//! Wi-Fi, a cable, or a VPN changes them. Nothing is sent when `tzAuto` is
//! off.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

extern "C" {
    fn tzset();
}

fn auto_on() -> bool {
    std::fs::read_to_string(crate::theme::path())
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v["tzAuto"].as_bool())
        .unwrap_or(false)
}

fn zone_link() -> String {
    std::fs::read_link("/etc/localtime").map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

fn network_print() -> String {
    std::fs::read_to_string("/proc/net/route")
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter(|l| l.split_whitespace().nth(1) == Some("00000000"))
        .map(|l| l.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn get(url: &str) -> Option<String> {
    let o = Command::new("curl").args(["-fsS", "-m", "8", url]).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// An IANA name only if this machine has the zone.
fn valid(z: &str) -> bool {
    !z.is_empty() && z.len() < 64 && !z.contains("..") && z.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c)) && std::path::Path::new("/usr/share/zoneinfo").join(z).is_file()
}

fn lookup() -> Option<String> {
    let tries: [(&str, fn(&str) -> String); 3] = [
        ("http://ip-api.com/line/?fields=timezone", |s| s.to_string()),
        ("https://ipapi.co/timezone", |s| s.to_string()),
        ("https://worldtimeapi.org/api/ip", |s| {
            serde_json::from_str::<serde_json::Value>(s).ok().and_then(|v| v["timezone"].as_str().map(String::from)).unwrap_or_default()
        }),
    ];
    tries.iter().find_map(|(u, f)| get(u).map(|b| f(&b)).filter(|z| valid(z)))
}

fn current_zone() -> String {
    zone_link().rsplit("/zoneinfo/").next().unwrap_or("").to_string()
}

pub fn start() {
    std::thread::spawn(|| {
        let mut link = zone_link();
        let mut net = String::new();
        let mut last = Instant::now() - Duration::from_secs(3600);
        let mut pending: Option<Instant> = Some(Instant::now() + Duration::from_secs(8));
        let mut was_on = false;
        loop {
            std::thread::sleep(Duration::from_secs(3));
            let now_link = zone_link();
            if now_link != link {
                link = now_link;
                // SAFETY: tzset only rereads TZ and /etc/localtime.
                unsafe { tzset() };
            }
            let on = auto_on();
            if on && !was_on {
                pending = Some(Instant::now());
            }
            was_on = on;
            let n = network_print();
            if n != net {
                net = n;
                // A little after the link comes up the address is usable.
                pending = Some(Instant::now() + Duration::from_secs(6));
            }
            if last.elapsed() > Duration::from_secs(900) && pending.is_none() {
                pending = Some(Instant::now());
            }
            let Some(at) = pending else { continue };
            if Instant::now() < at {
                continue;
            }
            pending = None;
            if net.is_empty() || !auto_on() {
                continue;
            }
            last = Instant::now();
            let Some(zone) = lookup() else { continue };
            if zone != current_zone() {
                let _ = Command::new("timedatectl").args(["set-timezone", &zone]).stdout(Stdio::null()).stderr(Stdio::null()).status();
                let _ = Command::new("notify-send").args(["-a", "Date & time", "-i", "preferences-system-time", "Time zone changed", &zone]).status();
            }
        }
    });
}
