//! A Laravel for Rust worker for the hotreload ABI.
//!
//! Laravel's HTTP layer is built on Axum. `Application::into_router` exposes
//! that router, so this fixture serves a real Laravel route and a real
//! MiniJinja view through `hotreload-axum`, with no framework-specific ABI.
//!
//! The app is built and booted when the host first asks for the worker. The
//! fixture uses `for_testing`, which reads its configuration from the fixture
//! directory and supplies an in-memory key, so it needs no `.env` file and no
//! database. `APP_DEBUG` is on so a template edit is read from disk on the
//! next render; the adapter test proves that without a rebuild.
//!
//! Build the `next` feature to get a second, distinct generation for a swap
//! test. A normal edit changes the source instead.

use laravel::prelude::*;
use laravel::view::View;

fn generation() -> &'static str {
    if cfg!(feature = "next") {
        "next"
    } else {
        "first"
    }
}

async fn home() -> View {
    view(
        "welcome",
        data! { generation => generation(), framework => "Laravel for Rust" },
    )
}

async fn health() -> &'static str {
    "laravel guest is alive"
}

fn routes(route: &mut Router) {
    route.get("/", home);
    route.get("/health", health);
}

/// Build, boot and expose the application's Axum router.
///
/// `export!` evaluates this once, on the first request, outside a Tokio
/// runtime. Boot is async, so it runs on a small current-thread runtime that
/// is dropped immediately after boot. This fixture starts no ticks or
/// background workers that would need that runtime to outlive the boot.
fn app() -> axum::Router {
    let application = laravel::Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("APP_DEBUG", "true")
        .with_routing(|routing, _| {
            routing.routes(routes);
        })
        .create();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("the Laravel fixture runtime");
    runtime
        .block_on(application.boot())
        .expect("the Laravel fixture boots");
    application.into_router()
}

hotreload_axum::export!(
    app(),
    manifest = hotreload_axum::hotreload::WorkerManifest {
        schema_version: hotreload_axum::hotreload::MANIFEST_SCHEMA_VERSION,
        routes: vec![
            hotreload_axum::hotreload::ManifestRoute::new("GET", "/"),
            hotreload_axum::hotreload::ManifestRoute::new("GET", "/health"),
        ],
        health: Some(hotreload_axum::hotreload::ManifestHealth::get("/health")),
        migrations: Vec::new(),
        capabilities: hotreload_axum::hotreload::ManifestCapabilities {
            stream: true,
            styles: true,
            ..Default::default()
        },
    }
);
