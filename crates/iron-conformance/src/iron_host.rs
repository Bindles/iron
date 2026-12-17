//! The iron host adapter (I-21).
//!
//! Connects to a running conformance fixture over HTTP, or spawns a fixture
//! command and reads its startup line. It implements the fixture lifecycle
//! (`Host`) and translates `http` and `model` steps into fixture requests.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{json, Map, Value};

use crate::case::{Given, HttpWhen, ModelWhen, When, Where, FIXTURE_SPEC_VERSION};
use crate::host::{Handshake, Host, HostError, StateNeeds};

/// Default per-step socket/request timeout from CONFORMANCE.md section 5.4.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);

const FORM_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'*')
    .remove(b'-')
    .remove(b'.')
    .remove(b'_');

const STATE_CHECKS: [(StateNeeds, &str, &str, bool); 5] = [
    (StateNeeds::MAIL, "mail", "/__conformance/mail", true),
    (StateNeeds::JOBS, "jobs", "/__conformance/jobs", false),
    (StateNeeds::TRACE, "trace", "/__conformance/trace", true),
    (StateNeeds::AUDIT, "audit", "/__conformance/audit", true),
    (StateNeeds::FLAGS, "flags", "/__conformance/flags", true),
];

/// The iron fixture adapter.
pub struct IronHost {
    base: BaseUrl,
    _child: Option<ChildGuard>,
    timeout: Duration,
    jars: BTreeMap<String, CookieJar>,
}

struct BaseUrl {
    host: String,
    port: u16,
    base_path: String,
}

impl BaseUrl {
    fn parse(url: &str) -> Result<Self, HostError> {
        let trimmed = url.trim();
        let rest = trimmed.strip_prefix("http://").ok_or_else(|| {
            HostError::setup(format!(
                "unsupported fixture URL `{url}` (only http:// fixtures are supported)"
            ))
        })?;
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, ""),
        };
        if authority.is_empty() {
            return Err(HostError::setup(format!("fixture URL `{url}` has no host")));
        }
        let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
            let Some(end) = bracketed.find(']') else {
                return Err(HostError::setup(format!(
                    "fixture URL `{url}` has an invalid host"
                )));
            };
            let host = &bracketed[..end];
            let remainder = &bracketed[end + 1..];
            let port = if let Some(port_text) = remainder.strip_prefix(':') {
                port_text.parse::<u16>().map_err(|_| {
                    HostError::setup(format!("fixture URL `{url}` has an invalid port"))
                })?
            } else if remainder.is_empty() {
                80
            } else {
                return Err(HostError::setup(format!(
                    "fixture URL `{url}` has an invalid host"
                )));
            };
            (format!("[{host}]"), port)
        } else if let Some((host, port_text)) = authority.rsplit_once(':') {
            let port = port_text.parse::<u16>().map_err(|_| {
                HostError::setup(format!("fixture URL `{url}` has an invalid port"))
            })?;
            (host.to_string(), port)
        } else {
            (authority.to_string(), 80)
        };
        if host.is_empty() {
            return Err(HostError::setup(format!("fixture URL `{url}` has no host")));
        }
        let base_path = path.trim_end_matches('/').to_string();
        Ok(BaseUrl {
            host,
            port,
            base_path,
        })
    }

    fn resolve_all(&self) -> Result<Vec<SocketAddr>, HostError> {
        let host = self.host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(ip, self.port)]);
        }
        let addresses: Vec<SocketAddr> = (host, self.port)
            .to_socket_addrs()
            .map_err(|error| {
                HostError::setup(format!("could not resolve fixture host `{host}`: {error}"))
            })?
            .collect();
        if addresses.is_empty() {
            return Err(HostError::setup(format!(
                "fixture host `{host}` resolved to no address"
            )));
        }
        Ok(addresses)
    }

    fn target(&self, path: &str) -> String {
        if self.base_path.is_empty() {
            path.to_string()
        } else if path.starts_with('/') {
            format!("{}{}", self.base_path, path)
        } else {
            format!("{}/{}", self.base_path, path)
        }
    }
}

struct ChildGuard {
    child: Child,
}

