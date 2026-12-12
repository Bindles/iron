use serde::{Deserialize, Serialize};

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

/// A hashed bearer token for API requests.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
#[model(table = "auth_api_tokens")]
#[serde(default)]
pub(crate) struct AuthApiToken {
    pub id: Option<i64>,
    pub user_id: i64,
    pub name: String,
    pub digest: String,
    /// Comma-separated scopes. `None` or empty means unrestricted, including
    /// for rows written before scopes existed.
    pub scopes: Option<String>,
    pub expires_at: String,
    pub last_used_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// The token the test seam can issue. The live flows issue their own tokens.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenPurpose {
    Remember,
}
