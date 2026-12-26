//! Hot reload for Axum through the framework-neutral [`hotreload`] ABI.
//!
//! The host keeps its listener and Tokio runtime. A worker `cdylib` exports an
//! Axum [`Router`](axum::Router) through the C ABI; the host serves it as a
//! fallback service. The v2 path streams the response head and body chunks.
//! Rebuilding the worker and calling
//! [`HotReload::open`]`/`Reloader::reload` swaps the router without rebinding
//! the socket.
//!
//! Unlike a typed `extern "Rust"` router export, this boundary does not pass
//! `Router`, `AppState`, `String` or `Vec` across the dynamic-library edge. A
//! request is converted to the JSON envelope in [`hotreload::protocol`], sent
//! as bytes, and converted back on the other side. A wrong C-ABI magic or wire
//! mismatch is therefore a refused load, not undefined behaviour; a different
//! Rust compiler is not a mismatch because no Rust ABI crosses the edge.
//!
//! # Worker
//!
//! ```toml
//! [lib]
//! crate-type = ["cdylib"]
//!
//! [dependencies]
//! axum = "0.8"
//! hotreload-axum = { version = "0.1", default-features = false }
//! ```
//!
//! ```ignore
//! use axum::{routing::get, Router};
//!
//! fn app() -> Router {
//!     Router::new().route("/", get(|| async { "hello" }))
//! }
//!
//! hotreload_axum::export!(app());
//! ```
//!
//! # Host
//!
//! ```ignore
//! use std::sync::Arc;
//! use hotreload::Reloader;
//! # use hotreload_axum::HotReload;
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let reloader = Arc::new(Reloader::open("target/debug/libguest.so")?);
//! let app = HotReload::new(reloader).into_router();
//! # let _ = app;
//! # Ok(())
//! # }
//! ```
//!
//! The host build needs this crate's default `host` feature. The worker needs
//! `default-features = false`; it does not link `libloading`.
//!
//! # Live refresh
//!
//! A host that wants browser refresh and build feedback without the `hotreload`
//! CLI can wrap its router with [`LiveReload::wrap`], call `begin`, `success`
//! and `failure` around a rebuild, call [`LiveReload::markup`] or
//! [`LiveReload::markup_paths`] after a template refresh,
//! [`LiveReload::markup_styles`] for a template and stylesheet edit together,
//! [`LiveReload::bump`] after a generic or asset refresh, or
//! [`LiveReload::styles`] after a stylesheet change. The client opens a
//! server-sent event stream (heartbeat every 10 s; a silent stream falls back to
//! polling), patches changed markup and `<template>` content in place, patches
//! inline `<style>` text when the element count and attributes match, leaves
//! identical markup on a clean baseline alone, and skips the HTML fetch on
//! pages outside the changed routes. It reloads on an asset change, a changed
//! script, head or shape, and restores safe form values, focus, selection and
//! scroll after a full reload. Every fallback reload reports its reason to
//! `POST /__hotreload/report`; the last one is in `last_reload` in the status
//! JSON. The helper applies the same conservative HTML guards as the CLI: HEAD,
//! compressed and empty responses are left alone, and chunked HTML is buffered
//! up to a cap (8 MiB by default, set with
//! [`LiveReload::with_max_html_bytes`]). A page with a Content-Security-Policy
//! is refreshed too: a policy that already allows the client and host
//! connections is unchanged, and otherwise the layer adds one SHA-256 hash for
//! exactly the client, one for the overlay stylesheet `<style>` element (only
//! when inline styles are not already allowed), and narrow `connect-src` paths
//! for the push stream, status poll and report endpoint, never
//! `'unsafe-inline'` or a wildcard. A host with its own middleware can call
//! [`inject`] directly.
//!
//! # State
//!
//! A worker owns its state. A new generation constructs it again. If a
//! database pool, configuration or telemetry handle must survive a reload, the
//! host should own it and expose it through the request/response envelope or
//! an external service; it cannot borrow a Rust value from the host across
//! this boundary. That is the price of a stable ABI, and it is deliberate.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod decisions;
pub mod guest;
pub mod routes;
pub use hotreload;

#[cfg(feature = "host")]
mod host;
#[cfg(feature = "host")]
mod live;
#[cfg(feature = "host")]
pub mod trace;
#[cfg(feature = "host")]
pub use host::{HotReload, HotReloadService};
#[cfg(feature = "host")]
pub use live::{inject, LiveReload};
#[cfg(feature = "host")]
pub use trace::{
    format_trace_tag, trace_file_with_reload_id, TraceEvent, TraceRing, TRACE_FILE_CAP_BYTES,
    TRACE_RING_CAP,
};

/// Export an Axum router from a worker `cdylib`.
///
/// The expression is evaluated once, on the first request. It must produce an
/// `axum::Router` with no state type parameter (`Router<()>`), i.e. one whose
/// state has been applied with `.with_state(...)`.
///
/// This macro emits the same required symbols as
/// [`hotreload::export_handler!`], with a runtime bridge for async handlers,
/// plus the optional v2 stream call, `hot_reload_warm` and
/// `hot_reload_shutdown`. It delegates the symbols to
/// `hotreload::export_symbols!` and `hotreload::export_stream_symbol!` and
/// defines the hooks in the worker crate, so the linker cannot drop them as
/// unused dependency symbols. Warm builds the runtime and sends one synthetic
/// request through the router, so the first real request is already warm.
#[macro_export]
macro_rules! export {
    ($router:expr, manifest = $manifest:expr) => {
        $crate::export!($router);
        $crate::hotreload::export_manifest!($manifest);
    };
    ($router:expr) => {
        fn __hotreload_handlers() -> &'static $crate::guest::Handlers {
            static HANDLERS: ::std::sync::OnceLock<$crate::guest::Handlers> =
                ::std::sync::OnceLock::new();
            HANDLERS.get_or_init(|| $crate::guest::handlers($router))
        }

        fn __hotreload_handler() -> &'static $crate::hotreload::guest::Handler {
            &__hotreload_handlers().sync
        }

        fn __hotreload_stream_handler() -> &'static $crate::hotreload::guest::StreamHandler {
            &__hotreload_handlers().stream
        }

        $crate::hotreload::export_symbols!(@core_only __hotreload_handler);
        $crate::hotreload::export_stream_symbol!(__hotreload_stream_handler);

        /// Warm the worker: build the runtime, the router state and the first
        /// service, then return `0`. A failure is `1`; a panic is caught here.
        #[no_mangle]
        pub extern "C" fn hot_reload_warm() -> i32 {
            match ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| {
                // Build and register the handler first: warm works on the
                // worker the handler registers. Without this call the worker
                // slot is empty and warm is a no-op.
                __hotreload_handler();
                $crate::guest::warm()
            })) {
                Ok(status) => status,
                Err(_) => 1,
            }
        }

        /// Stop the worker's runtime and drop its router. The host calls this
        /// after the last request and before it unloads the library.
        #[no_mangle]
        pub extern "C" fn hot_reload_shutdown() -> usize {
            $crate::guest::shutdown()
        }
    };
}
