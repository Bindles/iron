//! Framework-neutral hot reload for Rust servers.
//!
//! A host process keeps its listener, runtime and infrastructure alive while a
//! worker `cdylib` is rebuilt and replaced. The boundary is a stable C ABI and
//! a versioned JSON HTTP envelope, not Rust's unstable ABI:
//!
//! * [`protocol`] defines the request/response wire format.
//! * [`guest`] runs inside the worker, exports the required C symbols (and the
//!   optional v2 stream call) and owns the response allocator.
//! * [`loader`] runs inside the host, verifies [`ABI_FINGERPRINT`] and the
//!   protocol version, then calls the worker.
//! * [`reloader`] swaps generations atomically. A request holds an `Arc` to the
//!   generation it started on, so an in-flight request can finish after the
//!   swap; the old library unloads only when its last request is done.
//! * [`builder`] drives `cargo build` and finds the `cdylib` artifact.
//! * [`platform`] holds the per-OS library handle, unload check, file locking
//!   and path rules.
//! * [`staging`] names the unique staged link or copy of a generation and
//!   sweeps abandoned files on the next start.
//! * [`watch`] is a deterministic content watcher for development hosts.
//! * [`spec`] holds the total reference decisions for load validation, the
//!   generation state, the stream status and the staging sweep.
//! * [`lifecycle`] is a small finite state model of load, swap, keep-alive,
//!   drain, cancel and unload; Kani proves its safety invariants.
//!
//! # Boundary
//!
//! The ABI covers bytes, not Rust values. A worker may use any framework whose
//! request and response can be converted to the envelope. The host never
//! shares a `Vec`, `String`, trait object or `AppState` with the worker, so a
//! stale generation cannot leave a function pointer into an unloaded library
//! holding host-owned data.
//!
//! That safety comes with an honest limit: arbitrary live application state is
//! not transferred across a reload. A worker constructs its own state, and a
//! new generation constructs fresh state. Infrastructure that must survive —
//! a database pool, object store, telemetry handle — belongs to the host or to
//! an external service, not to the reloadable library. The Axum adapter is
//! explicit about this.
//!
//! # The ABI check
//!
//! [`ABI_FINGERPRINT`] is a stable C-ABI magic, not a hash of the Rust
//! compiler. No Rust type or function pointer crosses this boundary, so a
//! worker may be built by a different toolchain, or in C, as long as it exports
//! the same magic, protocol version and `repr(C)` buffer. The wire version is
//! checked separately through `hot_reload_protocol`. This is a layout guard,
//! not a security boundary; load only libraries you trust.
//!
//! Workers must be built with `panic = "unwind"`: the boundary catches a
//! panicking handler and turns it into a status, which `panic = "abort"`
//! cannot do. The crate refuses to compile in an abort profile rather than
//! silently turning a worker panic into a process abort.
//!
//! # Host and worker
//!
//! Host (`examples/hot-reload/host/src/main.rs` in this tree):
//!
//! ```ignore
//! use std::sync::Arc;
//! use hotreload::{CargoBuilder, Reloader};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let builder = CargoBuilder::new("guest/Cargo.toml", "guest");
//! let dylib = builder.build()?;
//! let reloader = Arc::new(Reloader::open(dylib)?);
//! # let _ = reloader;
//! # Ok(())
//! # }
//! ```
//!
//! Worker (`guest/src/lib.rs`):
//!
//! ```ignore
//! use hotreload::{Request, Response};
//!
//! fn app(_request: Request) -> Response {
//!     Response::text(200, "hello")
//! }
//!
//! hotreload::export_handler!(app);
//! ```
//!
//! For Axum, use [`hotreload-axum`](https://docs.rs/hotreload-axum) instead of
//! writing the sync bridge yourself.

#![deny(unsafe_op_in_unsafe_fn)]

// Kani compiles every crate with panic = "abort" and only verifies the pure
// `spec` decisions here; the worker catch_unwind boundary is covered by tests.
#[cfg(all(panic = "abort", not(kani)))]
compile_error!(
    "hotreload requires panic = \"unwind\": a worker panic must become a status, not abort the host"
);

pub mod guest;
pub mod journal;
pub mod lifecycle;
pub mod manifest;
pub mod platform;
pub mod protocol;
pub mod spec;
pub mod staging;
pub mod watch;

#[cfg(feature = "builder")]
pub mod builder;
#[cfg(feature = "loader")]
pub mod loader;
#[cfg(feature = "loader")]
pub mod reloader;

/// The wire version this build speaks.
pub const WIRE_VERSION: u32 = protocol::PROTOCOL_VERSION;

/// The stable C-ABI magic a worker exports and a host checks before calling it.
///
/// This value is also in `include/hotreload.h`; it is deliberately independent
/// of the Rust compiler, package version and host features. The wire format has
/// its own [`WIRE_VERSION`], checked through the `hot_reload_protocol` export.
pub const ABI_FINGERPRINT: u64 = 0x686f_745f_7265_6c01;

pub use protocol::{Request, Response};

#[cfg(feature = "builder")]
pub use builder::{BuildError, CargoBuilder, Profile};
pub use journal::{ReloadEvent, ReloadJournal, JOURNAL_SCHEMA_VERSION};
#[cfg(feature = "loader")]
pub use loader::{Generation, HandleError, LoadError};
pub use manifest::{
    ManifestCapabilities, ManifestError, ManifestHealth, ManifestRoute, WorkerManifest,
    MANIFEST_SCHEMA_VERSION, MANIFEST_SYMBOL_NAME, MAX_MANIFEST_BYTES, MAX_MANIFEST_ROUTES,
};
#[cfg(feature = "loader")]
pub use reloader::{
    DrainDecision, GenerationSource, HealthGate, HealthMethod, ReloadPolicy, Reloaded, Reloader,
    TestWindowPolicy, DEFAULT_DRAIN_KILL, DEFAULT_DRAIN_WARN, DEFAULT_HEALTH_TIMEOUT,
    DEFAULT_MAX_GENERATIONS, DEFAULT_TEST_WINDOW_DURATION, DEFAULT_TEST_WINDOW_FAILURE_THRESHOLD,
    DEFAULT_TEST_WINDOW_REQUESTS,
};
pub use staging::StageMode;
pub use watch::{Fingerprint, Watcher};
