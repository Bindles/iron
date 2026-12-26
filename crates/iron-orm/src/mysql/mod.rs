//! MySQL storage.
//!
//! A MySQL or MariaDB server behind the same [`Adapter`] seam as memory, JSON
//! file, SQLite and PostgreSQL, so `Model`, the query builder and the
//! migration API are unchanged. Rows are still JSON objects at the boundary;
//! the adapter translates between them and MySQL's typed columns.
//!
//! ```no_run
//! # use iron_orm::prelude::*;
//! # #[tokio::main]
//! # async fn main() -> iron_orm::Result<()> {
//! let db = Database::mysql("mysql://root@127.0.0.1:3306/blog").await?;
//! # Ok(())
//! # }
//! ```
//!
//! Four things are worth knowing before relying on it:
//!
//! - **The catalogue is the schema.** A column's type is read back from
//!   `information_schema.columns`, its primary key from `COLUMN_KEY`, and its
//!   indexes from `information_schema.statistics`. The adapter stores no side
//!   table, so two processes that open the same database agree about its
//!   shape. Only the connection's current database is used; a table in
//!   another database is not visible to the adapter. The result is cached per
//!   adapter and cleared by every DDL path.
//! - **Values are bound, never interpolated.** Every value in a `WHERE`,
//!   every `INSERT` value and every `UPDATE` value is a `?` parameter;
//!   identifiers are backtick-quoted because SQL has no placeholder for them.
//!   A title containing `'; DROP TABLE posts; --` is a title.
//! - **A timestamp is RFC 3339 text.** The column is declared `TEXT`, so a
//!   value round-trips byte-for-byte, as it does on the other adapters. A
//!   `datetime` column that already exists is read as text; iron does not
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
//!   the exhaustion as an error. A slow query no longer blocks every request.
//! - **Statements are prepared once per connection.** `mysql_async` keeps a
//!   128-statement LRU on each pooled connection. A schema generation in the
//!   SQL comment makes DDL use fresh statements rather than a plan for the
//!   old shape.
//! - **The schema cache is per adapter.** After warm-up a point read sends
//!   one data query, not a table-exists query and a schema query as well.
//!   Use [`MysqlAdapter::refresh_schema`] if another process changed the
//!   shape of a table.
//!
//! Divergences from the local adapters, stated rather than hidden:
//!
//! - **`LIKE` folds case through the column collation.** The adapter creates
//!   tables with `utf8mb4_unicode_ci`, so a comparison is case-insensitive and
//!   accent-insensitive; the in-memory matcher folds case only. The wildcard
//!   and backslash behaviour is the same (the pattern is matched with `ESCAPE
//!   CHAR(1)`, so a backslash is literal).
//! - **Integers are 32-bit when declared `int`.** A value outside the range
//!   is an error rather than a silent wrap.
//! - **A comparison uses the column's declared type.** `views = '1'` is true
//!   against an integer column because the parameter is coerced to the
//!   column's type, as SQLite's column affinity does; the in-memory adapter
//!   compares JSON types and says false. `LIKE` does not coerce: a null or a
//!   non-text value never matches.
//! - **No TLS is negotiated.** `mysql_async` is compiled without a TLS
//!   feature; put the server behind a tunnel or a TLS-terminating proxy when
//!   the network is not trusted.
//! - **A `JSON` column is text in MariaDB.** MariaDB stores `JSON` as
//!   `LONGTEXT` with a `json_valid` check; the adapter detects that pair and
//!   parses the text back into a structure. MySQL 8 stores a native JSON type;
//!   the live contract runs MariaDB, so that path is documented but not
//!   exercised here.
//!   A string stored in a JSON column is still matched by a `LIKE` filter (the
//!   adapter tests `JSON_TYPE` first), and a structure round-trips as a
//!   structure.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Opts, OptsBuilder, Pool, PoolConstraints, PoolOpts};
use serde_json::{Map as JsonMap, Value as Json};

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
/// Prepared statements remembered by each pooled connection.
const STATEMENT_CACHE_SIZE: usize = 128;

/// An [`Adapter`] backed by MySQL or MariaDB.
///
/// Every operation checks out one connection from a bounded pool. The public
/// [`connection`](MysqlAdapter::connection) method still returns the direct
/// connection kept for raw SQL that the adapter does not expose.
///
/// ```no_run
/// # use iron_orm::mysql::MysqlAdapter;
/// # use iron_orm::Adapter;
/// # #[tokio::main]
/// # async fn main() -> iron_orm::Result<()> {
/// let adapter = MysqlAdapter::connect(
///     "mysql://root@127.0.0.1:3306/blog",
/// )
/// .await?;
/// assert_eq!(adapter.describe(), "mysql:blog");
/// # Ok(())
/// # }
/// ```
pub struct MysqlAdapter {
    pool: Pool,
    /// The direct connection behind `connection()`, outside the operation
    /// path, so the escape hatch keeps its old contract.
    conn: tokio::sync::Mutex<Conn>,
    schema_cache: Mutex<SchemaCache>,
    /// Set when `connection()` hands out the direct connection. The next
    /// adapter operation clears the schema cache, so DDL run there is visible
    /// even if the caller does not call `refresh_schema()`.
    direct_used: AtomicBool,
    description: String,
}

