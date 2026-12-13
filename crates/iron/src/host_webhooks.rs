//! Iron access to the host's outbound webhook log.

use std::sync::Arc;

use iron_webhooks::InMemoryDeliveryLog;

use crate::Context;

impl Context {
    /// The delivery log shared by requests and the host.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn queued(context: &Context) -> usize {
    ///     context.webhooks().len()
    /// }
    /// ```
    pub fn webhooks(&self) -> &Arc<InMemoryDeliveryLog> {
        &self.state().host.webhooks
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use iron_webhooks::{Endpoint, Event, Secret};

    use crate::config::{Config, Environment};
    use crate::controller::Controller;
    use crate::http::{Request, Status};
    use crate::{Application, Context, Error, Response, Result};

    struct HookController {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for HookController {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            let endpoint = Endpoint::new(
                "ep_1",
                "https://example.test/hook",
                Secret::new("s3cret").unwrap(),
            )
            .unwrap();
            let event = Event::new("evt_1", "post.created", b"{}".to_vec(), 1_000).unwrap();
            self.ctx
                .webhooks()
                .enqueue(&event, &endpoint, 1_000)
                .map_err(|error| Error::internal(error.to_string()))?;
            Ok(Response::text("queued"))
        }
    }

    #[tokio::test]
    async fn a_request_enqueues_a_webhook_delivery() {
        let config = Config::new("webhooks-host")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.post::<HookController>("/hooks", "create");

        let response = app.call(Request::post("/hooks")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "queued");

        assert_eq!(app.webhooks().len(), 1);
        let deliveries = app.webhooks().list();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].event_id, "evt_1");
        assert_eq!(deliveries[0].endpoint_id, "ep_1");
    }
}
