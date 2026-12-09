//! Opt-in cross-origin resource sharing for browser APIs.
//!
//! CORS is off by default. A browser request from another origin gets no
//! permission header until the application names that origin:
//!
//! ```no_run
//! # use iron::prelude::*;
//! # use iron::cors::Cors;
//! # fn main() -> Result<()> {
//! let mut app = Application::new("blog");
//! app.cors(
//!     Cors::new()
//!         .allow_origin("https://app.example.com")
//!         .allow_methods([Method::Get, Method::Post])
//!         .allow_headers(["content-type", "authorization"]),
//! )?;
//! # Ok(())
//! # }
//! ```
//!
//! The middleware handles a preflight before the router, answers a simple
//! request with the response's own status, and adds `vary: origin` so a cache
//! cannot serve one origin's answer to another. A disallowed origin is left
//! unchanged; the browser then blocks the response, which is the point.
//!
//! `allow_any_origin` is the public-data choice. Credentials are refused with
//! a wildcard origin because that combination would let any site read a
//! signed-in user's response.

use std::time::Duration;

use axum::extract::{Request as AxumRequest, State};
use axum::http::{header, HeaderName, HeaderValue, Method as AxumMethod, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::error::{Error, Result};
use crate::http::Method;

const DEFAULT_METHODS: [Method; 6] = [
    Method::Get,
    Method::Post,
    Method::Put,
    Method::Patch,
    Method::Delete,
    Method::Options,
];

/// The CORS policy for an application.
///
/// Build it with [`Cors::new`], add origins, then pass it to
/// [`Application::cors`](crate::Application::cors). Every builder method
/// returns the policy, so the call site stays one expression.
///
/// # Examples
///
/// ```
/// # use iron::prelude::*;
/// use iron::cors::Cors;
///
/// let cors = Cors::new()
///     .allow_origin("https://app.example.com")
///     .allow_headers(["content-type", "x-request-id"])
///     .max_age(std::time::Duration::from_secs(600));
/// assert!(cors.validate().is_ok());
/// ```
#[derive(Debug, Clone)]
pub struct Cors {
    origins: Vec<String>,
    any_origin: bool,
    methods: Vec<Method>,
    headers: Vec<String>,
    expose_headers: Vec<String>,
    credentials: bool,
    max_age: Option<Duration>,
}

impl Default for Cors {
    fn default() -> Self {
        Cors::new()
    }
}

impl Cors {
    /// A new policy with no allowed origin, the safe default.
    ///
    /// Until an origin is added, the middleware adds no permission header.
    /// The default methods are `GET`, `POST`, `PUT`, `PATCH`, `DELETE` and
    /// `OPTIONS`; the default allowed request headers are `content-type`,
    /// `authorization` and `accept`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::cors::Cors;
    ///
    /// assert!(Cors::new().validate().is_err(), "an origin is required");
    /// ```
    pub fn new() -> Self {
        Cors {
            origins: Vec::new(),
            any_origin: false,
            methods: DEFAULT_METHODS.to_vec(),
            headers: vec![
                "content-type".to_string(),
                "authorization".to_string(),
                "accept".to_string(),
            ],
            expose_headers: Vec::new(),
            credentials: false,
            max_age: None,
        }
    }

    /// Allow one exact origin, such as `https://app.example.com`.
    ///
    /// `"*"` is accepted as a shorthand for [`Cors::allow_any_origin`].
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new().allow_origin("https://app.example.com");
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn allow_origin(mut self, origin: impl Into<String>) -> Self {
        let origin = origin.into();
        if origin == "*" {
            self.any_origin = true;
        } else {
            self.origins.push(origin);
        }
        self
    }

    /// Allow every origin. Use this only for public, unauthenticated data.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new().allow_any_origin();
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn allow_any_origin(mut self) -> Self {
        self.any_origin = true;
        self
    }

    /// Add one allowed request method.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new()
    ///     .allow_origin("https://app.example.com")
    ///     .allow_method(Method::Post);
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn allow_method(mut self, method: Method) -> Self {
        if !self.methods.contains(&method) {
            self.methods.push(method);
        }
        self
    }

    /// Replace the allowed request methods.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new()
    ///     .allow_origin("https://app.example.com")
    ///     .allow_methods([Method::Get, Method::Post]);
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn allow_methods(mut self, methods: impl IntoIterator<Item = Method>) -> Self {
        self.methods = methods.into_iter().collect();
        self
    }

    /// Add one request header name.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new()
    ///     .allow_origin("https://app.example.com")
    ///     .allow_header("x-request-id");
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn allow_header(mut self, name: impl Into<String>) -> Self {
        let name = name.into().to_ascii_lowercase();
        if !self.headers.contains(&name) {
            self.headers.push(name);
        }
        self
    }

    /// Replace the allowed request header names.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new()
    ///     .allow_origin("https://app.example.com")
    ///     .allow_headers(["content-type", "authorization"]);
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn allow_headers<I, S>(mut self, headers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.headers = headers
            .into_iter()
            .map(|name| name.into().to_ascii_lowercase())
            .collect();
        self
    }

    /// Add a response header a browser script may read.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new()
    ///     .allow_origin("https://app.example.com")
    ///     .expose_header("x-request-id");
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn expose_header(mut self, name: impl Into<String>) -> Self {
        let name = name.into().to_ascii_lowercase();
        if !self.expose_headers.contains(&name) {
            self.expose_headers.push(name);
        }
        self
    }

    /// Allow the browser to send cookies and HTTP authentication.
    ///
    /// This cannot be combined with [`Cors::allow_any_origin`]. Validation
    /// refuses that pair rather than sending a header browsers reject.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new()
    ///     .allow_origin("https://app.example.com")
    ///     .allow_credentials();
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn allow_credentials(mut self) -> Self {
        self.credentials = true;
        self
    }

    /// Set how long a browser may cache a successful preflight.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use iron::cors::Cors;
    ///
    /// let cors = Cors::new()
    ///     .allow_origin("https://app.example.com")
    ///     .max_age(Duration::from_secs(600));
    /// assert!(cors.validate().is_ok());
    /// ```
    pub fn max_age(mut self, age: Duration) -> Self {
        self.max_age = Some(age);
        self
    }

    /// Check that the policy is complete and safe.
    ///
    /// [`Application::cors`](crate::Application::cors) calls this before the
    /// server starts, so an unsafe policy is a startup error rather than a
    /// request-time surprise.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::cors::Cors;
    ///
    /// let unsafe_policy = Cors::new().allow_any_origin().allow_credentials();
    /// assert!(unsafe_policy.validate().is_err());
    /// ```
    pub fn validate(&self) -> Result<()> {
        if !self.any_origin && self.origins.is_empty() {
            return Err(Error::bad_request("CORS needs at least one allowed origin"));
        }
        if self.any_origin && self.credentials {
            return Err(Error::bad_request(
                "CORS cannot allow credentials with every origin",
            ));
        }
        if self.methods.is_empty() {
            return Err(Error::bad_request("CORS needs at least one method"));
        }
        for origin in &self.origins {
            if origin.is_empty() || origin.contains(['\r', '\n']) {
                return Err(Error::bad_request(
                    "CORS origin is not a valid header value",
                ));
            }
        }
        for name in self.headers.iter().chain(self.expose_headers.iter()) {
            HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| Error::bad_request(format!("CORS header name is invalid: {name}")))?;
        }
        Ok(())
    }

    fn allows_origin(&self, origin: &str) -> bool {
        self.any_origin || self.origins.iter().any(|allowed| allowed == origin)
    }

    fn preflight(&self, request: &AxumRequest) -> Option<Response> {
        let requested_method = request
            .headers()
            .get(header::ACCESS_CONTROL_REQUEST_METHOD)?
            .to_str()
            .ok()?;
        let requested_method = Method::parse(requested_method).ok()?;
        if !self.methods.contains(&requested_method) {
            return None;
        }

        if let Some(requested_headers) = request
            .headers()
            .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
        {
            let requested_headers = requested_headers.to_str().ok()?;
            for name in requested_headers
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                if !self
                    .headers
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(name))
                {
                    return None;
                }
            }
        }

        let mut response = StatusCode::NO_CONTENT.into_response();
        insert(
            response.headers_mut(),
            header::ACCESS_CONTROL_ALLOW_METHODS,
            &self
                .methods
                .iter()
                .map(|method| method.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
        if !self.headers.is_empty() {
            insert(
                response.headers_mut(),
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                &self.headers.join(", "),
            );
        }
        if let Some(age) = self.max_age {
            insert(
                response.headers_mut(),
                header::ACCESS_CONTROL_MAX_AGE,
                &age.as_secs().to_string(),
            );
        }
        if self.credentials {
            insert(
                response.headers_mut(),
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                "true",
            );
        }
        for name in [
            header::ORIGIN,
            header::ACCESS_CONTROL_REQUEST_METHOD,
            header::ACCESS_CONTROL_REQUEST_HEADERS,
        ] {
            append_vary(&mut response, name);
        }
        Some(response)
    }

    fn decorate(&self, response: &mut Response, origin: &str) {
        if self.any_origin {
            insert(
                response.headers_mut(),
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                "*",
            );
        } else {
            insert(
                response.headers_mut(),
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                origin,
            );
        }
        if !self.expose_headers.is_empty() {
            insert(
                response.headers_mut(),
                header::ACCESS_CONTROL_EXPOSE_HEADERS,
                &self.expose_headers.join(", "),
            );
        }
        if self.credentials {
            insert(
                response.headers_mut(),
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                "true",
            );
        }
        append_vary(response, header::ORIGIN);
    }
}

