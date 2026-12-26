//! Shared test clients for the Poem browser-route tests and the Axum parity
//! suite.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::{to_bytes, Body as AxumBody};
use axum::http::{header as axum_header, Request as AxumRequest};
use axum::Router;
use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};
use iron_auth_poem::CurrentUser;
use poem::session::{CookieConfig as SessionCookie, MemoryStorage, ServerSession};
use poem::test::TestClient;
use poem::web::cookie::SameSite;
use poem::{get, handler, Endpoint, EndpointExt, Request};
use tower::ServiceExt;
use tower_sessions::cookie::SameSite as AxumSameSite;
use tower_sessions::{MemoryStore as TowerStore, SessionManagerLayer};

pub const PASSWORD: &str = "correct horse battery staple";
pub const COOKIE: &str = "_poem_parity_session";
pub const REMEMBER_COOKIE: &str = "_poem_parity_session_remember";

pub fn config() -> AuthConfig {
    AuthConfig {
        after_sign_in_path: "/".to_string(),
        after_sign_out_path: "/auth/login".to_string(),
        ..AuthConfig::default()
    }
}

pub fn service() -> Auth {
    Auth::new(
        Arc::new(MemoryStore::new()),
        config(),
        CookieConfig {
            session_name: COOKIE.to_string(),
        },
    )
    .unwrap()
}

fn session_cookie() -> SessionCookie {
    SessionCookie::new()
        .name(COOKIE)
        .secure(false)
        .http_only(true)
        .same_site(Some(SameSite::Lax))
}

pub fn axum_app() -> Router {
    let auth = service();
    let sessions = SessionManagerLayer::new(TowerStore::default())
        .with_name(COOKIE)
        .with_secure(false)
        .with_same_site(AxumSameSite::Lax);
    Router::new()
        .merge(iron_auth_axum::router(auth))
        .layer(sessions)
}

pub fn poem_app() -> impl Endpoint {
    let auth = service();
    iron_auth_poem::route(auth.clone())
        .data(auth)
        .with(ServerSession::new(session_cookie(), MemoryStorage::new()))
}

pub fn poem_client() -> TestClient<impl Endpoint> {
    TestClient::new(poem_app())
}

#[handler]
async fn home() -> &'static str {
    "home"
}

#[handler]
async fn whoami(user: CurrentUser) -> String {
    user.user()
        .map(|user| user.email.clone())
        .unwrap_or_else(|| "anonymous".to_string())
}

#[handler]
async fn whoami_helper(req: &Request) -> String {
    let Some(auth) = req.data::<Auth>() else {
        return "unavailable".to_string();
    };
    let session = req
        .extensions()
        .get::<poem::session::Session>()
        .cloned()
        .unwrap_or_default();
    match iron_auth_poem::current_user(auth, &session).await {
        Ok(Some(user)) => user.email,
        Ok(None) => "anonymous".to_string(),
        Err(_) => "unavailable".to_string(),
    }
}

#[handler]
async fn seed(req: &Request) -> String {
    if let Some(session) = req.extensions().get::<poem::session::Session>() {
        session.set("app::note", "kept");
    }
    "seeded".to_string()
}

#[handler]
async fn note(req: &Request) -> String {
    req.extensions()
        .get::<poem::session::Session>()
        .and_then(|session| session.get::<String>("app::note"))
        .unwrap_or_default()
}

pub fn poem_app_with_routes() -> impl Endpoint {
    let auth = service();
    iron_auth_poem::route(auth.clone())
        .at("/", get(home))
        .at("/whoami", get(whoami))
        .at("/whoami-helper", get(whoami_helper))
        .at("/seed", get(seed))
        .at("/note", get(note))
        .data(auth)
        .with(ServerSession::new(session_cookie(), MemoryStorage::new()))
}

pub fn poem_app_without_session() -> impl Endpoint {
    iron_auth_poem::route(service())
}

#[derive(Debug, Clone)]
pub struct Captured {
    pub status: u16,
    pub headers: BTreeMap<String, Vec<String>>,
    pub body: Vec<u8>,
}

