#![deny(missing_docs)]

//! # iron
//!
//! A Rails-shaped web framework for Rust, built on [`tokio`] and [`axum`].
//!
//! Rails is not one library; it is a set of conventions that fit together.
//! iron keeps the ones that carry the most weight:
//!
//! | Rails | iron |
//! |---|---|
//! | `config/routes.rb` + `resources` | [`router::Router::resources`] |
//! | `ActionController::Base` | [`Controller`] |
//! | `before_action` filters | [`controller::Filter`] |
//! | `ActiveRecord::Base` | [`orm::Model`] + [`orm::Database`] |
//! | migrations (`db/migrate`) | [`orm::Migration`] |
//! | ERB views, layouts, partials | [`view::ViewEngine`] |
//! | `flash`, `session`, CSRF | [`session`], [`flash`] |
//! | Devise authentication | [`auth`] |
//! | `respond_to`, `render`, `redirect_to` | [`controller::Context`] |
//! | `rails generate` | `iron-cli` |
//!
//! ```no_run
//! use iron::prelude::*;
//!
//! # async fn demo() -> iron::Result<()> {
//! let mut app = Application::new("blog");
//! app.resources::<PostsController>("posts");
//! app.run("127.0.0.1:3000").await
//! # }
//! # struct PostsController { ctx: Context }
//! # #[iron::controller]
//! # impl PostsController {
//! # }
//! ```
//!
//! ## How the layers stack
//!
//! `axum` owns the socket, HTTP/1.1 framing, request bodies and the route
//! table. iron compiles its Rails-style `resources` DSL into axum routes
//! (including axum's static-beats-dynamic matching), then wraps each one in a
//! controller pipeline: params → filters → action → view or redirect. That is
//! the same division of labour Rails has with Rack, and it means iron
//! inherits hyper/axum's HTTP correctness instead of reimplementing it.

// `Model` uses `async fn` in a trait for its ActiveRecord-style class methods.
// They are only ever called through a concrete type (`Post::find(...)`), never
// through `dyn Model`, so the missing auto-trait bound is not a limitation here.
#![allow(async_fn_in_trait)]

// The `Model` derive emits paths rooted at `::iron`, including when it is
// used inside this crate (the auth models). This alias makes those paths
// resolve to the crate itself.
extern crate self as iron;

/// The iron ABI a dynamically loaded worker was compiled against.
///
/// A hot-reloading host compares the value exported by a worker entry point
/// with its own before calling into it. A mismatch means the two copies of
/// iron have different layouts or behaviour, and loading the worker would be
/// undefined behaviour; the host must refuse it and restart instead.
///
/// This covers the crate version, every enabled Cargo feature and the compiler
/// that built the crate. Enabling a feature changes which code is compiled into
/// each copy of iron; switching toolchains can change Rust's ABI even when the
/// source and version are identical. Source, manifest, dependency-lock and host
/// changes are covered by the host's framework fingerprint, which must force a
/// host restart before any worker compiled against a different iron is loaded.
/// A `--features` selection that changes none of those manifests is still
/// caught here, and a worker built by another compiler is refused at load.
///
/// ```
/// fn loads(worker: u64, host: u64) -> bool {
///     worker == host
/// }
/// assert!(loads(iron::ABI_FINGERPRINT, iron::ABI_FINGERPRINT));
/// assert!(!loads(iron::ABI_FINGERPRINT ^ 1, iron::ABI_FINGERPRINT));
/// ```
pub const ABI_FINGERPRINT: u64 = {
    abi_fingerprint::hash(
        env!("CARGO_PKG_VERSION"),
        env!("IRON_RUSTC_PROVENANCE"),
        env!("IRON_FEATURE_SET"),
    )
};

