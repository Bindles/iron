//! PostgreSQL storage.
//!
//! This is the network database the [`Adapter`] contract was missing: a real
//! PostgreSQL server behind the same seam as memory, JSON file and SQLite, so
//! `Model`, the query builder and the migration API are unchanged. Rows are
//! still JSON objects at the boundary; the adapter translates between them
//! and PostgreSQL's typed columns.
//!
//! ```no_run
//! # use iron_orm::prelude::*;
//! # #[tokio::main]
//! # async fn main() -> iron_orm::Result<()> {
//! let db = Database::postgres("postgresql://postgres@127.0.0.1:5432/blog").await?;
//! # Ok(())
//! # }
//! ```
//!
//! Four things are worth knowing before relying on it:
//!
//! - **The catalogue is the schema.** A column's type is read back from
//!   `information_schema`, its primary key from the constraints, and its
//!   indexes from `pg_index`. The adapter stores no side table, so two
//!   processes that open the same database agree about its shape. Only the
//!   `public` schema is used; a table in another schema is not visible to
//!   the adapter. The result is cached per adapter and cleared by every DDL
//!   path.
//! - **Values are bound, never interpolated.** Every value in a `WHERE`,
//!   every `INSERT` value and every `UPDATE` value is a `$n` parameter;
//!   identifiers are quoted because SQL has no placeholder for them. A title
//!   containing `'; DROP TABLE posts; --` is a title.
//! - **A timestamp is RFC 3339 text.** The column is declared `TEXT`, so a
//!   value round-trips byte-for-byte, as it does on the other adapters. A
//!   `timestamp` column that already exists is read as text; iron does not
//!   depend on a calendar type just to store a string.
//! - **Transactions are the framework's snapshot model.** This adapter
//!   implements [`Adapter::restore_rows`], so [`Database::transaction`] works
//!   without `BEGIN`/`COMMIT`; the cost and the isolation limits are
//!   documented there. A real SQL transaction would need a connection held
//!   for the closure, which is a different seam.
//!
//! Connections and statements:
//!
//! - **A bounded pool serves every operation.** Up to eight connections are
//!   opened on demand; a checkout waits at most five seconds and then reports
//!   the exhaustion as an error. Two requests no longer queue behind one
//!   slow query.
//! - **Statements are prepared once per connection.** Deadpool's statement
//!   cache reuses the prepared handle for the same SQL. It has no separate
//!   capacity setting; this adapter's SQL shapes follow the schema and query
//!   and are not built from arbitrary caller text. DDL clears every
//!   connection's cache.
//! - **The schema cache is per adapter.** After warm-up a point read sends
//!   one data query, not a table-exists query and a schema query as well.
//!   Use [`PostgresAdapter::refresh_schema`] if another process changed the
//!   shape of a table.
//!
//! Divergences from the local adapters, stated rather than hidden:
//!
//! - **`LIKE` folds case through the server's collation.** SQLite registers
//!   [`like_matches`](super::adapter::like_matches) as a function and folds
//!   all of Unicode. PostgreSQL's `lower()` folds according to the database
//!   locale; on a `C` cluster only ASCII changes case. The wildcard and
//!   backslash behaviour is otherwise the same (the pattern is matched with
//!   `ESCAPE` set to a control character, so a backslash is literal).
//! - **Integers are 32-bit when declared `integer`.** A value outside the
//!   range is an error rather than a silent wrap.
//! - **A comparison uses the column's declared type.** `views = '1'` is true
//!   against an integer column because the parameter is coerced to the
//!   column's type, as SQLite's column affinity does; the in-memory adapter
//!   compares JSON types and says false. `LIKE` does not coerce: a null or a
//!   non-text value never matches.
//! - **`boolean` has no ordering operators in SQL.** A `>`/`<` filter on a
//!   boolean column compares its `0`/`1` value, which is the order the other
//!   adapters use.
//! - **No TLS is negotiated.** `connect` uses `NoTls`; put the server behind
//!   a tunnel or a TLS-terminating proxy when the network is not trusted.
//! - **A JSON column is `JSONB`.** A string stored in a JSON column is still
//!   matched by a `LIKE` filter (the adapter tests `jsonb_typeof` first), and
//!   a structure round-trips as a structure.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod, Runtime};
use serde_json::{Map as JsonMap, Value as Json};
use tokio_postgres::Client;

use super::adapter::{Adapter, ColumnType, Index, Query, TableSchema};
use crate::{Error, Result};

mod rows;
mod schema;
mod sql;

use schema::{cached_schema, create_index, drop_index, ensure_table, indexes, tables, SchemaCache};

/// How many pooled connections one adapter may open.
const MAX_CONNECTIONS: usize = 8;
/// How long a checkout waits before reporting pool exhaustion.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);

