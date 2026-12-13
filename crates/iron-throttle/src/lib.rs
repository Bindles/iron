//! Laravel's `RateLimiter` and Rails' `rate_limit`, in Rust: a key, a limit,
//! a window, and a counter kept in an [`iron_cache`] store.
//!
//! ```rust
//! use std::time::Duration;
//! use iron_cache::MemoryStore;
//! use iron_throttle::{Limit, Throttle};
//!
//! # #[tokio::main]
//! # async fn main() -> iron_cache::Result<()> {
//! let throttle = Throttle::new(MemoryStore::new());
//! let limit = Limit::per_minute(2);
//!
//! assert!(throttle.attempt("login:1.2.3.4", limit).await?.allowed());
//! assert!(throttle.attempt("login:1.2.3.4", limit).await?.allowed());
//!
//! let refused = throttle.attempt("login:1.2.3.4", limit).await?;
//! assert!(!refused.allowed());
//! assert_eq!(refused.error().status().code(), 429);
//! # Ok(())
//! # }
//! ```
//!
//! ## The window is fixed, not sliding
//!
//! The counter belongs to a time slot, `now / window`. When the slot changes,
//! the count starts again. That is cheap and easy to reason about, and it has
//! one known cost: a client can send the full limit at the end of one slot and
//! again at the start of the next, so up to twice the limit can land in a
//! short span across the boundary. A sliding window needs a log of timestamps;
//! this crate does not pretend the cheaper shape is the same thing.
//!
//! ## The key is the limiter
//!
//! `attempt` takes the whole key, so include what the limit protects: the
//! action and the identity. `"login:1.2.3.4"` and `"login:5.6.7.8"` are two
//! counters; `"login:1.2.3.4"` and `"reset:1.2.3.4"` are also two.
//!
//! ```rust
//! # use std::time::Duration;
//! # use iron_cache::MemoryStore;
//! # use iron_throttle::{Limit, Throttle};
//! # #[tokio::main]
//! # async fn main() -> iron_cache::Result<()> {
//! let throttle = Throttle::new(MemoryStore::new());
//! let limit = Limit::new(1, Duration::from_secs(60));
//! assert!(throttle.attempt("login:a", limit).await?.allowed());
//! assert!(throttle.attempt("login:b", limit).await?.allowed());
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iron_cache::{Result, Store};

/// How many requests a key may make in one window.
///
/// ```rust
/// use std::time::Duration;
/// use iron_throttle::Limit;
///
/// let limit = Limit::new(10, Duration::from_secs(30));
/// assert_eq!(limit.max(), 10);
/// assert_eq!(limit.window(), Duration::from_secs(30));
/// assert_eq!(Limit::per_minute(5).window(), Duration::from_secs(60));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    max: i64,
    window: Duration,
}

impl Limit {
    /// A limit of `max` requests in `window`.
    ///
    /// A window of zero is treated as one millisecond, so a limit can never
    /// count forever or divide by zero.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::time::Duration;
    /// # use iron_throttle::Limit;
    /// let limit = Limit::new(3, Duration::from_secs(10));
    /// assert_eq!(limit.max(), 3);
    /// ```
    pub fn new(max: u32, window: Duration) -> Limit {
        Limit {
            max: i64::from(max),
            window,
        }
    }

    /// `max` requests per second.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_throttle::Limit;
    /// assert_eq!(Limit::per_second(2).max(), 2);
    /// ```
    pub fn per_second(max: u32) -> Limit {
        Limit::new(max, Duration::from_secs(1))
    }

    /// `max` requests per minute.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_throttle::Limit;
    /// assert_eq!(Limit::per_minute(60).max(), 60);
    /// ```
    pub fn per_minute(max: u32) -> Limit {
        Limit::new(max, Duration::from_secs(60))
    }

    /// `max` requests per hour.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_throttle::Limit;
    /// assert_eq!(Limit::per_hour(1000).max(), 1000);
    /// ```
    pub fn per_hour(max: u32) -> Limit {
        Limit::new(max, Duration::from_secs(60 * 60))
    }

