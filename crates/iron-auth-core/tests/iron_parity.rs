//! The non-Google half of the old iron auth suite, ported to the neutral core.
//!
//! These use only `MemoryStore`, `MemorySession`, `MemoryMailer` and the public
//! `Auth` API. Together with `google_parity.rs` and the two TOTP unit tests in
//! the crate they cover the 45 behaviours the iron suite exercises.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::{Method, StatusCode};
use iron_auth_core::{
    totp_code, ApiToken, Auth, AuthConfig, AuthStore, AuthToken, Body, CookieConfig, Email,
    MemoryMailer, MemorySession, MemoryStore, Params, Reply, RequestData, RequestGuard, Session,
    TokenPurpose, SCHEMA,
};
use sha2::{Digest, Sha256};

const PASSWORD: &str = "correct horse battery staple";

fn setup() -> (Auth, MemoryMailer, Arc<MemoryStore>) {
    setup_with(AuthConfig::default())
}

fn setup_with(config: AuthConfig) -> (Auth, MemoryMailer, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let mailer = MemoryMailer::new();
    let auth = Auth::new_with_mailer(
        store.clone(),
        config,
        CookieConfig::default(),
        Arc::new(mailer.clone()),
    )
    .unwrap();
    (auth, mailer, store)
}

async fn register(auth: &Auth) {
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
}

