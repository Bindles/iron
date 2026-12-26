//! AUTH-01 isolation tests T1-T10 over the neutral core service.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::Method;
use iron_auth_core::{
    read_session_envelope, set_scope_session, Auth, AuthConfig, AuthContext, AuthStore,
    ChallengeKind, CookieConfig, MemoryMailer, MemorySession, MemoryStore, RequestData,
    ScopeSession, Session, AUTH_ENVELOPE_KEY, LEGACY_CSRF_KEY, LEGACY_SESSION_VERSION_KEY,
    LEGACY_SIGNED_IN_AT_KEY, LEGACY_USER_ID_KEY,
};

const PASSWORD: &str = "correct horse battery staple";
const ADMIN_PASSWORD: &str = "another correct horse battery staple";

fn auth(scope: &str, mailer: &MemoryMailer) -> (Auth, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let config = AuthConfig {
        scope: scope.to_string(),
        base_url: "http://example.test".to_string(),
        ..AuthConfig::default()
    };
    let cookies = CookieConfig::for_scope(scope).unwrap();
    let auth =
        Auth::new_with_mailer(store.clone(), config, cookies, Arc::new(mailer.clone())).unwrap();
    (auth, store)
}

async fn register_and_sign_in(
    auth: &Auth,
    email: &str,
    password: &str,
    session: &mut MemorySession,
) -> i64 {
    let _ = auth.register(email, password, password).await.unwrap();
    auth.sign_in(email, password, false, None, session)
        .await
        .unwrap()
        .user
        .id
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

async fn token(session: &MemorySession, scope: &str) -> String {
    read_session_envelope(session)
        .await
        .unwrap()
        .get(scope)
        .expect("scope signed in")
        .csrf
        .clone()
}

#[tokio::test]
async fn t1_user_then_admin_sign_in_keeps_both_sessions_valid() {
    let user_mailer = MemoryMailer::new();
    let admin_mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &user_mailer);
    let (admin_auth, _) = auth("admin", &admin_mailer);
    let mut session = MemorySession::new();

    register_and_sign_in(&user_auth, "user@example.com", PASSWORD, &mut session).await;
    register_and_sign_in(&admin_auth, "admin@example.com", PASSWORD, &mut session).await;

    assert_eq!(
        user_auth
            .current_user(&session)
            .await
            .unwrap()
            .unwrap()
            .email,
        "user@example.com"
    );
    assert_eq!(
        admin_auth
            .current_user(&session)
            .await
            .unwrap()
            .unwrap()
            .email,
        "admin@example.com"
    );
    let envelope = read_session_envelope(&session).await.unwrap();
    assert_eq!(envelope.len(), 2);
    assert!(envelope.get("user").is_some());
    assert!(envelope.get("admin").is_some());
    assert_ne!(
        envelope.csrf_for("user").unwrap(),
        envelope.csrf_for("admin").unwrap()
    );
}

#[tokio::test]
async fn t2_user_session_cannot_open_admin_page() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, _) = auth("admin", &mailer);
    let mut session = MemorySession::new();
    register_and_sign_in(&user_auth, "user@example.com", PASSWORD, &mut session).await;

    assert!(admin_auth.current_user(&session).await.unwrap().is_none());
    let reply = admin_auth
        .handle(RequestData::new(Method::GET, "/account"), &mut session)
        .await;
    assert_eq!(reply.status.as_u16(), 303);
    assert_eq!(
        reply
            .headers
            .iter()
            .find(|(name, _)| name.as_str() == "location")
            .and_then(|(_, value)| value.to_str().ok()),
        Some("/admin/auth/login")
    );
}

#[tokio::test]
async fn t3_user_sign_out_keeps_admin_signed_in() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, _) = auth("admin", &mailer);
    let mut session = MemorySession::new();
    register_and_sign_in(&user_auth, "user@example.com", PASSWORD, &mut session).await;
    register_and_sign_in(&admin_auth, "admin@example.com", PASSWORD, &mut session).await;

    user_auth.sign_out(None, &mut session).await.unwrap();
    assert!(user_auth.current_user(&session).await.unwrap().is_none());
    assert_eq!(
        admin_auth
            .current_user(&session)
            .await
            .unwrap()
            .unwrap()
            .email,
        "admin@example.com"
    );
    let envelope = read_session_envelope(&session).await.unwrap();
    assert!(envelope.get("user").is_none());
    assert!(envelope.get("admin").is_some());
}

