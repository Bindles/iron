//! Signed URLs and direct-upload tokens: the application's half of
//! ActiveStorage's `url` and direct-upload flow.
//!
//! This module builds and checks strings; it opens no socket and parses no
//! HTTP request. A server maps its route to a key, takes `expires` and
//! `signature` from the query, calls [`SignedUrl::parse`] and
//! [`SignedUrl::verify`], and answers with the blob. A direct upload works
//! the same way: the server builds a [`DirectUpload`], hands its
//! [`url`](DirectUpload::url) to the browser, and later calls
//! [`Service::accept_direct_upload`](crate::Service::accept_direct_upload)
//! with the bytes the browser sent.
//!
//! ## The signer
//!
//! A [`Signer`] is supplied by the application. Production uses an HMAC
//! (SHA-256 or better) with a secret the application manages; this crate
//! ships no cryptographic hash, so it cannot pretend to. The only
//! implementation here is a deterministic test double, hidden from the
//! documented API: FNV-1a is fast and stable, but it is not a MAC and must
//! never protect a real URL.
//!
//! ## The checksum choice
//!
//! [`crate::checksum`] stays FNV-1a. It is a cache fingerprint, not a
//! security token: it recognises identical bytes, and it is not used for
//! signing. URL and upload signatures go through [`Signer`] instead, so the
//! choice of digest and the choice of key are the application's.
//!
//! ```
//! use iron_storage::{Blob, SignedUrl, Signer};
//!
//! struct TestSigner;
//! impl Signer for TestSigner {
//!     fn sign(&self, data: &[u8]) -> String {
//!         data.iter().map(|byte| format!("{byte:02x}")).collect()
//!     }
//! }
//!
//! let blob = Blob::new("greeting.txt", "text/plain", b"hello");
//! let url = SignedUrl::for_get(blob.key.as_str(), 300, &TestSigner)?;
//! assert!(url.url("/blobs").contains("expires=300"));
//! # Ok::<(), iron_storage::Error>(())
//! ```

use std::fmt;

use iron::time::now_unix;

use crate::blob::Blob;
use crate::service::validate_key;
use crate::{Error, Result};

/// The application's signing function, as `ActiveStorage::Service#url`'s
/// secret is the application's.
///
/// `sign` returns the text a URL carries; `verify` compares it in constant
/// time by default. A production implementation is an HMAC over the bytes;
/// the trait is small so an application can supply one without this crate
/// choosing a cryptographic dependency for it.
///
/// # Examples
///
/// ```
/// use iron_storage::Signer;
///
/// struct TestSigner;
///
/// impl Signer for TestSigner {
///     fn sign(&self, data: &[u8]) -> String {
///         data.iter().map(|byte| format!("{byte:02x}")).collect()
///     }
/// }
///
/// let signer = TestSigner;
/// assert!(signer.verify(b"abc", &signer.sign(b"abc")));
/// ```
pub trait Signer: Send + Sync {
    /// Sign `data`, returning the signature a URL carries.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_storage::Signer;
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// fn signature(signer: &dyn Signer, data: &[u8]) -> String {
    ///     signer.sign(data)
    /// }
    /// ```
    fn sign(&self, data: &[u8]) -> String;

    /// Whether `signature` is the signature of `data`.
    ///
    /// The default compares the supplied signature with [`Signer::sign`] in
    /// constant time. A signer whose signatures are not plain text (or that
    /// wants to verify without recomputing) overrides it.
    /// # Examples
    ///
    /// ```
    /// # use iron_storage::Signer;
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// fn trusted(signer: &dyn Signer, data: &[u8], signature: &str) -> bool {
    ///     signer.verify(data, signature)
    /// }
    /// ```
    fn verify(&self, data: &[u8], signature: &str) -> bool {
        constant_time_eq(self.sign(data).as_bytes(), signature.as_bytes())
    }
}

/// Non-production helpers for the storage tests.
///
/// Nothing here is part of the supported API. The types exist so the
/// integration tests have a deterministic [`Signer`](super::Signer) without
/// adding a cryptography dependency; production supplies an HMAC.
#[doc(hidden)]
pub mod testing {
    use super::Signer;