fn token(mail: &Email) -> String {
    mail.body
        .rsplit_once("token=")
        .expect("mail contains a token link")
        .1
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

fn csrf(page: &str) -> String {
    page.rsplit_once("name=\"authenticity_token\" value=\"")
        .expect("a CSRF field")
        .1
        .split('"')
        .next()
        .unwrap()
        .to_string()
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

fn html(reply: &Reply) -> &str {
    match &reply.body {
        Body::Html(html) => html,
        other => panic!("expected HTML, got {other:?}"),
    }
}

fn json(reply: &Reply) -> &serde_json::Value {
    match &reply.body {
        Body::Json(json) => json,
        other => panic!("expected JSON, got {other:?}"),
    }
}

fn cookie_value(reply: &Reply, name: &str) -> Option<String> {
    reply
        .cookies
        .iter()
        .find(|cookie| cookie.name == name)
        .map(|cookie| cookie.value.clone())
}

async fn enable_totp(auth: &Auth, store: &MemoryStore) -> (String, Vec<String>) {
    let user = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let id = user.id.unwrap();
    let (secret, _) = auth.begin_totp(id).await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = totp_code(&secret, now).unwrap();
    let codes = auth.confirm_totp(id, &code).await.unwrap();
    (secret, codes)
}

#[tokio::test]
async fn migration_creates_the_user_and_token_tables() {
    let names = SCHEMA.iter().map(|table| table.name).collect::<Vec<_>>();
    assert!(names.contains(&"users"));
    assert!(names.contains(&"auth_tokens"));
    assert!(names.contains(&"auth_api_tokens"));
    assert!(names.contains(&"auth_totp"));
}

#[tokio::test]
async fn registration_normalizes_and_hashes() {
    let (auth, _, store) = setup();
    let user = auth
        .register(" Ada@Example.COM ", PASSWORD, PASSWORD)
        .await
        .unwrap();
    assert_eq!(user.email, "ada@example.com");
    assert_eq!(user.id, 1);
    assert!(user.confirmed);
    let stored = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    assert!(!stored.encrypted_password.contains(PASSWORD));
    assert!(stored.encrypted_password.starts_with("$argon2id$"));

    let duplicate = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap_err();
    assert_eq!(
        duplicate.field_error("email"),
        Some("has already been taken")
    );
    assert!(auth
        .register("grace@example.com", "short", "short")
        .await
        .unwrap_err()
        .field_error("password")
        .is_some());
    assert!(auth
        .register("grace@example.com", PASSWORD, "different password")
        .await
        .unwrap_err()
        .field_error("password_confirmation")
        .is_some());
    assert!(auth
        .register("grace@example.com", PASSWORD, "")
        .await
        .unwrap_err()
        .field_error("password_confirmation")
        .is_some());
}

#[tokio::test]
async fn sign_in_tracks_the_user_and_resists_enumeration() {
    let (auth, _, _) = setup();
    register(&auth).await;
    let mut session = MemorySession::new();
    let sign_in = auth
        .sign_in(
            "ADA@example.com",
            PASSWORD,
            false,
            Some("203.0.113.7"),
            &mut session,
        )
        .await
        .unwrap();
    assert_eq!(sign_in.user.sign_in_count, 1);
    assert_eq!(sign_in.remember_token, None);
    assert_eq!(sign_in.user.current_sign_in_ip, "203.0.113.7");
    assert!(auth.current_user(&session).await.unwrap().is_some());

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
    assert_eq!(wrong.message(), unknown.message());
    assert_eq!(wrong.message(), "Invalid email or password.");
}

#[tokio::test]
async fn lockout_issues_one_unlock_link_and_unlock_restores_sign_in() {
    let config = AuthConfig {
        maximum_attempts: 2,
        throttle_attempts: 20,
        ..AuthConfig::default()
    };
    let (auth, mailer, _) = setup_with(config);
    register(&auth).await;
    let mut signed_in = MemorySession::new();
    let remember = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut signed_in)
        .await
        .unwrap()
        .remember_token
        .unwrap();
    let mut attempts = MemorySession::new();
    for _ in 0..2 {
        auth.sign_in("ada@example.com", "wrong", false, None, &mut attempts)
            .await
            .unwrap_err();
    }
    let locked = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut attempts)
        .await
        .unwrap_err();
    assert_eq!(locked.status(), StatusCode::UNAUTHORIZED);
    assert!(auth.current_user(&signed_in).await.unwrap().is_none());
    assert!(auth
        .resume(&remember, &mut MemorySession::new())
        .await
        .unwrap()
        .is_none());
    let unlock = mailer.last_for("unlock").expect("unlock mail");
    assert_eq!(unlock.to, "ada@example.com");
    let user = auth.unlock(&token(&unlock)).await.unwrap();
    assert!(!user.locked);
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut attempts)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_reset_is_single_use_and_revokes_old_sessions_and_remember_tokens() {
    let (auth, mailer, _) = setup();
    register(&auth).await;
    let mut old_session = MemorySession::new();
    let sign_in = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut old_session)
        .await
        .unwrap();
    let remember = sign_in.remember_token.unwrap();
    let api = auth
        .issue_api_token(sign_in.user.id, "reset-test", Duration::from_secs(3600))
        .await
        .unwrap();

    auth.request_magic_link("ada@example.com").await.unwrap();
    let old_magic = token(&mailer.last_for("magic_link").expect("magic link"));
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let raw = token(&mailer.last_for("reset_password").expect("reset mail"));
    let mut reset_session = MemorySession::new();
    let user = auth
        .reset_password(
            &raw,
            "a brand new long password",
            "a brand new long password",
            &mut reset_session,
        )
        .await
        .unwrap();
    assert!(user.id > 0);
    assert!(auth.current_user(&old_session).await.unwrap().is_none());
    assert!(auth
        .authenticate_api_token(&api.raw)
        .await
        .unwrap()
        .is_none());
    assert!(
        mailer.last_for("security").is_some(),
        "a completed reset must notify the owner"
    );
    assert!(
        auth.magic_sign_in(&old_magic, false, None, &mut MemorySession::new())
            .await
            .is_err(),
        "a completed reset must invalidate older one-time links"
    );
    assert!(auth
        .resume(&remember, &mut MemorySession::new())
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .reset_password(
            &raw,
            "another long password",
            "another long password",
            &mut reset_session,
        )
        .await
        .is_err());
    assert!(auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut old_session)
        .await
        .is_err());
    assert!(auth
        .sign_in(
            "ada@example.com",
            "a brand new long password",
            false,
            None,
            &mut old_session,
        )
        .await
        .is_ok());
}

#[tokio::test]
async fn two_password_resets_with_one_token_have_one_winner() {
    let (auth, mailer, _) = setup();
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let raw = token(&mailer.last_for("reset_password").expect("reset mail"));
    let mut first = MemorySession::new();
    let mut second = MemorySession::new();
    let (first, second) = tokio::join!(
        auth.reset_password(
            &raw,
            "a brand new long password",
            "a brand new long password",
            &mut first,
        ),
        auth.reset_password(
            &raw,
            "another brand new password",
            "another brand new password",
            &mut second,
        ),
    );
    assert_eq!(
        usize::from(first.is_ok()) + usize::from(second.is_ok()),
        1,
        "a one-time reset token must have exactly one winner"
    );
}

