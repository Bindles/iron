//! Framework-neutral media metadata, upload limits and variant naming.
//!
//! The crate is the contract between an upload route and a storage service.
//! It validates a declared content type and size, builds a stable storage key,
//! describes named variants, and formats a signed-URL payload. It does not
//! process images, write bytes or verify a signature; those are host jobs.
//!
//! ```rust
//! use iron_media::{Media, UploadPolicy};
//!
//! let policy = UploadPolicy::default();
//! let media = Media::new(&policy, "avatar.png", "image/png", 1_024).unwrap();
//! assert_eq!(media.kind(), iron_media::MediaKind::Image);
//! assert!(media.key().as_str().starts_with("media/image/"));
//! ```
//!
//! # Limits
//!
//! - A content type is trusted for routing and key naming, not for security.
//!   Inspect the bytes in the host before serving them.
//! - A storage key is stable for the same name, content type and size. Pass a
//!   content checksum with [`Media::new_with_checksum`] when two files can
//!   share those inputs. Without a checksum, the key is not a content hash.
//! - A signed-URL payload has no signature. The host signs and verifies
//!   [`SignedUrlPayload::signing_input`] with its own secret.
//! - The in-memory store is for tests and one process. It is not durable.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::sync::Mutex;

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

/// The largest width or height a variant may request.
pub const MAX_VARIANT_EDGE: u32 = 8_192;
/// The largest number of named variants one media record may carry.
pub const MAX_VARIANTS: usize = 16;
/// The default upload limit in bytes (20 MiB).
pub const DEFAULT_MAX_BYTES: u64 = 20 * 1024 * 1024;

const MAX_FILE_NAME_BYTES: usize = 255;
const MAX_VARIANT_NAME_BYTES: usize = 40;
const MAX_KEY_BYTES: usize = 512;
const MAX_KEY_STEM_BYTES: usize = 48;

/// The broad kind of a media file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    /// An image, such as PNG, JPEG or WebP.
    Image,
    /// A video, such as MP4 or WebM.
    Video,
    /// An audio file, such as MP3 or WAV.
    Audio,
    /// Any other document, such as PDF or plain text.
    Document,
}

impl MediaKind {
    /// The lowercase directory segment used in a storage key.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_media::MediaKind::Image.as_str(), "image");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::Image => "image",
            MediaKind::Video => "video",
            MediaKind::Audio => "audio",
            MediaKind::Document => "document",
        }
    }
}

/// A normalized, lowercase MIME content type.
///
/// Parameters after `;` are ignored. The value is a display and routing hint,
/// not a guarantee about the bytes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentType(String);

impl ContentType {
    /// Parse a content type, remove parameters and normalize its case.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidContentType`] when either side of `/` is empty
    /// or contains a character that is not valid in a MIME token.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_media::ContentType;
    ///
    /// let kind = ContentType::parse(" Image/PNG; charset=binary ").unwrap();
    /// assert_eq!(kind.as_str(), "image/png");
    /// ```
    pub fn parse(input: &str) -> Result<Self> {
        let base = input
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let Some((top, sub)) = base.split_once('/') else {
            return Err(Error::InvalidContentType(input.to_string()));
        };
        if top.is_empty()
            || sub.is_empty()
            || sub.contains('/')
            || !top.bytes().all(is_mime_token)
            || !sub.bytes().all(is_mime_token)
        {
            return Err(Error::InvalidContentType(input.to_string()));
        }
        Ok(ContentType(base))
    }

    /// The normalized value, such as `image/png`.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The broad kind implied by the top-level type.
    pub fn kind(&self) -> MediaKind {
        if self.0.starts_with("image/") {
            MediaKind::Image
        } else if self.0.starts_with("video/") {
            MediaKind::Video
        } else if self.0.starts_with("audio/") {
            MediaKind::Audio
        } else {
            MediaKind::Document
        }
    }

    /// The usual file extension for a known type.
    fn extension(&self) -> Option<&'static str> {
        match self.0.as_str() {
            "image/jpeg" => Some("jpg"),
            "image/png" => Some("png"),
            "image/webp" => Some("webp"),
            "image/gif" => Some("gif"),
            "image/avif" => Some("avif"),
            "image/svg+xml" => Some("svg"),
            "application/pdf" => Some("pdf"),
            "application/json" => Some("json"),
            "application/zip" => Some("zip"),
            "text/plain" => Some("txt"),
            "text/csv" => Some("csv"),
            "video/mp4" => Some("mp4"),
            "video/webm" => Some("webm"),
            "audio/mpeg" => Some("mp3"),
            "audio/wav" => Some("wav"),
            "audio/ogg" => Some("ogg"),
            _ => None,
        }
    }
}

impl fmt::Display for ContentType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::str::FromStr for ContentType {
    type Err = Error;

    fn from_str(input: &str) -> std::result::Result<Self, Self::Err> {
        ContentType::parse(input)
    }
}

