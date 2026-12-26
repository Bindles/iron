//! The browser-refresh proxy for `iron dev --refresh`.
//!
//! The proxy listens on the application's public address and forwards each
//! request to the current child's private loopback port. [`LiveReload`] adds
//! the refresh client to an HTML response: a template edit reloads the page, a
//! stylesheet edit swaps styles in place, and a Rust edit reloads it after the
//! new child is running. While a rebuild or a new child starts, the old child
//! keeps serving; the proxy switches its upstream port only after the new child
//! answers. A failed build keeps the old page and shows the compiler error in
//! the overlay instead.
//!
//! A Content-Security-Policy does not stop the refresh and is not disabled.
//! When the policy already allows the client and both host connections, it is
//! left unchanged. Otherwise the only additions are one hash for the exact
//! client and narrow `connect-src` paths for the push stream and its fallback
//! poll. The proxy asks the child for an identity body so a compressed static
//! HTML page can still be inspected and injected.

use std::net::{SocketAddr, TcpListener as StdTcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::Response;
use axum::serve::ListenerExt;
use axum::Router;
use hotreload_axum::LiveReload;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;

use super::parse_env;

/// A loopback-only proxy that owns the public development address.
pub(super) struct Proxy {
    /// The address printed for the browser.
    address: SocketAddr,
    /// The private port of the child that currently owns new requests.
    upstream: Arc<AtomicU16>,
}

impl Proxy {
    /// The browser URL for the proxy's public address.
    pub(super) fn url(&self) -> String {
        display_url(self.address)
    }

    /// The private port the proxy forwards to now (tests inspect it before a
    /// real child replaces the initial reservation).
    #[cfg(test)]
    pub(super) fn child_port(&self) -> u16 {
        self.upstream.load(Ordering::Acquire)
    }

    /// Make a ready child the new upstream without rebinding the public port.
    pub(super) fn set_child_port(&self, port: u16) {
        self.upstream.store(port, Ordering::Release);
    }

    /// Reserve an unused loopback port for the next child.
    pub(super) fn reserve_child_port(&self) -> Result<u16, String> {
        free_loopback_port()
    }
}

/// Read the public bind from `HOST` and `PORT`.
///
/// Parent environment variables win over `.env`, matching
/// [`super::apply_environment`]. The child uses a private port; this address
/// belongs to the proxy only.
pub(super) fn proxy_bind(root: &Path) -> Result<String, String> {
    let host = configured_value(root, "HOST")
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let port = configured_port(root)?;
    Ok(join_host_port(host.trim(), port))
}

/// The application port from `PORT` (parent environment, then `.env`), or
/// `3000` when unset. `iron dev` uses it for the MCP preferred port and the
/// plain-mode request trace endpoint.
pub(super) fn configured_port(root: &Path) -> Result<u16, String> {
    let port = configured_value(root, "PORT").unwrap_or_else(|| "3000".to_string());
    port.trim()
        .parse()
        .map_err(|_| format!("PORT `{port}` is not a number; set a port such as 3000"))
}

/// Read one value from the parent environment, then from `.env`.
fn configured_value(root: &Path, key: &str) -> Option<String> {
    if let Ok(value) = std::env::var(key) {
        if !value.is_empty() {
            return Some(value);
        }
    }
    let contents = std::fs::read_to_string(root.join(".env")).ok()?;
    parse_env(&contents)
        .into_iter()
        .find_map(|(name, value)| (name == key).then_some(value))
}

/// Add brackets to a bare IPv6 host before adding a port.
fn join_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// A browser URL for a wildcard or loopback listener.
fn display_url(address: SocketAddr) -> String {
    let host = if address.ip().is_unspecified() {
        "127.0.0.1".to_string()
    } else if address.is_ipv6() {
        format!("[{}]", address.ip())
    } else {
        address.ip().to_string()
    };
    format!("http://{host}:{}", address.port())
}

/// Start the optional browser-refresh proxy.
///
/// Binding happens before the thread starts, so an occupied public port is a
/// normal `iron dev` error instead of a background panic. The child port is
/// chosen after the public listener is held, which keeps the two distinct even
/// when `PORT=0`.
#[cfg(test)]
pub(super) fn start_proxy(public: &str) -> Result<Proxy, String> {
    start_proxy_with_status(public, LiveReload::new(), None)
}

/// Start the optional browser-refresh proxy with the shared reload status
/// handle that the dev MCP bridge also reads. `public_dir`, when present, is
/// the application's `public/` directory: responses for files in it are sent
/// with `no-store`, so a reload or stylesheet swap never runs a cached copy.
pub(super) fn start_proxy_with_status(
    public: &str,
    status: LiveReload,
    public_dir: Option<PathBuf>,
) -> Result<Proxy, String> {
    let listener = StdTcpListener::bind(public)
        .map_err(|error| format!("could not bind browser refresh at {public}: {error}"))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("could not read browser refresh address: {error}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("could not prepare browser refresh listener: {error}"))?;
    let child_port = free_loopback_port()?;
    let upstream = Arc::new(AtomicU16::new(child_port));
    let server_upstream = Arc::clone(&upstream);
    let server_status = status;
    let server_public = public_dir.map(Arc::new);

    std::thread::Builder::new()
        .name("iron-dev-refresh".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("browser refresh could not start its runtime: {error}");
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(listener) => listener,
                    Err(error) => {
                        eprintln!("browser refresh listener failed: {error}");
                        return;
                    }
                };
                let app = proxy_router(server_upstream, server_status, server_public);
                // Axum does not set TCP_NODELAY on accepted sockets. Without
                // it, a small SSE event can wait on Nagle's algorithm behind
                // the previous write, adding a delayed-ACK stall before the
                // page reloads. The listener is our loopback dev server only.
                let listener = listener.tap_io(|stream| {
                    let _ = stream.set_nodelay(true);
                });
                if let Err(error) = axum::serve(listener, app).await {
                    eprintln!("browser refresh stopped: {error}");
                }
            });
        })
        .map_err(|error| format!("could not start browser refresh thread: {error}"))?;

    Ok(Proxy { address, upstream })
}

