//! The application container.
//!
//! An [`Application`] owns configuration, the database, the view engine, the
//! session store and the route table, and turns them into an `axum::Router`.
//! This is the piece that plays the role of `Rails.application`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::Path;
use tower::ServiceExt;

use crate::config::Config;
use crate::controller::{Action, AppState, Context, Format, SharedState};
use crate::error::{Error, Result};
use crate::http::{HeaderMap, Method, Request, Response, Status};
use crate::logging::Logger;
use crate::orm::{Database, Migration, Migrator};
use crate::params::Params;
use crate::router::{Handler, Route, RouteTable, Router};
use crate::server;
use crate::session::SessionStore;
use crate::time;
use crate::view::ViewEngine;

/// A configured ironrails application.
pub struct Application {
    config: Config,
    router: Router,
    db: Database,
    views: Arc<ViewEngine>,
    sessions: Arc<SessionStore>,
    logger: Logger,
    migrations: Vec<Migration>,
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
    pub fn new(name: impl Into<String>) -> Application {
        let config = Config::new(name);
        let views = Arc::new(ViewEngine::new(
            config.views_path.clone(),
            config.eager_load_views,
        ));
        let sessions = Arc::new(SessionStore::from_config(&config));
        let logger = Logger::new(&config);
        Application {
            router: Router::new(),
            db: Database::memory(),
            views,
            sessions,
            logger,
            migrations: Vec::new(),
            config,
        }
    }

    /// Build from configuration, honouring `sqlite_path` and `database_path`.
    ///
    /// SQLite wins when both are set, and memory is the default when neither
    /// is: the same order [`Config::with_sqlite_database`] documents.
    pub fn with_config(config: Config) -> Result<Application> {
        let db = match (&config.sqlite_path, &config.database_path) {
            (Some(path), _) => Database::sqlite(path)?,
            (None, Some(path)) => Database::file(path)?,
            (None, None) => Database::memory(),
        };
        let views = Arc::new(ViewEngine::new(
            config.views_path.clone(),
            config.eager_load_views,
        ));
        let sessions = Arc::new(SessionStore::from_config(&config));
        let logger = Logger::new(&config);
        Ok(Application {
            config,
            router: Router::new(),
            db,
            views,
            sessions,
            logger,
            migrations: Vec::new(),
        })
    }

    /// Build from environment variables (`IRONRAILS_ENV`, `PORT`,
    /// `IRONRAILS_DATABASE`, ...).
    pub fn from_env(name: impl Into<String>) -> Result<Application> {
        Application::with_config(Config::from_env(name))
    }

