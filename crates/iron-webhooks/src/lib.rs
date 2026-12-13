//! Framework-neutral webhook signing, delivery records and retry policy.
//!
//! A webhook is an event sent to an endpoint. The sender signs the request with
//! HMAC-SHA256 and includes a timestamp. The receiver verifies the signature and
//! rejects a timestamp outside a narrow window. The sender records every
//! delivery attempt, applies a bounded retry policy and can replay a terminal
//! delivery.
//!
//! This crate owns the contract, not the transport. It has no HTTP client, no
//! runtime and no database. A host sends the bytes and stores the records.
//!
//! # Signing
//!
//! ```
//! use iron_webhooks::{signature_header, Event, Secret};
//!
//! let secret = Secret::new("a long random secret").unwrap();
//! let event = Event::new(
//!     "evt_1",
//!     "post.created",
//!     br#"{"id":1}"#.to_vec(),
//!     1_700_000_000_000,
//! )
//! .unwrap();
//! let header = signature_header(&secret, event.created_at_ms(), event.payload());
//! assert!(header.starts_with("t=1700000000000,v1="));
//! ```
//!
//! # Limits
//!
//! - The replay guard and delivery log keep their state in memory. A process
//!   restart clears both.
//! - Retry delays have no jitter. A host that needs jitter adds it before it
//!   schedules the next attempt.
//! - A signature proves knowledge of the secret. It does not encrypt the body,
//!   so use HTTPS.
//! - The delivery log does not send requests. A worker calls
//!   [`InMemoryDeliveryLog::record_attempt`] after each try.
//! - `Secret` redacts itself from `Debug`. Its bytes are still readable through
//!   [`Secret::as_bytes`] because a signer must use them.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// The default window for a signed timestamp, in milliseconds.
pub const DEFAULT_REPLAY_WINDOW_MS: u64 = 5 * 60 * 1_000;

/// The default number of terminal or queued deliveries kept in memory.
pub const DEFAULT_DELIVERY_CAPACITY: usize = 10_000;

/// The default number of keys kept by the replay guard.
pub const DEFAULT_REPLAY_CAPACITY: usize = 10_000;

/// A webhook error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An id or topic is empty.
    EmptyName,
    /// A secret is empty.
    EmptySecret,
    /// An endpoint URL is not an absolute `http` or `https` URL.
    InvalidEndpoint,
    /// A signature is not lowercase or uppercase hex, or does not match.
    InvalidSignature,
    /// A signature header is malformed.
    InvalidHeader,
    /// The signed timestamp is outside the accepted window.
    TimestampOutOfWindow {
        /// The timestamp from the header, in Unix milliseconds.
        timestamp_ms: u64,
        /// The time used to check the header, in Unix milliseconds.
        now_ms: u64,
        /// The largest accepted distance from `now_ms`.
        window_ms: u64,
    },
    /// The replay guard has seen this key inside its window.
    Replay,
    /// The replay key is empty.
    EmptyReplayKey,
    /// The replay guard is at its key capacity.
    ReplayCapacity,
    /// A retry policy has an invalid attempt count or delay.
    InvalidRetryPolicy,
    /// The same event and endpoint are already in the delivery log.
    DuplicateDelivery,
    /// The delivery id is not in the log.
    UnknownDelivery,
    /// A delivery attempt arrived out of order.
    OutOfOrderAttempt,
    /// Only a delivered or dead-letter record can be replayed.
    NotReplayable,
    /// The delivery log is at its entry capacity.
    DeliveryCapacity,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::EmptyName => f.write_str("a webhook id or topic is empty"),
            Error::EmptySecret => f.write_str("a webhook secret is empty"),
            Error::InvalidEndpoint => {
                f.write_str("a webhook endpoint must be an absolute http or https URL")
            }
            Error::InvalidSignature => f.write_str("the webhook signature is invalid"),
            Error::InvalidHeader => f.write_str("the webhook signature header is malformed"),
            Error::TimestampOutOfWindow {
                timestamp_ms,
                now_ms,
                window_ms,
            } => write!(
                f,
                "the webhook timestamp {timestamp_ms} is outside the window around {now_ms} \
                 (allowed distance {window_ms} ms)"
            ),
            Error::Replay => f.write_str("the webhook key was already seen"),
            Error::EmptyReplayKey => f.write_str("the webhook replay key is empty"),
            Error::ReplayCapacity => f.write_str("the webhook replay guard is full"),
            Error::InvalidRetryPolicy => f.write_str("the webhook retry policy is invalid"),
            Error::DuplicateDelivery => f.write_str("the webhook delivery already exists"),
            Error::UnknownDelivery => f.write_str("the webhook delivery does not exist"),
            Error::OutOfOrderAttempt => f.write_str("the webhook delivery attempt is out of order"),
            Error::NotReplayable => {
                f.write_str("only a delivered or dead-letter webhook can be replayed")
            }
            Error::DeliveryCapacity => f.write_str("the webhook delivery log is full"),
        }
    }
}

impl std::error::Error for Error {}

