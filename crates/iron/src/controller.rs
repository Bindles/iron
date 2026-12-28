//! Controllers: the Rails `ActionController` layer.
//!
//! A controller is a struct holding a [`Context`]. It implements the actions it
//! needs; the rest fall back to 404. Actions read params, talk to the database,
//! assign view variables and then `render` or `redirect_to`.
//!
//! ```ignore
//! pub struct PostsController { pub ctx: Context }
//!
//! #[iron::controller]
//! impl PostsController {
//!     async fn index(&mut self) -> Result<Response> {
//!         let posts = Post::query(&self.ctx.db()).order_desc("created_at").all().await?;
//!         self.ctx.assign_json("posts", &posts)?;
//!         self.ctx.render("posts/index")
//!     }
//! }
//! ```
//!
//! The three code fragments in this module are `ignore`d because each is a
//! piece of an application's controller, not a standalone program: `Post`, its
//! views and the named filters live in the application crate, not in this one.
//!
//! Filters run before the action:
//!
//! ```ignore
//! fn filters(&self) -> Vec<Filter> {
//!     vec![Filter::new("require_login").except(&["index", "show"])]
//! }
//! ```
//!
//! `skip_before_action` removes a named filter for chosen actions, and an
//! around filter wraps the action:
//!
//! ```ignore
//! fn skipped_filters(&self) -> Vec<FilterSkip> {
//!     vec![FilterSkip::new("require_login").only(&["index"])]
//! }
//!
//! fn around_filters(&self) -> Vec<AroundFilter> {
//!     vec![AroundFilter::new("in_transaction")]
//! }
//! ```
//!
//! An around filter is two hooks, one before the action and one after it;
//! the module docs on [`Controller::around_filter`] explain why, and what
//! that keeps of Rails' `around_action`.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value as Json;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::flash::Flash;
use crate::http::{HeaderMap, Method, Request, Response, Status};
use crate::logging::Logger;
use crate::multipart::MultipartForm;
use crate::orm::Database;
use crate::params::Params;
use crate::problem::Problem;
use crate::router::RouteTable;
use crate::session::{Session, SessionStore};
use crate::sse::SseEvent;
use crate::view::{Assigns, ViewEngine};

/// Immutable services shared by every request.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// use std::sync::Arc;
/// use iron::audit::MemoryAuditStore;
/// use iron::controller::AppState;
/// use iron::host_services::HostServices;
/// use iron::logging::Logger;
/// use iron::prelude::*;
///
/// let state = AppState {
///     config: Config::new("blog"),
///     db: Database::memory(),
///     views: Arc::new(ViewEngine::new("views", false)),
///     sessions: Arc::new(SessionStore::new("_blog", 3600)),
///     logger: Logger::disabled(),
///     audit: MemoryAuditStore::new(),
///     host: HostServices::default(),
///     #[cfg(feature = "auth")]
///     auths: Default::default(),
/// };
/// assert_eq!(state.config.app_name, "blog");
/// ```
#[derive(Debug)]
pub struct AppState {
    /// The application configuration, including the layouts and limits.
    pub config: Config,
    /// The database handle shared by every request.
    pub db: Database,
    /// The compiled view engine, shared for its template cache.
    pub views: Arc<ViewEngine>,
    /// The session store and its cookie settings.
    pub sessions: Arc<SessionStore>,
    /// The request logger.
    pub logger: Logger,
    /// The audit store shared by requests and the host.
    pub audit: crate::audit::MemoryAuditStore,
    /// The host-adapter stores shared by every generation.
    pub host: crate::host_services::HostServices,
    /// The installed authentication services, keyed by scope name. The default
    /// scope is `"user"`.
    #[cfg(feature = "auth")]
    pub auths: BTreeMap<String, Arc<crate::auth::Auth>>,
}

/// Shared handle to [`AppState`].
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// use std::sync::Arc;
/// use iron::audit::MemoryAuditStore;
/// use iron::controller::{AppState, SharedState};
/// use iron::host_services::HostServices;
/// use iron::logging::Logger;
/// use iron::prelude::*;
///
/// fn shared(config: Config) -> SharedState {
///     Arc::new(AppState {
///         config,
///         db: Database::memory(),
///         views: Arc::new(ViewEngine::new("views", false)),
///         sessions: Arc::new(SessionStore::new("_blog", 3600)),
///         logger: Logger::disabled(),
///         audit: MemoryAuditStore::new(),
///         host: HostServices::default(),
///         #[cfg(feature = "auth")]
///         auths: Default::default(),
///     })
/// }
/// ```
pub type SharedState = Arc<AppState>;

/// What the client asked for.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// assert_eq!(Format::detect(&Request::get("/")), Format::Html);
/// assert_eq!(Format::Json.as_str(), "JSON");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// An HTML page.
    Html,
    /// JSON.
    Json,
    /// XML.
    Xml,
    /// Plain text.
    Text,
}

impl Format {
    /// `respond_to`: the first format the `Accept` header names, HTML when
    /// it names none of them.
    ///
    /// An HTML page wins over the others when the client accepts it, which
    /// is the order Rails' default `respond_to` block declares. A JSON body
    /// sent to the action (`is_json`) is JSON before the header is read.
    /// Quality factors are not interpreted: this is the same simple
    /// substring negotiation the HTML/JSON check always used.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let request = Request::get("/api/posts").header("accept", "application/json");
    /// assert_eq!(Format::detect(&request), Format::Json);
    /// ```
    pub fn detect(request: &Request) -> Format {
        Format::detect_parts(request.content_type(), request.headers.get("accept"))
    }

    /// The same negotiation from header values, without building a probe
    /// [`Request`] first. The server calls this before it has an iron request.
    pub(crate) fn detect_parts(content_type: Option<&str>, accept: Option<&str>) -> Format {
        if content_type == Some("application/json") {
            return Format::Json;
        }
        let Some(accept) = accept else {
            return Format::Html;
        };
        if Self::contains_ignore_ascii_case(accept, "text/html") {
            Format::Html
        } else if Self::contains_ignore_ascii_case(accept, "application/json") {
            Format::Json
        } else if Self::contains_ignore_ascii_case(accept, "application/xml")
            || Self::contains_ignore_ascii_case(accept, "text/xml")
        {
            Format::Xml
        } else if Self::contains_ignore_ascii_case(accept, "text/plain") {
            Format::Text
        } else {
            Format::Html
        }
    }

    /// `str::contains` without allocating a lowercased copy of the header.
    fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
        haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
    }

    /// The uppercase name used in logs and tests: `HTML`, `JSON`, ...
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// assert_eq!(Format::Xml.as_str(), "XML");
    /// assert_eq!(Format::Text.as_str(), "TEXT");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Html => "HTML",
            Format::Json => "JSON",
            Format::Xml => "XML",
            Format::Text => "TEXT",
        }
    }
}

/// The action a request reached: the resource that handled it and the
/// action that ran.
///
/// The two travel together — `posts`, `show` — so they are one argument
/// rather than two that could be passed in the wrong order.
///
/// Both fields are `Arc<str>` so a routed request can clone its target without
/// allocating. Code that compared a field to a string literal should use
/// `.as_ref()`; code that needs an owned `String` can call `.to_string()`.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// use iron::controller::Action;
///
/// let action = Action::new("posts", "show");
/// assert_eq!(action.controller.as_ref(), "posts");
/// assert_eq!(action.action.as_ref(), "show");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// Resource/controller name, also the view directory: `posts`.
    /// Shared so a request can clone its target without allocating twice.
    pub controller: Arc<str>,
    /// Action name as written in the route: `show`.
    pub action: Arc<str>,
}

impl Action {
    /// The action `controller#action`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// use iron::controller::Action;
    ///
    /// let action = Action::new("admin/posts", "index");
    /// assert_eq!(action.controller.as_ref(), "admin/posts");
    /// ```
    pub fn new(controller: impl Into<Arc<str>>, action: impl Into<Arc<str>>) -> Action {
        Action {
            controller: controller.into(),
            action: action.into(),
        }
    }
}

/// The parts of a request context that most requests never touch: view
/// assignments, a layout override, an unread body, a multipart form, the log
/// line shared with the error page, and the memoized signed-in user.
///
/// They live behind one lazy box so a plain request does not carry two empty
/// trees, a layout slot, and the auth cache inline in every request future.
#[derive(Debug, Default)]
struct ContextExtras {
    body_stream: Option<Box<crate::http::RequestBodyStream>>,
    multipart: Option<Box<MultipartForm>>,
    assigns: Assigns,
    layout: Option<Box<str>>,
    layout_explicit: bool,
    request_log: Option<Box<crate::logging::LogHandle>>,
    /// The signed-in user this request already loaded, or `Some(None)` when it
    /// loaded and found no one. Devise memoizes `current_user` for the same
    /// reason: a layout, a policy and an action should not each pay a read.
    #[cfg(feature = "auth")]
    auth_user: std::sync::Mutex<Option<Option<Box<crate::auth::PublicUser>>>>,
}

