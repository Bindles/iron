//! Hashed bearer tokens for API requests.
//!
//! An API token is a second credential, separate from the browser session. The
//! client receives the raw value once; the store keeps only its SHA-256 digest.
//! Expiry and revocation are checked on every request. A token can authenticate
//! a request through [`RequestGuard::user`] or directly through
//! [`Auth::authenticate_api_token`].

use std::time::Duration;

use async_trait::async_trait;
use http::{HeaderMap, StatusCode};

use crate::error::AuthError;
use crate::model::{ApiToken, IssuedApiToken, PublicUser};
use crate::recovery::digest;
use crate::service::{lock_expired, Auth, AuthResult};

/// A busy bearer client must not turn every request into a database write.
/// One write per minute keeps `last_used_at` useful without making read-only
/// requests pay for a write lock on every call.
const API_TOKEN_TOUCH_SECONDS: i64 = 60;

/// Read a bearer value from an `Authorization` header.
///
/// The scheme is case-insensitive. A missing or malformed header returns
/// `None`, so a caller can answer `401` without treating it as a store error.
pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(http::header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

/// A request guard: turn a request's bearer token into an account.
///
/// This is the small seam Laravel calls a request guard. It reads one header
/// and delegates to [`Auth::authenticate_api_token`]. Hosts can implement the
/// same trait over another credential, or call the method directly.
#[async_trait]
pub trait RequestGuard: Send + Sync {
    /// The account for the request's bearer token, or `None`.
    async fn user(&self, headers: &HeaderMap) -> AuthResult<Option<PublicUser>>;
}

#[async_trait]
impl RequestGuard for Auth {
    async fn user(&self, headers: &HeaderMap) -> AuthResult<Option<PublicUser>> {
        let Some(token) = bearer_token(headers) else {
            return Ok(None);
        };
        self.authenticate_api_token(token).await
    }
}

impl Auth {
    /// Issue a bearer token for an account.
    ///
    /// The raw value is returned once in [`IssuedApiToken::raw`]. The store
    /// receives only its digest. A name is a short label for the application;
    /// an empty name becomes `API token`, and a name longer than 100 characters
    /// is cut to 100. A zero `ttl` is refused.
    pub async fn issue_api_token(
        &self,
        user_id: i64,
        name: &str,
        ttl: Duration,
    ) -> AuthResult<IssuedApiToken> {
        if ttl.is_zero() {
            return Err(AuthError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "API token expiry must be greater than zero.",
            ));
        }
        if self
            .find_by_id(user_id)
            .await
            .map_err(AuthError::from_store)?
            .is_none()
        {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Account not found."));
        }

        let name = name.trim();
        let name = if name.is_empty() {
            "API token".to_string()
        } else {
            name.chars().take(100).collect()
        };
        let raw = format!(
            "iron_api_{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let seconds = i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX);
        let expires_at = crate::time::format(crate::time::now_unix().saturating_add(seconds));
        let now = crate::time::now();
        let token = self
            .inner
            .store
            .insert_api_token(ApiToken {
                user_id,
                name,
                digest: digest(&raw),
                expires_at,
                created_at: now.clone(),
                updated_at: now,
                ..ApiToken::default()
            })
            .await
            .map_err(AuthError::from_store)?;
        Ok(IssuedApiToken { token, raw })
    }

    /// Revoke one API token owned by `user_id`.
    ///
    /// Returns `false` when the id is unknown or belongs to another account.
    /// Revocation is immediate; there is no cache to wait for.
    pub async fn revoke_api_token(&self, user_id: i64, token_id: i64) -> AuthResult<bool> {
        self.inner
            .store
            .delete_api_token(user_id, token_id)
            .await
            .map_err(AuthError::from_store)
    }

    /// List every API token owned by an account, oldest first.
    ///
    /// The returned rows include the digest; callers that render a response
    /// must show only the safe fields. There is no raw value after issue time.
    pub async fn list_api_tokens(&self, user_id: i64) -> AuthResult<Vec<ApiToken>> {
        if self
            .find_by_id(user_id)
            .await
            .map_err(AuthError::from_store)?
            .is_none()
        {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Account not found."));
        }
        self.inner
            .store
            .list_api_tokens(user_id)
            .await
            .map_err(AuthError::from_store)
    }

    /// Authenticate a raw bearer token.
    ///
    /// Expired tokens are deleted and return `None`. Locked or unconfirmed
    /// accounts do not authenticate. The last-used time is best effort: a
    /// failure to write it does not reject an otherwise valid token. A valid
    /// token is refreshed at most about once a minute; concurrent requests can
    /// race on the first write after that window.
    ///
    /// The returned account is the same safe view as `current_user`, including
    /// the TOTP status and remaining recovery-code count when TOTP is on.
    pub async fn authenticate_api_token(&self, raw: &str) -> AuthResult<Option<PublicUser>> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(None);
        }
        let Some(token) = self
            .inner
            .store
            .find_api_token(&digest(raw))
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        if token.expired() {
            if let Some(id) = token.id {
                let _ = self.inner.store.delete_api_token(token.user_id, id).await;
            }
            return Ok(None);
        }
        let Some(user) = self
            .find_by_id(token.user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
            return Ok(None);
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Ok(None);
        }
        let now = crate::time::now_unix();
        if let Some(id) = token.id {
            let stale = token
                .last_used_at
                .as_deref()
                .and_then(crate::time::parse)
                .is_none_or(|last| now.saturating_sub(last) >= API_TOKEN_TOUCH_SECONDS);
            if stale {
                let _ = self
                    .inner
                    .store
                    .touch_api_token(id, &crate::time::format(now))
                    .await;
            }
        }
        Ok(Some(self.public_user(&user).await?))
    }
}
