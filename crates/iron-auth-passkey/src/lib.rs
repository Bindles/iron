//! WebAuthn passkey ceremonies for `iron-auth`.
//!
//! The service keeps every ceremony state on the server. A browser receives a
//! challenge and must return the matching response before the state expires.
//! Credentials are stored as `webauthn-rs` passkeys, so a user can register
//! more than one device and remove one without losing the others.
//!
//! This crate is the ceremony and storage layer. It does not own the login
//! session, the password, TOTP or recovery policy. A host calls
//! [`PasskeyService::start_registration`] after it has authenticated the user,
//! and [`PasskeyService::start_authentication`] after it has identified the
//! account (for example by email). The returned record is what the host maps
//! into its session. A discoverable, username-less login is deliberately not
//! claimed here.
//!
//! # Security properties
//!
//! * User verification is required in every ceremony.
//! * Registration and authentication states are random, single-use and expire.
//! * The challenge state never goes to the browser; only its random id does.
//! * A credential id must be unique across all accounts.
//! * The last-factor helper refuses to remove the only remaining factor.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine as _;
use iron_auth_core::StoreError;
use serde::{Deserialize, Serialize};
use webauthn_rs::prelude::{
    AuthenticationResult, CreationChallengeResponse, Passkey, PasskeyAuthentication,
    PasskeyRegistration, RequestChallengeResponse, Url, Webauthn, WebauthnBuilder, WebauthnError,
};
pub use webauthn_rs::prelude::{PublicKeyCredential, RegisterPublicKeyCredential, Uuid};

/// How long a ceremony state waits for its browser response.
pub const DEFAULT_CHALLENGE_TTL: Duration = Duration::from_secs(5 * 60);

/// The most concurrent ceremony states one service keeps.
///
/// An unauthenticated start endpoint must not let a client fill memory. A full
/// table first drops expired states; if none are expired, the new start is
/// refused instead of replacing a live challenge.
pub const MAX_CHALLENGE_STATES: usize = 1_024;

/// The relying-party settings. `rp_id` must be the effective domain of
/// `rp_origin`, and both must stay stable for the life of the credentials.
#[derive(Debug, Clone)]
pub struct PasskeyConfig {
    /// The relying-party id, such as `example.com`.
    pub rp_id: String,
    /// The exact browser origin, such as `https://example.com`.
    pub rp_origin: Url,
    /// The name a passkey manager shows to the user.
    pub rp_name: String,
    /// How long a registration or authentication state stays valid.
    pub challenge_ttl: Duration,
}

impl PasskeyConfig {
    /// Build and validate a relying-party configuration.
    ///
    /// `rp_origin` must be an absolute URL. `WebauthnBuilder` then checks that
    /// `rp_id` is its effective domain. Plain `http` is accepted only for a
    /// loopback origin (`localhost` or `*.localhost`);
    /// WebAuthn requires a secure context everywhere else. A localhost origin
    /// needs an explicit port when the browser uses a non-default port.
    pub fn new(
        rp_id: impl Into<String>,
        rp_origin: impl AsRef<str>,
        rp_name: impl Into<String>,
    ) -> Result<Self, PasskeyError> {
        let rp_origin = Url::parse(rp_origin.as_ref())
            .map_err(|error| PasskeyError::Configuration(format!("invalid rp_origin: {error}")))?;
        if !matches!(rp_origin.scheme(), "https" | "http") {
            return Err(PasskeyError::Configuration(
                "rp_origin must use http or https".to_string(),
            ));
        }
        if rp_origin.scheme() == "http" && !is_loopback_origin(&rp_origin) {
            return Err(PasskeyError::Configuration(
                "rp_origin must use https outside localhost".to_string(),
            ));
        }
        let rp_id = rp_id.into();
        // Validate the pair at construction, not only when the service starts,
        // so a typo fails before the host has accepted the configuration.
        WebauthnBuilder::new(&rp_id, &rp_origin)
            .map_err(|error| PasskeyError::Configuration(error.to_string()))?;
        Ok(PasskeyConfig {
            rp_id,
            rp_origin,
            rp_name: rp_name.into(),
            challenge_ttl: DEFAULT_CHALLENGE_TTL,
        })
    }