    // ----- configuration --------------------------------------------------

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.config
    }

    pub fn name(&self) -> &str {
        &self.config.app_name
    }

    pub fn environment(&self) -> crate::config::Environment {
        self.config.environment
    }

    // ----- routes ---------------------------------------------------------

    /// The routing DSL.
    pub fn routes(&mut self) -> &mut Router {
        &mut self.router
    }

    pub fn route_table(&self) -> RouteTable {
        self.router.table()
    }

    /// `rails routes` output.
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

    pub fn database(&self) -> &Database {
        &self.db
    }

    pub fn set_database(&mut self, db: Database) -> &mut Self {
        self.db = db;
        self
    }

    /// Register migrations, normally the list from `src/migrations.rs`.
    pub fn add_migration(&mut self, migration: Migration) -> &mut Self {
        self.migrations.push(migration);
        self
    }

    pub fn add_migrations(&mut self, migrations: impl IntoIterator<Item = Migration>) -> &mut Self {
        self.migrations.extend(migrations);
        self
    }

    /// Apply pending migrations.
    pub async fn migrate(&self) -> Result<Vec<String>> {
        Migrator::new(self.migrations.clone()).run(&self.db).await
    }

    /// Applied migrations, newest first.
    pub async fn migration_status(&self) -> Result<Vec<(String, String)>> {
        Migrator::new(self.migrations.clone())
            .history(&self.db)
            .await
    }

    // ----- views ----------------------------------------------------------

    pub fn views(&self) -> &ViewEngine {
        &self.views
    }

    // ----- serving --------------------------------------------------------

    /// Compile the route table into an `axum::Router`.
    ///
    /// Every ironrails route becomes an axum route, so matching, 405s and
    /// static-vs-dynamic priority are axum's. The controller pipeline runs
    /// inside each handler.
    pub fn build_router(&self) -> axum::Router {
        let table = Arc::new(self.route_table());
        let state: SharedState = Arc::new(AppState {
            config: self.config.clone(),
            db: self.db.clone(),
            views: self.views.clone(),
            sessions: self.sessions.clone(),
            logger: self.logger.clone(),
        });

        let mut router = axum::Router::new();

        for route in table.routes().iter() {
            let Some(handler) = self.router.handler(&route.controller) else {
                continue;
            };
            let state = state.clone();
            let endpoint_state = Endpoint {
                handler,
                table: table.clone(),
                route: route.clone(),
            };

            let endpoint = move |Path(path_params): Path<HashMap<String, String>>,
                                 request: axum::extract::Request| {
                let state = state.clone();
                let endpoint_state = endpoint_state.clone();
                async move { handle_request(state, endpoint_state, path_params, request).await }
            };

            let method_router = match route.method {
                Method::Get => axum::routing::get(endpoint),
                Method::Post => axum::routing::post(endpoint),
                Method::Put => axum::routing::put(endpoint),
                Method::Patch => axum::routing::patch(endpoint),
                Method::Delete => axum::routing::delete(endpoint),
                Method::Head => axum::routing::on(axum::routing::MethodFilter::HEAD, endpoint),
                Method::Options => {
                    axum::routing::on(axum::routing::MethodFilter::OPTIONS, endpoint)
                }
                Method::Trace => axum::routing::on(axum::routing::MethodFilter::TRACE, endpoint),
                Method::Connect => {
                    axum::routing::on(axum::routing::MethodFilter::CONNECT, endpoint)
                }
            };

            router = router.route(&route.axum_pattern, method_router);
        }

        let public = self.config.public_path.clone();
        router.fallback(move |request: axum::extract::Request| {
            let public = public.clone();
            async move {
                let method = Method::parse(request.method().as_str()).unwrap_or(Method::Get);
                let path = request.uri().path().to_string();
                let format = match request
                    .headers()
                    .get("accept")
                    .and_then(|value| value.to_str().ok())
                {
                    Some(accept)
                        if accept.contains("application/json") && !accept.contains("text/html") =>
                    {
                        Format::Json
                    }
                    _ => Format::Html,
                };
                let mut headers = HeaderMap::new();
                for (name, value) in request.headers().iter() {
                    if let Ok(value) = value.to_str() {
                        headers.append(name.as_str(), value);
                    }
                }
                server::to_response(server::fallback_with(
                    &public, method, &path, format, &headers,
                ))
            }
        })
    }

    /// Dispatch a request in-process, exactly as the server would.
    ///
    /// This is the basis of controller tests: no socket, no port, real
    /// routing.
    pub async fn call(&self, request: Request) -> Response {
        let method = request.method;
        let path = request.path.clone();
        let query = request.query_string.clone();
        let body = request.body.clone();

        let uri = if query.is_empty() {
            path.clone()
        } else {
            format!("{path}?{query}")
        };
        let mut builder = axum::http::Request::builder()
            .method(method.as_str())
            .uri(uri);
        for (name, value) in request.headers.iter() {
            builder = builder.header(name, value);
        }
        let axum_request = match builder.body(Body::from(body)) {
            Ok(request) => request,
            Err(error) => {
                return server::error_response(
                    &Error::bad_request(format!("could not build request: {error}")),
                    Format::Html,
                    true,
                )
            }
        };

        let router = self.build_router();
        match router.oneshot(axum_request).await {
            Ok(response) => into_ironrails_response(response).await,
            Err(never) => match never {},
        }
    }

    /// Start the HTTP server and serve until Ctrl-C.
    pub async fn run(self, address: impl Into<String>) -> Result<()> {
        let address = address.into();
        if self.config.eager_load_views {
            let count = self.views.preload()?;
            println!("Loaded {count} templates");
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
            "ironrails {} in {} mode",
            env!("CARGO_PKG_VERSION"),
            self.config.environment
        );
        println!("  database  {}", self.db.adapter().describe());
        println!("  routes    {}", self.route_table().len());
        println!("  listening http://{local}");
        println!("  time      {}", time::now().to_iso8601());

        axum::serve(listener, router)
            .with_graceful_shutdown(server::shutdown_signal())
            .await
            .map_err(|err| Error::internal(format!("server error: {err}")))
    }

    /// Serve on the configured host and port.
    pub async fn run_default(self) -> Result<()> {
        let address = self.config.bind_address();
        self.run(address).await
    }
}

