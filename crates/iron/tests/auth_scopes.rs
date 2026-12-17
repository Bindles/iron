//! AUTH-01 scope schema, migration, cookie and mount tests for the iron facade.

use std::sync::Arc;

use iron::auth::{AuthConfig, MemoryMailer};
use iron::config::{Config, Environment};
use iron::http::{Request, Status};
use iron::orm::Migrator;
use iron::Application;

const PASSWORD: &str = "correct horse battery staple";
const ADMIN_PASSWORD: &str = "another correct horse battery staple";

fn sqlite_app() -> Application {
    let config = Config::new("scope-test")
        .with_environment(Environment::Test)
        .with_sqlite_database(":memory:");
    Application::with_config(config).expect("sqlite application")
}

fn install_both(app: &mut Application) -> Arc<MemoryMailer> {
    app.install_auth(AuthConfig::default()).unwrap();
    let mailer = Arc::new(MemoryMailer::new());
    let mut admin = AuthConfig::for_scope("admin").unwrap();
    admin.base_url = "http://example.test".to_string();
    app.install_auth_in("admin", admin, mailer.clone()).unwrap();
    mailer
}

#[tokio::test]
async fn scoped_migration_creates_prefixed_tables_indexes_and_is_idempotent() {
    let mut app = sqlite_app();
    let _mailer = install_both(&mut app);
    assert_eq!(app.auth_scopes().collect::<Vec<_>>(), vec!["admin", "user"]);
    app.migrate().await.unwrap();

    let tables = app.database().tables().await.unwrap();
    for name in [
        "users",
        "auth_tokens",
        "auth_api_tokens",
        "auth_totp",
        "admin_users",
        "admin_auth_tokens",
        "admin_auth_api_tokens",
        "admin_auth_totp",
        "audit_events",
    ] {
        assert!(
            tables.contains(&name.to_string()),
            "missing table {name}: {tables:?}"
        );
    }
    let indexes = app
        .database()
        .adapter()
        .indexes("admin_users")
        .await
        .unwrap();
    let names: Vec<&str> = indexes.iter().map(|index| index.name.as_str()).collect();
    assert!(names.contains(&"index_admin_users_on_email"), "{names:?}");
    assert!(
        names.contains(&"index_admin_users_on_oauth_subject"),
        "{names:?}"
    );
    let token_indexes = app
        .database()
        .adapter()
        .indexes("admin_auth_tokens")
        .await
        .unwrap();
    assert!(token_indexes
        .iter()
        .any(|index| index.name == "index_admin_auth_tokens_on_digest"));

    // The same migration list runs again without changing the schema.
    let report = Migrator::new(app.migrations().to_vec())
        .migrate(app.database())
        .await
        .unwrap();
    assert!(report.applied.is_empty(), "{:?}", report.applied);
}

#[tokio::test]
async fn both_scopes_share_one_database_but_not_accounts_sessions_or_cookies() {
    let mut app = sqlite_app();
    let mailer = install_both(&mut app);
    app.migrate().await.unwrap();

    let user_auth = app.auth().expect("default user auth").clone();
    let admin_auth = app.auth_in("admin").expect("admin auth").clone();
    assert!(app.auth_in("missing").is_err());
    assert_ne!(
        user_auth.sessions().cookie_name(),
        admin_auth.sessions().cookie_name()
    );
    assert_eq!(
        admin_auth.sessions().cookie_name(),
        "_iron_auth_admin_session"
    );
    assert_eq!(
        admin_auth.remember_cookie_name(),
        "_iron_auth_admin_session_remember"
    );
    assert_eq!(admin_auth.config().path_prefix, "/admin/auth");
    assert_eq!(admin_auth.config().table_prefix, "admin_");

    let email = "same@example.com";
    user_auth
        .register(
            email,
            "correct horse battery staple",
            "correct horse battery staple",
        )
        .await
        .unwrap();
    admin_auth
        .register(
            email,
            "another correct horse battery staple",
            "another correct horse battery staple",
        )
        .await
        .unwrap();

    let mut user_session = user_auth.sessions().load(&iron::http::Request::get("/"));
    user_auth
        .sign_in(
            email,
            "correct horse battery staple",
            false,
            None,
            &mut user_session,
        )
        .await
        .unwrap();
    let mut admin_session = admin_auth
        .sessions()
        .load(&iron::http::Request::get("/admin"));
    admin_auth
        .sign_in(
            email,
            "another correct horse battery staple",
            false,
            None,
            &mut admin_session,
        )
        .await
        .unwrap();

    assert_eq!(
        user_auth
            .current_user(&user_session)
            .await
            .unwrap()
            .unwrap()
            .email,
        email
    );
    assert_eq!(
        admin_auth
            .current_user(&admin_session)
            .await
            .unwrap()
            .unwrap()
            .email,
        email
    );

    admin_auth.sign_out(None, &mut admin_session).await.unwrap();
    assert!(admin_auth
        .current_user(&admin_session)
        .await
        .unwrap()
        .is_none());
    assert!(user_auth
        .current_user(&user_session)
        .await
        .unwrap()
        .is_some());

    admin_auth.request_password_reset(email).await.unwrap();
    let mail = mailer.last().expect("admin reset mail");
    assert!(
        mail.body
            .contains("http://example.test/admin/auth/password/reset?token="),
        "{}",
        mail.body
    );
    assert!(
        !mail.body.contains("http://example.test/auth/"),
        "{}",
        mail.body
    );
}

