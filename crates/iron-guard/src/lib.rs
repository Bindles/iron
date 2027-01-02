//! Token-bucket rate limits and idempotency records.
//!
//! The crate is a framework-neutral, synchronous core. A host supplies the
//! clock as [`Instant`], so tests and replay tools do not sleep. An Axum,
//! Iron or Laravel adapter can put these decisions on the request path.
//!
//! # Rate limits
//!
//! A [`RateLimiter`] holds one [`Limit`] and one bucket for each caller key.
//! A bucket starts full, refills at a fixed rate and is capped at the limit's
//! capacity. A denied request gets a [`Decision::Deny`] with a retry-after
//! hint. Keys are isolated: one noisy client cannot empty another's bucket.
//!
//! The bucket map has a hard key cap. When a new key arrives at the cap, the
//! oldest bucket is evicted. This bounds memory, but an evicted caller starts
//! with a full bucket. Use a shared store when a strict global limit is
//! required across processes.
//!
//! # Idempotency
//!
//! An [`IdempotencyStore`] records one request per key. The first
//! [`begin`](IdempotencyStore::begin) returns [`Begin::New`], a duplicate
//! while it is in flight returns [`Begin::InFlight`], and a completed request
//! returns [`Begin::Replay`] with the stored response. [`complete`] stores the
//! response; [`fail`] releases the key so the caller can retry. Entries expire
//! after a fixed time to live. The store has a hard entry cap and a response
//! body cap; a full store returns [`Error::Capacity`] instead of evicting an
//! in-flight request.
//!
//! ```ignore
//! let limits = RateLimiter::new(Limit::new(60, 1.0)?);
//! match limits.check("user:42", Instant::now())? {
//!     Decision::Allow { .. } => {}
//!     Decision::Deny { retry_after } => return Err(retry_after.into()),
//! }
//! ```
//!
//! ## Contracts
//!
//! Fallible and stateful operations list **Requires**, **Ensures**,
//! **Panics**, **Effects** and **Termination** sections. The [`spec`] module
//! holds total, panic-free views and decision helpers that tests and Kani
//! harnesses use to check these claims.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod spec;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const DEFAULT_MAX_KEYS: usize = 10_000;
const DEFAULT_MAX_IDEMPOTENCY_ENTRIES: usize = 10_000;
const DEFAULT_MAX_RESPONSE_BYTES: usize = 1_048_576;

/// A token-bucket limit.
///
/// The bucket starts with `capacity` tokens. It refills at
/// `refill_per_second` tokens per second, up to `capacity`. A request costs
/// one token. A capacity or rate that cannot produce a useful bucket is
/// rejected by [`Limit::new`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limit {
    capacity: u32,
    refill_per_second: f64,
}

impl Limit {
    /// Build a limit from a burst capacity and a refill rate.
    ///
    /// The capacity must be at least one. The rate must be finite and at least
    /// `1e-9` tokens per second. The small minimum keeps a retry-after hint
    /// inside the range of [`Duration`].
    ///
    /// # Requires
    ///
    /// None. Values outside the documented range return
    /// [`Error::InvalidLimit`].
    ///
    /// # Ensures
    ///
    /// Returns `Ok(limit)` exactly when `capacity >= 1` and
    /// `refill_per_second` is finite and at least
    /// [`spec::MIN_REFILL_PER_SECOND`]; the limit reports those same values.
    /// Otherwise returns [`Error::InvalidLimit`].
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidLimit`] when either value is outside its range.
    pub fn new(capacity: u32, refill_per_second: f64) -> Result<Self, Error> {
        if !spec::valid_limit(capacity, refill_per_second) {
            return Err(Error::InvalidLimit);
        }
        Ok(Limit {
            capacity,
            refill_per_second,
        })
    }

    /// Build a limit that refills one token per second for every token in the
    /// burst capacity.
    ///
    /// This is a convenience for a simple "N requests per second" rule.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// Returns `Ok(limit)` exactly when `capacity >= 1`, with
    /// `limit.capacity() == capacity` and `limit.refill_per_second() ==
    /// f64::from(capacity)`. Returns [`Error::InvalidLimit`] for zero.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidLimit`] when `capacity` is zero.
    pub fn per_second(capacity: u32) -> Result<Self, Error> {
        Limit::new(capacity, f64::from(capacity))
    }

