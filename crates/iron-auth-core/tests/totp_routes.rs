//! HTTP-level checks for two-factor management.
//!
//! A stolen session must not be able to enroll its own authenticator and lock
//! the owner out. The built-in routes ask for the current password first.

use std::sync::Arc;

use http::{Method, StatusCode};
use iron_auth_core::{
    Auth, AuthConfig, CookieConfig, MemorySession, MemoryStore, Params, RequestData, Session,
};

const PASSWORD: &str = "correct horse battery staple";

fn service() -> Auth {
    Auth::new(
        Arc::new(MemoryStore::new()),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap()
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let mut params = Params::new();
    for (key, value) in pairs {
        params.insert(*key, *value);
    }
    params
}

async fn signed_in(auth: &Auth, email: &str) -> MemorySession {
    auth.register(email, PASSWORD, PASSWORD).await.unwrap();
    let mut session = MemorySession::new();
    auth.sign_in(email, PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    session
}

async fn start_totp(
    auth: &Auth,
    session: &mut MemorySession,
    password: Option<&str>,
) -> http::StatusCode {
    let mut post = RequestData::new(Method::POST, "/account/totp/start");
    match password {
        Some(password) => post.params = params(&[("password", password)]),
        None => post.params = params(&[]),
    }
    post.csrf_submitted = Some(session.csrf_token().to_string());
    auth.handle(post, session).await.status
}

#[tokio::test]
async fn starting_totp_without_the_current_password_is_refused() {
    let auth = service();
    let mut session = signed_in(&auth, "totp-gate@example.com").await;

    assert_eq!(
        start_totp(&auth, &mut session, None).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        start_totp(&auth, &mut session, Some("not the password")).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        start_totp(&auth, &mut session, Some(PASSWORD)).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn the_account_page_asks_for_the_password_before_two_factor_changes() {
    let auth = service();
    let mut session = signed_in(&auth, "totp-page@example.com").await;
    let reply = auth
        .handle(RequestData::new(Method::GET, "/account"), &mut session)
        .await;
    let html = match &reply.body {
        iron_auth_core::Body::Html(html) => html.clone(),
        other => panic!("unexpected body {other:?}"),
    };
    assert_eq!(reply.status, StatusCode::OK);
    assert!(
        html.contains("name=\"password\""),
        "the TOTP form asks for the current password: {html}"
    );
    assert!(html.contains("/account/totp/start"));
}