/// An unused loopback port for the child. The public listener is already bound.
fn free_loopback_port() -> Result<u16, String> {
    let listener = StdTcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("could not reserve an application port: {error}"))?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(|error| format!("could not read the application port: {error}"))
}

/// A router that forwards every request to the current child and adds the
/// refresh client. The upstream port is read per request, so a ready new child
/// takes new requests without rebinding the public listener.
fn proxy_router(
    upstream: Arc<AtomicU16>,
    status: LiveReload,
    public_dir: Option<Arc<PathBuf>>,
) -> Router {
    // `HttpConnector` leaves `TCP_NODELAY` off by default; enable it so
    // proxied requests are not held back by Nagle on the loopback hop either.
    let mut connector = HttpConnector::new();
    connector.set_nodelay(true);
    let client = Client::builder(TokioExecutor::new()).build(connector);
    let forward_status = status.clone();
    let app = Router::new().fallback(move |request: Request| {
        let client = client.clone();
        let port = upstream.load(Ordering::Acquire);
        let upstream = format!("127.0.0.1:{port}");
        let status = forward_status.clone();
        let public_dir = public_dir.clone();
        async move { forward(client, upstream, request, status, public_dir).await }
    });
    status.wrap(app)
}

/// Forward one HTTP request to the child and copy the response back.
async fn forward(
    client: Client<HttpConnector, Body>,
    upstream: String,
    request: Request,
    status: LiveReload,
    public_dir: Option<Arc<PathBuf>>,
) -> Response {
    let method = request.method().clone();
    let path = request
        .uri()
        .path_and_query()
        .map(|path| path.as_str())
        .unwrap_or("/")
        .to_string();
    let uri = match format!("http://{upstream}{path}").parse::<Uri>() {
        Ok(uri) => uri,
        Err(error) => return bad_gateway(format!("invalid proxy URI: {error}")),
    };
    let mut builder = Request::builder().method(request.method().clone()).uri(uri);
    if let Some(headers) = builder.headers_mut() {
        *headers = filtered_headers(request.headers());
        // The refresh layer cannot inspect a compressed body. Ask the child
        // for identity so a static HTML page under `public/` is reachable to
        // the injector; this is a loopback development proxy.
        headers.remove(header::ACCEPT_ENCODING);
    }
    let upstream_request = match builder.body(request.into_body()) {
        Ok(request) => request,
        Err(error) => return bad_gateway(format!("could not build the proxy request: {error}")),
    };
    match client.request(upstream_request).await {
        Ok(response) => {
            let (parts, body) = response.into_parts();
            // A 5xx from the child is a runtime failure of the serving
            // generation; the response itself is copied back untouched.
            if parts.status.is_server_error() {
                status.runtime_error(format!(
                    "HTTP {} from {} {}",
                    parts.status.as_u16(),
                    method,
                    path
                ));
            }
            let mut response = Response::new(Body::new(body));
            *response.status_mut() = parts.status;
            *response.headers_mut() = filtered_headers(&parts.headers);
            let public_file = public_dir
                .as_deref()
                .is_some_and(|root| is_public_file(root, &path));
            apply_reload_cache_headers(response.headers_mut(), public_file);
            response
        }
        Err(error) => bad_gateway(format!(
            "iron dev: the application is not ready on its private port ({error})"
        )),
    }
}

