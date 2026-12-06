//! Where blobs go: Rails' `ActiveStorage::Service` contract.
//!
//! | Rails | iron |
//! |---|---|
//! | `upload(key, io, checksum:, filename:, content_type:)` | [`Service::upload`] |
//! | `download(key)` | [`Service::download`] |
//! | `delete(key)` | [`Service::delete`] |
//! | `exist?(key)` | [`Service::exists`] |
//! | `url(...)` and signed URLs | [`crate::SignedUrl`] (the app signs and routes; this crate checks) |
//! | direct uploads | [`crate::DirectUpload`] + [`Service::accept_direct_upload`] |
//! | variants in `ActiveStorage::Variant` | [`Service::variant`] |
//!
//! A missing key is `404 Not Found`, Rails' `ActiveStorage::FileNotFoundError`;
//! a key that tries to leave the service's namespace is `400 Bad Request`.
//! A disk write failure is a `500`, because the application cannot fix it.
//!
//! Keys are one or more `/`-separated segments. A segment may not be empty,
//! `.` or `..`, and may not contain `\`, `:` or NUL: that is what keeps a
//! key from addressing another directory on Windows as well as on Unix.
//!
//! ```
//! use iron_storage::{Blob, Service};
//!
//! async fn store(service: &dyn Service, blob: &Blob, bytes: &[u8]) -> iron_storage::Result<()> {
//!     service.upload(blob, bytes).await
//! }
//! ```

use crate::blob::{Blob, Transformer, Variant};
use crate::signed::{now_seconds, DirectUpload, Signer};
use crate::{Error, Result};

/// The operations every storage backend provides, and the variant seam.
///
/// Implemented by [`crate::DiskService`] and [`crate::MemoryService`]; the
/// same tests run against both, which is the point of the trait.
///
/// # Examples
///
/// A service is used through the trait, so disk and memory are
/// interchangeable:
///
/// ```
/// use iron_storage::{Blob, Service};
///
/// async fn store(service: &dyn Service, blob: &Blob, bytes: &[u8]) -> iron_storage::Result<()> {
///     service.upload(blob, bytes).await?;
///     assert!(service.exists(&blob.key).await?);
///     Ok(())
/// }
/// ```
#[iron::async_trait]
pub trait Service: Send + Sync + std::fmt::Debug {
    /// Store `bytes` under `blob.key`.
    ///
    /// An existing key is replaced, as ActiveStorage's `upload` does; the
    /// key comes from the blob, so a caller cannot overwrite another
    /// application's blob by choosing a key.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{Blob, MemoryService, Service};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron_storage::Result<()> {
    /// let service = MemoryService::new();
    /// let blob = Blob::new("greeting.txt", "text/plain", b"hello");
    /// service.upload(&blob, b"hello").await?;
    /// assert_eq!(service.download(&blob.key).await?, b"hello");
    /// # Ok(())
    /// # }
    /// ```
    async fn upload(&self, blob: &Blob, bytes: &[u8]) -> Result<()>;

    /// Read the bytes stored under `key`, or report a missing key.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{Blob, MemoryService, Service};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron_storage::Result<()> {
    /// let service = MemoryService::new();
    /// let blob = Blob::new("greeting.txt", "text/plain", b"hello");
    /// service.upload(&blob, b"hello").await?;
    ///
    /// assert_eq!(service.download(&blob.key).await?, b"hello");
    /// assert!(service.download("missing.txt").await.is_err());
    /// # Ok(())
    /// # }
    /// ```
    async fn download(&self, key: &str) -> Result<Vec<u8>>;

    /// Remove `key`, or report that it does not exist.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{Blob, MemoryService, Service};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron_storage::Result<()> {
    /// let service = MemoryService::new();
    /// let blob = Blob::new("greeting.txt", "text/plain", b"hello");
    /// service.upload(&blob, b"hello").await?;
    /// service.delete(&blob.key).await?;
    /// assert!(!service.exists(&blob.key).await?);
    /// # Ok(())
    /// # }
    /// ```
    async fn delete(&self, key: &str) -> Result<()>;

