//! Framework-neutral HTTP seam for `iron-auth`.
//!
//! The auth core returns a [`Reply`] that contains no framework types. This
//! crate turns that reply into a neutral status, header map and byte body. An
//! adapter only has to wrap those bytes in its own body type.
//!
//! The seam owns the auth HTTP rules that are the same in every framework:
//!
//! * the content type for an HTML or JSON body;
//! * `Set-Cookie` rendering;
//! * `cache-control`, `x-content-type-options`, `x-frame-options` and
//!   `referrer-policy` security headers;
//! * `HEAD` body suppression after the headers are complete.
//!
//! The adapter still owns the request extractor, the session bridge and its
//! native rejection/body types.
//!
//! # Example
//!
//! ```
//! use iron_auth_core::{Cookie, Reply};
//! use http::StatusCode;
//! use iron_auth_http::ResponseParts;
//!
//! let reply = Reply::html(StatusCode::OK, "<h1>Sign in</h1>")
//!     .cookie(Cookie::new("session", "abc"));
//! let parts = ResponseParts::from_reply(reply, false).unwrap();
//! assert_eq!(parts.status, StatusCode::OK);
//! assert_eq!(parts.headers["content-type"], "text/html; charset=utf-8");
//! assert_eq!(parts.headers["cache-control"], "no-store");
//! assert_eq!(parts.body, b"<h1>Sign in</h1>");
//! ```

use http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use iron_auth_core::{Body, Challenge, ChallengeKind, Cookie, Reply};

/// The security headers every auth response carries.
///
/// An existing header with the same name wins. Auth pages must not be cached
/// by a shared proxy, and they must not be framed or sniffed as another type.
pub const SECURITY_HEADERS: [(&str, &str); 4] = [
    ("cache-control", "no-store"),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "same-origin"),
];

/// Add the security headers that the response does not already set.
pub fn apply_security_headers(headers: &mut HeaderMap) {
    for (name, value) in SECURITY_HEADERS {
        if !headers.contains_key(name) {
            headers.insert(
                HeaderName::from_static(name),
                HeaderValue::from_static(value),
            );
        }
    }
}

/// Add the `WWW-Authenticate` challenge for a bearer credential.
///
/// `Missing` has no error code; every other kind uses the RFC 6750 code that
/// matches its taxonomy. An adapter that uses cookies can ignore this header.
pub fn apply_challenge_headers(headers: &mut HeaderMap, challenge: &Challenge) {
    let error = match challenge.kind {
        ChallengeKind::Missing | ChallengeKind::BackendUnavailable => None,
        ChallengeKind::Malformed => Some("invalid_request"),
        ChallengeKind::Expired | ChallengeKind::Invalid | ChallengeKind::AccountLocked => {
            Some("invalid_token")
        }
        ChallengeKind::InsufficientScope => Some("insufficient_scope"),
        ChallengeKind::StepUpRequired => Some("insufficient_user_authentication"),
        ChallengeKind::Forbidden => Some("insufficient_scope"),
        ChallengeKind::Unconfirmed => Some("invalid_token"),
        ChallengeKind::RateLimited => Some("temporarily_unavailable"),
    };
    let mut value = format!("Bearer realm=\"{}\"", escape_quoted(&challenge.realm));
    if let Some(error) = error {
        value.push_str(", error=\"");
        value.push_str(error);
        value.push('"');
    }
    if let Some(scope) = challenge.required_scope.as_deref() {
        value.push_str(", scope=\"");
        value.push_str(&escape_quoted(scope));
        value.push('"');
    }
    if let Ok(value) = HeaderValue::from_str(&value) {
        headers.insert(header::WWW_AUTHENTICATE, value);
    }
}

