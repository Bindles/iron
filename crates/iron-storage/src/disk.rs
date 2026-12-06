//! The disk service: files below one root, Rails' `ActiveStorage::DiskService`.
//!
//! Every write and read is confined to the root passed to
//! [`DiskService::new`]. The root is canonicalised once, and a write
//! creates a missing parent one segment at a time, refusing a symlink below
//! the root before any directory is created, then canonicalises the parent
//! before writing. A key is
//! checked before it is turned into a path at all (see [`Service`]), and
//! an existing symlink at the target is refused rather than followed.
//!
//! ```no_run
//! use iron_storage::DiskService;
//!
//! let service = DiskService::new("storage")?;
//! assert!(service.root().is_absolute());
//! # Ok::<(), iron_storage::Error>(())
//! ```

use std::path::{Path, PathBuf};

use crate::blob::Blob;
use crate::service::{not_found, validate_key};
use crate::{Error, Result, Service};

/// A service that stores blobs as files below one directory.
///
/// # Examples
///
/// ```no_run
/// use iron_storage::{Blob, DiskService, Service};
///
/// # #[tokio::main]
/// # async fn main() -> iron_storage::Result<()> {
/// let service = DiskService::new("storage")?;
/// let blob = Blob::new("greeting.txt", "text/plain", b"hello");
/// service.upload(&blob, b"hello").await?;
/// assert_eq!(service.download(&blob.key).await?, b"hello");
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct DiskService {
    root: PathBuf,
}

impl DiskService {
    /// A disk service rooted at `root`, created when it does not exist.
    ///
    /// Rails' disk service takes a root at configuration time and creates
    /// directories lazily; iron creates the root here, because a missing
    /// root is a configuration error the caller should see once rather than
    /// on the first upload.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use iron_storage::DiskService;
    ///
    /// let service = DiskService::new("storage")?;
    /// assert!(service.root().ends_with("storage"));
    /// # Ok::<(), iron_storage::Error>(())
    /// ```
    pub fn new(root: impl AsRef<Path>) -> Result<DiskService> {
        let root = root.as_ref();
        std::fs::create_dir_all(root)?;
        Ok(DiskService {
            root: root.canonicalize()?,
        })
    }

    /// The canonical root every file is below.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use iron_storage::DiskService;
    ///
    /// let service = DiskService::new("storage")?;
    /// assert!(service.root().is_absolute());
    /// # Ok::<(), iron_storage::Error>(())
    /// ```
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The path a key names, before it exists.
    fn join(&self, key: &str) -> Result<PathBuf> {
        validate_key(key)?;
        let mut path = self.root.clone();
        for segment in key.split('/') {
            path.push(segment);
        }
        Ok(path)
    }

    /// Create the missing ancestors of `parent` below the root, refusing a
    /// symlink anywhere on the way.
    ///
    /// The deepest existing ancestor is canonicalised *before* anything is
    /// created: a junction or symlink below the root that points outside it
    /// is refused without creating a directory on the other side. The
    /// created parent is canonicalised again before it is returned.
    fn create_parents(&self, parent: &Path, key: &str) -> Result<PathBuf> {
        let mut existing = parent;
        loop {
            match std::fs::symlink_metadata(existing) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(Error::forbidden(format!(
                            "ActiveStorage key `{key}` names a symlink"
                        )));
                    }
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    existing = existing
                        .parent()
                        .filter(|directory| directory.starts_with(&self.root))
                        .ok_or_else(|| Error::internal("an ActiveStorage key must name a file"))?;
                }
                Err(error) => return Err(Error::from(error)),
            }
        }

        let canonical = existing.canonicalize()?;
        if !canonical.starts_with(&self.root) {
            return Err(Error::forbidden(format!(
                "ActiveStorage key `{key}` leaves the storage root"
            )));
        }
        std::fs::create_dir_all(parent)?;
        let canonical = parent.canonicalize()?;
        if !canonical.starts_with(&self.root) {
            return Err(Error::forbidden(format!(
                "ActiveStorage key `{key}` leaves the storage root"
            )));
        }
        Ok(canonical)
    }

    /// The canonical path of a stored key, or a missing-key error.
    ///
    /// A symlink that resolves outside the root reads as missing: the
    /// bytes are not this service's to hand out.
    fn existing_path(&self, key: &str) -> Result<PathBuf> {
        let candidate = self.join(key)?;
        let canonical = match candidate.canonicalize() {
            Ok(path) => path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(not_found(key));
            }
            Err(error) => return Err(Error::from(error)),
        };
        if !canonical.starts_with(&self.root) || !canonical.is_file() {
            return Err(not_found(key));
        }
        Ok(canonical)
    }
}

#[iron::async_trait]
impl Service for DiskService {
    async fn upload(&self, blob: &Blob, bytes: &[u8]) -> Result<()> {
        let path = self.join(&blob.key)?;
        let parent = path
            .parent()
            .ok_or_else(|| Error::internal("an ActiveStorage key must name a file"))?;
        let parent = self.create_parents(parent, &blob.key)?;
        let file = path
            .file_name()
            .ok_or_else(|| Error::internal("an ActiveStorage key must name a file"))?;
        let path = parent.join(file);

        // Do not follow a symlink placed at the target: writing through
        // it would write outside the root even though the parent is safe.
        if let Ok(metadata) = std::fs::symlink_metadata(&path) {
            if metadata.file_type().is_symlink() {
                return Err(Error::forbidden(format!(
                    "ActiveStorage key `{}` names a symlink",
                    blob.key
                )));
            }
        }

        std::fs::write(path, bytes)?;
        Ok(())
    }

    async fn download(&self, key: &str) -> Result<Vec<u8>> {
        let path = self.existing_path(key)?;
        match std::fs::read(path) {
            Ok(bytes) => Ok(bytes),
            // The file was removed between the check and the read: that is
            // the same missing key, not a server failure.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(not_found(key)),
            Err(error) => Err(Error::from(error)),
        }
    }

    async fn delete(&self, key: &str) -> Result<()> {
        let path = self.existing_path(key)?;
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(not_found(key)),
            Err(error) => Err(Error::from(error)),
        }
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        match self.existing_path(key) {
            Ok(_) => Ok(true),
            Err(Error::NotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
