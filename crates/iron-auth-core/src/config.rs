//! Authentication policy for the neutral core.
//!
//! The core owns the defaults. A host may tighten them, but it does not get to
//! invent a different auth rule set. Mail delivery and the Google provider are
//! injected separately; this type holds the policy, including the optional
//! Google client credentials.

use std::borrow::Cow;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::AuthError;
use crate::model::AuthUser;
use crate::oauth::{GoogleOAuth, OAuthClient, OAuthProvider};

/// The default auth scope name.
pub const DEFAULT_SCOPE: &str = "user";
/// The maximum auth scope name length in bytes.
pub const MAX_SCOPE_NAME_LEN: usize = 32;
/// The default session cookie name.
pub const DEFAULT_SESSION_COOKIE: &str = "_iron_auth_session";

/// Whether `scope` is a valid auth scope slug.
///
/// A scope name is lowercase ASCII letters, digits and `_`, at most 32 bytes.
/// `auth` and `__conformance` are reserved. The default scope is [`DEFAULT_SCOPE`].
pub fn is_valid_scope_name(scope: &str) -> bool {
    !scope.is_empty()
        && scope.len() <= MAX_SCOPE_NAME_LEN
        && scope != "auth"
        && scope != "__conformance"
        && scope
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

pub(crate) fn validate_scope_name(scope: &str) -> Result<(), AuthError> {
    if is_valid_scope_name(scope) {
        Ok(())
    } else {
        Err(AuthError::internal(format!(
            "auth scope `{scope}` is invalid: use lowercase letters, digits or `_` (1-{MAX_SCOPE_NAME_LEN} bytes; `auth` and `__conformance` are reserved)"
        )))
    }
}

fn validate_table_prefix(prefix: &str) -> Result<(), AuthError> {
    if prefix.is_empty() {
        return Ok(());
    }
    if prefix.len() > 64
        || !prefix
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(AuthError::internal(format!(
            "auth table_prefix `{prefix}` is invalid: use lowercase letters, digits or `_` (at most 64 bytes)"
        )));
    }
    Ok(())
}

/// Validate one scope and fill its default route prefix and table prefix.
///
/// The default `user` scope keeps `path_prefix` and an empty `table_prefix`.
/// A named scope derives `/<scope>/auth` when `path_prefix` is `/auth` and
/// `<scope>_` when `table_prefix` is empty. Hosts should call this helper
/// instead of copying the scope rules.
pub fn resolve_scope_fields(
    scope: &str,
    path_prefix: &str,
    table_prefix: &str,
) -> Result<(String, String), AuthError> {
    validate_scope_name(scope)?;
    let mut path_prefix = path_prefix.to_string();
    let mut table_prefix = table_prefix.to_string();
    if scope != DEFAULT_SCOPE {
        if path_prefix == "/auth" {
            path_prefix = format!("/{scope}/auth");
        }
        if table_prefix.is_empty() {
            table_prefix = format!("{scope}_");
        }
    }
    validate_table_prefix(&table_prefix)?;
    Ok((path_prefix, table_prefix))
}

