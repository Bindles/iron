//! End-to-end tests for the demo blog.
//!
//! Every test drives the real pipeline in-process: axum routing, params,
//! CSRF, filters, controllers, the ORM, the template engine and sessions. No
//! socket and no port, but nothing mocked either.

use blog::{build_in_memory, prepare};
use ironrails::prelude::*;

const COOKIE: &str = "_ironrails_blog_session";

async fn app() -> Application {
    let app = build_in_memory(Environment::Test).expect("app builds");
    prepare(&app).await.expect("migrations and seed");
    app
}

/// Extract the first authenticity token from a rendered page.
fn csrf_token(html: &str) -> String {
    let marker = "name=\"authenticity_token\" value=\"";
    let start = html.find(marker).expect("page contains a CSRF token") + marker.len();
    let rest = &html[start..];
    let end = rest.find('"').expect("token is quoted");
    rest[..end].to_string()
}

/// One GET that yields the rendered body, the session cookie it set, and the
/// CSRF token bound to that session.
struct Session {
    cookie: String,
    html: String,
}

impl Session {
    fn token(&self) -> String {
        csrf_token(&self.html)
    }
}

async fn visit(app: &Application, path: &str) -> Session {
    let response = app.call(Request::get(path)).await;
    assert_eq!(
        response.status,
        Status::OK,
        "GET {path} returned {}:\n{}",
        response.status,
        response.body_string()
    );
    let cookie = response
        .cookie(COOKIE)
        .unwrap_or_else(|| panic!("GET {path} did not set a session cookie"));
    Session {
        cookie,
        html: response.body_string(),
    }
}

/// Submit a form with a valid token and session.
async fn submit(
    app: &Application,
    method: Method,
    path: &str,
    session: &Session,
    fields: &str,
) -> Response {
    let body = format!("authenticity_token={}&{fields}", session.token());
    app.call(
        Request::new(method, path)
            .header("cookie", format!("{COOKIE}={}", session.cookie))
            .form(body),
    )
    .await
}

async fn posts(app: &Application) -> u64 {
    blog::models::Post::count(app.database()).await.unwrap()
}

async fn comments(app: &Application) -> u64 {
    blog::models::Comment::count(app.database()).await.unwrap()
}

#[tokio::test]
async fn home_page_renders_seeded_content() {
    let app = app().await;
    let page = visit(&app, "/").await;
    assert!(page.html.contains("Conventions, compiled."));
    assert!(page.html.contains("2 posts"));
    assert!(page.html.contains("1 comment"));
    assert!(page.html.contains("Rewriting Rails in Rust"));
}

#[tokio::test]
async fn posts_index_lists_every_post_with_a_badge() {
    let app = app().await;
    let page = visit(&app, "/posts").await;
    assert!(page.html.contains("Rewriting Rails in Rust"));
    assert!(page.html.contains("Why axum is the right floor"));
    assert!(page.html.contains("Published"));
    assert!(!page.html.contains("badge draft"));
}

#[tokio::test]
async fn show_page_renders_comments_through_a_partial() {
    let app = app().await;
    let page = visit(&app, "/posts/1").await;
    assert!(page.html.contains("Rewriting Rails in Rust"));
    assert!(page.html.contains("1 comment"));
    assert!(page.html.contains("Grace"));
    assert!(page.html.contains("The generator output is the part"));
}

#[tokio::test]
async fn missing_records_render_a_404_page() {
    let app = app().await;
    let response = app.call(Request::get("/posts/9999")).await;
    assert_eq!(response.status, Status::NOT_FOUND);
    assert!(response.body_string().contains("Page not found"));
}

#[tokio::test]
async fn posting_without_a_csrf_token_is_rejected() {
    let app = app().await;
    let response = app
        .call(Request::post("/posts").form("post[title]=Sneaky&post[body]=No token"))
        .await;
    assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    assert_eq!(posts(&app).await, 2, "nothing was persisted");
}

#[tokio::test]
async fn creating_a_post_redirects_with_a_flash_message() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;

    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=Hello%20from%20the%20test&post[body]=Body%20text&post[published]=1",
    )
    .await;

    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.location(), Some("/posts/3"));

    let follow = app
        .call(Request::get("/posts/3").header("cookie", format!("{COOKIE}={}", session.cookie)))
        .await;
    assert_eq!(follow.status, Status::OK);
    let html = follow.body_string();
    assert!(html.contains("Hello from the test"));
    assert!(html.contains("Post was successfully created."));
}

#[tokio::test]
async fn invalid_posts_re_render_the_form_with_errors() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;

    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=&post[body]=",
    )
    .await;

    assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    assert_eq!(response.content_type(), Some("text/html; charset=utf-8"));
    let html = response.body_string();
    assert!(html.contains("can't be blank") || html.contains("can&#39;t be blank"));
    assert!(html.contains("New post"), "re-rendered the new form");
    assert_eq!(posts(&app).await, 2);
}

