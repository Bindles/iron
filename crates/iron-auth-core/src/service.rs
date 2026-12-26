//! The neutral authentication service.
//!
//! It covers registration, sign-in, sign-out, session state, CSRF, remember-me,
//! password reset, confirmation, unlock, magic links, TOTP, account editing and
//! Google one-click. It uses only `AuthStore`, `Session`, `Mailer` and
//! `GoogleApi`; no framework type appears here.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use http::{HeaderName, HeaderValue, Method, StatusCode};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::audit::{AuditResult, AuditSink, AuthAuditEvent, NoopAuditSink};
use crate::config::{AuthConfig, CookieConfig};
use crate::decision::AuthenticationMethod;
use crate::error::AuthError;
use crate::http::{Cookie, Reply, RequestData, SameSite};
use crate::mailer::{Mailer, NoopMailer};
use crate::model::{ApiToken, AuthToken, AuthUser, PublicUser, TokenPurpose, Totp, UserPatch};
use crate::oauth::{GoogleApi, OAuthApi, OAuthProvider};
use crate::page;
use crate::passkey::{PasskeyBackend, PasskeyChallenge, PasskeyFactorSummary};
use crate::session::{Session, SessionDirectory, SessionError, SessionSummary};
use crate::session_envelope::{self, ScopeSession};
use crate::store::AuthStore;
use crate::store::StoreError;

/// The result type shared by the service.
pub type AuthResult<T> = Result<T, AuthError>;

pub(crate) const SESSION_METHODS: &str = "auth.methods";
pub(crate) const SESSION_IP: &str = "auth.ip";
const SESSION_USER_AGENT: &str = "auth.user_agent";
const SESSION_PASSKEY_STATE: &str = "auth.passkey_state";
const SESSION_PASSKEY_LAST_AUTH: &str = "auth.passkey_last_auth";

/// Session envelope failures become regular auth errors for public flows.
fn envelope_error(error: session_envelope::SessionEnvelopeError) -> AuthError {
    AuthError::internal(format!("auth session envelope: {error}"))
}

fn parse_user_id(entry: &ScopeSession) -> Option<i64> {
    entry.user_id.parse::<i64>().ok()
}

/// A safe local path to return to after sign-in.
///
/// Only same-origin absolute paths are accepted: a leading single `/`, no
/// backslash, no control characters and at most 2048 bytes. Scheme-relative
/// (`//host`) and absolute URLs are rejected.
fn safe_next(value: Option<&str>) -> Option<&str> {
    let value = value?;
    if value.is_empty() || value.len() > 2048 {
        return None;
    }
    if !value.starts_with('/') || value.starts_with("//") {
        return None;
    }
    if value
        .bytes()
        .any(|byte| byte == b'\\' || byte < 0x20 || byte == 0x7f)
    {
        return None;
    }
    Some(value)
}

fn login_with_next(config: &AuthConfig, next: &str) -> String {
    if next.is_empty() {
        config.path("/login")
    } else {
        format!(
            "{}?next={}",
            config.path("/login"),
            utf8_percent_encode(next, NON_ALPHANUMERIC)
        )
    }
}

/// A per-request view of the host session that serves the acting scope's CSRF
/// token while every value read and write still goes through the host.
struct ScopedSession<'a> {
    inner: &'a mut dyn Session,
    csrf: String,
}

impl<'a> ScopedSession<'a> {
    async fn new(inner: &'a mut dyn Session, scope: &str) -> ScopedSession<'a> {
        let envelope = session_envelope::read(inner).await.unwrap_or_default();
        let csrf = envelope
            .csrf_for(scope)
            .filter(|token| !token.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| inner.csrf_token().to_string());
        ScopedSession { inner, csrf }
    }
}

#[async_trait::async_trait]
impl Session for ScopedSession<'_> {
    async fn get(&self, key: &str) -> Result<Option<String>, SessionError> {
        self.inner.get(key).await
    }

    async fn set(&mut self, key: &str, value: String) -> Result<(), SessionError> {
        self.inner.set(key, value).await
    }

    async fn remove(&mut self, key: &str) -> Result<Option<String>, SessionError> {
        self.inner.remove(key).await
    }

    async fn regenerate(&mut self) -> Result<(), SessionError> {
        self.inner.regenerate().await?;
        let token = self.inner.csrf_token();
        if !token.is_empty() {
            self.csrf = token.to_string();
        }
        Ok(())
    }

    async fn destroy(&mut self) -> Result<(), SessionError> {
        self.inner.destroy().await?;
        self.csrf.clear();
        Ok(())
    }

    fn csrf_token(&self) -> &str {
        &self.csrf
    }

    fn id(&self) -> Option<&str> {
        self.inner.id()
    }
}

/// How recently a session must have started before it may sign out the others.
const RECENT_SIGN_IN_SECONDS: i64 = 300;

/// Argon2 needs about 19 MiB per hash. Bound the number that run at once so a
/// login burst waits for a permit instead of starting an unbounded set of
/// blocking threads.
const MAX_CONCURRENT_PASSWORD_TASKS: usize = 8;

/// A successful sign-in.
#[derive(Clone)]
pub struct SignIn {
    /// The account that signed in.
    pub user: PublicUser,
    /// The raw remember-cookie value, returned once.
    pub remember_token: Option<String>,
    /// Whether a second factor is still required.
    pub totp_required: bool,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignIn")
            .field("user", &self.user)
            .field(
                "remember_token",
                &self.remember_token.as_ref().map(|_| "[redacted]"),
            )
            .field("totp_required", &self.totp_required)
            .finish()
    }
}

/// A remembered browser that resumed its session.
///
/// `remember_token` is the new raw cookie value. The value that was presented
/// is deleted before this is returned, so a copied old cookie cannot resume a
/// second time.
#[derive(Clone)]
pub struct Resumed {
    /// The account that signed in.
    pub user: PublicUser,
    /// The replacement raw remember-cookie value, returned once.
    pub remember_token: String,
}

impl std::fmt::Debug for Resumed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Resumed")
            .field("user", &self.user)
            .field("remember_token", &"[redacted]")
            .finish()
    }
}

