//! Executable specification views for rate limits and idempotency records.
//!
//! The functions here are total, panic-free reference calculations over plain
//! values. Contracts, tests and Kani harnesses use them to state what the
//! production operations must do without depending on the locks or maps.

use std::time::Duration;

/// The smallest refill rate, in tokens per second, that [`crate::Limit::new`]
/// accepts.
pub const MIN_REFILL_PER_SECOND: f64 = 1e-9;

/// The smallest retry-after hint, in seconds, that a [`crate::Decision::Deny`]
/// reports.
pub const MIN_RETRY_AFTER_SECONDS: f64 = 0.001;

/// Whether `capacity` and `refill_per_second` form a valid limit.
pub fn valid_limit(capacity: u32, refill_per_second: f64) -> bool {
    capacity >= 1 && refill_per_second.is_finite() && refill_per_second >= MIN_REFILL_PER_SECOND
}

/// Tokens in a bucket after `elapsed_secs` at `refill_per_second`, capped at
/// `capacity`.
pub fn refill_tokens(tokens: f64, capacity: u32, refill_per_second: f64, elapsed_secs: f64) -> f64 {
    (tokens + elapsed_secs * refill_per_second).min(f64::from(capacity))
}

/// Whether a bucket with `tokens` tokens allows one request.
pub fn allows(tokens: f64) -> bool {
    tokens >= 1.0
}

/// Whole tokens left after allowing one request from a bucket whose
/// post-refill token count is `tokens`.
pub fn remaining_after_allow(tokens: f64) -> u32 {
    (tokens - 1.0).floor() as u32
}

/// The lower-bound wait, in seconds, before a denied bucket (`tokens < 1`)
/// allows one request.
pub fn retry_after_seconds(tokens: f64, refill_per_second: f64) -> f64 {
    ((1.0 - tokens) / refill_per_second).max(MIN_RETRY_AFTER_SECONDS)
}

/// The state of one idempotency key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    /// No entry exists for the key.
    Missing,
    /// A caller owns the key and the work is still running.
    InFlight,
    /// The work completed and the response is stored.
    Complete,
}

/// What [`crate::IdempotencyStore::begin`] must do for an entry state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeginAction {
    /// Claim the key as a new in-flight entry.
    New,
    /// Another caller owns the key.
    InFlight,
    /// Return the stored response.
    Replay,
}

/// The decision for `begin` before capacity checks.
pub fn begin_action(state: EntryState, expired: bool) -> BeginAction {
    match state {
        EntryState::Missing => BeginAction::New,
        EntryState::InFlight if expired => BeginAction::New,
        EntryState::InFlight => BeginAction::InFlight,
        EntryState::Complete if expired => BeginAction::New,
        EntryState::Complete => BeginAction::Replay,
    }
}

/// Whether an entry is expired when `elapsed` time has passed since it was
/// recorded.
pub fn is_expired(elapsed: Option<Duration>, ttl: Duration) -> bool {
    matches!(elapsed, Some(elapsed) if elapsed >= ttl)
}

/// Whether a store with `len_after_cleanup` live entries can insert one more
/// entry under `max_entries`.
pub fn can_insert(len_after_cleanup: usize, max_entries: usize) -> bool {
    len_after_cleanup < max_entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn begin_decision_table_covers_every_state_and_expiry() {
        assert_eq!(begin_action(EntryState::Missing, false), BeginAction::New);
        assert_eq!(begin_action(EntryState::Missing, true), BeginAction::New);
        assert_eq!(
            begin_action(EntryState::InFlight, false),
            BeginAction::InFlight
        );
        assert_eq!(begin_action(EntryState::InFlight, true), BeginAction::New);
        assert_eq!(
            begin_action(EntryState::Complete, false),
            BeginAction::Replay
        );
        assert_eq!(begin_action(EntryState::Complete, true), BeginAction::New);
    }
}
