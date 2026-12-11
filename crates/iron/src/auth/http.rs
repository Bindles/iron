use std::str;

use axum::body::{to_bytes, Body as AxumBody};
use axum::extract::{Request as AxumRequest, State};
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::any;
use axum::Router;
use iron_auth_core::{Body as CoreBody, Params, Reply, RequestData};

use crate::auth::service::{Auth, IronSession};
use crate::http::{Method, Request as IronRequest};

const MAX_AUTH_BODY: usize = 64 * 1024;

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
    let method = parts.method.clone();
    let head = method == axum::http::Method::HEAD;
    let wants_json = wants_json(&parts.headers, parts.uri.query());
    let content_type = content_type(&parts.headers);
    let bytes = match to_bytes(body, MAX_AUTH_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => return text_response(PAYLOAD_TOO_LARGE),
    };
    let mut params = parse_query(parts.uri.query());
    match parse_params(content_type.as_deref(), &bytes) {
        Ok(body) => {
            for (key, values) in body.iter() {
                for value in values {
                    params.insert(key.to_string(), value.clone());
                }
            }
        }
        Err(status) => {
            return text_response(TextStatus {
                status,
                message: status.canonical_reason().unwrap_or("Bad request."),
            })
        }
    }

    let csrf_submitted = header_string(&parts.headers, "x-csrf-token")
        .or_else(|| params.get("authenticity_token").map(str::to_string));
    let remember_token = cookie_value(&parts.headers, &auth.remember_cookie_name());
    let client_ip = client_ip(&parts.headers);
    let path = relative_path(
        auth.inner.core.config().path_prefix.as_str(),
        parts.uri.path(),
    );
    let iron_method = Method::parse(method.as_str()).unwrap_or(Method::Get);

    let mut iron_request = IronRequest::new(
        iron_method,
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

    let mut bridge = IronSession::new(auth.sessions().load(&iron_request));
    let request = RequestData {
        method,
        path,
        params,
        wants_json,
        csrf_submitted,
        client_ip,
        remember_token,
    };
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

fn relative_path(prefix: &str, path: &str) -> String {
    let path = path
        .strip_prefix(prefix)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        .unwrap_or(path);
    if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    }
}

fn wants_json(headers: &HeaderMap, query: Option<&str>) -> bool {
    let accepts_json = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("application/json"));
    let sends_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    let asks_json = query.is_some_and(|query| {
        query
            .split('&')
            .any(|pair| pair == "format=json" || pair == "format=JSON")
    });
    accepts_json || sends_json || asks_json
}

fn content_type(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or(value).trim().to_string())
}

fn parse_params(content_type: Option<&str>, body: &[u8]) -> Result<Params, StatusCode> {
    if body.is_empty() {
        return Ok(Params::new());
    }
    match content_type {
        Some("application/json") => parse_json(body),
        Some("application/x-www-form-urlencoded") | None => parse_form(body),
        Some(_) => Err(StatusCode::UNSUPPORTED_MEDIA_TYPE),
    }
}

fn parse_query(query: Option<&str>) -> Params {
    query.map(parse_pairs).unwrap_or_default()
}

fn parse_pairs(input: &str) -> Params {
    let mut params = Params::new();
    for pair in input.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode_form(key);
        if !key.is_empty() {
            params.insert(key, decode_form(value));
        }
    }
    params
}

fn parse_form(body: &[u8]) -> Result<Params, StatusCode> {
    let body = str::from_utf8(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok(parse_pairs(body))
}

fn decode_form(value: &str) -> String {
    let value = value.replace('+', " ");
    percent_encoding::percent_decode_str(&value)
        .decode_utf8_lossy()
        .into_owned()
}

fn parse_json(body: &[u8]) -> Result<Params, StatusCode> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let Some(object) = value.as_object() else {
        return Err(StatusCode::BAD_REQUEST);
    };
    let mut params = Params::new();
    for (key, value) in object {
        match value {
            serde_json::Value::String(value) => params.insert(key.clone(), value.clone()),
            serde_json::Value::Bool(value) => params.insert(key.clone(), value.to_string()),
            serde_json::Value::Number(value) => params.insert(key.clone(), value.to_string()),
            serde_json::Value::Null => {}
            _ => return Err(StatusCode::BAD_REQUEST),
        }
    }
    Ok(params)
}

fn header_string(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn client_ip(headers: &HeaderMap) -> Option<String> {
    header_string(headers, "x-forwarded-for")
        .and_then(|value| value.split(',').next().map(str::trim).map(str::to_string))
        .or_else(|| header_string(headers, "x-real-ip"))
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let header = headers.get(header::COOKIE)?.to_str().ok()?;
    header.split(';').find_map(|pair| {
        let (key, value) = pair.trim().split_once('=')?;
        (key == name).then(|| value.to_string())
    })
}