    /// A deterministic test signer: FNV-1a keyed by a secret.
    ///
    /// **This is not a MAC and must never protect a production URL.** FNV-1a
    /// is not collision-resistant and the construction is invertible; it
    /// exists so the storage tests have a stable signer without a
    /// cryptographic dependency. An application supplies its own
    /// [`Signer`](super::Signer) (an HMAC) in production.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct KeyedFnvSigner {
        seed: u64,
    }

    impl KeyedFnvSigner {
        /// A signer keyed by `secret`.
        pub fn new(secret: &str) -> KeyedFnvSigner {
            let mut seed: u64 = 0xcbf2_9ce4_8422_2325;
            for byte in secret.bytes() {
                seed ^= u64::from(byte);
                seed = seed.wrapping_mul(0x0000_0100_0000_01b3);
            }
            KeyedFnvSigner { seed }
        }

        /// The keyed starting value, for a caller that records it.
        pub fn seed(&self) -> u64 {
            self.seed
        }
    }

    impl Signer for KeyedFnvSigner {
        fn sign(&self, data: &[u8]) -> String {
            let mut hash = self.seed;
            for byte in data {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            format!("{hash:016x}")
        }
    }
}

/// Why a signed URL or direct-upload token was refused.
///
/// The variants are the four cases a server has to tell apart: a client
/// that forgot a parameter, a malformed one, an expired token, and a token
/// whose bytes were changed. [`SignedUrlError::to_error`] maps them to the
/// framework error a controller can return unchanged.
///
/// # Examples
///
/// ```
/// use iron_storage::SignedUrlError;
///
/// let error = SignedUrlError::Missing("expires");
/// assert_eq!(error.to_string(), "the signed request is missing `expires`");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignedUrlError {
    /// A required part (`key`, `method`, `expires`, `signature`,
    /// `content_type` or `max_bytes`) is empty or absent.
    Missing(&'static str),
    /// A part is present but cannot be parsed: a non-numeric expiry or
    /// length, or a key that is not a valid storage key.
    Malformed(&'static str),
    /// The URL's expiry is before the current time.
    Expired {
        /// The expiry the URL carries, in Unix seconds.
        expires: u64,
        /// The time the check ran, in Unix seconds.
        now: u64,
    },
    /// The signature does not cover these bytes.
    InvalidSignature,
    /// The URL was signed for another method (`GET` versus `PUT`).
    WrongMethod {
        /// The method the URL was signed for.
        expected: String,
        /// The method the request used.
        actual: String,
    },
    /// The upload is larger than the length the token signed.
    TooLarge {
        /// The maximum length the token signed.
        declared: u64,
        /// The number of bytes supplied.
        actual: u64,
    },
    /// The upload's content type is not the one the token signed.
    ContentTypeMismatch {
        /// The content type the token signed.
        declared: String,
        /// The content type supplied with the bytes.
        actual: String,
    },
}

impl SignedUrlError {
    /// The framework error a controller can return for this failure.
    ///
    /// A missing or malformed part and a content-type mismatch are `400`;
    /// an expired, tampered or wrong-method token is `403`; an oversized
    /// upload is `413`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::SignedUrlError;
    ///
    /// assert_eq!(SignedUrlError::Missing("key").to_error().status().code(), 400);
    /// assert_eq!(SignedUrlError::InvalidSignature.to_error().status().code(), 403);
    /// let too_large = SignedUrlError::TooLarge { declared: 1, actual: 2 };
    /// assert_eq!(too_large.to_error().status().code(), 413);
    /// ```
    pub fn to_error(&self) -> Error {
        match self {
            SignedUrlError::Missing(_)
            | SignedUrlError::Malformed(_)
            | SignedUrlError::ContentTypeMismatch { .. } => Error::bad_request(self.to_string()),
            SignedUrlError::Expired { .. }
            | SignedUrlError::InvalidSignature
            | SignedUrlError::WrongMethod { .. } => Error::forbidden(self.to_string()),
            SignedUrlError::TooLarge { .. } => Error::payload_too_large(self.to_string()),
        }
    }
}

impl fmt::Display for SignedUrlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignedUrlError::Missing(part) => {
                write!(formatter, "the signed request is missing `{part}`")
            }
            SignedUrlError::Malformed(part) => {
                write!(formatter, "the signed request's `{part}` is malformed")
            }
            SignedUrlError::Expired { expires, now } => write!(
                formatter,
                "the signed request expired at {expires} (now {now})"
            ),
            SignedUrlError::InvalidSignature => {
                write!(formatter, "the signed request's signature does not match")
            }
            SignedUrlError::WrongMethod { expected, actual } => write!(
                formatter,
                "the signed request is for {expected}, not {actual}"
            ),
            SignedUrlError::TooLarge { declared, actual } => write!(
                formatter,
                "the direct upload is {actual} bytes, above the signed maximum of {declared}"
            ),
            SignedUrlError::ContentTypeMismatch { declared, actual } => write!(
                formatter,
                "the direct upload is `{actual}`, not the signed `{declared}`"
            ),
        }
    }
}