impl Serialize for ContentType {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ContentType {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        ContentType::parse(&value).map_err(de::Error::custom)
    }
}

fn is_mime_token(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-'
        )
}

/// The upload rules for one application or media field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadPolicy {
    max_bytes: u64,
    allowed: BTreeSet<ContentType>,
}

impl Default for UploadPolicy {
    fn default() -> Self {
        let mut allowed = BTreeSet::new();
        for value in [
            "image/jpeg",
            "image/png",
            "image/webp",
            "image/gif",
            "image/avif",
            "application/pdf",
            "text/plain",
            "text/csv",
        ] {
            allowed
                .insert(ContentType::parse(value).expect("the built-in content types are valid"));
        }
        Self {
            max_bytes: DEFAULT_MAX_BYTES,
            allowed,
        }
    }
}

impl UploadPolicy {
    /// Build a policy with no allowed types and a positive byte limit.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidLimit`] when `max_bytes` is zero.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_media::UploadPolicy;
    ///
    /// let policy = UploadPolicy::new(1_000)
    ///     .unwrap()
    ///     .allow("image/png")
    ///     .unwrap();
    /// assert!(policy.allows(&iron_media::ContentType::parse("image/png").unwrap()));
    /// ```
    pub fn new(max_bytes: u64) -> Result<Self> {
        if max_bytes == 0 {
            return Err(Error::InvalidLimit);
        }
        Ok(Self {
            max_bytes,
            allowed: BTreeSet::new(),
        })
    }

    /// Allow one content type.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidContentType`] when the value is not a MIME type.
    pub fn allow(mut self, content_type: &str) -> Result<Self> {
        self.allowed.insert(ContentType::parse(content_type)?);
        Ok(self)
    }

    /// Remove one content type from the allowed set.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidContentType`] when the value is not a MIME type.
    pub fn deny(mut self, content_type: &str) -> Result<Self> {
        self.allowed.remove(&ContentType::parse(content_type)?);
        Ok(self)
    }

    /// The largest accepted size in bytes.
    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    /// The allowed content types in stable order.
    pub fn allowed_types(&self) -> &BTreeSet<ContentType> {
        &self.allowed
    }

    /// Whether this policy accepts one already-parsed content type.
    pub fn allows(&self, content_type: &ContentType) -> bool {
        self.allowed.contains(content_type)
    }

    /// Validate an upload and return its broad kind.
    ///
    /// # Errors
    ///
    /// An empty file, a size above the limit or a type outside the allowlist
    /// is an error. A malformed type is an error before the policy is checked.
    pub fn validate(&self, content_type: &str, size: u64) -> Result<MediaKind> {
        let content_type = ContentType::parse(content_type)?;
        self.validate_type(&content_type, size)
    }

    /// Validate a parsed content type and a size.
    ///
    /// # Errors
    ///
    /// An empty file, a size above the limit or a type outside the allowlist
    /// is an error.
    pub fn validate_type(&self, content_type: &ContentType, size: u64) -> Result<MediaKind> {
        if size == 0 {
            return Err(Error::EmptyFile);
        }
        if size > self.max_bytes {
            return Err(Error::FileTooLarge {
                size,
                max: self.max_bytes,
            });
        }
        if !self.allowed.contains(content_type) {
            return Err(Error::DisallowedContentType(content_type.to_string()));
        }
        Ok(content_type.kind())
    }
}

/// A relative storage path.
///
/// The key never starts with `/`, never contains `..`, and contains only
/// ASCII letters, digits and `.`, `-`, `_` and `/`. A host may place it below
/// a storage root without a traversal check.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StorageKey(String);

impl StorageKey {
    /// Validate a relative storage path.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidStorageKey`] for an empty path, a path outside
    /// the character set, an empty segment or a `.`/`..` segment.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_media::StorageKey;
    ///
    /// assert!(StorageKey::new("media/image/avatar.png").is_ok());
    /// assert!(StorageKey::new("../avatar.png").is_err());
    /// ```
    pub fn new(value: &str) -> Result<Self> {
        if value.is_empty()
            || value.len() > MAX_KEY_BYTES
            || value.starts_with('/')
            || value.contains('\\')
            || value.ends_with('/')
            || value.contains("//")
        {
            return Err(Error::InvalidStorageKey(value.to_string()));
        }
        for segment in value.split('/') {
            if segment.is_empty() || segment == "." || segment == ".." {
                return Err(Error::InvalidStorageKey(value.to_string()));
            }
            if !segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
            {
                return Err(Error::InvalidStorageKey(value.to_string()));
            }
        }
        Ok(StorageKey(value.to_string()))
    }

    /// The key as a relative path.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for StorageKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::str::FromStr for StorageKey {
    type Err = Error;

    fn from_str(input: &str) -> std::result::Result<Self, Self::Err> {
        StorageKey::new(input)
    }
}

impl Serialize for StorageKey {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for StorageKey {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        StorageKey::new(&value).map_err(de::Error::custom)
    }
}