/// Which Devise-shaped modules a scope enables.
///
/// Every module defaults to on, so existing configurations behave the same.
/// A scope can turn modules off independently; for example an admin scope may
/// keep password sign-in and two-factor authentication while hiding public
/// registration and password recovery. A disabled module answers its routes
/// as not found and removes its links from the built-in pages.
///
/// The field names match the Devise module names plus iron's modern
/// additions (`magic_link` and `api_tokens`). `confirmable` also turns off
/// [`AuthConfig::confirmable`] when it is cleared, and `lockable` turns off
/// lockout enforcement and unlock routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AuthModules {
    /// Password sign-in (`database_authenticatable`).
    pub database_authenticatable: bool,
    /// Public registration, account editing, email/password changes and
    /// account deletion (`registerable`).
    pub registerable: bool,
    /// Password reset mail and reset form (`recoverable`).
    pub recoverable: bool,
    /// Remember-me cookies and token resume (`rememberable`).
    pub rememberable: bool,
    /// Sign-in count and current/last sign-in time and IP (`trackable`).
    pub trackable: bool,
    /// Email format validation (`validatable`); presence rules live in
    /// [`EmailRules`].
    pub validatable: bool,
    /// Email confirmation (`confirmable`).
    pub confirmable: bool,
    /// Failed-attempt lockout and unlock links (`lockable`).
    pub lockable: bool,
    /// Absolute session lifetime (`timeoutable`).
    pub timeoutable: bool,
    /// One-click OAuth providers (`omniauthable`).
    pub omniauthable: bool,
    /// Email magic-link sign-in (modern addition).
    pub magic_link: bool,
    /// Authenticator-app two-factor authentication and recovery codes
    /// (`two_factor_authenticatable`).
    pub two_factor_authenticatable: bool,
    /// Hashed API-token management routes (modern addition).
    pub api_tokens: bool,
    /// WebAuthn passkey enrollment, sign-in and step-up routes (modern addition).
    pub passkeys: bool,
}

impl AuthModules {
    /// Every module enabled. This is the default.
    pub const fn all() -> Self {
        AuthModules {
            database_authenticatable: true,
            registerable: true,
            recoverable: true,
            rememberable: true,
            trackable: true,
            validatable: true,
            confirmable: true,
            lockable: true,
            timeoutable: true,
            omniauthable: true,
            magic_link: true,
            two_factor_authenticatable: true,
            api_tokens: true,
            passkeys: true,
        }
    }

    /// No optional module enabled. Sign-in, session and account inspection
    /// routes remain available; every module route answers not found.
    pub const fn none() -> Self {
        AuthModules {
            database_authenticatable: false,
            registerable: false,
            recoverable: false,
            rememberable: false,
            trackable: false,
            validatable: false,
            confirmable: false,
            lockable: false,
            timeoutable: false,
            omniauthable: false,
            magic_link: false,
            two_factor_authenticatable: false,
            api_tokens: false,
            passkeys: false,
        }
    }

    /// Turn one named module on or off. The names are the field names.
    ///
    /// ```
    /// # use iron_auth_core::AuthModules;
    /// let modules = AuthModules::all().set("registerable", false);
    /// assert!(!modules.registerable);
    /// ```
    pub fn set(mut self, module: &str, enabled: bool) -> Self {
        match module {
            "database_authenticatable" => self.database_authenticatable = enabled,
            "registerable" => self.registerable = enabled,
            "recoverable" => self.recoverable = enabled,
            "rememberable" => self.rememberable = enabled,
            "trackable" => self.trackable = enabled,
            "validatable" => self.validatable = enabled,
            "confirmable" => self.confirmable = enabled,
            "lockable" => self.lockable = enabled,
            "timeoutable" => self.timeoutable = enabled,
            "omniauthable" => self.omniauthable = enabled,
            "magic_link" => self.magic_link = enabled,
            "two_factor_authenticatable" => self.two_factor_authenticatable = enabled,
            "api_tokens" => self.api_tokens = enabled,
            "passkeys" => self.passkeys = enabled,
            _ => {}
        }
        self
    }
}

impl Default for AuthModules {
    fn default() -> Self {
        AuthModules::all()
    }
}

/// How an email address's format is checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailFormat {
    /// The built-in conservative shape: one `@`, a dot in the domain and no
    /// whitespace (at most 254 bytes).
    Standard,
    /// A simple anchored glob over the normalized email. `*` matches any run
    /// of characters and `?` matches one character, for example
    /// `*@example.com` or `*@*.example.com`.
    Pattern(String),
    /// Do not check the shape; a non-empty address is accepted as-is.
    Any,
}

