//! The optional shutdown hook, tested across a real dynamic library.
//!
//! The Axum guest exports `hot_reload_shutdown` from the `export!` macro. A
//! host that finds the symbol calls it after the last request and before the
//! library unloads. This test builds the demo guest, loads it, calls it, and
//! drops it, so a missing symbol or a wrong signature fails here rather than
//! showing up as a slow leak in a development session.

#![cfg(all(feature = "builder", feature = "loader"))]

use std::time::{SystemTime, UNIX_EPOCH};

mod common;

use common::{copy_fixture, demo_guest};
use hotreload::{Generation, Request};

#[test]
fn the_demo_guest_reclaims_its_state_before_unload() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "hotreload-shutdown-hook-{}-{stamp}",
        std::process::id()
    ));
    let dylib = copy_fixture(demo_guest(), &dir, "demo");
    let generation = Generation::load_staged(&dylib).expect("the demo guest loads");

    assert!(
        generation.has_shutdown(),
        "hotreload_axum::export! must emit the optional hot_reload_shutdown symbol"
    );
    let response = generation
        .handle(Request::new("GET", "/"))
        .expect("the demo guest answers");
    assert_eq!(response.status, 200);

    // Dropping the last handle calls the hook and stops the worker runtime.
    // A wrong signature would crash the test process here.
    drop(generation);
    let _ = std::fs::remove_dir_all(&dir);
}
