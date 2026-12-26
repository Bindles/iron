//! `iron trace` — print the latest development request trace.
//!
//! The command reads the trace document from the dev endpoint
//! (`GET /_iron/trace`) and renders it as stable text, or prints the JSON
//! document with `--json`. The text view and the viewer read the same schema-1
//! document; see `TRACE.md` for the contract.

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::envelope::Failure;
use iron_trace::Trace;
use serde_json::Value;

/// How long to wait for a TCP connection to the dev endpoint.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// How long to wait for a read or write on the dev endpoint.
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// The name width in the text view, from the fixture in `TRACE.md`.
const NAME_WIDTH: usize = 25;

/// Run `iron trace` and return its exit code.
///
/// Exit codes follow `TRACE.md` section 5: `0` when a trace is printed, `1`
/// when none exists (or the endpoint cannot be reached), and `2` when the
/// response is not a valid trace. Without `--json` error details go to stderr;
/// with `--json` the failure is printed to stdout as the CLI error envelope.
pub fn run(base_url: &str, request_id: Option<&str>, json: bool) -> u8 {
    match execute(base_url, request_id, json) {
        Ok(output) => {
            print!("{output}");
            let _ = io::stdout().flush();
            0
        }
        Err(failure) => failure.report(json),
    }
}

/// Produce the output for `iron trace`, or the failure to report.
pub(crate) fn execute(
    base_url: &str,
    request_id: Option<&str>,
    json: bool,
) -> Result<String, Failure> {
    let body = fetch_trace(base_url, request_id).map_err(trace_fetch_failure)?;
    let trace = decode_trace(&body).map_err(trace_malformed_failure)?;
    if json {
        trace
            .to_json_pretty()
            .map(|text| format!("{text}\n"))
            .map_err(|error| trace_malformed_failure(error.to_string()))
    } else {
        Ok(format_text(&trace))
    }
}

/// Map a fetch error to the envelope: a missing trace is `not_found`;
/// an invalid `--url` is `usage` (exit 2); an unreachable endpoint or other
/// HTTP status is `unavailable` (exit 1).
fn trace_fetch_failure(message: String) -> Failure {
    if message.starts_with("no trace found") {
        Failure::trace(
            1,
            "not_found",
            message,
            vec![
                "Run a request against the app in development, then run `iron trace` again."
                    .to_string(),
            ],
        )
    } else if message.starts_with("--url")
        || message.starts_with("unsupported URL")
        || message.starts_with("https is not supported")
        || message.starts_with("the base URL")
    {
        Failure::trace(
            2,
            "usage",
            message,
            vec!["Pass an http:// dev URL, e.g. --url http://127.0.0.1:3000.".to_string()],
        )
    } else {
        Failure::trace(
            1,
            "unavailable",
            message,
            vec!["Check that `iron dev` is running and that --url points at the app.".to_string()],
        )
    }
}

/// Map a malformed response to the envelope: exit code 2.
fn trace_malformed_failure(message: String) -> Failure {
    Failure::trace(
        2,
        "malformed_trace",
        format!("malformed trace: {message}"),
        vec![
            "Run a request and then `iron trace` again; if it repeats, keep the trace document for a bug report."
                .to_string(),
        ],
    )
}

/// The dev endpoint URL for a base URL and an optional request id.
///
/// `base` may have a trailing slash. The endpoint is always
/// `{base}/_iron/trace`.
pub fn endpoint_url(base: &str, request_id: Option<&str>) -> Result<String, String> {
    let base = base.trim();
    if base.is_empty() {
        return Err("--url must not be empty".to_string());
    }
    if base.starts_with("https://") {
        return Err(
            "https is not supported by `iron trace`; use an http:// dev endpoint".to_string(),
        );
    }
    if !base.starts_with("http://") {
        return Err(format!(
            "unsupported URL `{base}`; expected http://HOST[:PORT]"
        ));
    }
    if base.contains('?') || base.contains('#') {
        return Err("the base URL must not contain a query or fragment".to_string());
    }
    let trimmed = base.trim_end_matches('/');
    if trimmed == "http:" {
        return Err("the base URL has no host".to_string());
    }
    let mut url = format!("{trimmed}/_iron/trace");
    if let Some(id) = request_id {
        url.push_str("?request_id=");
        url.push_str(&percent_encode(id));
    }
    Ok(url)
}

