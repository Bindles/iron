//! Controllers: the Rails `ActionController` layer.
//!
//! A controller is a struct holding a [`Context`]. It implements the actions it
//! needs; the rest fall back to 404. Actions read params, talk to the database,
//! assign view variables and then `render` or `redirect_to`.
//!
//! ```ignore
//! pub struct PostsController { pub ctx: Context }
//!
//! #[ironrails::async_trait]
//! impl Controller for PostsController {
//!     ironrails::controller_context!();
//!
//!     async fn index(&mut self) -> Result<Response> {
//!         let posts = Post::query(&self.ctx.db()).order_desc("created_at").all().await?;
//!         self.ctx.assign_json("posts", &posts)?;
//!         self.ctx.render("posts/index")
//!     }
//! }
//! ```
//!
//! Filters run before the action:
//!
//! ```ignore
//! fn filters(&self) -> Vec<Filter> {
//!     vec![Filter::new("require_login").except(&["index", "show"])]
//! }
//! ```

use std::sync::Arc;

use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value as Json;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::flash::Flash;
use crate::http::{HeaderMap, Method, Request, Response, Status};
use crate::logging::Logger;
use crate::orm::Database;
use crate::params::Params;
use crate::router::RouteTable;
use crate::session::{Session, SessionStore};
use crate::view::{Assigns, ViewEngine};

/// Immutable services shared by every request.
#[derive(Debug)]
pub struct AppState {
    pub config: Config,
    pub db: Database,
    pub views: Arc<ViewEngine>,
    pub sessions: Arc<SessionStore>,
    pub logger: Logger,
}

/// Shared handle to [`AppState`].
pub type SharedState = Arc<AppState>;

/// What the client asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Html,
    Json,
}

impl Format {
    /// `respond_to`: JSON when the client asks for JSON, HTML otherwise.
    pub fn detect(request: &Request) -> Format {
        if request.is_json() {
            return Format::Json;
        }
        match request.headers.get("accept") {
            Some(accept)
                if accept.contains("application/json") && !accept.contains("text/html") =>
            {
                Format::Json
            }
            _ => Format::Html,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Format::Html => "HTML",
            Format::Json => "JSON",
        }
    }
}

/// The action a request reached: the resource that handled it and the
/// action that ran.
///
/// The two travel together — `posts`, `show` — so they are one argument
/// rather than two that could be passed in the wrong order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// Resource/controller name, also the view directory: `posts`.
    pub controller: String,
    /// Action name as written in the route: `show`.
    pub action: String,
}

impl Action {
    pub fn new(controller: impl Into<String>, action: impl Into<String>) -> Action {
        Action {
            controller: controller.into(),
            action: action.into(),
        }
    }
}

/// Everything an action can see about the current request.
#[derive(Debug)]
pub struct Context {
    pub request: Request,
    pub params: Params,
    pub session: Session,
    /// Where the request was routed: the resource, the action and the
    /// pattern. One owner, so the three cannot disagree.
    pub target: Action,
    pub format: Format,
    state: SharedState,
    routes: Arc<RouteTable>,
    assigns: Assigns,
    status: Status,
    layout: Option<String>,
    layout_explicit: bool,
}

impl Context {
    pub fn new(
        request: Request,
        params: Params,
        session: Session,
        state: SharedState,
        routes: Arc<RouteTable>,
        target: Action,
    ) -> Context {
        let format = Format::detect(&request);
        Context {
            request,
            params,
            session,
            target,
            format,
            state,
            routes,
            assigns: Assigns::new(),
            status: Status::OK,
            layout: None,
            layout_explicit: false,
        }
    }

    // ----- services -------------------------------------------------------

    pub fn state(&self) -> &SharedState {
        &self.state
    }

    pub fn config(&self) -> &Config {
        &self.state.config
    }

    pub fn db(&self) -> &Database {
        &self.state.db
    }

    pub fn logger(&self) -> &Logger {
        &self.state.logger
    }

    pub fn routes(&self) -> &RouteTable {
        &self.routes
    }

    // ----- params ---------------------------------------------------------

    pub fn param(&self, key: &str) -> Option<&str> {
        self.params.str(key)
    }

    pub fn string(&self, key: &str) -> String {
        self.params.string(key)
    }