impl ChildGuard {
    fn kill_and_wait(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            // A fixture spawned through a command like `cargo run` has a
            // grandchild process; kill the whole tree on drop.
            let _ = Command::new("taskkill")
                .args(["/PID", &self.child.id().to_string(), "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        self.kill_and_wait();
    }
}

impl IronHost {
    /// Connect to a fixture URL or spawn a fixture command.
    ///
    /// A value starting with `http://` or `https://` is a URL. Anything else
    /// is a command line; leading `NAME=VALUE` tokens set environment for the
    /// child, and `CONFORMANCE=1` is supplied when the command does not set it.
    pub fn connect(fixture: &str, timeout: Duration) -> Result<Self, HostError> {
        let trimmed = fixture.trim();
        if trimmed.is_empty() {
            return Err(HostError::setup("fixture URL or command must not be empty"));
        }
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let base = BaseUrl::parse(trimmed)?;
            return Ok(IronHost {
                base,
                _child: None,
                timeout,
                jars: BTreeMap::new(),
            });
        }
        let (base, child) = spawn_fixture(trimmed)?;
        Ok(IronHost {
            base,
            _child: Some(child),
            timeout,
            jars: BTreeMap::new(),
        })
    }

    /// Connect with the default 10 second step timeout.
    pub fn with_default_timeout(fixture: &str) -> Result<Self, HostError> {
        IronHost::connect(fixture, DEFAULT_TIMEOUT)
    }

    fn setup_request(&self, path: &str, body: Option<&Value>) -> Result<Value, HostError> {
        let bytes = match body {
            Some(value) => serde_json::to_vec(value)
                .map_err(|error| HostError::setup(format!("could not encode request: {error}")))?,
            None => Vec::new(),
        };
        let headers = if body.is_some() {
            vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("Accept".to_string(), "application/json".to_string()),
            ]
        } else {
            vec![("Accept".to_string(), "application/json".to_string())]
        };
        let response = self
            .send_raw("POST", path, &headers, &bytes)
            .map_err(|error| HostError::setup(format!("POST {path}: {}", error.message)))?;
        if response.status != 200 {
            let text = String::from_utf8_lossy(&response.body);
            return Err(HostError::setup(format!(
                "POST {path} returned status {}: {}",
                response.status,
                text.trim()
            )));
        }
        if response.body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&response.body).map_err(|error| {
            HostError::setup(format!("POST {path} returned invalid JSON: {error}"))
        })
    }

    fn send_raw(
        &self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<RawResponse, HostError> {
        let addresses = self.base.resolve_all()?;
        let mut last_error: Option<std::io::Error> = None;
        let mut stream = None;
        for address in &addresses {
            match TcpStream::connect_timeout(address, self.timeout) {
                Ok(connected) => {
                    stream = Some(connected);
                    break;
                }
                Err(error) => last_error = Some(error),
            }
        }
        let mut stream = match stream {
            Some(stream) => stream,
            None => {
                let error = last_error.unwrap_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, "no address")
                });
                return Err(map_io(
                    error,
                    self.timeout,
                    &format!("connect to {}", self.base.host),
                ));
            }
        };
        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(|error| map_io(error, self.timeout, "set read timeout"))?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(|error| map_io(error, self.timeout, "set write timeout"))?;

        let mut request_headers: Vec<(String, String)> = Vec::new();
        let mut has_host = false;
        let mut has_connection = false;
        for (name, value) in headers {
            if name.contains('\r')
                || name.contains('\n')
                || value.contains('\r')
                || value.contains('\n')
            {
                return Err(HostError::other("request header contains a line break"));
            }
            let lower = name.to_ascii_lowercase();
            if lower == "content-length" || lower == "transfer-encoding" {
                continue;
            }
            if lower == "host" {
                has_host = true;
            }
            if lower == "connection" {
                has_connection = true;
            }
            request_headers.push((name.clone(), value.clone()));
        }
        if !has_host {
            request_headers.push((
                "Host".to_string(),
                format!("{}:{}", self.base.host, self.base.port),
            ));
        }
        if !has_connection {
            request_headers.push(("Connection".to_string(), "close".to_string()));
        }
        request_headers.push(("Content-Length".to_string(), body.len().to_string()));

        let target = self.base.target(path);
        let mut request = format!("{} {} HTTP/1.1\r\n", method.to_ascii_uppercase(), target);
        for (name, value) in &request_headers {
            request.push_str(name);
            request.push_str(": ");
            request.push_str(value);
            request.push_str("\r\n");
        }
        request.push_str("\r\n");
        stream
            .write_all(request.as_bytes())
            .map_err(|error| map_io(error, self.timeout, &format!("write {method} {path}")))?;
        if !body.is_empty() {
            stream.write_all(body).map_err(|error| {
                map_io(error, self.timeout, &format!("write {method} {path} body"))
            })?;
        }
        stream
            .flush()
            .map_err(|error| map_io(error, self.timeout, &format!("flush {method} {path}")))?;

        let mut bytes = Vec::new();
        stream
            .read_to_end(&mut bytes)
            .map_err(|error| map_io(error, self.timeout, &format!("read {method} {path}")))?;
        parse_http_response(&bytes, method)
    }

    fn fetch_state(&self, path: &str) -> Result<Value, HostError> {
        let headers = vec![("Accept".to_string(), "application/json".to_string())];
        let response = self.send_raw("GET", path, &headers, &[])?;
        if response.status != 200 {
            return Err(HostError::other(format!(
                "GET {path} returned status {}",
                response.status
            )));
        }
        serde_json::from_slice(&response.body)
            .map_err(|error| HostError::other(format!("GET {path} returned invalid JSON: {error}")))
    }

    fn attach_state(&self, actual: &mut Value, jar_name: &str, needs: StateNeeds) {
        let Some(object) = actual.as_object_mut() else {
            return;
        };
        let cookies = self
            .jars
            .get(jar_name)
            .map(CookieJar::snapshot)
            .unwrap_or_else(|| Value::Object(Map::new()));
        object.insert("cookies".to_string(), cookies);
        for (flag, name, path, expect_array) in STATE_CHECKS {
            if !needs.contains(flag) {
                continue;
            }
            let Ok(value) = self.fetch_state(path) else {
                continue;
            };
            let matches_type = if expect_array {
                value.is_array()
            } else {
                value.is_object()
            };
            if matches_type {
                object.insert(name.to_string(), value);
            }
        }
    }

    fn execute_http(&mut self, request: &HttpWhen, needs: StateNeeds) -> Result<Value, HostError> {
        let mut headers: Vec<(String, String)> = request
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let mut body = Vec::new();
        if let Some(json_value) = &request.json {
            body = serde_json::to_vec(json_value).map_err(|error| {
                HostError::other(format!("could not encode JSON body: {error}"))
            })?;
            if !has_header(&headers, "content-type") {
                headers.push(("Content-Type".to_string(), "application/json".to_string()));
            }
        } else if !request.form.is_empty() {
            body = encode_form(&request.form).into_bytes();
            if !has_header(&headers, "content-type") {
                headers.push((
                    "Content-Type".to_string(),
                    "application/x-www-form-urlencoded".to_string(),
                ));
            }
        } else if let Some(raw) = &request.body {
            body = raw.as_bytes().to_vec();
        }

        let jar_name = request
            .cookies
            .clone()
            .unwrap_or_else(|| "default".to_string());
        let jar_cookie = self.jars.get(&jar_name).and_then(CookieJar::header_value);
        let explicit_cookie = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("cookie"))
            .map(|(_, value)| value.clone());
        let cookie = match (jar_cookie, explicit_cookie) {
            (Some(from_jar), Some(from_header)) if !from_header.is_empty() => {
                Some(format!("{from_jar}; {from_header}"))
            }
            (Some(from_jar), _) => Some(from_jar),
            (None, Some(from_header)) if !from_header.is_empty() => Some(from_header),
            (None, _) => None,
        };
        if let Some(cookie) = cookie {
            headers.retain(|(name, _)| !name.eq_ignore_ascii_case("cookie"));
            headers.push(("Cookie".to_string(), cookie));
        }

        let response = self.send_raw(&request.method, &request.path, &headers, &body)?;

        let jar = self.jars.entry(jar_name.clone()).or_default();
        for (name, value) in &response.headers {
            if name == "set-cookie" {
                jar.apply_set_cookie(value);
            }
        }

        let headers_value = response_headers_json(&response.headers);
        let body_value = response_body_json(&response.body);
        let mut actual = json!({
            "status": response.status,
            "headers": headers_value,
            "body": body_value
        });
        self.attach_state(&mut actual, &jar_name, needs);
        Ok(actual)
    }

    fn execute_model(
        &mut self,
        request: &ModelWhen,
        needs: StateNeeds,
    ) -> Result<Value, HostError> {
        let payload = model_request_json(request);
        let bytes = serde_json::to_vec(&payload).map_err(|error| {
            HostError::other(format!("could not encode model request: {error}"))
        })?;
        let headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Accept".to_string(), "application/json".to_string()),
        ];
        let response = self.send_raw("POST", "/__conformance/model", &headers, &bytes)?;
        if response.status != 200 {
            let text = String::from_utf8_lossy(&response.body);
            return Err(HostError::other(format!(
                "model endpoint returned status {}: {}",
                response.status,
                text.trim()
            )));
        }
        let mut actual: Value = serde_json::from_slice(&response.body).map_err(|error| {
            HostError::other(format!("model endpoint returned invalid JSON: {error}"))
        })?;
        self.attach_state(&mut actual, "default", needs);
        Ok(actual)
    }
}