#[tokio::test]
async fn html_forms_update_through_the_method_override() {
    let app = app().await;
    let session = visit(&app, "/posts/1/edit").await;

    let response = submit(
        &app,
        Method::Post,
        "/posts/1",
        &session,
        "_method=patch&post[title]=Edited%20title&post[body]=Edited%20body&post[published]=1",
    )
    .await;

    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.location(), Some("/posts/1"));

    let follow = app
        .call(Request::get("/posts/1").header("cookie", format!("{COOKIE}={}", session.cookie)))
        .await;
    assert!(follow.body_string().contains("Edited title"));
}

#[tokio::test]
async fn deleting_a_post_removes_it_and_its_comments() {
    let app = app().await;
    let session = visit(&app, "/posts/1").await;

    let response = submit(&app, Method::Post, "/posts/1", &session, "_method=delete").await;
    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.location(), Some("/posts"));

    let gone = app.call(Request::get("/posts/1")).await;
    assert_eq!(gone.status, Status::NOT_FOUND);
    assert_eq!(posts(&app).await, 1);
    assert_eq!(comments(&app).await, 0, "dependent comments were deleted");
}

#[tokio::test]
async fn comments_are_created_through_the_nested_route() {
    let app = app().await;
    let session = visit(&app, "/posts/1").await;

    let response = submit(
        &app,
        Method::Post,
        "/posts/1/comments",
        &session,
        "comment[author]=Ada&comment[body]=Nested%20routes%20work",
    )
    .await;

    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.location(), Some("/posts/1"));
    assert_eq!(comments(&app).await, 2);

    let follow = app
        .call(Request::get("/posts/1").header("cookie", format!("{COOKIE}={}", session.cookie)))
        .await;
    let html = follow.body_string();
    assert!(html.contains("Ada"));
    assert!(html.contains("Nested routes work"));
    assert!(html.contains("2 comments"));
}

#[tokio::test]
async fn deleting_a_comment_keeps_its_post() {
    let app = app().await;
    let session = visit(&app, "/posts/1").await;

    let response = submit(
        &app,
        Method::Post,
        "/posts/1/comments/1",
        &session,
        "_method=delete",
    )
    .await;

    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.location(), Some("/posts/1"));
    assert_eq!(comments(&app).await, 0);
    assert_eq!(posts(&app).await, 2);
}

#[tokio::test]
async fn static_assets_are_served() {
    let app = app().await;
    let response = app.call(Request::get("/app.css")).await;
    assert_eq!(response.status, Status::OK);
    assert_eq!(response.content_type(), Some("text/css; charset=utf-8"));
    assert!(response.body_string().contains("--accent"));
}

#[tokio::test]
async fn json_clients_get_structured_errors() {
    let app = app().await;
    let response = app
        .call(Request::get("/posts/9999").header("accept", "application/json"))
        .await;
    assert_eq!(response.status, Status::NOT_FOUND);
    let body: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
    assert_eq!(body["error"], "not_found");
    assert_eq!(body["status"], 404);
}

#[tokio::test]
async fn the_same_app_runs_on_sqlite() {
    // Same routes, same controllers, same templates, same forms: only the
    // adapter differs. If this test passes, swapping storage is the one-line
    // change the README claims it is.
    let app = blog::build_sqlite_in_memory().expect("app builds");
    prepare(&app).await.expect("migrations and seed");
    assert!(app.database().adapter().describe().starts_with("sqlite:"));

    // The seed renders through the real pipeline, reading SQL rows.
    let home = visit(&app, "/").await;
    assert!(home.html.contains("Rewriting Rails in Rust"));
    assert!(home.html.contains("2 posts"));

    // Creating a post goes CSRF → filters → validation → INSERT → redirect.
    let session = visit(&app, "/posts/new").await;
    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=Written%20to%20SQL&post[body]=Stored%20in%20a%20row&post[published]=1",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.location(), Some("/posts/3"));

    let show = visit(&app, "/posts/3").await;
    assert!(show.html.contains("Written to SQL"));
    assert_eq!(posts(&app).await, 3);

    // A rolled-back create leaves no row behind.
    let error = app
        .database()
        .transaction(|db| async move {
            let mut post = blog::models::Post {
                id: None,
                title: "Rolled back".to_string(),
                body: "never saved".to_string(),
                published: true,
                ..Default::default()
            };
            post.save(&db).await?;
            Err::<(), ironrails::Error>(ironrails::Error::internal("changed my mind"))
        })
        .await
        .unwrap_err();
    assert_eq!(error.message(), "changed my mind");
    assert_eq!(posts(&app).await, 3);
}

#[tokio::test]
async fn migrations_are_idempotent_across_boots() {
    let config = Config::new("blog")
        .with_environment(Environment::Test)
        .with_views(blog::root().join("views"))
        .with_public(blog::root().join("public"));
    let first = blog::build_with(config.clone()).unwrap();
    assert_eq!(first.migrate().await.unwrap().len(), 2);
    // A second boot against the same database must not re-run them.
    let mut second = blog::build_with(config).unwrap();
    second.set_database(first.database().clone());
    assert!(
        second.migrate().await.unwrap().is_empty(),
        "the second boot applied nothing"
    );
}
