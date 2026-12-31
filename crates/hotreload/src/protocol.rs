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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};

/// The wire version. Bump this whenever a field is added, removed or changes
/// meaning; a host supports every version from [`MIN_PROTOCOL_VERSION`] to this
/// one.
///
/// * v1: buffered dispatch.
/// * v2: optional streaming response dispatch.
/// * v3: optional streaming cancellation callback; v1 and v2 workers keep
///   working through the best-effort emit fallback.
pub const PROTOCOL_VERSION: u32 = 3;

/// The oldest wire version this host still accepts. A v1 worker has no
/// `hot_reload_dispatch_stream`; the host falls back to the buffered call.
pub const MIN_PROTOCOL_VERSION: u32 = 1;

/// A cancellation token shared by a host request guard and a worker call.
///
/// The host cancels the token when the client drops or a drain deadline is
/// reached. A v3 worker polls [`is_cancelled`](CancellationToken::is_cancelled)
/// through the cancel callback and stops at its next safe point. Older workers
/// see the cancellation through the emit callback returning false.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl CancellationToken {
    /// Create a fresh, not-yet-cancelled token.
    pub fn new() -> Self {
        CancellationToken {
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Request cancellation. Safe to call from another thread.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Whether cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// The largest request or response body a generation may exchange.
///
/// Hot reload is a development tool, not a production data plane. The limit
/// keeps an accidental unbounded upload from crossing the dynamic boundary.
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

/// The tag before a streamed response head. The payload is a JSON
/// [`Response`] with an empty body.
pub const STREAM_FRAME_HEAD: u8 = 0;

/// The tag before one streamed body chunk.
pub const STREAM_FRAME_BODY: u8 = 1;

/// The largest body chunk a worker may emit in one callback. A larger body is
/// split; the cap keeps one host allocation and one channel slot bounded.
pub const MAX_STREAM_CHUNK: usize = 64 * 1024;

/// Largest request body chunk the host read callback returns per call.
pub const MAX_REQUEST_CHUNK: usize = MAX_STREAM_CHUNK;

/// WebSocket text frame opcode.
pub const WS_TEXT: u8 = 1;
/// WebSocket binary frame opcode.
pub const WS_BINARY: u8 = 2;
/// WebSocket close control frame opcode.
pub const WS_CLOSE: u8 = 8;
/// WebSocket ping control frame opcode.
pub const WS_PING: u8 = 9;
/// WebSocket pong control frame opcode.
pub const WS_PONG: u8 = 10;

/// One WebSocket frame exchanged across the generation boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSocketFrame {
    /// RFC 6455 opcode: text (1), binary (2), close (8), ping (9), pong (10).
    pub opcode: u8,
    /// Frame payload, base64 in JSON.",
    #[serde(with = "base64_body")]
    pub payload: Vec<u8>,
}

impl WebSocketFrame {
    /// Build a text frame.
    pub fn text(text: impl Into<String>) -> Self {
        WebSocketFrame {
            opcode: WS_TEXT,
            payload: text.into().into_bytes(),
        }
    }

    /// Build a binary frame.
    pub fn binary(payload: impl Into<Vec<u8>>) -> Self {
        WebSocketFrame {
            opcode: WS_BINARY,
            payload: payload.into(),
        }
    }

    /// Build a close control frame.
    pub fn close() -> Self {
        WebSocketFrame {
            opcode: WS_CLOSE,
            payload: Vec::new(),
        }
    }

    /// Build a ping control frame.
    pub fn ping(payload: impl Into<Vec<u8>>) -> Self {
        WebSocketFrame {
            opcode: WS_PING,
            payload: payload.into(),
        }
    }

    /// Build a pong control frame.
    pub fn pong(payload: impl Into<Vec<u8>>) -> Self {
        WebSocketFrame {
            opcode: WS_PONG,
            payload: payload.into(),
        }
    }

    /// Whether this is a control frame.
    pub fn is_control(&self) -> bool {
        self.opcode >= 8
    }

    /// Validate opcode and payload limits.
    pub fn validate(&self) -> Result<(), CodecError> {
        if !matches!(
            self.opcode,
            WS_TEXT | WS_BINARY | WS_CLOSE | WS_PING | WS_PONG
        ) {
            return Err(CodecError::InvalidStreamFrame);
        }
        if self.is_control() && self.payload.len() > 125 {
            return Err(CodecError::StreamChunkTooLarge {
                len: self.payload.len(),
                max: 125,
            });
        }
        if self.payload.len() > MAX_BODY_BYTES {
            return Err(CodecError::BodyTooLarge {
                len: self.payload.len(),
                max: MAX_BODY_BYTES,
            });
        }
        Ok(())
    }

    /// Encode the frame as JSON bytes for the C callback.
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        self.validate()?;
        serde_json::to_vec(self).map_err(CodecError::Json)
    }

    /// Decode one JSON frame and validate it.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let frame: WebSocketFrame = serde_json::from_slice(bytes).map_err(CodecError::Json)?;
        frame.validate()?;
        Ok(frame)
    }
}

