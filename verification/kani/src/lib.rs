//! Bounded Kani proofs for pure kernels.
//!
//! Kani is not a replacement for the test suite. These proofs cover small
//! functions with no I/O, no clock and no database. They cover the public
//! email normalizer, the pure hot-reload CSP policy record, and the pure
//! contract kernels of money, state, guard and i18n. Run them with
//! `cargo kani --manifest-path verification/kani/Cargo.toml`.
//!
//! The harnesses cover:
//! - `iron-auth-core`: public email normalization (bounded 12-byte inputs).
//! - `hotreload-csp`: the pure policy record and its parsing rules.
//! - `iron-money`: checked arithmetic, currency mismatch, currency validation,
//!   small allocation inputs, and the canonical decimal round trip.
//! - `iron-state`: trigger/can trace rules, guard rejection, duplicate rules
//!   and the bounded history window.
//! - `iron-guard`: limit validation, refill/allow/retry math, the idempotency
//!   action table and store constructor validation. Lock-backed stores that
//!   take `Instant` are covered by unit and contract-mutation tests.
//! - `iron-i18n`: the CLDR integer plural rules and form selection for every
//!   `i64` count; locale lookup and string interpolation are covered by tests.
//! - `hotreload-cabi`: the ABI, protocol and warm load decisions, the reload
//!   swap decision, the stream status decision and the staging sweep decision.

#![cfg_attr(not(kani), allow(dead_code, unused_crate_dependencies))]

/// Keep the dependencies visible to a normal `cargo check`; Kani uses them
/// from the proof modules below.
#[cfg(not(kani))]
fn _dependencies_are_used() -> [&'static str; 7] {
    [
        std::any::type_name::<hotreload::spec::GenerationState>(),
        std::any::type_name::<iron_auth_core::AuthUser>(),
        std::any::type_name::<hotreload_csp::Policy>(),
        std::any::type_name::<iron_guard::Limit>(),
        std::any::type_name::<iron_i18n::PluralRule>(),
        std::any::type_name::<iron_money::Money>(),
        std::any::type_name::<iron_state::Machine<u8, u8>>(),
    ]
}

#[cfg(kani)]
mod guard;
#[cfg(kani)]
mod i18n;
#[cfg(kani)]
mod lifecycle;
#[cfg(kani)]
mod money;
#[cfg(kani)]
mod state;

#[cfg(kani)]
mod proofs {
    use iron_auth_core::AuthUser;

    /// A normalized email is idempotent and has no surrounding whitespace.
    ///
    /// The input is limited to 12 bytes so the proof is bounded. The production
    /// function accepts longer strings, but the normalization rules are local.
    #[kani::proof]
    #[kani::unwind(8)]
    fn normalize_email_is_idempotent() {
        let bytes: [u8; 12] = kani::any();
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return;
        };
        let once = AuthUser::normalize_email(text);
        let twice = AuthUser::normalize_email(&once);
        assert_eq!(once, twice);
        assert_eq!(once, once.trim());
        assert!(!once.chars().any(char::is_uppercase));
    }

    /// A valid address never keeps whitespace after normalization.
    #[kani::proof]
    #[kani::unwind(8)]
    fn valid_email_has_no_whitespace_after_normalization() {
        let bytes: [u8; 12] = kani::any();
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return;
        };
        if AuthUser::valid_email(text) {
            let normalized = AuthUser::normalize_email(text);
            assert!(!normalized.contains(char::is_whitespace));
            assert!(normalized.len() <= 254);
        }
    }
}

#[cfg(kani)]
mod csp_proofs;
