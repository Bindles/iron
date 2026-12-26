//! Framework-wide error type.
//!
//! Re-exported from [`iron_foundation::error`], the shared error type the ORM
//! and the foundation crates use. Every fallible operation in iron returns
//! [`Result<T>`]. An [`Error`] carries enough information for the framework
//! to turn it into an HTTP response on its own, so controller actions can
//! simply use `?` and let the exception handler produce the page — Rails'
//! `rescue_from`, applied framework-wide.

pub use iron_foundation::error::*;
