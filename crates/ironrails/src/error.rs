//! Framework-wide error type.
//!
//! Every fallible operation in ironrails returns [`Result<T>`]. An [`Error`]
//! carries enough information for the framework to turn it into an HTTP
//! response on its own, so controller actions can simply use `?` and let the
//! exception handler produce the page — Rails' `rescue_from`, applied
//! framework-wide.

use std::fmt;

use crate::http::Status;

/// The error type used throughout ironrails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// 404 — the record or route does not exist.
    NotFound(String),
    /// 400 — malformed input.
    BadRequest(String),
    /// 401 — authentication required.
    Unauthorized(String),
    /// 403 — authenticated but not allowed.
    Forbidden(String),
    /// 409 — conflicting state.
    Conflict(String),
    /// 422 — validation failed.
    UnprocessableEntity(String),
    /// 500 — persistence failure.
    Database(String),
    /// 500 — template compilation or rendering failure.
    Template(String),
    /// 500 — configuration problem.
    Config(String),
    /// 500 — anything else.
    Internal(String),
}

impl Error {
    pub fn not_found(message: impl Into<String>) -> Self {
        Error::NotFound(message.into())
    }
    pub fn bad_request(message: impl Into<String>) -> Self {
        Error::BadRequest(message.into())
    }
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Error::Unauthorized(message.into())
    }
    pub fn forbidden(message: impl Into<String>) -> Self {
        Error::Forbidden(message.into())
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Error::Conflict(message.into())
    }
    pub fn unprocessable(message: impl Into<String>) -> Self {
        Error::UnprocessableEntity(message.into())
    }
    pub fn database(message: impl Into<String>) -> Self {
        Error::Database(message.into())
    }
    pub fn template(message: impl Into<String>) -> Self {
        Error::Template(message.into())
    }
    pub fn config(message: impl Into<String>) -> Self {
        Error::Config(message.into())
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Error::Internal(message.into())
    }

    /// The HTTP status this error maps to.
    pub fn status(&self) -> Status {
        match self {
            Error::NotFound(_) => Status::NOT_FOUND,
            Error::BadRequest(_) => Status::BAD_REQUEST,
            Error::Unauthorized(_) => Status::UNAUTHORIZED,
            Error::Forbidden(_) => Status::FORBIDDEN,
            Error::Conflict(_) => Status::CONFLICT,
            Error::UnprocessableEntity(_) => Status::UNPROCESSABLE_ENTITY,
            _ => Status::INTERNAL_SERVER_ERROR,
        }
    }

    /// The human readable message, without any status decoration.
    pub fn message(&self) -> &str {
        match self {
            Error::NotFound(m)
            | Error::BadRequest(m)
            | Error::Unauthorized(m)
            | Error::Forbidden(m)
            | Error::Conflict(m)
            | Error::UnprocessableEntity(m)
            | Error::Database(m)
            | Error::Template(m)
            | Error::Config(m)
            | Error::Internal(m) => m,
        }
    }

    /// Stable identifier for the kind of error, used by the exception handler
    /// to pick a template and by logs to group failures.
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotFound(_) => "not_found",
            Error::BadRequest(_) => "bad_request",
            Error::Unauthorized(_) => "unauthorized",
            Error::Forbidden(_) => "forbidden",
            Error::Conflict(_) => "conflict",
            Error::UnprocessableEntity(_) => "unprocessable_entity",
            Error::Database(_) => "database",
            Error::Template(_) => "template",
            Error::Config(_) => "config",
            Error::Internal(_) => "internal",
        }
    }

    /// True for errors that indicate a server-side problem, which the
    /// production exception handler hides behind a generic page.
    pub fn is_server_error(&self) -> bool {
        self.status().is_server_error()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::Internal(format!("io error: {err}"))
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Error::Internal(format!("json error: {err}"))
    }
}

impl From<std::num::ParseIntError> for Error {
    fn from(err: std::num::ParseIntError) -> Self {
        Error::bad_request(format!("invalid integer: {err}"))
    }
}

/// Framework result alias.
pub type Result<T> = std::result::Result<T, Error>;