impl Host for IronHost {
    fn handshake(&mut self) -> Result<Handshake, HostError> {
        let headers = vec![("Accept".to_string(), "application/json".to_string())];
        let response = self.send_raw("GET", "/__conformance/ready", &headers, &[])?;
        if response.status != 200 {
            return Err(HostError::setup(format!(
                "GET /__conformance/ready returned status {}",
                response.status
            )));
        }
        let value: Value = serde_json::from_slice(&response.body).map_err(|error| {
            HostError::setup(format!("ready response is not valid JSON: {error}"))
        })?;
        let object = value
            .as_object()
            .ok_or_else(|| HostError::setup("ready response must be a JSON object"))?;
        let fixture_spec = required_u32(object, "fixture_spec")?;
        let protocol_version = required_u32(object, "protocol_version")?;
        if protocol_version != 1 {
            return Err(HostError::setup(format!(
                "fixture protocol version {protocol_version} is not supported (expected 1)"
            )));
        }
        let host = required_string(object, "host")?;
        let host_version = required_string(object, "host_version")?;
        let capabilities_value = object
            .get("capabilities")
            .ok_or_else(|| HostError::setup("ready response is missing `capabilities`"))?;
        let capabilities_array = capabilities_value
            .as_array()
            .ok_or_else(|| HostError::setup("ready response `capabilities` must be an array"))?;
        let mut capabilities = Vec::with_capacity(capabilities_array.len());
        for capability in capabilities_array {
            capabilities.push(
                capability
                    .as_str()
                    .ok_or_else(|| {
                        HostError::setup("ready response `capabilities` entries must be strings")
                    })?
                    .to_string(),
            );
        }
        let seed = object
            .get("seed")
            .cloned()
            .ok_or_else(|| HostError::setup("ready response is missing `seed`"))?;
        Ok(Handshake {
            fixture_spec,
            host,
            host_version,
            protocol_version,
            capabilities,
            seed: Some(seed),
        })
    }

