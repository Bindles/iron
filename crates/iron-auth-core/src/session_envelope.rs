//! The versioned `auth.v2` session envelope.
//!
//! One session key, [`AUTH_ENVELOPE_KEY`], holds one JSON string keyed by auth
//! scope. Each scope entry carries its own user id, session version, CSRF token
//! and start time. The contract is normative in
//! `auth-v2-session-envelope.md`; this module is the neutral core helper that
//! every adapter uses.
//!
//! # Fail-closed rules
//!
//! A present `auth.v2` value is parsed once. If it is malformed, too large,
//! has an unsupported version, has a bad scope name or has any invalid entry,
//! the whole envelope fails closed: every scope is signed out and the reader
//! never falls back to legacy flat keys. Only an absent `auth.v2` reads the
//! legacy flat keys as the `user` scope.
//!
//! # Writes
//!
//! Writes emit `auth.v2` only and remove the four legacy signed-in keys
//! (`auth.user_id`, `auth.session_version`, `auth.signed_in_at` and
//! `auth.csrf`). Pending TOTP challenge keys (`auth.totp_*`) and non-auth
//! application keys stay untouched. A legacy entry without a CSRF value is
//! read with an empty CSRF value; the next write gives it a fresh token.
//!
//! # Concurrency
//!
//! The [`Session`] trait has no compare-and-swap operation. The read-modify-write
//! helpers here re-read the envelope on every call and never drop another
//! scope, but a host that can receive concurrent requests for one session must
//! serialize writes to that session in its session backend.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::config::is_valid_scope_name;
use crate::session::{Session, SessionError};

/// The single session key that holds the versioned auth envelope.
pub const AUTH_ENVELOPE_KEY: &str = "auth.v2";
/// The only supported envelope version.
pub const AUTH_ENVELOPE_VERSION: u32 = 2;
/// The maximum UTF-8 size of the serialized envelope, in bytes.
pub const AUTH_ENVELOPE_MAX_BYTES: usize = 16 * 1024;
/// The legacy flat key for the default scope's account id.
pub const LEGACY_USER_ID_KEY: &str = "auth.user_id";
/// The legacy flat key for the default scope's session version.
pub const LEGACY_SESSION_VERSION_KEY: &str = "auth.session_version";
/// The legacy flat key for the default scope's sign-in time.
pub const LEGACY_SIGNED_IN_AT_KEY: &str = "auth.signed_in_at";
/// The legacy flat key for the default scope's CSRF token.
pub const LEGACY_CSRF_KEY: &str = "auth.csrf";

/// The legacy signed-in keys removed by an auth write.
pub const LEGACY_SIGNED_IN_KEYS: [&str; 4] = [
    LEGACY_USER_ID_KEY,
    LEGACY_SESSION_VERSION_KEY,
    LEGACY_SIGNED_IN_AT_KEY,
    LEGACY_CSRF_KEY,
];

/// Why an `auth.v2` envelope or one of its entries is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EnvelopeError {
    /// The serialized envelope is larger than [`AUTH_ENVELOPE_MAX_BYTES`].
    TooLarge {
        /// The actual UTF-8 byte length.
        size: usize,
        /// The allowed maximum.
        limit: usize,
    },
    /// The value is not valid JSON or cannot be serialized.
    InvalidJson(String),
    /// The root object is missing or is not an object.
    InvalidRoot,
    /// The `v` field is missing, has the wrong type or is not [`AUTH_ENVELOPE_VERSION`].
    UnsupportedVersion,
    /// The `scopes` field is missing or is not an object.
    InvalidScopes,
    /// A scope name is not a valid slug or is reserved.
    InvalidScope(String),
    /// A required field in one scope entry is missing or has the wrong type.
    InvalidEntry {
        /// The scope that owns the bad entry.
        scope: String,
        /// The field that failed validation.
        field: &'static str,
    },
}

impl fmt::Display for EnvelopeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnvelopeError::TooLarge { size, limit } => {
                write!(
                    formatter,
                    "auth envelope is {size} bytes; the limit is {limit}"
                )
            }
            EnvelopeError::InvalidJson(detail) => {
                write!(formatter, "auth envelope is not valid JSON: {detail}")
            }
            EnvelopeError::InvalidRoot => {
                formatter.write_str("auth envelope root must be a JSON object")
            }
            EnvelopeError::UnsupportedVersion => {
                formatter.write_str("auth envelope version must be exactly 2")
            }
            EnvelopeError::InvalidScopes => {
                formatter.write_str("auth envelope scopes must be a JSON object")
            }
            EnvelopeError::InvalidScope(scope) => {
                write!(formatter, "auth envelope scope `{scope}` is invalid")
            }
            EnvelopeError::InvalidEntry { scope, field } => {
                write!(
                    formatter,
                    "auth envelope entry for scope `{scope}` has an invalid `{field}`"
                )
            }
        }
    }
}

impl std::error::Error for EnvelopeError {}

/// A session read or write failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEnvelopeError {
    /// The envelope itself is invalid.
    Envelope(EnvelopeError),
    /// The host session backend failed.
    Session(SessionError),
}

impl fmt::Display for SessionEnvelopeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionEnvelopeError::Envelope(error) => error.fmt(formatter),
            SessionEnvelopeError::Session(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for SessionEnvelopeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            SessionEnvelopeError::Envelope(error) => Some(error),
            SessionEnvelopeError::Session(error) => Some(error),
        }
    }
}

impl From<EnvelopeError> for SessionEnvelopeError {
    fn from(error: EnvelopeError) -> Self {
        SessionEnvelopeError::Envelope(error)
    }
}

impl From<SessionError> for SessionEnvelopeError {
    fn from(error: SessionError) -> Self {
        SessionEnvelopeError::Session(error)
    }
}

/// One authenticated scope entry inside the envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScopeSession {
    /// The account id in this scope's own user table, as canonical decimal digits.
    pub user_id: String,
    /// The account's session version when this scope signed in.
    pub session_version: u64,
    /// The non-empty per-scope CSRF token.
    pub csrf: String,
    /// Unix time in seconds when this scope's session started.
    pub started_at: i64,
}

