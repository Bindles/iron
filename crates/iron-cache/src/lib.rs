//! Rails' `Rails.cache`, in Rust: one store seam, a memory store and a file
//! store, TTLs, `fetch`, and an atomic counter a rate limiter can build on.
//!
//! ```rust
//! use iron_cache::{Cache, MemoryStore};
//!
//! # #[tokio::main]
//! # async fn main() -> iron_cache::Result<()> {
//! let cache = Cache::new(MemoryStore::new());
//! cache.write("greeting", "hello").await?;
//! assert_eq!(cache.read("greeting").await?, Some(b"hello".to_vec()));
//! # Ok(())
//! # }
//! ```
//!
//! A cache is a key, a byte value and an optional time to live. It is not a
//! database: a miss is normal, and a store may drop an entry early. The two
//! shipped stores keep what they are given until the TTL passes, but the trait
//! does not promise durability.
//!
//! ## What the call surface keeps from Rails
//!
//! | Rails | iron |
//! |---|---|
//! | `Rails.cache.read("k")` | `cache.read("k").await?` |
//! | `Rails.cache.write("k", v, expires_in: 5.minutes)` | `cache.write_with_ttl("k", v, ttl).await?` |
//! | `Rails.cache.fetch("k") { ... }` | `cache.fetch("k", || async { ... }).await?` |
//! | `Rails.cache.delete("k")` | `cache.delete("k").await?` |
//! | `Rails.cache.clear` | `cache.clear().await?` |
//! | `Rails.cache.increment("k")` | `cache.increment("k", 1).await?` |
//!
//! The value is bytes, not an arbitrary object. [`Cache::put`] and
//! [`Cache::get`] add a serde JSON layer for a typed value that already has
//! `Serialize` and `Deserialize`, without teaching the store about the type.
//!
//! ## Keys
//!
//! A key is a string. [`Cache::with_prefix`] puts one application or
//! environment in front of every key, so two parts of a program can share a
//! store without one overwriting the other. A prefix is added literally:
//! `prefix:key`. A key is not parsed, so any UTF-8 string works, and the file
//! store encodes it before it becomes a file name.
//!
//! [`Cache::clear`] empties the whole store, not only one prefix. A store
//! cannot enumerate a prefix through the trait, so a partial clear would be a
//! promise the seam cannot keep.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod file;
pub mod memory;

pub use file::FileStore;
pub use memory::MemoryStore;

use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde::Serialize;

/// The result type of a cache operation.
pub type Result<T> = std::result::Result<T, Error>;

