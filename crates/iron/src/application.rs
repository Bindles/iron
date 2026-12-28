//! The application container.
//!
//! An [`Application`] owns configuration, the database, the view engine, the
//! session and host-adapter stores (audit, flags, tenancy, webhooks, media,
//! search, slug, state and guard), the health checks, and the route table, and
//! turns them into an `axum::Router`. This is the piece that plays the role of
//! `Rails.application`.

#[cfg(feature = "auth")]
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use axum::body::Body;
use tower::ServiceExt;

use crate::config::Config;
use crate::controller::{Action, AppState, Context, Controller, Format, SharedState};
use crate::cors::Cors;
use crate::error::{Error, Result};
use crate::http::{Method, Request, Response, Status};
use crate::logging::{Logger, RequestLog};
use crate::middleware::trace::{self, TraceBuffer, TraceSession};
use crate::orm::{Database, Migration, Migrator};
use crate::params::Params;
use crate::router::{Handler, Route, RouteTable, Router};
use crate::server;
use crate::session::SessionStore;
use crate::time;
use crate::view::ViewEngine;

pub use crate::app_services::AppServices;

/// A configured iron application.
/// # Examples
///
/// ```
/// # use iron::Application;
/// let app = Application::new("blog");
/// assert_eq!(app.name(), "blog");
/// ```
pub struct Application {
    config: Config,
    router: Router,
    db: Database,
    views: Arc<ViewEngine>,
    sessions: Arc<SessionStore>,
    logger: Logger,
    migrations: Vec<Migration>,
    /// The subset that came from the host-owned services. Kept separately from
    /// `migrations`, because a generation's migrations may point into its
    /// library and must never be handed back to the host by
    /// [`Application::services`].
    host_migrations: Vec<Migration>,
    /// Extra axum routers mounted beside the controller routes.
    ///
    /// This is the seam batteries such as auth use: the router keeps axum's
    /// matching and middleware while iron continues to own its own routes.
    mounted: Vec<axum::Router>,
    /// Optional axum router called for requests that match no iron route or
    /// mounted route. Set by [`Application::mount_with_fallback`].
    fallback_router: Option<axum::Router>,
    /// The opt-in cross-origin policy, applied at the router edge.
    cors: Option<Cors>,
    /// Liveness and readiness checks exposed by [`Application::mount_health`].
    health: iron_health::Health,
    /// Shared with the server so `/ready` reports 503 during drain.
    drain: server::DrainState,
    /// HTTP metrics seam; disabled until the host installs a recorder.
    metrics: crate::metrics::HttpMetrics,
    /// Audit events recorded by requests and read by the host.
    audit: iron_audit::MemoryAuditStore,
    /// Host-adapter stores shared by every generation.
    host: crate::host_services::HostServices,
    /// Installed authentication services by scope. The default `user` scope
    /// keeps the application's session store; named scopes own their own
    /// session cookies and prefixed tables.
    #[cfg(feature = "auth")]
    auths: BTreeMap<String, Arc<crate::auth::Auth>>,
    /// The development request-trace ring buffer.
    trace: TraceBuffer,
    /// The router built for the in-process test client. Every builder
    /// mutation clears it; `Application::run` still builds its own router
    /// once, so this cache only removes repeated setup from tests.
    test_router: Mutex<Option<axum::Router>>,
    /// The route table built routers dispatch through. A route change writes
    /// a new table here instead of replacing the axum router.
    live_routes: Arc<RwLock<Arc<RouteTable>>>,
    /// Set when a builder change makes `live_routes` stale.
    routes_dirty: AtomicBool,
}

impl std::fmt::Debug for Application {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Application")
            .field("name", &self.config.app_name)
            .field("environment", &self.config.environment)
            .field("routes", &self.router.routes().len())
            .field("database", &self.db)
            .finish()
    }
}

impl Application {
    /// Build an application with an in-memory database.
    ///
    /// Use [`Application::from_env`] or [`Application::with_config`] when the
    /// database should be a file.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert_eq!(app.database().adapter().describe(), "memory");
    /// ```
    pub fn new(name: impl Into<String>) -> Application {
        Application::from_services(
            AppServices::new(Config::new(name))
                .expect("in-memory application services are infallible"),
        )
    }

    /// Build from configuration, honouring `sqlite_path` and `database_path`.
    ///
    /// SQLite wins when both are set, and memory is the default when neither
    /// is: the same order [`Config::with_sqlite_database`] documents. A
    /// `sqlite_path` in a build without the `sqlite` feature is an error, not
    /// a silent fallback.
    /// # Examples
    ///
    /// ```
    /// # use iron::{Application, Config};
    /// let app = Application::with_config(Config::new("blog")).unwrap();
    /// assert_eq!(app.name(), "blog");
    /// ```
    pub fn with_config(config: Config) -> Result<Application> {
        Ok(Application::from_services(AppServices::new(config)?))
    }

    /// Build an application around host-owned services.
    ///
    /// A hot-reloading host calls this for each generation, before the
    /// reloadable library registers its routes. The database, view engine,
    /// session store, audit store, configuration and host-owned migrations are
    /// the same values the host held before the reload. The worker can add its own
    /// migrations with [`Application::add_migrations`] inside its route hook;
    /// the host then calls [`Application::migrate`] before building the router.
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// let services = AppServices::new(Config::new("blog")).unwrap();
    /// let mut app = Application::from_services(services.clone());
    /// assert_eq!(app.name(), "blog");
    /// ```
    pub fn from_services(services: AppServices) -> Application {
        let logger = Logger::new(&services.config);
        let host_migrations = services.migrations;
        let migrations = host_migrations.clone();
        Application {
            config: services.config,
            router: Router::new(),
            db: services.db,
            views: services.views,
            sessions: services.sessions,
            logger,
            migrations,
            host_migrations,
            mounted: Vec::new(),
            fallback_router: None,
            cors: None,
            health: iron_health::Health::new(),
            drain: server::DrainState::new(),
            metrics: crate::metrics::HttpMetrics::disabled(),
            audit: services.audit,
            host: services.host,
            #[cfg(feature = "auth")]
            auths: BTreeMap::new(),
            trace: TraceBuffer::default(),
            test_router: Mutex::new(None),
            live_routes: Arc::new(RwLock::new(Arc::new(RouteTable::new()))),
            routes_dirty: AtomicBool::new(true),
        }
    }