#[tokio::test]
async fn t4_admin_version_bump_or_timeout_clears_only_admin() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, admin_store) = auth("admin", &mailer);
    let mut session = MemorySession::new();
    register_and_sign_in(&user_auth, "user@example.com", PASSWORD, &mut session).await;
    let admin_id =
        register_and_sign_in(&admin_auth, "admin@example.com", PASSWORD, &mut session).await;

    // Rotation: admin signs in again and the user session survives.
    admin_auth
        .sign_in("admin@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(user_auth.current_user(&session).await.unwrap().is_some());
    assert!(admin_auth.current_user(&session).await.unwrap().is_some());

    // Server-side version bump invalidates only admin.
    admin_store.revoke_sessions(admin_id).await.unwrap();
    assert!(user_auth.current_user(&session).await.unwrap().is_some());
    assert!(admin_auth.current_user(&session).await.unwrap().is_none());

    // Re-sign admin, then expire only the admin entry's started_at.
    admin_auth
        .sign_in("admin@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let envelope = read_session_envelope(&session).await.unwrap();
    let admin = envelope.get("admin").unwrap();
    let expired = ScopeSession::new(
        admin.user_id.clone(),
        admin.session_version,
        admin.csrf.clone(),
        now_unix() - 10_000,
    )
    .unwrap();
    set_scope_session(&mut session, "admin", expired)
        .await
        .unwrap();
    assert!(user_auth.current_user(&session).await.unwrap().is_some());
    assert!(admin_auth.current_user(&session).await.unwrap().is_none());

    // A request through the admin mount clears the stale admin entry only.
    let reply = admin_auth
        .handle(RequestData::new(Method::GET, "/session"), &mut session)
        .await;
    assert_eq!(reply.status.as_u16(), 200);
    let envelope = read_session_envelope(&session).await.unwrap();
    assert!(envelope.get("admin").is_none());
    assert!(envelope.get("user").is_some());
    assert!(user_auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn t5_user_api_token_is_not_valid_on_admin_mount() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, _) = auth("admin", &mailer);
    let user = user_auth
        .register("user@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let issued = user_auth
        .issue_api_token(user.id, "cli", Duration::from_secs(3600))
        .await
        .unwrap();

    assert!(user_auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_some());
    let decision = admin_auth
        .authenticate_bearer(&issued.raw, &AuthContext::new())
        .await
        .unwrap();
    assert_eq!(
        decision.challenge().map(|challenge| challenge.kind),
        Some(ChallengeKind::Invalid),
        "a token from another scope is a missing/invalid credential, not 403"
    );
}

#[tokio::test]
async fn t6_csrf_token_is_scoped_to_its_mount() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, _) = auth("admin", &mailer);
    let mut session = MemorySession::new();
    register_and_sign_in(&user_auth, "user@example.com", PASSWORD, &mut session).await;
    register_and_sign_in(&admin_auth, "admin@example.com", PASSWORD, &mut session).await;

    let user_token = token(&session, "user").await;
    let admin_token = token(&session, "admin").await;
    assert_ne!(user_token, admin_token);

    let mut cross = RequestData::new(Method::POST, "/logout");
    cross.wants_json = true;
    cross.csrf_submitted = Some(user_token.clone());
    let reply = admin_auth.handle(cross, &mut session).await;
    assert_eq!(reply.status.as_u16(), 403);
    assert!(admin_auth.current_user(&session).await.unwrap().is_some());

    let mut good = RequestData::new(Method::POST, "/logout");
    good.wants_json = true;
    good.csrf_submitted = Some(admin_token);
    let reply = admin_auth.handle(good, &mut session).await;
    assert_eq!(reply.status.as_u16(), 200);
    assert!(admin_auth.current_user(&session).await.unwrap().is_none());
    assert!(user_auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn t7_admin_sign_out_keeps_user_signed_in() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, _) = auth("admin", &mailer);
    let mut session = MemorySession::new();
    register_and_sign_in(&user_auth, "user@example.com", PASSWORD, &mut session).await;
    register_and_sign_in(&admin_auth, "admin@example.com", PASSWORD, &mut session).await;

    admin_auth.sign_out(None, &mut session).await.unwrap();
    assert!(admin_auth.current_user(&session).await.unwrap().is_none());
    assert_eq!(
        user_auth
            .current_user(&session)
            .await
            .unwrap()
            .unwrap()
            .email,
        "user@example.com"
    );
}