/// A source media record.
///
/// The key is derived from the display file name, normalized content type and
/// size, plus an optional content checksum. It is stable across processes and
/// runs for the same inputs. Two different files with the same inputs share a
/// key unless they supply different checksums; a store must return
/// [`Error::StorageKeyConflict`] rather than silently replace the first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Media {
    key: StorageKey,
    file_name: String,
    content_type: ContentType,
    size: u64,
    kind: MediaKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    checksum: Option<String>,
    variants: VariantSet,
}

impl<'de> Deserialize<'de> for Media {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            key: StorageKey,
            file_name: String,
            content_type: ContentType,
            size: u64,
            kind: MediaKind,
            #[serde(default)]
            checksum: Option<String>,
            variants: VariantSet,
        }

        let wire = Wire::deserialize(deserializer)?;
        if wire.size == 0 {
            return Err(de::Error::custom(Error::EmptyFile));
        }
        if wire.kind != wire.content_type.kind() {
            return Err(de::Error::custom(Error::KindMismatch {
                content_type: wire.content_type.to_string(),
            }));
        }
        let file_name = display_file_name(&wire.file_name).map_err(de::Error::custom)?;
        if file_name != wire.file_name {
            return Err(de::Error::custom(Error::InvalidFileName));
        }
        let checksum = wire
            .checksum
            .map(|value| normalize_checksum(&value))
            .transpose()
            .map_err(de::Error::custom)?;
        let key = storage_key(
            &file_name,
            &wire.content_type,
            wire.kind,
            wire.size,
            checksum.as_deref(),
        )
        .map_err(de::Error::custom)?;
        if key != wire.key {
            return Err(de::Error::custom(Error::KeyMismatch(wire.key)));
        }
        Ok(Media {
            key,
            file_name,
            content_type: wire.content_type,
            size: wire.size,
            kind: wire.kind,
            checksum,
            variants: wire.variants,
        })
    }
}

impl Media {
    /// Validate an upload and build its metadata.
    ///
    /// Only the last segment of `file_name` is kept; a path such as
    /// `../../etc/passwd` is stored as `passwd`. Control characters and an
    /// empty name are errors.
    ///
    /// # Errors
    ///
    /// Returns the policy error for a bad size or type, or
    /// [`Error::InvalidFileName`] for a name that cannot be stored.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_media::{Media, UploadPolicy};
    ///
    /// let media = Media::new(&UploadPolicy::default(), "cat.png", "image/png", 42).unwrap();
    /// assert_eq!(media.file_name(), "cat.png");
    /// ```
    pub fn new(
        policy: &UploadPolicy,
        file_name: &str,
        content_type: &str,
        size: u64,
    ) -> Result<Self> {
        Self::build(policy, file_name, content_type, size, None)
    }

    /// Validate an upload and build metadata with a content checksum.
    ///
    /// The checksum is 1 to 128 hexadecimal characters. Leading and trailing
    /// whitespace is ignored and letters are normalized to lowercase. It
    /// becomes part of the storage key, so two different files with the same
    /// name, type and size get different keys. The host computes the checksum
    /// from the bytes before it calls this method; this crate does not hash
    /// them.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Media::new`], plus
    /// [`Error::InvalidChecksum`] when the value is not hexadecimal.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_media::{Media, UploadPolicy};
    ///
    /// let checksum = "a".repeat(64);
    /// let media = Media::new_with_checksum(
    ///     &UploadPolicy::default(),
    ///     "cat.png",
    ///     "image/png",
    ///     42,
    ///     &checksum,
    /// )
    /// .unwrap();
    /// assert_eq!(media.checksum(), Some(checksum.as_str()));
    /// ```
    pub fn new_with_checksum(
        policy: &UploadPolicy,
        file_name: &str,
        content_type: &str,
        size: u64,
        checksum: &str,
    ) -> Result<Self> {
        let checksum = normalize_checksum(checksum)?;
        Self::build(policy, file_name, content_type, size, Some(checksum))
    }

    fn build(
        policy: &UploadPolicy,
        file_name: &str,
        content_type: &str,
        size: u64,
        checksum: Option<String>,
    ) -> Result<Self> {
        let content_type = ContentType::parse(content_type)?;
        let kind = policy.validate_type(&content_type, size)?;
        let file_name = display_file_name(file_name)?;
        let key = storage_key(&file_name, &content_type, kind, size, checksum.as_deref())?;
        Ok(Self {
            key,
            file_name,
            content_type,
            size,
            kind,
            checksum,
            variants: VariantSet::default(),
        })
    }

    /// Attach a validated variant set.
    #[must_use]
    pub fn with_variants(mut self, variants: VariantSet) -> Self {
        self.variants = variants;
        self
    }

    /// The stable storage key.
    pub fn key(&self) -> &StorageKey {
        &self.key
    }

    /// The display file name, with any path prefix removed.
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// The normalized content type.
    pub fn content_type(&self) -> &ContentType {
        &self.content_type
    }

