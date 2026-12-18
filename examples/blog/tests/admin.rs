//! End-to-end tests for the demo admin.
//!
//! Every request goes through `Application::call`: routing, the session, CSRF,
//! the controller filter, the admin and the ORM. Nothing is mocked, and the
//! last test runs the same requests on the JSON file and SQLite adapters.

use std::path::{Path, PathBuf};

use blog::{build_in_memory, build_sqlite_in_memory, prepare};
use iron::prelude::*;

/// The email the demo's guard treats as an administrator.
const ADMIN_EMAIL: &str = "admin@example.com";
/// The seeded admin's password, with form encoding, for the login request.
const PASSWORD_FORM: &str = "admin-password-15";

async fn app() -> Application {
    let app = build_in_memory(Environment::Test).expect("app builds");
    prepare(&app).await.expect("migrations and seed");
    app
}

fn csrf_token(html: &str) -> String {
    let marker = "name=\"authenticity_token\" value=\"";
    let start = html.find(marker).expect("page contains a CSRF token") + marker.len();
    let rest = &html[start..];
    let end = rest.find('"').expect("token is quoted");
    rest[..end].to_string()
}

async fn count(app: &Application) -> u64 {
    blog::models::Post::count(app.database()).await.unwrap()
}

async fn posts(app: &Application) -> Vec<blog::models::Post> {
    blog::models::Post::query(app.database())
        .order_asc("id")
        .all()
        .await
        .unwrap()
}

async fn id_by_title(app: &Application, title: &str) -> i64 {
    blog::models::Post::query(app.database())
        .where_eq("title", title)
        .all()
        .await
        .unwrap()
        .into_iter()
        .next()
        .expect("the post exists")
        .id
        .expect("the post has an id")
}

fn cookie_header(cookie: &str) -> String {
    cookie.to_string()
}

/// Fetch the login page's session cookie and CSRF token.
async fn auth_page(app: &Application) -> (String, String, String) {
    let cookie_name = app.sessions().cookie_name().to_string();
    let page = app.call(Request::get("/auth/login")).await;
    assert_eq!(
        page.status,
        Status::OK,
        "GET /auth/login returned {}",
        page.status
    );
    let anonymous = page
        .cookie(&cookie_name)
        .expect("the login page starts a session");
    let token = csrf_token(&page.body_string());
    let header = format!("{cookie_name}={anonymous}");
    (cookie_name, header, token)
}

async fn sign_in(app: &Application) -> String {
    let (cookie_name, cookie, token) = auth_page(app).await;
    let response = app
        .call(
            Request::post("/auth/login")
                .header("cookie", cookie)
                .form(format!(
                    "authenticity_token={token}&email={ADMIN_EMAIL}&password={PASSWORD_FORM}"
                )),
        )
        .await;
    assert_eq!(
        response.status,
        Status::SEE_OTHER,
        "login returned {}: {}",
        response.status,
        response.body_string()
    );
    let signed_in = response.cookie(&cookie_name).expect("login signs in");
    format!("{cookie_name}={signed_in}")
}

/// Register a reader and return the full session cookie header.
async fn register_reader(app: &Application, email: &str) -> String {
    let (cookie_name, cookie, token) = auth_page(app).await;
    let email = email.replace('@', "%40");
    let response = app
        .call(
            Request::post("/auth/register")
                .header("cookie", cookie)
                .form(format!(
                    "authenticity_token={token}&email={email}&password=reader-password&password_confirmation=reader-password"
                )),
        )
        .await;
    assert_eq!(
        response.status,
        Status::SEE_OTHER,
        "register returned {}: {}",
        response.status,
        response.body_string()
    );
    let signed_in = response.cookie(&cookie_name).expect("register signs in");
    format!("{cookie_name}={signed_in}")
}

async fn get_as(app: &Application, path: &str, cookie: &str) -> Response {
    app.call(Request::get(path).header("cookie", cookie_header(cookie)))
        .await
}

async fn post_as(app: &Application, path: &str, cookie: &str, body: String) -> Response {
    app.call(
        Request::post(path)
            .header("cookie", cookie_header(cookie))
            .form(body),
    )
    .await
}

async fn visit_ok(app: &Application, path: &str, cookie: &str) -> String {
    let response = get_as(app, path, cookie).await;
    assert_eq!(
        response.status,
        Status::OK,
        "GET {path} returned {}: {}",
        response.status,
        response.body_string()
    );
    response.body_string()
}