    fn reset(&mut self) -> Result<(), HostError> {
        self.jars.clear();
        self.setup_request("/__conformance/reset", Some(&json!({})))?;
        self.jars.clear();
        Ok(())
    }

    fn set_clock(&mut self, at: &str) -> Result<(), HostError> {
        self.setup_request("/__conformance/clock", Some(&json!({ "at": at })))?;
        Ok(())
    }

    fn advance_clock(&mut self, seconds: u64) -> Result<(), HostError> {
        self.setup_request("/__conformance/clock", Some(&json!({ "advance": seconds })))?;
        Ok(())
    }

    fn apply_given(&mut self, given: &Given) -> Result<(), HostError> {
        let records: Map<String, Value> = given
            .records
            .iter()
            .map(|(table, rows)| (table.clone(), Value::Array(rows.clone())))
            .collect();
        let payload = json!({
            "replace": given.replace,
            "records": Value::Object(records)
        });
        self.setup_request("/__conformance/given", Some(&payload))?;
        Ok(())
    }

    fn execute(&mut self, when: &When) -> Result<Value, HostError> {
        self.execute_with_state(when, StateNeeds::ALL)
    }

    fn execute_with_state(&mut self, when: &When, needs: StateNeeds) -> Result<Value, HostError> {
        match when {
            When::Http(request) => self.execute_http(request, needs),
            When::Model(request) => self.execute_model(request, needs),
        }
    }
}

