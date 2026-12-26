//! Time-zone-free civil dates and times, and the integer math behind them.
//!
//! The implementation uses Howard Hinnant's proleptic Gregorian algorithms,
//! with days counted from 1970-01-01. It has no dependency on the system
//! time-zone database or on a calendar library.
//!
//! Public [`CivilDateTime`] values cover years 1 through 9999. An epoch second
//! is a UTC instant counted from 1970-01-01T00:00:00Z, with no leap seconds.

use std::fmt;

use crate::error::ScheduleError;

/// The first supported civil year.
pub(crate) const MIN_YEAR: i64 = 1;
/// The last supported civil year.
pub(crate) const MAX_YEAR: i64 = 9999;
pub(crate) const SECONDS_PER_DAY: i64 = 86_400;

/// A date and wall-clock time with no time zone attached.
///
/// A `CivilDateTime` is what a clock on the wall shows in some time zone.
/// [`TimeZone`](crate::TimeZone) converts it to and from an epoch second.
/// Fields are validated at construction; use [`CivilDateTime::new`] or
/// [`CivilDateTime::from_epoch_seconds`].
///
/// ```
/// use iron_schedule::CivilDateTime;
///
/// let civil = CivilDateTime::new(2026, 3, 29, 2, 30, 0).unwrap();
/// assert_eq!(civil.year(), 2026);
/// assert_eq!(civil.weekday(), 0, "2026-03-29 is a Sunday");
/// assert_eq!(civil.to_string(), "2026-03-29 02:30:00");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilDateTime {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

impl CivilDateTime {
    /// Build a civil date and time, rejecting out-of-range fields.
    ///
    /// `year` must be in `1..=9999`, `month` in `1..=12`, `day` must exist in
    /// that month (leap years follow the Gregorian rule), `hour` in `0..=23`,
    /// `minute` in `0..=59`, and `second` in `0..=59`.
    ///
    /// ```
    /// use iron_schedule::{CivilDateTime, ScheduleError};
    ///
    /// assert!(CivilDateTime::new(2024, 2, 29, 12, 0, 0).is_ok());
    /// assert!(matches!(
    ///     CivilDateTime::new(2100, 2, 29, 12, 0, 0),
    ///     Err(ScheduleError::Time(_))
    /// ));
    /// ```
    pub fn new(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Result<CivilDateTime, ScheduleError> {
        if !(1..=9999).contains(&year) {
            return Err(ScheduleError::Time(format!(
                "year {year} is outside the supported range 1..=9999"
            )));
        }
        if !(1..=12).contains(&month) {
            return Err(ScheduleError::Time(format!(
                "month {month} is outside 1..=12"
            )));
        }
        let last_day = days_in_month(i64::from(year), month);
        if day == 0 || day > last_day {
            return Err(ScheduleError::Time(format!(
                "day {day} does not exist in {year:04}-{month:02}; the month has {last_day} days"
            )));
        }
        if hour > 23 {
            return Err(ScheduleError::Time(format!(
                "hour {hour} is outside 0..=23"
            )));
        }
        if minute > 59 {
            return Err(ScheduleError::Time(format!(
                "minute {minute} is outside 0..=59"
            )));
        }
        if second > 59 {
            return Err(ScheduleError::Time(format!(
                "second {second} is outside 0..=59"
            )));
        }
        Ok(CivilDateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
        })
    }