impl ScopeSession {
    /// Build and validate one scope entry.
    pub fn new(
        user_id: impl Into<String>,
        session_version: u64,
        csrf: impl Into<String>,
        started_at: i64,
    ) -> Result<ScopeSession, EnvelopeError> {
        let session = ScopeSession {
            user_id: user_id.into(),
            session_version,
            csrf: csrf.into(),
            started_at,
        };
        session.validate("user")?;
        Ok(session)
    }

    fn validate(&self, scope: &str) -> Result<(), EnvelopeError> {
        if !is_canonical_user_id(&self.user_id) {
            return Err(EnvelopeError::InvalidEntry {
                scope: scope.to_string(),
                field: "user_id",
            });
        }
        if self.csrf.is_empty() {
            return Err(EnvelopeError::InvalidEntry {
                scope: scope.to_string(),
                field: "csrf",
            });
        }
        Ok(())
    }
}

/// The parsed `auth.v2` envelope: one entry per authenticated scope.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScopeEnvelope {
    scopes: BTreeMap<String, ScopeSession>,
}

impl ScopeEnvelope {
    /// An empty envelope, meaning no scope is signed in.
    pub fn new() -> ScopeEnvelope {
        ScopeEnvelope::default()
    }

    /// Parse and validate one serialized `auth.v2` value.
    ///
    /// Every scope entry is validated. One bad entry fails the whole envelope.
    pub fn parse(input: &str) -> Result<ScopeEnvelope, EnvelopeError> {
        if input.len() > AUTH_ENVELOPE_MAX_BYTES {
            return Err(EnvelopeError::TooLarge {
                size: input.len(),
                limit: AUTH_ENVELOPE_MAX_BYTES,
            });
        }
        // The compact form written by `to_json` is scanned directly. Any
        // other shape goes through the borrowed serde path and then the
        // general parser, which keeps the exact error rules for malformed
        // input, escapes, wrong types and duplicate keys.
        let mut canonical = ScopeEnvelope::new();
        if scan_canonical(
            input,
            |scope, user_id, session_version, csrf, started_at| {
                canonical.scopes.insert(
                    scope.to_string(),
                    ScopeSession {
                        user_id: user_id.to_string(),
                        session_version,
                        csrf: csrf.to_string(),
                        started_at,
                    },
                );
            },
        )
        .is_some()
        {
            return Ok(canonical);
        }
        match serde_json::from_str::<WireEnvelope<'_>>(input) {
            Ok(wire) => parse_wire(wire),
            Err(_) => Self::parse_value(input),
        }
    }

    /// The general parser over a `Value` tree.
    fn parse_value(input: &str) -> Result<ScopeEnvelope, EnvelopeError> {
        let value: Value = serde_json::from_str(input)
            .map_err(|error| EnvelopeError::InvalidJson(error.to_string()))?;
        let root = value.as_object().ok_or(EnvelopeError::InvalidRoot)?;
        if root.get("v").and_then(Value::as_u64) != Some(u64::from(AUTH_ENVELOPE_VERSION)) {
            return Err(EnvelopeError::UnsupportedVersion);
        }
        let scopes = root
            .get("scopes")
            .and_then(Value::as_object)
            .ok_or(EnvelopeError::InvalidScopes)?;
        let mut envelope = ScopeEnvelope::new();
        for (scope, entry) in scopes {
            if !is_valid_scope_name(scope) {
                return Err(EnvelopeError::InvalidScope(scope.clone()));
            }
            let entry = entry
                .as_object()
                .ok_or_else(|| EnvelopeError::InvalidEntry {
                    scope: scope.clone(),
                    field: "entry",
                })?;
            let user_id = entry
                .get("user_id")
                .and_then(Value::as_str)
                .ok_or_else(|| EnvelopeError::InvalidEntry {
                    scope: scope.clone(),
                    field: "user_id",
                })?;
            if !is_canonical_user_id(user_id) {
                return Err(EnvelopeError::InvalidEntry {
                    scope: scope.clone(),
                    field: "user_id",
                });
            }
            let session_version = entry
                .get("session_version")
                .and_then(Value::as_u64)
                .ok_or_else(|| EnvelopeError::InvalidEntry {
                    scope: scope.clone(),
                    field: "session_version",
                })?;
            let csrf = entry
                .get("csrf")
                .and_then(Value::as_str)
                .filter(|csrf| !csrf.is_empty())
                .ok_or_else(|| EnvelopeError::InvalidEntry {
                    scope: scope.clone(),
                    field: "csrf",
                })?;
            let started_at = entry
                .get("started_at")
                .and_then(Value::as_i64)
                .ok_or_else(|| EnvelopeError::InvalidEntry {
                    scope: scope.clone(),
                    field: "started_at",
                })?;
            envelope.scopes.insert(
                scope.clone(),
                ScopeSession {
                    user_id: user_id.to_string(),
                    session_version,
                    csrf: csrf.to_string(),
                    started_at,
                },
            );
        }
        Ok(envelope)
    }

    /// Serialize the envelope as one compact JSON string.
    ///
    /// The result is validated and must fit within [`AUTH_ENVELOPE_MAX_BYTES`].
    pub fn to_json(&self) -> Result<String, EnvelopeError> {
        self.validate()?;
        #[derive(Serialize)]
        struct Wire<'a> {
            v: u32,
            scopes: &'a BTreeMap<String, ScopeSession>,
        }
        let json = serde_json::to_string(&Wire {
            v: AUTH_ENVELOPE_VERSION,
            scopes: &self.scopes,
        })
        .map_err(|error| EnvelopeError::InvalidJson(error.to_string()))?;
        if json.len() > AUTH_ENVELOPE_MAX_BYTES {
            return Err(EnvelopeError::TooLarge {
                size: json.len(),
                limit: AUTH_ENVELOPE_MAX_BYTES,
            });
        }
        Ok(json)
    }

    /// Validate every scope name and entry.
    pub fn validate(&self) -> Result<(), EnvelopeError> {
        for (scope, entry) in &self.scopes {
            if !is_valid_scope_name(scope) {
                return Err(EnvelopeError::InvalidScope(scope.clone()));
            }
            entry.validate(scope)?;
        }
        Ok(())
    }

    /// Read one scope entry.
    pub fn get(&self, scope: &str) -> Option<&ScopeSession> {
        self.scopes.get(scope)
    }

    /// Mutably read one scope entry.
    pub fn get_mut(&mut self, scope: &str) -> Option<&mut ScopeSession> {
        self.scopes.get_mut(scope)
    }

    /// Insert or replace one scope entry, validating the scope and entry.
    pub fn insert(
        &mut self,
        scope: impl Into<String>,
        session: ScopeSession,
    ) -> Result<Option<ScopeSession>, EnvelopeError> {
        let scope = scope.into();
        if !is_valid_scope_name(&scope) {
            return Err(EnvelopeError::InvalidScope(scope));
        }
        session.validate(&scope)?;
        Ok(self.scopes.insert(scope, session))
    }

    /// Remove one scope entry.
    pub fn remove(&mut self, scope: &str) -> Option<ScopeSession> {
        self.scopes.remove(scope)
    }

    /// Every scope entry in stable scope-name order.
    pub fn scopes(&self) -> impl Iterator<Item = (&str, &ScopeSession)> {
        self.scopes
            .iter()
            .map(|(scope, entry)| (scope.as_str(), entry))
    }

    /// How many scopes are signed in.
    pub fn len(&self) -> usize {
        self.scopes.len()
    }

    /// Whether no scope is signed in.
    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }

    /// The CSRF token for one scope, when that scope is signed in.
    pub fn csrf_for(&self, scope: &str) -> Option<&str> {
        self.scopes
            .get(scope)
            .map(|entry| entry.csrf.as_str())
            .filter(|csrf| !csrf.is_empty())
    }

    /// Check a submitted CSRF token against one scope only.
    ///
    /// A token from another scope never matches. The comparison is
    /// constant-time over equal-length byte slices.
    pub fn csrf_matches(&self, scope: &str, submitted: &str) -> bool {
        if submitted.is_empty() {
            return false;
        }
        match self.csrf_for(scope) {
            Some(expected) => constant_time_eq(expected.as_bytes(), submitted.as_bytes()),
            None => false,
        }
    }
}

