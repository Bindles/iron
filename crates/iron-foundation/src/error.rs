//! Framework-wide error type.
//!
//! Every fallible operation in iron returns [`Result<T>`]. An [`Error`]
//! carries enough information for the framework to turn it into an HTTP
//! response on its own, so controller actions can simply use `?` and let the
//! exception handler produce the page — Rails' `rescue_from`, applied
//! framework-wide.

use std::fmt;

use crate::http::Status;

/// The error type used throughout iron.
#[derive(Debug, Clone, PartialEq, Eq)]
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::error::Error;
/// let error = Error::not_found("missing post");
/// assert_eq!(error.status().code(), 404);
/// ```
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
    /// 408 — the request did not finish before its deadline.
    RequestTimeout(String),
    /// 413 — the request body is larger than the configured cap.
    PayloadTooLarge(String),
    /// 422 — validation failed.
    UnprocessableEntity(String),
    /// 429 — the client sent too many requests in a window.
    TooManyRequests(String),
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
    /// A 404 for a missing record or route.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert_eq!(Error::not_found("missing").status().code(), 404);
    /// ```
    pub fn not_found(message: impl Into<String>) -> Self {
        Error::NotFound(message.into())
    }
    /// A 400 for malformed input.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert_eq!(Error::bad_request("malformed").status().code(), 400);
    /// ```
    pub fn bad_request(message: impl Into<String>) -> Self {
        Error::BadRequest(message.into())
    }
    /// A 401 when authentication is required.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert_eq!(Error::unauthorized("sign in").status().code(), 401);
    /// ```
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Error::Unauthorized(message.into())
    }
    /// A 403 when the client is not allowed.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert_eq!(Error::forbidden("not yours").status().code(), 403);
    /// ```
    pub fn forbidden(message: impl Into<String>) -> Self {
        Error::Forbidden(message.into())
    }
    /// A 409 for a conflicting state.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert_eq!(Error::conflict("already exists").status().code(), 409);
    /// ```
    pub fn conflict(message: impl Into<String>) -> Self {
        Error::Conflict(message.into())
    }
    /// A 408 when the request outlived its deadline.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert_eq!(Error::request_timeout("too slow").status().code(), 408);
    /// ```
    pub fn request_timeout(message: impl Into<String>) -> Self {
        Error::RequestTimeout(message.into())
    }
    /// A 413 when the body exceeds the configured cap.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert_eq!(Error::payload_too_large("too big").status().code(), 413);
    /// ```
    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Error::PayloadTooLarge(message.into())
    }
    /// A 422 for a failed validation.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// let error = Error::unprocessable("title is required");
    /// assert_eq!(error.status().code(), 422);
    /// ```
    pub fn unprocessable(message: impl Into<String>) -> Self {
        Error::UnprocessableEntity(message.into())
    }
    /// A 500 for a persistence failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// let error = Error::database("connection lost");
    /// assert_eq!(error.status().code(), 500);
    /// assert_eq!(error.kind(), "database");
    /// ```
    pub fn database(message: impl Into<String>) -> Self {
        Error::Database(message.into())
    }
    /// A 429 when the client sent too many requests in a window.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// let error = Error::too_many_requests("slow down");
    /// assert_eq!(error.status().code(), 429);
    /// assert_eq!(error.kind(), "too_many_requests");
    /// ```
    pub fn too_many_requests(message: impl Into<String>) -> Self {
        Error::TooManyRequests(message.into())
    }
    /// A 500 for a template failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// let error = Error::template("posts/index.html.erb:3");
    /// assert_eq!(error.status().code(), 500);
    /// assert_eq!(error.kind(), "template");
    /// ```
    pub fn template(message: impl Into<String>) -> Self {
        Error::Template(message.into())
    }
    /// A 500 for a configuration problem.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// let error = Error::config("missing session secret");
    /// assert_eq!(error.status().code(), 500);
    /// assert_eq!(error.kind(), "config");
    /// ```
    pub fn config(message: impl Into<String>) -> Self {
        Error::Config(message.into())
    }
    /// A 500 for anything else.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// let error = Error::internal("unexpected");
    /// assert_eq!(error.status().code(), 500);
    /// assert!(error.is_server_error());
    /// ```
    pub fn internal(message: impl Into<String>) -> Self {
        Error::Internal(message.into())
    }

    /// The HTTP status this error maps to.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// # use iron_foundation::http::Status;
    /// assert_eq!(Error::conflict("exists").status(), Status::CONFLICT);
    /// ```
    pub fn status(&self) -> Status {
        match self {
            Error::NotFound(_) => Status::NOT_FOUND,
            Error::BadRequest(_) => Status::BAD_REQUEST,
            Error::Unauthorized(_) => Status::UNAUTHORIZED,
            Error::Forbidden(_) => Status::FORBIDDEN,
            Error::Conflict(_) => Status::CONFLICT,
            Error::RequestTimeout(_) => Status::REQUEST_TIMEOUT,
            Error::PayloadTooLarge(_) => Status::PAYLOAD_TOO_LARGE,
            Error::UnprocessableEntity(_) => Status::UNPROCESSABLE_ENTITY,
            Error::TooManyRequests(_) => Status::TOO_MANY_REQUESTS,
            _ => Status::INTERNAL_SERVER_ERROR,
        }
    }

    /// The human readable message, without any status decoration.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// let error = Error::forbidden("not allowed");
    /// assert_eq!(error.message(), "not allowed");
    /// assert_eq!(error.to_string(), "not allowed");
    /// ```
    pub fn message(&self) -> &str {
        match self {
            Error::NotFound(m)
            | Error::BadRequest(m)
            | Error::Unauthorized(m)
            | Error::Forbidden(m)
            | Error::Conflict(m)
            | Error::RequestTimeout(m)
            | Error::PayloadTooLarge(m)
            | Error::UnprocessableEntity(m)
            | Error::TooManyRequests(m)
            | Error::Database(m)
            | Error::Template(m)
            | Error::Config(m)
            | Error::Internal(m) => m,
        }
    }

    /// Stable identifier for the kind of error, used by the exception handler
    /// to pick a template and by logs to group failures.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert_eq!(Error::not_found("x").kind(), "not_found");
    /// assert_eq!(Error::internal("x").kind(), "internal");
    /// ```
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotFound(_) => "not_found",
            Error::BadRequest(_) => "bad_request",
            Error::Unauthorized(_) => "unauthorized",
            Error::Forbidden(_) => "forbidden",
            Error::Conflict(_) => "conflict",
            Error::RequestTimeout(_) => "request_timeout",
            Error::PayloadTooLarge(_) => "payload_too_large",
            Error::UnprocessableEntity(_) => "unprocessable_entity",
            Error::TooManyRequests(_) => "too_many_requests",
            Error::Database(_) => "database",
            Error::Template(_) => "template",
            Error::Config(_) => "config",
            Error::Internal(_) => "internal",
        }
    }

    /// True for errors that indicate a server-side problem, which the
    /// production exception handler hides behind a generic page.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert!(Error::database("down").is_server_error());
    /// assert!(!Error::not_found("missing").is_server_error());
    /// ```
    pub fn is_server_error(&self) -> bool {
        self.status().is_server_error()
    }

    /// Whether this is a uniqueness conflict from a unique index.
    ///
    /// SQLite says `UNIQUE constraint failed`; the in-memory adapter says
    /// `unique index`. Both are the only errors `create_or_find_by` may
    /// rescue; an unknown message is not treated as a conflict.
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert!(Error::database("UNIQUE constraint failed: posts.title").is_unique_violation());
    /// assert!(!Error::database("row 1 does not exist").is_unique_violation());
    /// ```
    pub fn is_unique_violation(&self) -> bool {
        self.message().to_ascii_lowercase().contains("unique")
    }

    /// Whether this is a uniqueness conflict that names `column`.
    ///
    /// `create_or_find_by` uses this to rescue only the index it is racing
    /// on. A conflict on another column is a real error, not a reason to
    /// return an unrelated row.
    ///
    /// ```rust
    /// # use iron_foundation::error::Error;
    /// assert!(Error::database("UNIQUE constraint failed: posts.title").is_unique_violation_on("title"));
    /// assert!(!Error::database("UNIQUE constraint failed: posts.slug").is_unique_violation_on("title"));
    /// ```
    pub fn is_unique_violation_on(&self, column: &str) -> bool {
        let message = self.message().to_ascii_lowercase();
        message.contains("unique") && message.contains(&column.to_ascii_lowercase())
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
///
/// # Examples
///
/// ```rust
/// # use iron_foundation::error::{Error, Result};
/// fn parse_port(value: &str) -> Result<u16> {
///     value.parse().map_err(|_| Error::bad_request("port must be a number"))
/// }
/// assert_eq!(parse_port("3000").unwrap(), 3000);
/// assert!(parse_port("http").is_err());
/// ```
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_limits_have_their_own_statuses_and_kinds() {
        let timeout = Error::request_timeout("too slow");
        assert_eq!(timeout.status(), Status::REQUEST_TIMEOUT);
        assert_eq!(timeout.kind(), "request_timeout");
        assert_eq!(timeout.message(), "too slow");

        let large = Error::payload_too_large("too big");
        assert_eq!(large.status(), Status::PAYLOAD_TOO_LARGE);
        assert_eq!(large.kind(), "payload_too_large");

        // Both are client errors, so the production handler does not hide
        // them behind the generic 500 page.
        assert!(!timeout.is_server_error());
        assert!(!large.is_server_error());
    }
}