    /// A required scalar parameter, 400 when missing.
    pub fn require(&self, key: &str) -> Result<&str> {
        self.params.require_str(key)
    }

    /// The `:id` path parameter, 400 when missing or not an integer.
    pub fn id(&self) -> Result<i64> {
        self.params.i64("id")
    }

    /// A nested parameter object, e.g. `params["post"]`.
    pub fn nested(&self, key: &str) -> Option<&Params> {
        self.params.nested(key)
    }

    /// Strong parameters: `self.permit("post", &["title", "body"])`.
    pub fn permit(&self, key: &str, allowed: &[&str]) -> Result<Params> {
        Ok(self.params.require(key)?.permit(allowed))
    }

    // ----- session and flash ---------------------------------------------

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    pub fn flash(&self) -> &Flash {
        self.session.flash()
    }

    pub fn flash_mut(&mut self) -> &mut Flash {
        self.session.flash_mut()
    }

    pub fn csrf_token(&self) -> &str {
        self.session.csrf_token()
    }

    /// Reject a state-changing request whose authenticity token does not match
    /// the one bound to this session.
    pub fn verify_csrf(&self) -> Result<()> {
        if !self.state.config.protect_from_forgery {
            return Ok(());
        }
        if !self.request.method.requires_csrf() {
            return Ok(());
        }
        // Rails accepts the token in the body or in `X-CSRF-Token`, which is
        // what JSON clients and `fetch` send.
        let submitted = self
            .request
            .headers
            .get("x-csrf-token")
            .or_else(|| self.params.str("authenticity_token"))
            .unwrap_or_default();
        let expected = self.session.csrf_token();
        if submitted.is_empty() || !constant_time_eq(submitted.as_bytes(), expected.as_bytes()) {
            return Err(Error::unprocessable(
                "Can't verify CSRF token authenticity.",
            ));
        }
        Ok(())
    }

    // ----- view assigns ---------------------------------------------------

    pub fn assign(&mut self, name: impl Into<String>, value: Json) {
        self.assigns.insert(name.into(), value);
    }

    /// Assign any serialisable value, which is the usual case for models.
    pub fn assign_json<T: Serialize>(&mut self, name: impl Into<String>, value: &T) -> Result<()> {
        let json = serde_json::to_value(value)
            .map_err(|err| Error::internal(format!("could not serialise view variable: {err}")))?;
        self.assign(name, json);
        Ok(())
    }

    pub fn assigns(&self) -> &Assigns {
        &self.assigns
    }

    /// Read a view variable back, useful in filter chains.
    pub fn assigned(&self, name: &str) -> Option<&Json> {
        self.assigns.get(name)
    }

    // ----- responses ------------------------------------------------------

    /// Set the status used by the next `render`.
    pub fn set_status(&mut self, status: Status) {
        self.status = status;
    }

    pub fn status(&self) -> Status {
        self.status
    }

    /// Use a specific layout for this render.
    pub fn set_layout(&mut self, layout: impl Into<String>) {
        self.layout = Some(layout.into());
        self.layout_explicit = true;
    }

    /// Render without any layout.
    pub fn without_layout(&mut self) {
        self.layout = None;
        self.layout_explicit = true;
    }

    /// The template this action renders by convention: `posts/index`.
    pub fn default_template(&self) -> String {
        format!("{}/{}", self.target.controller, self.target.action)
    }

    /// Render `controller/action`, inside the default layout.
    pub fn render(&mut self) -> Result<Response> {
        let template = self.default_template();
        self.render_template(&template)
    }

    /// Render a named template.
    pub fn render_template(&mut self, template: &str) -> Result<Response> {
        let status = self.status;
        self.render_template_with_status(template, status)
    }

    pub fn render_template_with_status(
        &mut self,
        template: &str,
        status: Status,
    ) -> Result<Response> {
        let body = self.render_to_string(template)?;
        Ok(Response::html(body).with_status(status))
    }

    /// Render a named template with a status and a content type.
    ///
    /// The layout still applies, so this is a rendered page rather than a
    /// hand-built body: `render_template_with("posts/show", Status::CREATED,
    /// "application/xhtml+xml")`.
    pub fn render_template_with_content_type(
        &mut self,
        template: &str,
        status: Status,
        content_type: &str,
    ) -> Result<Response> {
        let body = self.render_to_string(template)?;
        Ok(Response::html(body)
            .with_status(status)
            .with_header("content-type", content_type))
    }