    /// Override the ceremony lifetime.
    pub fn with_challenge_ttl(mut self, ttl: Duration) -> Self {
        self.challenge_ttl = ttl;
        self
    }
}

/// A user the ceremony belongs to.
///
/// `unique_id` must stay stable for the account. It is stored inside the
/// credential and is not the email address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyUser {
    /// The host's account id.
    pub id: i64,
    /// A stable, non-secret user handle.
    pub unique_id: Uuid,
    /// The account name shown during registration, usually the email.
    pub name: String,
    /// A human-readable display name.
    pub display_name: String,
}

impl PasskeyUser {
    /// Build a user handle.
    pub fn new(
        id: i64,
        unique_id: Uuid,
        name: impl Into<String>,
        display_name: impl Into<String>,
    ) -> Self {
        PasskeyUser {
            id,
            unique_id,
            name: name.into(),
            display_name: display_name.into(),
        }
    }
}

/// One stored passkey and its host metadata.
///
/// The `passkey` field is serialisable and belongs in the account's database
/// row. It contains the public key and counter, never a private key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyRecord {
    /// The account that owns this credential.
    pub user_id: i64,
    /// The auth scope that owns this credential.
    ///
    /// A store shared by several scopes must keep records with different scopes
    /// apart even when their numeric `user_id` values match. Records saved
    /// before this field existed deserialize as `user`, the default auth scope.
    #[serde(default = "default_scope")]
    pub scope: String,
    /// A user-chosen label, such as `work laptop`.
    pub name: String,
    /// The credential id, base64url without padding.
    pub credential_id: String,
    /// The WebAuthn credential and its counters.
    pub passkey: Passkey,
    /// Creation time, in Unix seconds.
    pub created_at: i64,
    /// Last successful authentication, in Unix seconds.
    pub last_used_at: Option<i64>,
}

impl PasskeyRecord {
    /// The record for a newly registered credential in the default `user` scope.
    pub fn new(user_id: i64, name: impl Into<String>, passkey: Passkey) -> Self {
        let credential_id = credential_id(&passkey);
        PasskeyRecord {
            user_id,
            scope: default_scope(),
            name: name.into(),
            credential_id,
            passkey,
            created_at: now(),
            last_used_at: None,
        }
    }
}

fn default_scope() -> String {
    "user".to_string()
}

/// The credential store a host implements.
///
/// The service checks ownership and duplicate credential ids; the store must
/// make each method atomic. A duplicate credential id is
/// [`StoreError::Conflict`]. A store that returns another account's record is
/// a security bug, not a recoverable state.
#[async_trait]
pub trait PasskeyStore: Send + Sync {
    /// Every credential owned by one account, oldest first.
    async fn list(&self, user_id: i64) -> Result<Vec<PasskeyRecord>, StoreError>;

    /// Find one credential by its base64url id, across all accounts.
    async fn find_by_credential_id(
        &self,
        credential_id: &str,
    ) -> Result<Option<PasskeyRecord>, StoreError>;

    /// Insert a new credential. A duplicate id is a conflict.
    async fn insert(&self, record: PasskeyRecord) -> Result<(), StoreError>;

    /// Replace an existing credential owned by `user_id`.
    async fn update(&self, record: PasskeyRecord) -> Result<bool, StoreError>;

    /// Delete one credential owned by `user_id`; return whether it existed.
    async fn delete(&self, user_id: i64, credential_id: &str) -> Result<bool, StoreError>;
}

/// A bounded, thread-safe in-memory store for tests and single-process hosts.
#[derive(Debug, Default)]
pub struct MemoryPasskeyStore {
    records: Mutex<Vec<PasskeyRecord>>,
}

impl MemoryPasskeyStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Vec<PasskeyRecord>> {
        self.records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[async_trait]
impl PasskeyStore for MemoryPasskeyStore {
    async fn list(&self, user_id: i64) -> Result<Vec<PasskeyRecord>, StoreError> {
        Ok(self
            .lock()
            .iter()
            .filter(|record| record.user_id == user_id)
            .cloned()
            .collect())
    }

    async fn find_by_credential_id(
        &self,
        credential_id: &str,
    ) -> Result<Option<PasskeyRecord>, StoreError> {
        Ok(self
            .lock()
            .iter()
            .find(|record| record.credential_id == credential_id)
            .cloned())
    }

