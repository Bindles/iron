use std::sync::Arc;
use std::time::Duration;

use iron::auth::{
    migration, migrations, router, totp_code, ApiToken, Auth, AuthConfig, AuthError, AuthResult,
    Email, IronStore, IssuedApiToken, Mailer, MemoryMailer, PublicUser, RequestGuard, SignIn,
    TotpConfig,
};
use iron::orm::Database;
use iron::session::SessionStore;
use iron::Application;

const PASSWORD: &str = "correct horse battery staple";

fn config() -> AuthConfig {
    AuthConfig {
        scope: "user".to_string(),
        table_prefix: String::new(),
        app_name: "fixture".to_string(),
        locale: "en".to_string(),
        base_url: "http://localhost:3000".to_string(),
        path_prefix: "/auth".to_string(),
        views_dir: None,
        modules: Default::default(),
        email_rules: Default::default(),
        confirmable: false,
        allow_unconfirmed_access_for: Duration::ZERO,
        reset_within: Duration::from_secs(900),
        confirmation_within: Duration::from_secs(3600),
        unlock_in: Duration::from_secs(3600),
        magic_within: Duration::from_secs(900),
        remember_for: Duration::from_secs(86400),
        timeout: Duration::from_secs(1800),
        maximum_attempts: 5,
        minimum_password_length: 15,
        maximum_password_length: 128,
        secure_cookies: false,
        protect_from_forgery: true,
        sign_in_after_reset: false,
        after_sign_in_path: "/".to_string(),
        after_sign_out_path: "/auth/login".to_string(),
        throttle_attempts: 10,
        throttle_window: Duration::from_secs(300),
        trust_proxy_headers: false,
        totp: TotpConfig {
            issuer: "fixture".to_string(),
            period: Duration::from_secs(30),
            skew: 1,
            digits: 6,
            recovery_codes: 10,
            challenge_ttl: Duration::from_secs(300),
        },
        ..AuthConfig::default()
    }
}

#[tokio::test]
async fn the_public_surface_builds_and_signs_in() {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    let mailer = Arc::new(MemoryMailer::new());
    let auth = Auth::new_with_mailer(
        db.clone(),
        Arc::new(SessionStore::new("_fixture_session", 3600)),
        config(),
        mailer.clone(),
    )
    .unwrap();
    let _: AuthResult<()> = Ok(());
    let store = IronStore::new(db.clone());
    let _: &Database = store.database();

    let [first, second, third, fourth, fifth]: [iron::orm::Migration; 5] = Auth::migrations(&auth);
    assert!(!auth.migration().name.is_empty());

    let no_mail = Auth::new(
        Database::memory(),
        Arc::new(SessionStore::new("_fixture_no_mail", 3600)),
        config(),
    )
    .unwrap();
    let _ = no_mail.router();
    let _ = no_mail.migrations();
    assert!(!first.name.is_empty());
    assert!(!second.name.is_empty());
    assert!(!third.name.is_empty());
    assert!(!fourth.name.is_empty());
    assert!(!fifth.name.is_empty());
    assert!(!migration().name.is_empty());
    assert_eq!(auth.remember_cookie_name(), "_fixture_session_remember");
    assert_eq!(auth.config().path_prefix, "/auth");
    assert!(auth
        .database()
        .tables()
        .await
        .unwrap()
        .contains(&"users".to_string()));

    let user: PublicUser = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    assert_eq!(user.email, "ada@example.com");

    let issued: IssuedApiToken = auth
        .issue_api_token(user.id, "fixture", Duration::from_secs(3600))
        .await
        .unwrap();
    let _: &ApiToken = &issued.token;
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_some());
    let mut headers = iron::http::HeaderMap::new();
    headers.insert("authorization", format!("Bearer {}", issued.raw));
    let guarded: Option<PublicUser> = RequestGuard::user(&auth, &headers).await.unwrap();
    assert_eq!(guarded.unwrap().id, user.id);
    assert!(auth
        .revoke_api_token(user.id, issued.token.id.unwrap())
        .await
        .unwrap());

    let mut session = auth.sessions().load(&iron::http::Request::get("/"));
    let sign_in: SignIn = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert_eq!(sign_in.user.email, "ada@example.com");
    assert!(sign_in.remember_token.is_none());
    assert!(!sign_in.totp_required);
    assert!(auth.current_user(&session).await.unwrap().is_some());

    let missing = auth
        .sign_in("missing@example.com", "wrong", false, None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(missing.status(), iron::http::Status::UNAUTHORIZED);
    let _: &str = missing.message();
    assert!(missing.field_error("email").is_none());
    let _ = missing.fields();
    let _ = missing.internal_detail();
    assert!(AuthError::invalid_credentials()
        .message()
        .contains("Invalid"));
    let _ = AuthError::new(iron::http::Status::BAD_REQUEST, "bad");
    let _ = AuthError::unconfirmed();
    let _ = AuthError::locked();
    let _ = AuthError::throttled();
    let _ = AuthError::invalid_token();

    auth.sign_out(Some(&sign_in.user), &mut session)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_none());

    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    assert!(mailer.last_for("reset_password").is_some());
    let mail: Email = mailer.last_for("reset_password").unwrap();
    assert!(mail.body.contains("token="));
    let _: &dyn Mailer = mailer.as_ref();
    let _ = totp_code("JBSWY3DPEHPK3PXP", 0);

    let mut app = Application::new("fixture");
    app.install_auth(config()).unwrap();
    app.migrations();
    assert!(app.auth().is_some());

    let mut app_with_mail = Application::new("fixture-mail");
    app_with_mail
        .install_auth_with_mailer(config(), Arc::new(MemoryMailer::new()))
        .unwrap();
    assert!(app_with_mail.auth().is_some());
    let _ = router(&auth);
}