    /// Drop the cached test-client router after a builder change.
    fn invalidate_test_router(&mut self) {
        *self
            .test_router
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    /// Builder changes that do not change the route table keep the live table
    /// (including routes loaded from data) and only drop the test router.
    fn invalidate_builder(&mut self) {
        self.invalidate_test_router();
    }

    fn invalidate_call_router(&mut self) {
        self.invalidate_test_router();
        self.routes_dirty.store(true, Ordering::Release);
    }

    /// The host-owned services this application was built over.
    ///
    /// Migrations added later by a generation are deliberately excluded: their
    /// function pointers live in that generation's library and must not escape
    /// into host-owned services that outlive it.
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// let services = AppServices::new(Config::new("blog")).unwrap();
    /// let app = Application::from_services(services.clone());
    /// assert_eq!(app.services().config.app_name, "blog");
    /// ```
    pub fn services(&self) -> AppServices {
        AppServices {
            config: self.config.clone(),
            db: self.db.clone(),
            views: self.views.clone(),
            sessions: self.sessions.clone(),
            audit: self.audit.clone(),
            host: self.host.clone(),
            migrations: self.host_migrations.clone(),
        }
    }

    /// The shared session store. Auth uses the same store as controllers, so
    /// a controller's `current_user` and an auth page see one session.
    pub fn sessions(&self) -> &Arc<SessionStore> {
        &self.sessions
    }

    /// The ring buffer that keeps finished request traces in development.
    ///
    /// Every route shares the handle. Reading it returns a copy of one trace
    /// and never blocks a request.
    pub fn trace_buffer(&self) -> TraceBuffer {
        self.trace.clone()
    }

    /// The most recent request trace, when tracing is on.
    pub fn last_trace(&self) -> Option<iron_trace::Trace> {
        self.trace.latest()
    }

    /// Mount an axum router beside iron's controller routes.
    ///
    /// The router must carry its own state; the auth router does. Iron's
    /// fallback still serves static files and 404s after every mounted route.
    ///
    /// ```
    /// # use iron::Application;
    /// let mut app = Application::new("blog");
    /// app.mount(axum::Router::new().route("/health", axum::routing::get(|| async { "ok" })));
    /// ```
    pub fn mount(&mut self, router: axum::Router) -> &mut Self {
        self.invalidate_builder();
        self.mounted.push(router);
        self
    }

    /// Mount an axum router and also use it as the application fallback.
    ///
    /// The router's routes are merged like [`Application::mount`]. When no
    /// iron route or mounted route matches, the router handles the request on
    /// its own, so its fallback, method-not-allowed fallback and middleware
    /// replace iron's static-file/404 fallback. This is the seam for hosts
    /// that own their unmatched-route response and request tracing.
    ///
    /// ```
    /// # use iron::Application;
    /// let mut app = Application::new("blog");
    /// let router = axum::Router::new()
    ///     .fallback(|| async { (axum::http::StatusCode::NOT_FOUND, "missing") });
    /// app.mount_with_fallback(router);
    /// ```
    pub fn mount_with_fallback(&mut self, router: axum::Router) -> &mut Self {
        self.invalidate_builder();
        self.mounted.push(router.clone());
        self.fallback_router = Some(router);
        self
    }

    /// The liveness and readiness registry that [`Application::mount_health`]
    /// serves.
    ///
    /// Register a liveness check with
    /// [`Health::register_live`](iron_health::Health::register_live), and a
    /// dependency check with [`Health::register`](iron_health::Health::register).
    /// An empty registry is healthy.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// app.health()
    ///     .register("database", || iron::health::CheckResult::healthy())
    ///     .unwrap();
    /// ```
    pub fn health(&self) -> &iron_health::Health {
        &self.health
    }

    /// The drain flag shared with the server.
    ///
    /// [`Application::run`] passes this state to the server. A custom host
    /// that calls [`server::serve_with_shutdown_and_drain`] with
    /// [`Application::build_router`] passes this clone too so `GET /ready`
    /// answers 503 while in-flight requests finish.
    pub fn drain_state(&self) -> server::DrainState {
        self.drain.clone()
    }

    /// The HTTP metrics handle installed on this application.
    ///
    /// The default handle is disabled. Use [`Application::set_metrics_recorder`]
    /// to install a recorder.
    pub fn metrics(&self) -> &crate::metrics::HttpMetrics {
        &self.metrics
    }

    /// Install one HTTP metrics recorder for controller routes and fallback
    /// responses. The next built router uses it; the in-process test router is
    /// invalidated. See [`crate::metrics`] and `METRICS.md`.
    ///
    /// ```
    /// # use std::sync::Arc;
    /// # use iron::Application;
    /// # use iron::metrics::MemoryRecorder;
    /// let recorder = Arc::new(MemoryRecorder::new());
    /// let mut app = Application::new("blog");
    /// app.set_metrics_recorder(recorder.clone());
    /// assert!(app.metrics().enabled());
    /// ```
    pub fn set_metrics_recorder(
        &mut self,
        recorder: Arc<dyn crate::metrics::MetricsRecorder>,
    ) -> &mut Self {
        self.metrics = crate::metrics::HttpMetrics::new(recorder);
        self.invalidate_builder();
        self
    }

    /// Mount `GET /health` for liveness and `GET /ready` for readiness.
    ///
    /// The responses are JSON and use `200` when every check is healthy and
    /// `503` otherwise. This mounts an axum router through
    /// [`Application::mount`], so the endpoints work through the in-process
    /// client and the real server. Call it once.
    ///
    /// While the server is draining, `/ready` adds a `draining` degraded check
    /// and answers 503; `/health` (liveness) keeps answering 200.
    ///
    /// The checks run on the request task and this adapter adds no timeout: a
    /// slow check blocks `/health` or `/ready`. Keep checks fast; give a slow
    /// dependency its own short deadline and report the time it took.
    ///
    /// ```
    /// # use iron::Application;
    /// let mut app = Application::new("blog");
    /// app.mount_health();
    /// ```
    pub fn mount_health(&mut self) -> &mut Self {
        let liveness = self.health.clone();
        let readiness = self.health.clone();
        let draining = self.drain.clone();
        let router = axum::Router::new()
            .route(
                "/health",
                axum::routing::get(move || {
                    let report = liveness.liveness();
                    async move { health_response(report) }
                }),
            )
            .route(
                "/ready",
                axum::routing::get(move || {
                    let mut report = readiness.readiness();
                    if draining.is_draining() {
                        report = report.with_check(
                            "draining",
                            iron_health::CheckResult::degraded("server is draining"),
                        );
                    }
                    async move { health_response(report) }
                }),
            );
        self.mount(router)
    }

    /// The audit store shared by requests and the host.
    ///
    /// A controller records an event with
    /// [`Context::record_audit`](crate::Context::record_audit); the host reads
    /// the same store here. The store is host-owned: [`Application::services`]
    /// returns it, so a hot reload keeps its events. The memory store is not
    /// durable.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.audit().events().unwrap().is_empty());
    /// ```
    pub fn audit(&self) -> &iron_audit::MemoryAuditStore {
        &self.audit
    }

    /// The host-owned stores shared by every generation.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.host().webhooks.is_empty());
    /// ```
    pub fn host(&self) -> &crate::host_services::HostServices {
        &self.host
    }

    /// The feature flag provider shared with every request.
    ///
    /// ```
    /// # use iron::Application;
    /// use iron::flags::{Flag, FlagProvider};
    /// let app = Application::new("blog");
    /// app.flags().write().unwrap().insert(
    ///     Flag::new("beta")
    ///         .unwrap()
    ///         .with_enabled(true)
    ///         .with_percentage(100)
    ///         .unwrap(),
    /// );
    /// assert!(app.flags().read().unwrap().evaluate("beta", "user-1").enabled());
    /// ```
    pub fn flags(&self) -> &std::sync::Arc<std::sync::RwLock<iron_flags::MemoryFlags>> {
        &self.host.flags
    }

    /// The tenant resolver installed by the host.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.tenancy().resolve(None, "/").unwrap().is_none());
    /// ```
    pub fn tenancy(&self) -> &iron_tenancy::TenantResolver {
        &self.host.tenancy
    }

    /// Replace the tenant resolver. The next request uses it.
    ///
    /// ```
    /// # use iron::Application;
    /// let mut app = Application::new("blog");
    /// app.set_tenancy(iron::tenancy::TenantResolver::new());
    /// assert!(app.tenancy().resolve(None, "/").unwrap().is_none());
    /// ```
    pub fn set_tenancy(&mut self, resolver: iron_tenancy::TenantResolver) -> &mut Self {
        self.host.tenancy = resolver;
        self.invalidate_builder();
        self
    }

    /// The outbound webhook delivery log shared with every request.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.webhooks().is_empty());
    /// ```
    pub fn webhooks(&self) -> &std::sync::Arc<iron_webhooks::InMemoryDeliveryLog> {
        &self.host.webhooks
    }

    /// The media store shared with every request.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert_eq!(iron::media::MediaStore::len(app.media().as_ref()), 0);
    /// ```
    pub fn media(&self) -> &std::sync::Arc<iron_media::MemoryMediaStore> {
        &self.host.media
    }

    /// The search index shared with every request.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.search().is_empty());
    /// ```
    pub fn search(&self) -> &std::sync::Arc<iron_search::MemorySearch> {
        &self.host.search
    }

    /// The old-to-current slug history shared with every request.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.slug_history().read().unwrap().is_empty());
    /// ```
    pub fn slug_history(&self) -> &std::sync::Arc<std::sync::RwLock<iron_slug::SlugHistory>> {
        &self.host.slug
    }

    /// The state-machine records shared with every request.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.states().is_empty());
    /// ```
    pub fn states(&self) -> &std::sync::Arc<crate::host_state::StateStore> {
        &self.host.states
    }

    /// The rate limiter and idempotency store shared with every request.
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert_eq!(app.guard().limiter().limit().capacity(), 60);
    /// ```
    pub fn guard(&self) -> &std::sync::Arc<crate::host_guard::GuardState> {
        &self.host.guard
    }

    /// Replace the guard. The next request uses it.
    ///
    /// ```
    /// # use iron::Application;
    /// let mut app = Application::new("blog");
    /// app.set_guard(iron::host_guard::GuardState::default());
    /// ```
    pub fn set_guard(&mut self, guard: crate::host_guard::GuardState) -> &mut Self {
        self.host.guard = std::sync::Arc::new(guard);
        self.invalidate_builder();
        self
    }

    /// Install an opt-in CORS policy for browser APIs.
    ///
    /// CORS is off until this is called. The policy is checked before it is
    /// stored, so a missing origin or a wildcard with credentials is an error
    /// at startup rather than a browser surprise. The middleware covers the
    /// controller routes, mounted routers and the static-file fallback.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// let mut app = Application::new("blog");
    /// app.cors(Cors::new().allow_origin("https://app.example.com"))?;
    /// # Ok::<(), iron::Error>(())
    /// ```
    pub fn cors(&mut self, cors: Cors) -> Result<&mut Self> {
        self.invalidate_builder();
        cors.validate()?;
        self.cors = Some(cors);
        Ok(self)
    }

    /// Add Devise-style authentication, its migration and its routes.
    ///
    /// This must be called once; a second call refuses rather than replacing
    /// a live auth service and its mailer. The service shares this
    /// application's database and session store, so controllers can call
    /// [`Context::current_user`](crate::Context::current_user) after installing
    /// it.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// # fn main() -> iron::Result<()> {
    /// let mut app = Application::new("blog");
    /// app.install_auth(AuthConfig::default())?;
    /// assert!(app.auth().is_some());
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "auth")]
    pub fn install_auth(&mut self, config: crate::auth::AuthConfig) -> Result<()> {
        let mut config = config.normalized()?;
        if config.scope != iron_auth_core::DEFAULT_SCOPE {
            return Err(Error::internal(
                "install_auth only installs the default user scope; use install_auth_in for a named scope",
            ));
        }
        self.fill_views_dir(&mut config);
        let auth = crate::auth::Auth::new(self.db.clone(), self.sessions.clone(), config)?;
        self.install_auth_service(auth)
    }

    #[cfg(feature = "auth")]
    fn fill_views_dir(&self, config: &mut crate::auth::AuthConfig) {
        if config.views_dir.is_none() {
            let base = self.config.views_path.join("auth");
            config.views_dir = Some(if config.scope == iron_auth_core::DEFAULT_SCOPE {
                base
            } else {
                base.join(&config.scope)
            });
        }
    }

    /// Add authentication with a real [`Mailer`](crate::auth::Mailer).
    ///
    /// Recovery, confirmation, unlock and magic links need a mailer; the
    /// plain [`Application::install_auth`] discards those messages, which is
    /// only suitable for an application that does not offer them.
    #[cfg(feature = "auth")]
    pub fn install_auth_with_mailer(
        &mut self,
        config: crate::auth::AuthConfig,
        mailer: Arc<dyn crate::auth::Mailer>,
    ) -> Result<()> {
        let mut config = config.normalized()?;
        if config.scope != iron_auth_core::DEFAULT_SCOPE {
            return Err(Error::internal(
                "install_auth_with_mailer only installs the default user scope; use install_auth_in for a named scope",
            ));
        }
        self.fill_views_dir(&mut config);
        let auth = crate::auth::Auth::new_with_mailer(
            self.db.clone(),
            self.sessions.clone(),
            config,
            mailer,
        )?;
        self.install_auth_service(auth)
    }

    /// Add a named authentication scope with its own tables, cookie pair,
    /// route prefix and mailer.
    ///
    /// The scope name must match the normalized config. A duplicate scope,
    /// path prefix, table prefix or cookie name fails at startup.
    #[cfg(feature = "auth")]
    pub fn install_auth_in(
        &mut self,
        scope: &str,
        config: crate::auth::AuthConfig,
        mailer: Arc<dyn crate::auth::Mailer>,
    ) -> Result<()> {
        if scope == iron_auth_core::DEFAULT_SCOPE {
            return self.install_auth_with_mailer(config, mailer);
        }
        let mut config = config.normalized()?;
        if config.scope != scope {
            return Err(Error::internal(format!(
                "auth config scope `{}` does not match install scope `{scope}`",
                config.scope
            )));
        }
        self.fill_views_dir(&mut config);
        let cookie_name = format!("_iron_auth_{scope}_session");
        // Keep the named scope's session store in the host services so a
        // generation swap does not sign that scope out.
        let session_store =
            self.host
                .auth_session_store(scope, &cookie_name, config.secure_cookies);
        let auth =
            crate::auth::Auth::new_with_mailer(self.db.clone(), session_store, config, mailer)?;
        self.install_auth_service(auth)
    }

    #[cfg(feature = "auth")]
    fn install_auth_service(&mut self, auth: crate::auth::Auth) -> Result<()> {
        let scope = auth.config().scope.clone();
        if self.auths.contains_key(&scope) {
            return Err(Error::internal(format!(
                "authentication scope `{scope}` is already installed"
            )));
        }
        let path_prefix = auth.config().path_prefix.clone();
        let table_prefix = auth.config().table_prefix.clone();
        let cookie = auth.sessions().cookie_name().to_string();
        let remember = auth.remember_cookie_name().to_string();
        for (existing, other) in &self.auths {
            let other_cookie = other.sessions().cookie_name();
            let other_remember = other.remember_cookie_name();
            if other.config().path_prefix == path_prefix {
                return Err(Error::internal(format!(
                    "auth path_prefix `{path_prefix}` is already used by scope `{existing}`"
                )));
            }
            if other.config().table_prefix == table_prefix {
                return Err(Error::internal(format!(
                    "auth table_prefix `{table_prefix}` is already used by scope `{existing}`"
                )));
            }
            if other_cookie == cookie
                || other_cookie == remember
                || other_remember == cookie
                || other_remember == remember
            {
                return Err(Error::internal(format!(
                    "auth cookie `{cookie}` or `{remember}` is already used by scope `{existing}`"
                )));
            }
        }
        self.add_migrations(auth.scoped_migrations());
        self.mount(auth.router());
        self.auths.insert(scope, Arc::new(auth));
        Ok(())
    }

    /// The installed default (`user`) auth service, if any.
    #[cfg(feature = "auth")]
    pub fn auth(&self) -> Option<&crate::auth::Auth> {
        self.auths
            .get(iron_auth_core::DEFAULT_SCOPE)
            .map(Arc::as_ref)
    }

    /// Look up one installed auth scope. An unknown scope is an error.
    #[cfg(feature = "auth")]
    pub fn auth_in(&self, scope: &str) -> Result<&crate::auth::Auth> {
        self.auths
            .get(scope)
            .map(Arc::as_ref)
            .ok_or_else(|| Error::internal(format!("unknown auth scope `{scope}`")))
    }

    /// Installed auth scope names in stable order.
    #[cfg(feature = "auth")]
    pub fn auth_scopes(&self) -> impl Iterator<Item = &str> {
        self.auths.keys().map(String::as_str)
    }

    /// Build from environment variables (`IRON_ENV`, `PORT`,
    /// `IRON_DATABASE`, ...).
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::Application;
    /// # fn main() -> iron::Result<()> {
    /// let app = Application::from_env("blog")?;
    /// assert_eq!(app.name(), "blog");
    /// # Ok(())
    /// # }
    /// ```
    pub fn from_env(name: impl Into<String>) -> Result<Application> {
        Application::with_config(Config::from_env(name))
    }

    // ----- configuration --------------------------------------------------

    /// The application configuration.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert_eq!(app.config().app_name, "blog");
    /// ```
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The configuration, mutably, for a builder-style setup.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let mut app = Application::new("blog");
    /// app.config_mut().app_name = "journal".to_string();
    /// assert_eq!(app.name(), "journal");
    /// ```
    pub fn config_mut(&mut self) -> &mut Config {
        self.invalidate_builder();
        &mut self.config
    }

    /// The application name.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// assert_eq!(Application::new("blog").name(), "blog");
    /// ```
    pub fn name(&self) -> &str {
        &self.config.app_name
    }

    /// The environment this application runs in.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(!app.environment().as_str().is_empty());
    /// ```
    pub fn environment(&self) -> crate::config::Environment {
        self.config.environment
    }

    // ----- routes ---------------------------------------------------------

    /// The routing DSL.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let mut app = Application::new("blog");
    /// app.routes().redirect("/", "/posts");
    /// assert_eq!(app.route_table().len(), 1);
    /// ```
    pub fn routes(&mut self) -> &mut Router {
        self.invalidate_call_router();
        &mut self.router
    }

    /// Register a controller type for a route data file.
    ///
    /// A route data file names controllers, paths and actions as text. The
    /// controller type must be registered before the data is loaded so the
    /// table can bind each controller name to its handler. Registering a
    /// controller adds no routes by itself.
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// # use iron::Application;
    /// # struct Home { ctx: Context }
    /// # #[iron::async_trait]
    /// # impl Controller for Home {
    /// #     iron::controller_context!();
    /// #     async fn index(&mut self) -> Result<Response> { Ok(Response::text("ok")) }
    /// # }
    /// let mut app = Application::new("blog");
    /// app.register_controller::<Home>();
    /// ```
    pub fn register_controller<C: Controller>(&mut self) -> &mut Self {
        self.invalidate_builder();
        self.router.register_controller::<C>();
        self
    }

    /// Load a route table from route data text and swap it into the live table.
    ///
    /// The source is one route command per line: `root`, `get`, `post`, `put`,
    /// `patch`, `delete`, `head`, `options`, `resources` or `redirect`. A
    /// controller name is its route name (`home`) or Rust type name
    /// (`HomeController`) already registered with
    /// [`Application::register_controller`].
    ///
    /// The new table is built and validated before the live table changes. A
    /// parse error, unknown controller, duplicate route or conflicting pattern
    /// returns an error and leaves the current routes serving. On success the
    /// already built axum router dispatches through the new table without a
    /// rebuild, and the old table drops when its last request finishes.
    /// # Examples
    ///
    /// ```rust
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// let table = app
    ///     .apply_routes_data("redirect /old /new\n")
    ///     .expect("valid route data");
    /// assert_eq!(table.len(), 1);
    /// ```
    pub fn apply_routes_data(&self, source: &str) -> Result<RouteTable> {
        let table = self.router.route_table_from_data(source)?;
        self.swap_route_table(table.clone());
        Ok(table)
    }

    /// `root to: "home#index"`, without the `.routes()` hop.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn home<C: Controller>(app: &mut Application) {
    ///     app.root::<C>("index");
    /// }
    /// ```
    pub fn root<C: Controller>(&mut self, action: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.root::<C>(action);
        self
    }

    /// `resources :posts`, without the `.routes()` hop.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn posts<C: Controller>(app: &mut Application) {
    ///     app.resources::<C>("posts");
    /// }
    /// ```
    pub fn resources<C: Controller>(&mut self, name: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.resources::<C>(name);
        self
    }

    /// A nested resource: `resources :comments` inside `resources :posts`.
    pub fn nested<C: Controller>(&mut self, parent: &str, name: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.nested_resources::<C>(parent, name);
        self
    }

    /// `get :cover, on: :member`.
    pub fn member<C: Controller>(&mut self, resource: &str, path: &str, action: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.member_route::<C>(resource, path, action);
        self
    }

    /// `get :search, on: :collection`.
    pub fn collection<C: Controller>(
        &mut self,
        resource: &str,
        path: &str,
        action: &str,
    ) -> &mut Self {
        self.invalidate_call_router();
        self.router.collection_route::<C>(resource, path, action);
        self
    }

    /// A named `GET` route, without the `.routes()` hop.
    pub fn get<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.get::<C>(path, action);
        self
    }

    /// A `POST` route, without the `.routes()` hop.
    pub fn post<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.post::<C>(path, action);
        self
    }

    /// A `PUT` route, without the `.routes()` hop.
    pub fn put<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.put::<C>(path, action);
        self
    }

    /// A `PATCH` route, without the `.routes()` hop.
    pub fn patch<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.patch::<C>(path, action);
        self
    }

    /// A `DELETE` route, without the `.routes()` hop.
    pub fn delete<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.delete::<C>(path, action);
        self
    }

    /// A named `GET` route, without the `.routes()` hop.
    pub fn get_named<C: Controller>(&mut self, path: &str, action: &str, name: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.get_named::<C>(path, action, name);
        self
    }

    /// `resources :posts, only: [...]`, without the `.routes()` hop.
    pub fn resources_only<C: Controller>(&mut self, name: &str, only: &[&str]) -> &mut Self {
        self.invalidate_call_router();
        self.router.resources_only::<C>(name, only);
        self
    }

    /// `resources :posts, except: [...]`, without the `.routes()` hop.
    pub fn resources_except<C: Controller>(&mut self, name: &str, except: &[&str]) -> &mut Self {
        self.invalidate_call_router();
        self.router.resources_except::<C>(name, except);
        self
    }

    /// A redirect, without the `.routes()` hop.
    pub fn redirect(&mut self, from: &str, to: &str) -> &mut Self {
        self.invalidate_call_router();
        self.router.redirect(from, to);
        self
    }

    /// The compiled route table, for URL helpers and listings.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let mut app = Application::new("blog");
    /// app.redirect("/", "/posts");
    /// assert_eq!(app.route_table().len(), 1);
    /// ```
    pub fn route_table(&self) -> RouteTable {
        if self.routes_dirty.load(Ordering::Acquire) {
            return self.router.table();
        }
        let live = self
            .live_routes
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        live.as_ref().clone()
    }

    /// Swap the route table a built router dispatches through.
    ///
    /// The axum router is not rebuilt: the next request reads the new table.
    /// Routes added, removed or changed in the new table take effect
    /// immediately, including 404s and 405s. A request already executing keeps
    /// the table it started with, so the old handlers and routes stay alive
    /// until it finishes. Builder changes made on this application after a
    /// swap publish a fresh table the next time a router is built.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// # use iron::prelude::*;
    /// # fn routes(app: &mut Application) {
    /// # let _ = app;
    /// # }
    /// let mut first = Application::new("blog");
    /// let mut second = Application::new("blog");
    /// first.redirect("/old", "/new");
    /// second.redirect("/newer", "/new");
    /// first.swap_route_table(second.route_table());
    /// assert!(first.route_table().routes()[0].pattern == "/newer");
    /// ```
    pub fn swap_route_table(&self, table: RouteTable) {
        {
            let mut live = self
                .live_routes
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *live = Arc::new(table);
        }
        self.routes_dirty.store(false, Ordering::Release);
    }

    /// `rails routes` output.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.routes_listing().contains("routes for blog"));
    /// ```
    pub fn routes_listing(&self) -> String {
        let table = self.route_table();
        let mut out = String::new();
        out.push_str(&format!(
            "{} routes for {} ({})\n",
            table.len(),
            self.config.app_name,
            self.config.environment
        ));
        let mut first = true;
        for (helper, method, pattern) in table.listing() {
            if first {
                out.push_str(&format!("\n{:<24} {:<8} {}\n", "Helper", "Method", "Path"));
                first = false;
            }
            out.push_str(&format!("{:<24} {:<8} {}\n", helper, method, pattern));
        }
        out
    }

    // ----- database -------------------------------------------------------

    /// The database handle.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// assert_eq!(Application::new("blog").database().adapter().describe(), "memory");
    /// ```
    pub fn database(&self) -> &Database {
        &self.db
    }

    /// Replace the database handle, for a test or a custom adapter.
    /// # Examples
    ///
    /// ```
    /// # use iron::{orm::Database, Application};
    /// let mut app = Application::new("blog");
    /// app.set_database(Database::memory());
    /// assert_eq!(app.database().adapter().describe(), "memory");
    /// ```
    pub fn set_database(&mut self, db: Database) -> &mut Self {
        self.invalidate_builder();
        self.db = db;
        self
    }

    /// Register migrations, normally the list from `src/migrations.rs`.
    /// # Examples
    ///
    /// ```
    /// # use iron::{orm::{Migration, Schema}, Application};
    /// # fn create_posts(schema: &mut Schema) {
    /// #     schema.create_table("posts", |table| {
    /// #         table.text("title");
    /// #     });
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let mut app = Application::new("blog");
    /// app.add_migration(Migration::new("20261206000001", "create_posts", create_posts));
    /// assert_eq!(app.migrate().await?, vec!["20261206000001".to_string()]);
    /// # Ok(())
    /// # }
    /// ```
    pub fn add_migration(&mut self, migration: Migration) -> &mut Self {
        self.migrations.push(migration);
        self
    }

    /// Add several migrations at once.
    /// # Examples
    ///
    /// ```
    /// # use iron::{orm::{Migration, Schema}, Application};
    /// # fn create_posts(schema: &mut Schema) {
    /// #     schema.create_table("posts", |table| { table.text("title"); });
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let mut app = Application::new("blog");
    /// app.add_migrations(vec![
    ///     Migration::new("20261206000001", "create_posts", create_posts),
    /// ]);
    /// assert_eq!(app.migrate().await?.len(), 1);
    /// assert_eq!(app.migration_status().await?.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn add_migrations(&mut self, migrations: impl IntoIterator<Item = Migration>) -> &mut Self {
        self.migrations.extend(migrations);
        self
    }

    /// The migrations registered so far, in registration order.
    ///
    /// A hot host inspects the pending entries before applying them; the
    /// database migrator still sorts by version. Host-owned migrations and the
    /// worker's migrations are both included.
    pub fn migrations(&self) -> &[Migration] {
        &self.migrations
    }

    /// Apply pending migrations.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let app = Application::new("blog");
    /// assert!(app.migrate().await?.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn migrate(&self) -> Result<Vec<String>> {
        Migrator::new(self.migrations.clone()).run(&self.db).await
    }

    /// Applied migrations, newest first.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let app = Application::new("blog");
    /// assert!(app.migration_status().await?.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn migration_status(&self) -> Result<Vec<(String, String)>> {
        Migrator::new(self.migrations.clone())
            .history(&self.db)
            .await
    }

    // ----- views ----------------------------------------------------------

    /// The compiled view engine.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// assert!(app.views().root().ends_with("views"));
    /// ```
    pub fn views(&self) -> &ViewEngine {
        &self.views
    }

    /// Compile `app/assets` into `public/` before the server starts.
    ///
    /// Development keeps the on-demand lookup, so editing an asset or a
    /// template is visible without a rebuild. Every other environment runs
    /// the directive/compile pipeline once, before the router is built; a
    /// missing `require`, a cycle or an unreadable file is a startup error
    /// returned from [`Application::run`], not a 500 on a later request. An
    /// application with no `app/assets` directory compiles nothing and
    /// succeeds, which keeps generated projects working unchanged.
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::Application;
    /// # fn main() -> iron::Result<()> {
    /// let app = Application::new("blog");
    /// let compiled = app.prepare_assets()?;
    /// println!("compiled {compiled} assets");
    /// # Ok(())
    /// # }
    /// ```
    pub fn prepare_assets(&self) -> Result<usize> {
        if self.config.is_development() {
            return Ok(0);
        }
        crate::view::assets::compile_default(self.config.public())
    }

    // ----- serving --------------------------------------------------------

    /// Compile the route table into an `axum::Router`.
    ///
    /// Mounted axum routers and the development trace endpoint are regular
    /// axum routes. Iron routes are dispatched through the swappable route
    /// table in the router's fallback, using the same matcher and priority
    /// rules axum uses. Swapping the table changes routes without rebuilding
    /// this router.
    /// # Examples
    ///
    /// ```
    /// # use iron::Application;
    /// let app = Application::new("blog");
    /// let _router = app.build_router();
    /// ```
    pub fn build_router(&self) -> axum::Router {
        if self.routes_dirty.swap(false, Ordering::AcqRel) {
            let table = Arc::new(self.router.table());
            let mut live = self
                .live_routes
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *live = table;
        }
        let live_routes = Arc::clone(&self.live_routes);
        let state: SharedState = Arc::new(AppState {
            config: self.config.clone(),
            db: self.db.clone(),
            views: self.views.clone(),
            sessions: self.sessions.clone(),
            logger: self.logger.clone(),
            audit: self.audit.clone(),
            host: self.host.clone(),
            #[cfg(feature = "auth")]
            auths: self.auths.clone(),
        });

        let trace_buffer = self.trace.clone();
        let trace_enabled = trace::enabled(&self.config);
        let metrics = self.metrics.clone();
        let record_label = metrics.enabled();
        let layers: Arc<Vec<&'static str>> = Arc::new(if self.cors.is_some() {
            vec!["cors"]
        } else {
            Vec::new()
        });

        let mut router = axum::Router::new();

        // Mounted routers are merged before the fallback so their static
        // routes win over the static-file/404 fallback, exactly like an
        // iron route. Auth is one such router.
        for mounted in &self.mounted {
            router = router.merge(mounted.clone());
        }

        // The development trace endpoint is not mounted in production. Its
        // handler checks the environment and loopback peer again, so a
        // directly registered route stays dark outside development.
        if self.config.is_development() {
            router = router.merge(crate::dev::trace_endpoint::router(
                self.trace.clone(),
                &self.config,
            ));
        }

        let fallback_state = state.clone();
        let fallback_buffer = trace_buffer.clone();
        let fallback_layers = layers.clone();
        let custom_fallback = self.fallback_router.clone();
        let router = router.fallback(move |request: axum::extract::Request| {
            let state = fallback_state.clone();
            let buffer = fallback_buffer.clone();
            let layers = fallback_layers.clone();
            let custom_fallback = custom_fallback.clone();
            let live_routes = Arc::clone(&live_routes);
            async move {
                let table = {
                    let live = live_routes
                        .read()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    Arc::clone(&live)
                };
                enum Matched {
                    Dispatch {
                        endpoint: Endpoint,
                        path_params: HashMap<String, String>,
                        label: String,
                    },
                    MethodNotAllowed {
                        allow: String,
                        label: String,
                    },
                    Fallthrough,
                }
                let matched = match table.lookup(
                    Method::parse(request.method().as_str()).ok(),
                    request.uri().path(),
                ) {
                    crate::router::RouteMatch::Found { entry, params } => {
                        let path_params = match params {
                            Some(params) => match path_params_map(params) {
                                Ok(map) => map,
                                Err(()) => {
                                    return axum::response::Response::builder()
                                        .status(axum::http::StatusCode::BAD_REQUEST)
                                        .body(Body::from(
                                            "Invalid URL: path parameter is not valid UTF-8",
                                        ))
                                        .expect("valid 400 response");
                                }
                            },
                            None => HashMap::new(),
                        };
                        let label = if record_label {
                            entry.route.pattern.clone()
                        } else {
                            String::new()
                        };
                        Matched::Dispatch {
                            endpoint: Endpoint {
                                handler: entry.handler.clone(),
                                table: Arc::clone(&table),
                                route: Arc::clone(&entry.route),
                                target: entry.target.clone(),
                            },
                            path_params,
                            label,
                        }
                    }
                    crate::router::RouteMatch::MethodNotAllowed { allow, pattern } => {
                        Matched::MethodNotAllowed {
                            allow: allow.to_owned(),
                            label: if record_label {
                                pattern.to_owned()
                            } else {
                                String::new()
                            },
                        }
                    }
                    crate::router::RouteMatch::NotFound => Matched::Fallthrough,
                };
                match matched {
                    Matched::Dispatch {
                        endpoint,
                        path_params,
                        label,
                    } => {
                        let mut response = if trace_enabled {
                            // The traced branch is boxed so its state is not part
                            // of every future in the request path: tracing is off
                            // in production and in the benchmarks.
                            Box::pin(handle_traced(
                                state,
                                endpoint,
                                path_params,
                                request,
                                buffer,
                                layers,
                            ))
                            .await
                        } else {
                            dispatch_request(state, endpoint, path_params, request).await
                        };
                        if record_label {
                            response.extensions_mut().insert(RouteLabel(label));
                        }
                        response
                    }
                    Matched::MethodNotAllowed { allow, label } => {
                        let mut response = axum::response::Response::builder()
                            .status(axum::http::StatusCode::METHOD_NOT_ALLOWED)
                            .header(axum::http::header::ALLOW, allow)
                            .body(Body::empty())
                            .expect("valid 405 response");
                        if record_label {
                            response.extensions_mut().insert(RouteLabel(label));
                        }
                        response
                    }
                    Matched::Fallthrough => {
                        // Boxed so the uncommon fallback path's state is not
                        // part of every matched request's future.
                        Box::pin(dispatch_fallthrough(
                            custom_fallback,
                            state,
                            request,
                            buffer,
                            layers,
                        ))
                        .await
                    }
                }
            }
        });

        let router = if let Some(cors) = &self.cors {
            router.layer(axum::middleware::from_fn_with_state(
                cors.clone(),
                crate::cors::middleware,
            ))
        } else {
            router
        };

        // One outer layer measures every completed response exactly once:
        // controller routes, mounted routers, method mismatches and the
        // fallback. MatchedPath is absent for the fallback, which is recorded
        // as `unmatched`. See `metrics.rs` and `METRICS.md`. Without a
        // recorder the layer is omitted, so the default path pays no
        // middleware or allocation cost.
        if metrics.enabled() {
            router.layer(axum::middleware::from_fn_with_state(
                metrics,
                observe_http_metrics,
            ))
        } else {
            router
        }
    }

    /// The router shared by in-process test calls.
    ///
    /// A builder change clears it through `invalidate_call_router`; a test
    /// that registers routes and then calls many times builds once. `run`
    /// does not use this cache, so serving keeps a single router per process.
    fn cached_router(&self) -> axum::Router {
        {
            let cached = self
                .test_router
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(router) = cached.as_ref() {
                return router.clone();
            }
        }
        let router = self.build_router();
        *self
            .test_router
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(router.clone());
        router
    }

    /// Dispatch a request in-process, exactly as the server would.
    ///
    /// This is the basis of controller tests: no socket, no port, real
    /// routing.
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let app = Application::new("blog");
    /// let response = app.call(Request::get("/missing")).await;
    /// assert_eq!(response.status, Status::NOT_FOUND);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn call(&self, request: Request) -> Response {
        // Consume the request. The old path cloned the path, query and body
        // only to keep `request` alive; a large test upload paid for a second
        // copy before routing even started.
        let Request {
            method,
            path,
            query_string: query,
            headers,
            body,
            remote_addr,
            ..
        } = request;

        let uri = if query.is_empty() {
            path
        } else {
            format!("{path}?{query}")
        };
        let mut builder = axum::http::Request::builder()
            .method(method.as_str())
            .uri(uri);
        for (name, value) in headers.iter() {
            builder = builder.header(name, value);
        }
        if let Some(remote) = remote_addr.as_deref() {
            builder = builder.header("x-iron-remote-addr", remote);
        }
        // A mounted axum router still needs the real body, so only the common
        // empty body skips the stream. A non-empty body goes through axum
        // exactly as a socket would deliver it.
        let empty_body = body.is_empty();
        let mut axum_request = match builder.body(if empty_body {
            Body::empty()
        } else {
            Body::from(body)
        }) {
            Ok(request) => request,
            Err(error) => {
                return server::error_response(
                    &Error::bad_request(format!("could not build request: {error}")),
                    Format::Html,
                    true,
                )
            }
        };
        if empty_body {
            axum_request
                .extensions_mut()
                .insert(server::InProcessBody(Vec::new()));
        }

        let router = self.cached_router();
        match router.oneshot(axum_request).await {
            Ok(response) => into_iron_response(response).await,
            Err(never) => match never {},
        }
    }

    /// Start the HTTP server and serve until Ctrl-C.
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::Application;
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let app = Application::new("blog");
    /// app.run("127.0.0.1:3000").await
    /// # }
    /// ```
    pub async fn run(self, address: impl Into<String>) -> Result<()> {
        let address = address.into();
        if self.config.eager_load_views {
            let count = self.views.preload()?;
            println!("Loaded {count} templates");
        }

        let compiled = self.prepare_assets()?;
        if compiled > 0 {
            println!("Compiled {compiled} assets");
        }

        let router = self.build_router();
        let listener = tokio::net::TcpListener::bind(&address)
            .await
            .map_err(|err| Error::internal(format!("could not bind {address}: {err}")))?;
        let local = listener
            .local_addr()
            .map(|address| address.to_string())
            .unwrap_or_else(|_| address.clone());

        println!(
            "iron {} in {} mode",
            env!("CARGO_PKG_VERSION"),
            self.config.environment
        );
        println!("  database  {}", self.db.adapter().describe());
        println!("  routes    {}", self.route_table().len());
        println!("  listening http://{local}");
        println!("  time      {}", time::now().to_iso8601());

        server::serve_with_shutdown_and_drain(
            router,
            listener,
            &self.config,
            server::shutdown_signal(),
            self.drain.clone(),
        )
        .await
    }

    /// Serve on the configured host and port.
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::Application;
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let app = Application::new("blog");
    /// app.run_default().await
    /// # }
    /// ```
    pub async fn run_default(self) -> Result<()> {
        let address = self.config.bind_address();
        self.run(address).await
    }
}