    async fn insert(&self, record: PasskeyRecord) -> Result<(), StoreError> {
        let mut records = self.lock();
        if records
            .iter()
            .any(|existing| existing.credential_id == record.credential_id)
        {
            return Err(StoreError::Conflict("credential id is already registered"));
        }
        records.push(record);
        Ok(())
    }

    async fn update(&self, record: PasskeyRecord) -> Result<bool, StoreError> {
        let mut records = self.lock();
        let Some(existing) = records.iter_mut().find(|existing| {
            existing.user_id == record.user_id && existing.credential_id == record.credential_id
        }) else {
            return Ok(false);
        };
        *existing = record;
        Ok(true)
    }

    async fn delete(&self, user_id: i64, credential_id: &str) -> Result<bool, StoreError> {
        let mut records = self.lock();
        let before = records.len();
        records
            .retain(|record| !(record.user_id == user_id && record.credential_id == credential_id));
        Ok(records.len() != before)
    }
}

/// The start of a registration ceremony.
#[derive(Debug, Clone, Serialize)]
pub struct RegistrationStart {
    /// The options the browser passes to `navigator.credentials.create`.
    pub challenge: CreationChallengeResponse,
    /// The server-side state id. Keep it in the session; never send the state.
    pub state_id: Uuid,
}

/// The start of an authentication ceremony.
#[derive(Debug, Clone, Serialize)]
pub struct AuthenticationStart {
    /// The options the browser passes to `navigator.credentials.get`.
    pub challenge: RequestChallengeResponse,
    /// The server-side state id. Keep it in the session; never send the state.
    pub state_id: Uuid,
}

/// A successful passkey authentication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedPasskey {
    /// The account that owns the credential.
    pub user_id: i64,
    /// The credential id, base64url without padding.
    pub credential_id: String,
    /// The credential's backup state after this authentication.
    pub backup_eligible: bool,
    /// Whether the credential is currently backed up.
    pub backup_state: bool,
}

/// The factors an account still has besides one passkey.
///
/// The host supplies this from its own account state. It prevents a UI from
/// deleting the last way into the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactorSummary {
    /// Whether the account has a password.
    pub has_password: bool,
    /// Whether TOTP is enabled.
    pub totp_enabled: bool,
    /// How many passkeys the account has, including the one being removed.
    pub passkey_count: usize,
}

/// Refuse to remove a passkey when it is the account's only remaining factor.
pub fn ensure_can_remove_passkey(summary: FactorSummary) -> Result<(), PasskeyError> {
    if summary.passkey_count <= 1 && !summary.has_password && !summary.totp_enabled {
        return Err(PasskeyError::LastFactor);
    }
    Ok(())
}

/// Require a recent authentication before a credential change.
///
/// `last_auth_at` and `now` are Unix seconds. A zero or future timestamp fails
/// closed. The caller decides which actions need this; adding or removing a
/// passkey is the expected one.
pub fn require_fresh_authentication(
    last_auth_at: i64,
    now: i64,
    maximum_age: Duration,
) -> Result<(), PasskeyError> {
    if last_auth_at <= 0 || last_auth_at > now {
        return Err(PasskeyError::StepUpRequired);
    }
    let age = now.saturating_sub(last_auth_at) as u64;
    if age > maximum_age.as_secs() {
        return Err(PasskeyError::StepUpRequired);
    }
    Ok(())
}

/// A passkey ceremony and credential service.
#[derive(Clone)]
pub struct PasskeyService {
    webauthn: Arc<Webauthn>,
    store: Arc<dyn PasskeyStore>,
    challenges: Arc<Mutex<HashMap<Uuid, Challenge>>>,
    challenge_ttl: Duration,
    scope: String,
}

impl fmt::Debug for PasskeyService {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PasskeyService")
            .field("store", &"PasskeyStore")
            .field("challenge_ttl", &self.challenge_ttl)
            .finish_non_exhaustive()
    }
}

enum Ceremony {
    Registration {
        user_id: i64,
        state: PasskeyRegistration,
    },
    Authentication {
        user_id: i64,
        state: PasskeyAuthentication,
    },
}

