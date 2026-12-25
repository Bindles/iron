//! The HTTP vocabulary shared by the server, the router and controllers.
//!
//! These are iron' own types — deliberately small — so that application code
//! names iron types at the edge. The server translates between them and
//! axum's HTTP types.

use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{HeaderMap as AxumHeaderMap, HeaderName, HeaderValue};
use futures_util::StreamExt as _;

use crate::error::{Error, Result};

/// An HTTP request method.
///
/// # Examples
///
/// ```
/// use iron::http::Method;
///
/// let method = Method::Post;
/// assert_eq!(method.as_str(), "POST");
/// assert!(method.requires_csrf());
/// ```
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
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Method;
    ///
    /// assert_eq!(Method::ALL.len(), 9);
    /// assert_eq!(Method::ALL[0], Method::Get);
    /// ```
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
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Method;
    ///
    /// assert_eq!(Method::Get.as_str(), "GET");
    /// assert_eq!(Method::Patch.as_str(), "PATCH");
    /// ```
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
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Method;
    ///
    /// assert!(Method::Get.is_safe());
    /// assert!(!Method::Post.is_safe());
    /// ```
    pub fn is_safe(self) -> bool {
        matches!(
            self,
            Method::Get | Method::Head | Method::Options | Method::Trace
        )
    }

    /// Methods that are safe to retry.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Method;
    ///
    /// assert!(Method::Put.is_idempotent());
    /// assert!(!Method::Post.is_idempotent());
    /// ```
    pub fn is_idempotent(self) -> bool {
        self.is_safe() || matches!(self, Method::Put | Method::Delete)
    }

    /// Methods that require a CSRF token (Rails' `protect_from_forgery`).
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Method;
    ///
    /// assert!(Method::Delete.requires_csrf());
    /// assert!(!Method::Get.requires_csrf());
    /// ```
    pub fn requires_csrf(self) -> bool {
        !self.is_safe()
    }

    /// Parse from an uppercase method string.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Method;
    ///
    /// assert_eq!(Method::parse("patch").unwrap(), Method::Patch);
    /// assert!(Method::parse("brew").is_err());
    /// ```
    pub fn parse(value: &str) -> Result<Method> {
        // Compare without uppercasing first: the old path allocated a String
        // for every request at the server edge, just to match nine constants.
        let method = match value.len() {
            3 if value.eq_ignore_ascii_case("GET") => Method::Get,
            3 if value.eq_ignore_ascii_case("PUT") => Method::Put,
            4 if value.eq_ignore_ascii_case("HEAD") => Method::Head,
            4 if value.eq_ignore_ascii_case("POST") => Method::Post,
            5 if value.eq_ignore_ascii_case("PATCH") => Method::Patch,
            5 if value.eq_ignore_ascii_case("TRACE") => Method::Trace,
            6 if value.eq_ignore_ascii_case("DELETE") => Method::Delete,
            7 if value.eq_ignore_ascii_case("OPTIONS") => Method::Options,
            7 if value.eq_ignore_ascii_case("CONNECT") => Method::Connect,
            _ => return Err(Error::bad_request(format!("unknown HTTP method `{value}`"))),
        };
        Ok(method)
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
///
/// # Examples
///
/// ```
/// use iron::http::Status;
///
/// let status = Status::from_u16(404).unwrap();
/// assert_eq!(status.canonical_reason(), Some("Not Found"));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Status(u16);

macro_rules! statuses {
    ($($name:ident = $code:expr, $reason:literal;)*) => {
        impl Status {
            $(
                #[doc = concat!(
                    "`", stringify!($name), "` (", stringify!($code), "): ", $reason, ".\n\n",
                    "# Examples\n\n```\n",
                    "use iron::http::Status;\n",
                    "assert_eq!(Status::", stringify!($name), ".code(), ", stringify!($code), ");\n",
                    "assert_eq!(Status::", stringify!($name), ".canonical_reason(), Some(\"", $reason, "\"));\n",
                    "```"
                )]
                pub const $name: Status = Status($code);
            )*

            /// The canonical reason phrase, if this is a known status.
            ///
            /// # Examples
            ///
            /// ```
            /// use iron::http::Status;
            ///
            /// assert_eq!(Status::OK.canonical_reason(), Some("OK"));
            /// assert_eq!(Status::from_u16(599).unwrap().canonical_reason(), None);
            /// ```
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
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Status;
    ///
    /// assert_eq!(Status::from_u16(201), Some(Status::CREATED));
    /// assert_eq!(Status::from_u16(42), None);
    /// ```
    pub const fn from_u16(code: u16) -> Option<Status> {
        if code >= 100 && code <= 599 {
            Some(Status(code))
        } else {
            None
        }
    }

    /// The numeric status code, such as `404`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Status;
    ///
    /// assert_eq!(Status::NOT_FOUND.code(), 404);
    /// ```
    pub const fn code(self) -> u16 {
        self.0
    }

    /// True for `1xx`, where the request is still in progress.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Status;
    ///
    /// assert!(Status::CONTINUE.is_informational());
    /// assert!(!Status::OK.is_informational());
    /// ```
    pub fn is_informational(self) -> bool {
        (100..200).contains(&self.0)
    }
    /// True for `2xx`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Status;
    ///
    /// assert!(Status::OK.is_success());
    /// assert!(!Status::NOT_FOUND.is_success());
    /// ```
    pub fn is_success(self) -> bool {
        (200..300).contains(&self.0)
    }
    /// True for `3xx`, which the client follows to another location.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Status;
    ///
    /// assert!(Status::FOUND.is_redirection());
    /// assert!(!Status::OK.is_redirection());
    /// ```
    pub fn is_redirection(self) -> bool {
        (300..400).contains(&self.0)
    }
    /// True for `4xx`, caused by the request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Status;
    ///
    /// assert!(Status::NOT_FOUND.is_client_error());
    /// assert!(!Status::INTERNAL_SERVER_ERROR.is_client_error());
    /// ```
    pub fn is_client_error(self) -> bool {
        (400..500).contains(&self.0)
    }
    /// True for `5xx`, caused by the server.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Status;
    ///
    /// assert!(Status::BAD_GATEWAY.is_server_error());
    /// assert!(!Status::NOT_FOUND.is_server_error());
    /// ```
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
/// Names and values are the HTTP crate's validated types, so a header can be
/// moved into an axum response without parsing its text again. A value that
/// is not visible text is not stored, which is the same set of headers the
/// old string map could send.
///
/// # Examples
///
/// ```
/// use iron::http::HeaderMap;
///
/// let mut headers = HeaderMap::new();
/// headers.insert("Content-Type", "text/html");
/// assert_eq!(headers.get("content-type"), Some("text/html"));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HeaderMap {
    // The HTTP crate's map owns validated names and values. Moving it in or
    // out costs a pointer, not one allocation per header.
    entries: AxumHeaderMap,
}

impl HeaderMap {
    /// An empty header map.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let headers = HeaderMap::new();
    /// assert!(headers.is_empty());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty header map with room for `capacity` entries.
    ///
    /// The default map grows its first insertion into a large bucket vector.
    /// A response that knows it will hold a content type and a length can
    /// reserve both and keep the compact representation.
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        HeaderMap {
            entries: AxumHeaderMap::with_capacity(capacity),
        }
    }

    /// Insert a header from static text, without copying either string.
    ///
    /// The names must be lowercase, as every stored name is.
    pub(crate) fn insert_static(&mut self, name: &'static str, value: &'static str) {
        debug_assert!(!name.bytes().any(|byte| byte.is_ascii_uppercase()));
        // The common name is a ready-made constant: no parse or validation
        // pass per response.
        let name = if name == "content-type" {
            axum::http::header::CONTENT_TYPE
        } else {
            HeaderName::from_static(name)
        };
        self.entries.insert(name, HeaderValue::from_static(value));
    }

    /// Set `content-length` from a number, without a temporary `String`.
    ///
    /// The header value still owns its bytes; only the decimal text no longer
    /// needs a heap `String` that is formatted, copied and dropped on every
    /// response. The replacement rule is the same as [`HeaderMap::insert`].
    pub(crate) fn insert_content_length(&mut self, len: usize) {
        // usize::MAX is 20 digits on a 64-bit target and 20 on 32-bit too.
        let mut buffer = [0u8; 20];
        let mut start = buffer.len();
        let mut value = len;
        loop {
            start -= 1;
            buffer[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        let Ok(text) = std::str::from_utf8(&buffer[start..]) else {
            return;
        };
        let Ok(value) = HeaderValue::from_str(text) else {
            return;
        };
        self.entries
            .insert(axum::http::header::CONTENT_LENGTH, value);
    }

    /// Whether a `content-length` header is present, without parsing the
    /// header name again on every response.
    pub(crate) fn has_content_length(&self) -> bool {
        self.entries
            .contains_key(axum::http::header::CONTENT_LENGTH)
    }

    /// Move an axum header map into this map, keeping only values that are
    /// visible text. Header names and values are already validated, so the
    /// move costs no per-header allocation. Repeated values keep their order.
    pub(crate) fn from_axum(mut headers: AxumHeaderMap) -> HeaderMap {
        if !headers.is_empty() {
            headers.retain(|_, value| value.to_str().is_ok());
        }
        HeaderMap { entries: headers }
    }

    /// Move this map into an axum header map without parsing the text again.
    pub(crate) fn into_axum(self) -> AxumHeaderMap {
        self.entries
    }

    /// Insert, replacing any existing values for this name.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.insert("Content-Type", "text/html");
    /// headers.insert("content-type", "application/json");
    /// assert_eq!(headers.len(), 1);
    /// ```
    pub fn insert(&mut self, name: impl AsRef<str>, value: impl Into<String>) {
        let Ok(name) = HeaderName::from_bytes(name.as_ref().as_bytes()) else {
            return;
        };
        let value = value.into();
        if let Ok(value) = HeaderValue::from_str(&value) {
            self.entries.insert(name, value);
        }
    }

    /// Append, keeping existing values (used for `Set-Cookie`).
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.append("set-cookie", "a=1");
    /// headers.append("set-cookie", "b=2");
    /// assert_eq!(headers.get_all("set-cookie"), vec!["a=1", "b=2"]);
    /// ```
    pub fn append(&mut self, name: impl AsRef<str>, value: impl Into<String>) {
        let Ok(name) = HeaderName::from_bytes(name.as_ref().as_bytes()) else {
            return;
        };
        let value = value.into();
        if let Ok(value) = HeaderValue::from_str(&value) {
            self.entries.append(name, value);
        }
    }

    /// The first value for a header.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.insert("content-type", "text/html");
    /// assert_eq!(headers.get("Content-Type"), Some("text/html"));
    /// assert_eq!(headers.get("accept"), None);
    /// ```
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries.get(name).and_then(|value| value.to_str().ok())
    }

    /// Every value for a header, in insertion order.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.append("accept", "text/html");
    /// headers.append("accept", "application/json");
    /// assert_eq!(headers.get_all("Accept"), vec!["text/html", "application/json"]);
    /// ```
    pub fn get_all(&self, name: &str) -> Vec<&str> {
        self.entries
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect()
    }

    /// Whether any value is stored under `name`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.insert("content-type", "text/html");
    /// assert!(headers.contains("CONTENT-TYPE"));
    /// assert!(!headers.contains("accept"));
    /// ```
    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Remove the first value for `name`, returning it.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.insert("x-test", "1");
    /// assert_eq!(headers.remove("X-Test"), Some("1".to_string()));
    /// assert!(headers.remove("x-test").is_none());
    /// ```
    pub fn remove(&mut self, name: &str) -> Option<String> {
        let name = HeaderName::from_bytes(name.as_bytes()).ok()?;
        let values: Vec<HeaderValue> = self
            .entries
            .get_all(name.as_str())
            .iter()
            .cloned()
            .collect();
        let first = values.first()?.to_str().ok()?.to_string();
        self.entries.remove(name.as_str());
        for value in values.into_iter().skip(1) {
            self.entries.append(name.clone(), value);
        }
        Some(first)
    }

    /// Every header, in the HTTP map's order, names lowercased.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.insert("B", "2");
    /// headers.insert("a", "1");
    /// let mut pairs: Vec<(&str, &str)> = headers.iter().collect();
    /// pairs.sort_unstable();
    /// assert_eq!(pairs, vec![("a", "1"), ("b", "2")]);
    /// ```
    pub fn iter(&self) -> HeaderMapIter<'_> {
        HeaderMapIter {
            inner: self.entries.iter(),
        }
    }

    /// How many header values are stored, counting repeats.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.append("set-cookie", "a=1");
    /// headers.append("set-cookie", "b=2");
    /// assert_eq!(headers.len(), 2);
    /// ```
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no header is stored.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// assert!(headers.is_empty());
    /// headers.insert("accept", "*/*");
    /// assert!(!headers.is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Parse a `Cookie` header into name/value pairs.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::HeaderMap;
    ///
    /// let mut headers = HeaderMap::new();
    /// headers.append("cookie", "session=abc; theme=dark");
    /// headers.append("cookie", "other=1");
    /// let cookies = headers.cookies();
    /// assert_eq!(cookies[0], ("session".to_string(), "abc".to_string()));
    /// assert_eq!(cookies[2], ("other".to_string(), "1".to_string()));
    /// ```
    pub fn cookies(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for value in self.entries.get_all("cookie") {
            let Ok(value) = value.to_str() else {
                continue;
            };
            for pair in value.split(';') {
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

    /// The first cookie named `name`, without building the full cookie list.
    ///
    /// The session store asks for one cookie on every request; parsing every
    /// cookie and allocating a pair for each was work with no reader.
    pub(crate) fn cookie(&self, name: &str) -> Option<&str> {
        for value in self.entries.get_all(axum::http::header::COOKIE) {
            let Ok(value) = value.to_str() else {
                continue;
            };
            for pair in value.split(';') {
                let pair = pair.trim();
                let Some((key, value)) = pair.split_once('=') else {
                    // A valueless cookie (`Cookie: session`) is present with
                    // an empty value, as the owned `cookies()` path reports.
                    if pair == name {
                        return Some("");
                    }
                    continue;
                };
                if key.trim() == name {
                    return Some(value.trim());
                }
            }
        }
        None
    }
}

/// An iterator over a [`HeaderMap`]'s name/value pairs.
///
/// The storage type is private, so a change to the owned/borrowed
/// representation does not change the public iterator type.
pub struct HeaderMapIter<'a> {
    inner: axum::http::header::Iter<'a, HeaderValue>,
}

impl<'a> Iterator for HeaderMapIter<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner
            .next()
            .map(|(name, value)| (name.as_str(), value.to_str().unwrap_or("")))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl ExactSizeIterator for HeaderMapIter<'_> {}

impl<'a> IntoIterator for &'a HeaderMap {
    type Item = (&'a str, &'a str);
    type IntoIter = HeaderMapIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

type ChunkStream =
    Pin<Box<dyn futures_util::Stream<Item = std::result::Result<Bytes, axum::Error>> + Send>>;

/// A request body read as chunks, for a route registered with
/// [`Router::stream_bodies`](crate::router::Router::stream_bodies).
///
/// [`RequestBodyStream::next_chunk`] yields the body as it arrives and enforces
/// the route's byte cap: the chunk that would cross the cap becomes a `413`
/// error instead of being kept, so a client cannot make the server hold the
/// whole body. A buffered route has no `RequestBodyStream`; its body is in
/// [`Request::body`].
pub struct RequestBodyStream {
    // The stream is only reachable through `&mut self`, but a controller may
    // hold `&self` across an await. The async mutex makes the type `Sync`
    // without sharing the stream itself.
    chunks: tokio::sync::Mutex<ChunkStream>,
    limit: usize,
    seen: usize,
    done: bool,
}

impl RequestBodyStream {
    pub(crate) fn new(body: axum::body::Body, limit: usize) -> Self {
        RequestBodyStream {
            chunks: tokio::sync::Mutex::new(Box::pin(body.into_data_stream())),
            limit,
            seen: 0,
            done: false,
        }
    }

    /// The next chunk, or `None` at the end.
    ///
    /// An over-cap body yields one `413` error and then ends. A transport
    /// error yields a `400` and then ends.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::prelude::*;
    /// # async fn drain(context: &mut Context) -> iron::Result<()> {
    /// let Some(mut body) = context.take_body_stream() else {
    ///     return Err(Error::bad_request("this route buffers its body"));
    /// };
    /// while let Some(chunk) = body.next_chunk().await {
    ///     let _chunk = chunk?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn next_chunk(&mut self) -> Option<Result<Bytes>> {
        if self.done {
            return None;
        }
        let mut chunks = self.chunks.lock().await;
        match chunks.next().await {
            None => {
                self.done = true;
                None
            }
            Some(Err(error)) => {
                self.done = true;
                Some(Err(Error::bad_request(format!(
                    "could not read the request body: {error}"
                ))))
            }
            Some(Ok(chunk)) => {
                if self.seen.saturating_add(chunk.len()) > self.limit {
                    self.done = true;
                    Some(Err(Error::payload_too_large("request body is too large")))
                } else {
                    self.seen += chunk.len();
                    Some(Ok(chunk))
                }
            }
        }
    }

    /// The number of accepted bytes so far.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::prelude::*;
    /// fn read(context: &mut Context) -> usize {
    ///     context.take_body_stream().map_or(0, |body| body.bytes_read())
    /// }
    /// ```
    pub fn bytes_read(&self) -> usize {
        self.seen
    }
}

impl fmt::Debug for RequestBodyStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestBodyStream")
            .field("limit", &self.limit)
            .field("seen", &self.seen)
            .field("done", &self.done)
            .finish()
    }
}

