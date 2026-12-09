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
    Adapter, Column, ColumnType, Direction, FieldMeta, Index, Join, Order, Query, TableSchema,
    Where, WhereOp,
};
pub use crate::database::Database;
pub use crate::{Error, Model, QueryBuilder, Result, Validate};
pub use serde_json::{json, Value};
