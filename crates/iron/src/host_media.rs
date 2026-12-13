//! Iron access to the host's media store.

use std::sync::Arc;

use iron_media::MemoryMediaStore;

use crate::Context;

impl Context {
    /// The media store shared by requests and the host.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn uploaded(context: &Context) -> usize {
    ///     iron_media::MediaStore::len(context.media().as_ref())
    /// }
    /// ```
    pub fn media(&self) -> &Arc<MemoryMediaStore> {
        &self.state().host.media
    }
}

#[cfg(test)]
mod tests {
    use iron_media::{Media, MediaStore, UploadPolicy};

    use crate::config::Environment;
    use crate::http::Status;
    use crate::prelude::*;

    struct Uploads {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Uploads {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            let bytes = b"hello media";
            let media = Media::new(
                &UploadPolicy::default(),
                "hello.txt",
                "text/plain",
                bytes.len() as u64,
            )
            .map_err(|error| Error::internal(error.to_string()))?;
            self.ctx
                .media()
                .put(&media, bytes)
                .map_err(|error| Error::internal(error.to_string()))?;
            let stored = self
                .ctx
                .media()
                .get(media.key())
                .map_err(|error| Error::internal(error.to_string()))?
                .ok_or_else(|| Error::internal("media not stored"))?;
            Ok(Response::text(stored.len().to_string()))
        }
    }

    #[tokio::test]
    async fn a_request_stores_media_in_the_host_store() {
        let config = Config::new("media-host")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.post::<Uploads>("/uploads", "create");

        let response = app.call(Request::post("/uploads")).await;
        assert_eq!(response.status, Status::OK);
        assert_eq!(response.body_string(), "11");
        assert_eq!(MediaStore::len(app.media().as_ref()), 1);
        assert_eq!(MediaStore::len(app.services().host.media.as_ref()), 1);
    }
}
