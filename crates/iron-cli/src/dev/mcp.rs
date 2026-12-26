//! Read-only MCP bridge for `iron dev`.
//!
//! `iron dev` starts a small Model Context Protocol server on its own
//! **loopback-only** listener (`127.0.0.1`). It never reuses the application's
//! public bind address, so `HOST=0.0.0.0` does not expose it. The bridge has no
//! write tool and no shell tool: every tool reads the live dev state, the
//! request trace ring, or the static route table.
//!
//! ## Endpoint and discovery
//!
//! `iron dev` prints one line when the bridge is ready:
//!
//! ```text
//! MCP (read-only): http://127.0.0.1:3001/mcp
//! ```
//!
//! The port is `IRON_MCP_PORT` when that variable is a valid port, otherwise
//! the public dev port + 1 (for example `3001` beside `3000`). If the preferred
//! port is busy, the bridge falls back to an unused loopback port and prints
//! the real URL. `POST /mcp` and `POST /_iron/mcp` are the same JSON-RPC 2.0
//! endpoint. `GET /health` reports `ok`, `service`, `readOnly` and the tool
//! names. `GET` on the MCP paths returns `405` because this bridge offers no
//! server-initiated SSE stream. Requests with a non-loopback `Host` header are
//! refused with `403`.
//!
//! The transport is stateless JSON-RPC 2.0 over HTTP `POST` with
//! `Content-Type: application/json` (the MCP Streamable HTTP shape, JSON
//! responses only). Notifications such as `notifications/initialized` receive
//! `202 Accepted` with an empty body. JSON-RPC batches are accepted.
//!
//! ## Protocol methods
//!
//! | Method | Result |
//! |---|---|
//! | `initialize` | `protocolVersion`, `capabilities.tools.listChanged = false`, `serverInfo {name, version}`, `instructions` |
//! | `ping` | `{}` |
//! | `tools/list` | `{ "tools": [Tool, ...] }` |
//! | `tools/call` | `{ "content": [{"type":"text","text":"<JSON>"}], "structuredContent": <JSON>, "isError": bool }` |
//!
//! Tool arguments are validated against the advertised input schemas. Missing,
//! unknown or wrongly typed arguments and unknown tools return JSON-RPC error
//! `-32602`; malformed JSON returns `-32700`; an unknown method returns
//! `-32601`. Domain failures (no trace yet, trace endpoint unreachable, routes
//! source unreadable) are tool results with `isError: true` and a JSON body:
//!
//! ```json
//! { "error": "trace_not_found", "message": "no trace found at ..." }
//! ```
//!
//! ## Tools and JSON shapes
//!
//! Every tool definition carries
//! `annotations: { "readOnlyHint": true, "destructiveHint": false,
//! "idempotentHint": true, "openWorldHint": false }`.
//!
//! ### `get_reload_status`
//!
//! Arguments: none (`{}`). Returns the same object as
//! `GET /__hotreload/status`:
//!
//! ```json
//! {
//!   "generation": 3,
//!   "building": false,
//!   "error": null,
//!   "runtime_error": null,
//!   "last_build_ms": 182,
//!   "mode": "reload",
//!   "change": "build"
//! }
//! ```
//!
//! `mode` is `"reload"` or `"styles"`. `change` is `"build"`, `"asset"`,
//! `"markup"` or `"style"`. A status handle is tracked even when `iron dev`
//! runs without `--refresh`, so the tool reports builds in both modes; the
//! browser-refresh fields are the same when `--refresh` is on.
//!
//! ### `get_errors`
//!
//! Arguments: none (`{}`). Returns the current build and runtime errors:
//!
//! ```json
//! {
//!   "generation": 3,
//!   "building": false,
//!   "errors": [
//!     { "kind": "build", "message": "error[E0425]: ..." },
//!     { "kind": "runtime", "message": "Panic in thread 'main' at ..." }
//!   ]
//! }
//! ```
//!
//! `errors` is `[]` when the generation is healthy. A build error has
//! `kind: "build"`, a panic or failed request from the serving generation has
//! `kind: "runtime"`, and a refused core edit has `kind: "core"` with the
//! `Rust-only: ...` refusal text; more than one can be present at once. A core
//! refusal stays listed when a later build clears the dev build error.
//!
//! ### `get_core_state`
//!
//! Arguments: none (`{}`). Returns the core state kept by `iron dev` (see
//! `CORE_STUDIO.md`):
//!
//! ```json
//! {
//!   "revision": "13a449ecf83c",
//!   "serving": { "generation": 3, "revision": "13a449ecf83c", "in_sync": true },
//!   "canonical": { "path": "core/app.up", "sha256": "<64 hex>" },
//!   "views": [ { "path": "core/views/blog.rb", "language": "ruby" } ],
//!   "generated": [ "src/generated_core.rs", "src/routes.rs#iron:core" ],
//!   "concepts": {
//!     "models": [ { "model": "Post", "fields": [], "validation": [] } ],
//!     "resources": [ { "id": "route.posts", "segment": "posts", "path": "/posts", "controller": "PostsController", "model": "Post", "actions": [] } ],
//!     "controllers": [ { "controller": "PostsController", "model": "Post", "actions": [], "conditions": [] } ]
//!   },
//!   "last_sync": { "ok": true, "source": "core/views/blog.rb", "runtime_changed": true, "superseded_views": [] },
//!   "error": null
//! }
//! ```
//!
//! `revision` is the last good canonical tree; `serving.revision` is the tree
//! in the process that is actually serving; `in_sync` is true only when the
//! last core attempt succeeded and the serving process matches it. After a
//! refused edit `error` is `{ "kind": "core", "message": "Rust-only: ...",
//! "file": "...", "line": <number or null>, "hint": <string or null> }`
//! and the last good revision, concepts and serving state stay. Tool error:
//! `core_unavailable` when the app has no `core/` folder.
//!
//! ### `get_core_openapi`
//!
//! Arguments: none (`{}`). Returns the OpenAPI 3.1 document for the last good
//! `core/app.up` tree, with one path item per resource (`/<segment>` and
//! `/<segment>/{id}`), `limit` and `offset` query parameters, model schemas,
//! an `Error` schema, guard responses and validation constraints. It writes
//! nothing. Tool error: `core_unavailable` when the app has no `core/` folder
//! or no good core tree is loaded.
//!
//! ### `preview_core_edit`
//!
//! Arguments: `{ "language": "up" | "ruby" | "python" | "rust", "source": "..." }`.
//! Parses and validates the candidate source in memory without writing any
//! file. Result:
//!
//! ```json
//! {
//!   "ok": true,
//!   "revision": "13a449ecf83c",
//!   "sha256": "<64 hex>",
//!   "runtime_changed": true,
//!   "files_changed": [ "src/generated_core.rs" ],
//!   "concepts": { "models": [], "resources": [], "controllers": [] }
//! }
//! ```
//!
//! A candidate that is refused returns `{ "ok": false, "error": { "message":
//! "Rust-only: ...", "file": "candidate.rb", "line": <number or null>,
//! "hint": <string or null> } }` as a normal tool result. Tool error:
//! `core_unavailable` when the app has no `core/` folder.
//!
//! ### `get_request_trace`
//!
//! Arguments: optional `{ "request_id": "<id>" }`; without it the latest trace
//! is returned. The bridge performs a loopback `GET /_iron/trace` against the
//! current child generation and validates the response with the schema-1
//! trace decoder. The result is the trace document from `TRACE.md`:
//!
//! ```json
//! {
//!   "schema": 1,
//!   "request_id": "01J8Z3K4Q7",
//!   "method": "GET",
//!   "path": "/posts/10",
//!   "route": "/posts/:id",
//!   "started_at": "2026-12-14T10:00:00.000Z",
//!   "status": 200,
//!   "total_ms": 12.4,
//!   "events": [ { "id": 1, "parent": null, "phase": "route", "name": "match", "start_ms": 0.0, "duration_ms": 0.3, "data": {} } ]
//! }
//! ```
//!
//! Tool errors: `trace_not_found` (the app is up but the ring has no match),
//! `trace_unavailable` (the child is not answering, or its port is unknown),
//! `trace_malformed` (the endpoint returned an invalid document).
//!
//! ### `list_routes`
//!
//! Arguments: none (`{}`). Scans `src/routes.rs` with the same static route
//! reader as `iron routes` and `iron describe`, and returns:
//!
//! ```json
//! {
//!   "source": "src/routes.rs",
//!   "scan": "static",
//!   "count": 1,
//!   "routes": [
//!     { "controller": "PostsController", "helper": "posts", "method": "GET", "path": "/posts" }
//!   ]
//! }
//! ```
//!
//! Dynamic route construction is not visible to the static scan; this is the
//! same limit as `iron routes` and `iron describe`. Tool error:
//! `routes_unavailable` when the app root cannot be described.
//!
//! ### `check_route`
//!
//! Arguments: `{ "method": "GET", "path": "/posts/42" }` (both required).
//! Checks the method and path against the static route table. The method is
//! upper-cased, a query string or fragment is ignored, and a trailing slash is
//! normalized. `:param` segments match one non-empty path segment; `*` or
//! `*name` matches the remaining segments. The first matching route in source
//! order wins:
//!
//! ```json
//! {
//!   "matched": true,
//!   "method": "GET",
//!   "path": "/posts/42",
//!   "route": { "controller": "PostsController", "helper": "post", "method": "GET", "path": "/posts/:id" },
//!   "params": { "id": "42" },
//!   "reason": null
//! }
//! ```
//!
//! With no match, `matched` is `false`, `route` is `null`, `params` is `{}` and
//! `reason` is `"no route matches <METHOD> <path> in src/routes.rs"`. The check
//! is a static source scan, not a compiled router probe; a request to the app
//! is still the proof that the route serves. Tool error: `routes_unavailable`.
//!
//! ## Tests
//!
//! The tests below start this server on a real loopback TCP listener, use a
//! fake route table and a fake trace endpoint, and send real HTTP JSON-RPC
//! requests. They cover initialization, tool discovery, every tool, read-only
//! annotations, loopback host refusal, malformed requests, and the 405 surface.

