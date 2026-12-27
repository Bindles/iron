//! The host-side Axum service.
//!
//! It forwards the method, URI, headers and complete request body. Request
//! extensions (`ConnectInfo`, axum `Extension` state and host-only middleware
//! values) are deliberately not in the wire envelope; use headers or
//! host-owned routes for those.
//!
//! A v2 generation sends a response head and then body chunks. The chunks feed
//! a bounded channel, so a slow client stalls the worker instead of growing an
//! unbounded buffer. SSE is passed through as it arrives. A `101` response
//! whose body is a data stream is upgraded by this service, and each body
//! chunk becomes one binary message. This is a route-level 101 contract, not
//! Axum's `WebSocketUpgrade` extractor: that extractor's upgrade future belongs
//! to the guest connection, which the host cannot take over.

use std::convert::Infallible;
use std::error::Error as _;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{to_bytes, Body, HttpBody as _};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Request, Response, StatusCode};
use axum::Router;
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use hotreload::protocol::{self, StreamEvent, MAX_BODY_BYTES};
use hotreload::{GenerationSource, LoadError, Reloader};
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use tower::Service;

/// How many body chunks may wait at each host stage. The worker callback feeds
/// a bounded standard channel; a forwarding thread moves events to a bounded
/// async channel for the response body. At most 17 body chunks are outstanding
/// (8 + 8 + the one in flight), then the worker blocks on its next emit.
const STREAM_BUFFER: usize = 8;

/// A worker that never sends a head must not leave a request hanging.
const STREAM_HEAD_TIMEOUT: Duration = Duration::from_secs(30);

/// A live Axum application that delegates every request to a generation.
///
/// `S` is normally [`Reloader`]. It is generic over
/// [`GenerationSource`](hotreload::GenerationSource) so a test or a custom
/// host can supply generations without opening a dynamic library.
pub struct HotReload<S = Reloader> {
    source: Arc<S>,
}

impl<S> Clone for HotReload<S> {
    fn clone(&self) -> Self {
        HotReload {
            source: Arc::clone(&self.source),
        }
    }
}

impl<S> HotReload<S> {
    /// Build a handle around a generation source.
    pub fn new(source: Arc<S>) -> HotReload<S> {
        HotReload { source }
    }

    /// The generation source, for a watcher that needs to call `reload`.
    ///
    /// `HotReload::open` hides the `Reloader` in the service; this returns the
    /// same `Arc`, so a development host can keep a handle for its watcher
    /// without constructing the reloader twice.
    pub fn source(&self) -> Arc<S> {
        Arc::clone(&self.source)
    }

    /// The service that serves requests from this source.
    pub fn service(self) -> HotReloadService<S> {
        HotReloadService {
            source: self.source,
        }
    }

    /// An Axum router whose fallback is the live generation.
    ///
    /// The caller can merge host-owned routes (health checks, static assets,
    /// authentication) around it.
    pub fn into_router(self) -> Router
    where
        S: GenerationSource + 'static,
    {
        Router::new().fallback_service(self.service())
    }
}

impl HotReload<Reloader> {
    /// Open a worker library and serve it.
    pub fn open(path: impl Into<std::path::PathBuf>) -> Result<HotReload<Reloader>, LoadError> {
        Ok(HotReload::new(Arc::new(Reloader::open(path)?)))
    }
}

impl<S> std::fmt::Debug for HotReload<S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HotReload")
            .field("source", &std::any::type_name::<S>())
            .finish()
    }
}

/// The tower service behind [`HotReload::into_router`].
pub struct HotReloadService<S = Reloader> {
    source: Arc<S>,
}

impl<S> Clone for HotReloadService<S> {
    fn clone(&self) -> Self {
        HotReloadService {
            source: Arc::clone(&self.source),
        }
    }
}

impl<S> HotReloadService<S> {
    /// Build a service from a source directly.
    pub fn new(source: Arc<S>) -> HotReloadService<S> {
        HotReloadService { source }
    }
}

