//! Bounded Kani proofs for `iron-guard`'s pure contract views.
//!
//! `RateLimiter` and `IdempotencyStore` hold a `Mutex<HashMap<..>>` and take
//! `Instant`, which are outside Kani's modeled core. These harnesses prove the
//! total decision helpers that those methods call (limit validation, refill,
//! allow/remaining/retry math, the idempotency action table and constructor
//! validation); the lock-backed state transitions are covered by unit and
//! contract-mutation tests.

use iron_guard::spec::{self, BeginAction, EntryState};
use iron_guard::{IdempotencyStore, Limit};
use std::time::Duration;

#[kani::proof]
fn limit_new_matches_valid_limit() {
    let capacity: u32 = kani::any();
    let kind: u8 = kani::any();
    let rate = match kind % 7 {
        0 => 0.0,
        1 => -1.0,
        2 => f64::NAN,
        3 => f64::INFINITY,
        4 => 1e-10,
        5 => 1e-9,
        _ => 1.0,
    };
    let expected = spec::valid_limit(capacity, rate);
    match Limit::new(capacity, rate) {
        Ok(limit) => {
            assert!(expected);
            assert_eq!(limit.capacity(), capacity);
            assert_eq!(limit.refill_per_second(), rate);
        }
        Err(_) => assert!(!expected),
    }
}

#[kani::proof]
fn refill_is_capped_and_never_decreases() {
    let capacity_raw: u8 = kani::any();
    let capacity = u32::from(capacity_raw % 5) + 1;
    let rate_kind: u8 = kani::any();
    let rate = match rate_kind % 3 {
        0 => 0.5,
        1 => 1.0,
        _ => 2.0,
    };
    let tokens_raw: u8 = kani::any();
    let tokens = f64::from(u32::from(tokens_raw) % (capacity * 2 + 1)) / 2.0;
    let elapsed_raw: u8 = kani::any();
    let elapsed = f64::from(elapsed_raw % 13) / 4.0;
    let after = spec::refill_tokens(tokens, capacity, rate, elapsed);
    let cap = f64::from(capacity);
    assert!(after <= cap);
    assert!(after >= tokens.min(cap));
}

#[kani::proof]
fn allow_and_retry_follow_the_bounds() {
    let capacity_raw: u8 = kani::any();
    let capacity = u32::from(capacity_raw % 5) + 1;
    let rate_kind: u8 = kani::any();
    let rate = match rate_kind % 3 {
        0 => 0.5,
        1 => 1.0,
        _ => 2.0,
    };
    let tokens_raw: u8 = kani::any();
    let tokens = f64::from(u32::from(tokens_raw) % (capacity * 2 + 1)) / 2.0;
    if spec::allows(tokens) {
        let remaining = spec::remaining_after_allow(tokens);
        assert!(remaining < capacity);
        assert!(f64::from(remaining) <= tokens - 1.0);
        assert!(f64::from(remaining) > tokens - 2.0);
    } else {
        let wait = spec::retry_after_seconds(tokens, rate);
        assert!(wait >= spec::MIN_RETRY_AFTER_SECONDS);
        assert!(tokens + wait * rate >= 1.0);
    }
}

#[kani::proof]
fn begin_action_matches_state_and_expiry() {
    let state_kind: u8 = kani::any();
    let expired: bool = kani::any();
    let state = match state_kind % 3 {
        0 => EntryState::Missing,
        1 => EntryState::InFlight,
        _ => EntryState::Complete,
    };
    let expected = match (state, expired) {
        (EntryState::Missing, _) => BeginAction::New,
        (EntryState::InFlight, false) => BeginAction::InFlight,
        (EntryState::InFlight, true) => BeginAction::New,
        (EntryState::Complete, false) => BeginAction::Replay,
        (EntryState::Complete, true) => BeginAction::New,
    };
    assert_eq!(spec::begin_action(state, expired), expected);
}

#[kani::proof]
fn idempotency_limits_require_positive_values() {
    let ttl_zero: bool = kani::any();
    let entries_zero: bool = kani::any();
    let response_zero: bool = kani::any();
    let ttl = if ttl_zero {
        Duration::ZERO
    } else {
        Duration::from_secs(1)
    };
    let max_entries = if entries_zero { 0 } else { 1 };
    let max_response = if response_zero { 0 } else { 1 };
    let store = IdempotencyStore::with_limits(ttl, max_entries, max_response);
    assert_eq!(store.is_ok(), !ttl_zero && !entries_zero && !response_zero);
}
