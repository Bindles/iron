use std::path::PathBuf;
use std::time::Duration;

use crate::error::{Error, Result};

/// Relying-party settings for the optional passkey routes.
///
/// Build one with [`PasskeySettings::new`] and put it in
/// [`AuthConfig::passkey`]. The relying-party id must match the origin's
/// effective domain, and plain `http` is allowed only for loopback hosts such
/// as `localhost`.
#[cfg(feature = "passkey")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeySettings {
    /// Relying-party id, usually the bare domain.
    pub rp_id: String,
    /// Exact browser origin, including scheme and port.
    pub rp_origin: String,
    /// Name a passkey manager shows.
    pub rp_name: String,
    /// How long a passkey ceremony stays valid.
    pub challenge_ttl: Duration,
    /// How recently an account must have signed in before enrolling or
    /// removing a passkey.
    pub step_up_within: Duration,
}

#[cfg(feature = "passkey")]
impl PasskeySettings {
    /// Build passkey settings with the default ceremony and step-up lifetimes.
    pub fn new(
        rp_id: impl Into<String>,
        rp_origin: impl Into<String>,
        rp_name: impl Into<String>,
    ) -> Self {
        PasskeySettings {
            rp_id: rp_id.into(),
            rp_origin: rp_origin.into(),
            rp_name: rp_name.into(),
            challenge_ttl: Duration::from_secs(5 * 60),
            step_up_within: Duration::from_secs(5 * 60),
        }
    }

    /// Override the ceremony lifetime.
    pub fn with_challenge_ttl(mut self, ttl: Duration) -> Self {
        self.challenge_ttl = ttl;
        self
    }

    /// Override how recent the last authentication must be.
    pub fn with_step_up_within(mut self, within: Duration) -> Self {
        self.step_up_within = within;
        self
    }

    pub(crate) fn to_config(&self) -> Result<iron_auth_passkey::PasskeyConfig> {
        iron_auth_passkey::PasskeyConfig::new(&self.rp_id, &self.rp_origin, &self.rp_name)
            .map(|config| config.with_challenge_ttl(self.challenge_ttl))
            .map_err(|error| Error::internal(error.to_string()))
    }
}

