use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
#[cfg(test)]
use sha2::{Digest, Sha256};
#[cfg(test)]
use uuid::Uuid;

#[cfg(test)]
use crate::auth::config::TotpConfig;
use crate::orm::Database;
use crate::time;
use crate::Model;

type HmacSha1 = Hmac<Sha1>;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
/// The per-account authenticator secret.
///
/// Recovery-code digests are `auth_tokens` rows with the `totp_recovery`
/// purpose, so consuming one is an atomic delete. This table is separate from
/// `users`, because the application owns that table and may already have a
/// migration behind it.
#[derive(Clone, Default, Serialize, Deserialize, Model)]
#[model(table = "auth_totp")]
#[serde(default)]
pub(crate) struct AuthTotp {
    pub id: Option<i64>,
    pub user_id: i64,
    pub secret: String,
    pub enabled_at: String,
    pub created_at: String,
    pub updated_at: String,
    pub last_used_step: Option<i64>,
}

impl AuthTotp {
    pub(crate) async fn update_columns(
        &mut self,
        db: &Database,
        columns: &[&str],
    ) -> crate::Result<()> {
        let Some(id) = self.id else {
            return Err(crate::Error::Database(
                "cannot update an unsaved auth TOTP row".to_string(),
            ));
        };
        let row = serde_json::to_value(&*self)?;
        let row = row
            .as_object()
            .ok_or_else(|| crate::Error::Database("auth TOTP row is not an object".to_string()))?;
        let mut changes = serde_json::Map::new();
        for column in columns {
            let value = row.get(*column).ok_or_else(|| {
                crate::Error::Database(format!("unknown auth TOTP column: {column}"))
            })?;
            changes.insert((*column).to_string(), value.clone());
        }
        let updated_at = time::now().to_db();
        changes.insert(
            "updated_at".to_string(),
            serde_json::Value::String(updated_at.clone()),
        );
        db.adapter().update("auth_totp", id, changes).await?;
        self.updated_at = updated_at;
        Ok(())
    }
}

/// The current code for a secret, exposed for tests and a CLI.
pub fn totp_code(secret: &str, at_unix: i64) -> Option<String> {
    code_at(secret, at_unix, 30, 6)
}

#[cfg(test)]
pub(crate) fn totp_verify(secret: &str, code: &str, at_unix: i64, config: &TotpConfig) -> bool {
    let code = code.trim();
    if code.len() != config.digits || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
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
            return true;
        }
    }
    false
}

#[cfg(test)]
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in left.iter().zip(right) {
        difference |= left ^ right;
    }
    difference == 0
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

#[cfg(test)]
fn generate_recovery(count: usize) -> (Vec<String>, Vec<String>) {
    let mut codes = Vec::with_capacity(count);
    let mut hashes = Vec::with_capacity(count);
    for _ in 0..count {
        let uuid = Uuid::new_v4();
        let encoded = base32_encode(&uuid.as_bytes()[..10]);
        let code = format!(
            "{}-{}-{}-{}",
            &encoded[0..4],
            &encoded[4..8],
            &encoded[8..12],
            &encoded[12..16]
        );
        hashes.push(hash_recovery(&code));
        codes.push(code);
    }
    (codes, hashes)
}

#[cfg(test)]
fn hash_recovery(code: &str) -> String {
    let normalized: String = code
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_uppercase())
        .collect();
    let digest = Sha256::digest(normalized.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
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
        assert_eq!(hashes[0], hash_recovery(&codes[0]));
        assert_eq!(hashes[1], hash_recovery(&codes[1]));
    }
}
