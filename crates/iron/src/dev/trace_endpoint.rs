//! The development trace endpoint: `GET` and `DELETE /_iron/trace`.
//!
//! The endpoint serves the same schema-1 JSON document as the viewer and the
//! CLI. It is mounted only when [`Config::is_development`] is true, and it
//! answers only loopback peers: a request from any other address gets a 404,
//! even in development.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, Query, Request};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;

use crate::config::Config;
use crate::middleware::trace::TraceBuffer;

/// The path of the development trace endpoint.
pub(crate) const PATH: &str = "/_iron/trace";

/// The header the in-process test client uses to carry a request's peer.
const REMOTE_ADDR_HEADER: &str = "x-iron-remote-addr";

/// Build the router that serves the development trace endpoint.
///
/// The router checks the environment and the peer on every request. In a
/// non-development configuration it returns 404 even if it is registered, so
/// a production app never exposes the trace buffer.
pub(crate) fn router(buffer: TraceBuffer, config: &Config) -> Router {
    let development = config.is_development();
    let read_buffer = buffer.clone();
    let clear_buffer = buffer;
    Router::new().route(
        PATH,
        get(
            move |query: Query<HashMap<String, String>>, request: Request| {
                let buffer = read_buffer.clone();
                async move {
                    let Query(query) = query;
                    read_trace(&buffer, development, &query, &request)
                }
            },
        )
        .delete(move |request: Request| {
            let buffer = clear_buffer.clone();
            async move { clear_traces(&buffer, development, &request) }
        }),
    )
}

fn read_trace(
    buffer: &TraceBuffer,
    development: bool,
    query: &HashMap<String, String>,
    request: &Request,
) -> Response {
    if !development || !is_local(request) {
        return not_found();
    }
    let trace = match query.get("request_id") {
        Some(id) => buffer.by_request_id(id),
        None => buffer.latest(),
    };
    match trace {
        Some(trace) => match trace.to_json() {
            Ok(body) => (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json")],
                body,
            )
                .into_response(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        },
        None => not_found(),
    }
}

fn clear_traces(buffer: &TraceBuffer, development: bool, request: &Request) -> Response {
    if !development || !is_local(request) {
        return not_found();
    }
    buffer.clear();
    StatusCode::NO_CONTENT.into_response()
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

/// Whether the request came from a loopback peer.
///
/// The real server records the socket peer as `ConnectInfo<SocketAddr>` on
/// the request. The in-process test client carries it in the internal
/// `x-iron-remote-addr` header instead. A request with neither (an in-process
/// call with no remote address) is local. An unparseable peer header is not
/// local, so a malformed value can never open the endpoint.
fn is_local(request: &Request) -> bool {
    if let Some(ConnectInfo(address)) = request.extensions().get::<ConnectInfo<SocketAddr>>() {
        return is_loopback(address.ip());
    }
    match request.headers().get(REMOTE_ADDR_HEADER) {
        Some(value) => value
            .to_str()
            .ok()
            .and_then(|text| text.trim().parse::<IpAddr>().ok())
            .is_some_and(is_loopback),
        None => true,
    }
}

fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ipv4) => ipv4.is_loopback(),
        IpAddr::V6(ipv6) => {
            ipv6.is_loopback() || ipv6.to_ipv4_mapped().is_some_and(|ipv4| ipv4.is_loopback())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Environment;
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::Request as HttpRequest;
    use tower::ServiceExt;

    fn buffer_with_trace() -> TraceBuffer {
        let buffer = TraceBuffer::new(4);
        let mut trace = iron_trace::Trace::new("req-unit", "GET", "/", "2026-12-15T00:00:00.000Z");
        trace.finish(200, 0.0);
        buffer.push(trace);
        buffer
    }

    fn get_request(remote: Option<SocketAddr>) -> HttpRequest<Body> {
        let mut request = HttpRequest::builder()
            .uri(PATH)
            .body(Body::empty())
            .unwrap();
        if let Some(remote) = remote {
            request.extensions_mut().insert(ConnectInfo(remote));
        }
        request
    }

    #[test]
    fn loopback_peers_are_local_and_others_are_not() {
        for local in ["127.0.0.1", "127.4.5.6", "::1", "::ffff:127.0.0.1"] {
            assert!(is_loopback(local.parse().unwrap()), "{local} is loopback");
        }
        for remote in ["10.0.0.1", "192.168.1.20", "203.0.113.9", "::ffff:10.0.0.1"] {
            assert!(
                !is_loopback(remote.parse().unwrap()),
                "{remote} is not loopback"
            );
        }
    }

    #[tokio::test]
    async fn a_connect_info_peer_must_be_loopback() {
        let config = Config::new("trace-endpoint")
            .with_environment(Environment::Development)
            .without_csrf();
        let router = router(buffer_with_trace(), &config);

        let remote = SocketAddr::from(([203, 0, 113, 5], 5000));
        let response = router
            .clone()
            .oneshot(get_request(Some(remote)))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let local = SocketAddr::from(([127, 0, 0, 1], 5000));
        let response = router.oneshot(get_request(Some(local))).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_production_router_returns_404_even_with_a_trace() {
        let config = Config::new("trace-endpoint")
            .with_environment(Environment::Production)
            .without_csrf();
        let response = router(buffer_with_trace(), &config)
            .oneshot(get_request(None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
