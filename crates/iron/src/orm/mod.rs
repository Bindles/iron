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
//!
//! The example is `ignore`d because it is a fragment: `Post`, `db` and the
//! imports are the application's. [`Model`] and [`Database`] have the
//! compiled forms.

/// The storage contract: [`Adapter`] and the row operations every backend
/// implements.
///
/// ```
/// # use iron::orm::{memory::MemoryAdapter, Adapter};
/// let adapter = MemoryAdapter::new();
/// assert!(!adapter.describe().is_empty());
/// ```
/// Rails-style calls with an ambient database and named attributes.
///
/// Controllers run inside this scope automatically. Code outside a request
/// uses [`active_record::with_database`] or [`active_record::connect`].
pub mod active_record;
pub mod adapter;
mod associations;
mod callbacks;
mod database;
mod dirty;
/// A JSON-file database.
///
/// ```no_run
/// # use iron::orm::file::FileAdapter;
/// # fn main() -> iron::Result<()> {
/// let adapter = FileAdapter::open("db/development.json")?;
/// # Ok(())
/// # }
/// ```
pub mod file;
/// An in-memory database.
///
/// ```
/// # use iron::orm::memory::MemoryAdapter;
/// assert_eq!(MemoryAdapter::new().row_count("posts"), 0);
/// ```
pub mod memory;
/// Schema migrations.
///
/// ```
/// # use iron::orm::migrations::Schema;
/// let mut schema = Schema::new();
/// schema.drop_table("posts");
/// ```
pub mod migrations;
mod model;
/// A MySQL or MariaDB database.
///
/// ```no_run
/// # use iron::orm::mysql::MysqlAdapter;
/// # #[tokio::main]
/// # async fn main() -> iron::Result<()> {
/// let adapter = MysqlAdapter::connect("mysql://root@127.0.0.1:3306/blog").await?;
/// # Ok(())
/// # }
/// ```
#[cfg(feature = "mysql")]
pub mod mysql;
mod nested;
/// A PostgreSQL database.
///
/// ```no_run
/// # use iron::orm::postgres::PostgresAdapter;
/// # #[tokio::main]
/// # async fn main() -> iron::Result<()> {
/// let adapter = PostgresAdapter::connect("postgresql://postgres@127.0.0.1:5432/blog").await?;
/// # Ok(())
/// # }
/// ```
#[cfg(feature = "postgres")]
pub mod postgres;
#[cfg(feature = "auth")]
mod prefix;
/// The model-scoped query builder.
///
/// ```
/// # use iron::orm::{Database, Model, QueryBuilder};
/// # use serde::{Deserialize, Serialize};
/// # #[derive(Serialize, Deserialize, iron::Model)]
/// # struct Post { id: Option<i64>, title: String }
/// let query = QueryBuilder::<Post>::new(Database::memory());
/// ```
pub mod query;
/// A SQLite database.
///
/// ```
/// # use iron::orm::sqlite::SqliteAdapter;
/// assert_eq!(SqliteAdapter::memory().unwrap().path(), Some(":memory:"));
/// ```
#[cfg(feature = "sqlite")]
pub mod sqlite;
mod transaction;
mod validation;

pub use adapter::{
    Adapter, Aggregate, Column, ColumnType, Direction, FieldMeta, Index, Join, Order, Query,
    TableSchema, Where, WhereOp,
};
pub use database::Database;
pub use dirty::{Change, Changes, Reload, Tracked};
pub use migrations::{Migration, Migrator, Schema, TableBuilder};
pub use model::Model;
pub use nested::{reject_all_blank, NestedAttributes};
pub use query::QueryBuilder;
pub use validation::{Uniqueness, Validate, Validation, ValidationContext};

#[cfg(all(test, feature = "sqlite"))]
mod testing;
#[cfg(all(test, feature = "sqlite"))]
mod tests;