/// Fetch a trace document from the dev endpoint.
///
/// A missing trace (HTTP 404) and connection errors are returned as an error
/// message; the caller maps both to exit code `1`.
pub fn fetch_trace(base_url: &str, request_id: Option<&str>) -> Result<Vec<u8>, String> {
    let url = endpoint_url(base_url, request_id)?;
    let response = http_get(&url)?;
    match response.status {
        200 => Ok(response.body),
        404 => {
            let selector = match request_id {
                Some(id) => format!(" for request `{id}`"),
                None => String::new(),
            };
            Err(format!(
                "no trace found{selector} at {url} (run a request against the app in development)"
            ))
        }
        status => Err(format!("trace endpoint returned HTTP {status} for {url}")),
    }
}

/// Parse and validate a trace document, returning a short error on failure.
pub fn decode_trace(body: &[u8]) -> Result<Trace, String> {
    let text = std::str::from_utf8(body)
        .map_err(|error| format!("invalid UTF-8 in trace response: {error}"))?;
    let trace = Trace::from_json(text).map_err(|error| error.to_string())?;
    trace.validate().map_err(|error| error.to_string())?;
    Ok(trace)
}

/// Render a validated trace as the stable text view from `TRACE.md`.
///
/// The returned string ends with a newline. One line is printed for the
/// request, then one line per event in trace order. Each event line is
/// indented two spaces per parent level.
pub fn format_text(trace: &Trace) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{} {}  {}  {:.1} ms  {}\n",
        trace.method, trace.path, trace.status, trace.total_ms, trace.request_id
    ));

    for event in &trace.events {
        let depth = event_depth(trace, event);
        let phase_col = phase_column(depth, event.phase.as_str());
        let name = event.name.as_str();
        let name_len = name.chars().count();
        let mut name_field = if name_len < NAME_WIDTH {
            let mut field = String::with_capacity(NAME_WIDTH);
            field.push_str(name);
            field.push_str(&" ".repeat(NAME_WIDTH - name_len));
            field
        } else {
            name.to_string()
        };
        let start_field = format!("{:>4.1}", event.start_ms);
        if name_len >= NAME_WIDTH && !start_field.starts_with(' ') {
            name_field.push(' ');
        }
        let duration_field = format!("{:>4.1}", event.duration_ms);

        out.push_str(&format!(
            "{phase_col}{name_field}{start_field}  {duration_field} ms"
        ));
        if !event.data.is_empty() {
            out.push_str("  ");
            let parts: Vec<String> = event
                .data
                .iter()
                .map(|(key, value)| format!("{key}={}", format_data_value(value)))
                .collect();
            out.push_str(&parts.join(" "));
        }
        out.push('\n');
    }
    out
}

/// The nesting depth of one event: zero for a root, one more than its parent
/// otherwise. A missing parent or a malformed parent cycle stops the walk, so
/// rendering never hangs on a trace that failed validation.
fn event_depth(trace: &Trace, event: &iron_trace::Event) -> usize {
    let by_id: std::collections::HashMap<u32, &iron_trace::Event> =
        trace.events.iter().map(|event| (event.id, event)).collect();
    let mut depth = 0usize;
    let mut seen = HashSet::new();
    seen.insert(event.id);
    let mut parent = event.parent;
    while let Some(parent_id) = parent {
        if !seen.insert(parent_id) {
            break;
        }
        let Some(parent_event) = by_id.get(&parent_id) else {
            break;
        };
        depth += 1;
        if depth > trace.events.len() {
            break;
        }
        parent = parent_event.parent;
    }
    depth
}

/// The indented phase column. Names start at column 12, with at least two
/// spaces after the phase text.
fn phase_column(depth: usize, phase: &str) -> String {
    let mut column = "  ".repeat(depth);
    column.push_str(phase);
    let width = column.chars().count();
    if width < 12 {
        column.push_str(&" ".repeat(12 - width));
    } else {
        column.push_str("  ");
    }
    column
}