/// An inbound HTTP request.
///
/// # Examples
///
/// ```
/// use iron::http::{Method, Request};
///
/// let request = Request::new(Method::Get, "/posts?page=2");
/// assert_eq!(request.path, "/posts");
/// assert_eq!(request.query_string, "page=2");
/// ```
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
    ///
    /// A streaming route leaves this empty; its body is read through
    /// [`Context::take_body_stream`](crate::controller::Context::take_body_stream).
    pub body: Vec<u8>,
    /// Path parameters captured by the router, in pattern order.
    /// Path parameters captured by the router, in pattern order.
    pub path_params: Vec<(String, String)>,
    /// The socket peer address, when the server has one.
    pub remote_addr: Option<String>,
}

impl Request {
    /// A request for `path`, with the method and no body or headers.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// let request = Request::new(Method::Get, "posts//1/?page=2");
    /// assert_eq!(request.path, "/posts/1");
    /// assert_eq!(request.query_string, "page=2");
    /// ```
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
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// let request = Request::with(Method::Post, "/posts");
    /// assert_eq!(request.method, Method::Post);
    /// ```
    pub fn with(method: Method, path: impl Into<String>) -> Self {
        Request::new(method, path)
    }

    /// A `GET` request, the fluent test-client form.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// assert_eq!(Request::get("/posts").method, Method::Get);
    /// ```
    pub fn get(path: impl Into<String>) -> Self {
        Request::new(Method::Get, path)
    }

