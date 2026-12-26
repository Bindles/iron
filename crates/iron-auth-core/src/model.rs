//! Auth models shared by every store and adapter.
//!
//! The fields match the current `iron::auth` tables. Timestamps are strings
//! because the existing schema stores them that way. The canonical spelling is
//! `YYYY-MM-DD HH:MM:SS` in UTC, the same as iron's `UtcTime::to_db`; the core
//! also reads RFC 3339 and legacy Unix-second rows.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// An account stored by the auth layer.
///
/// The security columns are the Devise ones: the password hash, confirmation,
/// lockout, tracking and the session version. One-time tokens are rows in
/// `auth_tokens`; they are not columns on this type.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthUser {
    /// The primary key, assigned by the store.
    pub id: Option<i64>,
    /// The normalized, unique email address.
    pub email: String,
    /// The Argon2id password hash. Never render this field.
    pub encrypted_password: String,
    /// When the account confirmed its email, or an empty string.
    pub confirmed_at: String,
    /// Consecutive bad-password attempts.
    pub failed_attempts: i64,
    /// When a lockout began, or an empty string.
    pub locked_at: String,
    /// How many successful sign-ins this account has seen.
    pub sign_in_count: i64,
    /// The current sign-in time.
    pub current_sign_in_at: String,
    /// The previous sign-in time.
    pub last_sign_in_at: String,
    /// The current sign-in address, when the proxy supplied one.
    pub current_sign_in_ip: String,
    /// The previous sign-in address.
    pub last_sign_in_ip: String,
    /// Incremented when a password changes; old sessions compare unequal.
    pub session_version: i64,
    /// The linked one-click provider, or an empty string.
    pub oauth_provider: String,
    /// The provider's stable subject id, or `None` for a password account.
    pub oauth_subject: Option<String>,
    /// Creation timestamp.
    pub created_at: String,
    /// Update timestamp.
    pub updated_at: String,
}

impl fmt::Debug for AuthUser {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthUser")
            .field("id", &self.id)
            .field("email", &self.email)
            .field("confirmed", &self.confirmed())
            .field("locked", &self.locked())
            .finish_non_exhaustive()
    }
}

impl AuthUser {
    /// Whether the account has confirmed its email.
    pub fn confirmed(&self) -> bool {
        !self.confirmed_at.is_empty()
    }

    /// Whether a lockout is recorded.
    ///
    /// Whether the lockout has expired is a policy question. The service
    /// compares `locked_at` with the configured unlock window.
    pub fn locked(&self) -> bool {
        !self.locked_at.is_empty()
    }

    /// The JSON-safe view of this account, without the password hash.
    ///
    /// TOTP state is filled by the service from the TOTP row and the recovery
    /// token count. This method alone cannot know either.
    pub fn public(&self) -> PublicUser {
        PublicUser {
            id: self.id.unwrap_or_default(),
            email: self.email.clone(),
            confirmed: self.confirmed(),
            google_connected: self.oauth_provider == "google" && self.oauth_subject.is_some(),
            oauth_provider: self.oauth_provider.clone(),
            password_set: !self.encrypted_password.is_empty(),
            totp_enabled: false,
            totp_recovery_codes: 0,
            locked: self.locked(),
            created_at: self.created_at.clone(),
            sign_in_count: self.sign_in_count,
            current_sign_in_at: self.current_sign_in_at.clone(),
            current_sign_in_ip: self.current_sign_in_ip.clone(),
            last_sign_in_at: self.last_sign_in_at.clone(),
            last_sign_in_ip: self.last_sign_in_ip.clone(),
        }
    }

    /// Normalize an email for comparison and storage.
    pub fn normalize_email(email: &str) -> String {
        email.trim().to_lowercase()
    }

    /// Whether an email has a shape worth accepting.
    ///
    /// This is deliberately not RFC 5322. Delivery is the real proof of an
    /// address; confirmation is how that proof is collected.
    pub fn valid_email(email: &str) -> bool {
        let email = email.trim();
        if email.len() > 254 || email.contains(char::is_whitespace) {
            return false;
        }
        let Some((local, domain)) = email.rsplit_once('@') else {
            return false;
        };
        !local.is_empty()
            && !domain.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
    }
}