    /// Whether `key` is stored. An invalid key is an error, not `false`:
    /// it names something this service cannot have stored.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{Blob, MemoryService, Service};
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron_storage::Result<()> {
    /// let service = MemoryService::new();
    /// let blob = Blob::new("greeting.txt", "text/plain", b"hello");
    /// assert!(!service.exists(&blob.key).await?);
    ///
    /// service.upload(&blob, b"hello").await?;
    /// assert!(service.exists(&blob.key).await?);
    /// # Ok(())
    /// # }
    /// ```
    async fn exists(&self, key: &str) -> Result<bool>;

    /// Store a variant of `blob`, or return the one already stored.
    ///
    /// This is the framework's half of Rails' `blob.variant(...).processed`:
    /// the original is downloaded, `transformer` produces the variant's
    /// bytes (image processing in Rails is the application's gem), and the
    /// result is stored under `variants/<blob.key>/<name>/<filename>`.
    /// The derived key is deterministic, so a second call finds the
    /// variant and does not run the transformer again, as Rails memoises a
    /// processed variant.
    ///
    /// A variant of a missing blob is `404`; the original is downloaded
    /// first, and that is where the error comes from.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{Blob, MemoryService, Service, Transformer, Variant};
    ///
    /// struct Uppercase;
    ///
    /// impl Transformer for Uppercase {
    ///     fn transform(&self, bytes: &[u8]) -> iron_storage::Result<Vec<u8>> {
    ///         Ok(bytes.to_ascii_uppercase())
    ///     }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron_storage::Result<()> {
    /// let service = MemoryService::new();
    /// let blob = Blob::with_key("photos/a.png", "a.png", "image/png", b"png");
    /// service.upload(&blob, b"png").await?;
    ///
    /// let thumb = service
    ///     .variant(&blob, &Variant::new("thumb"), &Uppercase)
    ///     .await?;
    /// assert_eq!(thumb.key, "variants/photos/a.png/thumb/thumb_a.png");
    /// assert_eq!(service.download(&thumb.key).await?, b"PNG");
    /// # Ok(())
    /// # }
    /// ```
    async fn variant(
        &self,
        blob: &Blob,
        variant: &Variant,
        transformer: &dyn Transformer,
    ) -> Result<Blob> {
        let key = variant.key_for(blob);
        let filename = variant.filename_for(blob);
        if self.exists(&key).await? {
            let bytes = self.download(&key).await?;
            return Ok(Blob::with_key(
                key,
                filename,
                blob.content_type.clone(),
                &bytes,
            ));
        }
        let original = self.download(&blob.key).await?;
        let transformed = transformer.transform(&original)?;
        let derived = Blob::with_key(key, filename, blob.content_type.clone(), &transformed);
        self.upload(&derived, &transformed).await?;
        Ok(derived)
    }

    /// Check a signed direct-upload token and store the bytes it covers.
    ///
    /// This is the storage half of Rails' direct-upload flow. The
    /// application builds a [`DirectUpload`] for a key and hands its URL to
    /// the browser; the upload endpoint (the application's) calls this with
    /// the request's content type and bytes. The signature, expiry,
    /// content type and maximum length are checked before anything is
    /// written, so a tampered or oversized request stores nothing. The
    /// returned blob carries the key, the signed content type and the
    /// checksum of the bytes.
    ///
    /// There is no built-in upload endpoint: the route, the authentication
    /// and the browser client belong to the application.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{DirectUpload, MemoryService, Service, Signer};
    ///
    /// struct TestSigner;
    ///
    /// impl Signer for TestSigner {
    ///     fn sign(&self, data: &[u8]) -> String {
    ///         format!("{}", data.len())
    ///     }
    /// }
    ///
    /// # #[tokio::main]
    /// # async fn main() -> iron_storage::Result<()> {
    /// let service = MemoryService::new();
    /// let expires = (iron::time::now_unix() + 300) as u64;
    /// let upload = DirectUpload::new(
    ///     "uploads/a.txt",
    ///     "text/plain",
    ///     8,
    ///     expires,
    ///     &TestSigner,
    /// )?;
    /// let blob = service
    ///     .accept_direct_upload(&upload, "text/plain", b"hello", &TestSigner)
    ///     .await?;
    /// assert_eq!(blob.key, "uploads/a.txt");
    /// assert_eq!(service.download("uploads/a.txt").await?, b"hello");
    /// # Ok(())
    /// # }
    /// ```
    async fn accept_direct_upload(
        &self,
        upload: &DirectUpload,
        content_type: &str,
        bytes: &[u8],
        signer: &dyn Signer,
    ) -> Result<Blob> {
        let blob = upload
            .accept(content_type, bytes, signer, now_seconds())
            .map_err(|error| error.to_error())?;
        self.upload(&blob, bytes).await?;
        Ok(blob)
    }
}

/// Check a key before a service uses it as a relative path or a map key.
///
/// The rules are the ones in the module docs: at least one segment, and
/// every segment non-empty, not `.` or `..`, without `\`, `:` or NUL.
pub(crate) fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() || key.contains('\0') {
        return Err(invalid_key(key));
    }
    for segment in key.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.contains('\\')
            || segment.contains(':')
        {
            return Err(invalid_key(key));
        }
    }
    Ok(())
}

/// A key that is outside the service's namespace.
pub(crate) fn invalid_key(key: &str) -> Error {
    Error::bad_request(format!("invalid ActiveStorage key `{key}`"))
}

/// Rails' `ActiveStorage::FileNotFoundError` as an iron error.
pub(crate) fn not_found(key: &str) -> Error {
    Error::not_found(format!(
        "ActiveStorage::FileNotFoundError: no blob is stored under `{key}`"
    ))
}
