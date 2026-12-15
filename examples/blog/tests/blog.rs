//! End-to-end tests for the demo blog.
//!
//! Every test drives the real pipeline in-process: axum routing, params,
//! CSRF, filters, controllers, the ORM, the template engine and sessions. No
//! socket and no port, but nothing mocked either.

use blog::{build_in_memory, prepare};
use iron::prelude::*;

const COOKIE: &str = "_iron_blog_session";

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
    let cookie = sign_in(app).await;
    visit_as(app, path, &cookie).await
}

/// A GET without a signed-in account. Draft privacy and the feed use it.
async fn visit_anonymous(app: &Application, path: &str) -> Session {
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

async fn visit_as(app: &Application, path: &str, cookie: &str) -> Session {
    let response = app
        .call(Request::get(path).header("cookie", format!("{COOKIE}={cookie}")))
        .await;
    assert_eq!(
        response.status,
        Status::OK,
        "GET {path} returned {}:\n{}",
        response.status,
        response.body_string()
    );
    Session {
        cookie: cookie.to_string(),
        html: response.body_string(),
    }
}

/// Sign in the seeded administrator and return the new session cookie.
async fn sign_in(app: &Application) -> String {
    let page = app.call(Request::get("/auth/login")).await;
    assert_eq!(page.status, Status::OK);
    let anonymous = page.cookie(COOKIE).expect("login page starts a session");
    let token = csrf_token(&page.body_string());
    let response = app
        .call(
            Request::post("/auth/login")
                .header("cookie", format!("{COOKIE}={anonymous}"))
                .form(format!(
                    "authenticity_token={token}&email=admin@example.com&password=admin-password-15"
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
    response.cookie(COOKIE).expect("login signs in")
}

/// Register a reader and return the signed-in cookie.
async fn register_reader(app: &Application, email: &str) -> String {
    let page = app.call(Request::get("/auth/register")).await;
    assert_eq!(page.status, Status::OK);
    let anonymous = page.cookie(COOKIE).expect("register page starts a session");
    let token = csrf_token(&page.body_string());
    let response = app
        .call(
            Request::post("/auth/register")
                .header("cookie", format!("{COOKIE}={anonymous}"))
                .form(format!(
                    "authenticity_token={token}&email={}&password=reader-password&password_confirmation=reader-password",
                    email.replace('@', "%40")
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
    response.cookie(COOKIE).expect("register signs in")
}

async fn submit_as(
    app: &Application,
    method: Method,
    path: &str,
    cookie: &str,
    fields: &str,
) -> Response {
    // The index is always readable and carries a session-bound token.
    let page = visit_as(app, "/posts", cookie).await;
    let body = format!("authenticity_token={}&{fields}", page.token());
    app.call(
        Request::new(method, path)
            .header("cookie", format!("{COOKIE}={cookie}"))
            .form(body),
    )
    .await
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
}

#[tokio::test]
async fn posts_index_paginates_through_the_real_pipeline() {
    let app = app().await;
    let first = visit(&app, "/posts?page=1&per=1").await;
    assert_eq!(first.html.matches("class=\"post-link\"").count(), 1);
    assert!(first
        .html
        .contains("class=\"pagination-next\" rel=\"next\""));
    assert!(first.html.contains("page=2&amp;per=1"));

    let second = visit(&app, "/posts?page=2&per=1").await;
    assert_eq!(second.html.matches("class=\"post-link\"").count(), 1);
    assert!(second.html.contains("aria-current=\"page\">2</span>"));

    let beyond = visit(&app, "/posts?page=999&per=1").await;
    assert_eq!(beyond.html.matches("class=\"post-link\"").count(), 0);
    assert!(beyond.html.contains("No posts on this page"));
    assert!(!beyond.html.contains("No posts yet"));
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
async fn a_dated_post_uses_the_date_widget_and_simple_format() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;

    // The new form widget is a real date input, named for strong parameters.
    assert!(session
        .html
        .contains("<input type=\"date\" name=\"post[published_on]\" id=\"post_published_on\""));

    // A date the widget would refuse is also refused by the model, and the
    // re-render clears it instead of failing inside the date input.
    let bad_date = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=Bad%20date&post[body]=Body&post[published_on]=2026-02-30&post[published]=1",
    )
    .await;
    assert_eq!(bad_date.status, Status::UNPROCESSABLE_ENTITY);
    let bad_html = bad_date.body_string();
    assert!(bad_html.contains("is invalid"), "{bad_html}");
    assert!(bad_html.contains("name=\"post[published_on]\""));
    assert!(!bad_html.contains("value=\"2026-02-30\""));
    assert_eq!(posts(&app).await, 2, "the bad date was not stored");

    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=A%20dated%20post\
         &post[body]=First%20line.%0A%0ASecond%20%3Cb%3Eparagraph%3C%2Fb%3E.\
         &post[published_on]=2026-12-12&post[status]=published",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.location(), Some("/posts/3"));

    let dated = blog::models::Post::query(app.database())
        .where_eq("title", "A dated post")
        .first()
        .await
        .unwrap()
        .expect("the dated post was stored");
    assert_eq!(dated.published_on.as_deref(), Some("2026-12-12"));

    // `simple_format` wrapped the paragraphs and escaped the body's markup;
    // the page also shows the date the widget wrote.
    let show = visit(&app, "/posts/3").await;
    assert!(show
        .html
        .contains("<div class=\"prose\"><p>First line.</p>"));
    assert!(show
        .html
        .contains("<p>Second &lt;b&gt;paragraph&lt;/b&gt;.</p>"));
    assert!(show.html.contains("Published on December 12, 2026"));

    // The edit form prefills the widget, and a blank submit clears the date.
    let edit = visit(&app, "/posts/3/edit").await;
    assert!(edit
        .html
        .contains("id=\"post_published_on\" value=\"2026-12-12\""));
    let cleared = submit(
        &app,
        Method::Post,
        "/posts/3",
        &edit,
        "_method=patch&post[title]=A%20dated%20post\
         &post[body]=First%20line.%0A%0ASecond%20%3Cb%3Eparagraph%3C%2Fb%3E.\
         &post[published_on]=&post[status]=draft",
    )
    .await;
    assert_eq!(cleared.status, Status::FOUND);

    let after = visit(&app, "/posts/3").await;
    assert!(after
        .html
        .contains("<div class=\"prose\"><p>First line.</p>"));
    assert!(!after.html.contains("Published on"));
    let cleared = blog::models::Post::query(app.database())
        .where_eq("title", "A dated post")
        .first()
        .await
        .unwrap()
        .expect("the post survived the clear");
    assert_eq!(cleared.published_on, None);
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
    assert!(
        html.contains("action=\"/posts\""),
        "the form still posts to the collection"
    );
    assert!(html.contains("name=\"post[title]\""));
    assert!(html.contains("id=\"post_title\""));
    assert!(html.contains("role=\"alert\""));
    assert!(html.contains("error-summary"));
    assert!(html.contains("href=\"#post_title\""));
    assert!(html.contains("id=\"post_title_error\""));
    assert!(html.contains("aria-describedby=\"post_title_error\""));
    assert!(html.contains("aria-invalid=\"true\""));
    // A new record posts: there is no Rails method override.
    assert!(!html.contains("name=\"_method\" value=\"patch\""));
    assert_eq!(posts(&app).await, 2);
}

#[tokio::test]
async fn html_forms_update_through_the_method_override() {
    let app = app().await;
    let session = visit(&app, "/posts/1/edit").await;
    assert!(
        session.html.contains("action=\"/posts/1\""),
        "the edit form posts to the member action"
    );
    assert!(
        session.html.contains("name=\"_method\" value=\"patch\""),
        "a persisted record is patched"
    );
    assert!(session.html.contains("name=\"post[title]\""));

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
async fn the_form_builder_renders_the_field_names_and_the_visible_checkbox() {
    let app = app().await;
    let page = visit(&app, "/posts/new").await;

    // The cover field makes the form multipart, which is the builder's rule:
    // a file input anywhere in the block sets the encoding.
    assert!(page.html.contains(
        "<form method=\"post\" action=\"/posts\" class=\"stack\" enctype=\"multipart/form-data\">"
    ));
    assert!(page.html.contains("name=\"post[cover]\""));
    assert!(page.html.contains("type=\"file\""));
    // The picker offers exactly what the controller accepts; `image/*` would
    // offer SVG and AVIF, which the allowlist refuses.
    assert!(page
        .html
        .contains("accept=\"image/png,image/jpeg,image/gif,image/webp\""));
    assert!(page.html.contains("name=\"post[body]\""));
    assert!(page.html.contains("id=\"post_body\""));
    assert!(page.html.contains("<textarea"));
    assert!(page
        .html
        .contains("<select name=\"post[status]\" id=\"post_status\""));
    assert!(page.html.contains(">Draft</option>"));
    assert!(page.html.contains(">Scheduled</option>"));
    assert!(page.html.contains(">Published</option>"));
    assert!(page
        .html
        .contains("<select name=\"post[category]\" id=\"post_category\""));
    assert!(!page.html.contains("name=\"post[published]\""));
    assert!(page
        .html
        .contains("<button type=\"submit\" class=\"button\">Save post</button>"));
}

#[tokio::test]
async fn a_nested_comment_round_trips_through_the_form() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;

    // The builder's `fields_for` writes the names `Params` nests and
    // `accepts_nested_attributes_for` reads.
    assert!(session
        .html
        .contains("name=\"post[comments_attributes][0][author]\""));
    assert!(session
        .html
        .contains("name=\"post[comments_attributes][0][body]\""));
    assert!(session.html.contains("name=\"post[title]\""));

    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        // `created_at` and `admin` are not comment attributes the form sends;
        // the nested permit must drop them rather than let a client write a
        // timestamp or a future column.
        "post[title]=With%20a%20comment&post[body]=Body&post[published]=1\
         &post[comments_attributes][0][author]=Ada\
         &post[comments_attributes][0][body]=First%20comment%20from%20the%20form\
         &post[comments_attributes][0][created_at]=1999-01-01T00%3A00%3A00Z\
         &post[comments_attributes][0][admin]=1",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);
    assert_eq!(response.location(), Some("/posts/3"));
    assert_eq!(posts(&app).await, 3);
    assert_eq!(comments(&app).await, 2, "the nested row was written");

    let saved: Vec<blog::models::Comment> = blog::models::Comment::query(app.database())
        .all()
        .await
        .unwrap();
    let written = saved
        .iter()
        .find(|comment| comment.body == "First comment from the form")
        .expect("the nested comment was stored");
    assert_eq!(written.author, "Ada");
    // `save` stamps `created_at` on insert anyway; the update test below is
    // the one that proves the filter bites on an existing child. Here the
    // hostile keys simply must not turn the row into a 400.

    let show = visit(&app, "/posts/3").await;
    assert!(show.html.contains("First comment from the form"));
    assert!(show.html.contains("Ada"));

    // A blank nested row is `reject_if_blank`: the post saves and no comment
    // is written, which is what the optional block on the form sends.
    let blank = visit(&app, "/posts/new").await;
    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &blank,
        "post[title]=No%20comment&post[body]=Body\
         &post[comments_attributes][0][author]=&post[comments_attributes][0][body]=",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);
    assert_eq!(posts(&app).await, 4);
    assert_eq!(comments(&app).await, 2, "the blank row wrote nothing");
}

#[tokio::test]
async fn an_invalid_post_keeps_the_typed_nested_comment() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;

    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=&post[body]=Body\
         &post[comments_attributes][0][author]=Ada\
         &post[comments_attributes][0][body]=Keep%20me",
    )
    .await;

    assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    let html = response.body_string();
    assert!(html.contains("can't be blank") || html.contains("can&#39;t be blank"));
    // The typed child comes back with the form, not as an empty row.
    assert!(html.contains("value=\"Ada\""), "the author was kept");
    assert!(html.contains("Keep me"), "the body was kept");
    assert_eq!(posts(&app).await, 2, "nothing was written");
    assert_eq!(comments(&app).await, 1);
}

#[tokio::test]
async fn updating_a_post_filters_nested_comment_attributes() {
    let app = app().await;
    let session = visit(&app, "/posts/1/edit").await;

    let response = submit(
        &app,
        Method::Post,
        "/posts/1",
        &session,
        "_method=patch&post[title]=Edited&post[body]=Edited%20body&post[published]=1\
         &post[comments_attributes][0][id]=1\
         &post[comments_attributes][0][created_at]=1999-01-01T00%3A00%3A00Z\
         &post[comments_attributes][0][body]=Edited%20comment",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);

    let saved: Vec<blog::models::Comment> = blog::models::Comment::query(app.database())
        .all()
        .await
        .unwrap();
    let comment = saved
        .iter()
        .find(|comment| comment.id == Some(1))
        .expect("the seeded comment");
    assert_eq!(comment.body, "Edited comment", "the id updated the child");
    assert!(
        !comment.created_at.starts_with("1999"),
        "the posted timestamp was filtered: {}",
        comment.created_at
    );
}

#[tokio::test]
async fn an_invalid_nested_comment_rolls_the_post_back() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;
    let long = "a".repeat(2_001);
    let fields = format!(
        "post[title]=Nested%20too%20long&post[body]=Body\
         &post[comments_attributes][0][body]={long}"
    );

    let response = submit(&app, Method::Post, "/posts", &session, &fields).await;

    // The nested path applies `Comment::validate`, so the body the comment
    // route rejects is rejected here too, and the post insert is rolled back.
    assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    let html = response.body_string();
    assert!(html.contains("too long"), "{html}");
    assert!(html.contains("Nested too long"), "the form was re-rendered");
    assert_eq!(posts(&app).await, 2, "the parent was rolled back");
    assert_eq!(comments(&app).await, 1);
}

#[tokio::test]
async fn an_invalid_nested_comment_on_update_keeps_the_edit_form() {
    let app = app().await;
    let session = visit(&app, "/posts/1/edit").await;
    let long = "a".repeat(2_001);
    let fields = format!(
        "_method=patch&post[title]=Still%20here&post[body]=Body&post[published]=1\
         &post[comments_attributes][0][id]=1\
         &post[comments_attributes][0][body]={long}"
    );

    let response = submit(&app, Method::Post, "/posts/1", &session, &fields).await;

    // The update path takes the same child-validation branch as create and
    // re-renders the edit form rather than the error page.
    assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
    let html = response.body_string();
    assert!(html.contains("too long"), "{html}");
    assert!(html.contains("action=\"/posts/1\""), "the edit form");

    // The transaction rolled back, so the stored post and comment are intact.
    let posts: Vec<blog::models::Post> = blog::models::Post::query(app.database())
        .all()
        .await
        .unwrap();
    let post = posts.iter().find(|post| post.id == Some(1)).unwrap();
    assert_eq!(post.title, "Rewriting Rails in Rust");

    let comments: Vec<blog::models::Comment> = blog::models::Comment::query(app.database())
        .all()
        .await
        .unwrap();
    let comment = comments
        .iter()
        .find(|comment| comment.id == Some(1))
        .unwrap();
    assert_eq!(
        comment.body,
        "The generator output is the part I did not expect to work."
    );
}

#[tokio::test]
async fn the_comment_form_is_a_builder_form() {
    let app = app().await;
    let page = visit(&app, "/posts/1").await;

    assert!(page
        .html
        .contains("<form method=\"post\" action=\"/posts/1/comments\""));
    assert!(page.html.contains("name=\"comment[author]\""));
    assert!(page.html.contains("name=\"comment[body]\""));
    assert!(page
        .html
        .contains("<button type=\"submit\" class=\"button\">Post comment</button>"));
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
    let anonymous = visit_anonymous(&app, "/posts/1").await;
    let denied = submit(
        &app,
        Method::Post,
        "/posts/1/comments/1",
        &anonymous,
        "_method=delete",
    )
    .await;
    assert_eq!(denied.status, Status::UNAUTHORIZED);
    assert_eq!(comments(&app).await, 1);

    let session = visit(&app, "/posts/1").await;
    let other_post = visit(&app, "/posts/2").await;
    let added = submit(
        &app,
        Method::Post,
        "/posts/2/comments",
        &other_post,
        "comment[author]=Ada&comment[body]=On%20another%20post",
    )
    .await;
    assert_eq!(added.status, Status::FOUND);
    let other_comment = blog::models::Comment::query(app.database())
        .where_eq("post_id", 2)
        .first()
        .await
        .unwrap()
        .expect("the comment on post 2 exists");

    // The URL names post 1, so the admin's ownership of post 1 does not
    // authorize deleting a comment through the wrong post.
    let cross_post = submit(
        &app,
        Method::Post,
        &format!("/posts/1/comments/{}", other_comment.id.unwrap()),
        &session,
        "_method=delete",
    )
    .await;
    assert_eq!(cross_post.status, Status::NOT_FOUND);
    assert_eq!(comments(&app).await, 2);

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
    assert_eq!(comments(&app).await, 1, "the other post's comment remains");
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
            Err::<(), iron::Error>(iron::Error::internal("changed my mind"))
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
    // The blog's five migrations plus iron::auth's five (users and tokens,
    // TOTP, API tokens, audit, then the TOTP replay column).
    assert_eq!(first.migrate().await.unwrap().len(), 10);
    // A second boot against the same database must not re-run them.
    let mut second = blog::build_with(config).unwrap();
    second.set_database(first.database().clone());
    assert!(
        second.migrate().await.unwrap().is_empty(),
        "the second boot applied nothing"
    );
}

async fn post_by_title(app: &Application, title: &str) -> blog::models::Post {
    blog::models::Post::query(app.database())
        .where_eq("title", title)
        .first()
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("post `{title}` exists"))
}

