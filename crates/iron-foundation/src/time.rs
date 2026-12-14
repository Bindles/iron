//! Time handling without a date library.
//!
//! Rails models carry `created_at` / `updated_at` timestamps, views format
//! them, and the log prefixes every line with one. iron stores timestamps
//! as RFC 3339 strings in UTC, which also sort correctly as plain strings — a
//! useful property for any storage layer.

use std::time::{SystemTime, UNIX_EPOCH};

/// Full and abbreviated month names, in calendar order.
const MONTH_NAMES: [(&str, &str); 12] = [
    ("January", "Jan"),
    ("February", "Feb"),
    ("March", "Mar"),
    ("April", "Apr"),
    ("May", "May"),
    ("June", "Jun"),
    ("July", "Jul"),
    ("August", "Aug"),
    ("September", "Sep"),
    ("October", "Oct"),
    ("November", "Nov"),
    ("December", "Dec"),
];

/// Full and abbreviated weekday names, starting on Sunday.
const WEEKDAY_NAMES: [(&str, &str); 7] = [
    ("Sunday", "Sun"),
    ("Monday", "Mon"),
    ("Tuesday", "Tue"),
    ("Wednesday", "Wed"),
    ("Thursday", "Thu"),
    ("Friday", "Fri"),
    ("Saturday", "Sat"),
];

/// Days since 1970-01-01 → (year, month, day), Howard Hinnant's algorithm.
///
/// The framework's one calendar conversion: the HTTP date, RFC 5322 mail
/// dates and timestamp formatting all use it, so three formats cannot drift
/// apart by a day.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// (year, month, day) → days since 1970-01-01, the inverse of
/// [`civil_from_days`].
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Seconds since the Unix epoch, or `None` for a time before it.
///
/// `SystemTime` has no portable accessor for this, so the subtraction lives
/// here for the HTTP date, the mail date and [`now_unix`] alike.
///
/// # Examples
///
/// ```rust
/// # use std::time::{Duration, UNIX_EPOCH};
/// # use iron_foundation::time::unix_seconds;
/// assert_eq!(unix_seconds(UNIX_EPOCH + Duration::from_secs(7)), Some(7));
/// ```
pub fn unix_seconds(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs() as i64)
}

/// The month number for an abbreviated name (`Jan` → 1).
pub fn month_number(name: &str) -> Option<u32> {
    MONTH_NAMES
        .iter()
        .position(|(_, abbreviation)| *abbreviation == name)
        .map(|index| index as u32 + 1)
}

/// Broken-down UTC time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::UtcTime;
/// let time = UtcTime::from_unix(0);
/// assert_eq!((time.year, time.month, time.day), (1970, 1, 1));
/// ```
pub struct UtcTime {
    /// The calendar year.
    pub year: i64,
    /// The month, `1`–`12`.
    pub month: u32,
    /// The day of the month, `1`–`31`.
    pub day: u32,
    /// The hour, `0`–`23`.
    pub hour: u32,
    /// The minute, `0`–`59`.
    pub minute: u32,
    /// The second, `0`–`59`.
    pub second: u32,
}

impl UtcTime {
    /// Decompose a Unix timestamp.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// let time = UtcTime::from_unix(1_767_225_526);
    /// assert_eq!((time.year, time.month, time.day), (2025, 12, 31));
    /// assert_eq!((time.hour, time.minute, time.second), (23, 58, 46));
    /// ```
    pub fn from_unix(seconds: i64) -> UtcTime {
        let days = seconds.div_euclid(86_400);
        let rem = seconds.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        UtcTime {
            year,
            month,
            day,
            hour: (rem / 3600) as u32,
            minute: ((rem % 3600) / 60) as u32,
            second: (rem % 60) as u32,
        }
    }

    /// This time as a Unix timestamp.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// let time = UtcTime::from_unix(1_700_000_000);
    /// assert_eq!(time.to_unix(), 1_700_000_000);
    /// ```
    pub fn to_unix(self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86_400
            + self.hour as i64 * 3600
            + self.minute as i64 * 60
            + self.second as i64
    }