/// A cache failure.
///
/// A miss is not an error: `read` returns `Ok(None)`. An error means the store
/// could not answer, and the caller should decide whether the request may
/// continue without the cache.
#[derive(Debug)]
pub enum Error {
    /// The store could not read or write its backing data.
    Io(std::io::Error),
    /// A typed value was not valid JSON.
    Json(serde_json::Error),
    /// A counter key holds a value that is not an integer.
    NotACounter {
        /// The key that failed.
        key: String,
        /// The bytes the key held.
        value: Vec<u8>,
    },
    /// A store file does not have the expected header.
    Corrupt {
        /// The file that failed to decode.
        path: std::path::PathBuf,
        /// Why it failed.
        reason: String,
    },
    /// A key cannot be stored by this store.
    Key(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(formatter, "cache io error: {error}"),
            Error::Json(error) => write!(formatter, "cache json error: {error}"),
            Error::NotACounter { key, .. } => {
                write!(formatter, "cache key `{key}` does not hold an integer")
            }
            Error::Corrupt { path, reason } => {
                write!(
                    formatter,
                    "cache file {} is corrupt: {reason}",
                    path.display()
                )
            }
            Error::Key(key) => write!(formatter, "cache key `{key}` cannot be stored"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Error {
        Error::Io(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Error {
        Error::Json(error)
    }
}

/// The storage seam behind a [`Cache`].
///
/// Implement it for a shared backend (Redis, a database, a test double) and
/// every [`Cache`] method follows. The four methods are deliberately few:
/// read, write, delete and an atomic counter. A backend that cannot count
/// atomically must still answer `increment`, or reject it; it must not return
/// a number a second caller can also receive.
///
/// The trait is asynchronous because a real backend is. The memory store
/// answers without waiting; a file or network store awaits its I/O.
#[async_trait]
pub trait Store: Send + Sync {
    /// Read a live value. An expired entry is a miss, not an error.
    async fn read(&self, key: &str) -> Result<Option<Vec<u8>>>;

    /// Write a value. `ttl` of `None` keeps it until it is overwritten or the
    /// store drops it.
    async fn write(&self, key: &str, value: Vec<u8>, ttl: Option<Duration>) -> Result<()>;

    /// Delete a key, answering whether it was there.
    async fn delete(&self, key: &str) -> Result<bool>;

    /// Remove every entry this store owns.
    async fn clear(&self) -> Result<()>;

    /// Add `by` to an integer value and return the new total.
    ///
    /// A missing key starts at zero, so `increment(key, 1)` on a new key
    /// returns `1`. A key that holds a non-integer is [`Error::NotACounter`].
    async fn increment(&self, key: &str, by: i64, ttl: Option<Duration>) -> Result<i64>;
}

/// A cache handle: a store, an optional prefix and a default TTL.
///
/// Cloning a `Cache` shares the store, so a controller and a job see the same
/// entries. A prefix and a default TTL are per handle.
///
/// ```rust
/// use std::time::Duration;
/// use iron_cache::{Cache, MemoryStore};
///
/// # #[tokio::main]
/// # async fn main() -> iron_cache::Result<()> {
/// let cache = Cache::new(MemoryStore::new())
///     .with_prefix("blog")
///     .with_ttl(Duration::from_secs(60));
/// cache.write("posts", "[]").await?;
/// assert_eq!(cache.read("posts").await?, Some(b"[]".to_vec()));
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Cache {
    store: Arc<dyn Store>,
    prefix: String,
    ttl: Option<Duration>,
}

impl fmt::Debug for Cache {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Cache")
            .field("prefix", &self.prefix)
            .field("ttl", &self.ttl)
            .finish_non_exhaustive()
    }
}

impl Cache {
    /// A cache over `store`, with no prefix and no default TTL.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// let cache = Cache::new(MemoryStore::new());
    /// assert_eq!(cache.prefix(), "");
    /// ```
    pub fn new<S: Store + 'static>(store: S) -> Cache {
        Cache {
            store: Arc::new(store),
            prefix: String::new(),
            ttl: None,
        }
    }

    /// A cache over a store that is already shared.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::sync::Arc;
    /// # use iron_cache::{Cache, MemoryStore, Store};
    /// let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
    /// let cache = Cache::with_store(store);
    /// assert!(cache.ttl().is_none());
    /// ```
    pub fn with_store(store: Arc<dyn Store>) -> Cache {
        Cache {
            store,
            prefix: String::new(),
            ttl: None,
        }
    }

    /// Put `prefix` in front of every key on this handle.
    ///
    /// The prefix is literal: `"blog"` turns `posts` into `blog:posts`. An
    /// empty prefix leaves the keys alone, and a trailing colon is not added
    /// twice.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// let cache = Cache::new(MemoryStore::new()).with_prefix("blog");
    /// assert_eq!(cache.prefix(), "blog");
    /// ```
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Cache {
        let mut prefix = prefix.into();
        while prefix.ends_with(':') {
            prefix.pop();
        }
        self.prefix = prefix;
        self
    }

    /// Set the TTL used by [`Cache::write`], [`Cache::fetch`] and
    /// [`Cache::increment`].
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::time::Duration;
    /// # use iron_cache::{Cache, MemoryStore};
    /// let cache = Cache::new(MemoryStore::new()).with_ttl(Duration::from_secs(5));
    /// assert_eq!(cache.ttl(), Some(Duration::from_secs(5)));
    /// ```
    pub fn with_ttl(mut self, ttl: Duration) -> Cache {
        self.ttl = Some(ttl);
        self
    }

    /// The prefix this handle adds to keys.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// assert_eq!(Cache::new(MemoryStore::new()).prefix(), "");
    /// ```
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The default TTL, if one is set.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// assert!(Cache::new(MemoryStore::new()).ttl().is_none());
    /// ```
    pub fn ttl(&self) -> Option<Duration> {
        self.ttl
    }

    /// The store behind this handle.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::sync::Arc;
    /// # use iron_cache::{Cache, MemoryStore};
    /// let cache = Cache::new(MemoryStore::new());
    /// let _store: Arc<dyn iron_cache::Store> = cache.store();
    /// ```
    pub fn store(&self) -> Arc<dyn Store> {
        Arc::clone(&self.store)
    }

    fn key(&self, key: &str) -> String {
        if self.prefix.is_empty() {
            key.to_string()
        } else {
            format!("{}:{key}", self.prefix)
        }
    }

    /// Read a value, or `None` when the key is missing or expired.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// assert_eq!(cache.read("missing").await?, None);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn read(&self, key: &str) -> Result<Option<Vec<u8>>> {
        self.store.read(&self.key(key)).await
    }

    /// Write a value with the handle's default TTL.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// cache.write("k", "v").await?;
    /// assert!(cache.read("k").await?.is_some());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn write(&self, key: &str, value: impl Into<Vec<u8>>) -> Result<()> {
        self.store
            .write(&self.key(key), value.into(), self.ttl)
            .await
    }

