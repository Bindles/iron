//! A store that keeps each entry in one file, so it survives a restart and can
//! be read by another process.
//!
//! A file is an 8-byte magic header, an 8-byte expiry in Unix milliseconds
//! (zero means never), then the value. A write goes to a temporary file and is
//! renamed into place, so a reader never sees a half-written entry.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;

use crate::{Error, Result, Store};

const MAGIC: &[u8; 8] = b"IRNCACH1";
const HEADER: usize = 16;
/// A key is hex-encoded before it becomes a file name, so 120 bytes become
/// 240 characters and still fit a 255-byte file name.
const MAX_KEY_BYTES: usize = 120;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A store backed by one file per key under a directory.
///
/// ```rust
/// use iron_cache::{FileStore, Store};
///
/// # #[tokio::main]
/// # async fn main() -> iron_cache::Result<()> {
/// let root = std::env::temp_dir().join(format!("iron-cache-doc-{}", std::process::id()));
/// let store = FileStore::new(&root).await?;
/// store.write("k", b"v".to_vec(), None).await?;
///
/// let reopened = FileStore::new(&root).await?;
/// assert_eq!(reopened.read("k").await?, Some(b"v".to_vec()));
/// # let _ = std::fs::remove_dir_all(&root);
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct FileStore {
    root: PathBuf,
    guard: tokio::sync::Mutex<()>,
}

impl FileStore {
    /// Open (or create) the directory `root`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::FileStore;
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let root = std::env::temp_dir().join(format!("iron-cache-open-{}", std::process::id()));
    /// let store = FileStore::new(&root).await?;
    /// assert!(store.root().exists());
    /// # let _ = std::fs::remove_dir_all(&root);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn new(root: impl Into<PathBuf>) -> Result<FileStore> {
        let root = root.into();
        tokio::fs::create_dir_all(&root).await?;
        Ok(FileStore {
            root,
            guard: tokio::sync::Mutex::new(()),
        })
    }

    /// The directory this store owns.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron_cache::FileStore;
    /// # #[tokio::main]
    /// # async fn main() -> iron_cache::Result<()> {
    /// let root = std::env::temp_dir().join(format!("iron-cache-root-{}", std::process::id()));
    /// let store = FileStore::new(&root).await?;
    /// assert_eq!(store.root(), root.as_path());
    /// # let _ = std::fs::remove_dir_all(&root);
    /// # Ok(())
    /// # }
    /// ```
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, key: &str) -> Result<PathBuf> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(Error::Key(key.to_string()));
        }
        let mut name = String::with_capacity(key.len() * 2 + 6);
        for byte in key.as_bytes() {
            name.push_str(&format!("{byte:02x}"));
        }
        name.push_str(".cache");
        Ok(self.root.join(name))
    }

    async fn read_path(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        let bytes = match tokio::fs::read(path).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let (expires, value) = decode(path, &bytes)?;
        if expires.is_some_and(|at| at <= now_millis()) {
            let _ = tokio::fs::remove_file(path).await;
            return Ok(None);
        }
        Ok(Some(value.to_vec()))
    }

    async fn write_path(&self, path: &Path, value: &[u8], ttl: Option<Duration>) -> Result<()> {
        let expires = ttl.map(|ttl| now_millis().saturating_add(ttl.as_millis() as u64));
        let mut bytes = Vec::with_capacity(HEADER + value.len());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&expires.unwrap_or(0).to_le_bytes());
        bytes.extend_from_slice(value);

        let temp = path.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        tokio::fs::write(&temp, &bytes).await?;
        tokio::fs::rename(&temp, path).await?;
        Ok(())
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn decode<'a>(path: &Path, bytes: &'a [u8]) -> Result<(Option<u64>, &'a [u8])> {
    if bytes.len() < HEADER || &bytes[..8] != MAGIC {
        return Err(Error::Corrupt {
            path: path.to_path_buf(),
            reason: "missing the cache header".to_string(),
        });
    }
    let raw = u64::from_le_bytes(bytes[8..16].try_into().expect("eight bytes"));
    let expires = if raw == 0 { None } else { Some(raw) };
    Ok((expires, &bytes[HEADER..]))
}

