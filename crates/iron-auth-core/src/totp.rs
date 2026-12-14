//! TOTP math and recovery-code helpers.
//!
//! The service methods live in `totp_service.rs`; this module is the pure part:
//! RFC 6238 codes, Base32, the `otpauth://` URI and recovery-code hashing.

use std::fmt::Write;

use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::TotpConfig;

type HmacSha1 = Hmac<Sha1>;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// The current code for a secret, exposed for tests and a CLI.
pub fn totp_code(secret: &str, at_unix: i64) -> Option<String> {
    code_at(secret, at_unix, 30, 6)
}

/// The clock step a code belongs to, or `None` when it does not verify.
///
/// The caller records the step before it accepts the code, so one code cannot
/// be used twice inside its clock window. A step is the period number since
/// the Unix epoch, not the code itself.
pub(crate) fn totp_verified_step(
    secret: &str,
    code: &str,
    at_unix: i64,
    config: &TotpConfig,
) -> Option<i64> {
    let code = code.trim();
    if code.len() != config.digits || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let period = config.period.as_secs().max(1) as i64;
    let counter = at_unix / period;
    for offset in -(config.skew as i64)..=(config.skew as i64) {
        if counter + offset < 0 {
            continue;
        }
        if code_at(secret, (counter + offset) * period, period, config.digits)
            .is_some_and(|candidate| constant_time_eq(candidate.as_bytes(), code.as_bytes()))
        {
            return Some(counter + offset);
        }
    }
    None
}

pub(crate) fn totp_verify(secret: &str, code: &str, at_unix: i64, config: &TotpConfig) -> bool {
    totp_verified_step(secret, code, at_unix, config).is_some()
}

fn code_at(secret: &str, at_unix: i64, period: i64, digits: usize) -> Option<String> {
    let key = base32_decode(secret)?;
    let counter = (at_unix / period.max(1)) as u64;
    let mut mac = HmacSha1::new_from_slice(&key).ok()?;
    mac.update(&counter.to_be_bytes());
    let sum = mac.finalize().into_bytes();
    let offset = usize::from(sum[19] & 0x0f);
    let value = (u32::from(sum[offset]) & 0x7f) << 24
        | u32::from(sum[offset + 1]) << 16
        | u32::from(sum[offset + 2]) << 8
        | u32::from(sum[offset + 3]);
    let modulus = 10u32.pow(digits as u32);
    Some(format!("{:0width$}", value % modulus, width = digits))
}

pub(crate) fn generate_secret() -> String {
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let mut bytes = Vec::with_capacity(20);
    bytes.extend_from_slice(first.as_bytes());
    bytes.extend_from_slice(&second.as_bytes()[..4]);
    base32_encode(&bytes)
}

pub(crate) fn generate_recovery(count: usize) -> (Vec<String>, Vec<String>) {
    let mut codes = Vec::with_capacity(count);
    let mut hashes = Vec::with_capacity(count);
    for _ in 0..count {
        // 160 bits, above the 112-bit floor for a plain SHA-256 recovery
        // digest. Two UUIDs supply 20 random bytes without another RNG.
        let mut bytes = Vec::with_capacity(20);
        bytes.extend_from_slice(Uuid::new_v4().as_bytes());
        bytes.extend_from_slice(&Uuid::new_v4().as_bytes()[..4]);
        let encoded = base32_encode(&bytes);
        let code = encoded
            .as_bytes()
            .chunks(4)
            .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("-");
        hashes.push(hash_recovery(&code));
        codes.push(code);
    }
    (codes, hashes)
}

fn normalize_recovery(code: &str) -> String {
    code.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

pub(crate) fn hash_recovery(code: &str) -> String {
    let digest = Sha256::digest(normalize_recovery(code).as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

pub(crate) fn totp_uri(config: &TotpConfig, account: &str, secret: &str) -> String {
    let account_label = format!("{}:{account}", config.issuer);
    let label = utf8_percent_encode(&account_label, NON_ALPHANUMERIC);
    let issuer = utf8_percent_encode(&config.issuer, NON_ALPHANUMERIC);
    format!(
        "otpauth://totp/{label}?secret={secret}&issuer={issuer}&algorithm=SHA1&digits={}&period={}",
        config.digits,
        config.period.as_secs().max(1)
    )
}

fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut value: u32 = 0;
    let mut bits: u32 = 0;
    for byte in bytes {
        value = (value << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[((value >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((value << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn base32_decode(value: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in value
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace() && *byte != b'=')
    {
        let byte = byte.to_ascii_uppercase();
        let digit = ALPHABET.iter().position(|candidate| *candidate == byte)? as u32;
        buffer = (buffer << 5) | digit;
        bits += 5;
        if bits >= 8 {
            out.push((buffer >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6238_sha1_vector() {
        let secret = base32_encode(b"12345678901234567890");
        assert_eq!(totp_code(&secret, 59).as_deref(), Some("287082"));
        assert!(totp_verify(&secret, "287082", 59, &TotpConfig::default()));
        assert!(!totp_verify(
            &secret,
            "287082",
            59 + 300,
            &TotpConfig::default()
        ));
    }

    #[test]
    fn recovery_codes_are_unique_and_hashed() {
        let (codes, hashes) = generate_recovery(2);
        assert_eq!(codes.len(), 2);
        assert_eq!(hashes.len(), 2);
        assert_ne!(codes[0], codes[1]);
        assert_eq!(codes[0].len(), 39, "160 bits in eight Base32 groups");
        assert_eq!(hashes[0], hash_recovery(&codes[0]));
        assert_eq!(hashes[1], hash_recovery(&codes[1]));
    }
}