#[tokio::test]
async fn rollback_drops_only_the_named_scope_tables() {
    let mut app = sqlite_app();
    install_both(&mut app);
    app.migrate().await.unwrap();
    let tables = app.database().tables().await.unwrap();
    assert!(tables.contains(&"admin_users".to_string()));
    assert!(tables.contains(&"users".to_string()));

    let undone = Migrator::new(app.migrations().to_vec())
        .rollback(app.database(), 1)
        .await
        .unwrap();
    assert_eq!(undone.len(), 1);
    let tables = app.database().tables().await.unwrap();
    for dropped in [
        "admin_users",
        "admin_auth_tokens",
        "admin_auth_api_tokens",
        "admin_auth_totp",
    ] {
        assert!(!tables.contains(&dropped.to_string()), "{dropped} stayed");
    }
    for kept in [
        "users",
        "auth_tokens",
        "auth_api_tokens",
        "auth_totp",
        "audit_events",
    ] {
        assert!(tables.contains(&kept.to_string()), "{kept} was dropped");
    }
}

#[tokio::test]
async fn duplicate_scope_or_cookie_fails_at_startup() {
    let mut app = sqlite_app();
    app.install_auth(AuthConfig::default()).unwrap();
    let admin = AuthConfig::for_scope("admin").unwrap();
    app.install_auth_in("admin", admin.clone(), Arc::new(iron::auth::NoopMailer))
        .unwrap();
    let error = app
        .install_auth_in("admin", admin, Arc::new(iron::auth::NoopMailer))
        .unwrap_err();
    assert!(error.to_string().contains("already installed"), "{error}");

    // Two scopes cannot share a route prefix.
    let mut collision = sqlite_app();
    let mut admin_custom = AuthConfig::for_scope("admin").unwrap();
    admin_custom.path_prefix = "/other/auth".to_string();
    collision
        .install_auth_in("admin", admin_custom, Arc::new(iron::auth::NoopMailer))
        .unwrap();
    let other = AuthConfig::for_scope("other").unwrap();
    let error = collision
        .install_auth_in("other", other, Arc::new(iron::auth::NoopMailer))
        .unwrap_err();
    assert!(error.to_string().contains("path_prefix"), "{error}");

    // The install scope must match the normalized config scope.
    let mut mismatch = sqlite_app();
    let config = AuthConfig::for_scope("admin").unwrap();
    let error = mismatch
        .install_auth_in("other", config, Arc::new(iron::auth::NoopMailer))
        .unwrap_err();
    assert!(error.to_string().contains("does not match"), "{error}");
}

#[tokio::test]
async fn both_scope_http_mounts_serve_their_own_login_pages() {
    let mut app = sqlite_app();
    install_both(&mut app);
    app.migrate().await.unwrap();

    let user_page = app.call(iron::http::Request::get("/auth/login")).await;
    assert_eq!(user_page.status, iron::http::Status::OK);
    assert!(user_page.body_string().contains("Welcome back"));

    let admin_page = app
        .call(iron::http::Request::get("/admin/auth/login"))
        .await;
    assert_eq!(admin_page.status, iron::http::Status::OK);
    let body = admin_page.body_string();
    assert!(body.contains("Welcome back"), "{body}");
    assert!(body.contains("/admin/auth/login"), "{body}");
    assert!(admin_page
        .headers
        .get("set-cookie")
        .is_some_and(|cookie| cookie.contains("_iron_auth_admin_session")));
    assert!(!admin_page
        .headers
        .get("set-cookie")
        .is_some_and(|cookie| cookie.contains("_iron_test_session")));
}

