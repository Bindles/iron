//! Cron expressions and next-occurrence calculation.
//!
//! A schedule has five whitespace-separated fields:
//!
//! ```text
//! minute hour day-of-month month day-of-week
//! ```
//!
//! Each field accepts `*`, single values, lists (`1,15`), ranges (`MON-FRI`),
//! steps (`*/15`, `5-55/10`), month names (`JAN`-`DEC`) and weekday names
//! (`SUN`-`SAT`), case-insensitively. Sunday is `0` or `7`. The common macros
//! `@yearly`, `@annually`, `@monthly`, `@weekly`, `@daily`, `@midnight` and
//! `@hourly` are accepted. Seconds are not part of the expression; every
//! occurrence fires at second `0` of its minute.
//!
//! ## Day matching
//!
//! A field is *unrestricted* only when it is exactly `*` (a step such as
//! `*/2` restricts the field to every second value). When both day-of-month
//! and day-of-week are restricted, a day matches if **either** matches
//! (the classic Vixie cron union). When one is `*`, only the other constrains
//! the day. When both are `*`, every day matches.
//!
//! ## Time zones, gaps and folds
//!
//! [`Schedule::next_after`] and [`Schedule::next_n`] evaluate local wall times
//! in a supplied [`TimeZone`](crate::TimeZone). A local time that falls in a
//! spring-forward gap fires once at the instant shifted forward by the gap. A
//! local time in a fall-back fold fires twice, once at each instant, because
//! that wall time happens twice. Both are direct consequences of
//! [`TimeZone::resolve_local`](crate::TimeZone::resolve_local).

use std::fmt;

use crate::civil::{
    civil_from_days, days_from_civil, weekday_from_days, CivilDateTime, MAX_YEAR, MIN_YEAR,
    SECONDS_PER_DAY,
};
use crate::error::ScheduleError;
use crate::timezone::{LocalResolution, TimeZone};

const MONTH_NAMES: &[(&str, u32)] = &[
    ("JAN", 1),
    ("FEB", 2),
    ("MAR", 3),
    ("APR", 4),
    ("MAY", 5),
    ("JUN", 6),
    ("JUL", 7),
    ("AUG", 8),
    ("SEP", 9),
    ("OCT", 10),
    ("NOV", 11),
    ("DEC", 12),
];

const WEEKDAY_NAMES: &[(&str, u32)] = &[
    ("SUN", 0),
    ("MON", 1),
    ("TUE", 2),
    ("WED", 3),
    ("THU", 4),
    ("FRI", 5),
    ("SAT", 6),
];

/// The Gregorian calendar repeats every 400 years (146 097 days). Searching
/// that many days plus a small margin is enough to find any occurrence or
/// decide that a schedule can never match.
const MAX_SEARCH_DAYS: i64 = 146_097 + 2;

/// A parsed five-field cron schedule.
///
/// Construct it with [`Schedule::parse`]. The original expression (trimmed)
/// is kept for display and persisted state.
///
/// ```
/// use iron_schedule::{CivilDateTime, Schedule, TimeZone};
///
/// let schedule = Schedule::parse("0 9 * * MON-FRI").unwrap();
/// let after = CivilDateTime::new(2026, 3, 27, 10, 0, 0).unwrap().to_epoch_seconds();
/// let next = schedule.next_after(after, &TimeZone::utc()).unwrap().unwrap();
/// assert_eq!(next, CivilDateTime::new(2026, 3, 30, 9, 0, 0).unwrap().to_epoch_seconds());
/// assert_eq!(next - after, 3 * 86_400 - 3_600);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    source: String,
    minutes: u64,
    hours: u64,
    days_of_month: u64,
    months: u64,
    days_of_week: u64,
    dom_unrestricted: bool,
    dow_unrestricted: bool,
}

