//! HTTP-level checks for account forms that need the current password.
//!
//! A stolen session must not be able to enroll its own authenticator and lock
//! the owner out. The built-in routes ask for the current password first, and
//! the rendered forms carry the field the route reads.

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

fn form_for<'a>(html: &'a str, action: &str) -> &'a str {
    let start = html.find(action).expect("the form action");
    let end = html[start..].find("</form>").expect("the form close") + start;
    &html[start..end]
}

fn html(reply: &iron_auth_core::Reply) -> String {
    match &reply.body {
        iron_auth_core::Body::Html(html) => html.clone(),
        other => panic!("unexpected body {other:?}"),
    }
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
async fn the_totp_start_form_carries_the_password_field() {
    let auth = service();
    let mut session = signed_in(&auth, "totp-page@example.com").await;
    let reply = auth
        .handle(RequestData::new(Method::GET, "/account"), &mut session)
        .await;
    let html = html(&reply);
    assert_eq!(reply.status, StatusCode::OK);
    let form = form_for(&html, "/account/totp/start");
    assert!(
        form.contains("name=\"password\""),
        "the TOTP form asks for the current password: {form}"
    );
}

#[tokio::test]
async fn a_remember_only_session_cannot_change_totp() {
    let auth = service();
    auth.register("remember@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut first = MemorySession::new();
    let token = auth
        .sign_in("remember@example.com", PASSWORD, true, None, &mut first)
        .await
        .unwrap()
        .remember_token
        .unwrap();
    let mut resumed = MemorySession::new();
    assert!(auth.resume(&token, &mut resumed).await.unwrap().is_some());

    assert_eq!(
        start_totp(&auth, &mut resumed, Some(PASSWORD)).await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn the_password_change_form_sends_the_current_password() {
    let auth = service();
    let mut session = signed_in(&auth, "password-form@example.com").await;
    let reply = auth
        .handle(RequestData::new(Method::GET, "/account"), &mut session)
        .await;
    let html = html(&reply);
    assert!(
        form_for(&html, "/account/password").contains("name=\"current_password\""),
        "the password form asks for the current password"
    );

    let mut wrong = RequestData::new(Method::POST, "/account/password");
    wrong.params = params(&[
        ("current_password", "wrong"),
        ("password", "a much longer password"),
        ("password_confirmation", "a much longer password"),
    ]);
    wrong.csrf_submitted = Some(session.csrf_token().to_string());
    assert_eq!(
        auth.handle(wrong, &mut session).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let mut right = RequestData::new(Method::POST, "/account/password");
    right.params = params(&[
        ("current_password", PASSWORD),
        ("password", "a much longer password"),
        ("password_confirmation", "a much longer password"),
    ]);
    right.csrf_submitted = Some(session.csrf_token().to_string());
    assert_eq!(
        auth.handle(right, &mut session).await.status,
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn account_page_shows_two_step_status() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let auth = service();
    let mut session = signed_in(&auth, "status-off@example.com").await;
    let reply = auth
        .handle(RequestData::new(Method::GET, "/account"), &mut session)
        .await;
    let page = html(&reply);
    assert!(
        page.contains("Two-step sign-in: off."),
        "unenrolled account page: {page}"
    );

    let auth = service();
    auth.register("status-on@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("status-on@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();

    let (secret, _) = auth.begin_totp(1).await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = iron_auth_core::totp_code(&secret, now).unwrap();
    auth.confirm_totp(1, &code).await.unwrap();

    let reply = auth
        .handle(RequestData::new(Method::GET, "/account"), &mut session)
        .await;
    let page = html(&reply);
    assert!(
        page.contains("Two-step sign-in: on."),
        "enrolled account page: {page}"
    );
}
