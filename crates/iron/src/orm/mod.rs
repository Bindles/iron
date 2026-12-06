//! An ActiveRecord-shaped persistence layer.
//!
//! Models are plain structs. `#[derive(Model)]` reads the field names and
//! generates [`Model`]; the conventions then derive everything else:
//!
//! | Convention | Meaning |
//! |---|---|
//! | `Post` → `posts` | table name (via [`crate::inflect`]) |
//! | `id: Option<i64>` | primary key, assigned by the database |
//! | `created_at` / `updated_at` | timestamps, maintained by [`Model::save`] |
//! | `post_id` | foreign key for `has_many` / `belongs_to` |
//!
//! Rows are `serde_json` objects. That keeps the adapter interface small
//! enough to swap, while the typed model stays the thing application code
//! touches.
//!
//! ```ignore
//! let mut post = Post { title: "Hello".into(), ..Default::default() };
//! post.save(&db).await?;                       // INSERT
//! let posts = Post::query(&db).order_desc("created_at").all().await?;
//! post.title = "Edited".into();
//! post.save(&db).await?;                       // UPDATE
//! ```

pub mod adapter;
mod associations;
mod callbacks;
mod database;
mod dirty;
pub mod file;
pub mod memory;
pub mod migrations;
mod model;
mod nested;
pub mod query;
pub mod sqlite;
mod transaction;
mod validation;

pub use adapter::{
    Adapter, Column, ColumnType, Direction, Index, Join, Order, Query, TableSchema, Where, WhereOp,
};
pub use database::Database;
pub use dirty::{Change, Changes, Reload, Tracked};
pub use migrations::{Migration, Migrator, Schema, TableBuilder};
pub use model::Model;
pub use nested::{reject_all_blank, NestedAttributes};
pub use query::QueryBuilder;
pub use validation::Validation;

#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;
