//! Just enough date handling for `gh`'s timestamps ("5m ago", "1m 23s"),
//! without pulling in a date library.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch, now.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Parses a UTC RFC 3339 timestamp as `gh` prints it
/// (`2026-12-02T06:34:22Z`, optionally with fractional seconds) into seconds
/// since the Unix epoch.
pub fn parse_utc(timestamp: &str) -> Option<i64> {
    let (date, time) = timestamp.strip_suffix('Z')?.split_once('T')?;
    let mut date = date.splitn(3, '-').map(str::parse::<i64>);
    let (year, month, day) = (date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    let time = time.split('.').next()?;
    let mut time = time.splitn(3, ':').map(str::parse::<i64>);
    let (hour, minute, second) = (time.next()?.ok()?, time.next()?.ok()?, time.next()?.ok()?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// How long ago `timestamp` was, relative to `now`: `just now`, `5m ago`, `3d ago`.
pub fn ago(timestamp: &str, now: i64) -> String {
    let Some(then) = parse_utc(timestamp) else {
        return String::new();
    };
    let seconds = (now - then).max(0);
    match seconds {
        0..60 => "just now".to_owned(),
        60..3_600 => format!("{}m ago", seconds / 60),
        3_600..86_400 => format!("{}h ago", seconds / 3_600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

/// A compact duration: `45s`, `1m 23s`, `2h 5m`.
pub fn duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3_600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3_600, seconds % 3_600 / 60),
    }
}

/// Days from 1970-01-01 to the given proleptic Gregorian date.
/// Howard Hinnant's `days_from_civil` algorithm.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn parse_utc_should_return_zero_for_the_epoch() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
    }

    #[test]
    fn parse_utc_should_match_a_known_timestamp() {
        // date -u -d 2026-12-02T06:34:22Z +%s
        assert_eq!(parse_utc("2026-12-02T06:34:22Z"), Some(1_796_193_262));
    }

    #[test]
    fn parse_utc_should_ignore_fractional_seconds() {
        assert_eq!(parse_utc("1970-01-01T00:01:00.250Z"), Some(60));
    }

    #[test]
    fn parse_utc_should_reject_malformed_input() {
        assert_eq!(parse_utc("yesterday"), None);
    }

    #[test]
    fn ago_should_use_the_largest_whole_unit() {
        let then = "2026-12-02T06:00:00Z";
        let now = parse_utc(then).unwrap() + 2 * 3_600 + 59 * 60;
        assert_eq!(ago(then, now), "2h ago");
    }

    #[test]
    fn duration_should_show_minutes_and_seconds() {
        assert_eq!(duration(83), "1m 23s");
    }
}