#[tokio::test]
async fn drafts_and_scheduled_posts_stay_private() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;

    let draft = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=A%20private%20draft&post[body]=Secret&post[status]=draft",
    )
    .await;
    assert_eq!(draft.status, Status::FOUND);
    let draft = post_by_title(&app, "A private draft").await;
    assert!(!draft.published);
    assert_eq!(draft.published_on, None);
    assert!(draft.preview_token.is_some());

    let anon = app.call(Request::get("/posts/3")).await;
    assert_eq!(anon.status, Status::NOT_FOUND);
    let listing = app.call(Request::get("/posts")).await.body_string();
    assert!(!listing.contains("A private draft"));
    let home = app.call(Request::get("/")).await.body_string();
    assert!(!home.contains("A private draft"));
    let feed = app.call(Request::get("/feed.xml")).await.body_string();
    assert!(!feed.contains("A private draft"));

    let owner = visit(&app, "/posts/3").await;
    assert!(owner.html.contains("A private draft"));
    assert!(owner.html.contains("Draft"));

    let scheduled = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=A%20scheduled%20post&post[body]=Later&post[status]=scheduled&post[published_on]=2999-01-01",
    )
    .await;
    assert_eq!(scheduled.status, Status::FOUND);
    assert_eq!(
        app.call(Request::get("/posts/4")).await.status,
        Status::NOT_FOUND
    );
    let owner = visit(&app, "/posts/4").await;
    assert!(owner.html.contains("Scheduled"));

    // A published post with no date takes today, so the legacy checkbox
    // shape and the new select both produce a consistent row.
    let published = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=Published%20today&post[body]=Now&post[status]=published",
    )
    .await;
    assert_eq!(published.status, Status::FOUND);
    let published = post_by_title(&app, "Published today").await;
    assert!(published.published_on.is_some());
    assert_eq!(app.call(Request::get("/posts/5")).await.status, Status::OK);
}

