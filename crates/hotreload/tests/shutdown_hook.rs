//! The optional shutdown hook, tested across a real dynamic library.
//!
//! The Axum guest exports `hot_reload_shutdown` from the `export!` macro. A
//! host that finds the symbol calls it after the last request and before the
//! library unloads. This test builds the demo guest, loads it, calls it, and
//! drops it, so a missing symbol or a wrong signature fails here rather than
//! showing up as a slow leak in a development session.

#![cfg(all(feature = "builder", feature = "loader"))]

use std::path::Path;

use hotreload::{CargoBuilder, Generation, Request};

#[test]
fn the_demo_guest_reclaims_its_state_before_unload() {
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hot-reload/guest/Cargo.toml");
    let dylib = CargoBuilder::new(&manifest, "hotreload-demo-guest")
        .build()
        .expect("the demo guest builds");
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
}