/// How authentication behaves.
///
/// The defaults are deliberately boring and safe: Argon2id passwords of at
/// least 15 characters, server-side sessions, `HttpOnly`/`SameSite=Lax`
/// cookies, CSRF protection, hashed one-time tokens, a 30-minute session lifetime
/// and lockout after five bad passwords. Everything is a field, so an
/// application can tighten a default without forking the module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthConfig {
    /// The auth scope name. Defaults to `user`.
    ///
    /// This field is mapped into the core config: a named scope derives the
    /// `/<scope>/auth` path prefix and `<scope>_` table prefix. Install it with
    /// [`Application::install_auth_in`](crate::Application::install_auth_in) to
    /// get the scoped tables, cookie store and mount; the default `user` scope
    /// keeps the unprefixed tables, the supplied session store and `/auth`.
    pub scope: String,
    /// The table prefix for this scope. Empty for the default `user` scope;
    /// a named scope derives `<scope>_` when this is empty. The iron facade
    /// applies it to the four auth tables and their migrations.
    pub table_prefix: String,
    /// The name shown in pages and mail.
    pub app_name: String,
    /// The language for auth mail: a language subtag such as `en` or `pl`.
    ///
    /// The built-in catalogs cover English and Polish; another locale falls
    /// back to English unless the application supplies a catalog for it with
    /// [`Auth::with_mail_translations`](crate::auth::Auth::with_mail_translations).
    /// Empty means `en`.
    pub locale: String,
    /// The absolute URL used to build links in mail, without a trailing slash.
    pub base_url: String,
    /// Where the auth routes live, with a leading slash and no trailing slash.
    pub path_prefix: String,
    /// Optional directory of HTML overrides for the built-in auth pages.
    ///
    /// When `None`, `Application::install_auth` and `install_auth_in` derive
    /// it from `Config::views_path`: `views/auth` for the `user` scope and
    /// `views/auth/<scope>` for a named scope. Set it explicitly to point
    /// elsewhere.
    pub views_dir: Option<PathBuf>,
    /// Which auth modules this scope enables. Defaults to all modules.
    ///
    /// A scope can turn modules off independently. Disabled modules answer
    /// their routes as not found and remove their links from the built-in
    /// pages. See [`iron_auth_core::AuthModules`].
    pub modules: iron_auth_core::AuthModules,
    /// Configurable email presence and format rules. Defaults to the
    /// built-in address shape check.
    pub email_rules: iron_auth_core::EmailRules,
    /// Require a new account to confirm its email before signing in.
    pub confirmable: bool,
    /// How long an unconfirmed account may sign in, or zero to forbid it.
    pub allow_unconfirmed_access_for: Duration,
    /// How long a password-reset link remains valid.
    pub reset_within: Duration,
    /// How long a confirmation link remains valid.
    pub confirmation_within: Duration,
    /// How long an unlock link remains valid.
    pub unlock_in: Duration,
    /// How long a magic sign-in link remains valid.
    pub magic_within: Duration,
    /// How long a remembered browser stays signed in.
    pub remember_for: Duration,
    /// The absolute lifetime of an ordinary session, or zero to disable it.
    pub timeout: Duration,
    /// Lock an account after this many consecutive bad passwords.
    pub maximum_attempts: u32,
    /// The shortest accepted password, in characters.
    pub minimum_password_length: usize,
    /// The longest accepted password, in characters.
    pub maximum_password_length: usize,
    /// Mark the remember cookie `Secure`.
    ///
    /// The session cookie's flags belong to the [`SessionStore`] shared with
    /// iron's controllers; configure `secure` there so both layers agree.
    ///
    /// [`SessionStore`]: crate::session::SessionStore
    pub secure_cookies: bool,
    /// Verify the session's authenticity token on state-changing requests.
    pub protect_from_forgery: bool,
    /// Sign the user in after a successful password reset.
    ///
    /// Off by default: a reset link proves control of an inbox, not that the
    /// person opening it wants a browser session on this device.
    pub sign_in_after_reset: bool,
    /// Where a successful HTML sign-in sends the browser.
    pub after_sign_in_path: String,
    /// Where a sign-out sends the browser.
    pub after_sign_out_path: String,
    /// Bad-password attempts allowed per key before a short cool-down.
    pub throttle_attempts: u32,
    /// The cool-down window for [`AuthConfig::throttle_attempts`].
    pub throttle_window: Duration,
    /// Trust `X-Forwarded-For` and `X-Real-IP` for the client address.
    ///
    /// Off by default: a client can set those headers itself. Turn this on only
    /// when a reverse proxy overwrites them before the request reaches iron.
    pub trust_proxy_headers: bool,
    /// Authenticator-app two-factor authentication.
    pub totp: TotpConfig,
    /// Optional Google one-click sign-in. `None` keeps auth email/password-only.
    #[cfg(feature = "oauth")]
    pub google: Option<super::oauth::GoogleOAuth>,
    /// Optional GitHub one-click sign-in.
    #[cfg(feature = "oauth")]
    pub github: Option<super::oauth::OAuthClient>,
    /// Optional Microsoft one-click sign-in.
    #[cfg(feature = "oauth")]
    pub microsoft: Option<super::oauth::OAuthClient>,
    /// Optional WebAuthn passkey routes and pages.
    ///
    /// Only available with the `passkey` feature. `None` keeps auth
    /// password/OAuth-only and hides passkey links.
    #[cfg(feature = "passkey")]
    pub passkey: Option<PasskeySettings>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        AuthConfig {
            scope: iron_auth_core::DEFAULT_SCOPE.to_string(),
            table_prefix: String::new(),
            app_name: "iron".to_string(),
            locale: "en".to_string(),
            base_url: "http://localhost:3000".to_string(),
            path_prefix: "/auth".to_string(),
            views_dir: None,
            modules: iron_auth_core::AuthModules::default(),
            email_rules: iron_auth_core::EmailRules::default(),
            confirmable: false,
            allow_unconfirmed_access_for: Duration::ZERO,
            reset_within: Duration::from_secs(15 * 60),
            confirmation_within: Duration::from_secs(3 * 24 * 60 * 60),
            unlock_in: Duration::from_secs(60 * 60),
            magic_within: Duration::from_secs(15 * 60),
            remember_for: Duration::from_secs(30 * 24 * 60 * 60),
            timeout: Duration::from_secs(30 * 60),
            maximum_attempts: 5,
            minimum_password_length: 15,
            maximum_password_length: 128,
            secure_cookies: false,
            protect_from_forgery: true,
            sign_in_after_reset: false,
            after_sign_in_path: "/".to_string(),
            after_sign_out_path: "/auth/login".to_string(),
            throttle_attempts: 10,
            throttle_window: Duration::from_secs(5 * 60),
            trust_proxy_headers: false,
            totp: TotpConfig::default(),
            #[cfg(feature = "oauth")]
            google: None,
            #[cfg(feature = "oauth")]
            github: None,
            #[cfg(feature = "oauth")]
            microsoft: None,
            #[cfg(feature = "passkey")]
            passkey: None,
        }
    }
}

