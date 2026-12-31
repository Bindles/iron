//! Bounded Kani proofs for pure kernels.
//!
//! Kani is not a replacement for the test suite. These proofs cover small
//! functions with no I/O, no clock and no database. They cover the public
//! email normalizer, the pure hot-reload CSP policy record, and the pure
//! contract kernels of money, state, guard and i18n. Run them with
//! `bash verification/kani/run-all.sh`. Results are in
//! `verification/kani/RESULTS.md`.
//!
//! The harnesses cover:
//! - `iron-auth-core`: public email normalization and validation. The inputs
//!   are 12 symbolic bytes from an 8-symbol representative ASCII alphabet
//!   with documented ASCII stubs; Unicode behavior is not proved.
//! - `hotreload-csp`: the pure policy record and its parsing rules.
//! - `iron-money`: checked arithmetic, currency mismatch, currency validation,
//!   small allocation inputs, and the canonical decimal round trip.
//! - `iron-state`: trigger/can trace rules and the bounded history window.
//! - `iron-guard`: limit validation and refill/allow/retry math. Lock-backed
//!   stores, the idempotency action table and constructor validation are
//!   covered by unit and contract-mutation tests.
//! - `iron-i18n`: the CLDR integer plural rules and form selection for bounded
//!   counts; locale lookup and string interpolation are covered by tests.
//! - `hotreload-cabi`: the ABI, protocol and warm load decisions, the reload
//!   swap decision, the stream status decision, the staging sweep decision and
//!   the finite reload life-cycle model (load, swap, request pins, drain,
//!   cancel, rollback, unload).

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

    /// ASCII trimming for the bounded ASCII email proofs.
    ///
    /// This stub assumes the input bytes are ASCII, where `trim` and ASCII
    /// whitespace trimming agree. It leaves the Unicode whitespace pattern
    /// search to std.
    fn ascii_trim(text: &str) -> &str {
        let bytes = text.as_bytes();
        let mut start = 0;
        while start < bytes.len() && bytes[start].is_ascii_whitespace() {
            start += 1;
        }
        let mut end = bytes.len();
        while end > start && bytes[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        &text[start..end]
    }

    /// ASCII case folding for the bounded ASCII email proofs.
    ///
    /// This stub assumes the input is at most 12 ASCII bytes, which holds for
    /// the 12-byte email proof. It leaves the Unicode case tables to std and
    /// uses a fixed 12-byte buffer so the proof does not model a symbolic
    /// allocation size.
    fn ascii_lowercase(text: &str) -> String {
        let mut out = vec![0u8; 12];
        let bytes = text.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            let byte = bytes[index];
            out[index] = if byte.is_ascii_uppercase() {
                byte + 32
            } else {
                byte
            };
            index += 1;
        }
        out.truncate(bytes.len());
        // SAFETY: the input bytes are ASCII, so the output bytes are valid UTF-8.
        unsafe { String::from_utf8_unchecked(out) }
    }

    /// Byte-wise pattern matching for the bounded ASCII email proofs.
    ///
    /// The email proofs use only ASCII input, so a char pattern matches one
    /// ASCII byte and a char predicate matches one ASCII char. This trait
    /// replaces the std pattern searchers, whose nested loops are too costly
    /// for CBMC at the 12-byte bound.
    trait EmailPattern: Copy {
        fn matches_byte(self, byte: u8) -> bool;
    }

    impl EmailPattern for char {
        fn matches_byte(self, byte: u8) -> bool {
            self.is_ascii() && byte == self as u8
        }
    }

    impl<F: FnMut(char) -> bool + Copy> EmailPattern for F {
        fn matches_byte(mut self, byte: u8) -> bool {
            self(char::from(byte))
        }
    }

    /// ASCII byte `str::contains` for the bounded email proof.
    fn ascii_contains<P: EmailPattern>(text: &str, pat: P) -> bool {
        let bytes = text.as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            if pat.matches_byte(bytes[index]) {
                return true;
            }
            index += 1;
        }
        false
    }

    /// ASCII byte `str::rsplit_once` for the bounded email proof.
    fn ascii_rsplit_once<P: EmailPattern>(text: &str, pat: P) -> Option<(&str, &str)> {
        let bytes = text.as_bytes();
        let mut index = bytes.len();
        while index > 0 {
            index -= 1;
            if pat.matches_byte(bytes[index]) {
                return Some((&text[..index], &text[index + 1..]));
            }
        }
        None
    }

    /// ASCII byte `str::starts_with` for the bounded email proof.
    fn ascii_starts_with<P: EmailPattern>(text: &str, pat: P) -> bool {
        let bytes = text.as_bytes();
        !bytes.is_empty() && pat.matches_byte(bytes[0])
    }

    /// ASCII byte `str::ends_with` for the bounded email proof.
    fn ascii_ends_with<P: EmailPattern>(text: &str, pat: P) -> bool {
        let bytes = text.as_bytes();
        !bytes.is_empty() && pat.matches_byte(bytes[bytes.len() - 1])
    }

    /// ASCII whitespace for the bounded ASCII email proofs.
    ///
    /// This stub assumes the input bytes are ASCII, where `is_whitespace` and
    /// `is_ascii_whitespace` agree. It leaves the Unicode whitespace table to
    /// std.
    fn ascii_whitespace(character: char) -> bool {
        character.is_ascii_whitespace()
    }

    /// ASCII uppercase for the bounded ASCII email proofs.
    ///
    /// This stub assumes the input bytes are ASCII, where `is_uppercase` and
    /// `is_ascii_uppercase` agree. It leaves the Unicode case table to std.
    fn ascii_uppercase(character: char) -> bool {
        character.is_ascii_uppercase()
    }

    /// Representative ASCII bytes for the bounded email proof: whitespace,
    /// upper and lower case, a digit, address punctuation and `z`.
    const EMAIL_ALPHABET: [u8; 8] = [b' ', b'\t', b'A', b'a', b'@', b'.', b'0', b'z'];

    /// Twelve symbolic bytes from the representative ASCII email alphabet.
    ///
    /// The table lookup avoids a branch per input byte. The alphabet covers
    /// the trim, case-folding and address-shape branches.
    fn email_bytes() -> [u8; 12] {
        let mut bytes = [0u8; 12];
        let mut index = 0;
        while index < bytes.len() {
            let choice = usize::from(kani::any::<u8>() & 7);
            bytes[index] = EMAIL_ALPHABET[choice];
            index += 1;
        }
        bytes
    }

    /// A normalized email is idempotent and has no surrounding whitespace.
    ///
    /// The input is limited to 12 ASCII bytes from the representative
    /// alphabet so the proof is bounded. The Unicode case and whitespace
    /// tables are left to std through the ASCII stubs. Unwind 13 covers the
    /// 12 input bytes plus the loop exit and the 12-byte string comparisons.
    #[kani::proof]
    #[kani::unwind(13)]
    #[kani::stub(str::trim, ascii_trim)]
    #[kani::stub(str::to_lowercase, ascii_lowercase)]
    #[kani::stub(char::is_whitespace, ascii_whitespace)]
    #[kani::stub(char::is_uppercase, ascii_uppercase)]
    fn normalize_email_is_idempotent() {
        let bytes = email_bytes();
        // SAFETY: the alphabet contains only ASCII bytes, which are valid UTF-8.
        let text = unsafe { std::str::from_utf8_unchecked(&bytes) };
        let once = AuthUser::normalize_email(text);
        let twice = AuthUser::normalize_email(&once);
        assert!(once == twice);
        assert!(once == once.trim());
        assert!(!once.chars().any(char::is_uppercase));
    }

    /// A valid ASCII address never keeps whitespace after normalization.
    /// Unwind 13 covers the 12 input bytes plus the loop exit and the 12-byte
    /// string comparisons.
    #[kani::proof]
    #[kani::unwind(13)]
    #[kani::stub(str::trim, ascii_trim)]
    #[kani::stub(str::to_lowercase, ascii_lowercase)]
    #[kani::stub(str::contains, ascii_contains)]
    #[kani::stub(str::rsplit_once, ascii_rsplit_once)]
    #[kani::stub(str::starts_with, ascii_starts_with)]
    #[kani::stub(str::ends_with, ascii_ends_with)]
    #[kani::stub(char::is_whitespace, ascii_whitespace)]
    fn valid_email_has_no_whitespace_after_normalization() {
        let bytes = email_bytes();
        // SAFETY: the alphabet contains only ASCII bytes, which are valid UTF-8.
        let text = unsafe { std::str::from_utf8_unchecked(&bytes) };
        if AuthUser::valid_email(text) {
            let normalized = AuthUser::normalize_email(text);
            assert!(!normalized.contains(char::is_whitespace));
            assert!(normalized.len() <= 254);
        }
    }
}

#[cfg(kani)]
mod csp_proofs;
