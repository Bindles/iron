//! Shared test clients for the Actix browser-route tests and the Axum parity
//! suite.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use actix_http::Request as ActixRequest;
use actix_session::{storage::MemorySessionStore, SessionMiddleware};
use actix_web::body::{BoxBody, MessageBody};
use actix_web::cookie::Key;
use actix_web::dev::{Service, ServiceResponse};
use actix_web::{test, web, App, Error};
use axum::body::{to_bytes, Body as AxumBody};
use axum::http::{header as axum_header, Request as AxumRequest};
use axum::Router;
use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};
use tower::ServiceExt;
use tower_sessions::cookie::SameSite;
use tower_sessions::{MemoryStore as TowerStore, SessionManagerLayer};

pub const PASSWORD: &str = "correct horse battery staple";
pub const COOKIE: &str = "_actix_parity_session";
pub const REMEMBER_COOKIE: &str = "_actix_parity_session_remember";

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

fn sessions() -> SessionMiddleware<MemorySessionStore> {
    SessionMiddleware::builder(MemorySessionStore::new(), Key::generate())
        .cookie_name(COOKIE.to_string())
        .cookie_secure(false)
        .cookie_same_site(actix_web::cookie::SameSite::Lax)
        .build()
}

pub fn axum_app() -> Router {
    let auth = service();
    let sessions = SessionManagerLayer::new(TowerStore::default())
        .with_name(COOKIE)
        .with_secure(false)
        .with_same_site(SameSite::Lax);
    Router::new()
        .merge(iron_auth_axum::router(auth))
        .layer(sessions)
}

pub async fn actix_app(
) -> impl Service<ActixRequest, Response = ServiceResponse<BoxBody>, Error = Error> {
    let auth = service();
    test::init_service(
        App::new()
            .app_data(web::Data::new(iron_auth_actix::ActixAuth::new(
                auth.clone(),
            )))
            .wrap(sessions())
            .service(iron_auth_actix::scope(auth)),
    )
    .await
}

pub async fn actix_app_with_route(
    path: &'static str,
) -> impl Service<ActixRequest, Response = ServiceResponse<BoxBody>, Error = Error> {
    let auth = service();
    test::init_service(
        App::new()
            .app_data(web::Data::new(iron_auth_actix::ActixAuth::new(
                auth.clone(),
            )))
            .wrap(sessions())
            .service(iron_auth_actix::scope(auth))
            .route(
                path,
                web::get().to(|user: iron_auth_actix::CurrentUser| async move {
                    user.user()
                        .map(|user| user.email.clone())
                        .unwrap_or_else(|| "anonymous".to_string())
                }),
            ),
    )
    .await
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

pub async fn actix_send<S, B>(
    app: &S,
    cookies: &mut BTreeMap<String, String>,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Captured
where
    S: Service<ActixRequest, Response = ServiceResponse<B>, Error = Error>,
    B: MessageBody,
{
    let method = actix_web::http::Method::from_bytes(method.as_bytes()).unwrap();
    let mut builder = test::TestRequest::with_uri(uri).method(method);
    if let Some(cookie) = cookie_header(cookies) {
        builder = builder.insert_header((axum_header::COOKIE.as_str(), cookie));
    }
    let mut has_content_type = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        builder = builder.insert_header((*name, *value));
    }
    if !body.is_empty() {
        if !has_content_type {
            builder = builder.insert_header(("content-type", "application/x-www-form-urlencoded"));
        }
        builder = builder.set_payload(body.to_string());
    }
    let request = builder.to_request();
    let response = test::call_service(app, request).await;
    let status = response.status().as_u16();
    let mut captured_headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in response.headers() {
        captured_headers
            .entry(name.as_str().to_ascii_lowercase())
            .or_default()
            .push(value.to_str().unwrap_or_default().to_string());
    }
    let bytes = test::read_body(response).await;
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