/// Override caching for responses the dev loop can replace. HTML and files
/// served from `public/` must be revalidated on every request, so a full
/// reload or stylesheet swap never runs stale code. Other responses keep
/// their cache headers and validators untouched.
fn apply_reload_cache_headers(headers: &mut HeaderMap, public_file: bool) {
    if !public_file && !is_html_response(headers) {
        return;
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.remove(header::ETAG);
    headers.remove(header::LAST_MODIFIED);
    headers.remove(header::EXPIRES);
}

fn is_html_response(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("text/html")
        })
}

/// Whether a request path resolves to an existing file under `public/`.
/// Query strings are ignored and traversal or encoded separators are refused.
fn is_public_file(root: &Path, request_path: &str) -> bool {
    let path = request_path
        .split(['?', '#'])
        .next()
        .unwrap_or(request_path);
    let Some(relative) = path.strip_prefix('/') else {
        return false;
    };
    if relative.is_empty() {
        return false;
    }
    let mut target = root.to_path_buf();
    for segment in relative.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return false;
        }
        let decoded = percent_decode(segment);
        if decoded.is_empty()
            || decoded == "."
            || decoded == ".."
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains('\0')
        {
            return false;
        }
        target.push(decoded);
    }
    target.is_file()
}

fn percent_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                decoded.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Copy headers except the connection-specific ones hyper already handled.
fn filtered_headers(headers: &HeaderMap) -> HeaderMap {
    let mut filtered = HeaderMap::new();
    for (name, value) in headers {
        if !is_hop_by_hop(name) {
            filtered.append(name.clone(), value.clone());
        }
    }
    filtered
}