struct Challenge {
    ceremony: Ceremony,
    expires_at: Instant,
}

impl PasskeyService {
    /// Build the service and its relying-party configuration.
    pub fn new(config: PasskeyConfig, store: Arc<dyn PasskeyStore>) -> Result<Self, PasskeyError> {
        let webauthn = WebauthnBuilder::new(&config.rp_id, &config.rp_origin)
            .map_err(|error| PasskeyError::Configuration(error.to_string()))?
            .rp_name(&config.rp_name)
            .build()
            .map_err(|error| PasskeyError::Configuration(error.to_string()))?;
        Ok(PasskeyService {
            webauthn: Arc::new(webauthn),
            store,
            challenges: Arc::new(Mutex::new(HashMap::new())),
            challenge_ttl: config.challenge_ttl,
            scope: default_scope(),
        })
    }

    /// Bind the service to one auth scope.
    ///
    /// Every list, sign-in, rename and removal only sees credentials with this
    /// scope. Use it when several auth scopes share a [`PasskeyStore`]; the
    /// iron facade does this automatically with each scope name.
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = scope.into();
        self
    }

    /// The auth scope this service reads and writes.
    pub fn scope(&self) -> &str {
        &self.scope
    }

    /// Start a registration ceremony for an already-authenticated user.
    ///
    /// Existing credentials are excluded so the browser does not silently
    /// replace one. The returned state id is single-use and expires.
    pub async fn start_registration(
        &self,
        user: &PasskeyUser,
    ) -> Result<RegistrationStart, PasskeyError> {
        let existing = self.list(user.id).await?;
        let exclude = existing
            .iter()
            .map(|record| record.passkey.cred_id().clone())
            .collect();
        let (challenge, state) = self
            .webauthn
            .start_passkey_registration(
                user.unique_id,
                &user.name,
                &user.display_name,
                Some(exclude),
            )
            .map_err(PasskeyError::Webauthn)?;
        let state_id = self.insert_challenge(Ceremony::Registration {
            user_id: user.id,
            state,
        })?;
        Ok(RegistrationStart {
            challenge,
            state_id,
        })
    }

    /// Start a registration only after a fresh sign-in.
    ///
    /// This is the checked form every account-settings route should use. The
    /// plain [`PasskeyService::start_registration`] is for a host that has
    /// already enforced its own step-up policy.
    pub async fn start_registration_with_step_up(
        &self,
        user: &PasskeyUser,
        last_auth_at: i64,
        now: i64,
        maximum_age: Duration,
    ) -> Result<RegistrationStart, PasskeyError> {
        require_fresh_authentication(last_auth_at, now, maximum_age)?;
        self.start_registration(user).await
    }

    /// Finish a registration ceremony and store the credential.
    ///
    /// `name` is the label the user sees in the credential list. An empty name
    /// becomes `Passkey`.
    pub async fn finish_registration(
        &self,
        state_id: Uuid,
        response: &RegisterPublicKeyCredential,
        name: &str,
    ) -> Result<PasskeyRecord, PasskeyError> {
        let Ceremony::Registration { user_id, state } = self.take_challenge(state_id)? else {
            return Err(PasskeyError::WrongCeremony);
        };
        let passkey = self
            .webauthn
            .finish_passkey_registration(response, &state)
            .map_err(PasskeyError::Webauthn)?;
        let mut record = PasskeyRecord::new(user_id, normalize_name(name), passkey);
        record.scope = self.scope.clone();
        self.store
            .insert(record.clone())
            .await
            .map_err(PasskeyError::Store)?;
        Ok(record)
    }

    /// Start an authentication ceremony for one account.
    ///
    /// This is the account-known flow: the host finds the account first. A
    /// username-less, discoverable flow needs a separate challenge and is not
    /// claimed by this API.
    pub async fn start_authentication(
        &self,
        user_id: i64,
    ) -> Result<AuthenticationStart, PasskeyError> {
        let records = self.list(user_id).await?;
        if records.is_empty() {
            return Err(PasskeyError::NoCredentials);
        }
        let passkeys: Vec<Passkey> = records.into_iter().map(|record| record.passkey).collect();
        let (challenge, state) = self
            .webauthn
            .start_passkey_authentication(&passkeys)
            .map_err(PasskeyError::Webauthn)?;
        let state_id = self.insert_challenge(Ceremony::Authentication { user_id, state })?;
        Ok(AuthenticationStart {
            challenge,
            state_id,
        })
    }

    /// Finish an authentication ceremony and update the stored counter.
    pub async fn finish_authentication(
        &self,
        state_id: Uuid,
        response: &PublicKeyCredential,
    ) -> Result<AuthenticatedPasskey, PasskeyError> {
        let Ceremony::Authentication { user_id, state } = self.take_challenge(state_id)? else {
            return Err(PasskeyError::WrongCeremony);
        };
        let result = self
            .webauthn
            .finish_passkey_authentication(response, &state)
            .map_err(PasskeyError::Webauthn)?;
        let credential_id = credential_id_from_result(&result);
        let Some(mut record) = self
            .store
            .find_by_credential_id(&credential_id)
            .await
            .map_err(PasskeyError::Store)?
        else {
            return Err(PasskeyError::UnknownCredential);
        };
        if record.scope != self.scope || record.user_id != user_id {
            return Err(PasskeyError::WrongAccount);
        }
        let Some(_changed) = record.passkey.update_credential(&result) else {
            return Err(PasskeyError::UnknownCredential);
        };
        // The counter may not change for a synced passkey, but the account
        // owner still needs to see when the credential was last used.
        record.last_used_at = Some(now());
        self.store
            .update(record.clone())
            .await
            .map_err(PasskeyError::Store)?;
        let backup_eligible = result.backup_eligible();
        let backup_state = result.backup_state();
        Ok(AuthenticatedPasskey {
            user_id,
            credential_id,
            backup_eligible,
            backup_state,
        })
    }

    /// Every credential for one account in this service's scope.
    pub async fn list(&self, user_id: i64) -> Result<Vec<PasskeyRecord>, PasskeyError> {
        let mut records = self
            .store
            .list(user_id)
            .await
            .map_err(PasskeyError::Store)?;
        records.retain(|record| record.scope == self.scope);
        Ok(records)
    }

    /// Rename one credential owned by `user_id`.
    pub async fn rename(
        &self,
        user_id: i64,
        credential_id: &str,
        name: &str,
    ) -> Result<PasskeyRecord, PasskeyError> {
        let Some(mut record) = self
            .store
            .find_by_credential_id(credential_id)
            .await
            .map_err(PasskeyError::Store)?
        else {
            return Err(PasskeyError::UnknownCredential);
        };
        if record.scope != self.scope || record.user_id != user_id {
            return Err(PasskeyError::WrongAccount);
        }
        record.name = normalize_name(name);
        if !self
            .store
            .update(record.clone())
            .await
            .map_err(PasskeyError::Store)?
        {
            return Err(PasskeyError::UnknownCredential);
        }
        Ok(record)
    }

    /// Delete one credential after checking the last factor and step-up.
    ///
    /// `summary` must include the credential being removed. This is the checked
    /// form an account-settings route should use.
    pub async fn remove_with_step_up(
        &self,
        user_id: i64,
        credential_id: &str,
        summary: FactorSummary,
        last_auth_at: i64,
        now: i64,
        maximum_age: Duration,
    ) -> Result<bool, PasskeyError> {
        require_fresh_authentication(last_auth_at, now, maximum_age)?;
        ensure_can_remove_passkey(summary)?;
        self.remove(user_id, credential_id).await
    }

    /// Delete one credential owned by `user_id`.
    ///
    /// This method only enforces ownership. Use
    /// [`PasskeyService::remove_with_step_up`] for the account-settings path,
    /// or call [`ensure_can_remove_passkey`] and
    /// [`require_fresh_authentication`] yourself.
    pub async fn remove(&self, user_id: i64, credential_id: &str) -> Result<bool, PasskeyError> {
        let Some(record) = self
            .store
            .find_by_credential_id(credential_id)
            .await
            .map_err(PasskeyError::Store)?
        else {
            return Ok(false);
        };
        if record.scope != self.scope || record.user_id != user_id {
            return Ok(false);
        }
        self.store
            .delete(user_id, credential_id)
            .await
            .map_err(PasskeyError::Store)
    }

    fn insert_challenge(&self, ceremony: Ceremony) -> Result<Uuid, PasskeyError> {
        let now = Instant::now();
        let mut challenges = self
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        challenges.retain(|_, challenge| challenge.expires_at > now);
        if challenges.len() >= MAX_CHALLENGE_STATES {
            return Err(PasskeyError::TooManyChallenges);
        }
        let state_id = Uuid::new_v4();
        challenges.insert(
            state_id,
            Challenge {
                ceremony,
                expires_at: now + self.challenge_ttl,
            },
        );
        Ok(state_id)
    }

    fn take_challenge(&self, state_id: Uuid) -> Result<Ceremony, PasskeyError> {
        let now = Instant::now();
        let mut challenges = self
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(challenge) = challenges.remove(&state_id) else {
            return Err(PasskeyError::UnknownChallenge);
        };
        if challenge.expires_at <= now {
            return Err(PasskeyError::ExpiredChallenge);
        }
        Ok(challenge.ceremony)
    }
}