impl std::error::Error for SignedUrlError {}

/// A GET URL signed for one key and one expiry.
///
/// The signature covers `key`, `expires` and the HTTP method, so changing
/// any of them invalidates it. The URL form is
/// `<base>/<key>?expires=<unix>&signature=<text>`; a server takes the key
/// from its route and the two values from the query, then calls
/// [`SignedUrl::parse`] and [`SignedUrl::verify`].
///
/// # Examples
///
/// ```
/// use iron_storage::{SignedUrl, Signer};
///
/// # struct TestSigner;
/// # impl Signer for TestSigner {
/// #     fn sign(&self, data: &[u8]) -> String {
/// #         data.iter().map(|byte| format!("{byte:02x}")).collect()
/// #     }
/// # }
/// let url = SignedUrl::for_get("uploads/greeting.txt", 300, &TestSigner)?;
/// assert_eq!(url.key(), "uploads/greeting.txt");
/// # Ok::<(), iron_storage::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedUrl {
    key: String,
    method: String,
    expires: u64,
    signature: String,
}

impl SignedUrl {
    /// Sign `key` for `method` until `expires` (Unix seconds).
    ///
    /// The key is checked before it is signed, so a URL is never built for
    /// a key the services would refuse.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{SignedUrl, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let url = SignedUrl::new("uploads/greeting.txt", "get", 300, &TestSigner)?;
    /// assert_eq!(url.method(), "GET");
    /// # Ok::<(), iron_storage::Error>(())
    /// ```
    pub fn new(
        key: impl Into<String>,
        method: &str,
        expires: u64,
        signer: &dyn Signer,
    ) -> Result<SignedUrl> {
        let key = key.into();
        validate_key(&key)?;
        let method = method.to_ascii_uppercase();
        if method.is_empty() {
            return Err(Error::bad_request(
                "a signed URL needs an HTTP method to sign",
            ));
        }
        let signature = signer.sign(url_payload(&key, expires, &method).as_bytes());
        Ok(SignedUrl {
            key,
            method,
            expires,
            signature,
        })
    }

    /// A signed `GET` URL, the common case.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{SignedUrl, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let url = SignedUrl::for_get("uploads/greeting.txt", 300, &TestSigner)?;
    /// assert_eq!(url.method(), "GET");
    /// # Ok::<(), iron_storage::Error>(())
    /// ```
    pub fn for_get(key: impl Into<String>, expires: u64, signer: &dyn Signer) -> Result<SignedUrl> {
        SignedUrl::new(key, "GET", expires, signer)
    }

    /// Read a URL's parts without checking the signature yet.
    ///
    /// A missing part is [`SignedUrlError::Missing`], a non-numeric expiry
    /// or an invalid key is [`SignedUrlError::Malformed`]. The method is
    /// upper-cased, so a route that names `get` and a URL signed for `GET`
    /// agree. Call [`SignedUrl::verify`] before handing out bytes.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::SignedUrl;
    ///
    /// let url = SignedUrl::parse("uploads/greeting.txt", "get", "300", "abc123")?;
    /// assert_eq!(url.method(), "GET");
    /// assert_eq!(url.expires(), 300);
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn parse(
        key: &str,
        method: &str,
        expires: &str,
        signature: &str,
    ) -> std::result::Result<SignedUrl, SignedUrlError> {
        if key.is_empty() {
            return Err(SignedUrlError::Missing("key"));
        }
        validate_key(key).map_err(|_| SignedUrlError::Malformed("key"))?;
        if method.is_empty() {
            return Err(SignedUrlError::Missing("method"));
        }
        if expires.is_empty() {
            return Err(SignedUrlError::Missing("expires"));
        }
        if signature.is_empty() {
            return Err(SignedUrlError::Missing("signature"));
        }
        let expires = expires
            .parse::<u64>()
            .map_err(|_| SignedUrlError::Malformed("expires"))?;
        Ok(SignedUrl {
            key: key.to_string(),
            method: method.to_ascii_uppercase(),
            expires,
            signature: signature.to_string(),
        })
    }