#[tokio::test]
async fn draft_preview_opens_only_with_its_token() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;
    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=Preview%20only&post[body]=Hidden&post[status]=draft",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);
    let post = post_by_title(&app, "Preview only").await;
    let token = post.preview_token.clone().unwrap();

    let preview = visit_anonymous(&app, &format!("/posts/3/preview?token={token}")).await;
    assert!(preview.html.contains("Draft preview."));
    assert!(preview.html.contains("Preview only"));
    let raw = app
        .call(Request::get(format!("/posts/3/preview?token={token}")))
        .await;
    assert_eq!(raw.headers.get("cache-control"), Some("no-store"));
    assert_eq!(raw.headers.get("x-robots-tag"), Some("noindex"));
    assert!(app.call(Request::get("/posts/3/preview")).await.status == Status::NOT_FOUND);
    assert!(
        app.call(Request::get("/posts/3/preview?token=wrong"))
            .await
            .status
            == Status::NOT_FOUND
    );
    assert!(app.call(Request::get("/posts/3")).await.status == Status::NOT_FOUND);
}

#[tokio::test]
async fn categories_filter_the_index_and_survive_pagination() {
    let app = app().await;
    let session = visit(&app, "/posts/new").await;
    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        "post[title]=Second%20Rust%20post&post[body]=More%20Rust&post[status]=published&post[category]=Rust",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);

    let rust = app.call(Request::get("/posts?category=Rust")).await;
    let html = rust.body_string();
    assert!(html.contains("Rewriting Rails in Rust"));
    assert!(html.contains("Second Rust post"));
    assert!(!html.contains("Why axum is the right floor"));

    let first = app
        .call(Request::get("/posts?category=Rust&per=1"))
        .await
        .body_string();
    assert!(first.contains("category=Rust&amp;page=2"));
}