impl Schedule {
    /// Parse a cron expression or one of the supported macros.
    ///
    /// The fields are `minute hour day-of-month month day-of-week`. Values are
    /// checked against each field's range; malformed lists, ranges and steps
    /// return [`ScheduleError::Cron`] with a message naming the field.
    ///
    /// ```
    /// use iron_schedule::Schedule;
    ///
    /// let weekdays = Schedule::parse("*/15 8-18 * * MON-FRI").unwrap();
    /// assert_eq!(weekdays.expression(), "*/15 8-18 * * MON-FRI");
    ///
    /// assert!(Schedule::parse("0 0 * *").is_err());
    /// assert!(Schedule::parse("60 * * * *").is_err());
    /// assert!(Schedule::parse("@daily").is_ok());
    /// assert!(Schedule::parse("@sometimes").is_err());
    /// ```
    pub fn parse(expression: &str) -> Result<Schedule, ScheduleError> {
        let source = expression.trim();
        if source.is_empty() {
            return Err(ScheduleError::Cron(
                "expression is empty; expected 5 fields".to_string(),
            ));
        }

        let expanded = if source.starts_with('@') {
            let mut tokens = source.split_whitespace();
            let macro_name = tokens.next().unwrap_or_default().to_ascii_lowercase();
            if tokens.next().is_some() {
                return Err(ScheduleError::Cron(format!(
                    "macro `{source}` must be the only token in the expression"
                )));
            }
            expand_macro(&macro_name)?
        } else {
            source.to_string()
        };

        let fields: Vec<&str> = expanded.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(ScheduleError::Cron(format!(
                "expected 5 fields (minute hour day-of-month month day-of-week), found {} in `{source}`",
                fields.len()
            )));
        }

        let (minutes, _) = parse_field(fields[0], 0, 59, None, "minute")?;
        let (hours, _) = parse_field(fields[1], 0, 23, None, "hour")?;
        let (days_of_month, _) = parse_field(fields[2], 1, 31, None, "day-of-month")?;
        let (months, _) = parse_field(fields[3], 1, 12, Some(MONTH_NAMES), "month")?;
        let (raw_days_of_week, _) =
            parse_field(fields[4], 0, 7, Some(WEEKDAY_NAMES), "day-of-week")?;
        // Normalize Sunday 7 to 0.
        let days_of_week = (raw_days_of_week & 0b0111_1111) | ((raw_days_of_week >> 7) & 1);