use std::net::{Ipv4Addr, SocketAddr, TcpListener as StdTcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::Router;
use hotreload_axum::LiveReload;
use serde_json::{json, Map, Value};

/// The MCP JSON-RPC path on the loopback listener.
const MCP_PATH: &str = "/mcp";
/// An iron-style alias for the same endpoint.
const ALIAS_PATH: &str = "/_iron/mcp";
/// Read-only discovery endpoint.
const HEALTH_PATH: &str = "/health";
/// Largest JSON-RPC request body accepted.
const MAX_BODY_BYTES: usize = 256 * 1024;
/// Server name reported by `initialize`.
const SERVER_NAME: &str = "iron-dev-mcp";
/// Latest MCP protocol revision this stateless JSON transport implements.
const LATEST_PROTOCOL: &str = "2025-06-18";
/// Protocol revisions accepted and echoed during `initialize`.
const SUPPORTED_PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
/// Every tool name, in `tools/list` order.
const TOOL_NAMES: &[&str] = &[
    "get_reload_status",
    "get_errors",
    "get_core_state",
    "get_request_trace",
    "list_routes",
    "check_route",
    "get_core_openapi",
    "preview_core_edit",
];

/// The loopback-only MCP listener owned by this `iron dev` process.
///
/// Dropping the value signals the serving thread to stop and joins it.
pub(super) struct McpServer {
    address: SocketAddr,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl McpServer {
    /// Start the bridge on `127.0.0.1`.
    ///
    /// `preferred_port` is tried first; if it is busy (or zero), an unused
    /// loopback port is chosen instead. The bind address is always
    /// `127.0.0.1`, independent of the application's `HOST`.
    pub(super) fn start(
        root: PathBuf,
        status: LiveReload,
        trace_port: Arc<AtomicU16>,
        core: Arc<std::sync::Mutex<crate::core::CoreState>>,
        preferred_port: u16,
    ) -> Result<McpServer, String> {
        let listener = bind_loopback(preferred_port)?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("could not read the MCP bridge address: {error}"))?;
        if preferred_port != 0 && address.port() != preferred_port {
            eprintln!(
                "iron dev: MCP port {preferred_port} is busy; using 127.0.0.1:{} instead",
                address.port()
            );
        }
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("could not prepare the MCP bridge listener: {error}"))?;
        let state = McpState {
            root,
            status,
            trace_port,
            core,
        };
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("iron-dev-mcp".to_string())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        eprintln!("iron dev MCP bridge could not start its runtime: {error}");
                        return;
                    }
                };
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(listener) => listener,
                        Err(error) => {
                            eprintln!("iron dev MCP listener failed: {error}");
                            return;
                        }
                    };
                    let app = router(state);
                    if let Err(error) = axum::serve(listener, app)
                        .with_graceful_shutdown(async move {
                            let _ = shutdown_rx.await;
                        })
                        .await
                    {
                        eprintln!("iron dev MCP bridge stopped: {error}");
                    }
                });
            })
            .map_err(|error| format!("could not start the MCP bridge thread: {error}"))?;
        Ok(McpServer {
            address,
            shutdown: Some(shutdown_tx),
            thread: Some(thread),
        })
    }

    /// The URL to print and give to an MCP client.
    pub(super) fn url(&self) -> String {
        format!("http://{}{MCP_PATH}", self.address)
    }

    #[cfg(test)]
    fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Choose the preferred MCP loopback port for an application port.
///
/// `IRON_MCP_PORT` overrides the default. An invalid value falls back to the
/// default instead of preventing `iron dev` from starting. The default is the
/// public dev port + 1, or an ephemeral port when that would overflow.
pub(super) fn preferred_port(app_port: u16) -> u16 {
    if let Ok(raw) = std::env::var("IRON_MCP_PORT") {
        if let Ok(port) = raw.trim().parse::<u16>() {
            return port;
        }
    }
    if app_port == 0 || app_port == u16::MAX {
        0
    } else {
        app_port + 1
    }
}

#[derive(Clone)]
struct McpState {
    root: PathBuf,
    status: LiveReload,
    trace_port: Arc<AtomicU16>,
    core: Arc<std::sync::Mutex<crate::core::CoreState>>,
}

/// Bind only IPv4 loopback. A busy preferred port falls back to an ephemeral
/// loopback port; no other interface is ever attempted.
fn bind_loopback(preferred_port: u16) -> Result<StdTcpListener, String> {
    match StdTcpListener::bind((Ipv4Addr::LOCALHOST, preferred_port)) {
        Ok(listener) => Ok(listener),
        Err(preferred_error) if preferred_port != 0 => {
            StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|fallback_error| {
                format!(
                    "could not bind MCP on 127.0.0.1:{preferred_port} ({preferred_error}) or an ephemeral loopback port ({fallback_error})"
                )
            })
        }
        Err(error) => Err(format!("could not bind MCP on 127.0.0.1:{preferred_port}: {error}")),
    }
}

fn router(state: McpState) -> Router {
    Router::new()
        .route(MCP_PATH, any(mcp_endpoint))
        .route(ALIAS_PATH, any(mcp_endpoint))
        .route(HEALTH_PATH, get(health))
        .fallback(not_found)
        .with_state(state)
}

async fn health(State(state): State<McpState>, request: Request) -> Response {
    if !host_allowed(request.headers()) {
        return forbidden_host();
    }
    let _ = state;
    json_response(
        StatusCode::OK,
        json!({
            "ok": true,
            "service": SERVER_NAME,
            "readOnly": true,
            "tools": TOOL_NAMES,
            "protocolVersions": SUPPORTED_PROTOCOLS,
            "endpoint": MCP_PATH,
        }),
    )
}

async fn mcp_endpoint(State(state): State<McpState>, request: Request) -> Response {
    if !host_allowed(request.headers()) {
        return forbidden_host();
    }
    if request.method() != Method::POST {
        return method_not_allowed();
    }
    let body = match axum::body::to_bytes(request.into_body(), MAX_BODY_BYTES).await {
        Ok(body) => body,
        Err(error) => {
            return json_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                json!({
                    "error": "request_too_large",
                    "message": format!("the JSON-RPC body must be at most {MAX_BODY_BYTES} bytes ({error})"),
                }),
            );
        }
    };
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                rpc_error(Value::Null, -32700, format!("parse error: {error}")),
            );
        }
    };
    let (status, response) = handle_payload(&state, payload);
    match response {
        Some(value) => json_response(status, value),
        None => {
            let mut response = StatusCode::ACCEPTED.into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
    }
}

/// A fallback for unknown paths. The bridge has no other routes.
async fn not_found(request: Request) -> Response {
    json_response(
        StatusCode::NOT_FOUND,
        json!({
            "error": "not_found",
            "message": format!(
                "an iron dev MCP bridge serves POST {MCP_PATH} (also {ALIAS_PATH}) and GET {HEALTH_PATH}; got {} {}",
                request.method(),
                request.uri().path()
            ),
        }),
    )
}

fn method_not_allowed() -> Response {
    let mut response = json_response(
        StatusCode::METHOD_NOT_ALLOWED,
        json!({
            "error": "method_not_allowed",
            "message": format!("use POST {MCP_PATH} with JSON-RPC 2.0; this read-only bridge offers no SSE stream"),
        }),
    );
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST"));
    response
}

fn forbidden_host() -> Response {
    json_response(
        StatusCode::FORBIDDEN,
        json!({
            "error": "forbidden_host",
            "message": "the dev MCP bridge accepts only loopback Host headers (127.0.0.1, localhost or [::1])",
        }),
    )
}

/// Only loopback Host headers are accepted, so a DNS-rebinding page cannot
/// reach the bridge through a browser even though the listener is local.
fn host_allowed(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all(header::HOST).iter();
    let Some(value) = values.next() else {
        return false;
    };
    // A duplicate Host header is ambiguous; refuse it instead of trusting the
    // first value while a proxy or browser could read the second.
    if values.next().is_some() {
        return false;
    }
    let Ok(raw) = value.to_str() else {
        return false;
    };
    let raw = raw.trim();
    let host = if let Some(rest) = raw.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else if let Some((name, port)) = raw.rsplit_once(':') {
        if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) {
            name
        } else {
            raw
        }
    } else {
        raw
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

fn json_response(status: StatusCode, value: Value) -> Response {
    let body = serde_json::to_vec(&value).unwrap_or_else(|_| {
        b"{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32603,\"message\":\"serialization failed\"}}"
            .to_vec()
    });
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() },
    })
}