    /// The upload size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The broad kind derived from the content type.
    pub fn kind(&self) -> MediaKind {
        self.kind
    }

    /// The normalized content checksum, when the upload supplied one.
    pub fn checksum(&self) -> Option<&str> {
        self.checksum.as_deref()
    }

    /// The variants declared for this media.
    pub fn variants(&self) -> &VariantSet {
        &self.variants
    }
}

/// How a variant fits the requested box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariantMode {
    /// Keep the whole image inside the box and preserve its ratio.
    Fit,
    /// Fill the box and preserve its ratio, allowing cropping.
    Fill,
    /// Crop the source to the requested box.
    Crop,
}

/// A named, bounded resize or crop request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Variant {
    name: String,
    width: u32,
    height: u32,
    mode: VariantMode,
}

impl Variant {
    /// Build a variant and validate its name and edges.
    ///
    /// A name is 1 to 40 lowercase ASCII letters, digits or single hyphens.
    /// Width and height are 1 to [`MAX_VARIANT_EDGE`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidVariantName`] or
    /// [`Error::VariantOutOfBounds`] for an invalid request.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_media::{Variant, VariantMode};
    ///
    /// let thumb = Variant::new("thumb", 160, 160, VariantMode::Fill).unwrap();
    /// assert_eq!(thumb.name(), "thumb");
    /// ```
    pub fn new(
        name: impl Into<String>,
        width: u32,
        height: u32,
        mode: VariantMode,
    ) -> Result<Self> {
        let name = name.into();
        if !is_variant_name(&name) {
            return Err(Error::InvalidVariantName(name));
        }
        if width == 0 || height == 0 || width > MAX_VARIANT_EDGE || height > MAX_VARIANT_EDGE {
            return Err(Error::VariantOutOfBounds { width, height });
        }
        Ok(Self {
            name,
            width,
            height,
            mode,
        })
    }

    /// A ratio-preserving fit inside the box.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Variant::new`].
    pub fn fit(name: impl Into<String>, width: u32, height: u32) -> Result<Self> {
        Variant::new(name, width, height, VariantMode::Fit)
    }

    /// A ratio-preserving fill of the box.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Variant::new`].
    pub fn fill(name: impl Into<String>, width: u32, height: u32) -> Result<Self> {
        Variant::new(name, width, height, VariantMode::Fill)
    }

    /// A crop to the box.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Variant::new`].
    pub fn crop(name: impl Into<String>, width: u32, height: u32) -> Result<Self> {
        Variant::new(name, width, height, VariantMode::Crop)
    }

    /// The variant name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The requested width.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The requested height.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The fit or crop mode.
    pub fn mode(&self) -> VariantMode {
        self.mode
    }
}

impl<'de> Deserialize<'de> for Variant {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            name: String,
            width: u32,
            height: u32,
            mode: VariantMode,
        }

        let wire = Wire::deserialize(deserializer)?;
        Variant::new(wire.name, wire.width, wire.height, wire.mode).map_err(de::Error::custom)
    }
}

/// An ordered set of named variants.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct VariantSet(Vec<Variant>);

impl VariantSet {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a variant.
    ///
    /// # Errors
    ///
    /// Returns [`Error::DuplicateVariant`] for a repeated name and
    /// [`Error::TooManyVariants`] when the set is full.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_media::{Variant, VariantSet};
    ///
    /// let mut set = VariantSet::new();
    /// set.push(Variant::fit("thumb", 160, 160).unwrap()).unwrap();
    /// assert_eq!(set.len(), 1);
    /// ```
    pub fn push(&mut self, variant: Variant) -> Result<()> {
        if self.0.len() >= MAX_VARIANTS {
            return Err(Error::TooManyVariants { max: MAX_VARIANTS });
        }
        if self.0.iter().any(|existing| existing.name == variant.name) {
            return Err(Error::DuplicateVariant(variant.name));
        }
        self.0.push(variant);
        Ok(())
    }

    /// The variant with this name.
    pub fn get(&self, name: &str) -> Option<&Variant> {
        self.0.iter().find(|variant| variant.name == name)
    }

    /// All variants in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &Variant> {
        self.0.iter()
    }

    /// The number of variants.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'de> Deserialize<'de> for VariantSet {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let variants = Vec::<Variant>::deserialize(deserializer)?;
        let mut set = VariantSet::new();
        for variant in variants {
            set.push(variant).map_err(de::Error::custom)?;
        }
        Ok(set)
    }
}

/// A URL payload that a host can sign and verify.
///
/// The payload is `v1.` followed by lowercase hex JSON. It contains no
/// signature and no secret. The host signs [`signing_input`](Self::signing_input)
/// and verifies the signature before it accepts the key or expiry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedUrlPayload {
    key: StorageKey,
    expires_at: u64,
    variant: Option<String>,
}

impl SignedUrlPayload {
    /// Build a payload for a key and an absolute Unix expiry in seconds.
    pub fn new(key: StorageKey, expires_at: u64) -> Self {
        Self {
            key,
            expires_at,
            variant: None,
        }
    }

