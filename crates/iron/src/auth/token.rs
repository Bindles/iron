use serde::{Deserialize, Serialize};

use crate::time;
use crate::Model;

/// A hashed, expiring one-time token.
///
/// The database never stores the token a browser or mail link receives; it
/// stores its SHA-256 digest. A row is deleted when it is consumed, so a
/// replayed link fails even before its expiry is checked.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
#[model(table = "auth_tokens")]
#[serde(default)]
pub(crate) struct AuthToken {
    pub id: Option<i64>,
    pub user_id: i64,
    pub purpose: String,
    pub digest: String,
    pub expires_at: String,
    pub created_at: String,
    pub updated_at: String,
}

impl AuthToken {
    pub(crate) fn new(
        user_id: i64,
        purpose: TokenPurpose,
        digest: String,
        expires_at: String,
    ) -> Self {
        AuthToken {
            id: None,
            user_id,
            purpose: purpose.as_str().to_string(),
            digest,
            expires_at,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    pub(crate) fn expired(&self) -> bool {
        time::unix_from(&self.expires_at).is_some_and(|expires| expires <= time::now_unix())
    }
}

/// What a token may be exchanged for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenPurpose {
    ResetPassword,
    Confirmation,
    Unlock,
    Remember,
    MagicLink,
    TOTPRecovery,
}

impl TokenPurpose {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            TokenPurpose::ResetPassword => "reset_password",
            TokenPurpose::Confirmation => "confirmation",
            TokenPurpose::Unlock => "unlock",
            TokenPurpose::Remember => "remember",
            TokenPurpose::MagicLink => "magic_link",
            TokenPurpose::TOTPRecovery => "totp_recovery",
        }
    }
}
