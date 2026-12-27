//! The worker-side Axum bridge.
//!
//! The C ABI is synchronous. Axum handlers are async, so the bridge owns a
//! current-thread Tokio runtime and blocks on `Router::oneshot` for each
//! request. It is called from the host's blocking pool, never on an async
//! worker thread, so blocking is expected rather than a stall.
//!
//! # Lifetime
//!
//! One process-wide slot owns the worker, which holds the router and the
//! runtime. [`handlers`] registers a worker and returns closures that hold
//! only weak references. Dropping a closure does not stop the runtime; a host
//! must call the exported `hot_reload_shutdown` hook (or [`shutdown`]) before
//! it unloads the library. A second registration replaces the first worker.
//!
//! The slot is a `static`, and Rust does not drop statics. So the hook is the
//! explicit reclaim path: it drops the registered worker, the runtime stops,
//! and a later call through an already-released handler returns `503` instead
//! of reaching a dead runtime.
//!
//! # Warm
//!
//! The first request after a swap used to build the runtime, the router state
//! and every layer, which is exactly the refresh the developer is watching.
//! [`warm`] pays that cost during the load instead: it builds the runtime and
//! sends one synthetic `GET /` through the router, so the handler the next
//! request reaches is already constructed.
//!
//! Warm is best effort and must not fail a generation that would otherwise
//! serve. A runtime failure returns `1`; the host decides whether to accept it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{HeaderName, HeaderValue, Method, Request as HttpRequest};
use axum::Router;
use bytes::Bytes;
use futures_util::StreamExt as _;
use hotreload::guest::{
    Handler, StreamHandler, StreamSink, STATUS_BAD_RESPONSE, STATUS_OK, STATUS_STREAM_CLOSED,
};
use hotreload::protocol::{self, MAX_BODY_BYTES};
use tokio::runtime::Runtime;
use tower::ServiceExt;

use crate::routes::{RouteTable, RouteTableHandle};

/// How long a dropped worker waits for its pending tasks before the runtime is
/// detached. A development host must not hang on a slow handler.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(100);

/// The one worker this library created. A worker library exports one handler,
/// so a second registration replaces the first instead of keeping a list.
static WORKER: Mutex<Option<Arc<Worker>>> = Mutex::new(None);

/// Convert an Axum router into the synchronous handler the ABI expects.
///
/// The returned closure remembers the router and builds its own current-thread
/// runtime on the first request, or during [`warm`] if the host asks. The
/// closure holds a weak reference to that worker; [`shutdown`] drops the strong
/// reference, so a released generation answers `503` instead of calling into a
/// stopped runtime.
///
/// # Panics
///
/// Creating the runtime happens lazily. A host that cannot create a Tokio
/// runtime gets a `500` response, not a panic.
pub fn handler(router: Router) -> impl Fn(protocol::Request) -> protocol::Response + Send + Sync {
    handlers(router).sync
}

/// The buffered and streaming handlers for one worker.
///
/// Both closures share one `Worker`, one router and one runtime. The export
/// macro stores them together so a generation never builds two runtimes.
pub struct Handlers {
    /// The v1 buffered handler.
    pub sync: Handler,
    /// The v2 streaming handler.
    pub stream: StreamHandler,
}

/// Build both handlers for one router.
///
/// The caller owns the result; the static slot keeps one strong reference
/// until [`shutdown`] or a new registration replaces it. The handlers hold
/// only a weak reference, so a shut-down worker answers `503` instead of
/// calling a stopped runtime.
pub fn handlers(router: Router) -> Handlers {
    handlers_with_table(router, None)
}

/// Build both handlers for a swappable route table.
///
/// The router is built once around [`RouteTable`]. A route-table generation
/// change calls [`swap_route_table`] to replace the table without rebuilding
/// the router, its layers or the worker runtime. The old table drops when the
/// last request that started on it finishes.
pub fn route_handlers(table: RouteTable) -> Handlers {
    let (router, handle) = crate::routes::swappable(table);
    handlers_with_table(router, Some(handle))
}

