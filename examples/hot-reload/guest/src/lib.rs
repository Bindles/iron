//! The reloadable half of the demo.
//!
//! Edit a string in this file, save, and the host rebuilds this cdylib and
//! swaps the router without rebinding the listener. The guest owns its state;
//! a new generation gets fresh state.

use axum::response::Html;
use axum::routing::get;
use axum::Router;

const DEFAULT_PAGE: &str = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>hotreload CLI gate</title></head>
<body>
  <h1 id="cli-gate-title">CLI gate</h1>
  <button id="cli-gate-count" type="button">Clicked 0 times</button>
  <p id="cli-gate-copy">copy before</p>
  <script>
    (() => {
      let clicks = 0;
      const button = document.getElementById("cli-gate-count");
      button.addEventListener("click", () => {
        clicks += 1;
        button.textContent = "Clicked " + clicks + " times";
      });
    })();
  </script>
</body>
</html>
"#;

/// Serve the template named by `HOTRELOAD_CLI_VIEW`, read on every request so
/// a `--markup` edit is visible without rebuilding the worker. The default
/// page keeps the demo useful when the variable is unset.
async fn page() -> Html<String> {
    let template = std::env::var("HOTRELOAD_CLI_VIEW")
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_else(|| DEFAULT_PAGE.to_string());
    Html(template)
}

fn app() -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { "hotreload demo: edit guest/src/lib.rs" }),
        )
        .route("/health", get(|| async { "guest is alive" }))
        .route("/page", get(page))
}

hotreload_axum::export!(
    app(),
    manifest = hotreload_axum::hotreload::WorkerManifest {
        schema_version: hotreload_axum::hotreload::MANIFEST_SCHEMA_VERSION,
        routes: vec![
            hotreload_axum::hotreload::ManifestRoute::new("GET", "/"),
            hotreload_axum::hotreload::ManifestRoute::new("GET", "/health"),
            hotreload_axum::hotreload::ManifestRoute::new("GET", "/page"),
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