#[tokio::test]
async fn t8_same_email_registers_as_separate_accounts_with_separate_credentials() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, _) = auth("admin", &mailer);
    let email = "same@example.com";
    let user = user_auth.register(email, PASSWORD, PASSWORD).await.unwrap();
    let admin = admin_auth
        .register(email, ADMIN_PASSWORD, ADMIN_PASSWORD)
        .await
        .unwrap();
    assert_eq!(user.email, admin.email);

    let mut session = MemorySession::new();
    assert!(user_auth
        .sign_in(email, PASSWORD, false, None, &mut session)
        .await
        .is_ok());
    assert!(user_auth
        .sign_in(email, ADMIN_PASSWORD, false, None, &mut session)
        .await
        .is_err());
    let mut admin_session = MemorySession::new();
    assert!(admin_auth
        .sign_in(email, ADMIN_PASSWORD, false, None, &mut admin_session)
        .await
        .is_ok());
    assert!(admin_auth
        .sign_in(email, PASSWORD, false, None, &mut admin_session)
        .await
        .is_err());
}

#[tokio::test]
async fn t9_legacy_flat_session_reads_as_user_and_rewrites_as_v2() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let user = user_auth
        .register("legacy@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let legacy_csrf = "legacy-csrf-token";
    let started = now_unix().to_string();
    session
        .set(LEGACY_USER_ID_KEY, user.id.to_string())
        .await
        .unwrap();
    session
        .set(LEGACY_SESSION_VERSION_KEY, "0".to_string())
        .await
        .unwrap();
    session.set(LEGACY_SIGNED_IN_AT_KEY, started).await.unwrap();
    session
        .set(LEGACY_CSRF_KEY, legacy_csrf.to_string())
        .await
        .unwrap();

    assert_eq!(
        user_auth
            .current_user(&session)
            .await
            .unwrap()
            .unwrap()
            .email,
        "legacy@example.com"
    );
    let mut logout = RequestData::new(Method::POST, "/logout");
    logout.wants_json = true;
    logout.csrf_submitted = Some(legacy_csrf.to_string());
    let reply = user_auth.handle(logout, &mut session).await;
    assert_eq!(reply.status.as_u16(), 200);

    let raw = session.get(AUTH_ENVELOPE_KEY).await.unwrap().unwrap();
    assert!(raw.contains("\"v\":2"));
    for key in [
        LEGACY_USER_ID_KEY,
        LEGACY_SESSION_VERSION_KEY,
        LEGACY_SIGNED_IN_AT_KEY,
        LEGACY_CSRF_KEY,
    ] {
        assert_eq!(session.get(key).await.unwrap(), None, "legacy {key} kept");
    }
}