impl fmt::Debug for MysqlAdapter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MysqlAdapter")
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

impl MysqlAdapter {
    /// Open a pool from a MySQL URL, such as
    /// `mysql://user:password@127.0.0.1:3306/database`.
    ///
    /// The password, if there is one, is parsed by `mysql_async` and never
    /// appears in [`Adapter::describe`] or in an error message.
    ///
    /// ```no_run
    /// # use iron_orm::mysql::MysqlAdapter;
    /// # use iron_orm::Adapter;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let adapter = MysqlAdapter::connect(
    ///     "mysql://root@127.0.0.1:3306/blog",
    /// )
    /// .await?;
    /// assert_eq!(adapter.describe(), "mysql:blog");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn connect(url: &str) -> Result<MysqlAdapter> {
        let options = Opts::from_url(url).map_err(|error| {
            Error::database(format!("mysql: invalid connection string: {error}"))
        })?;
        let description = format!("mysql:{}", options.db_name().unwrap_or("unknown"));
        let constraints = PoolConstraints::new(0, MAX_CONNECTIONS)
            .expect("the MySQL pool bounds are ordered and non-zero");
        let options: Opts = OptsBuilder::from_opts(options)
            .stmt_cache_size(STATEMENT_CACHE_SIZE)
            // Prepared statements must survive a return to the pool. The
            // adapter does not use session state, so resetting every session
            // would only throw the statements away.
            .pool_opts(
                PoolOpts::default()
                    .with_constraints(constraints)
                    .with_reset_connection(false),
            )
            .into();
        // Prove the URL works now. The pool itself is lazy.
        let conn = Conn::new(options.clone()).await.map_err(sql::mysql_error)?;
        let pool = Pool::new(options);
        Ok(MysqlAdapter {
            pool,
            conn: tokio::sync::Mutex::new(conn),
            schema_cache: Mutex::new(SchemaCache::default()),
            direct_used: AtomicBool::new(false),
            description,
        })
    }

    /// The direct connection this adapter keeps for an application that needs
    /// a statement the adapter does not expose.
    ///
    /// This connection is outside the pool. Getting it marks the schema cache
    /// stale, so the next adapter operation sees DDL run on it. Call
    /// [`refresh_schema`](Self::refresh_schema) before an operation if a
    /// long-lived raw connection changes a table later.
    ///
    /// ```no_run
    /// # use iron_orm::mysql::MysqlAdapter;
    /// # use iron_orm::Adapter;
    /// # use mysql_async::prelude::Queryable;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let adapter = MysqlAdapter::connect("mysql://root@127.0.0.1:3306/blog").await?;
    /// let mut connection = adapter.connection().await;
    /// let rows: Vec<mysql_async::Row> = connection.query("SELECT 1").await.unwrap();
    /// assert_eq!(rows.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn connection(&self) -> tokio::sync::MutexGuard<'_, Conn> {
        let connection = self.conn.lock().await;
        self.direct_used.store(true, Ordering::Release);
        connection
    }

    /// Clear the schema cache.
    ///
    /// Call this after DDL from another process, or after DDL on a long-lived
    /// [`connection`](Self::connection). The next data statement also carries
    /// a new schema generation, so each pooled connection prepares it again
    /// rather than reusing a statement for the old shape.
    pub fn refresh_schema(&self) {
        self.clear_caches();
    }

    fn clear_caches(&self) {
        self.schema_cache
            .lock()
            .expect("the MySQL schema cache is not poisoned")
            .clear();
    }

    fn invalidate_after_direct_use(&self) {
        if self.direct_used.swap(false, Ordering::AcqRel) {
            self.clear_caches();
        }
    }

    async fn pooled_connection(&self) -> Result<Conn> {
        self.invalidate_after_direct_use();
        match tokio::time::timeout(ACQUIRE_TIMEOUT, self.pool.get_conn()).await {
            Ok(Ok(conn)) => Ok(conn),
            Ok(Err(error)) => Err(Error::database(format!(
                "mysql: could not open a pooled connection: {error}"
            ))),
            Err(_) => Err(Error::database(format!(
                "mysql: could not acquire a pooled connection within {}s",
                ACQUIRE_TIMEOUT.as_secs()
            ))),
        }
    }
}

