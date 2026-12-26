//! A2-09: the metrics seam records real router responses.
//!
//! One sample is recorded at the router edge for each completed response:
//! controller routes keep their iron `:id` pattern, mounted routers use their
//! matched pattern, method mismatches are still counted, and the fallback is
//! recorded as `unmatched`.

use std::sync::Arc;
use std::time::Duration;

use iron::config::Environment;
use iron::metrics::{MemoryRecorder, UNMATCHED_ROUTE};
use iron::prelude::*;

struct Posts {
    ctx: Context,
}

#[iron::controller]
impl Posts {
    async fn show(&mut self) -> Result<Response> {
        let _ = &self.ctx;
        tokio::time::sleep(Duration::from_millis(5)).await;
        Ok(Response::text("post"))
    }
}

#[tokio::test]
async fn a_real_router_records_controller_mounted_fallback_and_405_samples() {
    let recorder = Arc::new(MemoryRecorder::new());
    let config = Config::new("metrics-test")
        .with_environment(Environment::Test)
        .without_csrf();
    let mut app = Application::with_config(config).unwrap();
    app.set_metrics_recorder(recorder.clone());
    app.routes().get::<Posts>("/posts/:id", "show");
    app.mount_health();

    let post = app.call(Request::get("/posts/42")).await;
    assert_eq!(post.status, Status::OK);
    let health = app.call(Request::get("/health")).await;
    assert_eq!(health.status, Status::OK);
    let missing = app.call(Request::get("/missing")).await;
    assert_eq!(missing.status, Status::NOT_FOUND);
    let wrong_method = app.call(Request::delete("/posts/42")).await;
    assert_eq!(wrong_method.status, Status::METHOD_NOT_ALLOWED);

    let samples = recorder.samples();
    assert_eq!(samples.len(), 4, "one sample per response: {samples:?}");

    assert_eq!(samples[0].method, Method::Get);
    assert_eq!(samples[0].route, "/posts/:id");
    assert_eq!(samples[0].status, 200);
    assert!(
        samples[0].duration >= Duration::from_millis(4),
        "the slow controller duration is measured: {:?}",
        samples[0].duration
    );

    assert_eq!(samples[1].method, Method::Get);
    assert_eq!(samples[1].route, "/health");
    assert_eq!(samples[1].status, 200);
    assert!(samples[1].duration < Duration::from_secs(1));

    assert_eq!(samples[2].method, Method::Get);
    assert_eq!(samples[2].route, UNMATCHED_ROUTE);
    assert_eq!(samples[2].status, 404);

    assert_eq!(samples[3].method, Method::Delete);
    assert_eq!(samples[3].route, "/posts/:id");
    assert_eq!(samples[3].status, 405);
}