struct RawResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn parse_http_response(bytes: &[u8], method: &str) -> Result<RawResponse, HostError> {
    let split = find_bytes(bytes, b"\r\n\r\n")
        .ok_or_else(|| HostError::other("fixture returned an incomplete HTTP response"))?;
    let head = String::from_utf8_lossy(&bytes[..split]);
    let body = &bytes[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|text| text.parse::<u16>().ok())
        .ok_or_else(|| HostError::other(format!("invalid HTTP status line `{status_line}`")))?;

    let mut headers = Vec::new();
    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_string();
        if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
        if name == "content-length" {
            content_length = value.parse::<usize>().ok();
        }
        headers.push((name, value));
    }

    let decoded = if method.eq_ignore_ascii_case("HEAD") {
        Vec::new()
    } else if chunked {
        decode_chunked(body).map_err(HostError::other)?
    } else if let Some(length) = content_length {
        if body.len() < length {
            return Err(HostError::other("truncated HTTP response body"));
        }
        body[..length].to_vec()
    } else {
        body.to_vec()
    };
    Ok(RawResponse {
        status,
        headers,
        body: decoded,
    })
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    loop {
        let line_end = find_bytes(data, b"\r\n")
            .ok_or_else(|| "chunked response is missing a size line".to_string())?;
        let size_line = String::from_utf8_lossy(&data[..line_end]);
        let size_text = size_line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| format!("invalid chunk size `{size_text}`"))?;
        data = &data[line_end + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size + 2 {
            return Err("truncated chunked response".to_string());
        }
        output.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
    Ok(output)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn map_io(error: io::Error, timeout: Duration, context: &str) -> HostError {
    if matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        HostError::timeout(format!("{context} timed out after {}s", timeout.as_secs()))
    } else {
        HostError::other(format!("{context}: {error}"))
    }
}

fn response_headers_json(headers: &[(String, String)]) -> Value {
    let mut map = Map::new();
    for (name, value) in headers {
        let key = name.to_ascii_lowercase();
        match map.get_mut(&key) {
            Some(Value::String(existing)) => {
                existing.push_str(", ");
                existing.push_str(value);
            }
            _ => {
                map.insert(key, Value::String(value.clone()));
            }
        }
    }
    Value::Object(map)
}

fn response_body_json(bytes: &[u8]) -> Value {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut body = Map::new();
    if let Ok(json_value) = serde_json::from_slice::<Value>(bytes) {
        body.insert("json".to_string(), json_value);
    }
    body.insert("text".to_string(), Value::String(text));
    Value::Object(body)
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
    headers
        .iter()
        .any(|(header_name, _)| header_name.eq_ignore_ascii_case(name))
}

fn encode_form(form: &BTreeMap<String, String>) -> String {
    form.iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                utf8_percent_encode(key, FORM_ENCODE_SET),
                utf8_percent_encode(value, FORM_ENCODE_SET)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn where_to_json(condition: &Where) -> Value {
    match condition {
        Where::Field { name, value } => {
            let mut map = Map::new();
            map.insert(name.clone(), value.clone());
            Value::Object(map)
        }
        Where::And(items) => json!({ "and": items.iter().map(where_to_json).collect::<Vec<_>>() }),
        Where::Or(items) => json!({ "or": items.iter().map(where_to_json).collect::<Vec<_>>() }),
        Where::Not(inner) => json!({ "not": where_to_json(inner) }),
    }
}

fn model_request_json(request: &ModelWhen) -> Value {
    let mut map = Map::new();
    map.insert("kind".to_string(), json!("model"));
    map.insert("op".to_string(), json!(request.op.as_str()));
    if let Some(model) = &request.model {
        map.insert("model".to_string(), json!(model));
    }
    if let Some(id) = &request.id {
        map.insert("id".to_string(), id.clone());
    }
    if let Some(name) = &request.name {
        map.insert("name".to_string(), json!(name));
    }
    if let Some(attributes) = &request.attributes {
        map.insert("attributes".to_string(), Value::Object(attributes.clone()));
    }
    if let Some(condition) = &request.r#where {
        map.insert("where".to_string(), where_to_json(condition));
    }
    if let Some(order) = &request.order {
        map.insert("order".to_string(), order.clone());
    }
    if let Some(limit) = request.limit {
        map.insert("limit".to_string(), json!(limit));
    }
    if let Some(offset) = request.offset {
        map.insert("offset".to_string(), json!(offset));
    }
    if let Some(statement) = &request.statement {
        map.insert("statement".to_string(), json!(statement));
    }
    if let Some(binds) = &request.binds {
        map.insert("binds".to_string(), Value::Array(binds.clone()));
    }
    Value::Object(map)
}