#[async_trait]
impl Adapter for MysqlAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        // Clear before the DDL too: a failure after one `ALTER TABLE` leaves
        // a real column behind, and the old cached shape must not survive it.
        self.refresh_schema();
        let mut conn = self.pooled_connection().await?;
        ensure_table(&mut conn, schema).await?;
        self.refresh_schema();
        Ok(())
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let mut conn = self.pooled_connection().await?;
        rows::insert(&mut conn, &self.schema_cache, table, row).await
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let mut conn = self.pooled_connection().await?;
        rows::update(&mut conn, &self.schema_cache, table, id, changes).await
    }

    async fn update_where(
        &self,
        table: &str,
        query: &Query,
        changes: JsonMap<String, Json>,
    ) -> Result<u64> {
        let mut conn = self.pooled_connection().await?;
        rows::update_where(&mut conn, &self.schema_cache, table, query, changes).await
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        let mut conn = self.pooled_connection().await?;
        rows::delete(&mut conn, &self.schema_cache, table, id).await
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        let mut conn = self.pooled_connection().await?;
        rows::find(&mut conn, &self.schema_cache, table, id).await
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        let mut conn = self.pooled_connection().await?;
        rows::select(&mut conn, &self.schema_cache, table, query).await
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        let mut conn = self.pooled_connection().await?;
        rows::count(&mut conn, &self.schema_cache, table, query).await
    }

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        let mut conn = self.pooled_connection().await?;
        rows::delete_where(&mut conn, &self.schema_cache, table, query).await
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        let mut conn = self.pooled_connection().await?;
        rows::restore_rows(&mut conn, &self.schema_cache, table, rows).await
    }

    async fn drop_table(&self, table: &str) -> Result<()> {
        self.refresh_schema();
        let mut conn = self.pooled_connection().await?;
        conn.query_drop(format!("DROP TABLE IF EXISTS {}", sql::quote_ident(table)))
            .await
            .map_err(sql::mysql_error)?;
        self.refresh_schema();
        Ok(())
    }

    async fn tables(&self) -> Result<Vec<String>> {
        let mut conn = self.pooled_connection().await?;
        tables(&mut conn).await
    }

    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        let mut conn = self.pooled_connection().await?;
        cached_schema(&mut conn, &self.schema_cache, table)
            .await
            .map(|schema| schema.as_deref().cloned())
    }

    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        self.refresh_schema();
        let mut conn = self.pooled_connection().await?;
        create_index(&mut conn, table, index).await?;
        self.refresh_schema();
        Ok(())
    }

    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        self.refresh_schema();
        let mut conn = self.pooled_connection().await?;
        drop_index(&mut conn, table, name).await?;
        self.refresh_schema();
        Ok(())
    }

    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        let mut conn = self.pooled_connection().await?;
        indexes(&mut conn, table).await
    }

    fn describe(&self) -> String {
        self.description.clone()
    }
}

/// Decode one returned row through the declared schema.
fn decode_row(row: &mut mysql_async::Row, schema: &TableSchema) -> Result<JsonMap<String, Json>> {
    let names: Vec<String> = row
        .columns_ref()
        .iter()
        .map(|column| column.name_str().into_owned())
        .collect();
    let mut decoded = JsonMap::new();
    for (index, name) in names.iter().enumerate() {
        let kind = schema
            .column(name)
            .map(|column| column.kind)
            .unwrap_or(ColumnType::Text);
        let value = match kind {
            ColumnType::Integer | ColumnType::BigInt => {
                take::<i64>(row, index, name)?.map_or(Json::Null, Json::from)
            }
            ColumnType::Boolean => {
                take::<i64>(row, index, name)?.map_or(Json::Null, |value| Json::from(value != 0))
            }
            ColumnType::Float => take::<f64>(row, index, name)?.map_or(Json::Null, Json::from),
            ColumnType::Text | ColumnType::Timestamp => {
                take::<String>(row, index, name)?.map_or(Json::Null, Json::String)
            }
            ColumnType::Json => match take::<String>(row, index, name)? {
                Some(text) => serde_json::from_str(&text).map_err(|error| {
                    Error::database(format!("mysql: `{name}` is not valid JSON: {error}"))
                })?,
                None => Json::Null,
            },
        };
        decoded.insert(name.clone(), value);
    }
    Ok(decoded)
}

/// Read one column, distinguishing SQL NULL from a row without the column.
fn take<T>(row: &mut mysql_async::Row, index: usize, name: &str) -> Result<Option<T>>
where
    T: mysql_async::prelude::FromValue,
{
    match row.take_opt::<Option<T>, _>(index) {
        Some(Ok(value)) => Ok(value),
        Some(Err(error)) => Err(Error::database(format!(
            "mysql: could not read `{name}`: {error}"
        ))),
        None => Err(Error::database(format!(
            "mysql: the result has no column `{name}`"
        ))),
    }
}
