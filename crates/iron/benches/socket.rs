//! Socket-level benchmarks for real HTTP requests.
//!
//! The in-process suite (`benches/request.rs`) measures a router with no
//! transport. This target answers the next question: what does the same work
//! cost when it travels over a real TCP socket, through axum's HTTP parser and
//! writer, and when does the extra time come from?
//!
//! Each workload is measured twice in one process, on the same machine and
//! router: once through `Router::oneshot` (the in-process column) and once as
//! one HTTP/1.1 request on a keep-alive loopback connection to a running
//! `axum::serve` (the socket column). The connection is accepted and warmed
//! before timing; `accept` is not in the timed loop. The socket column includes
//! the client's request write, response read and header parse, and the server's
//! HTTP parse, dispatch and write. Both servers share one worker thread, so
//! scheduling noise is not a second variable. No TLS, proxy, or external load
//! generator is involved.
//!
//! Every number is machine-dependent. This target exists so the gap between
//! the two columns is visible on the machine that runs it, not to publish a
//! throughput ranking. `--smoke` runs a tiny fixed workload so CI can prove
//! the binary executes without spending benchmark time.

use std::hint::black_box;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use axum::body::Body as AxumBody;
use iron::prelude::*;
use tower::ServiceExt as _;

struct BenchController {
    ctx: Context,
}

#[iron::async_trait]
impl Controller for BenchController {
    iron::controller_context!();

    async fn index(&mut self) -> Result<Response> {
        Ok(Response::html("<h1>ok</h1>"))
    }
}

const BODY: &[u8] = b"<h1>ok</h1>";

/// Time `work` for `iterations` and return the microseconds per iteration.
fn time(iterations: usize, work: &mut impl FnMut()) -> f64 {
    let start = Instant::now();
    for _ in 0..iterations {
        work();
    }
    start.elapsed().as_nanos() as f64 / iterations as f64 / 1_000.0
}

/// Measure the in-process and socket forms together and return both medians.
///
/// Both forms run once per round, and the order swaps every round. A shared
/// host can get slower or faster during a run; pairing the samples stops a
/// one-way drift from always landing on the same column.
fn measure_pair(
    iterations: usize,
    rounds: usize,
    mut in_process: impl FnMut(),
    mut socket: impl FnMut(),
) -> (f64, f64) {
    let iterations = iterations.max(1);
    for _ in 0..16.min(iterations) {
        in_process();
        socket();
    }

    let mut local = Vec::with_capacity(rounds);
    let mut over_socket = Vec::with_capacity(rounds);
    for round in 0..rounds {
        let (first, second) = if round % 2 == 0 {
            (
                time(iterations, &mut in_process),
                time(iterations, &mut socket),
            )
        } else {
            let socket_time = time(iterations, &mut socket);
            (time(iterations, &mut in_process), socket_time)
        };
        local.push(first);
        over_socket.push(second);
    }
    local.sort_by(|left, right| left.total_cmp(right));
    over_socket.sort_by(|left, right| left.total_cmp(right));
    (local[local.len() / 2], over_socket[over_socket.len() / 2])
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// A blocking HTTP/1.1 client on one keep-alive connection.
///
/// The request bytes are built once, so the timed work is the exchange, not
/// formatting. Reading stops at `content-length`, so the connection stays open
/// and the next request reuses it, as a browser or a load generator would.
/// Every benchmark response is buffered, so a missing length is a bug in the
/// benchmark, not a case to guess at.
struct Client {
    stream: TcpStream,
    request: Vec<u8>,
    raw: Vec<u8>,
    body_start: usize,
    body_len: usize,
}

impl Client {
    fn connect(address: SocketAddr, request: Vec<u8>) -> Client {
        let stream = TcpStream::connect(address).expect("connect to the benchmark server");
        stream.set_nodelay(true).expect("TCP_NODELAY");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("read timeout");
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .expect("write timeout");
        let mut client = Client {
            stream,
            request,
            raw: Vec::with_capacity(16 * 1024),
            body_start: 0,
            body_len: 0,
        };
        // The first exchange opens the route, fills the static caches and
        // mints a cookie on the anonymous path. Timed rounds do not pay it.
        client.exchange();
        client
    }

    fn exchange(&mut self) -> usize {
        self.stream
            .write_all(&self.request)
            .expect("write the benchmark request");
        self.raw.clear();

        let mut header_end = None;
        let mut buffer = [0u8; 16 * 1024];
        loop {
            if header_end.is_none() {
                if let Some(position) = find(&self.raw, b"\r\n\r\n") {
                    header_end = Some(position);
                    self.body_len = content_length(&self.raw[..position]);
                    self.body_start = position + 4;
                }
            }
            if header_end.is_some() && self.raw.len() >= self.body_start + self.body_len {
                return self.body_len;
            }

            let read = self.stream.read(&mut buffer).expect("read the response");
            if read == 0 {
                panic!("server closed the connection before the response was complete");
            }
            self.raw.extend_from_slice(&buffer[..read]);
        }
    }

    fn body(&self) -> &[u8] {
        &self.raw[self.body_start..self.body_start + self.body_len]
    }

    fn has_header(&self, name: &str) -> bool {
        let head =
            std::str::from_utf8(&self.raw[..self.body_start]).expect("ASCII response headers");
        head.split("\r\n").any(|line| {
            line.split_once(':')
                .map(|(field, _)| field.eq_ignore_ascii_case(name))
                .unwrap_or(false)
        })
    }
}

/// The response's `content-length`, after checking that the status is 200.
fn content_length(head: &[u8]) -> usize {
    let head = std::str::from_utf8(head).expect("ASCII response headers");
    let mut length = None;
    for line in head.split("\r\n") {
        if line.starts_with("HTTP/1.1 ") {
            let status = line
                .split_whitespace()
                .nth(1)
                .and_then(|code| code.parse::<u16>().ok());
            assert_eq!(status, Some(200), "unexpected status in {line:?}");
        } else if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = Some(
                    value
                        .trim()
                        .parse::<usize>()
                        .expect("content-length is a number"),
                );
            }
        }
    }
    length.expect("a buffered benchmark response has a content-length")
}