#[tokio::test]
async fn the_guard_refuses_without_the_session() {
    let app = app().await;
    let response = app.call(Request::get("/admin/posts")).await;
    assert_eq!(response.status, Status::FORBIDDEN);
    let html = response.body_string();
    assert!(
        !html.contains("admin-header"),
        "a refused request never renders the admin: {html}"
    );
}

#[tokio::test]
async fn the_demo_session_sees_the_index() {
    let app = app().await;
    let cookie = sign_in(&app).await;
    let html = visit_ok(&app, "/admin/posts", &cookie).await;
    assert!(html.contains("admin-header"), "the admin layout: {html}");
    assert!(html.contains("Rewriting Rails in Rust"));
}

#[tokio::test]
async fn search_and_pagination_return_the_right_rows() {
    let app = app().await;
    // Eleven rows with `per_page = 10`: page 1 is full, page 2 has one.
    for index in 0..9 {
        let mut post = blog::models::Post {
            id: None,
            title: format!("Filler {index}"),
            body: "filler".to_string(),
            published: true,
            ..Default::default()
        };
        post.save(app.database()).await.unwrap();
    }
    let cookie = sign_in(&app).await;

    let first = visit_ok(&app, "/admin/posts", &cookie).await;
    assert_eq!(
        first.matches("<tr>").count(),
        11,
        "the header plus ten rows"
    );
    assert!(
        !first.contains("Rewriting Rails in Rust"),
        "the oldest is on page 2"
    );

    let second = visit_ok(&app, "/admin/posts?page=2", &cookie).await;
    assert_eq!(second.matches("<tr>").count(), 2);
    assert!(second.contains("Rewriting Rails in Rust"));

    // "floor" is only in the axum post's title; "axum" is also in the other
    // post's body, so it would match both.
    let search = visit_ok(&app, "/admin/posts?q=floor", &cookie).await;
    assert!(search.contains("Why axum is the right floor"));
    assert!(!search.contains("Rewriting Rails in Rust"));

    // A quote in the query is escaped by the renderer, not echoed raw into
    // the search input's value.
    let escaped = visit_ok(&app, "/admin/posts?q=%22", &cookie).await;
    assert!(escaped.contains("admin-header"));
    assert!(
        escaped.contains("&quot;"),
        "the query is escaped: {escaped}"
    );
}

#[tokio::test]
async fn create_edit_and_destroy_change_the_database_and_redirect() {
    let app = app().await;
    let cookie = sign_in(&app).await;

    let form = visit_ok(&app, "/admin/posts/new", &cookie).await;
    let token = csrf_token(&form);
    let created = post_as(
        &app,
        "/admin/posts",
        &cookie,
        format!(
            "authenticity_token={token}&posts[title]=From%20the%20admin&posts[body]=An%20admin%20body&posts[published]=1&posts[published_on]=2026-12-01"
        ),
    )
    .await;
    assert_eq!(
        created.status,
        Status::FOUND,
        "create returned {}: {}",
        created.status,
        created.body_string()
    );
    assert_eq!(count(&app).await, 3);
    // The wrapper gave the context back, so Iron committed the session and
    // its flash: following the redirect shows the notice.
    let follow = get_as(&app, "/admin/posts", &cookie).await;
    assert!(
        follow.body_string().contains("Post was created."),
        "the create's flash survives the guard wrapper"
    );
    let id = id_by_title(&app, "From the admin").await;
    // The model's before_save hook gives an admin-created post the same
    // shareable preview token a blog-created post gets.
    let created = posts(&app)
        .await
        .into_iter()
        .find(|post| post.id == Some(id))
        .expect("the admin-created post exists");
    assert!(created.preview_token.is_some());

    let edit = visit_ok(&app, &format!("/admin/posts/{id}/edit"), &cookie).await;
    let token = csrf_token(&edit);
    let updated = post_as(
        &app,
        &format!("/admin/posts/{id}"),
        &cookie,
        format!(
            "_method=patch&authenticity_token={token}&posts[title]=Edited%20by%20the%20admin&posts[body]=An%20edited%20body&posts[published]=1&posts[published_on]=2026-12-01"
        ),
    )
    .await;
    assert_eq!(
        updated.status,
        Status::FOUND,
        "update returned {}: {}",
        updated.status,
        updated.body_string()
    );
    let row = posts(&app)
        .await
        .into_iter()
        .find(|post| post.id == Some(id))
        .expect("the post is still there");
    assert_eq!(row.title, "Edited by the admin");
    let follow = get_as(&app, "/admin/posts", &cookie).await;
    assert!(
        follow.body_string().contains("Post was updated."),
        "the update's flash survives the guard wrapper"
    );

    let show = visit_ok(&app, &format!("/admin/posts/{id}"), &cookie).await;
    let token = csrf_token(&show);
    let deleted = post_as(
        &app,
        &format!("/admin/posts/{id}"),
        &cookie,
        format!("_method=delete&authenticity_token={token}"),
    )
    .await;
    assert_eq!(
        deleted.status,
        Status::FOUND,
        "delete returned {}: {}",
        deleted.status,
        deleted.body_string()
    );
    assert_eq!(count(&app).await, 2);
    assert!(!posts(&app).await.iter().any(|post| post.id == Some(id)));
    let follow = get_as(&app, "/admin/posts", &cookie).await;
    assert!(
        follow.body_string().contains("Post was deleted."),
        "the delete's flash survives the guard wrapper"
    );
}

