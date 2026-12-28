//! Devise-shaped authentication for iron and axum.
//!
//! Devise is the gem that turns Rails from a web framework into an application
//! framework: registration, password hashing, sessions, recovery,
//! confirmation, lockout, remember-me and tracking arrive together. This
//! module is that layer for iron. The router is ordinary axum, so it mounts in
//! an iron application, an axum service, or a hot-reloaded worker. In every
//! case the service is built with iron's `Database` and `SessionStore`; the
//! router is axum, but the storage and sessions are iron's.
//!
//! Account editing, TOTP and recovery codes are included: an account can change
//! its email and password, connect or disconnect Google, and add a second
//! factor that password, magic-link and Google sign-in all respect. Recovery
//! codes are one-use, and every code is stored as a digest.
//!
//! | Devise module | iron |
//! |---|---|
//! | `database_authenticatable` | [`Auth::sign_in`](crate::auth::Auth::sign_in) with Argon2id |
//! | `registerable` | [`Auth::register`](crate::auth::Auth::register) |
//! | `recoverable` | [`Auth::request_password_reset`](crate::auth::Auth::request_password_reset), [`Auth::admin_request_password_reset`](crate::auth::Auth::admin_request_password_reset), [`Auth::reset_password`](crate::auth::Auth::reset_password) |
//! | `rememberable` | [`SignIn::remember_token`](crate::auth::SignIn::remember_token), [`Auth::resume`](crate::auth::Auth::resume) |
//! | `trackable` | `sign_in_count`, current/last time and address |
//! | `validatable` | email uniqueness and password length |
//! | `confirmable` | [`Auth::confirm`](crate::auth::Auth::confirm), [`Auth::resend_confirmation`](crate::auth::Auth::resend_confirmation) |
//! | `lockable` | failed attempts, lockout, [`Auth::unlock`](crate::auth::Auth::unlock) |
//! | `timeoutable` | [`AuthConfig::timeout`](crate::auth::AuthConfig::timeout) |
//! | `omniauthable` | optional Google, GitHub and Microsoft OAuth flow (`oauth` feature) |
//! | `two_factor_authenticatable` | `begin_totp`, `confirm_totp`, `sign_in_totp`, recovery codes |
//! | passkeys (modern addition) | optional WebAuthn enroll, sign-in and step-up (`passkey` feature) |
//! | account editing | `change_email`, `change_password`, `delete_account`, `disconnect_google` |
//!
//! Hashed API tokens are a separate bearer credential for non-browser clients.
//! Issue one with [`Auth::issue_api_token`](crate::auth::Auth::issue_api_token),
//! authenticate with [`Auth::authenticate_api_token`](crate::auth::Auth::authenticate_api_token)
//! or the [`RequestGuard`](crate::auth::RequestGuard) seam, and revoke by id.
//! The raw token is shown once; only its digest is stored.
//!
//! The module also adds three things a modern auth layer is expected to have:
//! passwordless **magic links** ([`Auth::request_magic_link`](crate::auth::Auth::request_magic_link)), an account
//! page (`GET /account`) for email, password and second-factor changes, and a
//! JSON session endpoint (`GET /session`) that returns the current user and the
//! CSRF token. All one-time tokens are stored as SHA-256 digests in a single
//! `auth_tokens` table, so a database read cannot replay a reset, confirmation,
//! unlock, remember link or recovery code. TOTP lives in its own `auth_totp`
//! table, so the application's `users` table stays application-owned.
//!
//! ## Mounting it
//!
//! An iron application adds the migration and the router together with
//! [`Application::install_auth`](crate::Application::install_auth). An axum
//! service mounts [`Auth::router`](crate::auth::Auth::router), but it still
//! constructs `Auth` with iron's `Database` and `SessionStore`. See `AUTH.md`
//! for both and for what true standalone support would require.
//!
//! ## Standalone support
//!
//! This is not a standalone auth crate. A framework-agnostic version needs an
//! `AuthStore` interface, a `Session` interface, a neutral HTTP adapter,
//! host-owned migrations and tests that do not link iron. `AUTH.md` explains
//! each one.
//!
//! The HTML pages are deliberately self-contained: no application view, no
//! asset pipeline, no JavaScript. A JSON client gets the same operations and
//! the same cookies by sending `Accept: application/json`.
//!
//! ## The important defaults
//!
//! * Argon2id, 15-character minimum, no composition rules (NIST 800-63B).
//! * Session ids regenerate on sign-in, preventing session fixation.
//! * Credential failures are deliberately indistinguishable from unknown
//!   accounts, and reset/confirmation/unlock requests always answer the same
//!   way.
//! * Reset, confirmation, unlock and magic links are single-use, expiring and
//!   hashed at rest.
//! * A password change increments `session_version` and revokes remember
//!   tokens, so old sessions and old browsers stop working.
//! * A per-account and per-IP cool-down sits in front of password and
//!   magic-link attempts.
//! * TOTP challenges expire, limit attempts, and re-check the account version
//!   before a session is created. Recovery codes are single-use digests.
//!
//! ## What is not here
//!
//! There is no discoverable username-less passkey flow, no generic OpenID
//! Connect provider beyond the built-in OAuth seam and no administrator UI.
//! WebAuthn passkeys are optional behind the `passkey` feature and use the
//! separate `iron-auth-passkey` crate with a pluggable credential store. OAuth
//! sign-in is optional behind the `oauth` feature. TOTP covers one
//! authenticator factor and recovery codes; SMS and push are not part of it.
//! The [`Auth`](crate::auth::Auth) service and
//! [`PublicUser`](crate::auth::PublicUser) are public, so an application can build on
//! them without changing this module.

mod audit;
mod config;
mod error;
mod guard;
mod http;
mod mailer;
mod migration;
#[cfg(feature = "oauth")]
mod oauth;
#[cfg(all(test, feature = "oauth"))]
mod page;
#[cfg(feature = "passkey")]
mod passkey;
mod require_sign_in;
mod service;
mod store;
#[cfg(test)]
mod tests;
mod token;
mod totp;
mod user;

pub use iron_auth_core::{
    ApiToken, AuditError, AuditResult, AuditSink, AuthAuditEvent, IssuedApiToken, MemoryAuditSink,
    NoopAuditSink,
};

pub use audit::IronAuditSink;

#[cfg(feature = "passkey")]
pub use config::PasskeySettings;
pub use config::{AuthConfig, TotpConfig};
pub use error::AuthError;
pub use guard::{bearer_token, RequestGuard};
pub use http::router;
pub use iron_auth_core::{
    AuthModules, EmailFormat, EmailRuleError, EmailRules, PasskeyBackend, PasskeyChallenge,
    PasskeyFactorSummary, PasskeySummary,
};
#[cfg(feature = "passkey")]
pub use iron_auth_passkey::{
    MemoryPasskeyStore, PasskeyConfig, PasskeyError, PasskeyRecord, PasskeyService, PasskeyStore,
    PasskeyUser,
};
pub use mailer::{Email, Mailer, MemoryMailer, NoopMailer};
pub use migration::{migration, migrations, scoped_migrations};
#[cfg(feature = "oauth")]
pub use oauth::{
    GitHubOAuth, GoogleApi, GoogleOAuth, GoogleProfile, MicrosoftOAuth, OAuthApi, OAuthClient,
    OAuthProfile, OAuthProvider,
};
pub use require_sign_in::{AuthScope, RequireSignIn};
pub use service::{Auth, AuthResult, Resumed, SignIn};
pub use store::IronStore;
pub use totp::totp_code;
pub use user::PublicUser;
