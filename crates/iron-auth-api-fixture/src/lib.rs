//! An external crate that type-checks the public `iron::auth` surface.
//!
//! The 45 in-crate tests can see private items. This crate can only use the
//! exports a real application sees, so a removed type or a changed signature
//! fails here first.

#[doc(hidden)]
pub use iron as iron_crate;
