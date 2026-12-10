use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::auth::config::TotpConfig;
use crate::auth::error::AuthError;
use crate::auth::service::{Auth, SignIn};
use crate::auth::token::{AuthToken, TokenPurpose};
use crate::auth::user::{AuthUser, PublicUser};
use crate::http::Status;
use crate::orm::{Database, Model};
use crate::session::Session;
use crate::time;
use crate::Model;

type HmacSha1 = Hmac<Sha1>;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const SESSION_TOTP_USER_ID: &str = "auth.totp_user_id";
const SESSION_TOTP_VERSION: &str = "auth.totp_version";
const SESSION_TOTP_STARTED: &str = "auth.totp_started";
const SESSION_TOTP_REMEMBER: &str = "auth.totp_remember";
const SESSION_TOTP_IP: &str = "auth.totp_ip";
const SESSION_TOTP_ATTEMPTS: &str = "auth.totp_attempts";
const MAX_TOTP_ATTEMPTS: u32 = 5;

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
}

impl AuthTotp {
    pub(crate) fn enabled(&self) -> bool {
        !self.enabled_at.is_empty()
    }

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

impl Auth {
    /// The TOTP row for an account, if enrollment ever started.
    pub(crate) async fn find_totp(&self, user_id: i64) -> crate::Result<Option<AuthTotp>> {
        AuthTotp::find_by(&self.inner.db, "user_id", user_id).await
    }

    pub(crate) async fn public_user(&self, user: &AuthUser) -> crate::auth::AuthResult<PublicUser> {
        let mut public = user.public();
        if let Some(id) = user.id {
            if let Some(totp) = self.find_totp(id).await.map_err(AuthError::from_iron)? {
                public.totp_enabled = totp.enabled();
                public.totp_recovery_codes = AuthToken::query(&self.inner.db)
                    .where_eq("user_id", id)
                    .where_eq("purpose", TokenPurpose::TOTPRecovery.as_str())
                    .count()
                    .await
                    .map_err(AuthError::from_iron)?
                    as usize;
            }
        }
        Ok(public)
    }

    /// Start a session, or a short-lived second-factor challenge when the
    /// account has TOTP enabled.
    pub(crate) async fn finish_sign_in(
        &self,
        user: AuthUser,
        remember: bool,
        ip: Option<&str>,
        session: &mut Session,
    ) -> crate::auth::AuthResult<SignIn> {
        if let Some(totp) = self
            .find_totp(user.id.unwrap_or_default())
            .await
            .map_err(AuthError::from_iron)?
        {
            if totp.enabled() {
                self.ensure_current_credentials(&user).await?;
                self.start_totp_challenge(&user, remember, ip, session);
                return Ok(SignIn {
                    user: self.public_user(&user).await?,
                    remember_token: None,
                    totp_required: true,
                });
            }
        }
        self.complete_sign_in(user, remember, ip, session).await
    }

    pub(crate) fn start_totp_challenge(
        &self,
        user: &AuthUser,
        remember: bool,
        ip: Option<&str>,
        session: &mut Session,
    ) {
        clear_totp_challenge(session);
        session.regenerate();
        session.set(
            SESSION_TOTP_USER_ID,
            user.id.unwrap_or_default().to_string(),
        );
        session.set(SESSION_TOTP_VERSION, user.session_version.to_string());
        session.set(SESSION_TOTP_STARTED, time::now_unix().to_string());
        session.set(SESSION_TOTP_REMEMBER, remember.to_string());
        session.set(SESSION_TOTP_IP, ip.unwrap_or_default());
        session.set(SESSION_TOTP_ATTEMPTS, "0");
    }