    /// Render to a string, which is what layouts and partials ultimately need.
    pub fn render_to_string(&mut self, template: &str) -> Result<String> {
        let assigns = self.view_assigns();
        let layout = if self.layout_explicit {
            self.layout.clone()
        } else {
            self.state.config.default_layout.clone()
        };
        self.state
            .views
            .render_layout(template, layout.as_deref(), &assigns)
    }

    /// Every variable a template can see, including the framework's own.
    pub fn view_assigns(&self) -> Assigns {
        let mut assigns = self.assigns.clone();
        assigns.insert("flash".to_string(), self.session.flash().to_json());
        assigns.insert(
            "csrf_token".to_string(),
            Json::String(self.session.csrf_token().to_string()),
        );
        assigns.insert(
            "controller".to_string(),
            Json::String(self.target.controller.clone()),
        );
        assigns.insert(
            "action".to_string(),
            Json::String(self.target.action.clone()),
        );
        assigns.insert(
            "current_path".to_string(),
            Json::String(self.request.path.clone()),
        );
        assigns.insert("urls".to_string(), self.routes.url_map(&self.params));
        assigns
    }

    /// Render JSON with a 200.
    pub fn render_json(&mut self, value: &Json) -> Result<Response> {
        Response::json(value)
    }

    pub fn render_json_status(&mut self, value: &Json, status: Status) -> Result<Response> {
        Response::json(value).map(|response| response.with_status(status))
    }

    /// 302 to another path, the usual end of a `create`/`update`/`destroy`.
    pub fn redirect_to(&mut self, location: impl Into<String>) -> Response {
        Response::redirect(location)
    }

    /// 303 to another path, for after a successful form submission.
    pub fn redirect_to_see_other(&mut self, location: impl Into<String>) -> Response {
        let mut response = Response::redirect(location);
        response.status = Status::SEE_OTHER;
        response
    }

    /// Redirect to the referring page, or a fallback.
    pub fn redirect_back(&mut self, fallback: &str) -> Response {
        let target = self
            .request
            .headers
            .get("referer")
            .filter(|value| value.starts_with('/'))
            .map(|value| value.to_string())
            .unwrap_or_else(|| fallback.to_string());
        self.redirect_to(target)
    }

    pub fn no_content(&mut self) -> Response {
        Response::no_content()
    }

    /// Rails' `head :no_content`: the status, no body and no content type.
    ///
    /// This is what a `HEAD` request, a 204 and a 304 need: a body is either
    /// forbidden or pointless, and a content type would claim one exists.
    pub fn head(&mut self, status: Status) -> Response {
        Response::new(status)
    }

    /// The response the exception handler produces for an error.
    pub fn error_page(&self, error: &Error) -> Response {
        self.state.logger.error(
            &self.target.controller,
            &self.target.action,
            error.message(),
        );
        crate::server::error_response(error, self.format, self.state.config.show_exceptions)
    }

    /// 404 for a record that does not exist.
    pub fn not_found(&self, message: impl Into<String>) -> Error {
        Error::not_found(message)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.request.headers.get(name)
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.request.headers
    }

    pub fn method(&self) -> Method {
        self.request.method
    }

    // ----- internals ------------------------------------------------------

    /// Persist the session and its flash into the response.
    pub fn commit_session(&mut self, response: &mut Response) {
        let sessions = self.state.sessions.clone();
        sessions.commit(&mut self.session, response);
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        difference |= a ^ b;
    }
    difference == 0
}

/// A `before_action`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub name: &'static str,
    pub only: Vec<&'static str>,
    pub except: Vec<&'static str>,
}

impl Filter {
    pub fn new(name: &'static str) -> Filter {
        Filter {
            name,
            only: Vec::new(),
            except: Vec::new(),
        }
    }

