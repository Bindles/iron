//! Streaming and WebSocket tests through the Axum adapter.
//!
//! These tests do not open a dynamic library. They use the same guest bridge and
//! host service that a generation uses, with a source that forwards to the
//! bridge. That keeps the test deterministic while still exercising the real
//! Axum router, the real SSE body, and a real `tokio-tungstenite` client.
//!
//! The WebSocket test covers the adapter's route-level contract: a guest route
//! returns `101` plus a body stream, and the host turns each chunk into one
//! binary message. Axum's `WebSocketUpgrade` extractor is not bridged, because
//! its upgrade future belongs to the guest connection.

#![cfg(feature = "host")]

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, Sse};
use axum::response::Response as AxumResponse;
use axum::routing::get;
use axum::Router;
use base64::Engine as _;
use futures_util::{SinkExt as _, StreamExt as _};
use hotreload::guest::{StreamHandler, STATUS_OK, STATUS_STREAM_CLOSED};
use hotreload::protocol::{Request as ProtocolRequest, Response, StreamEvent};
use hotreload::{GenerationSource, HandleError};
use hotreload_axum::guest::{shutdown, streaming_handler};
use hotreload_axum::HotReloadService;
use hotreload_testkit::{free_port, wait_ready, HttpClient};
use sha1::{Digest, Sha1};
use tokio::sync::broadcast;
use tokio::time::timeout;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt as _;

static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct GuestSource(StreamHandler);

impl GenerationSource for GuestSource {
    fn handle(&self, _request: ProtocolRequest) -> Result<Response, HandleError> {
        Ok(Response::text(501, "this test source only streams"))
    }

    fn dispatch_stream(
        &self,
        request: ProtocolRequest,
        emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        let status = hotreload::guest::dispatch_stream_with(&self.0, request, emit);
        match status {
            STATUS_OK | STATUS_STREAM_CLOSED => Ok(()),
            other => Err(HandleError::Guest(other)),
        }
    }
}

fn source(router: Router) -> Arc<GuestSource> {
    Arc::new(GuestSource(streaming_handler(router)))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_sse_route_streams_through_the_adapter() {
    let _guard = TEST_LOCK.lock().await;
    shutdown();

    let (events, _) = broadcast::channel::<Option<Event>>(16);
    let events_for_route = events.clone();
    let app = Router::new().route(
        "/events",
        get(move || {
            let receiver = events_for_route.subscribe();
            async move {
                let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
                    match receiver.recv().await {
                        Ok(Some(event)) => Some((Ok::<Event, Infallible>(event), receiver)),
                        Ok(None) | Err(_) => None,
                    }
                });
                Sse::new(stream)
            }
        }),
    );

    let response = timeout(
        Duration::from_secs(5),
        HotReloadService::new(source(app)).oneshot(
            axum::http::Request::builder()
                .uri("/events")
                .header(header::ACCEPT, "text/event-stream")
                .body(Body::empty())
                .unwrap(),
        ),
    )
    .await
    .expect("the adapter answers before the timeout")
    .expect("the adapter answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );

    let mut chunks = response.into_body().into_data_stream();
    events
        .send(Some(Event::default().data("one")))
        .expect("first event");
    let first = timeout(Duration::from_secs(2), chunks.next())
        .await
        .expect("the first event arrives")
        .expect("the stream is open")
        .expect("the first event is valid");
    assert!(
        String::from_utf8_lossy(&first).contains("data: one"),
        "first chunk: {}",
        String::from_utf8_lossy(&first)
    );

    events
        .send(Some(Event::default().data("two")))
        .expect("second event");
    let second = timeout(Duration::from_secs(2), chunks.next())
        .await
        .expect("the second event arrives")
        .expect("the stream is still open")
        .expect("the second event is valid");
    assert!(
        String::from_utf8_lossy(&second).contains("data: two"),
        "second chunk: {}",
        String::from_utf8_lossy(&second)
    );

    drop(chunks);
    events.send(None).expect("a closing event");
    shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_raw_101_route_pushes_binary_frames_through_the_adapter() {
    let _guard = TEST_LOCK.lock().await;
    shutdown();

    let app = Router::new()
        .route("/ws", get(websocket_route))
        .route("/health", get(|| async { "ok" }));
    let port = free_port().expect("a free test port");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind the selected test port");
    let address = listener.local_addr().expect("listener address");
    let host = Router::new().fallback_service(HotReloadService::new(source(app)));
    let server = tokio::spawn(async move {
        axum::serve(listener, host)
            .await
            .expect("the test server runs");
    });

    wait_ready(port, "/health", Duration::from_secs(2)).expect("the test server becomes ready");
    let health = HttpClient::new(port).get("/health").expect("GET /health");
    assert_eq!(health.status(), 200);
    assert_eq!(health.text(), "ok");

    let (mut client, response) = connect_async(format!("ws://{address}/ws"))
        .await
        .expect("the WebSocket handshake succeeds");
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);

    let first = timeout(Duration::from_secs(2), client.next())
        .await
        .expect("the first frame arrives")
        .expect("the socket is open")
        .expect("the first frame is valid");
    assert_eq!(first, Message::Binary(b"one".to_vec().into()));

    let second = timeout(Duration::from_secs(2), client.next())
        .await
        .expect("the second frame arrives")
        .expect("the socket is still open")
        .expect("the second frame is valid");
    assert_eq!(second, Message::Binary(b"two".to_vec().into()));

    let _ = client.send(Message::Close(None)).await;
    server.abort();
    shutdown();
}

/// A route-level WebSocket handshake: the guest computes the accept key and
/// returns a body stream. This is not `axum::extract::ws::WebSocketUpgrade`;
/// that handler's upgrade is attached to the guest's own connection.
async fn websocket_route(headers: HeaderMap) -> AxumResponse {
    let key = headers
        .get("sec-websocket-key")
        .and_then(|value| value.to_str().ok())
        .expect("a WebSocket client sends a key");
    let accept = websocket_accept(key);
    let body = Body::from_stream(futures_util::stream::iter(vec![
        Ok::<Vec<u8>, std::io::Error>(b"one".to_vec()),
        Ok(b"two".to_vec()),
    ]));
    AxumResponse::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::UPGRADE, "websocket")
        .header(header::CONNECTION, "upgrade")
        .header("sec-websocket-accept", accept)
        .body(body)
        .expect("a valid 101 response")
}

fn websocket_accept(key: &str) -> String {
    const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut digest = Sha1::new();
    digest.update(key.as_bytes());
    digest.update(GUID.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest.finalize())
}