/// The application's authentication service.
#[derive(Clone)]
pub struct Auth {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) store: Arc<dyn AuthStore>,
    pub(crate) config: AuthConfig,
    pub(crate) cookies: CookieConfig,
    /// Built once. Every request asks for this name, and a fresh `format!`
    /// would allocate on each one.
    remember_cookie_name: String,
    pub(crate) throttle: Mutex<BTreeMap<String, Attempt>>,
    pub(crate) password_permits: Semaphore,
    pub(crate) mailer: Arc<dyn Mailer>,
    pub(crate) google: Option<Arc<dyn GoogleApi>>,
    pub(crate) oauth_providers: RwLock<BTreeMap<String, Arc<dyn OAuthApi>>>,
    pub(crate) passkeys: RwLock<Option<Arc<dyn PasskeyBackend>>>,
    pub(crate) audit: Arc<dyn AuditSink>,
    /// The host's session inventory, when it can enumerate its sessions.
    pub(crate) directory: RwLock<Option<Arc<dyn SessionDirectory>>>,
    /// Application auth mail catalogs, laid over the built-in catalogs.
    pub(crate) mail_translations: RwLock<Option<Arc<iron_i18n::Translations>>>,
    /// Host clock in Unix seconds; reads the system clock by default.
    clock: RwLock<Arc<dyn Fn() -> i64 + Send + Sync>>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Attempt {
    pub(crate) started: i64,
    pub(crate) count: u32,
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Auth")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

impl Auth {
    /// Build the service with a mailer that discards messages and no Google
    /// provider.
    pub fn new(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
    ) -> AuthResult<Auth> {
        Auth::new_with_mailer(store, config, cookies, Arc::new(NoopMailer))
    }

    /// Build the service with an audit sink and a mailer that discards mail.
    pub fn new_with_audit(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
        audit: Arc<dyn AuditSink>,
    ) -> AuthResult<Auth> {
        Auth::new_with_services(store, config, cookies, Arc::new(NoopMailer), None, audit)
    }

    /// Build the service with an explicit mailer.
    pub fn new_with_mailer(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
        mailer: Arc<dyn Mailer>,
    ) -> AuthResult<Auth> {
        Auth::new_with_services(
            store,
            config,
            cookies,
            mailer,
            None,
            Arc::new(NoopAuditSink),
        )
    }

    /// Build the service with an explicit mailer and audit sink.
    pub fn new_with_mailer_and_audit(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
        mailer: Arc<dyn Mailer>,
        audit: Arc<dyn AuditSink>,
    ) -> AuthResult<Auth> {
        Auth::new_with_services(store, config, cookies, mailer, None, audit)
    }

    /// Build the service with an explicit mailer and one-click provider.
    pub fn new_with_google(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
        mailer: Arc<dyn Mailer>,
        google: Option<Arc<dyn GoogleApi>>,
    ) -> AuthResult<Auth> {
        Auth::new_with_services(
            store,
            config,
            cookies,
            mailer,
            google,
            Arc::new(NoopAuditSink),
        )
    }

    /// Build the service with an explicit mailer, one-click provider and audit
    /// sink.
    pub fn new_with_google_and_audit(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
        mailer: Arc<dyn Mailer>,
        google: Option<Arc<dyn GoogleApi>>,
        audit: Arc<dyn AuditSink>,
    ) -> AuthResult<Auth> {
        Auth::new_with_services(store, config, cookies, mailer, google, audit)
    }

    fn new_with_services(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
        mailer: Arc<dyn Mailer>,
        google: Option<Arc<dyn GoogleApi>>,
        audit: Arc<dyn AuditSink>,
    ) -> AuthResult<Auth> {
        let config = config.normalized()?;
        cookies.validate()?;
        if config.google.is_some() && google.is_none() {
            return Err(AuthError::internal(
                "auth google is configured but no Google provider was supplied",
            ));
        }
        let remember_cookie_name = cookies.remember_name();
        Ok(Auth {
            inner: Arc::new(Inner {
                store,
                config,
                cookies,
                remember_cookie_name,
                throttle: Mutex::new(BTreeMap::new()),
                password_permits: Semaphore::new(MAX_CONCURRENT_PASSWORD_TASKS),
                mailer,
                google,
                oauth_providers: RwLock::new(BTreeMap::new()),
                passkeys: RwLock::new(None),
                audit,
                directory: RwLock::new(None),
                mail_translations: RwLock::new(None),
                clock: RwLock::new(Arc::new(crate::time::now_unix)),
            }),
        })
    }

    /// Register the code-exchange implementation for one provider.
    ///
    /// The provider name must be a built-in id (`google`, `github` or
    /// `microsoft`). Calling this again replaces the previous implementation.
    pub fn register_oauth_provider(&self, provider: &str, api: Arc<dyn OAuthApi>) {
        if let Some(kind) = OAuthProvider::parse(provider) {
            if let Ok(mut providers) = self.inner.oauth_providers.write() {
                providers.insert(kind.as_str().to_string(), api);
            }
        }
    }

    /// Register the host's passkey ceremony and credential backend.
    ///
    /// Set [`AuthConfig::passkey_enabled`] when registering one so the built-in
    /// pages show their passkey links. Calling this again replaces the backend.
    pub fn register_passkey_backend(&self, backend: Arc<dyn PasskeyBackend>) {
        if let Ok(mut slot) = self.inner.passkeys.write() {
            *slot = Some(backend);
        }
    }

    /// The effective policy.
    pub fn config(&self) -> &AuthConfig {
        &self.inner.config
    }

    /// The host cookie settings.
    pub fn cookies(&self) -> &CookieConfig {
        &self.inner.cookies
    }

    /// The cookie name a remembered browser sends.
    pub fn remember_cookie_name(&self) -> &str {
        &self.inner.remember_cookie_name
    }

    /// Use a host clock in Unix seconds for auth expiry, throttle, lock and
    /// session checks.
    ///
    /// The default reads the system clock. A host with a test clock can pass
    /// a function that reads it so session timeout, token expiry, throttle,
    /// lock and decision checks all follow that clock.
    pub fn with_clock<F>(self, clock: F) -> Auth
    where
        F: Fn() -> i64 + Send + Sync + 'static,
    {
        let mut guard = self
            .inner
            .clock
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Arc::new(clock);
        drop(guard);
        self
    }

    /// The current time in Unix seconds from the configured clock.
    pub(crate) fn now_unix(&self) -> i64 {
        let clock = self
            .inner
            .clock
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        clock()
    }

    /// Attach a session directory so the account can list and revoke its
    /// server-side sessions.
    ///
    /// A host that owns sessions but cannot enumerate them leaves this off;
    /// the session routes then answer 404 instead of an empty list that looks
    /// like "no other devices".
    pub fn with_session_directory(self, directory: Arc<dyn SessionDirectory>) -> Auth {
        *self
            .inner
            .directory
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Some(directory);
        self
    }

    pub(crate) fn session_directory(&self) -> Option<Arc<dyn SessionDirectory>> {
        self.inner
            .directory
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// Use application translations for auth mail, merged over the built-in
    /// catalogs.
    ///
    /// The service reads only the `auth.mail.*` subtree; other messages stay
    /// out of the mail catalog, and a locale without auth mail messages adds no
    /// language. Locales merge by language subtag (`fr-CA` under `fr`), so a
    /// view catalog can be passed unchanged. A key the supplied catalog lacks
    /// falls back to the built-in catalog for that locale, then English. The
    /// locale comes from [`AuthConfig::locale`]. This replaces any catalog
    /// supplied earlier. Pass a [`MailTranslations`](crate::MailTranslations) or
    /// an `Arc` of one.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use iron_auth_core::{Auth, AuthConfig, CookieConfig, MailTranslations, MemoryStore};
    ///
    /// let mut catalogs = MailTranslations::new("en");
    /// catalogs
    ///     .load_str(
    ///         "fr",
    ///         r#"{"auth":{"mail":{"reset_password":{"subject":"Réinitialisez votre mot de passe"}}}}"#,
    ///     )
    ///     .unwrap();
    /// let auth = Auth::new(
    ///     Arc::new(MemoryStore::new()),
    ///     AuthConfig {
    ///         locale: "fr".to_string(),
    ///         ..AuthConfig::default()
    ///     },
    ///     CookieConfig::default(),
    /// )
    /// .unwrap()
    /// .with_mail_translations(catalogs);
    /// assert_eq!(auth.config().locale, "fr");
    /// ```
    pub fn with_mail_translations(
        self,
        translations: impl Into<Arc<iron_i18n::Translations>>,
    ) -> Auth {
        let translations: Arc<iron_i18n::Translations> = translations.into();
        let merged = crate::mail_templates::with_application_catalog(&translations);
        *self
            .inner
            .mail_translations
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Some(Arc::new(merged));
        self
    }

    pub(crate) fn mail_translations(&self) -> Option<Arc<iron_i18n::Translations>> {
        self.inner
            .mail_translations
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// Record a security event. Delivery is best effort: an audit failure must
    /// not change an auth decision.
    pub(crate) async fn audit(&self, event: AuthAuditEvent) {
        let _ = self.inner.audit.record(event).await;
    }

    async fn audit_sign_in_failure(&self, user_id: Option<i64>, reason: &str, ip: Option<&str>) {
        self.audit(
            AuthAuditEvent::new("auth.sign_in", AuditResult::Failure)
                .with_user_id(user_id)
                .with_ip(ip)
                .with_metadata("reason", reason),
        )
        .await;
    }

    /// Register an account.
    ///
    /// With `confirmable` on, the account gets a confirmation mail and cannot
    /// sign in until the link is used. The HTTP route with confirmable on shows
    /// a message instead of signing the browser in.
    pub async fn register(
        &self,
        email: &str,
        password: &str,
        confirmation: &str,
    ) -> AuthResult<PublicUser> {
        if !self.inner.config.modules.registerable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let email = AuthUser::normalize_email(email);
        self.validate_email_rule(&email)?;
        self.validate_password(password, confirmation)?;
        if self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
            .is_some()
        {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "has already been taken",
            ));
        }
        let now = crate::time::format(self.now_unix());
        let encrypted_password = self.hash_password(password).await?;
        let user = AuthUser {
            email,
            encrypted_password,
            confirmed_at: if self.inner.config.confirmable {
                String::new()
            } else {
                now.clone()
            },
            created_at: now.clone(),
            updated_at: now,
            ..AuthUser::default()
        };
        let user = self
            .inner
            .store
            .insert_user(user)
            .await
            .map_err(AuthError::from_store)?;
        self.audit(
            AuthAuditEvent::new("auth.register", AuditResult::Success)
                .with_user_id(user.id)
                .with_metadata("email", user.email.clone()),
        )
        .await;
        if self.inner.config.confirmable {
            self.issue_confirmation(&user).await?;
        }
        self.public_user(&user).await
    }

    /// Verify a password, start a session and optionally issue a remember
    /// token.
    pub async fn sign_in(
        &self,
        email: &str,
        password: &str,
        remember: bool,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        if !self.inner.config.modules.database_authenticatable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let email = AuthUser::normalize_email(email);
        let email_key = format!("login:{email}");
        if !self.throttle(&email_key) {
            self.audit_sign_in_failure(None, "throttled", ip).await;
            return Err(AuthError::throttled());
        }
        // Laravel throttles a login by both the account and the client IP. The
        // account key stops guesses against one address; the IP key stops one
        // client from spraying many addresses. The IP budget is wider so a
        // shared office address is not punished like a single account.
        let ip_key = ip.map(|ip| format!("login-ip:{ip}"));
        if let Some(key) = &ip_key {
            let limit = self.inner.config.throttle_attempts.saturating_mul(4);
            if !self.throttle_with_limit(key, limit) {
                self.audit_sign_in_failure(None, "throttled", ip).await;
                return Err(AuthError::throttled());
            }
        }
        let Some(mut user) = self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
        else {
            self.verify_dummy_password(password).await?;
            self.audit_sign_in_failure(None, "invalid_credentials", ip)
                .await;
            return Err(AuthError::invalid_credentials());
        };

        if self.inner.config.modules.lockable && user.locked() {
            if !lock_expired(&user, self.inner.config.unlock_in, self.now_unix()) {
                self.audit_sign_in_failure(user.id, "locked", ip).await;
                return Err(AuthError::locked());
            }
            user.locked_at.clear();
            user.failed_attempts = 0;
        }

        if !self
            .verify_password(password, &user.encrypted_password)
            .await?
        {
            self.record_failure(&user, ip).await?;
            self.audit_sign_in_failure(user.id, "invalid_credentials", ip)
                .await;
            return Err(AuthError::invalid_credentials());
        }

        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            self.audit_sign_in_failure(user.id, "unconfirmed", ip).await;
            return Err(AuthError::unconfirmed());
        }

        // Clear the account key after a success. The IP key is deliberately
        // not cleared: an attacker with one valid account must not be able to
        // reset the IP budget and keep spraying other accounts.
        self.clear_throttle(&email_key);
        // Rehash after the guarded sign-in write, not before it. That write
        // re-checks the password hash, so a hash changed mid-request would look
        // like a concurrent password change and fail the sign-in.
        let rehash_id = user.id;
        let rehash_hash = user.encrypted_password.clone();
        let sign_in = self.finish_sign_in(user, remember, ip, session).await?;
        if let Some(id) = rehash_id {
            self.rehash_password_if_needed(id, &rehash_hash, password)
                .await;
        }
        Ok(sign_in)
    }

    /// The current user for a session, enforcing version, lockout, confirmation
    /// and absolute timeout.
    pub async fn current_user(&self, session: &dyn Session) -> AuthResult<Option<PublicUser>> {
        let Some(entry) = session_envelope::read_login(session, &self.inner.config.scope)
            .await
            .map_err(AuthError::from_session)?
        else {
            return Ok(None);
        };
        let Some(id) = entry.user_id.parse::<i64>().ok() else {
            return Ok(None);
        };
        let Some((user, totp)) = self
            .inner
            .store
            .find_user_with_totp(id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        if entry.session_version != user.session_version as u64 {
            return Ok(None);
        }
        if self.inner.config.modules.lockable
            && user.locked()
            && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix())
        {
            return Ok(None);
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Ok(None);
        }
        let timeout = self.inner.config.timeout.as_secs() as i64;
        if self.inner.config.modules.timeoutable
            && timeout > 0
            && self.now_unix() - entry.started_at >= timeout
        {
            return Ok(None);
        }
        Ok(Some(self.public_user_with_totp(&user, totp).await?))
    }

    /// Resume a remembered browser from its raw cookie value.
    ///
    /// The presented token is used once. This deletes it, stores a fresh token
    /// for the same account, and returns the new raw value. A caller that
    /// ignores the value leaves the browser with a dead remember cookie.
    pub async fn resume(
        &self,
        raw: &str,
        session: &mut dyn Session,
    ) -> AuthResult<Option<Resumed>> {
        if raw.is_empty() || !self.inner.config.modules.rememberable {
            return Ok(None);
        }
        let Some(token) = self
            .inner
            .store
            .find_token(&digest(raw), TokenPurpose::Remember)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        if token.expired_at(self.now_unix()) {
            return Ok(None);
        }
        let Some(user) = self
            .inner
            .store
            .find_user_by_id(token.user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        if self.inner.config.modules.lockable
            && user.locked()
            && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix())
        {
            return Ok(None);
        }
        if self.totp_enabled(user.id.unwrap_or_default()).await? {
            self.inner
                .store
                .delete_tokens(user.id.unwrap_or_default(), TokenPurpose::Remember)
                .await
                .map_err(AuthError::from_store)?;
            return Ok(None);
        }
        let Some((version, _)) = raw.split_once('.') else {
            return Ok(None);
        };
        if version.parse::<i64>().ok() != Some(user.session_version) {
            return Ok(None);
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Ok(None);
        }
        // Consume first, so two requests that present the same cookie cannot
        // both rotate it. The loser reads "no token" and starts no session.
        let Some(user_id) = user.id else {
            return Ok(None);
        };
        if self
            .inner
            .store
            .consume_token(&digest(raw), TokenPurpose::Remember)
            .await
            .map_err(AuthError::from_store)?
            .is_none()
        {
            return Ok(None);
        }
        let renewed = remember_token(user.session_version);
        let row = AuthToken::new(
            user_id,
            TokenPurpose::Remember,
            digest(&renewed),
            crate::time::format(self.now_unix() + self.inner.config.remember_for.as_secs() as i64),
        );
        // One live remember token per account, as on sign-in. The old row is
        // already gone, so a failure here fails closed and the browser keeps a
        // dead cookie until its next password sign-in.
        self.inner
            .store
            .replace_tokens(user_id, TokenPurpose::Remember, &[row])
            .await
            .map_err(AuthError::from_store)?;
        self.start_session(&user, session, &[AuthenticationMethod::Remember])
            .await?;
        Ok(Some(Resumed {
            user: self.public_user(&user).await?,
            remember_token: renewed,
        }))
    }

    /// End a session and revoke its account's remember tokens.
    pub async fn sign_out(
        &self,
        user: Option<&PublicUser>,
        session: &mut dyn Session,
    ) -> AuthResult<()> {
        let envelope = session_envelope::read(session)
            .await
            .map_err(AuthError::from_session)?;
        let user_id = match user {
            Some(user) => Some(user.id),
            None => envelope
                .get(&self.inner.config.scope)
                .and_then(parse_user_id),
        };
        if let Some(user_id) = user_id {
            self.inner
                .store
                .delete_tokens(user_id, TokenPurpose::Remember)
                .await
                .map_err(AuthError::from_store)?;
        }
        self.clear_scope_session(session).await?;
        if let Some(user_id) = user_id {
            self.audit(AuthAuditEvent::new("auth.logout", AuditResult::Success).with_user(user_id))
                .await;
        }
        Ok(())
    }

    /// Clear the acting scope's envelope entry and scope-local metadata.
    pub(crate) async fn clear_scope_session(&self, session: &mut dyn Session) -> AuthResult<()> {
        self.clear_totp_challenge(session).await?;
        session
            .remove(&self.scope_meta_key(SESSION_PASSKEY_STATE))
            .await
            .map_err(AuthError::from_session)?;
        session
            .remove(&self.scope_meta_key(SESSION_PASSKEY_LAST_AUTH))
            .await
            .map_err(AuthError::from_session)?;
        session
            .remove(&self.scope_meta_key(SESSION_METHODS))
            .await
            .map_err(AuthError::from_session)?;
        session
            .remove(&self.scope_meta_key(SESSION_IP))
            .await
            .map_err(AuthError::from_session)?;
        session
            .remove(&self.scope_meta_key(SESSION_USER_AGENT))
            .await
            .map_err(AuthError::from_session)?;
        // Preserve non-auth application data and every other scope.
        session_envelope::remove_scope(session, &self.inner.config.scope)
            .await
            .map_err(envelope_error)?;
        Ok(())
    }

    pub(crate) fn scope_meta_key(&self, base: &str) -> String {
        format!("{base}.{}", self.inner.config.scope)
    }

    pub(crate) fn totp_key(&self, base: &str) -> String {
        format!("{base}.{}", self.inner.config.scope)
    }

    /// Dispatch one neutral auth request.
    ///
    /// A resume rotates the remember token. The reply carries the replacement
    /// cookie, unless the action already set or cleared that cookie itself.
    pub async fn handle(&self, request: RequestData, session: &mut dyn Session) -> Reply {
        let scope = self.inner.config.scope.clone();
        let mut scoped = ScopedSession::new(session, &scope).await;
        let session = &mut scoped as &mut dyn Session;
        let mut renewed = None;
        let reply = self.dispatch(request, session, &mut renewed).await;
        match renewed {
            Some(raw)
                if !reply
                    .cookies
                    .iter()
                    .any(|cookie| cookie.name == self.remember_cookie_name()) =>
            {
                self.with_remember(reply, Some(&raw))
            }
            _ => reply,
        }
    }

    async fn dispatch(
        &self,
        request: RequestData,
        session: &mut dyn Session,
        renewed: &mut Option<String>,
    ) -> Reply {
        if !self.path_allowed(&request.path) {
            return self.status_reply(StatusCode::NOT_FOUND, &request, session);
        }
        let action = match action(&request.method, &request.path) {
            Ok(action) => action,
            Err(status) => return self.status_reply(status, &request, session),
        };
        if !self.action_allowed(&action) {
            return self.status_reply(StatusCode::NOT_FOUND, &request, session);
        }

        if action.mutation() && !self.csrf_valid(&request, session) {
            return self.error_reply(AuthError::forbidden(), &request, session);
        }

        let mut user = match self.current_user(session).await {
            Ok(user) => user,
            Err(error) => return self.finish(self.error_body(error, &request, session)),
        };
        if user.is_none() {
            // An existing entry that no longer authenticates (stale version,
            // timeout, missing/locked/unconfirmed account) is cleared for this
            // scope only. Other scopes in the envelope stay untouched.
            let stale = session_envelope::read(session)
                .await
                .map(|envelope| envelope.get(&self.inner.config.scope).is_some())
                .unwrap_or(false);
            if stale {
                if let Err(error) = self.clear_scope_session(session).await {
                    return self.finish(self.error_body(error, &request, session));
                }
            }
            if let Some(raw) = request.remember_token.as_deref() {
                match self.resume(raw, session).await {
                    Ok(Some(resumed)) => {
                        user = Some(resumed.user);
                        *renewed = Some(resumed.remember_token);
                    }
                    Ok(None) => {}
                    Err(error) => return self.finish(self.error_body(error, &request, session)),
                }
            }
        }
        // Record the device once per signed-in session. It is best effort: a
        // host session without room for the key still signs the user in.
        if user.is_some() {
            let key = self.scope_meta_key(SESSION_USER_AGENT);
            if let Ok(None) = session.get(&key).await {
                if let Some(agent) = request
                    .user_agent
                    .as_deref()
                    .filter(|agent| !agent.is_empty())
                {
                    let _ = session.set(&key, agent.to_string()).await;
                }
            }
        }

        match action {
            Action::Home => {
                let location = if user.is_some() {
                    self.inner.config.after_sign_in_path.clone()
                } else {
                    self.inner.config.path("/login")
                };
                self.finish(Reply::redirect(location))
            }
            Action::LoginPage => {
                let next = safe_next(request.params.get("next")).unwrap_or("");
                if user.is_some() {
                    let location = if next.is_empty() {
                        self.inner.config.after_sign_in_path.clone()
                    } else {
                        next.to_string()
                    };
                    return self.finish(Reply::redirect(location));
                }
                self.finish(Reply::html(
                    StatusCode::OK,
                    page::login(self.config(), session.csrf_token(), "", None, next),
                ))
            }
            Action::Login => {
                let email = request.params.get("email").unwrap_or("").to_string();
                let password = request.params.get("password").unwrap_or("");
                let remember = request.params.bool_field("remember_me");
                match self
                    .sign_in(
                        &email,
                        password,
                        remember,
                        request.client_ip.as_deref(),
                        session,
                    )
                    .await
                {
                    Ok(sign_in) => {
                        if let Some(raw) = request.remember_token.as_deref() {
                            let _ = self.revoke_remember_token(raw).await;
                        }
                        self.sign_in_reply(sign_in, &request)
                    }
                    Err(error) => self.error_reply(error, &request, session),
                }
            }
            Action::RegisterPage => {
                let next = safe_next(request.params.get("next")).unwrap_or("");
                if user.is_some() {
                    let location = if next.is_empty() {
                        self.inner.config.after_sign_in_path.clone()
                    } else {
                        next.to_string()
                    };
                    return self.finish(Reply::redirect(location));
                }
                self.finish(Reply::html(
                    StatusCode::OK,
                    page::register(self.config(), session.csrf_token(), "", None, next),
                ))
            }
            Action::Register => {
                let email = request.params.get("email").unwrap_or("").to_string();
                let password = request.params.get("password").unwrap_or("");
                let confirmation = request.params.get("password_confirmation").unwrap_or("");
                match self.register(&email, password, confirmation).await {
                    Ok(account) => {
                        if self.inner.config.confirmable {
                            if request.wants_json {
                                return self.finish(Reply::json(
                                    StatusCode::CREATED,
                                    serde_json::json!({
                                        "user": account,
                                        "confirmation_required": true,
                                    }),
                                ));
                            }
                            return self.finish(Reply::html(
                                StatusCode::OK,
                                page::message(
                                    self.config(),
                                    "Check your inbox",
                                    "We sent a confirmation link. Open it before signing in.",
                                    Some((&self.inner.config.path("/login"), "Back to sign in")),
                                ),
                            ));
                        }
                        match self
                            .sign_in(
                                &email,
                                password,
                                false,
                                request.client_ip.as_deref(),
                                session,
                            )
                            .await
                        {
                            Ok(sign_in) if request.wants_json => {
                                let reply = Reply::json(
                                    StatusCode::CREATED,
                                    serde_json::json!({ "user": sign_in.user }),
                                );
                                self.finish(self.with_remember(reply, None))
                            }
                            Ok(sign_in) => self.sign_in_reply(sign_in, &request),
                            Err(error) => self.error_reply(error, &request, session),
                        }
                    }
                    Err(error) => {
                        if request.wants_json {
                            self.finish(self.error_body(error, &request, session))
                        } else {
                            let detail = form_error(&error);
                            let next = safe_next(request.params.get("next")).unwrap_or("");
                            let body = page::register(
                                self.config(),
                                session.csrf_token(),
                                &email,
                                Some(&detail),
                                next,
                            );
                            self.finish(Reply::html(error.status(), body))
                        }
                    }
                }
            }
            Action::Logout => {
                let result = self.sign_out(user.as_ref(), session).await;
                match result {
                    Ok(()) => {
                        let reply = if request.wants_json {
                            Reply::json(StatusCode::OK, serde_json::json!({ "signed_out": true }))
                        } else {
                            Reply::redirect(self.inner.config.after_sign_out_path.clone())
                        };
                        self.finish(self.with_remember(reply, None))
                    }
                    Err(error) => self.error_reply(error, &request, session),
                }
            }
            Action::Session => self.finish(Reply::json(
                StatusCode::OK,
                serde_json::json!({
                    "user": user,
                    "csrf_token": session.csrf_token(),
                }),
            )),
            Action::Sessions => {
                let Some(user) = user else {
                    return self.signed_out_reply(&request, session);
                };
                let Some(directory) = self.session_directory() else {
                    return self.status_reply(StatusCode::NOT_FOUND, &request, session);
                };
                let mut summaries = match directory.list(user.id).await {
                    Ok(summaries) => summaries,
                    Err(error) => {
                        return self.error_reply(AuthError::from_session(error), &request, session)
                    }
                };
                let current = session.id();
                for summary in &mut summaries {
                    summary.current = current == Some(summary.id.as_str());
                }
                summaries.sort_by(|left, right| right.last_seen.cmp(&left.last_seen));
                if request.wants_json {
                    self.finish(Reply::json(
                        StatusCode::OK,
                        serde_json::json!({
                            "sessions": summaries.iter().map(public_session).collect::<Vec<_>>(),
                        }),
                    ))
                } else {
                    self.finish(Reply::html(
                        StatusCode::OK,
                        page::sessions(
                            self.config(),
                            &user,
                            session.csrf_token(),
                            &summaries,
                            None,
                        ),
                    ))
                }
            }
            Action::RevokeSession(id) => {
                let Some(user) = user else {
                    return self.signed_out_reply(&request, session);
                };
                let Some(directory) = self.session_directory() else {
                    return self.status_reply(StatusCode::NOT_FOUND, &request, session);
                };
                match directory.revoke(user.id, &id).await {
                    Ok(true) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "revoked": true }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/sessions")))
                        }
                    }
                    Ok(false) => self.error_reply(
                        AuthError::new(StatusCode::NOT_FOUND, "Session not found."),
                        &request,
                        session,
                    ),
                    Err(error) => {
                        self.error_reply(AuthError::from_session(error), &request, session)
                    }
                }
            }
            Action::RevokeOtherSessions => {
                let Some(user) = user else {
                    return self.signed_out_reply(&request, session);
                };
                let Some(directory) = self.session_directory() else {
                    return self.status_reply(StatusCode::NOT_FOUND, &request, session);
                };
                match self.recently_signed_in(session).await {
                    Ok(true) => {}
                    Ok(false) => {
                        return self.error_reply(
                            AuthError::new(
                                StatusCode::FORBIDDEN,
                                "Sign in again before signing out other sessions.",
                            ),
                            &request,
                            session,
                        )
                    }
                    Err(error) => return self.error_reply(error, &request, session),
                }
                let Some(current) = session.id().map(str::to_string) else {
                    return self.error_reply(
                        AuthError::new(
                            StatusCode::CONFLICT,
                            "This host cannot identify the current session.",
                        ),
                        &request,
                        session,
                    );
                };
                let summaries = match directory.list(user.id).await {
                    Ok(summaries) => summaries,
                    Err(error) => {
                        return self.error_reply(AuthError::from_session(error), &request, session)
                    }
                };
                let mut revoked = 0usize;
                for summary in summaries {
                    if summary.id == current {
                        continue;
                    }
                    match directory.revoke(user.id, &summary.id).await {
                        Ok(true) => revoked += 1,
                        Ok(false) => {}
                        Err(error) => {
                            return self.error_reply(
                                AuthError::from_session(error),
                                &request,
                                session,
                            )
                        }
                    }
                }
                if request.wants_json {
                    self.finish(Reply::json(
                        StatusCode::OK,
                        serde_json::json!({ "revoked": revoked }),
                    ))
                } else {
                    self.finish(Reply::redirect(self.inner.config.path("/sessions")))
                }
            }
            Action::Account => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                self.finish(Reply::html(
                    StatusCode::OK,
                    page::account(self.config(), &user, session.csrf_token(), None),
                ))
            }
            Action::ApiTokens => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                match self.list_api_tokens(user.id).await {
                    Ok(tokens) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({
                                    "tokens": tokens.iter().map(public_api_token).collect::<Vec<_>>(),
                                }),
                            ))
                        } else {
                            self.finish(Reply::html(
                                StatusCode::OK,
                                page::api_tokens(
                                    self.config(),
                                    session.csrf_token(),
                                    &tokens,
                                    None,
                                    None,
                                    self.now_unix(),
                                ),
                            ))
                        }
                    }
                    Err(error) => self.token_error(error, &request, session),
                }
            }
            Action::IssueApiToken => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                let days = match request.params.get("expires_in_days") {
                    None | Some("") => 30,
                    Some(value) => match value.trim().parse::<u32>() {
                        Ok(days) if (1..=3650).contains(&days) => days,
                        _ => {
                            let error = AuthError::field(
                                StatusCode::UNPROCESSABLE_ENTITY,
                                "Check the form.",
                                "expires_in_days",
                                "must be between 1 and 3650 days",
                            );
                            return self.token_error(error, &request, session);
                        }
                    },
                };
                let name = request.params.string("name");
                let scopes: Vec<String> = request
                    .params
                    .string("scopes")
                    .split([',', ' '])
                    .map(str::trim)
                    .filter(|scope| !scope.is_empty())
                    .map(str::to_string)
                    .collect();
                match self
                    .issue_api_token_with_scopes(
                        user.id,
                        &name,
                        Duration::from_secs(u64::from(days) * 86_400),
                        &scopes,
                    )
                    .await
                {
                    Ok(issued) => {
                        if request.wants_json {
                            let token = public_api_token(&issued.token);
                            self.finish(Reply::json(
                                StatusCode::CREATED,
                                serde_json::json!({ "token": token, "raw": issued.raw }),
                            ))
                        } else {
                            match self.list_api_tokens(user.id).await {
                                Ok(tokens) => self.finish(Reply::html(
                                    StatusCode::CREATED,
                                    page::api_tokens(
                                        self.config(),
                                        session.csrf_token(),
                                        &tokens,
                                        Some(&issued.raw),
                                        None,
                                        self.now_unix(),
                                    ),
                                )),
                                Err(error) => self.token_error(error, &request, session),
                            }
                        }
                    }
                    Err(error) => self.token_error(error, &request, session),
                }
            }
            Action::RevokeApiToken(id) => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                match self.revoke_api_token(user.id, id).await {
                    Ok(true) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "revoked": true }),
                            ))
                        } else {
                            self.finish(Reply::redirect(
                                self.inner.config.path("/api-tokens?revoked=1"),
                            ))
                        }
                    }
                    Ok(false) => self.token_error(
                        AuthError::new(StatusCode::NOT_FOUND, "API token not found."),
                        &request,
                        session,
                    ),
                    Err(error) => self.token_error(error, &request, session),
                }
            }
            Action::ForgotPage => self.finish(Reply::html(
                StatusCode::OK,
                page::forgot(self.config(), session.csrf_token(), None),
            )),
            Action::Forgot => {
                let email = request.params.string("email");
                let _ = self.request_password_reset(&email).await;
                self.inbox(
                    &request,
                    "If that address has an account, a reset link is on its way.",
                )
            }
            Action::ResetPage => self.finish(Reply::html(
                StatusCode::OK,
                page::reset(
                    self.config(),
                    session.csrf_token(),
                    &request.params.string("token"),
                    None,
                ),
            )),
            Action::Reset => {
                let token = request.params.string("token");
                let password = request.params.get("password").unwrap_or("");
                let confirmation = request.params.get("password_confirmation").unwrap_or("");
                match self
                    .reset_password(&token, password, confirmation, session)
                    .await
                {
                    Ok(user) => {
                        let totp = self.inner.config.sign_in_after_reset && user.totp_enabled;
                        let location = if totp {
                            self.inner.config.path("/totp")
                        } else if self.inner.config.sign_in_after_reset {
                            self.inner.config.after_sign_in_path.clone()
                        } else {
                            self.inner.config.path("/login?reset=1")
                        };
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({
                                    "reset": true,
                                    "totp_required": totp,
                                }),
                            ))
                        } else {
                            self.finish(Reply::redirect(location))
                        }
                    }
                    Err(error) => {
                        if request.wants_json {
                            self.finish(self.error_body(error, &request, session))
                        } else {
                            let detail = form_error(&error);
                            self.finish(Reply::html(
                                error.status(),
                                page::reset(
                                    self.config(),
                                    session.csrf_token(),
                                    &token,
                                    Some(&detail),
                                ),
                            ))
                        }
                    }
                }
            }
            Action::Confirm => {
                let token = request.params.string("token");
                if token.is_empty() {
                    return self.finish(Reply::html(
                        StatusCode::OK,
                        page::request_email(
                            self.config(),
                            session.csrf_token(),
                            "Resend confirmation",
                            "Enter your address and we will send another confirmation link.",
                            &self.inner.config.path("/confirmation"),
                            "Resend link",
                        ),
                    ));
                }
                match self.confirm(&token).await {
                    Ok(_) => self.finish(Reply::html(
                        StatusCode::OK,
                        page::message(
                            self.config(),
                            "Email confirmed",
                            "Your address is confirmed. You can sign in now.",
                            Some((&self.inner.config.path("/login"), "Sign in")),
                        ),
                    )),
                    Err(error) => self.link_error(error, &request, session, "/login"),
                }
            }
            Action::ResendConfirmation => {
                let email = request.params.string("email");
                let _ = self.resend_confirmation(&email).await;
                self.inbox(
                    &request,
                    "If that address needs confirming, a new link is on its way.",
                )
            }
            Action::Unlock => {
                let token = request.params.string("token");
                if token.is_empty() {
                    return self.finish(Reply::html(
                        StatusCode::OK,
                        page::request_email(
                            self.config(),
                            session.csrf_token(),
                            "Unlock your account",
                            "Enter your address and we will send an unlock link if the account is locked.",
                            &self.inner.config.path("/unlock"),
                            "Send unlock link",
                        ),
                    ));
                }
                match self.unlock(&token).await {
                    Ok(_) => self.finish(Reply::html(
                        StatusCode::OK,
                        page::message(
                            self.config(),
                            "Account unlocked",
                            "You can sign in again.",
                            Some((&self.inner.config.path("/login"), "Sign in")),
                        ),
                    )),
                    Err(error) => self.link_error(error, &request, session, "/login"),
                }
            }
            Action::RequestUnlock => {
                let email = request.params.string("email");
                let _ = self.request_unlock(&email).await;
                self.inbox(
                    &request,
                    "If that account is locked, an unlock link is on its way.",
                )
            }
            Action::Magic => {
                let token = request.params.string("token");
                if token.is_empty() {
                    return self.finish(Reply::html(
                        StatusCode::OK,
                        page::magic(self.config(), session.csrf_token(), None),
                    ));
                }
                match self
                    .magic_sign_in(
                        &token,
                        request.params.bool_field("remember_me"),
                        request.client_ip.as_deref(),
                        session,
                    )
                    .await
                {
                    Ok(sign_in) => self.sign_in_reply(sign_in, &request),
                    Err(error) => self.link_error(error, &request, session, "/magic"),
                }
            }
            Action::RequestMagic => {
                let email = request.params.string("email");
                let _ = self.request_magic_link(&email).await;
                self.inbox(
                    &request,
                    "If that address has an account, a sign-in link is on its way.",
                )
            }
            Action::DeleteAccount => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                let password = request
                    .params
                    .get("current_password")
                    .or_else(|| request.params.get("password"))
                    .unwrap_or("");
                match self.delete_account(user.id, password, session).await {
                    Ok(()) => {
                        let reply = if request.wants_json {
                            Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "deleted": true, "signed_out": true }),
                            )
                        } else {
                            Reply::redirect(self.inner.config.path("/login?deleted=1"))
                        };
                        self.finish(self.with_remember(reply, None))
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::ChangeEmail => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                let email = request.params.string("email");
                let password = request.params.string("current_password");
                match self.change_email(user.id, &email, &password).await {
                    Ok(account) => {
                        if self.inner.config.confirmable {
                            let _ = self.clear_scope_session(session).await;
                            return self.finish(Reply::html(
                                StatusCode::OK,
                                page::message(
                                    self.config(),
                                    "Confirm your new email",
                                    "We sent a confirmation link. Sign in again after you use it.",
                                    Some((&self.inner.config.path("/login"), "Sign in")),
                                ),
                            ));
                        }
                        if request.wants_json {
                            return self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "user": account }),
                            ));
                        }
                        self.finish(Reply::redirect(self.inner.config.path("/account")))
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::ChangePassword => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                match self
                    .change_password(
                        user.id,
                        request.params.get("current_password").unwrap_or(""),
                        request.params.get("password").unwrap_or(""),
                        request.params.get("password_confirmation").unwrap_or(""),
                    )
                    .await
                {
                    Ok(()) => {
                        let _ = self.clear_scope_session(session).await;
                        let reply = if request.wants_json {
                            Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "changed": true, "signed_out": true }),
                            )
                        } else {
                            Reply::redirect(self.inner.config.path("/login?password=changed"))
                        };
                        self.finish(self.with_remember(reply, None))
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::DisconnectOAuth(provider) => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                match self.disconnect_oauth(user.id, &provider).await {
                    Ok(()) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "oauth_provider": "", "google_connected": false }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/account")))
                        }
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::DisconnectGoogle => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                match self.disconnect_google(user.id).await {
                    Ok(()) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "google_connected": false }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/account")))
                        }
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::StartTotp => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                if let Err(error) = self.totp_management_allowed(&user, &request, session).await {
                    return self.account_error(error, &request, session);
                }
                match self.begin_totp(user.id).await {
                    Ok((secret, uri)) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "secret": secret, "otpauth_uri": uri }),
                            ))
                        } else {
                            self.finish(Reply::html(
                                StatusCode::OK,
                                page::totp_setup(
                                    self.config(),
                                    session.csrf_token(),
                                    &secret,
                                    &uri,
                                    user.password_set,
                                    None,
                                ),
                            ))
                        }
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::ConfirmTotp => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                if let Err(error) = self.totp_management_allowed(&user, &request, session).await {
                    return self.account_error(error, &request, session);
                }
                let code = request.params.string("code");
                match self.confirm_totp(user.id, &code).await {
                    Ok(codes) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "enabled": true, "recovery_codes": codes }),
                            ))
                        } else {
                            self.finish(Reply::html(
                                StatusCode::OK,
                                page::recovery_codes(
                                    self.config(),
                                    "Two-factor authentication is on",
                                    "Keep these codes somewhere safe. Each works once, and this is the only time they are shown.",
                                    &codes,
                                ),
                            ))
                        }
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::DisableTotp => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                if let Err(error) = self.totp_management_allowed(&user, &request, session).await {
                    return self.account_error(error, &request, session);
                }
                let code = request.params.string("code");
                match self.disable_totp(user.id, &code).await {
                    Ok(()) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "enabled": false }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/account")))
                        }
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::RegenerateRecovery => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                if let Err(error) = self.totp_management_allowed(&user, &request, session).await {
                    return self.account_error(error, &request, session);
                }
                let code = request.params.string("code");
                match self.regenerate_totp_recovery_codes(user.id, &code).await {
                    Ok(codes) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "recovery_codes": codes }),
                            ))
                        } else {
                            self.finish(Reply::html(
                                StatusCode::OK,
                                page::recovery_codes(
                                    self.config(),
                                    "New recovery codes",
                                    "The old codes no longer work. This is the only time the new codes are shown.",
                                    &codes,
                                ),
                            ))
                        }
                    }
                    Err(error) => self.account_error(error, &request, session),
                }
            }
            Action::TotpPage => {
                let next = safe_next(request.params.get("next")).unwrap_or("");
                if user.is_some() {
                    let location = if next.is_empty() {
                        self.inner.config.after_sign_in_path.clone()
                    } else {
                        next.to_string()
                    };
                    return self.finish(Reply::redirect(location));
                }
                match self.has_totp_challenge(session).await {
                    Ok(true) => self.finish(Reply::html(
                        StatusCode::OK,
                        page::totp_challenge(self.config(), session.csrf_token(), None, next),
                    )),
                    Ok(false) => self.finish(Reply::redirect(login_with_next(self.config(), next))),
                    Err(error) => self.finish(self.error_body(error, &request, session)),
                }
            }
            Action::Totp => {
                let code = request.params.string("code");
                let next = safe_next(request.params.get("next")).unwrap_or("");
                match self
                    .sign_in_totp(&code, request.client_ip.as_deref(), session)
                    .await
                {
                    Ok(sign_in) => self.sign_in_reply(sign_in, &request),
                    Err(error) => {
                        if request.wants_json || error.status() != StatusCode::UNPROCESSABLE_ENTITY
                        {
                            self.error_reply(error, &request, session)
                        } else {
                            let detail = form_error(&error);
                            self.finish(Reply::html(
                                error.status(),
                                page::totp_challenge(
                                    self.config(),
                                    session.csrf_token(),
                                    Some(&detail),
                                    next,
                                ),
                            ))
                        }
                    }
                }
            }
            Action::OAuthStart(provider) => {
                match self.oauth_authorize_url(&provider, session).await {
                    Ok(url) => self.finish(Reply::redirect(url)),
                    Err(error) => self.error_reply(error, &request, session),
                }
            }
            Action::PasskeysPage => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                match backend.list(user.id).await {
                    Ok(passkeys) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({
                                    "passkeys": passkeys
                                        .iter()
                                        .map(Self::passkey_summary_json)
                                        .collect::<Vec<_>>(),
                                }),
                            ))
                        } else {
                            self.finish(Reply::html(
                                StatusCode::OK,
                                page::passkeys(
                                    self.config(),
                                    &user,
                                    session.csrf_token(),
                                    &passkeys,
                                    None,
                                ),
                            ))
                        }
                    }
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::PasskeySignInPage => {
                if user.is_some() {
                    return self.finish(Reply::redirect(
                        self.inner.config.after_sign_in_path.clone(),
                    ));
                }
                self.finish(Reply::html(
                    StatusCode::OK,
                    page::passkey_sign_in(self.config(), session.csrf_token(), "", None),
                ))
            }
            Action::PasskeyRegisterStart => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                if !self.throttle(&format!(
                    "passkey-register:{}:{}",
                    self.inner.config.scope, user.id
                )) {
                    return self.passkey_error(AuthError::throttled(), &request, session);
                }
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let last_auth = match self.passkey_last_auth(session).await {
                    Ok(value) => value,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let now = self.now_unix();
                let started = backend
                    .start_registration(
                        &self.inner.config.scope,
                        user.id,
                        &user.email,
                        &self.inner.config.app_name,
                        last_auth,
                        now,
                        self.inner.config.passkey_step_up_within,
                    )
                    .await;
                match started {
                    Ok(challenge) => {
                        if let Err(error) = self
                            .store_passkey_state(session, "register", &challenge.state_id, user.id)
                            .await
                        {
                            return self.passkey_error(error, &request, session);
                        }
                        self.passkey_challenge_reply(
                            "Register a passkey",
                            challenge,
                            &request,
                            session,
                        )
                    }
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::PasskeyRegisterFinish => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let state_id = request.params.string("state_id");
                let Some(credential) = passkey_credential_param(&request) else {
                    return self.passkey_error(passkey_challenge_error(), &request, session);
                };
                let prepared = match self
                    .take_passkey_state(session, "register", &state_id, user.id)
                    .await
                {
                    Ok(true) => Some(()),
                    Ok(false) => None,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                if prepared.is_none() {
                    return self.passkey_error(passkey_challenge_error(), &request, session);
                }
                let name = request.params.string("name");
                match backend
                    .finish_registration(&state_id, credential, &name)
                    .await
                {
                    Ok(record) => {
                        self.audit(
                            AuthAuditEvent::new("auth.passkey_register", AuditResult::Success)
                                .with_user_id(Some(user.id))
                                .with_ip(request.client_ip.as_deref()),
                        )
                        .await;
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::CREATED,
                                serde_json::json!({
                                    "passkey": Self::passkey_summary_json(&record),
                                }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/passkeys")))
                        }
                    }
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::PasskeySignInStart => {
                let email = AuthUser::normalize_email(&request.params.string("email"));
                if !self.throttle(&format!("passkey-signin:{email}")) {
                    self.audit_sign_in_failure(None, "throttled", request.client_ip.as_deref())
                        .await;
                    return self.passkey_error(AuthError::throttled(), &request, session);
                }
                if let Some(ip) = request.client_ip.as_deref() {
                    let limit = self.inner.config.throttle_attempts.saturating_mul(4);
                    if !self.throttle_with_limit(&format!("passkey-signin-ip:{ip}"), limit) {
                        self.audit_sign_in_failure(None, "throttled", Some(ip))
                            .await;
                        return self.passkey_error(AuthError::throttled(), &request, session);
                    }
                }
                let generic = || {
                    AuthError::new(
                        StatusCode::UNAUTHORIZED,
                        "Passkey sign-in is not available for that account.",
                    )
                };
                let user = match self.inner.store.find_user_by_email(&email).await {
                    Ok(Some(user)) => user,
                    Ok(None) => return self.passkey_error(generic(), &request, session),
                    Err(error) => {
                        return self.passkey_error(AuthError::from_store(error), &request, session)
                    }
                };
                if self.inner.config.modules.lockable
                    && user.locked()
                    && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix())
                {
                    return self.passkey_error(generic(), &request, session);
                }
                if self.inner.config.confirmable
                    && !user.confirmed()
                    && !self.unconfirmed_access(&user)
                {
                    return self.passkey_error(generic(), &request, session);
                }
                let Some(user_id) = user.id else {
                    return self.passkey_error(generic(), &request, session);
                };
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                match backend.start_authentication(user_id).await {
                    Ok(challenge) => {
                        if let Err(error) = self
                            .store_passkey_state(session, "signin", &challenge.state_id, user_id)
                            .await
                        {
                            return self.passkey_error(error, &request, session);
                        }
                        self.passkey_challenge_reply(
                            "Sign in with a passkey",
                            challenge,
                            &request,
                            session,
                        )
                    }
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::PasskeySignInFinish => {
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let state_id = request.params.string("state_id");
                let Some(credential) = passkey_credential_param(&request) else {
                    return self.passkey_error(passkey_challenge_error(), &request, session);
                };
                let pending_user = match self
                    .remove_passkey_state(session, "signin", &state_id)
                    .await
                {
                    Ok(Some(user_id)) => user_id,
                    Ok(None) => {
                        return self.passkey_error(passkey_challenge_error(), &request, session)
                    }
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let authenticated = match backend.finish_authentication(&state_id, credential).await
                {
                    Ok(user_id) if user_id == pending_user => user_id,
                    Ok(_) => {
                        return self.passkey_error(passkey_challenge_error(), &request, session)
                    }
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let user = match self.inner.store.find_user_by_id(authenticated).await {
                    Ok(Some(user)) => user,
                    Ok(None) => {
                        return self.passkey_error(passkey_challenge_error(), &request, session)
                    }
                    Err(error) => {
                        return self.passkey_error(AuthError::from_store(error), &request, session)
                    }
                };
                if self.inner.config.modules.lockable
                    && user.locked()
                    && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix())
                {
                    return self.passkey_error(AuthError::locked(), &request, session);
                }
                if self.inner.config.confirmable
                    && !user.confirmed()
                    && !self.unconfirmed_access(&user)
                {
                    return self.passkey_error(AuthError::unconfirmed(), &request, session);
                }
                self.clear_throttle(&format!("passkey-signin:{}", user.email));
                let remember = request.params.bool_field("remember_me")
                    || request.params.bool_field("remember");
                match self
                    .finish_sign_in_as(
                        user,
                        AuthenticationMethod::Passkey,
                        remember,
                        request.client_ip.as_deref(),
                        session,
                    )
                    .await
                {
                    Ok(sign_in) => self.sign_in_reply(sign_in, &request),
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::PasskeyStepUpStart => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                if !self.throttle(&format!(
                    "passkey-stepup:{}:{}",
                    self.inner.config.scope, user.id
                )) {
                    return self.passkey_error(AuthError::throttled(), &request, session);
                }
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                match backend.start_authentication(user.id).await {
                    Ok(challenge) => {
                        if let Err(error) = self
                            .store_passkey_state(session, "stepup", &challenge.state_id, user.id)
                            .await
                        {
                            return self.passkey_error(error, &request, session);
                        }
                        self.passkey_challenge_reply(
                            "Verify your passkey",
                            challenge,
                            &request,
                            session,
                        )
                    }
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::PasskeyStepUpFinish => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let state_id = request.params.string("state_id");
                let Some(credential) = passkey_credential_param(&request) else {
                    return self.passkey_error(passkey_challenge_error(), &request, session);
                };
                let prepared = match self
                    .take_passkey_state(session, "stepup", &state_id, user.id)
                    .await
                {
                    Ok(true) => true,
                    Ok(false) => false,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                if !prepared {
                    return self.passkey_error(passkey_challenge_error(), &request, session);
                }
                match backend.finish_authentication(&state_id, credential).await {
                    Ok(authenticated) if authenticated == user.id => {
                        let now = self.now_unix();
                        if let Err(error) = session
                            .set(
                                &self.scope_meta_key(SESSION_PASSKEY_LAST_AUTH),
                                now.to_string(),
                            )
                            .await
                        {
                            return self.passkey_error(
                                AuthError::from_session(error),
                                &request,
                                session,
                            );
                        }
                        self.audit(
                            AuthAuditEvent::new("auth.passkey_step_up", AuditResult::Success)
                                .with_user_id(Some(user.id))
                                .with_ip(request.client_ip.as_deref()),
                        )
                        .await;
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "stepped_up": true }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/account")))
                        }
                    }
                    Ok(_) => self.passkey_error(passkey_challenge_error(), &request, session),
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::PasskeyRename(credential_id) => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let name = request.params.string("name");
                match backend.rename(user.id, &credential_id, &name).await {
                    Ok(record) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({
                                    "passkey": Self::passkey_summary_json(&record),
                                }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/passkeys")))
                        }
                    }
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::PasskeyRemove(credential_id) => {
                let Some(user) = user else {
                    return if request.wants_json {
                        self.error_reply(
                            AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                            &request,
                            session,
                        )
                    } else {
                        self.finish(Reply::redirect(self.inner.config.path("/login")))
                    };
                };
                let backend = match self.passkey_backend() {
                    Ok(backend) => backend,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let passkeys = match backend.list(user.id).await {
                    Ok(passkeys) => passkeys,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let last_auth = match self.passkey_last_auth(session).await {
                    Ok(value) => value,
                    Err(error) => return self.passkey_error(error, &request, session),
                };
                let summary = PasskeyFactorSummary {
                    has_password: user.password_set,
                    totp_enabled: user.totp_enabled,
                    passkey_count: passkeys.len(),
                };
                match backend
                    .remove_with_step_up(
                        user.id,
                        &credential_id,
                        summary,
                        last_auth,
                        self.now_unix(),
                        self.inner.config.passkey_step_up_within,
                    )
                    .await
                {
                    Ok(removed) => {
                        if removed {
                            self.audit(
                                AuthAuditEvent::new("auth.passkey_remove", AuditResult::Success)
                                    .with_user_id(Some(user.id))
                                    .with_ip(request.client_ip.as_deref()),
                            )
                            .await;
                        }
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::OK,
                                serde_json::json!({ "removed": removed }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/passkeys")))
                        }
                    }
                    Err(error) => self.passkey_error(error, &request, session),
                }
            }
            Action::OAuthCallback(provider) => {
                let code = request.params.string("code");
                let state = request.params.string("state");
                match self
                    .oauth_sign_in(
                        &provider,
                        &code,
                        &state,
                        request.client_ip.as_deref(),
                        session,
                    )
                    .await
                {
                    Ok(sign_in) => self.sign_in_reply(sign_in, &request),
                    Err(error) if request.wants_json => {
                        self.finish(self.error_body(error, &request, session))
                    }
                    Err(error) => {
                        let (target, label) = if error.status() == StatusCode::CONFLICT {
                            (
                                self.inner.config.path("/password/forgot"),
                                "Reset your password",
                            )
                        } else {
                            (self.inner.config.path("/login"), "Back to sign in")
                        };
                        let display = OAuthProvider::parse(&provider)
                            .map(OAuthProvider::display_name)
                            .unwrap_or("OAuth");
                        let title = format!("{display} sign-in failed");
                        self.finish(Reply::html(
                            error.status(),
                            page::message(
                                self.config(),
                                &title,
                                error.message(),
                                Some((&target, label)),
                            ),
                        ))
                    }
                }
            }
        }
    }

    fn sign_in_reply(&self, sign_in: SignIn, request: &RequestData) -> Reply {
        let next = safe_next(request.params.get("next")).map(str::to_string);
        if sign_in.totp_required {
            let reply = if request.wants_json {
                Reply::json(
                    StatusCode::OK,
                    serde_json::json!({
                        "user": sign_in.user,
                        "totp_required": true,
                        "remember": false,
                    }),
                )
            } else if let Some(next) = &next {
                Reply::redirect(format!(
                    "{}?next={}",
                    self.inner.config.path("/totp"),
                    utf8_percent_encode(next, NON_ALPHANUMERIC)
                ))
            } else {
                Reply::redirect(self.inner.config.path("/totp"))
            };
            return self.finish(reply);
        }
        let reply = if request.wants_json {
            Reply::json(
                StatusCode::OK,
                serde_json::json!({
                    "user": sign_in.user,
                    "totp_required": false,
                    "remember": sign_in.remember_token.is_some(),
                }),
            )
        } else {
            Reply::redirect(next.unwrap_or_else(|| self.inner.config.after_sign_in_path.clone()))
        };
        self.finish(self.with_remember(reply, sign_in.remember_token.as_deref()))
    }

    fn inbox(&self, request: &RequestData, message: &str) -> Reply {
        if request.wants_json {
            return self.finish(Reply::json(
                StatusCode::OK,
                serde_json::json!({ "message": message }),
            ));
        }
        self.finish(Reply::html(
            StatusCode::OK,
            page::message(
                self.config(),
                "Check your inbox",
                message,
                Some((&self.inner.config.path("/login"), "Back to sign in")),
            ),
        ))
    }

    fn link_error(
        &self,
        error: AuthError,
        request: &RequestData,
        session: &dyn Session,
        target: &str,
    ) -> Reply {
        if request.wants_json {
            return self.finish(self.error_body(error, request, session));
        }
        self.finish(Reply::html(
            error.status(),
            page::message(
                self.config(),
                "That link didn't work",
                error.message(),
                Some((&self.inner.config.path(target), "Try again")),
            ),
        ))
    }

    fn account_error(
        &self,
        error: AuthError,
        request: &RequestData,
        session: &dyn Session,
    ) -> Reply {
        if request.wants_json {
            return self.finish(self.error_body(error, request, session));
        }
        let detail = form_error(&error);
        self.finish(Reply::html(
            error.status(),
            page::message(
                self.config(),
                "Could not update your account",
                &detail,
                Some((&self.inner.config.path("/account"), "Back to your account")),
            ),
        ))
    }

    fn token_error(&self, error: AuthError, request: &RequestData, session: &dyn Session) -> Reply {
        if request.wants_json {
            return self.finish(self.error_body(error, request, session));
        }
        let detail = form_error(&error);
        self.finish(Reply::html(
            error.status(),
            page::message(
                self.config(),
                "Could not manage API tokens",
                &detail,
                Some((&self.inner.config.path("/api-tokens"), "Back to API tokens")),
            ),
        ))
    }

    /// Complete a sign-in for a user the host has already authenticated.
    ///
    /// This is the seam for a custom provider. It re-checks the password
    /// hash and session version, and starts a TOTP challenge when the account
    /// has a second factor. Do not call it with an untrusted row.
    pub async fn finish_sign_in(
        &self,
        user: AuthUser,
        remember: bool,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        self.finish_sign_in_as(user, AuthenticationMethod::Password, remember, ip, session)
            .await
    }

    /// Complete a sign-in that used a specific method.
    ///
    /// A custom provider uses this so the principal records the real method.
    /// When the account has TOTP on, the returned sign-in is a pending challenge
    /// and the completed session records the second factor after `sign_in_totp`.
    pub async fn finish_sign_in_as(
        &self,
        user: AuthUser,
        method: AuthenticationMethod,
        remember: bool,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        if self.totp_enabled(user.id.unwrap_or_default()).await? {
            if !self.inner.config.modules.two_factor_authenticatable {
                return Err(AuthError::new(
                    StatusCode::FORBIDDEN,
                    "Two-factor authentication is required for this account.",
                ));
            }
            self.ensure_current_credentials(&user).await?;
            self.start_totp_challenge(&user, method, remember, ip, session)
                .await?;
            return Ok(SignIn {
                user: self.public_user(&user).await?,
                remember_token: None,
                totp_required: true,
            });
        }
        self.complete_sign_in_as(user, &[method], remember, ip, session)
            .await
    }

    pub(crate) async fn complete_sign_in_as(
        &self,
        mut user: AuthUser,
        methods: &[AuthenticationMethod],
        remember: bool,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        self.ensure_current_credentials(&user).await?;
        let id = user
            .id
            .ok_or_else(|| AuthError::internal("user has no id"))?;
        let remember = remember && self.inner.config.modules.rememberable;
        let trackable = self.inner.config.modules.trackable;
        let now = crate::time::format(self.now_unix());
        let raw_remember = remember.then(|| remember_token(user.session_version));
        let remember_row = raw_remember.as_ref().map(|raw| {
            AuthToken::new(
                id,
                TokenPurpose::Remember,
                digest(raw),
                crate::time::format(
                    self.now_unix() + self.inner.config.remember_for.as_secs() as i64,
                ),
            )
        });
        let patch = if trackable {
            UserPatch {
                failed_attempts: Some(0),
                locked_at: Some(String::new()),
                sign_in_count: Some(user.sign_in_count + 1),
                last_sign_in_at: Some(user.current_sign_in_at.clone()),
                last_sign_in_ip: Some(user.current_sign_in_ip.clone()),
                current_sign_in_at: Some(now.clone()),
                current_sign_in_ip: Some(ip.unwrap_or("").to_string()),
                ..UserPatch::default()
            }
        } else {
            UserPatch {
                failed_attempts: Some(0),
                locked_at: Some(String::new()),
                ..UserPatch::default()
            }
        };
        self.inner
            .store
            .record_sign_in(id, patch.clone(), remember_row)
            .await
            .map_err(AuthError::from_store)?;

        user.failed_attempts = 0;
        user.locked_at.clear();
        if trackable {
            user.sign_in_count += 1;
            user.last_sign_in_at = user.current_sign_in_at.clone();
            user.last_sign_in_ip = user.current_sign_in_ip.clone();
            user.current_sign_in_at = now;
            user.current_sign_in_ip = ip.unwrap_or("").to_string();
        }

        self.start_session(&user, session, methods).await?;
        if let Some(ip) = ip.filter(|ip| !ip.is_empty()) {
            session
                .set(&self.scope_meta_key(SESSION_IP), ip.to_string())
                .await
                .map_err(AuthError::from_session)?;
        }
        let method = methods
            .iter()
            .map(|method| method.as_str())
            .collect::<Vec<_>>()
            .join(",");
        self.audit(
            AuthAuditEvent::new("auth.sign_in", AuditResult::Success)
                .with_user(id)
                .with_ip(ip)
                .with_metadata("method", method),
        )
        .await;
        Ok(SignIn {
            user: self.public_user(&user).await?,
            remember_token: raw_remember,
            totp_required: false,
        })
    }

    pub(crate) async fn start_session(
        &self,
        user: &AuthUser,
        session: &mut dyn Session,
        methods: &[AuthenticationMethod],
    ) -> AuthResult<()> {
        // Snapshot the full envelope before rotation. A backend that clears
        // values on regenerate must get every other scope written back.
        let snapshot = session_envelope::read(session)
            .await
            .map_err(AuthError::from_session)?;
        session
            .remove(&self.scope_meta_key(SESSION_PASSKEY_STATE))
            .await
            .map_err(AuthError::from_session)?;
        session
            .remove(&self.scope_meta_key(SESSION_PASSKEY_LAST_AUTH))
            .await
            .map_err(AuthError::from_session)?;
        session
            .regenerate()
            .await
            .map_err(AuthError::from_session)?;
        let mut envelope = snapshot.clone();
        let csrf = session.csrf_token().to_string();
        let entry = ScopeSession::new(
            user.id.unwrap_or_default().to_string(),
            user.session_version.max(0) as u64,
            if csrf.is_empty() {
                Uuid::new_v4().simple().to_string()
            } else {
                csrf
            },
            self.now_unix(),
        )
        .map_err(|error| envelope_error(error.into()))?;
        envelope
            .insert(&self.inner.config.scope, entry)
            .map_err(|error| envelope_error(error.into()))?;
        session_envelope::write(session, &envelope)
            .await
            .map_err(envelope_error)?;
        let methods = methods
            .iter()
            .map(|method| method.as_str())
            .collect::<Vec<_>>()
            .join(",");
        session
            .set(&self.scope_meta_key(SESSION_METHODS), methods)
            .await
            .map_err(AuthError::from_session)?;
        Ok(())
    }

    fn signed_out_reply(&self, request: &RequestData, session: &dyn Session) -> Reply {
        if request.wants_json {
            self.error_reply(
                AuthError::new(StatusCode::UNAUTHORIZED, "Please sign in."),
                request,
                session,
            )
        } else {
            self.finish(Reply::redirect(self.inner.config.path("/login")))
        }
    }

    /// Whether the current session started within the recent-sign-in window.
    async fn recently_signed_in(&self, session: &dyn Session) -> AuthResult<bool> {
        let envelope = session_envelope::read(session)
            .await
            .map_err(AuthError::from_session)?;
        Ok(envelope.get(&self.inner.config.scope).is_some_and(|entry| {
            self.now_unix().saturating_sub(entry.started_at) <= RECENT_SIGN_IN_SECONDS
        }))
    }

    async fn record_failure(&self, user: &AuthUser, ip: Option<&str>) -> AuthResult<()> {
        let attempts = user.failed_attempts + 1;
        let patch = UserPatch {
            failed_attempts: Some(attempts),
            ..UserPatch::default()
        };
        if attempts >= self.inner.config.maximum_attempts as i64
            && self.inner.config.modules.lockable
        {
            let lock = UserPatch {
                failed_attempts: Some(attempts),
                locked_at: Some(crate::time::format(self.now_unix())),
                session_version: Some(user.session_version + 1),
                ..UserPatch::default()
            };
            self.inner
                .store
                .lock_account(user.id.unwrap_or_default(), lock)
                .await
                .map_err(AuthError::from_store)?;
            self.audit(
                AuthAuditEvent::new("auth.lockout", AuditResult::Success)
                    .with_user_id(user.id)
                    .with_ip(ip)
                    .with_metadata("reason", "maximum_attempts")
                    .with_metadata("attempts", attempts.to_string()),
            )
            .await;
            let _ = self.request_unlock(&user.email).await;
        } else {
            self.inner
                .store
                .update_user(user.id.unwrap_or_default(), patch)
                .await
                .map_err(AuthError::from_store)?;
        }
        Ok(())
    }

    pub(crate) fn unconfirmed_access(&self, user: &AuthUser) -> bool {
        let allowance = self.inner.config.allow_unconfirmed_access_for.as_secs() as i64;
        if allowance <= 0 {
            return false;
        }
        let Some(created) = crate::time::parse(&user.created_at) else {
            return false;
        };
        self.now_unix() - created < allowance
    }

    fn csrf_valid(&self, request: &RequestData, session: &dyn Session) -> bool {
        if !self.inner.config.protect_from_forgery {
            return true;
        }
        request
            .csrf_submitted
            .as_deref()
            .is_some_and(|submitted| constant_time_eq(submitted, session.csrf_token()))
    }

    fn error_reply(&self, error: AuthError, request: &RequestData, session: &dyn Session) -> Reply {
        if request.wants_json {
            return self.finish(self.error_body(error, request, session));
        }
        let csrf = session.csrf_token();
        let next = safe_next(request.params.get("next")).unwrap_or("");
        let body = if request.path == "/login" {
            page::login(
                self.config(),
                csrf,
                request.params.get("email").unwrap_or(""),
                Some(error.message()),
                next,
            )
        } else if request.path == "/register" {
            page::register(
                self.config(),
                csrf,
                request.params.get("email").unwrap_or(""),
                Some(error.message()),
                next,
            )
        } else {
            page::message(
                self.config(),
                "Could not complete that request",
                error.message(),
                Some((&self.inner.config.path("/login"), "Back to sign in")),
            )
        };
        self.finish(Reply::html(error.status(), body))
    }

    fn error_body(&self, error: AuthError, request: &RequestData, session: &dyn Session) -> Reply {
        if request.wants_json {
            let fields = error
                .fields()
                .iter()
                .map(|(key, value)| (key.clone(), serde_json::Value::String(value.clone())))
                .collect::<serde_json::Map<String, serde_json::Value>>();
            Reply::json(
                error.status(),
                serde_json::json!({
                    "error": {
                        "message": error.message(),
                        "fields": fields,
                    },
                    "csrf_token": session.csrf_token(),
                }),
            )
        } else {
            Reply::html(error.status(), error.message().to_string())
        }
    }

    fn status_reply(
        &self,
        status: StatusCode,
        request: &RequestData,
        _session: &dyn Session,
    ) -> Reply {
        let message = status.canonical_reason().unwrap_or("Error");
        if request.wants_json {
            self.finish(Reply::json(
                status,
                serde_json::json!({ "error": { "message": message } }),
            ))
        } else {
            self.finish(Reply::html(status, message.to_string()))
        }
    }

    /// The cookie that carries a raw remember token.
    ///
    /// A host that resumes outside `handle` writes this cookie itself.
    pub fn remember_cookie(&self, raw: &str) -> Cookie {
        Cookie {
            name: self.remember_cookie_name().to_string(),
            value: raw.to_string(),
            max_age: Some(self.inner.config.remember_for.as_secs() as i64),
            path: "/".to_string(),
            http_only: true,
            secure: self.inner.config.secure_cookies,
            same_site: SameSite::Lax,
        }
    }

    fn with_remember(&self, reply: Reply, token: Option<&str>) -> Reply {
        match token {
            Some(token) => reply.cookie(self.remember_cookie(token)),
            None => reply.cookie(Cookie {
                name: self.remember_cookie_name().to_string(),
                value: String::new(),
                max_age: Some(0),
                path: "/".to_string(),
                http_only: true,
                secure: self.inner.config.secure_cookies,
                same_site: SameSite::Lax,
            }),
        }
    }

    fn finish(&self, mut reply: Reply) -> Reply {
        for (name, value) in [
            ("cache-control", "no-store"),
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "same-origin"),
        ] {
            if let (Ok(name), Ok(value)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                reply.headers.push((name, value));
            }
        }
        reply
    }

    pub(crate) async fn public_user(&self, user: &AuthUser) -> AuthResult<PublicUser> {
        let totp = match user.id {
            Some(id) => self
                .inner
                .store
                .find_totp(id)
                .await
                .map_err(AuthError::from_store)?,
            None => None,
        };
        self.public_user_with_totp(user, totp).await
    }

    async fn public_user_with_totp(
        &self,
        user: &AuthUser,
        totp: Option<Totp>,
    ) -> AuthResult<PublicUser> {
        let mut public = user.public();
        if let Some(totp) = totp {
            public.totp_enabled = totp.enabled();
            if public.totp_enabled {
                if let Some(id) = user.id {
                    public.totp_recovery_codes =
                        self.inner
                            .store
                            .count_tokens(id, TokenPurpose::TotpRecovery)
                            .await
                            .map_err(AuthError::from_store)? as usize;
                }
            }
        }
        Ok(public)
    }

    pub(crate) async fn find_by_email(&self, email: &str) -> Result<Option<AuthUser>, StoreError> {
        self.inner.store.find_user_by_email(email).await
    }

    pub(crate) async fn find_by_id(&self, id: i64) -> Result<Option<AuthUser>, StoreError> {
        self.inner.store.find_user_by_id(id).await
    }

    /// Run one CPU-heavy password task on the blocking pool.
    ///
    /// Argon2 is deliberately expensive. Running it inside an async task stalls
    /// the executor for the whole hash, so a burst of sign-ins delays every other
    /// request on that worker. `spawn_blocking` moves the work to dedicated
    /// blocking threads, and the semaphore caps how many run at once so a burst
    /// cannot start hundreds of 19 MiB hashes.
    async fn password_task<T, F>(&self, work: F) -> AuthResult<T>
    where
        F: FnOnce() -> AuthResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let _permit = self
            .inner
            .password_permits
            .acquire()
            .await
            .map_err(AuthError::internal)?;
        tokio::task::spawn_blocking(work)
            .await
            .map_err(|error| AuthError::internal(format!("password task failed: {error}")))?
    }

    pub(crate) async fn hash_password(&self, password: &str) -> AuthResult<String> {
        let password = password.to_string();
        self.password_task(move || hash_password_sync(&password))
            .await
    }

    /// Check the current password for a signed-in account.
    ///
    /// No session starts and no counter changes. TOTP management uses it so a
    /// stolen session cannot enroll its own authenticator.
    pub async fn confirm_password(&self, user_id: i64, password: &str) -> AuthResult<bool> {
        let Some(user) = self
            .inner
            .store
            .find_user_by_id(user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(false);
        };
        if user.encrypted_password.is_empty() {
            return Ok(false);
        }
        self.verify_password(password, &user.encrypted_password)
            .await
    }

    /// Require the current password, or a fresh sign-in for a password-less
    /// account, before a two-factor change.
    async fn totp_management_allowed(
        &self,
        user: &PublicUser,
        request: &RequestData,
        session: &dyn Session,
    ) -> AuthResult<()> {
        // A resumed remember cookie is one factor, not a fresh sign-in. It may
        // not change the second factor, even with the password: ask the user to
        // sign in again. This also closes the password-less path, where the
        // five-minute window would otherwise start at the resume.
        let methods = match session
            .get(&self.scope_meta_key(SESSION_METHODS))
            .await
            .map_err(AuthError::from_session)?
        {
            Some(methods) => methods,
            None if self.inner.config.scope == crate::config::DEFAULT_SCOPE => session
                .get(SESSION_METHODS)
                .await
                .map_err(AuthError::from_session)?
                .unwrap_or_default(),
            None => String::new(),
        };
        if methods
            .split(',')
            .all(|method| method.trim().is_empty() || method.trim() == "remember")
        {
            return Err(AuthError::new(
                StatusCode::FORBIDDEN,
                "Sign in again before you change two-factor authentication.",
            ));
        }
        if user.password_set {
            let password = request.params.string("password");
            if !password.is_empty() && self.confirm_password(user.id, &password).await? {
                return Ok(());
            }
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "That password is not correct.",
                "password",
                "is not valid",
            ));
        }
        let signed_in = session_envelope::read(session)
            .await
            .map_err(AuthError::from_session)?
            .get(&self.inner.config.scope)
            .map(|entry| entry.started_at);
        if signed_in.is_some_and(|at| self.now_unix() - at <= 300) {
            return Ok(());
        }
        Err(AuthError::new(
            StatusCode::FORBIDDEN,
            "Sign in again before you change two-factor authentication.",
        ))
    }

    pub(crate) async fn verify_password(&self, password: &str, hash: &str) -> AuthResult<bool> {
        let password = password.to_string();
        let hash = hash.to_string();
        self.password_task(move || Ok(verify_password_sync(&password, &hash)))
            .await
    }

    /// Rewrite an old Argon2 hash after a successful sign-in.
    ///
    /// `current_hash` is the value the password was checked against. The store
    /// compare-and-sets it, so a concurrent password change wins and an old
    /// password cannot come back. Every failure is ignored: a rehash must never
    /// turn a valid sign-in into an error.
    async fn rehash_password_if_needed(&self, id: i64, current_hash: &str, password: &str) {
        if password_hash_is_current(current_hash) {
            return;
        }
        let Ok(new_hash) = self.hash_password(password).await else {
            return;
        };
        let _ = self
            .inner
            .store
            .rehash_password(id, current_hash, new_hash)
            .await;
    }

    /// Pay the same Argon2 cost for an unknown email as for a known one.
    ///
    /// The dummy hash is built inside the blocking closure too, so the first
    /// unknown-email request does not block a worker while it hashes.
    async fn verify_dummy_password(&self, password: &str) -> AuthResult<()> {
        let password = password.to_string();
        self.password_task(move || {
            verify_password_sync(&password, dummy_hash());
            Ok(())
        })
        .await
    }

    pub(crate) fn validate_email_rule(&self, email: &str) -> AuthResult<()> {
        self.inner.config.validate_email(email).map_err(|_| {
            AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "is invalid",
            )
        })
    }

    fn path_allowed(&self, path: &str) -> bool {
        let modules = &self.inner.config.modules;
        if path == "/login" {
            return modules.database_authenticatable;
        }
        if path == "/register" {
            return modules.registerable;
        }
        if path == "/password/forgot" || path == "/password/reset" {
            return modules.recoverable;
        }
        if path == "/confirmation" {
            return modules.confirmable;
        }
        if path == "/unlock" {
            return modules.lockable;
        }
        if path == "/magic" {
            return modules.magic_link;
        }
        if path == "/account/email" || path == "/account/delete" {
            return modules.registerable;
        }
        if path == "/account/password" {
            return modules.registerable && modules.database_authenticatable;
        }
        if path.starts_with("/account/totp/") || path == "/totp" {
            return modules.two_factor_authenticatable;
        }
        if path == "/passkeys" || path.starts_with("/passkeys/") {
            return self.inner.config.passkeys_enabled();
        }
        if let Some(rest) = path.strip_prefix("/oauth/") {
            let valid = rest.split_once('/').is_some_and(|(provider, tail)| {
                OAuthProvider::parse(provider).is_some() && (tail == "start" || tail == "callback")
            });
            if valid {
                return modules.omniauthable;
            }
        }
        if path == "/account/google/disconnect" {
            return modules.omniauthable;
        }
        if oauth_disconnect_path(path).is_some() {
            return modules.omniauthable;
        }
        if path == "/api-tokens" || path.starts_with("/api-tokens/") {
            return modules.api_tokens;
        }
        true
    }

    fn action_allowed(&self, action: &Action) -> bool {
        let modules = &self.inner.config.modules;
        match action {
            Action::Home
            | Action::Logout
            | Action::Session
            | Action::Sessions
            | Action::RevokeSession(_)
            | Action::RevokeOtherSessions
            | Action::Account => true,
            Action::LoginPage | Action::Login => modules.database_authenticatable,
            Action::RegisterPage
            | Action::Register
            | Action::ChangeEmail
            | Action::DeleteAccount => modules.registerable,
            Action::ChangePassword => modules.registerable && modules.database_authenticatable,
            Action::ForgotPage | Action::Forgot | Action::ResetPage | Action::Reset => {
                modules.recoverable
            }
            Action::Confirm | Action::ResendConfirmation => modules.confirmable,
            Action::Unlock | Action::RequestUnlock => modules.lockable,
            Action::Magic | Action::RequestMagic => modules.magic_link,
            Action::ApiTokens | Action::IssueApiToken | Action::RevokeApiToken(_) => {
                modules.api_tokens
            }
            Action::DisconnectGoogle
            | Action::DisconnectOAuth(_)
            | Action::OAuthStart(_)
            | Action::OAuthCallback(_) => modules.omniauthable,
            Action::StartTotp
            | Action::ConfirmTotp
            | Action::DisableTotp
            | Action::RegenerateRecovery
            | Action::TotpPage
            | Action::Totp => modules.two_factor_authenticatable,
            Action::PasskeysPage
            | Action::PasskeySignInPage
            | Action::PasskeyRegisterStart
            | Action::PasskeyRegisterFinish
            | Action::PasskeySignInStart
            | Action::PasskeySignInFinish
            | Action::PasskeyStepUpStart
            | Action::PasskeyStepUpFinish
            | Action::PasskeyRename(_)
            | Action::PasskeyRemove(_) => self.inner.config.passkeys_enabled(),
        }
    }

    pub(crate) fn validate_password(&self, password: &str, confirmation: &str) -> AuthResult<()> {
        let length = password.chars().count();
        if length < self.inner.config.minimum_password_length {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "password",
                format!(
                    "must be at least {} characters",
                    self.inner.config.minimum_password_length
                ),
            ));
        }
        if length > self.inner.config.maximum_password_length {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "password",
                format!(
                    "must be at most {} characters",
                    self.inner.config.maximum_password_length
                ),
            ));
        }
        if password != confirmation {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "password_confirmation",
                "doesn't match Password",
            ));
        }
        Ok(())
    }

    pub(crate) fn throttle(&self, key: &str) -> bool {
        self.throttle_with_limit(key, self.inner.config.throttle_attempts)
    }

    pub(crate) fn throttle_with_limit(&self, key: &str, limit: u32) -> bool {
        let now = self.now_unix();
        let window = self.inner.config.throttle_window.as_secs() as i64;
        let mut map = self
            .inner
            .throttle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Keep a hostile stream of random emails from growing this map without
        // bound. Under a flood, new keys fail closed instead of consuming memory.
        if map.len() >= 10_000 {
            map.retain(|_, attempt| now - attempt.started < window);
            if map.len() >= 10_000 {
                return false;
            }
        }
        match map.get_mut(key) {
            Some(attempt) if now - attempt.started < window => {
                if attempt.count >= limit {
                    false
                } else {
                    attempt.count += 1;
                    true
                }
            }
            Some(attempt) => {
                *attempt = Attempt {
                    started: now,
                    count: 1,
                };
                true
            }
            None => {
                map.insert(
                    key.to_string(),
                    Attempt {
                        started: now,
                        count: 1,
                    },
                );
                true
            }
        }
    }

    pub(crate) fn clear_throttle(&self, key: &str) {
        self.inner
            .throttle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }

    pub(crate) fn passkey_backend(&self) -> AuthResult<Arc<dyn PasskeyBackend>> {
        self.inner
            .passkeys
            .read()
            .ok()
            .and_then(|slot| slot.clone())
            .ok_or_else(|| {
                AuthError::new(StatusCode::NOT_FOUND, "Passkey sign-in is not configured.")
            })
    }

    async fn passkey_last_auth(&self, session: &dyn Session) -> AuthResult<i64> {
        let custom = session
            .get(&self.scope_meta_key(SESSION_PASSKEY_LAST_AUTH))
            .await
            .map_err(AuthError::from_session)?
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0);
        let started = session_envelope::read(session)
            .await
            .map_err(AuthError::from_session)?
            .get(&self.inner.config.scope)
            .map(|entry| entry.started_at)
            .unwrap_or(0);
        Ok(custom.max(started))
    }

    async fn store_passkey_state(
        &self,
        session: &mut dyn Session,
        kind: &str,
        state_id: &str,
        user_id: i64,
    ) -> AuthResult<()> {
        let value = serde_json::json!({
            "kind": kind,
            "state_id": state_id,
            "user_id": user_id,
        })
        .to_string();
        session
            .set(&self.scope_meta_key(SESSION_PASSKEY_STATE), value)
            .await
            .map_err(AuthError::from_session)
    }

    async fn remove_passkey_state(
        &self,
        session: &mut dyn Session,
        kind: &str,
        state_id: &str,
    ) -> AuthResult<Option<i64>> {
        let key = self.scope_meta_key(SESSION_PASSKEY_STATE);
        let Some(raw) = session.get(&key).await.map_err(AuthError::from_session)? else {
            return Ok(None);
        };
        let value: serde_json::Value = match serde_json::from_str(&raw) {
            Ok(value) => value,
            Err(_) => {
                let _ = session.remove(&key).await;
                return Ok(None);
            }
        };
        let matches =
            value["kind"].as_str() == Some(kind) && value["state_id"].as_str() == Some(state_id);
        let user_id = value["user_id"].as_i64();
        if matches {
            session
                .remove(&key)
                .await
                .map_err(AuthError::from_session)?;
            return Ok(user_id);
        }
        Ok(None)
    }

    async fn take_passkey_state(
        &self,
        session: &mut dyn Session,
        kind: &str,
        state_id: &str,
        user_id: i64,
    ) -> AuthResult<bool> {
        Ok(self.remove_passkey_state(session, kind, state_id).await? == Some(user_id))
    }

    fn passkey_challenge_reply(
        &self,
        title: &str,
        challenge_factor: PasskeyChallenge,
        request: &RequestData,
        session: &dyn Session,
    ) -> Reply {
        if request.wants_json {
            return self.finish(Reply::json(
                StatusCode::OK,
                serde_json::json!({
                    "state_id": challenge_factor.state_id,
                    "challenge": challenge_factor.challenge,
                }),
            ));
        }
        let (target, label, finish_target) = if request.path.starts_with("/passkeys/sign-in") {
            (
                "/passkeys/sign-in",
                "Back to passkey sign-in",
                "/passkeys/sign-in/finish",
            )
        } else if request.path.starts_with("/passkeys/register") {
            ("/passkeys", "Back to passkeys", "/passkeys/register/finish")
        } else {
            ("/passkeys", "Back to passkeys", "/passkeys/step-up/finish")
        };
        let back_url = self.inner.config.path(target);
        let finish_url = self.inner.config.path(finish_target);
        let content = page::passkey_challenge(
            self.config(),
            title,
            &challenge_factor.challenge.to_string(),
            &challenge_factor.state_id,
            &finish_url,
            session.csrf_token(),
            request.path.starts_with("/passkeys/register"),
            request.path.starts_with("/passkeys/sign-in"),
            &back_url,
            label,
        );
        self.finish(Reply::html(StatusCode::OK, content))
    }

    fn passkey_error(
        &self,
        error: AuthError,
        request: &RequestData,
        session: &dyn Session,
    ) -> Reply {
        if request.wants_json {
            return self.finish(self.error_body(error, request, session));
        }
        let (target, label) = if request.path.starts_with("/passkeys/sign-in") {
            ("/login", "Back to sign in")
        } else {
            ("/passkeys", "Back to passkeys")
        };
        self.finish(Reply::html(
            error.status(),
            page::message(
                self.config(),
                "Passkey request failed",
                error.message(),
                Some((&self.inner.config.path(target), label)),
            ),
        ))
    }

    fn passkey_summary_json(summary: &crate::passkey::PasskeySummary) -> serde_json::Value {
        serde_json::json!({
            "credential_id": summary.credential_id,
            "name": summary.name,
            "created_at": summary.created_at,
            "last_used_at": summary.last_used_at,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Home,
    LoginPage,
    Login,
    RegisterPage,
    Register,
    Logout,
    ForgotPage,
    Forgot,
    ResetPage,
    Reset,
    Confirm,
    ResendConfirmation,
    Unlock,
    RequestUnlock,
    Magic,
    RequestMagic,
    Session,
    Sessions,
    RevokeSession(String),
    RevokeOtherSessions,
    Account,
    ApiTokens,
    IssueApiToken,
    RevokeApiToken(i64),
    ChangeEmail,
    ChangePassword,
    DeleteAccount,
    DisconnectGoogle,
    DisconnectOAuth(String),
    StartTotp,
    ConfirmTotp,
    DisableTotp,
    RegenerateRecovery,
    TotpPage,
    Totp,
    OAuthStart(String),
    OAuthCallback(String),
    PasskeysPage,
    PasskeySignInPage,
    PasskeyRegisterStart,
    PasskeyRegisterFinish,
    PasskeySignInStart,
    PasskeySignInFinish,
    PasskeyStepUpStart,
    PasskeyStepUpFinish,
    PasskeyRename(String),
    PasskeyRemove(String),
}

impl Action {
    fn mutation(&self) -> bool {
        matches!(
            self,
            Action::Login
                | Action::Register
                | Action::Logout
                | Action::Forgot
                | Action::Reset
                | Action::ResendConfirmation
                | Action::RequestUnlock
                | Action::RequestMagic
                | Action::ChangeEmail
                | Action::ChangePassword
                | Action::DeleteAccount
                | Action::DisconnectGoogle
                | Action::RevokeSession(_)
                | Action::RevokeOtherSessions
                | Action::IssueApiToken
                | Action::RevokeApiToken(_)
                | Action::StartTotp
                | Action::ConfirmTotp
                | Action::DisableTotp
                | Action::RegenerateRecovery
                | Action::Totp
                | Action::PasskeyRegisterStart
                | Action::PasskeyRegisterFinish
                | Action::PasskeySignInStart
                | Action::PasskeySignInFinish
                | Action::PasskeyStepUpStart
                | Action::PasskeyStepUpFinish
                | Action::PasskeyRename(_)
                | Action::PasskeyRemove(_)
        )
    }
}

fn oauth_route(path: &str) -> Option<(&'static str, bool)> {
    let rest = path.strip_prefix("/oauth/")?;
    let (provider, tail) = rest.split_once('/')?;
    let provider = OAuthProvider::parse(provider)?;
    match tail {
        "start" => Some((provider.as_str(), true)),
        "callback" => Some((provider.as_str(), false)),
        _ => None,
    }
}

fn oauth_disconnect_path(path: &str) -> Option<&'static str> {
    let rest = path
        .strip_prefix("/account/")?
        .strip_suffix("/disconnect")?;
    OAuthProvider::parse(rest).map(OAuthProvider::as_str)
}

fn passkey_credential_param(request: &RequestData) -> Option<serde_json::Value> {
    ["credential", "response"].iter().find_map(|key| {
        request
            .params
            .get(key)
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .filter(|value| value.is_object())
    })
}

fn passkey_challenge_error() -> AuthError {
    AuthError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "That passkey challenge is invalid or expired.",
    )
}