    /// Add a variant name, validating its shape.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidVariantName`] for an invalid name.
    pub fn with_variant(mut self, variant: impl Into<String>) -> Result<Self> {
        let variant = variant.into();
        if !is_variant_name(&variant) {
            return Err(Error::InvalidVariantName(variant));
        }
        self.variant = Some(variant);
        Ok(self)
    }

    /// The storage key.
    pub fn key(&self) -> &StorageKey {
        &self.key
    }

    /// The absolute Unix expiry in seconds.
    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }

    /// The optional variant name.
    pub fn variant(&self) -> Option<&str> {
        self.variant.as_deref()
    }

    /// Whether the payload is expired at `now` (Unix seconds).
    ///
    /// A payload is expired at its exact expiry time.
    pub fn is_expired(&self, now: u64) -> bool {
        now >= self.expires_at
    }

    /// Check the expiry.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Expired`] when `now` is at or after the expiry.
    pub fn validate_at(&self, now: u64) -> Result<()> {
        if self.is_expired(now) {
            return Err(Error::Expired {
                expires_at: self.expires_at,
                now,
            });
        }
        Ok(())
    }

    /// Encode the payload as `v1.<hex-json>`.
    ///
    /// The result is URL-safe ASCII. It is not authenticated.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MalformedPayload`] if the JSON encoder fails, which
    /// cannot happen for this type.
    pub fn encode(&self) -> Result<String> {
        let json =
            serde_json::to_vec(self).map_err(|error| Error::MalformedPayload(error.to_string()))?;
        Ok(format!("v1.{}", hex_encode(&json)))
    }

    /// The bytes a host signs with its own secret.
    ///
    /// # Errors
    ///
    /// Returns the same error as [`encode`](Self::encode).
    pub fn signing_input(&self) -> Result<String> {
        self.encode()
    }

    /// Decode a payload produced by [`encode`](Self::encode).
    ///
    /// This checks the version, the hex, the key and the variant name. It
    /// does not verify an authentication tag.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MalformedPayload`] for a bad prefix, hex or JSON.
    pub fn decode(input: &str) -> Result<Self> {
        let Some(hex) = input.strip_prefix("v1.") else {
            return Err(Error::MalformedPayload(
                "the payload must start with `v1.`".to_string(),
            ));
        };
        let bytes =
            hex_decode(hex).ok_or_else(|| Error::MalformedPayload("invalid hex".to_string()))?;
        let payload: SignedUrlPayload = serde_json::from_slice(&bytes)
            .map_err(|error| Error::MalformedPayload(error.to_string()))?;
        if let Some(variant) = payload.variant.as_deref() {
            if !is_variant_name(variant) {
                return Err(Error::InvalidVariantName(variant.to_string()));
            }
        }
        Ok(payload)
    }
}

/// The errors this crate returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A zero-byte upload.
    EmptyFile,
    /// The upload is larger than the policy limit.
    FileTooLarge {
        /// The submitted size.
        size: u64,
        /// The permitted maximum.
        max: u64,
    },
    /// The policy rejected the content type.
    DisallowedContentType(String),
    /// The content type is not a valid MIME type.
    InvalidContentType(String),
    /// A media record's kind does not match its content type.
    KindMismatch {
        /// The content type in the record.
        content_type: String,
    },
    /// The file name is empty or unsafe.
    InvalidFileName,
    /// The storage key is not a safe relative path.
    InvalidStorageKey(String),
    /// The byte limit is zero.
    InvalidLimit,
    /// A variant name is not lowercase letters, digits and single hyphens.
    InvalidVariantName(String),
    /// A variant width or height is outside the allowed range.
    VariantOutOfBounds {
        /// The requested width.
        width: u32,
        /// The requested height.
        height: u32,
    },
    /// The variant set already has a variant with this name.
    DuplicateVariant(String),
    /// The variant set is full.
    TooManyVariants {
        /// The maximum number of variants.
        max: usize,
    },
    /// A signed-URL payload is expired.
    Expired {
        /// The payload expiry.
        expires_at: u64,
        /// The time checked.
        now: u64,
    },
    /// A signed-URL payload cannot be decoded.
    MalformedPayload(String),
    /// The stored bytes do not match the media size.
    SizeMismatch {
        /// The declared size.
        expected: u64,
        /// The bytes supplied.
        actual: u64,
    },
    /// A different object already uses this stable storage key.
    StorageKeyConflict(StorageKey),
    /// The stored key does not match the file name, type, size and checksum.
    KeyMismatch(StorageKey),
    /// A content checksum is empty, too long or not hexadecimal.
    InvalidChecksum(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyFile => formatter.write_str("the upload is empty"),
            Error::FileTooLarge { size, max } => {
                write!(formatter, "the upload is {size} bytes; the limit is {max}")
            }
            Error::DisallowedContentType(value) => {
                write!(formatter, "the content type `{value}` is not allowed")
            }
            Error::InvalidContentType(value) => {
                write!(formatter, "`{value}` is not a valid content type")
            }
            Error::KindMismatch { content_type } => {
                write!(formatter, "the media kind does not match `{content_type}`")
            }
            Error::InvalidFileName => formatter.write_str("the file name is empty or unsafe"),
            Error::InvalidStorageKey(value) => {
                write!(formatter, "`{value}` is not a safe relative storage key")
            }
            Error::InvalidLimit => formatter.write_str("the upload limit must be positive"),
            Error::InvalidVariantName(value) => {
                write!(formatter, "`{value}` is not a valid variant name")
            }
            Error::VariantOutOfBounds { width, height } => write!(
                formatter,
                "the variant size {width}x{height} is outside 1..={MAX_VARIANT_EDGE}"
            ),
            Error::DuplicateVariant(value) => {
                write!(formatter, "the variant `{value}` is already present")
            }
            Error::TooManyVariants { max } => {
                write!(formatter, "a media record may have at most {max} variants")
            }
            Error::Expired { expires_at, now } => {
                write!(
                    formatter,
                    "the payload expired at {expires_at}; now is {now}"
                )
            }
            Error::MalformedPayload(value) => write!(formatter, "bad media payload: {value}"),
            Error::SizeMismatch { expected, actual } => {
                write!(formatter, "the media says {expected} bytes; got {actual}")
            }
            Error::StorageKeyConflict(key) => {
                write!(formatter, "a different object already uses `{key}`")
            }
            Error::KeyMismatch(key) => {
                write!(
                    formatter,
                    "the media key `{key}` does not match its metadata"
                )
            }
            Error::InvalidChecksum(value) => {
                write!(
                    formatter,
                    "`{value}` is not a 1 to 128 character hex checksum"
                )
            }
        }
    }
}

