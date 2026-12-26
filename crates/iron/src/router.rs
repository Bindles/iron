//! Routing, in the `config/routes.rb` sense.
//!
//! ```ignore
//! let mut app = Application::new("blog");
//! app.resources::<PostsController>("posts");
//! ```
//!
//! This fragment is `ignore`d because `Application` and `PostsController` are
//! the application's; [`Routes::resources`] has the compiled example.
//!
//! `resources` expands to the seven RESTful routes Rails generates:
//!
//! | Helper | Method | Path | Action |
//! |---|---|---|---|
//! | `posts` | GET | `/posts` | `index` |
//! | `new_post` | GET | `/posts/new` | `new` |
//! | — | POST | `/posts` | `create` |
//! | `post` | GET | `/posts/:id` | `show` |
//! | `edit_post` | GET | `/posts/:id/edit` | `edit` |
//! | — | PATCH/PUT | `/posts/:id` | `update` |
//! | — | DELETE | `/posts/:id` | `destroy` |
//!
//! Patterns use the Rails `:id` syntax. They are translated to axum's `{id}`
//! syntax when the server is built, so matching (including axum's
//! static-beats-dynamic priority) is axum's, not a reimplementation.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value as Json;

use crate::controller::{dispatch, Action, Context, Controller};
use crate::error::{Error, Result};
use crate::http::{Method, Response};
use crate::inflect;
use crate::params::Params;

/// The seven RESTful actions, in the order Rails declares them.
const RESTFUL_ACTIONS: [&str; 7] = [
    "index", "new", "create", "show", "edit", "update", "destroy",
];

/// A boxed future returned by a controller factory.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// use iron::router::HandlerFuture;
///
/// fn later<C: Controller>(context: Context) -> HandlerFuture {
///     Box::pin(async move {
///         let mut controller = C::new(context);
///         controller.index().await
///     })
/// }
/// ```
pub type HandlerFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<Response>> + Send>>;

/// Dispatches a request to one controller.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// use std::sync::Arc;
/// use iron::router::{Handler, HandlerFuture};
///
/// fn handler<C: Controller>() -> Handler {
///     Arc::new(|context: Context| -> HandlerFuture {
///         Box::pin(async move {
///             let mut controller = C::new(context);
///             controller.index().await
///         })
///     })
/// }
/// ```
pub type Handler = Arc<dyn Fn(Context) -> HandlerFuture + Send + Sync>;

struct RouteRegistration<'a> {
    method: Method,
    pattern: &'a str,
    action: &'a str,
    helper: Option<&'a str>,
    controller: &'a str,
    defaults: &'a [(&'a str, &'a str)],
}

/// One entry in the route table.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// fn summary(route: &Route) -> String {
///     format!(
///         "{} {} -> {}#{}",
///         route.method, route.pattern, route.controller, route.action
///     )
/// }
/// ```
#[derive(Clone)]
pub struct Route {
    /// The HTTP method the route answers.
    pub method: Method,
    /// Rails-style pattern, e.g. `/posts/:id`.
    pub pattern: String,
    /// Resource/controller name, which is also the view directory.
    pub controller: String,
    /// Action name as written in the route (`new`, `index`, ...).
    pub action: String,
    /// Named helper for this route, if it has one.
    pub helper: Option<String>,
    /// The same pattern in axum syntax, `/posts/{id}`.
    pub axum_pattern: String,
    /// Default parameters merged into the request when it did not supply
    /// the key: Rails' `defaults: { format: "json" }`.
    pub defaults: BTreeMap<String, String>,
    /// Segment constraints that have to hold for a request to reach the
    /// action: Rails' `constraints(id: /\d+/)`.
    pub constraints: Vec<(String, Constraint)>,
    /// A deadline for this route, overriding
    /// [`Config::request_timeout`](crate::config::Config::request_timeout).
    pub request_timeout: Option<Duration>,
    /// A body cap for this route, overriding
    /// [`Config::max_body_bytes`](crate::config::Config::max_body_bytes).
    pub max_body_bytes: Option<usize>,
    /// Whether the action reads the body as a stream instead of the
    /// dispatcher buffering it. Set by [`Router::stream_bodies`].
    pub stream_request_body: bool,
}

impl std::fmt::Debug for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Route")
            .field("method", &self.method.as_str())
            .field("pattern", &self.pattern)
            .field("controller", &self.controller)
            .field("action", &self.action)
            .field("helper", &self.helper)
            .field("defaults", &self.defaults)
            .field("constraints", &self.constraints)
            .field("request_timeout", &self.request_timeout)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("stream_request_body", &self.stream_request_body)
            .finish()
    }
}

impl Route {
    /// The controller class name, for logs and error pages.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn class(route: &Route) -> String {
    ///     route.controller_class()
    /// }
    /// ```
    pub fn controller_class(&self) -> String {
        inflect::controller_struct_name(&self.controller)
    }

    /// Merge this route's defaults into `params`, without overriding a
    /// parameter the request already supplied.
    ///
    /// Rails' route defaults are the lowest-precedence source: a path
    /// segment or a query string of the same name wins, including one
    /// explicitly sent empty. A parameter is "supplied" when
    /// [`Params::contains`] says so, which is what makes an empty query
    /// value win here.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn defaults<C: Controller>() {
    ///     let mut router = Router::new();
    ///     router.get_with_defaults::<C>("/posts/:id", "show", &[("format", "json")]);
    ///     let route = &router.routes()[0];
    ///     let mut params = Params::new();
    ///     route.apply_defaults(&mut params);
    ///     assert_eq!(params.str("format"), Some("json"));
    /// }
    /// ```
    pub fn apply_defaults(&self, params: &mut Params) {
        for (key, value) in &self.defaults {
            if !params.contains(key) {
                params.set(key.clone(), value.clone());
            }
        }
    }

    /// The first segment constraint this request fails, if any.
    ///
    /// Only path parameters are constrained: Rails' `constraints` are
    /// written against the route's segments (`:id`), not against a query
    /// parameter that happens to share a name. A missing path parameter
    /// cannot satisfy a constraint either, so it is reported as failing.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// use std::collections::HashMap;
    ///
    /// fn check<C: Controller>() -> bool {
    ///     let mut router = Router::new();
    ///     router.constrain(&[("id", Constraint::Integer)], |routes| {
    ///         routes.get::<C>("/posts/:id", "show");
    ///     });
    ///     let mut path = HashMap::new();
    ///     path.insert("id".to_string(), "abc".to_string());
    ///     router.routes()[0].failed_constraint(&path).is_some()
    /// }
    /// ```
    pub fn failed_constraint(&self, path_params: &HashMap<String, String>) -> Option<&str> {
        self.constraints
            .iter()
            .find_map(|(name, constraint)| match path_params.get(name) {
                Some(value) if constraint.matches(value) => None,
                _ => Some(name.as_str()),
            })
    }
}

/// A segment constraint, Rails' `constraints(id: /\d+/)` without a regex
/// dependency.
///
/// Rails takes an arbitrary regular expression; iron provides the shapes
/// that cover the common route segments, and a route may use a different
/// one only by adding a variant. The three built-ins are deliberately
/// strict about the whole segment: `Integer` is ASCII digits (`\d+`),
/// `Uuid` is the canonical 8-4-4-4-12 hex form, and `Slug` is lowercase
/// letters/digits separated by single hyphens. None of them is a
/// security check; they decide whether a route matches, no more.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// assert!(Constraint::Integer.matches("42"));
/// assert!(!Constraint::Integer.matches("4a"));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Constraint {
    /// `\d+`: one or more ASCII digits.
    Integer,
    /// The canonical UUID form, `8-4-4-4-12` hexadecimal digits.
    Uuid,
    /// A lowercase slug: `some-thing`, no leading or trailing hyphen.
    Slug,
}

impl Constraint {
    /// Whether `value` satisfies this constraint.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// assert!(Constraint::Uuid.matches("123e4567-e89b-12d3-a456-426614174000"));
    /// assert!(Constraint::Slug.matches("some-thing"));
    /// ```
    pub fn matches(self, value: &str) -> bool {
        match self {
            Constraint::Integer => {
                !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
            }
            Constraint::Uuid => {
                value.len() == 36
                    && value.bytes().enumerate().all(|(index, byte)| {
                        if matches!(index, 8 | 13 | 18 | 23) {
                            byte == b'-'
                        } else {
                            byte.is_ascii_hexdigit()
                        }
                    })
            }
            Constraint::Slug => {
                !value.is_empty()
                    && !value.starts_with('-')
                    && !value.ends_with('-')
                    && value.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                    })
                    && !value.contains("--")
            }
        }
    }
}

