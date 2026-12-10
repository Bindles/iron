use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use sha2::{Digest, Sha256};

use crate::auth::config::AuthConfig;
use crate::auth::error::AuthError;
use crate::auth::mailer::{Email, Mailer, NoopMailer};
use crate::auth::token::{AuthToken, TokenPurpose};
use crate::auth::user::{AuthUser, PublicUser};
use crate::http::Status;
use crate::orm::{Database, Model};
use crate::session::{Session, SessionStore};
use crate::time;
use crate::Result;

/// The result type shared by the auth service and its provider seams.
pub type AuthResult<T> = std::result::Result<T, AuthError>;

const SESSION_USER_ID: &str = "auth.user_id";
const SESSION_VERSION: &str = "auth.session_version";
const SESSION_SIGNED_IN_AT: &str = "auth.signed_in_at";

/// Drop authentication state from a session whose user is no longer valid.
///
/// The HTTP adapter calls this after `current_user` returns `None` and the
/// session still carries a user id, so the response rotates both the session id
/// and the CSRF token instead of leaving a stale authenticated cookie.
pub(crate) fn clear_stale_session(session: &mut Session) {
    if session.get(SESSION_USER_ID).is_none() {
        return;
    }
    session.remove(SESSION_USER_ID);
    session.remove(SESSION_VERSION);
    session.remove(SESSION_SIGNED_IN_AT);
    session.regenerate();
}

/// The successful result of a sign-in.
///
/// `remember_token` is the raw value for the separate remember cookie. It is
/// returned exactly once; the database stores only its digest.
///
#[derive(Clone)]
pub struct SignIn {
    /// The account that signed in.
    pub user: PublicUser,
    /// The remember-cookie value, when remember-me was requested.
    pub remember_token: Option<String>,
    /// Whether a second-factor challenge is pending. When true, no
    /// authenticated session exists yet.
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

/// The application's authentication service.
///
/// One `Auth` owns the database handle, the session store, the policy and the
/// mailer. Clone it cheaply; every clone shares the same throttle and mailbox.
/// The HTTP adapter is [`Auth::router`]; iron applications normally use
/// [`Application::install_auth`](crate::Application::install_auth) instead of
/// mounting the router by hand.
#[derive(Clone)]
pub struct Auth {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) db: Database,
    pub(crate) sessions: Arc<SessionStore>,
    pub(crate) config: AuthConfig,
    pub(crate) mailer: Arc<dyn Mailer>,
    pub(crate) throttle: Mutex<BTreeMap<String, Attempt>>,
    #[cfg(feature = "oauth")]
    pub(crate) google: Option<Arc<dyn super::oauth::GoogleApi>>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Attempt {
    started: i64,
    count: u32,
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Auth")
            .field("config", &self.inner.config)
            .field("database", &self.inner.db)
            .finish_non_exhaustive()
    }
}

impl Auth {
    /// Build the service with the default (discarding) mailer.
    pub fn new(db: Database, sessions: Arc<SessionStore>, config: AuthConfig) -> Result<Auth> {
        Auth::new_with_mailer(db, sessions, config, Arc::new(NoopMailer))
    }

    /// Build the service with an explicit mailer.
    pub fn new_with_mailer(
        db: Database,
        sessions: Arc<SessionStore>,
        config: AuthConfig,
        mailer: Arc<dyn Mailer>,
    ) -> Result<Auth> {
        let config = config.normalized()?;
        let throttle = Mutex::new(BTreeMap::new());
        #[cfg(feature = "oauth")]
        let google = config.google.clone().map(|google| {
            Arc::new(super::oauth::GoogleHttp::new(google)) as Arc<dyn super::oauth::GoogleApi>
        });
        Ok(Auth {
            inner: Arc::new(Inner {
                db,
                sessions,
                config,
                mailer,
                throttle,
                #[cfg(feature = "oauth")]
                google,
            }),
        })
    }

