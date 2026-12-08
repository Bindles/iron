//! The worker-side Axum bridge.
//!
//! The C ABI is synchronous. Axum handlers are async, so the bridge owns a
//! current-thread Tokio runtime and blocks on `Router::oneshot` for each
//! request. It is called from the host's blocking pool, never on an async
//! worker thread, so blocking is expected rather than a stall.

use std::sync::OnceLock;

use axum::body::{to_bytes, Body};
use axum::http::{HeaderName, HeaderValue, Method, Request as HttpRequest, Uri};
use axum::Router;
use hotreload::protocol::{self, MAX_BODY_BYTES};
use tower::ServiceExt;

/// Convert an Axum router into the synchronous handler the ABI expects.
///
/// The returned closure builds a fresh request from the protocol envelope,
/// calls the router once, and converts the response back. A router that is not
/// ready for a particular request (a 404, a method mismatch) is still a normal
/// HTTP response, not an error.
///
/// # Panics
///
/// Creating the runtime happens lazily on the first request. A host that
/// cannot create a Tokio runtime gets a `500` response, not a panic.
pub fn handler(router: Router) -> impl Fn(protocol::Request) -> protocol::Response + Send + Sync {
    move |request| {
        let runtime = match runtime() {
            Ok(runtime) => runtime,
            Err(error) => return protocol::Response::text(500, error),
        };
        match runtime.block_on(dispatch(router.clone(), request)) {
            Ok(response) => response,
            Err(error) => protocol::Response::text(500, format!("axum bridge failed: {error}")),
        }
    }
}

fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    static RUNTIME: OnceLock<Result<tokio::runtime::Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("could not start the worker runtime: {error}"))
        })
        .as_ref()
        .map_err(Clone::clone)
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
        body: body.to_vec(),
    })
}

fn http_request(
    request: protocol::Request,
) -> Result<HttpRequest<Body>, Box<dyn std::error::Error + Send + Sync>> {
    let method = Method::from_bytes(request.method.as_bytes())?;
    let uri: Uri = request.uri.parse()?;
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

    fn app() -> Router {
        Router::new()
            .route("/", get(|| async { "hello" }))
            .route("/echo", post(|body: String| async move { body }))
    }

    #[test]
    fn a_get_crosses_the_bridge() {
        let handler = handler(app());
        let response = handler(protocol::Request::new("GET", "/"));
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
    }

    #[test]
    fn a_body_and_unknown_route_are_normal_http() {
        let handler = handler(app());
        let mut request = protocol::Request::new("POST", "/echo");
        request.body = b"round trip".to_vec();
        let response = handler(request);
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"round trip");

        let missing = handler(protocol::Request::new("GET", "/missing"));
        assert_eq!(missing.status, 404);
    }
}