/// Why an email address failed the configured rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailRuleError {
    /// The address is empty and presence is required.
    Blank,
    /// The address does not match the configured format.
    InvalidFormat,
}

/// Configurable email presence and format rules.
///
/// The defaults keep the original behavior: presence is required and the
/// built-in shape check is used. Rules apply to registration, email changes
/// and emails returned by a provider. They are configuration, not validation
/// of the sign-in lookup: sign-in still gives the same generic failure for an
/// unknown address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmailRules {
    /// Reject an empty address. Default `true`.
    pub require_presence: bool,
    /// Format rule. Default [`EmailFormat::Standard`].
    pub format: EmailFormat,
}

impl EmailRules {
    /// The default rules: presence required and the standard shape.
    pub fn standard() -> Self {
        Self::default()
    }

    /// Require a glob-match against the normalized address.
    pub fn pattern(pattern: impl Into<String>) -> Self {
        EmailRules {
            require_presence: true,
            format: EmailFormat::Pattern(pattern.into()),
        }
    }

    /// Allow any non-empty address without a shape check.
    pub fn any() -> Self {
        EmailRules {
            require_presence: true,
            format: EmailFormat::Any,
        }
    }

    /// Allow an empty address when no format check rejects it.
    pub fn allow_blank(mut self) -> Self {
        self.require_presence = false;
        self
    }

    /// Check the configuration itself. Called from `AuthConfig::normalized`.
    pub fn validate_config(&self) -> Result<(), AuthError> {
        if let EmailFormat::Pattern(pattern) = &self.format {
            if pattern.is_empty() {
                return Err(AuthError::internal(
                    "auth email format pattern must not be empty",
                ));
            }
            if pattern.len() > 254 {
                return Err(AuthError::internal(
                    "auth email format pattern must be at most 254 bytes",
                ));
            }
        }
        Ok(())
    }

    /// Check one normalized address against these rules.
    pub fn validate(&self, email: &str) -> Result<(), EmailRuleError> {
        if email.is_empty() {
            return if self.require_presence {
                Err(EmailRuleError::Blank)
            } else {
                Ok(())
            };
        }
        let valid = match &self.format {
            EmailFormat::Standard => AuthUser::valid_email(email),
            EmailFormat::Any => email.len() <= 254,
            EmailFormat::Pattern(pattern) => email.len() <= 254 && glob_match(pattern, email),
        };
        if valid {
            Ok(())
        } else {
            Err(EmailRuleError::InvalidFormat)
        }
    }
}

impl Default for EmailRules {
    fn default() -> Self {
        EmailRules {
            require_presence: true,
            format: EmailFormat::Standard,
        }
    }
}