    /// A `POST` request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// assert_eq!(Request::post("/posts").method, Method::Post);
    /// ```
    pub fn post(path: impl Into<String>) -> Self {
        Request::new(Method::Post, path)
    }

    /// A `PUT` request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// assert_eq!(Request::put("/posts/1").method, Method::Put);
    /// ```
    pub fn put(path: impl Into<String>) -> Self {
        Request::new(Method::Put, path)
    }

    /// A `PATCH` request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// assert_eq!(Request::patch("/posts/1").method, Method::Patch);
    /// ```
    pub fn patch(path: impl Into<String>) -> Self {
        Request::new(Method::Patch, path)
    }

    /// A `DELETE` request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// assert_eq!(Request::delete("/posts/1").method, Method::Delete);
    /// ```
    pub fn delete(path: impl Into<String>) -> Self {
        Request::new(Method::Delete, path)
    }

    /// A `HEAD` request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// assert_eq!(Request::head("/posts").method, Method::Head);
    /// ```
    pub fn head(path: impl Into<String>) -> Self {
        Request::new(Method::Head, path)
    }

    /// An `OPTIONS` request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Method, Request};
    ///
    /// assert_eq!(Request::options("/posts").method, Method::Options);
    /// ```
    pub fn options(path: impl Into<String>) -> Self {
        Request::new(Method::Options, path)
    }

