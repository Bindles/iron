//! Authentication policy for the neutral core.
//!
//! The core owns the defaults. A host may tighten them, but it does not get to
//! invent a different auth rule set. Mail delivery and the Google provider are
//! injected separately; this type holds the policy, including the optional
//! Google client credentials.

use std::borrow::Cow;
use std::time::Duration;

use crate::error::AuthError;
use crate::oauth::GoogleOAuth;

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
        Ok(self)
    }

    /// Whether Google one-click sign-in is configured.
    pub fn google_enabled(&self) -> bool {
        self.google.is_some()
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