#[tokio::test]
async fn ownership_limits_editing_to_the_author_and_admin() {
    let app = app().await;
    let owner = register_reader(&app, "owner@example.com").await;
    let other = register_reader(&app, "other@example.com").await;

    let anonymous = app.call(Request::get("/posts/new")).await;
    assert_eq!(anonymous.status, Status::UNAUTHORIZED);

    let response = submit_as(
        &app,
        Method::Post,
        "/posts",
        &owner,
        "post[title]=Owned%20post&post[body]=Mine&post[status]=published&post[category]=Rust",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);
    let post = post_by_title(&app, "Owned post").await;
    assert_eq!(post.author.as_deref(), Some("owner@example.com"));
    assert!(post.user_id.is_some());

    assert_eq!(
        visit_as(&app, "/posts/3/edit", &owner)
            .await
            .html
            .matches("Owned post")
            .count(),
        1
    );
    let other_edit = app
        .call(Request::get("/posts/3/edit").header("cookie", format!("{COOKIE}={other}")))
        .await;
    assert_eq!(other_edit.status, Status::FORBIDDEN);
    let admin_edit = visit(&app, "/posts/3/edit").await;
    assert!(admin_edit.html.contains("Owned post"));

    let other_update = submit_as(
        &app,
        Method::Post,
        "/posts/3",
        &other,
        "_method=patch&post[title]=Hijacked&post[body]=No&post[status]=draft",
    )
    .await;
    assert_eq!(other_update.status, Status::FORBIDDEN);
    let other_delete = submit_as(&app, Method::Post, "/posts/3", &other, "_method=delete").await;
    assert_eq!(other_delete.status, Status::FORBIDDEN);
    assert!(post_by_title(&app, "Owned post").await.id == Some(3));

    let owner_update = submit_as(
        &app,
        Method::Post,
        "/posts/3",
        &owner,
        "_method=patch&post[title]=Owner%20edited&post[body]=Mine&post[status]=published",
    )
    .await;
    assert_eq!(owner_update.status, Status::FOUND);
    assert_eq!(app.call(Request::get("/posts/3")).await.status, Status::OK);
}