/// An [`Adapter`] backed by PostgreSQL.
///
/// Every operation checks out one connection from a bounded pool. The
/// connection task is spawned by [`PostgresAdapter::connect`] and runs for as
/// long as the pool holds the connection.
///
/// ```no_run
/// # use iron_orm::postgres::PostgresAdapter;
/// # use iron_orm::Adapter;
/// # #[tokio::main]
/// # async fn main() -> iron_orm::Result<()> {
/// let adapter = PostgresAdapter::connect(
///     "postgresql://postgres@127.0.0.1:5432/blog",
/// )
/// .await?;
/// assert_eq!(adapter.describe(), "postgres:blog");
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct PostgresAdapter {
    pool: Pool,
    schema_cache: Mutex<SchemaCache>,
    /// A dedicated direct connection kept for `client()`. It is outside the
    /// pool so the public escape hatch keeps its exact old contract; adapter
    /// operations never use it.
    client: Client,
    /// Set when `client()` hands out the direct connection. The next adapter
    /// operation clears the caches, so DDL run there is visible even if the
    /// caller does not call `refresh_schema()`.
    direct_used: AtomicBool,
    description: String,
}

impl PostgresAdapter {
    /// Open a pool from a libpq-style URL, such as
    /// `postgresql://user:password@127.0.0.1:5432/database`.
    ///
    /// The password, if there is one, is parsed by `tokio-postgres` and never
    /// appears in [`Adapter::describe`] or in an error message.
    ///
    /// ```no_run
    /// # use iron_orm::postgres::PostgresAdapter;
    /// # use iron_orm::Adapter;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let adapter = PostgresAdapter::connect(
    ///     "postgresql://postgres@127.0.0.1:5432/blog",
    /// )
    /// .await?;
    /// assert_eq!(adapter.describe(), "postgres:blog");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn connect(url: &str) -> Result<PostgresAdapter> {
        let config: tokio_postgres::Config = url.parse().map_err(|error| {
            Error::database(format!("postgres: invalid connection string: {error}"))
        })?;
        let description = format!("postgres:{}", config.get_dbname().unwrap_or("unknown"));
        // The raw `client()` escape hatch keeps a direct connection. It is
        // deliberately outside the pool: the adapter's own operations never
        // queue behind a caller that holds it.
        let (client, connection) = config
            .connect(tokio_postgres::NoTls)
            .await
            .map_err(sql::pg_error)?;
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                eprintln!("postgres direct connection closed: {error}");
            }
        });
        let manager = Manager::from_config(
            config,
            tokio_postgres::NoTls,
            ManagerConfig {
                recycling_method: RecyclingMethod::Fast,
            },
        );
        let pool = Pool::builder(manager)
            .max_size(MAX_CONNECTIONS)
            .wait_timeout(Some(ACQUIRE_TIMEOUT))
            .runtime(Runtime::Tokio1)
            .build()
            .map_err(|error| {
                Error::database(format!(
                    "postgres: could not build the connection pool: {error}"
                ))
            })?;
        Ok(PostgresAdapter {
            pool,
            schema_cache: Mutex::new(SchemaCache::default()),
            client,
            direct_used: AtomicBool::new(false),
            description,
        })
    }

    /// The direct connection this adapter keeps for an application that needs
    /// a statement the adapter does not expose.
    ///
    /// This connection is outside the adapter's operation path. Getting it
    /// marks the schema cache stale, so the next adapter operation sees DDL
    /// run on it. Call [`refresh_schema`](Self::refresh_schema) before an
    /// operation if a long-lived raw connection changes a table later.
    ///
    /// ```no_run
    /// # use iron_orm::postgres::PostgresAdapter;
    /// # use iron_orm::Adapter;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let adapter = PostgresAdapter::connect(
    ///     "postgresql://postgres@127.0.0.1:5432/blog",
    /// )
    /// .await?;
    /// let rows = adapter.client().query("SELECT 1", &[]).await.unwrap();
    /// assert_eq!(rows.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn client(&self) -> &Client {
        self.direct_used.store(true, Ordering::Release);
        &self.client
    }

    /// Clear the schema and prepared-statement caches.
    ///
    /// Call this after DDL from another process, or after DDL on a long-lived
    /// [`client`](Self::client) connection. DDL through the [`Adapter`]
    /// methods does this itself.
    pub fn refresh_schema(&self) {
        self.clear_caches();
    }

    fn clear_caches(&self) {
        self.schema_cache
            .lock()
            .expect("the PostgreSQL schema cache is not poisoned")
            .clear();
        self.pool.manager().statement_caches.clear();
    }

    fn invalidate_after_direct_use(&self) {
        if self.direct_used.swap(false, Ordering::AcqRel) {
            self.clear_caches();
        }
    }

    async fn connection(&self) -> Result<deadpool_postgres::Object> {
        self.invalidate_after_direct_use();
        self.pool.get().await.map_err(|error| {
            Error::database(format!(
                "postgres: could not acquire a pooled connection: {error}"
            ))
        })
    }
}