    /// The key this URL signs.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::SignedUrl;
    ///
    /// let url = SignedUrl::parse("uploads/greeting.txt", "GET", "300", "abc123")?;
    /// assert_eq!(url.key(), "uploads/greeting.txt");
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The method this URL signs.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::SignedUrl;
    ///
    /// let url = SignedUrl::parse("uploads/greeting.txt", "GET", "300", "abc123")?;
    /// assert_eq!(url.method(), "GET");
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn method(&self) -> &str {
        &self.method
    }

    /// The expiry, in Unix seconds.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::SignedUrl;
    ///
    /// let url = SignedUrl::parse("uploads/greeting.txt", "GET", "300", "abc123")?;
    /// assert_eq!(url.expires(), 300);
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn expires(&self) -> u64 {
        self.expires
    }

    /// The signature text.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::SignedUrl;
    ///
    /// let url = SignedUrl::parse("uploads/greeting.txt", "GET", "300", "abc123")?;
    /// assert_eq!(url.signature(), "abc123");
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn signature(&self) -> &str {
        &self.signature
    }

    /// Check this URL for the method it was signed for.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{SignedUrl, SignedUrlError, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let url = SignedUrl::for_get("uploads/greeting.txt", 300, &TestSigner).unwrap();
    /// assert_eq!(url.verify(&TestSigner, 100), Ok(()));
    /// assert!(matches!(
    ///     url.verify(&TestSigner, 301),
    ///     Err(SignedUrlError::Expired { .. })
    /// ));
    /// ```
    pub fn verify(&self, signer: &dyn Signer, now: u64) -> std::result::Result<(), SignedUrlError> {
        self.verify_for(&self.method, signer, now)
    }

    /// Check this URL against `method`, the request's method.
    ///
    /// The method is compared first, so a `PUT` token replayed as a `GET`
    /// is [`SignedUrlError::WrongMethod`] rather than a signature failure.
    /// The expiry is inclusive: a URL whose expiry equals `now` still
    /// works.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{SignedUrl, SignedUrlError, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let url = SignedUrl::for_get("uploads/greeting.txt", 300, &TestSigner).unwrap();
    /// assert_eq!(url.verify_for("GET", &TestSigner, 100), Ok(()));
    /// assert!(matches!(
    ///     url.verify_for("PUT", &TestSigner, 100),
    ///     Err(SignedUrlError::WrongMethod { .. })
    /// ));
    /// ```
    pub fn verify_for(
        &self,
        method: &str,
        signer: &dyn Signer,
        now: u64,
    ) -> std::result::Result<(), SignedUrlError> {
        if !self.method.eq_ignore_ascii_case(method) {
            return Err(SignedUrlError::WrongMethod {
                expected: self.method.clone(),
                actual: method.to_ascii_uppercase(),
            });
        }
        if now > self.expires {
            return Err(SignedUrlError::Expired {
                expires: self.expires,
                now,
            });
        }
        if !signer.verify(
            url_payload(&self.key, self.expires, &self.method).as_bytes(),
            &self.signature,
        ) {
            return Err(SignedUrlError::InvalidSignature);
        }
        Ok(())
    }

    /// The URL form, `<base>/<key>?expires=<unix>&signature=<text>`.
    ///
    /// `base` is the application's route prefix (for example
    /// `/blobs`); a trailing `/` is not doubled.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{SignedUrl, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let url = SignedUrl::for_get("uploads/greeting.txt", 300, &TestSigner)?;
    /// assert!(url.url("/blobs").starts_with("/blobs/uploads/greeting.txt?expires=300"));
    /// # Ok::<(), iron_storage::Error>(())
    /// ```
    pub fn url(&self, base: &str) -> String {
        format!(
            "{}/{}?expires={}&signature={}",
            base.trim_end_matches('/'),
            encode_path(&self.key),
            self.expires,
            self.signature
        )
    }
}