    /// Add a request header.
    ///
    /// Values are appended, not replaced, so repeated headers (notably
    /// `Cookie`) survive. `HeaderMap::get` still returns the first value.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let request = Request::get("/")
    ///     .header("cookie", "a=1")
    ///     .header("cookie", "b=2");
    /// assert_eq!(request.headers.get_all("cookie"), vec!["a=1", "b=2"]);
    /// ```
    pub fn header(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        self.headers.append(name, value);
        self
    }

    /// Set the raw request body.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let request = Request::post("/posts").body(b"raw bytes".to_vec());
    /// assert_eq!(request.body_string(), "raw bytes");
    /// ```
    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    /// Set a URL-encoded form body and its content type.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let request = Request::post("/posts").form("title=Hi&body=There");
    /// assert_eq!(request.content_type(), Some("application/x-www-form-urlencoded"));
    /// assert!(request.is_form());
    /// ```
    pub fn form(mut self, body: impl Into<String>) -> Self {
        self.headers
            .insert_static("content-type", "application/x-www-form-urlencoded");
        self.body = body.into().into_bytes();
        self
    }

    /// Set a JSON body and its content type.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let request = Request::post("/posts").json(r#"{"title":"Hi"}"#);
    /// assert_eq!(request.content_type(), Some("application/json"));
    /// assert!(request.is_json());
    /// ```
    pub fn json(mut self, body: impl Into<String>) -> Self {
        self.headers
            .insert_static("content-type", "application/json");
        self.body = body.into().into_bytes();
        self
    }