/// A secret used to sign and verify a webhook.
///
/// The value is never printed by `Debug`. An empty secret is rejected, because
/// an empty HMAC key is easy to reproduce by accident.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    /// Build a secret from text.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptySecret`] when the text is empty.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_webhooks::Secret;
    ///
    /// assert!(Secret::new("s3cret").is_ok());
    /// assert!(Secret::new("").is_err());
    /// ```
    pub fn new(value: impl Into<String>) -> Result<Self, Error> {
        let value = value.into();
        if value.is_empty() {
            return Err(Error::EmptySecret);
        }
        Ok(Secret(value))
    }

    /// The secret bytes. A signer must read these to make an HMAC.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::Secret;
    /// let secret = Secret::new("s3cret").unwrap();
    /// assert_eq!(secret.as_bytes(), b"s3cret");
    /// ```
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(\"[redacted]\")")
    }
}

/// An event to deliver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    id: String,
    topic: String,
    payload: Vec<u8>,
    created_at_ms: u64,
}

impl Event {
    /// Build an event.
    ///
    /// The payload is opaque bytes. A host can put JSON, form data or a binary
    /// body in it. The timestamp is the time the sender created the event.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyName`] when the id or topic is empty.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_webhooks::Event;
    ///
    /// let event = Event::new("evt_1", "post.created", b"{}".to_vec(), 1).unwrap();
    /// assert_eq!(event.id(), "evt_1");
    /// assert_eq!(event.topic(), "post.created");
    /// assert_eq!(event.payload(), b"{}");
    /// ```
    pub fn new(
        id: impl Into<String>,
        topic: impl Into<String>,
        payload: impl Into<Vec<u8>>,
        created_at_ms: u64,
    ) -> Result<Self, Error> {
        let id = id.into();
        let topic = topic.into();
        if id.is_empty() || topic.is_empty() {
            return Err(Error::EmptyName);
        }
        Ok(Event {
            id,
            topic,
            payload: payload.into(),
            created_at_ms,
        })
    }

    /// The event id. It should be stable and unique for one event.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The event topic, such as `post.created`.
    pub fn topic(&self) -> &str {
        &self.topic
    }

    /// The opaque payload bytes.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// The creation time in Unix milliseconds.
    pub fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    /// The signed header for this event and endpoint.
    ///
    /// The timestamp in the header is [`Event::created_at_ms`].
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_webhooks::{Endpoint, Event, Secret};
    ///
    /// let secret = Secret::new("s3cret").unwrap();
    /// let endpoint = Endpoint::new("ep_1", "https://example.test/hook", secret).unwrap();
    /// let event = Event::new("evt_1", "post.created", b"{}".to_vec(), 1).unwrap();
    /// assert!(event.signature_header(&endpoint).starts_with("t=1,v1="));
    /// ```
    pub fn signature_header(&self, endpoint: &Endpoint) -> String {
        signature_header(endpoint.secret(), self.created_at_ms, &self.payload)
    }
}

/// A destination for webhook deliveries.
#[derive(Debug, Clone)]
pub struct Endpoint {
    id: String,
    url: String,
    secret: Secret,
}

impl Endpoint {
    /// Build an endpoint with a non-empty id and an absolute `http` or `https`
    /// URL.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyName`] for an empty id, or
    /// [`Error::InvalidEndpoint`] for a URL without a supported scheme.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_webhooks::{Endpoint, Secret};
    ///
    /// let secret = Secret::new("s3cret").unwrap();
    /// let endpoint = Endpoint::new("ep_1", "https://example.test/hook", secret).unwrap();
    /// assert_eq!(endpoint.id(), "ep_1");
    /// assert_eq!(endpoint.url(), "https://example.test/hook");
    /// ```
    pub fn new(
        id: impl Into<String>,
        url: impl Into<String>,
        secret: Secret,
    ) -> Result<Self, Error> {
        let id = id.into();
        let url = url.into();
        if id.is_empty() {
            return Err(Error::EmptyName);
        }
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"));
        let has_host = rest.is_some_and(|rest| {
            let authority = rest.split('/').next().unwrap_or_default();
            if authority.is_empty() || authority.starts_with('?') || authority.starts_with('#') {
                return false;
            }
            let host_port = authority.rsplit('@').next().unwrap_or_default();
            if let Some(bracketed) = host_port.strip_prefix('[') {
                return bracketed
                    .split(']')
                    .next()
                    .is_some_and(|host| !host.is_empty());
            }
            !host_port.split(':').next().unwrap_or_default().is_empty()
        });
        if !has_host || url.chars().any(char::is_whitespace) {
            return Err(Error::InvalidEndpoint);
        }
        Ok(Endpoint { id, url, secret })
    }

    /// The endpoint id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The absolute endpoint URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The signing secret. It is not printed by `Debug`.
    pub fn secret(&self) -> &Secret {
        &self.secret
    }
}

/// A verified signature header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifiedSignature {
    /// The timestamp that the sender signed, in Unix milliseconds.
    pub timestamp_ms: u64,
}

/// The current Unix time in milliseconds.
///
/// Returns zero if the system clock is before the Unix epoch. A webhook with a
/// zero timestamp is still checked against the window; a host should reject a
/// zero clock separately if it needs to.
///
/// # Examples
///
/// ```
/// assert!(iron_webhooks::now_ms() > 0);
/// ```
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().try_into().unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Sign raw bytes with HMAC-SHA256 and return lowercase hex.
///
/// This function does not add a timestamp. Use [`signature_header`] for a
/// request, and [`verify_header`] to check it.
///
/// # Examples
///
/// ```
/// # use iron_webhooks::sign;
/// // RFC 4231 test case 1.
/// let key = [0x0b; 20];
/// assert_eq!(
///     sign(&key, b"Hi There"),
///     "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
/// );
/// ```
pub fn sign(secret: &[u8], body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(body);
    encode_hex(&mac.finalize().into_bytes())
}