/// Match an anchored `*`/`?` glob. Used by [`EmailFormat::Pattern`].
fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut matched = 0usize;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            matched = t;
            p += 1;
        } else if let Some(star_at) = star {
            p = star_at + 1;
            matched += 1;
            t = matched;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// How authentication behaves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthConfig {
    /// The auth scope name. Defaults to [`DEFAULT_SCOPE`] (`user`).
    ///
    /// A named scope uses its own tables, cookie names and route prefix. The
    /// default `user` scope keeps the current tables, `/auth` routes and
    /// `_iron_auth_session` cookie.
    pub scope: String,
    /// The table prefix for this scope.
    ///
    /// Empty for the default `user` scope. A named scope derives `<scope>_`
    /// when this is empty; callers may supply another prefix of lowercase
    /// ASCII letters, digits and `_`.
    pub table_prefix: String,
    /// The name shown in pages.
    pub app_name: String,
    /// The language for auth mail: a language subtag such as `en` or `pl`.
    ///
    /// The built-in catalogs cover English and Polish; another locale falls
    /// back to English unless the application supplies a catalog for it with
    /// [`Auth::with_mail_translations`](crate::Auth::with_mail_translations).
    /// Empty means `en`.
    pub locale: String,
    /// The absolute origin used for links, without a trailing slash.
    pub base_url: String,
    /// Where the auth routes live, with a leading slash and no trailing slash.
    pub path_prefix: String,
    /// Optional directory of HTML overrides for the built-in auth pages.
    ///
    /// A file named `<page>.html` (for example `login.html`) is rendered
    /// before the built-in page; a missing file keeps the built-in page.
    /// `None` uses the built-in pages only. The app facade fills this from
    /// `Config::views_path` (`views/auth` for the default scope and
    /// `views/auth/<scope>` for a named scope) when it is `None`.
    pub views_dir: Option<PathBuf>,
    /// Which auth modules this scope enables. Defaults to all modules.
    pub modules: AuthModules,
    /// Presence and format rules for email addresses. Defaults to the
    /// built-in conservative rules.
    pub email_rules: EmailRules,
    /// Require a confirmed email before sign-in.
    ///
    /// When true, registration sends a confirmation link and blocks sign-in
    /// until the address is confirmed.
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
    pub secure_cookies: bool,
    /// Verify the CSRF token on state-changing requests.
    pub protect_from_forgery: bool,
    /// Sign the user in after a successful password reset.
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
    /// Authenticator-app settings.
    pub totp: TotpConfig,
    /// Google one-click settings, or `None` to disable the provider.
    pub google: Option<GoogleOAuth>,
    /// GitHub one-click settings, or `None` to disable the provider.
    pub github: Option<OAuthClient>,
    /// Microsoft one-click settings, or `None` to disable the provider.
    pub microsoft: Option<OAuthClient>,
    /// Whether a host passkey backend is configured for this scope.
    ///
    /// A host sets this when it registers a [`crate::PasskeyBackend`]. Routes
    /// and pages are still gated by [`AuthModules::passkeys`].
    pub passkey_enabled: bool,
    /// How recently the account must have authenticated before enrolling or
    /// removing a passkey.
    pub passkey_step_up_within: Duration,
}

/// Authenticator-app settings.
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
    /// One-time recovery codes generated at enrollment.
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

impl Default for AuthConfig {
    fn default() -> Self {
        AuthConfig {
            scope: DEFAULT_SCOPE.to_string(),
            table_prefix: String::new(),
            app_name: "iron".to_string(),
            locale: "en".to_string(),
            base_url: "http://localhost:3000".to_string(),
            path_prefix: "/auth".to_string(),
            views_dir: None,
            modules: AuthModules::default(),
            email_rules: EmailRules::default(),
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
            google: None,
            github: None,
            microsoft: None,
            passkey_enabled: false,
            passkey_step_up_within: Duration::from_secs(5 * 60),
        }
    }
}

/// Normalize a mail locale to its lowercase language subtag, or `en` when it
/// is empty.
///
/// `pl-PL` and `pl_PL` both become `pl`.
pub fn normalize_locale(locale: &str) -> String {
    normalize_locale_cow(locale).into_owned()
}

/// Normalize a locale without allocating when the language is already lowercase.
pub(crate) fn normalize_locale_cow(locale: &str) -> Cow<'_, str> {
    let language = locale.trim().split(['-', '_']).next().unwrap_or("");
    if language.is_empty() {
        return Cow::Borrowed("en");
    }
    if language.bytes().all(|byte| !byte.is_ascii_uppercase()) {
        Cow::Borrowed(language)
    } else {
        Cow::Owned(language.to_ascii_lowercase())
    }
}

impl AuthConfig {
    /// Build the default policy for one scope.
    ///
    /// `user` keeps the default `/auth` route prefix, empty table prefix and
    /// default cookie. A named scope, such as `admin`, defaults to
    /// `/admin/auth`, table prefix `admin_` and a caller should pair it with
    /// [`CookieConfig::for_scope`].
    pub fn for_scope(scope: impl Into<String>) -> Result<AuthConfig, AuthError> {
        let scope = scope.into();
        validate_scope_name(&scope)?;
        AuthConfig {
            scope,
            ..AuthConfig::default()
        }
        .normalized()
    }