    /// The captured path parameter `name`, if the route has one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let mut request = Request::get("/posts/7");
    /// request.path_params.push(("id".to_string(), "7".to_string()));
    /// assert_eq!(request.path_param("id"), Some("7"));
    /// assert_eq!(request.path_param("missing"), None);
    /// ```
    pub fn path_param(&self, name: &str) -> Option<&str> {
        self.path_params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The media type without its parameters, if the request names one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let request = Request::get("/")
    ///     .header("content-type", "application/json; charset=utf-8");
    /// assert_eq!(request.content_type(), Some("application/json"));
    /// ```
    pub fn content_type(&self) -> Option<&str> {
        self.headers
            .get("content-type")
            .map(|value| value.split(';').next().unwrap_or(value).trim())
    }

    /// Whether the body is a form, including a request with no content type.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// assert!(Request::post("/posts").form("title=Hi").is_form());
    /// // A request with no content type is read as a form too.
    /// assert!(Request::get("/").is_form());
    /// assert!(!Request::get("/").json("{}").is_form());
    /// ```
    pub fn is_form(&self) -> bool {
        matches!(
            self.content_type(),
            Some("application/x-www-form-urlencoded") | Some("multipart/form-data")
        ) || self.content_type().is_none()
    }

    /// Whether the content type is exactly `application/json`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// assert!(Request::post("/posts").json("{}").is_json());
    /// assert!(!Request::post("/posts").form("title=Hi").is_json());
    /// ```
    pub fn is_json(&self) -> bool {
        self.content_type() == Some("application/json")
    }

    /// Whether the body is a `multipart/form-data` submission.
    ///
    /// This is the content type a form with a file input sends. Its parts are
    /// read with [`MultipartForm`](crate::multipart::MultipartForm); params see
    /// only the text parts.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let request = Request::post("/posts")
    ///     .header("content-type", "multipart/form-data; boundary=X");
    /// assert!(request.is_multipart());
    /// assert!(!Request::post("/posts").form("title=Hi").is_multipart());
    /// ```
    pub fn is_multipart(&self) -> bool {
        self.content_type() == Some("multipart/form-data")
    }

    /// The body as UTF-8, replacing invalid sequences rather than failing.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let request = Request::post("/").body(vec![b'h', b'i', 0xff]);
    /// assert_eq!(request.body_string(), "hi\u{fffd}");
    /// ```
    pub fn body_string(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Does the client accept `text/html`? Browsers do; `curl` with a JSON
    /// Accept header does not. Used for `respond_to`-style content negotiation.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// assert!(Request::get("/").wants_html());
    /// let json = Request::get("/").header("accept", "application/json");
    /// assert!(!json.wants_html());
    /// ```
    pub fn wants_html(&self) -> bool {
        match self.headers.get("accept") {
            Some(accept) => {
                accept.contains("text/html") || accept.contains("*/*") || accept.trim().is_empty()
            }
            None => true,
        }
    }

    /// Whether the client prefers JSON by `Accept` or sent a JSON body.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let accepts_json = Request::get("/").header("accept", "application/json");
    /// assert!(accepts_json.wants_json());
    /// assert!(Request::post("/posts").json("{}").wants_json());
    /// assert!(!Request::get("/").wants_json());
    /// ```
    pub fn wants_json(&self) -> bool {
        matches!(self.headers.get("accept"), Some(accept) if accept.contains("application/json"))
            || self.is_json()
    }

    /// The first cookie named `name`, if the request carries one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let request = Request::get("/").header("cookie", "session=abc; theme=dark");
    /// assert_eq!(request.cookie("session"), Some("abc".to_string()));
    /// assert_eq!(request.cookie("missing"), None);
    /// ```
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.headers.cookie(name).map(str::to_string)
    }

    /// The `X-Forwarded-For` aware client address.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Request;
    ///
    /// let proxied = Request::get("/").header("x-forwarded-for", "203.0.113.7, 10.0.0.1");
    /// assert_eq!(proxied.client_ip(), Some("203.0.113.7".to_string()));
    /// assert_eq!(Request::get("/").client_ip(), None);
    /// ```
    pub fn client_ip(&self) -> Option<String> {
        self.headers
            .get("x-forwarded-for")
            .and_then(|value| value.split(',').next())
            .map(|value| value.trim().to_string())
            .or_else(|| self.remote_addr.clone())
    }
}

/// Collapse `//`, keep a leading slash, strip a trailing slash (except root).
///
/// # Examples
///
/// ```
/// use iron::http::normalize_path;
///
/// assert_eq!(normalize_path("posts"), "/posts");
/// assert_eq!(normalize_path("//posts///1/"), "/posts/1");
/// assert_eq!(normalize_path("/"), "/");
/// ```
pub fn normalize_path(path: &str) -> String {
    let trimmed = path.trim();
    // One allocation for the result. The old path copied the input into
    // `with_root` and then built a second String, on every request.
    let mut out = String::with_capacity(trimmed.len() + 1);
    let mut last_was_slash = false;
    if !trimmed.starts_with('/') {
        out.push('/');
        last_was_slash = true;
    }
    for ch in trimmed.chars() {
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
///
/// # Examples
///
/// ```
/// use iron::http::BodyStream;
///
/// let chunks: BodyStream = Box::pin(futures_util::stream::iter(vec![
///     Ok(b"first".to_vec()),
///     Ok(b"second".to_vec()),
/// ]));
/// let _ = chunks;
/// ```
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
///
/// # Examples
///
/// ```
/// use iron::http::{Response, Status};
///
/// let response = Response::ok();
/// assert_eq!(response.status, Status::OK);
/// assert!(response.body.is_empty());
/// ```
#[derive(Debug, Clone)]
pub struct Response {
    /// The response status.
    pub status: Status,
    /// The response headers.
    pub headers: HeaderMap,
    /// The buffered response body; empty for a streamed response.
    ///
    /// `Bytes` lets a static file share the cache's allocation instead of
    /// copying it, and the server hands the same allocation to axum.
    pub body: Bytes,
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
            body: Bytes::new(),
            stream: None,
        }
    }
}

impl Response {
    /// An empty response with `status`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Response, Status};
    ///
    /// let response = Response::new(Status::CREATED);
    /// assert_eq!(response.status, Status::CREATED);
    /// assert!(response.body.is_empty());
    /// ```
    pub fn new(status: Status) -> Self {
        Response {
            status,
            headers: HeaderMap::new(),
            body: Bytes::new(),
            stream: None,
        }
    }

