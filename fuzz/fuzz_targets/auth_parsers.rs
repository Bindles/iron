#![no_main]

use std::str::FromStr;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = iron_auth_core::AuthUser::valid_email(text);
    let _ = iron_auth_core::AuthUser::normalize_email(text);
    let _ = iron_auth_core::TokenPurpose::from_str(text);
    let _ = iron_auth_core::totp_code(text, 0);
});