impl<S> Service<Request<Body>> for HotReloadService<S>
where
    S: GenerationSource + 'static,
{
    type Response = Response<Body>;
    type Error = Infallible;
    type Future =
        Pin<Box<dyn std::future::Future<Output = Result<Response<Body>, Infallible>> + Send>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, mut request: Request<Body>) -> Self::Future {
        let source = Arc::clone(&self.source);
        Box::pin(async move {
            let upgrade =
                is_websocket_upgrade(request.headers()).then(|| hyper::upgrade::on(&mut request));
            let (parts, body) = request.into_parts();
            // Every GET, HEAD and empty POST has no body. Reading it would
            // still create a future and poll it, so the common case takes a
            // direct empty `Bytes`. A non-empty body keeps the `Bytes` that
            // `to_bytes` returned instead of copying it into a `Vec`.
            let body: Bytes = match body.size_hint().exact() {
                Some(0) => Bytes::new(),
                _ => match to_bytes(body, MAX_BODY_BYTES).await {
                    Ok(body) => body,
                    Err(error) => {
                        return Ok(error_response(
                            body_error_status(&error),
                            format!("could not read the request body: {error}"),
                        ))
                    }
                },
            };

            let headers = parts
                .headers
                .iter()
                .filter_map(|(name, value)| {
                    value
                        .to_str()
                        .ok()
                        .map(|value| (name.as_str().to_string(), value.to_string()))
                })
                .collect();
            let request = protocol::Request {
                method: parts.method.as_str().to_string(),
                uri: parts.uri.to_string(),
                headers,
                body,
            };

            // The worker callback runs inside the worker's own runtime, where
            // `blocking_send` would panic. A bounded standard channel is safe
            // there, and a plain forwarding thread moves its events onto the
            // async receiver. The cap is the backpressure limit either way.
            let (events, events_rx) = std::sync::mpsc::sync_channel::<StreamEvent>(STREAM_BUFFER);
            let (sender, mut receiver) = mpsc::channel::<StreamEvent>(STREAM_BUFFER);
            std::thread::Builder::new()
                .name("hotreload-stream".to_string())
                .spawn(move || {
                    while let Ok(event) = events_rx.recv() {
                        if sender.blocking_send(event).is_err() {
                            break;
                        }
                    }
                })
                .expect("start the stream forwarder");
            let error_sender = events.clone();
            // Dispatch is synchronous and may block on the worker's runtime;
            // keep it off the async worker threads. The bounded sender makes
            // the worker wait when the client reads slowly.
            tokio::task::spawn_blocking(move || {
                let result = source
                    .dispatch_stream(request, Box::new(move |event| events.send(event).is_ok()));
                if let Err(error) = result {
                    let _ = error_sender.send(StreamEvent::Error(error.to_string()));
                }
            });

            let head = match tokio::time::timeout(STREAM_HEAD_TIMEOUT, receiver.recv()).await {
                Ok(Some(StreamEvent::Head(head))) => head,
                Ok(Some(StreamEvent::Error(error))) => {
                    return Ok(error_response(StatusCode::INTERNAL_SERVER_ERROR, error))
                }
                Ok(Some(StreamEvent::Body(_))) => {
                    return Ok(error_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "the generation sent a body before its response head",
                    ))
                }
                Ok(None) => {
                    return Ok(error_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "the generation ended before sending a response head",
                    ))
                }
                Err(_) => {
                    return Ok(error_response(
                        StatusCode::GATEWAY_TIMEOUT,
                        "the generation did not send a response head in time",
                    ))
                }
            };

            if head.status == 101 {
                if let Some(upgrade) = upgrade {
                    tokio::spawn(pump_websocket(upgrade, receiver));
                    return Ok(protocol_response(head));
                }
            }
            Ok(streaming_response(head, receiver))
        })
    }
}

fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    let connection = headers
        .get_all(axum::http::header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case("upgrade"));
    let upgrade = headers
        .get_all(axum::http::header::UPGRADE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case("websocket"));
    connection && upgrade
}

fn streaming_response(
    head: protocol::Response,
    receiver: mpsc::Receiver<StreamEvent>,
) -> Response<Body> {
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|event| (event, receiver))
    })
    .filter_map(|event| async move {
        match event {
            StreamEvent::Body(bytes) => Some(Ok::<Bytes, std::io::Error>(bytes)),
            StreamEvent::Error(error) => Some(Err(std::io::Error::other(error))),
            StreamEvent::Head(_) => None,
        }
    });
    let mut response = protocol_response(head);
    *response.body_mut() = Body::from_stream(stream);
    response
}