/// A signed `PUT` token for one direct upload.
///
/// The signature covers the key, the expiry, `PUT`, the content type and
/// the maximum length, so a browser cannot upload different bytes under a
/// different key or type. The server builds the token, gives the browser
/// [`DirectUpload::url`], and later calls
/// [`Service::accept_direct_upload`](crate::Service::accept_direct_upload)
/// with the request's content type and bytes.
///
/// There is no built-in upload endpoint: the application owns that route,
/// exactly as Rails' direct uploads are a controller and a JavaScript
/// client, not a storage-backend feature.
///
/// # Examples
///
/// ```
/// use iron_storage::{DirectUpload, Signer};
///
/// # struct TestSigner;
/// # impl Signer for TestSigner {
/// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
/// # }
/// let upload = DirectUpload::new("uploads/a.txt", "text/plain", 8, 300, &TestSigner)?;
/// assert_eq!(upload.max_bytes(), 8);
/// # Ok::<(), iron_storage::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectUpload {
    key: String,
    content_type: String,
    max_bytes: u64,
    expires: u64,
    signature: String,
}

impl DirectUpload {
    /// Sign a `PUT` for `key`, `content_type` and at most `max_bytes` bytes.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{DirectUpload, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let upload = DirectUpload::new("uploads/a.txt", "text/plain", 8, 300, &TestSigner)?;
    /// assert_eq!(upload.content_type(), "text/plain");
    /// # Ok::<(), iron_storage::Error>(())
    /// ```
    pub fn new(
        key: impl Into<String>,
        content_type: impl Into<String>,
        max_bytes: u64,
        expires: u64,
        signer: &dyn Signer,
    ) -> Result<DirectUpload> {
        let key = key.into();
        validate_key(&key)?;
        let content_type = content_type.into();
        if content_type.trim().is_empty() {
            return Err(Error::bad_request(
                "a direct upload needs a content type to sign",
            ));
        }
        let signature =
            signer.sign(upload_payload(&key, expires, &content_type, max_bytes).as_bytes());
        Ok(DirectUpload {
            key,
            content_type,
            max_bytes,
            expires,
            signature,
        })
    }

    /// Read a token's parts without checking the signature.
    ///
    /// `max_bytes` and `expires` are strings, as a query carries them; a
    /// missing or non-numeric value is one of the typed errors.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::DirectUpload;
    ///
    /// let upload = DirectUpload::parse(
    ///     "uploads/a.txt", "text/plain", "8", "300", "abc123",
    /// )?;
    /// assert_eq!(upload.max_bytes(), 8);
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn parse(
        key: &str,
        content_type: &str,
        max_bytes: &str,
        expires: &str,
        signature: &str,
    ) -> std::result::Result<DirectUpload, SignedUrlError> {
        if key.is_empty() {
            return Err(SignedUrlError::Missing("key"));
        }
        validate_key(key).map_err(|_| SignedUrlError::Malformed("key"))?;
        if content_type.is_empty() {
            return Err(SignedUrlError::Missing("content_type"));
        }
        if max_bytes.is_empty() {
            return Err(SignedUrlError::Missing("max_bytes"));
        }
        if expires.is_empty() {
            return Err(SignedUrlError::Missing("expires"));
        }
        if signature.is_empty() {
            return Err(SignedUrlError::Missing("signature"));
        }
        let max_bytes = max_bytes
            .parse::<u64>()
            .map_err(|_| SignedUrlError::Malformed("max_bytes"))?;
        let expires = expires
            .parse::<u64>()
            .map_err(|_| SignedUrlError::Malformed("expires"))?;
        Ok(DirectUpload {
            key: key.to_string(),
            content_type: content_type.to_string(),
            max_bytes,
            expires,
            signature: signature.to_string(),
        })
    }

    /// The key the uploaded bytes are stored under.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::DirectUpload;
    ///
    /// let upload = DirectUpload::parse("uploads/a.txt", "text/plain", "8", "300", "abc123")?;
    /// assert_eq!(upload.key(), "uploads/a.txt");
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The exact `Content-Type` the upload must send.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::DirectUpload;
    ///
    /// let upload = DirectUpload::parse("uploads/a.txt", "text/plain", "8", "300", "abc123")?;
    /// assert_eq!(upload.content_type(), "text/plain");
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// The largest body the token accepts, in bytes.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::DirectUpload;
    ///
    /// let upload = DirectUpload::parse("uploads/a.txt", "text/plain", "8", "300", "abc123")?;
    /// assert_eq!(upload.max_bytes(), 8);
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    /// The Unix second after which the token is refused (inclusive).
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::DirectUpload;
    ///
    /// let upload = DirectUpload::parse("uploads/a.txt", "text/plain", "8", "300", "abc123")?;
    /// assert_eq!(upload.expires(), 300);
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn expires(&self) -> u64 {
        self.expires
    }

