//! Human-readable local timestamp formatting for Trash and History dialogs
//! (`TrashDialog.svelte:61-69`, `HistoryDialog.svelte:68-79`).
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const MS_PER_SEC: i64 = 1000;
const SECS_PER_DAY: i64 = 86_400;

/// Current wall-clock time in Unix milliseconds.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Cached local UTC offset in seconds (computed once via `date +%z` on Unix, falling back to 0).
pub fn local_utc_offset_secs() -> i64 {
    static OFFSET: OnceLock<i64> = OnceLock::new();
    *OFFSET.get_or_init(|| {
        std::process::Command::new("date")
            .arg("+%z")
            .output()
            .ok()
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|s| parse_tz_offset(s.trim()))
            .unwrap_or(0)
    })
}

fn parse_tz_offset(s: &str) -> Option<i64> {
    let bytes = s.as_bytes();
    if bytes.len() < 5 {
        return None;
    }
    let sign = match bytes[0] {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return None,
    };
    let hours: i64 = s[1..3].parse().ok()?;
    let mins: i64 = s[3..5].parse().ok()?;
    Some(sign * (hours * 3600 + mins * 60))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct CivilDateTime {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    days_since_epoch: i64,
}

fn to_civil(ms: i64, offset_secs: i64) -> CivilDateTime {
    let secs = ms.div_euclid(MS_PER_SEC) + offset_secs;
    let days = secs.div_euclid(SECS_PER_DAY);
    let sod = secs.rem_euclid(SECS_PER_DAY) as u32;
    let hour = sod / 3600;
    let minute = (sod % 3600) / 60;
    let (year, month, day) = civil_from_days(days);
    CivilDateTime { year, month, day, hour, minute, days_since_epoch: days }
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u32, d as u32)
}

fn format_12h(hour: u32, minute: u32) -> String {
    let (h12, ampm) = match hour {
        0 => (12, "AM"),
        1..=11 => (hour, "AM"),
        12 => (12, "PM"),
        _ => (hour - 12, "PM"),
    };
    format!("{h12}:{minute:02} {ampm}")
}

fn month_long(m: u32) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn month_short(m: u32) -> &'static str {
    match m {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

/// `"Deleted today at 3:04 PM"` or `"Deleted on 12 March[ 2025]"` (`TrashDialog.svelte:61-69`).
pub fn format_trash_when(ms: i64, now: i64, offset_secs: i64) -> String {
    let d = to_civil(ms, offset_secs);
    let n = to_civil(now, offset_secs);
    if d.days_since_epoch == n.days_since_epoch {
        format!("Deleted today at {}", format_12h(d.hour, d.minute))
    } else if d.year == n.year {
        format!("Deleted on {} {}", d.day, month_long(d.month))
    } else {
        format!("Deleted on {} {} {}", d.day, month_long(d.month), d.year)
    }
}

/// `"Today, 3:04 PM"`, `"Yesterday, 3:04 PM"`, or `"Mar 3[, 2025], 3:04 PM"` (`HistoryDialog.svelte:68-79`).
pub fn format_history_when(ms: i64, now: i64, offset_secs: i64) -> String {
    let d = to_civil(ms, offset_secs);
    let n = to_civil(now, offset_secs);
    let time = format_12h(d.hour, d.minute);
    if d.days_since_epoch == n.days_since_epoch {
        format!("Today, {time}")
    } else if d.days_since_epoch + 1 == n.days_since_epoch {
        format!("Yesterday, {time}")
    } else if d.year == n.year {
        format!("{} {}, {time}", month_short(d.month), d.day)
    } else {
        format!("{} {}, {}, {time}", month_short(d.month), d.day, d.year)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_today_yesterday_and_dates() {
        // 2026-03-15 15:04:00 UTC
        let now = 1_773_587_040_000i64;
        assert_eq!(format_trash_when(now, now, 0), "Deleted today at 3:04 PM");
        assert_eq!(format_history_when(now, now, 0), "Today, 3:04 PM");
        let yesterday = now - SECS_PER_DAY * 1000;
        assert_eq!(format_history_when(yesterday, now, 0), "Yesterday, 3:04 PM");
        assert_eq!(format_trash_when(yesterday, now, 0), "Deleted on 14 March");
        let prev_year = now - 400 * SECS_PER_DAY * 1000;
        assert!(format_trash_when(prev_year, now, 0).contains("2025"));
        assert!(format_history_when(prev_year, now, 0).contains("2025"));
    }
}
