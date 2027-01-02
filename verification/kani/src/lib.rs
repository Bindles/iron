//! Bounded Kani proofs for pure kernels.
//!
//! Kani is not a replacement for the test suite. These proofs cover small
//! functions with no I/O, no clock and no database. They cover the public
//! email normalizer, the pure hot-reload CSP policy record and the pure
//! hot-reload HTML scanner and response guard. Run them with
//! `cargo kani --manifest-path verification/kani/Cargo.toml`.

#![cfg_attr(not(kani), allow(dead_code, unused_crate_dependencies))]

/// Keep the dependencies visible to a normal `cargo check`; Kani uses them
/// from the proof modules below.
#[cfg(not(kani))]
fn _dependencies_are_used() -> (&'static str, &'static str, &'static str) {
    (
        std::any::type_name::<iron_auth_core::AuthUser>(),
        std::any::type_name::<hotreload_csp::Policy>(),
        std::any::type_name::<hotreload_html::Attribute>(),
    )
}

#[cfg(kani)]
mod proofs {
    use iron_auth_core::AuthUser;

    /// A normalized email is idempotent and has no surrounding whitespace.
    ///
    /// The input is limited to 4 bytes so the proof is bounded. The production
    /// function accepts longer strings, but the normalization rules are local.
    #[kani::proof]
    #[kani::unwind(8)]
    fn normalize_email_is_idempotent() {
        let bytes: [u8; 4] = kani::any();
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
    /// The input is limited to 5 bytes, the shortest length that can hold
    /// `a@b.c`, so the proof is bounded but still covers a valid address.
    #[kani::proof]
    #[kani::unwind(8)]
    fn valid_email_has_no_whitespace_after_normalization() {
        let bytes: [u8; 5] = kani::any();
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

#[cfg(kani)]
mod html_proofs;
