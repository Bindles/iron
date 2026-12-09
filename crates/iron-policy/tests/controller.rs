//! A policy denial through the real controller pipeline, not just `authorize`.

use iron::prelude::*;
use iron_policy::{authorize, Action, Policy};

struct Deny;
struct Allow;

impl Policy for Deny {
    type Resource = ();

    fn authorize(&self, _: Action, _: &()) -> bool {
        false
    }
}

impl Policy for Allow {
    type Resource = ();

    fn authorize(&self, _: Action, _: &()) -> bool {
        true
    }
}

struct Guarded {
    ctx: Context,
}

#[async_trait]
impl Controller for Guarded {
    iron::controller_context!();

    async fn show(&mut self) -> Result<Response> {
        authorize(&Deny, Action::Show, &())?;
        Ok(Response::text("unreachable"))
    }

    async fn index(&mut self) -> Result<Response> {
        authorize(&Allow, Action::Index, &())?;
        Ok(Response::text("allowed"))
    }
}

#[tokio::test]
async fn a_denial_becomes_a_403_through_the_pipeline() {
    let mut app = Application::new("policy-controller-test");
    app.routes().get::<Guarded>("/guarded", "show");
    app.routes().get::<Guarded>("/open", "index");

    let denied = app.call(Request::get("/guarded")).await;
    assert_eq!(denied.status, Status::FORBIDDEN);
    assert!(denied.body_string().contains("not authorized to show"));

    let allowed = app.call(Request::get("/open")).await;
    assert_eq!(allowed.status, Status::OK);
    assert_eq!(allowed.body_string(), "allowed");
}