    /// A response with one content type and room for the length header that
    /// the server adds later.
    fn with_content_type(status: Status, content_type: &'static str) -> Self {
        let mut headers = HeaderMap::with_capacity(2);
        headers.insert_static("content-type", content_type);
        Response {
            status,
            headers,
            body: Bytes::new(),
            stream: None,
        }
    }

    /// A `200 OK` with no body.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Response, Status};
    ///
    /// assert_eq!(Response::ok().status, Status::OK);
    /// ```
    pub fn ok() -> Self {
        Response::new(Status::OK)
    }

    /// A `201 Created` with no body.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Response, Status};
    ///
    /// assert_eq!(Response::created().status, Status::CREATED);
    /// ```
    pub fn created() -> Self {
        Response::new(Status::CREATED)
    }

    /// A `204 No Content`, which must not carry a body.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Response, Status};
    ///
    /// let response = Response::no_content();
    /// assert_eq!(response.status, Status::NO_CONTENT);
    /// assert!(response.body.is_empty());
    /// ```
    pub fn no_content() -> Self {
        Response::new(Status::NO_CONTENT)
    }

    /// A `404 Not Found` with no body.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Response, Status};
    ///
    /// assert_eq!(Response::not_found().status, Status::NOT_FOUND);
    /// ```
    pub fn not_found() -> Self {
        Response::new(Status::NOT_FOUND)
    }

