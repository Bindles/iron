//! Server-sent events, the one-way stream a browser reads with `EventSource`.
//!
//! An event is small on purpose: the server sends a `text/event-stream`, and
//! each [`SseEvent`] becomes one `data:` block. The action stays a normal
//! action; only the response changes.
//!
//! ```
//! # use iron::prelude::*;
//! # use iron::sse::SseEvent;
//! # use futures_util::stream;
//! fn updates() -> Response {
//!     Response::sse(stream::iter(vec![
//!         SseEvent::data("hello").event("greeting").id("1"),
//!         SseEvent::json(&json!({"post": 7})).unwrap(),
//!     ]))
//! }
//! ```
//!
//! The response sets `cache-control: no-cache` and
//! `x-accel-buffering: no`. A proxy that buffers would defeat the stream, and
//! an intermediary must not cache an event feed.
//!
//! A client disconnects by dropping the request. The stream is then dropped
//! with the response, so an application does not need a separate unsubscribe
//! call for the common case.

use std::fmt::Write as _;
use std::time::Duration;

use futures_util::{Stream, StreamExt};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::http::Response;

/// One server-sent event.
///
/// The field builders are chainable. `event` and `id` replace line breaks with
/// spaces, because a line break in either would let a value add its own
/// protocol fields. `data` is different: every line is prefixed with `data:`,
/// so a multi-line value stays one event.
///
/// # Examples
///
/// ```
/// use iron::sse::SseEvent;
///
/// let event = SseEvent::data("one\ntwo").event("post").id("42");
/// assert_eq!(
///     String::from_utf8(event.to_bytes()).unwrap(),
///     "event: post\nid: 42\ndata: one\ndata: two\n\n"
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    data: Option<String>,
    event: Option<String>,
    id: Option<String>,
    retry: Option<u64>,
    comment: Option<String>,
}

impl SseEvent {
    /// An event whose `data:` field is `data`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::sse::SseEvent;
    ///
    /// assert_eq!(
    ///     String::from_utf8(SseEvent::data("hello").to_bytes()).unwrap(),
    ///     "data: hello\n\n"
    /// );
    /// ```
    pub fn data(data: impl Into<String>) -> Self {
        SseEvent {
            data: Some(data.into()),
            event: None,
            id: None,
            retry: None,
            comment: None,
        }
    }

    /// Add or replace the `data:` field on an existing event.
    ///
    /// [`SseEvent::data`] is the usual constructor. This method is for an
    /// event that starts as a heartbeat or a protocol-only message and gains
    /// a payload later.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::sse::SseEvent;
    ///
    /// let event = SseEvent::comment("tick").with_data("one\ntwo");
    /// assert_eq!(
    ///     String::from_utf8(event.to_bytes()).unwrap(),
    ///     ": tick\ndata: one\ndata: two\n\n"
    /// );
    /// ```
    pub fn with_data(mut self, data: impl Into<String>) -> Self {
        self.data = Some(data.into());
        self
    }

    /// An event whose data is `value` serialised as JSON.
    ///
    /// This is the convenient form for an application that already uses JSON
    /// for its API and wants the same payloads over a live connection.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::sse::SseEvent;
    ///
    /// let event = SseEvent::json(&json!({"title": "Hello"})).unwrap();
    /// assert_eq!(
    ///     String::from_utf8(event.to_bytes()).unwrap(),
    ///     "data: {\"title\":\"Hello\"}\n\n"
    /// );
    /// ```
    pub fn json<T: Serialize>(value: &T) -> Result<Self> {
        let data = serde_json::to_string(value).map_err(|err| {
            Error::internal(format!("could not serialise server-sent event: {err}"))
        })?;
        Ok(SseEvent::data(data))
    }

    /// A comment-only event, useful as a keep-alive heartbeat.
    ///
    /// Browsers ignore comments; they still prove to a proxy and to the client
    /// that the connection is alive.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::sse::SseEvent;
    ///
    /// assert_eq!(
    ///     String::from_utf8(SseEvent::comment("keep-alive").to_bytes()).unwrap(),
    ///     ": keep-alive\n\n"
    /// );
    /// ```
    pub fn comment(text: impl Into<String>) -> Self {
        SseEvent {
            data: None,
            event: None,
            id: None,
            retry: None,
            comment: Some(text.into()),
        }
    }

    /// Set the event name a browser dispatches to `addEventListener`.
    ///
    /// Line breaks become spaces, so a value cannot add another SSE field.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::sse::SseEvent;
    ///
    /// let event = SseEvent::data("hello").event("greeting");
    /// assert_eq!(
    ///     String::from_utf8(event.to_bytes()).unwrap(),
    ///     "event: greeting\ndata: hello\n\n"
    /// );
    /// ```
    pub fn event(mut self, event: impl Into<String>) -> Self {
        self.event = Some(one_line(event.into()));
        self
    }

