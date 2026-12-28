use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use crate::auth::config::AuthConfig;
use crate::auth::mailer::{Email, MemoryMailer};
use crate::auth::service::Auth;
use crate::auth::user::AuthUser;
use crate::auth::{migration, migrations};
use crate::config::{Config, Environment};
use crate::controller::{Action, AppState, Context, Controller};
use crate::http::{Request, Response, Status};
use crate::logging::Logger;
use crate::orm::{Database, Model};
use crate::params::Params;
use crate::router::RouteTable;
use crate::session::{Session, SessionStore};
use crate::view::ViewEngine;
use crate::Application;

async fn setup() -> (Auth, MemoryMailer) {
    setup_with(AuthConfig::default()).await
}

async fn setup_with(config: AuthConfig) -> (Auth, MemoryMailer) {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    let mailer = MemoryMailer::new();
    let auth = Auth::new_with_mailer(
        db,
        Arc::new(SessionStore::new("_test_session", 3600)),
        config,
        Arc::new(mailer.clone()),
    )
    .unwrap();
    (auth, mailer)
}

fn session(auth: &Auth) -> Session {
    auth.sessions().load(&Request::get("/"))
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

fn json_csrf(body: &str) -> String {
    body.rsplit_once("\"csrf_token\":\"")
        .expect("a JSON CSRF token")
        .1
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

const PASSWORD: &str = "correct horse battery staple";

async fn enable_totp(auth: &Auth) -> (String, Vec<String>) {
    let user = AuthUser::find_by(auth.database(), "email", "ada@example.com".to_string())
        .await
        .unwrap()
        .unwrap();
    let (secret, _) = auth.begin_totp(user.id.unwrap()).await.unwrap();
    let code = crate::auth::totp_code(&secret, crate::time::now_unix()).unwrap();
    let codes = auth.confirm_totp(user.id.unwrap(), &code).await.unwrap();
    (secret, codes)
}

#[tokio::test]
async fn context_current_user_loads_once_per_request() {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    let sessions = Arc::new(SessionStore::new("_test_session", 3600));
    let auth = Auth::new(db.clone(), sessions.clone(), AuthConfig::default()).unwrap();
    register(&auth).await;
    let mut session = sessions.load(&Request::get("/"));
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();

    let state = Arc::new(AppState {
        config: Config::new("test")
            .with_environment(Environment::Test)
            .without_csrf(),
        db: db.clone(),
        views: Arc::new(ViewEngine::new("does-not-exist", false)),
        sessions,
        logger: Logger::disabled(),
        audit: Default::default(),
        host: Default::default(),
        auths: {
            let mut auths = BTreeMap::new();
            auths.insert(iron_auth_core::DEFAULT_SCOPE.to_string(), Arc::new(auth));
            auths
        },
    });
    let mut context = Context::new(
        Request::get("/"),
        Params::new(),
        session,
        state,
        Arc::new(RouteTable::new()),
        Action::new("home", "index"),
    );

    assert!(context.current_user().await.unwrap().is_some());

    // Change the stored version behind the request. A second load would reject
    // the session; the cached answer must still be returned.
    let mut user = AuthUser::find_by(&db, "email", "ada@example.com".to_string())
        .await
        .unwrap()
        .unwrap();
    user.session_version += 1;
    user.update_columns(&db, &["session_version"])
        .await
        .unwrap();
    assert!(context.current_user().await.unwrap().is_some());

    // A controller that touches the session must see the fresh state.
    context.session_mut();
    assert!(context.current_user().await.unwrap().is_none());
}

#[tokio::test]
async fn migration_creates_the_user_and_token_tables() {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    let tables = db.tables().await.unwrap();
    assert!(tables.contains(&"users".to_string()));
    assert!(tables.contains(&"auth_tokens".to_string()));
    assert!(tables.contains(&"auth_api_tokens".to_string()));
    assert!(tables.contains(&"auth_totp".to_string()));
    assert!(tables.contains(&"audit_events".to_string()));
    let _ = migration();
}

#[tokio::test]
async fn api_token_scopes_and_rotation_round_trip_through_the_database() {
    let (auth, _) = setup().await;
    register(&auth).await;
    let user = AuthUser::find_by(auth.database(), "email", "ada@example.com".to_string())
        .await
        .unwrap()
        .unwrap();
    let id = user.id.unwrap();
    let issued = auth
        .issue_api_token_with_scopes(
            id,
            "cli",
            Duration::from_secs(3_600),
            &["posts:read".to_string(), "Posts:Write".to_string()],
        )
        .await
        .unwrap();
    assert_eq!(issued.token.scopes, ["posts:read", "posts:write"]);
    assert!(auth
        .authenticate_api_token_with_scope(&issued.raw, "posts:read")
        .await
        .unwrap()
        .is_some());
    assert!(auth
        .authenticate_api_token_with_scope(&issued.raw, "posts:delete")
        .await
        .unwrap()
        .is_none());

    let new = auth
        .rotate_api_token(
            id,
            issued.token.id.unwrap(),
            Duration::from_secs(7_200),
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    assert_eq!(new.token.scopes, ["posts:read", "posts:write"]);
    assert_ne!(new.raw, issued.raw);
    assert!(auth
        .authenticate_api_token_with_scope(&issued.raw, "posts:read")
        .await
        .unwrap()
        .is_some());
    assert!(auth
        .authenticate_api_token_with_scope(&new.raw, "posts:write")
        .await
        .unwrap()
        .is_some());
    let tokens = auth.list_api_tokens(id).await.unwrap();
    assert_eq!(tokens.len(), 2);
    let old = tokens
        .iter()
        .find(|token| token.id == issued.token.id)
        .unwrap();
    assert!(!old.expired());
}

#[tokio::test]
async fn registration_normalizes_and_hashes() {
    let (auth, _) = setup().await;
    let user = auth
        .register(" Ada@Example.COM ", PASSWORD, PASSWORD)
        .await
        .unwrap();
    assert_eq!(user.email, "ada@example.com");
    assert_eq!(user.id, 1);
    assert!(user.confirmed);
    assert!(!user.created_at.is_empty());
    let stored = AuthUser::find_by(auth.database(), "email", user.email.clone())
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

    let short = auth
        .register("grace@example.com", "short", "short")
        .await
        .unwrap_err();
    assert!(short.field_error("password").is_some());

    let mismatch = auth
        .register("grace@example.com", PASSWORD, "different password")
        .await
        .unwrap_err();
    assert!(mismatch.field_error("password_confirmation").is_some());
    let missing = auth
        .register("grace@example.com", PASSWORD, "")
        .await
        .unwrap_err();
    assert!(missing.field_error("password_confirmation").is_some());
}

#[tokio::test]
async fn sign_in_tracks_the_user_and_resists_enumeration() {
    let (auth, _) = setup().await;
    register(&auth).await;
    let mut session = session(&auth);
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
    assert_eq!(wrong.status(), Status::UNAUTHORIZED);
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
    let (auth, mailer) = setup_with(config).await;
    register(&auth).await;
    let mut signed_in = session(&auth);
    let remember = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut signed_in)
        .await
        .unwrap()
        .remember_token
        .unwrap();
    let mut attempts = session(&auth);
    for _ in 0..2 {
        auth.sign_in("ada@example.com", "wrong", false, None, &mut attempts)
            .await
            .unwrap_err();
    }
    let locked = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut attempts)
        .await
        .unwrap_err();
    assert_eq!(locked.status(), Status::UNAUTHORIZED);
    assert!(auth.current_user(&signed_in).await.unwrap().is_none());
    assert!(auth
        .resume(&remember, &mut session(&auth))
        .await
        .unwrap()
        .is_none());
    let unlock = mailer.last_for("unlock").expect("unlock mail");
    assert_eq!(unlock.to, "ada@example.com");
    let raw = token(&unlock);
    let user = auth.unlock(&raw).await.unwrap();
    assert!(!user.locked);
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut attempts)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_new_remember_sign_in_revokes_the_old_token() {
    let (auth, _mailer) = setup().await;
    register(&auth).await;
    let first = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut session(&auth))
        .await
        .unwrap()
        .remember_token
        .unwrap();
    let second = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut session(&auth))
        .await
        .unwrap()
        .remember_token
        .unwrap();
    assert_ne!(first, second);
    assert!(auth
        .resume(&first, &mut session(&auth))
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .resume(&second, &mut session(&auth))
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn a_resume_rotates_the_remember_token_and_reuse_fails() {
    let (auth, _mailer) = setup().await;
    register(&auth).await;
    let raw = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut session(&auth))
        .await
        .unwrap()
        .remember_token
        .unwrap();

    let mut banner = session(&auth);
    let resumed = auth.resume(&raw, &mut banner).await.unwrap().unwrap();
    assert_eq!(resumed.user.email, "ada@example.com");
    assert_ne!(resumed.remember_token, raw);

    // A copied old cookie no longer resumes, and the new one works once.
    assert!(auth
        .resume(&raw, &mut session(&auth))
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .resume(&resumed.remember_token, &mut session(&auth))
        .await
        .unwrap()
        .is_some());
    assert!(auth
        .resume(&resumed.remember_token, &mut session(&auth))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn a_reset_is_single_use_and_revokes_old_sessions_and_remember_tokens() {
    let (auth, mailer) = setup().await;
    register(&auth).await;
    let mut old_session = session(&auth);
    let sign_in = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut old_session)
        .await
        .unwrap();
    let remember = sign_in.remember_token.unwrap();

    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let mail = mailer.last_for("reset_password").expect("reset mail");
    let raw = token(&mail);
    let mut reset_session = session(&auth);
    let user = auth
        .reset_password(
            &raw,
            "a brand new long password",
            "a brand new long password",
            &mut reset_session,
        )
        .await
        .unwrap();
    let stored = AuthUser::find_optional(auth.database(), user.id)
        .await
        .unwrap()
        .unwrap();
    assert!(stored.session_version >= 1);
    assert!(auth.current_user(&old_session).await.unwrap().is_none());
    assert!(auth
        .resume(&remember, &mut session(&auth))
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .reset_password(
            &raw,
            "another long password",
            "another long password",
            &mut reset_session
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
async fn admin_reset_revokes_credentials_in_the_iron_adapter() {
    let (auth, mailer) = setup().await;
    register(&auth).await;
    let user = AuthUser::find_by(auth.database(), "email", "ada@example.com".to_string())
        .await
        .unwrap()
        .unwrap();
    let id = user.id.unwrap();
    let mut old_session = session(&auth);
    auth.sign_in("ada@example.com", PASSWORD, true, None, &mut old_session)
        .await
        .unwrap();
    let api = auth
        .issue_api_token(id, "admin-reset-test", Duration::from_secs(3600))
        .await
        .unwrap();

    auth.admin_request_password_reset("ada@example.com")
        .await
        .unwrap();
    assert!(auth.current_user(&old_session).await.unwrap().is_none());
    assert!(auth
        .authenticate_api_token(&api.raw)
        .await
        .unwrap()
        .is_none());
    assert!(mailer.last_for("reset_password").is_some());
    assert!(mailer.last_for("security").is_some());
    assert!(auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut old_session)
        .await
        .is_err());
}

#[tokio::test]
async fn confirmation_blocks_sign_in_until_the_link_is_used() {
    let config = AuthConfig {
        confirmable: true,
        ..AuthConfig::default()
    };
    let (auth, mailer) = setup_with(config).await;
    register(&auth).await;
    let mut session = session(&auth);
    let blocked = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(blocked.status(), Status::UNAUTHORIZED);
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
    let (auth, _) = setup_with(config).await;
    register(&auth).await;
    let mut session = session(&auth);
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn remembered_browsers_resume_and_sign_out_revokes_them() {
    let (auth, _) = setup().await;
    register(&auth).await;
    let mut first = session(&auth);
    let sign_in = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut first)
        .await
        .unwrap();
    let raw = sign_in.remember_token.expect("remember token");
    let mut second = session(&auth);
    let resumed = auth.resume(&raw, &mut second).await.unwrap().unwrap();
    assert_eq!(resumed.user.email, "ada@example.com");
    assert!(auth.current_user(&second).await.unwrap().is_some());
    auth.sign_out(Some(&resumed.user), &mut second)
        .await
        .unwrap();
    assert!(auth
        .resume(&raw, &mut session(&auth))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn magic_links_are_single_use_and_sign_in() {
    let (auth, mailer) = setup().await;
    register(&auth).await;
    auth.request_magic_link("ada@example.com").await.unwrap();
    let mail = mailer.last_for("magic_link").expect("magic mail");
    let raw = token(&mail);
    let mut session = session(&auth);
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
    let (auth, _) = setup_with(config).await;
    register(&auth).await;
    let mut session = session(&auth);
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
    assert_eq!(throttled.status(), Status::TOO_MANY_REQUESTS);
    assert!(throttled.message().contains("Too many attempts"));
}

#[tokio::test]
async fn timeout_expires_a_session() {
    let config = AuthConfig {
        timeout: Duration::from_secs(1),
        ..AuthConfig::default()
    };
    let (auth, _) = setup_with(config).await;
    register(&auth).await;
    let mut session = session(&auth);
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
    let (auth, mailer) = setup_with(config).await;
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
            &mut session(&auth),
        )
        .await
        .unwrap_err();
    assert_eq!(error.status(), Status::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_router_works_without_an_application() {
    use tower::ServiceExt;
    let (auth, _) = setup().await;
    let response = auth
        .router()
        .oneshot(
            axum::http::Request::builder()
                .uri("/auth/login")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
}

#[tokio::test]
async fn reset_requests_do_not_reveal_whether_an_account_exists() {
    let (auth, mailer) = setup().await;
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
    let mut app = Application::new("auth-http-test");
    app.install_auth(AuthConfig::default()).unwrap();
    app.migrate().await.unwrap();
    let cookie_name = app.sessions().cookie_name().to_string();

    let page = app.call(Request::get("/auth/login")).await;
    assert_eq!(page.status, Status::OK);
    assert!(page.body_string().contains("<form"));
    let anonymous = page.cookie(&cookie_name).expect("session cookie");
    let token = csrf(&page.body_string());
    let cookie = format!("{cookie_name}={anonymous}");

    let rejected = app
        .call(
            Request::post("/auth/register")
                .header("cookie", &cookie)
                .form("email=ada%40example.com&password=correct+horse+battery+staple&password_confirmation=correct+horse+battery+staple"),
        )
        .await;
    assert_eq!(rejected.status, Status::FORBIDDEN);

    let registered = app
        .call(
            Request::post("/auth/register")
                .header("cookie", &cookie)
                .form(format!(
                    "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple&password_confirmation=correct+horse+battery+staple"
                )),
        )
        .await;
    assert_eq!(registered.status, Status::SEE_OTHER);
    assert_eq!(registered.location(), Some("/"));
    let registered_cookie = registered.cookie(&cookie_name).expect("signed-in cookie");
    let registered = format!("{cookie_name}={registered_cookie}");

    let session = app
        .call(
            Request::get("/auth/session")
                .header("cookie", &registered)
                .header("accept", "application/json"),
        )
        .await;
    assert_eq!(session.status, Status::OK);
    assert!(session.body_string().contains("ada@example.com"));
    let token = json_csrf(&session.body_string());

    let logout = app
        .call(
            Request::post("/auth/logout")
                .header("cookie", &registered)
                .header("x-csrf-token", &token),
        )
        .await;
    assert_eq!(logout.status, Status::SEE_OTHER);

    let page = app
        .call(Request::get("/auth/login").header("cookie", &registered))
        .await;
    let token = csrf(&page.body_string());
    // Sign-out clears only the auth scope; the host session id stays valid
    // with an empty envelope, so the page may keep it or mint a fresh one.
    let login_cookie = page
        .cookie(&cookie_name)
        .unwrap_or_else(|| registered_cookie.clone());
    let signed_in = app
        .call(
            Request::post("/auth/login")
                .header("cookie", format!("{cookie_name}={login_cookie}"))
                .header("accept", "application/json")
                .form(format!(
                    "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple&remember_me=1"
                )),
        )
        .await;
    assert_eq!(signed_in.status, Status::OK);
    assert!(signed_in.cookie(&cookie_name).is_some());

    let remember_name = format!("{cookie_name}_remember");
    let remember = signed_in.cookie(&remember_name).expect("remember cookie");
    let resumed = app
        .call(
            Request::get("/auth/session")
                .header("cookie", format!("{remember_name}={remember}"))
                .header("accept", "application/json"),
        )
        .await;
    assert_eq!(resumed.status, Status::OK);
    assert!(resumed.body_string().contains("ada@example.com"));

    // A later non-remember sign-in as another account must consume the old
    // remember cookie, not leave it able to resume Ada after Grace expires.
    app.auth()
        .unwrap()
        .register("grace@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    // Resume the old cookie first so the browser has a valid CSRF session,
    // then POST a different account without remember-me.
    let resumed_again = app
        .call(
            Request::get("/auth/session")
                .header("cookie", format!("{remember_name}={remember}"))
                .header("accept", "application/json"),
        )
        .await;
    let token = json_csrf(&resumed_again.body_string());
    let grace_cookie = resumed_again
        .cookie(&cookie_name)
        .expect("resumed session cookie");
    let grace = app
        .call(
            Request::post("/auth/login")
                .header(
                    "cookie",
                    format!("{cookie_name}={grace_cookie}; {remember_name}={remember}"),
                )
                .header("accept", "application/json")
                .form(format!(
                    "authenticity_token={token}&email=grace%40example.com&password=correct+horse+battery+staple"
                )),
        )
        .await;
    assert_eq!(grace.status, Status::OK);
    let stale = app
        .call(
            Request::get("/auth/session")
                .header("cookie", format!("{remember_name}={remember}"))
                .header("accept", "application/json"),
        )
        .await;
    assert_eq!(stale.status, Status::OK);
    assert!(!stale.body_string().contains("ada@example.com"));
}

#[tokio::test]
async fn application_dispatch_rotates_a_remember_cookie() {
    struct Home {
        ctx: Context,
    }

    #[async_trait::async_trait]
    impl Controller for Home {
        crate::controller_context!();

        async fn index(&mut self) -> crate::Result<Response> {
            Ok(Response::text("home"))
        }
    }

    let mut app = Application::new("auth-remember-dispatch-test");
    app.install_auth(AuthConfig::default()).unwrap();
    app.migrate().await.unwrap();
    app.root::<Home>("index");
    let auth = app.auth().unwrap().clone();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut signed_in = app.sessions().load(&Request::get("/"));
    let raw = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut signed_in)
        .await
        .unwrap()
        .remember_token
        .expect("remember token");

    let response = app
        .call(Request::get("/").header("cookie", format!("{}={raw}", auth.remember_cookie_name())))
        .await;
    assert_eq!(response.status, Status::OK);
    let rotated = response
        .cookie(auth.remember_cookie_name())
        .expect("application dispatch must write the replacement cookie");
    assert_ne!(rotated, raw);

    // The presented cookie is dead; the replacement is live.
    assert!(auth
        .resume(&raw, &mut session(&auth))
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .resume(&rotated, &mut session(&auth))
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn html_registration_shows_the_field_error() {
    let mut app = Application::new("auth-http-field-error-test");
    app.install_auth(AuthConfig::default()).unwrap();
    app.migrate().await.unwrap();
    app.auth()
        .unwrap()
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let page = app.call(Request::get("/auth/register")).await;
    let token = csrf(&page.body_string());
    let cookie_name = app.sessions().cookie_name().to_string();
    let cookie = page.cookie(&cookie_name).expect("anonymous cookie");
    let rejected = app
        .call(
            Request::post("/auth/register")
                .header("cookie", format!("{cookie_name}={cookie}"))
                .form(format!(
                    "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple&password_confirmation=correct+horse+battery+staple"
                )),
        )
        .await;
    assert_eq!(rejected.status, Status::UNPROCESSABLE_ENTITY);
    assert!(rejected
        .body_string()
        .contains("Email has already been taken"));
}

#[tokio::test]
async fn application_resets_a_password_over_http() {
    let mailer = Arc::new(MemoryMailer::new());
    let mut app = Application::new("auth-reset-http-test");
    let config = AuthConfig {
        sign_in_after_reset: true,
        ..AuthConfig::default()
    };
    app.install_auth_with_mailer(config, mailer.clone())
        .unwrap();
    app.migrate().await.unwrap();
    app.auth()
        .unwrap()
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let cookie_name = app.sessions().cookie_name().to_string();
    let page = app.call(Request::get("/auth/password/forgot")).await;
    let cookie = page.cookie(&cookie_name).expect("anonymous cookie");
    let csrf = csrf(&page.body_string());
    let sent = app
        .call(
            Request::post("/auth/password/forgot")
                .header("cookie", format!("{cookie_name}={cookie}"))
                .form(format!("authenticity_token={csrf}&email=ada%40example.com")),
        )
        .await;
    assert_eq!(sent.status, Status::OK);
    let reset = app
        .call(
            Request::post("/auth/password/reset")
                .header("cookie", format!("{cookie_name}={cookie}"))
                .form(format!(
                    "authenticity_token={csrf}&token={}&password=a+new+long+password&password_confirmation=a+new+long+password",
                    token(&mailer.last_for("reset_password").expect("reset mail"))
                )),
        )
        .await;
    assert_eq!(reset.status, Status::SEE_OTHER);
    let session_cookie = reset.cookie(&cookie_name).expect("reset session cookie");
    let session = app
        .call(
            Request::get("/auth/session")
                .header("cookie", format!("{cookie_name}={session_cookie}"))
                .header("accept", "application/json"),
        )
        .await;
    assert!(session.body_string().contains("ada@example.com"));
}

#[tokio::test]
async fn application_installs_a_mailer_for_recovery() {
    let mailer = Arc::new(MemoryMailer::new());
    let mut app = Application::new("auth-mail-test");
    app.install_auth_with_mailer(AuthConfig::default(), mailer.clone())
        .unwrap();
    app.migrate().await.unwrap();
    app.auth()
        .unwrap()
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    app.auth()
        .unwrap()
        .request_password_reset("ada@example.com")
        .await
        .unwrap();
    assert_eq!(
        mailer.last_for("reset_password").expect("reset mail").to,
        "ada@example.com"
    );
}

#[tokio::test]
async fn auth_mail_carries_html_and_the_configured_locale_through_iron() {
    let mailer = Arc::new(MemoryMailer::new());
    let mut app = Application::new("auth-mail-test");
    app.install_auth_with_mailer(
        AuthConfig {
            app_name: "Notatki".to_string(),
            locale: "pl".to_string(),
            ..AuthConfig::default()
        },
        mailer.clone(),
    )
    .unwrap();
    app.migrate().await.unwrap();
    app.auth()
        .unwrap()
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    app.auth()
        .unwrap()
        .request_password_reset("ada@example.com")
        .await
        .unwrap();
    let mail = mailer.last_for("reset_password").expect("reset mail");
    assert_eq!(mail.subject, "Zresetuj hasło");
    assert!(mail
        .body
        .contains("Użyj tego linku, aby ustawić nowe hasło"));
    let html = mail.html.as_deref().expect("the reset mail has HTML");
    assert!(html.contains("lang=\"pl\""));
    assert!(html.contains("Ustaw nowe hasło"));
}

#[tokio::test]
async fn application_catalog_translates_auth_mail_through_iron() {
    let mailer = Arc::new(MemoryMailer::new());
    let mut app = Application::new("auth-mail-fr-test");
    app.install_auth_with_mailer(
        AuthConfig {
            app_name: "Notes".to_string(),
            locale: "fr".to_string(),
            ..AuthConfig::default()
        },
        mailer.clone(),
    )
    .unwrap();
    app.migrate().await.unwrap();
    let mut catalogs = crate::view::i18n::Translations::new("en");
    catalogs
        .load_str(
            "fr",
            r#"{
              "nav": {"home": "Accueil"},
              "auth": {
                "mail": {
                  "reset_password": {
                    "subject": "Réinitialisez votre mot de passe",
                    "lead": "Utilisez ce lien pour choisir un nouveau mot de passe pour %{app} :",
                    "action": "Choisir un nouveau mot de passe"
                  },
                  "action_note": "Si vous n'avez pas demandé ce message, ignorez-le."
                }
              }
            }"#,
        )
        .unwrap();
    app.auth().unwrap().with_mail_translations(catalogs);
    app.auth()
        .unwrap()
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    app.auth()
        .unwrap()
        .request_password_reset("ada@example.com")
        .await
        .unwrap();
    let mail = mailer.last_for("reset_password").expect("reset mail");
    assert_eq!(mail.subject, "Réinitialisez votre mot de passe");
    assert!(mail
        .body
        .contains("Utilisez ce lien pour choisir un nouveau mot de passe pour Notes :"));
    let html = mail.html.as_deref().expect("the reset mail has HTML");
    assert!(html.contains("lang=\"fr\""));
    assert!(html.contains("Choisir un nouveau mot de passe"));
}

#[tokio::test]
async fn totp_stops_password_and_magic_sign_in() {
    let (auth, _) = setup().await;
    register(&auth).await;
    let (secret, codes) = enable_totp(&auth).await;
    assert_eq!(codes.len(), 10);

    let mut session = session(&auth);
    let pending = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(pending.totp_required);
    assert!(pending.remember_token.is_none());
    assert!(auth.current_user(&session).await.unwrap().is_none());
    let code = crate::auth::totp_code(&secret, crate::time::now_unix()).unwrap();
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
    let signed_in = auth
        .sign_in_totp(&codes[0], None, &mut session)
        .await
        .unwrap();
    assert!(!signed_in.totp_required);
    auth.sign_out(Some(&signed_in.user), &mut session)
        .await
        .unwrap();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let reused = auth
        .sign_in_totp(&codes[0], None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(reused.status(), Status::UNPROCESSABLE_ENTITY);

    // Two concurrent challenges cannot spend the same unused code twice.
    let mut first = self::session(&auth);
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut first)
        .await
        .unwrap();
    let mut second = self::session(&auth);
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
    // The winning recovery use bumps the session version, so the loser may
    // see an expired challenge (401) or an already-spent code (422).
    assert!(
        matches!(
            rejected.status(),
            Status::UNAUTHORIZED | Status::UNPROCESSABLE_ENTITY
        ),
        "unexpected rejection: {}",
        rejected.message()
    );
}

#[tokio::test]
async fn totp_magic_link_still_asks_for_the_second_factor() {
    let (auth, mailer) = setup().await;
    register(&auth).await;
    let (secret, _) = enable_totp(&auth).await;
    auth.request_magic_link("ada@example.com").await.unwrap();
    let raw = token(&mailer.last_for("magic_link").expect("magic mail"));
    let mut session = session(&auth);
    let pending = auth
        .magic_sign_in(&raw, false, None, &mut session)
        .await
        .unwrap();
    assert!(pending.totp_required);
    assert!(auth.current_user(&session).await.unwrap().is_none());
    let code = crate::auth::totp_code(&secret, crate::time::now_unix()).unwrap();
    auth.sign_in_totp(&code, None, &mut session).await.unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn account_email_and_password_editing() {
    let (auth, _) = setup().await;
    register(&auth).await;
    let user = AuthUser::find_by(auth.database(), "email", "ada@example.com".to_string())
        .await
        .unwrap()
        .unwrap();
    let id = user.id.unwrap();

    let wrong = auth
        .change_email(id, "grace@example.com", "wrong")
        .await
        .unwrap_err();
    assert_eq!(wrong.status(), Status::UNPROCESSABLE_ENTITY);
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
            &mut session(&auth)
        )
        .await
        .is_err());

    let wrong = auth
        .change_password(id, "wrong", "a new long password", "a new long password")
        .await
        .unwrap_err();
    assert_eq!(wrong.status(), Status::UNPROCESSABLE_ENTITY);
    auth.change_password(id, PASSWORD, "a new long password", "a new long password")
        .await
        .unwrap();
    assert!(auth
        .sign_in(
            "grace@example.com",
            PASSWORD,
            false,
            None,
            &mut session(&auth)
        )
        .await
        .is_err());
    auth.sign_in(
        "grace@example.com",
        "a new long password",
        false,
        None,
        &mut session(&auth),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_remember_cookie_cannot_skip_totp() {
    let (auth, _) = setup().await;
    register(&auth).await;
    let mut session = session(&auth);
    let sign_in = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
        .await
        .unwrap();
    let old_token = sign_in.remember_token.expect("remember token");
    enable_totp(&auth).await;

    // Enrollment revokes the remembered browsers.
    assert!(auth
        .resume(&old_token, &mut session)
        .await
        .unwrap()
        .is_none());

    // Even a token issued after enrollment cannot skip the challenge.
    let user = AuthUser::find_by(auth.database(), "email", "ada@example.com".to_string())
        .await
        .unwrap()
        .unwrap();
    let fresh = auth
        .issue(
            user.id.unwrap(),
            crate::auth::token::TokenPurpose::Remember,
            Duration::from_secs(3600),
        )
        .await
        .unwrap();
    assert!(auth.resume(&fresh, &mut session).await.unwrap().is_none());
}

#[tokio::test]
async fn a_reset_with_totp_asks_for_the_second_factor() {
    let config = AuthConfig {
        sign_in_after_reset: true,
        ..AuthConfig::default()
    };
    let (auth, mailer) = setup_with(config).await;
    register(&auth).await;
    let (secret, _) = enable_totp(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let raw = token(&mailer.last_for("reset_password").expect("reset mail"));
    let mut session = session(&auth);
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
    let code = crate::auth::totp_code(&secret, crate::time::now_unix()).unwrap();
    auth.sign_in_totp(&code, None, &mut session).await.unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn totp_routes_ask_for_a_code_after_a_password() {
    let mut app = Application::new("auth-totp-http-test");
    app.install_auth(AuthConfig::default()).unwrap();
    app.migrate().await.unwrap();
    let auth = app.auth().unwrap().clone();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let (secret, _) = enable_totp(&auth).await;

    let cookie_name = app.sessions().cookie_name().to_string();
    let page = app.call(Request::get("/auth/login")).await;
    let cookie = page.cookie(&cookie_name).expect("anonymous cookie");
    let token = csrf(&page.body_string());
    let pending = app
        .call(
            Request::post("/auth/login")
                .header("cookie", format!("{cookie_name}={cookie}"))
                .form(format!(
                    "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple"
                )),
        )
        .await;
    assert_eq!(pending.status, Status::SEE_OTHER);
    assert_eq!(pending.location(), Some("/auth/totp"));
    let pending_cookie = pending.cookie(&cookie_name).expect("challenge cookie");
    let page = app
        .call(
            Request::get("/auth/totp").header("cookie", format!("{cookie_name}={pending_cookie}")),
        )
        .await;
    assert_eq!(page.status, Status::OK);
    let code = crate::auth::totp_code(&secret, crate::time::now_unix()).unwrap();
    let signed_in = app
        .call(
            Request::post("/auth/totp")
                .header("cookie", format!("{cookie_name}={pending_cookie}"))
                .form(format!(
                    "authenticity_token={}&code={code}",
                    csrf(&page.body_string())
                )),
        )
        .await;
    assert_eq!(signed_in.status, Status::SEE_OTHER);
    let session_cookie = signed_in.cookie(&cookie_name).expect("session cookie");
    let session = app
        .call(
            Request::get("/auth/session")
                .header("cookie", format!("{cookie_name}={session_cookie}"))
                .header("accept", "application/json"),
        )
        .await;
    assert!(session.body_string().contains("ada@example.com"));
}

#[cfg(feature = "oauth")]
mod google {
    use super::*;
    use crate::auth::token::AuthToken;
    use crate::auth::{GoogleApi, GoogleOAuth, GoogleProfile};
    use axum::body::Body;
    use axum::http::{header, Request as AxumRequest};
    use std::sync::Mutex;
    use tower::ServiceExt;

    struct FakeGoogle {
        profile: GoogleProfile,
        calls: Mutex<usize>,
    }

    #[async_trait::async_trait]
    impl GoogleApi for FakeGoogle {
        async fn profile(
            &self,
            _code: &str,
            verifier: &str,
        ) -> Result<GoogleProfile, crate::auth::AuthError> {
            assert!(!verifier.is_empty());
            *self.calls.lock().unwrap() += 1;
            Ok(self.profile.clone())
        }
    }

    async fn setup(profile: GoogleProfile) -> (Auth, Arc<FakeGoogle>) {
        let db = Database::memory();
        db.migrate(&migrations()).await.unwrap();
        let config = AuthConfig {
            google: Some(GoogleOAuth::new("client-id", "client-secret")),
            ..AuthConfig::default()
        };
        let fake = Arc::new(FakeGoogle {
            profile,
            calls: Mutex::new(0),
        });
        let auth = Auth::new_with_google(
            db,
            Arc::new(SessionStore::new("_test_session", 3600)),
            config,
            Arc::new(MemoryMailer::new()),
            Some(fake.clone()),
        )
        .unwrap();
        (auth, fake)
    }

    #[tokio::test]
    async fn the_default_provider_uses_the_derived_callback() {
        let db = Database::memory();
        db.migrate(&migrations()).await.unwrap();
        let config = AuthConfig {
            base_url: "https://app.example".to_string(),
            google: Some(GoogleOAuth::new("client-id", "client-secret")),
            ..AuthConfig::default()
        };
        let auth = Auth::new_with_mailer_and_audit(
            db,
            Arc::new(SessionStore::new("_test_session", 3600)),
            config,
            Arc::new(MemoryMailer::new()),
            Arc::new(crate::auth::MemoryAuditSink::new()),
        )
        .unwrap();
        let expected = format!(
            "{}{}",
            auth.config().base_url,
            auth.config().path("/oauth/google/callback")
        );
        assert!(
            crate::auth::oauth::built_redirects().contains(&expected),
            "the HTTP provider should carry {expected}"
        );
    }

    fn state(url: &str) -> String {
        url.split("state=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn google_sign_in_stops_at_totp_and_a_google_account_can_set_a_password() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-totp".to_string(),
            email: "ada@example.com".to_string(),
            email_verified: true,
        })
        .await;
        let mut first_session = session(&auth);
        let url = auth.google_authorize_url(&mut first_session).await.unwrap();
        let first = auth
            .google_sign_in("code", &state(&url), None, &mut first_session)
            .await
            .unwrap();
        assert!(!first.totp_required);
        assert!(!first.user.password_set);
        let (secret, _) = super::enable_totp(&auth).await;
        auth.sign_out(Some(&first.user), &mut first_session)
            .await
            .unwrap();

        let mut second = session(&auth);
        let url = auth.google_authorize_url(&mut second).await.unwrap();
        let pending = auth
            .google_sign_in("code", &state(&url), None, &mut second)
            .await
            .unwrap();
        assert!(pending.totp_required);
        assert!(auth.current_user(&second).await.unwrap().is_none());
        let code = crate::auth::totp_code(&secret, crate::time::now_unix()).unwrap();
        auth.sign_in_totp(&code, None, &mut second).await.unwrap();
        assert!(auth.current_user(&second).await.unwrap().is_some());

        // A Google-created account has no local password; it can add one
        // without an old password.
        let id = pending.user.id;
        auth.change_password(
            id,
            "",
            "a google account password",
            "a google account password",
        )
        .await
        .unwrap();
        auth.sign_in(
            "ada@example.com",
            "a google account password",
            false,
            None,
            &mut session(&auth),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn one_click_creates_a_verified_account_and_rejects_replay() {
        let (auth, fake) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "Ada@Example.com".to_string(),
            email_verified: true,
        })
        .await;
        let mut session = session(&auth);
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        assert!(url.contains("client_id=client"));
        assert!(url.contains("code_challenge="));
        let state = state(&url);
        let user = auth
            .google_callback("code", &state, Some("203.0.113.9"), &mut session)
            .await
            .unwrap();
        assert_eq!(user.email, "ada@example.com");
        assert!(user.confirmed);
        let stored = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.current_sign_in_ip, "203.0.113.9");
        assert_eq!(*fake.calls.lock().unwrap(), 1);
        assert!(auth.current_user(&session).await.unwrap().is_some());
        assert!(auth
            .google_callback("code", &state, None, &mut session)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn concurrent_first_google_logins_share_one_account() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-race".to_string(),
            email: "race@example.com".to_string(),
            email_verified: true,
        })
        .await;
        let mut first = session(&auth);
        let mut second = session(&auth);
        let first_url = auth.google_authorize_url(&mut first).await.unwrap();
        let second_url = auth.google_authorize_url(&mut second).await.unwrap();
        let first_state = state(&first_url);
        let second_state = state(&second_url);
        let (one, two) = tokio::join!(
            auth.google_callback("code", &first_state, None, &mut first),
            auth.google_callback("code", &second_state, None, &mut second),
        );
        let one = one.expect("first concurrent callback");
        let two = two.expect("second concurrent callback");
        assert_eq!(one.id, two.id);
        assert_eq!(one.email, "race@example.com");
        assert!(auth.current_user(&first).await.unwrap().is_some());
        assert!(auth.current_user(&second).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn one_click_refuses_to_adopt_a_password_account() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-new".to_string(),
            email: "ada@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut row = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        row.oauth_subject = Some("google-old".to_string());
        row.save(&auth.inner.db).await.unwrap();
        let mut session = session(&auth);
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        let error = auth
            .google_callback("code", &state(&url), None, &mut session)
            .await
            .unwrap_err();
        assert_eq!(error.status(), Status::CONFLICT);
        assert!(auth.current_user(&session).await.unwrap().is_none());
        let row = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.oauth_subject.as_deref(), Some("google-old"));
    }

    #[tokio::test]
    async fn one_click_reuses_and_rehomes_the_account_when_google_changes_the_email() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "ada.new@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut row = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        row.oauth_provider = "google".to_string();
        row.oauth_subject = Some("google-123".to_string());
        row.save(&auth.inner.db).await.unwrap();
        let mut session = session(&auth);
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        let user = auth
            .google_callback("code", &state(&url), None, &mut session)
            .await
            .unwrap();
        assert_eq!(user.email, "ada.new@example.com");
        assert!(auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .is_none());
        assert!(auth
            .find_by_email("ada.new@example.com")
            .await
            .unwrap()
            .is_some());
        assert!(auth.current_user(&session).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn signed_in_user_can_connect_google_to_their_account() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "ada@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut session = session(&auth);
        auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
            .await
            .unwrap();
        let current = auth.current_user(&session).await.unwrap().unwrap();
        let before = crate::auth::page::account(auth.config(), &current, "csrf", None);
        assert!(before.contains("Connect Google"));
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        let user = auth
            .google_callback("code", &state(&url), None, &mut session)
            .await
            .unwrap();
        assert_eq!(user.email, "ada@example.com");
        assert!(user.google_connected);
        let row = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.oauth_subject.as_deref(), Some("google-123"));
        let page = crate::auth::page::account(auth.config(), &user, "csrf", None);
        assert!(page.contains("Google connected"));
    }

    #[tokio::test]
    async fn signed_in_link_refuses_a_different_address() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-other".to_string(),
            email: "grace@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut session = session(&auth);
        auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
            .await
            .unwrap();
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        let error = auth
            .google_callback("code", &state(&url), None, &mut session)
            .await
            .unwrap_err();
        assert_eq!(error.status(), Status::CONFLICT);
        let current = auth.current_user(&session).await.unwrap().unwrap();
        assert_eq!(current.email, "ada@example.com");
    }

    #[tokio::test]
    async fn signed_in_link_refuses_another_accounts_subject() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-grace".to_string(),
            email: "grace@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        auth.register("grace@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut grace = auth
            .find_by_email("grace@example.com")
            .await
            .unwrap()
            .unwrap();
        grace.oauth_provider = "google".to_string();
        grace.oauth_subject = Some("google-grace".to_string());
        grace.save(&auth.inner.db).await.unwrap();
        let mut session = session(&auth);
        auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
            .await
            .unwrap();
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        let error = auth
            .google_callback("code", &state(&url), None, &mut session)
            .await
            .unwrap_err();
        assert_eq!(error.status(), Status::CONFLICT);
        assert_eq!(
            auth.current_user(&session).await.unwrap().unwrap().email,
            "ada@example.com"
        );
        let grace = auth
            .find_by_email("grace@example.com")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(grace.oauth_subject.as_deref(), Some("google-grace"));
    }

    #[tokio::test]
    async fn email_rehome_and_password_change_do_not_overwrite_each_other() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "ada@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let row = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        let mut rehome = row.clone();
        rehome.email = "ada.new@example.com".to_string();
        rehome
            .update_columns(&auth.inner.db, &["email"])
            .await
            .unwrap();
        let mut reset = row.clone();
        reset.encrypted_password = "new-password-hash".to_string();
        reset.session_version += 1;
        reset
            .update_columns(&auth.inner.db, &["encrypted_password", "session_version"])
            .await
            .unwrap();
        let fresh = auth
            .find_by_email("ada.new@example.com")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fresh.encrypted_password, "new-password-hash");
        assert_eq!(fresh.session_version, row.session_version + 1);
    }

    #[tokio::test]
    async fn a_refused_google_callback_page_offers_password_reset() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-attacker".to_string(),
            email: "victim@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("victim@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let app = auth.router();
        let start = app
            .clone()
            .oneshot(
                AxumRequest::builder()
                    .uri("/auth/oauth/google/start")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(start.status(), axum::http::StatusCode::SEE_OTHER);
        let cookies = start
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|cookie| {
                cookie
                    .to_str()
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("; ");
        let location = start
            .headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let state = state(&location);
        let callback = app
            .oneshot(
                AxumRequest::builder()
                    .uri(format!(
                        "/auth/oauth/google/callback?code=code&state={state}"
                    ))
                    .header(header::COOKIE, cookies)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(callback.status(), axum::http::StatusCode::CONFLICT);
        let body = axum::body::to_bytes(callback.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("Reset your password"));
        assert!(body.contains("reset it if you do not know it"));
    }

    #[tokio::test]
    async fn a_credential_change_while_signing_in_is_refused() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "ada@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let stale = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        let mut fresh = stale.clone();
        fresh.encrypted_password = "changed".to_string();
        fresh.session_version += 1;
        fresh.save(&auth.inner.db).await.unwrap();
        let mut session = session(&auth);
        let error = auth
            .complete_sign_in(stale, false, None, &mut session)
            .await
            .unwrap_err();
        assert_eq!(error.status(), Status::CONFLICT);
        assert!(auth.current_user(&session).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn changing_the_google_email_revokes_links_for_the_old_address() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "ada.new@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut row = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        row.oauth_provider = "google".to_string();
        row.oauth_subject = Some("google-123".to_string());
        row.save(&auth.inner.db).await.unwrap();
        auth.request_password_reset("ada@example.com")
            .await
            .unwrap();
        let before = AuthToken::query(&auth.inner.db)
            .where_eq("user_id", row.id.unwrap())
            .where_eq("purpose", "reset_password")
            .count()
            .await
            .unwrap();
        assert_eq!(before, 1);
        let mut session = session(&auth);
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        auth.google_callback("code", &state(&url), None, &mut session)
            .await
            .unwrap();
        let after = AuthToken::query(&auth.inner.db)
            .where_eq("user_id", row.id.unwrap())
            .where_eq("purpose", "reset_password")
            .count()
            .await
            .unwrap();
        assert_eq!(after, 0);
    }

    #[tokio::test]
    async fn a_changed_google_email_cannot_collide_with_another_account() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "grace@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        auth.register("grace@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut row = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        row.oauth_provider = "google".to_string();
        row.oauth_subject = Some("google-123".to_string());
        row.save(&auth.inner.db).await.unwrap();
        let mut session = session(&auth);
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        let error = auth
            .google_callback("code", &state(&url), None, &mut session)
            .await
            .unwrap_err();
        assert_eq!(error.status(), Status::CONFLICT);
        assert_eq!(
            auth.find_by_email("ada@example.com")
                .await
                .unwrap()
                .unwrap()
                .email,
            "ada@example.com"
        );
    }

    #[tokio::test]
    async fn one_click_does_not_bypass_a_lockout() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "ada@example.com".to_string(),
            email_verified: true,
        })
        .await;
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut row = auth
            .find_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        row.locked_at = "9999999999".to_string();
        row.save(&auth.inner.db).await.unwrap();
        let mut session = session(&auth);
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        let error = auth
            .google_callback("code", &state(&url), None, &mut session)
            .await
            .unwrap_err();
        assert_eq!(error.status(), Status::CONFLICT);
        assert!(auth.current_user(&session).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn one_click_requires_a_client_id_and_secret() {
        let config = AuthConfig {
            google: Some(GoogleOAuth::new("", "secret")),
            ..AuthConfig::default()
        };
        let error = Auth::new(
            Database::memory(),
            Arc::new(SessionStore::new("_test_session", 3600)),
            config,
        )
        .unwrap_err();
        assert_eq!(error.status(), Status::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn one_click_rejects_an_unverified_email() {
        let (auth, _) = setup(GoogleProfile {
            subject: "google-123".to_string(),
            email: "ada@example.com".to_string(),
            email_verified: false,
        })
        .await;
        let mut session = session(&auth);
        let url = auth.google_authorize_url(&mut session).await.unwrap();
        assert!(auth
            .google_callback("code", &state(&url), None, &mut session)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn google_routes_are_absent_by_default() {
        let mut app = Application::new("auth-google-default-test");
        app.install_auth(AuthConfig::default()).unwrap();
        app.migrate().await.unwrap();
        let page = app.call(Request::get("/auth/login")).await;
        assert!(!page.body_string().contains("Continue with Google"));
        let start = app.call(Request::get("/auth/oauth/google/start")).await;
        assert_eq!(start.status, Status::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_login_page_and_routes_only_appear_when_configured() {
        let mut app = Application::new("auth-google-http-test");
        let config = AuthConfig {
            google: Some(GoogleOAuth::new("client-id", "client-secret")),
            ..AuthConfig::default()
        };
        app.install_auth(config).unwrap();
        app.migrate().await.unwrap();
        let page = app.call(Request::get("/auth/login")).await;
        assert!(page.body_string().contains("Continue with Google"));
        let start = app.call(Request::get("/auth/oauth/google/start")).await;
        assert_eq!(start.status, Status::SEE_OTHER);
        assert!(start
            .location()
            .unwrap()
            .starts_with("https://accounts.google.com/"));
    }
}

#[tokio::test]
async fn emails_are_normalized_and_validated() {
    assert_eq!(
        AuthUser::normalize_email(" Ada@Example.COM "),
        "ada@example.com"
    );
    assert!(AuthUser::valid_email("ada@example.com"));
    assert!(!AuthUser::valid_email("ada"));
    assert!(!AuthUser::valid_email("ada@example"));
    assert!(!AuthUser::valid_email("a b@example.com"));
    let (auth, _) = setup().await;
    let error = auth
        .register("not-an-email", PASSWORD, PASSWORD)
        .await
        .unwrap_err();
    assert_eq!(error.field_error("email"), Some("is invalid"));
}

#[tokio::test]
async fn named_auth_scope_is_visible_to_request_context() {
    let db = Database::memory();
    let sessions = Arc::new(SessionStore::new("_test_scope", 3600));
    let auth = Auth::new(
        db,
        sessions.clone(),
        AuthConfig::for_scope("admin").unwrap(),
    )
    .expect("named auth installs");

    let mut auths = BTreeMap::new();
    auths.insert("admin".to_string(), Arc::new(auth));

    let state = Arc::new(AppState {
        config: Config::new("test")
            .with_environment(Environment::Test)
            .without_csrf(),
        db: Database::memory(),
        views: Arc::new(ViewEngine::new("does-not-exist", false)),
        sessions: sessions.clone(),
        logger: Logger::disabled(),
        audit: Default::default(),
        host: Default::default(),
        auths,
    });

    let context = Context::new(
        Request::get("/admin/posts"),
        Params::new(),
        sessions.load(&Request::get("/")),
        state,
        Arc::new(RouteTable::new()),
        Action::new("posts", "index"),
    );

    assert!(context.auth().is_none());
    assert!(context.auth_scope("admin").is_some());
    assert!(context.auth_scope("user").is_none());
}

#[tokio::test]
async fn totp_enabled_reports_enrollment_state() {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    let sessions = Arc::new(SessionStore::new("_test_totp_enabled", 3600));
    let auth = Auth::new(db.clone(), sessions.clone(), AuthConfig::default()).unwrap();
    register(&auth).await;

    let user = AuthUser::find_by(&db, "email", "ada@example.com".to_string())
        .await
        .unwrap()
        .unwrap();
    let user_id = user.id.unwrap();

    assert!(!auth.totp_enabled(user_id).await.unwrap());

    let (secret, _) = enable_totp(&auth).await;

    assert!(auth.totp_enabled(user_id).await.unwrap());
    let code = crate::auth::totp_code(&secret, crate::time::now_unix()).unwrap();
    auth.disable_totp(user_id, &code).await.unwrap();

    assert!(!auth.totp_enabled(user_id).await.unwrap());
}