impl std::error::Error for Error {}

/// The result type for this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// A store of original media bytes.
///
/// Implementations must be safe to share between threads. A host adapter can
/// put the same contract over a disk, S3 or a database.
pub trait MediaStore: Send + Sync + fmt::Debug {
    /// Store bytes for a media record.
    ///
    /// Storing the same record and bytes again is idempotent. A different
    /// record with the same stable key is [`Error::StorageKeyConflict`]. The
    /// store does not hash the bytes: it trusts the checksum in the record, so
    /// the caller must compute that checksum from `bytes`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::SizeMismatch`] when the bytes do not match the record,
    /// or [`Error::StorageKeyConflict`] when a different object owns the key.
    fn put(&self, media: &Media, bytes: &[u8]) -> Result<()>;

    /// Read one object.
    ///
    /// # Errors
    ///
    /// Returns a backend error when the store cannot be read.
    fn get(&self, key: &StorageKey) -> Result<Option<Vec<u8>>>;

    /// Read the metadata for one object.
    ///
    /// # Errors
    ///
    /// Returns a backend error when the store cannot be read.
    fn metadata(&self, key: &StorageKey) -> Result<Option<Media>>;

    /// Remove one object and report whether it existed.
    ///
    /// # Errors
    ///
    /// Returns a backend error when the store cannot be changed.
    fn remove(&self, key: &StorageKey) -> Result<bool>;

    /// The number of stored objects.
    fn len(&self) -> usize;

    /// Whether the store is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Debug, Clone)]
struct StoredMedia {
    media: Media,
    bytes: Vec<u8>,
}

/// A process-local media store for tests and small applications.
#[derive(Debug, Default)]
pub struct MemoryMediaStore {
    entries: Mutex<HashMap<String, StoredMedia>>,
}

impl MemoryMediaStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Remove every object.
    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, StoredMedia>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl MediaStore for MemoryMediaStore {
    fn put(&self, media: &Media, bytes: &[u8]) -> Result<()> {
        let actual = u64::try_from(bytes.len()).map_err(|_| Error::SizeMismatch {
            expected: media.size,
            actual: u64::MAX,
        })?;
        if actual != media.size {
            return Err(Error::SizeMismatch {
                expected: media.size,
                actual,
            });
        }
        let mut entries = self.lock();
        if let Some(existing) = entries.get(media.key.as_str()) {
            return if existing.media == *media && existing.bytes == bytes {
                Ok(())
            } else {
                Err(Error::StorageKeyConflict(media.key.clone()))
            };
        }
        entries.insert(
            media.key.as_str().to_string(),
            StoredMedia {
                media: media.clone(),
                bytes: bytes.to_vec(),
            },
        );
        Ok(())
    }

    fn get(&self, key: &StorageKey) -> Result<Option<Vec<u8>>> {
        Ok(self
            .lock()
            .get(key.as_str())
            .map(|stored| stored.bytes.clone()))
    }

    fn metadata(&self, key: &StorageKey) -> Result<Option<Media>> {
        Ok(self
            .lock()
            .get(key.as_str())
            .map(|stored| stored.media.clone()))
    }

    fn remove(&self, key: &StorageKey) -> Result<bool> {
        Ok(self.lock().remove(key.as_str()).is_some())
    }

    fn len(&self) -> usize {
        self.lock().len()
    }
}

fn display_file_name(input: &str) -> Result<String> {
    let base = input.rsplit(['/', '\\']).next().unwrap_or("");
    let base = base.trim();
    if base.is_empty()
        || base == "."
        || base == ".."
        || base.len() > MAX_FILE_NAME_BYTES
        || base.chars().any(char::is_control)
    {
        return Err(Error::InvalidFileName);
    }
    Ok(base.to_string())
}

fn storage_key(
    file_name: &str,
    content_type: &ContentType,
    kind: MediaKind,
    size: u64,
    checksum: Option<&str>,
) -> Result<StorageKey> {
    let stem = key_stem(file_name);
    let extension = content_type
        .extension()
        .map(ToOwned::to_owned)
        .or_else(|| original_extension(file_name))
        .unwrap_or_else(|| "bin".to_string());
    let mut fingerprint = format!("{file_name}\0{}\0{size}", content_type.as_str());
    if let Some(checksum) = checksum {
        fingerprint.push('\0');
        fingerprint.push_str(checksum);
    }
    let digest = fnv1a(fingerprint.as_bytes());
    StorageKey::new(&format!(
        "media/{}/{digest:016x}-{stem}.{extension}",
        kind.as_str()
    ))
}

fn normalize_checksum(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 128 || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(Error::InvalidChecksum(value.to_string()));
    }
    Ok(value.to_ascii_lowercase())
}