fn is_hop_by_hop(name: &axum::http::HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

/// A small HTML page rather than a plain-text dead end. It carries a length so
/// `LiveReload` can inject the same poller; an open tab then recovers when the
/// first build or the restarted child becomes ready.
fn bad_gateway(message: String) -> Response {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>iron dev: waiting for the app</title></head><body><h1>Waiting for the application</h1><p>{}</p><p>This page reloads when the app is ready.</p></body></html>",
        html_escape(&message)
    );
    let length = body.len();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::BAD_GATEWAY;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&length.to_string()).expect("a body length is a valid header"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn html_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn read_response(stream: &mut std::net::TcpStream) -> String {
        use std::io::Read;
        let mut response = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => response.extend_from_slice(&buffer[..read]),
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&response).into_owned()
    }

    fn get(proxy: &Proxy, path: &str) -> String {
        get_with_headers(proxy, path, "")
    }

    fn get_with_headers(proxy: &Proxy, path: &str, extra_headers: &str) -> String {
        send_request(
            proxy,
            &format!(
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{extra_headers}\r\n"
            ),
        )
    }

    fn send_request(proxy: &Proxy, request: &str) -> String {
        use std::io::Write;
        let mut client = std::net::TcpStream::connect(proxy.address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        client.write_all(request.as_bytes()).unwrap();
        read_response(&mut client)
    }

    /// Read one whole request (head and body) from the child side.
    fn read_request(socket: &mut std::net::TcpStream) -> String {
        use std::io::Read;
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let read = socket.read(&mut chunk).unwrap_or(0);
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(head_end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
                if buffer.len() >= head_end + 4 + content_length(&head) {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&buffer).into_owned()
    }

    fn content_length(head: &str) -> usize {
        head.lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse().ok())
            .unwrap_or(0)
    }

    fn open_client_tag() -> &'static str {
        "<script src=\"/__hotreload.js\" data-hr-generation=\"0\" data-hr-inline-style=\"open\" defer></script>"
    }

    fn cache_public_dir(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "iron-refresh-{}-{label}-{:x}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0),
            std::sync::atomic::AtomicU64::new(0).fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("assets/app.js"), "console.log(\"new\");").unwrap();
        root
    }

    #[test]
    fn refresh_proxy_recovers_and_injects_the_client() {
        use std::io::{Read, Write};
        use std::sync::mpsc;

        let proxy = start_proxy("127.0.0.1:0").unwrap();

        // Before the child is listening, the browser gets a real HTML page
        // with the poller, not a plain 502 that cannot recover.
        let waiting = get(&proxy, "/");
        assert!(waiting.contains("Waiting for the application"), "{waiting}");
        assert!(waiting.contains(open_client_tag()), "{waiting}");

        let upstream = StdTcpListener::bind(("127.0.0.1", proxy.child_port())).unwrap();
        let (sent, received) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut socket, _) = upstream.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let read = socket.read(&mut buffer).unwrap_or(0);
            let _ = sent.send(String::from_utf8_lossy(&buffer[..read]).into_owned());
            let body = "<html><body>hello</body></html>";
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });

        let response = get_with_headers(&proxy, "/hello?x=1", "Accept-Encoding: gzip\r\n");
        assert!(response.contains("hello"), "{response}");
        assert!(response.contains(open_client_tag()), "{response}");
        let request = received.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(request.starts_with("GET /hello?x=1 "), "{request}");
        assert!(
            !request.to_ascii_lowercase().contains("accept-encoding"),
            "the refresh proxy must ask for an identity body: {request}"
        );
    }

    #[test]
    fn switching_the_child_port_moves_new_requests_to_the_new_generation() {
        use std::io::{Read, Write};

        let proxy = start_proxy("127.0.0.1:0").unwrap();
        let old_port = proxy.child_port();
        let old_upstream = StdTcpListener::bind(("127.0.0.1", old_port)).unwrap();
        let old_server = std::thread::spawn(move || {
            let (mut socket, _) = old_upstream.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = socket.read(&mut buffer);
            let body = "<html><body>old generation</body></html>";
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });

        let old = get(&proxy, "/");
        assert!(old.contains("old generation"), "{old}");
        old_server.join().unwrap();

        // The old child can still be bound while the new child starts. Only
        // after the switch do new requests reach the new upstream.
        let hold_old_port = StdTcpListener::bind(("127.0.0.1", old_port)).unwrap();
        let new_port = proxy.reserve_child_port().unwrap();
        assert_ne!(new_port, old_port);
        drop(hold_old_port);
        let new_upstream = StdTcpListener::bind(("127.0.0.1", new_port)).unwrap();
        let new_server = std::thread::spawn(move || {
            let (mut socket, _) = new_upstream.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = socket.read(&mut buffer);
            let body = "<html><body>new generation</body></html>";
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        proxy.set_child_port(new_port);

        let new = get(&proxy, "/");
        assert!(new.contains("new generation"), "{new}");
        new_server.join().unwrap();
    }

    #[test]
    fn a_csp_page_still_gets_the_refresh_client() {
        use std::io::{Read, Write};

        let proxy = start_proxy("127.0.0.1:0").unwrap();
        let upstream = StdTcpListener::bind(("127.0.0.1", proxy.child_port())).unwrap();
        std::thread::spawn(move || {
            let (mut socket, _) = upstream.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = socket.read(&mut buffer);
            let body = "<html><body>locked down</body></html>";
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Security-Policy: default-src 'none'\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });

        let response = get(&proxy, "/csp");
        assert!(response.contains("locked down"), "{response}");
        assert!(response.contains("script-src 'sha256-"), "{response}");
        assert!(
            response.contains("connect-src localhost/__hotreload/events"),
            "{response}"
        );
        assert!(
            response.contains("localhost/__hotreload/status"),
            "{response}"
        );
        assert!(
            response.contains("localhost/__hotreload/report"),
            "{response}"
        );
        assert!(
            response.contains("style-src 'sha256-"),
            "the overlay stylesheet is allowed by one hash: {response}"
        );
        assert!(
            !response.contains("unsafe-inline; script-src"),
            "{response}"
        );
        assert!(
            response.contains("data-hr-inline-style=\"guarded\""),
            "{response}"
        );
    }

    #[test]
    fn html_and_public_files_are_no_store_while_other_cache_headers_stay() {
        use std::io::{Read, Write};

        let public = cache_public_dir("headers");
        let proxy = start_proxy_with_status("127.0.0.1:0", LiveReload::new(), Some(public.clone()))
            .unwrap();
        let upstream = StdTcpListener::bind(("127.0.0.1", proxy.child_port())).unwrap();
        std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut socket, _)) = upstream.accept() else {
                    break;
                };
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let target = request.split_whitespace().nth(1).unwrap_or("/");
                let (content_type, body, cache, etag) = if target == "/page" {
                    (
                        "text/html; charset=utf-8",
                        "<html><body>page</body></html>",
                        "public, max-age=31536000, immutable",
                        "page",
                    )
                } else if target.starts_with("/assets/app.js") {
                    (
                        "application/javascript",
                        "console.log(\"new\");",
                        "public, max-age=31536000, immutable",
                        "js",
                    )
                } else if target == "/api/data" {
                    (
                        "application/json",
                        "{\"ok\":true}",
                        "private, max-age=60",
                        "api",
                    )
                } else {
                    (
                        "application/javascript",
                        "console.log(\"vendor\");",
                        "public, max-age=3600",
                        "vendor",
                    )
                };
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nCache-Control: {cache}\r\nETag: \"{etag}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });

        // HTML: the child's immutable cache life is replaced by no-store.
        let page = get(&proxy, "/page");
        let lower = page.to_ascii_lowercase();
        assert!(lower.contains("cache-control: no-store"), "{page}");
        assert!(!lower.contains("max-age=31536000"), "{page}");
        assert!(!lower.contains("etag:"), "{page}");
        assert!(page.contains(open_client_tag()), "{page}");

        // A public file maps to <root>/public/assets/app.js; the query string
        // used by the stylesheet lane is ignored.
        let asset = get(&proxy, "/assets/app.js?__hotreload=3");
        let lower = asset.to_ascii_lowercase();
        assert!(lower.contains("cache-control: no-store"), "{asset}");
        assert!(!lower.contains("max-age=31536000"), "{asset}");
        assert!(!lower.contains("etag:"), "{asset}");
        assert!(asset.ends_with("console.log(\"new\");"), "{asset}");

        // Non-HTML responses outside public/ keep their cache headers untouched.
        let api = get(&proxy, "/api/data");
        let lower = api.to_ascii_lowercase();
        assert!(
            lower.contains("cache-control: private, max-age=60"),
            "{api}"
        );
        assert!(lower.contains("etag: \"api\""), "{api}");

        let vendor = get(&proxy, "/vendor.js");
        let lower = vendor.to_ascii_lowercase();
        assert!(
            lower.contains("cache-control: public, max-age=3600"),
            "{vendor}"
        );
        assert!(lower.contains("etag: \"vendor\""), "{vendor}");
        let _ = std::fs::remove_dir_all(&public);
    }

    #[test]
    fn public_file_lookup_refuses_traversal_and_accepts_encoded_names() {
        let root = cache_public_dir("lookup");
        std::fs::write(root.join("with space.txt"), "x").unwrap();
        assert!(is_public_file(&root, "/assets/app.js"));
        assert!(is_public_file(&root, "/assets/app.js?x=1"));
        assert!(is_public_file(&root, "/with%20space.txt"));
        assert!(!is_public_file(&root, "/"));
        assert!(!is_public_file(&root, "/assets/missing.js"));
        assert!(!is_public_file(&root, "/../Cargo.toml"));
        assert!(!is_public_file(&root, "/%2e%2e/Cargo.toml"));
        assert!(!is_public_file(&root, "/assets%2fapp.js"));
        assert!(!is_public_file(&root, "assets/app.js"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_upstream_5xx_is_reported_as_a_runtime_error() {
        use std::io::{Read, Write};

        let proxy = start_proxy("127.0.0.1:0").unwrap();
        let upstream = StdTcpListener::bind(("127.0.0.1", proxy.child_port())).unwrap();
        std::thread::spawn(move || {
            let (mut socket, _) = upstream.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = socket.read(&mut buffer);
            let body = "boom";
            let _ = write!(
                socket,
                "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        });

        let response = get(&proxy, "/broken");
        assert!(response.starts_with("HTTP/1.1 500"), "{response}");
        assert!(response.ends_with("boom"), "{response}");
        let status = get(&proxy, "/__hotreload/status");
        assert!(status.contains("HTTP 500 from GET /broken"), "{status}");
    }

    /// A login form: the POST body reaches the app, the app's `Set-Cookie` and
    /// redirect reach the browser, and the next GET carries the cookie.
    #[test]
    fn a_form_post_keeps_its_body_cookie_and_redirect() {
        use std::io::Write;
        use std::sync::mpsc;

        let proxy = start_proxy("127.0.0.1:0").unwrap();
        let upstream = StdTcpListener::bind(("127.0.0.1", proxy.child_port())).unwrap();
        let (sent, received) = mpsc::channel();
        std::thread::spawn(move || {
            // The form submission. Save the request, then answer like a
            // sign-in that starts a session and redirects to the account page.
            let (mut socket, _) = upstream.accept().unwrap();
            let request = read_request(&mut socket);
            let _ = sent.send(request);
            write!(
                socket,
                "HTTP/1.1 303 See Other\r\nLocation: /account\r\nSet-Cookie: session=abc123; Path=/; HttpOnly\r\nSet-Cookie: remember=def456; Path=/; Max-Age=3600; HttpOnly\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            drop(socket);

            // The browser follows the redirect and sends the new cookie.
            let (mut socket, _) = upstream.accept().unwrap();
            let request = read_request(&mut socket);
            let _ = sent.send(request);
            let body = "<html><body>your account</body></html>";
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });

        let form = "email=ada%40example.com&password=a+b%26c";
        let response = send_request(
            &proxy,
            &format!(
                "POST /session HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{form}",
                form.len()
            ),
        );

        let forwarded = received.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            forwarded.starts_with("POST /session HTTP/1.1"),
            "{forwarded}"
        );
        assert!(
            forwarded
                .to_ascii_lowercase()
                .contains("content-type: application/x-www-form-urlencoded"),
            "{forwarded}"
        );
        let (head, body) = forwarded
            .split_once("\r\n\r\n")
            .expect("the forwarded POST has a head and a body");
        assert_eq!(
            body, form,
            "the form fields must reach the app unchanged: {forwarded}"
        );
        assert_eq!(content_length(head), form.len(), "{forwarded}");

        assert!(response.starts_with("HTTP/1.1 303 See Other"), "{response}");
        let lower = response.to_ascii_lowercase();
        assert!(lower.contains("location: /account"), "{response}");
        // Sign-in normally sets more than one cookie. Both must survive.
        assert!(
            lower.contains("set-cookie: session=abc123; path=/; httponly"),
            "{response}"
        );
        assert!(
            lower.contains("set-cookie: remember=def456; path=/; max-age=3600; httponly"),
            "{response}"
        );

        let page = get_with_headers(
            &proxy,
            "/account",
            "Cookie: session=abc123; remember=def456\r\n",
        );
        assert!(page.contains("your account"), "{page}");
        assert!(page.contains(open_client_tag()), "{page}");
        let forwarded = received.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            forwarded.starts_with("GET /account HTTP/1.1"),
            "{forwarded}"
        );
        assert!(
            forwarded
                .to_ascii_lowercase()
                .contains("cookie: session=abc123; remember=def456"),
            "{forwarded}"
        );
    }
}