/// Authenticator-app two-factor authentication settings.
///
/// The issuer defaults to [`AuthConfig::app_name`]. A code changes every
/// `period`; `skew` is the number of neighboring periods accepted on each side
/// for clock drift. Recovery codes are generated once and stored as SHA-256
/// digests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotpConfig {
    /// The name an authenticator app shows. Empty means the app name.
    pub issuer: String,
    /// How long each code remains valid.
    pub period: Duration,
    /// Neighboring periods accepted for clock drift.
    pub skew: u32,
    /// Code length, 6 to 8 digits.
    pub digits: usize,
    /// One-time recovery codes generated at enrollment, 0 to 32.
    pub recovery_codes: usize,
    /// How long a pending second-factor challenge listens.
    pub challenge_ttl: Duration,
}

impl Default for TotpConfig {
    fn default() -> Self {
        TotpConfig {
            issuer: String::new(),
            period: Duration::from_secs(30),
            skew: 1,
            digits: 6,
            recovery_codes: 10,
            challenge_ttl: Duration::from_secs(5 * 60),
        }
    }
}

impl AuthConfig {
    /// The default configuration for one scope.
    ///
    /// The named scope derives `/<scope>/auth` and `<scope>_` tables; the
    /// default `user` scope keeps `/auth` and the unprefixed tables.
    pub fn for_scope(scope: &str) -> Result<AuthConfig> {
        AuthConfig {
            scope: scope.to_string(),
            ..AuthConfig::default()
        }
        .normalized()
    }

    /// Check the URL and path fields and remove a trailing slash from
    /// [`AuthConfig::base_url`].
    ///
    /// This is public so a configuration can be checked before an
    /// application constructs its database or session store.
    ///
    /// ```
    /// # use iron::auth::AuthConfig;
    /// let config = AuthConfig::default().normalized().unwrap();
    /// assert_eq!(config.base_url, "http://localhost:3000");
    /// ```
    pub fn normalized(mut self) -> Result<AuthConfig> {
        self.email_rules
            .validate_config()
            .map_err(|error| Error::internal(error.message().to_string()))?;
        if !self.modules.confirmable {
            self.confirmable = false;
        }
        let (path_prefix, table_prefix) = iron_auth_core::resolve_scope_fields(
            &self.scope,
            &self.path_prefix,
            &self.table_prefix,
        )
        .map_err(|error| Error::internal(error.message().to_string()))?;
        self.path_prefix = path_prefix;
        self.table_prefix = table_prefix;
        self.locale = iron_auth_core::normalize_locale(&self.locale);
        while self.base_url.ends_with('/') {
            self.base_url.pop();
        }
        if self.base_url.is_empty() {
            return Err(Error::internal("auth base_url must not be empty"));
        }
        if !self.base_url.starts_with("http://") && !self.base_url.starts_with("https://") {
            return Err(Error::internal(
                "auth base_url must start with http:// or https://",
            ));
        }
        if self.path_prefix.is_empty() || !self.path_prefix.starts_with('/') {
            return Err(Error::internal("auth path_prefix must start with /"));
        }
        if self.path_prefix.ends_with('/') {
            return Err(Error::internal("auth path_prefix must not end with /"));
        }
        if self.path_prefix == "/" {
            return Err(Error::internal("auth path_prefix must not be /"));
        }
        if self.minimum_password_length == 0
            || self.minimum_password_length > self.maximum_password_length
        {
            return Err(Error::internal(
                "auth password length range must be positive and ordered",
            ));
        }
        if self.maximum_attempts == 0 {
            return Err(Error::internal(
                "auth maximum_attempts must be greater than zero",
            ));
        }
        if self.throttle_attempts == 0 {
            return Err(Error::internal(
                "auth throttle_attempts must be greater than zero",
            ));
        }
        if self.totp.issuer.trim().is_empty() {
            self.totp.issuer = self.app_name.clone();
        }
        if self.totp.period < Duration::from_secs(1)
            || self.totp.period > Duration::from_secs(10 * 60)
        {
            return Err(Error::internal(
                "auth totp period must be between 1s and 10m",
            ));
        }
        if !(6..=8).contains(&self.totp.digits) {
            return Err(Error::internal("auth totp digits must be 6, 7 or 8"));
        }
        if self.totp.recovery_codes > 32 {
            return Err(Error::internal(
                "auth totp recovery_codes must be between 0 and 32",
            ));
        }
        if self.totp.challenge_ttl.is_zero() {
            self.totp.challenge_ttl = Duration::from_secs(5 * 60);
        }
        if self.after_sign_out_path == "/auth/login" && self.path_prefix != "/auth" {
            self.after_sign_out_path = self.path("/login");
        }
        #[cfg(feature = "passkey")]
        if let Some(passkey) = &self.passkey {
            passkey.to_config()?;
            if passkey.step_up_within.is_zero() {
                return Err(Error::internal(
                    "auth passkey step_up_within must be greater than zero",
                ));
            }
            if passkey.challenge_ttl.is_zero() {
                return Err(Error::internal(
                    "auth passkey challenge_ttl must be greater than zero",
                ));
            }
        }
        #[cfg(feature = "oauth")]
        {
            let redirect = format!("{}{}", self.base_url, self.path("/oauth/google/callback"));
            if let Some(google) = self.google.as_mut() {
                if google.redirect_url.is_empty() {
                    google.redirect_url = redirect;
                }
                if google.client_id.trim().is_empty() || google.client_secret.trim().is_empty() {
                    return Err(Error::internal(
                        "auth google client_id and client_secret are required",
                    ));
                }
            }
            let oauth_callback_base = format!("{}{}/oauth/", self.base_url, self.path_prefix);
            for (name, client) in [
                ("github", self.github.as_mut()),
                ("microsoft", self.microsoft.as_mut()),
            ] {
                if let Some(client) = client {
                    if client.redirect_url.is_empty() {
                        client.redirect_url = format!("{oauth_callback_base}{name}/callback");
                    }
                    if client.client_id.trim().is_empty() || client.client_secret.trim().is_empty()
                    {
                        return Err(Error::internal(format!(
                            "auth {name} client_id and client_secret are required"
                        )));
                    }
                }
            }
        }
        Ok(self)
    }

