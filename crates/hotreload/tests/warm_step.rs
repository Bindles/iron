//! Warm-step integration test: a detached warm read must not block a reload.

#![cfg(all(feature = "builder", feature = "loader"))]

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

mod common;

use common::{copy_fixture, hyper_guest};
use hotreload::{Reloaded, Reloader, Request};

fn temp_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "hotreload-warm-step-{}-{stamp}",
        std::process::id()
    ))
}

fn body(reloader: &Reloader) -> String {
    let response = reloader
        .handle(Request::new("GET", "/"))
        .expect("the Hyper worker answers");
    assert_eq!(response.status, 200);
    String::from_utf8(response.body).expect("the fixture returns UTF-8")
}

#[test]
fn warm_does_not_block_reload_and_serves_new_bytes() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("the fixture directory");
    let first = copy_fixture(hyper_guest(true), &dir, "first");
    let second = dir.join(format!("second{}", std::env::consts::DLL_SUFFIX));
    // Copy without the helper's pre-read so the new DLL is cold, like a fresh build.
    std::fs::copy(hyper_guest(false), &second).expect("copy the second fixture");
    let reloader = Reloader::open(&first).expect("the first generation loads");
    assert!(body(&reloader).contains("next"));

    hotreload::watch::warm_artifact(&second);
    let outcome = reloader
        .reload_from_outcome(&second)
        .expect("reload succeeds while the warm read runs");
    assert!(matches!(outcome, Reloaded::Swapped(_)));
    let served = body(&reloader);
    assert!(
        served.contains("hyper tower guest") && !served.contains("next"),
        "the swapped generation serves the new bytes: {served}"
    );
    drop(reloader);
    let _ = std::fs::remove_dir_all(&dir);
}