fn is_loopback_origin(origin: &Url) -> bool {
    match origin.host_str() {
        Some("localhost") => true,
        Some(host) if host.ends_with(".localhost") => true,
        Some(host) => host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback()),
        None => false,
    }
}

fn credential_id(passkey: &Passkey) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(passkey.cred_id().as_slice())
}

fn credential_id_from_result(result: &AuthenticationResult) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(result.cred_id().as_slice())
}

fn normalize_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        "Passkey".to_string()
    } else {
        name.chars().take(100).collect()
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// A passkey ceremony error.
#[derive(Debug)]
pub enum PasskeyError {
    /// The relying-party configuration is invalid.
    Configuration(String),
    /// The state id is unknown, already used, or was never issued.
    UnknownChallenge,
    /// The ceremony state expired.
    ExpiredChallenge,
    /// The state belongs to the other ceremony.
    WrongCeremony,
    /// The state table is full of live challenges.
    TooManyChallenges,
    /// The account has no registered passkey.
    NoCredentials,
    /// The credential is not stored.
    UnknownCredential,
    /// The credential belongs to another account.
    WrongAccount,
    /// Removing this passkey would leave no factor.
    LastFactor,
    /// A fresh authentication is required.
    StepUpRequired,
    /// The WebAuthn ceremony failed.
    Webauthn(WebauthnError),
    /// The host store failed.
    Store(StoreError),
}

impl fmt::Display for PasskeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PasskeyError::Configuration(message) => {
                write!(formatter, "passkey configuration: {message}")
            }
            PasskeyError::UnknownChallenge => {
                formatter.write_str("unknown or used passkey challenge")
            }
            PasskeyError::ExpiredChallenge => formatter.write_str("the passkey challenge expired"),
            PasskeyError::WrongCeremony => {
                formatter.write_str("the passkey ceremony kind does not match")
            }
            PasskeyError::TooManyChallenges => {
                formatter.write_str("too many live passkey challenges")
            }
            PasskeyError::NoCredentials => formatter.write_str("this account has no passkey"),
            PasskeyError::UnknownCredential => formatter.write_str("passkey credential not found"),
            PasskeyError::WrongAccount => {
                formatter.write_str("the passkey belongs to another account")
            }
            PasskeyError::LastFactor => {
                formatter.write_str("the last account factor cannot be removed")
            }
            PasskeyError::StepUpRequired => formatter.write_str("a fresh sign-in is required"),
            PasskeyError::Webauthn(error) => write!(formatter, "passkey ceremony failed: {error}"),
            PasskeyError::Store(error) => write!(formatter, "passkey store failed: {error}"),
        }
    }
}

