//! Bounded Kani proofs for pure auth kernels.
//!
//! Kani is not a replacement for the test suite. These proofs cover small
//! functions with no I/O, no clock and no database. Run them with
//! `cargo kani --manifest-path verification/kani/Cargo.toml`.

#![cfg_attr(not(kani), allow(dead_code, unused_crate_dependencies))]

/// Keep the dependency visible to a normal `cargo check`; Kani uses it from the
/// proof module below.
#[cfg(not(kani))]
fn _dependency_is_used() -> &'static str {
    std::any::type_name::<iron_auth_core::AuthUser>()
}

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