    /// The largest number of tokens a bucket can hold.
    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    /// The number of tokens added per second.
    pub fn refill_per_second(&self) -> f64 {
        self.refill_per_second
    }
}

/// The result of one rate-limit check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// The request may proceed.
    Allow {
        /// Whole tokens left in the bucket after this request.
        remaining: u32,
    },
    /// The request must wait.
    Deny {
        /// A safe lower bound before the next request can succeed.
        retry_after: Duration,
    },
}

impl Decision {
    /// Whether the request may proceed.
    pub fn is_allowed(&self) -> bool {
        matches!(self, Decision::Allow { .. })
    }
}

/// The result of one idempotency begin call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begin {
    /// This caller owns the key and must run the work.
    New,
    /// Another caller owns the key and the work is still running.
    InFlight,
    /// The work completed; this is the stored response.
    Replay(StoredResponse),
}

/// A stored HTTP-shaped response for idempotent replay.
///
/// The store does not interpret the status, headers or body. A host adapter
/// copies them into its own response type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResponse {
    /// The response status code.
    pub status: u16,
    /// Response headers in their original order.
    pub headers: Vec<(String, String)>,
    /// The response body bytes.
    pub body: Vec<u8>,
}

impl StoredResponse {
    /// Build a response with no headers.
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        StoredResponse {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }
}

/// A guard failure.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The rate-limit capacity or refill rate is outside its range.
    InvalidLimit,
    /// A rate limiter was asked to track zero keys.
    InvalidMaxKeys,
    /// An idempotency store was asked to use a zero time to live.
    InvalidTtl,
    /// An idempotency store was asked to hold zero entries.
    InvalidMaxEntries,
    /// An idempotency store was asked to store a zero-byte response.
    InvalidMaxResponse,
    /// The idempotency store is at its entry cap.
    Capacity,
    /// A response body is larger than the idempotency store accepts.
    ResponseTooLarge,
    /// The internal lock was poisoned by a panic in another thread.
    Poisoned,
    /// The key is not in the in-flight state.
    NotInFlight,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Error::InvalidLimit => "rate limit capacity or refill rate is invalid",
            Error::InvalidMaxKeys => "rate limiter key capacity must be at least one",
            Error::InvalidTtl => "idempotency time to live must be greater than zero",
            Error::InvalidMaxEntries => "idempotency entry cap must be at least one",
            Error::InvalidMaxResponse => "idempotency response cap must be at least one byte",
            Error::Capacity => "idempotency store is at capacity",
            Error::ResponseTooLarge => "idempotency response body exceeds the cap",
            Error::Poisoned => "guard state lock is poisoned",
            Error::NotInFlight => "idempotency key is not in flight",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    last_seen: Instant,
}

/// An in-memory token-bucket rate limiter.
///
/// The limiter is safe to share across threads. The clock is passed to each
/// check, so a caller can use the same limiter in a test, a request path or a
/// replay tool. The default key cap is 10,000; use
/// [`with_max_keys`](RateLimiter::with_max_keys) to choose a different bound.
pub struct RateLimiter {
    limit: Limit,
    max_keys: usize,
    buckets: Mutex<HashMap<String, Bucket>>,
}

