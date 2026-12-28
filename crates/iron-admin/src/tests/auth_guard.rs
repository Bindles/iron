//! Generated admin routes sit behind `RequireSignIn` when auth is installed.

use std::sync::Arc;

use iron::auth::{AuthConfig, AuthScope, RequireSignIn};
use iron::prelude::*;

struct AdminScope;
impl AuthScope for AdminScope {
    const SCOPE: &'static str = "admin";
}

use super::{table, Post, PostsAdmin};
use crate::AdminController;

const NEXT_QUERY: &str = "%2Fadmin%2Fposts%3Fq%3Dgate";

async fn app(with_auth: bool) -> Application {
    let mut app = Application::new("admin-auth-gate-tests");
    app.database()
        .adapter()
        .ensure_table(&table())
        .await
        .expect("the test table is created");
    if with_auth {
        app.install_auth(AuthConfig {
            app_name: "demo".to_string(),
            ..AuthConfig::default()
        })
        .expect("auth installs");
        app.migrate().await.expect("auth tables migrate");
    }
    app.routes().namespace("admin", |routes| {
        routes.resources::<RequireSignIn<AdminController<Post, PostsAdmin>>>("posts");
    });
    app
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

fn cookie(response: &Response, name: &str) -> String {
    let value = response.cookie(name).expect("a session cookie");
    format!("{name}={value}")
}

async fn register_account(app: &Application) -> String {
    let name = app.sessions().cookie_name().to_string();
    let page = app.call(Request::get("/auth/register")).await;
    assert_eq!(page.status, Status::OK);
    let token = csrf(&page.body_string());
    let session = cookie(&page, &name);
    let response = app
        .call(
            Request::post("/auth/register")
                .header("cookie", &session)
                .form(format!(
                    "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple&password_confirmation=correct+horse+battery+staple"
                )),
        )
        .await;
    assert_eq!(response.status, Status::SEE_OTHER);
    cookie(&response, &name)
}

#[tokio::test]
async fn signed_out_admin_redirects_to_sign_in_and_returns() {
    let app = app(true).await;
    let name = app.sessions().cookie_name().to_string();

    let blocked = app.call(Request::get("/admin/posts?q=gate")).await;
    assert_eq!(blocked.status, Status::FOUND);
    assert_eq!(
        blocked.location(),
        Some("/auth/login?next=%2Fadmin%2Fposts%3Fq%3Dgate")
    );

    let page = app.call(Request::get(blocked.location().unwrap())).await;
    assert_eq!(page.status, Status::OK);
    let html = page.body_string();
    assert!(html.contains("Sign in to demo."), "{html}");
    assert!(html.contains("Sign in to continue."), "{html}");
    assert!(
        html.contains(r#"<input type="hidden" name="next" value="/admin/posts?q=gate">"#),
        "{html}"
    );
    let token = csrf(&html);
    let session = cookie(&page, &name);

    // Register through the same form so the account exists, then sign in.
    let registered = app
        .call(
            Request::post("/auth/register")
                .header("cookie", &session)
                .form(format!(
                    "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple&password_confirmation=correct+horse+battery+staple&next={NEXT_QUERY}"
                )),
        )
        .await;
    assert_eq!(registered.status, Status::SEE_OTHER);
    assert_eq!(registered.location(), Some("/admin/posts?q=gate"));

    let fresh = app.call(Request::get(blocked.location().unwrap())).await;
    let token = csrf(&fresh.body_string());
    let session = cookie(&fresh, &name);
    let signed_in = app
        .call(
            Request::post("/auth/login")
                .header("cookie", &session)
                .form(format!(
                    "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple&next={NEXT_QUERY}"
                )),
        )
        .await;
    assert_eq!(signed_in.status, Status::SEE_OTHER);
    assert_eq!(signed_in.location(), Some("/admin/posts?q=gate"));

    let signed_in_session = cookie(&signed_in, &name);
    let returned = app
        .call(Request::get("/admin/posts?q=gate").header("cookie", &signed_in_session))
        .await;
    assert_eq!(returned.status, Status::OK);
    assert!(returned.body_string().contains("No records yet."));
}

#[tokio::test]
async fn signed_in_user_opens_admin() {
    let app = app(true).await;
    let session = register_account(&app).await;
    let page = app
        .call(Request::get("/admin/posts").header("cookie", &session))
        .await;
    assert_eq!(page.status, Status::OK);
    assert!(page.body_string().contains("No records yet."));
}

#[tokio::test]
async fn external_next_is_ignored_and_sign_in_goes_home() {
    let app = app(true).await;
    let name = app.sessions().cookie_name().to_string();
    register_account(&app).await;

    for next in ["https%3A%2F%2Fevil.example", "%2F%2Fevil.example"] {
        let page = app
            .call(Request::get(format!("/auth/login?next={next}")))
            .await;
        assert_eq!(page.status, Status::OK);
        let html = page.body_string();
        assert!(!html.contains("name=\"next\""), "{html}");
        assert!(!html.contains("Sign in to continue."), "{html}");
        let token = csrf(&html);
        let session = cookie(&page, &name);
        let response = app
            .call(
                Request::post("/auth/login")
                    .header("cookie", &session)
                    .form(format!(
                        "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple&next={next}"
                    )),
            )
            .await;
        assert_eq!(response.status, Status::SEE_OTHER);
        assert_eq!(response.location(), Some("/"));
    }
}

#[tokio::test]
async fn app_without_auth_keeps_admin_open() {
    let app = app(false).await;
    let page = app.call(Request::get("/admin/posts")).await;
    assert_eq!(page.status, Status::OK);
    assert!(page.body_string().contains("No records yet."));
}

async fn named_scope_app() -> Application {
    let mut app = Application::new("admin-auth-gate-tests");
    app.database()
        .adapter()
        .ensure_table(&table())
        .await
        .expect("the test table is created");
    let mut admin = AuthConfig::for_scope("admin").expect("admin config");
    admin.app_name = "demo".to_string();
    app.install_auth_in("admin", admin, Arc::new(iron::auth::NoopMailer))
        .expect("auth installs");
    app.migrate().await.expect("auth tables migrate");
    app.routes().namespace("admin", |routes| {
        routes.resources::<RequireSignIn<AdminController<Post, PostsAdmin>, AdminScope>>("posts");
    });
    app
}

#[tokio::test]
async fn named_scope_signed_out_admin_redirects_to_named_sign_in() {
    let app = named_scope_app().await;
    let blocked = app.call(Request::get("/admin/posts?q=gate")).await;
    assert_eq!(blocked.status, Status::FOUND);
    assert_eq!(
        blocked.location(),
        Some("/admin/auth/login?next=%2Fadmin%2Fposts%3Fq%3Dgate")
    );
}

#[tokio::test]
async fn named_scope_signed_in_admin_passes_through() {
    let app = named_scope_app().await;
    let auth = app.auth_in("admin").expect("admin auth");
    let cookie_name = auth.sessions().cookie_name().to_string();

    let page = app.call(Request::get("/admin/auth/register")).await;
    assert_eq!(page.status, Status::OK);
    let token = csrf(&page.body_string());
    let session = cookie(&page, &cookie_name);

    let registered = app
        .call(
            Request::post("/admin/auth/register")
                .header("cookie", &session)
                .form(format!(
                    "authenticity_token={token}&email=ada%40example.com&password=correct+horse+battery+staple&password_confirmation=correct+horse+battery+staple"
                )),
        )
        .await;
    assert_eq!(registered.status, Status::SEE_OTHER);

    let signed_in_session = cookie(&registered, &cookie_name);
    let returned = app
        .call(Request::get("/admin/posts").header("cookie", &signed_in_session))
        .await;
    assert_eq!(returned.status, Status::OK);
    assert!(returned.body_string().contains("No records yet."));
}
