//! The names a standalone ORM user normally needs.
//!
//! ```rust
//! use iron_orm::prelude::*;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Debug, Clone, Default, Serialize, Deserialize, iron_orm::Model)]
//! #[model(crate = "iron_orm")]
//! struct Post {
//!     id: Option<i64>,
//!     title: String,
//! }
//!
//! let db = Database::memory();
//! let query = Post::query(&db);
//! assert_eq!(Post::table_name(), "posts");
//! # let _ = query;
//! ```

pub use crate::adapter::{
    Adapter, Aggregate, Column, ColumnType, Direction, FieldMeta, Index, Join, Order, Query,
    TableSchema, Where, WhereOp,
};
pub use crate::database::Database;
pub use crate::dirty::{Change, Changes, Reload, Tracked};
pub use crate::migrations::{Migration, Migrator, Schema, TableBuilder};
pub use crate::nested::NestedAttributes;
pub use crate::validation::{Uniqueness, ValidationContext};
pub use crate::{active_record, Error, Model, QueryBuilder, Result, Validate, Validation};
/// Rails-style calls on `active_record::with_database` / `active_record::connect`.
pub use crate::{
    all, ar, count, create, destroy, find, find_by, find_or_create_by, first, save, update, where_,
};
pub use serde_json::{json, Value};