fn empty_assigns() -> &'static Assigns {
    static EMPTY: std::sync::OnceLock<Assigns> = std::sync::OnceLock::new();
    EMPTY.get_or_init(Assigns::new)
}

/// Everything an action can see about the current request.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// fn route_label(context: &Context) -> String {
///     format!("{}#{}", context.target.controller, context.target.action)
/// }
/// ```
#[derive(Debug)]
pub struct Context {
    /// The inbound request, including its headers and body.
    pub request: Request,
    /// The parsed parameters, including the captured path segments.
    pub params: Params,
    /// The session loaded for this request.
    pub session: Session,
    /// Where the request was routed: the resource, the action and the
    /// pattern. One owner, so the three cannot disagree.
    pub target: Action,
    /// The negotiated response format.
    pub format: Format,
    state: SharedState,
    routes: Arc<RouteTable>,
    status: Status,
    extras: std::sync::OnceLock<Box<ContextExtras>>,
}

impl Context {
    /// Build a context from a routed request and the shared services.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// use std::sync::Arc;
    /// use iron::controller::{Action, SharedState};
    /// use iron::router::RouteTable;
    ///
    /// fn build(
    ///     request: Request,
    ///     params: Params,
    ///     session: Session,
    ///     state: SharedState,
    /// ) -> Context {
    ///     Context::new(
    ///         request,
    ///         params,
    ///         session,
    ///         state,
    ///         Arc::new(RouteTable::new()),
    ///         Action::new("posts", "show"),
    ///     )
    /// }
    /// ```
    pub fn new(
        request: Request,
        params: Params,
        session: Session,
        state: SharedState,
        routes: Arc<RouteTable>,
        target: Action,
    ) -> Context {
        let format = Format::detect(&request);
        Context::new_with_format(request, params, session, state, routes, target, format)
    }

    /// Build a context when the dispatcher already negotiated the format from
    /// the same request headers. The public constructor still detects it.
    pub(crate) fn new_with_format(
        request: Request,
        params: Params,
        session: Session,
        state: SharedState,
        routes: Arc<RouteTable>,
        target: Action,
        format: Format,
    ) -> Context {
        Context {
            request,
            params,
            session,
            target,
            format,
            state,
            routes,
            status: Status::OK,
            extras: std::sync::OnceLock::new(),
        }
    }

    /// The cold parts, created on first use.
    #[cfg(feature = "auth")]
    fn extras(&self) -> &ContextExtras {
        self.extras
            .get_or_init(|| Box::new(ContextExtras::default()))
    }

    fn extras_mut(&mut self) -> &mut ContextExtras {
        let _ = self
            .extras
            .get_or_init(|| Box::new(ContextExtras::default()));
        self.extras.get_mut().expect("extras just initialised")
    }

    // ----- services -------------------------------------------------------

    /// The shared services behind this context.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// use iron::controller::SharedState;
    ///
    /// fn shared(context: &Context) -> &SharedState {
    ///     context.state()
    /// }
    /// ```
    pub fn state(&self) -> &SharedState {
        &self.state
    }

    /// The application configuration.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn layout(context: &Context) -> Option<String> {
    ///     context.config().default_layout.clone()
    /// }
    /// ```
    pub fn config(&self) -> &Config {
        &self.state.config
    }

    /// The database handle.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn database(context: &Context) -> &Database {
    ///     context.db()
    /// }
    /// ```
    pub fn db(&self) -> &Database {
        &self.state.db
    }

    /// The request logger.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn log(context: &Context) {
    ///     context.logger().info("rendered posts#index");
    /// }
    /// ```
    pub fn logger(&self) -> &Logger {
        &self.state.logger
    }

    /// The compiled route table, for URL helpers.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn posts_path(context: &Context) -> Option<&str> {
    ///     context.routes().pattern("posts")
    /// }
    /// ```
    pub fn routes(&self) -> &RouteTable {
        &self.routes
    }