/// Replace Rails' `:name` and `*name` segments with axum's `{name}` and
/// `{*name}` syntax.
///
/// A catch-all (`*name`, Rails' wildcard) has to be the last segment, as it
/// is in axum; [`Router::register`](Router) refuses a pattern where it is
/// not, rather than letting axum panic when the server is built.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// use iron::router::to_axum_pattern;
///
/// assert_eq!(to_axum_pattern("/posts/:id"), "/posts/{id}");
/// assert_eq!(to_axum_pattern("/files/*path"), "/files/{*path}");
/// ```
pub fn to_axum_pattern(pattern: &str) -> String {
    pattern
        .split('/')
        .map(|segment| {
            if let Some(name) = segment.strip_prefix(':') {
                format!("{{{name}}}")
            } else if let Some(name) = segment.strip_prefix('*') {
                format!("{{*{name}}}")
            } else {
                segment.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Fill `:name` and `*name` segments from params, or return `None` if one
/// is missing.
///
/// A named segment may not be empty; a catch-all may not be empty either,
/// and may contain `/` (that is what a wildcard is for). A missing or
/// empty value is `None` rather than a partially filled path, so a helper
/// never emits a URL that cannot match.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// use iron::router::fill_pattern;
///
/// let mut params = Params::new();
/// params.set("id", "7");
/// assert_eq!(fill_pattern("/posts/:id", &params), Some("/posts/7".to_string()));
/// ```
pub fn fill_pattern(pattern: &str, params: &Params) -> Option<String> {
    fill_pattern_with(pattern, |name| params.str(name))
}

/// The allocation-free core of [`fill_pattern`].
///
/// The output is sized from the pattern, so a path helper does not build a
/// temporary `Vec<String>` and then copy every segment again to join it.
fn fill_pattern_with<'a>(
    pattern: &str,
    mut lookup: impl FnMut(&str) -> Option<&'a str>,
) -> Option<String> {
    let mut out = String::with_capacity(pattern.len() + 8);
    for (index, segment) in pattern.split('/').enumerate() {
        if index > 0 {
            out.push('/');
        }
        match segment
            .strip_prefix(':')
            .or_else(|| segment.strip_prefix('*'))
        {
            Some(name) => {
                let value = lookup(name)?;
                if value.is_empty() {
                    return None;
                }
                out.push_str(value);
            }
            None => out.push_str(segment),
        }
    }
    Some(out)
}

/// One route's handler indirection and identity in the runtime table.
///
/// The handler is looked up through this entry on each request, so swapping
/// the table changes the handler without rebuilding the axum router.
#[derive(Clone)]
pub(crate) struct RouteEntry {
    pub(crate) handler: Handler,
    pub(crate) route: Arc<Route>,
    pub(crate) target: Action,
}

/// One path's method entries and the `Allow` header axum would send on a 405.
struct PathDispatch {
    label: String,
    allow: String,
    entries: Vec<(Method, RouteEntry)>,
}

/// Result of looking a request up in the runtime table.
pub(crate) enum RouteMatch<'table, 'path> {
    /// A route matched the method and path.
    Found {
        entry: &'table RouteEntry,
        params: Option<matchit::Params<'table, 'path>>,
    },
    /// The path matched, but no route answers the method.
    MethodNotAllowed {
        allow: &'table str,
        pattern: &'table str,
    },
    /// No route matched the path.
    NotFound,
}

#[derive(Default)]
struct RouteDispatch {
    /// Static paths, keyed by the concrete path (no parameters).
    static_paths: HashMap<String, PathDispatch>,
    /// Patterns with parameters or wildcards, matched by matchit.
    dynamic_paths: matchit::Router<PathDispatch>,
}

/// The route table after the DSL has run: what the server and views read.
///
/// The table is also the runtime dispatch data. Each entry carries the handler
/// indirection for its route, and a table can be swapped into a built router in
/// place with [`crate::Application::swap_route_table`].
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// let table = RouteTable::new();
/// assert_eq!(table.len(), 0);
/// assert!(table.is_empty());
/// ```
pub struct RouteTable {
    routes: Vec<Route>,
    helpers: BTreeMap<String, String>,
    dispatch: Arc<RouteDispatch>,
}

impl Clone for RouteTable {
    fn clone(&self) -> Self {
        RouteTable {
            routes: self.routes.clone(),
            helpers: self.helpers.clone(),
            dispatch: Arc::clone(&self.dispatch),
        }
    }
}

impl std::fmt::Debug for RouteTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteTable")
            .field("routes", &self.routes)
            .field("helpers", &self.helpers)
            .finish()
    }
}

impl Default for RouteTable {
    fn default() -> Self {
        RouteTable {
            routes: Vec::new(),
            helpers: BTreeMap::new(),
            dispatch: Arc::new(RouteDispatch::default()),
        }
    }
}

impl RouteTable {
    /// An empty route table.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let table = RouteTable::new();
    /// assert!(table.routes().is_empty());
    /// ```
    pub fn new() -> RouteTable {
        RouteTable::default()
    }

    /// Build the runtime table, including the handler indirection for every
    /// route, from the DSL's metadata and handler map.
    fn from_parts(
        routes: Vec<Route>,
        helpers: BTreeMap<String, String>,
        handlers: &BTreeMap<String, Handler>,
    ) -> RouteTable {
        RouteTable::try_from_parts(routes, helpers, handlers)
            .unwrap_or_else(|error| panic!("{error}"))
    }

    /// Fallible core of [`RouteTable::from_parts`]. A missing handler, a
    /// duplicate method and path, or a conflicting matcher pattern is an
    /// error instead of a panic, so a bad route data file can be rejected
    /// without touching the live table.
    fn try_from_parts(
        routes: Vec<Route>,
        helpers: BTreeMap<String, String>,
        handlers: &BTreeMap<String, Handler>,
    ) -> std::result::Result<RouteTable, String> {
        let mut static_paths: HashMap<String, PathDispatch> = HashMap::new();
        let mut dynamic_groups: Vec<(String, PathDispatch)> = Vec::new();
        let mut dynamic_index: HashMap<String, usize> = HashMap::new();

        for route in &routes {
            let handler = handlers.get(&route.controller).cloned().ok_or_else(|| {
                format!(
                    "no handler registered for route `{} {}` (controller `{}`)",
                    route.method.as_str(),
                    route.pattern,
                    route.controller
                )
            })?;
            let entry = RouteEntry {
                handler,
                route: Arc::new(route.clone()),
                target: Action::new(route.controller.clone(), route.action.clone()),
            };
            let path = &route.axum_pattern;
            let group = if path.contains('{') {
                if let Some(&index) = dynamic_index.get(path) {
                    &mut dynamic_groups[index].1
                } else {
                    dynamic_index.insert(path.clone(), dynamic_groups.len());
                    dynamic_groups.push((
                        path.clone(),
                        PathDispatch {
                            label: route.pattern.clone(),
                            allow: String::new(),
                            entries: Vec::new(),
                        },
                    ));
                    &mut dynamic_groups.last_mut().expect("just pushed").1
                }
            } else {
                static_paths
                    .entry(path.clone())
                    .or_insert_with(|| PathDispatch {
                        label: route.pattern.clone(),
                        allow: String::new(),
                        entries: Vec::new(),
                    })
            };
            if group
                .entries
                .iter()
                .any(|(method, _)| *method == route.method)
            {
                return Err(format!(
                    "duplicate route: {} {} (controller `{}`); a method and path may be \
                     registered once",
                    route.method.as_str(),
                    route.pattern,
                    route.controller
                ));
            }
            if route.method == Method::Get {
                add_allow(&mut group.allow, "GET");
                add_allow(&mut group.allow, "HEAD");
            } else {
                add_allow(&mut group.allow, route.method.as_str());
            }
            group.entries.push((route.method, entry));
        }

        let mut dynamic_paths = matchit::Router::new();
        for (pattern, group) in dynamic_groups {
            dynamic_paths
                .insert(pattern.clone(), group)
                .map_err(|error| format!("conflicting route pattern `{pattern}`: {error}"))?;
        }

        Ok(RouteTable {
            routes,
            helpers,
            dispatch: Arc::new(RouteDispatch {
                static_paths,
                dynamic_paths,
            }),
        })
    }

    /// Look one request up against the runtime table.
    ///
    /// A static path is a single hash lookup; a path with parameters or a
    /// wildcard uses matchit, the same matcher and priority rules axum uses.
    /// HEAD falls back to the GET entry when no explicit HEAD route exists.
    pub(crate) fn lookup<'table, 'path>(
        &'table self,
        method: Option<Method>,
        path: &'path str,
    ) -> RouteMatch<'table, 'path> {
        if let Some(group) = self.dispatch.static_paths.get(path) {
            return match find_entry(group, method) {
                Some(entry) => RouteMatch::Found {
                    entry,
                    params: None,
                },
                None => RouteMatch::MethodNotAllowed {
                    allow: &group.allow,
                    pattern: &group.label,
                },
            };
        }
        let Ok(matched) = self.dispatch.dynamic_paths.at(path) else {
            return RouteMatch::NotFound;
        };
        let group = matched.value;
        match find_entry(group, method) {
            Some(entry) => RouteMatch::Found {
                entry,
                params: Some(matched.params),
            },
            None => RouteMatch::MethodNotAllowed {
                allow: &group.allow,
                pattern: &group.label,
            },
        }
    }

    /// Every route, in registration order.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn paths(table: &RouteTable) -> Vec<String> {
    ///     table.routes().iter().map(|route| route.pattern.clone()).collect()
    /// }
    /// ```
    pub fn routes(&self) -> &[Route] {
        &self.routes
    }

    /// Whether no route is registered.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// assert!(RouteTable::new().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }

    /// How many routes are registered.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// assert_eq!(RouteTable::new().len(), 0);
    /// ```
    pub fn len(&self) -> usize {
        self.routes.len()
    }

    /// The pattern registered for a helper name.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn posts_pattern<C: Controller>() -> Option<String> {
    ///     let mut router = Router::new();
    ///     router.resources::<C>("posts");
    ///     router.table().pattern("posts").map(str::to_string)
    /// }
    /// ```
    pub fn pattern(&self, helper: &str) -> Option<&str> {
        self.helpers.get(helper).map(|pattern| pattern.as_str())
    }

    /// Every named URL helper, in sorted order.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn helpers<C: Controller>() -> Vec<String> {
    ///     let mut router = Router::new();
    ///     router.resources::<C>("posts");
    ///     router
    ///         .table()
    ///         .helper_names()
    ///         .map(str::to_string)
    ///         .collect()
    /// }
    /// ```
    pub fn helper_names(&self) -> impl Iterator<Item = &str> {
        self.helpers.keys().map(|name| name.as_str())
    }

    /// A helper's path. Errors when the route needs parameters.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn posts_path<C: Controller>() -> Result<String> {
    ///     let mut router = Router::new();
    ///     router.resources::<C>("posts");
    ///     router.table().path("posts")
    /// }
    /// ```
    pub fn path(&self, helper: &str) -> Result<String> {
        let pattern = self
            .pattern(helper)
            .ok_or_else(|| Error::internal(format!("unknown route helper `{helper}`")))?;
        if pattern.contains(':') || pattern.contains('*') {
            return Err(Error::internal(format!(
                "route helper `{helper}` needs parameters; use path_with"
            )));
        }
        Ok(pattern.to_string())
    }

    /// A helper's path with its parameters filled in.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn post_path<C: Controller>() -> Result<String> {
    ///     let mut router = Router::new();
    ///     router.resources::<C>("posts");
    ///     router.table().path_with("post", &[("id", "7")])
    /// }
    /// ```
    pub fn path_with(&self, helper: &str, parameters: &[(&str, &str)]) -> Result<String> {
        let pattern = self
            .pattern(helper)
            .ok_or_else(|| Error::internal(format!("unknown route helper `{helper}`")))?;
        let mut params = Params::new();
        for (name, value) in parameters {
            params.set(*name, *value);
        }
        fill_pattern(pattern, &params).ok_or_else(|| {
            Error::internal(format!("route helper `{helper}` is missing parameters"))
        })
    }

    /// `post_path(3)` — the single-parameter helper shortcut.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn post_path<C: Controller>() -> Result<String> {
    ///     let mut router = Router::new();
    ///     router.resources::<C>("posts");
    ///     router.table().path_for("post", 7)
    /// }
    /// ```
    pub fn path_for(&self, helper: &str, id: i64) -> Result<String> {
        let pattern = self
            .pattern(helper)
            .ok_or_else(|| Error::internal(format!("unknown route helper `{helper}`")))?;
        let id = id.to_string();
        fill_pattern_with(pattern, |name| (name == "id").then_some(id.as_str())).ok_or_else(|| {
            Error::internal(format!("route helper `{helper}` is missing parameters"))
        })
    }

    /// Every helper that can be resolved with the current request's params.
    ///
    /// Controllers expose this to templates as `urls`, which is how
    /// `<%= urls.posts %>` and `<%= urls.post %>` work.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn urls<C: Controller>() -> Value {
    ///     let mut router = Router::new();
    ///     router.resources::<C>("posts");
    ///     let mut params = Params::new();
    ///     params.set("id", "7");
    ///     router.table().url_map(&params)
    /// }
    /// ```
    pub fn url_map(&self, params: &Params) -> Json {
        let mut object = serde_json::Map::new();
        for (helper, pattern) in &self.helpers {
            if let Some(path) = fill_pattern(pattern, params) {
                object.insert(helper.clone(), Json::String(path));
            }
        }
        Json::Object(object)
    }

    /// `(helper, method, pattern)` for `rails routes`-style output.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn listing<C: Controller>() -> Vec<(String, String, String)> {
    ///     let mut router = Router::new();
    ///     router.resources::<C>("posts");
    ///     router.table().listing()
    /// }
    /// ```
    pub fn listing(&self) -> Vec<(String, String, String)> {
        self.routes
            .iter()
            .map(|route| {
                (
                    route.helper.clone().unwrap_or_default(),
                    route.method.as_str().to_string(),
                    route.pattern.clone(),
                )
            })
            .collect()
    }
}

/// The routing DSL.
///
/// # Examples
///
/// ```rust
/// # use iron::prelude::*;
/// let router = Router::new();
/// assert!(router.routes().is_empty());
/// ```
#[derive(Default)]
pub struct Router {
    table: RouteTable,
    handlers: BTreeMap<String, Handler>,
    /// Path segments from every enclosing `scope` or `namespace`, outermost
    /// first; `register` puts them in front of each pattern.
    path_prefixes: Vec<String>,
    /// Namespace names, outermost first. They prefix helper names and the
    /// controller name, which is what sends `/admin/posts` to
    /// `views/admin/posts/*`.
    namespaces: Vec<String>,
    /// How many enclosing `shallow` blocks a route is registered in.
    shallow: usize,
    /// Constraints applied to every route registered inside `constrain`.
    constraints: Vec<(String, Constraint)>,
    /// Limits applied to every route registered inside `limits`, innermost
    /// last. `None` on a route means the application's defaults.
    limits: Vec<(Duration, usize)>,
    /// Whether routes registered now leave the request body unread; set
    /// inside `stream_bodies`.
    stream_body: bool,
}

impl std::fmt::Debug for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Router")
            .field("routes", &self.table.routes.len())
            .finish()
    }
}

