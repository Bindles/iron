//! A complete Axum hot-reload host.
//!
//! Run it from this directory or the workspace root:
//!
//! ```text
//! cargo run -p hotreload-demo-host
//! ```
//!
//! The first build happens before the listener binds. After that, a change to
//! the guest's `src/` or `Cargo.toml` rebuilds the worker; a compile error is
//! printed and the previous generation keeps serving. The socket is never
//! rebound.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::routing::get;
use axum::Router;
use hotreload::{CargoBuilder, Reloader, Watcher};
use hotreload_axum::HotReload;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let (guest, package) = if std::env::args().any(|arg| arg == "--ruby") {
        ("../ruby-guest", "iron-ruby-live")
    } else {
        ("../guest", "hotreload-demo-guest")
    };
    let guest_manifest = root.join(guest).join("Cargo.toml");
    let guest_source = root.join(guest).join("src");
    let builder = Arc::new(CargoBuilder::new(&guest_manifest, package));

    // Take the baseline before the first build so an edit made while cargo is
    // compiling is visible to the watcher.
    let watcher = Watcher::new([guest_source, guest_manifest]);

    println!("Building the first generation…");
    let dylib = builder.build()?;
    let reloader = Arc::new(Reloader::open(dylib)?);
    println!("Loaded generation ABI {:#018x}", reloader.current().abi());

    let app = Router::new()
        .route(
            "/__hotreload",
            get(|| async { "hotreload host is running" }),
        )
        .merge(HotReload::new(Arc::clone(&reloader)).into_router());

    let builder_for_watch = Arc::clone(&builder);
    let reloader_for_watch = Arc::clone(&reloader);
    std::thread::spawn(move || {
        let mut watcher = watcher;
        loop {
            let changed = watcher.wait(Duration::from_millis(250));
            println!("Change detected ({} files); rebuilding…", changed.files());
            match builder_for_watch.build() {
                Ok(dylib) => match reloader_for_watch.reload_from(dylib) {
                    Ok(generation) => {
                        println!("Swapped generation; ABI {:#018x}", generation.abi())
                    }
                    Err(error) => eprintln!("Reload refused; keeping the old generation: {error}"),
                },
                Err(error) => {
                    eprintln!("Build failed; keeping the old generation:\n{error}");
                }
            }
        }
    });

    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".to_string());
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await?;
    println!("Listening on http://127.0.0.1:{port} — edit guest/src/lib.rs and reload");
    axum::serve(listener, app).await?;
    Ok(())
}