fn required_u32(object: &Map<String, Value>, key: &str) -> Result<u32, HostError> {
    let value = object
        .get(key)
        .ok_or_else(|| HostError::setup(format!("ready response is missing `{key}`")))?;
    let number = value
        .as_u64()
        .ok_or_else(|| HostError::setup(format!("ready response `{key}` must be an integer")))?;
    u32::try_from(number)
        .map_err(|_| HostError::setup(format!("ready response `{key}` is out of range")))
}

fn required_string(object: &Map<String, Value>, key: &str) -> Result<String, HostError> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| HostError::setup(format!("ready response `{key}` must be a string")))
}

fn split_command(input: &str) -> Result<Vec<String>, HostError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;
    let mut chars = input.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '\'' if !in_double => {
                in_single = !in_single;
                has_token = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                has_token = true;
            }
            '\\' if !in_single => {
                if let Some(&next) = chars.peek() {
                    if next.is_whitespace() || next == '"' || next == '\'' || next == '\\' {
                        current.push(next);
                        chars.next();
                    } else {
                        current.push('\\');
                    }
                } else {
                    current.push('\\');
                }
                has_token = true;
            }
            whitespace if whitespace.is_whitespace() && !in_single && !in_double => {
                if has_token || !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            other => {
                current.push(other);
                has_token = true;
            }
        }
    }
    if in_single || in_double {
        return Err(HostError::setup("unterminated quote in fixture command"));
    }
    if has_token || !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}

fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn spawn_fixture(command_line: &str) -> Result<(BaseUrl, ChildGuard), HostError> {
    let tokens = split_command(command_line)?;
    if tokens.is_empty() {
        return Err(HostError::setup("fixture command is empty"));
    }
    let mut envs: Vec<(String, String)> = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        if let Some((name, value)) = token.split_once('=') {
            if is_env_name(name) {
                envs.push((name.to_string(), value.to_string()));
                index += 1;
                continue;
            }
        }
        break;
    }
    let Some(program) = tokens.get(index) else {
        return Err(HostError::setup("fixture command has no program"));
    };
    let mut command = Command::new(program);
    command
        .args(&tokens[index + 1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let has_conformance = envs.iter().any(|(name, _)| name == "CONFORMANCE");
    for (name, value) in envs {
        command.env(name, value);
    }
    if !has_conformance {
        command.env("CONFORMANCE", "1");
    }
    let mut child = command.spawn().map_err(|error| {
        HostError::setup(format!("could not spawn fixture `{program}`: {error}"))
    })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| HostError::setup("fixture stdout was not piped"))?;
    let guard = ChildGuard { child };

    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let result = reader.read_line(&mut line);
        let _ = sender.send(result.map(|_| line));
    });
    let line = match receiver.recv_timeout(STARTUP_TIMEOUT) {
        Ok(Ok(line)) => line,
        Ok(Err(error)) => {
            return Err(HostError::setup(format!(
                "could not read fixture startup line: {error}"
            )));
        }
        Err(_) => {
            return Err(HostError::setup(format!(
                "fixture did not print a startup line within {:?}",
                STARTUP_TIMEOUT
            )));
        }
    };
    let line = line.trim();
    if line.is_empty() {
        return Err(HostError::setup(
            "fixture exited before printing a startup line",
        ));
    }
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let url = tokens
        .iter()
        .find(|token| token.starts_with("http://"))
        .ok_or_else(|| HostError::setup(format!("startup line has no http:// URL: {line:?}")))?;
    let base = BaseUrl::parse(url)?;
    let spec_token = tokens
        .iter()
        .find_map(|token| token.strip_prefix("fixture_spec="))
        .ok_or_else(|| {
            HostError::setup(format!(
                "startup line has no fixture_spec=<n> token: {line:?}"
            ))
        })?;
    let reported_spec: u32 = spec_token.parse().map_err(|_| {
        HostError::setup(format!(
            "startup line has an invalid fixture_spec: {line:?}"
        ))
    })?;
    if reported_spec != FIXTURE_SPEC_VERSION {
        return Err(HostError::setup(format!(
            "fixture startup reported spec {reported_spec}, expected {FIXTURE_SPEC_VERSION}"
        )));
    }
    Ok((base, guard))
}