impl Router {
    /// An empty router with no routes and no controller handlers.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let router = Router::new();
    /// assert_eq!(router.table().len(), 0);
    /// ```
    pub fn new() -> Router {
        Router::default()
    }

    /// A snapshot of the compiled routes.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn table(router: &Router) -> RouteTable {
    ///     router.table()
    /// }
    /// ```
    pub fn table(&self) -> RouteTable {
        RouteTable::from_parts(
            self.table.routes.clone(),
            self.table.helpers.clone(),
            &self.handlers,
        )
    }

    /// The dispatch handler registered for `controller`, if any.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// use iron::router::Handler;
    ///
    /// fn handler(router: &Router) -> Option<Handler> {
    ///     router.handler("posts")
    /// }
    /// ```
    pub fn handler(&self, controller: &str) -> Option<Handler> {
        self.handlers.get(controller).cloned()
    }

    /// Every route registered so far.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn paths(router: &Router) -> Vec<String> {
    ///     router.routes().iter().map(|route| route.pattern.clone()).collect()
    /// }
    /// ```
    pub fn routes(&self) -> &[Route] {
        self.table.routes()
    }

    /// `scope "/api" do ... end`
    ///
    /// Every route registered inside `body` gets the path in front of it.
    /// Helpers and the controller (which decides the view directory) do not
    /// change: `/api/posts` still renders `views/posts/*`, exactly as Rails'
    /// `scope` does.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn api<C: Controller>(router: &mut Router) {
    ///     router.scope("/api", |routes| {
    ///         routes.resources::<C>("posts");
    ///     });
    /// }
    /// ```
    pub fn scope<F>(&mut self, path: &str, body: F) -> &mut Self
    where
        F: FnOnce(&mut Router),
    {
        let segments = segments(path);
        let pushed = segments.len();
        self.path_prefixes.extend(segments);
        body(self);
        self.path_prefixes
            .truncate(self.path_prefixes.len() - pushed);
        self
    }

    /// `namespace :admin do ... end`
    ///
    /// A scope that also prefixes helpers and the controller name:
    /// `admin/posts` renders `views/admin/posts/*`, its handler is keyed by
    /// `admin/posts`, and the helpers are `admin_posts`, `new_admin_post`
    /// and `admin_post`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn admin<C: Controller>(router: &mut Router) {
    ///     router.namespace("admin", |routes| {
    ///         routes.resources::<C>("posts");
    ///     });
    /// }
    /// ```
    pub fn namespace<F>(&mut self, name: &str, body: F) -> &mut Self
    where
        F: FnOnce(&mut Router),
    {
        let segments = segments(name);
        let pushed = segments.len();
        self.path_prefixes.extend(segments.iter().cloned());
        self.namespaces.extend(segments);
        body(self);
        self.path_prefixes
            .truncate(self.path_prefixes.len() - pushed);
        self.namespaces.truncate(self.namespaces.len() - pushed);
        self
    }

    /// `shallow do resources :posts do resources :comments end end`
    ///
    /// Inside the block, [`nested_resources`](Router::nested_resources)
    /// keeps the collection routes under the parent (`/posts/:post_id/comments`,
    /// `.../new`, POST `.../comments`) and moves the member routes to the
    /// shallow path (`/comments/:id`, `/comments/:id/edit`, PATCH/PUT/DELETE
    /// `/comments/:id`), exactly as Rails' `shallow` does. Helpers follow
    /// Rails too: `post_comments` and `new_post_comment` for the collection,
    /// `comment` and `edit_comment` for the member routes; the non-shallow
    /// `post_comment` is not registered.
    ///
    /// Routes registered outside the block, and `resources` (not nested),
    /// are unchanged. One level is covered: a nested resource is shallow
    /// relative to its parent, and deeper nesting is not generated by this
    /// API. Nesting `shallow` inside `shallow` has no additional effect,
    /// because a route is either shallow or not.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn shallow<C: Controller, D: Controller>(router: &mut Router) {
    ///     router.shallow(|routes| {
    ///         routes.resources::<C>("posts");
    ///         routes.nested_resources::<D>("posts", "comments");
    ///     });
    /// }
    /// ```
    pub fn shallow<F>(&mut self, body: F) -> &mut Self
    where
        F: FnOnce(&mut Router),
    {
        self.shallow += 1;
        body(self);
        self.shallow -= 1;
        self
    }

