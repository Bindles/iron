//! A minimal iron worker for the shared hot-reload test kit.
//!
//! The host owns the listener and reloads the router. The worker builds an
//! `iron::Application`, compiles its route table to an Axum router and exports
//! that router through `hotreload-axum`.

use iron::prelude::*;
use iron::Application;

struct Home {
    ctx: Context,
}

#[async_trait]
impl Controller for Home {
    iron::controller_context!();

    async fn index(&mut self) -> Result<Response> {
        Ok(Response::text("iron guest is alive"))
    }
}

fn app() -> axum::Router {
    let mut app = Application::new("iron-guest");
    app.get::<Home>("/health", "index");
    app.build_router()
}

hotreload_axum::export!(app());
