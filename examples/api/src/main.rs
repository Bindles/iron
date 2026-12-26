//! Run the API proof app on `127.0.0.1` (port from `PORT`, default 3000).
//!
//! Set `API_BOOTSTRAP_EMAIL` and `API_BOOTSTRAP_PASSWORD` to create one
//! account and print a scoped bearer token once. The database is in memory, so
//! every restart starts empty.

use api::{bootstrap_token, build_app, config, prepare, APP_NAME};

#[tokio::main]
async fn main() -> iron::Result<()> {
    let config = config();
    let address = config.bind_address();
    let app = build_app()?;
    prepare(&app).await?;

    if let (Ok(email), Ok(password)) = (
        std::env::var("API_BOOTSTRAP_EMAIL"),
        std::env::var("API_BOOTSTRAP_PASSWORD"),
    ) {
        let token = bootstrap_token(&app, &email, &password).await?;
        println!("API_BOOTSTRAP_TOKEN={token}");
        println!("  (shown once; this is a local proof app using an in-memory database)");
    }

    println!("iron {APP_NAME} proof app listening on http://{address}");
    println!("  GET  /health                 unauthenticated liveness");
    println!("  GET  /me                     bearer token, scope documents:read");
    println!("  GET  /documents              bearer documents:read");
    println!("  POST /documents              bearer documents:write, 2/minute/token");
    println!("  GET  /documents/:id          bearer documents:read");
    println!("  PUT|PATCH /documents/:id     bearer documents:write");
    println!("  DELETE /documents/:id        bearer documents:write");
    println!("  GET  /search?q=...           bearer documents:read");
    println!("  GET  /inbox                  bearer documents:read");
    println!("  POST /inbox/:id/read         bearer documents:write");
    println!("  GET  /_iron/trace            development-only request trace");

    app.run_default().await
}