/// One route's handler and identity, captured when the router is built.
///
/// These values are only ever used together, so they travel as one value
/// rather than as separate arguments that could be passed in the wrong order.
#[derive(Clone)]
struct Endpoint {
    handler: Handler,
    table: Arc<RouteTable>,
    // The route itself, rather than a fourth copy of its identity: the
    // table already knows the controller, the action and the pattern.
    route: Arc<Route>,
    // Built once, so a request clones two Arcs instead of two strings.
    target: Action,
}

/// Serve a request that matched no iron route: the optional custom fallback,
/// then the static-file/404 fallback.
async fn dispatch_fallthrough(
    custom_fallback: Option<axum::Router>,
    state: SharedState,
    request: axum::extract::Request,
    buffer: TraceBuffer,
    layers: Arc<Vec<&'static str>>,
) -> axum::response::Response {
    if let Some(custom_fallback) = custom_fallback {
        match custom_fallback.oneshot(request).await {
            Ok(response) => return response,
            Err(never) => match never {},
        }
    }
    handle_fallback(state, request, buffer, layers).await
}

/// Serve a request that matched no route: a static file, then a 404.
///
/// The fallback is the same request edge as a routed request: the body cap
/// and the deadline cover it, and a static file answer is logged. A request
/// that never became an iron request (a body over the cap) logs only its
/// completion, exactly as a routed one does.
async fn handle_fallback(
    state: SharedState,
    request: axum::extract::Request,
    buffer: TraceBuffer,
    layers: Arc<Vec<&'static str>>,
) -> axum::response::Response {
    if !trace::enabled(&state.config) {
        return dispatch_fallback(state, request).await;
    }
    let method = Method::parse(request.method().as_str()).unwrap_or(Method::Get);
    let path = crate::http::normalize_path(request.uri().path());
    let request_id = trace::request_id(
        request
            .headers()
            .get("x-request-id")
            .and_then(|value| value.to_str().ok()),
    );
    let session = TraceSession::new(
        buffer,
        request_id,
        method.as_str(),
        path,
        trace::started_at_now(),
        None,
    );
    for layer in layers.iter() {
        session.record_middleware(layer);
    }
    let scoped = session.clone();
    let response = trace::scope(scoped, dispatch_fallback(state, request)).await;
    let status = response.status().as_u16();
    let bytes = trace::response_bytes(&response);
    session.finish(status, bytes);
    response
}