#[async_trait]
impl Store for FileStore {
    async fn read(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let path = self.path(key)?;
        self.read_path(&path).await
    }

    async fn write(&self, key: &str, value: Vec<u8>, ttl: Option<Duration>) -> Result<()> {
        let path = self.path(key)?;
        let _guard = self.guard.lock().await;
        self.write_path(&path, &value, ttl).await
    }

    async fn delete(&self, key: &str) -> Result<bool> {
        let path = self.path(key)?;
        let _guard = self.guard.lock().await;
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    async fn clear(&self) -> Result<()> {
        let _guard = self.guard.lock().await;
        let mut entries = tokio::fs::read_dir(&self.root).await?;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) == Some("cache") {
                tokio::fs::remove_file(&path).await?;
            }
        }
        Ok(())
    }

    async fn increment(&self, key: &str, by: i64, ttl: Option<Duration>) -> Result<i64> {
        let path = self.path(key)?;
        let _guard = self.guard.lock().await;
        let current = match self.read_path(&path).await? {
            Some(value) => match std::str::from_utf8(&value)
                .ok()
                .and_then(|text| text.parse::<i64>().ok())
            {
                Some(number) => number,
                None => {
                    return Err(Error::NotACounter {
                        key: key.to_string(),
                        value,
                    })
                }
            },
            None => 0,
        };
        let total = current.saturating_add(by);
        self.write_path(&path, total.to_string().as_bytes(), ttl)
            .await?;
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "iron-cache-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ))
    }

    #[tokio::test]
    async fn a_value_survives_a_reopen() {
        let root = root("reopen");
        let store = FileStore::new(&root).await.unwrap();
        store.write("k", b"v".to_vec(), None).await.unwrap();

        let reopened = FileStore::new(&root).await.unwrap();
        assert_eq!(reopened.read("k").await.unwrap(), Some(b"v".to_vec()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_ttl_expires_the_file() {
        let root = root("ttl");
        let store = FileStore::new(&root).await.unwrap();
        store
            .write("k", b"v".to_vec(), Some(Duration::from_millis(30)))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(store.read("k").await.unwrap(), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_key_is_encoded_before_it_becomes_a_file_name() {
        let root = root("keys");
        let store = FileStore::new(&root).await.unwrap();
        store
            .write("../key with spaces/and:colons", b"v".to_vec(), None)
            .await
            .unwrap();
        assert_eq!(
            store.read("../key with spaces/and:colons").await.unwrap(),
            Some(b"v".to_vec())
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_long_key_is_refused() {
        let root = root("long");
        let store = FileStore::new(&root).await.unwrap();
        let long = "k".repeat(MAX_KEY_BYTES + 1);
        assert!(matches!(store.read(&long).await, Err(Error::Key(_))));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn delete_and_clear() {
        let root = root("clear");
        let store = FileStore::new(&root).await.unwrap();
        store.write("a", b"1".to_vec(), None).await.unwrap();
        store.write("b", b"2".to_vec(), None).await.unwrap();
        assert!(store.delete("a").await.unwrap());
        assert!(!store.delete("a").await.unwrap());
        store.clear().await.unwrap();
        assert_eq!(store.read("b").await.unwrap(), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn increment_writes_a_counter() {
        let root = root("counter");
        let store = FileStore::new(&root).await.unwrap();
        assert_eq!(store.increment("n", 2, None).await.unwrap(), 2);
        assert_eq!(store.increment("n", 3, None).await.unwrap(), 5);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn a_bad_file_is_reported() {
        let root = root("corrupt");
        let store = FileStore::new(&root).await.unwrap();
        store.write("k", b"v".to_vec(), None).await.unwrap();
        let path = store.path("k").unwrap();
        std::fs::write(&path, b"nope").unwrap();
        assert!(matches!(store.read("k").await, Err(Error::Corrupt { .. })));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
