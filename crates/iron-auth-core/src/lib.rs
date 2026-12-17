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
mod recovery;
mod schema;
mod service;
mod session;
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
pub use config::{normalize_locale, AuthConfig, CookieConfig, TotpConfig};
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
pub use oauth::{GoogleApi, GoogleOAuth, GoogleProfile};
pub use schema::{table, Column, ColumnKind, Index, Table, SCHEMA};
pub use service::{Auth, AuthResult, Resumed, SignIn};
pub use session::{MemorySession, Session, SessionDirectory, SessionError, SessionSummary};
pub use store::{AuthStore, StoreError, StoreResult};
pub use totp::totp_code;