async fn dispatch_fallback(
    state: SharedState,
    request: axum::extract::Request,
) -> axum::response::Response {
    let method = Method::parse(request.method().as_str()).unwrap_or(Method::Get);
    let requested_path = request.uri().path().to_string();
    let format = format_of(request.headers());
    let started = Instant::now();
    let timeout = state.config.request_timeout;
    let mut log = RequestLog::new(&state.logger);

    // A zero timeout disables the deadline, and the timer it needs. The same
    // request conversion serves both paths; only the wrapper differs.
    let converted = if timeout.is_zero() {
        server::to_request_with_limit(request, &HashMap::new(), state.config.max_body_bytes).await
    } else {
        match tokio::time::timeout(
            timeout,
            server::to_request_with_limit(request, &HashMap::new(), state.config.max_body_bytes),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => {
                let error = Error::request_timeout(format!(
                    "request timed out after {}ms",
                    timeout.as_millis()
                ));
                log.completed(method, &requested_path, error.status(), started.elapsed());
                return server::to_response(server::error_response(
                    &error,
                    format,
                    state.config.show_exceptions,
                ));
            }
        }
    };

    match converted {
        Ok(request) => {
            if log.is_verbose() {
                log.started(&request);
            }
            let response = server::fallback_with_details(
                &state.config.public_path,
                request.method,
                &request.path,
                format,
                &request.headers,
                state.config.show_exceptions,
            );
            log.completed(
                request.method,
                &request.path,
                response.status,
                started.elapsed(),
            );
            server::to_response(response)
        }
        Err(error) => {
            log.completed(method, &requested_path, error.status(), started.elapsed());
            server::to_response(server::error_response(
                &error,
                format,
                state.config.show_exceptions,
            ))
        }
    }
}

/// Measure one completed response at the router edge.
///
/// The layer wraps the whole built router, so every response is counted once:
/// controller routes, mounted routers, method mismatches and the public/404
/// fallback. Axum's `MatchedPath` supplies the low-cardinality pattern; it is
/// converted from axum's `{id}` syntax back to iron's `:id` syntax. A request
/// that reached the fallback has no matched path and is recorded as
/// [`crate::metrics::UNMATCHED_ROUTE`].
async fn observe_http_metrics(
    axum::extract::State(metrics): axum::extract::State<crate::metrics::HttpMetrics>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if !metrics.enabled() {
        return next.run(request).await;
    }
    let method = Method::parse(request.method().as_str()).unwrap_or(Method::Get);
    let matched_route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map(|matched| iron_route_label(matched.as_str()))
        .unwrap_or_else(|| crate::metrics::UNMATCHED_ROUTE.to_string());
    let started = Instant::now();
    let mut response = next.run(request).await;
    let route = response
        .extensions_mut()
        .remove::<RouteLabel>()
        .map(|label| label.0)
        .unwrap_or(matched_route);
    metrics.record(crate::metrics::RequestMetric {
        method,
        route,
        status: response.status().as_u16(),
        duration: started.elapsed(),
    });
    response
}

/// Route label attached to a response by the table dispatcher so the metrics
/// layer records the matched iron pattern; axum does not set `MatchedPath`
/// inside the fallback.
#[derive(Clone)]
struct RouteLabel(String);

/// The route's captured parameters as owned strings, decoded like axum's path
/// extractor. A static route builds the empty map without allocating.
fn path_params_map(
    params: matchit::Params<'_, '_>,
) -> std::result::Result<HashMap<String, String>, ()> {
    let count = params.iter().count();
    if count == 0 {
        return Ok(HashMap::new());
    }
    let mut map = HashMap::with_capacity(count);
    for (key, value) in params.iter() {
        let decoded = percent_encoding::percent_decode_str(value)
            .decode_utf8()
            .map_err(|_| ())?;
        map.insert(key.to_owned(), decoded.into_owned());
    }
    Ok(map)
}

/// Convert an axum matched pattern (`/posts/{id}`, `/files/{*path}`) to the
/// iron spelling (`/posts/:id`, `/files/*path`) used in request metrics.
fn iron_route_label(matched: &str) -> String {
    let mut label = String::with_capacity(matched.len());
    for (index, segment) in matched.split('/').enumerate() {
        if index > 0 {
            label.push('/');
        }
        match segment
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            Some(wildcard) if wildcard.starts_with('*') => {
                label.push('*');
                label.push_str(&wildcard[1..]);
            }
            Some(name) => {
                label.push(':');
                label.push_str(name);
            }
            None => label.push_str(segment),
        }
    }
    label
}

async fn handle_traced(
    state: SharedState,
    endpoint: Endpoint,
    path_params: HashMap<String, String>,
    request: axum::extract::Request,
    buffer: TraceBuffer,
    layers: Arc<Vec<&'static str>>,
) -> axum::response::Response {
    let method = Method::parse(request.method().as_str()).unwrap_or(Method::Get);
    let path = crate::http::normalize_path(request.uri().path());
    let request_id = trace::request_id(
        request
            .headers()
            .get("x-request-id")
            .and_then(|value| value.to_str().ok()),
    );
    let route = endpoint.route.pattern.clone();
    let session = TraceSession::new(
        buffer,
        request_id,
        method.as_str(),
        path,
        trace::started_at_now(),
        Some(route.as_str()),
    );
    for layer in layers.iter() {
        session.record_middleware(layer);
    }
    let scoped = session.clone();
    let response = trace::scope(
        scoped,
        dispatch_request(state, endpoint, path_params, request),
    )
    .await;
    let status = response.status().as_u16();
    let bytes = trace::response_bytes(&response);
    session.finish(status, bytes);
    response
}

async fn dispatch_request(
    state: SharedState,
    endpoint: Endpoint,
    path_params: HashMap<String, String>,
    request: axum::extract::Request,
) -> axum::response::Response {
    let method = Method::parse(request.method().as_str()).unwrap_or(Method::Get);
    // Normalize before any log line so the started, completed, timeout and
    // request-log paths are the same string even for `..` and double slashes.
    let path = crate::http::normalize_path(request.uri().path());
    let format = format_of(request.headers());
    let started = Instant::now();
    // A route's own deadline and cap win over the application's defaults.
    // Both cover the body read and the action, not just the controller: a
    // client that sends a body slowly is bounded by the same clock. Dropping
    // the future is what stops the action; it cannot write after the timeout
    // has been answered.
    let timeout = endpoint
        .route
        .request_timeout
        .unwrap_or(state.config.request_timeout);
    let mut log = RequestLog::new(&state.logger);

    // One inner future for both paths: building it once keeps a single copy
    // of the request state in this future. A zero timeout means no deadline;
    // skipping the wrapper also skips the timer the runtime would otherwise
    // insert for every request.
    let inner = handle_request_inner(
        state.clone(),
        endpoint,
        path_params,
        request,
        RequestFacts {
            method,
            path: &path,
            format,
            started,
        },
        &mut log,
    );
    if timeout.is_zero() {
        return Box::pin(inner).await;
    }

    match tokio::time::timeout(timeout, inner).await {
        Ok(response) => response,
        Err(_) => {
            let error = Error::request_timeout(format!(
                "request timed out after {}ms",
                timeout.as_millis()
            ));
            let response = server::error_response(&error, format, state.config.show_exceptions);
            log.completed(method, &path, response.status, started.elapsed());
            server::to_response(response)
        }
    }
}

/// The request's wire format from its headers, before a body is read.
///
/// This is the same negotiation as `Format::detect`, without copying every
/// header into a probe `Request`. A body read error still answers in the
/// format the client asked for.
fn format_of(headers: &axum::http::HeaderMap) -> Format {
    // No headers means no content type and no `Accept`: the default format.
    if headers.is_empty() {
        return Format::Html;
    }
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or(value).trim());
    let accept = headers
        .get(axum::http::header::ACCEPT)
        .and_then(|value| value.to_str().ok());
    Format::detect_parts(content_type, accept)
}

/// The request facts the timeout wrapper already read, so the inner path does
/// not parse the method, allocate the path, or scan the headers a second time.
struct RequestFacts<'a> {
    method: Method,
    path: &'a str,
    format: Format,
    started: Instant,
}

/// The parameters for a request, skipping the parser when there is nothing to
/// parse. An empty query string and body produce the same empty tree the
/// parser would, without walking the body.
fn request_params(request: &Request) -> Result<(Params, Option<crate::multipart::MultipartForm>)> {
    if request.query_string.is_empty() && request.body.is_empty() {
        return Ok((Params::new(), None));
    }
    Params::from_request_parts(request)
}