#[async_trait]
impl Adapter for PostgresAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        // Clear before the DDL too: a failure after one `ALTER TABLE` leaves
        // a real column behind, and the old cached shape must not survive it.
        self.refresh_schema();
        let client = self.connection().await?;
        ensure_table(&client, schema).await?;
        self.refresh_schema();
        Ok(())
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let client = self.connection().await?;
        rows::insert(&client, &self.schema_cache, table, row).await
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let client = self.connection().await?;
        rows::update(&client, &self.schema_cache, table, id, changes).await
    }

    async fn update_where(
        &self,
        table: &str,
        query: &Query,
        changes: JsonMap<String, Json>,
    ) -> Result<u64> {
        let client = self.connection().await?;
        rows::update_where(&client, &self.schema_cache, table, query, changes).await
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        let client = self.connection().await?;
        let sql = format!(
            "DELETE FROM {} WHERE {} = $1",
            sql::quote_ident(table),
            sql::quote_ident("id")
        );
        let statement = client.prepare_cached(&sql).await.map_err(sql::pg_error)?;
        let deleted = client
            .execute(&statement, &[&id])
            .await
            .map_err(sql::pg_error)?;
        Ok(deleted > 0)
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        let client = self.connection().await?;
        rows::find(&client, &self.schema_cache, table, id).await
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        let client = self.connection().await?;
        rows::select(&client, &self.schema_cache, table, query).await
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        let client = self.connection().await?;
        rows::count(&client, &self.schema_cache, table, query).await
    }

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        let client = self.connection().await?;
        rows::delete_where(&client, &self.schema_cache, table, query).await
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        let client = self.connection().await?;
        rows::restore_rows(&client, &self.schema_cache, table, rows).await
    }

    async fn drop_table(&self, table: &str) -> Result<()> {
        self.refresh_schema();
        let client = self.connection().await?;
        client
            .batch_execute(&format!("DROP TABLE IF EXISTS {}", sql::quote_ident(table)))
            .await
            .map_err(sql::pg_error)?;
        self.refresh_schema();
        Ok(())
    }

    async fn tables(&self) -> Result<Vec<String>> {
        let client = self.connection().await?;
        tables(&client).await
    }

    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        let client = self.connection().await?;
        cached_schema(&client, &self.schema_cache, table)
            .await
            .map(|schema| schema.as_deref().cloned())
    }

    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        self.refresh_schema();
        let client = self.connection().await?;
        create_index(&client, table, index).await?;
        self.refresh_schema();
        Ok(())
    }

    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        self.refresh_schema();
        let client = self.connection().await?;
        drop_index(&client, table, name).await?;
        self.refresh_schema();
        Ok(())
    }

    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        let client = self.connection().await?;
        indexes(&client, table).await
    }

    fn describe(&self) -> String {
        self.description.clone()
    }
}

/// Decode one returned row through the declared schema.
fn decode_row(row: &tokio_postgres::Row, schema: &TableSchema) -> Result<JsonMap<String, Json>> {
    let mut decoded = JsonMap::new();
    for (index, column) in row.columns().iter().enumerate() {
        let name = column.name();
        let kind = schema
            .column(name)
            .map(|column| column.kind)
            .unwrap_or(ColumnType::Text);
        let value = match kind {
            ColumnType::Integer => row
                .try_get::<_, Option<i32>>(index)
                .map(|value| value.map_or(Json::Null, Json::from)),
            ColumnType::BigInt => row
                .try_get::<_, Option<i64>>(index)
                .map(|value| value.map_or(Json::Null, Json::from)),
            ColumnType::Boolean => row
                .try_get::<_, Option<bool>>(index)
                .map(|value| value.map_or(Json::Null, Json::from)),
            ColumnType::Float => row
                .try_get::<_, Option<f64>>(index)
                .map(|value| value.map_or(Json::Null, Json::from)),
            ColumnType::Text | ColumnType::Timestamp => row
                .try_get::<_, Option<String>>(index)
                .map(|value| value.map_or(Json::Null, Json::String)),
            ColumnType::Json => row
                .try_get::<_, Option<Json>>(index)
                .map(|value| value.unwrap_or(Json::Null)),
        }
        .map_err(|error| Error::database(format!("postgres: could not read `{name}`: {error}")))?;
        decoded.insert(name.to_string(), value);
    }
    Ok(decoded)
}