    /// `constraints(id: /\d+/) do resources :posts end`
    ///
    /// Every route registered inside `body` carries the constraints; the
    /// request is answered with a 404 when a matched route's path segment
    /// does not satisfy one, before the controller or any filter runs.
    /// Only path segments are constrained, and a constraint naming a
    /// segment the pattern does not have panics at registration — a typo
    /// must not quietly produce a route that never matches.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn constrained<C: Controller>(router: &mut Router) {
    ///     router.constrain(&[("id", Constraint::Integer)], |routes| {
    ///         routes.resources::<C>("posts");
    ///     });
    /// }
    /// ```
    pub fn constrain<F>(&mut self, constraints: &[(&str, Constraint)], body: F) -> &mut Self
    where
        F: FnOnce(&mut Router),
    {
        let added = constraints.len();
        let first_route = self.table.routes.len();
        self.constraints.extend(
            constraints
                .iter()
                .map(|(name, constraint)| ((*name).to_string(), *constraint)),
        );
        body(self);
        self.constraints.truncate(self.constraints.len() - added);
        // A constraint naming no segment of any route registered in this
        // block is a typo. It is allowed on a route that does not have the
        // segment (Rails' `constraints(id: ...)` applies to the member
        // routes of `resources`, not to `index`), but it has to name a
        // segment of at least one route or it can never be satisfied.
        for (name, _) in constraints {
            let named = self.table.routes[first_route..]
                .iter()
                .any(|route| route.constraints.iter().any(|(key, _)| key == name));
            assert!(
                named,
                "constraint `{name}` names no segment of any route in the constraint block"
            );
        }
        self
    }

    /// Set a deadline and a body cap for every route registered inside the
    /// block.
    ///
    /// The shape follows [`constrain`](Router::constrain): the block applies
    /// to the routes it registers, nesting restores the outer values, and a
    /// route registered outside the block keeps the application's defaults
    /// from [`Config`](crate::config::Config). A deadline covers the body
    /// read and the action; a body cap is a maximum, so exactly `bytes` is
    /// accepted and one more is `413`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// use std::time::Duration;
    ///
    /// fn upload<C: Controller>(router: &mut Router) {
    ///     router.limits(Duration::from_secs(5), 64 * 1024, |routes| {
    ///         routes.post::<C>("/uploads", "create");
    ///     });
    /// }
    /// ```
    pub fn limits<F>(&mut self, timeout: Duration, max_body_bytes: usize, body: F) -> &mut Self
    where
        F: FnOnce(&mut Router),
    {
        self.limits.push((timeout, max_body_bytes));
        body(self);
        self.limits.pop();
        self
    }

    /// Register the routes in the block as streaming-body routes.
    ///
    /// The dispatcher does not read the body. The action takes it with
    /// [`Context::take_body_stream`](crate::controller::Context::take_body_stream)
    /// and reads it in chunks; the route's body cap (from `limits` or the
    /// application) is enforced per chunk. Query and path parameters still
    /// parse, but a form, JSON or multipart body is not parsed into `Params`.
    /// Nested blocks restore the outer setting, like `limits`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn uploads<C: Controller>(router: &mut Router) {
    ///     router.limits(std::time::Duration::from_secs(5), 64 * 1024 * 1024, |routes| {
    ///         routes.stream_bodies(|routes| {
    ///             routes.post::<C>("/uploads", "create");
    ///         });
    ///     });
    /// }
    /// ```
    pub fn stream_bodies<F>(&mut self, body: F) -> &mut Self
    where
        F: FnOnce(&mut Router),
    {
        let previous = self.stream_body;
        self.stream_body = true;
        body(self);
        self.stream_body = previous;
        self
    }

    /// `root to: "home#index"`
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn home<C: Controller>(router: &mut Router) {
    ///     router.root::<C>("index");
    /// }
    /// ```
    pub fn root<C: Controller>(&mut self, action: &str) -> &mut Self {
        let name = C::controller_name();
        self.register::<C>(Method::Get, "/", action, None, &name)
    }

    /// `get "/about", to: "pages#about"` as a typed route.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn about<C: Controller>(router: &mut Router) {
    ///     router.get::<C>("/about", "about");
    /// }
    /// ```
    pub fn get<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        let name = C::controller_name();
        self.register::<C>(Method::Get, path, action, None, &name)
    }

    /// `get "posts/:id", defaults: { format: "json" }`
    ///
    /// The defaults are merged into the request params when the request did
    /// not supply that key; a path segment or query string of the same
    /// name wins, exactly as Rails' route defaults do. They affect the
    /// request only, not helper generation (`path_for` still emits
    /// `/posts/3`).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn json<C: Controller>(router: &mut Router) {
    ///     router.get_with_defaults::<C>("/posts/:id", "show", &[("format", "json")]);
    /// }
    /// ```
    pub fn get_with_defaults<C: Controller>(
        &mut self,
        path: &str,
        action: &str,
        defaults: &[(&str, &str)],
    ) -> &mut Self {
        let name = C::controller_name();
        self.register_with::<C>(Method::Get, path, action, None, &name, defaults)
    }