/// Verify raw bytes against a lowercase or uppercase hex signature.
///
/// This function does not check a timestamp. Use [`verify_header`] for a
/// request.
///
/// # Errors
///
/// Returns [`Error::InvalidSignature`] for non-hex input or a mismatch.
///
/// # Examples
///
/// ```
/// # use iron_webhooks::{sign, verify};
/// let signature = sign(b"key", b"body");
/// assert!(verify(b"key", b"body", &signature).is_ok());
/// assert!(verify(b"key", b"other", &signature).is_err());
/// ```
pub fn verify(secret: &[u8], body: &[u8], signature_hex: &str) -> Result<(), Error> {
    let expected = decode_hex(signature_hex).ok_or(Error::InvalidSignature)?;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(body);
    mac.verify_slice(&expected)
        .map_err(|_| Error::InvalidSignature)
}

/// Build a signature header for a timestamp and body.
///
/// The header shape is `t=<unix-ms>,v1=<hex>`. The signature covers
/// `<timestamp>.` followed by the body, so a receiver cannot reuse it with a
/// different timestamp.
///
/// # Examples
///
/// ```
/// # use iron_webhooks::{signature_header, Secret};
/// let secret = Secret::new("s3cret").unwrap();
/// let header = signature_header(&secret, 1_700_000_000_000, b"{}");
/// assert!(header.starts_with("t=1700000000000,v1="));
/// ```
pub fn signature_header(secret: &Secret, timestamp_ms: u64, body: &[u8]) -> String {
    let input = header_input(timestamp_ms, body);
    format!("t={timestamp_ms},v1={}", sign(secret.as_bytes(), &input))
}

/// Verify a signature header for a body at `now_ms`.
///
/// The timestamp must be no farther than `window_ms` from `now_ms` in either
/// direction. A timestamp in the future is rejected for the same reason as an
/// old one: the receiver cannot trust it.
///
/// # Errors
///
/// Returns [`Error::InvalidHeader`] for a malformed header,
/// [`Error::TimestampOutOfWindow`] for a timestamp outside the window, or
/// [`Error::InvalidSignature`] for a bad signature.
///
/// # Examples
///
/// ```
/// # use iron_webhooks::{signature_header, verify_header, Secret};
/// let secret = Secret::new("s3cret").unwrap();
/// let header = signature_header(&secret, 1_000, b"{}");
/// let verified = verify_header(&secret, &header, b"{}", 1_100, 300).unwrap();
/// assert_eq!(verified.timestamp_ms, 1_000);
/// ```
pub fn verify_header(
    secret: &Secret,
    header: &str,
    body: &[u8],
    now_ms: u64,
    window_ms: u64,
) -> Result<VerifiedSignature, Error> {
    let (timestamp_ms, signature) = parse_header(header)?;
    if now_ms.abs_diff(timestamp_ms) > window_ms {
        return Err(Error::TimestampOutOfWindow {
            timestamp_ms,
            now_ms,
            window_ms,
        });
    }
    let input = header_input(timestamp_ms, body);
    verify(secret.as_bytes(), &input, signature)?;
    Ok(VerifiedSignature { timestamp_ms })
}

/// A token-bucket-free replay guard for one key per event.
///
/// The guard remembers a key for a fixed window and keeps a hard capacity. It
/// does not evict a live key. A host calls [`ReplayGuard::check_and_record`]
/// before it accepts an event.
///
/// # Examples
///
/// ```
/// # use iron_webhooks::ReplayGuard;
/// let guard = ReplayGuard::new(60_000, 100).unwrap();
/// assert!(guard.check_and_record("evt_1", 1_000).is_ok());
/// assert!(guard.check_and_record("evt_1", 1_100).is_err());
/// ```
#[derive(Debug)]
pub struct ReplayGuard {
    window_ms: u64,
    capacity: usize,
    seen: Mutex<HashMap<String, u64>>,
}

impl ReplayGuard {
    /// Build a guard with a window and a maximum number of keys.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ReplayCapacity`] when `capacity` is zero.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::ReplayGuard;
    /// assert!(ReplayGuard::new(1_000, 1).is_ok());
    /// assert!(ReplayGuard::new(1_000, 0).is_err());
    /// ```
    pub fn new(window_ms: u64, capacity: usize) -> Result<Self, Error> {
        if capacity == 0 {
            return Err(Error::ReplayCapacity);
        }
        Ok(ReplayGuard {
            window_ms,
            capacity,
            seen: Mutex::new(HashMap::new()),
        })
    }

