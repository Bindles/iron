//! Neutral HTTP values.
//!
//! An adapter parses its framework request into [`RequestData`], calls the core
//! `Auth::handle`, then writes the [`Reply`]. The core does not read a socket, a
//! cookie header or a body.

use std::collections::BTreeMap;

use http::{HeaderName, HeaderValue, Method, StatusCode};

/// Flat form or JSON fields.
///
/// The current auth routes use flat names such as `email`, `password` and
/// `authenticity_token`. An adapter maps a form or a JSON object into this type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Params {
    values: BTreeMap<String, Vec<String>>,
}

impl Params {
    /// Create empty params.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one value. A repeated field keeps every value.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.values
            .entry(key.into())
            .or_default()
            .push(value.into());
    }

    /// The first value for a key.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values
            .get(key)
            .and_then(|values| values.first())
            .map(String::as_str)
    }

    /// Every value for a key.
    pub fn get_all(&self, key: &str) -> &[String] {
        self.values.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The first value, or an empty string.
    pub fn string(&self, key: &str) -> String {
        self.get(key).unwrap_or_default().to_string()
    }

    /// A checkbox or form boolean: `1`, `true`, `on` or `yes`.
    pub fn bool_field(&self, key: &str) -> bool {
        self.get(key).is_some_and(|value| {
            matches!(
                value.to_ascii_lowercase().as_str(),
                "1" | "true" | "on" | "yes"
            )
        })
    }

    /// Whether there are no fields.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// Iterate over every key and its values.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.values
            .iter()
            .map(|(key, values)| (key.as_str(), values.as_slice()))
    }
}

/// One auth request, already parsed by an adapter.
#[derive(Debug, Clone)]
pub struct RequestData {
    /// The HTTP method.
    pub method: Method,
    /// The path relative to `AuthConfig::path_prefix`, for example `/login`.
    pub path: String,
    /// Flat form or JSON fields.
    pub params: Params,
    /// Whether the client asked for JSON.
    pub wants_json: bool,
    /// The CSRF field or header value.
    pub csrf_submitted: Option<String>,
    /// The client address, when the host knows it.
    pub client_ip: Option<String>,
    /// The raw remember cookie, when present.
    pub remember_token: Option<String>,
}

impl RequestData {
    /// Build a request with no body fields and no optional values.
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        RequestData {
            method,
            path: path.into(),
            params: Params::new(),
            wants_json: false,
            csrf_submitted: None,
            client_ip: None,
            remember_token: None,
        }
    }
}

/// A neutral response.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    /// The status code.
    pub status: StatusCode,
    /// Extra headers. The adapter writes them after the security headers.
    pub headers: Vec<(HeaderName, HeaderValue)>,
    /// Cookies to write as `Set-Cookie`.
    pub cookies: Vec<Cookie>,
    /// The body.
    pub body: Body,
}

impl Reply {
    /// An empty reply with a status.
    pub fn new(status: StatusCode) -> Self {
        Reply {
            status,
            headers: Vec::new(),
            cookies: Vec::new(),
            body: Body::Empty,
        }
    }

    /// An HTML reply.
    pub fn html(status: StatusCode, body: impl Into<String>) -> Self {
        Reply {
            status,
            headers: Vec::new(),
            cookies: Vec::new(),
            body: Body::Html(body.into()),
        }
    }

    /// A JSON reply.
    pub fn json(status: StatusCode, body: serde_json::Value) -> Self {
        Reply {
            status,
            headers: Vec::new(),
            cookies: Vec::new(),
            body: Body::Json(body),
        }
    }

    /// Add a header.
    pub fn header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.push((name, value));
        self
    }

    /// Add a cookie.
    pub fn cookie(mut self, cookie: Cookie) -> Self {
        self.cookies.push(cookie);
        self
    }

    /// A `303 See Other` redirect.
    pub fn redirect(location: impl AsRef<str>) -> Self {
        let value = HeaderValue::from_bytes(location.as_ref().as_bytes())
            .unwrap_or_else(|_| HeaderValue::from_static("/"));
        Reply::new(StatusCode::SEE_OTHER).header(HeaderName::from_static("location"), value)
    }
}

/// A neutral response body.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// No body, for `HEAD` or a `204`.
    Empty,
    /// An HTML page.
    Html(String),
    /// A JSON value.
    Json(serde_json::Value),
}

/// A `Set-Cookie` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    /// The cookie name.
    pub name: String,
    /// The cookie value. The caller supplies a cookie-safe value.
    pub value: String,
    /// `Max-Age`, in seconds.
    pub max_age: Option<i64>,
    /// The cookie path.
    pub path: String,
    /// Whether the cookie is `HttpOnly`.
    pub http_only: bool,
    /// Whether the cookie is `Secure`.
    pub secure: bool,
    /// The `SameSite` policy.
    pub same_site: SameSite,
}

impl Cookie {
    /// A `HttpOnly`, `SameSite=Lax` cookie on `/`.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Cookie {
            name: name.into(),
            value: value.into(),
            max_age: None,
            path: "/".to_string(),
            http_only: true,
            secure: false,
            same_site: SameSite::Lax,
        }
    }

    /// Render the `Set-Cookie` value.
    pub fn to_set_cookie(&self) -> String {
        let mut out = format!("{}={}; Path={}", self.name, self.value, self.path);
        if let Some(max_age) = self.max_age {
            out.push_str(&format!("; Max-Age={max_age}"));
        }
        if self.http_only {
            out.push_str("; HttpOnly");
        }
        if self.secure {
            out.push_str("; Secure");
        }
        out.push_str(&format!("; SameSite={}", self.same_site.as_str()));
        out
    }
}

/// The `SameSite` cookie policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    /// Lax: send on top-level navigation and same-site requests.
    Lax,
    /// Strict: send only on same-site requests.
    Strict,
    /// None: send cross-site; requires `Secure` in modern browsers.
    None,
}

impl SameSite {
    /// The cookie attribute spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            SameSite::Lax => "Lax",
            SameSite::Strict => "Strict",
            SameSite::None => "None",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_keep_repeated_values_and_parse_booleans() {
        let mut params = Params::new();
        params.insert("tag", "a");
        params.insert("tag", "b");
        params.insert("remember_me", "on");
        assert_eq!(params.get("tag"), Some("a"));
        assert_eq!(params.get_all("tag"), ["a", "b"]);
        assert!(params.bool_field("remember_me"));
        assert!(!params.bool_field("missing"));
        assert_eq!(params.string("missing"), "");
    }

    #[test]
    fn cookies_have_safe_defaults() {
        let cookie = Cookie::new("session", "abc");
        assert_eq!(
            cookie.to_set_cookie(),
            "session=abc; Path=/; HttpOnly; SameSite=Lax"
        );
    }

    #[test]
    fn redirects_are_303_with_a_location() {
        let reply = Reply::redirect("/auth/login");
        assert_eq!(reply.status, StatusCode::SEE_OTHER);
        assert_eq!(reply.headers[0].1.to_str().unwrap(), "/auth/login");
    }

    #[test]
    fn request_data_starts_empty() {
        let request = RequestData::new(Method::GET, "/login");
        assert_eq!(request.path, "/login");
        assert!(request.params.is_empty());
        assert!(!request.wants_json);
    }
}