/// Scan the compact form written by [`ScopeEnvelope::to_json`] and hand every
/// validated entry to `visit`.
///
/// Returns `None` for any other text, including whitespace, escapes, a
/// different field order, unknown fields, duplicate keys or a malformed
/// number, so the caller uses the general parser and its exact error rules.
fn scan_canonical<'a>(
    input: &'a str,
    mut visit: impl FnMut(&'a str, &'a str, u64, &'a str, i64),
) -> Option<()> {
    fn take(input: &str, at: &mut usize, literal: &str) -> Option<()> {
        let rest = input.get(*at..)?;
        if rest.starts_with(literal) {
            *at += literal.len();
            Some(())
        } else {
            None
        }
    }

    let mut at = 0usize;
    take(input, &mut at, "{\"v\":2,\"scopes\":{")?;
    if take(input, &mut at, "}}").is_some() {
        return (at == input.len()).then_some(());
    }
    loop {
        take(input, &mut at, "\"")?;
        let rest = input.get(at..)?;
        let end = rest.find('"')?;
        let scope = &rest[..end];
        if scope.bytes().any(|byte| byte == b'\\' || byte < 0x20) || !is_valid_scope_name(scope) {
            return None;
        }
        at += end;
        take(input, &mut at, "\":{\"user_id\":\"")?;
        let rest = input.get(at..)?;
        let end = rest.find('"')?;
        let user_id = &rest[..end];
        if !is_canonical_user_id(user_id) {
            return None;
        }
        at += end;
        take(input, &mut at, "\",\"session_version\":")?;
        let (session_version, next) = take_unsigned(input, at)?;
        at = next;
        take(input, &mut at, ",\"csrf\":\"")?;
        let rest = input.get(at..)?;
        let end = rest.find('"')?;
        let csrf = &rest[..end];
        if csrf.is_empty() || csrf.bytes().any(|byte| byte == b'\\' || byte < 0x20) {
            return None;
        }
        at += end;
        take(input, &mut at, "\",\"started_at\":")?;
        let (started_at, next) = take_signed(input, at)?;
        at = next;
        take(input, &mut at, "}")?;
        visit(scope, user_id, session_version, csrf, started_at);
        if take(input, &mut at, ",").is_some() {
            continue;
        }
        take(input, &mut at, "}}")?;
        return (at == input.len()).then_some(());
    }
}

/// Read an unsigned canonical JSON integer at `at`: digits only, no leading
/// zero and no overflow.
fn take_unsigned(input: &str, at: usize) -> Option<(u64, usize)> {
    let bytes = input.as_bytes();
    let mut index = at;
    let mut value: u64 = 0;
    while let Some(byte) = bytes.get(index).filter(|byte| byte.is_ascii_digit()) {
        value = value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
        index += 1;
    }
    if index == at || (index - at > 1 && bytes[at] == b'0') {
        return None;
    }
    Some((value, index))
}

/// Read a signed canonical JSON integer at `at`.
fn take_signed(input: &str, at: usize) -> Option<(i64, usize)> {
    let bytes = input.as_bytes();
    let (negative, digits_at) = if bytes.get(at) == Some(&b'-') {
        (true, at + 1)
    } else {
        (false, at)
    };
    let (magnitude, next) = take_unsigned(input, digits_at)?;
    let value = if negative {
        if magnitude == 0 {
            return None;
        }
        match i64::try_from(magnitude) {
            Ok(value) => -value,
            Err(_) if magnitude == (1u64 << 63) => i64::MIN,
            Err(_) => return None,
        }
    } else {
        i64::try_from(magnitude).ok()?
    };
    Some((value, next))
}

/// Borrowed shape of a well-formed envelope, used by the fast path.
#[derive(Deserialize)]
struct WireEnvelope<'a> {
    v: Option<u64>,
    #[serde(borrow)]
    scopes: Option<WireScopes<'a>>,
}

/// Borrowed scope map, kept as a list so validation can use the same sorted
/// scope order and last-key-wins rule as the `Value` parser.
struct WireScopes<'a> {
    entries: Vec<(&'a str, WireEntry<'a>)>,
}