/// The JSON-safe view of an account, without the password hash.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PublicUser {
    /// The user's id.
    pub id: i64,
    /// The normalized email address.
    pub email: String,
    /// Whether the email has been confirmed.
    pub confirmed: bool,
    /// Whether a Google account is linked.
    pub google_connected: bool,
    /// The linked OAuth provider id, or an empty string.
    #[serde(default)]
    pub oauth_provider: String,
    /// Whether a local password is set.
    pub password_set: bool,
    /// Whether authenticator-app two-factor authentication is on.
    pub totp_enabled: bool,
    /// How many unused recovery codes remain.
    pub totp_recovery_codes: usize,
    /// Whether a lockout is currently recorded.
    pub locked: bool,
    /// The creation timestamp.
    pub created_at: String,
    /// Successful sign-ins so far.
    pub sign_in_count: i64,
    /// The current sign-in time.
    pub current_sign_in_at: String,
    /// The current sign-in address, when known.
    pub current_sign_in_ip: String,
    /// The previous sign-in time.
    pub last_sign_in_at: String,
    /// The previous sign-in address.
    pub last_sign_in_ip: String,
}

/// A hashed, expiring one-time token.
///
/// The database never stores the token a browser or mail link receives; it
/// stores its SHA-256 digest. A row is deleted when it is consumed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthToken {
    /// The primary key, assigned by the store.
    pub id: Option<i64>,
    /// The account that owns the token.
    pub user_id: i64,
    /// What the token may be exchanged for.
    pub purpose: TokenPurpose,
    /// The SHA-256 digest, as lowercase hex.
    pub digest: String,
    /// When the token stops working.
    pub expires_at: String,
    /// Creation timestamp.
    pub created_at: String,
    /// Update timestamp.
    pub updated_at: String,
}

impl AuthToken {
    /// Build an unsaved token row.
    pub fn new(user_id: i64, purpose: TokenPurpose, digest: String, expires_at: String) -> Self {
        AuthToken {
            id: None,
            user_id,
            purpose,
            digest,
            expires_at,
            created_at: crate::time::now(),
            updated_at: crate::time::now(),
        }
    }

    /// Whether the token's stored expiry has passed.
    pub fn expired(&self) -> bool {
        self.expired_at(crate::time::now_unix())
    }

    /// Whether the token's stored expiry has passed at `now` Unix seconds.
    pub fn expired_at(&self, now: i64) -> bool {
        crate::time::parse(&self.expires_at)
            .map(|expires| expires <= now)
            .unwrap_or(true)
    }
}

/// A hashed bearer token for API requests.
///
/// The database stores only the SHA-256 digest. A token can be revoked by its
/// id, and an expired token authenticates no one. `last_used_at` is `None`
/// until the token first authenticates a request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiToken {
    /// The primary key, assigned by the store.
    pub id: Option<i64>,
    /// The account that owns the token.
    pub user_id: i64,
    /// A label for the application, such as `cli` or `mobile`.
    pub name: String,
    /// The SHA-256 digest, as lowercase hex.
    pub digest: String,
    /// What this token may do. An empty list is an unrestricted legacy token.
    pub scopes: Vec<String>,
    /// When the token stops working.
    pub expires_at: String,
    /// When the token last authenticated a request, or `None`.
    pub last_used_at: Option<String>,
    /// Creation timestamp.
    pub created_at: String,
    /// Update timestamp.
    pub updated_at: String,
}

impl ApiToken {
    /// Whether the token's stored expiry has passed.
    pub fn expired(&self) -> bool {
        self.expired_at(crate::time::now_unix())
    }

    /// Whether the token's stored expiry has passed at `now` Unix seconds.
    pub fn expired_at(&self, now: i64) -> bool {
        crate::time::parse(&self.expires_at)
            .map(|expires| expires <= now)
            .unwrap_or(true)
    }

    /// Whether the token allows `scope`.
    ///
    /// An empty scope list is the legacy unrestricted token. A non-empty list
    /// must contain the exact scope; there is no implicit hierarchy.
    pub fn allows(&self, scope: &str) -> bool {
        self.scopes.is_empty() || self.scopes.iter().any(|candidate| candidate == scope)
    }
}