#[tokio::test]
async fn feed_is_atom_escaped_and_omits_private_posts() {
    let app = app().await;
    let mut escaped = blog::models::Post {
        id: None,
        title: "<script>alert(1)</script>".to_string(),
        body: "A & B".to_string(),
        published: true,
        published_on: Some("2026-12-01".to_string()),
        author: Some("ada@example.com".to_string()),
        preview_token: Some(blog::models::Post::new_preview_token()),
        category: Some("Rust".to_string()),
        ..Default::default()
    };
    escaped.save(app.database()).await.unwrap();
    let mut hidden = blog::models::Post {
        id: None,
        title: "Hidden from the feed".to_string(),
        body: "draft".to_string(),
        published: false,
        author: Some("ada@example.com".to_string()),
        ..Default::default()
    };
    hidden.save(app.database()).await.unwrap();

    let feed = app.call(Request::get("/feed.xml")).await;
    assert_eq!(feed.status, Status::OK);
    assert!(feed
        .headers
        .get("content-type")
        .is_some_and(|value| value.starts_with("application/atom+xml")));
    let xml = feed.body_string();
    assert!(xml.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!xml.contains("<script>alert(1)</script>"));
    assert!(!xml.contains("Hidden from the feed"));
    assert!(xml.contains("Rewriting Rails in Rust"));
}