    /// The number of requests allowed in a window.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_throttle::Limit;
    /// assert_eq!(Limit::per_minute(9).max(), 9);
    /// ```
    pub fn max(&self) -> i64 {
        self.max
    }

    /// The length of the window.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_throttle::Limit;
    /// assert_eq!(Limit::per_hour(1).window().as_secs(), 3600);
    /// ```
    pub fn window(&self) -> Duration {
        self.window
    }

    fn window_millis(&self) -> u64 {
        (self.window.as_millis() as u64).max(1)
    }
}

/// A limiter over one store. Cloning is cheap: both handles share the counter.
///
/// ```rust
/// # use iron_cache::MemoryStore;
/// # use iron_throttle::Throttle;
/// let throttle = Throttle::new(MemoryStore::new());
/// let clone = throttle.clone();
/// assert!(std::sync::Arc::ptr_eq(&throttle.store(), &clone.store()));
/// ```
#[derive(Clone)]
pub struct Throttle {
    store: Arc<dyn Store>,
}

impl std::fmt::Debug for Throttle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Throttle").finish_non_exhaustive()
    }
}

impl Throttle {
    /// A limiter over `store`.
    ///
    /// Use a memory store for one process, or a file store to share a limit
    /// between the processes on one host.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::Throttle;
    /// let throttle = Throttle::new(MemoryStore::new());
    /// let _second_handle = throttle.clone();
    /// ```
    pub fn new<S: Store + 'static>(store: S) -> Throttle {
        Throttle {
            store: Arc::new(store),
        }
    }

    /// A limiter over a store that is already shared.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::sync::Arc;
    /// # use iron_cache::{MemoryStore, Store};
    /// # use iron_throttle::Throttle;
    /// let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    /// let throttle = Throttle::with_store(store);
    /// let _ = throttle.clone();
    /// ```
    pub fn with_store(store: Arc<dyn Store>) -> Throttle {
        Throttle { store }
    }

    /// The store behind the limiter.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::Throttle;
    /// let throttle = Throttle::new(MemoryStore::new());
    /// let _store = throttle.store();
    /// ```
    pub fn store(&self) -> Arc<dyn Store> {
        Arc::clone(&self.store)
    }

    /// Count one request for `key` and report whether it is allowed.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let throttle = Throttle::new(MemoryStore::new());
    /// let verdict = throttle.attempt("show:7", Limit::per_second(5)).await?;
    /// assert!(verdict.allowed());
    /// assert_eq!(verdict.remaining(), 4);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn attempt(&self, key: &str, limit: Limit) -> Result<Verdict> {
        let (slot_key, window_start) = self.slot(key, limit);
        let count = self
            .store
            .increment(&slot_key, 1, Some(limit.window))
            .await?;
        Ok(Verdict::new(limit, count, window_start))
    }

    /// Report the current count without adding one.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let throttle = Throttle::new(MemoryStore::new());
    /// let limit = Limit::per_minute(3);
    /// assert_eq!(throttle.peek("k", limit).await?.remaining(), 3);
    /// throttle.attempt("k", limit).await?;
    /// assert_eq!(throttle.peek("k", limit).await?.remaining(), 2);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn peek(&self, key: &str, limit: Limit) -> Result<Verdict> {
        let (slot_key, window_start) = self.slot(key, limit);
        let count = match self.store.read(&slot_key).await? {
            Some(value) => std::str::from_utf8(&value)
                .ok()
                .and_then(|text| text.parse::<i64>().ok())
                .unwrap_or(0),
            None => 0,
        };
        Ok(Verdict::new(limit, count, window_start))
    }

    fn slot(&self, key: &str, limit: Limit) -> (String, u64) {
        let window = limit.window_millis();
        let now = now_millis();
        let slot = now / window;
        (
            format!("throttle:{key}:{slot}"),
            slot.saturating_mul(window),
        )
    }
}

