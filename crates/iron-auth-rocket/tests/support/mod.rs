//! Shared test clients for the Rocket browser-route tests and the Axum parity
//! suite.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::{to_bytes, Body as AxumBody};
use axum::http::{header as axum_header, Request as AxumRequest};
use axum::Router;
use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};
use iron_auth_rocket::{routes, CurrentUser, Fairing, RocketSessions};
use rocket::http::{Cookie, CookieJar, Header, Method};
use rocket::local::asynchronous::Client;
use rocket::{Build, Rocket, State};
use tower::ServiceExt;
use tower_sessions::cookie::SameSite as AxumSameSite;
use tower_sessions::{MemoryStore as TowerStore, SessionManagerLayer};

pub const PASSWORD: &str = "correct horse battery staple";
pub const COOKIE: &str = "_rocket_parity_session";
pub const REMEMBER_COOKIE: &str = "_rocket_parity_session_remember";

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

pub fn rocket_app() -> Rocket<Build> {
    let auth = service();
    rocket::build()
        .manage(auth.clone())
        .attach(Fairing)
        .mount("/", routes(auth))
}

pub async fn rocket_client() -> Client {
    Client::untracked(rocket_app()).await.unwrap()
}

#[rocket::get("/")]
fn home() -> &'static str {
    "home"
}

#[rocket::get("/whoami")]
fn whoami(user: CurrentUser) -> String {
    user.user()
        .map(|user| user.email.clone())
        .unwrap_or_else(|| "anonymous".to_string())
}

#[rocket::get("/whoami-helper")]
async fn whoami_helper(
    auth: &State<Auth>,
    jar: &CookieJar<'_>,
    sessions: Option<&State<RocketSessions>>,
) -> String {
    match iron_auth_rocket::current_user(auth.inner(), jar, sessions.map(State::inner)).await {
        Ok(Some(user)) => user.email,
        Ok(None) => "anonymous".to_string(),
        Err(_) => "unavailable".to_string(),
    }
}

#[rocket::get("/seed")]
async fn seed(
    auth: &State<Auth>,
    jar: &CookieJar<'_>,
    sessions: Option<&State<RocketSessions>>,
) -> String {
    match iron_auth_rocket::session_set(
        auth.inner(),
        jar,
        sessions.map(State::inner),
        "app::note",
        Some("kept"),
    )
    .await
    {
        Ok(()) => "seeded".to_string(),
        Err(_) => "unavailable".to_string(),
    }
}

#[rocket::get("/note")]
async fn note(
    auth: &State<Auth>,
    jar: &CookieJar<'_>,
    sessions: Option<&State<RocketSessions>>,
) -> String {
    iron_auth_rocket::session_get(auth.inner(), jar, sessions.map(State::inner), "app::note")
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub async fn rocket_app_with_routes() -> Client {
    let auth = service();
    let app = rocket::build()
        .manage(auth.clone())
        .attach(Fairing)
        .mount("/", routes(auth))
        .mount(
            "/",
            rocket::routes![home, whoami, whoami_helper, seed, note],
        );
    Client::untracked(app).await.unwrap()
}

pub async fn rocket_app_without_session() -> Client {
    let auth = service();
    let app = rocket::build()
        .manage(auth.clone())
        .mount("/", routes(auth));
    Client::untracked(app).await.unwrap()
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

pub async fn rocket_send(
    client: &Client,
    cookies: &mut BTreeMap<String, String>,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Captured {
    let method: Method = method.parse().unwrap();
    let mut builder = client.req(method, uri);
    for (name, value) in cookies.iter() {
        if let Ok(cookie) = Cookie::parse_encoded(format!("{name}={value}")) {
            builder = builder.cookie(cookie.into_owned());
        }
    }
    if let Some(cookie) = cookie_header(cookies) {
        builder = builder.header(Header::new("cookie", cookie));
    }
    let mut has_content_type = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        builder = builder.header(Header::new(name.to_string(), value.to_string()));
    }
    if !body.is_empty() {
        if !has_content_type {
            builder = builder.header(Header::new(
                "content-type",
                "application/x-www-form-urlencoded",
            ));
        }
        builder = builder.body(body);
    }
    let response = builder.dispatch().await;
    let status = response.status().code;
    let mut captured_headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for header in response.headers().iter() {
        captured_headers
            .entry(header.name.as_str().to_ascii_lowercase())
            .or_default()
            .push(header.value.into_owned());
    }
    let bytes = response.into_bytes().await.unwrap_or_default();
    let captured = Captured {
        status,
        headers: captured_headers,
        body: bytes,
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
