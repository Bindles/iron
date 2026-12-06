//! The memory service, Rails' `ActiveStorage::Service::MemoryService`.
//!
//! Rails uses it in tests and keeps every blob in this process. iron does
//! too: clones share one map, so a test can store through one handle and
//! read through another, as a request and a job would in Rails' test mode.
//!
//! The keys are the same keys a disk service would use, and they are
//! checked the same way, so a test cannot pass with a key that would be a
//! path traversal on disk.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::blob::Blob;
use crate::service::{not_found, validate_key};
use crate::{Error, Result, Service};

/// A service that keeps blobs in a map in this process.
#[derive(Debug, Clone, Default)]
pub struct MemoryService {
    objects: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
}

impl MemoryService {
    /// An empty memory service.
    pub fn new() -> MemoryService {
        MemoryService::default()
    }

    fn objects(&self) -> Result<std::sync::MutexGuard<'_, BTreeMap<String, Vec<u8>>>> {
        self.objects
            .lock()
            .map_err(|_| Error::internal("the memory storage lock is poisoned"))
    }
}

#[iron::async_trait]
impl Service for MemoryService {
    async fn upload(&self, blob: &Blob, bytes: &[u8]) -> Result<()> {
        validate_key(&blob.key)?;
        self.objects()?.insert(blob.key.clone(), bytes.to_vec());
        Ok(())
    }

    async fn download(&self, key: &str) -> Result<Vec<u8>> {
        validate_key(key)?;
        self.objects()?
            .get(key)
            .cloned()
            .ok_or_else(|| not_found(key))
    }

    async fn delete(&self, key: &str) -> Result<()> {
        validate_key(key)?;
        let removed = self.objects()?.remove(key);
        match removed {
            Some(_) => Ok(()),
            None => Err(not_found(key)),
        }
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        validate_key(key)?;
        Ok(self.objects()?.contains_key(key))
    }
}
