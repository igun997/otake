//! Times as the app shows them: an exact one as the local date and time, and
//! a recent one as `3 hours ago`, as `formatTime` and `relativeTime` in
//! `web/src/lib/util.ts`.

use chrono::{DateTime, Local, Utc};

const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
const MINUTE: i64 = 60_000;

/// The time now, in milliseconds since the epoch.
pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// A time in milliseconds since the epoch, as `Dec 6, 2026, 7:29 AM` in local
/// time. Empty for no time (zero).
pub fn format_time(ms: i64) -> String {
    if ms == 0 {
        return String::new();
    }
    DateTime::from_timestamp_millis(ms)
        .map(|at| {
            at.with_timezone(&Local)
                .format("%b %-d, %Y, %-I:%M %p")
                .to_string()
        })
        .unwrap_or_default()
}

/// `yesterday`, `2 hours ago` or `in 3 minutes` for a time within the last
/// month, the exact time for older ones. `ms` and `now` are Unix milliseconds.
pub fn relative_time(ms: i64, now: i64) -> String {
    let diff = ms - now;
    if diff.abs() >= 30 * DAY {
        return format_time(ms);
    }
    for (unit, size) in [("day", DAY), ("hour", HOUR), ("minute", MINUTE)] {
        if diff.abs() >= size {
            // Rounds halves up, as `Math.round` does.
            let value = (diff as f64 / size as f64 + 0.5).floor() as i64;
            return relative_words(unit, value);
        }
    }
    "now".to_owned()
}

fn relative_words(unit: &str, value: i64) -> String {
    match (unit, value) {
        ("day", -1) => "yesterday".to_owned(),
        ("day", 1) => "tomorrow".to_owned(),
        _ => {
            let count = value.unsigned_abs();
            let noun = if count == 1 {
                unit.to_owned()
            } else {
                format!("{unit}s")
            };
            if value < 0 {
                format!("{count} {noun} ago")
            } else {
                format!("in {count} {noun}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recent_time_is_counted_from_now() {
        let now = 10 * DAY;
        assert_eq!(relative_time(now - 3 * HOUR, now), "3 hours ago");
        assert_eq!(relative_time(now - DAY, now), "yesterday");
        assert_eq!(relative_time(now + 2 * MINUTE, now), "in 2 minutes");
        assert_eq!(relative_time(now, now), "now");
    }
}