fn handlers_with_table(router: Router, table: Option<RouteTableHandle>) -> Handlers {
    let worker = Arc::new(Worker::new(router, table));
    let weak = Arc::downgrade(&worker);
    register(&worker);
    drop(worker);

    let sync_weak = weak.clone();
    let sync = Box::new(move |request| match sync_weak.upgrade() {
        Some(worker) => worker.handle(request),
        None => protocol::Response::text(503, "worker is shut down"),
    });

    let stream = Box::new(move |request, sink: &mut StreamSink| match weak.upgrade() {
        Some(worker) => worker.handle_stream(request, sink),
        None => {
            let response = protocol::Response::text(503, "worker is shut down");
            if !sink.head(&response) {
                return STATUS_STREAM_CLOSED;
            }
            if !sink.chunk(&response.body) {
                return STATUS_STREAM_CLOSED;
            }
            STATUS_OK
        }
    });
    Handlers { sync, stream }
}

/// Replace the current worker's route table in place.
///
/// Returns `true` when the registered worker was built from a [`RouteTable`]
/// and the table swapped. The router, layers and runtime stay built; the old
/// table drops when its last request finishes. Returns `false` when there is
/// no worker or the worker exports a fixed router.
pub fn swap_route_table(table: RouteTable) -> bool {
    let worker = lock_worker().clone();
    let Some(worker) = worker else {
        return false;
    };
    let Some(handle) = worker.table.as_ref() else {
        return false;
    };
    handle.swap(table);
    true
}

/// A streaming-only handler for a router. A test or a v2-only host can use it
/// without constructing the buffered closure.
pub fn streaming_handler(router: Router) -> StreamHandler {
    handlers(router).stream
}

/// Warm the current handler. `0` means ready, `1` means it failed, and `2`
/// means there was nothing to warm (already shut down).
///
/// The C ABI layer wraps this in `catch_unwind`, so a panic inside a router is
/// a refused warm, not an abort.
pub fn warm() -> i32 {
    // Warm blocks on the worker runtime, and blocking inside a runtime panics.
    // The loader calls warm on a plain thread, but a caller that is already
    // inside one gets a helper thread instead of a panic.
    if tokio::runtime::Handle::try_current().is_ok() {
        return std::thread::spawn(warm_workers).join().unwrap_or(1);
    }
    warm_workers()
}

fn warm_workers() -> i32 {
    let worker = lock_worker().clone();
    let Some(worker) = worker else {
        return 2;
    };
    if worker.warm() {
        0
    } else {
        1
    }
}

/// Drop the current handler and stop its runtime.
///
/// Returns `1` if a worker was released and `0` if there was none. A worker
/// with a request in flight is released when that request ends, so the runtime
/// may stop a moment after this returns.
///
/// This is what the exported `hot_reload_shutdown` symbol calls. A host calls
/// that symbol before it unloads a generation.
pub fn shutdown() -> usize {
    let worker = lock_worker().take();
    let released = usize::from(worker.is_some());
    // Drop outside the lock: a worker with an in-flight request waits for its
    // short shutdown grace, and a concurrent handler() must not block on it.
    drop(worker);
    released
}

// The exported `hot_reload_shutdown` symbol is emitted by the `export!` macro,
// not here. A `#[no_mangle]` function in this crate is a dependency of the
// worker cdylib, and the linker may drop it as unused. The macro puts the
// symbol in the worker crate itself, next to the four required exports.

fn register(worker: &Arc<Worker>) {
    let previous = lock_worker().replace(Arc::clone(worker));
    // Drop outside the lock for the same reason as shutdown.
    drop(previous);
}

fn lock_worker() -> MutexGuard<'static, Option<Arc<Worker>>> {
    WORKER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Worker {
    router: Router,
    /// The live route table when the worker was built from a [`RouteTable`].
    table: Option<RouteTableHandle>,
    /// `None` after shutdown. An `Arc` lets a request keep the runtime alive
    /// for the duration of its `block_on` without holding the lock.
    runtime: Mutex<Option<Arc<Runtime>>>,
    warmed: AtomicBool,
}

impl Worker {
    fn new(router: Router, table: Option<RouteTableHandle>) -> Worker {
        Worker {
            router,
            table,
            runtime: Mutex::new(None),
            warmed: AtomicBool::new(false),
        }
    }