impl std::error::Error for PasskeyError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PasskeyError::Webauthn(error) => Some(error),
            PasskeyError::Store(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(ttl: Duration) -> (PasskeyService, Arc<MemoryPasskeyStore>) {
        let store = Arc::new(MemoryPasskeyStore::new());
        let config = PasskeyConfig::new("example.com", "https://example.com", "Example")
            .unwrap()
            .with_challenge_ttl(ttl);
        (PasskeyService::new(config, store.clone()).unwrap(), store)
    }

    fn user() -> PasskeyUser {
        PasskeyUser::new(7, Uuid::new_v4(), "ada@example.com", "Ada")
    }

    #[test]
    fn config_requires_the_origin_to_match_the_rp_id() {
        assert!(PasskeyConfig::new("example.com", "https://example.com", "Example").is_ok());
        assert!(PasskeyConfig::new("example.com", "https://other.example", "Example").is_err());
        assert!(PasskeyConfig::new("example.com", "not a url", "Example").is_err());
        assert!(PasskeyConfig::new("example.com", "http://example.com", "Example").is_err());
        assert!(PasskeyConfig::new("localhost", "http://localhost:3000", "Example").is_ok());
        assert!(PasskeyConfig::new("localhost", "http://app.localhost:3000", "Example").is_ok());
    }

    #[tokio::test]
    async fn a_registration_state_is_single_use_and_unknown_state_is_refused() {
        let (service, _store) = service(DEFAULT_CHALLENGE_TTL);
        let start = service.start_registration(&user()).await.unwrap();
        assert!(start.state_id != Uuid::nil());
        // The response is cryptographically invalid, so finishing fails, but
        // the state must be consumed before that check.
        let response: RegisterPublicKeyCredential = serde_json::from_value(serde_json::json!({
            "id": "AA",
            "rawId": "AA",
            "response": {
                "attestationObject": "AA",
                "clientDataJSON": "AA"
            },
            "type": "public-key",
            "clientExtensionResults": {}
        }))
        .unwrap();
        assert!(service
            .finish_registration(start.state_id, &response, "laptop")
            .await
            .is_err());
        assert!(matches!(
            service
                .finish_registration(start.state_id, &response, "laptop")
                .await,
            Err(PasskeyError::UnknownChallenge)
        ));
    }

    #[tokio::test]
    async fn an_expired_state_is_refused() {
        let (service, _store) = service(Duration::ZERO);
        let start = service.start_registration(&user()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        let response: RegisterPublicKeyCredential = serde_json::from_value(serde_json::json!({
            "id": "AA",
            "rawId": "AA",
            "response": {
                "attestationObject": "AA",
                "clientDataJSON": "AA"
            },
            "type": "public-key",
            "clientExtensionResults": {}
        }))
        .unwrap();
        assert!(matches!(
            service
                .finish_registration(start.state_id, &response, "laptop")
                .await,
            Err(PasskeyError::ExpiredChallenge)
        ));
    }

    #[tokio::test]
    async fn authentication_without_a_credential_is_refused() {
        let (service, _store) = service(DEFAULT_CHALLENGE_TTL);
        assert!(matches!(
            service.start_authentication(7).await,
            Err(PasskeyError::NoCredentials)
        ));
    }

    #[test]
    fn the_last_factor_guard_keeps_one_way_in() {
        let only = FactorSummary {
            has_password: false,
            totp_enabled: false,
            passkey_count: 1,
        };
        assert!(matches!(
            ensure_can_remove_passkey(only),
            Err(PasskeyError::LastFactor)
        ));
        assert!(ensure_can_remove_passkey(FactorSummary {
            has_password: true,
            ..only
        })
        .is_ok());
        assert!(ensure_can_remove_passkey(FactorSummary {
            totp_enabled: true,
            ..only
        })
        .is_ok());
        assert!(ensure_can_remove_passkey(FactorSummary {
            passkey_count: 2,
            ..only
        })
        .is_ok());
    }

    #[tokio::test]
    async fn checked_registration_refuses_a_stale_step_up() {
        let (service, _store) = service(DEFAULT_CHALLENGE_TTL);
        assert!(matches!(
            service
                .start_registration_with_step_up(&user(), 100, 200, Duration::from_secs(60))
                .await,
            Err(PasskeyError::StepUpRequired)
        ));
        assert!(service
            .start_registration_with_step_up(&user(), 100, 130, Duration::from_secs(60))
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn checked_removal_refuses_a_stale_step_up_and_the_last_factor() {
        let (service, _store) = service(DEFAULT_CHALLENGE_TTL);
        let only = FactorSummary {
            has_password: false,
            totp_enabled: false,
            passkey_count: 1,
        };
        assert!(matches!(
            service
                .remove_with_step_up(7, "missing", only, 100, 200, Duration::from_secs(60))
                .await,
            Err(PasskeyError::StepUpRequired)
        ));
        assert!(matches!(
            service
                .remove_with_step_up(7, "missing", only, 100, 130, Duration::from_secs(60))
                .await,
            Err(PasskeyError::LastFactor)
        ));
    }

    #[test]
    fn step_up_has_a_bounded_age() {
        assert!(require_fresh_authentication(100, 130, Duration::from_secs(60)).is_ok());
        assert!(matches!(
            require_fresh_authentication(100, 200, Duration::from_secs(60)),
            Err(PasskeyError::StepUpRequired)
        ));
        assert!(matches!(
            require_fresh_authentication(0, 100, Duration::from_secs(60)),
            Err(PasskeyError::StepUpRequired)
        ));
        assert!(matches!(
            require_fresh_authentication(101, 100, Duration::from_secs(60)),
            Err(PasskeyError::StepUpRequired)
        ));
    }

    fn sample_record(user_id: i64, scope: &str, cred_id: &str, name: &str) -> PasskeyRecord {
        let coordinate = vec!["1"; 32].join(",");
        let passkey: Passkey = serde_json::from_str(&format!(
            r#"{{"cred":{{"cred_id":"{cred_id}","cred":{{"type_":"ES256","key":{{"EC_EC2":{{"curve":"SECP256R1","x":[{coordinate}],"y":[{coordinate}]}}}}}},"counter":0,"transports":null,"user_verified":true,"backup_eligible":false,"backup_state":false,"registration_policy":"preferred","extensions":{{"cred_protect":"NotRequested","hmac_create_secret":"NotRequested"}},"attestation":{{"data":"None","metadata":"None"}},"attestation_format":"None"}}}}"#
        ))
        .expect("the test credential is a valid stored passkey");
        let mut record = PasskeyRecord::new(user_id, name, passkey);
        record.scope = scope.to_string();
        record
    }

    #[tokio::test]
    async fn a_shared_store_keeps_scopes_apart_for_the_same_user_id() {
        let store = Arc::new(MemoryPasskeyStore::new());
        let config = PasskeyConfig::new("example.com", "https://example.com", "Example").unwrap();
        let user = PasskeyService::new(config.clone(), store.clone())
            .unwrap()
            .with_scope("user");
        let admin = PasskeyService::new(config.clone(), store.clone())
            .unwrap()
            .with_scope("admin");
        let other = PasskeyService::new(config, store.clone())
            .unwrap()
            .with_scope("other");
        let user_credential = "A".repeat(43);
        let admin_credential = format!("{}A", "B".repeat(42));
        store
            .insert(sample_record(7, "user", &user_credential, "Laptop"))
            .await
            .unwrap();
        store
            .insert(sample_record(7, "admin", &admin_credential, "Admin laptop"))
            .await
            .unwrap();

        let user_records = user.list(7).await.unwrap();
        assert_eq!(user_records.len(), 1);
        assert_eq!(user_records[0].name, "Laptop");
        let admin_records = admin.list(7).await.unwrap();
        assert_eq!(admin_records.len(), 1);
        assert_eq!(admin_records[0].name, "Admin laptop");
        assert!(other.list(7).await.unwrap().is_empty());

        let start = user.start_authentication(7).await.unwrap();
        let options = serde_json::to_string(&start.challenge).unwrap();
        assert!(options.contains(&user_credential));
        assert!(!options.contains(&admin_credential));
        assert!(matches!(
            other.start_authentication(7).await,
            Err(PasskeyError::NoCredentials)
        ));

        assert!(matches!(
            admin.rename(7, &user_credential, "Hijacked").await,
            Err(PasskeyError::WrongAccount)
        ));
        assert_eq!(user.list(7).await.unwrap()[0].name, "Laptop");
        assert!(!admin.remove(7, &user_credential).await.unwrap());
        assert_eq!(user.list(7).await.unwrap().len(), 1);
        assert!(user.remove(7, &user_credential).await.unwrap());
        assert!(user.list(7).await.unwrap().is_empty());
        assert_eq!(admin.list(7).await.unwrap()[0].name, "Admin laptop");
    }
}