    /// 302 redirect, mirroring Rails' `redirect_to`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Response, Status};
    ///
    /// let response = Response::redirect("/posts/1");
    /// assert_eq!(response.status, Status::FOUND);
    /// assert_eq!(response.location(), Some("/posts/1"));
    /// ```
    pub fn redirect(location: impl Into<String>) -> Self {
        let mut response = Response::with_content_type(Status::FOUND, "text/html; charset=utf-8");
        response.headers.insert("location", location.into());
        response.body = Bytes::from_static(b"<html><body>You are being redirected.</body></html>");
        response
    }

    /// A `200 OK` with an HTML body and content type.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::html("<h1>Hello</h1>");
    /// assert_eq!(response.content_type(), Some("text/html; charset=utf-8"));
    /// assert_eq!(response.body_string(), "<h1>Hello</h1>");
    /// ```
    pub fn html(body: impl Into<String>) -> Self {
        let mut response = Response::with_content_type(Status::OK, "text/html; charset=utf-8");
        response.body = Bytes::from(body.into());
        response
    }

    /// A `200 OK` with a plain-text body and content type.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::text("hello");
    /// assert_eq!(response.content_type(), Some("text/plain; charset=utf-8"));
    /// assert_eq!(response.body_string(), "hello");
    /// ```
    pub fn text(body: impl Into<String>) -> Self {
        let mut response = Response::with_content_type(Status::OK, "text/plain; charset=utf-8");
        response.body = Bytes::from(body.into());
        response
    }

    /// A `200 OK` with `value` serialised as JSON.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::json(&serde_json::json!({"ok": true})).unwrap();
    /// assert_eq!(response.content_type(), Some("application/json; charset=utf-8"));
    /// assert_eq!(response.body_string(), r#"{"ok":true}"#);
    /// ```
    pub fn json(value: &serde_json::Value) -> Result<Self> {
        let body = serde_json::to_vec(value)
            .map_err(|err| Error::Internal(format!("could not encode json: {err}")))?;
        let mut response =
            Response::with_content_type(Status::OK, "application/json; charset=utf-8");
        response.body = Bytes::from(body);
        Ok(response)
    }

    /// A `200 OK` with raw bytes and `application/octet-stream`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::bytes(vec![0x89, b'P', b'N', b'G']);
    /// assert_eq!(response.content_type(), Some("application/octet-stream"));
    /// assert_eq!(response.body.to_vec(), vec![0x89, b'P', b'N', b'G']);
    /// ```
    pub fn bytes(body: impl Into<Bytes>) -> Self {
        let mut response = Response::with_content_type(Status::OK, "application/octet-stream");
        response.body = body.into();
        response
    }

