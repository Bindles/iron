//! Public-API flow tests for the first Phase 1 service slice.
//!
//! These tests are deliberately outside `src` so they cannot use private
//! helpers. They are the first external proof that the core works with only
//! `MemoryStore`, `MemorySession` and the neutral HTTP values.

use std::sync::Arc;
use std::time::Duration;

use http::{Method, StatusCode};
use iron_auth_core::{
    Auth, AuthConfig, AuthError, AuthStore, Body, CookieConfig, MemorySession, MemoryStore, Params,
    Reply, RequestData, Session, UserPatch,
};

const PASSWORD: &str = "correct horse battery staple";

fn service() -> (Auth, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new(
        store.clone(),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    (auth, store)
}

fn request(method: Method, path: &str) -> RequestData {
    RequestData::new(method, path)
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let mut params = Params::new();
    for (key, value) in pairs {
        params.insert(*key, *value);
    }
    params
}

fn csrf_from_html(html: &str) -> String {
    html.rsplit_once("name=\"authenticity_token\" value=\"")
        .expect("a CSRF field")
        .1
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

fn header<'a>(reply: &'a Reply, name: &str) -> Option<&'a str> {
    reply
        .headers
        .iter()
        .find(|(header, _)| header.as_str() == name)
        .and_then(|(_, value)| value.to_str().ok())
}

async fn login_page(auth: &Auth, session: &mut MemorySession) -> String {
    let reply = auth.handle(request(Method::GET, "/login"), session).await;
    assert_eq!(reply.status, StatusCode::OK);
    let Body::Html(html) = reply.body else {
        panic!("login page is HTML");
    };
    html
}

async fn login(
    auth: &Auth,
    session: &mut MemorySession,
    email: &str,
    password: &str,
    wants_json: bool,
    remember: bool,
) -> Reply {
    let mut post = request(Method::POST, "/login");
    let mut fields = vec![("email", email), ("password", password)];
    if remember {
        fields.push(("remember_me", "1"));
    }
    post.params = params(&fields);
    post.wants_json = wants_json;
    post.csrf_submitted = Some(session.csrf_token().to_string());
    auth.handle(post, session).await
}

#[tokio::test]
async fn html_register_login_session_account_logout_flow() {
    let (auth, _) = service();
    let mut session = MemorySession::new();

    let register_page = auth
        .handle(request(Method::GET, "/register"), &mut session)
        .await;
    assert_eq!(register_page.status, StatusCode::OK);
    let Body::Html(html) = register_page.body else {
        panic!("register page is HTML");
    };
    let csrf = csrf_from_html(&html);

    let mut register = request(Method::POST, "/register");
    register.params = params(&[
        ("email", "ada@example.com"),
        ("password", PASSWORD),
        ("password_confirmation", PASSWORD),
    ]);
    register.csrf_submitted = Some(csrf);
    let registered = auth.handle(register, &mut session).await;
    assert_eq!(registered.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&registered, "location"), Some("/"));
    assert_eq!(
        auth.current_user(&session).await.unwrap().unwrap().email,
        "ada@example.com"
    );

    let mut logout = request(Method::POST, "/logout");
    logout.csrf_submitted = Some(session.csrf_token().to_string());
    let logged_out = auth.handle(logout, &mut session).await;
    assert_eq!(logged_out.status, StatusCode::SEE_OTHER);

    let login_html = login_page(&auth, &mut session).await;
    assert!(login_html.contains("Welcome back"));
    assert!(login_html.contains("name=\"authenticity_token\""));

    let signed_in = login(
        &auth,
        &mut session,
        "ada@example.com",
        PASSWORD,
        false,
        false,
    )
    .await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);

    let mut session_request = request(Method::GET, "/session");
    session_request.wants_json = true;
    let session_reply = auth.handle(session_request, &mut session).await;
    assert_eq!(session_reply.status, StatusCode::OK);
    let Body::Json(body) = session_reply.body else {
        panic!("session is JSON");
    };
    assert_eq!(body["user"]["email"], "ada@example.com");
    assert!(body["csrf_token"].as_str().is_some());

    let account = auth
        .handle(request(Method::GET, "/account"), &mut session)
        .await;
    assert_eq!(account.status, StatusCode::OK);
    let Body::Html(account_html) = account.body else {
        panic!("account is HTML");
    };
    assert!(account_html.contains("ada@example.com"));

    let mut logout = request(Method::POST, "/logout");
    logout.csrf_submitted = Some(session.csrf_token().to_string());
    let logged_out = auth.handle(logout, &mut session).await;
    assert_eq!(logged_out.status, StatusCode::SEE_OTHER);
    assert!(auth.current_user(&session).await.unwrap().is_none());
}

