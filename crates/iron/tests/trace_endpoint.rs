//! V-03: the development trace endpoint serves the ring buffer, clears it,
//! and stays dark outside development and for non-loopback peers.

use iron::prelude::*;

struct Home {
    ctx: Context,
}

#[iron::controller]
impl Home {
    async fn index(&mut self) -> Result<Response> {
        let _ = &self.ctx;
        Ok(Response::text("ok"))
    }
}

fn app(environment: Environment) -> Application {
    let config = Config::new("trace-endpoint-test")
        .with_environment(environment)
        .without_csrf();
    let mut app = Application::with_config(config).unwrap();
    app.root::<Home>("index");
    app
}

fn parse_trace(response: &Response) -> iron_trace::Trace {
    assert_eq!(response.status, Status::OK);
    assert_eq!(
        response.headers.get("content-type"),
        Some("application/json")
    );
    iron_trace::Trace::from_json(&response.body_string()).expect("the endpoint returns one trace")
}

#[tokio::test]
async fn dev_endpoint_returns_last_trace_filters_and_clears() -> Result<()> {
    let app = app(Environment::Development);

    let first = app
        .call(Request::get("/").header("x-request-id", "req-one"))
        .await;
    assert_eq!(first.status, Status::OK);
    let second = app
        .call(Request::get("/").header("x-request-id", "req-two"))
        .await;
    assert_eq!(second.status, Status::OK);

    let latest = app.call(Request::get("/_iron/trace")).await;
    let trace = parse_trace(&latest);
    trace.validate().expect("the served trace follows schema 1");
    assert_eq!(trace.request_id, "req-two");
    assert_eq!(trace.method, "GET");
    assert_eq!(trace.path, "/");
    assert_eq!(trace.status, 200);

    let selected = app
        .call(Request::get("/_iron/trace?request_id=req-one"))
        .await;
    let trace = parse_trace(&selected);
    assert_eq!(trace.request_id, "req-one");

    let missing = app
        .call(Request::get("/_iron/trace?request_id=req-none"))
        .await;
    assert_eq!(missing.status, Status::NOT_FOUND);

    let cleared = app.call(Request::delete("/_iron/trace")).await;
    assert_eq!(cleared.status, Status::NO_CONTENT);
    let after_clear = app.call(Request::get("/_iron/trace")).await;
    assert_eq!(after_clear.status, Status::NOT_FOUND);

    // Reading and clearing the endpoint never adds a trace of its own.
    assert!(app.trace_buffer().is_empty());
    Ok(())
}

#[tokio::test]
async fn dev_endpoint_returns_404_when_no_trace_exists() -> Result<()> {
    let app = app(Environment::Development);
    let response = app.call(Request::get("/_iron/trace")).await;
    assert_eq!(response.status, Status::NOT_FOUND);
    let cleared = app.call(Request::delete("/_iron/trace")).await;
    assert_eq!(cleared.status, Status::NO_CONTENT);
    Ok(())
}

#[tokio::test]
async fn production_endpoint_is_404_even_with_buffered_traces() {
    let app = app(Environment::Production);
    let mut trace = iron_trace::Trace::new("req-prod", "GET", "/", "2026-12-15T00:00:00.000Z");
    trace.finish(200, 0.0);
    app.trace_buffer().push(trace);

    let response = app.call(Request::get("/_iron/trace")).await;
    assert_eq!(response.status, Status::NOT_FOUND);
    let deleted = app.call(Request::delete("/_iron/trace")).await;
    assert_eq!(deleted.status, Status::NOT_FOUND);
    assert_eq!(
        app.trace_buffer().len(),
        1,
        "production must not serve or clear the buffer"
    );
}

#[tokio::test]
async fn non_loopback_peers_cannot_read_or_clear_traces() -> Result<()> {
    let app = app(Environment::Development);
    let response = app
        .call(Request::get("/").header("x-request-id", "req-local"))
        .await;
    assert_eq!(response.status, Status::OK);

    let mut remote = Request::get("/_iron/trace");
    remote.remote_addr = Some("203.0.113.10".to_string());
    let response = app.call(remote).await;
    assert_eq!(response.status, Status::NOT_FOUND);

    let mut remote_clear = Request::delete("/_iron/trace");
    remote_clear.remote_addr = Some("203.0.113.10".to_string());
    let response = app.call(remote_clear).await;
    assert_eq!(response.status, Status::NOT_FOUND);
    assert_eq!(
        app.trace_buffer().len(),
        1,
        "a remote DELETE must not clear traces"
    );

    let mut loopback = Request::get("/_iron/trace");
    loopback.remote_addr = Some("127.0.0.1".to_string());
    let trace = parse_trace(&app.call(loopback).await);
    assert_eq!(trace.request_id, "req-local");

    let mut loopback_v6 = Request::get("/_iron/trace");
    loopback_v6.remote_addr = Some("::1".to_string());
    assert_eq!(app.call(loopback_v6).await.status, Status::OK);
    Ok(())
}
