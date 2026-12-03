//! The HTTP vocabulary shared by the server, the router and controllers.
//!
//! These are ironrails' own types — deliberately small and dependency free —
//! so that application code never has to name a `hyper` type. The server
//! translates between them at the edge.

use std::fmt;

use crate::error::{Error, Result};

/// An HTTP request method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    Trace,
    Connect,
}

impl Method {
    pub const ALL: [Method; 9] = [
        Method::Get,
        Method::Head,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Delete,
        Method::Options,
        Method::Trace,
        Method::Connect,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
            Method::Options => "OPTIONS",
            Method::Trace => "TRACE",
            Method::Connect => "CONNECT",
        }
    }

    /// Methods that must not change state.
    pub fn is_safe(self) -> bool {
        matches!(
            self,
            Method::Get | Method::Head | Method::Options | Method::Trace
        )
    }

    /// Methods that are safe to retry.
    pub fn is_idempotent(self) -> bool {
        self.is_safe() || matches!(self, Method::Put | Method::Delete)
    }

    /// Methods that require a CSRF token (Rails' `protect_from_forgery`).
    pub fn requires_csrf(self) -> bool {
        !self.is_safe()
    }

    /// Parse from an uppercase method string.
    pub fn parse(value: &str) -> Result<Method> {
        Ok(match value.to_ascii_uppercase().as_str() {
            "GET" => Method::Get,
            "HEAD" => Method::Head,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "PATCH" => Method::Patch,
            "DELETE" => Method::Delete,
            "OPTIONS" => Method::Options,
            "TRACE" => Method::Trace,
            "CONNECT" => Method::Connect,
            other => return Err(Error::bad_request(format!("unknown HTTP method `{other}`"))),
        })
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for Method {
    type Err = Error;
    fn from_str(s: &str) -> Result<Method> {
        Method::parse(s)
    }
}

/// An HTTP status code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Status(u16);

macro_rules! statuses {
    ($($name:ident = $code:expr, $reason:literal;)*) => {
        impl Status {
            $(pub const $name: Status = Status($code);)*

            /// The canonical reason phrase, if this is a known status.
            pub fn canonical_reason(self) -> Option<&'static str> {
                match self.0 {
                    $($code => Some($reason),)*
                    _ => None,
                }
            }
        }
    };
}

statuses! {
    CONTINUE = 100, "Continue";
    SWITCHING_PROTOCOLS = 101, "Switching Protocols";
    OK = 200, "OK";
    CREATED = 201, "Created";
    ACCEPTED = 202, "Accepted";
    NO_CONTENT = 204, "No Content";
    PARTIAL_CONTENT = 206, "Partial Content";
    MOVED_PERMANENTLY = 301, "Moved Permanently";
    FOUND = 302, "Found";
    SEE_OTHER = 303, "See Other";
    NOT_MODIFIED = 304, "Not Modified";
    TEMPORARY_REDIRECT = 307, "Temporary Redirect";
    PERMANENT_REDIRECT = 308, "Permanent Redirect";
    BAD_REQUEST = 400, "Bad Request";
    UNAUTHORIZED = 401, "Unauthorized";
    FORBIDDEN = 403, "Forbidden";
    NOT_FOUND = 404, "Not Found";
    METHOD_NOT_ALLOWED = 405, "Method Not Allowed";
    NOT_ACCEPTABLE = 406, "Not Acceptable";
    REQUEST_TIMEOUT = 408, "Request Timeout";
    CONFLICT = 409, "Conflict";
    GONE = 410, "Gone";
    LENGTH_REQUIRED = 411, "Length Required";
    PAYLOAD_TOO_LARGE = 413, "Payload Too Large";
    UNSUPPORTED_MEDIA_TYPE = 415, "Unsupported Media Type";
    UNPROCESSABLE_ENTITY = 422, "Unprocessable Entity";
    TOO_MANY_REQUESTS = 429, "Too Many Requests";
    INTERNAL_SERVER_ERROR = 500, "Internal Server Error";
    NOT_IMPLEMENTED = 501, "Not Implemented";
    BAD_GATEWAY = 502, "Bad Gateway";
    SERVICE_UNAVAILABLE = 503, "Service Unavailable";
    GATEWAY_TIMEOUT = 504, "Gateway Timeout";
}

impl Status {
    pub const fn from_u16(code: u16) -> Option<Status> {
        if code >= 100 && code <= 599 {
            Some(Status(code))
        } else {
            None
        }
    }

    pub const fn code(self) -> u16 {
        self.0
    }