impl RateLimiter {
    /// Build a limiter with the default 10,000-key bound.
    pub fn new(limit: Limit) -> Self {
        RateLimiter {
            limit,
            max_keys: DEFAULT_MAX_KEYS,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Build a limiter with an explicit key bound.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// Returns `Ok(limiter)` exactly when `max_keys >= 1`, with no tracked
    /// buckets and the given limit and key cap. Returns
    /// [`Error::InvalidMaxKeys`] for zero.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidMaxKeys`] when `max_keys` is zero.
    pub fn with_max_keys(limit: Limit, max_keys: usize) -> Result<Self, Error> {
        if max_keys == 0 {
            return Err(Error::InvalidMaxKeys);
        }
        Ok(RateLimiter {
            limit,
            max_keys,
            buckets: Mutex::new(HashMap::new()),
        })
    }

    /// The limit applied to every key.
    pub fn limit(&self) -> Limit {
        self.limit
    }

    /// The maximum number of keys this limiter keeps.
    pub fn max_keys(&self) -> usize {
        self.max_keys
    }

    /// Check one request and consume a token when the bucket is not empty.
    ///
    /// A missing key starts with a full bucket. A bucket is refilled with the
    /// time elapsed since its last check, capped at the limit's capacity. When
    /// the bucket is empty, the error includes a lower-bound wait based on the
    /// current refill rate.
    ///
    /// # Requires
    ///
    /// `now` should come from a monotonic clock. A `now` earlier than a key's
    /// last check counts as zero elapsed time. The limit is valid because it
    /// is checked on construction.
    ///
    /// # Ensures
    ///
    /// A missing key starts full (`capacity` tokens) at `now`. For an existing
    /// key, `elapsed = now - last_seen` (saturating at zero); tokens become
    /// `min(capacity, tokens + elapsed_secs * refill_per_second)` and
    /// `last_seen` becomes `now`. If the refilled count is at least 1, the
    /// result is `Allow { remaining }` where `remaining = floor(tokens - 1)`
    /// and the stored count is `tokens - 1`, so `remaining <= capacity - 1`.
    /// Otherwise the result is `Deny { retry_after }` where `retry_after =
    /// max(1 ms, (1 - tokens) / refill_per_second)` and waiting that long
    /// refills at least one token. Only the checked key is updated; when a new
    /// key arrives at `max_keys`, exactly the bucket with the oldest
    /// `last_seen` is evicted and other buckets are unchanged. The tracked key
    /// count never exceeds `max_keys`.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock returns [`Error::Poisoned`].
    ///
    /// # Effects
    ///
    /// Mutates the in-memory bucket map only; no clock reads and no IO.
    ///
    /// # Termination
    ///
    /// Terminates in expected constant time, plus one scan of the buckets
    /// when a new key evicts the oldest one.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// limiter lock.
    pub fn check(&self, key: &str, now: Instant) -> Result<Decision, Error> {
        let mut buckets = lock(&self.buckets)?;
        let mut bucket = match buckets.remove(key) {
            Some(bucket) => bucket,
            None => {
                if buckets.len() >= self.max_keys {
                    evict_oldest(&mut buckets);
                }
                Bucket {
                    tokens: f64::from(self.limit.capacity),
                    last_seen: now,
                }
            }
        };

        let elapsed = now.saturating_duration_since(bucket.last_seen);
        bucket.tokens = spec::refill_tokens(
            bucket.tokens,
            self.limit.capacity,
            self.limit.refill_per_second,
            elapsed.as_secs_f64(),
        );
        bucket.last_seen = now;

        let decision = if spec::allows(bucket.tokens) {
            let remaining = spec::remaining_after_allow(bucket.tokens);
            bucket.tokens -= 1.0;
            Decision::Allow { remaining }
        } else {
            let seconds = spec::retry_after_seconds(bucket.tokens, self.limit.refill_per_second);
            Decision::Deny {
                retry_after: Duration::from_secs_f64(seconds),
            }
        };
        buckets.insert(key.to_owned(), bucket);
        Ok(decision)
    }

    /// Number of keys currently tracked.
    pub fn tracked_keys(&self) -> Result<usize, Error> {
        Ok(lock(&self.buckets)?.len())
    }

    /// Remove buckets that have not been checked for at least `idle`.
    ///
    /// Returns the number removed. A zero idle removes every bucket, including
    /// one checked at `now`. This is an explicit cleanup call; normal checks do
    /// not scan the whole map.
    ///
    /// # Ensures
    ///
    /// Removes exactly the buckets whose idle time `now - last_seen` is at
    /// least `idle` and returns how many were removed; every other bucket is
    /// unchanged. A zero `idle` removes every bucket.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock returns [`Error::Poisoned`].
    ///
    /// # Effects
    ///
    /// Mutates the in-memory bucket map only.
    ///
    /// # Termination
    ///
    /// Terminates in time linear in the number of tracked keys.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// limiter lock.
    pub fn cleanup(&self, now: Instant, idle: Duration) -> Result<usize, Error> {
        let mut buckets = lock(&self.buckets)?;
        let before = buckets.len();
        buckets.retain(|_, bucket| now.saturating_duration_since(bucket.last_seen) < idle);
        Ok(before - buckets.len())
    }

    /// Remove every bucket.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// limiter lock.
    pub fn clear(&self) -> Result<(), Error> {
        lock(&self.buckets)?.clear();
        Ok(())
    }
}

fn evict_oldest(buckets: &mut HashMap<String, Bucket>) {
    if let Some(key) = buckets
        .iter()
        .min_by_key(|(_, bucket)| bucket.last_seen)
        .map(|(key, _)| key.clone())
    {
        buckets.remove(&key);
    }
}

#[derive(Debug, Clone)]
enum Entry {
    InFlight {
        started: Instant,
    },
    Complete {
        at: Instant,
        response: StoredResponse,
    },
}

impl Entry {
    fn is_expired(&self, now: Instant, ttl: Duration) -> bool {
        let then = match self {
            Entry::InFlight { started } => *started,
            Entry::Complete { at, .. } => *at,
        };
        spec::is_expired(now.checked_duration_since(then), ttl)
    }
}

/// An in-memory idempotency record store.
///
/// The store has one entry per key. It does not run the work and does not wait
/// for another caller. An adapter maps [`Begin`] onto its request path:
///
/// - [`Begin::New`]: run the work, then call [`complete`](Self::complete).
/// - [`Begin::InFlight`]: return a conflict or ask the client to retry.
/// - [`Begin::Replay`]: return the stored status, headers and body.
///
/// A failed attempt calls [`fail`](Self::fail) so a retry can begin. Entries
/// expire after the fixed time to live; expiry is lazy on each call and also
/// available through [`cleanup`](Self::cleanup).
pub struct IdempotencyStore {
    ttl: Duration,
    max_entries: usize,
    max_response_bytes: usize,
    entries: Mutex<HashMap<String, Entry>>,
}

impl IdempotencyStore {
    /// Build a store with a positive time to live and the default caps.
    ///
    /// The defaults are 10,000 live entries and a 1 MiB response body.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidTtl`] when `ttl` is zero.
    pub fn new(ttl: Duration) -> Result<Self, Error> {
        Self::with_limits(
            ttl,
            DEFAULT_MAX_IDEMPOTENCY_ENTRIES,
            DEFAULT_MAX_RESPONSE_BYTES,
        )
    }

    /// Build a store with explicit entry and response-size caps.
    ///
    /// A full store rejects a new key with [`Error::Capacity`]; it never
    /// evicts an in-flight request. Expired entries are cleaned lazily before
    /// the capacity check, so a full store can still accept a key after its
    /// old entries expire.
    ///
    /// # Requires
    ///
    /// None. Zero values return the matching error.
    ///
    /// # Ensures
    ///
    /// Returns `Ok(store)` exactly when `ttl > 0`, `max_entries >= 1` and
    /// `max_response_bytes >= 1`; the store is empty and reports those values.
    /// Otherwise returns [`Error::InvalidTtl`], [`Error::InvalidMaxEntries`] or
    /// [`Error::InvalidMaxResponse`], checked in that order.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidTtl`] for a zero time to live,
    /// [`Error::InvalidMaxEntries`] for a zero entry cap and
    /// [`Error::InvalidMaxResponse`] for a zero response cap.
    pub fn with_limits(
        ttl: Duration,
        max_entries: usize,
        max_response_bytes: usize,
    ) -> Result<Self, Error> {
        if ttl.is_zero() {
            return Err(Error::InvalidTtl);
        }
        if max_entries == 0 {
            return Err(Error::InvalidMaxEntries);
        }
        if max_response_bytes == 0 {
            return Err(Error::InvalidMaxResponse);
        }
        Ok(IdempotencyStore {
            ttl,
            max_entries,
            max_response_bytes,
            entries: Mutex::new(HashMap::new()),
        })
    }

    /// The time to live for every entry.
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// The hard cap on live entries.
    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// The largest response body this store accepts.
    pub fn max_response_bytes(&self) -> usize {
        self.max_response_bytes
    }

    /// Claim a key or read its current state.
    ///
    /// A missing or expired key becomes a new in-flight entry. A live
    /// in-flight entry returns [`Begin::InFlight`]. A live completed entry
    /// returns a clone of its stored response. A new key is inserted only when
    /// this call returns [`Begin::New`].
    ///
    /// # Requires
    ///
    /// `now` should come from a monotonic clock.
    ///
    /// # Ensures
    ///
    /// Let the key state be Missing, InFlight or Complete and let `expired`
    /// mean `now - recorded_at >= ttl` (saturating; the exact TTL counts as
    /// expired). [`spec::begin_action`] fixes the result:
    /// - Missing, or InFlight/Complete with `expired`: remove the old entry for
    ///   `key` and purge expired entries when the map is at its cap. Insert
    ///   `InFlight { started: now }` and return `New` when the map has room;
    ///   otherwise return [`Error::Capacity`] without inserting and without
    ///   evicting any live entry. Expired entries may already be gone.
    /// - Live in-flight: return [`Begin::InFlight`].
    /// - Live complete: return [`Begin::Replay`] with a clone of the response.
    ///
    /// The map length never exceeds `max_entries`; live entries for other keys
    /// are unchanged.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock returns [`Error::Poisoned`].
    ///
    /// # Effects
    ///
    /// Mutates the in-memory map only; no clock reads and no IO.
    ///
    /// # Termination
    ///
    /// Expected constant-time map work, plus one scan of the entries when the
    /// map is at its cap and expired entries are purged.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// store lock.
    pub fn begin(&self, key: &str, now: Instant) -> Result<Begin, Error> {
        let mut entries = lock(&self.entries)?;
        let (state, expired) = match entries.get(key) {
            Some(entry) => {
                let state = match entry {
                    Entry::InFlight { .. } => spec::EntryState::InFlight,
                    Entry::Complete { .. } => spec::EntryState::Complete,
                };
                (state, entry.is_expired(now, self.ttl))
            }
            None => (spec::EntryState::Missing, false),
        };
        match spec::begin_action(state, expired) {
            spec::BeginAction::InFlight => return Ok(Begin::InFlight),
            spec::BeginAction::Replay => {
                if let Some(Entry::Complete { response, .. }) = entries.get(key) {
                    return Ok(Begin::Replay(response.clone()));
                }
            }
            spec::BeginAction::New => {}
        }
        entries.remove(key);
        if !spec::can_insert(entries.len(), self.max_entries) {
            entries.retain(|_, entry| !entry.is_expired(now, self.ttl));
            if !spec::can_insert(entries.len(), self.max_entries) {
                return Err(Error::Capacity);
            }
        }
        entries.insert(key.to_owned(), Entry::InFlight { started: now });
        Ok(Begin::New)
    }

    /// Store the completed response for an in-flight key.
    ///
    /// # Requires
    ///
    /// `now` should come from a monotonic clock.
    ///
    /// # Ensures
    ///
    /// If `response.body.len() > max_response_bytes`, returns
    /// [`Error::ResponseTooLarge`] before changing anything. Otherwise, if the
    /// key is absent, already Complete, or InFlight and expired
    /// (`now - started >= ttl`), returns [`Error::NotInFlight`]; an expired
    /// in-flight entry is removed and other entries are unchanged. On `Ok(())`,
    /// the key's entry becomes `Complete { at: now, response }`; its body fits
    /// the cap and the entry stays live until `now' - now >= ttl`.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock returns [`Error::Poisoned`].
    ///
    /// # Effects
    ///
    /// Mutates the in-memory map only; the response is moved into the entry.
    ///
    /// # Termination
    ///
    /// Expected constant-time map work.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotInFlight`] when the key is missing, already complete
    /// or expired. An expired in-flight entry is removed.
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// store lock.
    pub fn complete(&self, key: &str, now: Instant, response: StoredResponse) -> Result<(), Error> {
        if response.body.len() > self.max_response_bytes {
            return Err(Error::ResponseTooLarge);
        }
        let mut entries = lock(&self.entries)?;
        let valid = matches!(
            entries.get(key),
            Some(Entry::InFlight { started })
                if !spec::is_expired(now.checked_duration_since(*started), self.ttl)
        );
        if !valid {
            if matches!(entries.get(key), Some(Entry::InFlight { .. })) {
                entries.remove(key);
            }
            return Err(Error::NotInFlight);
        }
        entries.insert(key.to_owned(), Entry::Complete { at: now, response });
        Ok(())
    }

    /// Release an in-flight key after a failed attempt.
    ///
    /// The next [`begin`](Self::begin) returns [`Begin::New`], so the work can
    /// run again. A completed entry is not released.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// Returns `Ok(())` exactly when the key is currently InFlight; that entry
    /// is removed so the next `begin` returns `New`. A missing or Complete key
    /// is unchanged and returns [`Error::NotInFlight`].
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock returns [`Error::Poisoned`].
    ///
    /// # Effects
    ///
    /// Mutates the in-memory map only.
    ///
    /// # Termination
    ///
    /// Expected constant-time map work.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotInFlight`] when the key is missing or complete.
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// store lock.
    pub fn fail(&self, key: &str) -> Result<(), Error> {
        let mut entries = lock(&self.entries)?;
        if matches!(entries.get(key), Some(Entry::InFlight { .. })) {
            entries.remove(key);
            Ok(())
        } else {
            Err(Error::NotInFlight)
        }
    }

    /// Remove expired entries and return how many were removed.
    ///
    /// # Ensures
    ///
    /// Removes exactly the entries for which `now - recorded_at >= ttl` and
    /// returns how many were removed; every live entry is unchanged.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock returns [`Error::Poisoned`].
    ///
    /// # Effects
    ///
    /// Mutates the in-memory map only.
    ///
    /// # Termination
    ///
    /// Terminates in time linear in the number of stored entries.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// store lock.
    pub fn cleanup(&self, now: Instant) -> Result<usize, Error> {
        let mut entries = lock(&self.entries)?;
        let before = entries.len();
        entries.retain(|_, entry| !entry.is_expired(now, self.ttl));
        Ok(before - entries.len())
    }

    /// Number of stored entries, including entries not yet cleaned up.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// store lock.
    pub fn len(&self) -> Result<usize, Error> {
        Ok(lock(&self.entries)?.len())
    }

    /// Whether the store has no entries. Expired entries still count until
    /// they are cleaned up or touched by another call.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] if another thread panicked while holding the
    /// store lock.
    pub fn is_empty(&self) -> Result<bool, Error> {
        self.len().map(|len| len == 0)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, Error> {
    mutex.lock().map_err(|_| Error::Poisoned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(capacity: u32, refill_per_second: f64) -> Limit {
        Limit::new(capacity, refill_per_second).unwrap()
    }

    fn at(base: Instant, seconds: u64) -> Instant {
        base + Duration::from_secs(seconds)
    }

    #[test]
    fn limit_rejects_bad_values() {
        assert!(matches!(Limit::new(0, 1.0), Err(Error::InvalidLimit)));
        assert!(matches!(Limit::new(1, 0.0), Err(Error::InvalidLimit)));
        assert!(matches!(Limit::new(1, f64::NAN), Err(Error::InvalidLimit)));
        assert!(matches!(
            Limit::new(1, f64::INFINITY),
            Err(Error::InvalidLimit)
        ));
        assert!(Limit::per_second(0).is_err());
    }

    #[test]
    fn burst_is_allowed_then_denied_with_retry() {
        let limiter = RateLimiter::new(limit(2, 1.0));
        let now = Instant::now();

        assert_eq!(
            limiter.check("client", now).unwrap(),
            Decision::Allow { remaining: 1 }
        );
        assert_eq!(
            limiter.check("client", now).unwrap(),
            Decision::Allow { remaining: 0 }
        );
        assert_eq!(
            limiter.check("client", now).unwrap(),
            Decision::Deny {
                retry_after: Duration::from_secs(1)
            }
        );
    }

    #[test]
    fn tokens_refill_over_time() {
        let limiter = RateLimiter::new(limit(2, 2.0));
        let now = Instant::now();

        let _ = limiter.check("client", now).unwrap();
        let _ = limiter.check("client", now).unwrap();
        assert!(!limiter.check("client", now).unwrap().is_allowed());

        let later = now + Duration::from_millis(500);
        assert!(limiter.check("client", later).unwrap().is_allowed());
    }

    #[test]
    fn keys_are_isolated() {
        let limiter = RateLimiter::new(limit(1, 1.0));
        let now = Instant::now();

        assert!(limiter.check("a", now).unwrap().is_allowed());
        assert!(!limiter.check("a", now).unwrap().is_allowed());
        assert!(limiter.check("b", now).unwrap().is_allowed());
        assert_eq!(limiter.tracked_keys().unwrap(), 2);
    }

    #[test]
    fn capacity_is_capped_after_a_long_idle() {
        let limiter = RateLimiter::new(limit(1, 1.0));
        let now = Instant::now();

        assert!(limiter.check("client", now).unwrap().is_allowed());
        let later = now + Duration::from_secs(3_600);
        assert!(limiter.check("client", later).unwrap().is_allowed());
        assert!(!limiter.check("client", later).unwrap().is_allowed());
    }

    #[test]
    fn cleanup_removes_idle_buckets() {
        let limiter = RateLimiter::new(limit(1, 1.0));
        let now = Instant::now();
        let _ = limiter.check("old", now).unwrap();

        assert_eq!(
            limiter
                .cleanup(now + Duration::from_secs(31), Duration::from_secs(30))
                .unwrap(),
            1
        );
        assert_eq!(limiter.tracked_keys().unwrap(), 0);
    }

    #[test]
    fn max_keys_evicts_the_oldest_bucket() {
        let limiter = RateLimiter::with_max_keys(limit(1, 1.0), 2).unwrap();
        let now = Instant::now();

        assert!(limiter.check("a", now).unwrap().is_allowed());
        assert!(limiter.check("b", at(now, 1)).unwrap().is_allowed());
        assert!(limiter.check("c", at(now, 2)).unwrap().is_allowed());
        assert_eq!(limiter.tracked_keys().unwrap(), 2);
        assert!(limiter.check("a", at(now, 2)).unwrap().is_allowed());
    }

    #[test]
    fn max_keys_must_be_positive() {
        assert!(matches!(
            RateLimiter::with_max_keys(limit(1, 1.0), 0),
            Err(Error::InvalidMaxKeys)
        ));
    }

    #[test]
    fn idempotency_new_in_flight_and_replay() {
        let store = IdempotencyStore::new(Duration::from_secs(10)).unwrap();
        let now = Instant::now();

        assert_eq!(store.begin("order:1", now).unwrap(), Begin::New);
        assert_eq!(store.begin("order:1", now).unwrap(), Begin::InFlight);

        let response = StoredResponse {
            status: 201,
            headers: vec![("content-type".into(), "application/json".into())],
            body: b"{\"id\":1}".to_vec(),
        };
        store.complete("order:1", now, response.clone()).unwrap();
        assert_eq!(
            store.begin("order:1", now).unwrap(),
            Begin::Replay(response)
        );
    }

    #[test]
    fn idempotency_entries_expire() {
        let store = IdempotencyStore::new(Duration::from_secs(10)).unwrap();
        let now = Instant::now();

        assert_eq!(store.begin("order:1", now).unwrap(), Begin::New);
        store
            .complete("order:1", now, StoredResponse::new(200, b"ok".to_vec()))
            .unwrap();
        assert_eq!(
            store
                .begin("order:1", now + Duration::from_secs(11))
                .unwrap(),
            Begin::New
        );
    }

    #[test]
    fn failure_releases_the_key() {
        let store = IdempotencyStore::new(Duration::from_secs(10)).unwrap();
        let now = Instant::now();

        assert_eq!(store.begin("job:1", now).unwrap(), Begin::New);
        store.fail("job:1").unwrap();
        assert_eq!(store.begin("job:1", now).unwrap(), Begin::New);
    }

    #[test]
    fn complete_requires_an_in_flight_key() {
        let store = IdempotencyStore::new(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            store.complete(
                "missing",
                Instant::now(),
                StoredResponse::new(200, b"ok".to_vec())
            ),
            Err(Error::NotInFlight)
        ));
    }

    #[test]
    fn expired_in_flight_is_replaced() {
        let store = IdempotencyStore::new(Duration::from_secs(10)).unwrap();
        let now = Instant::now();

        assert_eq!(store.begin("job:1", now).unwrap(), Begin::New);
        assert_eq!(
            store.begin("job:1", now + Duration::from_secs(11)).unwrap(),
            Begin::New
        );
        store
            .complete(
                "job:1",
                now + Duration::from_secs(12),
                StoredResponse::new(204, Vec::new()),
            )
            .unwrap();
        assert_eq!(store.len().unwrap(), 1);
    }

    #[test]
    fn cleanup_removes_expired_entries() {
        let store = IdempotencyStore::new(Duration::from_secs(10)).unwrap();
        let now = Instant::now();

        assert_eq!(store.begin("a", now).unwrap(), Begin::New);
        store
            .complete("a", now, StoredResponse::new(200, b"a".to_vec()))
            .unwrap();
        assert_eq!(store.begin("b", now).unwrap(), Begin::New);
        assert_eq!(store.cleanup(now + Duration::from_secs(11)).unwrap(), 2);
        assert_eq!(store.len().unwrap(), 0);
        assert!(store.is_empty().unwrap());
    }

    #[test]
    fn zero_ttl_is_rejected() {
        assert!(matches!(
            IdempotencyStore::new(Duration::ZERO),
            Err(Error::InvalidTtl)
        ));
    }

    #[test]
    fn idempotency_limits_reject_zero_values() {
        assert!(matches!(
            IdempotencyStore::with_limits(Duration::from_secs(10), 0, 10),
            Err(Error::InvalidMaxEntries)
        ));
        assert!(matches!(
            IdempotencyStore::with_limits(Duration::from_secs(10), 10, 0),
            Err(Error::InvalidMaxResponse)
        ));
    }

    #[test]
    fn idempotency_store_has_a_hard_entry_cap() {
        let store = IdempotencyStore::with_limits(Duration::from_secs(10), 1, 10).unwrap();
        let now = Instant::now();

        assert_eq!(store.begin("a", now).unwrap(), Begin::New);
        assert_eq!(store.begin("a", now).unwrap(), Begin::InFlight);
        assert!(matches!(store.begin("b", now), Err(Error::Capacity)));

        let later = now + Duration::from_secs(11);
        assert_eq!(store.begin("b", later).unwrap(), Begin::New);
    }

    #[test]
    fn idempotency_rejects_an_oversized_response() {
        let store = IdempotencyStore::with_limits(Duration::from_secs(10), 10, 2).unwrap();
        let now = Instant::now();

        assert_eq!(store.begin("job:1", now).unwrap(), Begin::New);
        assert!(matches!(
            store.complete(
                "job:1",
                now,
                StoredResponse::new(200, b"too-large".to_vec())
            ),
            Err(Error::ResponseTooLarge)
        ));
        store.fail("job:1").unwrap();
        assert_eq!(store.begin("job:1", now).unwrap(), Begin::New);
        store
            .complete("job:1", now, StoredResponse::new(200, b"ok".to_vec()))
            .unwrap();
    }
}
