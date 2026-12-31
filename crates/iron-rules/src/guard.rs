//! Pure rate-limit and idempotency decisions.

/// The smallest refill rate, in tokens per second, that a limit accepts.
pub const MIN_REFILL_PER_SECOND: f64 = 1e-9;

/// The smallest retry-after hint, in seconds, that a denial reports.
pub const MIN_RETRY_AFTER_SECONDS: f64 = 0.001;

/// Whether `capacity` and `refill_per_second` form a valid limit.
pub fn valid_limit(capacity: u32, refill_per_second: f64) -> bool {
    capacity >= 1 && refill_per_second.is_finite() && refill_per_second >= MIN_REFILL_PER_SECOND
}

/// Tokens in a bucket after `elapsed_secs` at `refill_per_second`, capped at
/// `capacity`.
///
/// This matches `f64::min(f64::from(capacity))`, including the NaN rule of
/// returning `capacity` when either argument is NaN.
pub fn refill_tokens(tokens: f64, capacity: u32, refill_per_second: f64, elapsed_secs: f64) -> f64 {
    let refilled = tokens + elapsed_secs * refill_per_second;
    let cap = f64::from(capacity);
    if refilled < cap {
        refilled
    } else {
        cap
    }
}

/// Whether a bucket with `tokens` tokens allows one request.
pub fn allows(tokens: f64) -> bool {
    tokens >= 1.0
}

/// Whole tokens left after allowing one request from a bucket whose
/// post-refill token count is `tokens`.
pub fn remaining_after_allow(tokens: f64) -> u32 {
    let remaining = tokens - 1.0;
    if remaining <= 0.0 {
        0
    } else if remaining >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        remaining as u32
    }
}

/// The lower-bound wait, in seconds, before a denied bucket (`tokens < 1`)
/// allows one request.
pub fn retry_after_seconds(tokens: f64, refill_per_second: f64) -> f64 {
    let wait = (1.0 - tokens) / refill_per_second;
    if wait > MIN_RETRY_AFTER_SECONDS {
        wait
    } else {
        MIN_RETRY_AFTER_SECONDS
    }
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

/// What an idempotency store must do for an entry state.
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

/// Whether an entry is expired when `elapsed_nanos` has passed since it was
/// recorded against `ttl_nanos`.
pub fn is_expired_nanos(elapsed_nanos: Option<u128>, ttl_nanos: u128) -> bool {
    match elapsed_nanos {
        Some(elapsed) => elapsed >= ttl_nanos,
        None => false,
    }
}

/// Whether a store with `len_after_cleanup` live entries can insert one more
/// entry under `max_entries`.
pub fn can_insert(len_after_cleanup: usize, max_entries: usize) -> bool {
    len_after_cleanup < max_entries
}
