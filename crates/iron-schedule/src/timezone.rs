//! Time zones: fixed offsets and caller-supplied daylight-saving rules.
//!
//! This crate does not bundle the IANA time-zone database. A caller supplies a
//! zone either as a fixed offset ([`TimeZone::fixed`]) or as a standard
//! offset, a daylight offset and two annual transition rules
//! ([`TimeZone::with_dst`]). The name is a label used in reports and persisted
//! state; it is never looked up in a database.
//!
//! ## Transition rules
//!
//! A [`TransitionRule`] names the first, second, third, fourth or last
//! `weekday` of a month and a local wall-clock time. The start rule is read in
//! the standard offset (clocks jump forward from standard to daylight). The
//! end rule is read in the daylight offset (clocks fall back from daylight to
//! standard). That matches the usual European and North American rules and
//! also works for southern-hemisphere zones, where the start month comes after
//! the end month and daylight time spans the new year.
//!
//! ## Gaps and folds
//!
//! A spring-forward transition removes a range of local wall times (a *gap*).
//! A fall-back transition repeats a range (a *fold*).
//!
//! * In a **gap**, [`TimeZone::resolve_local`] returns
//!   [`LocalResolution::Gap`], and [`TimeZone::local_to_utc`] chooses the
//!   instant shifted forward by the size of the gap. For example, in a zone
//!   that jumps from 02:00 to 03:00, local 02:30 resolves to the instant whose
//!   local time is 03:30.
//! * In a **fold**, [`TimeZone::resolve_local`] returns
//!   [`LocalResolution::Ambiguous`] with both instants. [`TimeZone::local_to_utc`]
//!   chooses the **earlier** instant (the daylight-time occurrence).
//!
//! Cron schedules use [`TimeZone::resolve_local`] directly: a schedule that
//! names a gap time fires once at the shifted instant, and a schedule that
//! names a fold time fires at both occurrences, because the local wall time
//! happens twice.
//!
//! ## Supported range
//!
//! Civil values cover years 1 through 9999. DST rules are evaluated for UTC
//! years -9999 through 10000; outside that window [`TimeZone::offset_at`]
//! returns the standard offset, which is outside the supported civil range
//! anyway.

use std::fmt;

use crate::civil::{
    civil_from_days, days_from_civil, days_in_month, weekday_from_days, CivilDateTime,
    SECONDS_PER_DAY,
};
use crate::error::ScheduleError;

/// Largest accepted absolute UTC offset: 18 hours.
const MAX_OFFSET_SECONDS: i32 = 18 * 3600;
/// Largest accepted daylight-saving shift: 3 hours.
const MAX_DST_DELTA_SECONDS: i32 = 3 * 3600;
/// Range of UTC years for which transition rules are evaluated.
const DST_YEAR_MIN: i64 = -9999;
const DST_YEAR_MAX: i64 = 10_000;

/// Which occurrence of a weekday within a month a transition rule names.
///
/// Every month has at least four of each weekday, and a last one. There is no
/// fifth variant because "fifth Sunday" does not exist in every month.
///
/// ```
/// use iron_schedule::WeekOfMonth;
///
/// let last = WeekOfMonth::Last;
/// assert_ne!(last, WeekOfMonth::First);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WeekOfMonth {
    /// The first matching weekday of the month.
    First,
    /// The second matching weekday of the month.
    Second,
    /// The third matching weekday of the month.
    Third,
    /// The fourth matching weekday of the month.
    Fourth,
    /// The last matching weekday of the month.
    Last,
}

/// One annual daylight-saving transition: a local wall-clock time on a
/// particular weekday of a month.
///
/// Construct it with [`TransitionRule::new`]. A start rule is interpreted in
/// the zone's standard offset; an end rule is interpreted in its daylight
/// offset.
///
/// ```
/// use iron_schedule::{TransitionRule, WeekOfMonth};
///
/// // Last Sunday in March at 02:00 local time.
/// let start = TransitionRule::new(3, WeekOfMonth::Last, 0, 2, 0).unwrap();
/// assert_eq!(start.month(), 3);
/// assert_eq!(start.week(), WeekOfMonth::Last);
/// assert_eq!(start.weekday(), 0);
/// assert_eq!(start.hour(), 2);
/// assert_eq!(start.minute(), 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TransitionRule {
    month: u32,
    week: WeekOfMonth,
    weekday: u32,
    hour: u32,
    minute: u32,
}