    /// Register a `POST` route for one controller action.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn create<C: Controller>(router: &mut Router) {
    ///     router.post::<C>("/posts", "create");
    /// }
    /// ```
    pub fn post<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        let name = C::controller_name();
        self.register::<C>(Method::Post, path, action, None, &name)
    }

    /// Register a `PUT` route for one controller action.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn replace<C: Controller>(router: &mut Router) {
    ///     router.put::<C>("/posts/:id", "update");
    /// }
    /// ```
    pub fn put<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        let name = C::controller_name();
        self.register::<C>(Method::Put, path, action, None, &name)
    }

    /// Register a `PATCH` route for one controller action.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn update<C: Controller>(router: &mut Router) {
    ///     router.patch::<C>("/posts/:id", "update");
    /// }
    /// ```
    pub fn patch<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        let name = C::controller_name();
        self.register::<C>(Method::Patch, path, action, None, &name)
    }

    /// Register a `DELETE` route for one controller action.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn destroy<C: Controller>(router: &mut Router) {
    ///     router.delete::<C>("/posts/:id", "destroy");
    /// }
    /// ```
    pub fn delete<C: Controller>(&mut self, path: &str, action: &str) -> &mut Self {
        let name = C::controller_name();
        self.register::<C>(Method::Delete, path, action, None, &name)
    }

    /// A route with a named helper, e.g. `get_named("/health", "status", "health")`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn health<C: Controller>(router: &mut Router) {
    ///     router.get_named::<C>("/health", "status", "health");
    /// }
    /// ```
    pub fn get_named<C: Controller>(
        &mut self,
        path: &str,
        action: &str,
        helper: &str,
    ) -> &mut Self {
        let name = C::controller_name();
        let helper = self.route_name(None, helper);
        self.register::<C>(Method::Get, path, action, Some(&helper), &name)
    }

    /// The seven RESTful routes for one resource.
    ///
    /// Helpers are composed the Rails way: `posts`, `new_post`, `edit_post`
    /// and `post`, with any enclosing namespace in front of the resource part
    /// (`new_admin_post`). The controller carries the namespace too
    /// (`admin/posts`), which is what decides the view directory.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn posts<C: Controller>(router: &mut Router) {
    ///     router.resources::<C>("posts");
    /// }
    /// ```
    pub fn resources<C: Controller>(&mut self, name: &str) -> &mut Self {
        self.resources_actions::<C>(name, &RESTFUL_ACTIONS)
    }

    /// The seven RESTful routes, each carrying the same defaults.
    ///
    /// Rails writes this as `resources :posts, defaults: { format: "json" }`.
    /// The defaults are merged only for a request that did not supply the
    /// key, and are unrelated to the helpers.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn json<C: Controller>(router: &mut Router) {
    ///     router.resources_with_defaults::<C>("posts", &[("format", "json")]);
    /// }
    /// ```
    pub fn resources_with_defaults<C: Controller>(
        &mut self,
        name: &str,
        defaults: &[(&str, &str)],
    ) -> &mut Self {
        self.resources_actions_with_defaults::<C>(name, &RESTFUL_ACTIONS, defaults)
    }

    /// `resources :posts, only: [:index, :show]`
    ///
    /// Panics, like Rails' `ArgumentError`, when a name is not one of
    /// `index`, `new`, `create`, `show`, `edit`, `update` or `destroy` — a
    /// typo must not quietly produce a route that never matches.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn read_only<C: Controller>(router: &mut Router) {
    ///     router.resources_only::<C>("posts", &["index", "show"]);
    /// }
    /// ```
    pub fn resources_only<C: Controller>(&mut self, name: &str, only: &[&str]) -> &mut Self {
        check_actions(name, only);
        let actions: Vec<&str> = RESTFUL_ACTIONS
            .iter()
            .copied()
            .filter(|action| only.contains(action))
            .collect();
        self.resources_actions::<C>(name, &actions)
    }

    /// `resources :posts, except: [:destroy]`
    ///
    /// The `destroy` route and its `_method` override go together, exactly as
    /// they do in `resources`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn no_destroy<C: Controller>(router: &mut Router) {
    ///     router.resources_except::<C>("posts", &["destroy"]);
    /// }
    /// ```
    pub fn resources_except<C: Controller>(&mut self, name: &str, except: &[&str]) -> &mut Self {
        check_actions(name, except);
        let actions: Vec<&str> = RESTFUL_ACTIONS
            .iter()
            .copied()
            .filter(|action| !except.contains(action))
            .collect();
        self.resources_actions::<C>(name, &actions)
    }

    /// The RESTful routes, filtered to `actions`.
    /// A helper name: `[{action}_][{namespace}_]{name}`, so `new_admin_post`
    /// and `preview_admin_post` come out the way Rails composes them.
    fn route_name(&self, action: Option<&str>, name: &str) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(action) = action {
            parts.push(action);
        }
        parts.extend(self.namespaces.iter().map(String::as_str));
        parts.push(name);
        parts.join("_")
    }

    fn resources_actions<C: Controller>(&mut self, name: &str, actions: &[&str]) -> &mut Self {
        self.resources_actions_with_defaults::<C>(name, actions, &[])
    }

    fn resources_actions_with_defaults<C: Controller>(
        &mut self,
        name: &str,
        actions: &[&str],
        defaults: &[(&str, &str)],
    ) -> &mut Self {
        let base = format!("/{}", name.trim_matches('/'));
        let member = format!("{base}/:id");
        let singular = inflect::singularize_last(name);
        let includes = |action: &str| actions.contains(&action);

        if includes("index") {
            let helper = self.route_name(None, name);
            self.register_with::<C>(Method::Get, &base, "index", Some(&helper), name, defaults);
        }
        if includes("new") {
            let helper = self.route_name(Some("new"), &singular);
            self.register_with::<C>(
                Method::Get,
                &format!("{base}/new"),
                "new",
                Some(&helper),
                name,
                defaults,
            );
        }
        if includes("create") {
            self.register_with::<C>(Method::Post, &base, "create", None, name, defaults);
        }
        if includes("show") {
            let helper = self.route_name(None, &singular);
            self.register_with::<C>(Method::Get, &member, "show", Some(&helper), name, defaults);
        }
        if includes("edit") {
            let helper = self.route_name(Some("edit"), &singular);
            self.register_with::<C>(
                Method::Get,
                &format!("{member}/edit"),
                "edit",
                Some(&helper),
                name,
                defaults,
            );
        }
        if includes("update") {
            self.register_with::<C>(Method::Patch, &member, "update", None, name, defaults);
            self.register_with::<C>(Method::Put, &member, "update", None, name, defaults);
        }
        if includes("destroy") {
            self.register_with::<C>(Method::Delete, &member, "destroy", None, name, defaults);
        }
        // HTML forms cannot send PUT/PATCH/DELETE. They POST to the member
        // path with a hidden `_method` field, which the request pipeline
        // applies before dispatch (Rack::MethodOverride, in Rust).
        if includes("update") || includes("destroy") {
            self.register_with::<C>(
                Method::Post,
                &member,
                "__method_override",
                None,
                name,
                defaults,
            );
        }
        self
    }

    /// `get :preview, on: :member` — GET `/{resource}/:id/{path}`.
    ///
    /// The helper is `{path}_{singular}` (`preview_post`), and inside a
    /// namespace the namespace goes in front of the resource part
    /// (`preview_admin_post`), as Rails' guides describe.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn preview<C: Controller>(router: &mut Router) {
    ///     router.member_route::<C>("posts", "preview", "preview");
    /// }
    /// ```
    pub fn member_route<C: Controller>(
        &mut self,
        resource: &str,
        path: &str,
        action: &str,
    ) -> &mut Self {
        let resource = resource.trim_matches('/');
        let singular = inflect::singularize_last(resource);
        let helper = self.route_name(Some(action), &singular);
        self.register::<C>(
            Method::Get,
            &format!("/{resource}/:id/{}", path.trim_matches('/')),
            action,
            Some(&helper),
            resource,
        )
    }

    /// `get :search, on: :collection` — GET `/{resource}/{path}`.
    ///
    /// The helper is `{path}_{resource}` (`search_posts`).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn search<C: Controller>(router: &mut Router) {
    ///     router.collection_route::<C>("posts", "search", "search");
    /// }
    /// ```
    pub fn collection_route<C: Controller>(
        &mut self,
        resource: &str,
        path: &str,
        action: &str,
    ) -> &mut Self {
        let resource = resource.trim_matches('/');
        let helper = self.route_name(Some(action), resource);
        self.register::<C>(
            Method::Get,
            &format!("/{resource}/{}", path.trim_matches('/')),
            action,
            Some(&helper),
            resource,
        )
    }

    /// `resources :posts do resources :comments end`
    ///
    /// Produces `/posts/:post_id/comments` and friends, with helpers such as
    /// `post_comments` and `post_comment`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// fn comments<C: Controller>(router: &mut Router) {
    ///     router.nested_resources::<C>("posts", "comments");
    /// }
    /// ```
    pub fn nested_resources<C: Controller>(&mut self, parent: &str, name: &str) -> &mut Self {
        let parent_singular = inflect::singularize_last(parent);
        let foreign_key = format!("{parent_singular}_id");
        let base = format!("/{}/:{}", parent.trim_matches('/'), foreign_key);
        let collection = format!("{base}/{name}");
        let singular = inflect::singularize_last(name);
        // Inside `shallow`, the member routes are at `/{name}/:id`; the
        // collection routes stay under the parent, because `index`, `new`
        // and `create` need the parent id to know which collection they
        // act on. That is Rails' split, exactly.
        let shallow_member = self.shallow > 0;
        let member = if shallow_member {
            format!("/{name}/:id")
        } else {
            format!("{collection}/:id")
        };
        let prefix = format!("{parent_singular}_{name}");
        let index_helper = self.route_name(None, &prefix);
        let new_helper = self.route_name(Some("new"), &format!("{parent_singular}_{singular}"));
        let show_helper = if shallow_member {
            self.route_name(None, &singular)
        } else {
            self.route_name(None, &format!("{parent_singular}_{singular}"))
        };
        let edit_helper = if shallow_member {
            self.route_name(Some("edit"), &singular)
        } else {
            self.route_name(Some("edit"), &format!("{parent_singular}_{singular}"))
        };

        self.register::<C>(Method::Get, &collection, "index", Some(&index_helper), name);
        self.register::<C>(
            Method::Get,
            &format!("{collection}/new"),
            "new",
            Some(&new_helper),
            name,
        );
        self.register::<C>(Method::Post, &collection, "create", None, name);
        self.register::<C>(Method::Get, &member, "show", Some(&show_helper), name);
        self.register::<C>(
            Method::Get,
            &format!("{member}/edit"),
            "edit",
            Some(&edit_helper),
            name,
        );
        self.register::<C>(Method::Patch, &member, "update", None, name);
        self.register::<C>(Method::Put, &member, "update", None, name);
        self.register::<C>(Method::Delete, &member, "destroy", None, name);
        self.register::<C>(Method::Post, &member, "__method_override", None, name);
        self
    }

    /// A simple redirect, without a controller.
    ///
    /// Like every other registration it lives inside the enclosing `scope` or
    /// `namespace`: `redirect("/old", "/new")` inside `namespace("admin")`
    /// answers at `/admin/old`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// let mut router = Router::new();
    /// router.redirect("/old", "/new");
    /// assert_eq!(router.routes().len(), 1);
    /// ```
    pub fn redirect(&mut self, from: &str, to: &str) -> &mut Self {
        let target = to.to_string();
        let pattern = normalize_pattern(from);
        let pattern = if self.path_prefixes.is_empty() {
            pattern
        } else {
            format!("/{}{}", self.path_prefixes.join("/"), pattern)
        };
        let key = format!("__redirect:{pattern}");
        self.handlers.insert(
            key.clone(),
            Arc::new(move |_context: Context| {
                let target = target.clone();
                Box::pin(async move { Ok(Response::redirect(target)) })
            }),
        );
        self.table.routes.push(Route {
            method: Method::Get,
            axum_pattern: to_axum_pattern(&pattern),
            pattern,
            controller: key,
            action: "redirect".to_string(),
            helper: None,
            defaults: BTreeMap::new(),
            constraints: Vec::new(),
            request_timeout: self.limits.last().map(|(timeout, _)| *timeout),
            max_body_bytes: self.limits.last().map(|(_, bytes)| *bytes),
            stream_request_body: false,
        });
        self
    }

    /// Register a controller type without adding any routes.
    ///
    /// The handler stays available for a route data table loaded with
    /// [`Router::route_table_from_data`]. A controller can be named in the data
    /// file by its route name (`home`) or its Rust type name (`HomeController`).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::prelude::*;
    /// # use iron::router::Router;
    /// # struct Home { ctx: Context }
    /// # #[iron::async_trait]
    /// # impl Controller for Home {
    /// #     iron::controller_context!();
    /// #     async fn index(&mut self) -> Result<Response> { Ok(Response::text("ok")) }
    /// # }
    /// let mut router = Router::new();
    /// router.register_controller::<Home>();
    /// assert!(router.routes().is_empty());
    /// ```
    pub fn register_controller<C: Controller>(&mut self) -> &mut Self {
        let name = C::controller_name();
        let handler: Handler = Arc::new(|context: Context| Box::pin(dispatch::<C>(context)));
        self.handlers.insert(name, handler);
        self
    }

    /// Build a runtime route table from route data text.
    ///
    /// The parser accepts one command per line: `root <Controller> <action>`,
    /// `get|post|put|patch|delete|head|options <path> <Controller> <action>
    /// [as <helper>]`, `resources <name> <Controller>` and
    /// `redirect <from> <to>`. Blank lines and `#` comments are ignored. This
    /// method does not mutate the router: the caller can inspect or install
    /// the returned table, and a bad source returns an error instead of a
    /// panic.
    pub fn route_table_from_data(&self, source: &str) -> Result<RouteTable> {
        let commands = crate::route_data::parse(source)
            .map_err(|error| Error::config(format!("invalid routes data: {error}")))?;
        let mut handlers = self.handlers.clone();
        let mut routes: Vec<Route> = Vec::new();
        let mut helpers: BTreeMap<String, String> = BTreeMap::new();
        let mut seen: HashSet<(Method, String)> = HashSet::new();

        for command in commands {
            match command {
                crate::route_data::Command::Route {
                    method,
                    path,
                    controller,
                    action,
                    helper,
                } => {
                    let controller = resolve_data_controller(&handlers, &controller)
                        .map_err(|error| Error::config(format!("invalid routes data: {error}")))?;
                    push_data_route(
                        &mut routes,
                        &mut helpers,
                        &mut seen,
                        method,
                        &path,
                        &controller,
                        &action,
                        helper.as_deref(),
                    )
                    .map_err(|error| Error::config(format!("invalid routes data: {error}")))?;
                }
                crate::route_data::Command::Resources { name, controller } => {
                    let canonical = resolve_data_controller(&handlers, &controller)
                        .map_err(|error| Error::config(format!("invalid routes data: {error}")))?;
                    let handler = handlers
                        .get(&canonical)
                        .cloned()
                        .expect("resolved controller has a handler");
                    // The resource name is the view directory and handler key,
                    // matching `Router::resources::<C>(name)`.
                    handlers.insert(name.clone(), handler);
                    for (method, pattern, action, helper) in data_resource_routes(&name) {
                        push_data_route(
                            &mut routes,
                            &mut helpers,
                            &mut seen,
                            method,
                            &pattern,
                            &name,
                            &action,
                            helper.as_deref(),
                        )
                        .map_err(|error| Error::config(format!("invalid routes data: {error}")))?;
                    }
                }
                crate::route_data::Command::Redirect { from, to } => {
                    let key = format!("__redirect:{from}");
                    let target = to.clone();
                    handlers.insert(
                        key.clone(),
                        Arc::new(move |_context: Context| {
                            let target = target.clone();
                            Box::pin(async move { Ok(Response::redirect(target)) })
                        }),
                    );
                    push_data_route(
                        &mut routes,
                        &mut helpers,
                        &mut seen,
                        Method::Get,
                        &from,
                        &key,
                        "redirect",
                        None,
                    )
                    .map_err(|error| Error::config(format!("invalid routes data: {error}")))?;
                }
            }
        }

        RouteTable::try_from_parts(routes, helpers, &handlers)
            .map_err(|error| Error::config(format!("invalid routes data: {error}")))
    }

    /// Register one route.
    ///
    /// `controller` is the *resource* name, not the Rust type name: it decides
    /// the view directory, the log label and the error page. That is what makes
    /// `resources::<PostsController>("articles")` render `views/articles/*`
    /// instead of quietly serving the wrong templates.
    fn register<C: Controller>(
        &mut self,
        method: Method,
        pattern: &str,
        action: &str,
        helper: Option<&str>,
        controller: &str,
    ) -> &mut Self {
        self.register_with::<C>(method, pattern, action, helper, controller, &[])
    }

    fn register_with<C: Controller>(
        &mut self,
        method: Method,
        pattern: &str,
        action: &str,
        helper: Option<&str>,
        controller: &str,
        defaults: &[(&str, &str)],
    ) -> &mut Self {
        let handler: Handler = Arc::new(|context: Context| Box::pin(dispatch::<C>(context)));
        let registration = RouteRegistration {
            method,
            pattern,
            action,
            helper,
            controller,
            defaults,
        };
        self.register_handler(registration, handler)
    }

    /// The non-generic core of one route registration. Only the handler
    /// closure depends on the controller type, so route-table setup compiles
    /// once in this crate instead of once per controller type.
    fn register_handler(
        &mut self,
        registration: RouteRegistration<'_>,
        handler: Handler,
    ) -> &mut Self {
        let RouteRegistration {
            method,
            pattern,
            action,
            helper,
            controller,
            defaults,
        } = registration;
        let pattern = normalize_pattern(pattern);
        let pattern = if self.path_prefixes.is_empty() {
            pattern
        } else {
            format!("/{}{}", self.path_prefixes.join("/"), pattern)
        };
        let controller = if self.namespaces.is_empty() {
            controller.to_string()
        } else {
            format!("{}/{}", self.namespaces.join("/"), controller)
        };

        // A catch-all has to be the last segment, as axum requires; failing
        // here names the route, where axum would panic later without it.
        let segments: Vec<&str> = pattern.split('/').collect();
        if let Some(index) = segments.iter().position(|segment| segment.starts_with('*')) {
            assert!(
                index + 1 == segments.len(),
                "wildcard segment must be last in `{pattern}`"
            );
        }
        // A constrained segment that this route does not have is simply not
        // a constraint on this route: Rails' `constraints(id: ...)` applies
        // to the member routes of a resource, not to its collection routes.
        // `constrain` checks afterwards that each name occurs on at least
        // one route, so a typo is still caught.
        let constraints: Vec<(String, Constraint)> = self
            .constraints
            .iter()
            .filter(|(name, _)| {
                segments.iter().any(|segment| {
                    segment.strip_prefix(':') == Some(name.as_str())
                        || segment.strip_prefix('*') == Some(name.as_str())
                })
            })
            .cloned()
            .collect();

        // A method and a pattern may only be registered once: axum panics on
        // an overlapping route, and by then the message no longer says which
        // resource produced it.
        if self
            .table
            .routes
            .iter()
            .any(|route| route.method == method && route.pattern == pattern)
        {
            panic!(
                "duplicate route: {} {} (controller `{controller}`); a method and path may be \
                 registered once",
                method.as_str(),
                pattern
            );
        }

        self.handlers.insert(controller.clone(), handler);

        self.table.routes.push(Route {
            method,
            axum_pattern: to_axum_pattern(&pattern),
            pattern: pattern.clone(),
            controller,
            action: action.to_string(),
            helper: helper.map(|name| name.to_string()),
            defaults: defaults
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
            constraints,
            request_timeout: self.limits.last().map(|(timeout, _)| *timeout),
            max_body_bytes: self.limits.last().map(|(_, bytes)| *bytes),
            stream_request_body: self.stream_body,
        });
        if let Some(helper) = helper {
            self.table.helpers.insert(helper.to_string(), pattern);
        }
        self
    }
}

