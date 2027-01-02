//! H14: a Tower/Hyper worker builds, swaps and serves through the real loader.
//!
//! The fixture uses Hyper request and response values and a Tower `oneshot`
//! call, not Axum. Axum is a Tower service, but this test keeps the framework
//! adapter separate from the framework-neutral worker contract.

#![cfg(all(feature = "builder", feature = "loader"))]

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

mod common;

use common::{copy_fixture, hyper_guest};
use hotreload::{Reloader, Request};

fn temp_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("hotreload-hyper-{}-{stamp}", std::process::id()))
}

fn body(reloader: &Reloader, path: &str) -> String {
    let response = reloader
        .handle(Request::new("GET", path))
        .expect("the Hyper worker answers");
    assert_eq!(response.status, 200, "GET {path}");
    String::from_utf8(response.body).expect("the fixture returns UTF-8")
}

#[test]
fn a_tower_hyper_worker_builds_swaps_and_serves() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("the fixture directory");

    // Two cached generations: the feature changes the body, so the second is a
    // real artifact change, not the same bytes reloaded. Each test loads its
    // own copies so the shared fixture is never locked while loaded.
    let first = copy_fixture(hyper_guest(true), &dir, "first");
    let second = copy_fixture(hyper_guest(false), &dir, "second");

    let reloader = Reloader::open(&first).expect("the first generation loads");
    assert_eq!(body(&reloader, "/health"), "hyper tower guest is alive");
    assert!(
        body(&reloader, "/").contains("next"),
        "the first generation serves its feature body"
    );

    let generation = reloader
        .reload_from(&second)
        .expect("the Tower/Hyper worker swaps");
    assert_eq!(generation.protocol(), 2);
    let served = body(&reloader, "/");
    assert!(
        served.contains("hyper tower guest") && !served.contains("next"),
        "the swapped generation serves the new body: {served}"
    );

    drop(reloader);
    let _ = std::fs::remove_dir_all(&dir);
}