    /// `2026-12-03T02:38:46Z`
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// assert_eq!(UtcTime::from_unix(0).to_rfc3339(), "1970-01-01T00:00:00Z");
    /// ```
    pub fn to_rfc3339(self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// `2026-12-03 02:38:46 UTC`
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// assert_eq!(UtcTime::from_unix(0).to_iso8601(), "1970-01-01 00:00:00 UTC");
    /// ```
    pub fn to_iso8601(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// Rails' `to_s(:db)`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// assert_eq!(UtcTime::from_unix(0).to_db(), "1970-01-01 00:00:00");
    /// ```
    pub fn to_db(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// The full month name, `December`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// assert_eq!(UtcTime::from_unix(0).month_name(), "January");
    /// ```
    pub fn month_name(self) -> &'static str {
        MONTH_NAMES[(self.month.clamp(1, 12) - 1) as usize].0
    }

    /// The abbreviated month name, `Dec`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// assert_eq!(UtcTime::from_unix(0).month_abbrev(), "Jan");
    /// ```
    pub fn month_abbrev(self) -> &'static str {
        MONTH_NAMES[(self.month.clamp(1, 12) - 1) as usize].1
    }

    /// The full weekday name, `Thursday`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// assert_eq!(UtcTime::from_unix(0).weekday_name(), "Thursday");
    /// ```
    pub fn weekday_name(self) -> &'static str {
        // 1970-01-01 was a Thursday.
        let days = days_from_civil(self.year, self.month, self.day);
        WEEKDAY_NAMES[(days + 4).rem_euclid(7) as usize].0
    }

    /// The abbreviated weekday name, `Thu`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::time::UtcTime;
    /// assert_eq!(UtcTime::from_unix(0).weekday_abbrev(), "Thu");
    /// ```
    pub fn weekday_abbrev(self) -> &'static str {
        let days = days_from_civil(self.year, self.month, self.day);
        WEEKDAY_NAMES[(days + 4).rem_euclid(7) as usize].1
    }
}

/// The current UTC time.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::now;
/// assert!(now().year >= 2024);
/// ```
pub fn now() -> UtcTime {
    UtcTime::from_unix(now_unix())
}

/// Seconds since the Unix epoch.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::now_unix;
/// assert!(now_unix() > 1_700_000_000);
/// ```
pub fn now_unix() -> i64 {
    unix_seconds(SystemTime::now()).unwrap_or(0)
}

/// The current time as RFC 3339, the format stored in model timestamps.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::now_rfc3339;
/// let timestamp = now_rfc3339();
/// assert!(timestamp.contains('T'));
/// assert!(timestamp.ends_with('Z'));
/// ```
pub fn now_rfc3339() -> String {
    now().to_rfc3339()
}

/// Parse an RFC 3339 timestamp produced by this module (or by `now_rfc3339`).
///
/// Accepts both `2026-12-03T02:38:46Z` and `2026-12-03 02:38:46`, and ignores
/// fractional seconds and a `+00:00` offset, which keeps hand-written fixtures
/// usable.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::parse;
/// let time = parse("2026-03-07T05:04:03Z").unwrap();
/// assert_eq!((time.year, time.month, time.day), (2026, 3, 7));
/// assert!(parse("not a date").is_none());
/// ```
pub fn parse(timestamp: &str) -> Option<UtcTime> {
    let trimmed = timestamp.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes: Vec<char> = trimmed.chars().collect();
    if bytes.len() < 10 {
        return None;
    }
    let year: i64 = trimmed.get(0..4)?.parse().ok()?;
    let month: u32 = trimmed.get(5..7)?.parse().ok()?;
    let day: u32 = trimmed.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut time = UtcTime {
        year,
        month,
        day,
        hour: 0,
        minute: 0,
        second: 0,
    };
    if bytes.len() >= 16 {
        time.hour = trimmed.get(11..13)?.parse().ok()?;
        time.minute = trimmed.get(14..16)?.parse().ok()?;
    }
    if bytes.len() >= 19 {
        time.second = trimmed.get(17..19)?.parse().ok()?;
    }
    Some(time)
}

/// A Unix timestamp for an RFC 3339 string, used for sorting when the stored
/// timestamps are not uniform.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::unix_from;
/// assert_eq!(unix_from("1970-01-01T00:00:00Z"), Some(0));
/// ```
pub fn unix_from(timestamp: &str) -> Option<i64> {
    parse(timestamp).map(|time| time.to_unix())
}