    /// The absolute URL for a path inside the auth router.
    ///
    /// ```
    /// # use iron::auth::AuthConfig;
    /// let config = AuthConfig::default();
    /// assert_eq!(config.url("/login"), "http://localhost:3000/auth/login");
    /// ```
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, self.path(path))
    }

    /// The public path for a link in a page.
    ///
    /// ```
    /// # use iron::auth::AuthConfig;
    /// assert_eq!(AuthConfig::default().path("/login"), "/auth/login");
    /// ```
    pub fn path(&self, path: &str) -> String {
        format!("{}/{}", self.path_prefix, path.trim_start_matches('/'))
    }

    /// Whether the optional Google one-click flow is configured.
    pub fn google_enabled(&self) -> bool {
        #[cfg(feature = "oauth")]
        {
            self.modules.omniauthable && self.google.is_some()
        }
        #[cfg(not(feature = "oauth"))]
        {
            false
        }
    }

    /// Whether GitHub one-click sign-in is configured and enabled.
    pub fn github_enabled(&self) -> bool {
        #[cfg(feature = "oauth")]
        {
            self.modules.omniauthable && self.github.is_some()
        }
        #[cfg(not(feature = "oauth"))]
        {
            false
        }
    }

    /// Whether Microsoft one-click sign-in is configured and enabled.
    pub fn microsoft_enabled(&self) -> bool {
        #[cfg(feature = "oauth")]
        {
            self.modules.omniauthable && self.microsoft.is_some()
        }
        #[cfg(not(feature = "oauth"))]
        {
            false
        }
    }

    /// Whether passkey routes and pages are configured and enabled.
    pub fn passkeys_enabled(&self) -> bool {
        self.modules.passkeys && self.passkey_enabled()
    }

    #[cfg(feature = "passkey")]
    fn passkey_enabled(&self) -> bool {
        self.passkey.is_some()
    }

    #[cfg(not(feature = "passkey"))]
    fn passkey_enabled(&self) -> bool {
        false
    }

    /// How recently the account must have authenticated before changing
    /// passkeys. Without the `passkey` feature this is the default five
    /// minutes because no passkey route is mounted.
    pub(crate) fn passkey_step_up_within(&self) -> Duration {
        #[cfg(feature = "passkey")]
        {
            self.passkey
                .as_ref()
                .map(|settings| settings.step_up_within)
                .unwrap_or_else(|| Duration::from_secs(5 * 60))
        }
        #[cfg(not(feature = "passkey"))]
        {
            Duration::from_secs(5 * 60)
        }
    }

    /// Configured OAuth providers in stable order.
    pub fn enabled_oauth_providers(&self) -> Vec<iron_auth_core::OAuthProvider> {
        let mut providers = Vec::new();
        if self.google_enabled() {
            providers.push(iron_auth_core::OAuthProvider::Google);
        }
        if self.github_enabled() {
            providers.push(iron_auth_core::OAuthProvider::GitHub);
        }
        if self.microsoft_enabled() {
            providers.push(iron_auth_core::OAuthProvider::Microsoft);
        }
        providers
    }
}