    /// The signature over the key, expiry, method, content type and limit.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::DirectUpload;
    ///
    /// let upload = DirectUpload::parse("uploads/a.txt", "text/plain", "8", "300", "abc123")?;
    /// assert_eq!(upload.signature(), "abc123");
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn signature(&self) -> &str {
        &self.signature
    }

    /// Check the expiry and the signature.
    ///
    /// The signature covers `PUT`, so a token is never valid for another
    /// method. The expiry is inclusive, like a signed URL's.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{DirectUpload, SignedUrlError, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let upload = DirectUpload::new("uploads/a.txt", "text/plain", 8, 300, &TestSigner).unwrap();
    /// assert_eq!(upload.verify(&TestSigner, 100), Ok(()));
    /// assert!(matches!(
    ///     upload.verify(&TestSigner, 301),
    ///     Err(SignedUrlError::Expired { .. })
    /// ));
    /// ```
    pub fn verify(&self, signer: &dyn Signer, now: u64) -> std::result::Result<(), SignedUrlError> {
        if now > self.expires {
            return Err(SignedUrlError::Expired {
                expires: self.expires,
                now,
            });
        }
        let payload = upload_payload(&self.key, self.expires, &self.content_type, self.max_bytes);
        if !signer.verify(payload.as_bytes(), &self.signature) {
            return Err(SignedUrlError::InvalidSignature);
        }
        Ok(())
    }

    /// Build the blob a checked upload stores, without storing it.
    ///
    /// The signature is checked first, then the content type (compared
    /// case-insensitively, as a media type is), then the length. The
    /// filename is the key's last segment, because a direct upload has no
    /// separate filename field in the signed data.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{DirectUpload, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let upload = DirectUpload::new("uploads/a.txt", "text/plain", 8, 300, &TestSigner).unwrap();
    /// let blob = upload.accept("text/plain", b"hello", &TestSigner, 100)?;
    /// assert_eq!(blob.key, "uploads/a.txt");
    /// # Ok::<(), iron_storage::SignedUrlError>(())
    /// ```
    pub fn accept(
        &self,
        content_type: &str,
        bytes: &[u8],
        signer: &dyn Signer,
        now: u64,
    ) -> std::result::Result<Blob, SignedUrlError> {
        self.verify(signer, now)?;
        if !self.content_type.eq_ignore_ascii_case(content_type) {
            return Err(SignedUrlError::ContentTypeMismatch {
                declared: self.content_type.clone(),
                actual: content_type.to_string(),
            });
        }
        let actual = bytes.len() as u64;
        if actual > self.max_bytes {
            return Err(SignedUrlError::TooLarge {
                declared: self.max_bytes,
                actual,
            });
        }
        let filename = self
            .key
            .rsplit('/')
            .next()
            .unwrap_or(self.key.as_str())
            .to_string();
        Ok(Blob::with_key(
            self.key.clone(),
            filename,
            self.content_type.clone(),
            bytes,
        ))
    }

    /// The token as a URL: `<base>/<key>?expires=…&content_type=…&max_bytes=…&signature=…`.
    ///
    /// The content type is percent-encoded so a parameter such as
    /// `text/plain; charset=utf-8` survives the query; the server's query
    /// parser decodes it before [`DirectUpload::parse`].
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_storage::{DirectUpload, Signer};
    ///
    /// # struct TestSigner;
    /// # impl Signer for TestSigner {
    /// #     fn sign(&self, data: &[u8]) -> String { format!("{}", data.len()) }
    /// # }
    /// let upload = DirectUpload::new("uploads/a.txt", "text/plain", 8, 300, &TestSigner)?;
    /// assert!(upload.url("/direct").starts_with("/direct/uploads/a.txt?expires=300"));
    /// # Ok::<(), iron_storage::Error>(())
    /// ```
    pub fn url(&self, base: &str) -> String {
        format!(
            "{}/{}?expires={}&content_type={}&max_bytes={}&signature={}",
            base.trim_end_matches('/'),
            encode_path(&self.key),
            self.expires,
            encode_query(&self.content_type),
            self.max_bytes,
            self.signature
        )
    }
}