    /// Check a key and record it when it is new.
    ///
    /// An old key is removed once its age is greater than the window. The
    /// signature timestamp check must still reject the old request.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyReplayKey`] for an empty key,
    /// [`Error::Replay`] for a key already seen, or [`Error::ReplayCapacity`]
    /// when the guard has no free slot.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::ReplayGuard;
    /// let guard = ReplayGuard::new(1_000, 10).unwrap();
    /// assert!(guard.check_and_record("evt_1", 500).is_ok());
    /// assert!(guard.check_and_record("evt_1", 501).is_err());
    /// ```
    pub fn check_and_record(&self, key: &str, now_ms: u64) -> Result<(), Error> {
        if key.is_empty() {
            return Err(Error::EmptyReplayKey);
        }
        let mut seen = self.lock();
        seen.retain(|_, first_seen| now_ms.saturating_sub(*first_seen) <= self.window_ms);
        if seen.contains_key(key) {
            return Err(Error::Replay);
        }
        if seen.len() >= self.capacity {
            return Err(Error::ReplayCapacity);
        }
        seen.insert(key.to_string(), now_ms);
        Ok(())
    }

    /// The number of keys currently held.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether the guard holds no keys.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, u64>> {
        self.seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for ReplayGuard {
    fn default() -> Self {
        ReplayGuard {
            window_ms: DEFAULT_REPLAY_WINDOW_MS,
            capacity: DEFAULT_REPLAY_CAPACITY,
            seen: Mutex::new(HashMap::new()),
        }
    }
}

/// A bounded retry policy with deterministic exponential backoff.
///
/// Attempt 1 is the first try. After a failed attempt `n`, the delay is
/// `base_delay_ms * 2^(n - 1)`, capped at `max_delay_ms`. A policy does not
/// schedule itself; a worker uses [`RetryPolicy::next_attempt_at`].
///
/// # Examples
///
/// ```
/// # use iron_webhooks::RetryPolicy;
/// let policy = RetryPolicy::new(4, 1_000, 8_000).unwrap();
/// assert_eq!(policy.delay_after(1), Some(1_000));
/// assert_eq!(policy.delay_after(2), Some(2_000));
/// assert_eq!(policy.delay_after(3), Some(4_000));
/// assert_eq!(policy.delay_after(4), None);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    max_attempts: u32,
    base_delay_ms: u64,
    max_delay_ms: u64,
}

impl RetryPolicy {
    /// Build a retry policy.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidRetryPolicy`] when `max_attempts` is zero,
    /// `base_delay_ms` is zero, or `max_delay_ms` is less than
    /// `base_delay_ms`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::RetryPolicy;
    /// assert!(RetryPolicy::new(5, 1_000, 60_000).is_ok());
    /// assert!(RetryPolicy::new(0, 1_000, 60_000).is_err());
    /// ```
    pub fn new(max_attempts: u32, base_delay_ms: u64, max_delay_ms: u64) -> Result<Self, Error> {
        if max_attempts == 0 || base_delay_ms == 0 || max_delay_ms < base_delay_ms {
            return Err(Error::InvalidRetryPolicy);
        }
        Ok(RetryPolicy {
            max_attempts,
            base_delay_ms,
            max_delay_ms,
        })
    }

    /// The maximum number of attempts, including the first one.
    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// The delay after a failed 1-based attempt, or `None` when the policy
    /// will not retry.
    pub fn delay_after(&self, failed_attempt: u32) -> Option<u64> {
        if failed_attempt == 0 || failed_attempt >= self.max_attempts {
            return None;
        }
        let factor = 1u64.checked_shl(failed_attempt - 1).unwrap_or(u64::MAX);
        Some(
            self.base_delay_ms
                .saturating_mul(factor)
                .min(self.max_delay_ms),
        )
    }

    /// The time of the next attempt after a failure, or `None` when the policy
    /// will not retry.
    pub fn next_attempt_at(&self, failed_attempt: u32, now_ms: u64) -> Option<u64> {
        self.delay_after(failed_attempt)
            .map(|delay| now_ms.saturating_add(delay))
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy {
            max_attempts: 5,
            base_delay_ms: 1_000,
            max_delay_ms: 5 * 60 * 1_000,
        }
    }
}

/// The state of one delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryState {
    /// The delivery is ready to be attempted.
    Queued,
    /// A worker has started an attempt.
    InFlight,
    /// A receiver accepted the delivery with a 2xx response.
    Delivered,
    /// A failure happened and a retry is scheduled.
    Failed,
    /// The retry limit is exhausted.
    DeadLetter,
}

impl DeliveryState {
    /// Whether no further automatic attempt will be made.
    pub fn is_terminal(self) -> bool {
        matches!(self, DeliveryState::Delivered | DeliveryState::DeadLetter)
    }
}

/// One delivery attempt and its result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryAttempt {
    /// The 1-based attempt number.
    pub number: u32,
    /// When the attempt happened, in Unix milliseconds.
    pub at_ms: u64,
    /// The receiver's HTTP status, if a response arrived.
    pub status: Option<u16>,
    /// A transport or receiver error, if any.
    pub error: Option<String>,
}

impl DeliveryAttempt {
    /// Build an attempt record.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::DeliveryAttempt;
    /// let attempt = DeliveryAttempt::new(1, 1_000, Some(500), Some("server error".into()));
    /// assert_eq!(attempt.number, 1);
    /// ```
    pub fn new(number: u32, at_ms: u64, status: Option<u16>, error: Option<String>) -> Self {
        DeliveryAttempt {
            number,
            at_ms,
            status,
            error,
        }
    }

    fn succeeded(&self) -> bool {
        self.status
            .is_some_and(|status| (200..300).contains(&status))
    }
}