/// One data value for the text view.
///
/// Plain strings without whitespace stay readable (`route=/posts/:id`); every
/// other value uses compact JSON so quoting, numbers and nested values are
/// unambiguous.
fn format_data_value(value: &Value) -> String {
    match value {
        Value::String(text)
            if !text.is_empty()
                && !text
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '"') =>
        {
            text.clone()
        }
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".to_string()),
    }
}

/// Percent-encode a query value, keeping RFC 3986 unreserved characters.
fn percent_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A parsed `http://` URL.
struct ParsedUrl {
    host: String,
    port: u16,
    authority: String,
    path: String,
}

impl ParsedUrl {
    fn parse(url: &str) -> Result<ParsedUrl, String> {
        let Some(rest) = url.strip_prefix("http://") else {
            if url.starts_with("https://") {
                return Err(
                    "https is not supported by `iron trace`; use an http:// dev endpoint"
                        .to_string(),
                );
            }
            return Err(format!(
                "unsupported URL `{url}`; expected http://HOST[:PORT][/path]"
            ));
        };
        if rest.is_empty() {
            return Err("URL has no host".to_string());
        }
        if rest.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
            return Err("URL must not contain whitespace or control characters".to_string());
        }
        if url.contains('#') {
            return Err("URL must not contain a fragment".to_string());
        }
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        if authority.is_empty() {
            return Err("URL has no host".to_string());
        }
        if authority.contains('@') {
            return Err("URLs with user info are not supported".to_string());
        }
        if authority.contains('?') {
            return Err("URL must have a host before the query".to_string());
        }

        let (host, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
            let end = after_bracket
                .find(']')
                .ok_or_else(|| format!("invalid IPv6 host in URL `{url}`"))?;
            let host = &after_bracket[..end];
            if host.is_empty() {
                return Err("URL has no host".to_string());
            }
            let tail = &after_bracket[end + 1..];
            let port = if tail.is_empty() {
                80
            } else if let Some(port) = tail.strip_prefix(':') {
                parse_port(port)?
            } else {
                return Err(format!("invalid IPv6 host in URL `{url}`"));
            };
            (host.to_string(), port)
        } else if let Some((host, port)) = authority.rsplit_once(':') {
            if host.contains(':') {
                return Err("IPv6 hosts must be enclosed in brackets".to_string());
            }
            (host.to_string(), parse_port(port)?)
        } else {
            (authority.to_string(), 80)
        };
        if host.is_empty() {
            return Err("URL has no host".to_string());
        }

        Ok(ParsedUrl {
            host,
            port,
            authority: authority.to_string(),
            path: path.to_string(),
        })
    }
}

fn parse_port(raw: &str) -> Result<u16, String> {
    if raw.is_empty() {
        return Err("URL port is empty".to_string());
    }
    raw.parse::<u16>()
        .map_err(|_| format!("`{raw}` is not a valid URL port"))
}

/// The status and body of one HTTP response.
struct HttpResponse {
    status: u16,
    body: Vec<u8>,
}