async fn pump_websocket(upgrade: OnUpgrade, mut receiver: mpsc::Receiver<StreamEvent>) {
    let Ok(upgraded) = upgrade.await else {
        return;
    };
    let websocket =
        WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
    let (mut sink, mut input) = websocket.split();
    loop {
        tokio::select! {
            event = receiver.recv() => match event {
                Some(StreamEvent::Body(bytes)) => {
                    if sink.send(Message::Binary(bytes)).await.is_err() {
                        break;
                    }
                }
                Some(StreamEvent::Error(error)) => {
                    let _ = sink.send(Message::Text(error.into())).await;
                    break;
                }
                Some(StreamEvent::Head(_)) => {}
                None => {
                    let _ = sink.send(Message::Close(None)).await;
                    break;
                }
            },
            message = input.next() => match message {
                Some(Ok(Message::Close(frame))) => {
                    let _ = sink.send(Message::Close(frame)).await;
                    break;
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => break,
            },
        }
    }
}

fn body_error_status(error: &axum::Error) -> StatusCode {
    if error
        .source()
        .is_some_and(|source| source.is::<http_body_util::LengthLimitError>())
    {
        StatusCode::PAYLOAD_TOO_LARGE
    } else {
        StatusCode::BAD_REQUEST
    }
}

/// Convert a protocol response to Axum, skipping headers that are not valid
/// HTTP text rather than failing the whole response.
fn protocol_response(response: protocol::Response) -> Response<Body> {
    let status = if (100..=599).contains(&response.status) {
        StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let mut builder = Response::builder().status(status);
    for (name, value) in response.headers {
        let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        let Ok(value) = HeaderValue::from_str(&value) else {
            continue;
        };
        builder = builder.header(name, value);
    }
    builder
        .body(Body::from(response.body))
        .unwrap_or_else(|_| error_response(StatusCode::INTERNAL_SERVER_ERROR, "invalid response"))
}

fn error_response(status: StatusCode, message: impl Into<String>) -> Response<Body> {
    let mut response = Response::new(Body::from(message.into()));
    *response.status_mut() = status;
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use hotreload::HandleError;
    use tower::ServiceExt;

    struct Echo;

    impl GenerationSource for Echo {
        fn handle(&self, request: protocol::Request) -> Result<protocol::Response, HandleError> {
            Ok(protocol::Response::text(
                200,
                format!(
                    "{} {} ({})",
                    request.method,
                    request.uri,
                    request.body.len()
                ),
            ))
        }
    }

    #[tokio::test]
    async fn a_request_crosses_the_service_as_protocol_bytes() {
        let service = HotReloadService::new(Arc::new(Echo));
        let response = service
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/hello?x=1")
                    .body(Body::from("body"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"POST /hello?x=1 (4)");
    }

    #[tokio::test]
    async fn an_empty_body_takes_the_fast_path_and_still_crosses() {
        let service = HotReloadService::new(Arc::new(Echo));
        let response = service.oneshot(Request::new(Body::empty())).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"GET / (0)");
    }

    #[tokio::test]
    async fn an_empty_body_with_an_exact_zero_hint_is_not_polled() {
        use std::pin::Pin;
        use std::task::{Context as TaskContext, Poll};

        struct UnpolledEmpty;

        impl http_body::Body for UnpolledEmpty {
            type Data = Bytes;
            type Error = std::io::Error;

            fn poll_frame(
                self: Pin<&mut Self>,
                _context: &mut TaskContext<'_>,
            ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
                panic!("the empty-body fast path must not poll the body");
            }

            fn size_hint(&self) -> http_body::SizeHint {
                http_body::SizeHint::with_exact(0)
            }
        }

        let service = HotReloadService::new(Arc::new(Echo));
        let body = Body::new(UnpolledEmpty);
        let response = service.oneshot(Request::new(body)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"GET / (0)");
    }

    struct EchoBytes {
        seen: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl GenerationSource for EchoBytes {
        fn handle(&self, request: protocol::Request) -> Result<protocol::Response, HandleError> {
            self.seen.store(
                request.body.as_ptr() as usize,
                std::sync::atomic::Ordering::SeqCst,
            );
            Ok(protocol::Response::new(200, request.body))
        }
    }

    #[tokio::test]
    async fn bodies_keep_one_allocation_from_host_to_generation_and_back() {
        let payload = Bytes::from(vec![9u8; 4096]);
        let pointer = payload.as_ptr() as usize;
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let service = HotReloadService::new(Arc::new(EchoBytes {
            seen: Arc::clone(&seen),
        }));
        let response = service
            .oneshot(Request::new(Body::from(payload)))
            .await
            .unwrap();
        assert_eq!(
            seen.load(std::sync::atomic::Ordering::SeqCst),
            pointer,
            "the host must forward the request body without a copy"
        );
        let body = to_bytes(response.into_body(), 8192).await.unwrap();
        assert_eq!(
            body.as_ptr() as usize,
            pointer,
            "the response body must keep the generation's allocation"
        );
        assert_eq!(body.len(), 4096);
    }

    #[tokio::test]
    async fn a_protocol_error_is_a_500_not_a_broken_connection() {
        struct Broken;
        impl GenerationSource for Broken {
            fn handle(&self, _: protocol::Request) -> Result<protocol::Response, HandleError> {
                Err(HandleError::Guest(2))
            }
        }
        let service = HotReloadService::new(Arc::new(Broken));
        let response = service.oneshot(Request::new(Body::empty())).await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn an_oversized_body_is_a_413_not_a_generic_400() {
        let service = HotReloadService::new(Arc::new(Echo));
        let response = service
            .oneshot(Request::new(Body::from(vec![0u8; MAX_BODY_BYTES + 1])))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn the_stream_channel_applies_backpressure() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Chunks(Arc<AtomicUsize>);

        impl GenerationSource for Chunks {
            fn handle(&self, _: protocol::Request) -> Result<protocol::Response, HandleError> {
                Ok(protocol::Response::text(200, "buffered"))
            }

            fn dispatch_stream(
                &self,
                _: protocol::Request,
                mut emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
            ) -> Result<(), HandleError> {
                if !emit(StreamEvent::Head(protocol::Response::new(200, Vec::new()))) {
                    return Ok(());
                }
                for _ in 0..100 {
                    if !emit(StreamEvent::Body(Bytes::from(vec![7; 1024]))) {
                        return Ok(());
                    }
                    self.0.fetch_add(1, Ordering::SeqCst);
                }
                Ok(())
            }
        }

        let sent = Arc::new(AtomicUsize::new(0));
        let service = HotReloadService::new(Arc::new(Chunks(Arc::clone(&sent))));
        let response = service.oneshot(Request::new(Body::empty())).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        // The response is returned after the head. Nothing reads the body yet,
        // so the bounded channel must hold the source back instead of letting
        // all 100 chunks queue in memory.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let buffered = sent.load(Ordering::SeqCst);
        assert!(
            buffered < 100,
            "all {buffered} chunks queued; the channel is not bounded"
        );
        assert!(
            buffered <= STREAM_BUFFER * 2 + 1,
            "{buffered} chunks queued; the cap is {STREAM_BUFFER} per stage"
        );

        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(body.len(), 100 * 1024);
        assert_eq!(sent.load(Ordering::SeqCst), 100);
    }

    #[tokio::test]
    async fn a_host_route_never_reaches_a_generation() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct Counted(AtomicUsize);
        impl GenerationSource for Counted {
            fn handle(&self, _: protocol::Request) -> Result<protocol::Response, HandleError> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Ok(protocol::Response::text(200, "generation"))
            }
        }

        let source = Arc::new(Counted(AtomicUsize::new(0)));
        let app = Router::new()
            .route("/health", axum::routing::get(|| async { "ok" }))
            .route("/assets/app.css", axum::routing::get(|| async { "body{}" }))
            .fallback_service(HotReloadService::new(Arc::clone(&source)));

        for path in ["/health", "/assets/app.css"] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
        assert_eq!(
            source.0.load(Ordering::Relaxed),
            0,
            "a host-owned health or asset route must not cross the boundary"
        );

        // Everything the host does not own still reaches the generation.
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/posts")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(source.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn invalid_protocol_status_falls_back_to_500() {
        let response = protocol_response(protocol::Response::new(999, Vec::new()));
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