    pub fn is_informational(self) -> bool {
        (100..200).contains(&self.0)
    }
    pub fn is_success(self) -> bool {
        (200..300).contains(&self.0)
    }
    pub fn is_redirection(self) -> bool {
        (300..400).contains(&self.0)
    }
    pub fn is_client_error(self) -> bool {
        (400..500).contains(&self.0)
    }
    pub fn is_server_error(self) -> bool {
        (500..600).contains(&self.0)
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.canonical_reason() {
            Some(reason) => write!(f, "{} {}", self.0, reason),
            None => write!(f, "{}", self.0),
        }
    }
}

/// A small, case-insensitive header map.
///
/// Header names are stored lowercased; values keep their original bytes as a
/// `String` (ironrails only deals with text headers).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderMap {
    entries: Vec<(String, String)>,
}

impl HeaderMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert, replacing any existing values for this name.
    pub fn insert(&mut self, name: impl AsRef<str>, value: impl Into<String>) {
        let name = name.as_ref().to_ascii_lowercase();
        self.entries.retain(|(k, _)| *k != name);
        self.entries.push((name, value.into()));
    }

    /// Append, keeping existing values (used for `Set-Cookie`).
    pub fn append(&mut self, name: impl AsRef<str>, value: impl Into<String>) {
        self.entries
            .push((name.as_ref().to_ascii_lowercase(), value.into()));
    }

    /// The first value for a header.
    pub fn get(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.entries
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Every value for a header, in insertion order.
    pub fn get_all(&self, name: &str) -> Vec<&str> {
        let name = name.to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn remove(&mut self, name: &str) -> Option<String> {
        let name = name.to_ascii_lowercase();
        let index = self.entries.iter().position(|(k, _)| *k == name)?;
        Some(self.entries.remove(index).1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Parse a `Cookie` header into name/value pairs.
    pub fn cookies(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for header in self.get_all("cookie") {
            for pair in header.split(';') {
                let pair = pair.trim();
                if pair.is_empty() {
                    continue;
                }
                match pair.split_once('=') {
                    Some((name, value)) => {
                        out.push((name.trim().to_string(), value.trim().to_string()))
                    }
                    None => out.push((pair.to_string(), String::new())),
                }
            }
        }
        out
    }
}

impl<'a> IntoIterator for &'a HeaderMap {
    type Item = (&'a str, &'a str);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (String, String)>,
        fn(&(String, String)) -> (&str, &str),
    >;
    fn into_iter(self) -> Self::IntoIter {
        fn pair(entry: &(String, String)) -> (&str, &str) {
            (entry.0.as_str(), entry.1.as_str())
        }
        self.entries
            .iter()
            .map(pair as fn(&(String, String)) -> (&str, &str))
    }
}

/// An inbound HTTP request.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: Method,
    /// The decoded path, always starting with `/` and never containing a
    /// query string. Duplicate slashes are collapsed.
    pub path: String,
    /// The raw query string, without the leading `?`.
    pub query_string: String,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
    /// Path parameters captured by the router, in pattern order.
    pub path_params: Vec<(String, String)>,
    pub remote_addr: Option<String>,
}

impl Request {
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        let path = path.into();
        let (path, query_string) = match path.split_once('?') {
            Some((path, query)) => (path.to_string(), query.to_string()),
            None => (path, String::new()),
        };
        Request {
            method,
            path: normalize_path(&path),
            query_string,
            headers: HeaderMap::new(),
            body: Vec::new(),
            path_params: Vec::new(),
            remote_addr: None,
        }
    }

    /// Fluent constructor used by the in-process test client.
    pub fn with(method: Method, path: impl Into<String>) -> Self {
        Request::new(method, path)
    }

    pub fn get(path: impl Into<String>) -> Self {
        Request::new(Method::Get, path)
    }

    pub fn post(path: impl Into<String>) -> Self {
        Request::new(Method::Post, path)
    }

    pub fn put(path: impl Into<String>) -> Self {
        Request::new(Method::Put, path)
    }

    pub fn patch(path: impl Into<String>) -> Self {
        Request::new(Method::Patch, path)
    }

    pub fn delete(path: impl Into<String>) -> Self {
        Request::new(Method::Delete, path)
    }

    pub fn head(path: impl Into<String>) -> Self {
        Request::new(Method::Head, path)
    }

    pub fn options(path: impl Into<String>) -> Self {
        Request::new(Method::Options, path)
    }

    /// Add a request header.
    ///
    /// Values are appended, not replaced, so repeated headers (notably
    /// `Cookie`) survive. `HeaderMap::get` still returns the first value.
    pub fn header(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        self.headers.append(name, value);
        self
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    pub fn form(mut self, body: impl Into<String>) -> Self {
        self.headers
            .insert("content-type", "application/x-www-form-urlencoded");
        self.body = body.into().into_bytes();
        self
    }

    pub fn json(mut self, body: impl Into<String>) -> Self {
        self.headers.insert("content-type", "application/json");
        self.body = body.into().into_bytes();
        self
    }

    pub fn path_param(&self, name: &str) -> Option<&str> {
        self.path_params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn content_type(&self) -> Option<&str> {
        self.headers
            .get("content-type")
            .map(|value| value.split(';').next().unwrap_or(value).trim())
    }

    pub fn is_form(&self) -> bool {
        matches!(
            self.content_type(),
            Some("application/x-www-form-urlencoded") | Some("multipart/form-data")
        ) || self.content_type().is_none()
    }

    pub fn is_json(&self) -> bool {
        self.content_type() == Some("application/json")
    }

    pub fn body_string(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Does the client accept `text/html`? Browsers do; `curl` with a JSON
    /// Accept header does not. Used for `respond_to`-style content negotiation.
    pub fn wants_html(&self) -> bool {
        match self.headers.get("accept") {
            Some(accept) => {
                accept.contains("text/html") || accept.contains("*/*") || accept.trim().is_empty()
            }
            None => true,
        }
    }

    pub fn wants_json(&self) -> bool {
        matches!(self.headers.get("accept"), Some(accept) if accept.contains("application/json"))
            || self.is_json()
    }

    pub fn cookie(&self, name: &str) -> Option<String> {
        self.headers
            .cookies()
            .into_iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    /// The `X-Forwarded-For` aware client address.
    pub fn client_ip(&self) -> Option<String> {
        self.headers
            .get("x-forwarded-for")
            .and_then(|value| value.split(',').next())
            .map(|value| value.trim().to_string())
            .or_else(|| self.remote_addr.clone())
    }
}

/// Collapse `//`, keep a leading slash, strip a trailing slash (except root).
pub fn normalize_path(path: &str) -> String {
    let trimmed = path.trim();
    let with_root = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    let mut out = String::with_capacity(with_root.len());
    let mut last_was_slash = false;
    for ch in with_root.chars() {
        if ch == '/' {
            if last_was_slash {
                continue;
            }
            last_was_slash = true;
        } else {
            last_was_slash = false;
        }
        out.push(ch);
    }
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

/// An outbound HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: Status,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Default for Response {
    fn default() -> Self {
        Response {
            status: Status::OK,
            headers: HeaderMap::new(),
            body: Vec::new(),
        }
    }
}

impl Response {
    pub fn new(status: Status) -> Self {
        Response {
            status,
            headers: HeaderMap::new(),
            body: Vec::new(),
        }
    }

    pub fn ok() -> Self {
        Response::new(Status::OK)
    }

    pub fn created() -> Self {
        Response::new(Status::CREATED)
    }

    pub fn no_content() -> Self {
        Response::new(Status::NO_CONTENT)
    }

    pub fn not_found() -> Self {
        Response::new(Status::NOT_FOUND)
    }

    /// 302 redirect, mirroring Rails' `redirect_to`.
    pub fn redirect(location: impl Into<String>) -> Self {
        let mut response = Response::new(Status::FOUND);
        response.headers.insert("location", location.into());
        response
            .headers
            .insert("content-type", "text/html; charset=utf-8");
        response.body = b"<html><body>You are being redirected.</body></html>".to_vec();
        response
    }

    pub fn html(body: impl Into<String>) -> Self {
        let mut response = Response::ok();
        response
            .headers
            .insert("content-type", "text/html; charset=utf-8");
        response.body = body.into().into_bytes();
        response
    }

    pub fn text(body: impl Into<String>) -> Self {
        let mut response = Response::ok();
        response
            .headers
            .insert("content-type", "text/plain; charset=utf-8");
        response.body = body.into().into_bytes();
        response
    }

    pub fn json(value: &serde_json::Value) -> Result<Self> {
        let body = serde_json::to_vec(value)
            .map_err(|err| Error::Internal(format!("could not encode json: {err}")))?;
        let mut response = Response::ok();
        response
            .headers
            .insert("content-type", "application/json; charset=utf-8");
        response.body = body;
        Ok(response)
    }

    pub fn bytes(body: impl Into<Vec<u8>>) -> Self {
        let mut response = Response::ok();
        response
            .headers
            .insert("content-type", "application/octet-stream");
        response.body = body.into();
        response
    }

    pub fn with_status(mut self, status: Status) -> Self {
        self.status = status;
        self
    }

    pub fn with_header(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        self.headers.insert(name, value);
        self
    }

    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    /// Set a `Set-Cookie` header. `max_age` is in seconds.
    pub fn with_cookie(
        mut self,
        name: &str,
        value: &str,
        path: &str,
        max_age: Option<i64>,
        http_only: bool,
    ) -> Self {
        let mut cookie = format!("{name}={value}; Path={path}; SameSite=Lax");
        if let Some(max_age) = max_age {
            cookie.push_str(&format!("; Max-Age={max_age}"));
        }
        if http_only {
            cookie.push_str("; HttpOnly");
        }
        self.headers.append("set-cookie", cookie);
        self
    }

    /// Remove a cookie by setting an expired `Set-Cookie`.
    pub fn without_cookie(mut self, name: &str, path: &str) -> Self {
        self.headers.append(
            "set-cookie",
            format!("{name}=; Path={path}; Max-Age=0; SameSite=Lax"),
        );
        self
    }

    pub fn content_type(&self) -> Option<&str> {
        self.headers.get("content-type")
    }

    pub fn location(&self) -> Option<&str> {
        self.headers.get("location")
    }

    pub fn body_string(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn is_success(&self) -> bool {
        self.status.is_success()
    }

    pub fn is_redirect(&self) -> bool {
        self.status.is_redirection()
    }

    /// Read a `Set-Cookie` header by cookie name.
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.headers
            .get_all("set-cookie")
            .into_iter()
            .find_map(|raw| {
                let (key, rest) = raw.split_once('=')?;
                if key.trim() == name {
                    Some(rest.split(';').next().unwrap_or("").trim().to_string())
                } else {
                    None
                }
            })
    }
}

/// Minimal HTML escaping, used whenever ironrails writes user data into a page.
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_round_trips() {
        for method in Method::ALL {
            assert_eq!(Method::parse(method.as_str()).unwrap(), method);
        }
        assert!(Method::parse("brew").is_err());
    }

    #[test]
    fn safe_methods_do_not_require_csrf() {
        assert!(!Method::Get.requires_csrf());
        assert!(!Method::Head.requires_csrf());
        assert!(Method::Post.requires_csrf());
        assert!(Method::Delete.requires_csrf());
    }

    #[test]
    fn status_classification() {
        assert!(Status::OK.is_success());
        assert!(Status::FOUND.is_redirection());
        assert!(Status::NOT_FOUND.is_client_error());
        assert!(Status::INTERNAL_SERVER_ERROR.is_server_error());
        assert_eq!(Status::NOT_FOUND.canonical_reason(), Some("Not Found"));
        assert_eq!(Status::from_u16(99), None);
        assert_eq!(Status::from_u16(200), Some(Status::OK));
    }

    #[test]
    fn headers_are_case_insensitive() {
        let mut headers = HeaderMap::new();
        headers.insert("Content-Type", "text/html");
        assert_eq!(headers.get("content-type"), Some("text/html"));
        assert_eq!(headers.get("CONTENT-TYPE"), Some("text/html"));
        headers.insert("content-type", "application/json");
        assert_eq!(headers.len(), 1);
        assert_eq!(headers.get("content-type"), Some("application/json"));
    }

    #[test]
    fn set_cookie_keeps_multiple_values() {
        let mut headers = HeaderMap::new();
        headers.append("set-cookie", "a=1");
        headers.append("set-cookie", "b=2");
        assert_eq!(headers.get_all("set-cookie"), vec!["a=1", "b=2"]);
        assert_eq!(headers.get("set-cookie"), Some("a=1"));
    }

    #[test]
    fn cookies_are_parsed() {
        let request = Request::get("/")
            .header("cookie", "session=abc; flash=notice")
            .header("cookie", "other=1");
        assert_eq!(request.cookie("session"), Some("abc".to_string()));
        assert_eq!(request.cookie("other"), Some("1".to_string()));
        assert_eq!(request.cookie("missing"), None);
    }

    #[test]
    fn paths_are_normalized() {
        assert_eq!(normalize_path("posts"), "/posts");
        assert_eq!(normalize_path("//posts///1/"), "/posts/1");
        assert_eq!(normalize_path("/"), "/");
        let request = Request::get("/posts?page=2");
        assert_eq!(request.path, "/posts");
        assert_eq!(request.query_string, "page=2");
    }

    #[test]
    fn html_escaping_covers_dangerous_characters() {
        assert_eq!(
            escape_html(r#"<script>alert("x")&'</script>"#),
            "&lt;script&gt;alert(&quot;x&quot;)&amp;&#39;&lt;/script&gt;"
        );
    }

    #[test]
    fn redirect_points_at_location() {
        let response = Response::redirect("/posts");
        assert_eq!(response.status, Status::FOUND);
        assert_eq!(response.location(), Some("/posts"));
        assert!(response.is_redirect());
    }

    #[test]
    fn json_response_sets_content_type() {
        let response = Response::json(&serde_json::json!({"ok": true})).unwrap();
        assert_eq!(
            response.content_type(),
            Some("application/json; charset=utf-8")
        );
        assert_eq!(response.body_string(), r#"{"ok":true}"#);
    }
}
