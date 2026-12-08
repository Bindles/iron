//! The host-side Axum service.
//!
//! It forwards the method, URI, headers and complete body. Request extensions
//! (`ConnectInfo`, axum `Extension` state and host-only middleware values) are
//! deliberately not in the wire envelope; use headers or host-owned routes for
//! those. Streaming and WebSocket upgrades are also outside this service.

use std::convert::Infallible;
use std::error::Error as _;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::body::{to_bytes, Body};
use axum::http::{HeaderName, HeaderValue, Request, Response, StatusCode};
use axum::Router;
use hotreload::protocol::{self, MAX_BODY_BYTES};
use hotreload::{GenerationSource, HandleError, LoadError, Reloader};
use tower::Service;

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

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let source = Arc::clone(&self.source);
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let body = match to_bytes(body, MAX_BODY_BYTES).await {
                Ok(body) => body,
                Err(error) => {
                    return Ok(error_response(
                        body_error_status(&error),
                        format!("could not read the request body: {error}"),
                    ))
                }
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
                body: body.to_vec(),
            };

            // Dispatch is synchronous and may block on the worker's runtime;
            // keep it off the async worker threads.
            let response = tokio::task::spawn_blocking(move || source.handle(request)).await;
            match response {
                Ok(Ok(response)) => Ok(protocol_response(response)),
                Ok(Err(error)) => Ok(handle_error_response(&error)),
                Err(error) => Ok(error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("generation task failed: {error}"),
                )),
            }
        })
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

fn handle_error_response(error: &HandleError) -> Response<Body> {
    error_response(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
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

    #[test]
    fn invalid_protocol_status_falls_back_to_500() {
        let response = protocol_response(protocol::Response::new(999, Vec::new()));
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