impl TransitionRule {
    /// Build a transition rule.
    ///
    /// `month` is `1..=12`, `weekday` is `0` (Sunday) through `6` (Saturday),
    /// `hour` is `0..=23`, and `minute` is `0..=59`.
    ///
    /// ```
    /// use iron_schedule::{ScheduleError, TransitionRule, WeekOfMonth};
    ///
    /// assert!(TransitionRule::new(1, WeekOfMonth::First, 7, 0, 0).is_err());
    /// assert!(matches!(
    ///     TransitionRule::new(13, WeekOfMonth::First, 0, 0, 0),
    ///     Err(ScheduleError::TimeZone(_))
    /// ));
    /// ```
    pub fn new(
        month: u32,
        week: WeekOfMonth,
        weekday: u32,
        hour: u32,
        minute: u32,
    ) -> Result<TransitionRule, ScheduleError> {
        if !(1..=12).contains(&month) {
            return Err(ScheduleError::TimeZone(format!(
                "transition month {month} is outside 1..=12"
            )));
        }
        if weekday > 6 {
            return Err(ScheduleError::TimeZone(format!(
                "transition weekday {weekday} is outside 0..=6 (0 is Sunday)"
            )));
        }
        if hour > 23 {
            return Err(ScheduleError::TimeZone(format!(
                "transition hour {hour} is outside 0..=23"
            )));
        }
        if minute > 59 {
            return Err(ScheduleError::TimeZone(format!(
                "transition minute {minute} is outside 0..=59"
            )));
        }
        Ok(TransitionRule {
            month,
            week,
            weekday,
            hour,
            minute,
        })
    }

    /// The month, 1 through 12.
    pub fn month(&self) -> u32 {
        self.month
    }

    /// Which weekday occurrence in the month.
    pub fn week(&self) -> WeekOfMonth {
        self.week
    }

    /// The weekday, 0 (Sunday) through 6 (Saturday).
    pub fn weekday(&self) -> u32 {
        self.weekday
    }

    /// The hour of the local wall-clock time.
    pub fn hour(&self) -> u32 {
        self.hour
    }

    /// The minute of the local wall-clock time.
    pub fn minute(&self) -> u32 {
        self.minute
    }

    /// Local wall-clock seconds from the Unix epoch's scalar origin for this
    /// rule in `year`. The caller subtracts the applicable offset.
    fn local_scalar(&self, year: i64) -> i64 {
        let day = occurrence_day(year, self.month, self.week, self.weekday);
        days_from_civil(year, self.month, day) * SECONDS_PER_DAY
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
    }
}

fn week_code(week: WeekOfMonth) -> u8 {
    match week {
        WeekOfMonth::First => 1,
        WeekOfMonth::Second => 2,
        WeekOfMonth::Third => 3,
        WeekOfMonth::Fourth => 4,
        WeekOfMonth::Last => 5,
    }
}

/// The day of month (`1..=days_in_month`) for the `week`th `weekday`.
fn occurrence_day(year: i64, month: u32, week: WeekOfMonth, weekday: u32) -> u32 {
    let first_day = days_from_civil(year, month, 1);
    let first_weekday = i64::from(weekday_from_days(first_day));
    let offset = (i64::from(weekday) - first_weekday).rem_euclid(7);
    let day = match week {
        WeekOfMonth::First => 1 + offset,
        WeekOfMonth::Second => 1 + offset + 7,
        WeekOfMonth::Third => 1 + offset + 14,
        WeekOfMonth::Fourth => 1 + offset + 21,
        WeekOfMonth::Last => {
            let last_day = days_in_month(year, month);
            let last_weekday = i64::from(weekday_from_days(days_from_civil(year, month, last_day)));
            i64::from(last_day) - (last_weekday - i64::from(weekday)).rem_euclid(7)
        }
    };
    day as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DstRule {
    daylight_offset: i32,
    start: TransitionRule,
    end: TransitionRule,
}

impl DstRule {
    fn start_utc(&self, year: i64, standard_offset: i32) -> i64 {
        self.start.local_scalar(year) - i64::from(standard_offset)
    }

    fn end_utc(&self, year: i64) -> i64 {
        self.end.local_scalar(year) - i64::from(self.daylight_offset)
    }

    /// Whether daylight time is active at `epoch_seconds` in UTC year `year`.
    ///
    /// Transitions for the previous, current and next year are collected and
    /// sorted, so this works for northern and southern hemisphere rules and
    /// for instants near a year boundary.
    fn active_at(&self, epoch_seconds: i64, year: i64, standard_offset: i32) -> bool {
        let mut events = Vec::with_capacity(6);
        for probe_year in (year - 1)..=(year + 1) {
            events.push((self.start_utc(probe_year, standard_offset), true));
            events.push((self.end_utc(probe_year), false));
        }
        events.sort_unstable_by_key(|&(at, to_daylight)| (at, to_daylight));
        let mut active = false;
        for (at, to_daylight) in events {
            if at <= epoch_seconds {
                active = to_daylight;
            } else {
                break;
            }
        }
        active
    }
}

/// How a local wall-clock time maps to UTC instants.
///
/// Returned by [`TimeZone::resolve_local`].
///
/// ```
/// use iron_schedule::{CivilDateTime, LocalResolution, TransitionRule, TimeZone, WeekOfMonth};
///
/// let zone = TimeZone::with_dst(
///     "Europe/Warsaw",
///     3600,
///     7200,
///     TransitionRule::new(3, WeekOfMonth::Last, 0, 2, 0).unwrap(),
///     TransitionRule::new(10, WeekOfMonth::Last, 0, 3, 0).unwrap(),
/// )
/// .unwrap();
///
/// let gap = CivilDateTime::new(2026, 3, 29, 2, 30, 0).unwrap();
/// assert!(matches!(zone.resolve_local(gap).unwrap(), LocalResolution::Gap { .. }));
///
/// let fold = CivilDateTime::new(2026, 10, 25, 2, 30, 0).unwrap();
/// let LocalResolution::Ambiguous { earlier, later } = zone.resolve_local(fold).unwrap() else {
///     panic!("expected an ambiguous local time");
/// };
/// assert!(earlier < later);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalResolution {
    /// The local time happens exactly once, at this UTC epoch second.
    Unique(i64),
    /// A fold: the local time happens twice. `earlier` is the daylight-time
    /// occurrence and `later` is the standard-time occurrence.
    Ambiguous {
        /// The first occurrence, in epoch seconds.
        earlier: i64,
        /// The second occurrence, in epoch seconds.
        later: i64,
    },
    /// A gap: the local time does not exist on the wall clock. `shifted` is
    /// the UTC instant obtained by shifting the local time forward by the
    /// size of the gap.
    Gap {
        /// The shifted instant, in epoch seconds.
        shifted: i64,
    },
}