    /// Run only for these actions.
    pub fn only(mut self, actions: &[&'static str]) -> Filter {
        self.only = actions.to_vec();
        self
    }

    /// Run for every action except these.
    pub fn except(mut self, actions: &[&'static str]) -> Filter {
        self.except = actions.to_vec();
        self
    }

    pub fn applies_to(&self, action: &str) -> bool {
        if self.only.is_empty() && self.except.is_empty() {
            return true;
        }
        if !self.only.is_empty() {
            return self.only.contains(&action);
        }
        !self.except.contains(&action)
    }
}

/// Implemented by every controller.
#[async_trait]
pub trait Controller: Sized + Send + 'static {
    /// Build the controller around the request context.
    fn new(context: Context) -> Self;

    /// The context, for the framework's pipeline.
    fn context(&self) -> &Context;

    /// The context, mutably, for actions and filters.
    fn context_mut(&mut self) -> &mut Context;

    /// The resource name; defaults to the type name minus `Controller`.
    fn controller_name() -> String {
        crate::inflect::controller_name_for_type(std::any::type_name::<Self>())
    }

    /// Filters to run before actions.
    fn filters(&self) -> Vec<Filter> {
        Vec::new()
    }

    /// Execute one named filter. Unknown names are a no-op so a filter that
    /// exists only on some controllers is harmless.
    async fn run_filter(&mut self, name: &str) -> Result<()> {
        let _ = name;
        Ok(())
    }

    /// Rails' `rescue_from`: answer an error raised by an action, a filter or
    /// the CSRF check with a response of this controller's own.
    ///
    /// The default leaves the error to the framework's error page, which is
    /// what an unhandled exception gets in Rails. An override returns
    /// `Some(response)` for the errors it handles and `None` for the rest:
    ///
    /// ```ignore
    /// fn rescue_from(&mut self, error: &Error) -> Option<Response> {
    ///     if error.status() != Status::NOT_FOUND {
    ///         return None;
    ///     }
    ///     self.ctx
    ///         .render_template_with_status("errors/not_found", error.status())
    ///         .ok()
    /// }
    /// ```
    ///
    /// The error is logged either way, so a rescue cannot hide a failure.
    fn rescue_from(&mut self, error: &Error) -> Option<Response> {
        let _ = error;
        None
    }

    // ----- the seven RESTful actions --------------------------------------

    async fn index(&mut self) -> Result<Response> {
        Err(self.unimplemented("index"))
    }

    async fn show(&mut self) -> Result<Response> {
        Err(self.unimplemented("show"))
    }

    /// `new` as an action; `new` is taken by the constructor.
    async fn new_form(&mut self) -> Result<Response> {
        Err(self.unimplemented("new"))
    }

    async fn create(&mut self) -> Result<Response> {
        Err(self.unimplemented("create"))
    }

    async fn edit(&mut self) -> Result<Response> {
        Err(self.unimplemented("edit"))
    }

    async fn update(&mut self) -> Result<Response> {
        Err(self.unimplemented("update"))
    }

    async fn destroy(&mut self) -> Result<Response> {
        Err(self.unimplemented("destroy"))
    }

    /// Any action that is not one of the seven, for custom routes.
    async fn action(&mut self, name: &str) -> Result<Response> {
        Err(self.unimplemented(name))
    }

    fn unimplemented(&self, action: &str) -> Error {
        Error::not_found(format!(
            "{}#{} is not implemented",
            crate::inflect::controller_struct_name(&self.context().target.controller),
            action
        ))
    }
}

/// Generate the `context`/`context_mut` boilerplate.
///
/// ```ignore
/// impl Controller for PostsController {
///     ironrails::controller_context!();
///     ...
/// }
/// ```
/// It expands to:
///
/// ```ignore
/// fn new(context: Context) -> Self { Self { ctx: context } }
/// fn context(&self) -> &Context { &self.ctx }
/// fn context_mut(&mut self) -> &mut Context { &mut self.ctx }
/// ```
#[macro_export]
macro_rules! controller_context {
    () => {
        fn new(context: $crate::Context) -> Self {
            Self { ctx: context }
        }
        fn context(&self) -> &$crate::Context {
            &self.ctx
        }
        fn context_mut(&mut self) -> &mut $crate::Context {
            &mut self.ctx
        }
    };
}

/// Run the whole pipeline: CSRF → filters → action → session commit.
///
/// Errors are converted into rendered error responses here, which is the
/// framework-level equivalent of Rails' `rescue_from`, so actions can use `?`
/// freely.
pub async fn dispatch<C: Controller>(context: Context) -> Result<Response> {
    let mut controller = C::new(context);
    let mut action = controller.context().target.action.clone();

    // A form posted with `_method=delete` reached the POST member route; the
    // request method has already been rewritten, so pick the real action.
    if action == "__method_override" {
        action = match controller.context().request.method {
            Method::Delete => "destroy".to_string(),
            _ => "update".to_string(),
        };
    }

    if let Err(error) = controller.context().verify_csrf() {
        let response = handle_error(&mut controller, &error);
        return finish(&mut controller, response).await;
    }

    let filters = controller.filters();
    for filter in filters {
        if !filter.applies_to(&action) {
            continue;
        }
        if let Err(error) = controller.run_filter(filter.name).await {
            let response = handle_error(&mut controller, &error);
            return finish(&mut controller, response).await;
        }
    }

    let result = match action.as_str() {
        "index" => controller.index().await,
        "show" => controller.show().await,
        "new" => controller.new_form().await,
        "create" => controller.create().await,
        "edit" => controller.edit().await,
        "update" => controller.update().await,
        "destroy" => controller.destroy().await,
        other => controller.action(other).await,
    };

    match result {
        Ok(response) => finish(&mut controller, response).await,
        Err(error) => {
            let response = handle_error(&mut controller, &error);
            finish(&mut controller, response).await
        }
    }
}

/// The controller's own answer for an error, or the framework's error page.
///
/// A handled error is logged too: `rescue_from` chooses the response, it does
/// not make a failure disappear from the log.
fn handle_error<C: Controller>(controller: &mut C, error: &Error) -> Response {
    match controller.rescue_from(error) {
        Some(response) => {
            let context = controller.context();
            context.logger().error(
                &context.target.controller,
                &context.target.action,
                error.message(),
            );
            response
        }
        None => controller.context().error_page(error),
    }
}

async fn finish<C: Controller>(controller: &mut C, mut response: Response) -> Result<Response> {
    controller.context_mut().commit_session(&mut response);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Environment;
    use crate::http::Status;
    use crate::router::RouteTable;

    fn state() -> SharedState {
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .without_csrf();
        Arc::new(AppState {
            db: Database::memory(),
            views: Arc::new(ViewEngine::new("does-not-exist", false)),
            sessions: Arc::new(SessionStore::new("_test", 3600)),
            logger: Logger::disabled(),
            config,
        })
    }

    /// The same services with a different config and view root, for the tests
    /// that need CSRF or a rendered template.
    fn state_for(config: Config, views: impl Into<std::path::PathBuf>) -> SharedState {
        Arc::new(AppState {
            db: Database::memory(),
            views: Arc::new(ViewEngine::new(views.into(), false)),
            sessions: Arc::new(SessionStore::new("_test", 3600)),
            logger: Logger::disabled(),
            config,
        })
    }

    fn context(state: SharedState, method: Method, path: &str) -> Context {
        let request = Request::new(method, path);
        Context::new(
            request,
            Params::new(),
            state.sessions.load(&Request::get("/")),
            state,
            Arc::new(RouteTable::new()),
            Action::new("posts", "index"),
        )
    }

    struct Probe {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Probe {
        controller_context!();

        async fn index(&mut self) -> Result<Response> {
            Ok(Response::text("index"))
        }

        async fn show(&mut self) -> Result<Response> {
            Err(Error::not_found("nope"))
        }
    }

    #[tokio::test]
    async fn dispatch_runs_the_action() {
        let response = dispatch::<Probe>(context(state(), Method::Get, "/posts"))
            .await
            .unwrap();
        assert_eq!(response.body_string(), "index");
    }

    #[tokio::test]
    async fn errors_become_responses() {
        let mut ctx = context(state(), Method::Get, "/posts/1");
        ctx.target.action = "show".to_string();
        let response = dispatch::<Probe>(ctx).await.unwrap();
        assert_eq!(response.status, Status::NOT_FOUND);
    }

    #[tokio::test]
    async fn unimplemented_actions_are_404s() {
        let mut ctx = context(state(), Method::Get, "/posts/new");
        ctx.target.action = "new".to_string();
        let response = dispatch::<Probe>(ctx).await.unwrap();
        assert_eq!(response.status, Status::NOT_FOUND);
        assert!(response.body_string().contains("PostsController#new"));
    }

    #[tokio::test]
    async fn filters_can_halt_the_pipeline() {
        struct Guarded {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for Guarded {
            controller_context!();
            fn filters(&self) -> Vec<Filter> {
                vec![Filter::new("halt").only(&["index"])]
            }
            async fn run_filter(&mut self, name: &str) -> Result<()> {
                if name == "halt" {
                    return Err(Error::unauthorized("log in"));
                }
                Ok(())
            }
            async fn index(&mut self) -> Result<Response> {
                panic!("action must not run when a filter halts");
            }
        }

        let response = dispatch::<Guarded>(context(state(), Method::Get, "/posts"))
            .await
            .unwrap();
        assert_eq!(response.status, Status::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn csrf_is_enforced_on_mutations() {
        let config = Config::new("test")
            .with_environment(Environment::Test)
            .with_layout(None);
        let state = Arc::new(AppState {
            db: Database::memory(),
            views: Arc::new(ViewEngine::new("does-not-exist", false)),
            sessions: Arc::new(SessionStore::new("_test", 3600)),
            logger: Logger::disabled(),
            config,
        });
        let ctx = context(state.clone(), Method::Post, "/posts");
        let response = dispatch::<Probe>(ctx).await.unwrap();
        assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    }

    #[test]
    fn filters_scope_actions() {
        let filter = Filter::new("auth").only(&["create", "update"]);
        assert!(filter.applies_to("create"));
        assert!(!filter.applies_to("index"));

        let filter = Filter::new("track").except(&["index"]);
        assert!(!filter.applies_to("index"));
        assert!(filter.applies_to("show"));

        assert!(Filter::new("all").applies_to("anything"));
    }

    #[test]
    fn formats_are_detected() {
        assert_eq!(Format::detect(&Request::get("/")), Format::Html);
        assert_eq!(
            Format::detect(&Request::get("/").header("accept", "application/json")),
            Format::Json
        );
        assert_eq!(Format::detect(&Request::post("/").json("{}")), Format::Json);
        assert_eq!(
            Format::detect(
                &Request::get("/").header("accept", "text/html,application/xhtml+xml,*/*;q=0.8")
            ),
            Format::Html
        );
    }

    #[test]
    fn default_template_follows_convention() {
        let ctx = context(state(), Method::Get, "/posts");
        assert_eq!(ctx.default_template(), "posts/index");
    }

    #[tokio::test]
    async fn csrf_accepts_the_header_as_well_as_the_body() {
        let config = Config::new("test").with_environment(Environment::Test);
        let state = Arc::new(AppState {
            db: Database::memory(),
            views: Arc::new(ViewEngine::new("does-not-exist", false)),
            sessions: Arc::new(SessionStore::new("_test", 3600)),
            logger: Logger::disabled(),
            config,
        });

        // Mint a session so there is a token to submit.
        let bootstrap = state.sessions.load(&Request::get("/"));
        let token = bootstrap.csrf_token().to_string();
        let id = bootstrap.id().to_string();

        let request = Request::post("/posts")
            .header("cookie", format!("_test={id}"))
            .header("x-csrf-token", &token)
            .json("{} ");
        let mut ctx = Context::new(
            request,
            Params::new(),
            state
                .sessions
                .load(&Request::post("/posts").header("cookie", format!("_test={id}"))),
            state.clone(),
            Arc::new(RouteTable::new()),
            Action::new("posts", "create"),
        );
        assert!(ctx.verify_csrf().is_ok());

        ctx.request = Request::post("/posts").header("x-csrf-token", "wrong");
        assert!(ctx.verify_csrf().is_err());
    }

    #[test]
    fn strong_parameters_are_required() {
        let mut ctx = context(state(), Method::Post, "/posts");
        ctx.params = Params::parse_query("post[title]=Hi&post[admin]=1");
        let permitted = ctx.permit("post", &["title"]).unwrap();
        assert_eq!(permitted.str("title"), Some("Hi"));
        assert!(!permitted.contains("admin"));
        assert!(ctx.permit("missing", &["title"]).is_err());
    }

    #[test]
    fn view_assigns_include_framework_values() {
        let mut ctx = context(state(), Method::Get, "/posts");
        ctx.assign("count", serde_json::json!(2));
        let assigns = ctx.view_assigns();
        assert_eq!(assigns["count"], 2);
        assert!(assigns.contains_key("csrf_token"));
        assert!(assigns.contains_key("flash"));
        assert!(assigns.contains_key("urls"));
        assert_eq!(assigns["controller"], "posts");
    }

    /// `rescue_from` for 404s only; any other error is left to the framework.
    struct Rescuing {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Rescuing {
        controller_context!();

        fn rescue_from(&mut self, error: &Error) -> Option<Response> {
            if error.status() != Status::NOT_FOUND {
                return None;
            }
            Some(Response::text("no such post").with_status(Status::NOT_FOUND))
        }

        async fn index(&mut self) -> Result<Response> {
            Err(Error::internal("boom"))
        }

        async fn show(&mut self) -> Result<Response> {
            Err(Error::not_found("nope"))
        }
    }

    #[tokio::test]
    async fn rescue_from_answers_the_errors_it_handles() {
        let mut ctx = context(state(), Method::Get, "/posts/1");
        ctx.target.action = "show".to_string();
        let response = dispatch::<Rescuing>(ctx).await.unwrap();
        assert_eq!(response.status, Status::NOT_FOUND);
        assert_eq!(response.body_string(), "no such post");
    }

    #[tokio::test]
    async fn an_unhandled_error_still_gets_the_error_page() {
        let ctx = context(state(), Method::Get, "/posts");
        let response = dispatch::<Rescuing>(ctx).await.unwrap();
        assert_eq!(response.status, Status::INTERNAL_SERVER_ERROR);
        // The error page, not a rescued body, and it names the failure in
        // this environment.
        assert!(response.body_string().contains("boom"));
        assert_ne!(response.body_string(), "no such post");
    }

    #[tokio::test]
    async fn rescue_from_can_answer_a_csrf_failure() {
        struct RescuingCsrf {
            ctx: Context,
        }

        #[async_trait]
        impl Controller for RescuingCsrf {
            controller_context!();

            fn rescue_from(&mut self, error: &Error) -> Option<Response> {
                if error.status() != Status::UNPROCESSABLE_ENTITY {
                    return None;
                }
                Some(Response::text("expired form").with_status(Status::UNAUTHORIZED))
            }

            async fn create(&mut self) -> Result<Response> {
                Ok(Response::text("created"))
            }
        }

        let state = state_for(
            Config::new("test").with_environment(Environment::Test),
            "does-not-exist",
        );
        let mut ctx = context(state, Method::Post, "/posts");
        ctx.target.action = "create".to_string();
        let response = dispatch::<RescuingCsrf>(ctx).await.unwrap();
        assert_eq!(response.status, Status::UNAUTHORIZED);
        assert_eq!(response.body_string(), "expired form");
    }

    #[test]
    fn head_has_the_status_and_no_body() {
        let mut ctx = context(state(), Method::Head, "/posts");
        let response = ctx.head(Status::NO_CONTENT);
        assert_eq!(response.status, Status::NO_CONTENT);
        assert!(response.body_string().is_empty());
        assert!(response.content_type().is_none());
    }

    #[test]
    fn rendering_sets_the_status_and_the_content_type() {
        let root = std::env::temp_dir().join(format!(
            "ironrails-controller-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(root.join("posts")).unwrap();
        std::fs::write(root.join("posts/teaser.html.erb"), "<p><%= @title %></p>").unwrap();

        let config = Config::new("test")
            .with_environment(Environment::Test)
            .without_csrf()
            .with_layout(None)
            .with_views(&root);
        let mut ctx = context(state_for(config, &root), Method::Get, "/posts/1");
        ctx.assign("title", serde_json::json!("Hello"));
        let response = ctx
            .render_template_with_content_type(
                "posts/teaser",
                Status::CREATED,
                "application/xhtml+xml",
            )
            .unwrap();
        assert_eq!(response.status, Status::CREATED);
        assert_eq!(response.body_string(), "<p>Hello</p>");
        assert_eq!(response.content_type(), Some("application/xhtml+xml"));

        let _ = std::fs::remove_dir_all(root);
    }
}