fn key_stem(file_name: &str) -> String {
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    let mut output = String::new();
    for character in stem.chars() {
        if character.is_ascii_alphanumeric() {
            output.push(character.to_ascii_lowercase());
        } else if !output.ends_with('-') {
            output.push('-');
        }
        if output.len() >= MAX_KEY_STEM_BYTES {
            break;
        }
    }
    let trimmed = output.trim_matches('-');
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed.to_string()
    }
}

fn original_extension(file_name: &str) -> Option<String> {
    let (_, extension) = file_name.rsplit_once('.')?;
    if extension.is_empty()
        || extension.len() > 10
        || !extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(extension.to_ascii_lowercase())
}

fn is_variant_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_VARIANT_NAME_BYTES
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    output
}

fn hex_decode(input: &str) -> Option<Vec<u8>> {
    if !input.len().is_multiple_of(2) {
        return None;
    }
    let mut output = Vec::with_capacity(input.len() / 2);
    let bytes = input.as_bytes();
    for pair in bytes.as_chunks::<2>().0 {
        let high = hex_value(pair[0])?;
        let low = hex_value(pair[1])?;
        output.push((high << 4) | low);
    }
    Some(output)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media() -> Media {
        Media::new(&UploadPolicy::default(), "Cat Photo.PNG", "image/png", 42).unwrap()
    }

    #[test]
    fn content_types_normalize_and_validate() {
        let kind = ContentType::parse(" Image/PNG; charset=binary ").unwrap();
        assert_eq!(kind.as_str(), "image/png");
        assert_eq!(kind.kind(), MediaKind::Image);
        assert!(ContentType::parse("not a type").is_err());
        assert!(ContentType::parse("image/").is_err());
        assert!(ContentType::parse("image/png/extra").is_err());
    }

    #[test]
    fn policy_rejects_empty_large_and_disallowed_files() {
        let policy = UploadPolicy::new(10).unwrap().allow("image/png").unwrap();
        assert_eq!(policy.validate("image/png", 0), Err(Error::EmptyFile));
        assert_eq!(
            policy.validate("image/png", 11),
            Err(Error::FileTooLarge { size: 11, max: 10 })
        );
        assert_eq!(
            policy.validate("text/plain", 1),
            Err(Error::DisallowedContentType("text/plain".to_string()))
        );
        assert_eq!(policy.validate("image/png", 1), Ok(MediaKind::Image));
    }

    #[test]
    fn keys_are_stable_and_safe() {
        let first = media();
        let second =
            Media::new(&UploadPolicy::default(), "Cat Photo.PNG", "image/png", 42).unwrap();
        assert_eq!(first.key(), second.key());
        assert!(first.key().as_str().starts_with("media/image/"));

        let bigger =
            Media::new(&UploadPolicy::default(), "Cat Photo.PNG", "image/png", 43).unwrap();
        assert_ne!(first.key(), bigger.key());

        let traversal = Media::new(
            &UploadPolicy::default(),
            "../../etc/passwd",
            "text/plain",
            1,
        )
        .unwrap();
        assert_eq!(traversal.file_name(), "passwd");
        assert!(!traversal.key().as_str().contains(".."));
    }

    #[test]
    fn a_content_checksum_changes_the_key_and_round_trips() {
        let first_checksum = "a".repeat(64);
        let second_checksum = "b".repeat(64);
        let first = Media::new_with_checksum(
            &UploadPolicy::default(),
            "Cat Photo.PNG",
            "image/png",
            42,
            &first_checksum,
        )
        .unwrap();
        let second = Media::new_with_checksum(
            &UploadPolicy::default(),
            "Cat Photo.PNG",
            "image/png",
            42,
            &second_checksum,
        )
        .unwrap();
        assert_ne!(first.key(), second.key());
        assert_eq!(first.checksum(), Some(first_checksum.as_str()));
        assert_eq!(
            serde_json::from_value::<Media>(serde_json::to_value(&first).unwrap()).unwrap(),
            first
        );
        assert_eq!(
            Media::new_with_checksum(
                &UploadPolicy::default(),
                "Cat Photo.PNG",
                "image/png",
                42,
                "not-hex",
            ),
            Err(Error::InvalidChecksum("not-hex".to_string()))
        );
    }

    #[test]
    fn variants_are_bounded_and_unique() {
        assert!(Variant::new("thumb", 0, 10, VariantMode::Fit).is_err());
        assert!(Variant::new("thumb", MAX_VARIANT_EDGE + 1, 10, VariantMode::Fit).is_err());
        assert!(Variant::new("Thumb", 10, 10, VariantMode::Fit).is_err());
        assert!(Variant::new("thumb-", 10, 10, VariantMode::Fit).is_err());

        let mut set = VariantSet::new();
        set.push(Variant::fit("thumb", 160, 160).unwrap()).unwrap();
        assert_eq!(
            set.push(Variant::fill("thumb", 320, 320).unwrap()),
            Err(Error::DuplicateVariant("thumb".to_string()))
        );
    }

    #[test]
    fn signed_payload_round_trips_and_expires() {
        let payload = SignedUrlPayload::new(media().key().clone(), 100)
            .with_variant("thumb")
            .unwrap();
        let encoded = payload.encode().unwrap();
        assert!(encoded.starts_with("v1."));
        let decoded = SignedUrlPayload::decode(&encoded).unwrap();
        assert_eq!(decoded, payload);
        assert_eq!(decoded.variant(), Some("thumb"));
        assert!(!decoded.is_expired(99));
        assert!(decoded.is_expired(100));
        assert_eq!(
            decoded.validate_at(100),
            Err(Error::Expired {
                expires_at: 100,
                now: 100
            })
        );
        assert!(SignedUrlPayload::decode("v2.bad").is_err());
        assert!(SignedUrlPayload::decode("v1.zz").is_err());
    }

    #[test]
    fn store_round_trips_and_checks_size() {
        let media = media();
        let store = MemoryMediaStore::new();
        assert!(store.is_empty());
        assert_eq!(
            store.put(&media, &[0; 41]),
            Err(Error::SizeMismatch {
                expected: 42,
                actual: 41
            })
        );
        store.put(&media, &[7; 42]).unwrap();
        assert_eq!(store.len(), 1);
        assert_eq!(store.get(media.key()).unwrap(), Some(vec![7; 42]));
        assert_eq!(store.metadata(media.key()).unwrap(), Some(media.clone()));
        assert!(store.remove(media.key()).unwrap());
        assert!(!store.remove(media.key()).unwrap());
        assert!(store.is_empty());
    }

    #[test]
    fn a_key_collision_is_reported_not_silently_replaced() {
        let first = media();
        let second =
            Media::new(&UploadPolicy::default(), "Cat Photo.PNG", "image/png", 42).unwrap();
        let store = MemoryMediaStore::new();
        store.put(&first, &[1; 42]).unwrap();
        assert_eq!(
            store.put(&second, &[2; 42]),
            Err(Error::StorageKeyConflict(first.key().clone()))
        );
        assert_eq!(store.get(first.key()).unwrap(), Some(vec![1; 42]));
        store.put(&first, &[1; 42]).unwrap();
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn metadata_serializes_and_validates_on_decode() {
        let original = media();
        let value = serde_json::to_value(&original).unwrap();
        assert!(value.get("key").is_some());
        assert!(value.get("file_name").is_some());
        assert!(value.get("variants").is_some());
        assert_eq!(serde_json::from_value::<Media>(value).unwrap(), original);

        let mut invalid = serde_json::to_value(media()).unwrap();
        invalid["kind"] = serde_json::json!("video");
        assert!(serde_json::from_value::<Media>(invalid).is_err());

        let mut tampered = serde_json::to_value(media()).unwrap();
        tampered["checksum"] = serde_json::json!("a".repeat(64));
        let error = serde_json::from_value::<Media>(tampered)
            .unwrap_err()
            .to_string();
        assert!(error.contains("does not match"), "{error}");

        let mut tampered = serde_json::to_value(media()).unwrap();
        tampered["key"] = serde_json::json!("media/image/0000000000000000-other.png");
        let error = serde_json::from_value::<Media>(tampered)
            .unwrap_err()
            .to_string();
        assert!(error.contains("does not match"), "{error}");
    }
}
