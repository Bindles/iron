#![no_main]

//! Feed hostile input to every public pure parser in `iron-auth-core`.
//!
//! Run it with:
//!
//! ```sh
//! cd fuzz && cargo +nightly fuzz run auth_parsers --features auth -- -max_total_time=300
//! ```
//!
//! Record the run time next to the result. Five minutes with no crash is a
//! reasonable bar for a parser change. The assertions below are invariants,
//! not a substitute for a test: a failure names the input that broke the rule.

use std::str::FromStr;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    // Address parsing and normalization.
    let valid = iron_auth_core::AuthUser::valid_email(text);
    let normalized = iron_auth_core::AuthUser::normalize_email(text);
    if valid {
        assert!(
            !normalized.is_empty(),
            "a valid address must normalize to something"
        );
    }

    // Purpose labels come from stored rows and from route input.
    let _ = iron_auth_core::TokenPurpose::from_str(text);

    // Base32 secrets and six-digit codes share one decoder.
    if let Some(code) = iron_auth_core::totp_code(text, 0) {
        assert_eq!(code.len(), 6, "a code is six digits");
        assert!(
            code.bytes().all(|byte| byte.is_ascii_digit()),
            "a code contains only digits"
        );
    }
    if let Some(code) = iron_auth_core::totp_code(text, i64::MAX / 2) {
        assert_eq!(code.len(), 6);
    }
});
