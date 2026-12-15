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