/// The answer to one [`Throttle::attempt`].
///
/// ```rust
/// # use iron_cache::MemoryStore;
/// # use iron_throttle::{Limit, Throttle};
/// # #[tokio::main]
/// # async fn main() -> iron_cache::Result<()> {
/// let throttle = Throttle::new(MemoryStore::new());
/// let verdict = throttle.attempt("k", Limit::per_minute(1)).await?;
/// assert!(verdict.allowed());
/// assert_eq!(verdict.remaining(), 0);
/// assert!(verdict.retry_after().is_none());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    limit: i64,
    count: i64,
    allowed: bool,
    window_start: u64,
    window_millis: u64,
}

impl Verdict {
    fn new(limit: Limit, count: i64, window_start: u64) -> Verdict {
        Verdict {
            limit: limit.max,
            count,
            allowed: count <= limit.max,
            window_start,
            window_millis: limit.window_millis(),
        }
    }

    /// Whether the request may continue.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let throttle = Throttle::new(MemoryStore::new());
    /// assert!(throttle.attempt("k", Limit::per_minute(1)).await?.allowed());
    /// # Ok(())
    /// # }
    /// ```
    pub fn allowed(&self) -> bool {
        self.allowed
    }

    /// The configured maximum for the window.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let verdict = Throttle::new(MemoryStore::new())
    ///     .attempt("k", Limit::per_minute(4))
    ///     .await?;
    /// assert_eq!(verdict.limit(), 4);
    /// # Ok(())
    /// # }
    /// ```
    pub fn limit(&self) -> i64 {
        self.limit
    }

    /// Requests left in this window, never below zero.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let verdict = Throttle::new(MemoryStore::new())
    ///     .attempt("k", Limit::per_minute(4))
    ///     .await?;
    /// assert_eq!(verdict.remaining(), 3);
    /// # Ok(())
    /// # }
    /// ```
    pub fn remaining(&self) -> i64 {
        (self.limit - self.count).max(0)
    }

    /// How long until the window resets, when the request was refused.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let throttle = Throttle::new(MemoryStore::new());
    /// let limit = Limit::per_second(1);
    /// assert!(throttle.attempt("k", limit).await?.allowed());
    /// let refused = throttle.attempt("k", limit).await?;
    /// assert!(refused.retry_after().is_some());
    /// # Ok(())
    /// # }
    /// ```
    pub fn retry_after(&self) -> Option<Duration> {
        if self.allowed {
            return None;
        }
        let now = now_millis();
        let end = self.window_start.saturating_add(self.window_millis);
        Some(Duration::from_millis(end.saturating_sub(now).max(1)))
    }

    /// The retry delay in whole seconds, at least one, for a `Retry-After`
    /// header. `None` when the request is allowed.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let throttle = Throttle::new(MemoryStore::new());
    /// let limit = Limit::per_minute(1);
    /// throttle.attempt("k", limit).await?;
    /// let refused = throttle.attempt("k", limit).await?;
    /// let seconds = refused.retry_after_seconds().unwrap();
    /// assert!((1..=60).contains(&seconds));
    /// # Ok(())
    /// # }
    /// ```
    pub fn retry_after_seconds(&self) -> Option<u64> {
        self.retry_after()
            .map(|delay| (delay.as_millis() as u64).div_ceil(1000).max(1))
    }

    /// The headers a refused response should carry.
    ///
    /// The names are lowercase, as HTTP/2 wants them. A caller copies them
    /// onto its own response type, so this crate does not depend on iron's
    /// header map.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let throttle = Throttle::new(MemoryStore::new());
    /// let limit = Limit::per_minute(1);
    /// throttle.attempt("k", limit).await?;
    /// let headers = throttle.attempt("k", limit).await?.headers();
    /// assert_eq!(headers[0].0, "retry-after");
    /// assert_eq!(headers[1].0, "x-ratelimit-remaining");
    /// # Ok(())
    /// # }
    /// ```
    pub fn headers(&self) -> Vec<(String, String)> {
        let mut headers = Vec::with_capacity(2);
        if let Some(seconds) = self.retry_after_seconds() {
            headers.push(("retry-after".to_string(), seconds.to_string()));
        }
        headers.push((
            "x-ratelimit-remaining".to_string(),
            self.remaining().to_string(),
        ));
        headers
    }

