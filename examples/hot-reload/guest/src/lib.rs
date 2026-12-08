//! The reloadable half of the demo.
//!
//! Edit a string in this file, save, and the host rebuilds this cdylib and
//! swaps the router without rebinding the listener. The guest owns its state;
//! a new generation gets fresh state.

use axum::routing::get;
use axum::Router;

fn app() -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { "hotreload demo: edit guest/src/lib.rs" }),
        )
        .route("/health", get(|| async { "guest is alive" }))
}

hotreload_axum::export!(app());
