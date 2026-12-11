//! Axum adapter for `iron-auth-core`.
//!
//! The host owns the `tower-sessions` layer. This crate turns an Axum request
//! into the core's neutral values, loads the host session, calls `Auth::handle`,
//! and maps the neutral reply back. It does not own auth policy.

use std::fmt::Display;
use std::net::SocketAddr;

use async_trait::async_trait;
use axum::body::{to_bytes, Body as AxumBody};
use axum::extract::{ConnectInfo, Request, State};
use axum::response::Response;
use axum::routing::any;
use axum::Router;
use http::header::{self, HeaderValue};
use http::{Method, StatusCode};
use iron_auth_core::{
    Auth, AuthError, Body, PublicUser, Reply, RequestData, Session, SessionError, MAX_REQUEST_BODY,
};
use tower_sessions::Session as TowerSession;
use uuid::Uuid;

const CSRF_KEY: &str = "auth.csrf";

/// Build the auth router.
///
/// The router includes `AuthConfig::path_prefix` and can be merged into an Axum
/// app. The app must add a `tower-sessions` layer with the same session name as
/// `CookieConfig::session_name`. Serve it with
/// `into_make_service_with_connect_info::<SocketAddr>()` so the login throttle
/// can key the socket peer; without that extension the IP key is skipped.
pub fn router(auth: Auth) -> Router {
    let prefix = auth.config().path_prefix.clone();
    let inner = Router::new()
        .route("/", any(dispatch))
        .route("/{*path}", any(dispatch))
        .with_state(auth);
    Router::new().nest(&prefix, inner)
}

/// Read the current user from a host session.
///
/// This is the application-route convenience. The core remains the only place
/// that decides whether the session is valid.
pub async fn current_user(
    auth: &Auth,
    session: &TowerSession,
) -> Result<Option<PublicUser>, AuthError> {
    let bridge = Bridge::read(session).await.map_err(|_| session_error())?;
    auth.current_user(&bridge).await
}

#[axum::debug_handler]
async fn dispatch(State(auth): State<Auth>, session: TowerSession, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let head = parts.method == Method::HEAD;
    let bytes = match to_bytes(body, MAX_REQUEST_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return text_response(StatusCode::PAYLOAD_TOO_LARGE, "Request body is too large.")
        }
    };
    let client_ip = client_ip(&parts, auth.config().trust_proxy_headers);
    let request = match RequestData::parse_with_client_ip(
        &parts,
        &bytes,
        auth.config().path_prefix.as_str(),
        &auth.remember_cookie_name(),
        client_ip,
    ) {
        Ok(request) => request,
        Err(status) => {
            return text_response(status, status.canonical_reason().unwrap_or("Bad request."))
        }
    };

    let mut bridge = match Bridge::load(&session).await {
        Ok(bridge) => bridge,
        Err(_) => {
            return text_response(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.")
        }
    };
    let reply = auth.handle(request, &mut bridge).await;
    into_response(reply, head)
}

fn client_ip(parts: &http::request::Parts, trust_proxy_headers: bool) -> Option<String> {
    let peer = parts
        .extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(address)| address.ip().to_string());
    if trust_proxy_headers {
        RequestData::forwarded_client_ip(&parts.headers).or(peer)
    } else {
        peer
    }
}

