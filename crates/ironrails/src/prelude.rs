//! Everything an application normally needs, in one import.
//!
//! ```ignore
//! use ironrails::prelude::*;
//! ```

pub use crate::application::Application;
pub use crate::config::{Config, Environment};
pub use crate::controller::{Context, Controller, Filter, Format};
pub use crate::error::{Error, Result};
pub use crate::flash::Flash;
pub use crate::http::{escape_html, HeaderMap, Method, Request, Response, Status};
pub use crate::inflect;
pub use crate::orm::{
    Adapter, Column, ColumnType, Database, Direction, Migration, Migrator, Model, Query,
    QueryBuilder, Schema, TableSchema, Validation, Where, WhereOp,
};
pub use crate::params::{ParamValue, Params};
pub use crate::router::{Route, RouteTable, Router};
pub use crate::session::{Session, SessionStore};
pub use crate::time;
pub use crate::view::{Assigns, ViewEngine};

/// `#[derive(Model)]`, plus the ORM traits it needs in scope.
pub use ironrails_derive::Model;

/// Async trait support for controller implementations.
pub use crate::async_trait;

/// `json!` and `Value`, so routes and controllers can build payloads inline.
pub use serde_json::{json, Value};
