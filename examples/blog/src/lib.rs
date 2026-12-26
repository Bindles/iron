//! A blog built with iron.
//!
//! This is the framework's demonstration application and its integration
//! suite: posts with validation, nested comments, flash messages, CSRF,
//! filters, migrations and layouts, plus real authentication and a guarded
//! admin, all through the same pipeline a real app uses.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p blog
//! ```
//!
//! and open <http://127.0.0.1:3000>.

pub mod admin;
pub mod controllers;
pub mod migrations;
pub mod models;
pub mod routes;

use std::path::PathBuf;
use std::sync::Arc;

use iron::prelude::*;

/// The application root, so the demo works from any working directory.
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Build the application with a JSON-file database, as `cargo run -p blog` does.
///
/// `IRON_DATABASE` overrides it, which is how the same app runs on
/// SQLite without a code change:
///
/// ```text
/// IRON_DATABASE=sqlite:examples/blog/db/development.sqlite3 cargo run -p blog migrate
/// IRON_DATABASE=sqlite:examples/blog/db/development.sqlite3 cargo run -p blog
/// ```
pub fn build() -> Result<Application> {
    let config = Config::from_env("blog")
        .with_views(root().join("views"))
        .with_public(root().join("public"))
        .with_storage_path(root().join("storage"));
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
        .with_storage_path(temporary_storage_root("sqlite"))
        .with_sqlite_database(":memory:");
    build_with(config)
}

/// Build the application with an in-memory database, for tests.
pub fn build_in_memory(environment: Environment) -> Result<Application> {
    build_with(memory_config(environment))
}

/// Build the in-memory demo with an explicit auth policy and mailer, for tests.
pub fn build_in_memory_with_mailer(
    environment: Environment,
    auth: AuthConfig,
    mailer: Arc<dyn iron::auth::Mailer>,
) -> Result<Application> {
    build_with_mailer(memory_config(environment), auth, mailer)
}

fn memory_config(environment: Environment) -> Config {
    Config::new("blog")
        .with_environment(environment)
        .with_views(root().join("views"))
        .with_public(root().join("public"))
        .with_storage_path(temporary_storage_root("memory"))
}

/// A fresh directory for uploaded files, so a test never writes into the
/// checkout and two runs cannot see each other's blobs.
///
/// The path is unused until a request uploads something; `DiskService` creates
/// it on first use.
fn temporary_storage_root(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!("iron-blog-{label}-{}-{nanos}", std::process::id()))
}

/// Wire routes and migrations into any configuration.
pub fn build_with(config: Config) -> Result<Application> {
    let mut app = Application::with_config(config)?;
    // The admin's guard reads this service's session user. The blog is the
    // demonstration application, so it installs the framework's auth; the
    // `iron-admin` crate itself does not depend on auth.
    app.install_auth(auth_config())?;
    wire(&mut app);
    Ok(app)
}

/// Wire routes and migrations with an explicit auth policy and mailer.
///
/// Start from [`auth_config`] so the app name and paths match the demo, then
/// change fields such as `locale`. A deployment passes `iron_mail::AuthMailer`
/// over SMTP; the integration suite passes the same bridge over
/// `iron_mail::TestTransport`.
pub fn build_with_mailer(
    config: Config,
    auth: AuthConfig,
    mailer: Arc<dyn iron::auth::Mailer>,
) -> Result<Application> {
    let mut app = Application::with_config(config)?;
    app.install_auth_with_mailer(auth, mailer)?;
    wire(&mut app);
    Ok(app)
}

/// The blog's default auth policy: the `blog` app name and framework defaults.
pub fn auth_config() -> AuthConfig {
    AuthConfig {
        app_name: "blog".to_string(),
        ..Default::default()
    }
}

fn wire(app: &mut Application) {
    app.add_migrations(migrations::all());
    routes::draw(app);
}

