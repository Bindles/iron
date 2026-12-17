use std::time::Duration;

use crate::error::{Error, Result};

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
    /// The default scope keeps the existing tables, `/auth` routes and
    /// `_iron_auth_session` cookie. A named scope uses its own tables, cookie
    /// and `/<scope>/auth` route prefix.
    pub scope: String,
    /// The table prefix for this scope. Empty for the default `user` scope;
    /// a named scope derives `<scope>_` when this is empty.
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
        if !iron_auth_core::is_valid_scope_name(&self.scope) {
            return Err(Error::internal(format!(
                "auth scope `{}` is invalid: use lowercase letters, digits or `_` (1-{} bytes; `auth` and `__conformance` are reserved)",
                self.scope,
                iron_auth_core::MAX_SCOPE_NAME_LEN
            )));
        }
        if self.scope != iron_auth_core::DEFAULT_SCOPE {
            if self.path_prefix == "/auth" {
                self.path_prefix = format!("/{}/auth", self.scope);
            }
            if self.table_prefix.is_empty() {
                self.table_prefix = format!("{}_", self.scope);
            }
        }
        if !self.table_prefix.is_empty()
            && (self.table_prefix.len() > 64
                || !self
                    .table_prefix
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'))
        {
            return Err(Error::internal(format!(
                "auth table_prefix `{}` is invalid: use lowercase letters, digits or `_` (at most 64 bytes)",
                self.table_prefix
            )));
        }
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
            self.google.is_some()
        }
        #[cfg(not(feature = "oauth"))]
        {
            false
        }
    }
}
