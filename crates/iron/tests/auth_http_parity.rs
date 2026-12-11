//! Axum/iron HTTP parity for the Phase 1 preview routes.
//!
//! Both sides run the same core service. The left side uses the standalone
//! `iron-auth-axum` adapter over `MemoryStore` and `tower-sessions`. The right
//! side uses `Auth` over `IronStore` and iron's `SessionStore`. A browser
//! must not be able to tell which host it is talking to: statuses, redirects,
//! JSON, cookies and the four security headers must agree.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::Router;
use iron::auth::{migrations, Auth, AuthConfig};
use iron::orm::Database;
use iron::session::SessionStore;
use iron_auth_axum::router as axum_router;
use iron_auth_core::{Auth as CoreAuth, AuthConfig as CoreConfig, CookieConfig, MemoryStore};
use serde_json::Value;
use tower::ServiceExt;
use tower_sessions::cookie::SameSite;
use tower_sessions::{MemoryStore as TowerStore, SessionManagerLayer};

const PASSWORD: &str = "correct-horse-battery-staple";
const COOKIE: &str = "_parity_session";
const REMEMBER_COOKIE: &str = "_parity_session_remember";

fn core_config() -> CoreConfig {
    CoreConfig {
        after_sign_in_path: "/".to_string(),
        after_sign_out_path: "/auth/login".to_string(),
        ..CoreConfig::default()
    }
}

fn iron_config() -> AuthConfig {
    AuthConfig {
        after_sign_in_path: "/".to_string(),
        after_sign_out_path: "/auth/login".to_string(),
        ..AuthConfig::default()
    }
}

fn axum_app() -> Router {
    let auth = CoreAuth::new(
        Arc::new(MemoryStore::new()),
        core_config(),
        CookieConfig {
            session_name: COOKIE.to_string(),
        },
    )
    .unwrap();
    let sessions = SessionManagerLayer::new(TowerStore::default())
        .with_name(COOKIE)
        .with_secure(false)
        .with_same_site(SameSite::Lax);
    Router::new().merge(axum_router(auth)).layer(sessions)
}

async fn iron_app() -> Router {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    Auth::new(db, Arc::new(SessionStore::new(COOKIE, 3600)), iron_config())
        .unwrap()
        .router()
}

struct Captured {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

struct Client {
    app: Router,
    cookies: BTreeMap<String, String>,
}

impl Client {
    fn new(app: Router) -> Client {
        Client {
            app,
            cookies: BTreeMap::new(),
        }
    }

    async fn send(
        &mut self,
        method: Method,
        uri: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Captured {
        let mut builder = Request::builder().method(method).uri(uri);
        if !self.cookies.is_empty() {
            let cookie = self
                .cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join("; ");
            builder = builder.header(header::COOKIE, cookie);
        }
        let mut has_content_type = false;
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            builder = builder.header(*name, *value);
        }
        if !body.is_empty() && !has_content_type {
            builder = builder.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        }
        let request = builder.body(Body::from(body.to_string())).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        self.store_cookies(&headers);
        Captured {
            status,
            headers,
            body: bytes.to_vec(),
        }
    }

    fn fork(&self) -> Client {
        Client::new(self.app.clone())
    }

    fn store_cookies(&mut self, headers: &HeaderMap) {
        for header in headers.get_all(header::SET_COOKIE) {
            let Ok(header) = header.to_str() else {
                continue;
            };
            let pair = header.split(';').next().unwrap_or_default();
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            let expired = value.is_empty() || header.to_ascii_lowercase().contains("max-age=0");
            if expired {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_string(), value.to_string());
            }
        }
    }
}

async fn clients() -> (Client, Client) {
    (Client::new(axum_app()), Client::new(iron_app().await))
}

