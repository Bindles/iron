//! Bounded Kani proofs for pure kernels.
//!
//! The proofs cover the auth email normalizer and the pure hot-reload plan
//! (status transitions, client decision order and bounded error truncation).
//! They cover small functions with no I/O, clock, DOM, lock or database. Run
//! them with `cargo kani --manifest-path verification/kani/Cargo.toml` on
//! Linux, macOS, WSL or the weekly `deep-checks` workflow.

#![cfg_attr(not(kani), allow(dead_code, unused_crate_dependencies))]

/// Keep the dependencies visible to a normal `cargo check`; Kani uses them
/// from the proof modules below.
#[cfg(not(kani))]
fn _dependencies_are_used() -> (&'static str, &'static str) {
    (
        std::any::type_name::<iron_auth_core::AuthUser>(),
        std::any::type_name::<hotreload_plan::Status>(),
    )
}

#[cfg(kani)]
mod live_plan;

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