impl<'de: 'a, 'a> Deserialize<'de> for WireScopes<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ScopesVisitor<'a>(std::marker::PhantomData<&'a ()>);

        impl<'de: 'a, 'a> Visitor<'de> for ScopesVisitor<'a> {
            type Value = WireScopes<'a>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object of scopes")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries: Vec<(&'a str, WireEntry<'a>)> = Vec::new();
                while let Some((scope, entry)) = map.next_entry::<&'a str, WireEntry<'a>>()? {
                    if let Some(existing) = entries.iter_mut().find(|(name, _)| *name == scope) {
                        existing.1 = entry;
                    } else {
                        entries.push((scope, entry));
                    }
                }
                Ok(WireScopes { entries })
            }
        }

        deserializer.deserialize_map(ScopesVisitor(std::marker::PhantomData))
    }
}

/// Borrowed shape of one scope entry.
#[derive(Deserialize)]
struct WireEntry<'a> {
    #[serde(borrow)]
    user_id: Option<&'a str>,
    session_version: Option<u64>,
    #[serde(borrow)]
    csrf: Option<&'a str>,
    started_at: Option<i64>,
}

/// Validate the borrowed shape with the same rules and error order as
/// [`ScopeEnvelope::parse_value`], then hand every scope entry to `visit`.
fn for_each_valid_entry<'a>(
    wire: WireEnvelope<'a>,
    mut visit: impl FnMut(&'a str, &'a str, u64, &'a str, i64),
) -> Result<(), EnvelopeError> {
    if wire.v != Some(u64::from(AUTH_ENVELOPE_VERSION)) {
        return Err(EnvelopeError::UnsupportedVersion);
    }
    let Some(WireScopes { mut entries }) = wire.scopes else {
        return Err(EnvelopeError::InvalidScopes);
    };
    entries.sort_unstable_by(|left, right| left.0.cmp(right.0));
    for (scope, entry) in entries {
        if !is_valid_scope_name(scope) {
            return Err(EnvelopeError::InvalidScope(scope.to_string()));
        }
        let invalid = |field| EnvelopeError::InvalidEntry {
            scope: scope.to_string(),
            field,
        };
        let user_id = entry.user_id.ok_or_else(|| invalid("user_id"))?;
        if !is_canonical_user_id(user_id) {
            return Err(invalid("user_id"));
        }
        let session_version = entry
            .session_version
            .ok_or_else(|| invalid("session_version"))?;
        let csrf = entry
            .csrf
            .filter(|csrf| !csrf.is_empty())
            .ok_or_else(|| invalid("csrf"))?;
        let started_at = entry.started_at.ok_or_else(|| invalid("started_at"))?;
        visit(scope, user_id, session_version, csrf, started_at);
    }
    Ok(())
}

/// Build the full envelope from the borrowed shape.
fn parse_wire(wire: WireEnvelope<'_>) -> Result<ScopeEnvelope, EnvelopeError> {
    let mut envelope = ScopeEnvelope::new();
    for_each_valid_entry(wire, |scope, user_id, session_version, csrf, started_at| {
        envelope.scopes.insert(
            scope.to_string(),
            ScopeSession {
                user_id: user_id.to_string(),
                session_version,
                csrf: csrf.to_string(),
                started_at,
            },
        );
    })?;
    Ok(envelope)
}

/// The session facts a per-request login check needs: no CSRF value and no
/// other scopes.
pub(crate) struct LoginEntry {
    pub(crate) user_id: String,
    pub(crate) session_version: u64,
    pub(crate) started_at: i64,
}

/// Read one scope's login facts with the same validation and fail-closed rules
/// as [`read`], without building the full envelope.
pub(crate) async fn read_login(
    session: &dyn Session,
    scope: &str,
) -> Result<Option<LoginEntry>, SessionError> {
    if let Some(raw) = session.get(AUTH_ENVELOPE_KEY).await? {
        if raw.len() > AUTH_ENVELOPE_MAX_BYTES {
            return Ok(None);
        }
        let mut found = None;
        if scan_canonical(&raw, |name, user_id, session_version, _, started_at| {
            if name == scope {
                found = Some(LoginEntry {
                    user_id: user_id.to_string(),
                    session_version,
                    started_at,
                });
            }
        })
        .is_some()
        {
            return Ok(found);
        }
        return Ok(match serde_json::from_str::<WireEnvelope<'_>>(&raw) {
            Ok(wire) => {
                let mut found = None;
                let valid =
                    for_each_valid_entry(wire, |name, user_id, session_version, _, started_at| {
                        if name == scope {
                            found = Some(LoginEntry {
                                user_id: user_id.to_string(),
                                session_version,
                                started_at,
                            });
                        }
                    });
                if valid.is_ok() {
                    found
                } else {
                    None
                }
            }
            Err(_) => ScopeEnvelope::parse_value(&raw).ok().and_then(|envelope| {
                envelope.get(scope).map(|entry| LoginEntry {
                    user_id: entry.user_id.clone(),
                    session_version: entry.session_version,
                    started_at: entry.started_at,
                })
            }),
        });
    }
    Ok(read_legacy(session)
        .await?
        .get(scope)
        .map(|entry| LoginEntry {
            user_id: entry.user_id.clone(),
            session_version: entry.session_version,
            started_at: entry.started_at,
        }))
}

impl std::str::FromStr for ScopeEnvelope {
    type Err = EnvelopeError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        ScopeEnvelope::parse(input)
    }
}

/// Read the effective envelope for one request.
///
/// If `auth.v2` is present, it is parsed once. A malformed or unsupported
/// envelope fails closed to an empty envelope and never falls back to legacy
/// keys. If `auth.v2` is absent, the legacy flat keys are read as the `user`
/// scope only; missing or invalid legacy keys mean signed out.
pub async fn read(session: &dyn Session) -> Result<ScopeEnvelope, SessionError> {
    if let Some(raw) = session.get(AUTH_ENVELOPE_KEY).await? {
        return Ok(ScopeEnvelope::parse(&raw).unwrap_or_default());
    }
    read_legacy(session).await
}

/// Read one scope entry from the effective envelope.
pub async fn read_scope(
    session: &dyn Session,
    scope: &str,
) -> Result<Option<ScopeSession>, SessionError> {
    Ok(read(session).await?.get(scope).cloned())
}

