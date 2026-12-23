//! Contract-mutation tests for `iron-guard`.
//!
//! Each checker accepts the real implementation (or its spec) and must reject
//! deliberate bugs. A mutant that still passes marks a weak contract.

use std::time::{Duration, Instant};

use iron_guard::spec::{self, BeginAction, EntryState};
use iron_guard::{Begin, Decision, Error, IdempotencyStore, Limit, RateLimiter, StoredResponse};

type RateMath = (
    fn(f64, u32, f64, f64) -> f64,
    fn(f64) -> bool,
    fn(f64) -> u32,
    fn(f64, f64) -> f64,
);

fn rate_math_check(
    refill: fn(f64, u32, f64, f64) -> f64,
    allows: fn(f64) -> bool,
    remaining: fn(f64) -> u32,
    retry: fn(f64, f64) -> f64,
) -> bool {
    let limits = [(1u32, 1.0f64), (3, 0.5), (5, 2.0)];
    for (capacity, refill_per_second) in limits {
        for half in 0..=(capacity * 2) {
            let tokens = f64::from(half) / 2.0;
            for elapsed in [0.0f64, 0.25, 0.5, 1.0, 3.0] {
                let after = refill(tokens, capacity, refill_per_second, elapsed);
                let cap = f64::from(capacity);
                if !(0.0..=cap).contains(&after) {
                    return false;
                }
                if after + 1e-9 < tokens.min(cap) {
                    return false;
                }
                if allows(after) {
                    let left = remaining(after);
                    let left_f = f64::from(left);
                    if left >= capacity {
                        return false;
                    }
                    if left_f > after - 1.0 + 1e-9 {
                        return false;
                    }
                    if left_f <= after - 2.0 - 1e-9 {
                        return false;
                    }
                } else {
                    let wait = retry(after, refill_per_second);
                    if wait < spec::MIN_RETRY_AFTER_SECONDS - 1e-12 {
                        return false;
                    }
                    if after + wait * refill_per_second < 1.0 - 1e-9 {
                        return false;
                    }
                }
            }
        }
    }
    true
}

fn mutant_refill_uncapped(tokens: f64, _capacity: u32, rate: f64, elapsed: f64) -> f64 {
    tokens + elapsed * rate
}

fn mutant_allows_zero(tokens: f64) -> bool {
    tokens >= 0.0
}

fn mutant_remaining_rounds_up(tokens: f64) -> u32 {
    (tokens - 1.0).ceil() as u32
}

fn mutant_retry_too_short(tokens: f64, rate: f64) -> f64 {
    ((1.0 - tokens) / rate * 0.5).max(spec::MIN_RETRY_AFTER_SECONDS)
}

#[test]
fn rate_math_checker_accepts_spec_and_rejects_mutants() {
    let refill: fn(f64, u32, f64, f64) -> f64 = spec::refill_tokens;
    let allows: fn(f64) -> bool = spec::allows;
    let remaining: fn(f64) -> u32 = spec::remaining_after_allow;
    let retry: fn(f64, f64) -> f64 = spec::retry_after_seconds;
    assert!(rate_math_check(refill, allows, remaining, retry));

    let mutants: [RateMath; 4] = [
        (mutant_refill_uncapped, allows, remaining, retry),
        (refill, mutant_allows_zero, remaining, retry),
        (refill, allows, mutant_remaining_rounds_up, retry),
        (refill, allows, remaining, mutant_retry_too_short),
    ];
    for (index, (mutant_refill, mutant_allows, mutant_remaining, mutant_retry)) in
        mutants.into_iter().enumerate()
    {
        assert!(
            !rate_math_check(mutant_refill, mutant_allows, mutant_remaining, mutant_retry),
            "rate-limit mutant {index} passed the contract checker"
        );
    }
}

fn begin_action_check(action: fn(EntryState, bool) -> BeginAction) -> bool {
    let cases = [
        (EntryState::Missing, false, BeginAction::New),
        (EntryState::Missing, true, BeginAction::New),
        (EntryState::InFlight, false, BeginAction::InFlight),
        (EntryState::InFlight, true, BeginAction::New),
        (EntryState::Complete, false, BeginAction::Replay),
        (EntryState::Complete, true, BeginAction::New),
    ];
    cases
        .iter()
        .all(|&(state, expired, expected)| action(state, expired) == expected)
}

fn mutant_ignore_expiry(state: EntryState, _expired: bool) -> BeginAction {
    match state {
        EntryState::Missing => BeginAction::New,
        EntryState::InFlight => BeginAction::InFlight,
        EntryState::Complete => BeginAction::Replay,
    }
}

fn mutant_expired_in_flight_stays_in_flight(state: EntryState, expired: bool) -> BeginAction {
    if state == EntryState::InFlight {
        BeginAction::InFlight
    } else {
        spec::begin_action(state, expired)
    }
}

fn mutant_complete_is_new(state: EntryState, expired: bool) -> BeginAction {
    if state == EntryState::Complete {
        BeginAction::New
    } else {
        spec::begin_action(state, expired)
    }
}

#[test]
fn begin_action_checker_accepts_spec_and_rejects_mutants() {
    let real: fn(EntryState, bool) -> BeginAction = spec::begin_action;
    assert!(begin_action_check(real));
    let mutants: [fn(EntryState, bool) -> BeginAction; 3] = [
        mutant_ignore_expiry,
        mutant_expired_in_flight_stays_in_flight,
        mutant_complete_is_new,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !begin_action_check(*mutant),
            "idempotency mutant {index} passed the contract checker"
        );
    }
}

