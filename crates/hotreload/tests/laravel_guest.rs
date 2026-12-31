//! H14: a Laravel for Rust worker builds, renders a view, refreshes it and
//! swaps through the real loader.
//!
//! The fixture is a real Laravel application: `Application::configure()`
//! builds it, `boot()` runs its providers, and `into_router()` gives the Axum
//! router that Laravel serves. The worker exports that router through
//! `hotreload-axum`, so this test crosses the same C ABI as every other
//! adapter.
//!
//! The test is ignored by default because the first build downloads Laravel's
//! dependency tree. Run it with:
//!
//! ```text
//! cargo test -p hotreload-cabi --features builder,loader --test laravel_guest -- --ignored
//! ```

#![cfg(all(feature = "builder", feature = "loader"))]

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hotreload::{CargoBuilder, Reloader, Request};

const PACKAGE: &str = "hotreload-laravel-guest";

fn manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hot-reload/laravel-guest/Cargo.toml")
}

fn template() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/hot-reload/laravel-guest/resources/views/welcome.html")
}

fn temp_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("hotreload-laravel-{}-{stamp}", std::process::id()))
}

fn body(reloader: &Reloader, path: &str) -> String {
    let response = reloader
        .handle(Request::new("GET", path))
        .expect("the Laravel worker answers");
    assert_eq!(response.status, 200, "GET {path}");
    String::from_utf8(response.body).expect("the fixture returns UTF-8")
}

/// Put the template back even when an assertion panics.
struct RestoreTemplate {
    path: PathBuf,
    original: String,
}

impl Drop for RestoreTemplate {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.path, &self.original);
    }
}

#[test]
#[ignore = "builds the real Laravel for Rust fixture; run with --ignored"]
fn a_laravel_rust_worker_builds_renders_refreshes_and_swaps() {
    let dir = temp_dir();
    std::fs::create_dir_all(&dir).expect("the fixture directory");

    // Keep the framework's build tree under the ignored workspace target, not
    // in a multi-gigabyte directory beside the fixture.
    let build_target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/laravel-guest");
    std::fs::create_dir_all(&build_target).expect("the fixture target directory");
    std::env::set_var("CARGO_TARGET_DIR", &build_target);

    // A distinct first generation. The feature changes the rendered value, so
    // the second build is a real artifact change, not the same bytes reloaded.
    let first_build = CargoBuilder::new(manifest(), PACKAGE)
        .features(["next"])
        .build()
        .expect("the Laravel for Rust worker builds");
    let first = dir.join(format!("first{}", std::env::consts::DLL_SUFFIX));
    std::fs::copy(&first_build, &first).expect("the first generation is copied");

    let second = CargoBuilder::new(manifest(), PACKAGE)
        .build()
        .expect("the second Laravel for Rust worker builds");

    let template_path = template();
    let original = std::fs::read_to_string(&template_path).expect("the fixture template");
    assert!(
        original.contains("template-v1"),
        "the fixture template starts at template-v1"
    );
    let _restore = RestoreTemplate {
        path: template_path.clone(),
        original,
    };

    let reloader = Reloader::open(&first).expect("the first generation loads");
    assert_eq!(body(&reloader, "/health"), "laravel guest is alive");

    let page = body(&reloader, "/");
    assert!(
        page.contains("Laravel for Rust"),
        "the Laravel route renders its framework value: {page}"
    );
    assert!(
        page.contains("<p id=\"generation\">next</p>"),
        "the first generation serves its feature body: {page}"
    );
    assert!(
        page.contains("template-v1"),
        "the Laravel view rendered its template: {page}"
    );

    // A template edit is read from disk in debug mode. The loaded generation
    // must show it on the next request without a rebuild or a swap.
    let edited = std::fs::read_to_string(&template_path)
        .expect("the fixture template")
        .replace("template-v1", "template-v2");
    std::fs::write(&template_path, edited).expect("the template edit is written");
    let refreshed = body(&reloader, "/");
    assert!(
        refreshed.contains("template-v2"),
        "a template edit reaches the next render without a rebuild: {refreshed}"
    );

    let generation = reloader
        .reload_from(&second)
        .expect("the Laravel for Rust worker swaps");
    assert_eq!(generation.protocol(), hotreload::protocol::PROTOCOL_VERSION);
    let swapped = body(&reloader, "/");
    assert!(
        swapped.contains("<p id=\"generation\">first</p>"),
        "the swapped generation serves the new body: {swapped}"
    );
    assert!(
        swapped.contains("template-v2"),
        "the swapped generation still renders the template: {swapped}"
    );

    drop(reloader);
    let _ = std::fs::remove_dir_all(&dir);
}
