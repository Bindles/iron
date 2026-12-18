//! Framework-neutral authentication for the iron-auth crates.
//!
//! This crate owns the auth rules, the neutral HTTP values and the two host
//! contracts:
//!
//! * [`AuthStore`] reads and writes users, one-time tokens, API tokens and TOTP
//!   rows.
//! * [`Session`] reads and writes the per-request session.
//!
//! It has no dependency on Axum, Actix-web, Poem, Rocket, iron, SQLx, SeaORM or
//! Diesel. An adapter can use the typed [`Principal`], [`Decision`] and
//! [`Challenge`] API for native extractors and guards, or translate a framework
//! request into [`RequestData`] and a framework response from [`Reply`] for the
//! full HTML flow. A store implements [`AuthStore`]. The host supplies the
//! session. Password hashing and verification run on tokio's
//! blocking pool with a bounded number in flight, so a slow Argon2 hash never
//! occupies an async worker or starts unbounded blocking threads. The service
//! needs a tokio runtime; every planned host provides one.
//!
//! The crate includes the models, contracts, schema data, neutral HTTP values,
//! a memory store and the full `Auth` service: registration, sessions, reset,
//! confirmation, unlock, magic links, TOTP, account editing, Google and hashed
//! API tokens with a request guard. The
//! Axum adapter lives in `iron-auth-axum`; the core-backed iron adapter is in
//! `iron`. See `AUTH_MULTI_FRAMEWORK.md` for the product map and
//! `AUTH_CRATES.md` for the core, Axum and iron design.

mod account;
mod api_token;
mod audit;
mod audit_query;
mod config;
mod decision;
mod error;
mod google;
mod http;
mod mail_templates;
mod mailer;
mod memory;
mod model;
mod oauth;
mod page;
mod page_templates;
mod passkey;
mod provider;
mod recovery;
mod registry;
mod schema;
mod service;
mod session;
pub mod session_envelope;
mod store;
mod time;
mod totp;
mod totp_service;

#[cfg(feature = "testing")]
pub mod testing;

pub use api_token::{bearer_token, RequestGuard};
pub use async_trait::async_trait;
pub use audit::{
    AuditError, AuditResult, AuditSink, AuthAuditEvent, MemoryAuditSink, NoopAuditSink,
};
pub use audit_query::{
    AuditCounters, AuditFilter, AuditQuery, DEFAULT_AUDIT_LIMIT, MAX_AUDIT_LIMIT,
};
pub use config::{
    is_valid_scope_name, normalize_locale, resolve_scope_fields, AuthConfig, AuthModules,
    CookieConfig, EmailFormat, EmailRuleError, EmailRules, TotpConfig, DEFAULT_SCOPE,
    DEFAULT_SESSION_COOKIE, MAX_SCOPE_NAME_LEN,
};
pub use decision::{
    AssuranceLevel, AuthContext, AuthenticationMethod, Authenticator, Authorizer, Challenge,
    ChallengeKind, Credential, Decision, Principal,
};
pub use error::AuthError;
pub use http::{Body, Cookie, Params, Reply, RequestData, SameSite, MAX_REQUEST_BODY};
pub use iron_i18n::Translations as MailTranslations;
pub use mailer::{Email, Mailer, MailerError, MemoryMailer, NoopMailer};
pub use memory::MemoryStore;
pub use model::{
    normalize_scopes, ApiToken, AuthToken, AuthUser, IssuedApiToken, Patch, PublicUser,
    TokenPurpose, Totp, UserPatch,
};
pub use oauth::{
    GoogleApi, GoogleOAuth, GoogleProfile, OAuthApi, OAuthClient, OAuthProfile, OAuthProvider,
};
pub use passkey::{PasskeyBackend, PasskeyChallenge, PasskeyFactorSummary, PasskeySummary};
pub use registry::AuthRegistry;
pub use schema::{table, Column, ColumnKind, Index, Table, SCHEMA};
pub use service::{Auth, AuthResult, Resumed, SignIn};

/// Render an auth page override from `AuthConfig::views_dir`, if present.
///
/// This is the same lookup the built-in pages use. Hosts that render their own
/// copy of a built-in page can call it before falling back to that copy.
#[doc(hidden)]
pub fn render_auth_page_override(
    config: &AuthConfig,
    page: &str,
    title: &str,
    content: &str,
    variables: &[(&str, &str)],
) -> Option<String> {
    page_templates::render_override(config, page, title, content, variables)
}
pub use session::{MemorySession, Session, SessionDirectory, SessionError, SessionSummary};
pub use session_envelope::{
    read as read_session_envelope, read_scope as read_scope_session,
    regenerate_preserving as regenerate_preserving_scopes, remove_scope as remove_scope_session,
    set_scope as set_scope_session, write as write_session_envelope, EnvelopeError, ScopeEnvelope,
    ScopeSession, SessionEnvelopeError, AUTH_ENVELOPE_KEY, AUTH_ENVELOPE_MAX_BYTES,
    AUTH_ENVELOPE_VERSION, LEGACY_CSRF_KEY, LEGACY_SESSION_VERSION_KEY, LEGACY_SIGNED_IN_AT_KEY,
    LEGACY_SIGNED_IN_KEYS, LEGACY_USER_ID_KEY,
};
pub use store::{AuthStore, StoreError, StoreResult};
pub use totp::totp_code;