async fn handle_request_inner(
    state: SharedState,
    endpoint: Endpoint,
    path_params: HashMap<String, String>,
    request: axum::extract::Request,
    facts: RequestFacts<'_>,
    log: &mut RequestLog,
) -> axum::response::Response {
    let RequestFacts {
        method,
        path,
        format,
        started,
    } = facts;
    let Endpoint {
        handler,
        table,
        route,
        target,
    } = endpoint;
    let body_limit = route.max_body_bytes.unwrap_or(state.config.max_body_bytes);

    let (mut request, body_stream) = if route.stream_request_body {
        match server::to_request_streaming_preparsed(request, body_limit, method, path) {
            Ok((request, body_stream)) => (request, Some(Box::new(body_stream) as Box<_>)),
            Err(error) => {
                log.completed(method, path, error.status(), started.elapsed());
                return server::to_response(server::error_response(
                    &error,
                    format,
                    state.config.show_exceptions,
                ));
            }
        }
    } else {
        let converted = match server::convert_preparsed(request, body_limit, method, path) {
            server::Converted::Ready(result) => result,
            server::Converted::Pending(future) => future.await,
        };
        match converted {
            Ok(request) => (request, None),
            Err(error) => {
                // A body that never became a request is still one completed
                // exchange; there is no `Started` line because no route ran.
                log.completed(method, path, error.status(), started.elapsed());
                return server::to_response(server::error_response(
                    &error,
                    format,
                    state.config.show_exceptions,
                ));
            }
        }
    };

    // Rails' `constraints` are checked before the action and before any
    // filter: a segment that does not satisfy its constraint is simply not
    // this route. The 404 is rendered in the negotiated format, like any
    // other miss.
    if route.failed_constraint(&path_params).is_some() {
        if log.is_verbose() {
            log.started(&request);
        }
        let response = server::error_response(
            &Error::not_found(format!("no route matches `{}`", request.path)),
            format,
            state.config.show_exceptions,
        );
        log.completed(request.method, path, response.status, started.elapsed());
        return server::to_response(response);
    }

    // One parse of the body, for both the params and the action: a multipart
    // form is handed to the context below rather than read a second time.
    let (mut params, multipart) = match request_params(&request) {
        Ok(params) => params,
        Err(error) => {
            if log.is_verbose() {
                log.started(&request);
            }
            let response = server::error_response(&error, format, state.config.show_exceptions);
            log.completed(request.method, path, response.status, started.elapsed());
            return server::to_response(response);
        }
    };
    // The map has served the route constraints. Move its strings into the
    // request, then read them back for parameter precedence.
    request.path_params = server::path_params_into_vec(path_params);

    // Path parameters take precedence, so `/posts/:id` always wins over a
    // form field that happens to be called `id`.
    for (key, value) in &request.path_params {
        params.set(key.clone(), value.clone());
    }
    // Route defaults are the lowest-precedence source: a path segment or
    // query string of the same name has already won, and `apply_defaults`
    // is what keeps an explicitly empty query value winning too.
    route.apply_defaults(&mut params);

    // Rack::MethodOverride: an HTML form tunnels PUT/PATCH/DELETE through POST
    // with a hidden `_method` field. Only the member route that exists for this
    // purpose honours it — applying it to every POST would let
    // `POST /posts` with `_method=delete` silently become a create.
    if request.method == Method::Post && target.action.as_ref() == "__method_override" {
        if let Some(overridden) = params.str("_method") {
            if let Ok(method) = Method::parse(overridden) {
                if matches!(method, Method::Put | Method::Patch | Method::Delete) {
                    request.method = method;
                }
            }
        }
    }

    let method = request.method;
    if log.is_verbose() {
        log.started(&request);
        log.processing(&target.controller, &target.action, format == Format::Html);
        log.parameters(&params);
    }

    let session = state.sessions.load(&request);
    #[cfg(feature = "auth")]
    let mut session = session;
    // A remember cookie is the only reason this layer needs to know who is
    // signed in. Without one there is nothing to resume, so a public request
    // that never asks for the user pays no auth read at all.
    #[cfg(feature = "auth")]
    let mut resumed_user: Option<Option<Box<crate::auth::PublicUser>>> = None;
    #[cfg(feature = "auth")]
    let mut renewed_remember: Option<Box<str>> = None;
    #[cfg(feature = "auth")]
    if let Some(auth) = state
        .auths
        .get(iron_auth_core::DEFAULT_SCOPE)
        .map(Arc::as_ref)
    {
        if let Some(raw) = request.cookie(auth.remember_cookie_name()) {
            if !raw.is_empty() {
                // The resume path is cold: a public request carries no
                // remember cookie. Boxing it keeps its future out of the
                // common request state.
                let (user, remember) = Box::pin(resume_remember(auth, &raw, &mut session)).await;
                resumed_user = user;
                renewed_remember = remember;
            }
        }
    }
    let controller_span = trace::begin_controller_parts(&target.controller, &target.action);
    let mut context = Context::new_with_format(
        request,
        params,
        session,
        state.clone(),
        table,
        target,
        format,
    );
    #[cfg(feature = "auth")]
    if let Some(user) = resumed_user {
        context.preload_current_user_boxed(user);
    }
    if log.is_enabled() {
        context.attach_request_log(log.handle());
    }
    if let Some(body_stream) = body_stream {
        context.attach_body_stream(body_stream);
    }
    if let Some(form) = multipart {
        context.attach_multipart(form);
    }

    // A controller action and its filters can use the Rails-style model calls
    // without passing the database: the task-local scope lives for exactly
    // this dispatch.
    let response =
        match crate::orm::active_record::with_database(state.db.clone(), handler(context)).await {
            Ok(response) => {
                trace::end_span(controller_span);
                response
            }
            Err(error) => {
                trace::end_span(controller_span);
                trace::controller_failed(controller_span);
                server::error_response(&error, format, state.config.show_exceptions)
            }
        };
    #[cfg(feature = "auth")]
    let mut response = response;

    // A resume rotates the remember token. The browser must receive the new
    // value here, because the old one is already deleted.
    #[cfg(feature = "auth")]
    if let (Some(raw), Some(auth)) = (
        renewed_remember,
        state
            .auths
            .get(iron_auth_core::DEFAULT_SCOPE)
            .map(Arc::as_ref),
    ) {
        let name = auth.remember_cookie_name();
        let already_set = response
            .headers
            .get_all("set-cookie")
            .into_iter()
            .any(|header| {
                header
                    .split_once('=')
                    .is_some_and(|(key, _)| key.trim() == name)
            });
        if !already_set {
            let cookie = auth.inner.core.remember_cookie(&raw).to_set_cookie();
            response.headers.append("set-cookie", cookie);
        }
    }

    if log.is_enabled() {
        log.completed(method, path, response.status, started.elapsed());
    }
    server::to_response(response)
}

/// Check the remember cookie and resume its account, returning the user to
/// preload and the replacement remember token to set.
#[cfg(feature = "auth")]
async fn resume_remember(
    auth: &crate::auth::Auth,
    raw: &str,
    session: &mut crate::session::Session,
) -> (
    Option<Option<Box<crate::auth::PublicUser>>>,
    Option<Box<str>>,
) {
    match auth.current_user(session).await {
        Ok(Some(user)) => (Some(Some(Box::new(user))), None),
        _ => match auth.resume(raw, session).await {
            Ok(Some(resumed)) => (
                Some(Some(Box::new(resumed.user))),
                Some(resumed.remember_token.into_boxed_str()),
            ),
            Ok(None) => (Some(None), None),
            Err(_) => (None, None),
        },
    }
}

async fn into_iron_response(response: axum::response::Response) -> Response {
    let status =
        Status::from_u16(response.status().as_u16()).unwrap_or(Status::INTERNAL_SERVER_ERROR);
    let headers = crate::http::HeaderMap::from_axum(response.headers().clone());
    let body = axum::body::to_bytes(response.into_body(), server::MAX_BODY_BYTES)
        .await
        .unwrap_or_default();
    let mut iron = Response::new(status);
    iron.headers = headers;
    iron.body = body;
    iron
}