        Ok(Schedule {
            source: source.to_string(),
            minutes,
            hours,
            days_of_month,
            months,
            days_of_week,
            dom_unrestricted: fields[2] == "*",
            dow_unrestricted: fields[4] == "*",
        })
    }

    /// The trimmed expression supplied to [`Schedule::parse`].
    pub fn expression(&self) -> &str {
        &self.source
    }

    /// Whether this schedule's calendar day and minute match `local`.
    ///
    /// Seconds are ignored because cron has minute resolution. A time that
    /// falls in a gap or fold still matches on the wall clock; use
    /// [`Schedule::next_after`] for the actual UTC instants.
    ///
    /// ```
    /// use iron_schedule::{CivilDateTime, Schedule};
    ///
    /// let schedule = Schedule::parse("30 2 * * *").unwrap();
    /// assert!(schedule.matches(&CivilDateTime::new(2026, 3, 29, 2, 30, 45).unwrap()));
    /// assert!(!schedule.matches(&CivilDateTime::new(2026, 3, 29, 2, 31, 0).unwrap()));
    /// ```
    pub fn matches(&self, local: &CivilDateTime) -> bool {
        self.month_matches(local.month())
            && self.day_matches(i64::from(local.year()), local.month(), local.day())
            && self.hour_matches(local.hour())
            && self.minute_matches(local.minute())
    }

    /// The first occurrence strictly after `after_epoch`, in `zone`.
    ///
    /// Returns `Ok(None)` when the expression is valid but can never match a
    /// real date (for example `0 0 31 2 *`, 31 February) or when no occurrence
    /// exists in the supported civil range after `after_epoch`.
    ///
    /// An occurrence exactly at `after_epoch` is not returned; pass
    /// `after_epoch - 1` to include it.
    ///
    /// ```
    /// use iron_schedule::{CivilDateTime, Schedule, TimeZone};
    ///
    /// let schedule = Schedule::parse("0 0 * * *").unwrap();
    /// let after = CivilDateTime::new(2026, 12, 31, 12, 0, 0).unwrap().to_epoch_seconds();
    /// let next = schedule.next_after(after, &TimeZone::utc()).unwrap().unwrap();
    /// assert_eq!(next, CivilDateTime::new(2027, 1, 1, 0, 0, 0).unwrap().to_epoch_seconds());
    /// ```
    pub fn next_after(
        &self,
        after_epoch: i64,
        zone: &TimeZone,
    ) -> Result<Option<i64>, ScheduleError> {
        Ok(self.next_n(after_epoch, 1, zone)?.into_iter().next())
    }

    /// The next `count` occurrences strictly after `after_epoch`, oldest first.
    ///
    /// The returned instants are unique and strictly increasing. Duplicate
    /// instants that can arise when a gap-shifted time and a later wall time
    /// resolve to the same UTC second are reported once. Fewer than `count`
    /// instants are returned when the schedule is exhausted or the supported
    /// civil range ends. `count == 0` returns an empty vector without
    /// validating the time zone range.
    ///
    /// ```
    /// use iron_schedule::{CivilDateTime, Schedule, TimeZone};
    ///
    /// let schedule = Schedule::parse("0 * * * *").unwrap();
    /// let after = CivilDateTime::new(2026, 1, 1, 0, 0, 0).unwrap().to_epoch_seconds();
    /// let next = schedule.next_n(after, 3, &TimeZone::utc()).unwrap();
    /// let first = CivilDateTime::new(2026, 1, 1, 1, 0, 0).unwrap().to_epoch_seconds();
    /// assert_eq!(next, vec![first, first + 3_600, first + 7_200]);
    /// ```
    pub fn next_n(
        &self,
        after_epoch: i64,
        count: usize,
        zone: &TimeZone,
    ) -> Result<Vec<i64>, ScheduleError> {
        if count == 0 {
            return Ok(Vec::new());
        }

        // Validates that `after_epoch` maps to a supported civil local time.
        let after_local = zone.to_local(after_epoch)?;
        // A later UTC instant can show a smaller local wall time only inside
        // a fall-back fold, and only by the zone's DST shift. Everything
        // earlier than this boundary is already in the past.
        let lookback = match zone.daylight_offset() {
            Some(daylight) => i64::from(daylight - zone.standard_offset()).max(0) + 60,
            None => 0,
        };
        let max_offset = match zone.daylight_offset() {
            Some(daylight) => i64::from(daylight.max(zone.standard_offset())),
            None => i64::from(zone.standard_offset()),
        };
        let scan_start = after_local.to_epoch_seconds().saturating_sub(lookback);
        let start_day = scan_start.div_euclid(SECONDS_PER_DAY);
        let start_second_of_day = scan_start.rem_euclid(SECONDS_PER_DAY);
        let start_hour = (start_second_of_day / 3600) as u32;
        let start_minute = ((start_second_of_day % 3600) / 60) as u32;

        let mut found: Vec<i64> = Vec::with_capacity(count.min(64));

        // The 400-year cycle is only a proof that an empty result means the
        // schedule can never match. Once an occurrence is found, keep going
        // until `count` is reached or the supported civil range ends.
        let mut day_offset = 0_i64;
        'search: loop {
            if found.is_empty() && day_offset > MAX_SEARCH_DAYS {
                break;
            }
            let days = start_day + day_offset;
            let (year, month, day) = civil_from_days(days);
            if year > MAX_YEAR {
                break;
            }
            if year >= MIN_YEAR {
                let day_start = days * SECONDS_PER_DAY;
                if found.len() == count {
                    if let Some(&horizon) = found.last() {
                        // Any later wall time maps to an instant at least the
                        // zone's largest offset earlier than its scalar wall time,
                        // so it cannot beat the horizon once that bound passes it.
                        if day_start - max_offset > horizon {
                            break;
                        }
                    }
                }
                if self.month_matches(month) && self.day_matches(year, month, day) {
                    let first_day = day_offset == 0;
                    let hour_start = if first_day { start_hour } else { 0 };
                    for hour in hour_start..24_u32 {
                        if !self.hour_matches(hour) {
                            continue;
                        }
                        let minute_start = if first_day && hour == start_hour {
                            start_minute
                        } else {
                            0
                        };
                        for minute in minute_start..60_u32 {
                            if !self.minute_matches(minute) {
                                continue;
                            }
                            let local_scalar =
                                day_start + i64::from(hour) * 3600 + i64::from(minute) * 60;
                            if local_scalar < scan_start {
                                continue;
                            }
                            if found.len() == count {
                                if let Some(&horizon) = found.last() {
                                    if local_scalar - max_offset > horizon {
                                        break 'search;
                                    }
                                }
                            }
                            let civil =
                                CivilDateTime::new(year as i32, month, day, hour, minute, 0)?;
                            let resolution = zone.resolve_local(civil)?;
                            let candidates = match resolution {
                                LocalResolution::Unique(instant) => [Some(instant), None],
                                LocalResolution::Ambiguous { earlier, later } => {
                                    [Some(earlier), Some(later)]
                                }
                                LocalResolution::Gap { shifted } => [Some(shifted), None],
                            };
                            for candidate in candidates.into_iter().flatten() {
                                if candidate <= after_epoch {
                                    continue;
                                }
                                if let Err(index) = found.binary_search(&candidate) {
                                    found.insert(index, candidate);
                                    if found.len() > count {
                                        found.truncate(count);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            day_offset += 1;
        }

        Ok(found)
    }

    fn month_matches(&self, month: u32) -> bool {
        (self.months >> month) & 1 == 1
    }

    fn hour_matches(&self, hour: u32) -> bool {
        (self.hours >> hour) & 1 == 1
    }

    fn minute_matches(&self, minute: u32) -> bool {
        (self.minutes >> minute) & 1 == 1
    }

    fn day_matches(&self, year: i64, month: u32, day: u32) -> bool {
        let dom_match = (1..=31).contains(&day) && ((self.days_of_month >> day) & 1 == 1);
        let weekday = weekday_from_days(days_from_civil(year, month, day));
        let dow_match = (self.days_of_week >> weekday) & 1 == 1;
        match (self.dom_unrestricted, self.dow_unrestricted) {
            (false, false) => dom_match || dow_match,
            (false, true) => dom_match,
            (true, false) => dow_match,
            (true, true) => true,
        }
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.source)
    }
}

fn expand_macro(name: &str) -> Result<String, ScheduleError> {
    let expanded = match name {
        "@yearly" | "@annually" => "0 0 1 1 *",
        "@monthly" => "0 0 1 * *",
        "@weekly" => "0 0 * * 0",
        "@daily" | "@midnight" => "0 0 * * *",
        "@hourly" => "0 * * * *",
        _ => {
            return Err(ScheduleError::Cron(format!(
                "unknown macro `{name}`; supported macros are @yearly, @annually, @monthly, @weekly, @daily, @midnight and @hourly"
            )));
        }
    };
    Ok(expanded.to_string())
}

/// Parse one field into a bitset. Returns the bitset and whether the field was
/// syntactically restricted (not exactly `*`).
fn parse_field(
    field: &str,
    min: u32,
    max: u32,
    names: Option<&[(&str, u32)]>,
    field_name: &str,
) -> Result<(u64, bool), ScheduleError> {
    if field.is_empty() {
        return Err(ScheduleError::Cron(format!("{field_name} field is empty")));
    }
    if field == "*" {
        let mut bits = 0_u64;
        for value in min..=max {
            bits |= 1_u64 << value;
        }
        return Ok((bits, false));
    }

    let mut bits = 0_u64;
    for part in field.split(',') {
        if part.is_empty() {
            return Err(ScheduleError::Cron(format!(
                "{field_name} field `{field}` has an empty list item"
            )));
        }
        let mut slash_parts = part.split('/');
        let base = slash_parts.next().unwrap_or_default();
        let step_part = slash_parts.next();
        if slash_parts.next().is_some() {
            return Err(ScheduleError::Cron(format!(
                "{field_name} field `{part}` has more than one `/`"
            )));
        }
        if base.is_empty() {
            return Err(ScheduleError::Cron(format!(
                "{field_name} field `{part}` is missing a value before `/`"
            )));
        }
        let step = match step_part {
            None => 1_u64,
            Some(text) => parse_step(text, field_name)?,
        };

        let (start, end) = if base == "*" {
            (u64::from(min), u64::from(max))
        } else if let Some((left, right)) = split_range(base) {
            let start = parse_value(left, min, max, names, field_name)?;
            let end = parse_value(right, min, max, names, field_name)?;
            if start > end {
                return Err(ScheduleError::Cron(format!(
                    "{field_name} range `{base}` starts after it ends"
                )));
            }
            (start, end)
        } else {
            let value = parse_value(base, min, max, names, field_name)?;
            if step_part.is_some() {
                (value, u64::from(max))
            } else {
                (value, value)
            }
        };

        let mut value = start;
        while value <= end {
            let bit = if field_name == "day-of-week" && value == 7 {
                0
            } else {
                value
            };
            bits |= 1_u64 << bit;
            match value.checked_add(step) {
                Some(next) => value = next,
                None => break,
            }
        }
    }

    Ok((bits, true))
}

fn split_range(base: &str) -> Option<(&str, &str)> {
    let mut parts = base.split('-');
    let left = parts.next();
    let right = parts.next();
    if parts.next().is_some() {
        // More than one hyphen: treat the whole token as invalid in
        // `parse_value` so it produces a range error rather than panicking.
        return None;
    }
    match (left, right) {
        (Some(left), Some(right)) if !left.is_empty() && !right.is_empty() => Some((left, right)),
        _ => None,
    }
}

fn parse_step(text: &str, field_name: &str) -> Result<u64, ScheduleError> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ScheduleError::Cron(format!(
            "{field_name} step `{text}` must be a positive integer"
        )));
    }
    let step = text
        .parse::<u64>()
        .map_err(|_| ScheduleError::Cron(format!("{field_name} step `{text}` is too large")))?;
    if step == 0 {
        return Err(ScheduleError::Cron(format!(
            "{field_name} step must be greater than zero"
        )));
    }
    Ok(step)
}

fn parse_value(
    text: &str,
    min: u32,
    max: u32,
    names: Option<&[(&str, u32)]>,
    field_name: &str,
) -> Result<u64, ScheduleError> {
    if text.is_empty() {
        return Err(ScheduleError::Cron(format!(
            "{field_name} field has an empty value"
        )));
    }
    if let Some(table) = names {
        let upper = text.to_ascii_uppercase();
        if let Some((_, value)) = table.iter().find(|(name, _)| *name == upper) {
            return Ok(u64::from(*value));
        }
    }
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        let expected = if names.is_some() {
            format!("a number in {min}..={max} or a name")
        } else {
            format!("a number in {min}..={max}")
        };
        return Err(ScheduleError::Cron(format!(
            "{field_name} value `{text}` is not {expected}"
        )));
    }
    let value = text.parse::<u64>().map_err(|_| {
        ScheduleError::Cron(format!(
            "{field_name} value `{text}` is too large; expected {min}..={max}"
        ))
    })?;
    if value < u64::from(min) || value > u64::from(max) {
        return Err(ScheduleError::Cron(format!(
            "{field_name} value `{text}` is outside {min}..={max}"
        )));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timezone::{TransitionRule, WeekOfMonth};

    fn utc_epoch(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        CivilDateTime::new(year, month, day, hour, minute, 0)
            .unwrap()
            .to_epoch_seconds()
    }

    fn warsaw() -> TimeZone {
        TimeZone::with_dst(
            "Europe/Warsaw",
            3600,
            7200,
            TransitionRule::new(3, WeekOfMonth::Last, 0, 2, 0).unwrap(),
            TransitionRule::new(10, WeekOfMonth::Last, 0, 3, 0).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn parses_lists_ranges_steps_and_names() {
        let schedule = Schedule::parse("*/15 8-18/2 1,15 JAN-DEC MON-FRI").unwrap();
        assert!(schedule.minute_matches(0));
        assert!(schedule.minute_matches(15));
        assert!(schedule.minute_matches(30));
        assert!(schedule.minute_matches(45));
        assert!(!schedule.minute_matches(29));
        assert!(schedule.hour_matches(8));
        assert!(schedule.hour_matches(10));
        assert!(!schedule.hour_matches(9));
        assert!(schedule.day_matches(2026, 1, 1));
        assert!(schedule.day_matches(2026, 1, 15));
        // 2026-01-02 is a Friday, so the weekday side of the union matches.
        assert!(schedule.day_matches(2026, 1, 2));
        // 2026-01-03 is a Saturday and not 1 or 15.
        assert!(!schedule.day_matches(2026, 1, 3));
        assert!(schedule.month_matches(1));
        assert!(schedule.month_matches(12));
        // 2026-01-01 is a Thursday, so weekday matches; 2026-01-04 is Sunday.
        assert!(schedule.day_matches(2026, 1, 1));
        // MON-FRI union with 1,15: Jan 4 2026 is Sunday and not 1 or 15, so no.
        assert!(!schedule.day_matches(2026, 1, 4));
    }

    #[test]
    fn step_and_single_value_forms_work() {
        let schedule = Schedule::parse("5/20 * * * *").unwrap();
        assert!(schedule.minute_matches(5));
        assert!(schedule.minute_matches(25));
        assert!(schedule.minute_matches(45));
        assert!(!schedule.minute_matches(46));

        let schedule = Schedule::parse("0 0 */2 * *").unwrap();
        // `*/2` is restricted for the day union rule.
        assert!(schedule.day_matches(2026, 1, 1));
        assert!(!schedule.day_matches(2026, 1, 2));
        assert!(schedule.day_matches(2026, 1, 3));
    }

    #[test]
    fn sunday_accepts_zero_seven_and_name() {
        for expression in ["0 0 * * 0", "0 0 * * 7", "0 0 * * SUN", "0 0 * * sun"] {
            let schedule = Schedule::parse(expression).unwrap();
            // 2026-03-29 is a Sunday.
            assert!(schedule.day_matches(2026, 3, 29), "{expression}");
            assert!(!schedule.day_matches(2026, 3, 30), "{expression}");
        }
    }

    #[test]
    fn macros_expand_to_the_documented_schedules() {
        let cases = [
            ("@yearly", "0 0 1 1 *", utc_epoch(2027, 1, 1, 0, 0)),
            ("@annually", "0 0 1 1 *", utc_epoch(2027, 1, 1, 0, 0)),
            ("@monthly", "0 0 1 * *", utc_epoch(2026, 4, 1, 0, 0)),
            ("@weekly", "0 0 * * 0", utc_epoch(2026, 4, 5, 0, 0)),
            ("@daily", "0 0 * * *", utc_epoch(2026, 3, 30, 0, 0)),
            ("@midnight", "0 0 * * *", utc_epoch(2026, 3, 30, 0, 0)),
            ("@hourly", "0 * * * *", utc_epoch(2026, 3, 29, 13, 0)),
        ];
        for (macro_name, expanded, expected) in cases {
            let from_macro = Schedule::parse(macro_name).unwrap();
            let from_expanded = Schedule::parse(expanded).unwrap();
            let after = utc_epoch(2026, 3, 29, 12, 0);
            let next = from_macro
                .next_after(after, &TimeZone::utc())
                .unwrap()
                .unwrap();
            assert_eq!(next, expected, "{macro_name}");
            assert_eq!(from_macro.expression(), macro_name);
            assert_eq!(
                from_macro.next_after(after, &TimeZone::utc()).unwrap(),
                from_expanded.next_after(after, &TimeZone::utc()).unwrap(),
            );
        }
    }

    #[test]
    fn dom_and_dow_use_union_when_both_are_restricted() {
        // 13th OR Friday.
        let schedule = Schedule::parse("0 0 13 * FRI").unwrap();
        // 2026-03-13 is a Friday, 2026-04-13 is a Monday, 2026-03-14 is
        // Saturday, 2026-03-15 is a Sunday.
        assert!(schedule.day_matches(2026, 3, 13));
        assert!(schedule.day_matches(2026, 4, 13));
        assert!(schedule.day_matches(2026, 3, 20));
        assert!(!schedule.day_matches(2026, 3, 14));
        assert!(!schedule.day_matches(2026, 3, 15));

        // When day-of-month is `*`, only Friday constrains.
        let fridays = Schedule::parse("0 0 * * FRI").unwrap();
        assert!(fridays.day_matches(2026, 3, 20));
        assert!(!fridays.day_matches(2026, 4, 13));

        // When both are `*`, every day matches.
        let daily = Schedule::parse("0 0 * * *").unwrap();
        assert!(daily.day_matches(2026, 4, 13));
        assert!(daily.day_matches(2026, 4, 14));
    }

    #[test]
    fn next_after_is_strict_and_handles_year_rollover() {
        let schedule = Schedule::parse("59 23 31 12 *").unwrap();
        let after = utc_epoch(2026, 12, 31, 23, 58);
        let first = schedule
            .next_after(after, &TimeZone::utc())
            .unwrap()
            .unwrap();
        assert_eq!(first, utc_epoch(2026, 12, 31, 23, 59));
        let second = schedule
            .next_after(first, &TimeZone::utc())
            .unwrap()
            .unwrap();
        assert_eq!(second, utc_epoch(2027, 12, 31, 23, 59));
    }

    #[test]
    fn next_n_returns_strictly_increasing_unique_instants() {
        let schedule = Schedule::parse("0 * * * *").unwrap();
        let after = utc_epoch(2026, 1, 1, 0, 0);
        let next = schedule.next_n(after, 4, &TimeZone::utc()).unwrap();
        assert_eq!(
            next,
            vec![
                utc_epoch(2026, 1, 1, 1, 0),
                utc_epoch(2026, 1, 1, 2, 0),
                utc_epoch(2026, 1, 1, 3, 0),
                utc_epoch(2026, 1, 1, 4, 0),
            ]
        );
        assert!(next.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(schedule
            .next_n(after, 0, &TimeZone::utc())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn next_n_continues_past_the_400_year_cycle_when_more_occurrences_are_requested() {
        let yearly = Schedule::parse("@yearly").unwrap();
        let after = utc_epoch(2026, 1, 1, 0, 0);
        let next = yearly.next_n(after, 500, &TimeZone::utc()).unwrap();
        assert_eq!(next.len(), 500);
        assert_eq!(next[0], utc_epoch(2027, 1, 1, 0, 0));
        assert_eq!(next[499], utc_epoch(2526, 1, 1, 0, 0));

        let leap = Schedule::parse("0 0 29 2 *").unwrap();
        let next = leap.next_n(after, 100, &TimeZone::utc()).unwrap();
        assert_eq!(next.len(), 100);
        assert_eq!(next[0], utc_epoch(2028, 2, 29, 0, 0));
        assert_eq!(next[99], utc_epoch(2436, 2, 29, 0, 0));
    }

    #[test]
    fn leap_day_schedules_skip_non_leap_centuries() {
        let schedule = Schedule::parse("0 0 29 2 *").unwrap();
        let after = utc_epoch(2024, 3, 1, 0, 0);
        let next = schedule
            .next_after(after, &TimeZone::utc())
            .unwrap()
            .unwrap();
        assert_eq!(next, utc_epoch(2028, 2, 29, 0, 0));

        // 2100 is not a leap year, so the next leap day after 2096 is 2104.
        let after = utc_epoch(2096, 3, 1, 0, 0);
        let next = schedule
            .next_after(after, &TimeZone::utc())
            .unwrap()
            .unwrap();
        assert_eq!(next, utc_epoch(2104, 2, 29, 0, 0));
    }

    #[test]
    fn impossible_schedule_returns_none_without_looping_forever() {
        let schedule = Schedule::parse("0 0 31 2 *").unwrap();
        assert_eq!(
            schedule.next_after(0, &TimeZone::utc()).unwrap(),
            None,
            "31 February can never match"
        );
        let next = schedule.next_n(0, 5, &TimeZone::utc()).unwrap();
        assert!(next.is_empty());
    }

    #[test]
    fn invalid_expressions_are_rejected_with_field_names() {
        let cases = [
            ("", "empty"),
            ("* * * *", "expected 5 fields"),
            ("* * * * * *", "expected 5 fields"),
            ("60 * * * *", "minute"),
            ("* 24 * * *", "hour"),
            ("* * 0 * *", "day-of-month"),
            ("* * 32 * *", "day-of-month"),
            ("* * * 0 *", "month"),
            ("* * * 13 *", "month"),
            ("* * * * 8", "day-of-week"),
            ("*/0 * * * *", "greater than zero"),
            ("* */x * * *", "step"),
            ("* * 5-1 * *", "starts after"),
            ("* * * JAN-", "month"),
            ("1,,2 * * * *", "empty list item"),
            ("1/2/3 * * * *", "more than one"),
            ("-1 * * * *", "minute"),
            ("1-2-3 * * * *", "minute"),
            ("* * * FOO *", "month"),
            ("@daily extra", "only token"),
            ("@reboot", "unknown macro"),
            ("@", "unknown macro"),
        ];
        for (expression, expected) in cases {
            let error = Schedule::parse(expression).unwrap_err();
            assert!(matches!(error, ScheduleError::Cron(_)), "{expression}");
            let message = error.to_string();
            assert!(
                message.contains(expected),
                "{expression}: expected {expected:?} in {message:?}"
            );
        }
    }

    #[test]
    fn weekday_names_are_case_insensitive_and_ranges_work() {
        let schedule = Schedule::parse("0 0 * * mon-fri").unwrap();
        assert!(!schedule.day_matches(2026, 3, 29)); // Sunday
        assert!(schedule.day_matches(2026, 3, 30)); // Monday
        assert!(schedule.day_matches(2026, 4, 3)); // Friday
        assert!(!schedule.day_matches(2026, 4, 4)); // Saturday
    }

    #[test]
    fn next_after_in_a_fixed_offset_uses_local_wall_time() {
        let zone = TimeZone::fixed("PlusTwo", 2 * 3600).unwrap();
        let schedule = Schedule::parse("0 9 * * *").unwrap();
        let after = utc_epoch(2026, 6, 1, 0, 0);
        let next = schedule.next_after(after, &zone).unwrap().unwrap();
        // 09:00 local (+02) is 07:00 UTC.
        assert_eq!(next, utc_epoch(2026, 6, 1, 7, 0));
    }

    #[test]
    fn spring_gap_fires_at_the_shifted_instant() {
        let zone = warsaw();
        let schedule = Schedule::parse("30 2 * * *").unwrap();
        // 2026-03-29 02:30 does not exist in Warsaw. It maps to 03:30 local,
        // which is 01:30 UTC (normal days are 00:30 UTC).
        let after = utc_epoch(2026, 3, 28, 12, 0);
        let next = schedule.next_after(after, &zone).unwrap().unwrap();
        assert_eq!(next, utc_epoch(2026, 3, 29, 1, 30));
        assert_eq!(
            zone.to_local(next).unwrap(),
            CivilDateTime::new(2026, 3, 29, 3, 30, 0).unwrap()
        );

        let previous = utc_epoch(2026, 3, 27, 12, 0);
        assert_eq!(
            schedule.next_after(previous, &zone).unwrap().unwrap(),
            utc_epoch(2026, 3, 28, 1, 30)
        );
    }

    #[test]
    fn fall_fold_fires_twice() {
        let zone = warsaw();
        let schedule = Schedule::parse("30 2 * * *").unwrap();
        let after = utc_epoch(2026, 10, 24, 12, 0);

        // First 02:30 is daylight (+02): 00:30 UTC.
        let first = schedule.next_after(after, &zone).unwrap().unwrap();
        assert_eq!(first, utc_epoch(2026, 10, 25, 0, 30));

        // Second 02:30 is standard (+01): 01:30 UTC, the same wall time again.
        let second = schedule.next_after(first, &zone).unwrap().unwrap();
        assert_eq!(second, utc_epoch(2026, 10, 25, 1, 30));

        // The next day is back to standard time: 01:30 UTC on the 26th.
        let third = schedule.next_after(second, &zone).unwrap().unwrap();
        assert_eq!(third, utc_epoch(2026, 10, 26, 1, 30));

        let batch = schedule.next_n(after, 3, &zone).unwrap();
        assert_eq!(batch, vec![first, second, third]);
    }

    #[test]
    fn gap_and_later_wall_time_do_not_produce_duplicate_instants() {
        // 03:30 exists and maps to the same UTC instant as the shifted 02:30
        // occurrence. `next_n` removes the duplicate.
        let zone = warsaw();
        let schedule = Schedule::parse("30 2,3 * * *").unwrap();
        let after = utc_epoch(2026, 3, 29, 0, 0);
        let next = schedule.next_n(after, 3, &zone).unwrap();
        // 02:30 gap -> 01:30 UTC; 03:30 -> 01:30 UTC (deduplicated);
        // next day 02:30 -> 00:30 UTC on March 30.
        assert_eq!(
            next,
            vec![
                utc_epoch(2026, 3, 29, 1, 30),
                utc_epoch(2026, 3, 30, 0, 30),
                utc_epoch(2026, 3, 30, 1, 30),
            ]
        );
    }

    #[test]
    fn matches_checks_calendar_fields_and_ignores_seconds() {
        let schedule = Schedule::parse("30 2 29 2 *").unwrap();
        let matching = CivilDateTime::new(2024, 2, 29, 2, 30, 59).unwrap();
        assert!(schedule.matches(&matching));
        let wrong_day = CivilDateTime::new(2025, 2, 28, 2, 30, 0).unwrap();
        assert!(!schedule.matches(&wrong_day));
    }

    #[test]
    fn display_returns_the_trimmed_expression() {
        let schedule = Schedule::parse("  0 0 * * *  ").unwrap();
        assert_eq!(schedule.to_string(), "0 0 * * *");
        assert_eq!(schedule.expression(), "0 0 * * *");
    }

    #[test]
    fn after_at_supported_range_edge_is_an_error() {
        let schedule = Schedule::parse("* * * * *").unwrap();
        let error = schedule.next_after(i64::MAX, &TimeZone::utc()).unwrap_err();
        assert!(matches!(error, ScheduleError::Time(_)));
    }
}
