use std::sync::Arc;
use std::time::Duration;

use crate::auth::audit::IronAuditSink;
use crate::auth::config::{AuthConfig, TotpConfig};
use crate::auth::error::AuthError;
use crate::auth::mailer::{Email, Mailer, NoopMailer};
use crate::auth::store::IronStore;
#[cfg(test)]
use crate::auth::token::TokenPurpose;
#[cfg(test)]
use crate::auth::user::AuthUser;
use crate::auth::user::PublicUser;
#[cfg(test)]
use crate::http::Status;
use crate::orm::Database;
#[cfg(test)]
use crate::orm::Model;
use crate::session::{Session, SessionStore};
#[cfg(test)]
use crate::time;
use crate::Result;
use async_trait::async_trait;
#[cfg(feature = "passkey")]
use iron_auth_core::PasskeyBackend;
use iron_auth_core::{
    ApiToken as CoreApiToken, AuditSink as CoreAuditSink, Auth as CoreAuth,
    AuthConfig as CoreAuthConfig, CookieConfig as CoreCookies, Email as CoreEmail,
    IssuedApiToken as CoreIssuedApiToken, Mailer as CoreMailer, MailerError as CoreMailerError,
    PublicUser as CorePublicUser, Session as CoreSession, SessionError as CoreSessionError,
    SignIn as CoreSignIn, TotpConfig as CoreTotpConfig,
};
#[cfg(feature = "oauth")]
use iron_auth_core::{
    AuthError as CoreAuthError, GoogleApi as CoreGoogleApi, GoogleOAuth as CoreGoogleOAuth,
    GoogleProfile as CoreGoogleProfile, OAuthApi as CoreOAuthApi, OAuthClient as CoreOAuthClient,
    OAuthProvider,
};
#[cfg(test)]
use iron_auth_core::{
    AuthStore as CoreAuthStore, AuthToken as CoreToken, AuthUser as CoreUser,
    TokenPurpose as CoreTokenPurpose,
};

/// The result type shared by the auth service and its provider seams.
pub type AuthResult<T> = std::result::Result<T, AuthError>;

/// The successful result of a sign-in.
///
/// `remember_token` is the raw value for the separate remember cookie. It is
/// returned exactly once; the database stores only its digest.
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

/// A remembered browser that resumed its session.
///
/// `remember_token` is the new raw cookie value. The presented value is deleted,
/// so only this one works next time.
#[derive(Clone)]
pub struct Resumed {
    /// The account that resumed.
    pub user: PublicUser,
    /// The replacement remember-cookie value, returned once.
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
///
/// This is the Phase 1 public surface over the neutral core. The core owns the
/// rules, pages and token flows; this type keeps iron's `Database`,
/// `SessionStore` and the 45-test contract.
#[derive(Clone)]
pub struct Auth {
    pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
    pub(crate) db: Database,
    pub(crate) sessions: Arc<SessionStore>,
    pub(crate) config: AuthConfig,
    pub(crate) core: CoreAuth,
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

/// Where a builder gets its Google provider.
enum GoogleSource {
    /// Build the default HTTP provider from the normalized config.
    Config,
    /// Use the provider the caller supplied.
    #[cfg(feature = "oauth")]
    Provided(Option<Arc<dyn CoreGoogleApi>>),
}

impl Auth {
    /// Build the service with the default (discarding) mailer.
    pub fn new(db: Database, sessions: Arc<SessionStore>, config: AuthConfig) -> Result<Auth> {
        Auth::new_with_mailer(db, sessions, config, Arc::new(NoopMailer))
    }

    /// Build the service with an explicit mailer and the durable audit sink.
    pub fn new_with_mailer(
        db: Database,
        sessions: Arc<SessionStore>,
        config: AuthConfig,
        mailer: Arc<dyn Mailer>,
    ) -> Result<Auth> {
        let audit = Arc::new(IronAuditSink::new(db.clone()));
        Auth::new_with_mailer_and_audit(db, sessions, config, mailer, audit)
    }

    /// Build the service with an explicit mailer and audit sink.
    ///
    /// The sink is injectable so tests can record auth events without a
    /// database row, and a host can replace the durable sink.
    pub fn new_with_mailer_and_audit(
        db: Database,
        sessions: Arc<SessionStore>,
        config: AuthConfig,
        mailer: Arc<dyn Mailer>,
        audit: Arc<dyn CoreAuditSink>,
    ) -> Result<Auth> {
        Auth::build(db, sessions, config, mailer, GoogleSource::Config, audit)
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
        let audit = Arc::new(IronAuditSink::new(db.clone()));
        Auth::new_with_google_and_audit(db, sessions, config, mailer, google, audit)
    }

