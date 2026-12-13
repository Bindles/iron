//! An in-process store: a map behind a mutex, with deadlines.
//!
//! It is the default store for tests and for a single-process application. It
//! is not shared between processes and it does not survive a restart.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;

use crate::{Error, Result, Store};

struct Entry {
    value: Vec<u8>,
    expires: Option<Instant>,
}

impl Entry {
    fn live(&self) -> bool {
        self.expires.is_none_or(|at| at > Instant::now())
    }
}

/// A store backed by a map in this process.
///
/// ```rust
/// use iron_cache::{MemoryStore, Store};
///
/// # #[tokio::main]
/// # async fn main() -> iron_cache::Result<()> {
/// let store = MemoryStore::new();
/// store.write("k", b"v".to_vec(), None).await?;
/// assert_eq!(store.read("k").await?, Some(b"v".to_vec()));
/// assert_eq!(store.len(), 1);
/// # Ok(())
/// # }
/// ```
#[derive(Default)]
pub struct MemoryStore {
    entries: Mutex<HashMap<String, Entry>>,
}

impl std::fmt::Debug for MemoryStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MemoryStore")
            .field("len", &self.len())
            .finish()
    }
}

impl MemoryStore {
    /// An empty store.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// assert!(MemoryStore::new().is_empty());
    /// ```
    pub fn new() -> MemoryStore {
        MemoryStore {
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The number of live entries. Expired entries are dropped first, so a
    /// test can assert that a TTL really removed a value.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::{MemoryStore, Store};
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let store = MemoryStore::new();
    /// store.write("k", b"v".to_vec(), None).await?;
    /// assert_eq!(store.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn len(&self) -> usize {
        let mut entries = self.entries.lock().expect("cache lock poisoned");
        entries.retain(|_, entry| entry.live());
        entries.len()
    }

    /// Whether the store has no live entries.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::MemoryStore;
    /// assert!(MemoryStore::new().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[async_trait]
impl Store for MemoryStore {
    async fn read(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let mut entries = self.entries.lock().expect("cache lock poisoned");
        match entries.get(key) {
            Some(entry) if entry.live() => Ok(Some(entry.value.clone())),
            Some(_) => {
                entries.remove(key);
                Ok(None)
            }
            None => Ok(None),
        }
    }

    async fn write(&self, key: &str, value: Vec<u8>, ttl: Option<Duration>) -> Result<()> {
        let expires = ttl.map(|ttl| Instant::now() + ttl);
        let mut entries = self.entries.lock().expect("cache lock poisoned");
        entries.insert(key.to_string(), Entry { value, expires });
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<bool> {
        let mut entries = self.entries.lock().expect("cache lock poisoned");
        Ok(entries.remove(key).is_some())
    }

    async fn clear(&self) -> Result<()> {
        self.entries.lock().expect("cache lock poisoned").clear();
        Ok(())
    }

    async fn increment(&self, key: &str, by: i64, ttl: Option<Duration>) -> Result<i64> {
        let mut entries = self.entries.lock().expect("cache lock poisoned");
        let expires = match entries.get(key) {
            Some(entry) if entry.live() => entry.expires,
            _ => ttl.map(|ttl| Instant::now() + ttl),
        };

        let current = match entries.get(key) {
            Some(entry) if entry.live() => {
                match std::str::from_utf8(&entry.value)
                    .ok()
                    .and_then(|text| text.parse::<i64>().ok())
                {
                    Some(number) => number,
                    None => {
                        return Err(Error::NotACounter {
                            key: key.to_string(),
                            value: entry.value.clone(),
                        })
                    }
                }
            }
            _ => 0,
        };

        let total = current.saturating_add(by);
        entries.insert(
            key.to_string(),
            Entry {
                value: total.to_string().into_bytes(),
                expires,
            },
        );
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_value_survives_until_it_is_deleted() {
        let store = MemoryStore::new();
        store.write("k", b"v".to_vec(), None).await.unwrap();
        assert_eq!(store.read("k").await.unwrap(), Some(b"v".to_vec()));
        assert!(store.delete("k").await.unwrap());
        assert!(!store.delete("k").await.unwrap());
        assert_eq!(store.read("k").await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_ttl_expires_and_frees_the_entry() {
        let store = MemoryStore::new();
        store
            .write("k", b"v".to_vec(), Some(Duration::from_millis(20)))
            .await
            .unwrap();
        assert!(store.read("k").await.unwrap().is_some());
        tokio::time::sleep(Duration::from_millis(45)).await;
        assert_eq!(store.read("k").await.unwrap(), None);
        assert!(store.is_empty());
    }

    #[tokio::test]
    async fn increment_starts_at_zero_and_adds() {
        let store = MemoryStore::new();
        assert_eq!(store.increment("n", 1, None).await.unwrap(), 1);
        assert_eq!(store.increment("n", 4, None).await.unwrap(), 5);
        assert_eq!(store.increment("n", -2, None).await.unwrap(), 3);
    }

    #[tokio::test]
    async fn increment_keeps_an_existing_deadline() {
        let store = MemoryStore::new();
        store
            .write("n", b"1".to_vec(), Some(Duration::from_millis(20)))
            .await
            .unwrap();
        assert_eq!(store.increment("n", 1, None).await.unwrap(), 2);
        tokio::time::sleep(Duration::from_millis(45)).await;
        assert_eq!(store.read("n").await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_counter_that_is_not_a_number_is_an_error() {
        let store = MemoryStore::new();
        store.write("n", b"hello".to_vec(), None).await.unwrap();
        let error = store.increment("n", 1, None).await.unwrap_err();
        assert!(matches!(error, Error::NotACounter { .. }));
    }

    #[tokio::test]
    async fn clear_removes_every_key() {
        let store = MemoryStore::new();
        store.write("a", b"1".to_vec(), None).await.unwrap();
        store.write("b", b"2".to_vec(), None).await.unwrap();
        store.clear().await.unwrap();
        assert!(store.is_empty());
    }
}