#[derive(Default, Clone)]
struct CookieJar {
    cookies: BTreeMap<String, StoredCookie>,
}

#[derive(Clone)]
struct StoredCookie {
    value: String,
    http_only: bool,
    secure: bool,
}

impl CookieJar {
    fn header_value(&self) -> Option<String> {
        if self.cookies.is_empty() {
            return None;
        }
        Some(
            self.cookies
                .iter()
                .map(|(name, cookie)| format!("{name}={}", cookie.value))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }

    fn apply_set_cookie(&mut self, header: &str) {
        let mut parts = header.split(';');
        let Some(first) = parts.next() else {
            return;
        };
        let first = first.trim();
        let Some((name, value)) = first.split_once('=') else {
            return;
        };
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let mut cookie = StoredCookie {
            value: value.trim().to_string(),
            http_only: false,
            secure: false,
        };
        let mut expired = cookie.value.is_empty();
        for attribute in parts {
            let attribute = attribute.trim();
            if attribute.is_empty() {
                continue;
            }
            if attribute.eq_ignore_ascii_case("httponly") {
                cookie.http_only = true;
                continue;
            }
            if attribute.eq_ignore_ascii_case("secure") {
                cookie.secure = true;
                continue;
            }
            if let Some((key, value)) = attribute.split_once('=') {
                let key = key.trim();
                let value = value.trim();
                if key.eq_ignore_ascii_case("max-age") {
                    if value.parse::<i64>().is_ok_and(|seconds| seconds <= 0) {
                        expired = true;
                    }
                } else if key.eq_ignore_ascii_case("expires")
                    && (value.contains("1970") || value.contains("1969"))
                {
                    expired = true;
                }
            }
        }
        if expired {
            self.cookies.remove(name);
        } else {
            self.cookies.insert(name.to_string(), cookie);
        }
    }

    fn snapshot(&self) -> Value {
        let mut map = Map::new();
        for (name, cookie) in &self.cookies {
            let mut object = Map::new();
            object.insert("value".to_string(), Value::String(cookie.value.clone()));
            object.insert("http_only".to_string(), Value::Bool(cookie.http_only));
            if cookie.secure {
                object.insert("secure".to_string(), Value::Bool(true));
            }
            map.insert(name.clone(), Value::Object(object));
        }
        Value::Object(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn serve_state_requests(
        count: usize,
        paths: Arc<Mutex<Vec<String>>>,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for _ in 0..count {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = Vec::new();
                let mut chunk = [0_u8; 1024];
                while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut chunk).unwrap();
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                }
                let request = String::from_utf8_lossy(&buffer);
                let path = request
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                paths.lock().unwrap().push(path.clone());
                let body = match path.as_str() {
                    "/posts" => r#"{"id":1}"#,
                    "/__conformance/jobs" => r#"{"enqueued":[],"performed":[]}"#,
                    _ => "[]",
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });
        (format!("http://{address}"), handle)
    }

    fn get_posts_when() -> When {
        When::Http(HttpWhen {
            method: "GET".to_string(),
            path: "/posts".to_string(),
            headers: BTreeMap::new(),
            form: BTreeMap::new(),
            json: None,
            body: None,
            cookies: None,
        })
    }

    #[test]
    fn selective_execute_fetches_only_requested_state_and_execute_keeps_all() {
        let paths = Arc::new(Mutex::new(Vec::new()));
        let (url, server) = serve_state_requests(3, paths.clone());
        let mut host = IronHost::connect(&url, Duration::from_secs(5)).unwrap();
        let actual = host
            .execute_with_state(&get_posts_when(), StateNeeds::MAIL.union(StateNeeds::AUDIT))
            .unwrap();
        assert_eq!(actual["mail"], json!([]));
        assert_eq!(actual["audit"], json!([]));
        assert!(actual["cookies"].is_object());
        assert!(actual.get("jobs").is_none());
        assert!(actual.get("trace").is_none());
        assert!(actual.get("flags").is_none());
        assert_eq!(
            *paths.lock().unwrap(),
            vec!["/posts", "/__conformance/mail", "/__conformance/audit"]
        );
        server.join().unwrap();

        let paths = Arc::new(Mutex::new(Vec::new()));
        let (url, server) = serve_state_requests(6, paths.clone());
        let mut host = IronHost::connect(&url, Duration::from_secs(5)).unwrap();
        let actual = host.execute(&get_posts_when()).unwrap();
        for key in ["mail", "jobs", "trace", "audit", "flags", "cookies"] {
            assert!(actual.get(key).is_some(), "missing state key `{key}`");
        }
        assert_eq!(paths.lock().unwrap()[0], "/posts");
        for path in [
            "/__conformance/mail",
            "/__conformance/jobs",
            "/__conformance/trace",
            "/__conformance/audit",
            "/__conformance/flags",
        ] {
            assert!(paths.lock().unwrap().iter().any(|seen| seen == path));
        }
        server.join().unwrap();
    }

    #[test]
    fn splits_commands_with_quotes_and_environment_assignments() {
        let tokens = split_command("CONFORMANCE=1 \"/tmp/my fixture\" --port 0").unwrap();
        assert_eq!(
            tokens,
            vec!["CONFORMANCE=1", "/tmp/my fixture", "--port", "0"]
        );
        assert_eq!(split_command("'a b' c").unwrap(), vec!["a b", "c"]);
        assert!(split_command("\"unterminated").is_err());
        assert!(is_env_name("CONFORMANCE"));
        assert!(!is_env_name("--port=0"));
    }

    #[test]
    fn parses_fixture_urls_and_targets() {
        let base = BaseUrl::parse("http://127.0.0.1:4123/").unwrap();
        assert_eq!(base.host, "127.0.0.1");
        assert_eq!(base.port, 4123);
        assert_eq!(base.target("/posts"), "/posts");
        assert!(BaseUrl::parse("https://example.test").is_err());
        let prefixed = BaseUrl::parse("http://127.0.0.1:4123/api").unwrap();
        assert_eq!(prefixed.target("/posts"), "/api/posts");
    }

    #[test]
    fn decodes_chunked_and_content_length_responses() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhelloextra";
        let parsed = parse_http_response(response, "GET").unwrap();
        assert_eq!(parsed.status, 200);
        assert_eq!(parsed.body, b"hello");
        let chunked =
            b"HTTP/1.1 201 Created\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n";
        let parsed = parse_http_response(chunked, "POST").unwrap();
        assert_eq!(parsed.status, 201);
        assert_eq!(parsed.body, b"hello");
    }