#[tokio::test]
async fn json_login_sets_remember_cookie_and_resume_works() {
    let (auth, _) = service();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();

    let reply = login(&auth, &mut session, "ada@example.com", PASSWORD, true, true).await;
    assert_eq!(reply.status, StatusCode::OK);
    let Body::Json(body) = &reply.body else {
        panic!("JSON login returns JSON");
    };
    assert_eq!(body["user"]["email"], "ada@example.com");
    assert_eq!(body["user"]["created_at"].as_str().unwrap().len(), 19);
    let remember = reply
        .cookies
        .iter()
        .find(|cookie| cookie.name == auth.remember_cookie_name())
        .expect("JSON login must set the remember cookie");
    assert!(!remember.value.is_empty());

    let raw = remember.value.clone();
    let mut fresh = MemorySession::new();
    let resumed = auth.resume(&raw, &mut fresh).await.unwrap().unwrap();
    assert_eq!(resumed.user.email, "ada@example.com");
    assert_ne!(resumed.remember_token, raw);
    assert!(auth.current_user(&fresh).await.unwrap().is_some());
}

#[tokio::test]
async fn a_resume_rotates_the_remember_cookie_and_a_reused_token_fails() {
    let (auth, _) = service();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let reply = login(&auth, &mut session, "ada@example.com", PASSWORD, true, true).await;
    let raw = reply
        .cookies
        .iter()
        .find(|cookie| cookie.name == auth.remember_cookie_name())
        .expect("remember cookie")
        .value
        .clone();

    // A request that has only the remember cookie resumes and gets a new one.
    let mut fresh = MemorySession::new();
    let mut get = request(Method::GET, "/account");
    get.remember_token = Some(raw.clone());
    let resumed = auth.handle(get, &mut fresh).await;
    assert_eq!(resumed.status, StatusCode::OK);
    let rotated = resumed
        .cookies
        .iter()
        .find(|cookie| cookie.name == auth.remember_cookie_name())
        .expect("a resume must set the replacement remember cookie")
        .value
        .clone();
    assert_ne!(rotated, raw);

    // The token that was presented is dead, and the replacement works once.
    assert!(auth
        .resume(&raw, &mut MemorySession::new())
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .resume(&rotated, &mut MemorySession::new())
        .await
        .unwrap()
        .is_some());
    assert!(auth
        .resume(&rotated, &mut MemorySession::new())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn two_concurrent_resumes_have_one_winner() {
    let (auth, _) = service();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let raw = auth
        .sign_in(
            "ada@example.com",
            PASSWORD,
            true,
            None,
            &mut MemorySession::new(),
        )
        .await
        .unwrap()
        .remember_token
        .expect("remember token");

    let mut first_session = MemorySession::new();
    let mut second_session = MemorySession::new();
    let first = auth.resume(&raw, &mut first_session);
    let second = auth.resume(&raw, &mut second_session);
    let (first, second) = tokio::join!(first, second);
    let winners = usize::from(first.unwrap().is_some()) + usize::from(second.unwrap().is_some());
    assert_eq!(winners, 1, "a remembered cookie may rotate only once");
}

#[tokio::test]
async fn missing_or_wrong_csrf_is_forbidden() {
    let (auth, _) = service();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let mut post = request(Method::POST, "/login");
    post.params = params(&[("email", "ada@example.com"), ("password", PASSWORD)]);
    let reply = auth.handle(post, &mut session).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);

    let mut post = request(Method::POST, "/login");
    post.params = params(&[("email", "ada@example.com"), ("password", PASSWORD)]);
    post.csrf_submitted = Some("wrong".to_string());
    let reply = auth.handle(post, &mut session).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn timeout_expires_a_session() {
    let store = Arc::new(MemoryStore::new());
    let config = AuthConfig {
        timeout: Duration::from_secs(1),
        ..AuthConfig::default()
    };
    let auth = Auth::new(store, config, CookieConfig::default()).unwrap();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
    let envelope = iron_auth_core::read_session_envelope(&session)
        .await
        .unwrap();
    let user = envelope.get("user").unwrap().clone();
    let old = iron_auth_core::ScopeSession::new(
        user.user_id,
        user.session_version,
        user.csrf,
        946_684_800,
    )
    .unwrap();
    iron_auth_core::set_scope_session(&mut session, "user", old)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_none());
}

#[tokio::test]
async fn host_clock_drives_session_timeout_without_sleeping() {
    use std::sync::atomic::{AtomicI64, Ordering};

    let store = Arc::new(MemoryStore::new());
    let clock = Arc::new(AtomicI64::new(1_767_225_600));
    let auth = Auth::new(store, AuthConfig::default(), CookieConfig::default())
        .unwrap()
        .with_clock({
            let clock = clock.clone();
            move || clock.load(Ordering::SeqCst)
        });
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
    clock.store(1_767_225_600 + 1_799, Ordering::SeqCst);
    assert!(auth.current_user(&session).await.unwrap().is_some());
    clock.store(1_767_225_600 + 1_801, Ordering::SeqCst);
    assert!(auth.current_user(&session).await.unwrap().is_none());
}

#[tokio::test]
async fn duplicate_email_and_bad_password_do_not_reveal_an_account() {
    let (auth, _) = service();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();

    let duplicate = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap_err();
    assert_eq!(duplicate.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        duplicate.field_error("email"),
        Some("has already been taken")
    );

    let mut session = MemorySession::new();
    let wrong = auth
        .sign_in(
            "ada@example.com",
            "wrong password",
            false,
            None,
            &mut session,
        )
        .await
        .unwrap_err();
    let unknown = auth
        .sign_in(
            "missing@example.com",
            "wrong password",
            false,
            None,
            &mut session,
        )
        .await
        .unwrap_err();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(unknown.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.message(), unknown.message());
    assert!(wrong.field_error("email").is_none());
    assert!(unknown.field_error("email").is_none());
}

#[tokio::test]
async fn lockout_rejects_the_correct_password() {
    let store = Arc::new(MemoryStore::new());
    let config = AuthConfig {
        maximum_attempts: 2,
        ..AuthConfig::default()
    };
    let auth = Auth::new(store, config, CookieConfig::default()).unwrap();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    for _ in 0..2 {
        assert!(auth
            .sign_in("ada@example.com", "wrong", false, None, &mut session)
            .await
            .is_err());
    }
    let locked = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(locked.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(locked.message(), AuthError::invalid_credentials().message());
}

#[tokio::test]
async fn session_version_change_invalidates_the_session() {
    let (auth, store) = service();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());

    store
        .update_user(
            1,
            UserPatch {
                session_version: Some(2),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_none());
}

#[tokio::test]
async fn success_replies_have_security_headers() {
    let (auth, _) = service();
    let mut session = MemorySession::new();
    let login = auth
        .handle(request(Method::GET, "/login"), &mut session)
        .await;
    assert_eq!(header(&login, "cache-control"), Some("no-store"));
    assert_eq!(header(&login, "x-content-type-options"), Some("nosniff"));
    assert_eq!(header(&login, "x-frame-options"), Some("DENY"));

    let mut session_request = request(Method::GET, "/session");
    session_request.wants_json = true;
    let session_reply = auth.handle(session_request, &mut session).await;
    assert_eq!(header(&session_reply, "cache-control"), Some("no-store"));
    assert_eq!(
        header(&session_reply, "x-content-type-options"),
        Some("nosniff")
    );
}

#[tokio::test]
async fn json_not_found_has_security_headers() {
    let (auth, _) = service();
    let mut session = MemorySession::new();
    let mut missing = request(Method::GET, "/does-not-exist");
    missing.wants_json = true;
    let reply = auth.handle(missing, &mut session).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(header(&reply, "cache-control"), Some("no-store"));
    assert_eq!(header(&reply, "x-content-type-options"), Some("nosniff"));
}
