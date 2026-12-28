//! The reference application for iron's four published speed numbers.
//!
//! One small, real application is the workload for every release: a SQLite
//! database, a migration, idempotent seed rows, an ORM query and an ERB page.
//! `README.md` publishes the clean build, cold start, requests per second and
//! save-to-screen measurements taken on this app, with the machine and commit.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p reference
//! ```
//!
//! and open <http://127.0.0.1:3000>.

pub mod controllers;
pub mod migrations;
pub mod models;
pub mod routes;

use std::path::PathBuf;

use iron::prelude::*;

use crate::models::Note;

/// Used for log lines, the session cookie name and the startup banner.
pub const APP_NAME: &str = "reference";

/// Number of starter notes the seed loads into an empty database.
pub const SEED_ROWS: usize = 12;

/// The application root, so the app works from any working directory.
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The route data file, relative to the application root.
pub const ROUTES_DATA: &str = "routes.iron";

/// The path of the route data file, so a route edit loads without compiling.
pub fn routes_data_path() -> PathBuf {
    root().join(ROUTES_DATA)
}

/// Build the configuration from the environment with reference defaults.
///
/// `PORT`, `HOST`, `IRON_ENV` and `IRON_DATABASE` work as in any iron app. When
/// no database is set, the app uses `db/reference.sqlite3` under its own root.
/// Access logging is off: this workload measures the framework path, not stdout.
pub fn config() -> Config {
    let config = Config::from_env(APP_NAME)
        .with_views(root().join("views"))
        .with_public(root().join("public"));
    let mut config = if config.sqlite_path.is_none() && config.database_path.is_none() {
        config.with_sqlite_database(root().join("db/reference.sqlite3"))
    } else {
        config
    };
    config.log_requests = false;
    config
}

/// Build the application with the default configuration.
pub fn build() -> Result<Application> {
    build_with(config())
}

/// The passkey relying-party origin for this server.
///
/// The built-in pages link to the passkey routes and the WebAuthn ceremony
/// checks the exact browser origin. The default is the loopback origin for
/// `config.server_port`; `REFERENCE_ORIGIN` overrides it for another host.
fn passkey_origin(port: u16) -> String {
    std::env::var("REFERENCE_ORIGIN")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| format!("http://localhost:{port}"))
}

/// The relying-party id derived from an origin, or `REFERENCE_PASSKEY_RP_ID`.
fn passkey_rp_id(origin: &str) -> String {
    if let Some(value) = std::env::var("REFERENCE_PASSKEY_RP_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
    {
        return value;
    }
    let rest = origin
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(origin);
    let authority = rest.split('/').next().unwrap_or(rest);
    if let Some(stripped) = authority.strip_prefix('[') {
        return stripped
            .split(']')
            .next()
            .filter(|host| !host.is_empty())
            .unwrap_or("localhost")
            .to_string();
    }
    authority
        .split(':')
        .next()
        .filter(|host| !host.is_empty())
        .unwrap_or("localhost")
        .to_string()
}

/// Wire the routes, auth scopes and migrations into any configuration.
///
/// Two auth scopes are installed: the default `user` scope on `/auth` and an
/// `admin` scope on `/admin/auth`. Each has its own tables, cookie pair and
/// sign-in state; signing out of one leaves the other signed in. The `user`
/// scope enables the passkey ceremony on `/auth/passkeys`.
pub fn build_with(config: Config) -> Result<Application> {
    let origin = passkey_origin(config.server_port);
    let rp_id = passkey_rp_id(&origin);
    let mut app = Application::with_config(config)?;
    routes::draw(&mut app);
    app.add_migrations(migrations::all());
    let user = iron::auth::AuthConfig {
        app_name: APP_NAME.to_string(),
        base_url: origin.clone(),
        passkey: Some(iron::auth::PasskeySettings::new(
            rp_id,
            origin.clone(),
            APP_NAME,
        )),
        ..Default::default()
    };
    app.install_auth(user)?;
    let admin = iron::auth::AuthConfig {
        app_name: APP_NAME.to_string(),
        base_url: origin,
        after_sign_in_path: "/admin".to_string(),
        ..iron::auth::AuthConfig::for_scope("admin")?
    };
    app.install_auth_in("admin", admin, std::sync::Arc::new(iron::auth::NoopMailer))?;
    Ok(app)
}

/// Apply pending migrations and load the seed rows.
///
/// Returns the number of notes created by this call. A second call returns 0.
pub async fn prepare(app: &Application) -> Result<usize> {
    app.migrate().await?;
    seed(app.database()).await
}

/// The fixed starter notes, in display order.
pub const SEED_NOTES: [(&str, &str); SEED_ROWS] = [
    (
        "Write the release notes",
        "One app is the workload for every published number.",
    ),
    (
        "Review the request trace",
        "A development request records route, controller, query, render and response.",
    ),
    (
        "Measure the clean build",
        "Build the reference app in a fresh target directory and record the seconds.",
    ),
    (
        "Measure the cold start",
        "Start the release binary against a fresh database and wait for the first 200.",
    ),
    (
        "Measure requests per second",
        "Hold keep-alive connections to the home page and count completed responses.",
    ),
    (
        "Measure save-to-screen",
        "Save a Rust edit, run it through iron dev --refresh, and wait for Chromium to show it.",
    ),
    (
        "Check the reload budget",
        "Detect 40 ms, rebuild 200 ms, swap and warm 10 ms, paint 20 ms.",
    ),
    (
        "Read the conformance report",
        "Shared cases decide which features a host may claim.",
    ),
    (
        "Tune the SQLite index",
        "The home page reads every note in position order.",
    ),
    (
        "Confirm the error page",
        "A missing route returns 404 and the trace still has the request id.",
    ),
    (
        "Record the machine and commit",
        "A number without both is not a measurement.",
    ),
    (
        "Publish the four numbers",
        "Numbers live in README.md and bench/results/ with the raw trials.",
    ),
];

/// Load the fixed starter notes. Returns the number of rows created this run.
///
/// Each note is looked up by its stable title before it is saved, so running
/// the seed again leaves the existing rows alone and adds no duplicates.
pub async fn seed(db: &Database) -> Result<usize> {
    let mut created = 0;
    for (index, (title, body)) in SEED_NOTES.into_iter().enumerate() {
        let position = index as i64 + 1;
        let (mut note, new) = Note::query(db)
            .find_or_initialize_by("title", title, || Note {
                title: String::new(),
                body: body.to_string(),
                position,
                ..Default::default()
            })
            .await?;
        if new {
            note.save(db).await?;
            created += 1;
        }
    }
    Ok(created)
}