    /// Take the unread request body, when the route streams it.
    ///
    /// A route registered with
    /// [`Router::stream_bodies`](crate::router::Router::stream_bodies) does
    /// not buffer its body. The action calls this once and reads
    /// [`RequestBodyStream::next_chunk`](crate::http::RequestBodyStream::next_chunk); the
    /// route's byte cap is enforced as chunks arrive. A buffered route has
    /// already read the body into `request.body`, so this returns `None`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::prelude::*;
    /// # async fn read(context: &mut Context) -> iron::Result<()> {
    /// let Some(mut body) = context.take_body_stream() else {
    ///     return Err(Error::bad_request("this route buffers its body"));
    /// };
    /// while let Some(chunk) = body.next_chunk().await {
    ///     let _chunk = chunk?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn take_body_stream(&mut self) -> Option<crate::http::RequestBodyStream> {
        self.extras_mut().body_stream.take().map(|body| *body)
    }

    pub(crate) fn attach_body_stream(&mut self, body: Box<crate::http::RequestBodyStream>) {
        self.extras_mut().body_stream = Some(body);
    }

    // ----- params ---------------------------------------------------------

    /// A scalar parameter as a string slice, if it is present.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn slug(context: &Context) -> Option<&str> {
    ///     context.param("slug")
    /// }
    /// ```
    pub fn param(&self, key: &str) -> Option<&str> {
        self.params.str(key)
    }

    /// A scalar parameter as an owned string, empty when missing.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn page(context: &Context) -> String {
    ///     context.string("page")
    /// }
    /// ```
    pub fn string(&self, key: &str) -> String {
        self.params.string(key)
    }

    /// A required scalar parameter, 400 when missing.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn title(context: &Context) -> Result<&str> {
    ///     context.require("post[title]")
    /// }
    /// ```
    pub fn require(&self, key: &str) -> Result<&str> {
        self.params.require_str(key)
    }

    /// The `:id` path parameter, 400 when missing or not an integer.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn post_id(context: &Context) -> Result<i64> {
    ///     context.id()
    /// }
    /// ```
    pub fn id(&self) -> Result<i64> {
        self.params.i64("id")
    }

    /// A nested parameter object, e.g. `params["post"]`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn post(context: &Context) -> Option<&Params> {
    ///     context.nested("post")
    /// }
    /// ```
    pub fn nested(&self, key: &str) -> Option<&Params> {
        self.params.nested(key)
    }

    /// Strong parameters, for a field list that is dynamic at runtime.
    ///
    /// In an action, prefer [`strong_params!`](crate::strong_params), which
    /// writes the object and field names once:
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn attributes(context: &Context) -> Result<Params> {
    ///     Ok(strong_params!(context, post: title, body))
    /// }
    ///
    /// // The method is for a field list not known until runtime.
    /// fn dynamic_attributes(context: &Context, allowed: &[&str]) -> Result<Params> {
    ///     context.permit("post", allowed)
    /// }
    /// ```
    pub fn permit(&self, key: &str, allowed: &[&str]) -> Result<Params> {
        Ok(self.params.require(key)?.permit(allowed))
    }

    // ----- session and flash ---------------------------------------------

    /// The session for this request.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn signed_in(context: &Context) -> bool {
    ///     context.session().get("user_id").is_some()
    /// }
    /// ```
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The installed authentication service, when the application has one.
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn installed(context: &Context) -> bool {
    ///     context.auth().is_some()
    /// }
    /// ```
    #[cfg(feature = "auth")]
    pub fn auth(&self) -> Option<&crate::auth::Auth> {
        self.state
            .auths
            .get(iron_auth_core::DEFAULT_SCOPE)
            .map(Arc::as_ref)
    }

    /// The installed authentication service for one named scope, when the app
    /// has that scope.
    #[cfg(feature = "auth")]
    pub fn auth_scope(&self, scope: &str) -> Option<&crate::auth::Auth> {
        self.state.auths.get(scope).map(Arc::as_ref)
    }

    /// The signed-in user for this request, loaded through the installed auth
    /// service.
    ///
    /// This is the controller-side counterpart to an auth page: a filter can
    /// call it, assign the result and reject the request when it is `None`.
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// # async fn demo(context: &Context) -> Result<()> {
    /// let user = context.current_user().await?;
    /// # let _ = user;
    /// # Ok(()) }
    /// ```
    #[cfg(feature = "auth")]
    pub async fn current_user(&self) -> Result<Option<crate::auth::PublicUser>> {
        if let Some(cached) = self.cached_current_user() {
            return Ok(cached);
        }
        let Some(auth) = self.auth() else {
            return Ok(None);
        };
        let loaded = auth.current_user(&self.session).await.map_err(|error| {
            let message = error.message().to_string();
            if error.status().is_server_error() {
                Error::internal(message)
            } else {
                Error::unauthorized(message)
            }
        });
        if let Ok(user) = &loaded {
            self.cache_current_user(user.clone());
        }
        loaded
    }

    #[cfg(feature = "auth")]
    fn cached_current_user(&self) -> Option<Option<crate::auth::PublicUser>> {
        self.extras
            .get()?
            .auth_user
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|cached| cached.as_ref().map(|user| (**user).clone()))
    }

    #[cfg(feature = "auth")]
    fn cache_current_user(&self, user: Option<crate::auth::PublicUser>) {
        self.preload_current_user_boxed(user.map(Box::new));
    }

    /// Seed the request cache when the dispatcher already loaded the user for
    /// remember-me resume. Internal to the request pipeline. The user is boxed
    /// so the request pipeline does not carry the user's inline fields in its
    /// future state.
    #[cfg(feature = "auth")]
    pub(crate) fn preload_current_user_boxed(&self, user: Option<Box<crate::auth::PublicUser>>) {
        *self
            .extras()
            .auth_user
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(user);
    }

    /// The session, mutably, for a filter or action that writes to it.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn sign_in(context: &mut Context, user_id: &str) {
    ///     context.session_mut().set("user_id", user_id);
    /// }
    /// ```
    pub fn session_mut(&mut self) -> &mut Session {
        #[cfg(feature = "auth")]
        {
            // A controller that signs in, signs out or rotates the session must
            // not keep the user loaded before that change.
            if let Some(extras) = self.extras.get_mut() {
                *extras
                    .auth_user
                    .get_mut()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            }
        }
        &mut self.session
    }

    /// The flash messages carried by the session.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn notice(context: &Context) -> Option<&str> {
    ///     context.flash().get("notice")
    /// }
    /// ```
    pub fn flash(&self) -> &Flash {
        self.session.flash()
    }

    /// The flash messages, mutably.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn saved(context: &mut Context) {
    ///     context.flash_mut().notice("Post was saved.");
    /// }
    /// ```
    pub fn flash_mut(&mut self) -> &mut Flash {
        self.session.flash_mut()
    }

    /// This session's CSRF token, for a form's hidden field.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn token(context: &Context) -> &str {
    ///     context.csrf_token()
    /// }
    /// ```
    pub fn csrf_token(&self) -> &str {
        self.session.csrf_token()
    }

    /// Reject a state-changing request whose authenticity token does not match
    /// the one bound to this session.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn check(context: &Context) -> Result<()> {
    ///     context.verify_csrf()
    /// }
    /// ```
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

    /// Assign a JSON value to a template variable.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn assign_title(context: &mut Context) {
    ///     context.assign("title", json!("Hello"));
    /// }
    /// ```
    pub fn assign(&mut self, name: impl Into<String>, value: Json) {
        self.extras_mut().assigns.insert(name.into(), value);
    }

    /// Assign any serialisable value, which is the usual case for models.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn assign_titles(context: &mut Context) -> Result<()> {
    ///     context.assign_json("titles", &vec!["Hello".to_string()])
    /// }
    /// ```
    pub fn assign_json<T: Serialize + ?Sized>(
        &mut self,
        name: impl Into<String>,
        value: &T,
    ) -> Result<()> {
        let json = serde_json::to_value(value)
            .map_err(|err| Error::internal(format!("could not serialise view variable: {err}")))?;
        self.assign(name, json);
        Ok(())
    }

    /// The template variables assigned so far.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn has_title(context: &Context) -> bool {
    ///     context.assigns().get("title").is_some()
    /// }
    /// ```
    pub fn assigns(&self) -> &Assigns {
        match self.extras.get() {
            Some(extras) => &extras.assigns,
            None => empty_assigns(),
        }
    }

    /// Read a view variable back, useful in filter chains.
    /// Read a template variable back, for a filter that inspects one.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn title(context: &Context) -> Option<&Value> {
    ///     context.assigned("title")
    /// }
    /// ```
    pub fn assigned(&self, name: &str) -> Option<&Json> {
        self.extras
            .get()
            .and_then(|extras| extras.assigns.get(name))
    }

    // ----- responses ------------------------------------------------------

    /// The negotiated format, for an explicit `respond_to` branch.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn negotiated(context: &Context) -> Format {
    ///     context.format()
    /// }
    /// ```
    pub fn format(&self) -> Format {
        self.format
    }

    /// Rails' `respond_to do |format| … end`, as a closure over the
    /// negotiated [`Format`].
    ///
    /// ```ignore
    /// self.ctx.respond_to(|format| match format {
    ///     Format::Html => self.ctx.render(),
    ///     Format::Json => self.ctx.render_json(&json!(posts)),
    ///     Format::Xml => self.ctx.render_xml(posts_xml),
    ///     Format::Text => self.ctx.render_text("posts"),
    /// })
    /// ```
    ///
    /// The fragment is `ignore`d because it is a method body: `self`, `posts`
    /// and `posts_xml` are the action's bindings, not a program. The compiled
    /// example below is the runnable form.
    ///
    /// The closure must answer every format it declares, because Rust has no
    /// method-missing fallback: a branch that returns `None` is not possible.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn show(context: &Context) -> Result<Response> {
    ///     context.respond_to(|format| match format {
    ///         Format::Json => Response::json(&json!({"ok": true})),
    ///         _ => Ok(Response::text("ok")),
    ///     })
    /// }
    /// ```
    pub fn respond_to<F>(&self, answer: F) -> Result<Response>
    where
        F: FnOnce(Format) -> Result<Response>,
    {
        answer(self.format)
    }

    /// Set the status used by the next `render`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn created(context: &mut Context) {
    ///     context.set_status(Status::CREATED);
    /// }
    /// ```
    pub fn set_status(&mut self, status: Status) {
        self.status = status;
    }

    /// The status the next render uses.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn current(context: &Context) -> Status {
    ///     context.status()
    /// }
    /// ```
    pub fn status(&self) -> Status {
        self.status
    }

    /// Use a specific layout for this render.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn wide(context: &mut Context) {
    ///     context.set_layout("wide");
    /// }
    /// ```
    pub fn set_layout(&mut self, layout: impl Into<String>) {
        let extras = self.extras_mut();
        extras.layout = Some(layout.into().into_boxed_str());
        extras.layout_explicit = true;
    }

    /// Render without any layout.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn bare(context: &mut Context) {
    ///     context.without_layout();
    /// }
    /// ```
    pub fn without_layout(&mut self) {
        let extras = self.extras_mut();
        extras.layout = None;
        extras.layout_explicit = true;
    }

    /// The template this action renders by convention: `posts/index`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn template(context: &Context) -> String {
    ///     context.default_template()
    /// }
    /// ```
    pub fn default_template(&self) -> String {
        format!("{}/{}", self.target.controller, self.target.action)
    }

    /// Render `controller/action`, inside the default layout.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn index(context: &mut Context) -> Result<Response> {
    ///     context.render()
    /// }
    /// ```
    pub fn render(&mut self) -> Result<Response> {
        let template = self.default_template();
        self.render_template(&template)
    }

    /// Render a named template.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn show(context: &mut Context) -> Result<Response> {
    ///     context.render_template("posts/show")
    /// }
    /// ```
    pub fn render_template(&mut self, template: &str) -> Result<Response> {
        let status = self.status;
        self.render_template_with_status(template, status)
    }

    /// Render a named template with `status` instead of the context's status.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn missing(context: &mut Context) -> Result<Response> {
    ///     context.render_template_with_status("errors/not_found", Status::NOT_FOUND)
    /// }
    /// ```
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
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn atom(context: &mut Context) -> Result<Response> {
    ///     context.render_template_with_content_type(
    ///         "posts/index",
    ///         Status::OK,
    ///         "application/xhtml+xml",
    ///     )
    /// }
    /// ```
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
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn body(context: &mut Context) -> Result<String> {
    ///     context.render_to_string("posts/index")
    /// }
    /// ```
    pub fn render_to_string(&mut self, template: &str) -> Result<String> {
        let assigns = self.view_assigns();
        let layout = match self.extras.get() {
            Some(extras) if extras.layout_explicit => extras.layout.as_deref(),
            _ => self.state.config.default_layout.as_deref(),
        };
        self.state.views.render_layout(template, layout, &assigns)
    }

    /// Every variable a template can see, including the framework's own.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn variables(context: &Context) -> Assigns {
    ///     context.view_assigns()
    /// }
    /// ```
    pub fn view_assigns(&self) -> Assigns {
        let mut assigns = self.assigns().clone();
        assigns.insert("flash".to_string(), self.session.flash().to_json());
        assigns.insert(
            "csrf_token".to_string(),
            Json::String(self.session.csrf_token().to_string()),
        );
        assigns.insert(
            "controller".to_string(),
            Json::String(self.target.controller.to_string()),
        );
        assigns.insert(
            "action".to_string(),
            Json::String(self.target.action.to_string()),
        );
        assigns.insert(
            "current_path".to_string(),
            Json::String(self.request.path.clone()),
        );
        assigns.insert("urls".to_string(), self.routes.url_map(&self.params));
        assigns
    }

    /// Render JSON with a 200.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn show(context: &mut Context) -> Result<Response> {
    ///     context.render_json(&json!({"id": 1, "title": "Hello"}))
    /// }
    /// ```
    pub fn render_json(&mut self, value: &Json) -> Result<Response> {
        Response::json(value)
    }

    /// Render JSON with an explicit status.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn created(context: &mut Context) -> Result<Response> {
    ///     context.render_json_status(&json!({"id": 1}), Status::CREATED)
    /// }
    /// ```
    pub fn render_json_status(&mut self, value: &Json, status: Status) -> Result<Response> {
        Response::json(value).map(|response| response.with_status(status))
    }

    /// Render an RFC 9457 problem response.
    ///
    /// The problem's status is the response status and the content type is
    /// `application/problem+json`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn missing(context: &mut Context) -> Result<Response> {
    ///     context.render_problem(
    ///         &Problem::new(Status::NOT_FOUND, "Post not found")
    ///             .detail("The post may have been deleted."),
    ///     )
    /// }
    /// ```
    pub fn render_problem(&mut self, problem: &Problem) -> Result<Response> {
        problem.response()
    }

    /// Render a value as XML with the response's status: Rails'
    /// `render xml: @post`.
    ///
    /// The value is serialised through `serde_json`, then written as an XML
    /// document whose root is the type's name (`Post` → `post`). An object
    /// key becomes a child element, an array repeats the singular element
    /// (`comments` → `<comment>…</comment>`), and a `null` is omitted.
    /// This is Rails' `to_xml` shape without its type attributes
    /// (`type="integer"`) or `nil="true"`: the model's fields are the
    /// same, but the attributes are an XML builder's, which iron does not
    /// ship. Values are XML-escaped. A `Vec<T>` is `<records
    /// type="array">` with `<record>` children; Rails would use the
    /// element's own plural, which needs a singular/plural pair at the
    /// call site rather than only a type name.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn show(context: &mut Context) -> Result<Response> {
    ///     context.render_xml(&json!({"id": 1, "title": "Hello"}))
    /// }
    /// ```
    pub fn render_xml<T: Serialize>(&mut self, value: &T) -> Result<Response> {
        let json = serde_json::to_value(value)
            .map_err(|err| Error::internal(format!("could not serialise XML: {err}")))?;
        let root = xml_root::<T>();
        let mut body = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        write_xml_root(&mut body, &root, &json);
        Ok(Response::xml(body).with_status(self.status))
    }

    /// Render plain text with the response's status (`render plain:`).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn plain(context: &mut Context) -> Result<Response> {
    ///     context.render_text("Hello")
    /// }
    /// ```
    pub fn render_text(&mut self, body: impl Into<String>) -> Result<Response> {
        Ok(Response::text(body).with_status(self.status))
    }

    /// Start a streamed body: this is the controller's half of
    /// [`Response::stream`], with the action's status.
    ///
    /// A streamed action is a response whose chunks leave as they are
    /// produced. Set the content type on the returned response with
    /// [`Response::with_header`] when it is not the default
    /// `application/octet-stream`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// use futures_util::Stream;
    ///
    /// fn stream<S>(context: &mut Context, chunks: S) -> Response
    /// where
    ///     S: Stream<Item = Result<Vec<u8>>> + Send + 'static,
    /// {
    ///     context.stream(chunks)
    /// }
    /// ```
    pub fn stream<S>(&mut self, chunks: S) -> Response
    where
        S: futures_util::Stream<Item = Result<Vec<u8>>> + Send + 'static,
    {
        Response::stream(chunks).with_status(self.status)
    }

    /// Start a server-sent event stream: the controller's half of
    /// [`Response::sse`].
    ///
    /// The response carries `text/event-stream`, `cache-control: no-cache`
    /// and `x-accel-buffering: no`, so a browser's `EventSource` receives each
    /// event as it is produced.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// use futures_util::stream;
    ///
    /// fn updates(context: &mut Context) -> Response {
    ///     context.sse(stream::iter(vec![
    ///         SseEvent::data("hello").event("greeting"),
    ///         SseEvent::comment("keep-alive"),
    ///     ]))
    /// }
    /// ```
    pub fn sse<S>(&mut self, events: S) -> Response
    where
        S: futures_util::Stream<Item = SseEvent> + Send + 'static,
    {
        Response::sse(events)
    }

    /// 302 to another path, the usual end of a `create`/`update`/`destroy`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn back_to_list(context: &mut Context) -> Response {
    ///     context.redirect_to("/posts")
    /// }
    /// ```
    pub fn redirect_to(&mut self, location: impl Into<String>) -> Response {
        Response::redirect(location)
    }

    /// 303 to another path, for after a successful form submission.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn after_create(context: &mut Context) -> Response {
    ///     context.redirect_to_see_other("/posts/1")
    /// }
    /// ```
    pub fn redirect_to_see_other(&mut self, location: impl Into<String>) -> Response {
        let mut response = Response::redirect(location);
        response.status = Status::SEE_OTHER;
        response
    }

    /// Redirect to the referring page, or a fallback.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn back(context: &mut Context) -> Response {
    ///     context.redirect_back("/posts")
    /// }
    /// ```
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

    /// A `204 No Content` response.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn destroyed(context: &mut Context) -> Response {
    ///     context.no_content()
    /// }
    /// ```
    pub fn no_content(&mut self) -> Response {
        Response::no_content()
    }

    /// Rails' `head :no_content`: the status, no body and no content type.
    ///
    /// This is what a `HEAD` request, a 204 and a 304 need: a body is either
    /// forbidden or pointless, and a content type would claim one exists.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn head_ok(context: &mut Context) -> Response {
    ///     context.head(Status::OK)
    /// }
    /// ```
    pub fn head(&mut self, status: Status) -> Response {
        Response::new(status)
    }

    /// The response the exception handler produces for an error.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn page(context: &Context, error: &Error) -> Response {
    ///     context.error_page(error)
    /// }
    /// ```
    pub fn error_page(&self, error: &Error) -> Response {
        if let Some(log) = self
            .extras
            .get()
            .and_then(|extras| extras.request_log.as_deref())
        {
            log.error(
                &self.target.controller,
                &self.target.action,
                error.message(),
            );
        } else {
            self.state.logger.error(
                &self.target.controller,
                &self.target.action,
                error.message(),
            );
        }
        crate::server::error_response(error, self.format, self.state.config.show_exceptions)
    }

    /// 404 for a record that does not exist.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn missing(context: &Context) -> Error {
    ///     context.not_found("Post not found")
    /// }
    /// ```
    pub fn not_found(&self, message: impl Into<String>) -> Error {
        Error::not_found(message)
    }

    /// The request being handled.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn method(context: &Context) -> Method {
    ///     context.request().method
    /// }
    /// ```
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// The `multipart/form-data` parts of the request body.
    ///
    /// This is where an uploaded file is: params carry the text fields of the
    /// same form, and a file is bytes rather than a string. The dispatcher has
    /// already parsed the body, so this reads the form rather than scanning it
    /// again.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn cover(context: &Context) -> Result<&MultipartForm> {
    ///     context.multipart()
    /// }
    /// ```
    pub fn multipart(&self) -> Result<&MultipartForm> {
        self.extras
            .get()
            .and_then(|extras| extras.multipart.as_deref())
            .ok_or_else(|| Error::bad_request("expected a multipart/form-data request body"))
    }

    /// Attach a parsed multipart body. The dispatcher does this before the
    /// action runs; a test that builds a context by hand can do the same.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn attach(context: &mut Context, form: MultipartForm) {
    ///     context.attach_multipart(form);
    /// }
    /// ```
    pub fn attach_multipart(&mut self, form: MultipartForm) {
        self.extras_mut().multipart = Some(Box::new(form));
    }

    /// Attach the request's log buffer, so an error line shares its write.
    pub(crate) fn attach_request_log(&mut self, log: crate::logging::LogHandle) {
        self.extras_mut().request_log = Some(Box::new(log));
    }

    /// One request header, if present.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn accept(context: &Context) -> Option<&str> {
    ///     context.header("accept")
    /// }
    /// ```
    pub fn header(&self, name: &str) -> Option<&str> {
        self.request.headers.get(name)
    }

    /// Record one audit event for this request.
    ///
    /// The actor, action and subject are the caller's labels. The request's
    /// `x-request-id` header, when present, becomes the event's request id,
    /// and the host clock supplies the millisecond timestamp. The event is
    /// appended to the application's audit store.
    ///
    /// # Errors
    ///
    /// Returns an internal error when a label is empty or the store fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn create(context: &Context) -> Result<()> {
    ///     context.record_audit("user:7", "create", "post:3")?;
    ///     Ok(())
    /// }
    /// ```
    pub fn record_audit(
        &self,
        actor: impl Into<String>,
        action: impl Into<String>,
        subject: impl Into<String>,
    ) -> Result<crate::audit::AuditEvent> {
        self.record_audit_with_changes(actor, action, subject, Vec::new())
    }

    /// Record one audit event with changed fields.
    ///
    /// This is [`Context::record_audit`] plus the
    /// [`Change`](crate::audit::Change) list a PaperTrail-style history needs.
    /// The caller normally builds the list with [`diff`](crate::audit::diff).
    ///
    /// # Errors
    ///
    /// Returns an internal error when a label is empty or the store fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn update(context: &Context) -> Result<()> {
    ///     let change = iron::audit::Change::added("title", "New".into()).unwrap();
    ///     context.record_audit_with_changes("user:7", "update", "post:3", vec![change])?;
    ///     Ok(())
    /// }
    /// ```
    pub fn record_audit_with_changes(
        &self,
        actor: impl Into<String>,
        action: impl Into<String>,
        subject: impl Into<String>,
        changes: Vec<crate::audit::Change>,
    ) -> Result<crate::audit::AuditEvent> {
        let mut event =
            crate::audit::AuditEvent::new(actor, action, subject, crate::time::now_millis())
                .map_err(|error| Error::internal(error.to_string()))?;
        if let Some(request_id) = self.header("x-request-id").filter(|id| !id.is_empty()) {
            event = event.with_request_id(request_id);
        }
        self.state
            .audit
            .record(event.with_changes(changes))
            .map_err(|error| Error::internal(error.to_string()))
    }

    /// Every request header.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn headers(context: &Context) -> &HeaderMap {
    ///     context.headers()
    /// }
    /// ```
    pub fn headers(&self) -> &HeaderMap {
        &self.request.headers
    }

    /// The (possibly rewritten) request method.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn verb(context: &Context) -> Method {
    ///     context.method()
    /// }
    /// ```
    pub fn method(&self) -> Method {
        self.request.method
    }

    // ----- internals ------------------------------------------------------

    /// Persist the session and its flash into the response.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn finish(context: &mut Context, response: &mut Response) {
    ///     context.commit_session(response);
    /// }
    /// ```
    pub fn commit_session(&mut self, response: &mut Response) {
        let sessions = self.state.sessions.clone();
        sessions.commit(&mut self.session, response);
    }
}

/// The XML root element for a serialised type: `Post` → `post`.
fn xml_root<T>() -> String {
    let name = std::any::type_name::<T>();
    if name.starts_with("alloc::vec::Vec<") || name.starts_with("std::vec::Vec<") {
        return "records".to_string();
    }
    let last = crate::inflect::demodulize(name);
    let last = last.split('<').next().unwrap_or(last);
    let name = crate::inflect::underscore(last);
    if name.is_empty() {
        "record".to_string()
    } else {
        name
    }
}

fn write_xml_root(out: &mut String, root: &str, value: &Json) {
    match value {
        Json::Array(items) => {
            let name = xml_element(root);
            out.push_str(&format!("<{name} type=\"array\">"));
            let item_name = if name == "records" {
                "record".to_string()
            } else {
                crate::inflect::singularize_last(&name)
            };
            for item in items {
                write_xml(out, &item_name, item);
            }
            out.push_str(&format!("</{name}>"));
        }
        other => write_xml(out, root, other),
    }
}

fn write_xml(out: &mut String, name: &str, value: &Json) {
    let name = xml_element(name);
    match value {
        Json::Object(object) => {
            if object.is_empty() {
                out.push_str(&format!("<{name}/>"));
                return;
            }
            out.push_str(&format!("<{name}>"));
            for (key, child) in object {
                write_xml(out, key, child);
            }
            out.push_str(&format!("</{name}>"));
        }
        Json::Array(items) => {
            let item_name = crate::inflect::singularize_last(&name);
            for item in items {
                write_xml(out, &item_name, item);
            }
        }
        Json::Null => {}
        Json::Bool(boolean) => element(out, &name, if *boolean { "true" } else { "false" }),
        Json::Number(number) => element(out, &name, &number.to_string()),
        Json::String(text) => element(out, &name, text),
    }
}

fn element(out: &mut String, name: &str, text: &str) {
    out.push_str(&format!("<{name}>{}</{name}>", escape_xml(text)));
}

fn escape_xml(text: &str) -> String {
    crate::http::escape_html(text)
}

/// An XML element name from an attribute name: anything that is not a
/// letter, digit, `_`, `-` or `.` becomes `_`, and a leading digit is
/// prefixed so the document stays well-formed.
fn xml_element(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        let valid = ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.';
        if valid {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.starts_with(|ch: char| ch.is_ascii_digit() || ch == '-' || ch == '.') {
        out.insert(0, '_');
    }
    if out.is_empty() {
        "value".to_string()
    } else {
        out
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

/// Rails' `only`/`except` matching, shared by the three filter shapes.
fn in_scope(only: &[&'static str], except: &[&'static str], action: &str) -> bool {
    if only.is_empty() && except.is_empty() {
        true
    } else if !only.is_empty() {
        only.contains(&action)
    } else {
        !except.contains(&action)
    }
}

/// A `before_action`.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// let filter = Filter::new("require_login").except(&["index", "show"]);
/// assert_eq!(filter.name, "require_login");
/// assert!(!filter.applies_to("index"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// The hook name, matched to [`Controller::run_filter`].
    pub name: &'static str,
    /// Actions the filter runs for; empty means every action.
    pub only: Vec<&'static str>,
    /// Actions the filter skips.
    pub except: Vec<&'static str>,
}

impl Filter {
    /// A filter that runs for every action until `only`/`except` narrows it.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let filter = Filter::new("require_login");
    /// assert!(filter.applies_to("index"));
    /// ```
    pub fn new(name: &'static str) -> Filter {
        Filter {
            name,
            only: Vec::new(),
            except: Vec::new(),
        }
    }

    /// Run only for these actions.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let filter = Filter::new("require_login").only(&["create", "update"]);
    /// assert!(filter.applies_to("create"));
    /// ```
    pub fn only(mut self, actions: &[&'static str]) -> Filter {
        self.only = actions.to_vec();
        self
    }

    /// Run for every action except these.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let filter = Filter::new("require_login").except(&["index"]);
    /// assert!(!filter.applies_to("index"));
    /// ```
    pub fn except(mut self, actions: &[&'static str]) -> Filter {
        self.except = actions.to_vec();
        self
    }

    /// Whether the filter applies to `action` under `only`/`except`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// assert!(Filter::new("auth").only(&["show"]).applies_to("show"));
    /// ```
    pub fn applies_to(&self, action: &str) -> bool {
        in_scope(&self.only, &self.except, action)
    }
}

/// Rails' `skip_before_action :name, only: [:index]`.
///
/// A skip is matched by name against [`Controller::filters`]: a filter with
/// the same name does not run for the actions the skip names. A skip never
/// removes an around filter, which is what `skip_before_action` means in
/// Rails too. A skip for a filter a controller does not declare is
/// harmless, like an unknown filter name.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// let skip = FilterSkip::new("require_login").only(&["index"]);
/// assert_eq!(skip.name, "require_login");
/// assert!(skip.applies_to("index"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterSkip {
    /// The name of the filter to skip.
    pub name: &'static str,
    /// Actions the skip applies to; empty means every action.
    pub only: Vec<&'static str>,
    /// Actions the skip does not apply to.
    pub except: Vec<&'static str>,
}

impl FilterSkip {
    /// A skip for the named filter.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let skip = FilterSkip::new("require_login");
    /// assert!(skip.applies_to("show"));
    /// ```
    pub fn new(name: &'static str) -> FilterSkip {
        FilterSkip {
            name,
            only: Vec::new(),
            except: Vec::new(),
        }
    }

    /// Skip only for these actions.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let skip = FilterSkip::new("require_login").only(&["index"]);
    /// assert!(!skip.applies_to("show"));
    /// ```
    pub fn only(mut self, actions: &[&'static str]) -> FilterSkip {
        self.only = actions.to_vec();
        self
    }

    /// Skip for every action except these.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let skip = FilterSkip::new("require_login").except(&["index"]);
    /// assert!(!skip.applies_to("index"));
    /// assert!(skip.applies_to("show"));
    /// ```
    pub fn except(mut self, actions: &[&'static str]) -> FilterSkip {
        self.except = actions.to_vec();
        self
    }

    /// Whether the skip applies to `action` under `only`/`except`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// assert!(FilterSkip::new("auth").only(&["show"]).applies_to("show"));
    /// ```
    pub fn applies_to(&self, action: &str) -> bool {
        in_scope(&self.only, &self.except, action)
    }
}

/// Rails' `around_action :name, only: [..]`.
///
/// The filter itself is [`Controller::around_filter`] and
/// [`Controller::after_around_filter`], not a value here: the action runs
/// between the two calls, so the value only has to name the filter and
/// scope it to actions.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// let filter = AroundFilter::new("in_transaction").except(&["index"]);
/// assert_eq!(filter.name, "in_transaction");
/// assert!(!filter.applies_to("index"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AroundFilter {
    /// The hook name, matched to the controller's around hooks.
    pub name: &'static str,
    /// Actions wrapped; empty means every action.
    pub only: Vec<&'static str>,
    /// Actions not wrapped.
    pub except: Vec<&'static str>,
}

impl AroundFilter {
    /// An around filter that wraps every action until narrowed.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let filter = AroundFilter::new("in_transaction");
    /// assert!(filter.applies_to("create"));
    /// ```
    pub fn new(name: &'static str) -> AroundFilter {
        AroundFilter {
            name,
            only: Vec::new(),
            except: Vec::new(),
        }
    }

    /// Wrap only these actions.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let filter = AroundFilter::new("in_transaction").only(&["create"]);
    /// assert!(filter.applies_to("create"));
    /// ```
    pub fn only(mut self, actions: &[&'static str]) -> AroundFilter {
        self.only = actions.to_vec();
        self
    }

    /// Wrap every action except these.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let filter = AroundFilter::new("in_transaction").except(&["index"]);
    /// assert!(!filter.applies_to("index"));
    /// ```
    pub fn except(mut self, actions: &[&'static str]) -> AroundFilter {
        self.except = actions.to_vec();
        self
    }

    /// Whether the filter wraps `action` under `only`/`except`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// assert!(AroundFilter::new("auth").only(&["show"]).applies_to("show"));
    /// ```
    pub fn applies_to(&self, action: &str) -> bool {
        in_scope(&self.only, &self.except, action)
    }
}

/// What an around filter does before the action.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// fn decide(authenticated: bool) -> AroundDecision {
///     if authenticated {
///         AroundDecision::Continue
///     } else {
///         AroundDecision::Respond(Response::redirect("/login"))
///     }
/// }
/// ```
#[derive(Debug)]
pub enum AroundDecision {
    /// Run the action, then this filter's after hook.
    Continue,
    /// Answer without running the action, and without this filter's after
    /// hook: that is Rails' `around_action` returning before `yield`.
    Respond(Response),
}

/// Implemented by every controller.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// struct PostsController {
///     ctx: Context,
/// }
///
/// #[iron::controller]
/// impl PostsController {
///     async fn index(&mut self) -> Result<Response> {
///         Ok(Response::text("posts"))
///     }
/// }
/// ```
#[async_trait]
pub trait Controller: Sized + Send + 'static {
    /// Build the controller around the request context.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn build<C: Controller>(context: Context) -> C {
    ///     C::new(context)
    /// }
    /// ```
    fn new(context: Context) -> Self;

    /// The context, for the framework's pipeline.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn context_of<C: Controller>(controller: &C) -> &Context {
    ///     controller.context()
    /// }
    /// ```
    fn context(&self) -> &Context;

    /// The context, mutably, for actions and filters.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn context_mut_of<C: Controller>(controller: &mut C) -> &mut Context {
    ///     controller.context_mut()
    /// }
    /// ```
    fn context_mut(&mut self) -> &mut Context;

    /// The resource name; defaults to the type name minus `Controller`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn resource<C: Controller>() -> String {
    ///     C::controller_name()
    /// }
    /// ```
    fn controller_name() -> String {
        crate::inflect::controller_name_for_type(std::any::type_name::<Self>())
    }

    /// Filters to run before actions.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn filters<C: Controller>(controller: &C) -> Vec<Filter> {
    ///     controller.filters()
    /// }
    /// ```
    fn filters(&self) -> Vec<Filter> {
        Vec::new()
    }

    /// Execute one named filter. Unknown names are a no-op so a filter that
    /// exists only on some controllers is harmless.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn run<C: Controller>(controller: &mut C) -> Result<()> {
    ///     controller.run_filter("require_login").await
    /// }
    /// ```
    async fn run_filter(&mut self, name: &str) -> Result<()> {
        let _ = name;
        Ok(())
    }

    /// Rails' `skip_before_action`: named [`filters`](Controller::filters)
    /// that do not run for the actions each skip names.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn skips<C: Controller>(controller: &C) -> Vec<FilterSkip> {
    ///     controller.skipped_filters()
    /// }
    /// ```
    fn skipped_filters(&self) -> Vec<FilterSkip> {
        Vec::new()
    }

    /// Rails' `around_action`, outermost first.
    ///
    /// An around filter is two hooks because the action needs `&mut self`
    /// and Rust has no re-entrant mutable borrow: a `Next`-style future
    /// would have to hand the action a borrow of the controller while the
    /// hook still holds one. [`around_filter`](Controller::around_filter)
    /// runs before the action and
    /// [`after_around_filter`](Controller::after_around_filter) runs after
    /// it, with the action's result. The dispatcher runs the before hooks
    /// outermost-first and the after hooks inner-to-outer, which is Rails'
    /// nesting order; the action runs once, between them.
    ///
    /// A before hook that answers
    /// [`AroundDecision::Respond`] (or returns an error) skips the action
    /// and its own after hook, while the after hooks of the outer filters
    /// that did continue still run. That is Rails' around filter returning
    /// before `yield`, and an outer around filter still seeing that
    /// answer. An error from the action is passed to every entered after
    /// hook, so an after hook can replace it with a response (Rails'
    /// `rescue` inside `around_action`); a result left as an error still
    /// goes through `rescue_from` and the error page.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn arounds<C: Controller>(controller: &C) -> Vec<AroundFilter> {
    ///     controller.around_filters()
    /// }
    /// ```
    fn around_filters(&self) -> Vec<AroundFilter> {
        Vec::new()
    }

    /// The before half of an around filter. The default is a no-op that
    /// lets the action run.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn before<C: Controller>(controller: &mut C) -> Result<AroundDecision> {
    ///     controller.around_filter("in_transaction").await
    /// }
    /// ```
    async fn around_filter(&mut self, name: &'static str) -> Result<AroundDecision> {
        let _ = name;
        Ok(AroundDecision::Continue)
    }

    /// The after half of an around filter. It may replace the action's
    /// result, including turning an error into a response; the default
    /// leaves it untouched.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn after<C: Controller>(controller: &mut C, result: &mut Result<Response>) {
    ///     controller.after_around_filter("in_transaction", result).await;
    /// }
    /// ```
    async fn after_around_filter(&mut self, name: &'static str, result: &mut Result<Response>) {
        let _ = (name, result);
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
    /// The snippet is `ignore`d because it is an override's body, not a
    /// standalone program; the compiled example below puts the same override
    /// on a controller.
    ///
    /// The error is logged either way, so a rescue cannot hide a failure.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn rescue<C: Controller>(controller: &mut C, error: &Error) -> Option<Response> {
    ///     controller.rescue_from(error)
    /// }
    /// ```
    fn rescue_from(&mut self, error: &Error) -> Option<Response> {
        let _ = error;
        None
    }

    // ----- the seven RESTful actions --------------------------------------

    /// `GET /posts`: list the collection.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn index<C: Controller>(controller: &mut C) -> Result<Response> {
    ///     controller.index().await
    /// }
    /// ```
    async fn index(&mut self) -> Result<Response> {
        Err(self.unimplemented("index"))
    }

    /// `GET /posts/:id`: show one member.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn show<C: Controller>(controller: &mut C) -> Result<Response> {
    ///     controller.show().await
    /// }
    /// ```
    async fn show(&mut self) -> Result<Response> {
        Err(self.unimplemented("show"))
    }

    /// `GET /posts/new`: render the create form.
    ///
    /// `new` is taken by the constructor, so the action is `new_form`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn new_form<C: Controller>(controller: &mut C) -> Result<Response> {
    ///     controller.new_form().await
    /// }
    /// ```
    async fn new_form(&mut self) -> Result<Response> {
        Err(self.unimplemented("new"))
    }

    /// `POST /posts`: create a member from the form.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn create<C: Controller>(controller: &mut C) -> Result<Response> {
    ///     controller.create().await
    /// }
    /// ```
    async fn create(&mut self) -> Result<Response> {
        Err(self.unimplemented("create"))
    }

    /// `GET /posts/:id/edit`: render the update form.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn edit<C: Controller>(controller: &mut C) -> Result<Response> {
    ///     controller.edit().await
    /// }
    /// ```
    async fn edit(&mut self) -> Result<Response> {
        Err(self.unimplemented("edit"))
    }

    /// `PATCH /posts/:id`: update a member from the form.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn update<C: Controller>(controller: &mut C) -> Result<Response> {
    ///     controller.update().await
    /// }
    /// ```
    async fn update(&mut self) -> Result<Response> {
        Err(self.unimplemented("update"))
    }

    /// `DELETE /posts/:id`: destroy a member.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn destroy<C: Controller>(controller: &mut C) -> Result<Response> {
    ///     controller.destroy().await
    /// }
    /// ```
    async fn destroy(&mut self) -> Result<Response> {
        Err(self.unimplemented("destroy"))
    }

    /// Any action that is not one of the seven, for custom routes.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// async fn custom<C: Controller>(controller: &mut C) -> Result<Response> {
    ///     controller.action("preview").await
    /// }
    /// ```
    async fn action(&mut self, name: &str) -> Result<Response> {
        Err(self.unimplemented(name))
    }

    /// The 404 an unimplemented action returns, naming the controller and
    /// action so a missing route handler is obvious.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn missing<C: Controller>(controller: &C) -> Error {
    ///     controller.unimplemented("preview")
    /// }
    /// ```
    fn unimplemented(&self, action: &str) -> Error {
        Error::not_found(format!(
            "{}#{} is not implemented",
            crate::inflect::controller_struct_name(&self.context().target.controller),
            action
        ))
    }
}

/// Generate the `context`/`context_mut` boilerplate, for hand-written impls.
///
/// ```ignore
/// impl Controller for PostsController {
///     iron::controller_context!();
///     ...
/// }
/// ```
///
/// New controllers normally use [`#[iron::controller]`](macro@crate::controller)
/// instead: it writes the whole trait impl, not just these three methods.
///
/// The block is `ignore`d because it is a macro invocation inside an
/// application's controller impl, not a standalone program.
///
/// It expands to:
///
/// ```ignore
/// fn new(context: Context) -> Self { Self { ctx: context } }
/// fn context(&self) -> &Context { &self.ctx }
/// fn context_mut(&mut self) -> &mut Context { &mut self.ctx }
/// ```
///
/// The expansion is shown as the lines the macro emits, which is why it is
/// `ignore`d: it is not a complete program on its own.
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
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// use iron::controller::dispatch;
///
/// async fn handle<C: Controller>(context: Context) -> Result<Response> {
///     dispatch::<C>(context).await
/// }
/// ```
pub async fn dispatch<C: Controller>(context: Context) -> Result<Response> {
    let mut controller = C::new(context);
    let mut action = controller.context().target.action.clone();

    // A form posted with `_method=delete` reached the POST member route; the
    // request method has already been rewritten, so pick the real action.
    if action.as_ref() == "__method_override" {
        action = match controller.context().request.method {
            Method::Delete => Arc::from("destroy"),
            _ => Arc::from("update"),
        };
    }

    if let Err(error) = controller.context().verify_csrf() {
        let response = handle_error(&mut controller, &error);
        return finish(&mut controller, response);
    }

    let skips = controller.skipped_filters();
    let filters = controller.filters();
    for filter in filters {
        if !filter.applies_to(action.as_ref()) {
            continue;
        }
        if skips
            .iter()
            .any(|skip| skip.name == filter.name && skip.applies_to(action.as_ref()))
        {
            continue;
        }
        if let Err(error) = controller.run_filter(filter.name).await {
            let response = handle_error(&mut controller, &error);
            return finish(&mut controller, response);
        }
    }

    let arounds = controller.around_filters();
    let mut entered: Vec<&'static str> = Vec::new();
    // `None` means no around filter stopped the action. A stopped result is
    // stored only when one does, so the common request allocates no error
    // string for a result that is always replaced.
    let mut stopped: Option<Result<Response>> = None;
    for filter in &arounds {
        if !filter.applies_to(action.as_ref()) {
            continue;
        }
        match controller.around_filter(filter.name).await {
            Ok(AroundDecision::Continue) => entered.push(filter.name),
            Ok(AroundDecision::Respond(response)) => {
                stopped = Some(Ok(response));
                break;
            }
            Err(error) => {
                stopped = Some(Err(error));
                break;
            }
        }
    }
    let mut result = match stopped {
        Some(result) => result,
        None => run_action(&mut controller, action.as_ref()).await,
    };
    for name in entered.iter().rev() {
        controller.after_around_filter(name, &mut result).await;
    }

    match result {
        Ok(response) => finish(&mut controller, response),
        Err(error) => {
            let response = handle_error(&mut controller, &error);
            finish(&mut controller, response)
        }
    }
}

/// Run the action the request reached, once, inside the around filters.
async fn run_action<C: Controller>(controller: &mut C, action: &str) -> Result<Response> {
    match action {
        "index" => controller.index().await,
        "show" => controller.show().await,
        "new" => controller.new_form().await,
        "create" => controller.create().await,
        "edit" => controller.edit().await,
        "update" => controller.update().await,
        "destroy" => controller.destroy().await,
        other => controller.action(other).await,
    }
}

/// The controller's own answer for an error, or the framework's error page.
///
/// A handled error is logged too: `rescue_from` chooses the response, it does
/// not make a failure disappear from the log.
fn handle_error<C: Controller>(controller: &mut C, error: &Error) -> Response {
    crate::middleware::trace::controller_error();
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

fn finish<C: Controller>(controller: &mut C, mut response: Response) -> Result<Response> {
    if !controller.context().session().is_unused() {
        controller.context_mut().commit_session(&mut response);
    }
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
            audit: crate::audit::MemoryAuditStore::new(),
            host: crate::host_services::HostServices::default(),
            config,
            #[cfg(feature = "auth")]
            auths: BTreeMap::new(),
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
            audit: crate::audit::MemoryAuditStore::new(),
            host: crate::host_services::HostServices::default(),
            config,
            #[cfg(feature = "auth")]
            auths: BTreeMap::new(),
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
        ctx.target.action = "show".into();
        let response = dispatch::<Probe>(ctx).await.unwrap();
        assert_eq!(response.status, Status::NOT_FOUND);
    }

    #[cfg(feature = "auth")]
    #[tokio::test]
    async fn current_user_is_memoized_until_the_session_changes() {
        let mut ctx = context(state(), Method::Get, "/posts");
        let user = crate::auth::PublicUser {
            id: 7,
            email: "ada@example.com".to_string(),
            ..crate::auth::PublicUser::default()
        };
        ctx.preload_current_user_boxed(Some(Box::new(user.clone())));

        // The test state has no auth service, so a second success can only come
        // from the request cache.
        assert_eq!(ctx.current_user().await.unwrap(), Some(user.clone()));
        assert_eq!(ctx.current_user().await.unwrap(), Some(user));

        // A session change can sign the user out, so the cache must be cleared.
        ctx.session_mut();
        assert!(ctx.current_user().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn unimplemented_actions_are_404s() {
        let mut ctx = context(state(), Method::Get, "/posts/new");
        ctx.target.action = "new".into();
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
            audit: crate::audit::MemoryAuditStore::new(),
            host: crate::host_services::HostServices::default(),
            config,
            #[cfg(feature = "auth")]
            auths: BTreeMap::new(),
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
    fn xml_and_text_formats_are_detected() {
        assert_eq!(
            Format::detect(&Request::get("/").header("accept", "application/xml")),
            Format::Xml
        );
        assert_eq!(
            Format::detect(&Request::get("/").header("accept", "text/xml")),
            Format::Xml
        );
        assert_eq!(
            Format::detect(&Request::get("/").header("accept", "text/plain")),
            Format::Text
        );
        // HTML wins when the client accepts it, even beside XML.
        assert_eq!(
            Format::detect(&Request::get("/").header("accept", "application/xml, text/html")),
            Format::Html
        );
        // A browser's `*/*` is HTML, as it was before XML and text existed.
        assert_eq!(
            Format::detect(&Request::get("/").header("accept", "*/*")),
            Format::Html
        );
        assert_eq!(
            Format::detect(&Request::get("/").header("accept", "text/csv")),
            Format::Html
        );
    }

    #[test]
    fn respond_to_answers_the_negotiated_format() {
        let mut ctx = context(state(), Method::Get, "/posts");
        ctx.request = ctx.request.header("accept", "application/xml");
        ctx.format = Format::Xml;
        let response = ctx
            .respond_to(|format| Ok(Response::text(format.as_str())))
            .unwrap();
        assert_eq!(response.body_string(), "XML");

        ctx.format = Format::Json;
        let response = ctx
            .respond_to(|format| Ok(Response::text(format.as_str())))
            .unwrap();
        assert_eq!(response.body_string(), "JSON");
    }

    #[derive(serde::Serialize)]
    struct XmlPost {
        id: i64,
        title: String,
    }

    #[test]
    fn render_xml_and_text_set_status_and_content_type() {
        let mut ctx = context(state(), Method::Get, "/posts");
        ctx.set_status(Status::CREATED);

        let xml = ctx
            .render_xml(&XmlPost {
                id: 7,
                title: "Hi & <bye>".to_string(),
            })
            .unwrap();
        assert_eq!(xml.status, Status::CREATED);
        assert_eq!(xml.content_type(), Some("application/xml; charset=utf-8"));
        assert_eq!(
            xml.body_string(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><xml_post><id>7</id><title>Hi &amp; &lt;bye&gt;</title></xml_post>"
        );

        let list = ctx
            .render_xml(&vec![XmlPost {
                id: 1,
                title: "First".to_string(),
            }])
            .unwrap();
        assert_eq!(
            list.body_string(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><records type=\"array\"><record><id>1</id><title>First</title></record></records>"
        );

        let text = ctx.render_text("plain").unwrap();
        assert_eq!(text.status, Status::CREATED);
        assert_eq!(text.content_type(), Some("text/plain; charset=utf-8"));
        assert_eq!(text.body_string(), "plain");
    }

    #[test]
    fn xml_element_names_are_sanitised() {
        assert_eq!(xml_element("title"), "title");
        assert_eq!(xml_element("1st"), "_1st");
        assert_eq!(xml_element("a b<&\""), "a_b___");
        assert_eq!(xml_element(""), "value");
        assert_eq!(xml_element("-dash"), "_-dash");
    }

    #[tokio::test]
    async fn stream_keeps_the_actions_status() {
        let mut ctx = context(state(), Method::Get, "/posts");
        ctx.set_status(Status::ACCEPTED);
        let response = ctx.stream(futures_util::stream::iter(vec![Ok(b"a".to_vec())]));
        assert_eq!(response.status, Status::ACCEPTED);
        assert!(response.is_streaming());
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
            audit: crate::audit::MemoryAuditStore::new(),
            host: crate::host_services::HostServices::default(),
            config,
            #[cfg(feature = "auth")]
            auths: BTreeMap::new(),
        });

        // Mint a session so there is a token to submit.
        let mut bootstrap = state.sessions.load(&Request::get("/"));
        let token = bootstrap.csrf_token().to_string();
        let id = bootstrap.id().to_string();
        let mut bootstrap_response = Response::ok();
        state
            .sessions
            .commit(&mut bootstrap, &mut bootstrap_response);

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
        fn permitted_title(ctx: &Context) -> Result<Params> {
            Ok(crate::strong_params!(&ctx, post: title))
        }

        let mut ctx = context(state(), Method::Post, "/posts");
        ctx.params = Params::parse_query("post[title]=Hi&post[admin]=1");
        let permitted = permitted_title(&ctx).unwrap();
        assert_eq!(permitted.str("title"), Some("Hi"));
        assert!(!permitted.contains("admin"));
        assert!(ctx.permit("missing", &["title"]).is_err());

        ctx.params = Params::new();
        assert_eq!(
            permitted_title(&ctx).unwrap_err().status(),
            Status::BAD_REQUEST,
            "strong_params! propagates the missing-root error"
        );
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
        ctx.target.action = "show".into();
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
        ctx.target.action = "create".into();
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
        let root =
            std::env::temp_dir().join(format!("iron-controller-{}", uuid::Uuid::new_v4().simple()));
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

    thread_local! {
        /// One test's log. A `current_thread` runtime keeps the whole test
        /// on this thread, so parallel tests do not share it.
        static LOG: std::cell::RefCell<Vec<&'static str>> =
            std::cell::RefCell::new(Vec::with_capacity(8));
    }

    fn reset_log() {
        LOG.with(|log| log.borrow_mut().clear());
    }

    fn log_entries() -> Vec<&'static str> {
        LOG.with(|log| log.borrow().clone())
    }

    fn push_log(entry: &'static str) {
        LOG.with(|log| log.borrow_mut().push(entry));
    }

    /// Two around filters and an action: the order is Rails' nesting
    /// order, and the action runs once.
    struct Wrapped {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Wrapped {
        controller_context!();

        fn around_filters(&self) -> Vec<AroundFilter> {
            vec![
                AroundFilter::new("outer"),
                AroundFilter::new("inner").only(&["index"]),
            ]
        }

        async fn around_filter(&mut self, name: &'static str) -> Result<AroundDecision> {
            push_log(match name {
                "outer" => "before outer",
                _ => "before inner",
            });
            Ok(AroundDecision::Continue)
        }

        async fn after_around_filter(&mut self, name: &'static str, result: &mut Result<Response>) {
            assert!(result.is_ok());
            push_log(match name {
                "outer" => "after outer",
                _ => "after inner",
            });
        }

        async fn index(&mut self) -> Result<Response> {
            push_log("action");
            Ok(Response::text("done"))
        }
    }

    #[tokio::test]
    async fn around_filters_nest_in_rails_order_and_run_the_action_once() {
        reset_log();
        let response = dispatch::<Wrapped>(context(state(), Method::Get, "/posts"))
            .await
            .unwrap();
        assert_eq!(response.body_string(), "done");
        assert_eq!(
            log_entries(),
            vec![
                "before outer",
                "before inner",
                "action",
                "after inner",
                "after outer",
            ]
        );
    }

    /// An around filter that answers before the action: the action and the
    /// filter's own after hook do not run.
    struct Early {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Early {
        controller_context!();

        fn around_filters(&self) -> Vec<AroundFilter> {
            vec![AroundFilter::new("short")]
        }

        async fn around_filter(&mut self, name: &'static str) -> Result<AroundDecision> {
            assert_eq!(name, "short");
            push_log("before");
            Ok(AroundDecision::Respond(
                Response::text("short").with_status(Status::CREATED),
            ))
        }

        async fn after_around_filter(
            &mut self,
            _name: &'static str,
            _result: &mut Result<Response>,
        ) {
            push_log("after");
        }

        async fn index(&mut self) -> Result<Response> {
            push_log("action");
            panic!("an early around filter must not run the action")
        }
    }

    #[tokio::test]
    async fn an_around_filter_can_answer_without_yielding() {
        reset_log();
        let response = dispatch::<Early>(context(state(), Method::Get, "/posts"))
            .await
            .unwrap();
        assert_eq!(response.status, Status::CREATED);
        assert_eq!(response.body_string(), "short");
        assert_eq!(log_entries(), vec!["before"]);
    }

    /// An outer around filter sees an inner filter's early error and turns
    /// it into a response; the inner filter's own after hook never runs.
    struct OuterRescue {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for OuterRescue {
        controller_context!();

        fn around_filters(&self) -> Vec<AroundFilter> {
            vec![AroundFilter::new("outer"), AroundFilter::new("gate")]
        }

        async fn around_filter(&mut self, name: &'static str) -> Result<AroundDecision> {
            if name == "gate" {
                return Err(Error::forbidden("closed"));
            }
            Ok(AroundDecision::Continue)
        }

        async fn after_around_filter(&mut self, name: &'static str, result: &mut Result<Response>) {
            assert_eq!(name, "outer");
            push_log("outer after");
            if result.is_err() {
                *result = Ok(Response::text("outer rescued").with_status(Status::UNAUTHORIZED));
            }
        }

        async fn index(&mut self) -> Result<Response> {
            panic!("a gate that answered must not run the action")
        }
    }

    #[tokio::test]
    async fn only_the_entered_around_filters_run_their_after_hooks() {
        reset_log();
        let response = dispatch::<OuterRescue>(context(state(), Method::Get, "/posts"))
            .await
            .unwrap();
        assert_eq!(response.status, Status::UNAUTHORIZED);
        assert_eq!(response.body_string(), "outer rescued");
        assert_eq!(log_entries(), vec!["outer after"]);
    }

    /// An after hook rescues the action's error, so `rescue_from` and the
    /// error page never see it.
    struct ActionRescue {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for ActionRescue {
        controller_context!();

        fn around_filters(&self) -> Vec<AroundFilter> {
            vec![AroundFilter::new("wrap")]
        }

        async fn after_around_filter(
            &mut self,
            _name: &'static str,
            result: &mut Result<Response>,
        ) {
            if result.is_err() {
                *result = Ok(Response::text("rescued"));
            }
        }

        async fn index(&mut self) -> Result<Response> {
            Err(Error::not_found("missing"))
        }
    }

    #[tokio::test]
    async fn an_around_filter_can_rescue_the_actions_error() {
        let response = dispatch::<ActionRescue>(context(state(), Method::Get, "/posts"))
            .await
            .unwrap();
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "rescued");
    }

    /// `skip_before_action` removes one named filter for one action.
    struct Skipping {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Skipping {
        controller_context!();

        fn filters(&self) -> Vec<Filter> {
            vec![Filter::new("auth"), Filter::new("track")]
        }

        fn skipped_filters(&self) -> Vec<FilterSkip> {
            vec![FilterSkip::new("auth").only(&["index"])]
        }

        async fn run_filter(&mut self, name: &str) -> Result<()> {
            push_log(if name == "auth" { "auth" } else { "track" });
            Ok(())
        }

        async fn index(&mut self) -> Result<Response> {
            Ok(Response::text("index"))
        }

        async fn show(&mut self) -> Result<Response> {
            Ok(Response::text("show"))
        }
    }

    #[tokio::test]
    async fn skip_before_action_skips_only_the_named_action() {
        reset_log();
        dispatch::<Skipping>(context(state(), Method::Get, "/posts"))
            .await
            .unwrap();
        assert_eq!(log_entries(), vec!["track"]);

        reset_log();
        let mut ctx = context(state(), Method::Get, "/posts/1");
        ctx.target.action = "show".into();
        dispatch::<Skipping>(ctx).await.unwrap();
        assert_eq!(log_entries(), vec!["auth", "track"]);
    }

    #[test]
    fn filter_skips_scope_their_actions() {
        assert!(FilterSkip::new("auth").only(&["index"]).applies_to("index"));
        assert!(!FilterSkip::new("auth").only(&["index"]).applies_to("show"));
        assert!(!FilterSkip::new("auth")
            .except(&["index"])
            .applies_to("index"));
        assert!(FilterSkip::new("auth")
            .except(&["index"])
            .applies_to("show"));
        assert!(FilterSkip::new("auth").applies_to("anything"));
        assert!(AroundFilter::new("wrap")
            .only(&["create"])
            .applies_to("create"));
        assert!(!AroundFilter::new("wrap")
            .only(&["create"])
            .applies_to("index"));
    }
}