fn into_response(reply: Reply, head: bool) -> Response {
    let (body, content_type) = match reply.body {
        Body::Empty => (AxumBody::empty(), None),
        Body::Html(html) => (AxumBody::from(html), Some("text/html; charset=utf-8")),
        Body::Json(value) => match serde_json::to_vec(&value) {
            Ok(bytes) => (
                AxumBody::from(bytes),
                Some("application/json; charset=utf-8"),
            ),
            Err(_) => return text_response(StatusCode::INTERNAL_SERVER_ERROR, "Response error."),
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
    apply_security_headers(&mut response);
    if head {
        *response.body_mut() = AxumBody::empty();
    }
    response
}

fn text_response(status: StatusCode, message: &'static str) -> Response {
    let mut response = Response::new(AxumBody::from(message));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    apply_security_headers(&mut response);
    response
}

fn apply_security_headers(response: &mut Response) {
    for (name, value) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
    ] {
        if !response.headers().contains_key(name) {
            if let (Ok(name), Ok(value)) = (
                header::HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                response.headers_mut().insert(name, value);
            }
        }
    }
}

fn session_error() -> AuthError {
    AuthError::new(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.")
}

/// The bridge from `tower-sessions` to the core session contract.
struct Bridge {
    inner: TowerSession,
    csrf: String,
}

impl Bridge {
    async fn read(session: &TowerSession) -> Result<Self, SessionError> {
        let csrf = session
            .get::<String>(CSRF_KEY)
            .await
            .map_err(backend)?
            .unwrap_or_default();
        Ok(Bridge {
            inner: session.clone(),
            csrf,
        })
    }

    async fn load(session: &TowerSession) -> Result<Self, SessionError> {
        let csrf = session
            .get::<String>(CSRF_KEY)
            .await
            .map_err(backend)?
            .filter(|token| !token.is_empty())
            .unwrap_or_else(new_csrf);
        session.insert(CSRF_KEY, &csrf).await.map_err(backend)?;
        Ok(Bridge {
            inner: session.clone(),
            csrf,
        })
    }
}

#[async_trait]
impl Session for Bridge {
    async fn get(&self, key: &str) -> Result<Option<String>, SessionError> {
        self.inner.get::<String>(key).await.map_err(backend)
    }

    async fn set(&mut self, key: &str, value: String) -> Result<(), SessionError> {
        self.inner.insert(key, value).await.map_err(backend)
    }

    async fn remove(&mut self, key: &str) -> Result<Option<String>, SessionError> {
        self.inner.remove::<String>(key).await.map_err(backend)
    }

    async fn regenerate(&mut self) -> Result<(), SessionError> {
        self.inner.cycle_id().await.map_err(backend)?;
        self.inner.clear().await;
        self.csrf = new_csrf();
        self.inner
            .insert(CSRF_KEY, &self.csrf)
            .await
            .map_err(backend)
    }

    async fn destroy(&mut self) -> Result<(), SessionError> {
        self.inner.flush().await.map_err(backend)?;
        self.csrf.clear();
        Ok(())
    }

    fn csrf_token(&self) -> &str {
        &self.csrf
    }
}

fn new_csrf() -> String {
    Uuid::new_v4().simple().to_string()
}

fn backend(error: impl Display) -> SessionError {
    SessionError::Backend(error.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::to_bytes;
    use axum::http::{header, Request};
    use iron_auth_core::{AuthConfig, CookieConfig, MemoryStore};
    use tower::ServiceExt;
    use tower_sessions::{MemoryStore as SessionStore, SessionManagerLayer};

    use super::*;

    const PASSWORD: &str = "correct horse battery staple";
    const COOKIE: &str = "_test_session";

    fn app() -> Router {
        let auth = Auth::new(
            Arc::new(MemoryStore::new()),
            AuthConfig::default(),
            CookieConfig {
                session_name: COOKIE.to_string(),
            },
        )
        .unwrap();
        let sessions = SessionManagerLayer::new(SessionStore::default())
            .with_name(COOKIE)
            .with_secure(false);
        Router::new().merge(router(auth)).layer(sessions)
    }

    fn get(uri: &str) -> Request<AxumBody> {
        Request::builder().uri(uri).body(AxumBody::empty()).unwrap()
    }

    fn post(uri: &str) -> Request<AxumBody> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(AxumBody::empty())
            .unwrap()
    }

    async fn send(app: &Router, request: Request<AxumBody>) -> Response {
        app.clone().oneshot(request).await.unwrap()
    }

    #[test]
    fn proxy_headers_are_used_only_when_trusted() {
        let mut request = Request::builder()
            .uri("/auth/login")
            .header("x-forwarded-for", "203.0.113.7, 10.0.0.1")
            .body(AxumBody::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000))));
        let (parts, _) = request.into_parts();

        assert_eq!(client_ip(&parts, false).as_deref(), Some("127.0.0.1"));
        assert_eq!(client_ip(&parts, true).as_deref(), Some("203.0.113.7"));
    }

    fn cookie(response: &Response) -> Option<String> {
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(|value| value.split(';').next())
            .find(|value| value.starts_with(&format!("{COOKIE}=")))
            .map(str::to_string)
    }

    fn csrf(html: &str) -> String {
        html.split("name=\"authenticity_token\" value=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("CSRF field")
            .to_string()
    }

    async fn body(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[tokio::test]
    async fn login_page_has_csrf_and_a_session_cookie() {
        let app = app();
        let response = send(&app, get("/auth/login")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(cookie(&response).is_some());
        let html = body(response).await;
        assert!(html.contains("Welcome back"));
        assert!(!csrf(&html).is_empty());
    }

    #[tokio::test]
    async fn token_links_read_the_query_string() {
        let app = app();
        let response = send(&app, get("/auth/password/reset?token=abc123")).await;
        assert_eq!(response.status(), StatusCode::OK);
        let html = body(response).await;
        assert!(
            html.contains("name=\"token\" value=\"abc123\""),
            "reset form lost the query token: {html}"
        );
    }

    #[tokio::test]
    async fn confirmation_unlock_and_magic_links_read_the_query_string() {
        let app = app();
        for (path, page) in [
            ("/auth/confirmation", "Resend confirmation"),
            ("/auth/unlock", "Unlock your account"),
            ("/auth/magic", "Sign in without a password"),
        ] {
            let without_token = send(&app, get(path)).await;
            assert_eq!(
                without_token.status(),
                StatusCode::OK,
                "{path} without a token"
            );
            assert!(
                body(without_token).await.contains(page),
                "{path} without a token did not show `{page}`"
            );

            let response = send(&app, get(&format!("{path}?token=abc123"))).await;
            assert_eq!(
                response.status(),
                StatusCode::UNPROCESSABLE_ENTITY,
                "{path} ignored the query token"
            );
            let html = body(response).await;
            assert!(
                html.contains("That link is invalid or has expired."),
                "{path} did not use the query token: {html}"
            );
        }
    }

    #[tokio::test]
    async fn unauthenticated_session_is_json_null() {
        let app = app();
        let mut request = get("/auth/session");
        request
            .headers_mut()
            .insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        let response = send(&app, request).await;
        assert_eq!(response.status(), StatusCode::OK);
        let json = body(response).await;
        assert!(json.contains("\"user\":null"));
        assert!(json.contains("\"csrf_token\""));
    }

    #[tokio::test]
    async fn post_without_csrf_is_forbidden() {
        let app = app();
        let login = send(&app, get("/auth/login")).await;
        let cookie = cookie(&login).expect("session cookie");
        let mut request = post("/auth/login");
        request
            .headers_mut()
            .insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
        *request.body_mut() = AxumBody::from("email=ada%40example.com&password=wrong");
        let response = send(&app, request).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn full_register_login_session_flow() {
        let app = app();

        let register_page = send(&app, get("/auth/register")).await;
        let cookie_value = cookie(&register_page).expect("session cookie");
        let register_csrf = csrf(&body(register_page).await);

        let mut register = post("/auth/register");
        register.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(&cookie_value).unwrap(),
        );
        register.headers_mut().insert(
            header::HeaderName::from_static("x-csrf-token"),
            HeaderValue::from_str(&register_csrf).unwrap(),
        );
        *register.body_mut() = AxumBody::from(format!(
            "email=ada%40example.com&password={}&password_confirmation={}",
            PASSWORD.replace(' ', "+"),
            PASSWORD.replace(' ', "+")
        ));
        let registered = send(&app, register).await;
        assert_eq!(registered.status(), StatusCode::SEE_OTHER);

        let login_page = send(&app, get("/auth/login")).await;
        let login_cookie = cookie(&login_page).expect("login session cookie");
        let login_csrf = csrf(&body(login_page).await);

        let mut login = post("/auth/login");
        login.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(&login_cookie).unwrap(),
        );
        login.headers_mut().insert(
            header::HeaderName::from_static("x-csrf-token"),
            HeaderValue::from_str(&login_csrf).unwrap(),
        );
        *login.body_mut() = AxumBody::from(format!(
            "email=ada%40example.com&password={}",
            PASSWORD.replace(' ', "+")
        ));
        let logged_in = send(&app, login).await;
        assert_eq!(logged_in.status(), StatusCode::SEE_OTHER);
        let logged_in_cookie = cookie(&logged_in).unwrap_or(login_cookie);

        let mut session = get("/auth/session");
        session
            .headers_mut()
            .insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        session.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(&logged_in_cookie).unwrap(),
        );
        let response = send(&app, session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let json = body(response).await;
        assert!(json.contains("ada@example.com"), "{json}");
    }

    #[tokio::test]
    async fn logout_clears_the_adapter_session() {
        let app = app();
        let register_page = send(&app, get("/auth/register")).await;
        let cookie_value = cookie(&register_page).expect("session cookie");
        let register_csrf = csrf(&body(register_page).await);

        let mut register = post("/auth/register");
        register.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(&cookie_value).unwrap(),
        );
        register.headers_mut().insert(
            header::HeaderName::from_static("x-csrf-token"),
            HeaderValue::from_str(&register_csrf).unwrap(),
        );
        *register.body_mut() = AxumBody::from(format!(
            "email=ada%40example.com&password={}&password_confirmation={}",
            PASSWORD.replace(' ', "+"),
            PASSWORD.replace(' ', "+")
        ));
        let registered = send(&app, register).await;
        assert_eq!(registered.status(), StatusCode::SEE_OTHER);
        let session_cookie = cookie(&registered).unwrap_or(cookie_value);

        let mut session_request = get("/auth/session");
        session_request.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(&session_cookie).unwrap(),
        );
        let session = send(&app, session_request).await;
        let json = body(session).await;
        let csrf = json
            .split("\"csrf_token\":\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("CSRF token in session JSON")
            .to_string();

        let mut logout = post("/auth/logout");
        logout.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(&session_cookie).unwrap(),
        );
        logout.headers_mut().insert(
            header::HeaderName::from_static("x-csrf-token"),
            HeaderValue::from_str(&csrf).unwrap(),
        );
        let logged_out = send(&app, logout).await;
        assert_eq!(logged_out.status(), StatusCode::SEE_OTHER);
        let after_cookie = cookie(&logged_out).unwrap_or(session_cookie);

        let mut after = get("/auth/session");
        after.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(&after_cookie).unwrap(),
        );
        let after = send(&app, after).await;
        assert_eq!(after.status(), StatusCode::OK);
        assert!(body(after).await.contains("\"user\":null"));
    }

    #[tokio::test]
    async fn json_registration_is_accepted() {
        let app = app();
        let register_page = send(&app, get("/auth/register")).await;
        let cookie_value = cookie(&register_page).expect("session cookie");
        let register_csrf = csrf(&body(register_page).await);

        let mut register = post("/auth/register");
        register.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        register.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(&cookie_value).unwrap(),
        );
        register.headers_mut().insert(
            header::HeaderName::from_static("x-csrf-token"),
            HeaderValue::from_str(&register_csrf).unwrap(),
        );
        *register.body_mut() = AxumBody::from(
            serde_json::json!({
                "email": "json@example.com",
                "password": PASSWORD,
                "password_confirmation": PASSWORD,
            })
            .to_string(),
        );
        let registered = send(&app, register).await;
        assert_eq!(registered.status(), StatusCode::CREATED);
    }

    #[tokio::test]
    async fn oversized_body_is_413() {
        let app = app();
        let login = send(&app, get("/auth/login")).await;
        let cookie = cookie(&login).expect("session cookie");
        let mut request = post("/auth/login");
        request
            .headers_mut()
            .insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
        *request.body_mut() = AxumBody::from("x".repeat(MAX_REQUEST_BODY + 1));
        let response = send(&app, request).await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
