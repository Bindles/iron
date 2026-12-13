//! Iron access to the host's slug history.
//!
//! A controller records an old-to-current slug with
//! [`Context::slug_history`], and a later request resolves it to a redirect.
//! The history is the same one returned by [`crate::Application::slug_history`],
//! so a hot reload keeps it.

use std::sync::{Arc, RwLock};

use iron_slug::SlugHistory;

use crate::Context;

impl Context {
    /// The slug history shared by requests and the host.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn old_targets(context: &Context) -> usize {
    ///     context.slug_history().read().unwrap().len()
    /// }
    /// ```
    pub fn slug_history(&self) -> &Arc<RwLock<SlugHistory>> {
        &self.state().host.slug
    }

    /// Record that `old` now points to `current`.
    ///
    /// A redirect that closes a cycle is a 409; any other invalid slug text is
    /// a 400.
    pub fn record_slug_redirect(&self, old: &str, current: &str) -> crate::Result<()> {
        let mut history = self
            .slug_history()
            .write()
            .map_err(|_| crate::Error::internal("slug history lock is poisoned"))?;
        history.record(old, current).map_err(|error| match error {
            iron_slug::Error::Cycle => crate::Error::conflict("slug redirect would create a cycle"),
            _ => crate::Error::bad_request(error.to_string()),
        })
    }

    /// The current slug for an old slug, following redirect chains.
    pub fn resolve_slug(&self, old: &str) -> Option<String> {
        let history = self.slug_history().read().ok()?;
        history.target_of(old).map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;

    use crate::config::Environment;
    use crate::http::Status;
    use crate::prelude::*;

    struct RecordRedirect {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for RecordRedirect {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            self.ctx.record_slug_redirect("old-post", "new-post")?;
            Ok(Response::text("recorded"))
        }
    }

    struct BadSlug {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for BadSlug {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            self.ctx.record_slug_redirect("Old", "new")?;
            Ok(Response::text("unreachable"))
        }
    }

    struct CycleSlug {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for CycleSlug {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            self.ctx.record_slug_redirect("a", "b")?;
            self.ctx.record_slug_redirect("b", "a")?;
            Ok(Response::text("unreachable"))
        }
    }

    struct ResolveRedirect {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for ResolveRedirect {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            Ok(Response::text(
                self.ctx
                    .resolve_slug("old-post")
                    .unwrap_or_else(|| "none".into()),
            ))
        }
    }

    #[tokio::test]
    async fn a_request_records_and_resolves_a_slug_redirect() {
        let config = Config::new("slug-host")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.post::<RecordRedirect>("/old", "create");
        app.get::<ResolveRedirect>("/old", "index");
        app.post::<BadSlug>("/bad", "create");
        app.post::<CycleSlug>("/cycle", "create");

        let recorded = app.call(Request::post("/old")).await;
        assert_eq!(recorded.status, Status::OK);
        assert_eq!(recorded.body_string(), "recorded");

        let resolved = app.call(Request::get("/old")).await;
        assert_eq!(resolved.status, Status::OK);
        assert_eq!(resolved.body_string(), "new-post");

        let bad = app.call(Request::post("/bad")).await;
        assert_eq!(bad.status, Status::BAD_REQUEST);

        let cycle = app.call(Request::post("/cycle")).await;
        assert_eq!(cycle.status, Status::CONFLICT);

        let target = {
            let history = app.slug_history().read().unwrap();
            history.target_of("old-post").map(str::to_string)
        };
        assert_eq!(target.as_deref(), Some("new-post"));

        let mut next = Application::from_services(app.services());
        next.post::<RecordRedirect>("/old", "create");
        next.get::<ResolveRedirect>("/old", "index");
        let after_reload = next.call(Request::get("/old")).await;
        assert_eq!(after_reload.body_string(), "new-post");
    }
}
