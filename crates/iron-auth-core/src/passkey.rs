//! Framework-neutral passkey flow seam.
//!
//! The core owns the HTTP routes, session state, CSRF, account checks, factor
//! summary and TOTP challenge continuation. The host supplies WebAuthn
//! ceremonies through [`PasskeyBackend`]; `iron-auth-passkey` implements this
//! trait without making the neutral core depend on `webauthn-rs`.

use serde::{Deserialize, Serialize};

use crate::service::AuthResult;

/// Public metadata for one stored passkey.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeySummary {
    /// The credential id, base64url without padding.
    pub credential_id: String,
    /// The user-chosen label.
    pub name: String,
    /// Creation time, in Unix seconds.
    pub created_at: i64,
    /// Last successful authentication, in Unix seconds.
    pub last_used_at: Option<i64>,
}

/// A started WebAuthn ceremony.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyChallenge {
    /// The opaque server-side ceremony state id. Never send it to the browser
    /// as the WebAuthn challenge; the core stores it in the server session.
    pub state_id: String,
    /// The browser options for `navigator.credentials.create` or `.get`.
    pub challenge: serde_json::Value,
}

/// Factors that remain besides one passkey, for the last-factor guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasskeyFactorSummary {
    /// Whether the account has a password.
    pub has_password: bool,
    /// Whether TOTP is enabled.
    pub totp_enabled: bool,
    /// How many passkeys the account has, including the one being removed.
    pub passkey_count: usize,
}

/// The host's passkey ceremony and credential store.
///
/// The backend checks freshness for registration and removal itself, as the
/// `iron-auth-passkey` service does. Every method maps failures to a client
/// safe [`AuthError`].
#[async_trait::async_trait]
pub trait PasskeyBackend: Send + Sync {
    /// Every passkey owned by one account.
    async fn list(&self, user_id: i64) -> AuthResult<Vec<PasskeySummary>>;

    /// Start enrollment after a fresh authentication.
    #[allow(clippy::too_many_arguments)]
    async fn start_registration(
        &self,
        scope: &str,
        user_id: i64,
        email: &str,
        display_name: &str,
        last_auth_at: i64,
        now: i64,
        maximum_age: std::time::Duration,
    ) -> AuthResult<PasskeyChallenge>;

    /// Finish enrollment and store the new credential.
    async fn finish_registration(
        &self,
        state_id: &str,
        credential: serde_json::Value,
        name: &str,
    ) -> AuthResult<PasskeySummary>;

    /// Start a passkey authentication ceremony for one account.
    async fn start_authentication(&self, user_id: i64) -> AuthResult<PasskeyChallenge>;

    /// Finish authentication and return the owning account id.
    async fn finish_authentication(
        &self,
        state_id: &str,
        credential: serde_json::Value,
    ) -> AuthResult<i64>;

    /// Rename one credential owned by `user_id`.
    async fn rename(
        &self,
        user_id: i64,
        credential_id: &str,
        name: &str,
    ) -> AuthResult<PasskeySummary>;

    /// Remove one credential after the freshness and last-factor checks.
    #[allow(clippy::too_many_arguments)]
    async fn remove_with_step_up(
        &self,
        user_id: i64,
        credential_id: &str,
        summary: PasskeyFactorSummary,
        last_auth_at: i64,
        now: i64,
        maximum_age: std::time::Duration,
    ) -> AuthResult<bool>;

    /// Remove every credential owned by an account during account deletion.
    async fn delete_all(&self, user_id: i64) -> AuthResult<()>;
}
