//! Bounded Kani proofs for `iron-guard`'s pure contract helpers.
//!
//! `RateLimiter` and `IdempotencyStore` hold a `Mutex<HashMap<..>>` and take
//! `Instant`, which are outside Kani's modeled core. These harnesses prove the
//! total helpers those methods call: limit validation and refill/allow/retry
//! math. Lock-backed state transitions and the idempotency tables are covered
//! by unit and contract-mutation tests.

use iron_guard::Limit;
use iron_rules::guard as spec;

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
fn rate_math_follows_the_bounds() {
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

    let cap = f64::from(capacity);
    let after = spec::refill_tokens(tokens, capacity, rate, elapsed);
    assert!(after <= cap);
    assert!(after >= tokens.min(cap));

    if spec::allows(after) {
        let remaining = spec::remaining_after_allow(after);
        assert!(remaining < capacity);
        assert!(f64::from(remaining) <= after - 1.0);
        assert!(f64::from(remaining) > after - 2.0);
    } else {
        let wait = spec::retry_after_seconds(after, rate);
        assert!(wait >= spec::MIN_RETRY_AFTER_SECONDS);
        assert!(after + wait * rate >= 1.0);
    }
}