/// A named fixed-offset or daylight-saving time zone.
///
/// The name is a label only; no time-zone database lookup happens. Build UTC
/// with [`TimeZone::utc`], a fixed offset with [`TimeZone::fixed`], or a zone
/// with annual DST transitions with [`TimeZone::with_dst`].
///
/// ```
/// use iron_schedule::{CivilDateTime, TimeZone};
///
/// let utc = TimeZone::utc();
/// let epoch = CivilDateTime::new(2026, 1, 1, 0, 0, 0).unwrap().to_epoch_seconds();
/// assert_eq!(utc.to_local(epoch).unwrap().hour(), 0);
/// assert_eq!(utc.offset_at(epoch), 0);
///
/// let india = TimeZone::fixed("Asia/Kolkata", 5 * 3600 + 1800).unwrap();
/// assert_eq!(india.to_local(epoch).unwrap().hour(), 5);
/// assert_eq!(india.to_local(epoch).unwrap().minute(), 30);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeZone {
    name: String,
    standard_offset: i32,
    dst: Option<DstRule>,
}

impl TimeZone {
    /// The UTC zone with a fixed offset of zero.
    ///
    /// ```
    /// use iron_schedule::TimeZone;
    ///
    /// let utc = TimeZone::utc();
    /// assert_eq!(utc.name(), "UTC");
    /// assert_eq!(utc.standard_offset(), 0);
    /// assert_eq!(utc.daylight_offset(), None);
    /// ```
    pub fn utc() -> TimeZone {
        TimeZone {
            name: "UTC".to_string(),
            standard_offset: 0,
            dst: None,
        }
    }

    /// A zone with a fixed offset east of UTC, in seconds.
    ///
    /// The offset must be between -18 and +18 hours inclusive. The name must
    /// not be empty or whitespace only.
    ///
    /// ```
    /// use iron_schedule::TimeZone;
    ///
    /// let zone = TimeZone::fixed("America/New_York", -5 * 3600).unwrap();
    /// assert_eq!(zone.standard_offset(), -18_000);
    /// assert!(TimeZone::fixed("bad", 18 * 3600 + 1).is_err());
    /// ```
    pub fn fixed(name: impl Into<String>, offset_seconds: i32) -> Result<TimeZone, ScheduleError> {
        let name = validate_name(name.into())?;
        validate_offset("standard", offset_seconds)?;
        Ok(TimeZone {
            name,
            standard_offset: offset_seconds,
            dst: None,
        })
    }

