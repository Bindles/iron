//! A blog built with ironrails.
//!
//! This is the framework's demonstration application and its integration
//! suite: posts with validation, nested comments, flash messages, CSRF,
//! filters, migrations and layouts, all through the same pipeline a real app
//! uses.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p blog
//! ```
//!
//! and open <http://127.0.0.1:3000>.

pub mod controllers;
pub mod migrations;
pub mod models;
pub mod routes;

use std::path::PathBuf;

use ironrails::prelude::*;

/// The application root, so the demo works from any working directory.
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Build the application with a JSON-file database, as `cargo run -p blog` does.
///
/// `IRONRAILS_DATABASE` overrides it, which is how the same app runs on
/// SQLite without a code change:
///
/// ```text
/// IRONRAILS_DATABASE=sqlite:db/development.sqlite3 cargo run -p blog migrate
/// IRONRAILS_DATABASE=sqlite:db/development.sqlite3 cargo run -p blog
/// ```
pub fn build() -> Result<Application> {
    let config = Config::from_env("blog")
        .with_views(root().join("views"))
        .with_public(root().join("public"));
    // The checked-in JSON file is the default, not an override: an explicit
    // database in the environment wins.
    let config = if config.sqlite_path.is_none() && config.database_path.is_none() {
        config.with_database(root().join("db/development.json"))
    } else {
        config
    };
    build_with(config)
}

/// Build the demo on SQLite, for the integration test that proves the same
/// application runs on real SQL.
pub fn build_sqlite_in_memory() -> Result<Application> {
    let config = Config::new("blog")
        .with_environment(Environment::Test)
        .with_views(root().join("views"))
        .with_public(root().join("public"))
        .with_sqlite_database(":memory:");
    build_with(config)
}

/// Build the application with an in-memory database, for tests.
pub fn build_in_memory(environment: Environment) -> Result<Application> {
    let config = Config::new("blog")
        .with_environment(environment)
        .with_views(root().join("views"))
        .with_public(root().join("public"));
    build_with(config)
}

/// Wire routes and migrations into any configuration.
pub fn build_with(config: Config) -> Result<Application> {
    let mut app = Application::with_config(config)?;
    app.add_migrations(migrations::all());
    routes::draw(&mut app);
    Ok(app)
}

/// Apply migrations and insert sample content once. Idempotent.
pub async fn prepare(app: &Application) -> Result<()> {
    app.migrate().await?;
    seed(app).await
}

/// Two published posts and one comment, so a fresh checkout shows something.
pub async fn seed(app: &Application) -> Result<()> {
    let db = app.database();
    if models::Post::count(db).await? > 0 {
        return Ok(());
    }

    let mut rust = models::Post {
        id: None,
        title: "Rewriting Rails in Rust".to_string(),
        body: "Conventions are the interesting part of Rails, not the Ruby. \
               ironrails keeps the routing DSL, the controller pipeline, the \
               ActiveRecord-shaped query builder and the ERB templates, and \
               puts them on tokio and axum."
            .to_string(),
        published: true,
        ..Default::default()
    };
    rust.save(db).await?;

    let mut axum = models::Post {
        id: None,
        title: "Why axum is the right floor".to_string(),
        body: "Rails sits on Rack, which sits on a web server. ironrails sits on \
               axum: real HTTP/1.1, real routing with static-beats-dynamic \
               priority, and a hyper runtime underneath. The framework owns \
               conventions; axum owns the wire."
            .to_string(),
        published: true,
        ..Default::default()
    };
    axum.save(db).await?;

    let mut comment = models::Comment {
        id: None,
        post_id: rust.id.unwrap_or(1),
        author: "Grace".to_string(),
        body: "The generator output is the part I did not expect to work.".to_string(),
        ..Default::default()
    };
    comment.save(db).await?;

    Ok(())
}