    /// Validate the URL and path fields and fill the derived TOTP issuer.
    pub fn normalized(mut self) -> Result<AuthConfig, AuthError> {
        let (path_prefix, table_prefix) =
            resolve_scope_fields(&self.scope, &self.path_prefix, &self.table_prefix)?;
        self.path_prefix = path_prefix;
        self.table_prefix = table_prefix;
        self.locale = normalize_locale(&self.locale);
        self.email_rules.validate_config()?;
        if self.passkey_step_up_within.is_zero() {
            self.passkey_step_up_within = Duration::from_secs(5 * 60);
        }
        if !self.modules.confirmable {
            self.confirmable = false;
        }
        while self.base_url.ends_with('/') {
            self.base_url.pop();
        }
        if self.base_url.is_empty() {
            return Err(AuthError::internal("auth base_url must not be empty"));
        }
        if !self.base_url.starts_with("http://") && !self.base_url.starts_with("https://") {
            return Err(AuthError::internal(
                "auth base_url must start with http:// or https://",
            ));
        }
        if !self.path_prefix.starts_with('/') || self.path_prefix == "/" {
            return Err(AuthError::internal(
                "auth path_prefix must start with / and must not be /",
            ));
        }
        if self.path_prefix.ends_with('/') {
            return Err(AuthError::internal("auth path_prefix must not end with /"));
        }
        if self.minimum_password_length == 0
            || self.minimum_password_length > self.maximum_password_length
        {
            return Err(AuthError::internal(
                "auth password length range must be positive and ordered",
            ));
        }
        if self.maximum_attempts == 0 {
            return Err(AuthError::internal(
                "auth maximum_attempts must be greater than zero",
            ));
        }
        if self.throttle_attempts == 0 {
            return Err(AuthError::internal(
                "auth throttle_attempts must be greater than zero",
            ));
        }
        if self.totp.issuer.trim().is_empty() {
            self.totp.issuer = self.app_name.clone();
        }
        if self.totp.period < Duration::from_secs(1)
            || self.totp.period > Duration::from_secs(10 * 60)
            || !(6..=8).contains(&self.totp.digits)
            || self.totp.recovery_codes > 32
        {
            return Err(AuthError::internal("auth TOTP settings are out of range"));
        }
        if self.after_sign_in_path.is_empty() {
            self.after_sign_in_path = "/".to_string();
        }
        if self.after_sign_out_path == "/auth/login" && self.path_prefix != "/auth" {
            self.after_sign_out_path = self.path("/login");
        }
        if let Some(mut google) = self.google.take() {
            if google.client_id.trim().is_empty() || google.client_secret.trim().is_empty() {
                return Err(AuthError::internal(
                    "auth google needs a client id and client secret",
                ));
            }
            if google.redirect_url.trim().is_empty() {
                google.redirect_url = self.url("/oauth/google/callback");
            }
            self.google = Some(google);
        }
        for (provider, client) in [
            (OAuthProvider::GitHub, self.github.take()),
            (OAuthProvider::Microsoft, self.microsoft.take()),
        ] {
            if let Some(mut client) = client {
                if client.client_id.trim().is_empty() || client.client_secret.trim().is_empty() {
                    return Err(AuthError::internal(format!(
                        "auth {} needs a client id and client secret",
                        provider.as_str()
                    )));
                }
                if client.redirect_url.trim().is_empty() {
                    client.redirect_url =
                        self.url(&format!("/oauth/{}/callback", provider.as_str()));
                }
                match provider {
                    OAuthProvider::GitHub => self.github = Some(client),
                    OAuthProvider::Microsoft => self.microsoft = Some(client),
                    OAuthProvider::Google => {}
                }
            }
        }
        Ok(self)
    }

