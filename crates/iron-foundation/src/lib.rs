#![deny(missing_docs)]

//! # iron-foundation
//!
//! The layer-0 vocabulary every iron crate shares: the error type, the HTTP
//! types, Rails-style inflection and UTC time.
//!
//! The crate has no web server, no async runtime and no SQL driver. An ORM, a
//! template engine, a CLI or a desktop app can depend on it without linking
//! `axum`, `tokio` or a database client.
//!
//! ```rust
//! # use iron_foundation::error::Error;
//! let error = Error::not_found("missing post");
//! assert_eq!(error.status().code(), 404);
//! ```

/// The error type every layer returns, and the `Result` alias built on it.
pub mod error;
/// The HTTP vocabulary: methods, statuses, headers, requests and responses.
pub mod http;
/// Rails-style inflection: plurals, underscores, camel case and table names.
pub mod inflect;
/// UTC time, RFC 3339 formatting and HTTP dates.
pub mod time;

pub use error::{Error, Result};
pub use http::Status;
