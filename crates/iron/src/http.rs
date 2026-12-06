//! The HTTP vocabulary shared by the server, the router and controllers.
//!
//! These are iron' own types — deliberately small and dependency free —
//! so that application code never has to name a `hyper` type. The server
//! translates between them at the edge.

use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use crate::error::{Error, Result};

/// An HTTP request method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Method {
    /// `GET`: read a representation.
    Get,
    /// `HEAD`: the headers `GET` would answer, without the body.
    Head,
    /// `POST`: submit data; neither safe nor idempotent.
    Post,
    /// `PUT`: replace a resource; idempotent.
    Put,
    /// `PATCH`: apply a partial update.
    Patch,
    /// `DELETE`: remove a resource; idempotent.
    Delete,
    /// `OPTIONS`: report what the resource allows.
    Options,
    /// `TRACE`: echo the request back.
    Trace,
    /// `CONNECT`: tunnel to another host.
    Connect,
}

impl Method {
    /// Every method iron knows, in the order a route table lists them.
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

    /// The uppercase wire token, such as `"GET"`.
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
            $(
                #[doc = concat!("`", stringify!($name), "` (", stringify!($code), "): ", $reason, ".")]
                pub const $name: Status = Status($code);
            )*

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
    /// A status from its three-digit code, or `None` outside 100–599.
    pub const fn from_u16(code: u16) -> Option<Status> {
        if code >= 100 && code <= 599 {
            Some(Status(code))
        } else {
            None
        }
    }

    /// The numeric status code, such as `404`.
    pub const fn code(self) -> u16 {
        self.0
    }

    /// True for `1xx`, where the request is still in progress.
    pub fn is_informational(self) -> bool {
        (100..200).contains(&self.0)
    }
    /// True for `2xx`.
    pub fn is_success(self) -> bool {
        (200..300).contains(&self.0)
    }
    /// True for `3xx`, which the client follows to another location.
    pub fn is_redirection(self) -> bool {
        (300..400).contains(&self.0)
    }
    /// True for `4xx`, caused by the request.
    pub fn is_client_error(self) -> bool {
        (400..500).contains(&self.0)
    }
    /// True for `5xx`, caused by the server.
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
/// `String` (iron only deals with text headers).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderMap {
    entries: Vec<(String, String)>,
}

impl HeaderMap {
    /// An empty header map.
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

    /// Whether any value is stored under `name`.
    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Remove the first value for `name`, returning it.
    pub fn remove(&mut self, name: &str) -> Option<String> {
        let name = name.to_ascii_lowercase();
        let index = self.entries.iter().position(|(k, _)| *k == name)?;
        Some(self.entries.remove(index).1)
    }

    /// Every header, in insertion order, names lowercased.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// How many header values are stored, counting repeats.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no header is stored.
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
    /// The request method.
    pub method: Method,
    /// The decoded path, always starting with `/` and never containing a
    /// query string. Duplicate slashes are collapsed.
    pub path: String,
    /// The raw query string, without the leading `?`.
    pub query_string: String,
    /// The request headers, names case-insensitive.
    pub headers: HeaderMap,
    /// The request body, exactly as it arrived.
    pub body: Vec<u8>,
    /// Path parameters captured by the router, in pattern order.
    /// Path parameters captured by the router, in pattern order.
    pub path_params: Vec<(String, String)>,
    /// The socket peer address, when the server has one.
    pub remote_addr: Option<String>,
}

impl Request {
    /// A request for `path`, with the method and no body or headers.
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

    /// A `GET` request, the fluent test-client form.
    pub fn get(path: impl Into<String>) -> Self {
        Request::new(Method::Get, path)
    }

    /// A `POST` request.
    pub fn post(path: impl Into<String>) -> Self {
        Request::new(Method::Post, path)
    }

    /// A `PUT` request.
    pub fn put(path: impl Into<String>) -> Self {
        Request::new(Method::Put, path)
    }

    /// A `PATCH` request.
    pub fn patch(path: impl Into<String>) -> Self {
        Request::new(Method::Patch, path)
    }

    /// A `DELETE` request.
    pub fn delete(path: impl Into<String>) -> Self {
        Request::new(Method::Delete, path)
    }

    /// A `HEAD` request.
    pub fn head(path: impl Into<String>) -> Self {
        Request::new(Method::Head, path)
    }

    /// An `OPTIONS` request.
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

    /// Set the raw request body.
    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    /// Set a URL-encoded form body and its content type.
    pub fn form(mut self, body: impl Into<String>) -> Self {
        self.headers
            .insert("content-type", "application/x-www-form-urlencoded");
        self.body = body.into().into_bytes();
        self
    }