fn check_body(client: &Client, expected: &[u8], workload: &str) {
    assert_eq!(
        client.body(),
        expected,
        "{workload}: the server answered a different body"
    );
}

fn get(path: &str, cookie: Option<&str>) -> axum::http::Request<AxumBody> {
    let mut builder = axum::http::Request::builder()
        .method("GET")
        .uri(path)
        .header("host", "localhost");
    if let Some(cookie) = cookie {
        builder = builder.header("cookie", cookie);
    }
    builder.body(AxumBody::empty()).expect("axum request")
}

fn socket_request(path: &str, cookie: Option<&str>) -> Vec<u8> {
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n");
    if let Some(cookie) = cookie {
        request.push_str(&format!("Cookie: {cookie}\r\n"));
    }
    request.push_str("\r\n");
    request.into_bytes()
}

fn print_row(workload: &str, in_process: f64, socket: f64) {
    println!(
        "{workload:<34} {in_process:>10.2} {socket:>10.2} {:>+11.2}",
        socket - in_process
    );
}

fn main() {
    let smoke = std::env::args().any(|argument| argument == "--smoke");
    let (iterations, static_iterations, rounds) = if smoke { (2, 2, 1) } else { (1_000, 300, 7) };

    // A 64 KiB asset, the same size the in-process static row uses.
    let public = std::env::temp_dir().join(format!("iron-socket-bench-{}", std::process::id()));
    std::fs::create_dir_all(&public).expect("benchmark public directory");
    let css = "a".repeat(64 * 1024);
    std::fs::write(public.join("app.css"), &css).expect("benchmark asset");

    let config = Config::new("socket-bench")
        .with_environment(Environment::Test)
        .with_public(&public)
        .without_csrf();
    let mut app = Application::with_config(config).expect("benchmark application");
    app.routes().root::<BenchController>("index");

    let router = app.build_router();

    // An existing session, created through the same store the server uses.
    let mut session = app.sessions().load(&Request::get("/"));
    let mut response = Response::ok();
    app.sessions().commit(&mut session, &mut response);
    let cookie = format!("{}={}", app.sessions().cookie_name(), session.id());

    // One definition for the lower-bound route, used by the server and the
    // in-process column, so the two cannot drift apart.
    let plain = plain_router();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("benchmark runtime");

    let (iron_address, axum_address) = runtime.block_on(async {
        let iron_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind iron");
        let axum_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind axum");
        let iron_address = iron_listener.local_addr().expect("iron address");
        let axum_address = axum_listener.local_addr().expect("axum address");

        // `Application::run` serves the same router with connect info; using
        // it here keeps the benchmark on the production serving path.
        let iron_router = router.clone();
        runtime.spawn(async move {
            axum::serve(
                iron_listener,
                iron_router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .expect("iron server");
        });

        let plain_server = plain.clone();
        runtime.spawn(async move {
            axum::serve(
                axum_listener,
                plain_server.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .expect("plain axum server");
        });

        (iron_address, axum_address)
    });

    // Warm each connection (and the static cache) before the timed rounds,
    // and prove every workload reached the answer it is meant to measure.
    let mut iron_client = Client::connect(iron_address, socket_request("/", None));
    check_body(&iron_client, BODY, "GET /");
    let mut existing = Client::connect(iron_address, socket_request("/", Some(&cookie)));
    check_body(&existing, BODY, "GET / existing session");
    assert!(
        !existing.has_header("set-cookie"),
        "the existing session must be found, not minted again"
    );
    let mut asset = Client::connect(iron_address, socket_request("/app.css", None));
    check_body(&asset, css.as_bytes(), "GET /app.css");
    let mut axum_client = Client::connect(axum_address, socket_request("/", None));
    check_body(&axum_client, b"ok", "GET / axum");

    println!("iron socket benchmarks — median microseconds per request, lower is better");
    println!("one keep-alive connection on loopback; both servers share one worker thread");
    println!("in-process is the same router through Router::oneshot, same process");
    println!(
        "{iterations} requests per round, {rounds} rounds, median shown ({static_iterations} for the 64 KiB row)"
    );
    println!("machine-dependent numbers; run with `--smoke` for a fast CI check\n");
    println!(
        "{:<34} {:>10} {:>10} {:>11}",
        "workload", "in-process", "socket", "extra"
    );
    let (in_process, over_socket) = measure_pair(
        iterations,
        rounds,
        || {
            let response = runtime
                .block_on(router.clone().oneshot(get("/", None)))
                .expect("dispatch");
            black_box(response.status());
        },
        || {
            black_box(iron_client.exchange());
        },
    );
    print_row("GET / (new session)", in_process, over_socket);

    let (in_process, over_socket) = measure_pair(
        iterations,
        rounds,
        || {
            let response = runtime
                .block_on(router.clone().oneshot(get("/", Some(&cookie))))
                .expect("dispatch");
            black_box(response.status());
        },
        || {
            black_box(existing.exchange());
        },
    );
    print_row("GET / (existing session)", in_process, over_socket);

    let (in_process, over_socket) = measure_pair(
        static_iterations,
        rounds,
        || {
            let response = runtime
                .block_on(router.clone().oneshot(get("/app.css", None)))
                .expect("dispatch");
            black_box(response.status());
        },
        || {
            black_box(asset.exchange());
        },
    );
    print_row("GET /app.css 64 KiB", in_process, over_socket);

    let (in_process, over_socket) = measure_pair(
        iterations,
        rounds,
        || {
            let response = runtime
                .block_on(plain.clone().oneshot(get("/", None)))
                .expect("axum dispatch");
            black_box(response.status());
        },
        || {
            black_box(axum_client.exchange());
        },
    );
    print_row("GET / (axum plain)", in_process, over_socket);

    std::fs::remove_dir_all(&public).ok();
}

/// The lower-bound route the socket column compares against: no controller.
fn plain_router() -> axum::Router {
    axum::Router::new().route("/", axum::routing::get(|| async { "ok" }))
}