    /// An XML response, `application/xml; charset=utf-8`.
    ///
    /// iron does not ship an XML serialiser, so the caller supplies the
    /// document text. That is the same seam as Rails' `render xml:`, whose
    /// serialisation comes from the application's model.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::xml("<post><title>Hi</title></post>");
    /// assert_eq!(response.content_type(), Some("application/xml; charset=utf-8"));
    /// assert!(response.body_string().contains("<title>Hi</title>"));
    /// ```
    pub fn xml(body: impl Into<String>) -> Self {
        let mut response =
            Response::with_content_type(Status::OK, "application/xml; charset=utf-8");
        response.body = Bytes::from(body.into());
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
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::stream(futures_util::stream::iter(vec![
    ///     Ok(b"one".to_vec()),
    ///     Ok(b"two".to_vec()),
    /// ]));
    /// assert!(response.is_streaming());
    /// assert!(response.body.is_empty());
    /// ```
    pub fn stream<S>(chunks: S) -> Self
    where
        S: futures_util::Stream<Item = Result<Vec<u8>>> + Send + 'static,
    {
        let mut response = Response::bytes(Vec::new());
        response.stream = Some(SharedStream::new(Box::pin(chunks)));
        response
    }

    /// Whether this response carries a stream rather than buffered bytes.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// assert!(!Response::text("buffered").is_streaming());
    /// let streamed = Response::stream(futures_util::stream::empty());
    /// assert!(streamed.is_streaming());
    /// ```
    pub fn is_streaming(&self) -> bool {
        self.stream.is_some()
    }

    /// Replace the status.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Response, Status};
    ///
    /// let response = Response::text("missing").with_status(Status::NOT_FOUND);
    /// assert_eq!(response.status, Status::NOT_FOUND);
    /// ```
    pub fn with_status(mut self, status: Status) -> Self {
        self.status = status;
        self
    }

    /// Insert a header, replacing an existing value with the same name.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::ok().with_header("x-request-id", "abc");
    /// assert_eq!(response.headers.get("X-Request-Id"), Some("abc"));
    /// ```
    pub fn with_header(mut self, name: impl AsRef<str>, value: impl Into<String>) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// Replace the body; a previously streamed response becomes buffered.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::text("old").with_body("new");
    /// assert_eq!(response.body_string(), "new");
    /// assert!(!response.is_streaming());
    /// ```
    pub fn with_body(mut self, body: impl Into<Bytes>) -> Self {
        self.body = body.into();
        self.stream = None;
        self
    }

    /// Set a `Set-Cookie` header. `max_age` is in seconds.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::ok().with_cookie("session", "abc", "/", Some(3600), true);
    /// let cookie = response.headers.get("set-cookie").unwrap();
    /// assert!(cookie.contains("session=abc"));
    /// assert!(cookie.contains("Max-Age=3600"));
    /// assert!(cookie.contains("HttpOnly"));
    /// ```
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
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::ok().without_cookie("session", "/");
    /// let cookie = response.headers.get("set-cookie").unwrap();
    /// assert!(cookie.contains("session=;"));
    /// assert!(cookie.contains("Max-Age=0"));
    /// ```
    pub fn without_cookie(mut self, name: &str, path: &str) -> Self {
        self.headers.append(
            "set-cookie",
            format!("{name}=; Path={path}; Max-Age=0; SameSite=Lax"),
        );
        self
    }

    /// The response's content type, if it names one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// assert_eq!(Response::html("<p>Hi</p>").content_type(), Some("text/html; charset=utf-8"));
    /// assert_eq!(Response::ok().content_type(), None);
    /// ```
    pub fn content_type(&self) -> Option<&str> {
        self.headers.get("content-type")
    }

    /// The `Location` header of a redirect, if there is one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// assert_eq!(Response::redirect("/login").location(), Some("/login"));
    /// assert_eq!(Response::ok().location(), None);
    /// ```
    pub fn location(&self) -> Option<&str> {
        self.headers.get("location")
    }

    /// The body as UTF-8, replacing invalid sequences rather than failing.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// assert_eq!(Response::text("hello").body_string(), "hello");
    /// assert_eq!(Response::bytes(vec![b'h', 0xff]).body_string(), "h\u{fffd}");
    /// ```
    pub fn body_string(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Whether the status is `2xx`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::{Response, Status};
    ///
    /// assert!(Response::ok().is_success());
    /// assert!(!Response::not_found().is_success());
    /// assert!(!Response::new(Status::CREATED).is_redirect());
    /// ```
    pub fn is_success(&self) -> bool {
        self.status.is_success()
    }

    /// Whether the status is `3xx`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// assert!(Response::redirect("/posts").is_redirect());
    /// assert!(!Response::ok().is_redirect());
    /// ```
    pub fn is_redirect(&self) -> bool {
        self.status.is_redirection()
    }

    /// Read a `Set-Cookie` header by cookie name.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::http::Response;
    ///
    /// let response = Response::ok().with_cookie("session", "abc", "/", None, true);
    /// assert_eq!(response.cookie("session"), Some("abc".to_string()));
    /// assert_eq!(response.cookie("missing"), None);
    /// ```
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
///
/// # Examples
///
/// ```
/// use iron::http::escape_html;
///
/// assert_eq!(escape_html("<b>Tom & Jerry's</b>"), "&lt;b&gt;Tom &amp; Jerry&#39;s&lt;/b&gt;");
/// ```
pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    escape_html_into(&mut out, input);
    out
}

/// Append the escaped form of `input` to an existing buffer.
///
/// The template engine uses this to write an expression straight into the
/// page, without allocating a temporary string for every value.
pub fn escape_html_into(out: &mut String, input: &str) {
    // Most values have nothing to escape. One scan decides that case and
    // copies the whole value at once. The plain-text case measured faster than
    // pushing every character; a value with escapes still takes the old loop,
    // whose cost was within noise of the slice version.
    if !input
        .as_bytes()
        .iter()
        .any(|byte| matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        out.push_str(input);
        return;
    }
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_streamed_body_cap_counts_across_chunks() {
        let body = axum::body::Body::from_stream(futures_util::stream::iter(vec![
            Ok::<_, std::io::Error>(Bytes::from_static(b"abc")),
            Ok(Bytes::from_static(b"def")),
        ]));
        let mut stream = RequestBodyStream::new(body, 5);

        assert_eq!(
            stream.next_chunk().await.unwrap().unwrap(),
            Bytes::from_static(b"abc")
        );
        assert_eq!(
            stream
                .next_chunk()
                .await
                .unwrap()
                .unwrap_err()
                .status()
                .code(),
            413
        );
        assert!(stream.next_chunk().await.is_none());
    }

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
    fn a_valueless_cookie_is_present_with_an_empty_value() {
        let request = Request::get("/").header("cookie", "session");
        assert_eq!(request.cookie("session"), Some(String::new()));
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
    fn html_escaping_copies_plain_and_multibyte_text_whole() {
        assert_eq!(escape_html("plain text"), "plain text");
        assert_eq!(escape_html("Grüße — 日本語"), "Grüße — 日本語");
        assert_eq!(escape_html("Grüße & <tag>"), "Grüße &amp; &lt;tag&gt;");
        let mut out = String::from("prefix: ");
        escape_html_into(&mut out, "Tom & Jerry");
        assert_eq!(out, "prefix: Tom &amp; Jerry");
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