fn csrf_field(html: &str) -> String {
    html.rsplit_once("name=\"authenticity_token\" value=\"")
        .expect("a CSRF field")
        .1
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

async fn sign_in_through_mount(
    app: &Application,
    prefix: &str,
    cookie_name: &str,
    email: &str,
    password: &str,
) -> String {
    let login = format!("{prefix}/login");
    let page = app.call(Request::get(login.clone())).await;
    assert_eq!(page.status, Status::OK, "{}", page.body_string());
    let anonymous = page.cookie(cookie_name).expect("anonymous session cookie");
    let token = csrf_field(&page.body_string());
    let response = app
        .call(
            Request::post(login)
                .header("cookie", format!("{cookie_name}={anonymous}"))
                .form(format!(
                    "authenticity_token={token}&email={}&password={}",
                    email.replace('@', "%40"),
                    password.replace(' ', "+"),
                )),
        )
        .await;
    assert_eq!(
        response.status,
        Status::SEE_OTHER,
        "{}",
        response.body_string()
    );
    response
        .cookie(cookie_name)
        .expect("signed-in session cookie")
}

async fn session_body(app: &Application, path: &str, cookie_name: &str, cookie: &str) -> String {
    let response = app
        .call(
            Request::get(path)
                .header("cookie", format!("{cookie_name}={cookie}"))
                .header("accept", "application/json"),
        )
        .await;
    assert_eq!(response.status, Status::OK, "{}", response.body_string());
    response.body_string()
}

#[tokio::test]
async fn both_scopes_stay_signed_in_across_a_generation_swap() {
    let mut app = sqlite_app();
    let mailer = install_both(&mut app);
    app.migrate().await.unwrap();
    app.auth()
        .unwrap()
        .register("user@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    app.auth_in("admin")
        .unwrap()
        .register("admin@example.com", ADMIN_PASSWORD, ADMIN_PASSWORD)
        .await
        .unwrap();

    let user_cookie_name = app.sessions().cookie_name().to_string();
    let admin_cookie_name = app
        .auth_in("admin")
        .unwrap()
        .sessions()
        .cookie_name()
        .to_string();
    assert_eq!(admin_cookie_name, "_iron_auth_admin_session");

    let user_cookie = sign_in_through_mount(
        &app,
        "/auth",
        &user_cookie_name,
        "user@example.com",
        PASSWORD,
    )
    .await;
    let admin_cookie = sign_in_through_mount(
        &app,
        "/admin/auth",
        &admin_cookie_name,
        "admin@example.com",
        ADMIN_PASSWORD,
    )
    .await;
    assert!(
        session_body(&app, "/auth/session", &user_cookie_name, &user_cookie)
            .await
            .contains("user@example.com")
    );
    assert!(session_body(
        &app,
        "/admin/auth/session",
        &admin_cookie_name,
        &admin_cookie
    )
    .await
    .contains("admin@example.com"));

    // A new generation over the same host services: the generation keeps the
    // database, the default session store and every named scope's store.
    let services = app.services();
    drop(app);
    let mut next = Application::from_services(services);
    next.install_auth(AuthConfig::default()).unwrap();
    let mut admin = AuthConfig::for_scope("admin").unwrap();
    admin.base_url = "http://example.test".to_string();
    next.install_auth_in("admin", admin, mailer).unwrap();
    next.migrate().await.unwrap();

    assert_eq!(next.sessions().cookie_name(), user_cookie_name);
    assert_eq!(
        next.auth_in("admin").unwrap().sessions().cookie_name(),
        admin_cookie_name
    );
    assert!(
        session_body(&next, "/auth/session", &user_cookie_name, &user_cookie)
            .await
            .contains("user@example.com"),
        "the user scope must stay signed in across the generation swap"
    );
    assert!(
        session_body(
            &next,
            "/admin/auth/session",
            &admin_cookie_name,
            &admin_cookie
        )
        .await
        .contains("admin@example.com"),
        "the admin scope must stay signed in across the generation swap"
    );
}