    /// Write a value with an explicit TTL, which overrides the handle's
    /// default.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::time::Duration;
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new()).with_ttl(Duration::from_secs(60));
    /// cache.write_with_ttl("k", "v", Duration::from_secs(1)).await?;
    /// assert!(cache.read("k").await?.is_some());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn write_with_ttl(
        &self,
        key: &str,
        value: impl Into<Vec<u8>>,
        ttl: Duration,
    ) -> Result<()> {
        self.store
            .write(&self.key(key), value.into(), Some(ttl))
            .await
    }

    /// Delete a key, answering whether it was there.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// cache.write("k", "v").await?;
    /// assert!(cache.delete("k").await?);
    /// assert!(!cache.delete("k").await?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn delete(&self, key: &str) -> Result<bool> {
        self.store.delete(&self.key(key)).await
    }

    /// Remove every entry in the store, across every prefix.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new()).with_prefix("a");
    /// cache.write("k", "v").await?;
    /// cache.clear().await?;
    /// assert_eq!(cache.read("k").await?, None);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn clear(&self) -> Result<()> {
        self.store.clear().await
    }

    /// Add `by` to a counter with the handle's default TTL.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// assert_eq!(cache.increment("visits", 1).await?, 1);
    /// assert_eq!(cache.increment("visits", 2).await?, 3);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn increment(&self, key: &str, by: i64) -> Result<i64> {
        self.store.increment(&self.key(key), by, self.ttl).await
    }

    /// Add `by` to a counter with an explicit TTL.
    ///
    /// A counter that already exists keeps the deadline it was written with;
    /// only a new key takes this TTL. Two callers cannot both read the same
    /// old value: the store's increment is atomic.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::time::Duration;
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// assert_eq!(
    ///     cache.increment_with_ttl("hits", 1, Duration::from_secs(60)).await?,
    ///     1
    /// );
    /// # Ok(())
    /// # }
    /// ```
    pub async fn increment_with_ttl(&self, key: &str, by: i64, ttl: Duration) -> Result<i64> {
        self.store.increment(&self.key(key), by, Some(ttl)).await
    }

    /// Read `key`, or compute it once and store the result.
    ///
    /// This is `Rails.cache.fetch`: a hit returns the stored bytes without
    /// calling `compute`, a miss calls it and writes what it returns. Two
    /// callers that miss at the same time both compute; the cache does not
    /// hold a lock across the computation, because that would turn one slow
    /// query into a stalled cache.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::sync::atomic::{AtomicUsize, Ordering};
    /// # use std::sync::Arc;
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let calls = Arc::new(AtomicUsize::new(0));
    /// let cache = Cache::new(MemoryStore::new());
    /// for _ in 0..2 {
    ///     let calls = Arc::clone(&calls);
    ///     cache
    ///         .fetch("expensive", || async move {
    ///             calls.fetch_add(1, Ordering::SeqCst);
    ///             Ok(b"answer".to_vec())
    ///         })
    ///         .await?;
    /// }
    /// assert_eq!(calls.load(Ordering::SeqCst), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn fetch<F, Fut>(&self, key: &str, compute: F) -> Result<Vec<u8>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Vec<u8>>>,
    {
        self.fetch_with_ttl(key, self.ttl, compute).await
    }

    /// [`Cache::fetch`] with an explicit TTL for the value it computes.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::time::Duration;
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// let value = cache
    ///     .fetch_with_ttl("k", Some(Duration::from_secs(30)), || async { Ok(b"v".to_vec()) })
    ///     .await?;
    /// assert_eq!(value, b"v".to_vec());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn fetch_with_ttl<F, Fut>(
        &self,
        key: &str,
        ttl: Option<Duration>,
        compute: F,
    ) -> Result<Vec<u8>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Vec<u8>>>,
    {
        let key = self.key(key);
        if let Some(value) = self.store.read(&key).await? {
            return Ok(value);
        }
        let value = compute().await?;
        self.store.write(&key, value.clone(), ttl).await?;
        Ok(value)
    }

    /// A typed value from JSON, or `None` on a miss.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// cache.put("post", &vec![1, 2, 3]).await?;
    /// assert_eq!(cache.get::<Vec<i32>>("post").await?, Some(vec![1, 2, 3]));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        match self.read(key).await? {
            Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            None => Ok(None),
        }
    }

    /// Write a typed value as JSON with the handle's default TTL.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// cache.put("flag", &true).await?;
    /// assert_eq!(cache.get::<bool>("flag").await?, Some(true));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn put<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.write(key, serde_json::to_vec(value)?).await
    }

    /// Write a typed value as JSON with an explicit TTL.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::time::Duration;
    /// # use iron_cache::{Cache, MemoryStore};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let cache = Cache::new(MemoryStore::new());
    /// cache.put_with_ttl("n", &7_i64, Duration::from_secs(5)).await?;
    /// assert_eq!(cache.get::<i64>("n").await?, Some(7));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn put_with_ttl<T: Serialize>(
        &self,
        key: &str,
        value: &T,
        ttl: Duration,
    ) -> Result<()> {
        self.write_with_ttl(key, serde_json::to_vec(value)?, ttl)
            .await
    }
}