    #[test]
    fn cookie_jar_sends_and_expires_cookies() {
        let mut jar = CookieJar::default();
        jar.apply_set_cookie("conformance_session=abc; Path=/; HttpOnly; SameSite=Lax");
        assert_eq!(
            jar.header_value().as_deref(),
            Some("conformance_session=abc")
        );
        assert_eq!(
            jar.snapshot(),
            json!({ "conformance_session": { "value": "abc", "http_only": true } })
        );
        jar.apply_set_cookie("conformance_session=; Path=/; Max-Age=0; HttpOnly");
        assert_eq!(jar.header_value(), None);
        assert_eq!(jar.snapshot(), json!({}));
    }

    #[test]
    fn form_encoding_is_deterministic_and_percent_safe() {
        let mut form = BTreeMap::new();
        form.insert("email".to_string(), "ada@example.com".to_string());
        form.insert("password".to_string(), "two words".to_string());
        assert_eq!(
            encode_form(&form),
            "email=ada%40example.com&password=two%20words"
        );
    }

    #[test]
    fn model_request_rebuilds_json_from_parsed_case_types() {
        let request = ModelWhen {
            op: crate::case::ModelOp::Association,
            model: Some("Post".to_string()),
            id: Some(json!(10)),
            name: Some("tags".to_string()),
            attributes: None,
            r#where: Some(Where::And(vec![Where::Field {
                name: "id".to_string(),
                value: json!(10),
            }])),
            order: Some(json!(["-id"])),
            limit: None,
            offset: None,
            statement: None,
            binds: None,
        };
        let value = model_request_json(&request);
        assert_eq!(value["kind"], "model");
        assert_eq!(value["op"], "association");
        assert_eq!(value["where"]["and"][0]["id"], 10);
        assert_eq!(value["order"][0], "-id");
    }
}