/// Normalize a scope list for storage.
///
/// Scope names are short, stable identifiers such as `posts:read`. They are
/// trimmed, lowercased, deduplicated and sorted. An empty list is allowed and
/// means unrestricted, which keeps tokens issued before scopes existed valid.
pub fn normalize_scopes<I, S>(scopes: I) -> Result<Vec<String>, &'static str>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut normalized = Vec::new();
    for raw in scopes {
        let scope = raw.as_ref().trim().to_ascii_lowercase();
        if scope.is_empty() {
            continue;
        }
        if scope.len() > 64
            || !scope
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_:-.".contains(&byte))
        {
            return Err(
                "scope names must be at most 64 characters of letters, digits, _, :, -, or .",
            );
        }
        normalized.push(scope);
    }
    normalized.sort();
    normalized.dedup();
    if normalized.len() > 32 {
        return Err("an API token may have at most 32 scopes");
    }
    Ok(normalized)
}

/// A newly issued API token.
///
/// `raw` is the bearer value the client receives once. The stored [`ApiToken`]
/// contains only its digest.
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedApiToken {
    /// The stored row.
    pub token: ApiToken,
    /// The raw bearer value. Show it once; it cannot be recovered.
    pub raw: String,
}

impl std::fmt::Debug for IssuedApiToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IssuedApiToken")
            .field("token", &self.token)
            .field("raw", &"[redacted]")
            .finish()
    }
}

/// What a token may be exchanged for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenPurpose {
    /// A password-reset link.
    #[default]
    ResetPassword,
    /// An email-confirmation link.
    Confirmation,
    /// An account-unlock link.
    Unlock,
    /// A remember-me token.
    Remember,
    /// A passwordless sign-in link.
    MagicLink,
    /// One unused TOTP recovery code.
    TotpRecovery,
}

impl TokenPurpose {
    /// Every purpose, in schema order.
    pub const ALL: [TokenPurpose; 6] = [
        TokenPurpose::ResetPassword,
        TokenPurpose::Confirmation,
        TokenPurpose::Unlock,
        TokenPurpose::Remember,
        TokenPurpose::MagicLink,
        TokenPurpose::TotpRecovery,
    ];

    /// The string stored in `auth_tokens.purpose`.
    pub fn as_str(self) -> &'static str {
        match self {
            TokenPurpose::ResetPassword => "reset_password",
            TokenPurpose::Confirmation => "confirmation",
            TokenPurpose::Unlock => "unlock",
            TokenPurpose::Remember => "remember",
            TokenPurpose::MagicLink => "magic_link",
            TokenPurpose::TotpRecovery => "totp_recovery",
        }
    }
}

impl fmt::Display for TokenPurpose {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The error returned when a token purpose is unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownTokenPurpose(pub String);

impl fmt::Display for UnknownTokenPurpose {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "unknown auth token purpose: {}", self.0)
    }
}

impl std::error::Error for UnknownTokenPurpose {}

impl FromStr for TokenPurpose {
    type Err = UnknownTokenPurpose;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "reset_password" => Ok(TokenPurpose::ResetPassword),
            "confirmation" => Ok(TokenPurpose::Confirmation),
            "unlock" => Ok(TokenPurpose::Unlock),
            "remember" => Ok(TokenPurpose::Remember),
            "magic_link" => Ok(TokenPurpose::MagicLink),
            "totp_recovery" => Ok(TokenPurpose::TotpRecovery),
            other => Err(UnknownTokenPurpose(other.to_string())),
        }
    }
}

/// The per-account authenticator secret.
///
/// Recovery-code digests are `auth_tokens` rows, not a list on this row.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Totp {
    /// The primary key, assigned by the store.
    pub id: Option<i64>,
    /// The account that owns the secret.
    pub user_id: i64,
    /// The Base32 secret.
    pub secret: String,
    /// When enrollment was confirmed, or an empty string.
    pub enabled_at: String,
    /// Creation timestamp.
    pub created_at: String,
    /// Update timestamp.
    pub updated_at: String,
    /// The last authenticator clock step accepted for this account.
    ///
    /// A valid code is recorded here before it is accepted, so the same code
    /// cannot be used twice inside its clock window. `None` means no code has
    /// been used yet.
    pub last_used_step: Option<i64>,
}