fn handle_payload(state: &McpState, payload: Value) -> (StatusCode, Option<Value>) {
    match payload {
        Value::Array(items) => {
            if items.is_empty() {
                return (
                    StatusCode::BAD_REQUEST,
                    Some(rpc_error(
                        Value::Null,
                        -32600,
                        "invalid request: empty batch",
                    )),
                );
            }
            let mut responses = Vec::new();
            for item in items {
                if let Some(response) = handle_message(state, item) {
                    responses.push(response);
                }
            }
            if responses.is_empty() {
                (StatusCode::ACCEPTED, None)
            } else {
                (StatusCode::OK, Some(Value::Array(responses)))
            }
        }
        Value::Object(_) => match handle_message(state, payload) {
            Some(response) => (StatusCode::OK, Some(response)),
            None => (StatusCode::ACCEPTED, None),
        },
        _ => (
            StatusCode::BAD_REQUEST,
            Some(rpc_error(
                Value::Null,
                -32600,
                "invalid request: expected a JSON-RPC object or batch",
            )),
        ),
    }
}

fn handle_message(state: &McpState, message: Value) -> Option<Value> {
    let Value::Object(object) = message else {
        return Some(rpc_error(
            Value::Null,
            -32600,
            "invalid request: expected a JSON-RPC object",
        ));
    };
    let id_present = object.contains_key("id");
    let id = object.get("id").cloned().unwrap_or(Value::Null);
    let valid_version = object.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
    let method = object.get("method").and_then(Value::as_str);
    if !valid_version || method.is_none() {
        return Some(rpc_error(
            id,
            -32600,
            "invalid request: expected JSON-RPC 2.0 with a method",
        ));
    }
    // A notification never receives a JSON-RPC response, even when its method
    // is unknown; HTTP 202 is returned for the whole payload when nothing
    // else needs a response.
    if !id_present {
        return None;
    }
    let method = method.unwrap_or_default();
    let params = object.get("params").unwrap_or(&Value::Null);
    let outcome = match method {
        "initialize" => Ok(initialize_result(params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list_result()),
        "tools/call" => call_tool(state, params),
        other => Err((-32601, format!("method not found: `{other}`"))),
    };
    Some(match outcome {
        Ok(result) => rpc_result(id, result),
        Err((code, message)) => rpc_error(id, code, message),
    })
}

fn initialize_result(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    let protocol = if SUPPORTED_PROTOCOLS.contains(&requested) {
        requested
    } else {
        LATEST_PROTOCOL
    };
    json!({
        "protocolVersion": protocol,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Read-only Iron dev bridge. Tools return reload status, build and runtime errors, the Iron core state (revision, serving state, concepts and refusals), the latest request trace, the static route table, a static route check, the core OpenAPI document, and a no-write preview of a core edit. Use POST /mcp on this loopback URL.",
    })
}

fn tools_list_result() -> Value {
    let read_only = json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false,
    });
    let no_arguments = json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false,
    });
    let tools = vec![
        json!({
            "name": "get_reload_status",
            "description": "Read the current iron dev reload state: generation, building, build error, runtime error, last build time and refresh mode. Returns the same object as GET /__hotreload/status.",
            "inputSchema": no_arguments,
            "annotations": read_only,
        }),
        json!({
            "name": "get_errors",
            "description": "Read the current build, runtime and core errors from the dev server as {generation, building, errors:[{kind:'build'|'runtime'|'core', message}]}. An empty errors list means the serving generation is healthy and the last core edit was accepted.",
            "inputSchema": no_arguments,
            "annotations": read_only,
        }),
        json!({
            "name": "get_core_state",
            "description": "Read the Iron core state kept by iron dev: revision, serving generation and revision, in_sync, canonical sha256, views, generated files, ownership (generated or hand-written), graduation manifest, concepts, last_sync and the last core refusal. Returns core_unavailable when the app has no core/ folder.",
            "inputSchema": no_arguments,
            "annotations": read_only,
        }),
        json!({
            "name": "get_request_trace",
            "description": "Read the latest schema-1 request trace from the app's loopback development endpoint (GET /_iron/trace), or pass a request_id. Returns trace_not_found, trace_unavailable or trace_malformed as a tool error.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "request_id": {
                        "type": "string",
                        "description": "Optional trace request id; when omitted the latest trace is returned."
                    }
                },
                "additionalProperties": false,
            },
            "annotations": read_only,
        }),
        json!({
            "name": "list_routes",
            "description": "List the routes declared in src/routes.rs using the same static scan as `iron routes` and `iron describe`. Returns {source, scan, count, routes:[{controller, helper, method, path}]}.",
            "inputSchema": no_arguments,
            "annotations": read_only,
        }),
        json!({
            "name": "check_route",
            "description": "Check whether an HTTP method and path match the static route table in src/routes.rs. Returns {matched, method, path, route, params, reason}; :param captures a segment and * captures the rest.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "method": {
                        "type": "string",
                        "description": "HTTP method, for example GET or POST."
                    },
                    "path": {
                        "type": "string",
                        "description": "Request path starting with /, for example /posts/42. A query string or fragment is ignored."
                    }
                },
                "required": ["method", "path"],
                "additionalProperties": false,
            },
            "annotations": read_only,
        }),
        json!({
            "name": "get_core_openapi",
            "description": "Print the OpenAPI 3.1 document for the last good core/app.up tree: paths and operations for every resource (/<segment>, /<segment>/{id}), limit and offset query parameters, model and Error schemas, guard responses and validation rules. Returns core_unavailable when the app has no core/ folder or no good core tree is loaded.",
            "inputSchema": no_arguments,
            "annotations": read_only,
        }),
        json!({
            "name": "preview_core_edit",
            "description": "Preview a candidate core edit without writing any file. Parses and validates the source in the given language and returns {ok:true, revision, sha256, runtime_changed, files_changed, concepts}, or {ok:false, error:{message, file, line, hint}} (including the graduated refusal after `iron core graduate`). Returns core_unavailable when the app has no core/ folder.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "language": {
                        "type": "string",
                        "enum": ["up", "ruby", "python", "rust"],
                        "description": "Source language of the candidate: up, ruby, python or rust."
                    },
                    "source": {
                        "type": "string",
                        "description": "The full candidate source text."
                    }
                },
                "required": ["language", "source"],
                "additionalProperties": false,
            },
            "annotations": read_only,
        }),
    ];
    json!({ "tools": tools })
}

fn invalid_params(message: impl Into<String>) -> (i32, String) {
    (-32602, format!("invalid params: {}", message.into()))
}

fn call_tool(state: &McpState, params: &Value) -> Result<Value, (i32, String)> {
    let Some(params) = params.as_object() else {
        return Err(invalid_params(
            "tools/call needs an object with name and arguments",
        ));
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err(invalid_params("tools/call needs a string `name`"));
    };
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err(invalid_params("`arguments` must be an object")),
    };
    if !TOOL_NAMES.contains(&name) {
        return Err(invalid_params(format!("unknown tool `{name}`")));
    }
    match name {
        "get_reload_status" => {
            ensure_only(&arguments, &[])?;
            Ok(tool_success(get_reload_status(state)))
        }
        "get_errors" => {
            ensure_only(&arguments, &[])?;
            Ok(tool_success(get_errors(state)))
        }
        "get_core_state" => {
            ensure_only(&arguments, &[])?;
            match get_core_state(state) {
                Ok(value) => Ok(tool_success(value)),
                Err(failure) => Ok(tool_failure(failure)),
            }
        }
        "get_request_trace" => {
            ensure_only(&arguments, &["request_id"])?;
            let request_id = match arguments.get("request_id") {
                None => None,
                Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
                Some(_) => {
                    return Err(invalid_params(
                        "`request_id` must be a non-empty string when supplied",
                    ));
                }
            };
            match get_request_trace(state, request_id.as_deref()) {
                Ok(value) => Ok(tool_success(value)),
                Err(failure) => Ok(tool_failure(failure)),
            }
        }
        "list_routes" => {
            ensure_only(&arguments, &[])?;
            match list_routes(state) {
                Ok(value) => Ok(tool_success(value)),
                Err(failure) => Ok(tool_failure(failure)),
            }
        }
        "check_route" => {
            ensure_only(&arguments, &["method", "path"])?;
            let method = required_string(&arguments, "method")?;
            let path = required_string(&arguments, "path")?;
            let method = normalize_method(&method)?;
            let path = normalize_path(&path)?;
            match check_route(state, &method, &path) {
                Ok(value) => Ok(tool_success(value)),
                Err(failure) => Ok(tool_failure(failure)),
            }
        }
        "get_core_openapi" => {
            ensure_only(&arguments, &[])?;
            match get_core_openapi(state) {
                Ok(value) => Ok(tool_success(value)),
                Err(failure) => Ok(tool_failure(failure)),
            }
        }
        "preview_core_edit" => {
            ensure_only(&arguments, &["language", "source"])?;
            let language_text = required_string(&arguments, "language")?;
            let language = iron_up::Language::parse_name(&language_text).ok_or_else(|| {
                invalid_params("`language` must be one of up, ruby, python or rust")
            })?;
            let source = match arguments.get("source") {
                Some(Value::String(value)) => value.clone(),
                Some(_) => return Err(invalid_params("`source` must be a string")),
                None => return Err(invalid_params("`source` is required")),
            };
            match preview_core_edit(state, language, &source) {
                Ok(value) => Ok(tool_success(value)),
                Err(failure) => Ok(tool_failure(failure)),
            }
        }
        _ => Err(invalid_params(format!("unknown tool `{name}`"))),
    }
}