fn csrf(html: &str) -> String {
    html.rsplit_once("name=\"authenticity_token\" value=\"")
        .expect("a CSRF field")
        .1
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

fn header_value(captured: &Captured, name: &str) -> Option<String> {
    captured
        .headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

fn assert_header_parity(left: &Captured, right: &Captured) {
    for name in [
        "content-type",
        "cache-control",
        "x-content-type-options",
        "x-frame-options",
        "referrer-policy",
    ] {
        assert_eq!(
            header_value(left, name),
            header_value(right, name),
            "header `{name}` differs"
        );
    }
}

fn assert_security_headers(captured: &Captured) {
    assert_eq!(
        header_value(captured, "cache-control").as_deref(),
        Some("no-store")
    );
    assert_eq!(
        header_value(captured, "x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        header_value(captured, "x-frame-options").as_deref(),
        Some("DENY")
    );
    assert_eq!(
        header_value(captured, "referrer-policy").as_deref(),
        Some("same-origin")
    );
}

fn cookie(name: &str, captured: &Captured) -> Option<String> {
    captured
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{name}=")))
        .map(str::to_string)
}

fn cookie_flags(name: &str, captured: &Captured) -> Option<BTreeMap<String, String>> {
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

fn assert_cookie_parity(left: &Captured, right: &Captured) {
    for name in [COOKIE, REMEMBER_COOKIE] {
        assert_eq!(
            cookie_flags(name, left),
            cookie_flags(name, right),
            "cookie `{name}` flags differ"
        );
    }
}

fn remember_max_age(captured: &Captured) -> Option<i64> {
    cookie(REMEMBER_COOKIE, captured)?
        .split(';')
        .find_map(|attribute| attribute.trim().strip_prefix("Max-Age=")?.parse().ok())
}

fn normalize(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                if key == "csrf_token" {
                    *value = Value::String("<csrf>".to_string());
                } else if key.ends_with("_at") && value.is_string() {
                    *value = Value::String("<time>".to_string());
                } else {
                    normalize(value);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize(item);
            }
        }
        _ => {}
    }
}

fn json(captured: &Captured) -> Value {
    serde_json::from_slice(&captured.body).expect("a JSON response")
}

fn normalized_json(captured: &Captured) -> Value {
    let mut value = json(captured);
    if let Some(created) = value["user"]["created_at"].as_str() {
        assert_eq!(created.len(), 19, "created_at keeps the canonical shape");
    }
    normalize(&mut value);
    value
}

fn form(csrf: &str) -> String {
    format!(
        "email=ada%40example.com&password={PASSWORD}&password_confirmation={PASSWORD}&authenticity_token={csrf}"
    )
}

#[tokio::test]
async fn axum_and_iron_agree_on_the_html_preview_flow() {
    let (mut axum, mut iron) = clients().await;

    let left = axum
        .send(Method::GET, "/auth", &[("accept", "text/html")], "")
        .await;
    let right = iron
        .send(Method::GET, "/auth", &[("accept", "text/html")], "")
        .await;
    assert_eq!(left.status, StatusCode::SEE_OTHER);
    assert_eq!(left.status, right.status);
    assert_eq!(
        header_value(&left, "location"),
        Some("/auth/login".to_string())
    );
    assert_eq!(
        header_value(&left, "location"),
        header_value(&right, "location")
    );

    let left = axum
        .send(Method::GET, "/auth/account", &[("accept", "text/html")], "")
        .await;
    let right = iron
        .send(Method::GET, "/auth/account", &[("accept", "text/html")], "")
        .await;
    assert_eq!(left.status, StatusCode::SEE_OTHER);
    assert_eq!(left.status, right.status);
    assert_eq!(
        header_value(&left, "location"),
        Some("/auth/login".to_string())
    );
    assert_eq!(
        header_value(&left, "location"),
        header_value(&right, "location")
    );

    let left = axum
        .send(
            Method::GET,
            "/auth/password/reset?token=abc123",
            &[("accept", "text/html")],
            "",
        )
        .await;
    let right = iron
        .send(
            Method::GET,
            "/auth/password/reset?token=abc123",
            &[("accept", "text/html")],
            "",
        )
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    assert!(
        String::from_utf8_lossy(&left.body).contains("name=\"token\" value=\"abc123\""),
        "axum dropped the query token"
    );
    assert!(
        String::from_utf8_lossy(&right.body).contains("name=\"token\" value=\"abc123\""),
        "iron dropped the query token"
    );
    assert_header_parity(&left, &right);

    let left = axum
        .send(
            Method::GET,
            "/auth/register",
            &[("accept", "text/html")],
            "",
        )
        .await;
    let right = iron
        .send(
            Method::GET,
            "/auth/register",
            &[("accept", "text/html")],
            "",
        )
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_security_headers(&left);

    let left = axum
        .send(Method::HEAD, "/auth/login", &[("accept", "text/html")], "")
        .await;
    let right = iron
        .send(Method::HEAD, "/auth/login", &[("accept", "text/html")], "")
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    assert!(left.body.is_empty(), "axum strips a HEAD body");
    assert!(right.body.is_empty(), "iron strips a HEAD body");
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert_security_headers(&left);

    let left = axum
        .send(Method::GET, "/auth/login", &[("accept", "text/html")], "")
        .await;
    let right = iron
        .send(Method::GET, "/auth/login", &[("accept", "text/html")], "")
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert_security_headers(&left);
    let axum_csrf = csrf(&String::from_utf8_lossy(&left.body));
    let iron_csrf = csrf(&String::from_utf8_lossy(&right.body));

    let left = axum
        .send(Method::POST, "/auth/register", &[], &form(&axum_csrf))
        .await;
    let right = iron
        .send(Method::POST, "/auth/register", &[], &form(&iron_csrf))
        .await;
    assert_eq!(left.status, StatusCode::SEE_OTHER);
    assert_eq!(left.status, right.status);
    assert_eq!(header_value(&left, "location"), Some("/".to_string()));
    assert_eq!(
        header_value(&left, "location"),
        header_value(&right, "location")
    );
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert!(cookie(COOKIE, &left).is_some());
    assert!(cookie(COOKIE, &right).is_some());

    // Registration signs the browser in. Log in again from a clean jar so the
    // rest of the flow exercises the login endpoint and its remember cookie.
    let mut axum = axum.fork();
    let mut iron = iron.fork();
    let left = axum
        .send(Method::GET, "/auth/login", &[("accept", "text/html")], "")
        .await;
    let right = iron
        .send(Method::GET, "/auth/login", &[("accept", "text/html")], "")
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    let axum_csrf = csrf(&String::from_utf8_lossy(&left.body));
    let iron_csrf = csrf(&String::from_utf8_lossy(&right.body));

    let axum_login = format!(
        "email=ada%40example.com&password={PASSWORD}&remember_me=1&authenticity_token={axum_csrf}"
    );
    let iron_login = format!(
        "email=ada%40example.com&password={PASSWORD}&remember_me=1&authenticity_token={iron_csrf}"
    );
    let left = axum
        .send(Method::POST, "/auth/login", &[], &axum_login)
        .await;
    let right = iron
        .send(Method::POST, "/auth/login", &[], &iron_login)
        .await;
    assert_eq!(left.status, StatusCode::SEE_OTHER);
    assert_eq!(left.status, right.status);
    assert_eq!(header_value(&left, "location"), Some("/".to_string()));
    assert_eq!(
        header_value(&left, "location"),
        header_value(&right, "location")
    );
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert!(cookie(COOKIE, &left).is_some());
    assert!(cookie(COOKIE, &right).is_some());
    assert!(cookie(REMEMBER_COOKIE, &left).is_some());
    assert!(cookie(REMEMBER_COOKIE, &right).is_some());
    let axum_remember = axum.cookies.get(REMEMBER_COOKIE).cloned().unwrap();
    let iron_remember = iron.cookies.get(REMEMBER_COOKIE).cloned().unwrap();
    let axum_max_age = remember_max_age(&left).expect("a remember Max-Age");
    assert!(axum_max_age > 0);
    assert_eq!(axum_max_age, remember_max_age(&right).unwrap());

    let left = axum
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    let right = iron
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    let axum_session = json(&left);
    assert_eq!(axum_session["user"]["email"], "ada@example.com");
    assert_eq!(axum_session["user"]["sign_in_count"], 2);
    assert_eq!(normalized_json(&left), normalized_json(&right));
    let axum_csrf = axum_session["csrf_token"].as_str().unwrap().to_string();

    let left = axum
        .send(Method::GET, "/auth/account", &[("accept", "text/html")], "")
        .await;
    let right = iron
        .send(Method::GET, "/auth/account", &[("accept", "text/html")], "")
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert!(String::from_utf8_lossy(&left.body).contains("ada@example.com"));
    assert!(String::from_utf8_lossy(&right.body).contains("ada@example.com"));

    let mut resumed_axum = axum.fork();
    resumed_axum
        .cookies
        .insert(REMEMBER_COOKIE.to_string(), axum_remember);
    let mut resumed_iron = iron.fork();
    resumed_iron
        .cookies
        .insert(REMEMBER_COOKIE.to_string(), iron_remember);
    let left = resumed_axum
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    let right = resumed_iron
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert_eq!(normalized_json(&left)["user"]["email"], "ada@example.com");
    assert_eq!(normalized_json(&left), normalized_json(&right));

    let iron_csrf = json(
        &iron
            .send(
                Method::GET,
                "/auth/session",
                &[("accept", "application/json")],
                "",
            )
            .await,
    )["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let left = axum
        .send(
            Method::POST,
            "/auth/logout",
            &[],
            &format!("authenticity_token={axum_csrf}"),
        )
        .await;
    let right = iron
        .send(
            Method::POST,
            "/auth/logout",
            &[],
            &format!("authenticity_token={iron_csrf}"),
        )
        .await;
    assert_eq!(left.status, StatusCode::SEE_OTHER);
    assert_eq!(left.status, right.status);
    assert_eq!(
        header_value(&left, "location"),
        Some("/auth/login".to_string())
    );
    assert_eq!(
        header_value(&left, "location"),
        header_value(&right, "location")
    );
    assert!(cookie(REMEMBER_COOKIE, &left)
        .unwrap()
        .to_ascii_lowercase()
        .contains("max-age=0"));
    assert!(cookie(REMEMBER_COOKIE, &right)
        .unwrap()
        .to_ascii_lowercase()
        .contains("max-age=0"));

    let left = axum
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    let right = iron
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    assert!(json(&left)["user"].is_null());
    assert!(json(&right)["user"].is_null());

    let left = axum.send(Method::GET, "/auth/nope", &[], "").await;
    let right = iron.send(Method::GET, "/auth/nope", &[], "").await;
    assert_eq!(left.status, StatusCode::NOT_FOUND);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_security_headers(&left);

    let left = axum.send(Method::GET, "/auth/logout", &[], "").await;
    let right = iron.send(Method::GET, "/auth/logout", &[], "").await;
    assert_eq!(left.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(left.status, right.status);

    let oversized = "a".repeat(70 * 1024);
    let left = axum
        .send(Method::POST, "/auth/login", &[], &oversized)
        .await;
    let right = iron
        .send(Method::POST, "/auth/login", &[], &oversized)
        .await;
    assert_eq!(left.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_security_headers(&left);
}

#[tokio::test]
async fn axum_and_iron_read_confirmation_unlock_and_magic_tokens_from_the_query() {
    let (mut axum, mut iron) = clients().await;
    for (path, page) in [
        ("/auth/confirmation", "Resend confirmation"),
        ("/auth/unlock", "Unlock your account"),
        ("/auth/magic", "Sign in without a password"),
    ] {
        let left = axum
            .send(Method::GET, path, &[("accept", "text/html")], "")
            .await;
        let right = iron
            .send(Method::GET, path, &[("accept", "text/html")], "")
            .await;
        assert_eq!(left.status, StatusCode::OK, "{path} without a token");
        assert_eq!(left.status, right.status, "{path} without a token");
        assert!(
            String::from_utf8_lossy(&left.body).contains(page),
            "axum did not show `{page}` without a token"
        );
        assert!(
            String::from_utf8_lossy(&right.body).contains(page),
            "iron did not show `{page}` without a token"
        );
        assert_header_parity(&left, &right);

        let uri = format!("{path}?token=abc123");
        let left = axum
            .send(Method::GET, &uri, &[("accept", "text/html")], "")
            .await;
        let right = iron
            .send(Method::GET, &uri, &[("accept", "text/html")], "")
            .await;
        assert_eq!(
            left.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "axum ignored the query token on {path}"
        );
        assert_eq!(left.status, right.status, "{path} token response");
        assert!(
            String::from_utf8_lossy(&left.body).contains("That link is invalid or has expired."),
            "axum did not use the query token on {path}"
        );
        assert!(
            String::from_utf8_lossy(&right.body).contains("That link is invalid or has expired."),
            "iron did not use the query token on {path}"
        );
        assert_header_parity(&left, &right);
        assert_security_headers(&left);
    }
}

#[tokio::test]
async fn axum_and_iron_agree_on_the_json_flow() {
    let (mut axum, mut iron) = clients().await;
    let left = axum
        .send(Method::GET, "/auth/login", &[("accept", "text/html")], "")
        .await;
    let right = iron
        .send(Method::GET, "/auth/login", &[("accept", "text/html")], "")
        .await;
    let axum_csrf = csrf(&String::from_utf8_lossy(&left.body));
    let iron_csrf = csrf(&String::from_utf8_lossy(&right.body));

    let registration = format!(
        r#"{{"email":"grace@example.com","password":"{PASSWORD}","password_confirmation":"{PASSWORD}"}}"#
    );
    let left = axum
        .send(
            Method::POST,
            "/auth/register",
            &[
                ("content-type", "application/json"),
                ("x-csrf-token", axum_csrf.as_str()),
            ],
            &registration,
        )
        .await;
    let right = iron
        .send(
            Method::POST,
            "/auth/register",
            &[
                ("content-type", "application/json"),
                ("x-csrf-token", iron_csrf.as_str()),
            ],
            &registration,
        )
        .await;
    assert_eq!(left.status, StatusCode::CREATED);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_eq!(normalized_json(&left)["user"]["email"], "grace@example.com");
    assert_eq!(normalized_json(&left), normalized_json(&right));

    // Registration signed grace in and rotated the CSRF token.
    let left = axum
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    let right = iron
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    let axum_csrf = json(&left)["csrf_token"].as_str().unwrap().to_string();
    let iron_csrf = json(&right)["csrf_token"].as_str().unwrap().to_string();

    let left = axum
        .send(
            Method::POST,
            "/auth/register",
            &[
                ("content-type", "application/json"),
                ("x-csrf-token", axum_csrf.as_str()),
            ],
            &registration,
        )
        .await;
    let right = iron
        .send(
            Method::POST,
            "/auth/register",
            &[
                ("content-type", "application/json"),
                ("x-csrf-token", iron_csrf.as_str()),
            ],
            &registration,
        )
        .await;
    assert_eq!(left.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(left.status, right.status);
    assert_eq!(normalized_json(&left), normalized_json(&right));

    let login = format!(r#"{{"email":"grace@example.com","password":"{PASSWORD}"}}"#);
    let left = axum
        .send(
            Method::POST,
            "/auth/login",
            &[
                ("content-type", "application/json"),
                ("x-csrf-token", axum_csrf.as_str()),
            ],
            &login,
        )
        .await;
    let right = iron
        .send(
            Method::POST,
            "/auth/login",
            &[
                ("content-type", "application/json"),
                ("x-csrf-token", iron_csrf.as_str()),
            ],
            &login,
        )
        .await;
    assert_eq!(left.status, StatusCode::OK);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_eq!(normalized_json(&left)["user"]["email"], "grace@example.com");
    assert_eq!(normalized_json(&left)["remember"].as_bool(), Some(false));
    assert_eq!(normalized_json(&left), normalized_json(&right));

    let (mut axum, mut iron) = clients().await;
    let left = axum
        .send(Method::GET, "/auth/login", &[("accept", "text/html")], "")
        .await;
    let right = iron
        .send(Method::GET, "/auth/login", &[("accept", "text/html")], "")
        .await;
    let axum_csrf = csrf(&String::from_utf8_lossy(&left.body));
    let iron_csrf = csrf(&String::from_utf8_lossy(&right.body));
    let wrong = r#"{"email":"grace@example.com","password":"wrong-password"}"#;
    let left = axum
        .send(
            Method::POST,
            "/auth/login",
            &[
                ("content-type", "application/json"),
                ("x-csrf-token", axum_csrf.as_str()),
            ],
            wrong,
        )
        .await;
    let right = iron
        .send(
            Method::POST,
            "/auth/login",
            &[
                ("content-type", "application/json"),
                ("x-csrf-token", iron_csrf.as_str()),
            ],
            wrong,
        )
        .await;
    assert_eq!(left.status, StatusCode::UNAUTHORIZED);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_eq!(normalized_json(&left), normalized_json(&right));
    assert_eq!(
        json(&left)["error"]["message"],
        "Invalid email or password."
    );
}