impl fmt::Debug for Totp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Totp")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("enabled", &self.enabled())
            .field("last_used_step", &self.last_used_step)
            .finish_non_exhaustive()
    }
}

impl Totp {
    /// Whether the factor is active.
    pub fn enabled(&self) -> bool {
        !self.enabled_at.is_empty()
    }
}

/// A column update that distinguishes "keep", "set" and "clear".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Patch<T> {
    /// Leave the column as it is.
    #[default]
    Keep,
    /// Write a new value.
    Set(T),
    /// Write NULL.
    Clear,
}

/// The columns a store may change in one user update.
///
/// `Keep` is the default, so a sign-in does not overwrite a password reset that
/// happened at the same time. Use `set_password` for a password change; it also
/// revokes remember tokens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserPatch {
    /// The normalized email address.
    pub email: Option<String>,
    /// The Argon2id password hash.
    pub encrypted_password: Option<String>,
    /// The confirmation timestamp.
    pub confirmed_at: Option<String>,
    /// The consecutive bad-password count.
    pub failed_attempts: Option<i64>,
    /// The lockout timestamp.
    pub locked_at: Option<String>,
    /// The successful sign-in count.
    pub sign_in_count: Option<i64>,
    /// The current sign-in timestamp.
    pub current_sign_in_at: Option<String>,
    /// The previous sign-in timestamp.
    pub last_sign_in_at: Option<String>,
    /// The current sign-in address.
    pub current_sign_in_ip: Option<String>,
    /// The previous sign-in address.
    pub last_sign_in_ip: Option<String>,
    /// The session version.
    pub session_version: Option<i64>,
    /// The linked provider name.
    pub oauth_provider: Option<String>,
    /// The linked provider subject; `Clear` writes NULL.
    pub oauth_subject: Patch<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_are_normalized_and_checked() {
        assert_eq!(
            AuthUser::normalize_email("  Person@Example.COM "),
            "person@example.com"
        );
        assert!(AuthUser::valid_email("person@example.com"));
        assert!(!AuthUser::valid_email("person@example"));
        assert!(!AuthUser::valid_email("person @example.com"));
        assert!(!AuthUser::valid_email("@example.com"));
    }

    #[test]
    fn public_user_hides_the_password_hash() {
        let user = AuthUser {
            id: Some(7),
            email: "a@example.com".to_string(),
            encrypted_password: "secret-hash".to_string(),
            oauth_provider: "google".to_string(),
            oauth_subject: Some("subject".to_string()),
            ..AuthUser::default()
        };
        let public = user.public();
        assert_eq!(public.id, 7);
        assert!(public.google_connected);
        assert!(public.password_set);
        assert!(!format!("{public:?}").contains("secret-hash"));
    }

    #[test]
    fn token_purposes_round_trip() {
        for purpose in TokenPurpose::ALL {
            assert_eq!(purpose.as_str().parse::<TokenPurpose>(), Ok(purpose));
        }
        assert!("not_a_purpose".parse::<TokenPurpose>().is_err());
    }

    #[test]
    fn patch_defaults_to_keep() {
        assert_eq!(Patch::<String>::default(), Patch::Keep);
        assert_eq!(UserPatch::default().oauth_subject, Patch::Keep);
    }

    #[test]
    fn scopes_are_normalized_and_validated() {
        assert_eq!(
            normalize_scopes([" Posts:Write ", "posts:read", "posts:read"]).unwrap(),
            ["posts:read", "posts:write"]
        );
        assert_eq!(
            normalize_scopes(Vec::<String>::new()).unwrap(),
            Vec::<String>::new()
        );
        assert!(normalize_scopes(["posts/read"]).is_err());
        assert!(normalize_scopes(["a b"]).is_err());
        let empty: Vec<String> = (0..33).map(|index| format!("scope{index}")).collect();
        assert!(normalize_scopes(empty).is_err());
    }
}