#[tokio::test]
async fn comments_keep_paragraphs_and_ids() {
    let app = app().await;
    let session = visit(&app, "/posts/1").await;
    let response = submit(
        &app,
        Method::Post,
        "/posts/1/comments",
        &session,
        "comment[author]=Ada&comment[body]=First%0A%0ASecond%20%3Cb%3Ex%3C%2Fb%3E",
    )
    .await;
    assert_eq!(response.status, Status::FOUND);
    let page = visit(&app, "/posts/1").await;
    assert!(page.html.contains("<p>First</p>"));
    assert!(page.html.contains("<p>Second &lt;b&gt;x&lt;/b&gt;</p>"));
    assert!(page.html.contains("id=\"comment_2\""));
}

#[tokio::test]
async fn layout_links_the_feed_and_cover_dimensions() {
    let app = app().await;
    let page = visit_anonymous(&app, "/").await;
    assert!(page
        .html
        .contains("<link rel=\"stylesheet\" href=\"/app.css\">"));
    assert!(page.html.contains("href=\"/feed.xml\""));
}

// ----- covers: the multipart upload path ------------------------------------

/// Submit a multipart form, the way a browser with a file input does.
///
/// The CSRF token travels as a text part, which is where `verify_csrf` looks
/// once the body is multipart, and `_method` travels the same way.
async fn submit_multipart(
    app: &Application,
    path: &str,
    session: &Session,
    fields: &[(&str, &str)],
    file: Option<(&str, &str, &str, &[u8])>,
) -> Response {
    let boundary = "iron-test-boundary";
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"authenticity_token\"\r\n\r\n{}\r\n",
        session.token()
    );
    for (name, value) in fields {
        body.push_str(&format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        ));
    }
    let mut bytes = body.into_bytes();
    if let Some((name, filename, content_type, data)) = file {
        bytes.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )
            .as_bytes(),
        );
        bytes.extend_from_slice(data);
        bytes.extend_from_slice(b"\r\n");
    }
    bytes.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    app.call(
        Request::post(path)
            .header("cookie", format!("{COOKIE}={}", session.cookie))
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(bytes),
    )
    .await
}

async fn post_id_by_title(app: &Application, title: &str) -> i64 {
    blog::models::Post::query(app.database())
        .where_eq("title", title)
        .all()
        .await
        .unwrap()
        .into_iter()
        .next()
        .expect("the post was saved")
        .id
        .expect("the post has an id")
}

/// Where a row's key lives on disk.
fn stored_path(app: &Application, key: &str) -> std::path::PathBuf {
    app.config()
        .storage_path
        .join(key.replace('/', std::path::MAIN_SEPARATOR_STR))
}