/// The largest JSON response head a worker may emit.
pub const MAX_STREAM_HEAD_BYTES: usize = 1024 * 1024;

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

    /// The same response with an empty body. A streamed response sends this as
    /// its head, before any body chunks.
    pub fn head_only(&self) -> Response {
        Response {
            status: self.status,
            headers: self.headers.clone(),
            body: Vec::new(),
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

/// One event a streaming worker sends to its host.
///
/// The first event is always a head. A worker that cannot produce a head
/// returns a non-zero dispatch status instead. [`StreamEvent::Error`] is a host
/// event, not a wire frame: it reports that the worker call failed after the
/// head was accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    /// Status and headers, with an empty body.
    Head(Response),
    /// One body chunk, at most [`MAX_STREAM_CHUNK`] bytes.
    Body(Vec<u8>),
    /// The stream ended with an error after the head was sent.
    Error(String),
}

/// One decoded stream frame, before order checking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamFrame {
    /// A response head with an empty body.
    Head(Response),
    /// One body chunk.
    Body(Vec<u8>),
}

/// Validate the frame order a stream must obey: exactly one head first, then
/// body chunks.
#[derive(Debug, Default)]
pub struct StreamReader {
    head: bool,
}

impl StreamReader {
    /// Decode one frame and return the event it represents.
    pub fn push(&mut self, bytes: &[u8]) -> Result<StreamEvent, CodecError> {
        match decode_stream_frame(bytes)? {
            StreamFrame::Head(head) if !self.head => {
                self.head = true;
                Ok(StreamEvent::Head(head))
            }
            StreamFrame::Body(body) if self.head => Ok(StreamEvent::Body(body)),
            _ => Err(CodecError::StreamOrder),
        }
    }

    /// Whether a head has already been accepted.
    pub fn saw_head(&self) -> bool {
        self.head
    }
}

/// A protocol encoding or decoding failure.
#[derive(Debug)]
pub enum CodecError {
    /// A stream frame had an unknown tag or an invalid payload.
    InvalidStreamFrame,
    /// A stream head had a non-empty body, or a body preceded the head.
    StreamOrder,
    /// A streamed body chunk exceeded [`MAX_STREAM_CHUNK`].
    StreamChunkTooLarge {
        /// The chunk length.
        len: usize,
        /// The configured cap.
        max: usize,
    },
    /// A stream head exceeded [`MAX_STREAM_HEAD_BYTES`].
    StreamHeadTooLarge {
        /// The head length.
        len: usize,
        /// The configured cap.
        max: usize,
    },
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
            CodecError::InvalidStreamFrame => {
                write!(formatter, "invalid hotreload stream frame")
            }
            CodecError::StreamOrder => {
                write!(formatter, "a stream needs one head before its body chunks")
            }
            CodecError::StreamChunkTooLarge { len, max } => {
                write!(formatter, "stream chunk is {len} bytes; the cap is {max}")
            }
            CodecError::StreamHeadTooLarge { len, max } => {
                write!(formatter, "stream head is {len} bytes; the cap is {max}")
            }
        }
    }
}

impl std::error::Error for CodecError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CodecError::Json(error) => Some(error),
            CodecError::BodyTooLarge { .. }
            | CodecError::InvalidStatus(_)
            | CodecError::InvalidStreamFrame
            | CodecError::StreamOrder
            | CodecError::StreamChunkTooLarge { .. }
            | CodecError::StreamHeadTooLarge { .. } => None,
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

/// Encode a streamed response head. The body must be empty and the status must
/// be a valid HTTP status.
pub fn encode_stream_head(head: &Response) -> Result<Vec<u8>, CodecError> {
    if !(100..=599).contains(&head.status) {
        return Err(CodecError::InvalidStatus(head.status));
    }
    if !head.body.is_empty() {
        return Err(CodecError::StreamOrder);
    }
    let payload = serde_json::to_vec(head)?;
    if payload.len() > MAX_STREAM_HEAD_BYTES {
        return Err(CodecError::StreamHeadTooLarge {
            len: payload.len(),
            max: MAX_STREAM_HEAD_BYTES,
        });
    }
    let mut frame = Vec::with_capacity(1 + payload.len());
    frame.push(STREAM_FRAME_HEAD);
    frame.extend_from_slice(&payload);
    Ok(frame)
}

/// Encode one streamed body chunk.
pub fn encode_stream_body(chunk: &[u8]) -> Result<Vec<u8>, CodecError> {
    if chunk.len() > MAX_STREAM_CHUNK {
        return Err(CodecError::StreamChunkTooLarge {
            len: chunk.len(),
            max: MAX_STREAM_CHUNK,
        });
    }
    let mut frame = Vec::with_capacity(1 + chunk.len());
    frame.push(STREAM_FRAME_BODY);
    frame.extend_from_slice(chunk);
    Ok(frame)
}