    fn lock_runtime(&self) -> MutexGuard<'_, Option<Arc<Runtime>>> {
        self.runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn runtime(&self) -> Result<Arc<Runtime>, String> {
        let mut slot = self.lock_runtime();
        if let Some(runtime) = slot.as_ref() {
            return Ok(Arc::clone(runtime));
        }
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("could not start the worker runtime: {error}"))?,
        );
        *slot = Some(Arc::clone(&runtime));
        Ok(runtime)
    }

    /// Build the runtime and send one synthetic request through the router.
    ///
    /// A 404 is a fine result: the point is that the router, its layers and
    /// the runtime exist before the first real request. The answer is
    /// discarded.
    fn warm(&self) -> bool {
        if self.warmed.load(Ordering::SeqCst) {
            return true;
        }
        let Ok(runtime) = self.runtime() else {
            return false;
        };
        let Ok(request) = HttpRequest::builder()
            .method(Method::GET)
            .uri("/")
            .body(Body::empty())
        else {
            return false;
        };
        let router = self.router.clone();
        runtime.block_on(async move {
            let _ = router.oneshot(request).await;
        });
        self.warmed.store(true, Ordering::SeqCst);
        true
    }

    fn handle(&self, request: protocol::Request) -> protocol::Response {
        let runtime = match self.runtime() {
            Ok(runtime) => runtime,
            Err(error) => return protocol::Response::text(500, error),
        };
        match runtime.block_on(dispatch(self.router.clone(), request)) {
            Ok(response) => response,
            Err(error) => protocol::Response::text(500, format!("axum bridge failed: {error}")),
        }
    }

    /// Stream one response through the host's bounded callback.
    ///
    /// SSE bodies and WebSocket handshake bodies are read frame by frame. A
    /// normal body is read into one chunk, so a small response does not pay a
    /// frame loop. Backpressure is the host's callback: when its channel is
    /// full, this call blocks, and the router cannot run ahead.
    fn handle_stream(&self, request: protocol::Request, sink: &mut StreamSink) -> i32 {
        let runtime = match self.runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                let response = protocol::Response::text(500, error);
                if !sink.head(&response) || !sink.chunk(&response.body) {
                    return STATUS_STREAM_CLOSED;
                }
                return STATUS_OK;
            }
        };
        match runtime.block_on(stream_dispatch(self.router.clone(), request, sink)) {
            Ok(()) => STATUS_OK,
            Err(error) => {
                if !sink.has_head() {
                    let response =
                        protocol::Response::text(500, format!("axum bridge failed: {error}"));
                    if !sink.head(&response) || !sink.chunk(&response.body) {
                        return STATUS_STREAM_CLOSED;
                    }
                    return STATUS_OK;
                }
                STATUS_BAD_RESPONSE
            }
        }
    }

    /// Stop the runtime without ever blocking inside a runtime.
    ///
    /// `Runtime::shutdown_timeout` panics when it is called from inside a
    /// Tokio runtime, and the last `Arc` can be dropped on a worker thread.
    /// The stop therefore always runs on a fresh thread, and this call waits
    /// for it with a bound.
    fn stop_runtime(&self) {
        let runtime = self.lock_runtime().take();
        let Some(runtime) = runtime else {
            return;
        };
        // The hook runs after the last request, so this normally succeeds. If
        // a request still holds a clone, dropping the last Arc stops the
        // runtime when that request ends. The join is bounded because
        // `shutdown_timeout` is bounded.
        let _ = std::thread::spawn(move || {
            if let Ok(runtime) = Arc::try_unwrap(runtime) {
                runtime.shutdown_timeout(SHUTDOWN_GRACE);
            }
        })
        .join();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop_runtime();
    }
}

async fn dispatch(
    router: Router,
    request: protocol::Request,
) -> Result<protocol::Response, Box<dyn std::error::Error + Send + Sync>> {
    let request = http_request(request)?;
    let response = router.oneshot(request).await?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_string(), value.to_string()))
        })
        .collect();
    let body = to_bytes(response.into_body(), MAX_BODY_BYTES).await?;
    Ok(protocol::Response {
        status,
        headers,
        body,
    })
}

async fn stream_dispatch(
    router: Router,
    request: protocol::Request,
    sink: &mut StreamSink,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let request = http_request(request)?;
    let response = router.oneshot(request).await?;
    let status = response.status().as_u16();
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_string(), value.to_string()))
        })
        .collect();
    let streaming = status == 101
        || headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("content-type")
                && value
                    .split(';')
                    .next()
                    .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/event-stream"))
        });
    let head = protocol::Response {
        status,
        headers,
        body: Bytes::new(),
    };
    if !sink.head(&head) {
        return Ok(());
    }
    let body = response.into_body();
    if streaming {
        let mut chunks = body.into_data_stream();
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk?;
            if !sink.chunk(&chunk) {
                return Ok(());
            }
        }
    } else {
        let bytes = to_bytes(body, MAX_BODY_BYTES).await?;
        if !sink.chunk(&bytes) {
            return Ok(());
        }
    }
    Ok(())
}