fn passkey_credential_action(path: &str) -> Option<(&str, bool)> {
    let rest = path.strip_prefix("/passkeys/")?;
    let (credential_id, action) = rest.rsplit_once('/')?;
    if credential_id.is_empty()
        || credential_id.len() > 512
        || !credential_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return None;
    }
    match action {
        "rename" => Some((credential_id, false)),
        "remove" | "delete" => Some((credential_id, true)),
        _ => None,
    }
}

fn action(method: &Method, path: &str) -> Result<Action, StatusCode> {
    use Action::*;
    let oauth = oauth_route(path);
    let disconnect = oauth_disconnect_path(path);
    let passkey_credential = passkey_credential_action(path);
    let passkey_route = matches!(
        path,
        "/passkeys"
            | "/passkeys/sign-in"
            | "/passkeys/register/start"
            | "/passkeys/register/finish"
            | "/passkeys/sign-in/start"
            | "/passkeys/sign-in/finish"
            | "/passkeys/step-up/start"
            | "/passkeys/step-up/finish"
    );
    let known = oauth.is_some()
        || disconnect.is_some()
        || passkey_credential.is_some()
        || passkey_route
        || matches!(
            path,
            "/" | "/login"
                | "/register"
                | "/logout"
                | "/password/forgot"
                | "/password/reset"
                | "/confirmation"
                | "/unlock"
                | "/magic"
                | "/session"
                | "/sessions"
                | "/sessions/revoke-others"
                | "/account"
                | "/account/delete"
                | "/api-tokens"
                | "/account/email"
                | "/account/password"
                | "/account/google/disconnect"
                | "/account/totp/start"
                | "/account/totp/confirm"
                | "/account/totp/disable"
                | "/account/totp/recovery"
                | "/totp"
        );
    if method == Method::GET || method == Method::HEAD {
        if let Some((provider, start)) = oauth {
            return Ok(if start {
                OAuthStart(provider.to_string())
            } else {
                OAuthCallback(provider.to_string())
            });
        }
        return match path {
            "/" => Ok(Home),
            "/login" => Ok(LoginPage),
            "/register" => Ok(RegisterPage),
            "/password/forgot" => Ok(ForgotPage),
            "/password/reset" => Ok(ResetPage),
            "/confirmation" => Ok(Confirm),
            "/unlock" => Ok(Unlock),
            "/magic" => Ok(Magic),
            "/session" => Ok(Session),
            "/sessions" => Ok(Sessions),
            "/account" => Ok(Account),
            "/api-tokens" => Ok(ApiTokens),
            "/totp" => Ok(TotpPage),
            "/passkeys" => Ok(PasskeysPage),
            "/passkeys/sign-in" => Ok(PasskeySignInPage),
            _ if known => Err(StatusCode::METHOD_NOT_ALLOWED),
            _ => Err(StatusCode::NOT_FOUND),
        };
    }
    if method == Method::POST {
        if let Some(provider) = disconnect {
            return if provider == "google" {
                Ok(DisconnectGoogle)
            } else {
                Ok(DisconnectOAuth(provider.to_string()))
            };
        }
        if let Some(rest) = path.strip_prefix("/sessions/") {
            if rest == "revoke-others" {
                return Ok(RevokeOtherSessions);
            }
            if let Some(id) = rest.strip_suffix("/revoke") {
                let valid = !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
                return if valid {
                    Ok(RevokeSession(id.to_string()))
                } else {
                    Err(StatusCode::NOT_FOUND)
                };
            }
        }
        if let Some(rest) = path.strip_prefix("/api-tokens/") {
            let Some(id) = rest.strip_suffix("/revoke") else {
                return Err(StatusCode::NOT_FOUND);
            };
            return match id.parse::<i64>() {
                Ok(id) if id > 0 => Ok(RevokeApiToken(id)),
                _ => Err(StatusCode::NOT_FOUND),
            };
        }
        if let Some((credential_id, remove)) = passkey_credential {
            return Ok(if remove {
                PasskeyRemove(credential_id.to_string())
            } else {
                PasskeyRename(credential_id.to_string())
            });
        }
        return match path {
            "/login" => Ok(Login),
            "/register" => Ok(Register),
            "/logout" => Ok(Logout),
            "/password/forgot" => Ok(Forgot),
            "/password/reset" => Ok(Reset),
            "/confirmation" => Ok(ResendConfirmation),
            "/unlock" => Ok(RequestUnlock),
            "/magic" => Ok(RequestMagic),
            "/api-tokens" => Ok(IssueApiToken),
            "/account" | "/account/delete" => Ok(DeleteAccount),
            "/account/email" => Ok(ChangeEmail),
            "/account/password" => Ok(ChangePassword),
            "/account/google/disconnect" => Ok(DisconnectGoogle),
            "/account/totp/start" => Ok(StartTotp),
            "/account/totp/confirm" => Ok(ConfirmTotp),
            "/account/totp/disable" => Ok(DisableTotp),
            "/account/totp/recovery" => Ok(RegenerateRecovery),
            "/totp" => Ok(Totp),
            "/passkeys/register/start" => Ok(PasskeyRegisterStart),
            "/passkeys/register/finish" => Ok(PasskeyRegisterFinish),
            "/passkeys/sign-in/start" => Ok(PasskeySignInStart),
            "/passkeys/sign-in/finish" => Ok(PasskeySignInFinish),
            "/passkeys/step-up/start" => Ok(PasskeyStepUpStart),
            "/passkeys/step-up/finish" => Ok(PasskeyStepUpFinish),
            _ if known => Err(StatusCode::METHOD_NOT_ALLOWED),
            _ => Err(StatusCode::NOT_FOUND),
        };
    }
    if method == Method::DELETE && (path == "/account" || path == "/account/delete") {
        return Ok(DeleteAccount);
    }
    if known {
        Err(StatusCode::METHOD_NOT_ALLOWED)
    } else {
        Err(StatusCode::NOT_FOUND)
    }
}