/// Resolve a controller name in a route data file to the handler key.
fn resolve_data_controller(
    handlers: &BTreeMap<String, Handler>,
    name: &str,
) -> std::result::Result<String, String> {
    if handlers.contains_key(name) {
        return Ok(name.to_string());
    }
    let canonical = inflect::controller_name_for_type(name);
    if handlers.contains_key(&canonical) {
        return Ok(canonical);
    }
    Err(format!(
        "unknown controller `{name}`; register it with Application::register_controller"
    ))
}

/// Append one data row to the route table being built.
#[allow(clippy::too_many_arguments)]
fn push_data_route(
    routes: &mut Vec<Route>,
    helpers: &mut BTreeMap<String, String>,
    seen: &mut HashSet<(Method, String)>,
    method: Method,
    pattern: &str,
    controller: &str,
    action: &str,
    helper: Option<&str>,
) -> std::result::Result<(), String> {
    if !seen.insert((method, pattern.to_string())) {
        return Err(format!(
            "duplicate route: {} {} (controller `{controller}`); a method and path may be \
             registered once",
            method.as_str(),
            pattern
        ));
    }
    if let Some(helper) = helper {
        helpers.insert(helper.to_string(), pattern.to_string());
    }
    routes.push(Route {
        method,
        pattern: pattern.to_string(),
        axum_pattern: to_axum_pattern(pattern),
        controller: controller.to_string(),
        action: action.to_string(),
        helper: helper.map(str::to_string),
        defaults: BTreeMap::new(),
        constraints: Vec::new(),
        request_timeout: None,
        max_body_bytes: None,
        stream_request_body: false,
    });
    Ok(())
}

