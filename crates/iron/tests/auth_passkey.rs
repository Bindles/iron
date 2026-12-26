#![cfg(feature = "passkey")]

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::Router;
use iron::auth::{migrations, Auth, AuthConfig, MemoryPasskeyStore, PasskeySettings};
use iron::orm::Database;
use iron::session::SessionStore;
use serde_json::Value;
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery staple";

fn passkey_config() -> AuthConfig {
    AuthConfig {
        passkey: Some(PasskeySettings::new(
            "localhost",
            "http://localhost:3000",
            "Notes",
        )),
        ..AuthConfig::default()
    }
}

fn app(config: AuthConfig) -> (Auth, Router) {
    let db = Database::memory();
    let auth = Auth::new(
        db.clone(),
        Arc::new(SessionStore::new("_passkey_session", 3600)),
        config,
    )
    .unwrap();
    // Migrations run on the database handle owned by the auth service.
    let (_, router) = (auth.clone(), auth.router());
    // The caller migrates before requests in tests that write accounts.
    (auth, router)
}

struct Captured {
    status: StatusCode,
    body: Vec<u8>,
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct Client {
    app: Router,
    cookies: BTreeMap<String, String>,
}

impl Client {
    fn new(app: Router) -> Self {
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
            body: bytes.to_vec(),
        }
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

fn csrf(html: &str) -> String {
    html.rsplit_once("name=\"authenticity_token\" value=\"")
        .expect("a CSRF field")
        .1
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

async fn setup() -> (Auth, Client) {
    let (auth, router) = app(passkey_config());
    // Register through the service after migrating the same database handle
    // through the migrations list; the router reads the migrated database.
    auth.database().migrate(&migrations()).await.unwrap();
    (auth, Client::new(router))
}

async fn login(client: &mut Client, email: &str, password: &str) -> String {
    let page = client.send(Method::GET, "/auth/login", &[], "").await;
    assert_eq!(page.status, StatusCode::OK);
    let token = csrf(&page.text());
    let body = format!(
        "email={}&password={}&authenticity_token={}",
        email.replace('@', "%40"),
        password.replace(' ', "%20"),
        token
    );
    let response = client.send(Method::POST, "/auth/login", &[], &body).await;
    assert_eq!(
        response.status,
        StatusCode::SEE_OTHER,
        "{}",
        response.text()
    );
    let session = client
        .send(
            Method::GET,
            "/auth/session",
            &[("accept", "application/json")],
            "",
        )
        .await;
    assert_eq!(session.status, StatusCode::OK);
    session.json()["csrf_token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn passkey_settings_validate_and_route_pages_render() {
    assert!(AuthConfig {
        passkey: Some(PasskeySettings::new(
            "example.com",
            "https://other.example",
            "Notes"
        )),
        ..AuthConfig::default()
    }
    .normalized()
    .is_err());
    assert!(passkey_config().normalized().is_ok());

    let (auth, mut client) = setup().await;
    let page = client
        .send(Method::GET, "/auth/passkeys/sign-in", &[], "")
        .await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.text().contains("Sign in with a passkey"));
    let token = csrf(&page.text());

    let missing = client
        .send(
            Method::POST,
            "/auth/passkeys/sign-in/start",
            &[("accept", "application/json")],
            &format!("email=missing%40example.com&authenticity_token={token}"),
        )
        .await;
    assert_eq!(missing.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        missing.json()["error"]["message"],
        "Passkey sign-in is not available for that account."
    );

    let unauthorized = client
        .send(
            Method::POST,
            "/auth/passkeys/register/start",
            &[("accept", "application/json")],
            &format!("authenticity_token={token}"),
        )
        .await;
    assert_eq!(unauthorized.status, StatusCode::UNAUTHORIZED);

    // A caller can swap in a shared/custom store after construction.
    auth.with_passkey_store(Arc::new(MemoryPasskeyStore::new()))
        .unwrap();
}

#[tokio::test]
async fn login_page_links_and_registration_start_uses_the_real_backend() {
    let (auth, mut client) = setup().await;
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let login_page = client.send(Method::GET, "/auth/login", &[], "").await;
    assert!(login_page.text().contains("Sign in with a passkey"));
    assert!(login_page.text().contains("/auth/passkeys/sign-in"));

    let token = login(&mut client, "ada@example.com", PASSWORD).await;
    let account = client.send(Method::GET, "/auth/account", &[], "").await;
    assert_eq!(account.status, StatusCode::OK);
    assert!(account.text().contains("Manage passkeys"));

    let manage = client
        .send(
            Method::GET,
            "/auth/passkeys",
            &[("accept", "application/json")],
            "",
        )
        .await;
    assert_eq!(manage.status, StatusCode::OK);
    assert_eq!(manage.json()["passkeys"], serde_json::json!([]));

    let start = client
        .send(
            Method::POST,
            "/auth/passkeys/register/start",
            &[("accept", "application/json")],
            &format!("authenticity_token={token}"),
        )
        .await;
    assert_eq!(start.status, StatusCode::OK, "{}", start.text());
    let body = start.json();
    let state_id = body["state_id"].as_str().unwrap();
    assert!(!state_id.is_empty());
    assert!(body["challenge"]["publicKey"]["challenge"].is_string());

    let invalid = client
        .send(
            Method::POST,
            "/auth/passkeys/register/finish",
            &[("accept", "application/json")],
            &format!(
                "state_id={state_id}&name=Laptop&credential=%7B%22id%22%3A%22AA%22%7D&authenticity_token={token}"
            ),
        )
        .await;
    assert!(
        matches!(
            invalid.status,
            StatusCode::UNPROCESSABLE_ENTITY | StatusCode::UNAUTHORIZED
        ),
        "unexpected status {} body {}",
        invalid.status,
        invalid.text()
    );
}

#[tokio::test]
async fn disabled_passkeys_hide_links_and_return_not_found() {
    let (_, router) = app(AuthConfig::default());
    let mut client = Client::new(router);
    let login = client.send(Method::GET, "/auth/login", &[], "").await;
    assert!(!login.text().contains("passkey"));
    let page = client
        .send(Method::GET, "/auth/passkeys/sign-in", &[], "")
        .await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);

    let (_, router) = app(AuthConfig {
        passkey: Some(PasskeySettings::new(
            "localhost",
            "http://localhost:3000",
            "Notes",
        )),
        modules: iron::auth::AuthModules::all().set("passkeys", false),
        ..AuthConfig::default()
    });
    let mut client = Client::new(router);
    let page = client.send(Method::GET, "/auth/passkeys", &[], "").await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
}