/// A small HTTP/1.1 GET for the local dev endpoint.
fn http_get(url: &str) -> Result<HttpResponse, String> {
    let parsed = ParsedUrl::parse(url)?;
    let addresses: Vec<SocketAddr> = (parsed.host.as_str(), parsed.port)
        .to_socket_addrs()
        .map_err(|error| format!("could not resolve host `{}`: {error}", parsed.host))?
        .collect();
    if addresses.is_empty() {
        return Err(format!("could not resolve host `{}`", parsed.host));
    }

    let mut last_error = None;
    let mut stream = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(error) => last_error = Some(error),
        }
    }
    let mut stream = stream.ok_or_else(|| match last_error {
        Some(error) => format!("could not reach {}: {error}", parsed.authority),
        None => format!("could not reach {}", parsed.authority),
    })?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nUser-Agent: iron/{}\r\nConnection: close\r\n\r\n",
        parsed.path,
        parsed.authority,
        env!("CARGO_PKG_VERSION")
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| io_message("sending the request", error))?;
    let _ = stream.flush();

    let mut raw = Vec::new();
    let header_end = loop {
        if let Some(position) = find_bytes(&raw, b"\r\n\r\n") {
            break position + 4;
        }
        if raw.len() > 64 * 1024 {
            return Err("the trace endpoint sent oversized HTTP headers".to_string());
        }
        let mut chunk = [0u8; 8192];
        match stream.read(&mut chunk) {
            Ok(0) => {
                return Err(
                    "the trace endpoint closed the connection before sending headers".to_string(),
                )
            }
            Ok(count) => raw.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_message("reading the response headers", error)),
        }
    };

    let head = String::from_utf8_lossy(&raw[..header_end - 4]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/") {
        return Err("the trace endpoint sent an invalid HTTP response".to_string());
    }
    let status: u16 = parts
        .next()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| "the trace endpoint sent an invalid HTTP status".to_string())?;

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name == "content-length" {
            content_length =
                Some(value.parse::<usize>().map_err(|_| {
                    "the trace endpoint sent an invalid Content-Length".to_string()
                })?);
        } else if name == "transfer-encoding"
            && value
                .to_ascii_lowercase()
                .split(',')
                .any(|part| part.trim() == "chunked")
        {
            chunked = true;
        }
    }

    let mut body_raw = raw[header_end..].to_vec();
    let body = if chunked {
        loop {
            match decode_chunked(&body_raw)? {
                Some(decoded) => break decoded,
                None => {
                    if !read_more(&mut stream, &mut body_raw, "body")? {
                        return Err(
                            "the trace endpoint closed the connection before the chunked body ended"
                                .to_string(),
                        );
                    }
                }
            }
        }
    } else if let Some(length) = content_length {
        while body_raw.len() < length {
            if !read_more(&mut stream, &mut body_raw, "body")? {
                return Err(
                    "the trace endpoint closed the connection before the body ended".to_string(),
                );
            }
        }
        body_raw.truncate(length);
        body_raw
    } else {
        while read_more(&mut stream, &mut body_raw, "body")? {}
        body_raw
    };

    Ok(HttpResponse { status, body })
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn read_more(stream: &mut TcpStream, buffer: &mut Vec<u8>, stage: &str) -> Result<bool, String> {
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(false),
            Ok(count) => {
                buffer.extend_from_slice(&chunk[..count]);
                return Ok(true);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_message(&format!("reading the response {stage}"), error)),
        }
    }
}

fn io_message(stage: &str, error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
            format!("timed out {stage}")
        }
        _ => format!("failed {stage}: {error}"),
    }
}

