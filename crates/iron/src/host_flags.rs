//! Iron access to the host's feature flags.
//!
//! A controller reads a flag with [`Context::flags`] and evaluates it for a
//! subject. The store is the same one returned by
//! [`crate::Application::flags`], so a hot reload keeps its definitions.

use std::sync::{Arc, RwLock};

use iron_flags::MemoryFlags;

use crate::Context;

impl Context {
    /// The flag provider shared by requests and the host.
    ///
    /// Take a read lock to evaluate a flag:
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron_flags::FlagProvider;
    ///
    /// fn enabled(context: &Context) -> bool {
    ///     context
    ///         .flags()
    ///         .read()
    ///         .unwrap()
    ///         .evaluate("beta", "user-1")
    ///         .enabled()
    /// }
    /// ```
    pub fn flags(&self) -> &Arc<RwLock<MemoryFlags>> {
        &self.state().host.flags
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use iron_flags::{Flag, FlagProvider};

    use crate::http::Status;
    use crate::prelude::*;

    struct Feature {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Feature {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            let enabled = self
                .ctx
                .flags()
                .read()
                .unwrap()
                .evaluate("beta", "user-1")
                .enabled();
            Ok(Response::text(if enabled { "on" } else { "off" }))
        }
    }

    #[tokio::test]
    async fn a_request_reads_the_host_flag_store() {
        let mut app = Application::new("flags-host");
        app.get::<Feature>("/feature", "index");

        // The flag changes after the router exists; the request must see it.
        let off = app.call(Request::get("/feature")).await;
        assert_eq!(off.status, Status::OK);
        assert_eq!(off.body_string(), "off");

        app.flags().write().unwrap().insert(
            Flag::new("beta")
                .unwrap()
                .with_enabled(true)
                .with_percentage(100)
                .unwrap(),
        );
        let response = app.call(Request::get("/feature")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "on");

        let services = app.services();
        assert!(services
            .host
            .flags
            .read()
            .unwrap()
            .evaluate("beta", "user-1")
            .enabled());
    }
}