/// Whether a stored hash already uses the parameters `hash_password` writes.
///
/// A value this code cannot parse, or one that is not Argon2id, counts as
/// current. It cannot be verified here, and rewriting a foreign hash would
/// hide an import mistake instead of fixing it.
fn password_hash_is_current(hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return true;
    };
    if parsed.algorithm.as_str() != "argon2id" {
        return true;
    }
    let argon = Argon2::default();
    let current = argon.params();
    let Ok(params) = argon2::Params::try_from(&parsed) else {
        return false;
    };
    params.m_cost() == current.m_cost()
        && params.t_cost() == current.t_cost()
        && params.p_cost() == current.p_cost()
}

fn hash_password_sync(password: &str) -> AuthResult<String> {
    #[cfg(test)]
    note_password_thread(password);
    let entropy = Uuid::new_v4();
    let salt = SaltString::encode_b64(entropy.as_bytes()).map_err(AuthError::internal)?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(AuthError::internal)
}

fn verify_password_sync(password: &str, hash: &str) -> bool {
    #[cfg(test)]
    note_password_thread(password);
    PasswordHash::new(hash).ok().is_some_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

#[cfg(test)]
static PASSWORD_WORK_THREAD: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);

#[cfg(test)]
const PASSWORD_PROBE: &str = "offload probe password";

