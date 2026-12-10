//! Framework-neutral authentication for the iron-auth crates.
//!
//! This crate owns the auth rules, the neutral HTTP values and the two host
//! contracts:
//!
//! * [`AuthStore`] reads and writes users, one-time tokens and TOTP rows.
//! * [`Session`] reads and writes the per-request session.
//!
//! It has no dependency on Axum, Actix-web, Poem, Rocket, iron, SQLx, SeaORM or
//! Diesel. An adapter translates a framework request into [`RequestData`] and
//! a framework response from [`Reply`]. A store implements [`AuthStore`]. The
//! host supplies the session.
//!
//! This is the first slice: models, contracts, schema data, neutral HTTP values
//! and a memory store. The service and the adapters are next. See
//! `AUTH_MULTI_FRAMEWORK.md` for the product map and `AUTH_CRATES.md` for the
//! core, Axum and iron design.

mod http;
mod memory;
mod model;
mod schema;
mod session;
mod store;

pub use http::{Body, Cookie, Params, Reply, RequestData, SameSite};
pub use memory::MemoryStore;
pub use model::{AuthToken, AuthUser, Patch, PublicUser, TokenPurpose, Totp, UserPatch};
pub use schema::{table, Column, ColumnKind, Index, Table, SCHEMA};
pub use session::{MemorySession, Session, SessionError};
pub use store::{AuthStore, StoreError, StoreResult};