impl Captured {
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .and_then(|values| values.first())
            .cloned()
    }

    pub fn header_values(&self, name: &str) -> Vec<String> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn store_cookies(cookies: &mut BTreeMap<String, String>, captured: &Captured) {
    for header in captured.header_values("set-cookie") {
        let pair = header.split(';').next().unwrap_or_default();
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        let expired = value.is_empty() || header.to_ascii_lowercase().contains("max-age=0");
        if expired {
            cookies.remove(name.trim());
        } else {
            cookies.insert(name.trim().to_string(), value.trim().to_string());
        }
    }
}

pub fn cookie_header(cookies: &BTreeMap<String, String>) -> Option<String> {
    if cookies.is_empty() {
        return None;
    }
    Some(
        cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; "),
    )
}

pub async fn axum_send(
    app: &Router,
    cookies: &mut BTreeMap<String, String>,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Captured {
    let mut builder = AxumRequest::builder().method(method).uri(uri);
    if let Some(cookie) = cookie_header(cookies) {
        builder = builder.header(axum_header::COOKIE, cookie);
    }
    let mut has_content_type = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        builder = builder.header(*name, *value);
    }
    if !body.is_empty() && !has_content_type {
        builder = builder.header(
            axum_header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        );
    }
    let request = builder.body(AxumBody::from(body.to_string())).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let mut captured_headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in response.headers() {
        captured_headers
            .entry(name.as_str().to_ascii_lowercase())
            .or_default()
            .push(value.to_str().unwrap_or_default().to_string());
    }
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let captured = Captured {
        status,
        headers: captured_headers,
        body: bytes.to_vec(),
    };
    store_cookies(cookies, &captured);
    captured
}

pub async fn poem_send<E>(
    client: &TestClient<E>,
    cookies: &mut BTreeMap<String, String>,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Captured
where
    E: Endpoint,
{
    let method = poem::http::Method::from_bytes(method.as_bytes()).unwrap();
    let mut builder = client.request(method, uri.to_string());
    if let Some(cookie) = cookie_header(cookies) {
        builder = builder.header("cookie", cookie);
    }
    let mut has_content_type = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        builder = builder.header(*name, *value);
    }
    if !body.is_empty() {
        if !has_content_type {
            builder = builder.header("content-type", "application/x-www-form-urlencoded");
        }
        builder = builder.body(body.to_string());
    }
    let response = builder.send().await;
    let status = response.0.status().as_u16();
    let mut captured_headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in response.0.headers() {
        captured_headers
            .entry(name.as_str().to_ascii_lowercase())
            .or_default()
            .push(value.to_str().unwrap_or_default().to_string());
    }
    let bytes = response.0.into_body().into_bytes().await.unwrap();
    let captured = Captured {
        status,
        headers: captured_headers,
        body: bytes.to_vec(),
    };
    store_cookies(cookies, &captured);
    captured
}

pub fn csrf(html: &str) -> String {
    html.rsplit_once("name=\"authenticity_token\" value=\"")
        .expect("a CSRF field")
        .1
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

pub fn cookie(name: &str, captured: &Captured) -> Option<String> {
    captured
        .header_values("set-cookie")
        .into_iter()
        .find(|value| value.starts_with(&format!("{name}=")))
}

pub fn cookie_flags(name: &str, captured: &Captured) -> Option<BTreeMap<String, String>> {
    let raw = cookie(name, captured)?;
    let mut flags = BTreeMap::new();
    for attribute in raw.split(';').skip(1) {
        let attribute = attribute.trim();
        if attribute.is_empty() {
            continue;
        }
        let (key, value) = attribute.split_once('=').unwrap_or((attribute, ""));
        let key = key.to_ascii_lowercase();
        if ["path", "httponly", "samesite", "secure"].contains(&key.as_str()) {
            flags.insert(key, value.to_ascii_lowercase());
        }
    }
    Some(flags)
}

pub fn remember_max_age(captured: &Captured) -> Option<i64> {
    cookie(REMEMBER_COOKIE, captured)?
        .split(';')
        .find_map(|attribute| attribute.trim().strip_prefix("Max-Age=")?.parse().ok())
}