/// Apply a [`Cors`] policy to a router.
///
/// This is public for the application's own router; an application normally
/// calls [`Application::cors`](crate::Application::cors) instead.
pub(crate) async fn middleware(
    State(cors): State<Cors>,
    request: AxumRequest,
    next: Next,
) -> Response {
    let origin = match request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    {
        Some(origin) => origin.to_string(),
        None => return next.run(request).await,
    };
    if !cors.allows_origin(&origin) {
        return next.run(request).await;
    }

    let preflight = request.method() == AxumMethod::OPTIONS
        && request
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);
    if preflight {
        return match cors.preflight(&request) {
            Some(mut response) => {
                cors.decorate(&mut response, &origin);
                response
            }
            None => {
                let mut response = StatusCode::FORBIDDEN.into_response();
                append_vary(&mut response, header::ORIGIN);
                response
            }
        };
    }

    let mut response = next.run(request).await;
    cors.decorate(&mut response, &origin);
    response
}

/// Insert a header with a value that is already a valid string. Method,
/// header and origin names are checked at policy validation, so a failure here
/// means the caller built the value from a request header; ignore that one
/// rather than panic inside a response.
fn insert(headers: &mut axum::http::HeaderMap, name: HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        headers.insert(name, value);
    }
}

fn append_vary(response: &mut Response, name: header::HeaderName) {
    let existing = response
        .headers()
        .get(header::VARY)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if existing
        .split(',')
        .any(|value| value.trim().eq_ignore_ascii_case(name.as_str()))
    {
        return;
    }
    let value = if existing.is_empty() {
        name.as_str().to_string()
    } else {
        format!("{existing}, {}", name.as_str())
    };
    insert(response.headers_mut(), header::VARY, &value);
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

    use super::*;

    fn service(cors: Cors) -> Router {
        Router::new()
            .route("/items", get(|| async { "items" }))
            .layer(axum::middleware::from_fn_with_state(cors, middleware))
    }

    fn request(method: &str, origin: &str) -> axum::http::Request<Body> {
        axum::http::Request::builder()
            .method(method)
            .uri("/items")
            .header(header::ORIGIN, origin)
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn a_simple_request_gets_the_exact_origin_and_vary() {
        let cors = Cors::new().allow_origin("https://app.example.com");
        let response = service(cors)
            .oneshot(request("GET", "https://app.example.com"))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "https://app.example.com"
        );
        assert_eq!(response.headers()[header::VARY], "origin");

        let credentialed = Cors::new()
            .allow_origin("https://app.example.com")
            .allow_credentials();
        let response = service(credentialed)
            .oneshot(request("GET", "https://app.example.com"))
            .await
            .unwrap();
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "https://app.example.com"
        );
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_CREDENTIALS],
            "true"
        );
    }

    #[tokio::test]
    async fn a_disallowed_origin_gets_no_permission_header() {
        let cors = Cors::new().allow_origin("https://app.example.com");
        let response = service(cors)
            .oneshot(request("GET", "https://other.example.com"))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    }

    #[tokio::test]
    async fn a_preflight_is_answered_before_the_route() {
        let cors = Cors::new()
            .allow_origin("https://app.example.com")
            .allow_methods([Method::Get, Method::Post])
            .allow_headers(["content-type"])
            .max_age(Duration::from_secs(600));
        let response = service(cors)
            .oneshot(
                axum::http::Request::builder()
                    .method("OPTIONS")
                    .uri("/items")
                    .header(header::ORIGIN, "https://app.example.com")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "https://app.example.com"
        );
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_METHODS],
            "GET, POST"
        );
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS],
            "content-type"
        );
        assert_eq!(response.headers()[header::ACCESS_CONTROL_MAX_AGE], "600");
    }

    #[tokio::test]
    async fn a_preflight_for_a_disallowed_header_is_refused() {
        let cors = Cors::new().allow_origin("https://app.example.com");
        let response = service(cors)
            .oneshot(
                axum::http::Request::builder()
                    .method("OPTIONS")
                    .uri("/items")
                    .header(header::ORIGIN, "https://app.example.com")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "x-other")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    }

    #[tokio::test]
    async fn a_wildcard_origin_is_written_as_star() {
        let cors = Cors::new().allow_any_origin();
        let response = service(cors)
            .oneshot(request("GET", "https://any.example.com"))
            .await
            .unwrap();

        assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    }

    #[test]
    fn credentials_and_a_wildcard_are_refused() {
        let cors = Cors::new().allow_any_origin().allow_credentials();
        assert!(cors.validate().is_err());
    }

    #[test]
    fn an_invalid_header_name_is_refused() {
        let cors = Cors::new()
            .allow_origin("https://app.example.com")
            .allow_header("not a header");
        assert!(cors.validate().is_err());
    }
}