    /// A zone with annual daylight-saving transitions.
    ///
    /// `standard_offset_seconds` is the offset east of UTC outside daylight
    /// time; `daylight_offset_seconds` is the offset while daylight time is
    /// active. Both are within ±18 hours, daylight must be greater than
    /// standard, and the shift must be at most 3 hours. `start` is read in the
    /// standard offset and `end` in the daylight offset.
    ///
    /// The rules may describe a southern-hemisphere zone where the start comes
    /// later in the year than the end; the scheduler handles that case.
    ///
    /// ```
    /// use iron_schedule::{TimeZone, TransitionRule, WeekOfMonth};
    ///
    /// let warsaw = TimeZone::with_dst(
    ///     "Europe/Warsaw",
    ///     3600,
    ///     7200,
    ///     TransitionRule::new(3, WeekOfMonth::Last, 0, 2, 0).unwrap(),
    ///     TransitionRule::new(10, WeekOfMonth::Last, 0, 3, 0).unwrap(),
    /// )
    /// .unwrap();
    /// assert_eq!(warsaw.daylight_offset(), Some(7200));
    /// ```
    pub fn with_dst(
        name: impl Into<String>,
        standard_offset_seconds: i32,
        daylight_offset_seconds: i32,
        start: TransitionRule,
        end: TransitionRule,
    ) -> Result<TimeZone, ScheduleError> {
        let name = validate_name(name.into())?;
        validate_offset("standard", standard_offset_seconds)?;
        validate_offset("daylight", daylight_offset_seconds)?;
        if daylight_offset_seconds <= standard_offset_seconds {
            return Err(ScheduleError::TimeZone(format!(
                "daylight offset {daylight_offset_seconds} must be greater than standard offset {standard_offset_seconds}"
            )));
        }
        let delta = daylight_offset_seconds - standard_offset_seconds;
        if delta > MAX_DST_DELTA_SECONDS {
            return Err(ScheduleError::TimeZone(format!(
                "daylight saving shift of {delta} seconds is larger than the 3 hour limit"
            )));
        }
        if start == end {
            return Err(ScheduleError::TimeZone(
                "daylight saving start and end rules must differ".to_string(),
            ));
        }
        Ok(TimeZone {
            name,
            standard_offset: standard_offset_seconds,
            dst: Some(DstRule {
                daylight_offset: daylight_offset_seconds,
                start,
                end,
            }),
        })
    }

    /// The zone's label as supplied at construction.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The offset east of UTC outside daylight time, in seconds.
    pub fn standard_offset(&self) -> i32 {
        self.standard_offset
    }

    /// The offset east of UTC while daylight time is active, if this zone has
    /// daylight saving.
    pub fn daylight_offset(&self) -> Option<i32> {
        self.dst.map(|rule| rule.daylight_offset)
    }

    /// A stable fingerprint of the zone's offsets and transition rules.
    ///
    /// The name is deliberately not part of the fingerprint: two zones with
    /// the same label but different rules must reseed a persisted cursor.
    ///
    /// ```
    /// use iron_schedule::TimeZone;
    ///
    /// assert_eq!(TimeZone::utc().fingerprint(), "fixed:0");
    /// assert_ne!(
    ///     TimeZone::fixed("Zone", 3600).unwrap().fingerprint(),
    ///     TimeZone::fixed("Zone", 7200).unwrap().fingerprint()
    /// );
    /// ```
    pub fn fingerprint(&self) -> String {
        match self.dst {
            None => format!("fixed:{}", self.standard_offset),
            Some(rule) => format!(
                "dst:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
                self.standard_offset,
                rule.daylight_offset,
                rule.start.month,
                week_code(rule.start.week),
                rule.start.weekday,
                rule.start.hour,
                rule.start.minute,
                rule.end.month,
                week_code(rule.end.week),
                rule.end.weekday,
                rule.end.hour,
                rule.end.minute,
            ),
        }
    }

    /// The annual transition into daylight time, if any.
    pub fn dst_start(&self) -> Option<TransitionRule> {
        self.dst.map(|rule| rule.start)
    }

    /// The annual transition out of daylight time, if any.
    pub fn dst_end(&self) -> Option<TransitionRule> {
        self.dst.map(|rule| rule.end)
    }

    /// The offset east of UTC at a UTC epoch second, in seconds.
    ///
    /// For a zone with DST rules this checks the transitions around the UTC
    /// year of `epoch_seconds`. For epochs outside UTC years -9999 through
    /// 10000 the standard offset is returned; such epochs are also outside the
    /// crate's supported civil range.
    ///
    /// ```
    /// use iron_schedule::{TimeZone, TransitionRule, WeekOfMonth};
    ///
    /// let utc = TimeZone::utc();
    /// assert_eq!(utc.offset_at(0), 0);
    ///
    /// let fixed = TimeZone::fixed("Asia/Kolkata", 19_800).unwrap();
    /// assert_eq!(fixed.offset_at(0), 19_800);
    /// ```
    pub fn offset_at(&self, epoch_seconds: i64) -> i32 {
        let Some(rule) = self.dst else {
            return self.standard_offset;
        };
        let days = epoch_seconds.div_euclid(SECONDS_PER_DAY);
        let min_days = days_from_civil(DST_YEAR_MIN, 1, 1);
        let max_days = days_from_civil(DST_YEAR_MAX, 12, 31);
        if days < min_days || days > max_days {
            return self.standard_offset;
        }
        let (year, _, _) = civil_from_days(days);
        if rule.active_at(epoch_seconds, year, self.standard_offset) {
            rule.daylight_offset
        } else {
            self.standard_offset
        }
    }

