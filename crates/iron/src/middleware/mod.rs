//! Cross-cutting layers around the request pipeline.
//!
//! The request trace lives here: one versioned JSON document per request,
//! with the same field names the `iron-trace` crate writes.

/// Request tracing, its ring buffer and the ORM query wrapper.
pub mod trace;