/// The seven RESTful routes and the method override, matching
/// `Router::resources` without a namespace or defaults.
fn data_resource_routes(name: &str) -> Vec<(Method, String, String, Option<String>)> {
    let base = format!("/{}", name.trim_matches('/'));
    let member = format!("{base}/:id");
    let singular = inflect::singularize_last(name);
    vec![
        (
            Method::Get,
            base.clone(),
            "index".to_string(),
            Some(name.to_string()),
        ),
        (
            Method::Get,
            format!("{base}/new"),
            "new".to_string(),
            Some(format!("new_{singular}")),
        ),
        (Method::Post, base, "create".to_string(), None),
        (
            Method::Get,
            member.clone(),
            "show".to_string(),
            Some(singular.clone()),
        ),
        (
            Method::Get,
            format!("{member}/edit"),
            "edit".to_string(),
            Some(format!("edit_{singular}")),
        ),
        (Method::Patch, member.clone(), "update".to_string(), None),
        (Method::Put, member.clone(), "update".to_string(), None),
        (Method::Delete, member.clone(), "destroy".to_string(), None),
        (Method::Post, member, "__method_override".to_string(), None),
    ]
}

/// Append one token to an `Allow` header value unless it is already present.
fn add_allow(allow: &mut String, token: &str) {
    if allow.split(',').any(|existing| existing == token) {
        return;
    }
    if !allow.is_empty() {
        allow.push(',');
    }
    allow.push_str(token);
}

/// The route entry for one method, with HEAD falling back to GET.
fn find_entry(group: &PathDispatch, method: Option<Method>) -> Option<&RouteEntry> {
    let method = method?;
    group
        .entries
        .iter()
        .find(|(candidate, _)| *candidate == method)
        .map(|(_, entry)| entry)
        .or_else(|| {
            if method == Method::Head {
                group
                    .entries
                    .iter()
                    .find(|(candidate, _)| *candidate == Method::Get)
                    .map(|(_, entry)| entry)
            } else {
                None
            }
        })
}

/// The non-empty segments of a scope or namespace path.
fn segments(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| segment.to_string())
        .collect()
}

/// A typo in `only`/`except` panics, like Rails' `ArgumentError`, instead of
/// quietly producing a route that never matches.
fn check_actions(name: &str, actions: &[&str]) {
    for action in actions {
        assert!(
            RESTFUL_ACTIONS.contains(action),
            "`{action}` is not a RESTful action for `{name}`; use one of \
             index, new, create, show, edit, update or destroy"
        );
    }
}