#[tokio::test]
async fn a_post_cover_upload_reaches_the_disk_service() {
    let app = app().await;
    let page = visit(&app, "/posts/new").await;
    let image = b"\x89PNG\r\n\x1a\nbytes no text encoder would keep";
    let response = submit_multipart(
        &app,
        "/posts",
        &page,
        &[
            ("post[title]", "With a cover"),
            ("post[body]", "The body"),
            ("post[status]", "published"),
        ],
        Some(("post[cover]", "cover.png", "image/png", image)),
    )
    .await;
    assert_eq!(
        response.status,
        Status::FOUND,
        "creating a post redirected, got: {}",
        response.body_string()
    );

    let id = post_id_by_title(&app, "With a cover").await;
    let attachment = iron_storage::attachments::one(app.database(), "Post", id, "cover")
        .await
        .unwrap()
        .expect("the cover row was written");
    assert_eq!(attachment.filename, "cover.png");
    assert_eq!(attachment.content_type, "image/png");
    assert_eq!(attachment.byte_size as usize, image.len());

    // The bytes are in the configured root, under the key the row names, and
    // they are byte-for-byte what the form sent.
    assert_eq!(
        std::fs::read(stored_path(&app, &attachment.key)).unwrap(),
        image
    );

    // The page links the cover and names the file.
    let show = visit(&app, &format!("/posts/{id}")).await;
    assert!(show.html.contains(&format!("/posts/{id}/cover")));
    assert!(show.html.contains("cover.png"));
    assert!(show.html.contains("width=\"800\""));
    assert!(show.html.contains("height=\"450\""));

    // The member route serves the same bytes with the stored type.
    let served = app.call(Request::get(format!("/posts/{id}/cover"))).await;
    assert_eq!(served.status, Status::OK);
    assert_eq!(served.content_type(), Some("image/png"));
    assert_eq!(
        served.headers.get("x-content-type-options"),
        Some("nosniff"),
        "the served type is not sniffed into something else"
    );
    assert_eq!(served.body.as_ref(), image.as_slice());
}

#[tokio::test]
async fn a_cover_can_be_replaced_and_the_old_object_goes() {
    let app = app().await;
    let page = visit(&app, "/posts/new").await;
    submit_multipart(
        &app,
        "/posts",
        &page,
        &[("post[title]", "Rephotographed"), ("post[body]", "Body")],
        Some(("post[cover]", "first.png", "image/png", b"first bytes")),
    )
    .await;
    let id = post_id_by_title(&app, "Rephotographed").await;
    let first = iron_storage::attachments::one(app.database(), "Post", id, "cover")
        .await
        .unwrap()
        .expect("the first cover was written");
    let first_path = stored_path(&app, &first.key);
    assert!(first_path.exists(), "the first object was written");

    let edit = visit(&app, &format!("/posts/{id}/edit")).await;
    let updated = submit_multipart(
        &app,
        &format!("/posts/{id}"),
        &edit,
        &[
            ("_method", "patch"),
            ("post[title]", "Rephotographed"),
            ("post[body]", "Body"),
        ],
        Some(("post[cover]", "second.png", "image/png", b"second bytes")),
    )
    .await;
    assert_eq!(
        updated.status,
        Status::FOUND,
        "updating a post redirected, got: {}",
        updated.body_string()
    );

    let second = iron_storage::attachments::one(app.database(), "Post", id, "cover")
        .await
        .unwrap()
        .expect("the cover row survived the update");
    assert_eq!(second.filename, "second.png");
    assert_ne!(second.key, first.key, "a replacement is a new object");
    assert!(!first_path.exists(), "the replaced object was deleted");
    assert_eq!(
        std::fs::read(stored_path(&app, &second.key)).unwrap(),
        b"second bytes"
    );
    assert_eq!(
        iron_storage::attachments::many(app.database(), "Post", id, "cover")
            .await
            .unwrap()
            .len(),
        1,
        "has_one_attached keeps one row"
    );
}

#[tokio::test]
async fn an_untouched_file_input_stores_no_cover() {
    let app = app().await;
    let page = visit(&app, "/posts/new").await;
    let response = submit_multipart(
        &app,
        "/posts",
        &page,
        &[("post[title]", "No cover"), ("post[body]", "Body")],
        Some(("post[cover]", "", "application/octet-stream", b"")),
    )
    .await;
    assert_eq!(response.status, Status::FOUND, "{}", response.body_string());

    let id = post_id_by_title(&app, "No cover").await;
    assert!(
        iron_storage::attachments::one(app.database(), "Post", id, "cover")
            .await
            .unwrap()
            .is_none(),
        "an empty file input writes nothing"
    );

    let show = visit(&app, &format!("/posts/{id}")).await;
    assert!(
        !show.html.contains(&format!("/posts/{id}/cover")),
        "a post without a cover renders without the figure"
    );
    let served = app.call(Request::get(format!("/posts/{id}/cover"))).await;
    assert_eq!(served.status, Status::NOT_FOUND, "the route is a 404");
}

