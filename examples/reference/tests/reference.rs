//! The reference app's smoke test: migrations, idempotent seed and one page.

use iron::config::Environment;
use iron::orm::Model;
use iron::{Config, Request, Status};

use reference::models::Note;

fn test_app() -> iron::Application {
    let config = Config::new("reference")
        .with_environment(Environment::Test)
        .with_views(reference::root().join("views"))
        .with_public(reference::root().join("public"))
        .with_sqlite_database(":memory:");
    reference::build_with(config).expect("reference app builds")
}

#[tokio::test]
async fn migrations_and_seed_are_idempotent_and_the_home_page_renders() {
    let app = test_app();

    assert_eq!(
        reference::prepare(&app).await.expect("first seed"),
        reference::SEED_ROWS
    );
    assert_eq!(
        reference::prepare(&app).await.expect("second seed"),
        0,
        "the second seed creates nothing"
    );
    assert_eq!(
        Note::count(app.database()).await.expect("note count") as usize,
        reference::SEED_ROWS
    );

    let response = app.call(Request::get("/")).await;
    assert_eq!(response.status, Status::OK);
    let body = response.body_string();
    assert!(body.contains("Reference notes"), "{body}");
    assert!(body.contains("reference-v1"), "{body}");
    assert!(body.contains("Write the release notes"), "{body}");
    assert!(
        body.contains(&format!("{} notes in the workload", reference::SEED_ROWS)),
        "{body}"
    );

    let missing = app.call(Request::get("/no-such-page")).await;
    assert_eq!(missing.status, Status::NOT_FOUND);
}

#[tokio::test]
async fn user_and_admin_scopes_have_separate_mounts_and_tables() {
    let app = test_app();
    reference::prepare(&app).await.expect("prepare");
    assert_eq!(app.auth_scopes().collect::<Vec<_>>(), vec!["admin", "user"]);
    let tables = app.database().tables().await.unwrap();
    assert!(tables.contains(&"users".to_string()));
    assert!(tables.contains(&"admin_users".to_string()));

    let user = app.auth().expect("user auth");
    let admin = app.auth_in("admin").expect("admin auth");
    assert_eq!(user.config().path_prefix, "/auth");
    assert_eq!(admin.config().path_prefix, "/admin/auth");
    assert_eq!(admin.config().after_sign_in_path, "/admin");
    assert_ne!(
        user.sessions().cookie_name(),
        admin.sessions().cookie_name()
    );

    let user_page = app.call(Request::get("/auth/login")).await;
    assert_eq!(user_page.status, Status::OK);
    assert!(user_page.body_string().contains("Welcome back"));
    let admin_page = app.call(Request::get("/admin/auth/login")).await;
    assert_eq!(admin_page.status, Status::OK);
    let body = admin_page.body_string();
    assert!(body.contains("Welcome back"), "{body}");
    assert!(body.contains("/admin/auth/login"), "{body}");
}

#[tokio::test]
async fn user_scope_offers_the_passkey_ceremony_pages() {
    let app = test_app();
    reference::prepare(&app).await.expect("prepare");
    let user = app.auth().expect("user auth");
    assert!(user.config().passkeys_enabled());
    assert!(user.config().passkey.is_some());

    let login = app.call(Request::get("/auth/login")).await;
    assert_eq!(login.status, Status::OK);
    let body = login.body_string();
    assert!(body.contains("/auth/passkeys/sign-in"), "{body}");
    assert!(body.contains("Sign in with a passkey"), "{body}");

    let admin_login = app.call(Request::get("/admin/auth/login")).await;
    assert_eq!(admin_login.status, Status::OK);
    let admin_body = admin_login.body_string();
    assert!(
        !admin_body.contains("/admin/auth/passkeys/sign-in"),
        "{admin_body}"
    );
}