/// Decode a complete chunked body, or return `None` when more bytes are
/// needed. An invalid chunk size or terminator is an error.
fn decode_chunked(raw: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut decoded = Vec::new();
    let mut cursor = 0usize;
    loop {
        let Some(line_end) = find_bytes(&raw[cursor..], b"\r\n") else {
            return Ok(None);
        };
        let size_line = &raw[cursor..cursor + line_end];
        let size_text = size_line
            .split(|byte| *byte == b';')
            .next()
            .unwrap_or(size_line);
        let size_text = std::str::from_utf8(size_text)
            .map_err(|_| "the trace endpoint sent an invalid chunk size".to_string())?
            .trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| "the trace endpoint sent an invalid chunk size".to_string())?;
        cursor += line_end + 2;

        if size == 0 {
            // After the last chunk: either a bare CRLF or trailers ending in
            // CRLF CRLF.
            let rest = &raw[cursor..];
            if rest.is_empty() {
                return Ok(None);
            }
            if rest.starts_with(b"\r\n") {
                return Ok(Some(decoded));
            }
            if find_bytes(rest, b"\r\n\r\n").is_none() {
                return Ok(None);
            }
            return Ok(Some(decoded));
        }

        let needed = size
            .checked_add(2)
            .ok_or_else(|| "the trace endpoint sent an oversized chunk".to_string())?;
        if raw.len() < cursor + needed {
            return Ok(None);
        }
        decoded.extend_from_slice(&raw[cursor..cursor + size]);
        if &raw[cursor + size..cursor + needed] != b"\r\n" {
            return Err("the trace endpoint sent an invalid chunk terminator".to_string());
        }
        cursor += needed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_trace::{Event, Phase};
    use serde_json::{json, Value};
    use std::net::TcpListener;
    use std::thread;

    /// The trace from the `TRACE.md` section 5 fixture.
    fn fixture() -> Trace {
        let mut trace = Trace::new("01J8Z3K4Q7", "GET", "/posts/10", "2026-12-14T10:00:00.000Z")
            .with_route("/posts/:id");
        trace.push(Event::new(Phase::Route, "match", 0.0, 0.3));
        let controller = trace.push(Event::new(
            Phase::Controller,
            "PostsController#show",
            0.6,
            10.1,
        ));
        trace.push(
            Event::new(Phase::Query, "select posts", 4.2, 1.8)
                .with_parent(controller)
                .with_data("rows", json!(1)),
        );
        trace.push(
            Event::new(Phase::Render, "views/posts/show.html.erb", 6.5, 3.4)
                .with_parent(controller),
        );
        trace.push(Event::new(Phase::Response, "send", 11.9, 0.5).with_data("bytes", json!(4821)));
        trace.finish(200, 12.4);
        trace
    }

    fn fixture_text() -> &'static str {
        concat!(
            "GET /posts/10  200  12.4 ms  01J8Z3K4Q7\n",
            "route       match                     0.0   0.3 ms\n",
            "controller  PostsController#show      0.6  10.1 ms\n",
            "  query     select posts              4.2   1.8 ms  rows=1\n",
            "  render    views/posts/show.html.erb 6.5   3.4 ms\n",
            "response    send                     11.9   0.5 ms  bytes=4821\n",
        )
    }

    #[test]
    fn text_output_matches_the_trace_fixture() {
        let trace = fixture();
        trace.validate().unwrap();
        assert_eq!(format_text(&trace), fixture_text());
    }

    #[test]
    fn text_output_handles_an_empty_trace() {
        let trace = Trace::new("r1", "JOB", "SendDigest", "2026-12-14T10:00:00.000Z");
        assert_eq!(format_text(&trace), "JOB SendDigest  0  0.0 ms  r1\n");
    }

    #[test]
    fn text_output_indents_deeper_children_by_two_spaces() {
        let mut trace = Trace::new("r1", "GET", "/", "2026-12-14T10:00:00.000Z");
        let root = trace.push(Event::new(
            Phase::Controller,
            "HomeController#index",
            0.0,
            1.0,
        ));
        let child =
            trace.push(Event::new(Phase::Query, "select posts", 0.1, 0.5).with_parent(root));
        trace.push(Event::new(Phase::Render, "index.html", 0.2, 0.1).with_parent(child));
        trace.finish(200, 1.0);
        trace.validate().unwrap();
        let text = format_text(&trace);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[1].starts_with("controller  HomeController#index"));
        assert!(lines[2].starts_with("  query     select posts"));
        assert!(lines[3].starts_with("    render  index.html"));
    }

    #[test]
    fn text_output_quotes_and_sorts_data_values() {
        let mut trace = Trace::new("r1", "GET", "/", "2026-12-14T10:00:00.000Z");
        trace.push(
            Event::new(Phase::Middleware, "auth", 0.0, 0.2)
                .with_data("z_null", Value::Null)
                .with_data("a_note", json!("hello world"))
                .with_data("flag", json!(true))
                .with_data("nested", json!({"a": 1}))
                .with_data("route", json!("/posts/:id"))
                .with_data("empty", json!("")),
        );
        trace.finish(200, 0.2);
        let text = format_text(&trace);
        let line = text.lines().nth(1).unwrap();
        assert_eq!(
            line,
            "middleware  auth                      0.0   0.2 ms  a_note=\"hello world\" empty=\"\" flag=true nested={\"a\":1} route=/posts/:id z_null=null"
        );
    }

    #[test]
    fn text_output_survives_a_bad_parent_chain() {
        let mut trace = Trace::new("r1", "GET", "/", "2026-12-14T10:00:00.000Z");
        trace.push(
            Event::new(Phase::Route, "match", 0.0, 1.0)
                .with_id(1)
                .with_parent(2),
        );
        trace.push(
            Event::new(Phase::Response, "send", 0.1, 0.1)
                .with_id(2)
                .with_parent(1),
        );
        trace.finish(200, 1.0);
        // The trace is malformed (parents are not earlier), but rendering must
        // terminate and still show both events.
        let text = format_text(&trace);
        assert_eq!(text.lines().count(), 3);
        assert!(text.contains("route"));
        assert!(text.contains("response"));
    }

    #[test]
    fn endpoint_url_appends_the_trace_path_and_encodes_the_request_id() {
        assert_eq!(
            endpoint_url("http://127.0.0.1:3000", None).unwrap(),
            "http://127.0.0.1:3000/_iron/trace"
        );
        assert_eq!(
            endpoint_url("http://127.0.0.1:3000/", None).unwrap(),
            "http://127.0.0.1:3000/_iron/trace"
        );
        assert_eq!(
            endpoint_url("http://127.0.0.1:3000/app/", Some("01J8 Z/4")).unwrap(),
            "http://127.0.0.1:3000/app/_iron/trace?request_id=01J8%20Z%2F4"
        );
        assert_eq!(percent_encode("a-b_c.d~é"), "a-b_c.d~%C3%A9");
    }

    #[test]
    fn endpoint_url_rejects_bad_bases() {
        assert!(endpoint_url("https://127.0.0.1:3000", None).is_err());
        assert!(endpoint_url("127.0.0.1:3000", None).is_err());
        assert!(endpoint_url("", None).is_err());
        assert!(endpoint_url("http://", None).is_err());
        assert!(endpoint_url("http://127.0.0.1:3000?x=1", None).is_err());
        assert!(endpoint_url("http://127.0.0.1:3000#frag", None).is_err());
    }

    #[test]
    fn json_round_trips_the_fixture() {
        let trace = fixture();
        let document = trace.to_json_pretty().unwrap();
        let decoded = decode_trace(document.as_bytes()).unwrap();
        assert_eq!(decoded, trace);
        assert_eq!(decoded.to_json_pretty().unwrap(), document);
    }

    #[test]
    fn malformed_documents_are_rejected() {
        assert!(decode_trace(b"not json").is_err());
        assert!(decode_trace(br#"{"schema": 2}"#).is_err());

        let mut unknown_phase = serde_json::to_value(fixture()).unwrap();
        unknown_phase["events"][0]["phase"] = json!("warp");
        assert!(decode_trace(unknown_phase.to_string().as_bytes()).is_err());

        let mut invalid = fixture();
        invalid.events[2].start_ms = 11.0;
        assert!(decode_trace(invalid.to_json().unwrap().as_bytes()).is_err());

        assert!(decode_trace(&[0xff, 0xfe]).is_err());
    }

    /// Serve one HTTP response on a loopback listener. Returns the base URL
    /// and a handle that yields the request text the client sent.
    fn serve_once(
        status: u16,
        body: &str,
        extra_headers: &str,
    ) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = body.to_string();
        let extra_headers = extra_headers.to_string();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            loop {
                let count = stream.read(&mut buffer).unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
                if find_bytes(&request, b"\r\n\r\n").is_some() {
                    break;
                }
            }
            let reason = match status {
                200 => "OK",
                404 => "Not Found",
                500 => "Internal Server Error",
                _ => "Status",
            };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra_headers}Connection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            let _ = stream.flush();
            String::from_utf8_lossy(&request).into_owned()
        });
        (format!("http://{address}"), handle)
    }

    #[test]
    fn fetch_gets_the_latest_trace_and_sends_the_request_id() {
        let document = fixture().to_json().unwrap();
        let (base, server) = serve_once(200, &document, "");
        let response = fetch_trace(&base, None).unwrap();
        assert_eq!(String::from_utf8(response).unwrap(), document);
        let request = server.join().unwrap();
        assert!(
            request.starts_with("GET /_iron/trace HTTP/1.1\r\n"),
            "{request}"
        );

        let (base, server) = serve_once(200, &document, "");
        let response = fetch_trace(&base, Some("abc 123")).unwrap();
        assert_eq!(String::from_utf8(response).unwrap(), document);
        let request = server.join().unwrap();
        assert!(
            request.starts_with("GET /_iron/trace?request_id=abc%20123 HTTP/1.1\r\n"),
            "{request}"
        );
    }

    #[test]
    fn a_404_means_no_trace_and_is_exit_code_1() {
        let (base, server) = serve_once(404, "{\"error\":\"not found\"}", "");
        let error = fetch_trace(&base, None).unwrap_err();
        assert!(error.contains("no trace found"), "{error}");
        server.join().unwrap();

        let (base, server) = serve_once(404, "{\"error\":\"not found\"}", "");
        assert_eq!(run(&base, None, false), 1);
        server.join().unwrap();
    }

    #[test]
    fn malformed_traces_are_exit_code_2() {
        let (base, server) = serve_once(200, "not json", "");
        assert_eq!(run(&base, None, false), 2);
        server.join().unwrap();

        let (base, server) = serve_once(200, "{\"schema\": 2}", "");
        assert_eq!(run(&base, None, false), 2);
        server.join().unwrap();

        // A valid document is exit code 0.
        let document = fixture().to_json().unwrap();
        let (base, server) = serve_once(200, &document, "");
        assert_eq!(run(&base, None, true), 0);
        server.join().unwrap();
    }

    #[test]
    fn a_server_error_is_exit_code_1() {
        let (base, server) = serve_once(500, "boom", "");
        assert_eq!(run(&base, None, false), 1);
        server.join().unwrap();
    }

    #[test]
    fn chunked_responses_are_decoded() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let response = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
            stream.write_all(response.as_bytes()).unwrap();
        });
        let response = http_get(&format!("http://{address}/_iron/trace")).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(String::from_utf8(response.body).unwrap(), "hello world");
        handle.join().unwrap();
    }

    #[test]
    fn connection_refused_is_exit_code_1() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let base = format!("http://{address}");
        assert_eq!(run(&base, None, false), 1);
    }

    #[test]
    fn a_missing_trace_route_prints_the_not_found_envelope() {
        let (base, server) = serve_once(404, "{\"error\":\"not found\"}", "");
        let failure = execute(&base, None, true).unwrap_err();
        assert_eq!(failure.exit_code, 1);
        assert_eq!(failure.code, "not_found");
        assert_eq!(failure.where_, "iron trace");
        let document: Value = serde_json::from_str(&failure.envelope()).unwrap();
        assert_eq!(document["schemaVersion"], 1);
        assert_eq!(document["ok"], false);
        assert_eq!(document["exitCode"], 1);
        assert_eq!(document["error"]["code"], "not_found");
        assert!(document["error"]["summary"]
            .as_str()
            .unwrap()
            .contains("no trace found"));
        assert!(!document["error"]["nextActions"]
            .as_array()
            .unwrap()
            .is_empty());
        server.join().unwrap();

        // The full command still exits 1 in JSON mode.
        let (base, server) = serve_once(404, "{\"error\":\"not found\"}", "");
        assert_eq!(run(&base, None, true), 1);
        server.join().unwrap();
    }

    #[test]
    fn a_server_error_in_json_mode_is_unavailable() {
        let (base, server) = serve_once(500, "boom", "");
        let failure = execute(&base, None, true).unwrap_err();
        assert_eq!(failure.exit_code, 1);
        assert_eq!(failure.code, "unavailable");
        assert!(failure.summary.contains("HTTP 500"), "{}", failure.summary);
        server.join().unwrap();
    }

    #[test]
    fn an_invalid_url_is_a_usage_error() {
        let failure = execute("ftp://127.0.0.1:3000", None, true).unwrap_err();
        assert_eq!(failure.exit_code, 2);
        assert_eq!(failure.code, "usage");
        assert_eq!(failure.where_, "iron trace");
        assert_eq!(run("https://127.0.0.1:3000", None, true), 2);
    }

    #[test]
    fn a_malformed_trace_in_json_mode_is_exit_code_2() {
        let (base, server) = serve_once(200, "not json", "");
        let failure = execute(&base, None, true).unwrap_err();
        assert_eq!(failure.exit_code, 2);
        assert_eq!(failure.code, "malformed_trace");
        assert!(failure.summary.starts_with("malformed trace:"));
        server.join().unwrap();
    }
}