/// One event-to-endpoint delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    /// The stable delivery id.
    pub id: String,
    /// The event id.
    pub event_id: String,
    /// The endpoint id.
    pub endpoint_id: String,
    /// The current state.
    pub state: DeliveryState,
    /// Every attempt, in order.
    pub attempts: Vec<DeliveryAttempt>,
    /// When the next attempt is due, if one is scheduled.
    pub next_attempt_at_ms: Option<u64>,
    /// When the delivery was enqueued.
    pub created_at_ms: u64,
    /// Whether this delivery was reset by a replay.
    pub replayed: bool,
}

impl Delivery {
    fn queued(event: &Event, endpoint: &Endpoint, now_ms: u64) -> Delivery {
        Delivery {
            id: format!("{}:{}:{}", event.id.len(), event.id, endpoint.id),
            event_id: event.id.clone(),
            endpoint_id: endpoint.id.clone(),
            state: DeliveryState::Queued,
            attempts: Vec::new(),
            next_attempt_at_ms: Some(now_ms),
            created_at_ms: now_ms,
            replayed: false,
        }
    }
}

/// An in-memory delivery log for one process.
///
/// The log does not send requests. A worker records attempts and reads the
/// next due time. The capacity counts every delivery, including terminal ones;
/// a full log returns [`Error::DeliveryCapacity`] instead of dropping history.
///
/// # Examples
///
/// ```
/// # use iron_webhooks::{DeliveryAttempt, Endpoint, Event, InMemoryDeliveryLog, RetryPolicy, Secret};
/// let secret = Secret::new("s3cret").unwrap();
/// let endpoint = Endpoint::new("ep_1", "https://example.test/hook", secret).unwrap();
/// let event = Event::new("evt_1", "post.created", b"{}".to_vec(), 1_000).unwrap();
/// let log = InMemoryDeliveryLog::new(100).unwrap();
/// let queued = log.enqueue(&event, &endpoint, 1_000).unwrap();
/// let policy = RetryPolicy::new(3, 1_000, 60_000).unwrap();
/// let done = log
///     .record_attempt(&queued.id, DeliveryAttempt::new(1, 1_000, Some(200), None), &policy)
///     .unwrap();
/// assert_eq!(done.state, iron_webhooks::DeliveryState::Delivered);
/// ```
#[derive(Debug)]
pub struct InMemoryDeliveryLog {
    capacity: usize,
    deliveries: Mutex<HashMap<String, Delivery>>,
}

impl InMemoryDeliveryLog {
    /// Build a log with a maximum number of deliveries.
    ///
    /// # Errors
    ///
    /// Returns [`Error::DeliveryCapacity`] when `capacity` is zero.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::InMemoryDeliveryLog;
    /// assert!(InMemoryDeliveryLog::new(10).is_ok());
    /// assert!(InMemoryDeliveryLog::new(0).is_err());
    /// ```
    pub fn new(capacity: usize) -> Result<Self, Error> {
        if capacity == 0 {
            return Err(Error::DeliveryCapacity);
        }
        Ok(InMemoryDeliveryLog {
            capacity,
            deliveries: Mutex::new(HashMap::new()),
        })
    }

    /// Add a queued delivery for an event and endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`Error::DuplicateDelivery`] when the id exists, or
    /// [`Error::DeliveryCapacity`] when the log is full.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::{Endpoint, Event, InMemoryDeliveryLog, Secret};
    /// let secret = Secret::new("s3cret").unwrap();
    /// let endpoint = Endpoint::new("ep_1", "https://example.test/hook", secret).unwrap();
    /// let event = Event::new("evt_1", "post.created", b"{}".to_vec(), 1_000).unwrap();
    /// let log = InMemoryDeliveryLog::new(10).unwrap();
    /// assert!(log.enqueue(&event, &endpoint, 1_000).is_ok());
    /// assert!(log.enqueue(&event, &endpoint, 1_000).is_err());
    /// ```
    pub fn enqueue(
        &self,
        event: &Event,
        endpoint: &Endpoint,
        now_ms: u64,
    ) -> Result<Delivery, Error> {
        let mut deliveries = self.lock();
        let delivery = Delivery::queued(event, endpoint, now_ms);
        if deliveries.contains_key(&delivery.id) {
            return Err(Error::DuplicateDelivery);
        }
        if deliveries.len() >= self.capacity {
            return Err(Error::DeliveryCapacity);
        }
        deliveries.insert(delivery.id.clone(), delivery.clone());
        Ok(delivery)
    }

    /// Mark a queued or failed delivery as in flight.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownDelivery`] when the id does not exist, or
    /// [`Error::NotReplayable`] when the delivery already reached a terminal
    /// state.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::{DeliveryState, Endpoint, Event, InMemoryDeliveryLog, Secret};
    /// let secret = Secret::new("s3cret").unwrap();
    /// let endpoint = Endpoint::new("ep_1", "https://example.test/hook", secret).unwrap();
    /// let event = Event::new("evt_1", "post.created", b"{}".to_vec(), 1_000).unwrap();
    /// let log = InMemoryDeliveryLog::new(10).unwrap();
    /// let queued = log.enqueue(&event, &endpoint, 1_000).unwrap();
    /// let started = log.mark_in_flight(&queued.id).unwrap();
    /// assert_eq!(started.state, DeliveryState::InFlight);
    /// ```
    pub fn mark_in_flight(&self, id: &str) -> Result<Delivery, Error> {
        let mut deliveries = self.lock();
        let delivery = deliveries.get_mut(id).ok_or(Error::UnknownDelivery)?;
        if delivery.state.is_terminal() {
            return Err(Error::NotReplayable);
        }
        delivery.state = DeliveryState::InFlight;
        delivery.next_attempt_at_ms = None;
        Ok(delivery.clone())
    }