    /// Whether passkey routes and pages are configured and enabled by the
    /// scope's modules.
    pub fn passkeys_enabled(&self) -> bool {
        self.passkey_enabled && self.modules.passkeys
    }

    /// Whether Google one-click sign-in is configured and enabled by the
    /// scope's modules.
    pub fn google_enabled(&self) -> bool {
        self.modules.omniauthable && self.google.is_some()
    }

    /// Whether GitHub one-click sign-in is configured and enabled by the
    /// scope's modules.
    pub fn github_enabled(&self) -> bool {
        self.modules.omniauthable && self.github.is_some()
    }

    /// Whether Microsoft one-click sign-in is configured and enabled by the
    /// scope's modules.
    pub fn microsoft_enabled(&self) -> bool {
        self.modules.omniauthable && self.microsoft.is_some()
    }

    /// Whether a provider is configured and enabled by the modules.
    pub fn oauth_enabled(&self, provider: OAuthProvider) -> bool {
        self.modules.omniauthable && self.oauth_client(provider).is_some()
    }

    /// Configured providers in stable order, filtered by the modules.
    pub fn enabled_oauth_providers(&self) -> Vec<OAuthProvider> {
        if !self.modules.omniauthable {
            return Vec::new();
        }
        OAuthProvider::ALL
            .into_iter()
            .filter(|provider| self.oauth_client(*provider).is_some())
            .collect()
    }

    /// The normalized client id and callback URL for a configured provider.
    pub(crate) fn oauth_client(&self, provider: OAuthProvider) -> Option<(String, String)> {
        match provider {
            OAuthProvider::Google => self
                .google
                .as_ref()
                .map(|google| (google.client_id.clone(), google.redirect_url.clone())),
            OAuthProvider::GitHub => self
                .github
                .as_ref()
                .map(|client| (client.client_id.clone(), client.redirect_url.clone())),
            OAuthProvider::Microsoft => self
                .microsoft
                .as_ref()
                .map(|client| (client.client_id.clone(), client.redirect_url.clone())),
        }
    }

    /// Check one normalized email against the configured rules and modules.
    ///
    /// Presence follows [`EmailRules::require_presence`]. The format rule runs
    /// only when the `validatable` module is enabled. The default config keeps
    /// the original presence and shape checks.
    pub fn validate_email(&self, email: &str) -> Result<(), EmailRuleError> {
        if email.is_empty() {
            return if self.email_rules.require_presence {
                Err(EmailRuleError::Blank)
            } else {
                Ok(())
            };
        }
        if !self.modules.validatable {
            return Ok(());
        }
        self.email_rules.validate(email)
    }

    /// The public path for a link in a page.
    pub fn path(&self, path: &str) -> String {
        format!("{}/{}", self.path_prefix, path.trim_start_matches('/'))
    }

    /// The absolute URL for a path inside the auth router.
    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, self.path(path))
    }
}

/// Cookie settings that are not auth policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieConfig {
    /// The host session cookie name. The remember cookie is derived from it.
    pub session_name: String,
}

impl CookieConfig {
    /// The default cookie settings for one scope.
    ///
    /// The default `user` scope uses `_iron_auth_session`; a named scope uses
    /// `_iron_auth_<scope>_session`.
    pub fn for_scope(scope: &str) -> Result<CookieConfig, AuthError> {
        validate_scope_name(scope)?;
        let session_name = if scope == DEFAULT_SCOPE {
            DEFAULT_SESSION_COOKIE.to_string()
        } else {
            format!("_iron_auth_{scope}_session")
        };
        Ok(CookieConfig { session_name })
    }

    /// The derived remember cookie name (`<session_name>_remember`).
    pub fn remember_name(&self) -> String {
        format!("{}_remember", self.session_name)
    }

    pub(crate) fn validate(&self) -> Result<(), AuthError> {
        if self.session_name.trim().is_empty() {
            return Err(AuthError::internal(
                "auth cookie session_name must not be empty",
            ));
        }
        Ok(())
    }
}

