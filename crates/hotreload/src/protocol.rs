//! The wire format shared by a reloading host and its worker generations.
//!
//! It is ordinary JSON with base64-encoded bodies. That is deliberately less
//! efficient than passing a Rust value: a `repr(C)` byte envelope is the only
//! part that relies on platform ABI, and any language or framework can
//! implement the four exported functions without agreeing with Rust about
//! struct layout, `String`, `Vec`, or trait objects.
//!
//! A request and a response have the same shape:
//!
//! ```json
//! {
//!   "method": "GET",
//!   "uri": "/posts",
//!   "headers": [["accept", "text/html"]],
//!   "body": ""
//! }
//! ```
//!
//! `body` is standard base64 (empty for an empty body). Hosts should cap it at
//! [`MAX_BODY_BYTES`]; the codec refuses a decoded body larger than that.

use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};

/// The wire version. Bump this whenever a field is added, removed or changes
/// meaning; a host refuses a generation with a different value.
pub const PROTOCOL_VERSION: u32 = 1;

/// The largest request or response body a generation may exchange.
///
/// Hot reload is a development tool, not a production data plane. The limit
/// keeps an accidental unbounded upload from crossing the dynamic boundary.
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

/// An HTTP request in the generation protocol.
///
/// Header names and values are strings, matching HTTP's text fields. A host
/// should skip non-UTF-8 values rather than lossily rewriting them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The request method, such as `GET`.
    pub method: String,
    /// The request target, such as `/posts?page=2`.
    pub uri: String,
    /// Header name/value pairs in wire order.
    pub headers: Vec<(String, String)>,
    /// The body, transported as base64 in JSON.
    #[serde(with = "base64_body")]
    pub body: Vec<u8>,
}

impl Request {
    /// An empty-bodied request.
    pub fn new(method: impl Into<String>, uri: impl Into<String>) -> Request {
        Request {
            method: method.into(),
            uri: uri.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// The first value for `name`, compared case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// An HTTP response in the generation protocol.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    /// The HTTP status code.
    pub status: u16,
    /// Header name/value pairs in wire order.
    pub headers: Vec<(String, String)>,
    /// The body, transported as base64 in JSON.
    #[serde(with = "base64_body")]
    pub body: Vec<u8>,
}

impl Response {
    /// A response with no headers.
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    /// A `text/plain` response.
    pub fn text(status: u16, body: impl Into<String>) -> Response {
        Response {
            status,
            headers: vec![("content-type".to_string(), "text/plain".to_string())],
            body: body.into().into_bytes(),
        }
    }

    /// The first value for `name`, compared case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A protocol encoding or decoding failure.
#[derive(Debug)]
pub enum CodecError {
    /// The JSON or base64 payload was invalid.
    Json(serde_json::Error),
    /// A decoded body exceeded [`MAX_BODY_BYTES`].
    BodyTooLarge {
        /// The decoded length.
        len: usize,
        /// The configured cap.
        max: usize,
    },
    /// A response status was outside HTTP's three-digit range.
    InvalidStatus(u16),
}

impl fmt::Display for CodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CodecError::Json(error) => write!(formatter, "invalid hotreload payload: {error}"),
            CodecError::BodyTooLarge { len, max } => {
                write!(formatter, "body is {len} bytes; the cap is {max}")
            }
            CodecError::InvalidStatus(status) => {
                write!(formatter, "invalid HTTP status {status}")
            }
        }
    }
}

impl std::error::Error for CodecError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CodecError::Json(error) => Some(error),
            CodecError::BodyTooLarge { .. } | CodecError::InvalidStatus(_) => None,
        }
    }
}

impl From<serde_json::Error> for CodecError {
    fn from(error: serde_json::Error) -> Self {
        CodecError::Json(error)
    }
}

/// Encode a request for a generation.
pub fn encode_request(request: &Request) -> Result<Vec<u8>, CodecError> {
    check_body(request.body.len())?;
    Ok(serde_json::to_vec(request)?)
}

/// Decode a request received by a generation.
pub fn decode_request(bytes: &[u8]) -> Result<Request, CodecError> {
    let request: Request = serde_json::from_slice(bytes)?;
    check_body(request.body.len())?;
    Ok(request)
}

/// Encode a response from a generation.
pub fn encode_response(response: &Response) -> Result<Vec<u8>, CodecError> {
    if !(100..=599).contains(&response.status) {
        return Err(CodecError::InvalidStatus(response.status));
    }
    check_body(response.body.len())?;
    Ok(serde_json::to_vec(response)?)
}

/// Decode a response received by a host.
pub fn decode_response(bytes: &[u8]) -> Result<Response, CodecError> {
    let response: Response = serde_json::from_slice(bytes)?;
    if !(100..=599).contains(&response.status) {
        return Err(CodecError::InvalidStatus(response.status));
    }
    check_body(response.body.len())?;
    Ok(response)
}

fn check_body(len: usize) -> Result<(), CodecError> {
    if len > MAX_BODY_BYTES {
        Err(CodecError::BodyTooLarge {
            len,
            max: MAX_BODY_BYTES,
        })
    } else {
        Ok(())
    }
}

mod base64_body {
    use super::*;

    pub fn serialize<S>(body: &[u8], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&STANDARD.encode(body))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;

        impl serde::de::Visitor<'_> for Visitor {
            type Value = Vec<u8>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a base64-encoded body")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                STANDARD
                    .decode(value)
                    .map_err(|error| E::custom(format!("invalid base64 body: {error}")))
            }
        }

        deserializer.deserialize_str(Visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_with_a_base64_body() {
        let request = Request {
            method: "POST".into(),
            uri: "/posts?draft=1".into(),
            headers: vec![("content-type".into(), "text/plain".into())],
            body: b"hello, world".to_vec(),
        };
        let encoded = encode_request(&request).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(json["body"], "aGVsbG8sIHdvcmxk");
        assert_eq!(decode_request(&encoded).unwrap(), request);
    }

    #[test]
    fn responses_round_trip_and_reject_impossible_statuses() {
        let response = Response {
            status: 201,
            headers: vec![("location".into(), "/posts/1".into())],
            body: vec![0, 159, 146, 150],
        };
        let encoded = encode_response(&response).unwrap();
        assert_eq!(decode_response(&encoded).unwrap(), response);

        let invalid = Response::new(700, Vec::new());
        assert!(matches!(
            encode_response(&invalid),
            Err(CodecError::InvalidStatus(700))
        ));
    }

    #[test]
    fn malformed_json_and_base64_are_errors() {
        assert!(decode_request(b"not json").is_err());
        assert!(
            decode_request(br#"{"method":"GET","uri":"/","headers":[],"body":"***"}"#).is_err()
        );
    }

    #[test]
    fn bodies_over_the_cap_are_refused() {
        let mut request = Request::new("POST", "/");
        request.body = vec![0; MAX_BODY_BYTES + 1];
        assert!(matches!(
            encode_request(&request),
            Err(CodecError::BodyTooLarge { .. })
        ));
    }

    #[test]
    fn header_lookup_is_case_insensitive() {
        let request = Request {
            headers: vec![("Content-Type".into(), "text/html".into())],
            ..Request::new("GET", "/")
        };
        assert_eq!(request.header("content-type"), Some("text/html"));
        assert_eq!(request.header("missing"), None);
    }
}