#[tokio::test]
async fn t10_admin_mail_links_and_remember_cookies_are_independent() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, _) = auth("admin", &mailer);
    admin_auth
        .register("admin@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    admin_auth
        .request_password_reset("admin@example.com")
        .await
        .unwrap();
    let mail = mailer.last().expect("admin reset mail");
    assert!(
        mail.body
            .contains("http://example.test/admin/auth/password/reset?token="),
        "{}",
        mail.body
    );
    assert!(
        !mail.body.contains("http://example.test/auth/"),
        "admin mail used the user mount: {}",
        mail.body
    );

    assert_ne!(
        user_auth.remember_cookie_name(),
        admin_auth.remember_cookie_name()
    );
    assert_eq!(
        user_auth.remember_cookie_name(),
        "_iron_auth_session_remember"
    );
    assert_eq!(
        admin_auth.remember_cookie_name(),
        "_iron_auth_admin_session_remember"
    );

    let user = user_auth
        .register("user@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let admin = admin_auth
        .register("admin2@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let user_sign_in = user_auth
        .sign_in("user@example.com", PASSWORD, true, None, &mut session)
        .await
        .unwrap();
    let admin_sign_in = admin_auth
        .sign_in("admin2@example.com", PASSWORD, true, None, &mut session)
        .await
        .unwrap();
    let user_remember = user_sign_in.remember_token.expect("user remember token");
    let admin_remember = admin_sign_in.remember_token.expect("admin remember token");
    assert_ne!(user_remember, admin_remember);

    // A user remember token cannot resume the admin scope and vice versa.
    let mut fresh = MemorySession::new();
    assert!(admin_auth
        .resume(&user_remember, &mut fresh)
        .await
        .unwrap()
        .is_none());
    assert!(user_auth
        .resume(&admin_remember, &mut fresh)
        .await
        .unwrap()
        .is_none());
    assert_ne!(user.id, 0);
    assert_ne!(admin.id, 0);
}

#[tokio::test]
async fn t11_password_change_clears_only_the_acting_scope() {
    let mailer = MemoryMailer::new();
    let (user_auth, _) = auth("user", &mailer);
    let (admin_auth, _) = auth("admin", &mailer);
    let mut session = MemorySession::new();
    register_and_sign_in(&user_auth, "user@example.com", PASSWORD, &mut session).await;
    register_and_sign_in(&admin_auth, "admin@example.com", PASSWORD, &mut session).await;
    let user_token = token(&session, "user").await;

    let new_password = "a fresh correct horse battery";
    let mut change = RequestData::new(Method::POST, "/account/password");
    change.wants_json = true;
    change.csrf_submitted = Some(user_token);
    change
        .params
        .insert("current_password".to_string(), PASSWORD.to_string());
    change
        .params
        .insert("password".to_string(), new_password.to_string());
    change.params.insert(
        "password_confirmation".to_string(),
        new_password.to_string(),
    );
    let reply = user_auth.handle(change, &mut session).await;
    assert_eq!(reply.status.as_u16(), 200);
    assert!(user_auth.current_user(&session).await.unwrap().is_none());
    assert_eq!(
        admin_auth
            .current_user(&session)
            .await
            .unwrap()
            .unwrap()
            .email,
        "admin@example.com",
        "changing the user password must not sign out admin"
    );

    // The new password signs user in again without touching admin.
    user_auth
        .sign_in("user@example.com", new_password, false, None, &mut session)
        .await
        .unwrap();
    assert!(user_auth.current_user(&session).await.unwrap().is_some());
    assert!(admin_auth.current_user(&session).await.unwrap().is_some());
}

fn throttled_auth(scope: &str, mailer: &MemoryMailer, attempts: u32) -> Auth {
    let store = Arc::new(MemoryStore::new());
    let config = AuthConfig {
        scope: scope.to_string(),
        base_url: "http://example.test".to_string(),
        throttle_attempts: attempts,
        throttle_window: Duration::from_secs(60),
        ..AuthConfig::default()
    };
    let cookies = CookieConfig::for_scope(scope).unwrap();
    Auth::new_with_mailer(store, config, cookies, Arc::new(mailer.clone())).unwrap()
}

#[tokio::test]
async fn t12_scoped_throttle_budgets_are_per_mount() {
    let mailer = MemoryMailer::new();
    let user_auth = throttled_auth("user", &mailer, 2);
    let admin_auth = throttled_auth("admin", &mailer, 2);
    let mut session = MemorySession::new();
    let _ = user_auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let _ = admin_auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();

    // Two wrong user attempts exhaust only the user scope's account budget.
    for _ in 0..2 {
        let err = user_auth
            .sign_in(
                "ada@example.com",
                "wrong-password",
                false,
                Some("203.0.113.20"),
                &mut session,
            )
            .await
            .unwrap_err();
        assert_eq!(err.status().as_u16(), 401);
    }
    let err = user_auth
        .sign_in(
            "ada@example.com",
            "wrong-password",
            false,
            Some("203.0.113.20"),
            &mut session,
        )
        .await
        .unwrap_err();
    assert_eq!(err.status().as_u16(), 429);

    // The same email in admin keeps its own budget and can sign in.
    admin_auth
        .sign_in(
            "ada@example.com",
            PASSWORD,
            false,
            Some("203.0.113.21"),
            &mut session,
        )
        .await
        .unwrap();
    let err = user_auth
        .sign_in(
            "ada@example.com",
            PASSWORD,
            false,
            Some("203.0.113.20"),
            &mut session,
        )
        .await
        .unwrap_err();
    assert_eq!(
        err.status().as_u16(),
        429,
        "admin success cleared user throttle"
    );

    // The admin mount allows 4 x 2 = 8 attempts from one IP; the user mount
    // has its own map and still answers 401 for the first attempt from that IP.
    let ip = "198.51.100.50";
    for i in 0..8 {
        let email = format!("admin-spray-{i}@example.com");
        let err = admin_auth
            .sign_in(&email, "wrong-password", false, Some(ip), &mut session)
            .await
            .unwrap_err();
        assert_eq!(err.status().as_u16(), 401, "admin attempt {i}");
    }
    let err = admin_auth
        .sign_in(
            "admin-spray-8@example.com",
            "wrong-password",
            false,
            Some(ip),
            &mut session,
        )
        .await
        .unwrap_err();
    assert_eq!(err.status().as_u16(), 429);
    let err = user_auth
        .sign_in(
            "user-spray@example.com",
            "wrong-password",
            false,
            Some(ip),
            &mut session,
        )
        .await
        .unwrap_err();
    assert_eq!(
        err.status().as_u16(),
        401,
        "admin mount IP budget throttled the user mount"
    );
}