    /// Build the service with an explicit one-click provider and audit sink.
    #[cfg(feature = "oauth")]
    pub fn new_with_google_and_audit(
        db: Database,
        sessions: Arc<SessionStore>,
        config: AuthConfig,
        mailer: Arc<dyn Mailer>,
        google: Option<Arc<dyn super::oauth::GoogleApi>>,
        audit: Arc<dyn CoreAuditSink>,
    ) -> Result<Auth> {
        let google = google.map(|google| Arc::new(IronGoogle(google)) as Arc<dyn CoreGoogleApi>);
        Auth::build(
            db,
            sessions,
            config,
            mailer,
            GoogleSource::Provided(google),
            audit,
        )
    }

    /// The one construction path both public builders use.
    ///
    /// It normalizes the config before it builds a provider, so a provider
    /// made from the config sees the derived callback URL.
    fn build(
        db: Database,
        sessions: Arc<SessionStore>,
        config: AuthConfig,
        mailer: Arc<dyn Mailer>,
        google: GoogleSource,
        audit: Arc<dyn CoreAuditSink>,
    ) -> Result<Auth> {
        let config = config.normalized()?;
        #[cfg(feature = "oauth")]
        let google = match google {
            GoogleSource::Config => config.google.clone().map(|google| {
                Arc::new(IronGoogle(Arc::new(super::oauth::GoogleHttp::new(google))
                    as Arc<dyn super::oauth::GoogleApi>)) as Arc<dyn CoreGoogleApi>
            }),
            GoogleSource::Provided(google) => google,
        };
        #[cfg(not(feature = "oauth"))]
        let google = match google {
            GoogleSource::Config => None,
        };
        let store = Arc::new(IronStore::with_table_prefix(
            db.clone(),
            &config.table_prefix,
        ));
        let cookies = CoreCookies {
            session_name: sessions.cookie_name().to_string(),
        };
        let core = CoreAuth::new_with_google_and_audit(
            store,
            core_config(&config),
            cookies,
            Arc::new(IronMailer(mailer)),
            google,
            audit,
        )
        .map_err(|error| crate::Error::internal(error.message().to_string()))?;
        #[cfg(feature = "oauth")]
        {
            for (provider, client) in [
                (OAuthProvider::GitHub, config.github.clone()),
                (OAuthProvider::Microsoft, config.microsoft.clone()),
            ] {
                if let Some(client) = client {
                    let api: Arc<dyn CoreOAuthApi> =
                        Arc::new(super::oauth::OAuthHttp::new(provider, client));
                    core.register_oauth_provider(provider.as_str(), api);
                }
            }
        }
        #[cfg(feature = "passkey")]
        if let Some(settings) = config.passkey.as_ref() {
            let backend = Arc::new(super::passkey::IronPasskeyBackend::from_settings(
                &config.scope,
                settings,
            )?);
            core.register_passkey_backend(backend as Arc<dyn PasskeyBackend>);
        }
        let core = core.with_session_directory(Arc::new(
            crate::session::StoreSessionDirectory::for_scope(sessions.clone(), &config.scope),
        ));
        Ok(Auth {
            inner: Arc::new(Inner {
                db,
                sessions,
                config,
                core,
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

    /// Use a host clock in Unix seconds for auth expiry, throttle, lock and
    /// session checks.
    ///
    /// The default is the system clock. A host with a test clock passes a
    /// function that reads it, so session timeout, token expiry, throttle,
    /// lock and decision checks all follow that clock. The core clone shares
    /// its inner state, so this updates the installed service.
    pub fn with_clock<F>(&self, clock: F) -> &Self
    where
        F: Fn() -> i64 + Send + Sync + 'static,
    {
        let _ = self.inner.core.clone().with_clock(clock);
        self
    }

    /// Use application translations for auth mail, merged over the built-in
    /// catalogs.
    ///
    /// Load a catalog with [`Translations::load_file`](crate::view::i18n::Translations::load_file)
    /// or [`Translations::load_str`](crate::view::i18n::Translations::load_str), put
    /// auth mail keys under `auth.mail.*`, and set [`AuthConfig::locale`]. The
    /// service reads only that subtree; other messages stay out of the mail
    /// catalog, and a locale without auth mail messages adds no language.
    /// Locales merge by language subtag (`fr-CA` under `fr`), so a view catalog
    /// can be passed unchanged. A key the catalog lacks falls back to the
    /// built-in catalog for that locale, then English. This replaces any
    /// catalog supplied earlier, and the service keeps a snapshot of it.
    ///
    /// ```
    /// use iron::{auth::AuthConfig, view::i18n::Translations, Application};
    ///
    /// # fn main() -> iron::Result<()> {
    /// let mut app = Application::new("notes");
    /// app.install_auth(AuthConfig {
    ///     locale: "fr".to_string(),
    ///     ..AuthConfig::default()
    /// })?;
    /// let mut catalogs = Translations::new("en");
    /// catalogs.load_str(
    ///     "fr",
    ///     r#"{"auth":{"mail":{"reset_password":{"subject":"Réinitialisez votre mot de passe"}}}}"#,
    /// )?;
    /// app.auth()
    ///     .expect("auth is installed")
    ///     .with_mail_translations(catalogs);
    /// # Ok(())
    /// # }
    /// ```
    pub fn with_mail_translations(&self, translations: crate::view::i18n::Translations) -> &Self {
        // The core clone shares its inner state, so this updates the installed service.
        let _ = self
            .inner
            .core
            .clone()
            .with_mail_translations(translations.shared());
        self
    }

    /// Replace the passkey store while keeping the configured relying party.
    ///
    /// Requires [`AuthConfig::passkey`] to be set. The default build uses an
    /// in-memory store; a deployment with several processes should supply a
    /// shared [`PasskeyStore`](iron_auth_passkey::PasskeyStore).
    #[cfg(feature = "passkey")]
    pub fn with_passkey_store(
        &self,
        store: Arc<dyn iron_auth_passkey::PasskeyStore>,
    ) -> Result<&Self> {
        let Some(settings) = self.inner.config.passkey.as_ref() else {
            return Err(crate::Error::internal(
                "auth passkey settings are not configured",
            ));
        };
        let backend = Arc::new(super::passkey::IronPasskeyBackend::with_store(
            &self.inner.config.scope,
            settings,
            store,
        )?);
        self.inner
            .core
            .register_passkey_backend(backend as Arc<dyn PasskeyBackend>);
        Ok(self)
    }

    /// Replace the passkey backend with a caller-built
    /// [`PasskeyService`](iron_auth_passkey::PasskeyService).
    ///
    /// Requires [`AuthConfig::passkey`] to be set so the built-in pages show
    /// their passkey links.
    #[cfg(feature = "passkey")]
    pub fn with_passkey_service(
        &self,
        service: iron_auth_passkey::PasskeyService,
    ) -> Result<&Self> {
        if self.inner.config.passkey.is_none() {
            return Err(crate::Error::internal(
                "auth passkey settings are not configured",
            ));
        }
        let backend = Arc::new(super::passkey::IronPasskeyBackend::with_service(
            &self.inner.config.scope,
            service,
        )?);
        self.inner
            .core
            .register_passkey_backend(backend as Arc<dyn PasskeyBackend>);
        Ok(self)
    }

    /// The cookie name a remembered browser sends.
    pub fn remember_cookie_name(&self) -> &str {
        self.inner.core.remember_cookie_name()
    }

    /// The first migration: `users` and `auth_tokens`.
    pub fn migration(&self) -> crate::orm::Migration {
        super::migration()
    }

    /// Every migration auth needs: users, tokens, TOTP state, API tokens and
    /// audit events. The API-token table carries scopes and adds the column to
    /// an existing table.
    pub fn migrations(&self) -> [crate::orm::Migration; 5] {
        super::migrations()
    }

    /// Every migration this service's scope needs. The default scope returns
    /// the five default migrations; a named scope returns its one prefixed
    /// four-table migration.
    pub fn scoped_migrations(&self) -> Vec<crate::orm::Migration> {
        super::migration::scoped_migrations(
            &self.inner.config.scope,
            &self.inner.config.table_prefix,
        )
    }

    /// Register an account and return it.
    pub async fn register(
        &self,
        email: &str,
        password: &str,
        confirmation: &str,
    ) -> AuthResult<PublicUser> {
        self.inner
            .core
            .register(email, password, confirmation)
            .await
            .map(public_user)
            .map_err(AuthError::from_core)
    }

    /// Sign in with a password.
    pub async fn sign_in(
        &self,
        email: &str,
        password: &str,
        remember: bool,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        let mut bridge = IronSession::new(session.clone());
        let result = self
            .inner
            .core
            .sign_in(email, password, remember, ip, &mut bridge)
            .await;
        *session = bridge.into_inner();
        result.map(sign_in).map_err(AuthError::from_core)
    }

    /// Issue a hashed bearer token for an account.
    ///
    /// The raw token is returned once. It is not tied to a browser session and
    /// keeps working after sign-out until it expires or is revoked.
    pub async fn issue_api_token(
        &self,
        user_id: i64,
        name: &str,
        ttl: Duration,
    ) -> AuthResult<CoreIssuedApiToken> {
        self.inner
            .core
            .issue_api_token(user_id, name, ttl)
            .await
            .map_err(AuthError::from_core)
    }

    /// Issue a scoped bearer token for an account.
    pub async fn issue_api_token_with_scopes(
        &self,
        user_id: i64,
        name: &str,
        ttl: Duration,
        scopes: &[String],
    ) -> AuthResult<CoreIssuedApiToken> {
        self.inner
            .core
            .issue_api_token_with_scopes(user_id, name, ttl, scopes)
            .await
            .map_err(AuthError::from_core)
    }

    /// Rotate a token, keeping the old value valid for an overlap.
    pub async fn rotate_api_token(
        &self,
        user_id: i64,
        token_id: i64,
        ttl: Duration,
        overlap: Duration,
    ) -> AuthResult<CoreIssuedApiToken> {
        self.inner
            .core
            .rotate_api_token(user_id, token_id, ttl, overlap)
            .await
            .map_err(AuthError::from_core)
    }

    /// Revoke one API token owned by an account.
    pub async fn revoke_api_token(&self, user_id: i64, token_id: i64) -> AuthResult<bool> {
        self.inner
            .core
            .revoke_api_token(user_id, token_id)
            .await
            .map_err(AuthError::from_core)
    }

    /// List every API token for an account, oldest first.
    pub async fn list_api_tokens(&self, user_id: i64) -> AuthResult<Vec<CoreApiToken>> {
        self.inner
            .core
            .list_api_tokens(user_id)
            .await
            .map_err(AuthError::from_core)
    }

    /// Authenticate a raw bearer token and return its account.
    pub async fn authenticate_api_token(&self, raw: &str) -> AuthResult<Option<PublicUser>> {
        self.inner
            .core
            .authenticate_api_token(raw)
            .await
            .map(|user| user.map(public_user))
            .map_err(AuthError::from_core)
    }

    /// Authenticate a token and require one exact scope.
    pub async fn authenticate_api_token_with_scope(
        &self,
        raw: &str,
        scope: &str,
    ) -> AuthResult<Option<PublicUser>> {
        self.inner
            .core
            .authenticate_api_token_with_scope(raw, scope)
            .await
            .map(|user| user.map(public_user))
            .map_err(AuthError::from_core)
    }

    /// The current user for a session.
    pub async fn current_user(&self, session: &Session) -> AuthResult<Option<PublicUser>> {
        let bridge = IronSession::new(session.clone());
        self.inner
            .core
            .current_user(&bridge)
            .await
            .map(|user| user.map(public_user))
            .map_err(AuthError::from_core)
    }

    /// Resume a remembered browser.
    ///
    /// The presented token is used once. The returned value carries the new
    /// cookie value; the caller must write it, or the browser loses its
    /// remembered sign-in at the next session expiry.
    pub async fn resume(&self, token: &str, session: &mut Session) -> AuthResult<Option<Resumed>> {
        let mut bridge = IronSession::new(session.clone());
        let result = self.inner.core.resume(token, &mut bridge).await;
        *session = bridge.into_inner();
        result
            .map(|resumed| {
                resumed.map(|resumed| Resumed {
                    user: public_user(resumed.user),
                    remember_token: resumed.remember_token,
                })
            })
            .map_err(AuthError::from_core)
    }

    /// Revoke one raw remember token.
    pub async fn revoke_remember_token(&self, raw: &str) -> AuthResult<()> {
        self.inner
            .core
            .revoke_remember_token(raw)
            .await
            .map_err(AuthError::from_core)
    }

    /// End the session and revoke the account's remember tokens.
    pub async fn sign_out(
        &self,
        user: Option<&PublicUser>,
        session: &mut Session,
    ) -> AuthResult<()> {
        let user = user.map(core_public_user);
        let mut bridge = IronSession::new(session.clone());
        let result = self.inner.core.sign_out(user.as_ref(), &mut bridge).await;
        *session = bridge.into_inner();
        result.map_err(AuthError::from_core)
    }

    /// Send a password-reset link when the address has an account.
    pub async fn request_password_reset(&self, email: &str) -> AuthResult<()> {
        self.inner
            .core
            .request_password_reset(email)
            .await
            .map_err(AuthError::from_core)
    }

    /// Start an administrator-initiated password reset.
    ///
    /// The caller must authorize the administrator. The method takes no
    /// password and returns no token: the owner chooses the password from the
    /// link. It revokes current sessions, remember/API credentials, the old
    /// password and other one-time links first.
    pub async fn admin_request_password_reset(&self, email: &str) -> AuthResult<()> {
        self.inner
            .core
            .admin_request_password_reset(email)
            .await
            .map_err(AuthError::from_core)
    }

    /// Reset a password from a raw link token.
    pub async fn reset_password(
        &self,
        token: &str,
        password: &str,
        confirmation: &str,
        session: &mut Session,
    ) -> AuthResult<PublicUser> {
        let mut bridge = IronSession::new(session.clone());
        let result = self
            .inner
            .core
            .reset_password(token, password, confirmation, &mut bridge)
            .await;
        *session = bridge.into_inner();
        result.map(public_user).map_err(AuthError::from_core)
    }

    /// Confirm an address from a raw link token.
    pub async fn confirm(&self, token: &str) -> AuthResult<PublicUser> {
        self.inner
            .core
            .confirm(token)
            .await
            .map(public_user)
            .map_err(AuthError::from_core)
    }

    /// Send another confirmation link when the address needs one.
    pub async fn resend_confirmation(&self, email: &str) -> AuthResult<()> {
        self.inner
            .core
            .resend_confirmation(email)
            .await
            .map_err(AuthError::from_core)
    }

    /// Send an unlock link when the account is locked.
    pub async fn request_unlock(&self, email: &str) -> AuthResult<()> {
        self.inner
            .core
            .request_unlock(email)
            .await
            .map_err(AuthError::from_core)
    }

    /// Unlock an account from a raw link token.
    pub async fn unlock(&self, token: &str) -> AuthResult<PublicUser> {
        self.inner
            .core
            .unlock(token)
            .await
            .map(public_user)
            .map_err(AuthError::from_core)
    }

    /// Send a magic sign-in link when the address has an account.
    pub async fn request_magic_link(&self, email: &str) -> AuthResult<()> {
        self.inner
            .core
            .request_magic_link(email)
            .await
            .map_err(AuthError::from_core)
    }

    /// Sign in from a raw magic-link token.
    pub async fn magic_sign_in(
        &self,
        token: &str,
        remember: bool,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        let mut bridge = IronSession::new(session.clone());
        let result = self
            .inner
            .core
            .magic_sign_in(token, remember, ip, &mut bridge)
            .await;
        *session = bridge.into_inner();
        result.map(sign_in).map_err(AuthError::from_core)
    }

    /// Complete the pending TOTP challenge.
    pub async fn sign_in_totp(
        &self,
        code: &str,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        let mut bridge = IronSession::new(session.clone());
        let result = self.inner.core.sign_in_totp(code, ip, &mut bridge).await;
        *session = bridge.into_inner();
        result.map(sign_in).map_err(AuthError::from_core)
    }

    /// Start TOTP enrollment, returning the secret and `otpauth://` URI.
    pub async fn begin_totp(&self, user_id: i64) -> AuthResult<(String, String)> {
        self.inner
            .core
            .begin_totp(user_id)
            .await
            .map_err(AuthError::from_core)
    }

    /// Report whether TOTP is enabled for an account.
    pub async fn totp_enabled(&self, user_id: i64) -> AuthResult<bool> {
        self.inner
            .core
            .totp_enabled(user_id)
            .await
            .map_err(AuthError::from_core)
    }

    /// Confirm enrollment and return the recovery codes.
    pub async fn confirm_totp(&self, user_id: i64, code: &str) -> AuthResult<Vec<String>> {
        self.inner
            .core
            .confirm_totp(user_id, code)
            .await
            .map_err(AuthError::from_core)
    }

    /// Turn TOTP off after a valid code.
    pub async fn disable_totp(&self, user_id: i64, code: &str) -> AuthResult<()> {
        self.inner
            .core
            .disable_totp(user_id, code)
            .await
            .map_err(AuthError::from_core)
    }

    /// Replace the recovery codes after a valid code.
    pub async fn regenerate_totp_recovery_codes(
        &self,
        user_id: i64,
        code: &str,
    ) -> AuthResult<Vec<String>> {
        self.inner
            .core
            .regenerate_totp_recovery_codes(user_id, code)
            .await
            .map_err(AuthError::from_core)
    }

    /// Change an account's email address.
    pub async fn change_email(
        &self,
        user_id: i64,
        email: &str,
        password: &str,
    ) -> AuthResult<PublicUser> {
        self.inner
            .core
            .change_email(user_id, email, password)
            .await
            .map(public_user)
            .map_err(AuthError::from_core)
    }

    /// Change an account's password.
    pub async fn change_password(
        &self,
        user_id: i64,
        current: &str,
        password: &str,
        confirmation: &str,
    ) -> AuthResult<()> {
        self.inner
            .core
            .change_password(user_id, current, password, confirmation)
            .await
            .map_err(AuthError::from_core)
    }

    /// Delete the signed-in account after checking its password.
    pub async fn delete_account(
        &self,
        user_id: i64,
        password: &str,
        session: &mut Session,
    ) -> AuthResult<()> {
        let mut bridge = IronSession::new(session.clone());
        let result = self
            .inner
            .core
            .delete_account(user_id, password, &mut bridge)
            .await;
        *session = bridge.into_inner();
        result.map_err(AuthError::from_core)
    }

    /// Remove the Google link from an account.
    pub async fn disconnect_google(&self, user_id: i64) -> AuthResult<()> {
        self.inner
            .core
            .disconnect_google(user_id)
            .await
            .map_err(AuthError::from_core)
    }

    /// Register a custom code-exchange implementation for one OAuth provider.
    #[cfg(feature = "oauth")]
    pub fn with_oauth_provider(
        &self,
        provider: &str,
        api: Arc<dyn super::oauth::OAuthApi>,
    ) -> &Self {
        self.inner.core.register_oauth_provider(provider, api);
        self
    }

    /// Start any configured provider's consent page.
    #[cfg(feature = "oauth")]
    pub async fn oauth_authorize_url(
        &self,
        provider: &str,
        session: &mut Session,
    ) -> AuthResult<String> {
        let mut bridge = IronSession::new(session.clone());
        let result = self
            .inner
            .core
            .oauth_authorize_url(provider, &mut bridge)
            .await;
        *session = bridge.into_inner();
        result.map_err(AuthError::from_core)
    }

    /// Finish any configured provider's sign-in.
    #[cfg(feature = "oauth")]
    pub async fn oauth_sign_in(
        &self,
        provider: &str,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        let mut bridge = IronSession::new(session.clone());
        let result = self
            .inner
            .core
            .oauth_sign_in(provider, code, state, ip, &mut bridge)
            .await;
        *session = bridge.into_inner();
        result.map(sign_in).map_err(AuthError::from_core)
    }

    /// Finish any configured provider's callback and return the account.
    #[cfg(feature = "oauth")]
    pub async fn oauth_callback(
        &self,
        provider: &str,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<PublicUser> {
        self.oauth_sign_in(provider, code, state, ip, session)
            .await
            .map(|sign_in| sign_in.user)
    }

    /// Start Google's consent page.
    #[cfg(feature = "oauth")]
    pub async fn google_authorize_url(&self, session: &mut Session) -> AuthResult<String> {
        self.oauth_authorize_url("google", session).await
    }

    /// Finish a Google sign-in.
    #[cfg(feature = "oauth")]
    pub async fn google_sign_in(
        &self,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        self.oauth_sign_in("google", code, state, ip, session).await
    }

    /// The account view returned to callers.
    #[cfg(feature = "oauth")]
    pub async fn google_callback(
        &self,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<PublicUser> {
        self.google_sign_in(code, state, ip, session)
            .await
            .map(|sign_in| sign_in.user)
    }

    /// Find an account by email. This is the test and host seam.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) async fn find_by_email(&self, email: &str) -> AuthResult<Option<AuthUser>> {
        AuthUser::find_by(&self.inner.db, "email", email.to_string())
            .await
            .map_err(AuthError::from_iron)
    }

    /// Find an account by id. This is the test and host seam.
    #[cfg(test)]
    pub(crate) async fn find_by_id(&self, id: i64) -> AuthResult<Option<AuthUser>> {
        AuthUser::find_optional(&self.inner.db, id)
            .await
            .map_err(AuthError::from_iron)
    }

    /// Complete a sign-in for an account the caller already authenticated.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) async fn complete_sign_in(
        &self,
        user: AuthUser,
        remember: bool,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        let mut bridge = IronSession::new(session.clone());
        let result = self
            .inner
            .core
            .finish_sign_in(core_user(&user), remember, ip, &mut bridge)
            .await;
        *session = bridge.into_inner();
        result.map(sign_in).map_err(AuthError::from_core)
    }

    /// Issue a one-time token. This is the test and host seam.
    #[cfg(test)]
    pub(crate) async fn issue(
        &self,
        user_id: i64,
        _purpose: TokenPurpose,
        ttl: Duration,
    ) -> AuthResult<String> {
        let user = self.find_by_id(user_id).await?.ok_or_else(|| {
            AuthError::new(Status::UNAUTHORIZED, "That account is no longer available.")
        })?;
        let raw = format!(
            "{}.{}{}",
            user.session_version,
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let digest = digest(&raw);
        let expires_at = time::UtcTime::from_unix(time::now_unix() + ttl.as_secs() as i64).to_db();
        let token = CoreToken::new(user_id, CoreTokenPurpose::Remember, digest, expires_at);
        IronStore::new(self.inner.db.clone())
            .replace_tokens(user_id, CoreTokenPurpose::Remember, &[token])
            .await
            .map_err(AuthError::internal)?;
        Ok(raw)
    }

    /// The axum router for this service.
    pub fn router(&self) -> axum::Router {
        super::http::router(self)
    }
}

/// The core session contract over one iron session.
#[derive(Clone)]
pub(crate) struct IronSession {
    inner: Session,
}

impl IronSession {
    pub(crate) fn new(inner: Session) -> IronSession {
        IronSession { inner }
    }

    pub(crate) fn into_inner(self) -> Session {
        self.inner
    }
}

#[async_trait]
impl CoreSession for IronSession {
    async fn get(&self, key: &str) -> std::result::Result<Option<String>, CoreSessionError> {
        Ok(self.inner.get(key).map(str::to_string))
    }

    async fn set(&mut self, key: &str, value: String) -> std::result::Result<(), CoreSessionError> {
        self.inner.set(key, value);
        Ok(())
    }

    async fn remove(&mut self, key: &str) -> std::result::Result<Option<String>, CoreSessionError> {
        Ok(self.inner.remove(key))
    }

    async fn regenerate(&mut self) -> std::result::Result<(), CoreSessionError> {
        // Keep other auth scopes and non-auth application data. The core
        // rewrites the complete auth.v2 envelope after this rotation.
        self.inner.regenerate();
        Ok(())
    }

    async fn destroy(&mut self) -> std::result::Result<(), CoreSessionError> {
        self.inner.destroy();
        Ok(())
    }

    fn csrf_token(&self) -> &str {
        self.inner.csrf_token()
    }

    fn id(&self) -> Option<&str> {
        Some(self.inner.id())
    }
}

struct IronMailer(Arc<dyn Mailer>);

#[async_trait]
impl CoreMailer for IronMailer {
    async fn deliver(&self, email: CoreEmail) -> std::result::Result<(), CoreMailerError> {
        self.0
            .deliver(Email {
                to: email.to,
                subject: email.subject,
                body: email.body,
                html: email.html,
                purpose: email.purpose,
            })
            .await
            .map_err(|error| CoreMailerError(error.message().to_string()))
    }
}

#[cfg(feature = "oauth")]
struct IronGoogle(Arc<dyn super::oauth::GoogleApi>);

#[cfg(feature = "oauth")]
#[async_trait]
impl CoreGoogleApi for IronGoogle {
    async fn profile(
        &self,
        code: &str,
        verifier: &str,
    ) -> std::result::Result<CoreGoogleProfile, CoreAuthError> {
        self.0
            .profile(code, verifier)
            .await
            .map(|profile| CoreGoogleProfile {
                subject: profile.subject,
                email: profile.email,
                email_verified: profile.email_verified,
            })
            .map_err(AuthError::into_core)
    }
}

fn public_user(user: CorePublicUser) -> PublicUser {
    PublicUser {
        id: user.id,
        email: user.email,
        confirmed: user.confirmed,
        google_connected: user.google_connected,
        oauth_provider: user.oauth_provider,
        password_set: user.password_set,
        totp_enabled: user.totp_enabled,
        totp_recovery_codes: user.totp_recovery_codes,
        locked: user.locked,
        created_at: user.created_at,
        sign_in_count: user.sign_in_count,
        current_sign_in_at: user.current_sign_in_at,
        current_sign_in_ip: user.current_sign_in_ip,
        last_sign_in_at: user.last_sign_in_at,
        last_sign_in_ip: user.last_sign_in_ip,
    }
}

fn core_public_user(user: &PublicUser) -> CorePublicUser {
    CorePublicUser {
        id: user.id,
        email: user.email.clone(),
        confirmed: user.confirmed,
        google_connected: user.google_connected,
        oauth_provider: user.oauth_provider.clone(),
        password_set: user.password_set,
        totp_enabled: user.totp_enabled,
        totp_recovery_codes: user.totp_recovery_codes,
        locked: user.locked,
        created_at: user.created_at.clone(),
        sign_in_count: user.sign_in_count,
        current_sign_in_at: user.current_sign_in_at.clone(),
        current_sign_in_ip: user.current_sign_in_ip.clone(),
        last_sign_in_at: user.last_sign_in_at.clone(),
        last_sign_in_ip: user.last_sign_in_ip.clone(),
    }
}

fn sign_in(sign_in: CoreSignIn) -> SignIn {
    SignIn {
        user: public_user(sign_in.user),
        remember_token: sign_in.remember_token,
        totp_required: sign_in.totp_required,
    }
}

#[cfg(test)]
#[allow(dead_code)]
fn core_user(user: &AuthUser) -> CoreUser {
    CoreUser {
        id: user.id,
        email: user.email.clone(),
        encrypted_password: user.encrypted_password.clone(),
        confirmed_at: user.confirmed_at.clone(),
        failed_attempts: user.failed_attempts,
        locked_at: user.locked_at.clone(),
        sign_in_count: user.sign_in_count,
        current_sign_in_at: user.current_sign_in_at.clone(),
        last_sign_in_at: user.last_sign_in_at.clone(),
        current_sign_in_ip: user.current_sign_in_ip.clone(),
        last_sign_in_ip: user.last_sign_in_ip.clone(),
        session_version: user.session_version,
        oauth_provider: user.oauth_provider.clone(),
        oauth_subject: user.oauth_subject.clone(),
        created_at: user.created_at.clone(),
        updated_at: user.updated_at.clone(),
    }
}

fn core_config(config: &AuthConfig) -> CoreAuthConfig {
    CoreAuthConfig {
        scope: config.scope.clone(),
        table_prefix: config.table_prefix.clone(),
        app_name: config.app_name.clone(),
        locale: config.locale.clone(),
        base_url: config.base_url.clone(),
        path_prefix: config.path_prefix.clone(),
        views_dir: config.views_dir.clone(),
        modules: config.modules,
        email_rules: config.email_rules.clone(),
        confirmable: config.confirmable,
        allow_unconfirmed_access_for: config.allow_unconfirmed_access_for,
        reset_within: config.reset_within,
        confirmation_within: config.confirmation_within,
        unlock_in: config.unlock_in,
        magic_within: config.magic_within,
        remember_for: config.remember_for,
        timeout: config.timeout,
        maximum_attempts: config.maximum_attempts,
        minimum_password_length: config.minimum_password_length,
        maximum_password_length: config.maximum_password_length,
        secure_cookies: config.secure_cookies,
        protect_from_forgery: config.protect_from_forgery,
        sign_in_after_reset: config.sign_in_after_reset,
        after_sign_in_path: config.after_sign_in_path.clone(),
        after_sign_out_path: config.after_sign_out_path.clone(),
        throttle_attempts: config.throttle_attempts,
        throttle_window: config.throttle_window,
        trust_proxy_headers: config.trust_proxy_headers,
        totp: core_totp(&config.totp),
        #[cfg(feature = "oauth")]
        google: config.google.as_ref().map(|google| CoreGoogleOAuth {
            client_id: google.client_id.clone(),
            client_secret: google.client_secret.clone(),
            redirect_url: google.redirect_url.clone(),
        }),
        #[cfg(not(feature = "oauth"))]
        google: None,
        #[cfg(feature = "oauth")]
        github: config.github.as_ref().map(|client| CoreOAuthClient {
            client_id: client.client_id.clone(),
            client_secret: client.client_secret.clone(),
            redirect_url: client.redirect_url.clone(),
        }),
        #[cfg(feature = "oauth")]
        microsoft: config.microsoft.as_ref().map(|client| CoreOAuthClient {
            client_id: client.client_id.clone(),
            client_secret: client.client_secret.clone(),
            redirect_url: client.redirect_url.clone(),
        }),
        #[cfg(not(feature = "oauth"))]
        github: None,
        #[cfg(not(feature = "oauth"))]
        microsoft: None,
        passkey_enabled: config.passkeys_enabled(),
        passkey_step_up_within: config.passkey_step_up_within(),
    }
}

fn core_totp(config: &TotpConfig) -> CoreTotpConfig {
    CoreTotpConfig {
        issuer: config.issuer.clone(),
        period: config.period,
        skew: config.skew,
        digits: config.digits,
        recovery_codes: config.recovery_codes,
        challenge_ttl: config.challenge_ttl,
    }
}

#[cfg(test)]
fn digest(raw: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(raw.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}