#[allow(dead_code)]
async fn every_method_group(auth: &Auth, session: &mut iron::session::Session) {
    let _ = auth.register("a@example.com", PASSWORD, PASSWORD).await;
    let _ = auth
        .sign_in("a@example.com", PASSWORD, true, Some("127.0.0.1"), session)
        .await;
    let _ = auth.current_user(session).await;
    let resumed: Option<iron::auth::Resumed> = auth.resume("raw", session).await.unwrap();
    let _ = resumed.map(|resumed| (resumed.user, resumed.remember_token));
    let _ = auth.revoke_remember_token("raw").await;
    let _ = auth.sign_out(None, session).await;
    let _ = auth.request_password_reset("a@example.com").await;
    let _ = auth
        .reset_password("raw", PASSWORD, PASSWORD, session)
        .await;
    let _ = auth.confirm("raw").await;
    let _ = auth.resend_confirmation("a@example.com").await;
    let _ = auth.request_unlock("a@example.com").await;
    let _ = auth.unlock("raw").await;
    let _ = auth.request_magic_link("a@example.com").await;
    let _ = auth.magic_sign_in("raw", false, None, session).await;
    let _ = auth.sign_in_totp("000000", None, session).await;
    let _ = auth.begin_totp(1).await;
    let _ = auth.confirm_totp(1, "000000").await;
    let _ = auth.disable_totp(1, "000000").await;
    let _ = auth.regenerate_totp_recovery_codes(1, "000000").await;
    let _ = auth.change_email(1, "b@example.com", PASSWORD).await;
    let _ = auth
        .change_password(1, PASSWORD, "a new long password", "a new long password")
        .await;
    let _ = auth.disconnect_google(1).await;
}

#[cfg(feature = "oauth")]
#[allow(dead_code)]
async fn oauth_surface(auth: &Auth, session: &mut iron::session::Session) {
    use iron::auth::{GoogleApi, GoogleOAuth, GoogleProfile};

    let _ = AuthConfig {
        google: Some(GoogleOAuth::new("id", "secret").redirect("http://localhost/callback")),
        ..config()
    };
    let _ = auth.google_authorize_url(session).await;
    let _ = auth.google_sign_in("code", "state", None, session).await;
    let _ = auth.google_callback("code", "state", None, session).await;

    struct FakeGoogle;
    #[async_trait::async_trait]
    impl GoogleApi for FakeGoogle {
        async fn profile(&self, _code: &str, _verifier: &str) -> Result<GoogleProfile, AuthError> {
            Ok(GoogleProfile {
                subject: "subject".to_string(),
                email: "a@example.com".to_string(),
                email_verified: true,
            })
        }
    }
    let _ = Auth::new_with_google(
        Database::memory(),
        Arc::new(SessionStore::new("_fixture_session", 3600)),
        config(),
        Arc::new(MemoryMailer::new()),
        Some(Arc::new(FakeGoogle)),
    );
}