type BeginAttempt = fn(&IdempotencyStore, &str, &str, Instant) -> Result<Begin, Error>;

fn real_begin_attempt(
    store: &IdempotencyStore,
    _existing: &str,
    key: &str,
    now: Instant,
) -> Result<Begin, Error> {
    store.begin(key, now)
}

fn mutant_begin_evicts_existing(
    store: &IdempotencyStore,
    existing: &str,
    key: &str,
    now: Instant,
) -> Result<Begin, Error> {
    match store.begin(key, now) {
        Err(Error::Capacity) => {
            let _ = store.fail(existing);
            store.begin(key, now)
        }
        other => other,
    }
}

fn capacity_check(attempt: BeginAttempt) -> bool {
    let store = IdempotencyStore::with_limits(Duration::from_secs(10), 1, 8).expect("valid limits");
    let now = Instant::now();
    if !matches!(attempt(&store, "a", "a", now), Ok(Begin::New)) {
        return false;
    }
    if !matches!(attempt(&store, "a", "b", now), Err(Error::Capacity)) {
        return false;
    }
    if store.len().map(|len| len != 1).unwrap_or(true) {
        return false;
    }
    matches!(store.begin("a", now), Ok(Begin::InFlight))
}

#[test]
fn capacity_checker_accepts_real_begin_and_rejects_eviction_mutant() {
    assert!(capacity_check(real_begin_attempt));
    assert!(!capacity_check(mutant_begin_evicts_existing));
}

#[test]
fn rate_limiter_decisions_match_spec() {
    let limiter = RateLimiter::new(Limit::new(2, 1.0).expect("valid limit"));
    let base = Instant::now();
    let mut last = base;
    let mut tokens = 2.0f64;
    for delta in [0.0f64, 0.0, 0.0, 0.5, 0.5, 10.0] {
        let now = last + Duration::from_secs_f64(delta);
        let elapsed = now.saturating_duration_since(last).as_secs_f64();
        let after_refill = spec::refill_tokens(tokens, 2, 1.0, elapsed);
        match limiter.check("key", now).expect("guard check") {
            Decision::Allow { remaining } => {
                assert!(spec::allows(after_refill));
                assert_eq!(remaining, spec::remaining_after_allow(after_refill));
                tokens = after_refill - 1.0;
            }
            Decision::Deny { retry_after } => {
                assert!(!spec::allows(after_refill));
                let expected =
                    Duration::from_secs_f64(spec::retry_after_seconds(after_refill, 1.0));
                assert_eq!(retry_after, expected);
                tokens = after_refill;
            }
        }
        last = now;
    }
}

#[test]
fn limit_validation_matches_spec() {
    let cases = [
        (0u32, 1.0f64, false),
        (1, 0.0, false),
        (1, -1.0, false),
        (1, f64::NAN, false),
        (1, f64::INFINITY, false),
        (1, 1e-10, false),
        (1, 1e-9, true),
        (2, 0.5, true),
    ];
    for (capacity, rate, valid) in cases {
        assert_eq!(spec::valid_limit(capacity, rate), valid);
        match Limit::new(capacity, rate) {
            Ok(limit) => {
                assert!(valid);
                assert_eq!(limit.capacity(), capacity);
                assert_eq!(limit.refill_per_second(), rate);
            }
            Err(Error::InvalidLimit) => assert!(!valid),
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
}

#[test]
fn idempotency_store_follows_the_spec_action_table() {
    let ttl = Duration::from_secs(10);
    let store = IdempotencyStore::new(ttl).expect("valid ttl");
    let base = Instant::now();
    let response = StoredResponse::new(201, b"ok".to_vec());

    // Missing -> New.
    assert_eq!(
        spec::begin_action(EntryState::Missing, false),
        BeginAction::New
    );
    assert_eq!(store.begin("k", base).expect("begin"), Begin::New);

    // Live in-flight -> InFlight.
    assert_eq!(
        spec::begin_action(EntryState::InFlight, false),
        BeginAction::InFlight
    );
    assert_eq!(store.begin("k", base).expect("begin"), Begin::InFlight);

    // Live complete -> Replay with the stored response.
    store
        .complete("k", base, response.clone())
        .expect("complete");
    assert_eq!(
        spec::begin_action(EntryState::Complete, false),
        BeginAction::Replay
    );
    assert_eq!(
        store.begin("k", base).expect("begin"),
        Begin::Replay(response)
    );

    // Expiry at exactly the TTL follows the spec table for both states.
    let expired = base + ttl;
    assert!(spec::is_expired(Some(ttl), ttl));
    assert_eq!(
        spec::begin_action(EntryState::Complete, true),
        BeginAction::New
    );
    assert_eq!(store.begin("k", expired).expect("begin"), Begin::New);
    assert_eq!(
        spec::begin_action(EntryState::InFlight, true),
        BeginAction::New
    );
    let expired_again = expired + ttl;
    assert_eq!(store.begin("k", expired_again).expect("begin"), Begin::New);

    // An expired in-flight entry cannot be completed and is removed.
    assert!(matches!(
        store.complete(
            "k",
            expired_again + ttl,
            StoredResponse::new(200, b"late".to_vec())
        ),
        Err(Error::NotInFlight)
    ));
    assert_eq!(store.len().expect("len"), 0);

    // Complete on a missing key is also NotInFlight.
    assert!(matches!(
        store.complete(
            "missing",
            expired_again,
            StoredResponse::new(200, b"none".to_vec())
        ),
        Err(Error::NotInFlight)
    ));
    assert_eq!(store.len().expect("len"), 0);
}
