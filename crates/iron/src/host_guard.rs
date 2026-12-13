//! Iron access to rate limits and idempotency records.
//!
//! The `iron-guard` core makes the decisions. This module carries one host
//! limiter and one idempotency store, and lets a controller use them on the
//! request path. Automatic router middleware is a later step; the helpers
//! here keep the clock explicit and the replay stable.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use iron_guard::{
    Begin, Decision, Error as GuardError, IdempotencyStore, Limit, RateLimiter, StoredResponse,
};

use crate::Context;

/// The host-wide rate limiter and idempotency store.
pub struct GuardState {
    limiter: RateLimiter,
    idempotency: IdempotencyStore,
}

impl fmt::Debug for GuardState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GuardState")
            .field("limit", &self.limiter.limit())
            .finish_non_exhaustive()
    }
}

impl GuardState {
    /// Build the host guard with one limit and one idempotency time to live.
    ///
    /// # Errors
    ///
    /// Returns an `iron-guard` error when the limit or the time to live is
    /// outside its range.
    pub fn new(limit: Limit, ttl: Duration) -> Result<Self, GuardError> {
        Ok(GuardState {
            limiter: RateLimiter::new(limit),
            idempotency: IdempotencyStore::new(ttl)?,
        })
    }

    /// The rate limiter.
    pub fn limiter(&self) -> &RateLimiter {
        &self.limiter
    }

    /// The idempotency store.
    pub fn idempotency(&self) -> &IdempotencyStore {
        &self.idempotency
    }

    /// Check one rate-limit key at `now`.
    pub fn check(&self, key: &str, now: std::time::Instant) -> Result<Decision, GuardError> {
        self.limiter.check(key, now)
    }

    /// Begin one idempotent request at `now`.
    pub fn begin(&self, key: &str, now: std::time::Instant) -> Result<Begin, GuardError> {
        self.idempotency.begin(key, now)
    }

    /// Store the completed response for a key.
    pub fn complete(
        &self,
        key: &str,
        now: std::time::Instant,
        response: StoredResponse,
    ) -> Result<(), GuardError> {
        self.idempotency.complete(key, now, response)
    }

    /// Release a key whose work failed, so a retry can begin.
    pub fn fail(&self, key: &str) -> Result<(), GuardError> {
        self.idempotency.fail(key)
    }
}

impl Default for GuardState {
    fn default() -> Self {
        GuardState {
            limiter: RateLimiter::new(
                Limit::per_second(60).expect("60 requests per second is a valid limit"),
            ),
            idempotency: IdempotencyStore::new(Duration::from_secs(3_600))
                .expect("one hour is a valid idempotency time to live"),
        }
    }
}

impl Context {
    /// The guard shared by requests and the host.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn limit(context: &Context) -> u32 {
    ///     context.guard().limiter().limit().capacity()
    /// }
    /// ```
    pub fn guard(&self) -> &Arc<GuardState> {
        &self.state().host.guard
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use iron_guard::{Begin, Decision, Limit, StoredResponse};

    use super::GuardState;
    use crate::http::Status;
    use crate::prelude::*;

    struct Limited {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Limited {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            match self.ctx.guard().check("client", Instant::now()) {
                Ok(Decision::Allow { .. }) => Ok(Response::text("allowed")),
                Ok(Decision::Deny { retry_after }) => {
                    let mut response = Response::text("denied");
                    response.status = Status::TOO_MANY_REQUESTS;
                    let seconds = retry_after.as_millis().div_ceil(1_000).max(1);
                    Ok(response.with_header("retry-after", seconds.to_string()))
                }
                Err(error) => Err(Error::internal(error.to_string())),
            }
        }
    }

    struct Idempotent {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for Idempotent {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            let key = self
                .ctx
                .header("idempotency-key")
                .ok_or_else(|| Error::bad_request("the idempotency-key header is required"))?;
            match self.ctx.guard().begin(key, Instant::now()) {
                Ok(Begin::New) => {
                    self.ctx
                        .guard()
                        .complete(
                            key,
                            Instant::now(),
                            StoredResponse {
                                status: 201,
                                headers: vec![("x-replay".into(), "yes".into())],
                                body: b"created".to_vec(),
                            },
                        )
                        .map_err(|error| Error::internal(error.to_string()))?;
                    Ok(Response::text("new"))
                }
                Ok(Begin::Replay(stored)) => {
                    let mut response =
                        Response::text(String::from_utf8_lossy(&stored.body).into_owned());
                    response.status =
                        Status::from_u16(stored.status).unwrap_or(Status::INTERNAL_SERVER_ERROR);
                    for (name, value) in &stored.headers {
                        response = response.with_header(name.as_str(), value.as_str());
                    }
                    Ok(response)
                }
                Ok(Begin::InFlight) => Err(Error::conflict("the request is still in flight")),
                Err(error) => Err(Error::internal(error.to_string())),
            }
        }
    }

    #[tokio::test]
    async fn rate_limits_return_retry_after_and_idempotency_replays() {
        let config = Config::new("guard-host")
            .with_environment(crate::config::Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.set_guard(
            GuardState::new(Limit::new(1, 1e-9).unwrap(), Duration::from_secs(3_600)).unwrap(),
        );
        app.get::<Limited>("/limited", "index");
        app.post::<Idempotent>("/idempotent", "create");

        let first = app.call(Request::get("/limited")).await;
        assert_eq!(first.status, Status::OK);
        assert_eq!(first.body_string(), "allowed");

        let second = app.call(Request::get("/limited")).await;
        assert_eq!(second.status, Status::TOO_MANY_REQUESTS);
        let retry_after = second
            .headers
            .get("retry-after")
            .expect("a denied request has a retry-after hint");
        assert!(retry_after.parse::<u64>().unwrap() >= 1);

        let first = app
            .call(Request::post("/idempotent").header("idempotency-key", "key-1"))
            .await;
        assert_eq!(first.status, Status::OK);
        assert_eq!(first.body_string(), "new");

        let replay = app
            .call(Request::post("/idempotent").header("idempotency-key", "key-1"))
            .await;
        assert_eq!(replay.status, Status::CREATED);
        assert_eq!(replay.body_string(), "created");
        assert_eq!(replay.headers.get("x-replay"), Some("yes"));

        let keyless = app.call(Request::post("/idempotent")).await;
        assert_eq!(keyless.status, Status::BAD_REQUEST);
    }
}
