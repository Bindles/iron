//! Versioned request traces for iron.
//!
//! One trace is one JSON document. The picture, the text view and the agent
//! all read the same document. See `TRACE.md` in the repository root for the
//! contract.
//!
//! ```rust
//! use iron_trace::{Event, Phase, Trace};
//!
//! let mut trace = Trace::new(
//!     "01J8Z3K4Q7",
//!     "GET",
//!     "/posts/10",
//!     "2026-12-14T10:00:00.000Z",
//! );
//! trace.push(
//!     Event::new(Phase::Route, "match", 0.0, 0.3)
//!         .with_data("route", serde_json::json!("/posts/:id")),
//! );
//! trace.finish(200, 12.4);
//! trace.validate().unwrap();
//!
//! let json = trace.to_json().unwrap();
//! assert_eq!(Trace::from_json(&json).unwrap(), trace);
//! ```

pub mod format;

pub use format::{
    Event, Phase, Trace, TraceError, GENERATION_FIELD, GENERATION_HEADER, SCHEMA_VERSION,
};