    /// Build the service with an explicit one-click provider.
    ///
    /// This is the test and custom-provider seam; the default constructor uses
    /// Google's HTTP endpoints when [`AuthConfig::google`] is set.
    #[cfg(feature = "oauth")]
    pub fn new_with_google(
        db: Database,
        sessions: Arc<SessionStore>,
        config: AuthConfig,
        mailer: Arc<dyn Mailer>,
        google: Option<Arc<dyn super::oauth::GoogleApi>>,
    ) -> Result<Auth> {
        let config = config.normalized()?;
        let throttle = Mutex::new(BTreeMap::new());
        Ok(Auth {
            inner: Arc::new(Inner {
                db,
                sessions,
                config,
                mailer,
                throttle,
                google,
            }),
        })
    }

    /// The effective, normalized policy.
    pub fn config(&self) -> &AuthConfig {
        &self.inner.config
    }

    /// The database auth writes to.
    pub fn database(&self) -> &Database {
        &self.inner.db
    }

    /// The session store shared with iron's controllers.
    pub fn sessions(&self) -> &Arc<SessionStore> {
        &self.inner.sessions
    }

    /// The cookie name a remembered browser sends.
    pub fn remember_cookie_name(&self) -> String {
        format!("{}_remember", self.inner.sessions.cookie_name())
    }

    /// The first migration: `users` and `auth_tokens`.
    ///
    /// This alone is not enough for an account that can use TOTP. Use
    /// [`Auth::migrations`] (or `Application::install_auth`) so the
    /// `auth_totp` table exists too. This method remains for existing callers
    /// that already added the TOTP migration separately.
    pub fn migration(&self) -> crate::orm::Migration {
        super::migration()
    }

    /// Every migration auth needs: users, tokens and TOTP state.
    pub fn migrations(&self) -> [crate::orm::Migration; 2] {
        super::migrations()
    }

    /// Register an account and return it.
    ///
    /// A confirmation link is issued when [`AuthConfig::confirmable`] is on;
    /// without it the account is confirmed immediately. Validation failures
    /// are [`AuthError`]s with field messages, not database errors.
    pub async fn register(
        &self,
        email: &str,
        password: &str,
        confirmation: &str,
    ) -> AuthResult<PublicUser> {
        let email = AuthUser::normalize_email(email);
        if !AuthUser::valid_email(&email) {
            return Err(AuthError::field(
                crate::http::Status::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "is invalid",
            ));
        }
        validate_password(&self.inner.config, password, confirmation)?;
        if self.find_by_email(&email).await?.is_some() {
            return Err(AuthError::field(
                crate::http::Status::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "has already been taken",
            ));
        }

        let mut user = AuthUser {
            email,
            encrypted_password: hash_password(password)?,
            confirmed_at: if self.inner.config.confirmable {
                String::new()
            } else {
                time::now().to_db()
            },
            ..AuthUser::default()
        };
        user.save(&self.inner.db)
            .await
            .map_err(AuthError::from_iron)?;
        if self.inner.config.confirmable {
            self.issue_confirmation(&user).await?;
        }
        self.public_user(&user).await
    }

    /// Verify an email and password, start a session and optionally issue a
    /// remember token.
    ///
    /// The session id is regenerated before the user is stored in it, so a
    /// session fixation token cannot become an authenticated session. Failed
    /// passwords increment the lockout counter; the returned error is always
    /// the same for an unknown account and a wrong password.
    pub async fn sign_in(
        &self,
        email: &str,
        password: &str,
        remember: bool,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        let email = AuthUser::normalize_email(email);
        if !self.throttle(&format!("login:{email}")) {
            return Err(AuthError::throttled());
        }
        let Some(mut user) = self.find_by_email(&email).await? else {
            verify_password(password, dummy_hash());
            return Err(AuthError::invalid_credentials());
        };

        if user.locked() {
            if !lock_expired(&user, self.inner.config.unlock_in) {
                return Err(AuthError::locked());
            }
            user.locked_at.clear();
            user.failed_attempts = 0;
        }

        if !verify_password(password, &user.encrypted_password) {
            self.record_failure(&mut user).await?;
            return Err(AuthError::invalid_credentials());
        }

        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Err(AuthError::unconfirmed());
        }