/// Format with a small `strftime` subset: `%Y %m %d %e %H %M %S %B %b %A %a`.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::strftime;
/// let stamp = "2026-03-07T05:04:03Z";
/// assert_eq!(strftime(stamp, "%Y-%m-%d"), "2026-03-07");
/// assert_eq!(strftime(stamp, "%B %e, %Y"), "March  7, 2026");
/// ```
pub fn strftime(timestamp: &str, format: &str) -> String {
    let Some(time) = parse(timestamp) else {
        return timestamp.to_string();
    };
    let mut out = String::with_capacity(format.len() + 8);
    let mut chars = format.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&format!("{:04}", time.year)),
            Some('m') => out.push_str(&format!("{:02}", time.month)),
            Some('d') => out.push_str(&format!("{:02}", time.day)),
            Some('e') => out.push_str(&format!("{:2}", time.day)),
            Some('H') => out.push_str(&format!("{:02}", time.hour)),
            Some('M') => out.push_str(&format!("{:02}", time.minute)),
            Some('S') => out.push_str(&format!("{:02}", time.second)),
            Some('B') => out.push_str(time.month_name()),
            Some('b') => out.push_str(time.month_abbrev()),
            Some('A') => out.push_str(time.weekday_name()),
            Some('a') => out.push_str(time.weekday_abbrev()),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

/// Rails' `time_ago_in_words`, without the i18n.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::{now_unix, time_ago_in_words, UtcTime};
/// let two_minutes_ago = UtcTime::from_unix(now_unix() - 120).to_rfc3339();
/// assert_eq!(time_ago_in_words(&two_minutes_ago), "2 minutes ago");
/// ```
pub fn time_ago_in_words(timestamp: &str) -> String {
    time_ago_from(timestamp, now_unix())
}

/// The age of a timestamp, before a locale puts it into words.
///
/// [`time_ago_parts_from`] returns this, so a view can choose a message and
/// its plural form; [`time_ago_from`] is the English rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeAgo {
    /// The reference point, or up to one second after it.
    JustNow,
    /// 45 to 89 seconds.
    AboutAMinute,
    /// 45 to 89 minutes.
    AboutAnHour,
    /// The timestamp is later than the reference point.
    InTheFuture,
    /// The timestamp could not be parsed.
    Unknown,
    /// A count of seconds, 2 to 44.
    Seconds(i64),
    /// A count of minutes.
    Minutes(i64),
    /// A count of hours.
    Hours(i64),
    /// A count of days.
    Days(i64),
    /// A count of months.
    Months(i64),
    /// A count of years.
    Years(i64),
}

/// The age of `timestamp` compared with now, in parts.
///
/// # Examples
///
/// ```
/// # use iron_foundation::time::{time_ago_parts_from, TimeAgo, UtcTime};
/// let stamp = UtcTime::from_unix(1_800_000_000 - 120).to_rfc3339();
/// assert_eq!(time_ago_parts_from(&stamp, 1_800_000_000), TimeAgo::Minutes(2));
/// ```
pub fn time_ago_parts(timestamp: &str) -> TimeAgo {
    time_ago_parts_from(timestamp, now_unix())
}

/// [`time_ago_parts`] with an explicit reference point, which makes it
/// testable.
///
/// # Examples
///
/// ```
/// # use iron_foundation::time::{time_ago_parts_from, TimeAgo};
/// assert_eq!(time_ago_parts_from("not a date", 0), TimeAgo::Unknown);
/// ```
pub fn time_ago_parts_from(timestamp: &str, reference_unix: i64) -> TimeAgo {
    let Some(then) = unix_from(timestamp) else {
        return TimeAgo::Unknown;
    };
    let delta = reference_unix - then;
    if delta < 0 {
        return TimeAgo::InTheFuture;
    }
    match delta {
        0..=1 => TimeAgo::JustNow,
        2..=44 => TimeAgo::Seconds(delta),
        45..=89 => TimeAgo::AboutAMinute,
        90..=2699 => TimeAgo::Minutes((delta as f64 / 60.0).round() as i64),
        2700..=5399 => TimeAgo::AboutAnHour,
        5400..=86_399 => TimeAgo::Hours((delta as f64 / 3600.0).round() as i64),
        86_400..=2_591_999 => TimeAgo::Days((delta as f64 / 86_400.0).round() as i64),
        2_592_000..=31_535_999 => TimeAgo::Months((delta as f64 / 2_592_000.0).round() as i64),
        _ => TimeAgo::Years((delta as f64 / 31_536_000.0).round() as i64),
    }
}