#[tokio::test]
async fn admin_reset_revokes_credentials_and_leaves_the_password_to_the_owner() {
    let (auth, mailer, store) = setup();
    register(&auth).await;
    let user = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let id = user.id.unwrap();
    let mut old_session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, true, None, &mut old_session)
        .await
        .unwrap();
    let api = auth
        .issue_api_token(id, "admin-reset-test", Duration::from_secs(3600))
        .await
        .unwrap();
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let old_link = token(&mailer.last_for("reset_password").expect("old reset mail"));

    auth.admin_request_password_reset("ada@example.com")
        .await
        .unwrap();
    assert!(
        auth.current_user(&old_session).await.unwrap().is_none(),
        "an administrator reset must revoke existing sessions"
    );
    assert!(
        auth.authenticate_api_token(&api.raw)
            .await
            .unwrap()
            .is_none(),
        "an administrator reset must revoke API credentials"
    );
    let mail = mailer
        .last_for("reset_password")
        .expect("the administrator sends the reset link to the owner");
    assert!(mail
        .body
        .contains("An administrator started a password reset"));
    assert!(
        mailer.last_for("security").is_some(),
        "the owner must receive a security notice"
    );
    assert!(
        auth.sign_in(
            "ada@example.com",
            PASSWORD,
            false,
            None,
            &mut MemorySession::new(),
        )
        .await
        .is_err(),
        "an administrator reset must invalidate the old password"
    );

    assert!(
        auth.reset_password(
            &old_link,
            "a stale long password",
            "a stale long password",
            &mut MemorySession::new(),
        )
        .await
        .is_err(),
        "an administrator restart must invalidate the older reset link"
    );
    let mut reset_session = MemorySession::new();
    let reset_user = auth
        .reset_password(
            &token(&mail),
            "a brand new long password",
            "a brand new long password",
            &mut reset_session,
        )
        .await
        .unwrap();
    assert_eq!(reset_user.id, id);
    assert!(auth.current_user(&reset_session).await.unwrap().is_none());
    assert!(auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut old_session)
        .await
        .is_err());
    assert!(auth
        .sign_in(
            "ada@example.com",
            "a brand new long password",
            false,
            None,
            &mut old_session,
        )
        .await
        .is_ok());
}