    /// Set a JSON body and its content type.
    pub fn json(mut self, body: impl Into<String>) -> Self {
        self.headers.insert("content-type", "application/json");
        self.body = body.into().into_bytes();
        self
    }

    /// The captured path parameter `name`, if the route has one.
    pub fn path_param(&self, name: &str) -> Option<&str> {
        self.path_params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The media type without its parameters, if the request names one.
    pub fn content_type(&self) -> Option<&str> {
        self.headers
            .get("content-type")
            .map(|value| value.split(';').next().unwrap_or(value).trim())
    }

    /// Whether the body is a form, including a request with no content type.
    pub fn is_form(&self) -> bool {
        matches!(
            self.content_type(),
            Some("application/x-www-form-urlencoded") | Some("multipart/form-data")
        ) || self.content_type().is_none()
    }

    /// Whether the content type is exactly `application/json`.
    pub fn is_json(&self) -> bool {
        self.content_type() == Some("application/json")
    }

    /// Whether the body is a `multipart/form-data` submission.
    ///
    /// This is the content type a form with a file input sends. Its parts are
    /// read with [`MultipartForm`](crate::multipart::MultipartForm); params see
    /// only the text parts.
    pub fn is_multipart(&self) -> bool {
        self.content_type() == Some("multipart/form-data")
    }

    /// The body as UTF-8, replacing invalid sequences rather than failing.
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

    /// Whether the client prefers JSON by `Accept` or sent a JSON body.
    pub fn wants_json(&self) -> bool {
        matches!(self.headers.get("accept"), Some(accept) if accept.contains("application/json"))
            || self.is_json()
    }

    /// The first cookie named `name`, if the request carries one.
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

/// A body produced as chunks, for a response that is streamed rather than
/// buffered.
pub type BodyStream = Pin<Box<dyn futures_util::Stream<Item = Result<Vec<u8>>> + Send>>;

/// The handle a streamed response clones: the stream itself can only be
/// consumed once, so a clone shares the same stream.
#[derive(Clone)]
pub(crate) struct SharedStream(Arc<Mutex<Option<BodyStream>>>);

impl SharedStream {
    fn new(stream: BodyStream) -> SharedStream {
        SharedStream(Arc::new(Mutex::new(Some(stream))))
    }

    /// Take the stream out, leaving `None` for any later clone.
    pub(crate) fn take(&self) -> Option<BodyStream> {
        self.0.lock().ok().and_then(|mut stream| stream.take())
    }
}

impl fmt::Debug for SharedStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SharedStream(..)")
    }
}

impl PartialEq for SharedStream {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for SharedStream {}

/// An outbound HTTP response.
///
/// A buffered response keeps its bytes in [`Response::body`], exactly as
/// before. A streamed response carries a [`BodyStream`] instead; the server
/// hands it to axum so the chunks leave as they are produced. Equality of
/// buffered responses is unchanged; a streamed response is equal to another
/// only when they share the same stream handle (a clone), because two
/// streams cannot be compared without consuming them.
#[derive(Debug, Clone)]
pub struct Response {
    /// The response status.
    pub status: Status,
    /// The response headers.
    pub headers: HeaderMap,
    /// The buffered response body; empty for a streamed response.
    pub body: Vec<u8>,
    pub(crate) stream: Option<SharedStream>,
}

impl PartialEq for Response {
    fn eq(&self, other: &Self) -> bool {
        self.status == other.status
            && self.headers == other.headers
            && self.body == other.body
            && self.stream == other.stream
    }
}

impl Eq for Response {}

impl Default for Response {
    fn default() -> Self {
        Response {
            status: Status::OK,
            headers: HeaderMap::new(),
            body: Vec::new(),
            stream: None,
        }
    }
}

impl Response {
    /// An empty response with `status`.
    pub fn new(status: Status) -> Self {
        Response {
            status,
            headers: HeaderMap::new(),
            body: Vec::new(),
            stream: None,
        }
    }

    /// A `200 OK` with no body.
    pub fn ok() -> Self {
        Response::new(Status::OK)
    }

    /// A `201 Created` with no body.
    pub fn created() -> Self {
        Response::new(Status::CREATED)
    }

    /// A `204 No Content`, which must not carry a body.
    pub fn no_content() -> Self {
        Response::new(Status::NO_CONTENT)
    }

    /// A `404 Not Found` with no body.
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