#[cfg(test)]
fn note_password_thread(password: &str) {
    if password == PASSWORD_PROBE {
        *PASSWORD_WORK_THREAD
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(std::thread::current().id());
    }
}

#[cfg(test)]
fn take_password_thread() -> Option<std::thread::ThreadId> {
    PASSWORD_WORK_THREAD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        hash_password_sync("not a real password").unwrap_or_else(|_| {
            "$argon2id$v=19$m=19456,t=2,p=1$YWJjZGVmZ2hpamtsbW5vcA$YWJjZGVmZ2hpamtsbW5vcA"
                .to_string()
        })
    })
}

fn remember_token(session_version: i64) -> String {
    format!(
        "{session_version}.{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

fn digest(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    let bytes = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

pub(crate) fn lock_expired(user: &AuthUser, unlock_in: Duration, now: i64) -> bool {
    let Some(locked) = crate::time::parse(&user.locked_at) else {
        return true;
    };
    now - locked >= unlock_in.as_secs() as i64
}

fn public_session(summary: &SessionSummary) -> serde_json::Value {
    serde_json::json!({
        "id": summary.id,
        "ip": summary.ip.as_deref().map(page::mask_ip),
        "user_agent": summary.user_agent,
        "signed_in_at": summary.signed_in_at,
        "last_seen": summary.last_seen,
        "current": summary.current,
    })
}

fn public_api_token(token: &ApiToken) -> serde_json::Value {
    serde_json::json!({
        "id": token.id,
        "name": token.name,
        "scopes": token.scopes,
        "created_at": token.created_at,
        "expires_at": token.expires_at,
        "last_used_at": token.last_used_at,
        "updated_at": token.updated_at,
    })
}

fn form_error(error: &AuthError) -> String {
    if error.fields().is_empty() {
        return error.message().to_string();
    }
    error
        .fields()
        .iter()
        .map(|(field, message)| {
            let label = field.replace('_', " ");
            let mut chars = label.chars();
            let label = match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => label,
            };
            format!("{label} {message}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{Body, Params};
    use crate::memory::MemoryStore;
    use crate::session::MemorySession;

    const PASSWORD: &str = "correct horse battery staple";

    fn service() -> Auth {
        Auth::new(
            Arc::new(MemoryStore::new()),
            AuthConfig::default(),
            CookieConfig::default(),
        )
        .unwrap()
    }

    fn setup() -> (Auth, MemorySession) {
        (service(), MemorySession::new())
    }

    fn params(pairs: &[(&str, &str)]) -> Params {
        let mut params = Params::new();
        for (key, value) in pairs {
            params.insert(*key, *value);
        }
        params
    }

    fn request(method: Method, path: &str) -> RequestData {
        RequestData::new(method, path)
    }

    #[tokio::test]
    async fn registration_normalizes_and_hashes() {
        let (auth, _) = setup();
        let user = auth
            .register(" Ada@Example.COM ", PASSWORD, PASSWORD)
            .await
            .unwrap();
        assert_eq!(user.email, "ada@example.com");
        assert_eq!(user.id, 1);
        assert!(user.confirmed);
        let stored = auth
            .inner
            .store
            .find_user_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        assert!(!stored.encrypted_password.contains(PASSWORD));
        assert!(stored.encrypted_password.starts_with("$argon2id$"));

        let duplicate = auth
            .register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap_err();
        assert_eq!(
            duplicate.field_error("email"),
            Some("has already been taken")
        );
        assert!(auth
            .register("grace@example.com", "short", "short")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn sign_in_starts_a_session_and_tracks_the_user() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let sign_in = auth
            .sign_in(
                "ADA@example.com",
                PASSWORD,
                false,
                Some("203.0.113.7"),
                &mut session,
            )
            .await
            .unwrap();
        assert_eq!(sign_in.user.sign_in_count, 1);
        assert_eq!(sign_in.user.current_sign_in_ip, "203.0.113.7");
        assert!(sign_in.remember_token.is_none());
        assert!(auth.current_user(&session).await.unwrap().is_some());
        assert!(auth
            .sign_in("ada@example.com", "wrong", false, None, &mut session)
            .await
            .is_err());
        assert!(auth
            .sign_in("missing@example.com", "wrong", false, None, &mut session)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn an_old_password_hash_is_rehashed_on_sign_in() {
        use crate::store::AuthStore as _;
        use argon2::{Algorithm, Params, Version};

        let store = Arc::new(MemoryStore::new());
        let auth = Auth::new(
            store.clone(),
            AuthConfig::default(),
            CookieConfig::default(),
        )
        .unwrap();
        let user = auth
            .register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let id = user.id;
        auth.issue_api_token(id, "cli", std::time::Duration::from_secs(3600))
            .await
            .unwrap();

        // A real Argon2id hash of the same password, written with the older
        // and cheaper parameters this project used before tuning them.
        let entropy = Uuid::new_v4();
        let salt = SaltString::encode_b64(entropy.as_bytes()).unwrap();
        let old_hash = Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(4096, 1, 1, None).unwrap(),
        )
        .hash_password(PASSWORD.as_bytes(), &salt)
        .unwrap()
        .to_string();
        let current = store
            .find_user_by_id(id)
            .await
            .unwrap()
            .unwrap()
            .encrypted_password;
        assert!(store
            .rehash_password(id, &current, old_hash.clone())
            .await
            .unwrap());

        let mut session = MemorySession::new();
        auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
            .await
            .unwrap();

        let stored = store
            .find_user_by_id(id)
            .await
            .unwrap()
            .unwrap()
            .encrypted_password;
        assert_ne!(stored, old_hash, "the old parameters were replaced");
        assert!(password_hash_is_current(&stored));
        assert!(auth.current_user(&session).await.unwrap().is_some());
        assert_eq!(
            auth.list_api_tokens(id).await.unwrap().len(),
            1,
            "a rehash must not revoke API tokens"
        );

        // The replacement hash still verifies the same password.
        let mut again = MemorySession::new();
        auth.sign_in("ada@example.com", PASSWORD, false, None, &mut again)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn session_version_changes_invalidate_the_session() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
            .await
            .unwrap();
        auth.inner
            .store
            .update_user(
                1,
                UserPatch {
                    session_version: Some(2),
                    ..UserPatch::default()
                },
            )
            .await
            .unwrap();
        assert!(auth.current_user(&session).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn remember_cookie_resumes_a_new_session_once() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let sign_in = auth
            .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
            .await
            .unwrap();
        let raw = sign_in.remember_token.unwrap();
        let mut other = MemorySession::new();
        assert!(auth.resume(&raw, &mut other).await.unwrap().is_some());
        assert!(auth.current_user(&other).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn remember_token_is_bound_to_the_session_version() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let raw = auth
            .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
            .await
            .unwrap()
            .remember_token
            .unwrap();
        auth.inner
            .store
            .update_user(
                1,
                UserPatch {
                    session_version: Some(2),
                    ..UserPatch::default()
                },
            )
            .await
            .unwrap();
        let mut other = MemorySession::new();
        assert!(auth.resume(&raw, &mut other).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn lockout_rejects_the_correct_password_until_the_window_ends() {
        let config = AuthConfig {
            maximum_attempts: 2,
            ..AuthConfig::default()
        };
        let auth = Auth::new(
            Arc::new(MemoryStore::new()),
            config,
            CookieConfig::default(),
        )
        .unwrap();
        let mut session = MemorySession::new();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        for _ in 0..2 {
            assert!(auth
                .sign_in("ada@example.com", "wrong", false, None, &mut session)
                .await
                .is_err());
        }
        assert!(auth
            .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn handle_rejects_missing_csrf_and_accepts_the_session_token() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut post = request(Method::POST, "/login");
        post.params = params(&[("email", "ada@example.com"), ("password", PASSWORD)]);
        let rejected = auth.handle(post, &mut session).await;
        assert_eq!(rejected.status, StatusCode::FORBIDDEN);

        let mut post = request(Method::POST, "/login");
        post.params = params(&[("email", "ada@example.com"), ("password", PASSWORD)]);
        post.csrf_submitted = Some(session.csrf_token().to_string());
        let accepted = auth.handle(post, &mut session).await;
        assert_eq!(accepted.status, StatusCode::SEE_OTHER);
        assert!(auth.current_user(&session).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn session_json_and_logout_use_the_same_state() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut login = request(Method::POST, "/login");
        login.params = params(&[("email", "ada@example.com"), ("password", PASSWORD)]);
        login.csrf_submitted = Some(session.csrf_token().to_string());
        assert_eq!(
            auth.handle(login, &mut session).await.status,
            StatusCode::SEE_OTHER
        );

        let mut session_request = request(Method::GET, "/session");
        session_request.wants_json = true;
        let reply = auth.handle(session_request, &mut session).await;
        let Body::Json(body) = reply.body else {
            panic!("session is JSON");
        };
        assert_eq!(body["user"]["email"], "ada@example.com");

        let mut logout = request(Method::POST, "/logout");
        logout.csrf_submitted = Some(session.csrf_token().to_string());
        assert_eq!(
            auth.handle(logout, &mut session).await.status,
            StatusCode::SEE_OTHER
        );
        assert!(auth.current_user(&session).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn hashing_and_verification_run_off_the_async_thread() {
        let (auth, mut session) = setup();
        let caller = std::thread::current().id();

        auth.register("probe@example.com", PASSWORD_PROBE, PASSWORD_PROBE)
            .await
            .unwrap();
        let hasher = take_password_thread().expect("registration hashes the password");
        assert_ne!(hasher, caller, "Argon2 hashing ran on the async thread");

        auth.sign_in(
            "probe@example.com",
            PASSWORD_PROBE,
            false,
            None,
            &mut session,
        )
        .await
        .unwrap();
        let verifier = take_password_thread().expect("sign-in verifies the password");
        assert_ne!(
            verifier, caller,
            "Argon2 verification ran on the async thread"
        );
    }

    #[tokio::test]
    async fn password_tasks_wait_for_a_permit() {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};

        let (auth, _) = setup();
        let held: Vec<_> = (0..MAX_CONCURRENT_PASSWORD_TASKS)
            .map(|_| auth.inner.password_permits.try_acquire().unwrap())
            .collect();
        let mut registration = Box::pin(auth.register("waiting@example.com", PASSWORD, PASSWORD));
        let mut context = Context::from_waker(Waker::noop());
        assert!(
            matches!(registration.as_mut().poll(&mut context), Poll::Pending),
            "registration must wait when every password permit is taken"
        );
        drop(held);
        registration.await.unwrap();
    }

    #[test]
    fn unknown_routes_are_404_and_wrong_methods_are_405() {
        assert_eq!(action(&Method::GET, "/nope"), Err(StatusCode::NOT_FOUND));
        assert_eq!(
            action(&Method::GET, "/logout"),
            Err(StatusCode::METHOD_NOT_ALLOWED)
        );
        assert_eq!(
            action(&Method::POST, "/session"),
            Err(StatusCode::METHOD_NOT_ALLOWED)
        );
    }
}
