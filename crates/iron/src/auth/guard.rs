//! The request-shaped entry point for API tokens.
//!
//! `RequestGuard` reads an `Authorization: Bearer …` header and returns the
//! account for the token. The core crate has the same trait over its neutral
//! `http::HeaderMap`; this one uses iron's header type and user type.

use async_trait::async_trait;

use crate::auth::service::{Auth, AuthResult};
use crate::auth::user::PublicUser;
use crate::http::HeaderMap;

/// Read a bearer value from an `Authorization` header.
///
/// The scheme is case-insensitive. A missing or malformed header returns
/// `None`, so a controller can answer `401` without a store call.
pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get("authorization")?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

/// Turn a request's bearer token into an account.
///
/// A request without a bearer token, with a malformed header, an expired
/// token or a revoked token returns `None`. The controller decides the status.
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
