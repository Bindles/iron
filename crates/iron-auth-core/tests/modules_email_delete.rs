//! Tests for per-scope modules, email rules and account deletion.

use std::sync::Arc;
use std::time::Duration;

use http::{Method, StatusCode};
use iron_auth_core::{
    totp_code, Auth, AuthConfig, AuthError, AuthModules, AuthStore, AuthToken, Body, CookieConfig,
    EmailFormat, EmailRules, GoogleApi, GoogleProfile, MemorySession, MemoryStore, NoopMailer,
    Params, RequestData, Session, TokenPurpose,
};

struct NoGoogle;

#[async_trait::async_trait]
impl GoogleApi for NoGoogle {
    async fn profile(&self, _code: &str, _verifier: &str) -> Result<GoogleProfile, AuthError> {
        unreachable!("the module is disabled")
    }
}

const PASSWORD: &str = "correct horse battery staple";

fn auth_with(config: AuthConfig) -> (Auth, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new(store.clone(), config, CookieConfig::default()).unwrap();
    (auth, store)
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let mut params = Params::new();
    for (key, value) in pairs {
        params.insert(*key, *value);
    }
    params
}

fn request(method: Method, path: &str, session: &MemorySession) -> RequestData {
    let mut request = RequestData::new(method, path);
    request.csrf_submitted = Some(session.csrf_token().to_string());
    request
}

fn html(reply: &iron_auth_core::Reply) -> String {
    match &reply.body {
        Body::Html(body) => body.clone(),
        other => panic!("expected HTML, got {other:?}"),
    }
}

