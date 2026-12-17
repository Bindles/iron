//! Proof application for tokens, throttle, search, notifications and trace.
//!
//! One iron application demonstrates five batteries on a single request path:
//!
//! * **Tokens** — `iron::auth` (backed by `iron-auth-core`) issues scoped,
//!   hashed bearer tokens and authenticates every API request.
//! * **Throttle** — `iron-throttle` limits document creation per token and
//!   route with a fixed window and returns `429` plus `Retry-After`.
//! * **Search** — `iron-search` indexes each document and serves filtered,
//!   highlighted queries scoped to the authenticated account.
//! * **Notifications** — `iron-notifications` fans a document-created event out
//!   to an in-app `MemoryStore`, `iron-mail` and a real `iron-cable` server.
//! * **Trace** — iron's development request middleware records one
//!   `iron-trace::Trace` per request; the tests read it through
//!   [`Application::last_trace`].
//!
//! The crate is both a library (used by the integration tests) and a runnable
//! server. See `README.md` for the proof matrix and routes.
//!
//! # Running
//!
//! ```text
//! cargo run -p api
//! ```
//!
//! Set `API_BOOTSTRAP_EMAIL` and `API_BOOTSTRAP_PASSWORD` (at least 15
//! characters) to create one account and print a scoped token once at startup:
//!
//! ```text
//! API_BOOTSTRAP_EMAIL=demo@example.com API_BOOTSTRAP_PASSWORD='correct horse battery staple' cargo run -p api
//! ```

pub mod controllers;
pub mod migrations;
pub mod models;
pub mod routes;
pub mod services;

use std::path::PathBuf;
use std::time::Duration;

use iron::auth::AuthConfig;
use iron::prelude::*;

/// Application name used for the session cookie, logs and trace records.
pub const APP_NAME: &str = "api";

/// Scope required for document reads, search, the account route and the inbox.
pub const SCOPE_READ: &str = "documents:read";

/// Scope required for document creation, updates, deletion and inbox read
/// receipts.
pub const SCOPE_WRITE: &str = "documents:write";

/// The application root, so defaults work from any working directory.
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Configuration for `cargo run -p api`.
///
/// The API uses bearer tokens rather than browser session cookies, so CSRF
/// protection is off. An explicit `IRON_ENV` still decides whether traces and
/// the development trace endpoint are on.
pub fn config() -> Config {
    Config::from_env(APP_NAME).without_csrf()
}

/// Build the proof application with the environment configuration.
pub fn build_app() -> Result<Application> {
    build_app_with_config(config())
}

/// Build the proof application with an explicit configuration.
///
/// The app installs `iron::auth` (for the `users` and `auth_api_tokens`
/// tables and the `/auth` routes), adds the `api_documents` migration and
/// draws the API routes. Call [`prepare`] before serving or calling it.
pub fn build_app_with_config(config: Config) -> Result<Application> {
    let mut app = Application::with_config(config)?;
    app.add_migrations(migrations::all());
    app.install_auth(AuthConfig::default())?;
    routes::draw(&mut app);
    services::register_runtime(&app);
    Ok(app)
}

/// Apply the app's and auth's migrations.
pub async fn prepare(app: &Application) -> Result<()> {
    app.migrate().await?;
    Ok(())
}

/// Register a demo account and issue one scoped token. The raw value is
/// returned once and is never stored by the application.
pub async fn bootstrap_token(app: &Application, email: &str, password: &str) -> Result<String> {
    let auth = app
        .auth()
        .ok_or_else(|| Error::internal("authentication is not installed"))?;
    let user = auth
        .register(email, password, password)
        .await
        .map_err(services::auth_error)?;
    let scopes = [SCOPE_READ.to_string(), SCOPE_WRITE.to_string()];
    let issued = auth
        .issue_api_token_with_scopes(user.id, "bootstrap", Duration::from_secs(3_600), &scopes)
        .await
        .map_err(services::auth_error)?;
    Ok(issued.raw)
}
