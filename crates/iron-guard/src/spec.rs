//! Executable specification views for rate limits and idempotency records.
//!
//! The pure decisions live in `iron_rules::guard`; this module re-exports them
//! and keeps the `std::time::Duration` wrapper. Contracts, tests and Kani
//! harnesses use these views without depending on locks or maps.

pub use iron_rules::guard::{
    allows, begin_action, can_insert, refill_tokens, remaining_after_allow, retry_after_seconds,
    valid_limit, BeginAction, EntryState, MIN_REFILL_PER_SECOND, MIN_RETRY_AFTER_SECONDS,
};

use std::time::Duration;

/// Whether an entry is expired when `elapsed` time has passed since it was
/// recorded.
pub fn is_expired(elapsed: Option<Duration>, ttl: Duration) -> bool {
    iron_rules::guard::is_expired_nanos(elapsed.map(|elapsed| elapsed.as_nanos()), ttl.as_nanos())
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
