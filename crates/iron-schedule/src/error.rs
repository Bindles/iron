//! The error type returned by every fallible operation in this crate.

use std::fmt;

/// Everything that can go wrong in `iron-schedule`.
///
/// The variants carry a short message with the expression, path or value that
/// caused the error. No operation in this crate panics for bad input; invalid
/// cron expressions, time-zone rules, lease state and files all become one of
/// these variants.
///
/// ```
/// use iron_schedule::{Schedule, ScheduleError};
///
/// let error = Schedule::parse("61 * * * *").unwrap_err();
/// assert!(matches!(error, ScheduleError::Cron(_)));
/// assert!(error.to_string().contains("minute"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleError {
    /// A cron expression could not be parsed or has no valid occurrence.
    Cron(String),
    /// A time-zone offset, DST rule or transition is invalid.
    TimeZone(String),
    /// A civil timestamp is outside the supported range (years 1 through 9999).
    Time(String),
    /// A leader lease file could not be read, written or held.
    Lease(String),
    /// Scheduler state could not be loaded, validated or saved.
    State(String),
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScheduleError::Cron(message) => write!(formatter, "invalid cron schedule: {message}"),
            ScheduleError::TimeZone(message) => write!(formatter, "invalid time zone: {message}"),
            ScheduleError::Time(message) => write!(formatter, "time out of range: {message}"),
            ScheduleError::Lease(message) => write!(formatter, "leader lease error: {message}"),
            ScheduleError::State(message) => write!(formatter, "scheduler state error: {message}"),
        }
    }
}

impl std::error::Error for ScheduleError {}