fn ensure_only(arguments: &Map<String, Value>, allowed: &[&str]) -> Result<(), (i32, String)> {
    for key in arguments.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid_params(format!("unexpected argument `{key}`")));
        }
    }
    Ok(())
}

fn required_string(arguments: &Map<String, Value>, key: &str) -> Result<String, (i32, String)> {
    match arguments.get(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.clone()),
        Some(_) => Err(invalid_params(format!(
            "`{key}` must be a non-empty string"
        ))),
        None => Err(invalid_params(format!("`{key}` is required"))),
    }
}

fn normalize_method(method: &str) -> Result<String, (i32, String)> {
    iron_conformance::route_check::normalize_method(method)
        .map_err(|_| invalid_params("`method` must be an HTTP method token such as GET or POST"))
}

fn normalize_path(path: &str) -> Result<String, (i32, String)> {
    iron_conformance::route_check::normalize_path(path)
        .map_err(|_| invalid_params("`path` must start with /"))
}

struct ToolFailure {
    code: &'static str,
    message: String,
}

impl ToolFailure {
    fn new(code: &'static str, message: impl Into<String>) -> ToolFailure {
        ToolFailure {
            code,
            message: message.into(),
        }
    }
}

fn tool_success(value: Value) -> Value {
    tool_result(value, false)
}

fn tool_failure(failure: ToolFailure) -> Value {
    tool_result(
        json!({ "error": failure.code, "message": failure.message }),
        true,
    )
}

fn tool_result(value: Value, is_error: bool) -> Value {
    let text = serde_json::to_string(&value).unwrap_or_else(|_| "null".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": value,
        "isError": is_error,
    })
}

fn status_value(state: &McpState) -> Value {
    serde_json::from_str(&state.status.status_json()).unwrap_or_else(|_| json!({}))
}

fn get_reload_status(state: &McpState) -> Value {
    status_value(state)
}

fn get_errors(state: &McpState) -> Value {
    let status = status_value(state);
    let mut errors = Vec::new();
    if let Some(message) = status.get("error").and_then(Value::as_str) {
        errors.push(json!({ "kind": "build", "message": message }));
    }
    if let Some(message) = status.get("runtime_error").and_then(Value::as_str) {
        errors.push(json!({ "kind": "runtime", "message": message }));
    }
    // A core refusal outlives the build error it may have caused: a later
    // successful build clears `status.error` but the last core attempt is
    // still refused until a core edit is accepted.
    let core_error = state
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .error_display();
    if let Some(message) = core_error {
        let already_listed = status.get("error").and_then(Value::as_str) == Some(message.as_str());
        if !already_listed {
            errors.push(json!({ "kind": "core", "message": message }));
        }
    }
    json!({
        "generation": status.get("generation").cloned().unwrap_or(Value::Null),
        "building": status.get("building").cloned().unwrap_or(Value::Null),
        "errors": errors,
    })
}

fn get_core_state(state: &McpState) -> Result<Value, ToolFailure> {
    let core = state
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !core.present() {
        return Err(ToolFailure::new(
            "core_unavailable",
            "this app has no core/ folder; core studio state is unavailable",
        ));
    }
    Ok(core.to_json())
}

fn get_core_openapi(state: &McpState) -> Result<Value, ToolFailure> {
    let core = state
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !core.present() {
        return Err(ToolFailure::new(
            "core_unavailable",
            "this app has no core/ folder; core studio state is unavailable",
        ));
    }
    let Some(program) = core.program() else {
        return Err(ToolFailure::new(
            "core_unavailable",
            "no good core tree is loaded yet; run `iron core sync` after fixing the core source",
        ));
    };
    iron_up::openapi::document(program)
        .map_err(|error| ToolFailure::new("core_unavailable", error.to_string()))
}

fn preview_core_edit(
    state: &McpState,
    language: iron_up::Language,
    source: &str,
) -> Result<Value, ToolFailure> {
    if !state.root.join("core").is_dir() {
        return Err(ToolFailure::new(
            "core_unavailable",
            "this app has no core/ folder; core studio state is unavailable",
        ));
    }
    match crate::core::preview_source(&state.root, language, source) {
        Ok(report) => Ok(json!({
            "ok": true,
            "revision": report.revision,
            "sha256": report.sha256,
            "runtime_changed": report.runtime_changed,
            "files_changed": report.files_changed,
            "concepts": crate::core::concepts_json(&report.program),
        })),
        Err(refusal) => Ok(json!({
            "ok": false,
            "error": {
                "message": refusal.message,
                "file": refusal.file,
                "line": refusal.line,
                "hint": refusal.hint,
            },
        })),
    }
}

fn get_request_trace(state: &McpState, request_id: Option<&str>) -> Result<Value, ToolFailure> {
    let port = state.trace_port.load(Ordering::Acquire);
    if port == 0 {
        return Err(ToolFailure::new(
            "trace_unavailable",
            "no loopback application port is known for the trace endpoint",
        ));
    }
    let base = format!("http://127.0.0.1:{port}");
    let body = crate::trace::fetch_trace(&base, request_id).map_err(|message| {
        let code = if message.starts_with("no trace found") {
            "trace_not_found"
        } else {
            "trace_unavailable"
        };
        ToolFailure::new(code, message)
    })?;
    crate::trace::decode_trace(&body).map_err(|message| {
        ToolFailure::new("trace_malformed", format!("malformed trace: {message}"))
    })?;
    serde_json::from_slice::<Value>(&body).map_err(|error| {
        ToolFailure::new(
            "trace_malformed",
            format!("could not parse the trace document: {error}"),
        )
    })
}