fn http_request(
    request: protocol::Request,
) -> Result<HttpRequest<Body>, Box<dyn std::error::Error + Send + Sync>> {
    let method = Method::from_bytes(request.method.as_bytes())?;
    let uri: axum::http::Uri = request.uri.parse()?;
    let mut builder = HttpRequest::builder().method(method).uri(uri);
    for (name, value) in request.headers {
        let name = HeaderName::from_bytes(name.as_bytes())?;
        let value = HeaderValue::from_str(&value)?;
        builder = builder.header(name, value);
    }
    Ok(builder.body(Body::from(request.body))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use std::time::Instant;

    /// The worker slot is process-wide, so tests that use it must not run at
    /// the same time.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock() -> MutexGuard<'static, ()> {
        TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn app() -> Router {
        Router::new()
            .route("/", get(|| async { "hello" }))
            .route("/echo", post(|body: String| async move { body }))
    }

    async fn explode() -> axum::response::Response {
        panic!("router exploded during warm")
    }

    #[test]
    fn a_get_crosses_the_bridge() {
        let _guard = lock();
        shutdown();
        let handler = handler(app());
        let response = handler(protocol::Request::new("GET", "/"));
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[..], b"hello");
        shutdown();
    }

    #[test]
    fn a_body_and_unknown_route_are_normal_http() {
        let _guard = lock();
        shutdown();
        let handler = handler(app());
        let mut request = protocol::Request::new("POST", "/echo");
        request.body = Bytes::from_static(b"round trip");
        let response = handler(request);
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[..], b"round trip");

        let missing = handler(protocol::Request::new("GET", "/missing"));
        assert_eq!(missing.status, 404);
        shutdown();
    }

    #[test]
    fn warm_builds_the_runtime_and_the_next_request_still_works() {
        let _guard = lock();
        shutdown();
        let handler = handler(app());
        let started = Instant::now();
        assert_eq!(warm(), 0, "the registered worker warms");
        let elapsed = started.elapsed();
        println!("warm cost: {elapsed:?}");
        assert!(
            elapsed < Duration::from_secs(5),
            "warm must be bounded, took {elapsed:?}"
        );

        let response = handler(protocol::Request::new("GET", "/"));
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[..], b"hello");
        // A second warm is a no-op and still succeeds.
        assert_eq!(warm(), 0);
        shutdown();
    }

    #[test]
    fn warm_returns_2_when_nothing_is_registered() {
        let _guard = lock();
        shutdown();
        assert_eq!(warm(), 2);
    }

    /// A router that panics during the synthetic request must be a refused
    /// warm, not an abort. This is the exact contract the exported symbol
    /// wraps in `catch_unwind`.
    #[test]
    fn a_panicking_warm_is_refused() {
        let _guard = lock();
        shutdown();
        let panicking = Router::new().route("/", get(explode));
        let _handler = handler(panicking);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(warm));
        assert_eq!(result.unwrap_or(1), 1);
        shutdown();
    }

    #[test]
    fn shutdown_reclaims_the_runtime_and_releases_the_handler() {
        let _guard = lock();
        shutdown();

        let mut released = None;
        for round in 0..200 {
            let handler = handler(app());
            let response = handler(protocol::Request::new("GET", "/"));
            assert_eq!(response.status, 200, "round {round}");
            assert_eq!(&response.body[..], b"hello", "round {round}");
            assert_eq!(shutdown(), 1, "round {round}");
            if round == 199 {
                released = Some(handler);
            }
        }

        let released = released.expect("the last handler");
        assert_eq!(released(protocol::Request::new("GET", "/")).status, 503);
    }

    #[test]
    fn dropping_a_handler_does_not_stop_the_registered_worker() {
        let _guard = lock();
        shutdown();
        let handler = handler(app());
        drop(handler);
        assert_eq!(warm(), 0, "the worker outlives the closure");
        assert_eq!(shutdown(), 1);
    }

    #[test]
    fn a_second_handler_replaces_the_first() {
        let _guard = lock();
        shutdown();
        let first = handler(app());
        let second = handler(app());
        assert_eq!(first(protocol::Request::new("GET", "/")).status, 503);
        assert_eq!(second(protocol::Request::new("GET", "/")).status, 200);
        assert_eq!(shutdown(), 1);
    }

    #[test]
    fn swapping_the_route_table_drops_the_old_table_and_serves_the_new_one() {
        let _guard = lock();
        shutdown();

        let alive = Arc::new(());
        let old_alive = Arc::downgrade(&alive);
        let alive_for_route = Arc::clone(&alive);
        let first = RouteTable::new()
            .route(
                "/",
                get(move || {
                    let alive = Arc::clone(&alive_for_route);
                    async move {
                        let _keep = alive;
                        "one"
                    }
                }),
            )
            .route("/old", get(|| async { "old" }));
        let handlers = route_handlers(first);
        let handler = handlers.sync;
        drop(alive);
        assert!(old_alive.upgrade().is_some(), "the old table is live");

        let response = handler(protocol::Request::new("GET", "/"));
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[..], b"one");

        let swapped = swap_route_table(
            RouteTable::new()
                .route("/", get(|| async { "two" }))
                .route("/new", get(|| async { "new" })),
        );
        assert!(swapped, "a route-table worker swaps its table");
        assert!(
            old_alive.upgrade().is_none(),
            "the old route table must drop after the swap"
        );

        let response = handler(protocol::Request::new("GET", "/"));
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[..], b"two");
        let added = handler(protocol::Request::new("GET", "/new"));
        assert_eq!(added.status, 200);
        assert_eq!(&added.body[..], b"new");
        let gone = handler(protocol::Request::new("GET", "/old"));
        assert_eq!(gone.status, 404);
        shutdown();
    }

    #[test]
    fn a_fixed_router_worker_does_not_swap_a_route_table() {
        let _guard = lock();
        shutdown();
        let _handler = handler(app());
        assert!(!swap_route_table(RouteTable::new()));
        shutdown();
    }

    #[test]
    fn a_shut_down_worker_does_not_swap_a_route_table() {
        let _guard = lock();
        shutdown();
        assert!(!swap_route_table(RouteTable::new()));
    }

    #[test]
    fn twenty_warm_and_shutdown_cycles_leave_no_worker() {
        let _guard = lock();
        shutdown();
        for round in 0..20 {
            let handler = handler(app());
            assert_eq!(warm(), 0, "round {round}");
            assert_eq!(handler(protocol::Request::new("GET", "/")).status, 200);
            assert_eq!(shutdown(), 1, "round {round}");
        }
        assert_eq!(shutdown(), 0, "no worker is left to shut down");
    }

    /// Shutdown can arrive on a Tokio thread. `Runtime::shutdown_timeout`
    /// panics in that context, so the hook must move it to its own thread.
    #[test]
    fn bodies_keep_their_bytes_allocation_through_the_router() {
        let _guard = lock();
        shutdown();
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let route_seen = Arc::clone(&seen);
        let app = Router::new().route(
            "/echo",
            post(move |body: Bytes| {
                let seen = Arc::clone(&route_seen);
                async move {
                    seen.store(body.as_ptr() as usize, std::sync::atomic::Ordering::SeqCst);
                    body
                }
            }),
        );
        let handler = handler(app);
        let payload = Bytes::from(vec![5u8; 4096]);
        let pointer = payload.as_ptr() as usize;
        let mut request = protocol::Request::new("POST", "/echo");
        request.body = payload;
        let response = handler(request);
        assert_eq!(response.status, 200);
        assert_eq!(
            seen.load(std::sync::atomic::Ordering::SeqCst),
            pointer,
            "the guest must build the Axum body from the request Bytes without a copy"
        );
        assert_eq!(
            response.body.as_ptr() as usize,
            pointer,
            "the response body must keep the Axum Bytes allocation"
        );
        assert_eq!(response.body.len(), 4096);
        shutdown();
    }

    #[tokio::test]
    async fn shutdown_from_inside_a_runtime_does_not_panic() {
        let _guard = lock();
        shutdown();
        let _handler = handler(app());
        assert_eq!(warm(), 0);
        assert_eq!(shutdown(), 1);
    }
}