    /// Convert a UTC epoch second to a civil date and time.
    ///
    /// Returns [`ScheduleError::Time`] when the result falls outside years 1
    /// through 9999. Negative epoch seconds are valid and name dates before
    /// 1970.
    ///
    /// ```
    /// use iron_schedule::CivilDateTime;
    ///
    /// let civil = CivilDateTime::from_epoch_seconds(0).unwrap();
    /// assert_eq!(civil, CivilDateTime::new(1970, 1, 1, 0, 0, 0).unwrap());
    ///
    /// let before = CivilDateTime::from_epoch_seconds(-1).unwrap();
    /// assert_eq!(before, CivilDateTime::new(1969, 12, 31, 23, 59, 59).unwrap());
    /// ```
    pub fn from_epoch_seconds(epoch_seconds: i64) -> Result<CivilDateTime, ScheduleError> {
        let days = epoch_seconds.div_euclid(SECONDS_PER_DAY);
        let min_days = days_from_civil(MIN_YEAR, 1, 1);
        let max_days = days_from_civil(MAX_YEAR, 12, 31);
        if days < min_days || days > max_days {
            return Err(ScheduleError::Time(format!(
                "epoch second {epoch_seconds} is outside civil years 1..=9999"
            )));
        }
        let rem = epoch_seconds.rem_euclid(SECONDS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        Ok(CivilDateTime {
            year: year as i32,
            month,
            day,
            hour: (rem / 3600) as u32,
            minute: ((rem % 3600) / 60) as u32,
            second: (rem % 60) as u32,
        })
    }

    /// The year, 1 through 9999.
    pub fn year(&self) -> i32 {
        self.year
    }

    /// The month, 1 through 12.
    pub fn month(&self) -> u32 {
        self.month
    }

    /// The day of the month, starting at 1.
    pub fn day(&self) -> u32 {
        self.day
    }

    /// The hour of the day, 0 through 23.
    pub fn hour(&self) -> u32 {
        self.hour
    }

    /// The minute of the hour, 0 through 59.
    pub fn minute(&self) -> u32 {
        self.minute
    }

    /// The second of the minute, 0 through 59.
    pub fn second(&self) -> u32 {
        self.second
    }

    /// The weekday: 0 is Sunday, 1 is Monday, ..., 6 is Saturday.
    ///
    /// ```
    /// use iron_schedule::CivilDateTime;
    ///
    /// let thursday = CivilDateTime::new(1970, 1, 1, 0, 0, 0).unwrap();
    /// assert_eq!(thursday.weekday(), 4);
    /// ```
    pub fn weekday(&self) -> u32 {
        weekday_from_days(self.days())
    }

    /// Interpret this civil value as if it were UTC and return epoch seconds.
    ///
    /// This is the arithmetic scalar used by time-zone resolution; it is not
    /// the UTC instant of a local time unless the zone is UTC.
    pub fn to_epoch_seconds(&self) -> i64 {
        self.days() * SECONDS_PER_DAY
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }

    fn days(&self) -> i64 {
        days_from_civil(i64::from(self.year), self.month, self.day)
    }
}

impl fmt::Display for CivilDateTime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// True when `year` has 366 days in the proleptic Gregorian calendar.
pub(crate) fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Number of days in `month` of `year`.
pub(crate) fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
///
/// The year is an `i64` so internal transition probes can look one year past
/// the public 1..=9999 range; callers keep it within a small safe range.
pub(crate) fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Inverse of [`days_from_civil`]: `(year, month, day)` for days since 1970-01-01.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

/// Weekday for days since 1970-01-01: 0 Sunday through 6 Saturday.
pub(crate) fn weekday_from_days(days: i64) -> u32 {
    // 1970-01-01 was a Thursday (4).
    (days + 4).rem_euclid(7) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_zero_is_the_unix_epoch() {
        let civil = CivilDateTime::from_epoch_seconds(0).unwrap();
        assert_eq!(civil, CivilDateTime::new(1970, 1, 1, 0, 0, 0).unwrap());
        assert_eq!(civil.to_epoch_seconds(), 0);
        assert_eq!(civil.weekday(), 4);
    }

    #[test]
    fn negative_epochs_use_euclidean_division() {
        let civil = CivilDateTime::from_epoch_seconds(-1).unwrap();
        assert_eq!(civil, CivilDateTime::new(1969, 12, 31, 23, 59, 59).unwrap());
        assert_eq!(civil.to_epoch_seconds(), -1);
        let day = CivilDateTime::from_epoch_seconds(-86_400).unwrap();
        assert_eq!(day, CivilDateTime::new(1969, 12, 31, 0, 0, 0).unwrap());
    }

    #[test]
    fn round_trips_dates_across_the_supported_range() {
        let samples = [
            (1, 1, 1, 0, 0, 0),
            (1, 12, 31, 23, 59, 59),
            (1600, 2, 29, 12, 34, 56),
            (1900, 3, 1, 0, 0, 0),
            (1970, 1, 1, 0, 0, 0),
            (2000, 2, 29, 23, 59, 59),
            (2024, 2, 29, 8, 15, 0),
            (2026, 12, 31, 23, 59, 59),
            (2100, 2, 28, 12, 0, 0),
            (9999, 12, 31, 23, 59, 59),
        ];
        for (year, month, day, hour, minute, second) in samples {
            let civil = CivilDateTime::new(year, month, day, hour, minute, second).unwrap();
            let epoch = civil.to_epoch_seconds();
            let back = CivilDateTime::from_epoch_seconds(epoch).unwrap();
            assert_eq!(back, civil, "round trip failed for {civil}");
        }
    }

    #[test]
    fn weekdays_match_known_dates() {
        assert_eq!(
            CivilDateTime::new(2000, 1, 1, 0, 0, 0).unwrap().weekday(),
            6
        );
        assert_eq!(
            CivilDateTime::new(2024, 2, 29, 0, 0, 0).unwrap().weekday(),
            4
        );
        assert_eq!(
            CivilDateTime::new(2026, 3, 29, 0, 0, 0).unwrap().weekday(),
            0
        );
        assert_eq!(
            CivilDateTime::new(2026, 12, 17, 0, 0, 0).unwrap().weekday(),
            4
        );
    }

    #[test]
    fn leap_years_follow_the_gregorian_rule() {
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2100));
        assert!(is_leap_year(2400));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2025, 2), 28);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2026, 4), 30);
        assert_eq!(days_in_month(2026, 12), 31);
    }

    #[test]
    fn invalid_fields_are_rejected() {
        let cases = [
            (0, 1, 1, 0, 0, 0),
            (10_000, 1, 1, 0, 0, 0),
            (2026, 0, 1, 0, 0, 0),
            (2026, 13, 1, 0, 0, 0),
            (2026, 2, 29, 0, 0, 0),
            (2024, 2, 30, 0, 0, 0),
            (2026, 4, 31, 0, 0, 0),
            (2026, 1, 0, 0, 0, 0),
            (2026, 1, 1, 24, 0, 0),
            (2026, 1, 1, 0, 60, 0),
            (2026, 1, 1, 0, 0, 60),
        ];
        for (y, m, d, h, min, s) in cases {
            let error = CivilDateTime::new(y, m, d, h, min, s).unwrap_err();
            assert!(matches!(error, ScheduleError::Time(_)));
        }
    }

    #[test]
    fn epoch_outside_the_civil_range_is_an_error() {
        let before = CivilDateTime::new(1, 1, 1, 0, 0, 0)
            .unwrap()
            .to_epoch_seconds()
            - 1;
        let after = CivilDateTime::new(9999, 12, 31, 23, 59, 59)
            .unwrap()
            .to_epoch_seconds()
            + 1;
        assert!(matches!(
            CivilDateTime::from_epoch_seconds(before),
            Err(ScheduleError::Time(_))
        ));
        assert!(matches!(
            CivilDateTime::from_epoch_seconds(after),
            Err(ScheduleError::Time(_))
        ));
        assert!(matches!(
            CivilDateTime::from_epoch_seconds(i64::MIN),
            Err(ScheduleError::Time(_))
        ));
        assert!(matches!(
            CivilDateTime::from_epoch_seconds(i64::MAX),
            Err(ScheduleError::Time(_))
        ));
    }

    #[test]
    fn display_pads_all_fields() {
        let civil = CivilDateTime::new(2026, 3, 9, 2, 5, 7).unwrap();
        assert_eq!(civil.to_string(), "2026-03-09 02:05:07");
    }
}