#[tokio::test]
async fn a_post_without_a_csrf_token_is_refused() {
    let app = app().await;
    let cookie = sign_in(&app).await;
    let before = count(&app).await;

    let response = post_as(
        &app,
        "/admin/posts",
        &cookie,
        "posts[title]=No%20token&posts[body]=x".to_string(),
    )
    .await;
    assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    assert!(response.body_string().contains("verify CSRF token"));
    assert_eq!(count(&app).await, before, "the action never ran");
}

fn temp_root(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!(
        "iron-blog-admin-{label}-{}-{nanos}",
        std::process::id()
    ))
}

async fn json_app(root: &Path) -> Application {
    std::fs::create_dir_all(root.join("db")).unwrap();
    let config = Config::new("blog")
        .with_environment(Environment::Test)
        .with_views(blog::root().join("views"))
        .with_public(blog::root().join("public"))
        .with_storage_path(root.join("storage"))
        .with_database(root.join("db/development.json"));
    let app = blog::build_with(config).expect("the JSON app builds");
    prepare(&app).await.expect("migrations and seed");
    app
}

#[tokio::test]
async fn the_admin_works_on_memory_json_and_sqlite() {
    let temp = temp_root("adapters");
    let memory = app().await;
    let json = json_app(&temp).await;
    let sqlite = build_sqlite_in_memory().expect("the SQLite app builds");
    prepare(&sqlite).await.expect("migrations and seed");

    for (adapter, app) in [("memory", memory), ("json", json), ("sqlite", sqlite)] {
        assert_eq!(count(&app).await, 2, "{adapter} is seeded");
        let cookie = sign_in(&app).await;
        let index = visit_ok(&app, "/admin/posts", &cookie).await;
        assert!(
            index.contains("admin-header"),
            "{adapter} renders the admin"
        );

        let form = visit_ok(&app, "/admin/posts/new", &cookie).await;
        let token = csrf_token(&form);
        let created = post_as(
            &app,
            "/admin/posts",
            &cookie,
            format!(
                "authenticity_token={token}&posts[title]=On%20{adapter}&posts[body]=A%20row&posts[published]=1&posts[published_on]=2026-12-01"
            ),
        )
        .await;
        assert_eq!(
            created.status,
            Status::FOUND,
            "{adapter} create returned {}: {}",
            created.status,
            created.body_string()
        );
        assert_eq!(count(&app).await, 3, "{adapter} wrote the row");
    }

    let _ = std::fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn a_visitor_cannot_register_the_admin_email() {
    let app = app().await;
    let (_, cookie, token) = auth_page(&app).await;
    let response = app
        .call(
            Request::post("/auth/register")
                .header("cookie", cookie)
                .form(format!(
                    "authenticity_token={token}&email=admin%40example.com&password=attacker-password&password_confirmation=attacker-password"
                )),
        )
        .await;
    assert_eq!(
        response.status,
        Status::UNPROCESSABLE_ENTITY,
        "the seeded admin's email cannot be taken: {}",
        response.body_string()
    );
    assert!(response.body_string().contains("has already been taken"));
    // The seeded password still works; the attacker's does not replace it.
    let _ = sign_in(&app).await;
}

#[tokio::test]
async fn a_signed_in_non_admin_is_forbidden() {
    let app = app().await;
    let cookie = register_reader(&app, "reader@example.com").await;
    let response = get_as(&app, "/admin/posts", &cookie).await;
    assert_eq!(response.status, Status::FORBIDDEN);
    assert!(
        !response.body_string().contains("admin-header"),
        "a reader never sees the admin"
    );
}