    /// The refusal as an iron error: a `429` with a message that names the
    /// wait.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// # use iron_throttle::{Limit, Throttle};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let throttle = Throttle::new(MemoryStore::new());
    /// let limit = Limit::per_minute(1);
    /// throttle.attempt("k", limit).await?;
    /// let error = throttle.attempt("k", limit).await?.error();
    /// assert_eq!(error.status().code(), 429);
    /// # Ok(())
    /// # }
    /// ```
    pub fn error(&self) -> iron::Error {
        match self.retry_after_seconds() {
            Some(seconds) => iron::Error::too_many_requests(format!(
                "Too many requests. Try again in {seconds} seconds."
            )),
            None => iron::Error::too_many_requests("Too many requests."),
        }
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_cache::MemoryStore;

    #[tokio::test]
    async fn the_limit_is_allowed_and_the_next_request_is_not() {
        let throttle = Throttle::new(MemoryStore::new());
        let limit = Limit::per_minute(2);
        assert!(throttle.attempt("k", limit).await.unwrap().allowed());
        assert!(throttle.attempt("k", limit).await.unwrap().allowed());
        let refused = throttle.attempt("k", limit).await.unwrap();
        assert!(!refused.allowed());
        assert_eq!(refused.remaining(), 0);
        let retry = refused.retry_after().unwrap();
        assert!(retry <= Duration::from_secs(60));
    }

    #[tokio::test]
    async fn separate_keys_get_separate_counters() {
        let throttle = Throttle::new(MemoryStore::new());
        let limit = Limit::per_minute(1);
        assert!(throttle.attempt("a", limit).await.unwrap().allowed());
        assert!(throttle.attempt("b", limit).await.unwrap().allowed());
        assert!(!throttle.attempt("a", limit).await.unwrap().allowed());
    }

    #[tokio::test]
    async fn a_new_window_resets_the_count() {
        let throttle = Throttle::new(MemoryStore::new());
        let limit = Limit::new(1, Duration::from_millis(80));
        assert!(throttle.attempt("k", limit).await.unwrap().allowed());
        assert!(!throttle.attempt("k", limit).await.unwrap().allowed());
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(throttle.attempt("k", limit).await.unwrap().allowed());
    }

    #[tokio::test]
    async fn peek_does_not_consume() {
        let throttle = Throttle::new(MemoryStore::new());
        let limit = Limit::per_minute(2);
        assert_eq!(throttle.peek("k", limit).await.unwrap().remaining(), 2);
        throttle.attempt("k", limit).await.unwrap();
        assert_eq!(throttle.peek("k", limit).await.unwrap().remaining(), 1);
        assert!(throttle.attempt("k", limit).await.unwrap().allowed());
    }

    #[tokio::test]
    async fn the_headers_name_the_wait() {
        let throttle = Throttle::new(MemoryStore::new());
        let limit = Limit::per_minute(1);
        throttle.attempt("k", limit).await.unwrap();
        let headers = throttle.attempt("k", limit).await.unwrap().headers();
        assert_eq!(headers[0].0, "retry-after");
        let seconds: u64 = headers[0].1.parse().unwrap();
        assert!((1..=60).contains(&seconds));
        assert_eq!(
            headers[1],
            ("x-ratelimit-remaining".to_string(), "0".to_string())
        );
    }

    #[test]
    fn a_zero_window_is_one_millisecond() {
        let limit = Limit::new(1, Duration::ZERO);
        assert_eq!(limit.window_millis(), 1);
    }
}