async fn read_legacy(session: &dyn Session) -> Result<ScopeEnvelope, SessionError> {
    let Some(user_id) = session.get(LEGACY_USER_ID_KEY).await? else {
        return Ok(ScopeEnvelope::new());
    };
    if !is_canonical_user_id(&user_id) {
        return Ok(ScopeEnvelope::new());
    }
    let Some(version_raw) = session.get(LEGACY_SESSION_VERSION_KEY).await? else {
        return Ok(ScopeEnvelope::new());
    };
    let Some(session_version) = parse_non_negative_integer(&version_raw) else {
        return Ok(ScopeEnvelope::new());
    };
    let Some(signed_in_raw) = session.get(LEGACY_SIGNED_IN_AT_KEY).await? else {
        return Ok(ScopeEnvelope::new());
    };
    let Some(started_at) = parse_integer(&signed_in_raw) else {
        return Ok(ScopeEnvelope::new());
    };
    let csrf = session
        .get(LEGACY_CSRF_KEY)
        .await?
        .filter(|csrf| !csrf.is_empty())
        .unwrap_or_default();
    let mut envelope = ScopeEnvelope::new();
    envelope.scopes.insert(
        crate::config::DEFAULT_SCOPE.to_string(),
        ScopeSession {
            user_id,
            session_version,
            csrf,
            started_at,
        },
    );
    Ok(envelope)
}

/// Write the full envelope and remove the legacy signed-in keys.
///
/// Writes emit `auth.v2` only. Pending TOTP keys and non-auth application keys
/// stay untouched. An entry read from a legacy session without a CSRF value
/// gets a fresh token on this write.
pub async fn write(
    session: &mut dyn Session,
    envelope: &ScopeEnvelope,
) -> Result<(), SessionEnvelopeError> {
    let mut normalized = envelope.clone();
    for entry in normalized.scopes.values_mut() {
        if entry.csrf.is_empty() {
            entry.csrf = fresh_csrf();
        }
    }
    let json = normalized.to_json()?;
    session.set(AUTH_ENVELOPE_KEY, json).await?;
    for key in LEGACY_SIGNED_IN_KEYS {
        session.remove(key).await?;
    }
    Ok(())
}

/// Replace one scope entry and keep every other scope intact.
///
/// The envelope is re-read before the write. A legacy session migrates to
/// `auth.v2` on this write.
pub async fn set_scope(
    session: &mut dyn Session,
    scope: &str,
    entry: ScopeSession,
) -> Result<(), SessionEnvelopeError> {
    let mut envelope = read(session).await?;
    envelope.insert(scope, entry)?;
    write(session, &envelope).await
}

/// Remove one scope entry and keep every other scope intact.
///
/// Signing out of the last scope writes an empty `auth.v2` envelope; legacy
/// keys are never resurrected.
pub async fn remove_scope(
    session: &mut dyn Session,
    scope: &str,
) -> Result<(), SessionEnvelopeError> {
    if !is_valid_scope_name(scope) {
        return Err(EnvelopeError::InvalidScope(scope.to_string()).into());
    }
    let mut envelope = read(session).await?;
    envelope.remove(scope);
    write(session, &envelope).await
}

/// Rotate the host session while preserving every scope in the envelope.
///
/// The envelope is snapshotted before `session.regenerate()` and written back
/// after it. The acting scope keeps its identity and gets a fresh CSRF token;
/// every other scope entry and its CSRF token stay unchanged. A legacy session
/// migrates to `auth.v2` during the write.
pub async fn regenerate_preserving(
    session: &mut dyn Session,
    acting_scope: &str,
) -> Result<ScopeEnvelope, SessionEnvelopeError> {
    if !is_valid_scope_name(acting_scope) {
        return Err(EnvelopeError::InvalidScope(acting_scope.to_string()).into());
    }
    let mut snapshot = read(session).await?;
    session.regenerate().await?;
    for (scope, entry) in snapshot.scopes.iter_mut() {
        if scope == acting_scope || entry.csrf.is_empty() {
            entry.csrf = fresh_csrf();
        }
    }
    write(session, &snapshot).await?;
    Ok(snapshot)
}

fn fresh_csrf() -> String {
    Uuid::new_v4().simple().to_string()
}

fn is_canonical_user_id(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'))
}

fn parse_non_negative_integer(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<u64>().ok()
}