/// Decode one stream frame. Order is checked by [`StreamReader`].
pub fn decode_stream_frame(bytes: &[u8]) -> Result<StreamFrame, CodecError> {
    let Some((&tag, payload)) = bytes.split_first() else {
        return Err(CodecError::InvalidStreamFrame);
    };
    match tag {
        STREAM_FRAME_HEAD => {
            if payload.len() > MAX_STREAM_HEAD_BYTES {
                return Err(CodecError::StreamHeadTooLarge {
                    len: payload.len(),
                    max: MAX_STREAM_HEAD_BYTES,
                });
            }
            let head: Response = serde_json::from_slice(payload)?;
            if !(100..=599).contains(&head.status) {
                return Err(CodecError::InvalidStatus(head.status));
            }
            if !head.body.is_empty() {
                return Err(CodecError::StreamOrder);
            }
            Ok(StreamFrame::Head(head))
        }
        STREAM_FRAME_BODY => {
            if payload.len() > MAX_STREAM_CHUNK {
                return Err(CodecError::StreamChunkTooLarge {
                    len: payload.len(),
                    max: MAX_STREAM_CHUNK,
                });
            }
            Ok(StreamFrame::Body(payload.to_vec()))
        }
        _ => Err(CodecError::InvalidStreamFrame),
    }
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
        // Every GET has an empty body. Base64 of nothing is nothing, so skip
        // the encoder and its intermediate `String`.
        if body.is_empty() {
            return serializer.serialize_str("");
        }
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
                // The common case: an empty body. `decode("")` is correct but
                // still walks the engine; an empty `Vec` is the same value.
                if value.is_empty() {
                    return Ok(Vec::new());
                }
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
    fn an_empty_body_round_trips_without_base64_work() {
        let request = Request::new("GET", "/health");
        let encoded = encode_request(&request).expect("encode");
        let json: serde_json::Value = serde_json::from_slice(&encoded).expect("json");
        assert_eq!(json["body"], "", "an empty body is one empty JSON string");
        let decoded = decode_request(&encoded).expect("decode");
        assert!(decoded.body.is_empty());
        assert_eq!(decoded, request);

        let response = Response::new(204, Vec::new());
        let encoded = encode_response(&response).expect("encode");
        let decoded = decode_response(&encoded).expect("decode");
        assert!(decoded.body.is_empty());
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

    #[test]
    fn stream_frames_round_trip_in_order() {
        let head = Response {
            status: 200,
            headers: vec![("content-type".into(), "text/event-stream".into())],
            body: Vec::new(),
        };
        let mut reader = StreamReader::default();
        let first = encode_stream_head(&head).unwrap();
        assert_eq!(reader.push(&first).unwrap(), StreamEvent::Head(head));

        let second = encode_stream_body(b"data: one\n\n").unwrap();
        assert_eq!(
            reader.push(&second).unwrap(),
            StreamEvent::Body(b"data: one\n\n".to_vec())
        );
        assert!(reader.saw_head());
    }

    #[test]
    fn a_body_before_the_head_is_refused() {
        let mut reader = StreamReader::default();
        let body = encode_stream_body(b"early").unwrap();
        assert!(matches!(reader.push(&body), Err(CodecError::StreamOrder)));
    }

    #[test]
    fn a_head_with_a_body_and_an_oversized_chunk_are_refused() {
        let head = Response::new(200, b"not empty".to_vec());
        assert!(matches!(
            encode_stream_head(&head),
            Err(CodecError::StreamOrder)
        ));
        assert!(matches!(
            encode_stream_body(&vec![0; MAX_STREAM_CHUNK + 1]),
            Err(CodecError::StreamChunkTooLarge { .. })
        ));
    }

    #[test]
    fn an_unknown_tag_and_an_empty_frame_are_refused() {
        assert!(matches!(
            decode_stream_frame(&[]),
            Err(CodecError::InvalidStreamFrame)
        ));
        assert!(matches!(
            decode_stream_frame(&[2, 0]),
            Err(CodecError::InvalidStreamFrame)
        ));
    }

    #[test]
    fn a_second_head_and_an_oversized_decoded_frame_are_refused() {
        let head = encode_stream_head(&Response::new(200, Vec::new())).unwrap();
        let mut reader = StreamReader::default();
        assert!(reader.push(&head).is_ok());
        assert!(matches!(reader.push(&head), Err(CodecError::StreamOrder)));

        let mut oversized_chunk = vec![1u8];
        oversized_chunk.extend(std::iter::repeat_n(0, MAX_STREAM_CHUNK + 1));
        assert!(matches!(
            decode_stream_frame(&oversized_chunk),
            Err(CodecError::StreamChunkTooLarge { .. })
        ));

        let mut oversized_head = vec![0u8];
        oversized_head.extend(std::iter::repeat_n(0, MAX_STREAM_HEAD_BYTES + 1));
        assert!(matches!(
            decode_stream_frame(&oversized_head),
            Err(CodecError::StreamHeadTooLarge { .. })
        ));
    }

    #[test]
    fn the_host_accepts_v1_and_speaks_v2() {
        assert_eq!(PROTOCOL_VERSION, 3);
        assert_eq!(MIN_PROTOCOL_VERSION, 1);
    }
}