/// Render one health report as an axum JSON response.
fn health_response(report: iron_health::Report) -> axum::response::Response {
    use axum::response::IntoResponse;

    let status = axum::http::StatusCode::from_u16(report.http_status())
        .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    (
        status,
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        report.to_json(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Environment;
    use crate::controller::{Controller, Filter};
    use crate::prelude::json;
    use crate::router::Constraint;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn an_empty_request_has_empty_params_without_a_parse() {
        let (params, multipart) = request_params(&Request::get("/")).unwrap();
        assert!(params.is_empty());
        assert!(multipart.is_none());
    }

    /// The no-driver build must refuse a SQLite configuration at startup, not
    /// silently fall back to another adapter.
    #[cfg(not(feature = "sqlite"))]
    #[test]
    fn sqlite_config_without_the_feature_is_an_error() {
        let config = Config::new("test").with_sqlite_database("db/development.sqlite3");
        let error = match AppServices::new(config) {
            Ok(_) => panic!("a sqlite configuration must fail without the sqlite feature"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("sqlite"), "unexpected error: {error}");
    }

    struct Home {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Home {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            self.ctx.assign("title", json!("Home"));
            self.ctx.render()
        }

        async fn show(&mut self) -> Result<Response> {
            let id = self.ctx.id()?;
            Ok(Response::text(format!("id={id}")))
        }

        async fn create(&mut self) -> Result<Response> {
            self.ctx.flash_mut().notice("Created");
            Ok(self.ctx.redirect_to("/"))
        }
    }

    /// A resource with only the actions `resources` needs to dispatch the
    /// POST member route.
    struct Widget {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Widget {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            Ok(Response::text("index"))
        }

        async fn show(&mut self) -> Result<Response> {
            Ok(Response::text(format!("show {}", self.ctx.id()?)))
        }

        async fn update(&mut self) -> Result<Response> {
            Ok(Response::text("updated"))
        }

        async fn destroy(&mut self) -> Result<Response> {
            Ok(Response::text("destroyed"))
        }
    }

    /// Set by the constrained action, so a 404 can prove it never ran.
    static GUARDED_RAN: AtomicBool = AtomicBool::new(false);

    struct Guarded {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Guarded {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            GUARDED_RAN.store(true, Ordering::SeqCst);
            Ok(Response::text(format!(
                "{}:{}",
                self.ctx.string("id"),
                self.ctx.string("mode")
            )))
        }
    }

    struct Free {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Free {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            Ok(Response::text(self.ctx.string("id")))
        }
    }

    struct Prefs {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Prefs {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            Ok(Response::text(self.ctx.string("format")))
        }
    }

    struct Files {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Files {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            Ok(Response::text(self.ctx.string("path")))
        }
    }

    /// Set by `Payload`, so a 413 can prove the action never ran.
    static PAYLOAD_RAN: AtomicBool = AtomicBool::new(false);

    struct Payload {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Payload {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            PAYLOAD_RAN.store(true, Ordering::SeqCst);
            Ok(Response::text("payload accepted"))
        }
    }

    /// A payload controller with no shared flag, for tests that run beside
    /// `Payload` and must not race its static.
    struct QuietPayload {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for QuietPayload {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            Ok(Response::text("accepted"))
        }
    }

    /// Set after the action's sleep, so a timeout can prove it was dropped.
    static TIMED_OUT_AFTER: AtomicBool = AtomicBool::new(false);

    struct Sleepy {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Sleepy {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
            TIMED_OUT_AFTER.store(true, Ordering::SeqCst);
            Ok(Response::text("late"))
        }
    }

    struct Quick {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Quick {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            Ok(Response::text("quick"))
        }
    }

    struct Fixed {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Fixed {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            Ok(Response::text("static"))
        }
    }

    struct Streamed {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Streamed {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            if !self.ctx.request.body.is_empty() {
                return Err(Error::internal("a streaming route buffered its body"));
            }
            let Some(mut body) = self.ctx.take_body_stream() else {
                return Err(Error::internal("the route did not stream its body"));
            };
            let mut total = 0;
            while let Some(chunk) = body.next_chunk().await {
                total += chunk?.len();
            }
            Ok(Response::text(format!(
                "{}:{total}",
                self.ctx.string("name")
            )))
        }
    }

    struct UploadPost {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for UploadPost {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            if !self.ctx.request.body.is_empty() {
                return Err(Error::internal("a streaming route buffered its body"));
            }
            let Some(mut body) = self.ctx.take_body_stream() else {
                return Err(Error::internal("the route did not stream its body"));
            };
            let mut total = 0;
            while let Some(chunk) = body.next_chunk().await {
                total += chunk?.len();
            }
            Ok(Response::text(total.to_string()))
        }
    }

    struct TokenPage {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for TokenPage {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            Ok(Response::text(self.ctx.csrf_token().to_string()))
        }
    }

    fn views_fixture() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("iron-app-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join("layouts")).unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::write(
            root.join("layouts/application.html.erb"),
            "<html><body><% if flash.notice %><p><%= flash.notice %></p><% end %><%= yield %></body></html>",
        )
        .unwrap();
        std::fs::write(root.join("home/index.html.erb"), "<h1><%= @title %></h1>").unwrap();
        root
    }

    fn app() -> Application {
        let views = views_fixture();
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(&views)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().root::<Home>("index");
        app.routes().get_named::<Home>("/pages/:id", "show", "page");
        app.routes().post::<Home>("/pages", "create");
        app
    }

    struct Audited {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Audited {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            self.ctx.record_audit_with_changes(
                "user:7",
                "create",
                "post:3",
                vec![crate::audit::Change::added("title", json!("Hello")).unwrap()],
            )?;
            Ok(Response::text("created"))
        }
    }

    struct BadAudit {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for BadAudit {
        crate::controller_context!();

        async fn show(&mut self) -> Result<Response> {
            self.ctx.record_audit("", "create", "post:3")?;
            Ok(Response::text("unreachable"))
        }
    }

    #[tokio::test]
    async fn a_real_request_records_an_audit_event() {
        let config = Config::new("audit")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.post::<Audited>("/posts", "create");
        app.get::<BadAudit>("/bad-audit", "show");

        let before = crate::time::now_millis();
        let created = app
            .call(Request::post("/posts").header("x-request-id", "req-42"))
            .await;
        let after = crate::time::now_millis();
        assert_eq!(created.status, Status::OK);
        assert_eq!(created.body_string(), "created");

        let events = app.audit().events().unwrap();
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.id, 1);
        assert_eq!(event.actor, "user:7");
        assert_eq!(event.action, "create");
        assert_eq!(event.subject, "post:3");
        assert_eq!(event.request_id.as_deref(), Some("req-42"));
        assert!(event.timestamp_ms >= before && event.timestamp_ms <= after);
        assert_eq!(event.changes.len(), 1);
        assert_eq!(event.changes[0].field, "title");
        assert_eq!(event.changes[0].after, Some(json!("Hello")));

        let empty_id = app
            .call(Request::post("/posts").header("x-request-id", ""))
            .await;
        assert_eq!(empty_id.status, Status::OK);
        let events = app.audit().events().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].id, 2);
        assert_eq!(events[1].request_id, None);

        let invalid = app.call(Request::get("/bad-audit")).await;
        assert_eq!(invalid.status, Status::INTERNAL_SERVER_ERROR);
        assert_eq!(app.audit().events().unwrap().len(), 2);

        let services = app.services();
        drop(app);
        let mut next = Application::from_services(services);
        next.post::<Audited>("/posts", "create");
        let third = next.call(Request::post("/posts")).await;
        assert_eq!(third.status, Status::OK);
        let events = next.audit().events().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[2].id, 3);
        assert_eq!(events[2].actor, "user:7");
        assert_eq!(next.services().audit.events().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn health_endpoints_report_liveness_and_readiness() {
        let mut app = Application::new("health");
        app.health()
            .register_live("process", iron_health::CheckResult::healthy)
            .unwrap();
        app.health()
            .register("database", iron_health::CheckResult::healthy)
            .unwrap();
        app.mount_health();

        let live = app.call(Request::get("/health")).await;
        assert_eq!(live.status, Status::OK);
        assert_eq!(live.headers.get("content-type"), Some("application/json"));
        assert!(live.body_string().contains("\"status\":\"healthy\""));

        let ready = app.call(Request::get("/ready")).await;
        assert_eq!(ready.status, Status::OK);
        assert!(ready.body_string().contains("\"database\""));

        app.health().remove("database");
        app.health()
            .register("database", || {
                iron_health::CheckResult::degraded("replica lag")
            })
            .unwrap();
        let degraded = app.call(Request::get("/ready")).await;
        assert_eq!(degraded.status, Status::SERVICE_UNAVAILABLE);
        assert!(degraded.body_string().contains("replica lag"));

        app.health().remove("process");
        app.health()
            .register_live("process", || {
                iron_health::CheckResult::degraded("event loop stalled")
            })
            .unwrap();
        let degraded_live = app.call(Request::get("/health")).await;
        assert_eq!(degraded_live.status, Status::SERVICE_UNAVAILABLE);
        assert!(degraded_live.body_string().contains("event loop stalled"));
    }

    #[tokio::test]
    async fn services_returns_only_host_owned_migrations() {
        fn host_migration(schema: &mut crate::orm::Schema) {
            schema.create_table("host_owned", |table| {
                table.text("name");
            });
        }
        fn worker_migration(schema: &mut crate::orm::Schema) {
            schema.create_table("worker_owned", |table| {
                table.text("name");
            });
        }

        let mut services = AppServices::new(Config::new("test")).unwrap();
        services.migrations.push(Migration::new(
            "20261207000001",
            "host_migration",
            host_migration,
        ));
        let mut app = Application::from_services(services);
        app.add_migrations([Migration::new(
            "20261207000002",
            "worker_migration",
            worker_migration,
        )]);

        assert_eq!(app.migrations().len(), 2);
        let host_services = app.services();
        assert_eq!(host_services.migrations.len(), 1);
        assert_eq!(host_services.migrations[0].name, "host_migration");
    }

    #[tokio::test]
    async fn from_services_keeps_host_owned_migrations() {
        fn create_widgets(schema: &mut crate::orm::Schema) {
            schema.create_table("widgets", |table| {
                table.text("name");
            });
        }

        let mut services = AppServices::new(Config::new("test")).unwrap();
        services.migrations.push(Migration::new(
            "20261207000000",
            "create_widgets",
            create_widgets,
        ));
        let app = Application::from_services(services);

        assert_eq!(app.services().migrations.len(), 1);
        assert_eq!(
            app.migrate().await.unwrap(),
            vec!["20261207000000".to_string()]
        );
        assert!(app
            .database()
            .tables()
            .await
            .unwrap()
            .contains(&"widgets".to_string()));
    }

    #[tokio::test]
    async fn a_plain_get_does_not_mint_a_session() {
        struct Plain {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for Plain {
            crate::controller_context!();

            async fn index(&mut self) -> Result<Response> {
                Ok(Response::text("ok"))
            }
        }

        let config = Config::new("test")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().root::<Plain>("index");

        let response = app.call(Request::get("/")).await;
        assert_eq!(response.status, Status::OK);
        assert!(response.cookie(app.sessions().cookie_name()).is_none());
        assert_eq!(app.sessions().len(), 0);
    }

    #[tokio::test]
    async fn serves_a_rendered_page_with_its_layout() {
        let app = app();
        let response = app.call(Request::get("/")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(
            response.body_string(),
            "<html><body><h1>Home</h1></body></html>"
        );
        assert_eq!(response.content_type(), Some("text/html; charset=utf-8"));
    }

    #[tokio::test]
    async fn a_streamed_action_reaches_the_client_as_one_body() {
        struct Streaming {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for Streaming {
            crate::controller_context!();

            async fn index(&mut self) -> Result<Response> {
                let chunks =
                    futures_util::stream::iter(vec![Ok(b"one".to_vec()), Ok(b"two".to_vec())]);
                Ok(self
                    .ctx
                    .stream(chunks)
                    .with_header("content-type", "text/plain; charset=utf-8"))
            }
        }

        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().root::<Streaming>("index");

        // `Application::call` buffers an axum body, exactly as the in-process
        // test client always has; `server::to_response` is the streaming
        // seam the test in that module exercises directly.
        let response = app.call(Request::get("/")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "onetwo");
        assert_eq!(response.content_type(), Some("text/plain; charset=utf-8"));
    }

    #[tokio::test]
    async fn a_streaming_route_reads_the_body_without_parsing_it_into_params() {
        let mut app = app();
        app.routes().stream_bodies(|routes| {
            routes.get::<Streamed>("/upload", "show");
        });

        // GET avoids CSRF; the form body must not become a param. Only the
        // query string is parsed, and the action reads all nine body bytes.
        let response = app
            .call(Request::get("/upload?name=query").form("name=body"))
            .await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "query:9");
    }

    #[tokio::test]
    async fn a_streaming_route_enforces_its_cap_as_chunks_arrive() {
        let mut app = app();
        app.routes()
            .limits(std::time::Duration::from_secs(5), 5, |routes| {
                routes.stream_bodies(|routes| {
                    routes.get::<Streamed>("/upload", "show");
                });
            });

        let response = app.call(Request::get("/upload").body(vec![b'x'; 6])).await;
        assert_eq!(response.status.code(), 413);
    }

    #[tokio::test]
    async fn a_streaming_post_accepts_the_csrf_header_and_refuses_a_missing_token() {
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture());
        let mut app = Application::with_config(config).unwrap();
        app.routes().get::<TokenPage>("/token", "index");
        app.routes().stream_bodies(|routes| {
            routes.post::<UploadPost>("/upload", "create");
        });

        let page = app.call(Request::get("/token")).await;
        let token = page.body_string();
        let cookie = page.cookie("_iron_test_session").expect("session cookie");
        let accepted = app
            .call(
                Request::post("/upload")
                    .header("cookie", format!("_iron_test_session={cookie}"))
                    .header("x-csrf-token", &token)
                    .body(vec![1; 7]),
            )
            .await;
        assert_eq!(accepted.status, Status::OK);
        assert_eq!(accepted.body_string(), "7");

        let refused = app
            .call(
                Request::post("/upload")
                    .header("cookie", format!("_iron_test_session={cookie}"))
                    .body(vec![1; 7]),
            )
            .await;
        assert_eq!(refused.status, Status::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn a_streaming_upload_crosses_a_real_socket() {
        let mut app = app();
        app.routes().stream_bodies(|routes| {
            routes.post::<UploadPost>("/upload", "create");
        });

        let (status, _headers, body) = over_a_socket(
            &app,
            "POST /upload HTTP/1.1\r\nHost: localhost\r\nContent-Length: 7\r\nConnection: close\r\n\r\n1234567",
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body, b"7");
    }

    #[tokio::test]
    async fn a_streaming_upload_cap_is_a_413_over_a_socket() {
        let mut app = app();
        app.routes()
            .limits(std::time::Duration::from_secs(5), 5, |routes| {
                routes.stream_bodies(|routes| {
                    routes.post::<UploadPost>("/upload", "create");
                });
            });

        let (status, _headers, _body) = over_a_socket(
            &app,
            "POST /upload HTTP/1.1\r\nHost: localhost\r\nContent-Length: 6\r\nConnection: close\r\n\r\n123456",
        )
        .await;
        assert_eq!(status, 413);
    }

    #[tokio::test]
    async fn server_sent_events_reach_the_client_with_the_stream_headers() {
        struct Live {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for Live {
            crate::controller_context!();

            async fn index(&mut self) -> Result<Response> {
                Ok(self.ctx.sse(futures_util::stream::iter(vec![
                    crate::sse::SseEvent::data("one").event("update").id("1"),
                    crate::sse::SseEvent::comment("keep-alive"),
                ])))
            }
        }

        let mut app = Application::new("test");
        app.routes().root::<Live>("index");
        let response = app.call(Request::get("/")).await;

        assert_eq!(response.status, Status::OK);
        assert_eq!(
            response.content_type(),
            Some("text/event-stream; charset=utf-8")
        );
        assert_eq!(response.headers.get("cache-control"), Some("no-cache"));
        assert_eq!(
            response.body_string(),
            "event: update\nid: 1\ndata: one\n\n: keep-alive\n\n"
        );

        // `Application::call` buffers the stream. A real socket is the only
        // place that proves the chunks leave in order and are not collected
        // into one body with a content length.
        let raw = "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
        let (status, headers, body) =
            tokio::time::timeout(std::time::Duration::from_secs(5), over_a_socket(&app, raw))
                .await
                .expect("the finite SSE stream closes the socket");
        assert_eq!(status, Status::OK.code());
        assert_eq!(
            headers
                .iter()
                .find(|(name, _)| name == "content-type")
                .map(|(_, value)| value.as_str()),
            Some("text/event-stream; charset=utf-8")
        );
        assert!(!headers.iter().any(|(name, _)| name == "content-length"));
        let wire = String::from_utf8_lossy(&body);
        assert!(wire.contains("event: update\nid: 1\ndata: one\n\n"));
        assert!(wire.contains(": keep-alive\n\n"));
    }

    #[tokio::test]
    async fn cors_is_opt_in_and_covers_framework_routes() {
        struct Ping {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for Ping {
            crate::controller_context!();

            async fn index(&mut self) -> Result<Response> {
                Ok(Response::text("pong"))
            }
        }

        let mut app = Application::new("test");
        app.routes().root::<Ping>("index");

        let before = app
            .call(Request::get("/").header("origin", "https://app.test"))
            .await;
        assert!(!before.headers.contains("access-control-allow-origin"));

        app.cors(Cors::new().allow_origin("https://app.test"))
            .unwrap();
        let after = app
            .call(Request::get("/").header("origin", "https://app.test"))
            .await;
        assert_eq!(
            after.headers.get("access-control-allow-origin"),
            Some("https://app.test")
        );
        assert_eq!(after.body_string(), "pong");

        // The policy wraps the fallback as well as matched routes.
        let missing = app
            .call(Request::get("/missing").header("origin", "https://app.test"))
            .await;
        assert_eq!(missing.status, Status::NOT_FOUND);
        assert_eq!(
            missing.headers.get("access-control-allow-origin"),
            Some("https://app.test")
        );

        // A preflight is answered before the route table and before CSRF.
        let preflight = app
            .call(
                Request::new(Method::Options, "/")
                    .header("origin", "https://app.test")
                    .header("access-control-request-method", "GET"),
            )
            .await;
        assert_eq!(preflight.status, Status::NO_CONTENT);
        assert_eq!(
            preflight.headers.get("access-control-allow-origin"),
            Some("https://app.test")
        );
        assert!(preflight
            .headers
            .get("access-control-allow-methods")
            .expect("preflight lists methods")
            .contains("GET"));
    }

    #[tokio::test]
    async fn negotiated_formats_and_errors_reach_the_router() {
        struct Formats {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for Formats {
            crate::controller_context!();

            async fn index(&mut self) -> Result<Response> {
                let format = self.ctx.format();
                match format {
                    Format::Html => Ok(Response::html("html")),
                    Format::Json => Response::json(&json!({"format": "json"})),
                    Format::Xml => self.ctx.render_xml(&json!({"format": "xml"})),
                    Format::Text => self.ctx.render_text("text"),
                }
            }
        }

        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().root::<Formats>("index");

        let html = app.call(Request::get("/")).await;
        assert_eq!(html.body_string(), "html");

        let json = app
            .call(Request::get("/").header("accept", "application/json"))
            .await;
        assert_eq!(json.content_type(), Some("application/json; charset=utf-8"));
        assert_eq!(json.body_string(), r#"{"format":"json"}"#);

        let xml = app
            .call(Request::get("/").header("accept", "application/xml"))
            .await;
        assert_eq!(xml.content_type(), Some("application/xml; charset=utf-8"));
        assert_eq!(
            xml.body_string(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><value><format>xml</format></value>"
        );

        let text = app
            .call(Request::get("/").header("accept", "text/plain"))
            .await;
        assert_eq!(text.content_type(), Some("text/plain; charset=utf-8"));
        assert_eq!(text.body_string(), "text");

        // A route that does not exist answers in the negotiated format too,
        // through the router's fallback.
        let xml_miss = app
            .call(Request::get("/nope").header("accept", "application/xml"))
            .await;
        assert_eq!(xml_miss.status, Status::NOT_FOUND);
        assert_eq!(
            xml_miss.content_type(),
            Some("application/xml; charset=utf-8")
        );

        let text_miss = app
            .call(Request::get("/nope").header("accept", "text/plain"))
            .await;
        assert_eq!(text_miss.status, Status::NOT_FOUND);
        assert_eq!(text_miss.content_type(), Some("text/plain; charset=utf-8"));
    }

    #[tokio::test]
    async fn path_parameters_are_extracted() {
        let app = app();
        let response = app.call(Request::get("/pages/42")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "id=42");
    }

    #[tokio::test]
    async fn a_constrained_segment_that_does_not_match_is_a_404_before_the_action() {
        GUARDED_RAN.store(false, Ordering::SeqCst);
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes()
            .constrain(&[("id", Constraint::Integer)], |routes| {
                routes.get_with_defaults::<Guarded>("/guarded/:id", "show", &[("mode", "strict")]);
            });
        // A route outside the constraint block stays unconstrained.
        app.routes().get::<Free>("/free/:id", "show");

        let matched = app.call(Request::get("/guarded/12")).await;
        assert_eq!(matched.status, Status::OK);
        assert_eq!(matched.body_string(), "12:strict");
        assert!(GUARDED_RAN.load(Ordering::SeqCst));

        GUARDED_RAN.store(false, Ordering::SeqCst);
        let missed = app.call(Request::get("/guarded/abc")).await;
        assert_eq!(missed.status, Status::NOT_FOUND);
        assert!(!GUARDED_RAN.load(Ordering::SeqCst));
        assert!(!missed.body_string().contains("abc:strict"));

        // The constraint did not leak to the other route.
        let free = app.call(Request::get("/free/abc")).await;
        assert_eq!(free.status, Status::OK);
        assert_eq!(free.body_string(), "abc");
    }

    #[tokio::test]
    async fn route_defaults_fill_only_missing_parameters() {
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes()
            .get_with_defaults::<Prefs>("/format", "show", &[("format", "json")]);
        app.routes()
            .get_with_defaults::<Prefs>("/format/:format", "show", &[("format", "json")]);
        app.routes().get::<Prefs>("/plain", "show");

        let defaulted = app.call(Request::get("/format")).await;
        assert_eq!(defaulted.body_string(), "json");

        // A query string of the same name wins, empty included.
        let query = app.call(Request::get("/format?format=csv")).await;
        assert_eq!(query.body_string(), "csv");
        let empty = app.call(Request::get("/format?format=")).await;
        assert_eq!(empty.body_string(), "");

        // A path segment wins too.
        let path = app.call(Request::get("/format/xml")).await;
        assert_eq!(path.body_string(), "xml");

        // A route without defaults gets none.
        let plain = app.call(Request::get("/plain")).await;
        assert_eq!(plain.body_string(), "");
    }

    #[tokio::test]
    async fn a_wildcard_route_reaches_the_action_with_its_tail() {
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().get::<Files>("/files/*path", "show");
        // A static route beats a dynamic one, including a catch-all; that
        // priority is axum's, and the point of building on it.
        app.routes().get::<Fixed>("/files/new", "show");

        let tail = app.call(Request::get("/files/a/b")).await;
        assert_eq!(tail.status, Status::OK);
        assert_eq!(tail.body_string(), "a/b");

        let static_route = app.call(Request::get("/files/new")).await;
        assert_eq!(static_route.status, Status::OK);
        assert_eq!(static_route.body_string(), "static");
    }

    #[tokio::test]
    async fn unmatched_paths_are_404s() {
        let app = app();
        let response = app.call(Request::get("/nope")).await;
        assert_eq!(response.status, Status::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_namespaced_resource_dispatches_through_its_prefixed_route() {
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().namespace("admin", |routes| {
            routes.resources::<Widget>("widgets");
        });

        // The handler is keyed by `admin/widgets`, which is also the view
        // directory and the log label.
        let index = app.call(Request::get("/admin/widgets")).await;
        assert_eq!(index.status, Status::OK);
        assert_eq!(index.body_string(), "index");

        let show = app.call(Request::get("/admin/widgets/7")).await;
        assert_eq!(show.status, Status::OK);
        assert_eq!(show.body_string(), "show 7");
    }

    #[tokio::test]
    async fn resources_answer_post_on_the_member_path_with_update_and_delete() {
        // `resources` registers one POST member route for HTML forms; the
        // method override picks update or destroy, so a generated app needs
        // no second POST route (a duplicate would panic when axum builds).
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().resources::<Widget>("widgets");

        let update = app.call(Request::post("/widgets/1")).await;
        assert_eq!(update.status, Status::OK);
        assert_eq!(update.body_string(), "updated");

        let destroy = app
            .call(Request::post("/widgets/1").form("_method=delete"))
            .await;
        assert_eq!(destroy.status, Status::OK);
        assert_eq!(destroy.body_string(), "destroyed");
    }

    #[tokio::test]
    async fn static_files_answer_conditional_get_through_the_real_router() {
        let public =
            std::env::temp_dir().join(format!("iron-public-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&public).unwrap();
        std::fs::write(public.join("app.css"), "body { margin: 0 }").unwrap();

        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .with_public(&public)
            .without_csrf();
        let app = Application::with_config(config).unwrap();

        let first = app.call(Request::get("/app.css")).await;
        assert_eq!(first.status, Status::OK);
        let etag = first
            .headers
            .get("etag")
            .expect("static answers carry an etag")
            .to_string();

        // The router's fallback must pass the request's validators through.
        let fresh = app
            .call(Request::get("/app.css").header("if-none-match", etag))
            .await;
        assert_eq!(fresh.status, Status::NOT_MODIFIED);
        assert!(fresh.body.is_empty());

        let head = app.call(Request::head("/app.css")).await;
        assert_eq!(head.status, Status::OK);
        assert!(head.body.is_empty());
    }

    #[tokio::test]
    async fn wrong_method_is_405() {
        let app = app();
        let response = app.call(Request::delete("/pages/1")).await;
        assert_eq!(response.status, Status::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn redirects_persist_flash_through_the_session_cookie() {
        let app = app();
        let response = app.call(Request::post("/pages")).await;
        assert_eq!(response.status, Status::FOUND);
        assert_eq!(response.location(), Some("/"));
        let cookie = response
            .cookie("_iron_test_session")
            .expect("session cookie");
        assert!(!cookie.is_empty());

        let follow = app
            .call(Request::get("/").header("cookie", format!("_iron_test_session={cookie}")))
            .await;
        assert!(follow.body_string().contains("Created"));
    }

    #[tokio::test]
    async fn a_rendered_button_form_deletes_through_the_router() {
        // The engine test proves the token reaches the markup and the router
        // test proves `_method` reaches `destroy`; this is the seam between
        // them: the form the engine renders, submitted, does the delete.
        struct Pages {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for Pages {
            crate::controller_context!();

            async fn index(&mut self) -> Result<Response> {
                self.ctx.render()
            }

            async fn destroy(&mut self) -> Result<Response> {
                let id = self.ctx.id()?;
                Ok(Response::text(format!("deleted {id}")))
            }
        }

        let views = views_fixture();
        std::fs::create_dir_all(views.join("pages")).unwrap();
        std::fs::write(
            views.join("pages/index.html.erb"),
            "<%- button_to(\"Delete\", \"/pages/1\", \"delete\") %>",
        )
        .unwrap();

        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(&views);
        let mut app = Application::with_config(config).unwrap();
        app.routes().resources::<Pages>("pages");

        // The index renders the button as a form carrying the session's token.
        let page = app.call(Request::get("/pages")).await;
        assert_eq!(page.status, Status::OK);
        let body = page.body_string();
        assert!(body.contains("name=\"_method\" value=\"delete\""), "{body}");
        let token = body
            .split("name=\"authenticity_token\" value=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("an authenticity token in the form")
            .to_string();
        let cookie = page.cookie("_iron_test_session").expect("session cookie");

        // Submitting that form reaches `destroy` through the method override.
        let form = format!("_method=delete&authenticity_token={token}");
        let deleted = app
            .call(
                Request::post("/pages/1")
                    .header("cookie", format!("_iron_test_session={cookie}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(form),
            )
            .await;
        assert_eq!(deleted.status, Status::OK);
        assert_eq!(deleted.body_string(), "deleted 1");

        // Without the token, the same submission is refused.
        let refused = app
            .call(
                Request::post("/pages/1")
                    .header("cookie", format!("_iron_test_session={cookie}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body("_method=delete"),
            )
            .await;
        assert_eq!(refused.status, Status::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn routes_listing_is_readable() {
        let app = app();
        let listing = app.routes_listing();
        assert!(listing.contains("GET"));
        assert!(listing.contains("/pages/:id"));
        assert!(listing.contains("routes for test"));
    }

    #[test]
    fn route_shortcuts_forward_to_the_router() {
        let mut app = Application::new("shortcuts");
        app.root::<Home>("index")
            .resources::<Home>("posts")
            .resources_only::<Home>("drafts", &["index"])
            .resources_except::<Home>("archives", &["destroy"])
            .member::<Home>("posts", "preview", "show")
            .collection::<Home>("posts", "search", "index")
            .get::<Home>("/about", "index")
            .get_named::<Home>("/health", "index", "health")
            .post::<Home>("/publish", "create")
            .put::<Home>("/replace", "index")
            .patch::<Home>("/amend", "index")
            .delete::<Home>("/remove", "index")
            .redirect("/old", "/new");

        let listing = app.route_table().listing();
        for expected in [
            ("", "GET", "/"),
            ("posts", "GET", "/posts"),
            ("drafts", "GET", "/drafts"),
            ("archives", "GET", "/archives"),
            ("show_post", "GET", "/posts/:id/preview"),
            ("index_posts", "GET", "/posts/search"),
            ("", "GET", "/about"),
            ("health", "GET", "/health"),
            ("", "POST", "/publish"),
            ("", "PUT", "/replace"),
            ("", "PATCH", "/amend"),
            ("", "DELETE", "/remove"),
        ] {
            assert!(
                listing.iter().any(|(helper, method, path)| {
                    helper == expected.0 && method == expected.1 && path == expected.2
                }),
                "missing {expected:?}"
            );
        }
        assert!(!listing
            .iter()
            .any(|(_, method, path)| method == "DELETE" && path == "/archives/:id"));
        assert!(!listing.iter().any(|(helper, _, _)| helper == "new_draft"));
        assert!(listing
            .iter()
            .any(|(_, method, path)| method == "GET" && path == "/old"));
    }

    #[tokio::test]
    async fn filters_can_require_authentication() {
        struct Locked {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for Locked {
            crate::controller_context!();
            fn filters(&self) -> Vec<Filter> {
                vec![Filter::new("auth")]
            }
            async fn run_filter(&mut self, name: &str) -> Result<()> {
                if name == "auth" && self.ctx.session().get("user_id").is_none() {
                    return Err(Error::unauthorized("sign in first"));
                }
                Ok(())
            }
            async fn index(&mut self) -> Result<Response> {
                Ok(Response::text("secret"))
            }
        }

        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().root::<Locked>("index");

        let response = app.call(Request::get("/")).await;
        assert_eq!(response.status, Status::UNAUTHORIZED);
        assert!(!response.body_string().contains("secret"));
    }

    #[tokio::test]
    async fn json_clients_get_json_errors() {
        let app = app();
        let response = app
            .call(Request::get("/nope").header("accept", "application/json"))
            .await;
        assert_eq!(response.status, Status::NOT_FOUND);
        assert_eq!(
            response.content_type(),
            Some("application/json; charset=utf-8")
        );
        let body: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(body["status"], 404);
    }

    fn limited_app(max_body_bytes: usize, request_timeout: std::time::Duration) -> Application {
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .with_max_body_bytes(max_body_bytes)
            .with_request_timeout(request_timeout)
            .without_csrf();
        Application::with_config(config).unwrap()
    }

    #[tokio::test]
    async fn a_body_over_the_cap_is_413_and_never_reaches_the_action() {
        PAYLOAD_RAN.store(false, Ordering::SeqCst);
        let mut app = limited_app(8, std::time::Duration::from_secs(30));
        app.routes().post::<Payload>("/payloads", "create");

        let over = app.call(Request::post("/payloads").form("123456789")).await;
        assert_eq!(over.status, Status::PAYLOAD_TOO_LARGE);
        assert!(
            !PAYLOAD_RAN.load(Ordering::SeqCst),
            "the action did not run"
        );

        // Exactly at the cap is allowed: the cap is a maximum, not a bound
        // one byte below it.
        let at = app.call(Request::post("/payloads").form("12345678")).await;
        assert_eq!(at.status, Status::OK);
        assert_eq!(at.body_string(), "payload accepted");
        assert!(PAYLOAD_RAN.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn over_cap_json_gets_a_json_413() {
        let mut app = limited_app(8, std::time::Duration::from_secs(30));
        app.routes().post::<Payload>("/payloads", "create");

        let response = app
            .call(Request::post("/payloads").json("{\"data\":\"1234\"}"))
            .await;
        assert_eq!(response.status, Status::PAYLOAD_TOO_LARGE);
        assert_eq!(
            response.content_type(),
            Some("application/json; charset=utf-8")
        );
        let body: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(body["status"], 413);
    }

    #[tokio::test]
    async fn a_fallback_body_over_the_cap_is_413_too() {
        // The static/404 fallback is a request edge like any route: a body
        // cap that applied only to matched routes would be a way around it.
        let app = limited_app(8, std::time::Duration::from_secs(30));
        let response = app
            .call(Request::post("/does-not-exist").form("123456789"))
            .await;
        assert_eq!(response.status, Status::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn the_test_router_is_reused_and_a_late_route_is_visible() {
        let mut app = Application::new("test");
        let missing = app.call(Request::get("/missing")).await;
        assert_eq!(missing.status, Status::NOT_FOUND);

        // The first call cached a router. A builder change must invalidate it,
        // or this route would still answer 404.
        app.redirect("/later", "/target");
        let later = app.call(Request::get("/later")).await;
        assert_eq!(later.status, Status::FOUND);
    }

    #[tokio::test]
    async fn swapping_the_route_table_changes_routes_in_a_built_router() {
        let mut first = Application::new("test");
        first.routes().get::<Quick>("/keep", "show");
        first.routes().get::<Quick>("/gone", "show");
        let keep = first.call(Request::get("/keep")).await;
        assert_eq!(keep.status, Status::OK);
        assert_eq!(keep.body_string(), "quick");

        let mut next = Application::new("test");
        next.routes().get::<Fixed>("/keep", "show");
        next.routes().get::<Quick>("/added", "show");

        // The first app has already cached its axum router. Swapping the table
        // changes what that same router dispatches without a rebuild.
        first.swap_route_table(next.route_table());

        let changed = first.call(Request::get("/keep")).await;
        assert_eq!(changed.status, Status::OK);
        assert_eq!(changed.body_string(), "static");

        let added = first.call(Request::get("/added")).await;
        assert_eq!(added.status, Status::OK);
        assert_eq!(added.body_string(), "quick");

        let gone = first.call(Request::get("/gone")).await;
        assert_eq!(gone.status, Status::NOT_FOUND);

        let wrong_method = first.call(Request::post("/added")).await;
        assert_eq!(wrong_method.status, Status::METHOD_NOT_ALLOWED);
        assert_eq!(wrong_method.headers.get("allow"), Some("GET,HEAD"));
    }

    #[tokio::test]
    async fn swapping_the_route_table_drops_the_old_table_and_serves_the_new_one() {
        let first = Application::new("test");
        let old_alive = {
            let mut router = Router::new();
            router.redirect("/old", "/gone");
            let handler = router.handler("__redirect:/old").expect("redirect handler");
            let old_alive = Arc::downgrade(&handler);
            drop(handler);
            first.swap_route_table(router.table());
            old_alive
        };
        // The first call builds and caches the axum router on the old table.
        let old = first.call(Request::get("/old")).await;
        assert_eq!(old.status, Status::FOUND);
        assert!(old_alive.upgrade().is_some(), "the old table is live");

        let mut next = Application::new("test");
        next.redirect("/newer", "/new");
        first.swap_route_table(next.route_table());
        assert!(
            old_alive.upgrade().is_none(),
            "the old route table must drop after the swap"
        );

        let added = first.call(Request::get("/newer")).await;
        assert_eq!(added.status, Status::FOUND);
        let gone = first.call(Request::get("/old")).await;
        assert_eq!(gone.status, Status::NOT_FOUND);
    }

    #[tokio::test]
    async fn route_data_serves_new_routes_drops_old_ones_and_rejects_bad_data() {
        let mut app = Application::new("route-data");
        app.register_controller::<Quick>();
        app.apply_routes_data("get /old Quick show\n")
            .expect("initial route data");

        // The first call builds and caches the axum router on the old table.
        let old = app.call(Request::get("/old")).await;
        assert_eq!(old.status, Status::OK);
        assert_eq!(old.body_string(), "quick");

        let table = app
            .apply_routes_data("get /new Quick show\n")
            .expect("new route data");
        assert_eq!(table.len(), 1);
        assert!(
            app.route_table()
                .routes()
                .iter()
                .all(|route| route.pattern != "/old"),
            "the old route must drop from the live table"
        );
        let added = app.call(Request::get("/new")).await;
        assert_eq!(added.status, Status::OK);
        assert_eq!(added.body_string(), "quick");
        let gone = app.call(Request::get("/old")).await;
        assert_eq!(gone.status, Status::NOT_FOUND);

        // A bad route file is rejected and the serving table stays unchanged.
        let unknown = app
            .apply_routes_data("get /broken MissingController show\n")
            .expect_err("unknown controller must be rejected");
        assert!(
            unknown.to_string().contains("unknown controller"),
            "{unknown}"
        );
        let duplicate = app
            .apply_routes_data("get /x Quick show\nget /x Quick show\n")
            .expect_err("duplicate route must be rejected");
        assert!(
            duplicate.to_string().contains("duplicate route"),
            "{duplicate}"
        );
        let malformed = app
            .apply_routes_data("get /x Quick\n")
            .expect_err("malformed line must be rejected");
        assert!(malformed.to_string().contains("line 1"), "{malformed}");

        let still_serving = app.call(Request::get("/new")).await;
        assert_eq!(still_serving.status, Status::OK);
        assert_eq!(still_serving.body_string(), "quick");
        assert_eq!(
            app.call(Request::get("/broken")).await.status,
            Status::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn route_data_resources_match_the_router_dsl() {
        let mut app = Application::new("route-data-resources");
        app.register_controller::<Quick>();
        let table = app
            .apply_routes_data("resources notes Quick\nredirect /old /new\n")
            .expect("resource data");
        assert_eq!(table.len(), 10);
        assert_eq!(table.pattern("notes"), Some("/notes"));
        assert_eq!(table.pattern("new_note"), Some("/notes/new"));
        assert_eq!(table.pattern("note"), Some("/notes/:id"));
        assert_eq!(table.pattern("edit_note"), Some("/notes/:id/edit"));
        let redirected = app.call(Request::get("/old")).await;
        assert_eq!(redirected.status, Status::FOUND);
    }

    #[tokio::test]
    async fn route_data_survives_later_mounts_and_config_changes() {
        let mut app = Application::new("route-data-mount");
        app.apply_routes_data("redirect /old /new\n")
            .expect("route data");
        // Mounted routers, config and other builder changes must not replace
        // the data table with the router's compiled (empty) route list.
        app.mount(axum::Router::new().route("/health", axum::routing::get(|| async { "ok" })));
        app.config_mut().log_requests = false;
        let redirected = app.call(Request::get("/old")).await;
        assert_eq!(redirected.status, Status::FOUND);
        let health = app.call(Request::get("/health")).await;
        assert_eq!(health.status, Status::OK);
    }

    #[tokio::test]
    async fn production_404s_do_not_name_the_missing_path() {
        let config = Config::new("test")
            .with_environment(Environment::Production)
            .with_views(views_fixture());
        let app = Application::with_config(config).unwrap();

        let response = app.call(Request::get("/secret-missing-path")).await;
        assert_eq!(response.status, Status::NOT_FOUND);
        assert!(!response.body_string().contains("secret-missing-path"));

        let json = app
            .call(Request::get("/secret-missing-path").header("accept", "application/json"))
            .await;
        assert_eq!(json.status, Status::NOT_FOUND);
        assert!(!json.body_string().contains("secret-missing-path"));
    }

    #[tokio::test]
    async fn an_action_past_the_deadline_is_408_and_is_dropped() {
        TIMED_OUT_AFTER.store(false, Ordering::SeqCst);
        let mut app = limited_app(8, std::time::Duration::from_millis(100));
        app.routes().get::<Sleepy>("/slow", "show");

        let response = app.call(Request::get("/slow")).await;
        assert_eq!(response.status, Status::REQUEST_TIMEOUT);
        assert!(!response.body_string().contains("late"));
        assert!(
            !TIMED_OUT_AFTER.load(Ordering::SeqCst),
            "the action was dropped"
        );
        // A timeout is not a successful login: it cannot leak a session.
        assert!(response.cookie("_iron_test_session").is_none());
    }

    #[tokio::test]
    async fn a_fast_action_is_not_affected_by_the_deadline() {
        let mut app = limited_app(8, std::time::Duration::from_millis(100));
        app.routes().get::<Quick>("/quick", "show");

        let response = app.call(Request::get("/quick")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "quick");
    }

    #[tokio::test]
    async fn a_zero_deadline_disables_the_timer() {
        TIMED_OUT_AFTER.store(false, Ordering::SeqCst);
        let mut app = limited_app(8, std::time::Duration::ZERO);
        app.routes().get::<Sleepy>("/slow", "show");

        let response = app.call(Request::get("/slow")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "late");
        assert!(TIMED_OUT_AFTER.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_route_body_cap_overrides_the_application_cap() {
        let mut app = limited_app(1024, std::time::Duration::from_secs(30));
        app.routes()
            .limits(std::time::Duration::from_secs(30), 8, |routes| {
                routes.post::<QuietPayload>("/payloads", "create");
            });
        app.routes().post::<QuietPayload>("/loose", "create");

        // The route's cap is tighter than the application's, so a body the
        // global setting would accept is refused here.
        let over = app.call(Request::post("/payloads").form("123456789")).await;
        assert_eq!(over.status, Status::PAYLOAD_TOO_LARGE);

        let at = app.call(Request::post("/payloads").form("12345678")).await;
        assert_eq!(at.status, Status::OK);

        // Outside the block the application's cap still applies.
        let loose = app.call(Request::post("/loose").form("123456789")).await;
        assert_eq!(loose.status, Status::OK);
    }

    #[tokio::test]
    async fn a_route_deadline_overrides_the_application_deadline() {
        TIMED_OUT_AFTER.store(false, Ordering::SeqCst);
        let mut app = limited_app(1024, std::time::Duration::from_secs(5));
        app.routes()
            .limits(std::time::Duration::from_millis(100), 1024, |routes| {
                routes.get::<Sleepy>("/slow", "show");
            });

        let started = Instant::now();
        let response = app.call(Request::get("/slow")).await;
        assert_eq!(response.status, Status::REQUEST_TIMEOUT);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "the route's 100ms deadline fired before the 5s one"
        );
        assert!(!TIMED_OUT_AFTER.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_nested_limits_block_restores_the_outer_values() {
        let mut app = limited_app(1024, std::time::Duration::from_secs(30));
        app.routes()
            .limits(std::time::Duration::from_secs(30), 16, |routes| {
                routes.limits(std::time::Duration::from_secs(30), 4, |routes| {
                    routes.post::<QuietPayload>("/inner", "create");
                });
                routes.post::<QuietPayload>("/outer", "create");
            });

        let inner = app.call(Request::post("/inner").form("12345")).await;
        assert_eq!(inner.status, Status::PAYLOAD_TOO_LARGE);
        let outer = app.call(Request::post("/outer").form("12345")).await;
        assert_eq!(outer.status, Status::OK);
    }

    #[tokio::test]
    async fn head_answers_like_get_without_a_body() {
        let mut app = app();
        app.routes().get::<Quick>("/quick", "show");

        let get = app.call(Request::get("/quick")).await;
        let head = app.call(Request::head("/quick")).await;

        assert_eq!(head.status, get.status);
        assert_eq!(head.body_string(), "");
        assert_eq!(get.body_string(), "quick");
        for name in ["content-type", "content-length"] {
            assert_eq!(head.headers.get(name), get.headers.get(name), "{name}");
        }
        assert_eq!(get.headers.get("content-length"), Some("5"));
    }

    /// One raw HTTP/1.1 exchange against a real `axum::serve` socket.
    async fn over_a_socket(
        app: &Application,
        request: &str,
    ) -> (u16, Vec<(String, String)>, Vec<u8>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = app.build_router();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.unwrap();
        server.abort();

        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("a complete response head");
        let head = std::str::from_utf8(&raw[..split]).unwrap();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .unwrap();
        let headers = lines
            .filter_map(|line| line.split_once(": "))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.to_string()))
            .collect();
        (status, headers, raw[split + 4..].to_vec())
    }

    async fn assert_same_over_the_socket(
        app: &Application,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
    ) {
        let mut request = Request::new(Method::parse(method).unwrap(), path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let in_process = app.call(request).await;

        let mut raw =
            format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
        for (name, value) in headers {
            raw.push_str(&format!("{name}: {value}\r\n"));
        }
        raw.push_str("\r\n");
        let (status, socket_headers, body) = over_a_socket(app, &raw).await;

        assert_eq!(status, in_process.status.code(), "{method} {path} status");
        assert_eq!(body, in_process.body, "{method} {path} body");
        for name in ["content-type", "content-length", "content-range", "etag"] {
            let socket = socket_headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str());
            assert_eq!(
                socket,
                in_process.headers.get(name),
                "{method} {path} {name}"
            );
        }
    }

    /// The Stage 4 exit test: the in-process call and a real socket answer
    /// the same status, headers and bytes for a static range, a route and a
    /// 404.
    #[tokio::test]
    async fn the_in_process_and_socket_paths_agree() {
        let root =
            std::env::temp_dir().join(format!("iron-exit-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let css = "abcdefghij".repeat(100);
        std::fs::write(root.join("app.css"), &css).unwrap();

        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_views(views_fixture())
            .with_public(&root)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.routes().get::<Quick>("/quick", "show");

        assert_same_over_the_socket(&app, "GET", "/app.css", &[("Range", "bytes=0-9")]).await;
        assert_same_over_the_socket(&app, "GET", "/quick", &[]).await;
        assert_same_over_the_socket(&app, "HEAD", "/quick", &[]).await;
        assert_same_over_the_socket(&app, "GET", "/missing", &[]).await;
        assert_same_over_the_socket(&app, "HEAD", "/missing", &[]).await;

        // The socket comparison above is HEAD-to-HEAD: without the fallback's
        // length fix both sides would advertise zero. The page names the
        // method, so HEAD's page is a byte longer than GET's; the contract to
        // check here is that the length is the HEAD page's real length, not
        // zero, and that the type matches GET's.
        let get_missing = app.call(Request::new(Method::Get, "/missing")).await;
        let head_missing = app.call(Request::new(Method::Head, "/missing")).await;
        assert!(head_missing.body.is_empty());
        assert!(!get_missing.body.is_empty(), "the 404 page has a body");
        assert_eq!(
            head_missing.headers.get("content-type"),
            get_missing.headers.get("content-type"),
            "HEAD keeps the GET content type"
        );
        let length = head_missing
            .headers
            .get("content-length")
            .expect("HEAD advertises a length")
            .parse::<usize>()
            .expect("the length is a number");
        assert!(length > 0, "the length is the error page's, not zero");
        assert_eq!(
            length,
            get_missing.body.len() + "HEAD".len() - "GET".len(),
            "HEAD's page differs from GET's only by the method name"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn mount_with_fallback_router_handles_unmatched_and_405_requests() {
        let mut app = Application::new("test");
        let router = axum::Router::new()
            .route("/mounted", axum::routing::get(|| async { "mounted ok" }))
            .fallback(|| async {
                (
                    axum::http::StatusCode::NOT_FOUND,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    "{\"error\":\"not found\"}",
                )
            })
            .method_not_allowed_fallback(|| async {
                (
                    axum::http::StatusCode::METHOD_NOT_ALLOWED,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    "{\"error\":\"method not allowed\"}",
                )
            });
        app.mount_with_fallback(router);

        let mounted = app.call(Request::get("/mounted")).await;
        assert_eq!(mounted.status, Status::OK);
        assert_eq!(mounted.body_string(), "mounted ok");

        let missing = app.call(Request::get("/missing")).await;
        assert_eq!(missing.status, Status::NOT_FOUND);
        assert_eq!(
            missing.headers.get("content-type"),
            Some("application/json")
        );
        assert_eq!(missing.body_string(), "{\"error\":\"not found\"}");

        let wrong_method = app.call(Request::put("/mounted")).await;
        assert_eq!(wrong_method.status, Status::METHOD_NOT_ALLOWED);
        assert_eq!(
            wrong_method.headers.get("content-type"),
            Some("application/json")
        );
        assert_eq!(
            wrong_method.body_string(),
            "{\"error\":\"method not allowed\"}"
        );
    }
}