    /// Convert a UTC epoch second to the local civil time in this zone.
    ///
    /// Returns [`ScheduleError::Time`] when the local time falls outside years
    /// 1 through 9999 or the addition overflows.
    ///
    /// ```
    /// use iron_schedule::{CivilDateTime, TimeZone};
    ///
    /// let utc = TimeZone::utc();
    /// let epoch = CivilDateTime::new(2026, 6, 1, 12, 0, 0).unwrap().to_epoch_seconds();
    /// let fixed = TimeZone::fixed("PlusTwo", 2 * 3600).unwrap();
    /// assert_eq!(
    ///     fixed.to_local(epoch).unwrap(),
    ///     CivilDateTime::new(2026, 6, 1, 14, 0, 0).unwrap()
    /// );
    /// assert_eq!(utc.to_local(epoch).unwrap().hour(), 12);
    /// ```
    pub fn to_local(&self, epoch_seconds: i64) -> Result<CivilDateTime, ScheduleError> {
        let offset = self.offset_at(epoch_seconds);
        let local_scalar = epoch_seconds
            .checked_add(i64::from(offset))
            .ok_or_else(|| ScheduleError::Time("offset addition overflowed".to_string()))?;
        CivilDateTime::from_epoch_seconds(local_scalar)
    }

    /// Resolve a local civil time to UTC, reporting gaps and folds.
    ///
    /// * A unique local time returns [`LocalResolution::Unique`].
    /// * A repeated local time returns [`LocalResolution::Ambiguous`] with the
    ///   earlier (daylight) and later (standard) instants.
    /// * A skipped local time returns [`LocalResolution::Gap`] with the
    ///   instant shifted forward by the gap.
    ///
    /// ```
    /// use iron_schedule::{CivilDateTime, LocalResolution, TimeZone};
    ///
    /// let zone = TimeZone::fixed("MinusFive", -5 * 3600).unwrap();
    /// let local = CivilDateTime::new(2026, 1, 1, 12, 0, 0).unwrap();
    /// let resolution = zone.resolve_local(local).unwrap();
    /// assert_eq!(
    ///     resolution,
    ///     LocalResolution::Unique(CivilDateTime::new(2026, 1, 1, 17, 0, 0).unwrap().to_epoch_seconds())
    /// );
    /// ```
    pub fn resolve_local(&self, local: CivilDateTime) -> Result<LocalResolution, ScheduleError> {
        let local_scalar = local.to_epoch_seconds();
        let Some(rule) = self.dst else {
            let utc = local_scalar
                .checked_sub(i64::from(self.standard_offset))
                .ok_or_else(|| ScheduleError::Time("offset subtraction overflowed".to_string()))?;
            return Ok(LocalResolution::Unique(utc));
        };

        let mut candidates = [0_i64; 2];
        let mut count = 0;
        for offset in [self.standard_offset, rule.daylight_offset] {
            let candidate = local_scalar
                .checked_sub(i64::from(offset))
                .ok_or_else(|| ScheduleError::Time("offset subtraction overflowed".to_string()))?;
            if self.offset_at(candidate) == offset {
                candidates[count] = candidate;
                count += 1;
            }
        }
        match count {
            0 => {
                let shifted = local_scalar
                    .checked_sub(i64::from(self.standard_offset))
                    .ok_or_else(|| {
                        ScheduleError::Time("offset subtraction overflowed".to_string())
                    })?;
                Ok(LocalResolution::Gap { shifted })
            }
            1 => Ok(LocalResolution::Unique(candidates[0])),
            _ => {
                let earlier = candidates[0].min(candidates[1]);
                let later = candidates[0].max(candidates[1]);
                Ok(LocalResolution::Ambiguous { earlier, later })
            }
        }
    }

    /// Convert a local civil time to the chosen UTC epoch second.
    ///
    /// This is [`TimeZone::resolve_local`] with a fixed policy: the earlier
    /// instant for an ambiguous fold time, and the forward-shifted instant for
    /// a gap. Use `resolve_local` when the caller needs both fold instants or
    /// needs to distinguish a gap.
    ///
    /// ```
    /// use iron_schedule::{CivilDateTime, TimeZone};
    ///
    /// let utc = TimeZone::utc();
    /// let local = CivilDateTime::new(2026, 1, 1, 0, 0, 0).unwrap();
    /// assert_eq!(utc.local_to_utc(local).unwrap(), local.to_epoch_seconds());
    /// ```
    pub fn local_to_utc(&self, local: CivilDateTime) -> Result<i64, ScheduleError> {
        match self.resolve_local(local)? {
            LocalResolution::Unique(instant) => Ok(instant),
            LocalResolution::Ambiguous { earlier, .. } => Ok(earlier),
            LocalResolution::Gap { shifted } => Ok(shifted),
        }
    }
}