/// `time_ago_in_words` with an explicit reference point, which makes it
/// testable.
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::time::{time_ago_from, UtcTime};
/// let stamp = UtcTime::from_unix(1_800_000_000 - 7200).to_rfc3339();
/// assert_eq!(time_ago_from(&stamp, 1_800_000_000), "2 hours ago");
/// ```
pub fn time_ago_from(timestamp: &str, reference_unix: i64) -> String {
    match time_ago_parts_from(timestamp, reference_unix) {
        TimeAgo::JustNow => "just now".to_string(),
        TimeAgo::AboutAMinute => "about a minute".to_string(),
        TimeAgo::AboutAnHour => "about an hour".to_string(),
        TimeAgo::InTheFuture => "in the future".to_string(),
        TimeAgo::Unknown => "unknown".to_string(),
        TimeAgo::Seconds(count) => ago(count, "second"),
        TimeAgo::Minutes(count) => ago(count, "minute"),
        TimeAgo::Hours(count) => ago(count, "hour"),
        TimeAgo::Days(count) => ago(count, "day"),
        TimeAgo::Months(count) => ago(count, "month"),
        TimeAgo::Years(count) => ago(count, "year"),
    }
}

/// One English relative-time phrase: `2 minutes ago`.
fn ago(count: i64, unit: &str) -> String {
    if count == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{count} {unit}s ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_choose_the_same_buckets_as_the_words() {
        let stamp = UtcTime::from_unix(1_800_000_000 - 120).to_rfc3339();
        assert_eq!(
            time_ago_parts_from(&stamp, 1_800_000_000),
            TimeAgo::Minutes(2)
        );
        assert_eq!(time_ago_from(&stamp, 1_800_000_000), "2 minutes ago");
        assert_eq!(time_ago_parts_from("not a date", 0), TimeAgo::Unknown);
        let future = UtcTime::from_unix(1_800_000_100).to_rfc3339();
        assert_eq!(
            time_ago_parts_from(&future, 1_800_000_000),
            TimeAgo::InTheFuture
        );
    }

    #[test]
    fn epoch_is_a_thursday() {
        let time = UtcTime::from_unix(0);
        assert_eq!((time.year, time.month, time.day), (1970, 1, 1));
        assert_eq!(time.weekday_name(), "Thursday");
    }

    #[test]
    fn round_trips_timestamps() {
        for unix in [0, 1_000_000_000, 1_767_225_526, 2_000_000_000] {
            let time = UtcTime::from_unix(unix);
            assert_eq!(time.to_unix(), unix);
        }
    }

    #[test]
    fn formats_rfc3339_and_db_strings() {
        let time = UtcTime::from_unix(1_767_225_526); // 2025-12-31T23:58:46Z
        assert_eq!(time.to_rfc3339(), "2025-12-31T23:58:46Z");
        assert_eq!(time.to_db(), "2025-12-31 23:58:46");
        assert_eq!(time.month_name(), "December");
        assert_eq!(time.weekday_abbrev(), "Wed");
    }

    #[test]
    fn parses_our_own_output() {
        let timestamp = UtcTime::from_unix(1_700_000_000).to_rfc3339();
        let parsed = parse(&timestamp).unwrap();
        assert_eq!(parsed.to_unix(), 1_700_000_000);
        assert!(parse("").is_none());
        assert!(parse("not a date").is_none());
    }

    #[test]
    fn strftime_subset() {
        let stamp = "2026-03-07T05:04:03Z";
        assert_eq!(strftime(stamp, "%Y-%m-%d"), "2026-03-07");
        assert_eq!(strftime(stamp, "%B %e, %Y"), "March  7, 2026");
        assert_eq!(strftime(stamp, "%a %H:%M"), "Sat 05:04");
        assert_eq!(strftime(stamp, "100%%"), "100%");
    }

    #[test]
    fn relative_times() {
        let reference = 1_800_000_000;
        let stamp = UtcTime::from_unix(reference - 30).to_rfc3339();
        assert_eq!(time_ago_from(&stamp, reference), "30 seconds ago");
        let stamp = UtcTime::from_unix(reference - 7200).to_rfc3339();
        assert_eq!(time_ago_from(&stamp, reference), "2 hours ago");
        let stamp = UtcTime::from_unix(reference - 120).to_rfc3339();
        assert_eq!(time_ago_from(&stamp, reference), "2 minutes ago");
    }

    #[test]
    fn timestamps_sort_lexicographically() {
        let earlier = UtcTime::from_unix(1_700_000_000).to_rfc3339();
        let later = UtcTime::from_unix(1_700_000_001).to_rfc3339();
        assert!(earlier < later);
    }
}
