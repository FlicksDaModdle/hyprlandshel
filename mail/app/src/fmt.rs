//! Dates, sizes and names as the list and the reader show them.

use std::time::{SystemTime, UNIX_EPOCH};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Seconds east of UTC, as `date` says it.
pub fn tz_offset() -> i64 {
    std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|o| {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            let sign = if s.starts_with('-') { -1 } else { 1 };
            let n: i64 = s.trim_start_matches(['+', '-']).parse().ok()?;
            Some(sign * ((n / 100) * 3600 + (n % 100) * 60))
        })
        .unwrap_or(0)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn hm(local: i64) -> String {
    let s = local.rem_euclid(86400);
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

/// For the list: the time today, then Yesterday, the weekday, the day, the date.
pub fn short_date(ts: i64, tz: i64) -> String {
    let (l, n) = (ts + tz, now() + tz);
    let (d, today) = (l.div_euclid(86400), n.div_euclid(86400));
    match today - d {
        0 => hm(l),
        1 => "Yesterday".into(),
        2..=5 => DAYS[d.rem_euclid(7) as usize].into(),
        _ => {
            let ((y, m, day), (ny, _, _)) = (civil(d), civil(today));
            if y == ny { format!("{day} {}", MONTHS[m as usize - 1]) } else { format!("{day}/{m}/{:02}", y % 100) }
        }
    }
}

/// For the reader: "Mon 24 Nov 2026, 09:41".
pub fn long_date(ts: i64, tz: i64) -> String {
    let l = ts + tz;
    let d = l.div_euclid(86400);
    let (y, m, day) = civil(d);
    format!("{} {day} {} {y}, {}", DAYS[d.rem_euclid(7) as usize], MONTHS[m as usize - 1], hm(l))
}

pub fn size(n: i64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1_048_576 {
        format!("{} KB", (n as f64 / 1024.0).round() as i64)
    } else {
        format!("{:.1} MB", n as f64 / 1_048_576.0)
    }
}

pub fn initials(name: &str, email: &str) -> String {
    let src = if name.trim().is_empty() { email.split('@').next().unwrap_or("?") } else { name };
    let words: Vec<&str> = src.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    match words.len() {
        0 => "?".into(),
        1 => words[0].chars().next().unwrap().to_uppercase().to_string(),
        _ => format!("{}{}", words[0].chars().next().unwrap().to_uppercase(), words[words.len() - 1].chars().next().unwrap().to_uppercase()),
    }
}

/// A steady colour for a person: the same address, the same hue.
pub fn hue(key: &str) -> gpui::Hsla {
    let mut h: u32 = 2166136261;
    for b in key.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    gpui::hsla((h % 360) as f32 / 360.0, 0.45, 0.42, 1.0)
}
