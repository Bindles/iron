use serde::{Deserialize, Serialize};

use crate::time;
use crate::Model;

/// An account stored by [`Auth`](super::Auth).
///
/// The columns are the Devise ones that carry security state: the email and
/// password hash, confirmation, lockout, tracking and the session version used
/// to revoke old sessions after a password change. One-time tokens live in
/// `auth_tokens` rather than in five columns here; see
/// [`migration`](super::migration).
#[derive(Clone, Default, Serialize, Deserialize, Model)]
#[model(table = "users")]
#[serde(default)]
pub(crate) struct AuthUser {
    /// The primary key, assigned by the database.
    pub id: Option<i64>,
    /// The normalized, unique email address.
    pub email: String,
    /// The Argon2id password hash. Never render this field.
    pub(crate) encrypted_password: String,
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
    /// The provider's stable subject id. This is nullable so the database can
    /// enforce one linked account per subject while ordinary password accounts
    /// keep NULL.
    pub oauth_subject: Option<String>,
    /// Creation timestamp, maintained by the ORM.
    pub created_at: String,
    /// Update timestamp, maintained by the ORM.
    pub updated_at: String,
}

impl std::fmt::Debug for AuthUser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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
    /// Whether the lockout has expired is a policy question; the service
    /// checks its configured [`unlock_in`](super::AuthConfig::unlock_in).
    pub fn locked(&self) -> bool {
        !self.locked_at.is_empty()
    }

    /// The public view of this account, without the password hash or tokens.
    pub fn public(&self) -> PublicUser {
        PublicUser {
            id: self.id.unwrap_or_default(),
            email: self.email.clone(),
            confirmed: self.confirmed(),
            google_connected: self.oauth_provider == "google" && self.oauth_subject.is_some(),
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

    /// Persist only the named columns, leaving unrelated concurrent edits
    /// (a password reset, a lockout, a sign-in counter) intact.
    pub(crate) async fn update_columns(
        &mut self,
        db: &crate::orm::Database,
        columns: &[&str],
    ) -> crate::Result<()> {
        let Some(id) = self.id else {
            return Err(crate::Error::Database(
                "cannot update an unsaved auth user".to_string(),
            ));
        };
        let row = serde_json::to_value(&*self)?;
        let row = row
            .as_object()
            .ok_or_else(|| crate::Error::Database("auth user is not an object".to_string()))?;
        let mut changes = serde_json::Map::new();
        for column in columns {
            let value = row.get(*column).ok_or_else(|| {
                crate::Error::Database(format!("unknown auth user column: {column}"))
            })?;
            changes.insert((*column).to_string(), value.clone());
        }
        let updated_at = time::now().to_db();
        changes.insert(
            "updated_at".to_string(),
            serde_json::Value::String(updated_at.clone()),
        );
        db.adapter().update("users", id, changes).await?;
        self.updated_at = updated_at;
        Ok(())
    }

    /// Normalize an email for comparison and storage.
    ///
    /// Email addresses are case-insensitive at the domain and, in practice,
    /// almost everywhere at the local part. Trimming and lowercasing is the
    /// same normalization Devise performs with `downcase`.
    pub fn normalize_email(email: &str) -> String {
        email.trim().to_lowercase()
    }

    /// Whether an email has a shape worth accepting.
    ///
    /// This is deliberately not RFC 5322: it rejects whitespace, requires one
    /// `@` with a non-empty local part and a dot in the domain, and caps the
    /// total at 254 characters. Delivery is the real proof of an address, and
    /// confirmation is how that proof is collected.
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

    /// Set `current_sign_in_at`/`last_sign_in_at` for a successful sign-in.
    pub(crate) fn track_sign_in(&mut self, ip: Option<&str>) {
        self.last_sign_in_at = self.current_sign_in_at.clone();
        self.last_sign_in_ip = self.current_sign_in_ip.clone();
        self.current_sign_in_at = time::now().to_db();
        self.current_sign_in_ip = ip.unwrap_or_default().to_string();
        self.sign_in_count += 1;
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
    /// Whether a local password is set. A Google-created account starts
    /// without one and can set it from the account page.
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
