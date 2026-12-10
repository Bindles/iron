//! Errors the core can explain to a client.

use std::collections::BTreeMap;
use std::fmt;

use http::StatusCode;

use crate::session::SessionError;
use crate::store::StoreError;

/// A failed authentication operation.
#[derive(Debug, Clone)]
pub struct AuthError {
    status: StatusCode,
    message: String,
    fields: BTreeMap<String, String>,
    internal: Option<String>,
}

impl AuthError {
    /// Build an error with a status and a client-safe message.
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        AuthError {
            status,
            message: message.into(),
            fields: BTreeMap::new(),
            internal: None,
        }
    }

    /// Build an error with one field message.
    pub fn field(
        status: StatusCode,
        message: impl Into<String>,
        field: &str,
        detail: impl Into<String>,
    ) -> Self {
        let mut error = AuthError::new(status, message);
        error.fields.insert(field.to_string(), detail.into());
        error
    }

    /// The indistinguishable credential failure.
    pub fn invalid_credentials() -> Self {
        AuthError::new(StatusCode::UNAUTHORIZED, "Invalid email or password.")
    }

    /// The account has not confirmed its email yet.
    pub fn unconfirmed() -> Self {
        AuthError::new(
            StatusCode::UNAUTHORIZED,
            "Please confirm your email address before signing in.",
        )
    }

    /// The account is locked. This is the same response as a bad password.
    pub fn locked() -> Self {
        AuthError::invalid_credentials()
    }

    /// Too many attempts in the cool-down window.
    pub fn throttled() -> Self {
        AuthError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many attempts. Try again in a few minutes.",
        )
    }

    /// A one-time link is missing, consumed or expired.
    pub fn invalid_token() -> Self {
        AuthError::field(
            StatusCode::UNPROCESSABLE_ENTITY,
            "That link is invalid or has expired.",
            "token",
            "is invalid or has expired",
        )
    }

    /// A CSRF check failed.
    pub fn forbidden() -> Self {
        AuthError::new(
            StatusCode::FORBIDDEN,
            "Can't verify CSRF token authenticity.",
        )
    }

    pub(crate) fn internal(error: impl fmt::Display) -> Self {
        AuthError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Authentication is temporarily unavailable.".to_string(),
            fields: BTreeMap::new(),
            internal: Some(error.to_string()),
        }
    }

    pub(crate) fn from_store(error: StoreError) -> Self {
        match error {
            StoreError::DuplicateEmail => AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "has already been taken",
            ),
            StoreError::Conflict(detail) => AuthError::internal(detail),
            StoreError::Backend(detail) => AuthError::internal(detail),
        }
    }

    pub(crate) fn from_session(error: SessionError) -> Self {
        match error {
            SessionError::Backend(detail) => AuthError::internal(detail),
        }
    }

    /// The HTTP status the adapter should use.
    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// The message safe to show to the client.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Validation messages keyed by form field.
    pub fn fields(&self) -> &BTreeMap<String, String> {
        &self.fields
    }

    /// The validation message for one field.
    pub fn field_error(&self, field: &str) -> Option<&str> {
        self.fields.get(field).map(String::as_str)
    }

    /// The diagnostic detail for a server-side failure.
    pub fn internal_detail(&self) -> Option<&str> {
        self.internal.as_deref()
    }
}

impl fmt::Display for AuthError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for AuthError {}