impl fmt::Display for TimeZone {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.dst {
            None => {
                write!(formatter, "{} (", self.name)?;
                write_offset(formatter, self.standard_offset)?;
                formatter.write_str(")")
            }
            Some(rule) => {
                write!(formatter, "{} (", self.name)?;
                write_offset(formatter, self.standard_offset)?;
                formatter.write_str("/")?;
                write_offset(formatter, rule.daylight_offset)?;
                formatter.write_str(")")
            }
        }
    }
}

fn write_offset(formatter: &mut fmt::Formatter<'_>, offset_seconds: i32) -> fmt::Result {
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let total = offset_seconds.unsigned_abs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    write!(formatter, "UTC{sign}{hours:02}:{minutes:02}")
}

fn validate_name(name: String) -> Result<String, ScheduleError> {
    if name.trim().is_empty() {
        return Err(ScheduleError::TimeZone(
            "time zone name must not be empty".to_string(),
        ));
    }
    Ok(name)
}

fn validate_offset(which: &str, offset_seconds: i32) -> Result<(), ScheduleError> {
    if offset_seconds.abs() > MAX_OFFSET_SECONDS {
        return Err(ScheduleError::TimeZone(format!(
            "{which} offset {offset_seconds} seconds is outside the ±18 hour limit"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn new_york() -> TimeZone {
        TimeZone::with_dst(
            "America/New_York",
            -5 * 3600,
            -4 * 3600,
            TransitionRule::new(3, WeekOfMonth::Second, 0, 2, 0).unwrap(),
            TransitionRule::new(11, WeekOfMonth::First, 0, 2, 0).unwrap(),
        )
        .unwrap()
    }

    fn sydney() -> TimeZone {
        TimeZone::with_dst(
            "Australia/Sydney",
            10 * 3600,
            11 * 3600,
            TransitionRule::new(10, WeekOfMonth::First, 0, 2, 0).unwrap(),
            TransitionRule::new(4, WeekOfMonth::First, 0, 3, 0).unwrap(),
        )
        .unwrap()
    }

    fn civil(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> CivilDateTime {
        CivilDateTime::new(year, month, day, hour, minute, 0).unwrap()
    }

    #[test]
    fn utc_round_trips() {
        let zone = TimeZone::utc();
        let local = civil(2026, 12, 17, 14, 30);
        let epoch = zone.local_to_utc(local).unwrap();
        assert_eq!(epoch, local.to_epoch_seconds());
        assert_eq!(zone.to_local(epoch).unwrap(), local);
        assert_eq!(zone.offset_at(epoch), 0);
    }

    #[test]
    fn fixed_offsets_work_in_both_directions() {
        let plus530 = TimeZone::fixed("Asia/Kolkata", 5 * 3600 + 1800).unwrap();
        let local = civil(2026, 6, 1, 12, 0);
        let utc = plus530.local_to_utc(local).unwrap();
        assert_eq!(utc, civil(2026, 6, 1, 6, 30).to_epoch_seconds());
        assert_eq!(plus530.to_local(utc).unwrap(), local);
        assert_eq!(plus530.daylight_offset(), None);
        assert_eq!(plus530.dst_start(), None);
        assert_eq!(plus530.dst_end(), None);

        let minus8 = TimeZone::fixed("MinusEight", -8 * 3600).unwrap();
        let local = civil(2026, 1, 1, 2, 0);
        let utc = minus8.local_to_utc(local).unwrap();
        assert_eq!(utc, civil(2026, 1, 1, 10, 0).to_epoch_seconds());
        assert_eq!(minus8.to_local(utc).unwrap(), local);
    }

    #[test]
    fn invalid_zones_and_rules_are_rejected() {
        assert!(TimeZone::fixed("", 0).is_err());
        assert!(TimeZone::fixed("   ", 0).is_err());
        assert!(TimeZone::fixed("too-far", 18 * 3600 + 1).is_err());
        assert!(TimeZone::fixed("too-far-neg", -18 * 3600 - 1).is_err());

        let start = TransitionRule::new(3, WeekOfMonth::Last, 0, 2, 0).unwrap();
        let end = TransitionRule::new(10, WeekOfMonth::Last, 0, 3, 0).unwrap();
        assert!(TimeZone::with_dst("x", 3600, 3600, start, end).is_err());
        assert!(TimeZone::with_dst("x", 2 * 3600, 3600, start, end).is_err());
        assert!(TimeZone::with_dst("x", 0, 4 * 3600, start, end).is_err());
        assert!(TimeZone::with_dst("x", 0, 3600, start, start).is_err());
        assert!(TimeZone::with_dst("x", 0, 25 * 3600, start, end).is_err());

        assert!(TransitionRule::new(0, WeekOfMonth::First, 0, 0, 0).is_err());
        assert!(TransitionRule::new(1, WeekOfMonth::First, 7, 0, 0).is_err());
        assert!(TransitionRule::new(1, WeekOfMonth::First, 0, 24, 0).is_err());
        assert!(TransitionRule::new(1, WeekOfMonth::First, 0, 0, 60).is_err());
    }

    #[test]
    fn warsaw_transitions_happen_at_the_expected_utc_instants() {
        let zone = warsaw();
        // Start: last Sunday in March 2026 is the 29th. 02:00 standard (+01)
        // is 01:00 UTC.
        let start = civil(2026, 3, 29, 1, 0).to_epoch_seconds();
        assert_eq!(zone.offset_at(start - 1), 3600);
        assert_eq!(zone.offset_at(start), 7200);
        assert_eq!(
            zone.to_local(start - 60).unwrap(),
            civil(2026, 3, 29, 1, 59)
        );
        assert_eq!(zone.to_local(start - 1).unwrap().second(), 59);
        assert_eq!(zone.to_local(start).unwrap(), civil(2026, 3, 29, 3, 0));

        // End: last Sunday in October 2026 is the 25th. 03:00 daylight (+02)
        // is 01:00 UTC.
        let end = civil(2026, 10, 25, 1, 0).to_epoch_seconds();
        assert_eq!(zone.offset_at(end - 1), 7200);
        assert_eq!(zone.offset_at(end), 3600);
        assert_eq!(zone.to_local(end - 60).unwrap(), civil(2026, 10, 25, 2, 59));
        assert_eq!(zone.to_local(end).unwrap(), civil(2026, 10, 25, 2, 0));
    }

    #[test]
    fn warsaw_gap_local_times_shift_forward() {
        let zone = warsaw();
        for (hour, minute, shifted_hour) in [(2, 0, 3), (2, 1, 3), (2, 30, 3), (2, 59, 3)] {
            let local = civil(2026, 3, 29, hour, minute);
            let resolution = zone.resolve_local(local).unwrap();
            let LocalResolution::Gap { shifted } = resolution else {
                panic!("{local} should be in the spring gap, got {resolution:?}");
            };
            let after = zone.to_local(shifted).unwrap();
            assert_eq!(after, civil(2026, 3, 29, shifted_hour, minute));
            assert_eq!(zone.local_to_utc(local).unwrap(), shifted);
        }
        // 01:59 is still standard time and 03:00 is already daylight time.
        let before = civil(2026, 3, 29, 1, 59);
        assert!(matches!(
            zone.resolve_local(before).unwrap(),
            LocalResolution::Unique(_)
        ));
        let after = civil(2026, 3, 29, 3, 0);
        assert_eq!(
            zone.resolve_local(after).unwrap(),
            LocalResolution::Unique(civil(2026, 3, 29, 1, 0).to_epoch_seconds())
        );
    }

    #[test]
    fn warsaw_fold_local_times_are_ambiguous_and_choose_earlier() {
        let zone = warsaw();
        for minute in [0, 1, 30, 59] {
            let local = civil(2026, 10, 25, 2, minute);
            let resolution = zone.resolve_local(local).unwrap();
            let LocalResolution::Ambiguous { earlier, later } = resolution else {
                panic!("{local} should be in the autumn fold, got {resolution:?}");
            };
            assert_eq!(earlier, civil(2026, 10, 25, 0, minute).to_epoch_seconds());
            assert_eq!(later, civil(2026, 10, 25, 1, minute).to_epoch_seconds());
            assert_eq!(zone.to_local(earlier).unwrap(), local);
            assert_eq!(zone.to_local(later).unwrap(), local);
            assert_eq!(zone.local_to_utc(local).unwrap(), earlier);
        }
        // 01:59 daylight (23:59 UTC on the 24th) and 03:00 standard (02:00 UTC)
        // are unique.
        let before = civil(2026, 10, 25, 1, 59);
        assert_eq!(
            zone.resolve_local(before).unwrap(),
            LocalResolution::Unique(civil(2026, 10, 24, 23, 59).to_epoch_seconds())
        );
        let after = civil(2026, 10, 25, 3, 0);
        assert_eq!(
            zone.resolve_local(after).unwrap(),
            LocalResolution::Unique(civil(2026, 10, 25, 2, 0).to_epoch_seconds())
        );
    }

    #[test]
    fn new_york_dst_rules_use_second_sunday_and_first_sunday() {
        let zone = new_york();
        // 2026-03-08 is the second Sunday in March.
        let start = civil(2026, 3, 8, 7, 0).to_epoch_seconds();
        assert_eq!(zone.offset_at(start - 1), -5 * 3600);
        assert_eq!(zone.offset_at(start), -4 * 3600);
        // 2026-11-01 is the first Sunday in November.
        let end = civil(2026, 11, 1, 6, 0).to_epoch_seconds();
        assert_eq!(zone.offset_at(end - 1), -4 * 3600);
        assert_eq!(zone.offset_at(end), -5 * 3600);
        // January is standard, July is daylight.
        assert_eq!(
            zone.to_local(civil(2026, 1, 15, 12, 0).to_epoch_seconds())
                .unwrap(),
            civil(2026, 1, 15, 7, 0)
        );
        assert_eq!(
            zone.to_local(civil(2026, 7, 15, 12, 0).to_epoch_seconds())
                .unwrap(),
            civil(2026, 7, 15, 8, 0)
        );
    }

    #[test]
    fn southern_hemisphere_daylight_spans_the_new_year() {
        let zone = sydney();
        let january = civil(2026, 1, 15, 12, 0).to_epoch_seconds();
        let july = civil(2026, 7, 15, 12, 0).to_epoch_seconds();
        let december = civil(2026, 12, 15, 12, 0).to_epoch_seconds();
        assert_eq!(zone.offset_at(january), 11 * 3600);
        assert_eq!(zone.offset_at(july), 10 * 3600);
        assert_eq!(zone.offset_at(december), 11 * 3600);
        assert_eq!(zone.to_local(january).unwrap(), civil(2026, 1, 15, 23, 0));
        assert_eq!(zone.to_local(july).unwrap(), civil(2026, 7, 15, 22, 0));

        // 2026-04-05 is the first Sunday in April: 03:00 daylight (+11) is
        // 16:00 UTC on April 4.
        let end = civil(2026, 4, 4, 16, 0).to_epoch_seconds();
        assert_eq!(zone.offset_at(end - 1), 11 * 3600);
        assert_eq!(zone.offset_at(end), 10 * 3600);

        // 2026-10-04 is the first Sunday in October: 02:00 standard (+10) is
        // 16:00 UTC on October 3.
        let start = civil(2026, 10, 3, 16, 0).to_epoch_seconds();
        assert_eq!(zone.offset_at(start - 1), 10 * 3600);
        assert_eq!(zone.offset_at(start), 11 * 3600);

        // The DST transitions at the boundary of a UTC year are handled:
        // just before 2026 and just after 2026 both see daylight time.
        let new_year = civil(2026, 1, 1, 0, 0).to_epoch_seconds();
        assert_eq!(zone.offset_at(new_year - 1), 11 * 3600);
        assert_eq!(zone.offset_at(new_year), 11 * 3600);
    }

    #[test]
    fn last_and_fourth_weekday_occurrences_are_calculated() {
        assert_eq!(occurrence_day(2026, 3, WeekOfMonth::Last, 0), 29);
        assert_eq!(occurrence_day(2026, 10, WeekOfMonth::Last, 0), 25);
        assert_eq!(occurrence_day(2026, 3, WeekOfMonth::Second, 0), 8);
        assert_eq!(occurrence_day(2026, 11, WeekOfMonth::First, 0), 1);
        assert_eq!(occurrence_day(2026, 12, WeekOfMonth::Fourth, 4), 24);
        // A month where the first is already Sunday.
        assert_eq!(occurrence_day(2026, 11, WeekOfMonth::First, 0), 1);
        assert_eq!(occurrence_day(2026, 11, WeekOfMonth::Last, 6), 28);
    }

    #[test]
    fn extreme_epochs_do_not_panic() {
        let zone = warsaw();
        assert_eq!(zone.offset_at(i64::MIN), 3600);
        assert_eq!(zone.offset_at(i64::MAX), 3600);
        assert!(matches!(
            zone.to_local(i64::MAX),
            Err(ScheduleError::Time(_))
        ));
        assert!(matches!(
            zone.to_local(i64::MIN),
            Err(ScheduleError::Time(_))
        ));
        let plus = TimeZone::fixed("Plus18", 18 * 3600).unwrap();
        let max = CivilDateTime::new(9999, 12, 31, 23, 59, 59)
            .unwrap()
            .to_epoch_seconds();
        assert!(matches!(plus.to_local(max), Err(ScheduleError::Time(_))));
    }

    #[test]
    fn display_names_the_offsets() {
        assert_eq!(warsaw().to_string(), "Europe/Warsaw (UTC+01:00/UTC+02:00)");
        assert_eq!(TimeZone::utc().to_string(), "UTC (UTC+00:00)");
        assert_eq!(
            TimeZone::fixed("India", 19_800).unwrap().to_string(),
            "India (UTC+05:30)"
        );
        assert_eq!(
            TimeZone::fixed("New York", -5 * 3600).unwrap().to_string(),
            "New York (UTC-05:00)"
        );
    }
}
