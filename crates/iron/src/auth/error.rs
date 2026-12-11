use std::collections::BTreeMap;
use std::fmt;

use crate::http::Status;

/// A failed authentication operation.
///
/// The HTTP adapter renders [`AuthError::message`] as the user-facing error and
/// [`AuthError::fields`] as per-field validation messages. Credential failures
/// deliberately use one message for an unknown email and a wrong password, so
/// the response cannot be used to enumerate accounts.
#[derive(Debug, Clone)]
pub struct AuthError {
    status: Status,
    message: String,
    fields: BTreeMap<String, String>,
    internal: Option<String>,
}

impl AuthError {
    /// Build an error with an HTTP status and a client-safe message.
    pub fn new(status: Status, message: impl Into<String>) -> Self {
        AuthError {
            status,
            message: message.into(),
            fields: BTreeMap::new(),
            internal: None,
        }
    }

    pub(crate) fn field(
        status: Status,
        message: impl Into<String>,
        field: &str,
        detail: impl Into<String>,
    ) -> Self {
        let mut error = AuthError::new(status, message);
        error.fields.insert(field.to_string(), detail.into());
        error
    }

    /// The indistinguishable credential failure used for an unknown email and
    /// a wrong password.
    pub fn invalid_credentials() -> Self {
        AuthError::new(Status::UNAUTHORIZED, "Invalid email or password.")
    }

    /// The account has not confirmed its email yet.
    pub fn unconfirmed() -> Self {
        AuthError::new(
            Status::UNAUTHORIZED,
            "Please confirm your email address before signing in.",
        )
    }

    /// The account is temporarily locked.
    ///
    /// The response is deliberately the same generic credential failure as a
    /// wrong password: otherwise a 429 on the fifth attempt would reveal that
    /// an email is registered. An unlock link is still mailed automatically.
    pub fn locked() -> Self {
        AuthError::invalid_credentials()
    }

    /// The caller has made too many attempts in the cool-down window.
    pub fn throttled() -> Self {
        AuthError::new(
            Status::TOO_MANY_REQUESTS,
            "Too many attempts. Try again in a few minutes.",
        )
    }

    /// A reset, confirmation, unlock or magic-link token is missing, consumed
    /// or expired.
    pub fn invalid_token() -> Self {
        AuthError::field(
            Status::UNPROCESSABLE_ENTITY,
            "That link is invalid or has expired.",
            "token",
            "is invalid or has expired",
        )
    }

    #[cfg(any(test, feature = "oauth"))]
    pub(crate) fn internal(error: impl fmt::Display) -> Self {
        AuthError {
            status: Status::INTERNAL_SERVER_ERROR,
            message: "Authentication is temporarily unavailable.".to_string(),
            fields: BTreeMap::new(),
            internal: Some(error.to_string()),
        }
    }

    #[cfg(test)]
    pub(crate) fn from_iron(error: crate::Error) -> Self {
        AuthError::internal(error.message())
    }

    /// Convert a neutral-core error into iron's public error.
    pub(crate) fn from_core(error: iron_auth_core::AuthError) -> Self {
        AuthError {
            status: Status::from_u16(error.status().as_u16())
                .unwrap_or(Status::INTERNAL_SERVER_ERROR),
            message: error.message().to_string(),
            fields: error.fields().clone(),
            internal: error.internal_detail().map(str::to_string),
        }
    }

    /// Convert an iron error into the neutral core's error.
    #[cfg(feature = "oauth")]
    pub(crate) fn into_core(self) -> iron_auth_core::AuthError {
        let status = axum::http::StatusCode::from_u16(self.status.code())
            .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        iron_auth_core::AuthError::new(status, self.message)
    }

    /// The HTTP status the adapter should use.
    pub fn status(&self) -> Status {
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

    /// The validation message for one field, if any.
    pub fn field_error(&self, field: &str) -> Option<&str> {
        self.fields.get(field).map(String::as_str)
    }

    /// The diagnostic detail for a server-side failure.
    ///
    /// This is `None` for ordinary user errors. Applications may log it; the
    /// HTTP adapter never renders it.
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