/// One route's handler and identity, captured when the router is built.
///
/// These five values are only ever used together, so they travel as one value
/// rather than as five arguments that could be passed in the wrong order.
#[derive(Clone)]
struct Endpoint {
    handler: Handler,
    table: Arc<RouteTable>,
    // The route itself, rather than a fourth copy of its identity: the
    // table already knows the controller, the action and the pattern.
    route: Route,
}

async fn handle_request(
    state: SharedState,
    endpoint: Endpoint,
    path_params: HashMap<String, String>,
    request: axum::extract::Request,
) -> axum::response::Response {
    let started = Instant::now();
    let Endpoint {
        handler,
        table,
        route,
    } = endpoint;
    let (controller, action) = (route.controller.clone(), route.action.clone());

    let request = match server::to_request(request, &path_params).await {
        Ok(request) => request,
        Err(error) => {
            return server::to_response(server::error_response(
                &error,
                Format::Html,
                state.config.show_exceptions,
            ))
        }
    };

    let format = Format::detect(&request);
    let path = request.path.clone();

    let mut params = match Params::from_request(&request) {
        Ok(params) => params,
        Err(error) => {
            state.logger.started(&request);
            return server::to_response(server::error_response(
                &error,
                format,
                state.config.show_exceptions,
            ));
        }
    };
    // Path parameters take precedence, so `/posts/:id` always wins over a
    // form field that happens to be called `id`.
    for (key, value) in &path_params {
        params.set(key.clone(), value.clone());
    }

    // Rack::MethodOverride: an HTML form tunnels PUT/PATCH/DELETE through POST
    // with a hidden `_method` field. Only the member route that exists for this
    // purpose honours it — applying it to every POST would let
    // `POST /posts` with `_method=delete` silently become a create.
    let mut request = request;
    if request.method == Method::Post && action == "__method_override" {
        if let Some(overridden) = params.str("_method") {
            if let Ok(method) = Method::parse(overridden) {
                if matches!(method, Method::Put | Method::Patch | Method::Delete) {
                    request.method = method;
                }
            }
        }
    }

    let method = request.method;
    state.logger.started(&request);
    state
        .logger
        .processing(&controller, &action, format == Format::Html);
    state.logger.parameters(&params);

    let session = state.sessions.load(&request);
    let context = Context::new(
        request,
        params,
        session,
        state.clone(),
        table,
        Action::new(controller, action),
    );

    let response = match handler(context).await {
        Ok(response) => response,
        Err(error) => server::error_response(&error, format, state.config.show_exceptions),
    };

    state
        .logger
        .completed(method, &path, response.status, started.elapsed());
    server::to_response(response)
}

async fn into_ironrails_response(response: axum::response::Response) -> Response {
    let status =
        Status::from_u16(response.status().as_u16()).unwrap_or(Status::INTERNAL_SERVER_ERROR);
    let mut headers = crate::http::HeaderMap::new();
    for (name, value) in response.headers().iter() {
        if let Ok(value) = value.to_str() {
            headers.append(name.as_str(), value);
        }
    }
    let body = axum::body::to_bytes(response.into_body(), server::MAX_BODY_BYTES)
        .await
        .unwrap_or_default();
    Response {
        status,
        headers,
        body: body.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Environment;
    use crate::controller::{Controller, Filter};
    use crate::prelude::json;
    use async_trait::async_trait;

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

    fn views_fixture() -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("ironrails-app-{}", uuid::Uuid::new_v4().simple()));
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
    async fn path_parameters_are_extracted() {
        let app = app();
        let response = app.call(Request::get("/pages/42")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "id=42");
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
        let public = std::env::temp_dir().join(format!(
            "ironrails-public-{}",
            uuid::Uuid::new_v4().simple()
        ));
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
            .cookie("_ironrails_test_session")
            .expect("session cookie");
        assert!(!cookie.is_empty());

        let follow = app
            .call(Request::get("/").header("cookie", format!("_ironrails_test_session={cookie}")))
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
        let cookie = page
            .cookie("_ironrails_test_session")
            .expect("session cookie");

        // Submitting that form reaches `destroy` through the method override.
        let form = format!("_method=delete&authenticity_token={token}");
        let deleted = app
            .call(
                Request::post("/pages/1")
                    .header("cookie", format!("_ironrails_test_session={cookie}"))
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
                    .header("cookie", format!("_ironrails_test_session={cookie}"))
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
}
