//! Everything an application normally needs, in one import.
//!
//! ```ignore
//! use iron::prelude::*;
//! ```

pub use crate::application::{AppServices, Application};
#[cfg(feature = "auth")]
pub use crate::auth::{
    Auth, AuthConfig, AuthError, AuthResult, Email, Mailer, MemoryMailer, PublicUser, RequireSignIn,
};
pub use crate::config::{Config, Environment};
pub use crate::controller::{
    AroundDecision, AroundFilter, Context, Controller, Filter, FilterSkip, Format,
};
pub use crate::cors::Cors;
pub use crate::error::{Error, Result};
pub use crate::flash::Flash;
pub use crate::http::{
    escape_html, HeaderMap, Method, Request, RequestBodyStream, Response, Status,
};
pub use crate::inflect;
pub use crate::multipart::MultipartForm;
pub use crate::orm::{
    active_record, Adapter, Change, Changes, Column, ColumnType, Database, Direction, Migration,
    Migrator, Model, NestedAttributes, Query, QueryBuilder, Reload, Schema, TableSchema, Tracked,
    Validation, Where, WhereOp,
};
pub use crate::params::{ParamValue, Params};
pub use crate::problem::Problem;
pub use crate::router::{Constraint, Route, RouteTable, Router};
pub use crate::session::{Session, SessionStore};
pub use crate::sse::SseEvent;
pub use crate::time;
pub use crate::view::i18n::{PluralRule, Translations};
pub use crate::view::{Assigns, ViewEngine};

/// Strong parameters with the object and field names written once.
pub use crate::{nested_params, strong_params};

/// Rails-style model calls: `ar!(Post.find_by(id: 1))`, `find_by!`,
/// `where_!`, `create!`, `update!`, `destroy!` and their siblings.
pub use crate::{
    all, ar, count, create, destroy, find, find_by, find_or_create_by, first, save, update, where_,
};

/// `#[controller]`, plus the trait it implements. `Model` (trait and derive)
/// comes from `crate::orm::Model` above.
pub use iron_derive::controller;

/// Async trait support for controller implementations.
pub use crate::async_trait;

/// `json!` and `Value`, so routes and controllers can build payloads inline.
pub use serde_json::{json, Value};
