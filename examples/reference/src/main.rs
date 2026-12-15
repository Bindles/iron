//! The reference application binary.
//!
//! It applies migrations and the idempotent seed before it binds the listener,
//! so the first successful request means the database is ready.

#[tokio::main]
async fn main() -> iron::Result<()> {
    std::fs::create_dir_all(reference::root().join("db")).ok();
    let app = reference::build()?;
    reference::prepare(&app).await?;
    app.run_default().await
}