fn parse_integer(value: &str) -> Option<i64> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<i64>().ok()
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::MemorySession;

    fn entry(user_id: &str, version: u64, csrf: &str, started_at: i64) -> ScopeSession {
        ScopeSession::new(user_id, version, csrf, started_at).unwrap()
    }

    async fn set_raw(session: &mut MemorySession, raw: &str) {
        session
            .set(AUTH_ENVELOPE_KEY, raw.to_string())
            .await
            .unwrap();
    }

    fn envelope_json(scopes: &str) -> String {
        format!(r#"{{"v":2,"scopes":{{{scopes}}}}}"#)
    }

    fn valid_entry(user_id: &str, version: u64, csrf: &str, started_at: i64) -> String {
        format!(
            r#"{{"user_id":"{user_id}","session_version":{version},"csrf":"{csrf}","started_at":{started_at}}}"#
        )
    }

    #[test]
    fn u1_valid_v2_envelope_with_one_scope_parses() {
        let raw = envelope_json(&format!(
            r#""user":{}"#,
            valid_entry("42", 3, "csrf-user", 1_765_800_000)
        ));
        let envelope = ScopeEnvelope::parse(&raw).unwrap();
        assert_eq!(envelope.len(), 1);
        let user = envelope.get("user").unwrap();
        assert_eq!(user.user_id, "42");
        assert_eq!(user.session_version, 3);
        assert_eq!(user.csrf, "csrf-user");
        assert_eq!(user.started_at, 1_765_800_000);
        assert_eq!(envelope.to_json().unwrap(), raw);
    }

    #[tokio::test]
    async fn u2_absent_envelope_is_empty_and_legacy_may_still_be_read() {
        let mut session = MemorySession::new();
        assert!(read(&session).await.unwrap().is_empty());
        session
            .set(LEGACY_USER_ID_KEY, "7".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_SESSION_VERSION_KEY, "2".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_SIGNED_IN_AT_KEY, "1765800000".to_string())
            .await
            .unwrap();
        let envelope = read(&session).await.unwrap();
        assert_eq!(envelope.get("user").unwrap().user_id, "7");
    }

    #[tokio::test]
    async fn u3_malformed_json_fails_closed_for_every_scope() {
        assert!(matches!(
            ScopeEnvelope::parse("{"),
            Err(EnvelopeError::InvalidJson(_))
        ));
        let mut session = MemorySession::new();
        set_raw(&mut session, "{").await;
        assert!(read(&session).await.unwrap().is_empty());
    }

    #[test]
    fn u4_bad_root_missing_or_wrong_version_fails_closed() {
        for raw in [
            "[]",
            "{}",
            r#"{"scopes":{}}"#,
            r#"{"v":"2","scopes":{}}"#,
            r#"{"v":3,"scopes":{}}"#,
            r#"{"v":2.0,"scopes":{}}"#,
            r#"{"v":null,"scopes":{}}"#,
        ] {
            assert!(ScopeEnvelope::parse(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn u5_missing_or_non_object_scopes_fails_closed() {
        for raw in [
            r#"{"v":2}"#,
            r#"{"v":2,"scopes":[]}"#,
            r#"{"v":2,"scopes":"x"}"#,
        ] {
            assert!(matches!(
                ScopeEnvelope::parse(raw),
                Err(EnvelopeError::InvalidScopes)
            ));
        }
    }

    #[test]
    fn u6_invalid_and_reserved_scope_names_are_rejected() {
        let long = "a".repeat(33);
        for scope in ["Bad", "admin-x", "auth", "__conformance", long.as_str(), ""] {
            let raw = envelope_json(&format!(r#""{scope}":{}"#, valid_entry("1", 1, "csrf", 1)));
            assert!(
                matches!(
                    ScopeEnvelope::parse(&raw),
                    Err(EnvelopeError::InvalidScope(_))
                ),
                "{scope}"
            );
        }
    }

    #[test]
    fn u7_one_bad_entry_fails_the_whole_envelope() {
        let cases = [
            r#"{"user_id":"1","session_version":1,"csrf":"ok"}"#,
            r#"{"session_version":1,"csrf":"ok","started_at":1}"#,
            r#"{"user_id":"1","csrf":"ok","started_at":1}"#,
            r#"{"user_id":"1","session_version":1,"started_at":1}"#,
            r#"{"user_id":"1","session_version":1,"csrf":"ok"}"#,
            r#"{"user_id":1,"session_version":1,"csrf":"ok","started_at":1}"#,
            r#"{"user_id":"1","session_version":"1","csrf":"ok","started_at":1}"#,
            r#"{"user_id":"1","session_version":1,"csrf":1,"started_at":1}"#,
            r#"{"user_id":"1","session_version":1,"csrf":"ok","started_at":"1"}"#,
            r#""not-an-object""#,
        ];
        for bad in cases {
            let raw = envelope_json(&format!(
                r#""user":{},"admin":{}"#,
                valid_entry("1", 1, "ok", 1),
                bad
            ));
            assert!(ScopeEnvelope::parse(&raw).is_err(), "{bad}");
        }
    }

    #[test]
    fn u8_empty_scopes_is_valid_and_signed_out() {
        let envelope = ScopeEnvelope::parse(r#"{"v":2,"scopes":{}}"#).unwrap();
        assert!(envelope.is_empty());
        assert_eq!(envelope.len(), 0);
        assert_eq!(envelope.to_json().unwrap(), r#"{"v":2,"scopes":{}}"#);
    }

    #[test]
    fn u9_user_id_accepts_only_canonical_non_negative_decimal_strings() {
        for good in ["0", "1", "42", "9007199254740993"] {
            let raw = envelope_json(&format!(r#""user":{}"#, valid_entry(good, 1, "csrf", 1)));
            assert_eq!(
                ScopeEnvelope::parse(&raw)
                    .unwrap()
                    .get("user")
                    .unwrap()
                    .user_id,
                good
            );
        }
        for bad in ["", "01", "+1", "-1", " 1", "1 ", "1a", "1.0", "١"] {
            let raw = envelope_json(&format!(r#""user":{}"#, valid_entry(bad, 1, "csrf", 1)));
            assert!(ScopeEnvelope::parse(&raw).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn u10_session_version_started_at_and_csrf_rules_are_enforced() {
        for bad in [
            r#"{"user_id":"1","session_version":-1,"csrf":"ok","started_at":1}"#,
            r#"{"user_id":"1","session_version":1.5,"csrf":"ok","started_at":1}"#,
            r#"{"user_id":"1","session_version":1,"csrf":"","started_at":1}"#,
            r#"{"user_id":"1","session_version":1,"csrf":"ok","started_at":1.5}"#,
            r#"{"user_id":"1","session_version":1,"csrf":"ok","started_at":"1"}"#,
        ] {
            let raw = envelope_json(&format!(r#""user":{bad}"#));
            assert!(ScopeEnvelope::parse(&raw).is_err(), "{bad}");
        }
        let raw = envelope_json(&format!(r#""user":{}"#, valid_entry("1", 0, "ok", -1)));
        assert_eq!(
            ScopeEnvelope::parse(&raw)
                .unwrap()
                .get("user")
                .unwrap()
                .started_at,
            -1
        );
    }

    #[tokio::test]
    async fn u11_legacy_flat_keys_read_as_user_scope_only() {
        let mut session = MemorySession::new();
        session
            .set(LEGACY_USER_ID_KEY, "42".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_SESSION_VERSION_KEY, "3".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_SIGNED_IN_AT_KEY, "1765800000".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_CSRF_KEY, "legacy-csrf".to_string())
            .await
            .unwrap();
        let envelope = read(&session).await.unwrap();
        assert_eq!(envelope.len(), 1);
        let user = envelope.get("user").unwrap();
        assert_eq!(user.user_id, "42");
        assert_eq!(user.session_version, 3);
        assert_eq!(user.csrf, "legacy-csrf");
        assert_eq!(user.started_at, 1_765_800_000);
        assert!(envelope.get("admin").is_none());

        let mut invalid = MemorySession::new();
        invalid
            .set(LEGACY_USER_ID_KEY, "not-a-number".to_string())
            .await
            .unwrap();
        invalid
            .set(LEGACY_SESSION_VERSION_KEY, "3".to_string())
            .await
            .unwrap();
        invalid
            .set(LEGACY_SIGNED_IN_AT_KEY, "1765800000".to_string())
            .await
            .unwrap();
        assert!(read(&invalid).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn legacy_session_without_csrf_does_not_invent_one_on_read() {
        let mut session = MemorySession::new();
        session
            .set(LEGACY_USER_ID_KEY, "42".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_SESSION_VERSION_KEY, "3".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_SIGNED_IN_AT_KEY, "1765800000".to_string())
            .await
            .unwrap();
        let envelope = read(&session).await.unwrap();
        assert_eq!(envelope.get("user").unwrap().csrf, "");
        assert!(envelope.to_json().is_err());
        write(&mut session, &envelope).await.unwrap();
        let stored = read(&session).await.unwrap();
        assert!(!stored.get("user").unwrap().csrf.is_empty());
    }

    #[tokio::test]
    async fn u12_malformed_envelope_never_falls_back_to_legacy_keys() {
        let mut session = MemorySession::new();
        session
            .set(LEGACY_USER_ID_KEY, "42".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_SESSION_VERSION_KEY, "3".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_SIGNED_IN_AT_KEY, "1765800000".to_string())
            .await
            .unwrap();
        session
            .set(LEGACY_CSRF_KEY, "legacy-csrf".to_string())
            .await
            .unwrap();
        set_raw(&mut session, r#"{"v":3,"scopes":{}}"#).await;
        assert!(read(&session).await.unwrap().is_empty());
        assert!(read_scope(&session, "user").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn u13_write_emits_v2_only_and_removes_only_legacy_signed_in_keys() {
        let mut session = MemorySession::new();
        for key in LEGACY_SIGNED_IN_KEYS {
            session.set(key, "legacy".to_string()).await.unwrap();
        }
        session
            .set("auth.totp_challenge", "pending".to_string())
            .await
            .unwrap();
        session.set("app.theme", "dark".to_string()).await.unwrap();
        let mut envelope = ScopeEnvelope::new();
        envelope
            .insert("user", entry("42", 4, "csrf-user", 1_765_800_000))
            .unwrap();
        write(&mut session, &envelope).await.unwrap();
        assert!(session.get(AUTH_ENVELOPE_KEY).await.unwrap().is_some());
        for key in LEGACY_SIGNED_IN_KEYS {
            assert_eq!(session.get(key).await.unwrap(), None, "{key}");
        }
        assert_eq!(
            session.get("auth.totp_challenge").await.unwrap().as_deref(),
            Some("pending")
        );
        assert_eq!(
            session.get("app.theme").await.unwrap().as_deref(),
            Some("dark")
        );
    }

    #[tokio::test]
    async fn u14_updating_one_scope_leaves_other_entries_byte_for_byte_intact() {
        let admin = valid_entry("7", 1, "admin-csrf", 1_765_800_300);
        let raw = envelope_json(&format!(
            r#""user":{},"admin":{admin}"#,
            valid_entry("42", 4, "user-csrf", 1_765_800_000)
        ));
        let mut session = MemorySession::new();
        set_raw(&mut session, &raw).await;
        set_scope(
            &mut session,
            "user",
            entry("42", 5, "new-user-csrf", 1_765_800_010),
        )
        .await
        .unwrap();
        let stored = session.get(AUTH_ENVELOPE_KEY).await.unwrap().unwrap();
        assert!(
            stored.contains(&format!(r#""admin":{admin}"#)),
            "admin entry changed: {stored}"
        );
        let envelope = read(&session).await.unwrap();
        assert_eq!(envelope.get("user").unwrap().session_version, 5);
        assert_eq!(envelope.get("admin").unwrap().csrf, "admin-csrf");
    }

    #[tokio::test]
    async fn u15_sign_out_removes_only_the_acting_scope() {
        let raw = envelope_json(&format!(
            r#""user":{},"admin":{}"#,
            valid_entry("42", 4, "user-csrf", 1_765_800_000),
            valid_entry("7", 1, "admin-csrf", 1_765_800_300)
        ));
        let mut session = MemorySession::new();
        set_raw(&mut session, &raw).await;
        remove_scope(&mut session, "user").await.unwrap();
        let envelope = read(&session).await.unwrap();
        assert!(envelope.get("user").is_none());
        assert_eq!(envelope.get("admin").unwrap().user_id, "7");
        remove_scope(&mut session, "admin").await.unwrap();
        assert_eq!(
            session.get(AUTH_ENVELOPE_KEY).await.unwrap().as_deref(),
            Some(r#"{"v":2,"scopes":{}}"#)
        );
        assert!(read(&session).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn u16_rotation_preserves_all_scopes_and_other_csrf_tokens() {
        let admin = entry("7", 1, "admin-csrf", 1_765_800_300);
        let mut envelope = ScopeEnvelope::new();
        envelope
            .insert("user", entry("42", 4, "user-csrf", 1_765_800_000))
            .unwrap();
        envelope.insert("admin", admin.clone()).unwrap();
        let mut session = MemorySession::new();
        write(&mut session, &envelope).await.unwrap();
        let rotated = regenerate_preserving(&mut session, "user").await.unwrap();
        assert_eq!(rotated.get("admin"), Some(&admin));
        let user = rotated.get("user").unwrap();
        assert_eq!(user.user_id, "42");
        assert_eq!(user.session_version, 4);
        assert_eq!(user.started_at, 1_765_800_000);
        assert_ne!(user.csrf, "user-csrf");
        assert!(!user.csrf.is_empty());
        let stored = read(&session).await.unwrap();
        assert_eq!(stored, rotated);
        assert_eq!(stored.get("admin"), Some(&admin));
    }

    #[test]
    fn u17_csrf_lookup_is_per_scope() {
        let mut envelope = ScopeEnvelope::new();
        envelope
            .insert("user", entry("42", 4, "user-csrf", 1_765_800_000))
            .unwrap();
        envelope
            .insert("admin", entry("7", 1, "admin-csrf", 1_765_800_300))
            .unwrap();
        assert_eq!(envelope.csrf_for("user"), Some("user-csrf"));
        assert_eq!(envelope.csrf_for("admin"), Some("admin-csrf"));
        assert_eq!(envelope.csrf_for("missing"), None);
        assert!(envelope.csrf_matches("user", "user-csrf"));
        assert!(envelope.csrf_matches("admin", "admin-csrf"));
        assert!(!envelope.csrf_matches("user", "admin-csrf"));
        assert!(!envelope.csrf_matches("admin", "user-csrf"));
        assert!(!envelope.csrf_matches("user", ""));
        assert!(!envelope.csrf_matches("missing", "user-csrf"));
    }

    #[test]
    fn envelope_over_the_size_limit_fails_closed() {
        let huge = "a".repeat(AUTH_ENVELOPE_MAX_BYTES + 1);
        let mut envelope = ScopeEnvelope::new();
        envelope
            .insert("user", entry("42", 4, &huge, 1_765_800_000))
            .unwrap();
        assert!(matches!(
            envelope.to_json(),
            Err(EnvelopeError::TooLarge { .. })
        ));
        let raw = envelope_json(&format!(
            r#""user":{}"#,
            valid_entry("42", 4, &huge, 1_765_800_000)
        ));
        assert!(matches!(
            ScopeEnvelope::parse(&raw),
            Err(EnvelopeError::TooLarge { .. })
        ));
    }

    #[test]
    fn canonical_scan_accepts_only_the_compact_written_form() {
        let mut envelope = ScopeEnvelope::new();
        envelope
            .insert("user", entry("42", 4, "csrf-user", 1_765_800_000))
            .unwrap();
        envelope
            .insert("admin", entry("7", 1, "csrf-admin", 1_765_800_300))
            .unwrap();
        let raw = envelope.to_json().unwrap();
        let mut seen = Vec::new();
        assert!(
            scan_canonical(&raw, |scope, user_id, version, csrf, started| {
                seen.push((
                    scope.to_string(),
                    user_id.to_string(),
                    version,
                    csrf.to_string(),
                    started,
                ));
            })
            .is_some(),
            "{raw}"
        );
        assert_eq!(
            seen,
            vec![
                (
                    "admin".to_string(),
                    "7".to_string(),
                    1,
                    "csrf-admin".to_string(),
                    1_765_800_300
                ),
                (
                    "user".to_string(),
                    "42".to_string(),
                    4,
                    "csrf-user".to_string(),
                    1_765_800_000
                ),
            ]
        );
        assert!(scan_canonical("{\"v\":2,\"scopes\":{}}", |_, _, _, _, _| {}).is_some());
        for other in [
            r#"{ "v": 2, "scopes": {} }"#,
            r#"{"scopes":{},"v":2}"#,
            r#"{"v":2,"scopes":{"user":{"user_id":"1","session_version":1,"csrf":"a\\u0041","started_at":1}}}"#,
            r#"{"v":2,"scopes":{"user":{"user_id":"1","session_version":01,"csrf":"c","started_at":1}}}"#,
            r#"{"v":2,"scopes":{"user":{"user_id":"1","session_version":1,"csrf":"c","started_at":-0}}}"#,
            r#"{"v":2,"scopes":{"user":{"user_id":"1","session_version":1,"csrf":"c","started_at":1,"extra":1}}}"#,
            r#"{"v":2,"scopes":{"user":{"user_id":"1","session_version":1,"csrf":"c","started_at":1}}} "#,
        ] {
            assert!(
                scan_canonical(other, |_, _, _, _, _| {}).is_none(),
                "{other}"
            );
        }
        // A non-canonical but valid envelope still parses through the fallback.
        let reordered = r#"{ "scopes": { "user": { "csrf": "c", "started_at": 5, "session_version": 2, "user_id": "9" } }, "v": 2 }"#;
        let parsed = ScopeEnvelope::parse(reordered).unwrap();
        let user = parsed.get("user").unwrap();
        assert_eq!(
            (user.user_id.as_str(), user.session_version, user.started_at),
            ("9", 2, 5)
        );
    }

    #[tokio::test]
    async fn read_login_returns_only_the_requested_scope_and_fails_closed() {
        let mut envelope = ScopeEnvelope::new();
        envelope
            .insert("user", entry("42", 4, "csrf-user", 1_765_800_000))
            .unwrap();
        envelope
            .insert("admin", entry("7", 1, "csrf-admin", 1_765_800_300))
            .unwrap();
        let mut session = MemorySession::new();
        write(&mut session, &envelope).await.unwrap();
        let login = read_login(&session, "user").await.unwrap().unwrap();
        assert_eq!(login.user_id, "42");
        assert_eq!(login.session_version, 4);
        assert_eq!(login.started_at, 1_765_800_000);
        let admin = read_login(&session, "admin").await.unwrap().unwrap();
        assert_eq!((admin.user_id.as_str(), admin.session_version), ("7", 1));
        assert!(read_login(&session, "missing").await.unwrap().is_none());

        // One bad entry fails the whole envelope; legacy keys still read.
        set_raw(&mut session, r#"{"v":2,"scopes":{"user":{"user_id":"42","session_version":4,"csrf":"","started_at":1}}}"#).await;
        assert!(read_login(&session, "user").await.unwrap().is_none());
        let mut legacy = MemorySession::new();
        legacy
            .set(LEGACY_USER_ID_KEY, "7".to_string())
            .await
            .unwrap();
        legacy
            .set(LEGACY_SESSION_VERSION_KEY, "2".to_string())
            .await
            .unwrap();
        legacy
            .set(LEGACY_SIGNED_IN_AT_KEY, "1765800000".to_string())
            .await
            .unwrap();
        let login = read_login(&legacy, "user").await.unwrap().unwrap();
        assert_eq!(
            (
                login.user_id.as_str(),
                login.session_version,
                login.started_at
            ),
            ("7", 2, 1_765_800_000)
        );
        assert!(read_login(&legacy, "admin").await.unwrap().is_none());
    }

    #[test]
    fn unknown_extra_fields_are_ignored_not_trusted() {
        let raw = r#"{"v":2,"extra":true,"scopes":{"user":{"user_id":"42","session_version":4,"csrf":"csrf","started_at":1765800000,"admin":true,"extra":"x"}}}"#;
        let envelope = ScopeEnvelope::parse(raw).unwrap();
        let user = envelope.get("user").unwrap();
        assert_eq!(user.user_id, "42");
        assert_eq!(user.csrf, "csrf");
        assert_eq!(
            envelope.to_json().unwrap(),
            envelope_json(&format!(
                r#""user":{}"#,
                valid_entry("42", 4, "csrf", 1_765_800_000)
            ))
        );
    }
}
