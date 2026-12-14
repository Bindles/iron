//! Neutral HTTP values.
//!
//! An adapter reads its framework request, calls [`RequestData::parse`] for the
//! shared request parsing, then calls the core `Auth::handle` and writes the
//! [`Reply`]. The core does no socket I/O and owns no framework types.

use std::collections::BTreeMap;
use std::str;

use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};

/// The largest auth request body an adapter should read: 64 KiB.
pub const MAX_REQUEST_BODY: usize = 64 * 1024;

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
    /// The client user agent, when the host passed one.
    pub user_agent: Option<String>,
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
            user_agent: None,
        }
    }

    /// Parse a framework request into neutral auth input.
    ///
    /// `body` is already read and limited by the adapter. The helper parses the
    /// query string, a form or JSON body, JSON negotiation, the CSRF header or
    /// field, the remember cookie and the path below `path_prefix`. It does not
    /// read a client address: forwarded headers are client-controlled, so an
    /// adapter passes a trusted address with [`RequestData::parse_with_client_ip`].
    /// A malformed body is a [`StatusCode`].
    pub fn parse(
        parts: &http::request::Parts,
        body: &[u8],
        path_prefix: &str,
        remember_cookie: &str,
    ) -> Result<Self, StatusCode> {
        Self::parse_with_client_ip(parts, body, path_prefix, remember_cookie, None)
    }

    /// Parse a request and set the client address the host trusts.
    ///
    /// Pass the socket peer by default. Pass a forwarded address only when a
    /// proxy overwrites `X-Forwarded-For` or `X-Real-IP`; see
    /// [`RequestData::forwarded_client_ip`].
    pub fn parse_with_client_ip(
        parts: &http::request::Parts,
        body: &[u8],
        path_prefix: &str,
        remember_cookie: &str,
        client_ip: Option<String>,
    ) -> Result<Self, StatusCode> {
        let mut params = parse_query(parts.uri.query());
        parse_body(&mut params, content_type(&parts.headers).as_deref(), body)?;

        let csrf_submitted = header_string(&parts.headers, "x-csrf-token")
            .or_else(|| params.get("authenticity_token").map(str::to_string));

        Ok(RequestData {
            method: parts.method.clone(),
            path: relative_path(path_prefix, parts.uri.path()),
            params,
            wants_json: wants_json(&parts.headers, parts.uri.query()),
            csrf_submitted,
            client_ip,
            remember_token: cookie_value(&parts.headers, remember_cookie),
            user_agent: header_string(&parts.headers, "user-agent"),
        })
    }

    /// A GET request with no body fields.
    pub fn get(path: impl Into<String>) -> Self {
        RequestData::new(Method::GET, path)
    }

    /// A POST request with no body fields.
    pub fn post(path: impl Into<String>) -> Self {
        RequestData::new(Method::POST, path)
    }

    /// Read the first forwarded client address, if any.
    ///
    /// Use this only when a reverse proxy overwrites the header. A direct
    /// client can send any value it likes.
    pub fn forwarded_client_ip(headers: &HeaderMap) -> Option<String> {
        header_string(headers, "x-forwarded-for")
            .and_then(|value| value.split(',').next().map(str::trim).map(str::to_string))
            .or_else(|| header_string(headers, "x-real-ip"))
    }
}

fn relative_path(prefix: &str, path: &str) -> String {
    let path = path
        .strip_prefix(prefix)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        .unwrap_or(path);
    if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    }
}

fn wants_json(headers: &HeaderMap, query: Option<&str>) -> bool {
    let accepts_json = headers
        .get(http::header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("application/json"));
    let sends_json = headers
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    let asks_json = query.is_some_and(|query| {
        query
            .split('&')
            .any(|pair| pair == "format=json" || pair == "format=JSON")
    });
    accepts_json || sends_json || asks_json
}

fn content_type(headers: &HeaderMap) -> Option<String> {
    headers
        .get(http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or(value).trim().to_string())
}

fn parse_body(
    params: &mut Params,
    content_type: Option<&str>,
    body: &[u8],
) -> Result<(), StatusCode> {
    if body.is_empty() {
        return Ok(());
    }
    match content_type {
        Some("application/json") => parse_json(params, body),
        Some("application/x-www-form-urlencoded") | None => parse_form(params, body),
        Some(_) => Err(StatusCode::UNSUPPORTED_MEDIA_TYPE),
    }
}

fn parse_query(query: Option<&str>) -> Params {
    let mut params = Params::new();
    if let Some(query) = query {
        parse_pairs(&mut params, query);
    }
    params
}

fn parse_pairs(params: &mut Params, input: &str) {
    for pair in input.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_form(key);
        if !key.is_empty() {
            params.insert(key, decode_form(value));
        }
    }
}

fn parse_form(params: &mut Params, body: &[u8]) -> Result<(), StatusCode> {
    let body = str::from_utf8(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    parse_pairs(params, body);
    Ok(())
}

fn decode_form(value: &str) -> String {
    let value = value.replace('+', " ");
    percent_encoding::percent_decode_str(&value)
        .decode_utf8_lossy()
        .into_owned()
}

fn parse_json(params: &mut Params, body: &[u8]) -> Result<(), StatusCode> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let Some(object) = value.as_object() else {
        return Err(StatusCode::BAD_REQUEST);
    };
    for (key, value) in object {
        match value {
            serde_json::Value::String(value) => params.insert(key.clone(), value.clone()),
            serde_json::Value::Bool(value) => params.insert(key.clone(), value.to_string()),
            serde_json::Value::Number(value) => params.insert(key.clone(), value.to_string()),
            serde_json::Value::Null => {}
            _ => return Err(StatusCode::BAD_REQUEST),
        }
    }
    Ok(())
}

fn header_string(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let header = headers.get(http::header::COOKIE)?.to_str().ok()?;
    header.split(';').find_map(|pair| {
        let (key, value) = pair.trim().split_once('=')?;
        (key == name).then(|| value.to_string())
    })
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

    #[test]
    fn forwarded_addresses_need_an_explicit_trust_decision() {
        let request = http::Request::builder()
            .uri("/auth/login")
            .header("x-forwarded-for", "203.0.113.7, 10.0.0.1")
            .body(())
            .unwrap();
        let (parts, _) = request.into_parts();

        let parsed = RequestData::parse(&parts, b"", "/auth", "session").unwrap();
        assert_eq!(parsed.client_ip, None);
        assert_eq!(
            RequestData::forwarded_client_ip(&parts.headers).as_deref(),
            Some("203.0.113.7")
        );

        let parsed = RequestData::parse_with_client_ip(
            &parts,
            b"",
            "/auth",
            "session",
            Some("198.51.100.9".to_string()),
        )
        .unwrap();
        assert_eq!(parsed.client_ip.as_deref(), Some("198.51.100.9"));
    }
}