fn escape_quoted(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn set_content_length_if_absent(headers: &mut HeaderMap, length: usize) {
    if !headers.contains_key(header::CONTENT_LENGTH) {
        if let Ok(value) = HeaderValue::from_str(&length.to_string()) {
            headers.insert(header::CONTENT_LENGTH, value);
        }
    }
}

/// Append one cookie as a `Set-Cookie` header.
///
/// A value that cannot be an HTTP header is ignored rather than crashing the
/// response path. The core produces cookie-safe values; this is a final guard
/// for a custom `Cookie`.
pub fn append_cookie(headers: &mut HeaderMap, cookie: &Cookie) {
    if let Ok(value) = HeaderValue::from_bytes(cookie.to_set_cookie().as_bytes()) {
        headers.append(header::SET_COOKIE, value);
    }
}

/// A neutral HTTP response: status, headers and bytes.
///
/// Each adapter converts this into its own response type. Keeping the body as
/// `Vec<u8>` means the seam never allocates an axum, Actix, Rocket or Poem body.
#[derive(Debug, Clone, PartialEq)]
pub struct ResponseParts {
    /// The HTTP status.
    pub status: StatusCode,
    /// The complete response headers. `Set-Cookie` may appear more than once.
    pub headers: HeaderMap,
    /// The response body. It is empty for `HEAD` and for an empty reply.
    pub body: Vec<u8>,
}

impl ResponseParts {
    /// An empty response with the security headers.
    pub fn new(status: StatusCode) -> Self {
        let mut headers = HeaderMap::new();
        apply_security_headers(&mut headers);
        ResponseParts {
            status,
            headers,
            body: Vec::new(),
        }
    }

    /// A `text/plain; charset=utf-8` response.
    ///
    /// This is the shape an adapter uses for a malformed request, an unreadable
    /// body or a session failure.
    pub fn text(status: StatusCode, body: impl AsRef<str>) -> Self {
        let mut response = ResponseParts::new(status);
        response.headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        response.body = body.as_ref().as_bytes().to_vec();
        response
    }

    /// An HTML response.
    pub fn html(status: StatusCode, body: impl Into<String>) -> Self {
        let mut response = ResponseParts::new(status);
        response.headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        response.body = body.into().into_bytes();
        response
    }

    /// The HTTP status for a semantic challenge.
    ///
    /// The core does not pick a status. This is the HTTP adapter's mapping: a
    /// missing or invalid credential is `401`, a missing scope or a required
    /// step-up is `403`, a malformed request is `400`, and an unavailable
    /// backend is `503`.
    pub fn challenge_status(kind: ChallengeKind) -> StatusCode {
        match kind {
            ChallengeKind::Malformed => StatusCode::BAD_REQUEST,
            ChallengeKind::Missing
            | ChallengeKind::Expired
            | ChallengeKind::Invalid
            | ChallengeKind::AccountLocked => StatusCode::UNAUTHORIZED,
            ChallengeKind::InsufficientScope
            | ChallengeKind::StepUpRequired
            | ChallengeKind::Unconfirmed
            | ChallengeKind::Forbidden => StatusCode::FORBIDDEN,
            ChallengeKind::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            ChallengeKind::BackendUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    /// Render a challenge as a neutral HTTP response.
    ///
    /// The body is the challenge message. A bearer challenge also carries a
    /// `WWW-Authenticate` header with the matching RFC 6750 error code. The
    /// caller can replace the body or add a redirect in its native adapter.
    pub fn from_challenge(challenge: &Challenge, head: bool) -> Self {
        let mut response = ResponseParts::text(
            ResponseParts::challenge_status(challenge.kind),
            &challenge.message,
        );
        if challenge.kind == ChallengeKind::RateLimited {
            response
                .headers
                .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        }
        apply_challenge_headers(&mut response.headers, challenge);
        if head {
            set_content_length_if_absent(&mut response.headers, response.body.len());
            response.body.clear();
        }
        response
    }

    /// A JSON response.
    ///
    /// Serialisation of a `serde_json::Value` only fails for values that cannot
    /// be represented as JSON, which this API does not expose. The result is
    /// still returned so an adapter can answer `500` without panicking.
    pub fn json(status: StatusCode, body: &serde_json::Value) -> Result<Self, serde_json::Error> {
        let bytes = serde_json::to_vec(body)?;
        let mut response = ResponseParts::new(status);
        response.headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        response.body = bytes;
        Ok(response)
    }

    /// Convert a core reply into neutral response parts.
    ///
    /// `head` suppresses the body after the content type and every other header
    /// are decided, so a `HEAD` response describes exactly what a `GET` would.
    /// A JSON serialisation failure is returned to the adapter; the adapter
    /// decides how to render that failure.
    pub fn from_reply(reply: Reply, head: bool) -> Result<Self, serde_json::Error> {
        let (body, content_type) = match reply.body {
            Body::Empty => (Vec::new(), None),
            Body::Html(html) => (html.into_bytes(), Some("text/html; charset=utf-8")),
            Body::Json(value) => (
                serde_json::to_vec(&value)?,
                Some("application/json; charset=utf-8"),
            ),
        };
        // The reply's own headers win over a default. Build them first, then
        // add only the security headers that are still absent.
        let mut response = ResponseParts {
            status: reply.status,
            headers: HeaderMap::new(),
            body: Vec::new(),
        };
        for (name, value) in reply.headers {
            response.headers.append(name, value);
        }
        if let Some(content_type) = content_type {
            if !response.headers.contains_key(header::CONTENT_TYPE) {
                response
                    .headers
                    .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            }
        }
        for cookie in &reply.cookies {
            append_cookie(&mut response.headers, cookie);
        }
        apply_security_headers(&mut response.headers);
        let length = body.len();
        response.body = body;
        if head {
            // A HEAD response describes the GET it stands in for, including
            // its content length, but carries no body bytes.
            set_content_length_if_absent(&mut response.headers, length);
            response.body.clear();
        }
        Ok(response)
    }

    /// Add one header, replacing an existing value with the same name.
    ///
    /// A caller that needs repeated values, such as `Set-Cookie`, uses
    /// [`ResponseParts::append_header`] or [`append_cookie`].
    pub fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// Append one header value.
    pub fn with_header_appended(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.append(name, value);
        self
    }

    /// Add one cookie.
    pub fn with_cookie(mut self, cookie: &Cookie) -> Self {
        append_cookie(&mut self.headers, cookie);
        self
    }

    /// Drop the body while keeping every header.
    ///
    /// This is the explicit `HEAD` operation for a caller that built the
    /// response in several steps.
    pub fn suppress_body_for_head(&mut self) {
        let length = self.body.len();
        set_content_length_if_absent(&mut self.headers, length);
        self.body.clear();
    }

    /// Split the response into the three values an adapter needs.
    pub fn into_parts(self) -> (StatusCode, HeaderMap, Vec<u8>) {
        (self.status, self.headers, self.body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::header;

    #[test]
    fn an_html_reply_gets_a_content_type_and_security_headers() {
        let reply = Reply::html(StatusCode::OK, "<h1>Sign in</h1>");
        let parts = ResponseParts::from_reply(reply, false).unwrap();
        assert_eq!(parts.status, StatusCode::OK);
        assert_eq!(
            parts.headers[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        for (name, value) in SECURITY_HEADERS {
            assert_eq!(parts.headers[name], value);
        }
        assert_eq!(parts.body, b"<h1>Sign in</h1>");
    }

    #[test]
    fn a_json_reply_is_serialised_with_the_json_content_type() {
        let reply = Reply::json(StatusCode::CREATED, serde_json::json!({ "ok": true }));
        let parts = ResponseParts::from_reply(reply, false).unwrap();
        assert_eq!(parts.status, StatusCode::CREATED);
        assert_eq!(
            parts.headers[header::CONTENT_TYPE],
            "application/json; charset=utf-8"
        );
        assert_eq!(parts.body, br#"{"ok":true}"#);
    }

    #[test]
    fn cookies_are_rendered_as_separate_set_cookie_headers() {
        let reply = Reply::new(StatusCode::NO_CONTENT)
            .cookie(Cookie::new("session", "abc"))
            .cookie(Cookie::new("remember", "def"));
        let parts = ResponseParts::from_reply(reply, false).unwrap();
        let cookies: Vec<&str> = parts
            .headers
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap())
            .collect();
        assert_eq!(cookies.len(), 2);
        assert!(cookies[0].starts_with("session=abc;"));
        assert!(cookies[1].starts_with("remember=def;"));
    }

    #[test]
    fn an_explicit_header_wins_over_a_default() {
        let mut reply = Reply::html(StatusCode::OK, "hello");
        reply.headers.push((
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/custom"),
        ));
        reply.headers.push((
            HeaderName::from_static("cache-control"),
            HeaderValue::from_static("private"),
        ));
        let parts = ResponseParts::from_reply(reply, false).unwrap();
        assert_eq!(parts.headers[header::CONTENT_TYPE], "text/custom");
        assert_eq!(parts.headers["cache-control"], "private");
    }

    #[test]
    fn head_keeps_the_headers_and_drops_only_the_body() {
        let reply = Reply::html(StatusCode::OK, "hello");
        let parts = ResponseParts::from_reply(reply, true).unwrap();
        assert_eq!(
            parts.headers[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(parts.headers[header::CONTENT_LENGTH], "5");
        assert!(parts.body.is_empty());
    }

    #[test]
    fn a_challenge_is_rendered_with_status_and_bearer_error() {
        let challenge = iron_auth_core::Challenge::insufficient_scope("posts:write");
        let parts = ResponseParts::from_challenge(&challenge, false);
        assert_eq!(parts.status, StatusCode::FORBIDDEN);
        assert_eq!(
            parts.headers[header::CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            parts.headers[header::WWW_AUTHENTICATE],
            "Bearer realm=\"iron\", error=\"insufficient_scope\", scope=\"posts:write\""
        );
        assert_eq!(
            parts.body,
            b"The credential does not grant the required scope."
        );
        assert_eq!(parts.headers["cache-control"], "no-store");
    }

    #[test]
    fn an_invalid_challenge_is_a_401_and_head_keeps_its_length() {
        let challenge = iron_auth_core::Challenge::invalid();
        let parts = ResponseParts::from_challenge(&challenge, true);
        assert_eq!(parts.status, StatusCode::UNAUTHORIZED);
        assert!(parts.body.is_empty());
        assert_eq!(
            parts.headers[header::CONTENT_LENGTH],
            challenge.message.len().to_string()
        );
    }

    #[test]
    fn text_and_empty_helpers_carry_the_security_headers() {
        let text = ResponseParts::text(StatusCode::BAD_REQUEST, "bad");
        assert_eq!(
            text.headers[header::CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
        assert_eq!(text.body, b"bad");
        let empty = ResponseParts::new(StatusCode::NO_CONTENT);
        assert!(empty.body.is_empty());
        assert_eq!(empty.headers["x-frame-options"], "DENY");
    }

    #[test]
    fn helper_headers_and_cookies_are_appendable() {
        let response = ResponseParts::new(StatusCode::OK)
            .with_header(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"))
            .with_header_appended(
                HeaderName::from_static("vary"),
                HeaderValue::from_static("cookie"),
            )
            .with_cookie(&Cookie::new("session", "abc"));
        assert_eq!(response.headers[header::CONTENT_TYPE], "text/plain");
        assert_eq!(response.headers["vary"], "cookie");
        assert!(response.headers.get(header::SET_COOKIE).is_some());
    }
}