fn routes_for(state: &McpState) -> Result<Vec<Value>, ToolFailure> {
    let document = crate::describe::describe_app(&state.root)
        .map_err(|message| ToolFailure::new("routes_unavailable", message))?;
    Ok(document
        .get("routes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn list_routes(state: &McpState) -> Result<Value, ToolFailure> {
    let routes = routes_for(state)?;
    Ok(json!({
        "source": "src/routes.rs",
        "scan": "static",
        "count": routes.len(),
        "routes": routes,
    }))
}

fn check_route(state: &McpState, method: &str, path: &str) -> Result<Value, ToolFailure> {
    let routes = routes_for(state)?;
    Ok(check_routes(&routes, method, path))
}

/// Check one normalized method and path against a route list in order. The
/// matching rules come from the shared route-check contract in
/// `iron_conformance::route_check`.
fn check_routes(routes: &[Value], method: &str, path: &str) -> Value {
    let mut matched = None;
    for route in routes {
        let route_method = route.get("method").and_then(Value::as_str).unwrap_or("");
        if !(route_method.eq_ignore_ascii_case(method) || route_method == "*") {
            continue;
        }
        let Some(pattern) = route.get("path").and_then(Value::as_str) else {
            continue;
        };
        if let Some(params) = iron_conformance::route_check::match_route(pattern, path) {
            matched = Some((route.clone(), params));
            break;
        }
    }
    match matched {
        Some((route, params)) => json!({
            "matched": true,
            "method": method,
            "path": path,
            "route": route,
            "params": params,
            "reason": Value::Null,
        }),
        None => json!({
            "matched": false,
            "method": method,
            "path": path,
            "route": Value::Null,
            "params": {},
            "reason": format!("no route matches {method} {path} in src/routes.rs"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::{IpAddr, TcpStream};
    use std::path::Path;
    use std::time::Duration;

    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Temp {
            use std::sync::atomic::AtomicU64;
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "iron-cli-mcp-{}-{label}-{:x}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos() as u64)
                    .unwrap_or(0),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::write(
                root.join("Cargo.toml"),
                "[package]\nname = \"mcp-demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            )
            .unwrap();
            std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
            std::fs::write(
                root.join("src/routes.rs"),
                "use iron::prelude::*;\nuse crate::controllers::{HomeController, PostsController};\n\npub fn draw(app: &mut Application) {\n    app.root::<HomeController>(\"index\");\n    app.resources::<PostsController>(\"posts\");\n    app.get_named::<PostsController>(\"/health\", \"health\", \"health\");\n    app.member::<PostsController>(\"posts\", \"cover\", \"cover\");\n}\n",
            )
            .unwrap();
            Temp(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn start_server(temp: &Temp, status: LiveReload, trace_port: u16) -> McpServer {
        start_server_with_core(
            temp,
            status,
            trace_port,
            Arc::new(std::sync::Mutex::new(crate::core::CoreState::new(&temp.0))),
        )
    }

    fn start_server_with_core(
        temp: &Temp,
        status: LiveReload,
        trace_port: u16,
        core: Arc<std::sync::Mutex<crate::core::CoreState>>,
    ) -> McpServer {
        McpServer::start(
            temp.0.clone(),
            status,
            Arc::new(AtomicU16::new(trace_port)),
            core,
            0,
        )
        .unwrap()
    }

    struct HttpResult {
        status: u16,
        headers: String,
        body: String,
    }

    fn http_request(
        server: &McpServer,
        method: &str,
        path: &str,
        body: Option<&Value>,
        extra_headers: &str,
    ) -> HttpResult {
        let mut stream = TcpStream::connect(server.address()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let body_text = body.map(Value::to_string).unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\n{extra_headers}Content-Length: {}\r\n\r\n{body_text}",
            server.address().port(),
            body_text.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let text = String::from_utf8_lossy(&raw).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        HttpResult {
            status,
            headers: head.to_string(),
            body: body.to_string(),
        }
    }

    fn post_json(server: &McpServer, path: &str, body: &Value) -> HttpResult {
        http_request(server, "POST", path, Some(body), "")
    }

    fn rpc(server: &McpServer, method: &str, params: Value) -> Value {
        let response = post_json(
            server,
            MCP_PATH,
            &json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": method,
                "params": params,
            }),
        );
        assert_eq!(response.status, 200, "{}", response.headers);
        serde_json::from_str(&response.body).unwrap()
    }

    fn call_tool(server: &McpServer, name: &str, arguments: Value) -> Value {
        let document = rpc(
            server,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        );
        let result = document["result"].clone();
        assert!(
            result.get("content").is_some(),
            "tools/call must return content: {document}"
        );
        let text = result["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed, result["structuredContent"]);
        result
    }

    fn structured(result: &Value) -> &Value {
        &result["structuredContent"]
    }

    fn trace_json(request_id: &str) -> String {
        let mut trace =
            iron_trace::Trace::new(request_id, "GET", "/posts/10", "2026-12-15T00:00:00.000Z")
                .with_route("/posts/:id");
        trace.push(
            iron_trace::Event::new(iron_trace::Phase::Response, "send", 0.0, 0.5)
                .with_data("bytes", json!(42)),
        );
        trace.finish(200, 0.5);
        trace.to_json().unwrap()
    }

    /// Start a one-shot fake child trace endpoint. It returns the request line
    /// to the test so the loopback path and query can be asserted.
    fn trace_upstream(status: u16, body: String) -> (u16, std::sync::mpsc::Receiver<String>) {
        let listener = StdTcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let read = socket.read(&mut buffer).unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
            let _ = sender.send(request);
            let reason = if status == 200 { "OK" } else { "Not Found" };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes());
        });
        (port, receiver)
    }

    #[test]
    fn dev_mcp_md_documents_every_tool_in_tools_list_order() {
        // The doc is the user contract: every tool returned by `tools/list`
        // must have one `### ` heading under `## Tools`, in the same order.
        // A Windows checkout can hand us CRLF; the headings are the same.
        let doc = include_str!("../../../../DEV_MCP.md").replace("\r\n", "\n");
        let tools = doc
            .split_once("## Tools\n")
            .expect("DEV_MCP.md has a ## Tools section")
            .1;
        let tools = tools
            .split_once("\n## ")
            .map(|(section, _)| section)
            .unwrap_or(tools);
        let documented: Vec<&str> = tools
            .lines()
            .filter_map(|line| line.strip_prefix("### `"))
            .filter_map(|line| line.strip_suffix('`'))
            .collect();
        let listed = tools_list_result();
        let names: Vec<&str> = listed["tools"]
            .as_array()
            .expect("tools/list returns an array")
            .iter()
            .map(|tool| tool["name"].as_str().expect("a tool name"))
            .collect();
        assert_eq!(documented, names);
        assert_eq!(names, TOOL_NAMES);
    }

    #[test]
    fn initialize_discovers_only_read_only_tools_and_a_loopback_url() {
        let temp = Temp::new("initialize");
        let server = start_server(&temp, LiveReload::new(), 0);
        assert!(
            server.address().ip().is_loopback(),
            "MCP must bind loopback"
        );
        assert_eq!(server.address().ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(
            server.url(),
            format!("http://127.0.0.1:{}/mcp", server.address().port())
        );

        let response = post_json(
            &server,
            MCP_PATH,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {},
                    "clientInfo": { "name": "mcp-test", "version": "0.1.0" }
                }
            }),
        );
        assert_eq!(response.status, 200, "{}", response.headers);
        let document: Value = serde_json::from_str(&response.body).unwrap();
        assert_eq!(document["jsonrpc"], "2.0");
        assert_eq!(document["id"], 1);
        assert_eq!(document["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(document["result"]["serverInfo"]["name"], SERVER_NAME);
        assert_eq!(
            document["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
        let instructions = document["result"]["instructions"].as_str().unwrap();
        assert!(instructions.contains("Read-only"));
        assert!(instructions.contains("Iron core state"));

        // An unknown requested revision falls back to the latest supported.
        let latest = rpc(
            &server,
            "initialize",
            json!({ "protocolVersion": "2099-01-01" }),
        );
        assert_eq!(latest["result"]["protocolVersion"], LATEST_PROTOCOL);

        // Notifications get 202 with no JSON-RPC response body.
        let notification = post_json(
            &server,
            MCP_PATH,
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        );
        assert_eq!(notification.status, 202);
        assert!(notification.body.is_empty(), "{}", notification.body);

        let listed = rpc(&server, "tools/list", json!({}));
        let tools = listed["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, TOOL_NAMES);
        assert_eq!(
            names,
            vec![
                "get_reload_status",
                "get_errors",
                "get_core_state",
                "get_request_trace",
                "list_routes",
                "check_route",
                "get_core_openapi",
                "preview_core_edit"
            ]
        );
        for tool in tools {
            assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
            assert_eq!(tool["annotations"]["destructiveHint"], false, "{tool}");
            assert_eq!(tool["annotations"]["idempotentHint"], true, "{tool}");
            assert_eq!(tool["annotations"]["openWorldHint"], false, "{tool}");
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
        let get_trace = tools
            .iter()
            .find(|tool| tool["name"] == "get_request_trace")
            .unwrap();
        assert_eq!(
            get_trace["inputSchema"]["properties"]["request_id"]["type"],
            "string"
        );
        assert!(get_trace["inputSchema"].get("required").is_none());
        let check = tools
            .iter()
            .find(|tool| tool["name"] == "check_route")
            .unwrap();
        assert_eq!(check["inputSchema"]["required"], json!(["method", "path"]));
        let preview = tools
            .iter()
            .find(|tool| tool["name"] == "preview_core_edit")
            .unwrap();
        assert_eq!(
            preview["inputSchema"]["required"],
            json!(["language", "source"])
        );
        assert_eq!(
            preview["inputSchema"]["properties"]["language"]["enum"],
            json!(["up", "ruby", "python", "rust"])
        );

        let health = http_request(&server, "GET", HEALTH_PATH, None, "");
        assert_eq!(health.status, 200);
        let health_json: Value = serde_json::from_str(&health.body).unwrap();
        assert_eq!(health_json["ok"], true);
        assert_eq!(health_json["readOnly"], true);
        assert_eq!(health_json["service"], SERVER_NAME);
        assert_eq!(health_json["tools"], json!(TOOL_NAMES));
    }

    #[test]
    fn reload_status_and_errors_come_from_the_live_dev_state() {
        let temp = Temp::new("status");
        let status = LiveReload::new();
        let server = start_server(&temp, status.clone(), 0);

        let initial = structured(&call_tool(&server, "get_reload_status", json!({}))).clone();
        assert_eq!(initial["generation"], 0);
        assert_eq!(initial["building"], false);
        assert_eq!(initial["error"], Value::Null);
        assert_eq!(initial["runtime_error"], Value::Null);
        assert_eq!(initial["last_build_ms"], Value::Null);
        assert_eq!(initial["mode"], "reload");

        status.begin();
        let building = structured(&call_tool(&server, "get_reload_status", json!({}))).clone();
        assert_eq!(building["building"], true);

        status.failure("error[E0425]: cannot find value `missing`".to_string());
        status.runtime_error("Panic in thread 'main' at src/x.rs:1:1: boom".to_string());
        let current = structured(&call_tool(&server, "get_reload_status", json!({}))).clone();
        assert_eq!(current["building"], false);
        assert_eq!(
            current["error"],
            "error[E0425]: cannot find value `missing`"
        );
        assert_eq!(
            current["runtime_error"],
            "Panic in thread 'main' at src/x.rs:1:1: boom"
        );

        let errors = structured(&call_tool(&server, "get_errors", json!({}))).clone();
        assert_eq!(errors["generation"], current["generation"]);
        assert_eq!(errors["building"], false);
        assert_eq!(
            errors["errors"],
            json!([
                { "kind": "build", "message": "error[E0425]: cannot find value `missing`" },
                { "kind": "runtime", "message": "Panic in thread 'main' at src/x.rs:1:1: boom" }
            ])
        );

        status.success(Duration::from_millis(182));
        let okay = structured(&call_tool(&server, "get_reload_status", json!({}))).clone();
        assert_eq!(okay["generation"], 1);
        assert_eq!(okay["error"], Value::Null);
        assert_eq!(okay["runtime_error"], Value::Null);
        assert_eq!(okay["last_build_ms"], 182);
        assert_eq!(okay["mode"], "reload");
        let errors = structured(&call_tool(&server, "get_errors", json!({}))).clone();
        assert_eq!(errors["errors"], json!([]));
    }

    #[test]
    fn list_routes_and_check_route_use_the_static_route_table() {
        let temp = Temp::new("routes");
        let server = start_server(&temp, LiveReload::new(), 0);

        let listed = structured(&call_tool(&server, "list_routes", json!({}))).clone();
        assert_eq!(listed["source"], "src/routes.rs");
        assert_eq!(listed["scan"], "static");
        let routes = listed["routes"].as_array().unwrap();
        assert_eq!(listed["count"], routes.len());
        assert!(routes.iter().any(|route| {
            route["method"] == "GET"
                && route["path"] == "/posts/:id"
                && route["helper"] == "post"
                && route["controller"] == "PostsController"
        }));
        assert!(routes
            .iter()
            .any(|route| route["method"] == "GET" && route["path"] == "/health"));

        let matched = structured(&call_tool(
            &server,
            "check_route",
            json!({ "method": "get", "path": "/posts/42?draft=1#top" }),
        ))
        .clone();
        assert_eq!(matched["matched"], true, "{matched}");
        assert_eq!(matched["method"], "GET");
        assert_eq!(matched["path"], "/posts/42");
        assert_eq!(matched["route"]["path"], "/posts/:id");
        assert_eq!(matched["route"]["helper"], "post");
        assert_eq!(matched["route"]["controller"], "PostsController");
        assert_eq!(matched["params"], json!({ "id": "42" }));
        assert_eq!(matched["reason"], Value::Null);

        let trailing = structured(&call_tool(
            &server,
            "check_route",
            json!({ "method": "DELETE", "path": "/posts/42/" }),
        ))
        .clone();
        assert_eq!(trailing["matched"], true, "{trailing}");
        assert_eq!(trailing["route"]["method"], "DELETE");
        assert_eq!(trailing["params"], json!({ "id": "42" }));

        let collection = structured(&call_tool(
            &server,
            "check_route",
            json!({ "method": "POST", "path": "/posts" }),
        ))
        .clone();
        assert_eq!(collection["matched"], true, "{collection}");
        assert_eq!(collection["route"]["path"], "/posts");
        assert_eq!(collection["params"], json!({}));

        let member = structured(&call_tool(
            &server,
            "check_route",
            json!({ "method": "GET", "path": "/posts/42/cover" }),
        ))
        .clone();
        assert_eq!(member["matched"], true, "{member}");
        assert_eq!(member["route"]["path"], "/posts/:id/cover");

        let missing = structured(&call_tool(
            &server,
            "check_route",
            json!({ "method": "GET", "path": "/nope" }),
        ))
        .clone();
        assert_eq!(missing["matched"], false);
        assert_eq!(missing["route"], Value::Null);
        assert_eq!(missing["params"], json!({}));
        assert!(missing["reason"]
            .as_str()
            .unwrap()
            .contains("no route matches GET /nope"));

        let wrong_method = structured(&call_tool(
            &server,
            "check_route",
            json!({ "method": "POST", "path": "/health" }),
        ))
        .clone();
        assert_eq!(wrong_method["matched"], false);

        let error = rpc(
            &server,
            "tools/call",
            json!({ "name": "check_route", "arguments": { "method": "GET" } }),
        );
        assert_eq!(error["error"]["code"], -32602);
        assert!(error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("`path` is required"));
    }

    #[test]
    fn check_routes_matches_the_shared_route_check_contract_case() {
        const CASE: &str = include_str!("../../../../conformance/cases/http/route_check.json");
        let case: Value = serde_json::from_str(CASE).unwrap();
        let routes: Vec<Value> = iron_conformance::route_check::ROUTE_CHECK_ROUTES
            .iter()
            .map(|(method, path)| {
                json!({
                    "controller": "ContractController",
                    "helper": "",
                    "method": method,
                    "path": path,
                })
            })
            .collect();
        let mut checked = 0usize;
        for step in case["steps"].as_array().unwrap() {
            let status = step["then"]["status"].as_u64().unwrap();
            let target = step["when"]["path"].as_str().unwrap();
            let fields = route_contract_query(target);
            if status == 400 {
                assert!(!fields.contains_key("method") || !fields.contains_key("path"));
                continue;
            }
            assert_eq!(status, 200, "{target}");
            let method = normalize_method(fields.get("method").unwrap()).unwrap();
            let path = normalize_path(fields.get("path").unwrap()).unwrap();
            let actual = check_routes(&routes, &method, &path);
            let expected = &step["then"]["body"]["json"];
            assert_eq!(actual["matched"], expected["matched"], "{target}");
            assert_eq!(actual["method"], expected["method"], "{target}");
            assert_eq!(actual["path"], expected["path"], "{target}");
            assert_eq!(actual["params"], expected["params"], "{target}");
            if expected["route"].is_null() {
                assert!(actual["route"].is_null(), "{target}: {actual}");
            } else {
                assert_eq!(actual["route"]["path"], expected["route"], "{target}");
            }
            if expected["reason"].is_null() {
                assert!(actual["reason"].is_null(), "{target}: {actual}");
            } else {
                assert_eq!(
                    actual["reason"],
                    format!("{} in src/routes.rs", expected["reason"].as_str().unwrap()),
                    "{target}"
                );
            }
            checked += 1;
        }
        assert_eq!(checked, 7, "all seven 200 contract steps must run");
    }

    /// Decode the `method` and `path` query fields from one shared HTTP case.
    fn route_contract_query(target: &str) -> BTreeMap<String, String> {
        fn decode(value: &str) -> String {
            let bytes = value.as_bytes();
            let mut out = String::new();
            let mut index = 0usize;
            while index < bytes.len() {
                match bytes[index] {
                    b'%' if index + 2 < bytes.len() => {
                        let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap();
                        out.push(u8::from_str_radix(hex, 16).unwrap() as char);
                        index += 3;
                    }
                    b'+' => {
                        out.push(' ');
                        index += 1;
                    }
                    byte => {
                        out.push(byte as char);
                        index += 1;
                    }
                }
            }
            out
        }
        let mut fields = BTreeMap::new();
        let Some((_, raw)) = target.split_once('?') else {
            return fields;
        };
        for pair in raw.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            fields.insert(decode(key), decode(value));
        }
        fields
    }

    #[test]
    fn match_route_pattern_captures_params_and_wildcards() {
        use iron_conformance::route_check::match_route;
        assert_eq!(
            match_route("/posts/:id", "/posts/7"),
            Some(BTreeMap::from([("id".to_string(), "7".to_string())]))
        );
        assert_eq!(match_route("/posts/:id", "/posts"), None);
        assert_eq!(match_route("/posts/:id", "/posts/7/edit"), None);
        assert_eq!(match_route("/posts", "/posts"), Some(BTreeMap::new()));
        assert_eq!(match_route("/", "/"), Some(BTreeMap::new()));
        assert_eq!(
            match_route("/files/*path", "/files/a/b/c.txt"),
            Some(BTreeMap::from([(
                "path".to_string(),
                "a/b/c.txt".to_string()
            )]))
        );
        assert_eq!(match_route("/files/*path", "/files"), None);
        assert_eq!(
            match_route("/posts/:id/cover", "/posts/9/cover"),
            Some(BTreeMap::from([("id".to_string(), "9".to_string())]))
        );
    }

    #[test]
    fn request_trace_reads_the_loopback_trace_endpoint_and_reports_errors() {
        let temp = Temp::new("trace");
        let body = trace_json("req-123");
        let (port, request) = trace_upstream(200, body.clone());
        let server = start_server(&temp, LiveReload::new(), port);

        let result = call_tool(
            &server,
            "get_request_trace",
            json!({ "request_id": "req-123" }),
        );
        assert_eq!(result["isError"], false, "{result}");
        assert_eq!(structured(&result)["schema"], 1);
        assert_eq!(structured(&result)["request_id"], "req-123");
        assert_eq!(structured(&result)["method"], "GET");
        assert_eq!(structured(&result)["path"], "/posts/10");
        let sent = request.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            sent.starts_with("GET /_iron/trace?request_id=req-123 HTTP/1.1\r\n"),
            "{sent}"
        );

        // A 404 from the trace endpoint is a domain error, not a JSON-RPC error.
        let (missing_port, _) = trace_upstream(404, "not found".to_string());
        let missing_server = start_server(&temp, LiveReload::new(), missing_port);
        let missing = call_tool(&missing_server, "get_request_trace", json!({}));
        assert_eq!(missing["isError"], true);
        assert_eq!(structured(&missing)["error"], "trace_not_found");
        assert!(structured(&missing)["message"]
            .as_str()
            .unwrap()
            .contains("no trace found"));

        // Port zero means no application port is known yet.
        let unavailable_server = start_server(&temp, LiveReload::new(), 0);
        let unavailable = call_tool(&unavailable_server, "get_request_trace", json!({}));
        assert_eq!(unavailable["isError"], true);
        assert_eq!(structured(&unavailable)["error"], "trace_unavailable");

        let invalid = rpc(
            &server,
            "tools/call",
            json!({ "name": "get_request_trace", "arguments": { "request_id": "" } }),
        );
        assert_eq!(invalid["error"]["code"], -32602);
    }

    #[test]
    fn http_surface_is_loopback_host_guarded_and_treats_errors_strictly() {
        let temp = Temp::new("http");
        let server = start_server(&temp, LiveReload::new(), 0);

        let forbidden = http_request(
            &server,
            "POST",
            MCP_PATH,
            Some(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "ping",
            })),
            "Host: evil.example\r\n",
        );
        // Duplicate Host header: hyper rejects or the guard rejects; either way
        // the request must not reach the JSON-RPC method.
        assert!(
            forbidden.status == 403 || forbidden.status == 400,
            "unexpected host must be refused: {} {}",
            forbidden.status,
            forbidden.body
        );

        let health_forbidden =
            http_request(&server, "GET", "/health", None, "Host: 10.0.0.5:3001\r\n");
        assert_eq!(health_forbidden.status, 403);

        let get_mcp = http_request(&server, "GET", MCP_PATH, None, "");
        assert_eq!(get_mcp.status, 405);
        assert!(get_mcp.headers.to_ascii_lowercase().contains("allow: post"));

        let delete_mcp = http_request(&server, "DELETE", MCP_PATH, None, "");
        assert_eq!(delete_mcp.status, 405);

        let ping = post_json(
            &server,
            ALIAS_PATH,
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }),
        );
        assert_eq!(ping.status, 200);
        let ping_doc: Value = serde_json::from_str(&ping.body).unwrap();
        assert_eq!(ping_doc["result"], json!({}));

        let unknown_path = http_request(&server, "GET", "/other", None, "");
        assert_eq!(unknown_path.status, 404);
        let unknown_path_doc: Value = serde_json::from_str(&unknown_path.body).unwrap();
        assert_eq!(unknown_path_doc["error"], "not_found");

        // Malformed JSON is a parse error with HTTP 400.
        let bad_body = http_request(&server, "POST", MCP_PATH, None, "");
        assert_eq!(bad_body.status, 400);
        let parse_error: Value = serde_json::from_str(&bad_body.body).unwrap();
        assert_eq!(parse_error["error"]["code"], -32700);

        let unknown_method = rpc(&server, "tools/delete", json!({}));
        assert_eq!(unknown_method["error"]["code"], -32601);

        let unknown_tool = rpc(
            &server,
            "tools/call",
            json!({ "name": "delete_file", "arguments": {} }),
        );
        assert_eq!(unknown_tool["error"]["code"], -32602);

        let unexpected_argument = rpc(
            &server,
            "tools/call",
            json!({ "name": "get_reload_status", "arguments": { "write": true } }),
        );
        assert_eq!(unexpected_argument["error"]["code"], -32602);

        let invalid_request = post_json(
            &server,
            MCP_PATH,
            &json!({ "jsonrpc": "1.0", "id": 9, "method": "ping" }),
        );
        assert_eq!(invalid_request.status, 200);
        let invalid_doc: Value = serde_json::from_str(&invalid_request.body).unwrap();
        assert_eq!(invalid_doc["error"]["code"], -32600);

        // Batches return one response per request and omit notifications.
        let batch = post_json(
            &server,
            MCP_PATH,
            &json!([
                { "jsonrpc": "2.0", "id": 1, "method": "ping" },
                { "jsonrpc": "2.0", "method": "notifications/initialized" },
                { "jsonrpc": "2.0", "id": 2, "method": "tools/list" }
            ]),
        );
        assert_eq!(batch.status, 200);
        let batch_doc: Value = serde_json::from_str(&batch.body).unwrap();
        let batch_array = batch_doc.as_array().unwrap();
        assert_eq!(batch_array.len(), 2);
        assert_eq!(batch_array[0]["id"], 1);
        assert_eq!(batch_array[1]["id"], 2);
        assert!(batch_array[1]["result"]["tools"].is_array());
    }

    #[test]
    fn a_busy_preferred_port_falls_back_to_loopback() {
        let temp = Temp::new("port-fallback");
        let occupied = StdTcpListener::bind(("127.0.0.1", 0)).unwrap();
        let busy_port = occupied.local_addr().unwrap().port();
        let server = McpServer::start(
            temp.0.clone(),
            LiveReload::new(),
            Arc::new(AtomicU16::new(0)),
            Arc::new(std::sync::Mutex::new(crate::core::CoreState::new(&temp.0))),
            busy_port,
        )
        .unwrap();
        assert!(server.address().ip().is_loopback());
        assert_ne!(server.address().port(), busy_port);
        let health = http_request(&server, "GET", HEALTH_PATH, None, "");
        assert_eq!(health.status, 200);
        drop(occupied);
    }

    #[test]
    fn routes_unavailable_is_a_tool_error_not_a_panic() {
        let temp = Temp::new("missing-root");
        let missing_root = temp.0.join("does-not-exist");
        let server = McpServer::start(
            missing_root,
            LiveReload::new(),
            Arc::new(AtomicU16::new(0)),
            Arc::new(std::sync::Mutex::new(crate::core::CoreState::new(&temp.0))),
            0,
        )
        .unwrap();
        let result = call_tool(&server, "list_routes", json!({}));
        assert_eq!(result["isError"], true);
        assert_eq!(structured(&result)["error"], "routes_unavailable");
        let check = call_tool(
            &server,
            "check_route",
            json!({ "method": "GET", "path": "/" }),
        );
        assert_eq!(check["isError"], true);
        assert_eq!(structured(&check)["error"], "routes_unavailable");
    }

    #[test]
    fn the_dev_lifecycle_helper_starts_a_loopback_bridge_and_all_six_tools_answer() {
        let temp = Temp::new("dev-lifecycle-helper");
        let status = LiveReload::new();
        status.success(Duration::from_millis(25));
        let (trace_port, received) = trace_upstream(200, trace_json("req-dev-helper"));
        let server = crate::dev::start_dev_mcp(
            &temp.0,
            status,
            Arc::new(AtomicU16::new(trace_port)),
            Arc::new(std::sync::Mutex::new(crate::core::CoreState::new(&temp.0))),
            0,
        )
        .expect("the iron dev helper starts the bridge");
        assert!(server.address().ip().is_loopback());
        assert_eq!(server.address().ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert!(server.url().starts_with("http://127.0.0.1:"));
        assert!(server.url().ends_with(MCP_PATH));

        let listed = rpc(&server, "tools/list", json!({}));
        let names: Vec<&str> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, TOOL_NAMES);

        let reload = call_tool(&server, "get_reload_status", json!({}));
        assert_eq!(reload["isError"], false);
        assert_eq!(structured(&reload)["generation"], 1);
        assert_eq!(structured(&reload)["last_build_ms"], 25);

        let errors = call_tool(&server, "get_errors", json!({}));
        assert_eq!(errors["isError"], false);
        assert_eq!(structured(&errors)["errors"], json!([]));

        let trace = call_tool(&server, "get_request_trace", json!({}));
        assert_eq!(trace["isError"], false, "{trace}");
        assert_eq!(structured(&trace)["request_id"], "req-dev-helper");
        assert_eq!(structured(&trace)["status"], 200);
        let sent = received.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(sent.starts_with("GET /_iron/trace HTTP/1.1\r\n"), "{sent}");

        let listed = call_tool(&server, "list_routes", json!({}));
        assert_eq!(listed["isError"], false, "{listed}");
        assert!(structured(&listed)["routes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|route| route["path"] == "/posts/:id"));

        let check = call_tool(
            &server,
            "check_route",
            json!({ "method": "GET", "path": "/posts/42" }),
        );
        assert_eq!(check["isError"], false, "{check}");
        assert_eq!(structured(&check)["matched"], true);
        assert_eq!(structured(&check)["params"]["id"], "42");
    }

    #[test]
    fn core_state_is_reported_and_core_refusals_merge_into_get_errors() {
        let temp = Temp::new("core");
        let status = LiveReload::new();
        let core = Arc::new(std::sync::Mutex::new(crate::core::CoreState::new(&temp.0)));
        let server = start_server_with_core(&temp, status.clone(), 0, Arc::clone(&core));

        // Without a core/ folder the tool is a domain failure, not a JSON-RPC error.
        let unavailable = call_tool(&server, "get_core_state", json!({}));
        assert_eq!(unavailable["isError"], true, "{unavailable}");
        assert_eq!(structured(&unavailable)["error"], "core_unavailable");

        let mut state = crate::core::CoreState::new(&temp.0);
        state.record_synced(
            &crate::core::SyncReport {
                revision: "0123456789ab".to_string(),
                sha256: format!("{}0123", "0123456789ab".repeat(5)),
                app_up: iron_up::up::print(&iron_up::demo::blog_program()).unwrap(),
                source: "core/views/blog.rb".to_string(),
                views: vec![("core/views/blog.rb".to_string(), "ruby".to_string())],
                runtime_changed: true,
                files_written: vec!["src/generated_core.rs".to_string()],
                superseded_views: vec![],
                program: iron_up::demo::blog_program(),
            },
            true,
        );
        state.mark_serving(4);
        *core.lock().unwrap() = state;

        let current = call_tool(&server, "get_core_state", json!({}));
        assert_eq!(current["isError"], false, "{current}");
        let value = structured(&current);
        assert_eq!(value["revision"], "0123456789ab");
        assert_eq!(value["serving"]["generation"], 4);
        assert_eq!(value["serving"]["revision"], "0123456789ab");
        assert_eq!(value["serving"]["in_sync"], true);
        assert_eq!(value["views"][0]["language"], "ruby");
        assert_eq!(value["concepts"]["models"][0]["model"], "Post");
        assert_eq!(value["concepts"]["resources"][0]["segment"], "posts");
        assert_eq!(
            value["concepts"]["controllers"][0]["conditions"][0]["id"],
            "condition.PostsController.destroy"
        );
        assert_eq!(value["last_sync"]["ok"], true);
        assert_eq!(value["last_sync"]["superseded_views"], json!([]));
        assert!(value["error"].is_null());

        // The OpenAPI tool serves the last good tree without writing.
        let openapi = call_tool(&server, "get_core_openapi", json!({}));
        assert_eq!(openapi["isError"], false, "{openapi}");
        let document = structured(&openapi);
        assert_eq!(document["openapi"], "3.1.0");
        assert!(document["paths"]["/posts"]["get"].is_object());
        assert!(document["paths"]["/posts/{id}"]["delete"].is_object());

        let unavailable_preview = call_tool(
            &server,
            "preview_core_edit",
            json!({ "language": "up", "source": "" }),
        );
        assert_eq!(
            unavailable_preview["isError"], true,
            "{unavailable_preview}"
        );
        assert_eq!(
            structured(&unavailable_preview)["error"],
            "core_unavailable"
        );

        // A refused edit keeps the last good tree and adds a core error.
        core.lock().unwrap().record_refused(&crate::core::Refusal {
            message: "Rust-only: line 3: expected `end`".to_string(),
            file: "core/app.up".to_string(),
            line: Some(3),
            hint: None,
        });
        let refused = call_tool(&server, "get_core_state", json!({}));
        let value = structured(&refused);
        assert_eq!(value["revision"], "0123456789ab");
        assert_eq!(value["serving"]["in_sync"], false);
        assert_eq!(value["error"]["kind"], "core");
        assert_eq!(value["error"]["file"], "core/app.up");
        assert_eq!(value["error"]["line"], 3);
        assert_eq!(value["last_sync"]["ok"], false);

        let errors = call_tool(&server, "get_errors", json!({}));
        let listed = structured(&errors)["errors"].as_array().unwrap().clone();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0]["kind"], "core");
        assert_eq!(
            listed[0]["message"],
            "Rust-only: line 3: expected `end` (core/app.up:3)"
        );
        assert!(value["error"]["hint"].is_null());

        // A later build error is listed next to the core refusal; when the
        // build error clears, the refusal stays.
        status.failure("error[E0425]: boom".to_string());
        let errors = call_tool(&server, "get_errors", json!({}));
        let listed = structured(&errors)["errors"].as_array().unwrap().clone();
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert_eq!(listed[0]["kind"], "build");
        assert_eq!(listed[1]["kind"], "core");
        status.begin();
        status.success(Duration::from_millis(1));
        let errors = call_tool(&server, "get_errors", json!({}));
        let listed = structured(&errors)["errors"].as_array().unwrap().clone();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0]["kind"], "core");

        // The same text in both places is listed once, as the build error.
        core.lock().unwrap().record_refused(&crate::core::Refusal {
            message: "Rust-only: the build could not start".to_string(),
            file: "core/app.up".to_string(),
            line: None,
            hint: None,
        });
        status.failure("Rust-only: the build could not start (core/app.up)".to_string());
        let errors = call_tool(&server, "get_errors", json!({}));
        let listed = structured(&errors)["errors"].as_array().unwrap().clone();
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0]["kind"], "build");
    }

    #[test]
    fn openapi_and_preview_tools_work_on_a_core_app() {
        let temp = Temp::new("core-tools");
        let root = &temp.0;
        std::fs::create_dir_all(root.join("core/views")).unwrap();
        std::fs::write(
            root.join("src/routes.rs"),
            "use iron::prelude::*;\n\n#[rustfmt::skip]\npub fn draw(app: &mut Application) {\n    // iron:core begin\n    // iron:core end\n}\n",
        )
        .unwrap();
        let program = iron_up::demo::blog_program();
        let app_up = iron_up::up::print(&program).unwrap();
        std::fs::write(root.join("core/app.up"), &app_up).unwrap();
        std::fs::write(
            root.join("core/views/blog.rb"),
            iron_up::print(&program, iron_up::Language::Ruby).unwrap(),
        )
        .unwrap();
        let report = crate::core::sync(root).unwrap();
        let generated_before = std::fs::read_to_string(root.join("src/generated_core.rs")).unwrap();
        let mut state = crate::core::CoreState::new(&temp.0);
        state.record_synced(&report, false);
        let server = start_server_with_core(
            &temp,
            LiveReload::new(),
            0,
            Arc::new(std::sync::Mutex::new(state)),
        );

        let openapi = call_tool(&server, "get_core_openapi", json!({}));
        assert_eq!(openapi["isError"], false, "{openapi}");
        let document = structured(&openapi);
        assert_eq!(document["openapi"], "3.1.0");
        assert!(document["paths"]["/posts"]["get"].is_object());
        assert!(document["paths"]["/posts/{id}"]["patch"].is_object());
        assert_eq!(
            document["components"]["schemas"]["Post"]["x-iron-id-assigned"],
            true
        );

        // A good candidate previews what a sync would change and writes nothing.
        let candidate = app_up.replace(
            "  validate title present\n",
            "  validate title present\n  validate title length min 3 max 40\n",
        );
        assert_ne!(candidate, app_up);
        let good = call_tool(
            &server,
            "preview_core_edit",
            json!({ "language": "up", "source": candidate.clone() }),
        );
        assert_eq!(good["isError"], false, "{good}");
        let good = structured(&good);
        assert_eq!(good["ok"], true, "{good}");
        assert_eq!(good["runtime_changed"], true);
        assert_eq!(
            good["files_changed"],
            json!(["core/app.up", "core/views/blog.rb", "src/generated_core.rs"])
        );
        let revision = good["revision"].as_str().unwrap();
        assert_eq!(revision.len(), 12);
        assert_ne!(revision, report.revision);
        assert_eq!(good["sha256"].as_str().unwrap().len(), 64);
        assert_eq!(
            good["concepts"]["models"][0]["validation"][1]["rule"],
            "length"
        );
        assert_eq!(good["concepts"]["models"][0]["validation"][1]["min"], 3);
        assert_eq!(good["concepts"]["models"][0]["validation"][1]["max"], 40);
        assert_eq!(
            std::fs::read_to_string(root.join("core/app.up")).unwrap(),
            app_up
        );
        assert_eq!(
            std::fs::read_to_string(root.join("src/generated_core.rs")).unwrap(),
            generated_before
        );

        // Rubbish moves nothing either; `get_core_state` still shows the old tree.
        let bad = call_tool(
            &server,
            "preview_core_edit",
            json!({
                "language": "ruby",
                "source": "class PostsController < ApplicationController\n  def index\nend\n"
            }),
        );
        assert_eq!(bad["isError"], false, "{bad}");
        let bad = structured(&bad);
        assert_eq!(bad["ok"], false, "{bad}");
        assert_eq!(bad["error"]["file"], "candidate.rb");
        assert!(bad["error"]["line"].is_number());
        assert!(bad["error"]["hint"].is_null());
        assert!(bad["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("Rust-only: "));
        let state_now = call_tool(&server, "get_core_state", json!({}));
        assert_eq!(structured(&state_now)["revision"], json!(report.revision));

        // With the candidate on disk, MCP preview and dry_run agree exactly.
        std::fs::write(root.join("core/app.up"), &candidate).unwrap();
        let dry = crate::core::dry_run(root, None).unwrap();
        let parity_call = call_tool(
            &server,
            "preview_core_edit",
            json!({ "language": "up", "source": candidate }),
        );
        let parity = structured(&parity_call);
        assert_eq!(parity["ok"], true, "{parity}");
        assert_eq!(parity["files_changed"], json!(dry.files_changed));
        assert_eq!(parity["runtime_changed"], json!(dry.runtime_changed));
        assert_eq!(parity["revision"], json!(dry.revision));
        assert_eq!(parity["sha256"], json!(dry.sha256));
        std::fs::write(root.join("core/app.up"), &app_up).unwrap();

        // Bad arguments are JSON-RPC invalid params, not tool results.
        let wrong = rpc(
            &server,
            "tools/call",
            json!({
                "name": "preview_core_edit",
                "arguments": { "language": "go", "source": "" }
            }),
        );
        assert_eq!(wrong["error"]["code"], -32602, "{wrong}");
        let missing = rpc(
            &server,
            "tools/call",
            json!({
                "name": "preview_core_edit",
                "arguments": { "language": "up" }
            }),
        );
        assert_eq!(missing["error"]["code"], -32602, "{missing}");
        let wrong_type = rpc(
            &server,
            "tools/call",
            json!({
                "name": "preview_core_edit",
                "arguments": { "language": "up", "source": 5 }
            }),
        );
        assert_eq!(wrong_type["error"]["code"], -32602, "{wrong_type}");
        let extra = rpc(
            &server,
            "tools/call",
            json!({ "name": "get_core_openapi", "arguments": { "x": 1 } }),
        );
        assert_eq!(extra["error"]["code"], -32602, "{extra}");
    }

    #[test]
    fn preferred_port_uses_app_port_plus_one_without_override() {
        let saved = std::env::var_os("IRON_MCP_PORT");
        std::env::remove_var("IRON_MCP_PORT");
        assert_eq!(preferred_port(3000), 3001);
        assert_eq!(preferred_port(0), 0);
        assert_eq!(preferred_port(u16::MAX), 0);
        if let Some(value) = saved {
            std::env::set_var("IRON_MCP_PORT", value);
        }
    }

    // Keep `Path` referenced so an unused-import warning cannot appear if the
    // test helpers change in a later edit.
    #[allow(dead_code)]
    fn _path_marker(_: &Path) {}
}