/// The bytes a `GET` signature covers.
fn url_payload(key: &str, expires: u64, method: &str) -> String {
    format!("{key}\n{expires}\n{method}")
}

/// The bytes a direct-upload signature covers.
fn upload_payload(key: &str, expires: u64, content_type: &str, max_bytes: u64) -> String {
    format!("{key}\n{expires}\nPUT\n{content_type}\n{max_bytes}")
}

/// Compare two byte strings without an early exit on the first difference.
///
/// The lengths are compared first, which leaks only the signature's length;
/// that is public (a signer's output has a fixed length), and comparing
/// different lengths byte by byte would read past one of them.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in left.iter().zip(right) {
        difference |= left ^ right;
    }
    difference == 0
}

/// Percent-encode a key for a URL path, keeping the segment separators.
fn encode_path(key: &str) -> String {
    key.split('/')
        .map(encode_query)
        .collect::<Vec<_>>()
        .join("/")
}

/// Percent-encode a query value, leaving RFC 3986's unreserved characters.
fn encode_query(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// The current time in Unix seconds, or zero before the epoch.
pub(crate) fn now_seconds() -> u64 {
    now_unix().max(0) as u64
}

#[cfg(test)]
mod tests {
    use super::testing::KeyedFnvSigner;
    use super::*;

    #[test]
    fn a_changed_byte_changes_the_signature() {
        let signer = KeyedFnvSigner::new("secret");
        let signature = signer.sign(b"key\n1\nGET");
        assert_eq!(signature, signer.sign(b"key\n1\nGET"));
        assert!(signer.verify(b"key\n1\nGET", &signature));
        assert!(!signer.verify(b"key\n2\nGET", &signature));
        assert!(!signer.verify(b"key\n1\nGET", "short"));
        assert_eq!(KeyedFnvSigner::new("secret").seed(), signer.seed());
        assert_ne!(KeyedFnvSigner::new("other").seed(), signer.seed());
    }

    #[test]
    fn url_parts_are_percent_encoded() {
        let signer = KeyedFnvSigner::new("secret");
        let url = SignedUrl::for_get("uploads/my file.txt", 100, &signer).unwrap();
        assert!(
            url.url("/blobs")
                .contains("/blobs/uploads/my%20file.txt?expires=100"),
            "{}",
            url.url("/blobs")
        );

        let upload = DirectUpload::new(
            "uploads/a.txt",
            "text/plain; charset=utf-8",
            8,
            100,
            &signer,
        )
        .unwrap();
        assert!(
            upload
                .url("/direct")
                .contains("content_type=text%2Fplain%3B%20charset%3Dutf-8"),
            "{}",
            upload.url("/direct")
        );
    }

    #[test]
    fn a_missing_or_malformed_part_is_typed() {
        let key = "uploads/file.txt";
        assert_eq!(
            SignedUrl::parse("", "GET", "1", "sig").unwrap_err(),
            SignedUrlError::Missing("key")
        );
        assert_eq!(
            SignedUrl::parse(key, "", "1", "sig").unwrap_err(),
            SignedUrlError::Missing("method")
        );
        assert_eq!(
            SignedUrl::parse(key, "GET", "", "sig").unwrap_err(),
            SignedUrlError::Missing("expires")
        );
        assert_eq!(
            SignedUrl::parse(key, "GET", "1", "").unwrap_err(),
            SignedUrlError::Missing("signature")
        );
        assert_eq!(
            SignedUrl::parse("../file.txt", "GET", "1", "sig").unwrap_err(),
            SignedUrlError::Malformed("key")
        );
        assert_eq!(
            SignedUrl::parse(key, "GET", "soon", "sig").unwrap_err(),
            SignedUrlError::Malformed("expires")
        );
        assert_eq!(
            DirectUpload::parse(key, "text/plain", "", "1", "sig").unwrap_err(),
            SignedUrlError::Missing("max_bytes")
        );
        assert_eq!(
            DirectUpload::parse(key, "text/plain", "many", "1", "sig").unwrap_err(),
            SignedUrlError::Malformed("max_bytes")
        );
    }
}
