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
/// An avatar or account colour from an address, as the Qt window picked it.
pub fn hue(key: &str) -> gpui::Hsla {
    let mut h: u32 = 0;
    for u in key.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(u as u32);
    }
    gpui::hsla((h % 360) as f32 / 360.0, 0.45, 0.55, 1.0)
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// When "later" is: the choices for snoozing and sending later, with the time (unix seconds).
pub fn later_choices(now: i64, tz: i64) -> Vec<(String, i64)> {
    let local = now + tz;
    let day = local.div_euclid(86400);
    let at = |d: i64, h: i64| d * 86400 + h * 3600 - tz;
    let weekday = (day + 4).rem_euclid(7); // 0 is Sunday
    let mut out = vec![];
    let later = (local + 3 * 3600).div_euclid(3600) * 3600;
    if later.div_euclid(86400) == day && (later.rem_euclid(86400) / 3600) < 21 {
        out.push(("Later today".to_string(), later - tz));
    }
    out.push(("Tomorrow morning".to_string(), at(day + 1, 8)));
    out.push(("Tomorrow afternoon".to_string(), at(day + 1, 13)));
    if (1..=4).contains(&weekday) {
        out.push(("This weekend".to_string(), at(day + (6 - weekday), 9)));
    }
    let ahead = (8 - weekday) % 7;
    out.push(("Next week".to_string(), at(day + if ahead == 0 { 7 } else { ahead }, 8)));
    out
}

/// "2026-10-07 14:30" (or with a T) as unix seconds.
pub fn parse_when(text: &str, tz: i64) -> Option<i64> {
    let t = text.trim().replace('T', " ");
    let (d, h) = t.split_once(' ')?;
    let mut dp = d.split('-');
    let (y, m, dd): (i64, u32, u32) = (dp.next()?.parse().ok()?, dp.next()?.parse().ok()?, dp.next()?.parse().ok()?);
    let mut hp = h.trim().split(':');
    let (hh, mm): (i64, i64) = (hp.next()?.parse().ok()?, hp.next()?.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&dd) || !(0..24).contains(&hh) || !(0..60).contains(&mm) {
        return None;
    }
    Some(days_from_civil(y, m, dd) * 86400 + hh * 3600 + mm * 60 - tz)
}

const WEEKDAYS_LONG: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
const MONTHS_LONG: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "Monday 30 November 2026".
pub fn day_long(ts: i64, tz: i64) -> String {
    let d = (ts + tz).div_euclid(86400);
    let (y, m, day) = civil(d);
    format!("{} {day} {} {y}", WEEKDAYS_LONG[d.rem_euclid(7) as usize], MONTHS_LONG[m as usize - 1])
}

pub fn clock(ts: i64, tz: i64) -> String {
    hm(ts + tz)
}

/// How an invitation reads: the day and the hours, or all day.
pub fn event_when(start: i64, end: i64, all_day: bool, tz: i64) -> String {
    if all_day {
        return format!("{} · all day", day_long(start, tz));
    }
    let same = (start + tz).div_euclid(86400) == (end + tz).div_euclid(86400);
    if same {
        format!("{}, {} – {}", day_long(start, tz), clock(start, tz), clock(end, tz))
    } else {
        format!("{}, {} – {}, {}", day_long(start, tz), clock(start, tz), short_date(end, tz), clock(end, tz))
    }
}
