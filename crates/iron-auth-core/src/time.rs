//! Canonical UTC timestamps for auth rows.
//!
//! The iron database stores `YYYY-MM-DD HH:MM:SS` in UTC. The core uses the
//! same format so a store written by either side can be read by the other. The
//! parser also accepts the RFC 3339 `T...Z` spelling and a Unix-second string
//! from an older preview row.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch.
pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

/// The current time in the database format.
pub(crate) fn now() -> String {
    format(now_unix())
}

/// Format Unix seconds as `YYYY-MM-DD HH:MM:SS` in UTC.
pub(crate) fn format(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let remainder = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = remainder / 3_600;
    let minute = (remainder % 3_600) / 60;
    let second = remainder % 60;
    std::format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

/// Parse a canonical, RFC 3339 or Unix-second timestamp into Unix seconds.
pub(crate) fn parse(value: &str) -> Option<i64> {
    let value = value.trim();
    parse_calendar(value).or_else(|| value.parse::<i64>().ok())
}

fn parse_calendar(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() < 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let year = value.get(0..4)?.parse::<i64>().ok()?;
    let month = value.get(5..7)?.parse::<u32>().ok()?;
    let day = value.get(8..10)?.parse::<u32>().ok()?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }

    if bytes.len() == 10 {
        return Some(days_from_civil(year, month, day) * 86_400);
    }
    let separator = bytes[10];
    if separator != b' ' && separator != b'T' {
        return None;
    }
    if bytes.len() < 19 {
        return None;
    }
    let hour = value.get(11..13)?.parse::<i64>().ok()?;
    let minute = value.get(14..16)?.parse::<i64>().ok()?;
    let second = value.get(17..19)?.parse::<i64>().ok()?;
    if bytes.get(13) != Some(&b':') || bytes.get(16) != Some(&b':') {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let suffix = &value[19..];
    if !suffix.is_empty() && suffix != "Z" && suffix != "+00:00" {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    year += i64::from(month <= 2);
    (year, month as u32, day as u32)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = if month > 2 { month - 3 } else { month + 9 } as i64;
    let day_of_year = (153 * month_prime + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates_round_trip() {
        assert_eq!(format(0), "1970-01-01 00:00:00");
        assert_eq!(format(1_767_225_526), "2025-12-31 23:58:46");
        assert_eq!(parse("2025-12-31 23:58:46"), Some(1_767_225_526));
        assert_eq!(parse("2025-12-31T23:58:46Z"), Some(1_767_225_526));
        assert_eq!(parse("2025-12-31"), Some(1_767_139_200));
        assert_eq!(parse("1767225526"), Some(1_767_225_526));
    }

    #[test]
    fn leap_days_and_bad_dates_are_handled() {
        assert!(parse("2024-02-29 12:00:00").is_some());
        assert_eq!(
            format(parse("2024-02-29 12:00:00").unwrap()),
            "2024-02-29 12:00:00"
        );
        assert_eq!(parse("2023-02-29 12:00:00"), None);
        assert_eq!(parse("2025-13-01 00:00:00"), None);
        assert_eq!(parse("2025-01-01 24:00:00"), None);
        assert_eq!(parse("not a date"), None);
    }
}