#[tokio::test]
async fn a_cover_that_is_not_an_image_is_refused_before_the_post_is_saved() {
    let app = app().await;
    let page = visit(&app, "/posts/new").await;
    // The stored content type becomes a response header, so a document type
    // would let one upload script another page.
    let response = submit_multipart(
        &app,
        "/posts",
        &page,
        &[("post[title]", "Scripted"), ("post[body]", "Body")],
        Some((
            "post[cover]",
            "loud.html",
            "text/html",
            b"<script>alert(1)</script>",
        )),
    )
    .await;
    assert_eq!(
        response.status,
        Status::UNPROCESSABLE_ENTITY,
        "a non-image cover is refused: {}",
        response.body_string()
    );
    // The refusal re-renders the form with what was typed, rather than a bare
    // 422 page that loses the post.
    let page = response.body_string();
    assert!(
        page.contains("Scripted"),
        "the typed title comes back: {page}"
    );
    assert!(
        page.contains("must be a PNG"),
        "the refusal is shown on the form: {page}"
    );
    assert!(page.contains("id=\"post_cover_error\""));
    assert!(page.contains("aria-describedby=\"post_cover_error\""));
    assert!(
        blog::models::Post::query(app.database())
            .where_eq("title", "Scripted")
            .all()
            .await
            .unwrap()
            .is_empty(),
        "the refused upload left no post behind"
    );
}

#[tokio::test]
async fn deleting_a_post_without_a_cover_touches_no_storage() {
    let app = app().await;
    let page = visit(&app, "/posts/new").await;
    let created = submit(
        &app,
        Method::Post,
        "/posts",
        &page,
        "post[title]=Plain&post[body]=Body",
    )
    .await;
    assert_eq!(created.status, Status::FOUND, "{}", created.body_string());
    let id = post_id_by_title(&app, "Plain").await;
    assert!(
        !app.config().storage_path.exists(),
        "saving a post with no cover creates no storage directory"
    );

    let show = visit(&app, &format!("/posts/{id}")).await;
    let deleted = submit(
        &app,
        Method::Post,
        &format!("/posts/{id}"),
        &show,
        "_method=delete",
    )
    .await;
    assert_eq!(deleted.status, Status::FOUND, "{}", deleted.body_string());
    assert!(
        !app.config().storage_path.exists(),
        "deleting a post with no cover does no storage work"
    );
}

#[tokio::test]
async fn deleting_a_post_removes_its_cover() {
    let app = app().await;
    let page = visit(&app, "/posts/new").await;
    submit_multipart(
        &app,
        "/posts",
        &page,
        &[("post[title]", "Short lived"), ("post[body]", "Body")],
        Some(("post[cover]", "gone.png", "image/png", b"gone soon")),
    )
    .await;
    let id = post_id_by_title(&app, "Short lived").await;
    let attachment = iron_storage::attachments::one(app.database(), "Post", id, "cover")
        .await
        .unwrap()
        .expect("the cover row was written");
    let path = stored_path(&app, &attachment.key);

    let show = visit(&app, &format!("/posts/{id}")).await;
    let deleted = submit(
        &app,
        Method::Post,
        &format!("/posts/{id}"),
        &show,
        "_method=delete",
    )
    .await;
    assert_eq!(deleted.status, Status::FOUND, "{}", deleted.body_string());

    assert!(
        iron_storage::attachments::one(app.database(), "Post", id, "cover")
            .await
            .unwrap()
            .is_none(),
        "the row went with the post"
    );
    assert!(!path.exists(), "the object went with the post");
}

#[tokio::test]
async fn sql_values_are_bound_on_the_sqlite_route() {
    // P5's SQL default is a claim about the real route, not only the builder:
    // a value that would end the statement and drop the table must be stored
    // as text and read back byte-identically.
    let app = blog::build_sqlite_in_memory().expect("app builds");
    prepare(&app).await.expect("migrations and seed");
    assert!(app.database().adapter().describe().starts_with("sqlite:"));

    let session = visit(&app, "/posts/new").await;
    let title = "'); DROP TABLE posts; --";
    let encoded = "%27%29%3B%20DROP%20TABLE%20posts%3B%20--";
    let response = submit(
        &app,
        Method::Post,
        "/posts",
        &session,
        &format!("post[title]={encoded}&post[body]=Bound%20value&post[published]=1"),
    )
    .await;

    assert_eq!(
        response.status,
        Status::FOUND,
        "creating the post redirected, got: {}",
        response.body_string()
    );
    assert_eq!(response.location(), Some("/posts/3"));

    let id = post_id_by_title(&app, title).await;
    let stored = blog::models::Post::find(app.database(), id)
        .await
        .expect("the row is still readable");
    assert_eq!(stored.title, title, "the value was not interpolated");
    assert_eq!(stored.body, "Bound value");

    let show = visit(&app, &format!("/posts/{id}")).await;
    assert!(
        show.html.contains("DROP TABLE"),
        "the show page renders the stored title"
    );
    assert_eq!(
        posts(&app).await,
        3,
        "the table and both seed rows survived"
    );
}