    /// Complete a pending password, magic-link or Google sign-in with a
    /// six-digit authenticator code or an unused recovery code.
    pub async fn sign_in_totp(
        &self,
        code: &str,
        ip: Option<&str>,
        session: &mut Session,
    ) -> crate::auth::AuthResult<SignIn> {
        let Some(id) = session
            .get(SESSION_TOTP_USER_ID)
            .and_then(|value| value.parse::<i64>().ok())
        else {
            return Err(totp_expired());
        };
        let started = session
            .get(SESSION_TOTP_STARTED)
            .and_then(|value| value.parse::<i64>().ok());
        let version = session.get(SESSION_TOTP_VERSION).unwrap_or_default();
        if started.is_none_or(|started| {
            time::now_unix() - started > self.inner.config.totp.challenge_ttl.as_secs() as i64
        }) {
            clear_totp_challenge(session);
            return Err(totp_expired());
        }
        if let Some(bound) = session.get(SESSION_TOTP_IP).filter(|ip| !ip.is_empty()) {
            if Some(bound) != ip {
                clear_totp_challenge(session);
                return Err(totp_expired());
            }
        }
        let Some(user) = self.find_by_id(id).await? else {
            clear_totp_challenge(session);
            return Err(totp_expired());
        };
        let Some(totp) = self.find_totp(id).await.map_err(AuthError::from_iron)? else {
            clear_totp_challenge(session);
            return Err(totp_expired());
        };
        if !totp.enabled() || version != user.session_version.to_string() {
            clear_totp_challenge(session);
            return Err(totp_expired());
        }
        if user.locked() && !crate::auth::service::lock_expired(&user, self.inner.config.unlock_in)
        {
            clear_totp_challenge(session);
            return Err(AuthError::locked());
        }
        let remember = session.get(SESSION_TOTP_REMEMBER) == Some("true");
        if totp_verify(
            &totp.secret,
            code,
            time::now_unix(),
            &self.inner.config.totp,
        ) {
            let sign_in = self.complete_sign_in(user, remember, ip, session).await?;
            clear_totp_challenge(session);
            return Ok(sign_in);
        }
        if self
            .consume_recovery_token(user.id.unwrap_or_default(), code)
            .await?
        {
            let sign_in = self.complete_sign_in(user, remember, ip, session).await?;
            clear_totp_challenge(session);
            return Ok(sign_in);
        }
        let attempts = session
            .get(SESSION_TOTP_ATTEMPTS)
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0)
            + 1;
        if attempts >= MAX_TOTP_ATTEMPTS {
            clear_totp_challenge(session);
            return Err(AuthError::new(
                Status::TOO_MANY_REQUESTS,
                "Too many codes. Sign in again.",
            ));
        }
        session.set(SESSION_TOTP_ATTEMPTS, attempts.to_string());
        Err(AuthError::field(
            Status::UNPROCESSABLE_ENTITY,
            "That code is not valid.",
            "code",
            "is not valid",
        ))
    }