mod app_services;
/// The application container: configuration, database, views and routes.
///
/// ```
/// # use iron::Application;
/// let app = Application::new("blog");
/// assert_eq!(app.name(), "blog");
/// ```
pub mod application;
/// Devise-shaped authentication: registration, sessions, password recovery,
/// confirmation, lockout, remember-me, tracking, timeouts and magic links.
///
/// This is iron's batteries-included auth layer. [`auth::Auth`] serves an axum
/// router, and [`application::Application::install_auth`] mounts that same router
/// beside iron's controllers, so there is one auth implementation rather than a
/// framework adapter per server. The router needs iron's database and session
/// store; it is not a standalone auth crate.
///
/// ```
/// # use iron::auth::{Auth, AuthConfig};
/// # use iron::orm::Database;
/// # use iron::session::SessionStore;
/// # use std::sync::Arc;
/// let auth = Auth::new(
///     Database::memory(),
///     Arc::new(SessionStore::new("_app_session", 3600)),
///     AuthConfig::default(),
/// ).unwrap();
/// assert_eq!(auth.config().path_prefix, "/auth");
/// ```
#[cfg(feature = "auth")]
pub mod auth;
/// Configuration: environment, paths, cookies and request limits.
///
/// ```
/// # use iron::Config;
/// let config = Config::new("blog");
/// assert_eq!(config.app_name, "blog");
/// ```
pub mod config;
/// Controllers, actions, filters and response formats.
///
/// ```
/// assert_eq!(iron::controller::Format::Html.as_str(), "HTML");
/// ```
pub mod controller;
/// Opt-in cross-origin resource sharing for browser APIs.
///
/// ```
/// # use iron::cors::Cors;
/// let cors = Cors::new().allow_origin("https://app.example.com");
/// assert!(cors.validate().is_ok());
/// ```
pub mod cors;
/// Development-only helpers, including the request-trace endpoint.
mod dev;
/// The error type every layer returns.
///
/// ```
/// # use iron::{Error, Status};
/// let error = Error::not_found("missing post");
/// assert_eq!(error.status(), Status::NOT_FOUND);
/// ```
pub mod error;
/// The flash: one request's message, carried to the next.
///
/// ```
/// # use iron::flash::Flash;
/// let mut flash = Flash::new();
/// flash.notice("Saved");
/// assert_eq!(flash.get("notice"), Some("Saved"));
/// ```
pub mod flash;
/// Audit events, diffs and stores, re-exported from `iron-audit`.
pub use iron_audit as audit;
/// Liveness and readiness checks, re-exported from `iron-health`.
pub use iron_health as health;
/// Host access to the flags store.
pub mod host_flags;
/// Host access to rate limits and idempotency.
pub mod host_guard;
/// Host access to the media store.
pub mod host_media;
/// Host helpers for exact money values.
pub mod host_money;
/// Host access to the search index.
pub mod host_search;
/// The stores shared by the host adapters.
pub mod host_services;
/// Host access to the slug history.
pub mod host_slug;
/// Host helpers for soft-deleted records.
pub mod host_soft_delete;
/// Host persistence for state machines.
pub mod host_state;
/// Host access to the tenant resolver.
pub mod host_tenancy;
/// Host access to the webhook delivery log.
pub mod host_webhooks;
/// Feature flags, re-exported from `iron-flags`.
pub use iron_flags as flags;
/// Rate limits and idempotency, re-exported from `iron-guard`.
pub use iron_guard as guard;
/// Media metadata and stores, re-exported from `iron-media`.
pub use iron_media as media;
/// Exact money values, re-exported from `iron-money`.
pub use iron_money as money;
/// Search documents and adapters, re-exported from `iron-search`.
pub use iron_search as search;
/// Slugs and redirect history, re-exported from `iron-slug`.
pub use iron_slug as slug;
/// Soft-delete scopes, re-exported from `iron-soft-delete`.
pub use iron_soft_delete as soft_delete;
/// State machines, re-exported from `iron-state`.
pub use iron_state as state;
/// Tenants and resolvers, re-exported from `iron-tenancy`.
pub use iron_tenancy as tenancy;
/// Webhook events and delivery logs, re-exported from `iron-webhooks`.
pub use iron_webhooks as webhooks;
/// The HTTP vocabulary: methods, statuses, headers, requests and responses.
///
/// ```
/// # use iron::http::{Method, Request};
/// let request = Request::get("/posts");
/// assert_eq!(request.method, Method::Get);
/// ```
pub mod http;
/// Rails-style inflection: plurals, underscores, camel case and table names.
///
/// ```
/// assert_eq!(iron::inflect::pluralize("post"), "posts");
/// ```
pub mod inflect;
/// Request logging in Rails' development format.
///
/// ```
/// # use iron::{Config, logging::Logger};
/// let logger = Logger::new(&Config::new("blog"));
/// let _ = logger;
/// ```
pub mod logging;
/// Dependency-free HTTP metrics seam: request count, duration, status and route.
///
/// ```
/// # use iron::metrics::{HttpMetrics, RequestMetric};
/// # use iron::http::Method;
/// # use std::time::Duration;
/// let metrics = HttpMetrics::disabled();
/// metrics.record(RequestMetric {
///     method: Method::Get,
///     route: "/posts".to_string(),
///     status: 200,
///     duration: Duration::from_millis(1),
/// });
/// ```
pub mod metrics;
/// Request tracing, the trace ring buffer and shared request middleware.
///
/// ```
/// # use iron::middleware::trace::TraceBuffer;
/// let buffer = TraceBuffer::new(50);
/// assert!(buffer.is_empty());
/// ```
pub mod middleware;
/// `multipart/form-data` parsing, including file parts.
///
/// ```
/// # use iron::multipart::MultipartForm;
/// let body = b"--x\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nHello\r\n--x--\r\n";
/// let form = MultipartForm::parse("multipart/form-data; boundary=x", body).unwrap();
/// assert_eq!(form.parts()[0].text(), "Hello");
/// ```
pub mod multipart;
/// Models, queries, associations, migrations and the database adapters.
///
/// ```
/// # #[tokio::main]
/// # async fn main() -> iron::Result<()> {
/// let db = iron::orm::Database::memory();
/// assert!(db.tables().await?.is_empty());
/// # Ok(())
/// # }
/// ```
pub mod orm;
/// Request parameters from a query string or a form body.
///
/// ```
/// # use iron::Params;
/// let mut params = Params::new();
/// params.set("title", "Hello");
/// assert_eq!(params.str("title"), Some("Hello"));
/// ```
pub mod params;
/// The names an application normally imports.
///
/// ```
/// use iron::prelude::*;
/// let _app = Application::new("blog");
/// ```
pub mod prelude;
/// RFC 9457 problem details for API errors.
///
/// ```
/// # use iron::http::Status;
/// # use iron::problem::Problem;
/// let problem = Problem::new(Status::NOT_FOUND, "Post not found");
/// assert_eq!(problem.to_json()["status"], 404);
/// ```
pub mod problem;
mod route_data;
/// The Rails-style routing DSL and its compiled route table.
///
/// ```
/// # use iron::router::Router;
/// let mut router = Router::new();
/// router.redirect("/", "/posts");
/// assert_eq!(router.routes().len(), 1);
/// ```
pub mod router;
/// The HTTP edge: request/response translation, static files and error pages.
///
/// ```
/// assert_eq!(iron::server::MAX_BODY_BYTES, 8 * 1024 * 1024);
/// ```
pub mod server;
/// Signed session cookies and the store behind them.
///
/// ```
/// # use iron::session::SessionStore;
/// let store = SessionStore::new("_iron_blog_session", 86_400);
/// let _ = store;
/// ```
pub mod session;
/// Server-sent events for one-way live updates.
///
/// ```
/// use std::time::Duration;
/// use iron::sse::SseEvent;
///
/// let event = SseEvent::data("hello").id("1").retry(Duration::from_secs(3));
/// assert!(event.to_bytes().starts_with(b"id: 1\n"));
/// ```
pub mod sse;
/// UTC time, RFC 3339 formatting and HTTP dates.
///
/// ```
/// let now = iron::time::now();
/// assert!(now.to_unix() > 0);
/// ```
pub mod time;
/// The ERB-style template engine, helpers, forms, assets and i18n.
///
/// ```
/// # use iron::view::ViewEngine;
/// let engine = ViewEngine::new("views", false);
/// assert!(engine.root().ends_with("views"));
/// ```
pub mod view;

pub use application::Application;
pub use config::Config;
pub use controller::{Context, Controller};
pub use cors::Cors;
pub use error::{Error, Result};
pub use http::{escape_html, HeaderMap, Method, Request, Response, Status};
#[cfg(feature = "sqlite")]
pub use iron_orm::rusqlite;
pub use iron_orm::{active_record, ColumnType, FieldMeta};
/// ActiveRecord-style calls on `iron::active_record::with_database`.
pub use iron_orm::{
    all, ar, count, create, destroy, find, find_by, find_or_create_by, first, save, update, where_,
};
pub use orm::{Model, Validation};
pub use params::{ParamValue, Params};
pub use problem::Problem;
pub use sse::SseEvent;

/// Re-exported so applications do not need to depend on `async-trait`.
pub use async_trait::async_trait;

/// Attribute macro that writes a controller's [`Controller`] implementation.
///
/// Put it on the controller's inherent `impl`; the struct needs a
/// `ctx: Context` field.
///
/// ```ignore
/// #[iron::controller]
/// impl PostsController {
///     async fn index(&mut self) -> Result<Response> {
///         self.ctx.render()
///     }
/// }
/// ```
pub use iron_derive::controller;