        self.clear_throttle(&format!("login:{email}"));
        self.finish_sign_in(user, remember, ip, session).await
    }

    /// The user for a request's session, enforcing the session version and
    /// absolute lifetime.
    ///
    /// A session whose version is stale, whose user is gone or whose lifetime
    /// has passed yields `None`; the HTTP adapter rotates the cookie on the
    /// next response so the client stops presenting it.
    pub async fn current_user(&self, session: &Session) -> AuthResult<Option<PublicUser>> {
        let Some(id) = session
            .get(SESSION_USER_ID)
            .and_then(|value| value.parse::<i64>().ok())
        else {
            return Ok(None);
        };
        let Some(user) = self.find_by_id(id).await? else {
            return Ok(None);
        };
        let expected_version = user.session_version.to_string();
        if session.get(SESSION_VERSION) != Some(expected_version.as_str()) {
            return Ok(None);
        }
        if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
            return Ok(None);
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Ok(None);
        }
        if self.timed_out(session) {
            return Ok(None);
        }
        Ok(Some(self.public_user(&user).await?))
    }

    /// Resume a remembered browser from its raw remember-cookie value.
    ///
    /// The token row is not consumed: the same browser may make many
    /// requests. It expires independently and is revoked by sign-out or a
    /// password change.
    pub async fn resume(
        &self,
        token: &str,
        session: &mut Session,
    ) -> AuthResult<Option<PublicUser>> {
        let Some(user_id) = self.find_token(token, TokenPurpose::Remember).await? else {
            return Ok(None);
        };
        let Some(user) = self.find_by_id(user_id).await? else {
            return Ok(None);
        };
        if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
            return Ok(None);
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Ok(None);
        }
        // A remember cookie is a single factor. With TOTP on, the browser must
        // sign in again and pass the challenge; revoke the account's remembered
        // browsers so an older cookie cannot try again.
        if let Some(id) = user.id {
            if self
                .find_totp(id)
                .await
                .map_err(AuthError::from_iron)?
                .is_some_and(|totp| totp.enabled())
            {
                self.delete_tokens(id, TokenPurpose::Remember).await?;
                return Ok(None);
            }
        }
        self.start_session(&user, session);
        Ok(Some(self.public_user(&user).await?))
    }

    /// Revoke a remember token supplied by the browser. Called before a new
    /// sign-in replaces the cookie, so a stale cookie cannot later resume the
    /// previous account.
    pub async fn revoke_remember_token(&self, raw: &str) -> AuthResult<()> {
        if raw.is_empty() {
            return Ok(());
        }
        AuthToken::query(&self.inner.db)
            .where_eq("digest", digest(raw))
            .where_eq("purpose", TokenPurpose::Remember.as_str())
            .delete_all()
            .await
            .map_err(AuthError::from_iron)?;
        Ok(())
    }

    /// End a session and revoke its account's remember token.
    pub async fn sign_out(
        &self,
        user: Option<&PublicUser>,
        session: &mut Session,
    ) -> AuthResult<()> {
        let user_id = user
            .map(|user| user.id)
            .or_else(|| session.get(SESSION_USER_ID).and_then(|id| id.parse().ok()));
        if let Some(user_id) = user_id {
            self.delete_tokens(user_id, TokenPurpose::Remember).await?;
        }
        super::totp::clear_totp_challenge(session);
        session.destroy();
        Ok(())
    }

    /// Request a password-reset message.
    ///
    /// The result is always `Ok(())`, including for an unknown email: the
    /// response must not be an account-existence oracle. Mail delivery is
    /// best-effort for the same reason; a failure does not turn the response
    /// into a distinguishing error.
    pub async fn request_password_reset(&self, email: &str) -> AuthResult<()> {
        let email = AuthUser::normalize_email(email);
        if !self.throttle(&format!("reset:{email}")) {
            return Ok(());
        }
        let Some(user) = self.find_by_email(&email).await? else {
            return Ok(());
        };
        self.send_link(
            &user,
            TokenPurpose::ResetPassword,
            self.inner.config.reset_within,
            "reset_password",
            "Reset your password",
            "Use this link to choose a new password for",
            "/password/reset",
        )
        .await
    }

    /// Exchange a reset token for a new password.
    ///
    /// The token is consumed before the password is changed, so a reset link
    /// cannot be replayed. The account's session version is incremented and
    /// its remember tokens are revoked, which makes every older session fail
    /// [`Auth::current_user`] on its next request.
    pub async fn reset_password(
        &self,
        token: &str,
        password: &str,
        confirmation: &str,
        session: &mut Session,
    ) -> AuthResult<PublicUser> {
        validate_password(&self.inner.config, password, confirmation)?;
        let mut user = self
            .consume_user(token, TokenPurpose::ResetPassword)
            .await?;
        user.encrypted_password = hash_password(password)?;
        user.session_version += 1;
        user.failed_attempts = 0;
        user.locked_at.clear();
        user.update_columns(
            &self.inner.db,
            &[
                "encrypted_password",
                "session_version",
                "failed_attempts",
                "locked_at",
            ],
        )
        .await
        .map_err(AuthError::from_iron)?;
        self.delete_tokens(user.id.unwrap_or_default(), TokenPurpose::Remember)
            .await?;
        session.destroy();
        if self.inner.config.sign_in_after_reset {
            if self
                .find_totp(user.id.unwrap_or_default())
                .await
                .map_err(AuthError::from_iron)?
                .is_some_and(|totp| totp.enabled())
            {
                self.start_totp_challenge(&user, false, None, session);
            } else {
                self.start_session(&user, session);
            }
        }
        self.public_user(&user).await
    }

    /// Confirm an account from its raw confirmation token.
    pub async fn confirm(&self, token: &str) -> AuthResult<PublicUser> {
        let mut user = self.consume_user(token, TokenPurpose::Confirmation).await?;
        user.confirmed_at = time::now().to_db();
        user.update_columns(&self.inner.db, &["confirmed_at"])
            .await
            .map_err(AuthError::from_iron)?;
        self.public_user(&user).await
    }

    /// Send another confirmation link, without revealing whether the account
    /// exists or is already confirmed.
    pub async fn resend_confirmation(&self, email: &str) -> AuthResult<()> {
        let email = AuthUser::normalize_email(email);
        if !self.throttle(&format!("confirmation:{email}")) {
            return Ok(());
        }
        let Some(user) = self.find_by_email(&email).await? else {
            return Ok(());
        };
        if user.confirmed() {
            return Ok(());
        }
        self.issue_confirmation(&user).await?;
        Ok(())
    }

    /// Send an unlock link, without revealing whether the account is locked.
    pub async fn request_unlock(&self, email: &str) -> AuthResult<()> {
        let email = AuthUser::normalize_email(email);
        if !self.throttle(&format!("unlock:{email}")) {
            return Ok(());
        }
        let Some(user) = self.find_by_email(&email).await? else {
            return Ok(());
        };
        if !user.locked() {
            return Ok(());
        }
        self.send_link(
            &user,
            TokenPurpose::Unlock,
            self.inner.config.unlock_in,
            "unlock",
            "Unlock your account",
            "Use this link to unlock your",
            "/unlock",
        )
        .await
    }

    /// Unlock an account with a raw unlock token.
    pub async fn unlock(&self, token: &str) -> AuthResult<PublicUser> {
        let mut user = self.consume_user(token, TokenPurpose::Unlock).await?;
        user.failed_attempts = 0;
        user.locked_at.clear();
        user.update_columns(&self.inner.db, &["failed_attempts", "locked_at"])
            .await
            .map_err(AuthError::from_iron)?;
        self.public_user(&user).await
    }

    /// Send a passwordless sign-in link, without revealing whether the account
    /// exists.
    pub async fn request_magic_link(&self, email: &str) -> AuthResult<()> {
        let email = AuthUser::normalize_email(email);
        if !self.throttle(&format!("magic:{email}")) {
            return Ok(());
        }
        let Some(user) = self.find_by_email(&email).await? else {
            return Ok(());
        };
        if self.inner.config.confirmable && !user.confirmed() {
            return Ok(());
        }
        self.send_link(
            &user,
            TokenPurpose::MagicLink,
            self.inner.config.magic_within,
            "magic_link",
            "Sign in to your account",
            "Use this link to sign in to",
            "/magic",
        )
        .await
    }

    /// Consume a magic link and start a session.
    pub async fn magic_sign_in(
        &self,
        token: &str,
        remember: bool,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        let user = self.consume_user(token, TokenPurpose::MagicLink).await?;
        if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
            return Err(AuthError::locked());
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Err(AuthError::unconfirmed());
        }
        self.finish_sign_in(user, remember, ip, session).await
    }

    pub(crate) async fn complete_sign_in(
        &self,
        mut user: AuthUser,
        remember: bool,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        self.ensure_current_credentials(&user).await?;
        user.failed_attempts = 0;
        user.locked_at.clear();
        user.track_sign_in(ip);
        user.update_columns(
            &self.inner.db,
            &[
                "failed_attempts",
                "locked_at",
                "sign_in_count",
                "current_sign_in_at",
                "last_sign_in_at",
                "current_sign_in_ip",
                "last_sign_in_ip",
            ],
        )
        .await
        .map_err(AuthError::from_iron)?;
        // Issue the remember token before the session starts. A token-store
        // failure must not leave an authenticated session behind.
        let remember_token = if remember {
            Some(
                self.issue(
                    user.id.unwrap_or_default(),
                    TokenPurpose::Remember,
                    self.inner.config.remember_for,
                )
                .await?,
            )
        } else {
            None
        };
        self.start_session(&user, session);
        Ok(SignIn {
            user: self.public_user(&user).await?,
            remember_token,
            totp_required: false,
        })
    }

    /// Refuse to save a stale user row over a password reset or another
    /// credential change that landed while this request was in flight.
    pub(crate) async fn ensure_current_credentials(&self, user: &AuthUser) -> AuthResult<()> {
        let Some(id) = user.id else {
            return Ok(());
        };
        let Some(fresh) = self.find_by_id(id).await? else {
            return Err(AuthError::new(
                Status::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if fresh.encrypted_password != user.encrypted_password
            || fresh.session_version != user.session_version
        {
            return Err(AuthError::new(
                Status::CONFLICT,
                "The account changed while you were signing in. Try again.",
            ));
        }
        Ok(())
    }

    fn start_session(&self, user: &AuthUser, session: &mut Session) {
        session.regenerate();
        session.set(SESSION_USER_ID, user.id.unwrap_or_default().to_string());
        session.set(SESSION_VERSION, user.session_version.to_string());
        session.set(SESSION_SIGNED_IN_AT, time::now_unix().to_string());
    }

    fn timed_out(&self, session: &Session) -> bool {
        let timeout = self.inner.config.timeout.as_secs() as i64;
        if timeout <= 0 {
            return false;
        }
        session
            .get(SESSION_SIGNED_IN_AT)
            .and_then(|value| value.parse::<i64>().ok())
            .is_some_and(|signed| time::now_unix() - signed >= timeout)
    }

    fn unconfirmed_access(&self, user: &AuthUser) -> bool {
        let allowance = self.inner.config.allow_unconfirmed_access_for.as_secs() as i64;
        if allowance <= 0 {
            return false;
        }
        let created = time::unix_from(&user.created_at).unwrap_or(0);
        created > 0 && time::now_unix() - created <= allowance
    }

    async fn record_failure(&self, user: &mut AuthUser) -> AuthResult<()> {
        user.failed_attempts += 1;
        if user.failed_attempts >= i64::from(self.inner.config.maximum_attempts) {
            user.locked_at = time::now().to_db();
            user.session_version += 1;
        }
        user.update_columns(
            &self.inner.db,
            &["failed_attempts", "locked_at", "session_version"],
        )
        .await
        .map_err(AuthError::from_iron)?;
        if user.locked() {
            self.delete_tokens(user.id.unwrap_or_default(), TokenPurpose::Remember)
                .await?;
            self.send_link(
                user,
                TokenPurpose::Unlock,
                self.inner.config.unlock_in,
                "unlock",
                "Unlock your account",
                "Use this link to unlock your account for",
                "/unlock",
            )
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn issue_confirmation(&self, user: &AuthUser) -> AuthResult<()> {
        self.send_link(
            user,
            TokenPurpose::Confirmation,
            self.inner.config.confirmation_within,
            "confirmation",
            "Confirm your email",
            "Confirm your email with this link for",
            "/confirmation",
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_link(
        &self,
        user: &AuthUser,
        purpose: TokenPurpose,
        ttl: Duration,
        mail_purpose: &str,
        subject: &str,
        lead: &str,
        path: &str,
    ) -> AuthResult<()> {
        let token = self
            .issue(user.id.unwrap_or_default(), purpose, ttl)
            .await?;
        let url = self.inner.config.url(&format!("{path}?token={token}"));
        self.send(
            user,
            mail_purpose,
            subject,
            &format!("{lead} {}: {url}", self.inner.config.app_name),
        )
        .await;
        Ok(())
    }

    async fn send(&self, user: &AuthUser, purpose: &str, subject: &str, body: &str) {
        let email = Email {
            to: user.email.clone(),
            subject: subject.to_string(),
            body: body.to_string(),
            purpose: purpose.to_string(),
        };
        // Delivery failure is not an account-existence signal. The reset and
        // confirmation paths deliberately return the same answer either way.
        let _ = self.inner.mailer.deliver(email).await;
    }

    pub(crate) async fn find_by_email(&self, email: &str) -> AuthResult<Option<AuthUser>> {
        AuthUser::find_by(&self.inner.db, "email", email.to_string())
            .await
            .map_err(AuthError::from_iron)
    }

    /// Find a linked provider identity by its stable subject id. The subject
    /// is authoritative when Google changes the address on the account.
    #[cfg(feature = "oauth")]
    pub(crate) async fn find_by_oauth_subject(
        &self,
        subject: &str,
    ) -> AuthResult<Option<AuthUser>> {
        let user = AuthUser::find_by(&self.inner.db, "oauth_subject", subject.to_string())
            .await
            .map_err(AuthError::from_iron)?;
        Ok(user.filter(|user| user.oauth_provider == "google"))
    }

    pub(crate) async fn find_by_id(&self, id: i64) -> AuthResult<Option<AuthUser>> {
        AuthUser::find_optional(&self.inner.db, id)
            .await
            .map_err(AuthError::from_iron)
    }

    pub(crate) async fn issue(
        &self,
        user_id: i64,
        purpose: TokenPurpose,
        ttl: Duration,
    ) -> AuthResult<String> {
        let raw = generate_token();
        let digest = digest(&raw);
        let expires_at = time::UtcTime::from_unix(time::now_unix() + ttl.as_secs() as i64).to_db();
        self.delete_tokens(user_id, purpose).await?;
        let mut token = AuthToken::new(user_id, purpose, digest, expires_at);
        token
            .save(&self.inner.db)
            .await
            .map_err(AuthError::from_iron)?;
        Ok(raw)
    }

    async fn lookup_token(
        &self,
        raw: &str,
        purpose: TokenPurpose,
    ) -> AuthResult<Option<AuthToken>> {
        AuthToken::query(&self.inner.db)
            .where_eq("digest", digest(raw))
            .where_eq("purpose", purpose.as_str())
            .first()
            .await
            .map_err(AuthError::from_iron)
    }

    async fn consume(&self, raw: &str, purpose: TokenPurpose) -> AuthResult<Option<i64>> {
        let Some(mut token) = self.lookup_token(raw, purpose).await? else {
            return Ok(None);
        };
        let user_id = token.user_id;
        let expired = token.expired();
        token
            .destroy(&self.inner.db)
            .await
            .map_err(AuthError::from_iron)?;
        Ok((!expired).then_some(user_id))
    }

    async fn consume_user(&self, raw: &str, purpose: TokenPurpose) -> AuthResult<AuthUser> {
        let Some(id) = self.consume(raw, purpose).await? else {
            return Err(AuthError::invalid_token());
        };
        self.find_by_id(id)
            .await?
            .ok_or_else(AuthError::invalid_token)
    }

    async fn find_token(&self, raw: &str, purpose: TokenPurpose) -> AuthResult<Option<i64>> {
        match self.lookup_token(raw, purpose).await? {
            Some(mut token) if token.expired() => {
                token
                    .destroy(&self.inner.db)
                    .await
                    .map_err(AuthError::from_iron)?;
                Ok(None)
            }
            Some(token) => Ok(Some(token.user_id)),
            None => Ok(None),
        }
    }

    /// Revoke links that proved ownership of an address that is being
    /// replaced. A reset or magic link sent to the old address must not remain
    /// usable after the account moves to a new one.
    pub(crate) async fn revoke_tokens_after_email_change(&self, user_id: i64) -> AuthResult<()> {
        for purpose in [
            TokenPurpose::ResetPassword,
            TokenPurpose::Confirmation,
            TokenPurpose::Unlock,
            TokenPurpose::MagicLink,
        ] {
            self.delete_tokens(user_id, purpose).await?;
        }
        Ok(())
    }

    pub(crate) async fn revoke_remember_tokens(&self, user_id: i64) -> AuthResult<()> {
        self.delete_tokens(user_id, TokenPurpose::Remember).await
    }

    pub(crate) async fn delete_tokens(
        &self,
        user_id: i64,
        purpose: TokenPurpose,
    ) -> AuthResult<()> {
        AuthToken::query(&self.inner.db)
            .where_eq("user_id", user_id)
            .where_eq("purpose", purpose.as_str())
            .delete_all()
            .await
            .map_err(AuthError::from_iron)?;
        Ok(())
    }

    fn throttle(&self, key: &str) -> bool {
        let now = time::now_unix();
        let window = self.inner.config.throttle_window.as_secs() as i64;
        let mut attempts = self
            .inner
            .throttle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        attempts.retain(|_, attempt| now - attempt.started <= window);
        if attempts.len() >= 4096 && !attempts.contains_key(key) {
            // Fail closed instead of clearing every cool-down. Clearing would
            // let 4,096 distinct keys reset an active victim's throttle.
            return false;
        }
        let attempt = attempts.entry(key.to_string()).or_insert(Attempt {
            started: now,
            count: 0,
        });
        if attempt.count >= self.inner.config.throttle_attempts {
            return false;
        }
        attempt.count += 1;
        true
    }

    fn clear_throttle(&self, key: &str) {
        self.inner
            .throttle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }
}

pub(crate) fn validate_password(
    config: &AuthConfig,
    password: &str,
    confirmation: &str,
) -> AuthResult<()> {
    if password.chars().count() < config.minimum_password_length {
        return Err(AuthError::field(
            crate::http::Status::UNPROCESSABLE_ENTITY,
            "Check the form.",
            "password",
            format!(
                "is too short (minimum is {} characters)",
                config.minimum_password_length
            ),
        ));
    }
    if password.chars().count() > config.maximum_password_length {
        return Err(AuthError::field(
            crate::http::Status::UNPROCESSABLE_ENTITY,
            "Check the form.",
            "password",
            format!(
                "is too long (maximum is {} characters)",
                config.maximum_password_length
            ),
        ));
    }
    if password != confirmation {
        return Err(AuthError::field(
            crate::http::Status::UNPROCESSABLE_ENTITY,
            "Check the form.",
            "password_confirmation",
            "doesn't match Password",
        ));
    }
    Ok(())
}

pub(crate) fn hash_password(password: &str) -> AuthResult<String> {
    // A fresh 128-bit UUID is enough salt entropy, and using it here avoids
    // forcing every iron build to enable rand_core's `getrandom` feature just
    // to construct a SaltString. Argon2's salt is not a secret.
    let entropy = uuid::Uuid::new_v4();
    let salt = SaltString::encode_b64(entropy.as_bytes()).map_err(AuthError::internal)?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(AuthError::internal)
}

pub(crate) fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).ok().is_some_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

fn dummy_hash() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| hash_password("not-a-real-password").expect("Argon2 parameters are valid"))
}

pub(crate) fn lock_expired(user: &AuthUser, unlock_in: Duration) -> bool {
    let seconds = unlock_in.as_secs() as i64;
    if seconds <= 0 {
        return true;
    }
    time::unix_from(&user.locked_at).is_some_and(|locked| time::now_unix() - locked >= seconds)
}

fn generate_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn digest(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The public summary of a sign-in, without the password hash.
pub(crate) fn public_sign_in(sign_in: &SignIn) -> serde_json::Value {
    serde_json::json!({
        "user": &sign_in.user,
        "remember": sign_in.remember_token.is_some(),
        "totp_required": sign_in.totp_required,
    })
}
