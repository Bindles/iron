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
use crate::model::{normalize_scopes, ApiToken, IssuedApiToken, PublicUser};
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
        self.issue_api_token_with_scopes(user_id, name, ttl, &[])
            .await
    }

    /// Issue a scoped bearer token for an account.
    ///
    /// An empty `scopes` list is an unrestricted legacy token. A non-empty
    /// list is normalized and stored with the token; authentication with a
    /// required scope then needs an exact match. See [`ApiToken::allows`].
    pub async fn issue_api_token_with_scopes(
        &self,
        user_id: i64,
        name: &str,
        ttl: Duration,
        scopes: &[String],
    ) -> AuthResult<IssuedApiToken> {
        if !self.inner.config.modules.api_tokens {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        if ttl.is_zero() {
            return Err(AuthError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "API token expiry must be greater than zero.",
            ));
        }
        let scopes = normalize_scopes(scopes).map_err(|message| {
            AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "scopes",
                message,
            )
        })?;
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
        let raw = new_raw_token();
        let seconds = i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX);
        let now_unix = self.now_unix();
        let expires_at = crate::time::format(now_unix.saturating_add(seconds));
        let now = crate::time::format(now_unix);
        let token = self
            .inner
            .store
            .insert_api_token(ApiToken {
                user_id,
                name,
                digest: digest(&raw),
                scopes,
                expires_at,
                created_at: now.clone(),
                updated_at: now,
                ..ApiToken::default()
            })
            .await
            .map_err(AuthError::from_store)?;
        Ok(IssuedApiToken { token, raw })
    }

    /// Replace a token while keeping it valid for `overlap`.
    ///
    /// The new token has the old token's name and scopes. The old token stops
    /// working after `overlap`; zero means immediately. This lets a client
    /// deploy the new value before the old one is refused. Both writes are one
    /// store operation where the store supports it.
    pub async fn rotate_api_token(
        &self,
        user_id: i64,
        token_id: i64,
        ttl: Duration,
        overlap: Duration,
    ) -> AuthResult<IssuedApiToken> {
        if !self.inner.config.modules.api_tokens {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        if ttl.is_zero() {
            return Err(AuthError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "API token expiry must be greater than zero.",
            ));
        }
        let tokens = self.list_api_tokens(user_id).await?;
        let old = tokens
            .into_iter()
            .find(|token| token.id == Some(token_id))
            .ok_or_else(|| AuthError::new(StatusCode::NOT_FOUND, "API token not found."))?;
        if old.expired_at(self.now_unix()) {
            return Err(AuthError::new(
                StatusCode::NOT_FOUND,
                "API token not found.",
            ));
        }

        let raw = new_raw_token();
        let now_unix = self.now_unix();
        let now = crate::time::format(now_unix);
        let seconds = i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX);
        let replacement = ApiToken {
            user_id,
            name: old.name.clone(),
            digest: digest(&raw),
            scopes: old.scopes.clone(),
            expires_at: crate::time::format(now_unix.saturating_add(seconds)),
            created_at: now.clone(),
            updated_at: now,
            ..ApiToken::default()
        };
        // Rotation may shorten the old token's life, never extend it. A token
        // that had one minute left must not gain a month because the caller
        // passed a longer overlap than the remaining lifetime.
        let overlap_end =
            now_unix.saturating_add(i64::try_from(overlap.as_secs()).unwrap_or(i64::MAX));
        let original_end = crate::time::parse(&old.expires_at).unwrap_or(overlap_end);
        let old_expires = crate::time::format(overlap_end.min(original_end).max(now_unix));
        let token = self
            .inner
            .store
            .rotate_api_token(user_id, token_id, replacement, old_expires)
            .await
            .map_err(AuthError::from_store)?;
        Ok(IssuedApiToken { token, raw })
    }

    /// Revoke one API token owned by `user_id`.
    ///
    /// Returns `false` when the id is unknown or belongs to another account.
    /// Revocation is immediate; there is no cache to wait for.
    pub async fn revoke_api_token(&self, user_id: i64, token_id: i64) -> AuthResult<bool> {
        if !self.inner.config.modules.api_tokens {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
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
        if !self.inner.config.modules.api_tokens {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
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
        self.authenticate_api_token_with_scope_option(raw, None)
            .await
    }

    /// Authenticate a token and require one scope.
    ///
    /// An unrestricted legacy token (empty scope list) passes. A scoped token
    /// must contain the exact name. The user is returned only after the token,
    /// expiry, account lock and confirmation checks pass.
    pub async fn authenticate_api_token_with_scope(
        &self,
        raw: &str,
        required_scope: &str,
    ) -> AuthResult<Option<PublicUser>> {
        self.authenticate_api_token_with_scope_option(raw, Some(required_scope))
            .await
    }

    async fn authenticate_api_token_with_scope_option(
        &self,
        raw: &str,
        required_scope: Option<&str>,
    ) -> AuthResult<Option<PublicUser>> {
        if !self.inner.config.modules.api_tokens {
            return Ok(None);
        }
        // Scopes are stored lowercased; trimming and comparing in place avoids
        // a `String` allocation on every scoped bearer-token request.
        let required_scope = required_scope.map(str::trim);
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
        if token.expired_at(self.now_unix()) {
            if let Some(id) = token.id {
                let _ = self.inner.store.delete_api_token(token.user_id, id).await;
            }
            return Ok(None);
        }
        if let Some(scope) = required_scope {
            let allowed = token.scopes.is_empty()
                || token
                    .scopes
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(scope));
            if !allowed {
                return Ok(None);
            }
        }
        let Some(user) = self
            .find_by_id(token.user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        if self.inner.config.modules.lockable
            && user.locked()
            && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix())
        {
            return Ok(None);
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Ok(None);
        }
        let now = self.now_unix();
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

fn new_raw_token() -> String {
    format!(
        "iron_api_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