    /// Set the event id, which a browser sends back in `Last-Event-ID` after a
    /// reconnect.
    ///
    /// Line breaks become spaces, so a value cannot add another SSE field.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::sse::SseEvent;
    ///
    /// let event = SseEvent::data("hello").id("42");
    /// assert_eq!(
    ///     String::from_utf8(event.to_bytes()).unwrap(),
    ///     "id: 42\ndata: hello\n\n"
    /// );
    /// ```
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(one_line(id.into()));
        self
    }

    /// Set the reconnection delay a browser should use after a dropped
    /// connection. The value is rounded down to whole milliseconds.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use iron::sse::SseEvent;
    ///
    /// let event = SseEvent::data("hello").retry(Duration::from_secs(3));
    /// assert_eq!(
    ///     String::from_utf8(event.to_bytes()).unwrap(),
    ///     "retry: 3000\ndata: hello\n\n"
    /// );
    /// ```
    pub fn retry(mut self, delay: Duration) -> Self {
        self.retry = Some(delay.as_millis().min(u128::from(u64::MAX)) as u64);
        self
    }

    /// Add a comment line to this event.
    ///
    /// A comment is usually sent alone with [`SseEvent::comment`]. It can also
    /// annotate a data event; browsers ignore it either way.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::sse::SseEvent;
    ///
    /// let event = SseEvent::data("hello").comment_line("tick");
    /// assert_eq!(
    ///     String::from_utf8(event.to_bytes()).unwrap(),
    ///     ": tick\ndata: hello\n\n"
    /// );
    /// ```
    pub fn comment_line(mut self, text: impl Into<String>) -> Self {
        self.comment = Some(one_line(text.into()));
        self
    }

    /// The complete wire representation, including the blank line that ends
    /// the event.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::sse::SseEvent;
    ///
    /// assert_eq!(SseEvent::data("hi").to_bytes(), b"data: hi\n\n");
    /// ```
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = String::new();
        if let Some(comment) = &self.comment {
            let comment = normalize_newlines(comment);
            for line in comment.split('\n') {
                let _ = writeln!(out, ": {line}");
            }
        }
        if let Some(event) = &self.event {
            let _ = writeln!(out, "event: {event}");
        }
        if let Some(id) = &self.id {
            let _ = writeln!(out, "id: {id}");
        }
        if let Some(retry) = self.retry {
            let _ = writeln!(out, "retry: {retry}");
        }
        if let Some(data) = &self.data {
            let data = normalize_newlines(data);
            for line in data.split('\n') {
                let _ = writeln!(out, "data: {line}");
            }
        }
        out.push('\n');
        out.into_bytes()
    }
}

impl Response {
    /// A `200 OK` stream of server-sent events.
    ///
    /// Each item becomes one event in order. The response is streamed, not
    /// buffered, and carries the headers an `EventSource` needs.
    ///
    /// # Examples
    ///
    /// ```
    /// use futures_util::stream;
    /// use iron::http::Response;
    /// use iron::sse::SseEvent;
    ///
    /// let response = Response::sse(stream::iter(vec![SseEvent::data("hello")]));
    /// assert!(response.is_streaming());
    /// assert_eq!(response.content_type(), Some("text/event-stream; charset=utf-8"));
    /// assert_eq!(response.headers.get("cache-control"), Some("no-cache"));
    /// ```
    pub fn sse<S>(events: S) -> Self
    where
        S: Stream<Item = SseEvent> + Send + 'static,
    {
        let chunks = events.map(|event| Ok(event.to_bytes()));
        Response::stream(chunks)
            .with_header("content-type", "text/event-stream; charset=utf-8")
            .with_header("cache-control", "no-cache")
            .with_header("x-accel-buffering", "no")
    }
}

/// Keep a protocol field on one line. A carriage return or line feed would let
/// a value start a second field, so both become spaces.
fn one_line(value: String) -> String {
    value
        .chars()
        .map(|character| match character {
            '\r' | '\n' => ' ',
            other => other,
        })
        .collect()
}

/// SSE parsers accept CRLF, LF and bare CR as line endings. Normalise to LF
/// before prefixing each line, so a bare CR cannot create an unprefixed line
/// that the parser ignores.
fn normalize_newlines(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_fields_are_written_in_a_stable_order() {
        let event = SseEvent::data("one\ntwo")
            .comment_line("still here")
            .event("update")
            .id("7")
            .retry(Duration::from_millis(1500));

        assert_eq!(
            String::from_utf8(event.to_bytes()).unwrap(),
            ": still here\nevent: update\nid: 7\nretry: 1500\ndata: one\ndata: two\n\n"
        );
    }

    #[test]
    fn data_keeps_a_trailing_newline_and_never_adds_a_field() {
        let event = SseEvent::data("line\n").event("x\nretry: 1").id("a\r\nb");
        let wire = String::from_utf8(event.to_bytes()).unwrap();

        assert_eq!(wire, "event: x retry: 1\nid: a  b\ndata: line\ndata: \n\n");

        let bare_cr = SseEvent::comment("a\r\nb").with_data("one\rtwo");
        assert_eq!(
            String::from_utf8(bare_cr.to_bytes()).unwrap(),
            ": a\n: b\ndata: one\ndata: two\n\n"
        );
    }

    #[test]
    fn a_comment_with_several_lines_is_still_a_comment() {
        let event = SseEvent::comment("one\ntwo");
        assert_eq!(
            String::from_utf8(event.to_bytes()).unwrap(),
            ": one\n: two\n\n"
        );
    }

    #[test]
    fn json_data_is_one_line_and_escaped() {
        let event = SseEvent::json(&serde_json::json!({"text": "one\ntwo"})).unwrap();
        assert_eq!(
            String::from_utf8(event.to_bytes()).unwrap(),
            "data: {\"text\":\"one\\ntwo\"}\n\n"
        );
    }

    #[test]
    fn an_empty_data_event_is_valid() {
        assert_eq!(SseEvent::data("").to_bytes(), b"data: \n\n");
    }
}
