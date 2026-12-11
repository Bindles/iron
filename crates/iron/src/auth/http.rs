use std::net::SocketAddr;

use axum::body::{to_bytes, Body as AxumBody};
use axum::extract::{ConnectInfo, Request as AxumRequest, State};
use axum::http::header::{self, HeaderValue};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::any;
use axum::Router;
use iron_auth_core::{Body as CoreBody, Reply, RequestData, MAX_REQUEST_BODY};

use crate::auth::service::{Auth, IronSession};
use crate::http::{Method, Request as IronRequest};

/// The axum router for the auth module.
///
/// The router is the neutral core's route table. It serves HTML and JSON from
/// the same paths, nested under [`AuthConfig::path_prefix`](super::AuthConfig::path_prefix).
pub fn router(auth: &Auth) -> Router {
    let prefix = auth.config().path_prefix.clone();
    let inner = Router::new()
        .route("/", any(dispatch))
        .route("/{*path}", any(dispatch))
        .with_state(auth.clone());
    Router::new().nest(&prefix, inner)
}

async fn dispatch(State(auth): State<Auth>, request: AxumRequest) -> Response {
    let (parts, body) = request.into_parts();
    let head = parts.method == axum::http::Method::HEAD;
    let bytes = match to_bytes(body, MAX_REQUEST_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => return text_response(PAYLOAD_TOO_LARGE),
    };
    let peer = parts
        .extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(address)| address.ip().to_string());
    let client_ip = if auth.config().trust_proxy_headers {
        RequestData::forwarded_client_ip(&parts.headers).or_else(|| peer.clone())
    } else {
        peer.clone()
    };
    let request = match RequestData::parse_with_client_ip(
        &parts,
        &bytes,
        auth.inner.core.config().path_prefix.as_str(),
        &auth.remember_cookie_name(),
        client_ip,
    ) {
        Ok(request) => request,
        Err(status) => {
            return text_response(TextStatus {
                status,
                message: status.canonical_reason().unwrap_or("Bad request."),
            })
        }
    };

    let mut iron_request = IronRequest::new(
        Method::parse(parts.method.as_str()).unwrap_or(Method::Get),
        parts
            .uri
            .path_and_query()
            .map(|value| value.as_str())
            .unwrap_or("/"),
    );
    for (name, value) in &parts.headers {
        if let Ok(value) = value.to_str() {
            iron_request.headers.append(name.as_str(), value);
        }
    }
    iron_request.body = bytes.to_vec();
    iron_request.remote_addr = peer;

    let mut bridge = IronSession::new(auth.sessions().load(&iron_request));
    let reply = auth.inner.core.handle(request, &mut bridge).await;

    let mut iron_response = crate::http::Response::default();
    let mut session = bridge.into_inner();
    auth.sessions().commit(&mut session, &mut iron_response);

    render(reply, iron_response, head)
}

fn render(reply: Reply, committed: crate::http::Response, head: bool) -> Response {
    let (body, content_type) = match reply.body {
        CoreBody::Empty => (AxumBody::empty(), None),
        CoreBody::Html(html) => (AxumBody::from(html), Some("text/html; charset=utf-8")),
        CoreBody::Json(value) => match serde_json::to_vec(&value) {
            Ok(bytes) => (
                AxumBody::from(bytes),
                Some("application/json; charset=utf-8"),
            ),
            Err(_) => {
                return text_response(TextStatus {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    message: "Response error.",
                })
            }
        },
    };
    let mut response = Response::new(body);
    *response.status_mut() = reply.status;
    for (name, value) in reply.headers {
        response.headers_mut().append(name, value);
    }
    if let Some(content_type) = content_type {
        if !response.headers().contains_key(header::CONTENT_TYPE) {
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        }
    }
    for cookie in reply.cookies {
        if let Ok(value) = HeaderValue::from_bytes(cookie.to_set_cookie().as_bytes()) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    for cookie in committed.headers.get_all("set-cookie") {
        if let Ok(value) = HeaderValue::from_str(cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    if head {
        *response.body_mut() = AxumBody::empty();
    }
    response
}

struct TextStatus {
    status: StatusCode,
    message: &'static str,
}

const PAYLOAD_TOO_LARGE: TextStatus = TextStatus {
    status: StatusCode::PAYLOAD_TOO_LARGE,
    message: "Request body is too large.",
};

fn text_response(text: TextStatus) -> Response {
    let mut response = Response::new(AxumBody::from(text.message));
    *response.status_mut() = text.status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    for (name, value) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
    ] {
        if let (Ok(name), Ok(value)) = (
            header::HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}