    /// A `200 OK` with an HTML body and content type.
    pub fn html(body: impl Into<String>) -> Self {
        let mut response = Response::ok();
        response
            .headers
            .insert("content-type", "text/html; charset=utf-8");
        response.body = body.into().into_bytes();
        response
    }

    /// A `200 OK` with a plain-text body and content type.
    pub fn text(body: impl Into<String>) -> Self {
        let mut response = Response::ok();
        response
            .headers
            .insert("content-type", "text/plain; charset=utf-8");
        response.body = body.into().into_bytes();
        response
    }

    /// A `200 OK` with `value` serialised as JSON.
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

    /// A `200 OK` with raw bytes and `application/octet-stream`.
    pub fn bytes(body: impl Into<Vec<u8>>) -> Self {
        let mut response = Response::ok();
        response
            .headers
            .insert("content-type", "application/octet-stream");
        response.body = body.into();
        response
    }

    /// An XML response, `application/xml; charset=utf-8`.
    ///
    /// iron does not ship an XML serialiser, so the caller supplies the
    /// document text. That is the same seam as Rails' `render xml:`, whose
    /// serialisation comes from the application's model.
    pub fn xml(body: impl Into<String>) -> Self {
        let mut response = Response::ok();
        response
            .headers
            .insert("content-type", "application/xml; charset=utf-8");
        response.body = body.into().into_bytes();
        response
    }

    /// A response whose body is produced as chunks, for a `Context::stream`
    /// action.
    ///
    /// The chunks are yielded in order and are not collected by iron; the
    /// server translates the stream to axum's `Body::from_stream`. A
    /// streamed response's `body` stays empty: setting it with
    /// [`Response::with_body`] would make the response buffered instead,
    /// and `with_body` clears the stream to keep that meaning.
    pub fn stream<S>(chunks: S) -> Self
    where
        S: futures_util::Stream<Item = Result<Vec<u8>>> + Send + 'static,
    {
        let mut response = Response::bytes(Vec::new());
        response.stream = Some(SharedStream::new(Box::pin(chunks)));
        response
    }

    /// Whether this response carries a stream rather than buffered bytes.
    pub fn is_streaming(&self) -> bool {
        self.stream.is_some()
    }

    /// Replace the status.
    pub fn with_status(mut self, status: Status) -> Self {
        self.status = status;
        self
    }

    /// Insert a header, replacing an existing value with the same name.
    pub fn with_header(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// Replace the body; a previously streamed response becomes buffered.
    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self.stream = None;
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

    /// The response's content type, if it names one.
    pub fn content_type(&self) -> Option<&str> {
        self.headers.get("content-type")
    }

    /// The `Location` header of a redirect, if there is one.
    pub fn location(&self) -> Option<&str> {
        self.headers.get("location")
    }

    /// The body as UTF-8, replacing invalid sequences rather than failing.
    pub fn body_string(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Whether the status is `2xx`.
    pub fn is_success(&self) -> bool {
        self.status.is_success()
    }

    /// Whether the status is `3xx`.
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

/// Minimal HTML escaping, used whenever iron writes user data into a page.
/// Escape the five HTML-significant characters (`& < > " '`) for text content.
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

    #[test]
    fn buffered_responses_still_compare_by_their_bytes() {
        let left = Response::text("same");
        let right = Response::text("same");
        assert_eq!(left, right);
        assert_ne!(left, Response::text("different"));
    }

    #[test]
    fn a_streamed_response_is_not_equal_to_a_buffered_one() {
        let streamed = Response::stream(futures_util::stream::iter(vec![Ok(b"one".to_vec())]));
        assert!(streamed.is_streaming());
        assert!(streamed.body.is_empty());
        assert_ne!(streamed, Response::text(""));

        // A clone shares the handle, so it still compares equal: the two
        // name the same stream, even though only one can consume it.
        assert_eq!(streamed.clone(), streamed);
    }

    #[test]
    fn xml_responses_set_their_content_type() {
        let response = Response::xml("<post><title>Hi</title></post>");
        assert_eq!(
            response.content_type(),
            Some("application/xml; charset=utf-8")
        );
        assert_eq!(response.body_string(), "<post><title>Hi</title></post>");
    }

    #[test]
    fn replacing_the_body_makes_a_streamed_response_buffered() {
        let streamed = Response::stream(futures_util::stream::iter(vec![Ok(b"one".to_vec())]))
            .with_body("replacement");
        assert!(!streamed.is_streaming());
        assert_eq!(streamed.body_string(), "replacement");
        assert_eq!(streamed, Response::bytes("replacement"));
    }
}