fn normalize_pattern(pattern: &str) -> String {
    let trimmed = pattern.trim();
    let with_root = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    if with_root.len() > 1 && with_root.ends_with('/') {
        with_root[..with_root.len() - 1].to_string()
    } else {
        with_root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    struct Posts;

    #[async_trait]
    impl Controller for Posts {
        fn new(_context: Context) -> Self {
            Posts
        }
        fn context(&self) -> &Context {
            unimplemented!()
        }
        fn context_mut(&mut self) -> &mut Context {
            unimplemented!()
        }
        async fn index(&mut self) -> Result<Response> {
            Ok(Response::text("index"))
        }
    }

    fn router() -> Router {
        let mut router = Router::new();
        router.resources::<Posts>("posts");
        router
    }

    struct Comments;

    #[async_trait]
    impl Controller for Comments {
        fn new(_context: Context) -> Self {
            Comments
        }
        fn context(&self) -> &Context {
            unimplemented!()
        }
        fn context_mut(&mut self) -> &mut Context {
            unimplemented!()
        }
    }

    #[test]
    fn resources_expands_to_seven_actions() {
        let table = router().table();
        let listing = table.listing();
        let paths: Vec<(String, String, String)> = listing;
        assert!(paths.contains(&("posts".into(), "GET".into(), "/posts".into())));
        assert!(paths.contains(&("new_post".into(), "GET".into(), "/posts/new".into())));
        assert!(paths.contains(&("post".into(), "GET".into(), "/posts/:id".into())));
        assert!(paths.contains(&("edit_post".into(), "GET".into(), "/posts/:id/edit".into())));
        assert!(paths.contains(&(String::new(), "POST".into(), "/posts".into())));
        assert!(paths.contains(&(String::new(), "PATCH".into(), "/posts/:id".into())));
        assert!(paths.contains(&(String::new(), "PUT".into(), "/posts/:id".into())));
        assert!(paths.contains(&(String::new(), "DELETE".into(), "/posts/:id".into())));
        // POST on the member path carries `_method` for HTML forms.
        assert!(paths.contains(&(String::new(), "POST".into(), "/posts/:id".into())));
        assert_eq!(table.len(), 9);
    }

    #[test]
    fn stream_bodies_marks_only_the_routes_in_the_block() {
        let mut router = Router::new();
        router.stream_bodies(|routes| {
            routes.post::<Posts>("/uploads", "create");
        });
        router.get::<Posts>("/plain", "index");

        assert!(router.routes()[0].stream_request_body);
        assert!(!router.routes()[1].stream_request_body);
    }

    #[test]
    fn patterns_convert_to_axum_syntax() {
        assert_eq!(to_axum_pattern("/posts/:id"), "/posts/{id}");
        assert_eq!(
            to_axum_pattern("/posts/:post_id/comments/:id"),
            "/posts/{post_id}/comments/{id}"
        );
        assert_eq!(to_axum_pattern("/about"), "/about");
        assert_eq!(to_axum_pattern("/files/*path"), "/files/{*path}");
    }

    #[test]
    fn helpers_build_paths() {
        let table = router().table();
        assert_eq!(table.path("posts").unwrap(), "/posts");
        assert_eq!(table.path("new_post").unwrap(), "/posts/new");
        assert_eq!(table.path_for("post", 7).unwrap(), "/posts/7");
        assert_eq!(table.path_for("edit_post", 7).unwrap(), "/posts/7/edit");
        assert!(table.path("post").is_err());
        assert!(table.path("nope").is_err());
    }

    #[test]
    fn url_map_fills_what_it_can() {
        let table = router().table();
        let params = Params::parse_query("id=3");
        let urls = table.url_map(&params);
        assert_eq!(urls["post"], "/posts/3");
        assert_eq!(urls["edit_post"], "/posts/3/edit");
        assert_eq!(urls["posts"], "/posts");
        assert_eq!(urls["new_post"], "/posts/new");

        let empty = table.url_map(&Params::new());
        assert_eq!(empty["posts"], "/posts");
        assert!(empty.get("post").is_none());
    }

    #[test]
    fn nested_resources_use_the_foreign_key() {
        let mut router = Router::new();
        router.nested_resources::<Posts>("posts", "comments");
        let table = router.table();
        let routes = table.routes();
        assert!(routes
            .iter()
            .any(|route| route.pattern == "/posts/:post_id/comments"));
        assert!(table.helper_names().any(|name| name == "post_comments"));
        assert!(table.helper_names().any(|name| name == "new_post_comment"));
        assert_eq!(
            table
                .path_with("post_comments", &[("post_id", "4")])
                .unwrap(),
            "/posts/4/comments"
        );
    }

    #[test]
    fn handlers_are_registered_per_controller() {
        let router = router();
        assert!(router.handler("posts").is_some());
        assert!(router.handler("comments").is_none());
    }

    #[test]
    fn redirect_routes_have_a_handler() {
        let mut router = Router::new();
        router.redirect("/old", "/new");
        let table = router.table();
        assert_eq!(table.routes()[0].pattern, "/old");
        assert!(router.handler("__redirect:/old").is_some());
    }

    #[test]
    #[should_panic(expected = "duplicate route")]
    fn the_same_method_and_path_may_only_be_registered_once() {
        let mut router = Router::new();
        router.resources::<Posts>("posts");
        // `resources` already registered the POST member route for `_method`.
        router.post::<Posts>("/posts/:id", "update");
    }

    #[test]
    fn a_redirect_inside_a_scope_keeps_the_prefix() {
        let mut router = Router::new();
        router.namespace("admin", |router| {
            router.redirect("/old", "/new");
        });
        let table = router.table();
        assert_eq!(table.routes()[0].pattern, "/admin/old");
        assert!(table.routes()[0].helper.is_none());
        assert!(router.handler("__redirect:/admin/old").is_some());
    }

    #[test]
    fn patterns_are_normalized() {
        let mut router = Router::new();
        router.get::<Posts>("posts/", "index");
        assert_eq!(router.table().routes()[0].pattern, "/posts");
    }

    #[test]
    fn scope_prefixes_paths_but_not_helper_names() {
        let mut router = Router::new();
        router.scope("/api", |router| {
            router.resources::<Posts>("posts");
        });
        let table = router.table();
        // The helper is still `posts_path`, but it points inside the scope.
        assert_eq!(table.path("posts").unwrap(), "/api/posts");
        assert_eq!(table.path("new_post").unwrap(), "/api/posts/new");
        assert!(table.pattern("api_posts").is_none());
        assert!(table
            .routes()
            .iter()
            .all(|route| route.controller == "posts"));
    }

    #[test]
    fn namespace_prefixes_paths_helpers_and_controllers() {
        let mut router = Router::new();
        router.namespace("admin", |router| {
            router.resources::<Posts>("posts");
        });
        let table = router.table();
        assert_eq!(table.path("admin_posts").unwrap(), "/admin/posts");
        assert_eq!(table.path("new_admin_post").unwrap(), "/admin/posts/new");
        assert_eq!(table.path_for("admin_post", 4).unwrap(), "/admin/posts/4");
        assert_eq!(
            table.path_for("edit_admin_post", 4).unwrap(),
            "/admin/posts/4/edit"
        );
        assert!(router.handler("admin/posts").is_some());
        assert!(router.handler("posts").is_none());
        assert!(table
            .routes()
            .iter()
            .all(|route| route.controller == "admin/posts"));
    }

    #[test]
    fn nested_scopes_stack_their_prefixes() {
        let mut router = Router::new();
        router.namespace("admin", |router| {
            router.scope("/v1", |router| {
                router.resources::<Posts>("posts");
            });
        });
        assert_eq!(
            router.table().path("admin_posts").unwrap(),
            "/admin/v1/posts"
        );
    }

    #[test]
    fn resources_only_registers_the_named_actions() {
        let mut router = Router::new();
        router.resources_only::<Posts>("posts", &["index", "show"]);
        let table = router.table();
        assert_eq!(table.len(), 2);
        assert_eq!(table.path("posts").unwrap(), "/posts");
        assert_eq!(table.path_for("post", 2).unwrap(), "/posts/2");
        assert!(table.path("new_post").is_err());
    }

    #[test]
    fn resources_except_drops_the_named_actions() {
        let mut router = Router::new();
        router.resources_except::<Posts>("posts", &["update", "destroy"]);
        let table = router.table();
        assert_eq!(table.len(), 5);
        assert!(table
            .routes()
            .iter()
            .all(|route| route.action != "update" && route.action != "destroy"));
        // Without update or destroy there is no `_method` override either.
        assert!(table
            .routes()
            .iter()
            .all(|route| route.action != "__method_override"));
    }

    #[test]
    #[should_panic(expected = "not a RESTful action")]
    fn resources_only_rejects_an_unknown_action() {
        Router::new().resources_only::<Posts>("posts", &["indx"]);
    }

    #[test]
    fn member_and_collection_routes_build_their_paths() {
        let mut router = Router::new();
        router.resources::<Posts>("posts");
        router.member_route::<Posts>("posts", "preview", "preview");
        router.collection_route::<Posts>("posts", "search", "search");
        let table = router.table();
        assert_eq!(
            table.path_for("preview_post", 3).unwrap(),
            "/posts/3/preview"
        );
        assert_eq!(table.path("search_posts").unwrap(), "/posts/search");
    }

    #[test]
    fn a_member_route_inside_a_namespace_carries_it() {
        let mut router = Router::new();
        router.namespace("admin", |router| {
            router.member_route::<Posts>("posts", "preview", "preview");
        });
        assert_eq!(
            router.table().path_for("preview_admin_post", 3).unwrap(),
            "/admin/posts/3/preview"
        );
    }

    #[test]
    fn a_resource_may_live_under_a_different_path_than_its_controller() {
        // `articles` in the URL must not silently render `views/posts/*`.
        let mut router = Router::new();
        router.resources::<Posts>("articles");
        let table = router.table();
        assert!(table
            .routes()
            .iter()
            .all(|route| route.controller == "articles"));
        assert!(router.handler("articles").is_some());
        assert!(router.handler("posts").is_none());
        assert!(table
            .routes()
            .iter()
            .any(|route| route.pattern == "/articles/:id"));
    }

    #[test]
    fn wildcards_translate_and_fill_from_the_tail() {
        let mut router = Router::new();
        router.get_named::<Posts>("/files/*path", "show", "files");
        let table = router.table();
        let route = table
            .routes()
            .iter()
            .find(|route| route.pattern == "/files/*path")
            .unwrap();
        assert_eq!(route.axum_pattern, "/files/{*path}");
        assert_eq!(
            table.path_with("files", &[("path", "a/b")]).unwrap(),
            "/files/a/b"
        );
        assert!(table.path("files").is_err());
        assert!(table.path_with("files", &[("path", "")]).is_err());
        assert!(fill_pattern("/files/*path", &Params::new()).is_none());
    }

    #[test]
    #[should_panic(expected = "wildcard segment must be last")]
    fn a_wildcard_before_the_end_is_refused() {
        Router::new().get::<Posts>("/files/*path/edit", "show");
    }

    #[test]
    fn shallow_nesting_flattens_member_routes_only() {
        let mut router = Router::new();
        router.shallow(|routes| {
            routes.resources::<Posts>("posts");
            routes.nested_resources::<Comments>("posts", "comments");
        });
        let table = router.table();

        // The collection still knows its parent.
        assert_eq!(
            table
                .path_with("post_comments", &[("post_id", "4")])
                .unwrap(),
            "/posts/4/comments"
        );
        assert_eq!(
            table
                .path_with("new_post_comment", &[("post_id", "4")])
                .unwrap(),
            "/posts/4/comments/new"
        );

        // The member routes are top-level, with Rails' helpers.
        assert_eq!(table.path_for("comment", 9).unwrap(), "/comments/9");
        assert_eq!(
            table.path_for("edit_comment", 9).unwrap(),
            "/comments/9/edit"
        );
        assert!(table.pattern("post_comment").is_none());
        assert!(table
            .routes()
            .iter()
            .any(|route| route.method == Method::Delete && route.pattern == "/comments/:id"));
    }

    #[test]
    fn shallow_does_not_change_routes_outside_it() {
        let mut router = Router::new();
        router.shallow(|routes| {
            routes.nested_resources::<Comments>("posts", "comments");
        });
        router.resources::<Posts>("articles");

        let table = router.table();
        assert_eq!(table.path_for("article", 2).unwrap(), "/articles/2");
        assert_eq!(table.path_for("comment", 2).unwrap(), "/comments/2");
    }

    #[test]
    fn shallow_nesting_inside_a_namespace_keeps_the_namespace() {
        let mut router = Router::new();
        router.namespace("admin", |routes| {
            routes.shallow(|routes| {
                routes.nested_resources::<Comments>("posts", "comments");
            });
        });
        let table = router.table();
        assert_eq!(
            table.path_for("admin_comment", 3).unwrap(),
            "/admin/comments/3"
        );
        assert_eq!(
            table
                .path_with("admin_post_comments", &[("post_id", "4")])
                .unwrap(),
            "/admin/posts/4/comments"
        );
    }

    #[test]
    fn route_defaults_are_recorded_and_do_not_change_helpers() {
        let mut router = Router::new();
        router.get_with_defaults::<Posts>("posts/:id", "show", &[("format", "json")]);
        router.resources_with_defaults::<Posts>("articles", &[("format", "xml")]);
        let table = router.table();

        let show = table
            .routes()
            .iter()
            .find(|route| route.pattern == "/posts/:id")
            .unwrap();
        assert_eq!(show.defaults["format"], "json");
        assert_eq!(show.constraints, Vec::new());
        // Helpers are unaffected by defaults.
        assert_eq!(table.path_for("article", 7).unwrap(), "/articles/7");
    }

    #[test]
    fn constraints_are_recorded_on_the_routes_inside_the_block() {
        let mut router = Router::new();
        router.constrain(&[("id", Constraint::Integer)], |routes| {
            routes.resources::<Posts>("posts");
        });
        router.get::<Posts>("/free/:id", "show");
        let table = router.table();

        let constrained = table
            .routes()
            .iter()
            .find(|route| route.pattern == "/posts/:id")
            .unwrap();
        assert_eq!(
            constrained.constraints,
            vec![("id".into(), Constraint::Integer)]
        );
        let free = table
            .routes()
            .iter()
            .find(|route| route.pattern == "/free/:id")
            .unwrap();
        assert!(free.constraints.is_empty());
        // A constrained route's helper still generates the path.
        assert_eq!(table.path_for("post", 12).unwrap(), "/posts/12");
    }

    #[test]
    fn constraints_are_checked_against_the_whole_segment() {
        assert!(Constraint::Integer.matches("12"));
        assert!(!Constraint::Integer.matches("12a"));
        assert!(!Constraint::Integer.matches(""));
        assert!(!Constraint::Integer.matches("-1"));

        assert!(Constraint::Uuid.matches("550e8400-e29b-41d4-a716-446655440000"));
        assert!(!Constraint::Uuid.matches("550e8400e29b41d4a716446655440000"));
        assert!(!Constraint::Uuid.matches("550e8400-e29b-41d4-a716-44665544000z"));

        assert!(Constraint::Slug.matches("some-thing"));
        assert!(Constraint::Slug.matches("thing2"));
        assert!(!Constraint::Slug.matches("Some-Thing"));
        assert!(!Constraint::Slug.matches("-thing"));
        assert!(!Constraint::Slug.matches("some--thing"));
    }

    #[test]
    #[should_panic(expected = "names no segment")]
    fn a_constraint_on_a_missing_segment_is_refused() {
        Router::new().constrain(&[("slug", Constraint::Slug)], |routes| {
            routes.resources::<Posts>("posts");
        });
    }
}