#[tokio::test]
async fn admin_reset_does_not_bypass_totp() {
    let config = AuthConfig {
        sign_in_after_reset: true,
        ..AuthConfig::default()
    };
    let (auth, mailer, store) = setup_with(config);
    register(&auth).await;
    let (secret, _) = enable_totp(&auth, &store).await;

    auth.admin_request_password_reset("ada@example.com")
        .await
        .unwrap();
    let mail = mailer.last_for("reset_password").expect("reset mail");
    let mut session = MemorySession::new();
    let user = auth
        .reset_password(
            &token(&mail),
            "a brand new long password",
            "a brand new long password",
            &mut session,
        )
        .await
        .unwrap();
    assert!(user.totp_enabled);
    assert!(
        auth.current_user(&session).await.unwrap().is_none(),
        "a reset on a TOTP account must not create a session"
    );
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = totp_code(&secret, now).unwrap();
    auth.sign_in_totp(&code, None, &mut session).await.unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn admin_reset_does_not_reveal_an_unknown_address() {
    let (auth, mailer, _) = setup();
    auth.admin_request_password_reset("missing@example.com")
        .await
        .unwrap();
    assert!(mailer.messages().is_empty());
}

#[tokio::test]
async fn confirmation_blocks_sign_in_until_the_link_is_used() {
    let config = AuthConfig {
        confirmable: true,
        ..AuthConfig::default()
    };
    let (auth, mailer, _) = setup_with(config);
    register(&auth).await;
    let mut session = MemorySession::new();
    let blocked = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(blocked.status(), StatusCode::UNAUTHORIZED);
    assert!(blocked.message().contains("confirm"));

    let mail = mailer.last_for("confirmation").expect("confirmation mail");
    let user = auth.confirm(&token(&mail)).await.unwrap();
    assert!(user.confirmed);
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
}

#[tokio::test]
async fn unconfirmed_accounts_keep_the_configured_grace_session() {
    let config = AuthConfig {
        confirmable: true,
        allow_unconfirmed_access_for: Duration::from_secs(60),
        ..AuthConfig::default()
    };
    let (auth, _, _) = setup_with(config);
    register(&auth).await;
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn remembered_browsers_resume_and_sign_out_revokes_them() {
    let (auth, _, _) = setup();
    register(&auth).await;
    let mut first = MemorySession::new();
    let raw = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut first)
        .await
        .unwrap()
        .remember_token
        .expect("remember token");
    let mut second = MemorySession::new();
    let resumed = auth.resume(&raw, &mut second).await.unwrap().unwrap();
    assert_eq!(resumed.user.email, "ada@example.com");
    assert!(auth.current_user(&second).await.unwrap().is_some());
    auth.sign_out(Some(&resumed.user), &mut second)
        .await
        .unwrap();
    assert!(auth
        .resume(&raw, &mut MemorySession::new())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn magic_links_are_single_use_and_sign_in() {
    let (auth, mailer, _) = setup();
    register(&auth).await;
    auth.request_magic_link("ada@example.com").await.unwrap();
    let raw = token(&mailer.last_for("magic_link").expect("magic mail"));
    let mut session = MemorySession::new();
    let sign_in = auth
        .magic_sign_in(&raw, false, None, &mut session)
        .await
        .unwrap();
    assert_eq!(sign_in.user.email, "ada@example.com");
    assert!(auth.current_user(&session).await.unwrap().is_some());
    assert!(auth
        .magic_sign_in(&raw, false, None, &mut session)
        .await
        .is_err());
}

#[tokio::test]
async fn throttling_stops_repeated_guesses_before_lockout() {
    let config = AuthConfig {
        maximum_attempts: 10,
        throttle_attempts: 2,
        ..AuthConfig::default()
    };
    let (auth, _, _) = setup_with(config);
    register(&auth).await;
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", "wrong", false, None, &mut session)
        .await
        .unwrap_err();
    auth.sign_in("ada@example.com", "wrong", false, None, &mut session)
        .await
        .unwrap_err();
    let throttled = auth
        .sign_in("ada@example.com", "wrong", false, None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(throttled.message().contains("Too many attempts"));
}

#[tokio::test]
async fn a_spray_across_emails_hits_the_ip_throttle() {
    let config = AuthConfig {
        maximum_attempts: 100,
        throttle_attempts: 1,
        ..AuthConfig::default()
    };
    let (auth, _, _) = setup_with(config);
    let mut session = MemorySession::new();
    let ip = Some("198.51.100.44");
    for email in [
        "one@example.com",
        "two@example.com",
        "three@example.com",
        "four@example.com",
    ] {
        auth.sign_in(email, "wrong", false, ip, &mut session)
            .await
            .unwrap_err();
    }
    let throttled = auth
        .sign_in("five@example.com", "wrong", false, ip, &mut session)
        .await
        .unwrap_err();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);

    let other = auth
        .sign_in(
            "six@example.com",
            "wrong",
            false,
            Some("198.51.100.46"),
            &mut session,
        )
        .await
        .unwrap_err();
    assert_ne!(other.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_successful_sign_in_does_not_reset_the_ip_budget() {
    let config = AuthConfig {
        maximum_attempts: 100,
        throttle_attempts: 1,
        ..AuthConfig::default()
    };
    let (auth, _, _) = setup_with(config);
    register(&auth).await;
    let mut session = MemorySession::new();
    let ip = Some("198.51.100.45");
    for email in ["one@example.com", "two@example.com", "three@example.com"] {
        auth.sign_in(email, "wrong", false, ip, &mut session)
            .await
            .unwrap_err();
    }
    auth.sign_in("ada@example.com", PASSWORD, false, ip, &mut session)
        .await
        .unwrap();
    let throttled = auth
        .sign_in("four@example.com", "wrong", false, ip, &mut session)
        .await
        .unwrap_err();
    assert_eq!(throttled.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn api_tokens_are_hashed_and_revocable() {
    let (auth, _, store) = setup();
    register(&auth).await;
    let user = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let user_id = user.id.unwrap();
    let issued = auth
        .issue_api_token(user_id, "cli", Duration::from_secs(3600))
        .await
        .unwrap();

    assert!(issued.raw.starts_with("iron_api_"));
    assert_eq!(issued.token.digest.len(), 64);
    assert_ne!(issued.token.digest, issued.raw);
    let stored = store
        .find_api_token(&issued.token.digest)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.name, "cli");

    let found = auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.email, "ada@example.com");
    assert!(store
        .find_api_token(&issued.token.digest)
        .await
        .unwrap()
        .unwrap()
        .last_used_at
        .is_some());

    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::AUTHORIZATION,
        http::HeaderValue::from_str(&format!("Bearer {}", issued.raw)).unwrap(),
    );
    assert_eq!(
        RequestGuard::user(&auth, &headers)
            .await
            .unwrap()
            .unwrap()
            .id,
        user_id
    );

    auth.change_password(user_id, PASSWORD, "new-password-123", "new-password-123")
        .await
        .unwrap();
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_none());
    let issued = auth
        .issue_api_token(user_id, "cli", Duration::from_secs(3600))
        .await
        .unwrap();

    assert!(auth
        .revoke_api_token(user_id, issued.token.id.unwrap())
        .await
        .unwrap());
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_none());
    assert!(!auth
        .revoke_api_token(user_id, issued.token.id.unwrap())
        .await
        .unwrap());
}

#[tokio::test]
async fn an_api_token_does_not_bypass_a_lockout() {
    let config = AuthConfig {
        maximum_attempts: 1,
        ..AuthConfig::default()
    };
    let (auth, _, store) = setup_with(config);
    register(&auth).await;
    let user = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let issued = auth
        .issue_api_token(user.id.unwrap(), "cli", Duration::from_secs(3600))
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", "wrong", false, None, &mut session)
        .await
        .unwrap_err();

    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn an_expired_api_token_is_deleted() {
    let (auth, _, store) = setup();
    register(&auth).await;
    let user = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let raw = "expired-api-token";
    let digest = Sha256::digest(raw.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    store
        .insert_api_token(ApiToken {
            user_id: user.id.unwrap(),
            name: "old".to_string(),
            digest: digest.clone(),
            expires_at: "2000-01-01 00:00:00".to_string(),
            ..ApiToken::default()
        })
        .await
        .unwrap();

    assert!(auth.authenticate_api_token(raw).await.unwrap().is_none());
    assert!(store.find_api_token(&digest).await.unwrap().is_none());
}

#[tokio::test]
async fn timeout_expires_a_session() {
    let config = AuthConfig {
        timeout: Duration::from_secs(1),
        ..AuthConfig::default()
    };
    let (auth, _, _) = setup_with(config);
    register(&auth).await;
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(auth.current_user(&session).await.unwrap().is_none());
}

#[tokio::test]
async fn an_expired_reset_token_is_rejected() {
    let config = AuthConfig {
        reset_within: Duration::ZERO,
        ..AuthConfig::default()
    };
    let (auth, mailer, _) = setup_with(config);
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let raw = token(&mailer.last_for("reset_password").expect("reset mail"));
    let error = auth
        .reset_password(
            &raw,
            "a brand new long password",
            "a brand new long password",
            &mut MemorySession::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_router_works_without_an_application() {
    let (auth, _, _) = setup();
    let reply = auth
        .handle(request(Method::GET, "/login"), &mut MemorySession::new())
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(html(&reply).contains("<form"));
}

#[tokio::test]
async fn reset_requests_do_not_reveal_whether_an_account_exists() {
    let (auth, mailer, _) = setup();
    auth.request_password_reset("missing@example.com")
        .await
        .unwrap();
    assert!(mailer.last_for("reset_password").is_none());
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    assert_eq!(
        mailer.last_for("reset_password").expect("a reset mail").to,
        "ada@example.com"
    );
}

#[tokio::test]
async fn application_installs_the_router_and_round_trips_a_cookie_session() {
    let (auth, _, _) = setup();
    let mut session = MemorySession::new();
    let page = auth
        .handle(request(Method::GET, "/register"), &mut session)
        .await;
    assert_eq!(page.status, StatusCode::OK);
    let token = csrf(html(&page));

    let rejected = auth
        .handle(
            {
                let mut post = request(Method::POST, "/register");
                post.params = params(&[
                    ("email", "ada@example.com"),
                    ("password", PASSWORD),
                    ("password_confirmation", PASSWORD),
                ]);
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(rejected.status, StatusCode::FORBIDDEN);

    let registered = auth
        .handle(
            {
                let mut post = request(Method::POST, "/register");
                post.params = params(&[
                    ("authenticity_token", &token),
                    ("email", "ada@example.com"),
                    ("password", PASSWORD),
                    ("password_confirmation", PASSWORD),
                ]);
                post.csrf_submitted = Some(token.clone());
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(registered.status, StatusCode::SEE_OTHER);
    assert_eq!(registered.headers[0].1.to_str().unwrap(), "/");

    let token = session.csrf_token().to_string();
    let logged_out = auth
        .handle(
            {
                let mut post = request(Method::POST, "/logout");
                post.csrf_submitted = Some(token);
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(logged_out.status, StatusCode::SEE_OTHER);

    let login_page = auth
        .handle(request(Method::GET, "/login"), &mut session)
        .await;
    let token = csrf(html(&login_page));
    let signed_in = auth
        .handle(
            {
                let mut post = request(Method::POST, "/login");
                post.params = params(&[
                    ("authenticity_token", &token),
                    ("email", "ada@example.com"),
                    ("password", PASSWORD),
                    ("remember_me", "1"),
                ]);
                post.csrf_submitted = Some(token.clone());
                post.wants_json = true;
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::OK);
    let remember =
        cookie_value(&signed_in, "_iron_auth_session_remember").expect("remember cookie");

    let mut resumed = request(Method::GET, "/session");
    resumed.wants_json = true;
    resumed.remember_token = Some(remember);
    let resumed = auth.handle(resumed, &mut MemorySession::new()).await;
    assert_eq!(resumed.status, StatusCode::OK);
    assert_eq!(json(&resumed)["user"]["email"], "ada@example.com");

    let token = session.csrf_token().to_string();
    let logout = auth
        .handle(
            {
                let mut post = request(Method::POST, "/logout");
                post.csrf_submitted = Some(token);
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(logout.status, StatusCode::SEE_OTHER);
    assert!(auth.current_user(&session).await.unwrap().is_none());
}

#[tokio::test]
async fn html_registration_shows_the_field_error() {
    let (auth, _, _) = setup();
    register(&auth).await;
    let mut session = MemorySession::new();
    let page = auth
        .handle(request(Method::GET, "/register"), &mut session)
        .await;
    let token = csrf(html(&page));
    let rejected = auth
        .handle(
            {
                let mut post = request(Method::POST, "/register");
                post.params = params(&[
                    ("authenticity_token", &token),
                    ("email", "ada@example.com"),
                    ("password", PASSWORD),
                    ("password_confirmation", PASSWORD),
                ]);
                post.csrf_submitted = Some(token);
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(rejected.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html(&rejected).contains("Email has already been taken"));
}

#[tokio::test]
async fn application_resets_a_password_over_http() {
    let config = AuthConfig {
        sign_in_after_reset: true,
        ..AuthConfig::default()
    };
    let (auth, mailer, _) = setup_with(config);
    register(&auth).await;
    let mut session = MemorySession::new();
    let page = auth
        .handle(request(Method::GET, "/password/forgot"), &mut session)
        .await;
    let token = csrf(html(&page));
    let sent = auth
        .handle(
            {
                let mut post = request(Method::POST, "/password/forgot");
                post.params =
                    params(&[("authenticity_token", &token), ("email", "ada@example.com")]);
                post.csrf_submitted = Some(token.clone());
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(sent.status, StatusCode::OK);
    let reset_token = token_from(&mailer);
    let reset = auth
        .handle(
            {
                let mut post = request(Method::POST, "/password/reset");
                post.params = params(&[
                    ("authenticity_token", &token),
                    ("token", &reset_token),
                    ("password", "a new long password"),
                    ("password_confirmation", "a new long password"),
                ]);
                post.csrf_submitted = Some(token);
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(reset.status, StatusCode::SEE_OTHER);
    assert!(auth.current_user(&session).await.unwrap().is_some());
    assert!(
        mailer.last_for("security").is_some(),
        "a completed password reset must notify the account owner"
    );
}

fn token_from(mailer: &MemoryMailer) -> String {
    token(&mailer.last_for("reset_password").expect("reset mail"))
}

#[tokio::test]
async fn application_installs_a_mailer_for_recovery() {
    let (auth, mailer, _) = setup();
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    assert_eq!(
        mailer.last_for("reset_password").expect("reset mail").to,
        "ada@example.com"
    );
}

#[tokio::test]
async fn totp_stops_password_and_magic_sign_in() {
    let (auth, mailer, store) = setup();
    register(&auth).await;
    let (secret, codes) = enable_totp(&auth, &store).await;
    let account = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let user_id = account.id.unwrap();
    let version_before = account.session_version;
    let api = auth
        .issue_api_token(user_id, "recovery-test", Duration::from_secs(3600))
        .await
        .unwrap();
    assert_eq!(codes.len(), 10);

    let mut session = MemorySession::new();
    let pending = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(pending.totp_required);
    assert!(pending.remember_token.is_none());
    assert!(auth.current_user(&session).await.unwrap().is_none());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = totp_code(&secret, now).unwrap();
    let signed_in = auth.sign_in_totp(&code, None, &mut session).await.unwrap();
    assert!(!signed_in.totp_required);
    assert!(auth.current_user(&session).await.unwrap().is_some());

    auth.sign_out(Some(&signed_in.user), &mut session)
        .await
        .unwrap();
    let pending = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(pending.totp_required);
    auth.sign_in_totp(&codes[0], None, &mut session)
        .await
        .unwrap();
    let decision = auth
        .authenticate_session(&session, &iron_auth_core::AuthContext::new())
        .await
        .unwrap();
    let principal = decision.principal().expect("recovery sign-in is allowed");
    assert!(principal
        .methods
        .contains(&iron_auth_core::AuthenticationMethod::RecoveryCode));
    assert_eq!(principal.assurance, iron_auth_core::AssuranceLevel::Aal2);
    assert!(
        mailer.last_for("security").is_some(),
        "recovery-code use must notify the account owner"
    );
    assert!(
        auth.authenticate_api_token(&api.raw)
            .await
            .unwrap()
            .is_none(),
        "recovery-code use must revoke API tokens"
    );
    let version_after = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap()
        .session_version;
    assert!(
        version_after > version_before,
        "recovery-code use must revoke existing sessions"
    );
    auth.sign_out(None, &mut session).await.unwrap();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let reused = auth
        .sign_in_totp(&codes[0], None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(
        reused.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "reused code: {}",
        reused.message()
    );

    let mut first = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut first)
        .await
        .unwrap();
    let mut second = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut second)
        .await
        .unwrap();
    let (one, two) = tokio::join!(
        auth.sign_in_totp(&codes[1], None, &mut first),
        auth.sign_in_totp(&codes[1], None, &mut second),
    );
    let successes = usize::from(one.is_ok()) + usize::from(two.is_ok());
    assert_eq!(successes, 1, "one recovery code produced two sessions");
    let rejected = one.err().or(two.err()).expect("one attempt fails");
    // The winning recovery use bumps the session version. The loser can see
    // that as an expired challenge (401) or an already-spent code (422); both
    // refuse the second session.
    assert!(
        matches!(
            rejected.status(),
            StatusCode::UNAUTHORIZED | StatusCode::UNPROCESSABLE_ENTITY
        ),
        "unexpected rejection: {}",
        rejected.message()
    );
}

#[tokio::test]
async fn totp_magic_link_still_asks_for_the_second_factor() {
    let (auth, mailer, store) = setup();
    register(&auth).await;
    let (secret, _) = enable_totp(&auth, &store).await;
    auth.request_magic_link("ada@example.com").await.unwrap();
    let raw = token(&mailer.last_for("magic_link").expect("magic mail"));
    let mut session = MemorySession::new();
    let pending = auth
        .magic_sign_in(&raw, false, None, &mut session)
        .await
        .unwrap();
    assert!(pending.totp_required);
    assert!(auth.current_user(&session).await.unwrap().is_none());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = totp_code(&secret, now).unwrap();
    auth.sign_in_totp(&code, None, &mut session).await.unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn account_email_and_password_editing() {
    let (auth, _, store) = setup();
    register(&auth).await;
    let id = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();

    let wrong = auth
        .change_email(id, "grace@example.com", "wrong")
        .await
        .unwrap_err();
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let changed = auth
        .change_email(id, "Grace@Example.com", PASSWORD)
        .await
        .unwrap();
    assert_eq!(changed.email, "grace@example.com");
    assert!(auth
        .sign_in(
            "ada@example.com",
            PASSWORD,
            false,
            None,
            &mut MemorySession::new()
        )
        .await
        .is_err());

    let wrong = auth
        .change_password(id, "wrong", "a new long password", "a new long password")
        .await
        .unwrap_err();
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    auth.change_password(id, PASSWORD, "a new long password", "a new long password")
        .await
        .unwrap();
    assert!(auth
        .sign_in(
            "grace@example.com",
            PASSWORD,
            false,
            None,
            &mut MemorySession::new()
        )
        .await
        .is_err());
    auth.sign_in(
        "grace@example.com",
        "a new long password",
        false,
        None,
        &mut MemorySession::new(),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_remember_cookie_cannot_skip_totp() {
    let (auth, _, store) = setup();
    register(&auth).await;
    let mut session = MemorySession::new();
    let old_token = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
        .await
        .unwrap()
        .remember_token
        .expect("remember token");
    enable_totp(&auth, &store).await;
    assert!(auth
        .resume(&old_token, &mut MemorySession::new())
        .await
        .unwrap()
        .is_none());

    // Enrollment deleted the old token. Issue a fresh, valid remember token
    // directly to prove that `resume` itself refuses a TOTP account.
    let user = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let raw = format!("{}.fresh", user.session_version);
    let digest = Sha256::digest(raw.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    store
        .replace_tokens(
            user.id.unwrap(),
            TokenPurpose::Remember,
            &[AuthToken::new(
                user.id.unwrap(),
                TokenPurpose::Remember,
                digest,
                "2999-01-01T00:00:00Z".to_string(),
            )],
        )
        .await
        .unwrap();
    assert!(auth
        .resume(&raw, &mut MemorySession::new())
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_reset_with_totp_asks_for_the_second_factor() {
    let config = AuthConfig {
        sign_in_after_reset: true,
        ..AuthConfig::default()
    };
    let (auth, mailer, store) = setup_with(config);
    register(&auth).await;
    let (secret, _) = enable_totp(&auth, &store).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let raw = token(&mailer.last_for("reset_password").expect("reset mail"));
    let mut session = MemorySession::new();
    let user = auth
        .reset_password(
            &raw,
            "a new long password",
            "a new long password",
            &mut session,
        )
        .await
        .unwrap();
    assert!(user.totp_enabled);
    assert!(auth.current_user(&session).await.unwrap().is_none());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = totp_code(&secret, now).unwrap();
    auth.sign_in_totp(&code, None, &mut session).await.unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn totp_routes_ask_for_a_code_after_a_password() {
    let (auth, _, store) = setup();
    register(&auth).await;
    let (secret, _) = enable_totp(&auth, &store).await;

    let mut session = MemorySession::new();
    let page = auth
        .handle(request(Method::GET, "/login"), &mut session)
        .await;
    let token = csrf(html(&page));
    let pending = auth
        .handle(
            {
                let mut post = request(Method::POST, "/login");
                post.params = params(&[
                    ("authenticity_token", &token),
                    ("email", "ada@example.com"),
                    ("password", PASSWORD),
                ]);
                post.csrf_submitted = Some(token);
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(pending.status, StatusCode::SEE_OTHER);
    assert_eq!(pending.headers[0].1.to_str().unwrap(), "/auth/totp");
    let step_up = auth
        .authenticate_session(&session, &iron_auth_core::AuthContext::new())
        .await
        .unwrap();
    assert!(
        matches!(step_up, iron_auth_core::Decision::StepUp(_)),
        "a pending second factor is a step-up decision"
    );
    let page = auth
        .handle(request(Method::GET, "/totp"), &mut session)
        .await;
    assert_eq!(page.status, StatusCode::OK);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = totp_code(&secret, now).unwrap();
    let token = csrf(html(&page));
    let signed_in = auth
        .handle(
            {
                let mut post = request(Method::POST, "/totp");
                post.params = params(&[("authenticity_token", &token), ("code", &code)]);
                post.csrf_submitted = Some(token);
                post
            },
            &mut session,
        )
        .await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);
    assert!(auth.current_user(&session).await.unwrap().is_some());
    let decision = auth
        .authenticate_session(&session, &iron_auth_core::AuthContext::new())
        .await
        .unwrap();
    let principal = decision
        .principal()
        .expect("the completed session is allowed");
    assert_eq!(
        principal.methods,
        [
            iron_auth_core::AuthenticationMethod::Password,
            iron_auth_core::AuthenticationMethod::Totp,
        ]
    );
    assert_eq!(principal.assurance, iron_auth_core::AssuranceLevel::Aal2);
}

#[tokio::test]
async fn emails_are_normalized_and_validated() {
    use iron_auth_core::AuthUser;
    assert_eq!(
        AuthUser::normalize_email(" Ada@Example.COM "),
        "ada@example.com"
    );
    assert!(AuthUser::valid_email("ada@example.com"));
    assert!(!AuthUser::valid_email("ada"));
    assert!(!AuthUser::valid_email("ada@example"));
    assert!(!AuthUser::valid_email("a b@example.com"));
    let (auth, _, _) = setup();
    let error = auth
        .register("not-an-email", PASSWORD, PASSWORD)
        .await
        .unwrap_err();
    assert_eq!(error.field_error("email"), Some("is invalid"));
}