impl Default for CookieConfig {
    fn default() -> Self {
        CookieConfig {
            session_name: DEFAULT_SESSION_COOKIE.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_scope_keeps_existing_config_and_cookie_names() {
        let config = AuthConfig::default();
        assert_eq!(config.scope, "user");
        assert_eq!(config.table_prefix, "");
        assert_eq!(config.path_prefix, "/auth");
        assert_eq!(config.after_sign_out_path, "/auth/login");
        let normalized = config.clone().normalized().unwrap();
        assert_eq!(normalized.scope, "user");
        assert_eq!(normalized.table_prefix, "");
        assert_eq!(normalized.path_prefix, "/auth");
        assert_eq!(normalized.after_sign_out_path, "/auth/login");
        assert_eq!(normalized.totp.issuer, "iron");
        assert_eq!(AuthConfig::for_scope("user").unwrap(), normalized);
        let cookies = CookieConfig::default();
        assert_eq!(cookies.session_name, "_iron_auth_session");
        assert_eq!(cookies.remember_name(), "_iron_auth_session_remember");
        assert_eq!(CookieConfig::for_scope("user").unwrap(), cookies);
    }

    #[test]
    fn named_scope_derives_table_prefix_route_prefix_and_cookie_names() {
        let config = AuthConfig::for_scope("admin").unwrap();
        assert_eq!(config.scope, "admin");
        assert_eq!(config.table_prefix, "admin_");
        assert_eq!(config.path_prefix, "/admin/auth");
        assert_eq!(config.after_sign_out_path, "/admin/auth/login");
        assert_eq!(config.path("/login"), "/admin/auth/login");
        let cookies = CookieConfig::for_scope("admin").unwrap();
        assert_eq!(cookies.session_name, "_iron_auth_admin_session");
        assert_eq!(cookies.remember_name(), "_iron_auth_admin_session_remember");
    }

    #[test]
    fn named_scope_keeps_explicit_prefixes() {
        let config = AuthConfig {
            scope: "admin".to_string(),
            table_prefix: "adm_".to_string(),
            path_prefix: "/staff".to_string(),
            ..AuthConfig::default()
        }
        .normalized()
        .unwrap();
        assert_eq!(config.table_prefix, "adm_");
        assert_eq!(config.path_prefix, "/staff");
        assert_eq!(config.after_sign_out_path, "/staff/login");
    }

    #[test]
    fn scope_names_follow_the_slug_rule() {
        for valid in ["user", "admin", "staff_2", "a", &"a".repeat(32)] {
            assert!(is_valid_scope_name(valid), "{valid}");
            assert!(AuthConfig::for_scope(valid).is_ok(), "{valid}");
        }
        let too_long = "a".repeat(33);
        for invalid in [
            "",
            "Admin",
            "admin-x",
            "admin.x",
            "auth",
            "__conformance",
            too_long.as_str(),
        ] {
            assert!(!is_valid_scope_name(invalid), "{invalid}");
            assert!(AuthConfig::for_scope(invalid).is_err(), "{invalid}");
            assert!(CookieConfig::for_scope(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn invalid_table_prefix_is_rejected() {
        for prefix in ["Admin_", "admin-", "admin.", &"a".repeat(65)] {
            let config = AuthConfig {
                scope: "admin".to_string(),
                table_prefix: prefix.to_string(),
                ..AuthConfig::default()
            };
            assert!(config.normalized().is_err(), "{prefix}");
        }
    }

    #[test]
    fn empty_cookie_name_is_rejected_by_the_service() {
        let result = crate::Auth::new(
            std::sync::Arc::new(crate::MemoryStore::new()),
            AuthConfig::default(),
            CookieConfig {
                session_name: "  ".to_string(),
            },
        );
        assert!(result.is_err());
    }
}