#[tokio::test]
async fn disabled_modules_return_not_found_and_hide_page_links() {
    let modules = AuthModules::all()
        .set("registerable", false)
        .set("recoverable", false)
        .set("magic_link", false)
        .set("api_tokens", false)
        .set("two_factor_authenticatable", false)
        .set("omniauthable", false)
        .set("rememberable", false);
    let config = AuthConfig {
        modules,
        google: Some(iron_auth_core::GoogleOAuth::new(
            "client-id",
            "client-secret",
        )),
        ..AuthConfig::default()
    };
    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new_with_google(
        store,
        config,
        CookieConfig::default(),
        Arc::new(NoopMailer),
        Some(Arc::new(NoGoogle)),
    )
    .unwrap();
    let mut session = MemorySession::new();

    for path in [
        "/register",
        "/password/forgot",
        "/magic",
        "/api-tokens",
        "/account/totp/start",
        "/oauth/google/start",
    ] {
        let reply = auth.handle(RequestData::get(path), &mut session).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "GET {path}");
    }
    let mut post = request(Method::POST, "/register", &session);
    post.params = params(&[
        ("email", "ada@example.com"),
        ("password", PASSWORD),
        ("password_confirmation", PASSWORD),
    ]);
    assert_eq!(
        auth.handle(post, &mut session).await.status,
        StatusCode::NOT_FOUND
    );
    let mut magic = request(Method::POST, "/magic", &session);
    magic.params = params(&[("email", "ada@example.com")]);
    assert_eq!(
        auth.handle(magic, &mut session).await.status,
        StatusCode::NOT_FOUND
    );

    let login = auth.handle(RequestData::get("/login"), &mut session).await;
    assert_eq!(login.status, StatusCode::OK);
    let page = html(&login);
    assert!(page.contains("Sign in"));
    assert!(!page.contains("Keep me signed in"));
    assert!(!page.contains("/password/forgot"));
    assert!(!page.contains("/register"));
    assert!(!page.contains("/magic"));
    assert!(!page.contains("Continue with Google"));

    assert_eq!(
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap_err()
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn disabled_login_and_rememberable_keep_other_scopes_independent() {
    let (admin, _) = auth_with(AuthConfig {
        modules: AuthModules::all()
            .set("database_authenticatable", false)
            .set("registerable", false),
        ..AuthConfig::default()
    });
    let (user, _) = auth_with(AuthConfig::default());
    let mut admin_session = MemorySession::new();
    assert_eq!(
        admin
            .handle(RequestData::get("/login"), &mut admin_session)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        admin
            .sign_in("ada@example.com", PASSWORD, false, None, &mut admin_session)
            .await
            .unwrap_err()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        user.handle(RequestData::get("/login"), &mut admin_session)
            .await
            .status,
        StatusCode::OK
    );

    let (no_remember, _) = auth_with(AuthConfig {
        modules: AuthModules::all().set("rememberable", false),
        ..AuthConfig::default()
    });
    no_remember
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let sign_in = no_remember
        .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
        .await
        .unwrap();
    assert!(sign_in.remember_token.is_none());
    let page = no_remember
        .handle(RequestData::get("/login"), &mut MemorySession::new())
        .await;
    assert!(!html(&page).contains("remember_me"));
}

#[tokio::test]
async fn lockable_timeoutable_and_trackable_modules_toggle_their_effects() {
    let (locked, store) = auth_with(AuthConfig {
        maximum_attempts: 1,
        modules: AuthModules::all().set("lockable", false),
        ..AuthConfig::default()
    });
    let user = locked
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    assert!(locked
        .sign_in(
            "ada@example.com",
            "wrong password",
            false,
            None,
            &mut session
        )
        .await
        .is_err());
    locked
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let saved = store.find_user_by_id(user.id).await.unwrap().unwrap();
    assert!(!saved.locked());
    assert_eq!(
        locked
            .handle(RequestData::get("/unlock"), &mut MemorySession::new())
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    let (no_track, store) = auth_with(AuthConfig {
        modules: AuthModules::all().set("trackable", false),
        ..AuthConfig::default()
    });
    let user = no_track
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    no_track
        .sign_in(
            "ada@example.com",
            PASSWORD,
            false,
            Some("203.0.113.5"),
            &mut session,
        )
        .await
        .unwrap();
    let saved = store.find_user_by_id(user.id).await.unwrap().unwrap();
    assert_eq!(saved.sign_in_count, 0);
    assert!(saved.current_sign_in_at.is_empty());
    assert!(saved.last_sign_in_ip.is_empty());

    let (no_timeout, _) = auth_with(AuthConfig {
        timeout: Duration::from_millis(1),
        modules: AuthModules::all().set("timeoutable", false),
        ..AuthConfig::default()
    });
    no_timeout
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    no_timeout
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert!(no_timeout.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn email_rules_apply_to_registration_and_email_changes() {
    let config = AuthConfig {
        email_rules: EmailRules {
            require_presence: true,
            format: EmailFormat::Pattern("*@example.com".to_string()),
        },
        ..AuthConfig::default()
    };
    let (auth, _) = auth_with(config);
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let error = auth
        .register("grace@other.test", PASSWORD, PASSWORD)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let error = auth
        .change_email(user.id, "grace@other.test", PASSWORD)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let changed = auth
        .change_email(user.id, "ada.new@example.com", PASSWORD)
        .await
        .unwrap();
    assert_eq!(changed.email, "ada.new@example.com");

    let any = AuthConfig {
        email_rules: EmailRules::any(),
        ..AuthConfig::default()
    };
    let (auth, _) = auth_with(any);
    let user = auth
        .register("plain-local-part", PASSWORD, PASSWORD)
        .await
        .unwrap();
    assert_eq!(user.email, "plain-local-part");

    let blank = AuthConfig {
        email_rules: EmailRules::standard().allow_blank(),
        ..AuthConfig::default()
    };
    let (auth, _) = auth_with(blank);
    let user = auth.register("", PASSWORD, PASSWORD).await.unwrap();
    assert_eq!(user.email, "");
    assert_eq!(
        auth.register("", PASSWORD, PASSWORD)
            .await
            .unwrap_err()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let standard = AuthConfig::default();
    let (auth, _) = auth_with(standard);
    assert_eq!(
        auth.register("plain-local-part", PASSWORD, PASSWORD)
            .await
            .unwrap_err()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let no_validatable = AuthConfig {
        modules: AuthModules::all().set("validatable", false),
        ..AuthConfig::default()
    };
    let (auth, _) = auth_with(no_validatable);
    auth.register("plain-local-part", PASSWORD, PASSWORD)
        .await
        .unwrap();
    assert_eq!(
        auth.register("", PASSWORD, PASSWORD)
            .await
            .unwrap_err()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    assert!(AuthConfig {
        email_rules: EmailRules::pattern(""),
        ..AuthConfig::default()
    }
    .normalized()
    .is_err());
}

#[tokio::test]
async fn deleting_an_account_needs_the_password_and_revokes_every_credential() {
    let (auth, store) = auth_with(AuthConfig::default());
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let other = auth
        .register("grace@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let sign_in = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
        .await
        .unwrap();
    let remember = sign_in.remember_token.unwrap();
    let issued = auth
        .issue_api_token(user.id, "cli", Duration::from_secs(3_600))
        .await
        .unwrap();
    let (secret, _) = auth.begin_totp(user.id).await.unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = totp_code(&secret, now).unwrap();
    auth.confirm_totp(user.id, &code).await.unwrap();
    store
        .replace_tokens(
            user.id,
            TokenPurpose::ResetPassword,
            &[AuthToken::new(
                user.id,
                TokenPurpose::ResetPassword,
                "reset-digest".to_string(),
                "2030-01-01 00:00:00".to_string(),
            )],
        )
        .await
        .unwrap();

    let mut wrong = request(Method::POST, "/account/delete", &session);
    wrong.params = params(&[("current_password", "wrong password")]);
    wrong.wants_json = true;
    let reply = auth.handle(wrong, &mut session).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(store.find_user_by_id(user.id).await.unwrap().is_some());
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_some());
    assert!(auth.current_user(&session).await.unwrap().is_some());

    let mut missing = request(Method::POST, "/account/delete", &session);
    missing.wants_json = true;
    assert_eq!(
        auth.handle(missing, &mut session).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(store.find_user_by_id(user.id).await.unwrap().is_some());

    let mut delete = request(Method::POST, "/account/delete", &session);
    delete.params = params(&[("current_password", PASSWORD)]);
    delete.wants_json = true;
    let reply = auth.handle(delete, &mut session).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.cookies.iter().any(|cookie| cookie.max_age == Some(0)));
    assert!(auth.current_user(&session).await.unwrap().is_none());
    assert!(store.find_user_by_id(user.id).await.unwrap().is_none());
    assert!(store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .is_none());
    for purpose in [
        TokenPurpose::Remember,
        TokenPurpose::ResetPassword,
        TokenPurpose::Confirmation,
        TokenPurpose::Unlock,
        TokenPurpose::MagicLink,
        TokenPurpose::TotpRecovery,
    ] {
        assert_eq!(
            store.count_tokens(user.id, purpose).await.unwrap(),
            0,
            "{purpose:?} tokens remain"
        );
    }
    assert!(store.list_api_tokens(user.id).await.unwrap().is_empty());
    assert!(store.find_totp(user.id).await.unwrap().is_none());
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .resume(&remember, &mut MemorySession::new())
        .await
        .unwrap()
        .is_none());
    assert!(store.find_user_by_id(other.id).await.unwrap().is_some());
    let mut other_session = MemorySession::new();
    auth.sign_in(
        "grace@example.com",
        PASSWORD,
        false,
        None,
        &mut other_session,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn html_delete_redirects_and_delete_method_is_supported() {
    let (auth, store) = auth_with(AuthConfig::default());
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let account = auth
        .handle(RequestData::get("/account"), &mut session)
        .await;
    let page = html(&account);
    assert!(page.contains("/account/delete"));
    assert!(page.contains("Delete account"));

    let mut delete = request(Method::DELETE, "/account", &session);
    delete.params = params(&[("current_password", PASSWORD)]);
    let reply = auth.handle(delete, &mut session).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .is_none());

    auth.register("grace@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("grace@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let mut delete = request(Method::POST, "/account", &session);
    delete.params = params(&[("current_password", PASSWORD)]);
    assert_eq!(
        auth.handle(delete, &mut session).await.status,
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn disabling_two_factor_does_not_bypass_an_existing_totp_account() {
    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new(
        store.clone(),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let (secret, _) = auth.begin_totp(user.id).await.unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let code = totp_code(&secret, now).unwrap();
    auth.confirm_totp(user.id, &code).await.unwrap();

    let restricted = Auth::new(
        store,
        AuthConfig {
            modules: AuthModules::all().set("two_factor_authenticatable", false),
            ..AuthConfig::default()
        },
        CookieConfig::default(),
    )
    .unwrap();
    let mut session = MemorySession::new();
    let error = restricted
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::FORBIDDEN);
    assert!(restricted.current_user(&session).await.unwrap().is_none());
    let mut page = MemorySession::new();
    let reply = restricted
        .handle(RequestData::get("/totp"), &mut page)
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn account_page_hides_disabled_sections_but_keeps_sessions_and_delete() {
    let (auth, _) = auth_with(AuthConfig {
        modules: AuthModules::all()
            .set("api_tokens", false)
            .set("two_factor_authenticatable", false),
        ..AuthConfig::default()
    });
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let reply = auth
        .handle(RequestData::get("/account"), &mut session)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let page = html(&reply);
    assert!(!page.contains("Set up two-factor authentication"));
    assert!(!page.contains("/api-tokens"));
    assert!(page.contains("/sessions"));
    assert!(page.contains("/account/delete"));
    assert!(page.contains("Delete account"));
}
