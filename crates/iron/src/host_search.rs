//! Iron access to the host's search index.

use std::sync::Arc;

use iron_search::MemorySearch;

use crate::Context;

impl Context {
    /// The search index shared by requests and the host.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn indexed(context: &Context) -> usize {
    ///     context.search().len()
    /// }
    /// ```
    pub fn search(&self) -> &Arc<MemorySearch> {
        &self.state().host.search
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use iron_search::{Document, SearchAdapter, SearchQuery};

    use crate::application::Application;
    use crate::config::{Config, Environment};
    use crate::controller::{Context, Controller};
    use crate::http::{Request, Response, Status};
    use crate::{Error, Result};

    struct IndexSearch {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for IndexSearch {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            let document = Document::new("post-1")
                .unwrap()
                .with_field("title", "Rust web applications")
                .unwrap();
            self.ctx
                .search()
                .index(document)
                .map_err(|error| Error::internal(error.to_string()))?;
            let results = self
                .ctx
                .search()
                .search(&SearchQuery::new().matching("rust"))
                .map_err(|error| Error::internal(error.to_string()))?;
            Ok(Response::text(results.total.to_string()))
        }
    }

    #[tokio::test]
    async fn a_request_indexes_and_searches_the_host_store() {
        let config = Config::new("search-host")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.post::<IndexSearch>("/search", "create");

        let response = app.call(Request::post("/search")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "1");
        assert_eq!(app.search().len(), 1);
        assert_eq!(app.services().host.search.len(), 1);
    }
}