/// Apply migrations, seed the admin account and insert sample content once.
/// Idempotent.
pub async fn prepare(app: &Application) -> Result<()> {
    app.migrate().await?;
    let admin_id = seed_admin(app).await?;
    normalize_posts(app).await?;
    seed(app, admin_id).await
}

/// The password the demo gives the seeded admin account.
///
/// This is a demo credential. Production applications create the first
/// administrator themselves; the guard still decides who may enter.
pub fn admin_password() -> String {
    std::env::var("IRON_ADMIN_PASSWORD").unwrap_or_else(|_| "admin-password-15".to_string())
}

/// Create the demo administrator before the server starts.
///
/// Seeding closes the obvious takeover: on an empty database, the first
/// visitor could otherwise register the email the guard trusts. An existing
/// account is expected on the second boot.
async fn seed_admin(app: &Application) -> Result<Option<i64>> {
    let Some(auth) = app.auth() else {
        return Ok(None);
    };
    let email = admin::admin_email();
    let password = admin_password();
    match auth.register(&email, &password, &password).await {
        Ok(user) => Ok(Some(user.id)),
        Err(error) if error.field_error("email") == Some("has already been taken") => Ok(None),
        Err(error) => Err(Error::internal(format!(
            "could not seed the admin account: {error}"
        ))),
    }
}

/// Fill the columns older rows predate, so a migrated checkout stays usable.
///
/// The date is taken from the row's creation day for a published post with
/// none. A post that was a draft keeps no date and stays private.
async fn normalize_posts(app: &Application) -> Result<()> {
    let db = app.database();
    let email = admin::admin_email();
    for mut post in models::Post::query(db).all().await? {
        let mut changed = false;
        if post.author.is_none() {
            post.author = Some(email.clone());
            changed = true;
        }
        if post.preview_token.is_none() {
            post.preview_token = Some(models::Post::new_preview_token());
            changed = true;
        }
        if post.category.is_none() {
            post.category = Some("General".to_string());
            changed = true;
        }
        // A bad date from before the server-side check is cleared. A
        // published post then gets its creation day, or today.
        if post
            .published_on
            .as_deref()
            .is_some_and(|date| !models::valid_date(date))
        {
            post.published_on = None;
            changed = true;
        }
        if post.published && post.published_on.is_none() {
            post.published_on = Some(
                post.created_at
                    .get(..10)
                    .filter(|date| models::valid_date(date))
                    .map(str::to_string)
                    .unwrap_or_else(models::today),
            );
            changed = true;
        }
        if changed {
            post.save(db).await?;
        }
    }
    Ok(())
}

/// Two published posts and one comment, so a fresh checkout shows something.
pub async fn seed(app: &Application, admin_id: Option<i64>) -> Result<()> {
    let db = app.database();
    if models::Post::count(db).await? > 0 {
        return Ok(());
    }

    let mut rust = models::Post {
        id: None,
        title: "Rewriting Rails in Rust".to_string(),
        body: "Conventions are the interesting part of Rails, not the Ruby. \
               iron keeps the routing DSL, the controller pipeline, the \
               ActiveRecord-shaped query builder and the ERB templates, and \
               puts them on tokio and axum."
            .to_string(),
        published: true,
        published_on: Some("2026-11-20".to_string()),
        author: Some(admin::admin_email()),
        user_id: admin_id,
        preview_token: Some(models::Post::new_preview_token()),
        category: Some("Rust".to_string()),
        ..Default::default()
    };
    rust.save(db).await?;

    let mut axum = models::Post {
        id: None,
        title: "Why axum is the right floor".to_string(),
        body: "Rails sits on Rack, which sits on a web server. iron sits on \
               axum: real HTTP/1.1, real routing with static-beats-dynamic \
               priority, and a hyper runtime underneath. The framework owns \
               conventions; axum owns the wire."
            .to_string(),
        published: true,
        published_on: Some("2026-11-28".to_string()),
        author: Some(admin::admin_email()),
        user_id: admin_id,
        preview_token: Some(models::Post::new_preview_token()),
        category: Some("Web".to_string()),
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
