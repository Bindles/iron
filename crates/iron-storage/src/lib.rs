//! Rails' `ActiveStorage` for iron: uploads, disk and memory services,
//! and variants.
//!
//! A service stores bytes under a key and reads them back; disk and memory
//! are the two implementations Rails ships. A variant is a derived file
//! named by a transformation, and the transformation itself belongs to the
//! application, as `image_processing` does in Rails.
//!
//! | Rails | iron |
//! |---|---|
//! | `ActiveStorage::Blob` | [`Blob`], with a key, filename, type, size and checksum |
//! | `ActiveStorage::Service` | [`Service`] |
//! | `ActiveStorage::DiskService` | [`DiskService`] |
//! | `ActiveStorage::Service::MemoryService` | [`MemoryService`] |
//! | `ActiveStorage::Service::S3Service` | [`S3Service`] (SigV4, one bucket) |
//! | `blob.variant(...).processed` | [`Service::variant`] + [`Variant`] |
//! | `image_processing` | [`Transformer`], implemented by the application |
//! | `has_one_attached`, `has_many_attached` | [`attachments`]: explicit helpers over an [`attachments::Attachment`] row, with no association proxy |
//! | direct uploads and signed URLs | [`SignedUrl`], [`DirectUpload`] and [`Service::accept_direct_upload`]: signed tokens the application routes; no endpoint ships |
//!
//! ```no_run
//! use iron_storage::{Blob, DiskService, Service, Transformer, Variant};
//!
//! struct Uppercase;
//! impl Transformer for Uppercase {
//!     fn transform(&self, bytes: &[u8]) -> iron_storage::Result<Vec<u8>> {
//!         Ok(bytes.to_ascii_uppercase())
//!     }
//! }
//!
//! # #[tokio::main]
//! # async fn main() -> iron_storage::Result<()> {
//! let service = DiskService::new("storage")?;
//! let blob = Blob::new("greeting.txt", "text/plain", b"hello");
//! service.upload(&blob, b"hello").await?;
//! let bytes = service.download(&blob.key).await?;
//! let shout = service.variant(&blob, &Variant::new("shout"), &Uppercase).await?;
//! assert_eq!(bytes, b"hello");
//! assert_eq!(shout.byte_size, 5);
//! # Ok(())
//! # }
//! ```
//!
//! The checksum stays an FNV-1a digest rather than base64 MD5: it is a
//! cache fingerprint, not a security token. It is **not** used for URL
//! signing. [`SignedUrl`] and [`DirectUpload`] sign through an
//! application-supplied [`Signer`] (an HMAC in production), so the digest
//! choice and the secret stay the application's. [`S3Service`] signs its
//! own requests with AWS Signature Version 4 and keeps no local cache. The other
//! documented difference is the filename in a variant's key (the variant
//! name plus the sanitised filename, rather than a transformation digest).
//! A failed transformation writes nothing; a missing blob is `404`, and an
//! invalid key is `400`.
//!
//! ## Attachments
//!
//! `has_one_attached` and `has_many_attached` are the helpers in
//! [`attachments`], not a proxy on the record: a Rust struct has no
//! `record.avatar` to hook, so the caller names the record, the attachment
//! and the service explicitly. The migration
//! [`attachments::migration`] creates the row:
//!
//! ```no_run
//! use iron::orm::Database;
//! use iron_storage::{attachments, Blob, MemoryService};
//!
//! # #[tokio::main]
//! # async fn main() -> iron_storage::Result<()> {
//! let db = Database::memory();
//! db.migrate(&[attachments::migration()]).await?;
//! let service = MemoryService::new();
//! let bytes = b"png";
//! let blob = Blob::new("avatar.png", "image/png", bytes);
//! attachments::attach_one(&db, &service, "User", 7, "avatar", &blob, bytes).await?;
//! let avatar = attachments::one(&db, "User", 7, "avatar").await?;
//! assert!(avatar.is_some());
//! # Ok(())
//! # }
//! ```
//!
//! The bytes are written before the row, and a failed row write deletes
//! them; a replacement updates the row before deleting the old object. There
//! is no transaction spanning the database and the object store, so the order
//! is the guarantee, and the post-commit object delete is best-effort.
//!
//! ## Signed URLs and direct uploads
//!
//! A signed URL is a string, not an HTTP route: the application maps its
//! route to a key and calls [`SignedUrl::parse`] and [`SignedUrl::verify`].
//! A direct upload is the same shape for `PUT`: the application builds a
//! [`DirectUpload`], hands its URL to the browser, and later passes the
//! request's content type and bytes to [`Service::accept_direct_upload`],
//! which checks the signature, expiry, type and length before writing.
//! There is no built-in upload endpoint; that is the application's route.

#![deny(missing_docs)]

pub mod attachments;
pub mod blob;
pub mod disk;
pub mod memory;
pub mod s3;
pub mod service;
pub mod signed;

pub use attachments::Attachment;
pub use blob::{checksum, Blob, Transformer, Variant};
pub use disk::DiskService;
pub use memory::MemoryService;
pub use s3::{S3Config, S3Service};
pub use service::Service;
pub use signed::{DirectUpload, SignedUrl, SignedUrlError, Signer};

pub use iron::{Error, Result};
