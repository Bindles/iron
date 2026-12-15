//! V-02: one request produces one valid trace.
//!
//! The trace carries the matched route, each installed middleware layer, the
//! controller, one event per query, the render and the response. Development
//! collects it; production does not.

use iron::cors::Cors;
use iron::orm::{Database, Model};
use iron::prelude::*;
use iron_trace::Phase;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Post {
    id: Option<i64>,
    title: String,
}

struct Posts {
    ctx: Context,
}

#[iron::controller]
impl Posts {
    async fn index(&mut self) -> Result<Response> {
        let posts = Post::query(self.ctx.db()).all().await?;
        self.ctx.assign("title", serde_json::json!("Posts"));
        self.ctx.assign("count", serde_json::json!(posts.len()));
        self.ctx.render()
    }
}

struct Failing {
    ctx: Context,
}

#[iron::controller]
impl Failing {
    async fn index(&mut self) -> Result<Response> {
        let _ = &self.ctx;
        Err(Error::internal("trace failure"))
    }
}

fn views_fixture(label: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "iron-trace-{label}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(root.join("posts")).unwrap();
    std::fs::write(
        root.join("posts/index.html.erb"),
        "<h1><%= @title %></h1><p><%= @count %> posts</p>",
    )
    .unwrap();
    root
}

fn development_app(views: &std::path::Path) -> Application {
    let config = Config::new("trace-test")
        .with_environment(Environment::Development)
        .with_views(views)
        .without_csrf()
        .with_layout(None);
    let mut app = Application::with_config(config).unwrap();
    app.routes().root::<Posts>("index");
    app.routes().get_named::<Failing>("/fail", "index", "fail");
    app.cors(Cors::new().allow_origin("https://app.test"))
        .unwrap();
    app
}

#[tokio::test]
async fn a_development_request_records_one_valid_trace() -> Result<()> {
    for (label, db) in [
        ("memory", Database::memory()),
        ("sqlite", Database::sqlite_memory()?),
    ] {
        Post {
            id: None,
            title: "Hello".to_string(),
        }
        .create(&db)
        .await?;
        let views = views_fixture(label);
        let mut app = development_app(&views);
        app.set_database(db);

        let response = app
            .call(
                Request::get("/")
                    .header("x-request-id", "req-trace-1")
                    .header("origin", "https://app.test"),
            )
            .await;
        assert_eq!(response.status, Status::OK);

        let trace = app
            .last_trace()
            .expect("a trace is collected in development");
        trace.validate().expect("the trace follows schema 1");
        assert_eq!(trace.request_id, "req-trace-1");
        assert_eq!(trace.method, "GET");
        assert_eq!(trace.path, "/");
        assert_eq!(trace.route.as_deref(), Some("/"));
        assert_eq!(trace.status, 200);
        assert!(trace.total_ms >= 0.0);

        let phases: Vec<Phase> = trace.events.iter().map(|event| event.phase).collect();
        for phase in [
            Phase::Route,
            Phase::Middleware,
            Phase::Controller,
            Phase::Query,
            Phase::Render,
            Phase::Response,
        ] {
            assert!(
                phases.contains(&phase),
                "{label}: missing {phase:?} in {trace:#?}"
            );
        }

        let query = trace
            .events
            .iter()
            .find(|event| event.phase == Phase::Query)
            .expect("one query event");
        assert_eq!(query.name, "select posts");
        assert_eq!(
            query.data.get("rows"),
            Some(&serde_json::json!(1)),
            "{label}: the query reports its row count"
        );
        assert!(
            query.parent.is_some(),
            "the query nests under the controller"
        );

        let render = trace
            .events
            .iter()
            .find(|event| event.phase == Phase::Render)
            .expect("one render event");
        assert!(
            render.name.contains("posts/index"),
            "{label}: render names the template, got {}",
            render.name
        );
        assert!(
            render.parent.is_some(),
            "the render nests under the controller"
        );

        let controller = trace
            .events
            .iter()
            .find(|event| event.phase == Phase::Controller)
            .expect("one controller event");
        assert!(
            controller.name.contains("index"),
            "{label}: controller names the action, got {}",
            controller.name
        );

        let response_event = trace
            .events
            .iter()
            .find(|event| event.phase == Phase::Response)
            .expect("one response event");
        assert_eq!(
            response_event.data.get("bytes"),
            Some(&serde_json::json!(response.body.len())),
            "{label}: the response event reports the body size"
        );

        assert_eq!(
            app.trace_buffer()
                .by_request_id("req-trace-1")
                .map(|trace| trace.request_id),
            Some("req-trace-1".to_string())
        );

        // A request without a header gets its own generated id.
        let second = app.call(Request::get("/")).await;
        assert_eq!(second.status, Status::OK);
        let latest = app.last_trace().expect("a second trace");
        assert!(latest.validate().is_ok());
        assert!(!latest.request_id.is_empty());
        assert_ne!(latest.request_id, "req-trace-1");

        let _ = std::fs::remove_dir_all(&views);
    }
    Ok(())
}

#[tokio::test]
async fn production_requests_do_not_collect_traces() -> Result<()> {
    let views = views_fixture("production");
    let config = Config::new("trace-production")
        .with_environment(Environment::Production)
        .with_views(&views)
        .without_csrf()
        .with_layout(None);
    let mut app = Application::with_config(config).unwrap();
    let db = Database::memory();
    Post {
        id: None,
        title: "Hello".to_string(),
    }
    .create(&db)
    .await?;
    app.set_database(db);
    app.routes().root::<Posts>("index");

    let response = app.call(Request::get("/")).await;
    assert_eq!(response.status, Status::OK);
    assert!(app.last_trace().is_none(), "production is off by default");
    assert!(app.trace_buffer().is_empty());

    let _ = std::fs::remove_dir_all(&views);
    Ok(())
}

#[tokio::test]
async fn a_failed_action_still_records_a_trace() -> Result<()> {
    let views = views_fixture("failure");
    let mut app = development_app(&views);
    app.set_database(Database::memory());

    let response = app.call(Request::get("/fail")).await;
    assert_eq!(response.status, Status::INTERNAL_SERVER_ERROR);
    let trace = app
        .last_trace()
        .expect("a failed request still has a trace");
    trace.validate().expect("the failed trace follows schema 1");
    assert_eq!(trace.status, 500);
    assert!(
        trace
            .events
            .iter()
            .any(|event| event.phase == Phase::Controller && event.name == "error"),
        "the failure is a controller event named error: {trace:#?}"
    );

    let _ = std::fs::remove_dir_all(&views);
    Ok(())
}

#[tokio::test]
async fn an_unmatched_request_gets_a_fallback_trace() -> Result<()> {
    let views = views_fixture("fallback");
    let mut app = development_app(&views);
    app.set_database(Database::memory());

    let response = app
        .call(Request::get("/missing").header("x-request-id", "req-fallback"))
        .await;
    assert_eq!(response.status, Status::NOT_FOUND);
    let trace = app.last_trace().expect("the fallback is traced");
    trace
        .validate()
        .expect("the fallback trace follows schema 1");
    assert_eq!(trace.request_id, "req-fallback");
    assert_eq!(trace.route, None);
    assert_eq!(trace.status, 404);
    assert!(trace
        .events
        .iter()
        .any(|event| event.phase == Phase::Response));

    let _ = std::fs::remove_dir_all(&views);
    Ok(())
}