    /// Create a pending secret and return its `otpauth://` URI. The factor is
    /// not active until [`Auth::confirm_totp`] verifies a code.
    pub async fn begin_totp(&self, user_id: i64) -> crate::auth::AuthResult<(String, String)> {
        let Some(user) = self.find_by_id(user_id).await? else {
            return Err(AuthError::new(
                Status::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        let mut row = match self
            .find_totp(user_id)
            .await
            .map_err(AuthError::from_iron)?
        {
            Some(row) if row.enabled() => {
                return Err(AuthError::new(
                    Status::CONFLICT,
                    "Two-factor authentication is already on.",
                ));
            }
            Some(row) => row,
            None => AuthTotp::default(),
        };
        let secret = generate_secret();
        let uri = totp_uri(&self.inner.config.totp, &user.email, &secret);
        row.user_id = user_id;
        row.secret = secret.clone();
        row.enabled_at.clear();
        if row.id.is_none() {
            row.save(&self.inner.db)
                .await
                .map_err(AuthError::from_iron)?;
        } else {
            self.update_totp(&mut row, &["secret", "enabled_at"])
                .await
                .map_err(AuthError::from_iron)?;
        }
        Ok((secret, uri))
    }

    /// Turn the second factor on and return the only plaintext copy of the
    /// recovery codes.
    pub async fn confirm_totp(
        &self,
        user_id: i64,
        code: &str,
    ) -> crate::auth::AuthResult<Vec<String>> {
        let Some(mut row) = self
            .find_totp(user_id)
            .await
            .map_err(AuthError::from_iron)?
        else {
            return Err(AuthError::field(
                Status::UNPROCESSABLE_ENTITY,
                "Start two-factor setup first.",
                "code",
                "is not valid",
            ));
        };
        if row.enabled() {
            return Err(AuthError::new(
                Status::CONFLICT,
                "Two-factor authentication is already on.",
            ));
        }
        if !totp_verify(&row.secret, code, time::now_unix(), &self.inner.config.totp) {
            return Err(AuthError::field(
                Status::UNPROCESSABLE_ENTITY,
                "That code is not valid.",
                "code",
                "is not valid",
            ));
        }
        let (codes, hashes) = generate_recovery(self.inner.config.totp.recovery_codes);
        self.store_recovery_tokens(user_id, &hashes).await?;
        row.enabled_at = time::now().to_db();
        if let Err(err) = self.update_totp(&mut row, &["enabled_at"]).await {
            let _ = self
                .delete_tokens(user_id, TokenPurpose::TOTPRecovery)
                .await;
            return Err(AuthError::from_iron(err));
        }
        // A browser remembered before enrollment must not skip the new factor.
        self.delete_tokens(user_id, crate::auth::token::TokenPurpose::Remember)
            .await?;
        Ok(codes)
    }

    /// Turn the second factor off with a current authenticator or recovery
    /// code.
    pub async fn disable_totp(&self, user_id: i64, code: &str) -> crate::auth::AuthResult<()> {
        let Some(mut row) = self
            .find_totp(user_id)
            .await
            .map_err(AuthError::from_iron)?
        else {
            return Err(AuthError::new(
                Status::CONFLICT,
                "Two-factor authentication is not on.",
            ));
        };
        if !row.enabled() {
            return Err(AuthError::new(
                Status::CONFLICT,
                "Two-factor authentication is not on.",
            ));
        }
        if !totp_verify(&row.secret, code, time::now_unix(), &self.inner.config.totp)
            && !self.consume_recovery_token(user_id, code).await?
        {
            return Err(AuthError::field(
                Status::UNPROCESSABLE_ENTITY,
                "That code is not valid.",
                "code",
                "is not valid",
            ));
        }
        row.secret.clear();
        row.enabled_at.clear();
        self.update_totp(&mut row, &["secret", "enabled_at"])
            .await
            .map_err(AuthError::from_iron)?;
        self.delete_tokens(user_id, TokenPurpose::TOTPRecovery)
            .await?;
        Ok(())
    }

    /// Replace every unused recovery code after checking a current code.
    pub async fn regenerate_totp_recovery_codes(
        &self,
        user_id: i64,
        code: &str,
    ) -> crate::auth::AuthResult<Vec<String>> {
        let Some(row) = self
            .find_totp(user_id)
            .await
            .map_err(AuthError::from_iron)?
        else {
            return Err(AuthError::new(
                Status::CONFLICT,
                "Two-factor authentication is not on.",
            ));
        };
        if !row.enabled()
            || (!totp_verify(&row.secret, code, time::now_unix(), &self.inner.config.totp)
                && !self.consume_recovery_token(user_id, code).await?)
        {
            return Err(AuthError::field(
                Status::UNPROCESSABLE_ENTITY,
                "That code is not valid.",
                "code",
                "is not valid",
            ));
        }
        let (codes, hashes) = generate_recovery(self.inner.config.totp.recovery_codes);
        self.store_recovery_tokens(user_id, &hashes).await?;
        Ok(codes)
    }

    /// Replace the account's unused recovery-code rows. Each digest gets its
    /// own token row, so consuming one is a single atomic delete.
    async fn store_recovery_tokens(
        &self,
        user_id: i64,
        hashes: &[String],
    ) -> crate::auth::AuthResult<()> {
        self.delete_tokens(user_id, TokenPurpose::TOTPRecovery)
            .await?;
        let expires_at =
            time::UtcTime::from_unix(time::now_unix() + 100 * 365 * 24 * 60 * 60).to_db();
        for hash in hashes {
            let mut token = AuthToken::new(
                user_id,
                TokenPurpose::TOTPRecovery,
                hash.clone(),
                expires_at.clone(),
            );
            token
                .save(&self.inner.db)
                .await
                .map_err(AuthError::from_iron)?;
        }
        Ok(())
    }

    /// Remove one recovery-code digest. The adapter's delete is atomic, so two
    /// concurrent requests cannot both consume the same code.
    async fn consume_recovery_token(
        &self,
        user_id: i64,
        code: &str,
    ) -> crate::auth::AuthResult<bool> {
        let removed = AuthToken::query(&self.inner.db)
            .where_eq("user_id", user_id)
            .where_eq("purpose", TokenPurpose::TOTPRecovery.as_str())
            .where_eq("digest", hash_recovery(code))
            .delete_all()
            .await
            .map_err(AuthError::from_iron)?;
        Ok(removed == 1)
    }

    async fn update_totp(&self, row: &mut AuthTotp, columns: &[&str]) -> crate::Result<()> {
        row.update_columns(&self.inner.db, columns).await
    }
}

pub(crate) fn clear_totp_challenge(session: &mut Session) {
    for key in [
        SESSION_TOTP_USER_ID,
        SESSION_TOTP_VERSION,
        SESSION_TOTP_STARTED,
        SESSION_TOTP_REMEMBER,
        SESSION_TOTP_IP,
        SESSION_TOTP_ATTEMPTS,
    ] {
        session.remove(key);
    }
}

pub(crate) fn has_totp_challenge(session: &Session) -> bool {
    session.get(SESSION_TOTP_USER_ID).is_some()
}

fn totp_expired() -> AuthError {
    AuthError::new(
        Status::UNAUTHORIZED,
        "That sign-in attempt expired. Sign in again.",
    )
}

/// The current code for a secret, exposed for tests and a CLI.
pub fn totp_code(secret: &str, at_unix: i64) -> Option<String> {
    code_at(secret, at_unix, 30, 6)
}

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
        if code_at(secret, (counter + offset) * period, period, config.digits).is_some_and(
            |candidate| crate::auth::http::constant_time_eq(candidate.as_bytes(), code.as_bytes()),
        ) {
            return true;
        }
    }
    false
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

fn generate_secret() -> String {
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let mut bytes = Vec::with_capacity(20);
    bytes.extend_from_slice(first.as_bytes());
    bytes.extend_from_slice(&second.as_bytes()[..4]);
    base32_encode(&bytes)
}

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

fn normalize_recovery(code: &str) -> String {
    code.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

fn hash_recovery(code: &str) -> String {
    let digest = Sha256::digest(normalize_recovery(code).as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn totp_uri(config: &TotpConfig, account: &str, secret: &str) -> String {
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