    /// Record an attempt and apply the retry policy.
    ///
    /// A 2xx status marks the delivery delivered. A failure marks it failed and
    /// schedules the next attempt, or marks it dead-letter when the policy has
    /// no attempt left. The attempt number must be exactly one more than the
    /// number already recorded.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownDelivery`] for a missing id,
    /// [`Error::NotReplayable`] when the delivery already reached a terminal
    /// state, or [`Error::OutOfOrderAttempt`] when `attempt.number` is not the
    /// next one.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::{DeliveryAttempt, DeliveryState, Endpoint, Event, InMemoryDeliveryLog, RetryPolicy, Secret};
    /// let secret = Secret::new("s3cret").unwrap();
    /// let endpoint = Endpoint::new("ep_1", "https://example.test/hook", secret).unwrap();
    /// let event = Event::new("evt_1", "post.created", b"{}".to_vec(), 1_000).unwrap();
    /// let log = InMemoryDeliveryLog::new(10).unwrap();
    /// let queued = log.enqueue(&event, &endpoint, 1_000).unwrap();
    /// let policy = RetryPolicy::new(3, 1_000, 60_000).unwrap();
    /// let failed = log
    ///     .record_attempt(&queued.id, DeliveryAttempt::new(1, 1_000, Some(500), None), &policy)
    ///     .unwrap();
    /// assert_eq!(failed.state, DeliveryState::Failed);
    /// assert_eq!(failed.next_attempt_at_ms, Some(2_000));
    /// ```
    pub fn record_attempt(
        &self,
        id: &str,
        attempt: DeliveryAttempt,
        policy: &RetryPolicy,
    ) -> Result<Delivery, Error> {
        let mut deliveries = self.lock();
        let delivery = deliveries.get_mut(id).ok_or(Error::UnknownDelivery)?;
        if delivery.state.is_terminal() {
            return Err(Error::NotReplayable);
        }
        let expected = u32::try_from(delivery.attempts.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        if attempt.number != expected {
            return Err(Error::OutOfOrderAttempt);
        }
        delivery.attempts.push(attempt.clone());
        if attempt.succeeded() {
            delivery.state = DeliveryState::Delivered;
            delivery.next_attempt_at_ms = None;
        } else if let Some(next) = policy.next_attempt_at(attempt.number, attempt.at_ms) {
            delivery.state = DeliveryState::Failed;
            delivery.next_attempt_at_ms = Some(next);
        } else {
            delivery.state = DeliveryState::DeadLetter;
            delivery.next_attempt_at_ms = None;
        }
        Ok(delivery.clone())
    }

    /// Replay a delivered or dead-letter delivery as a new queued attempt.
    ///
    /// The attempt history is kept, `replayed` becomes true, and the next
    /// attempt is due at `now_ms`. The id does not change.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownDelivery`] for a missing id, or
    /// [`Error::NotReplayable`] when the delivery is not terminal.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron_webhooks::{DeliveryState, Endpoint, Event, InMemoryDeliveryLog, Secret};
    /// let secret = Secret::new("s3cret").unwrap();
    /// let endpoint = Endpoint::new("ep_1", "https://example.test/hook", secret).unwrap();
    /// let event = Event::new("evt_1", "post.created", b"{}".to_vec(), 1_000).unwrap();
    /// let log = InMemoryDeliveryLog::new(10).unwrap();
    /// let queued = log.enqueue(&event, &endpoint, 1_000).unwrap();
    /// // A terminal delivery can be replayed; this queued one cannot.
    /// assert!(log.replay(&queued.id, 2_000).is_err());
    /// ```
    pub fn replay(&self, id: &str, now_ms: u64) -> Result<Delivery, Error> {
        let mut deliveries = self.lock();
        let delivery = deliveries.get_mut(id).ok_or(Error::UnknownDelivery)?;
        if !delivery.state.is_terminal() {
            return Err(Error::NotReplayable);
        }
        delivery.state = DeliveryState::Queued;
        delivery.next_attempt_at_ms = Some(now_ms);
        delivery.replayed = true;
        Ok(delivery.clone())
    }

    /// Read one delivery.
    pub fn get(&self, id: &str) -> Option<Delivery> {
        self.lock().get(id).cloned()
    }

    /// Every delivery, sorted by id.
    pub fn list(&self) -> Vec<Delivery> {
        let mut deliveries: Vec<Delivery> = self.lock().values().cloned().collect();
        deliveries.sort_by(|left, right| left.id.cmp(&right.id));
        deliveries
    }

    /// The number of deliveries in the log.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether the log is empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Delivery>> {
        self.deliveries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for InMemoryDeliveryLog {
    fn default() -> Self {
        InMemoryDeliveryLog {
            capacity: DEFAULT_DELIVERY_CAPACITY,
            deliveries: Mutex::new(HashMap::new()),
        }
    }
}

fn header_input(timestamp_ms: u64, body: &[u8]) -> Vec<u8> {
    use std::io::Write as _;

    let mut input = Vec::with_capacity(21 + body.len());
    let _ = write!(&mut input, "{timestamp_ms}.");
    input.extend_from_slice(body);
    input
}

fn parse_header(header: &str) -> Result<(u64, &str), Error> {
    let mut timestamp = None;
    let mut signature = None;
    for part in header.split(',') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix("t=") {
            if timestamp.replace(value).is_some() {
                return Err(Error::InvalidHeader);
            }
        } else if let Some(value) = part.strip_prefix("v1=") {
            if signature.replace(value).is_some() {
                return Err(Error::InvalidHeader);
            }
        }
    }
    let timestamp = timestamp
        .ok_or(Error::InvalidHeader)?
        .parse::<u64>()
        .map_err(|_| Error::InvalidHeader)?;
    let signature = signature.ok_or(Error::InvalidHeader)?;
    if signature.is_empty() {
        return Err(Error::InvalidHeader);
    }
    Ok((timestamp, signature))
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

fn decode_hex(input: &str) -> Option<Vec<u8>> {
    if !input.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(input.len() / 2);
    let mut nibbles = input.bytes();
    while let (Some(high), Some(low)) = (nibbles.next(), nibbles.next()) {
        bytes.push((hex_value(high)? << 4) | hex_value(low)?);
    }
    Some(bytes)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret() -> Secret {
        Secret::new("a long random secret").unwrap()
    }

    fn endpoint() -> Endpoint {
        Endpoint::new("ep_1", "https://example.test/hook", secret()).unwrap()
    }

    fn event() -> Event {
        Event::new("evt_1", "post.created", br#"{"id":1}"#.to_vec(), 10_000).unwrap()
    }

    #[test]
    fn endpoint_ids_and_urls_are_validated() {
        for url in [
            "https://?",
            "https://",
            "https:///hook",
            "https://exa mple.test",
        ] {
            assert_eq!(
                Endpoint::new("ep_1", url, secret()).unwrap_err(),
                Error::InvalidEndpoint
            );
        }
        assert!(Endpoint::new("ep_1", "http://127.0.0.1:8080/hook", secret()).is_ok());
        assert!(Endpoint::new("ep_1", "https://[::1]:8443/hook", secret()).is_ok());
    }

    #[test]
    fn delivery_ids_do_not_collide_across_colons() {
        let left = Delivery::queued(
            &Event::new("a", "post.created", b"{}".to_vec(), 1).unwrap(),
            &Endpoint::new("b:c", "https://example.test", secret()).unwrap(),
            1,
        );
        let right = Delivery::queued(
            &Event::new("a:b", "post.created", b"{}".to_vec(), 1).unwrap(),
            &Endpoint::new("c", "https://example.test", secret()).unwrap(),
            1,
        );
        assert_ne!(left.id, right.id);
    }

    #[test]
    fn known_hmac_vector_matches() {
        let key = [0x0b; 20];
        assert_eq!(
            sign(&key, b"Hi There"),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert!(verify(
            &key,
            b"Hi There",
            "B0344C61D8DB38535CA8AFCEAF0BF12B881DC200C9833DA726E9376C2E32CFF7"
        )
        .is_ok());
    }

    #[test]
    fn signature_binds_timestamp_and_body() {
        let header = signature_header(&secret(), 10_000, b"body");
        assert!(verify_header(&secret(), &header, b"body", 10_100, 300).is_ok());
        assert_eq!(
            verify_header(&secret(), &header, b"body", 11_000, 300),
            Err(Error::TimestampOutOfWindow {
                timestamp_ms: 10_000,
                now_ms: 11_000,
                window_ms: 300
            })
        );
        assert!(verify_header(&secret(), &header, b"other", 10_100, 300).is_err());
        assert!(verify_header(
            &Secret::new("wrong").unwrap(),
            &header,
            b"body",
            10_100,
            300
        )
        .is_err());
    }

    #[test]
    fn future_timestamp_is_rejected() {
        let header = signature_header(&secret(), 10_000, b"body");
        assert!(matches!(
            verify_header(&secret(), &header, b"body", 9_000, 300),
            Err(Error::TimestampOutOfWindow { .. })
        ));
    }

    #[test]
    fn malformed_headers_are_rejected() {
        for header in [
            "",
            "t=1",
            "v1=00",
            "t=not-a-number,v1=00",
            "t=1,v1=",
            "t=1,t=2,v1=00",
            "t=1,v1=00,v1=00",
            "t=1,v1=zz",
        ] {
            assert!(
                verify_header(&secret(), header, b"body", 1, 1).is_err(),
                "{header}"
            );
        }
    }

    #[test]
    fn endpoint_and_secret_validate_and_redact() {
        assert!(Secret::new("").is_err());
        assert!(Endpoint::new("", "https://example.test", secret()).is_err());
        assert!(Endpoint::new("ep", "example.test", secret()).is_err());
        assert!(Endpoint::new("ep", "https://", secret()).is_err());
        assert!(!format!("{:?}", secret()).contains("random"));
        assert_eq!(endpoint().secret().as_bytes(), b"a long random secret");
    }

    #[test]
    fn events_validate_names() {
        assert!(Event::new("", "topic", Vec::new(), 0).is_err());
        assert!(Event::new("id", "", Vec::new(), 0).is_err());
        assert_eq!(event().created_at_ms(), 10_000);
    }

    #[test]
    fn retry_schedule_is_constant_time_at_large_attempts() {
        let policy = RetryPolicy::new(u32::MAX, 1, 1_000).unwrap();
        assert_eq!(policy.delay_after(u32::MAX - 1), Some(1_000));
    }

    #[test]
    fn retry_schedule_is_exponential_and_capped() {
        let policy = RetryPolicy::new(5, 1_000, 5_000).unwrap();
        assert_eq!(policy.delay_after(0), None);
        assert_eq!(policy.delay_after(1), Some(1_000));
        assert_eq!(policy.delay_after(2), Some(2_000));
        assert_eq!(policy.delay_after(3), Some(4_000));
        assert_eq!(policy.delay_after(4), Some(5_000));
        assert_eq!(policy.delay_after(5), None);
        assert_eq!(policy.next_attempt_at(2, 100), Some(2_100));
        assert!(RetryPolicy::new(0, 1, 1).is_err());
        assert!(RetryPolicy::new(1, 0, 1).is_err());
        assert!(RetryPolicy::new(1, 2, 1).is_err());
    }

    #[test]
    fn delivery_log_retries_then_dead_letters() {
        let log = InMemoryDeliveryLog::new(10).unwrap();
        let policy = RetryPolicy::new(2, 1_000, 60_000).unwrap();
        let queued = log.enqueue(&event(), &endpoint(), 10_000).unwrap();
        assert_eq!(queued.state, DeliveryState::Queued);
        assert_eq!(
            log.mark_in_flight(&queued.id).unwrap().state,
            DeliveryState::InFlight
        );
        let failed = log
            .record_attempt(
                &queued.id,
                DeliveryAttempt::new(1, 10_000, Some(500), Some("oops".into())),
                &policy,
            )
            .unwrap();
        assert_eq!(failed.state, DeliveryState::Failed);
        assert_eq!(failed.next_attempt_at_ms, Some(11_000));
        let dead = log
            .record_attempt(
                &queued.id,
                DeliveryAttempt::new(2, 11_000, None, Some("timeout".into())),
                &policy,
            )
            .unwrap();
        assert_eq!(dead.state, DeliveryState::DeadLetter);
        assert_eq!(dead.next_attempt_at_ms, None);
        assert!(log
            .record_attempt(
                &queued.id,
                DeliveryAttempt::new(2, 12_000, Some(200), None),
                &policy
            )
            .is_err());
    }

    #[test]
    fn delivery_success_and_replay() {
        let log = InMemoryDeliveryLog::new(10).unwrap();
        let policy = RetryPolicy::default();
        let queued = log.enqueue(&event(), &endpoint(), 10_000).unwrap();
        let done = log
            .record_attempt(
                &queued.id,
                DeliveryAttempt::new(1, 10_000, Some(204), None),
                &policy,
            )
            .unwrap();
        assert_eq!(done.state, DeliveryState::Delivered);
        let replayed = log.replay(&queued.id, 20_000).unwrap();
        assert_eq!(replayed.state, DeliveryState::Queued);
        assert!(replayed.replayed);
        assert_eq!(replayed.attempts.len(), 1);
        assert_eq!(replayed.next_attempt_at_ms, Some(20_000));
        assert_eq!(log.list().len(), 1);
        assert_eq!(log.get("missing"), None);
    }

    #[test]
    fn duplicate_and_capacity_are_errors() {
        let log = InMemoryDeliveryLog::new(1).unwrap();
        assert!(log.enqueue(&event(), &endpoint(), 10_000).is_ok());
        assert_eq!(
            log.enqueue(&event(), &endpoint(), 10_000),
            Err(Error::DuplicateDelivery)
        );
        let other = Event::new("evt_2", "post.updated", Vec::new(), 10_000).unwrap();
        assert_eq!(
            log.enqueue(&other, &endpoint(), 10_000),
            Err(Error::DeliveryCapacity)
        );
    }

    #[test]
    fn replay_guard_rejects_duplicates_and_caps_capacity() {
        let guard = ReplayGuard::new(1_000, 2).unwrap();
        assert!(guard.check_and_record("evt_1", 500).is_ok());
        assert_eq!(guard.check_and_record("evt_1", 500), Err(Error::Replay));
        assert!(guard.check_and_record("evt_2", 600).is_ok());
        assert_eq!(
            guard.check_and_record("evt_3", 700),
            Err(Error::ReplayCapacity)
        );
        assert_eq!(guard.check_and_record("", 700), Err(Error::EmptyReplayKey));
        assert_eq!(
            ReplayGuard::new(1_000, 0).unwrap_err(),
            Error::ReplayCapacity
        );
    }

    #[test]
    fn replay_guard_expires_after_window() {
        let guard = ReplayGuard::new(100, 10).unwrap();
        assert!(guard.check_and_record("evt_1", 1_000).is_ok());
        assert_eq!(guard.check_and_record("evt_1", 1_100), Err(Error::Replay));
        assert!(guard.check_and_record("evt_1", 1_101).is_ok());
    }
}
