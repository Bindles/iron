//! SQLite storage.
//!
//! The other two adapters answer queries by scanning rows in Rust; this one
//! answers them with SQL. Rows are still JSON objects at the [`Adapter`]
//! boundary, so `Model`, the query builder and everything above them are
//! unchanged — a swap from [`super::file::FileAdapter`] to
//! [`SqliteAdapter`] is one line in `main.rs`:
//!
//! ```ignore
//! let db = Database::sqlite("db/development.sqlite3")?;
//! ```
//!
//! This fragment is `ignore`d because `Database` is not imported and the path
//! is the application's; [`SqliteAdapter::connect`] has the compiled form.
//!
//! Three things are worth knowing before relying on it:
//!
//! - **Declared schemas come from SQLite, not from a side table.** A column's
//!   type is whatever `CREATE TABLE` declared, and a `t.string "title", 140`
//!   is declared as `VARCHAR(140)`, so `PRAGMA table_info` gives the length
//!   limit back. That is why [`Adapter::schema`] round-trips without the
//!   adapter having to store anything of its own.
//! - **Values are bound, never interpolated.** Every value in a `WHERE`, every
//!   `INSERT` value and every `UPDATE` value goes through a `?` parameter, so a
//!   title containing `'; DROP TABLE posts; --` is stored as a title.
//!   Identifiers (table and column names) are quoted instead, because SQLite
//!   has no placeholder for them.
//! - **Reading and writing block.** `rusqlite` is synchronous. A file-backed
//!   operation runs on `tokio`'s blocking pool rather than stalling the
//!   reactor; an in-memory operation runs inline, because that database is
//!   private to its adapter and its statements are short. A large in-memory
//!   query can block one runtime worker. The connection itself is behind a
//!   mutex, which serialises statements the way a single-connection pool
//!   would. The five-second busy timeout is requested, not guaranteed: if
//!   SQLite refuses it, the connection continues with SQLite's default
//!   timeout.
//!
//! JSON values move to SQLite and back through the declared column type:
//! `boolean` is stored as `0`/`1` and read back as `true`/`false`, `json`
//! columns are stored as their JSON text and parsed back, and `float` reads
//! back as a float even when SQLite stored it as an integer. A column that a
//! migration never declared is stored as text, because SQLite has no way to
//! infer that a string was once an object.
//!
//! Three differences survive a swap, and they are worth knowing before
//! relying on one:
//!
//! - **A comparison is SQL's comparison.** On SQLite the declared column type
//!   decides how two values are compared (column affinity), so
//!   `views = '1'` is true against an integer column; the in-memory adapter
//!   compares JSON values by type and says false. `LIKE` is not affected: it
//!   runs through [`like_matches`](super::adapter::like_matches), so a
//!   pattern folds all of Unicode exactly as the other adapters do — at the
//!   cost of the `LIKE` index.
//! - **`NOT NULL` is enforced.** SQLite rejects an insert that omits a
//!   declared `NOT NULL` column; the in-memory and file adapters accept it.
//!   That is stricter, not wrong, but a swap can turn a passing suite into a
//!   failing one.
//! - **An unknown column is an error.** SQLite says `no such column`, where
//!   the in-memory adapter answers no rows. That is deliberate: reading an
//!   unknown identifier as a string (SQLite's double-quoted-string misfeature,
//!   which this adapter turns off) would match every row instead.
//!
//! `both_adapters_agree_on_the_query_script` in this module's tests names
//! exactly what is equal: the answers to the script it runs.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rusqlite::Connection;
use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Adapter, Aggregate, Index, Query, TableSchema};
use super::Model;
use crate::error::{Error, Result};

mod rows;
mod schema;
mod sql;

/// The JSON-object row used by the default `Model::from_sql_row`.
pub(crate) fn row_json(
    row: &rusqlite::Row<'_>,
    schema: &TableSchema,
) -> rusqlite::Result<JsonMap<String, Json>> {
    rows::row_from_sql(row, schema)
}

use rows::{
    aggregate_sync, count_distinct_sync, count_sync, delete_where_sync, find_sync, find_typed_sync,
    insert_many_sync, insert_sync, project_sync, restore_rows_sync, select_sync, select_typed_sync,
    update_discarding_row_sync, update_sync, update_where_sync, upsert_many_sync,
};
use schema::{create_index_sync, drop_index_sync, ensure_table_sync, indexes_sync, SchemaCache};
use sql::{bind, quote_ident, register_like_function, sqlite_error, value_from};

/// An [`Adapter`] backed by SQLite.
///
/// Cheap to clone: clones share one connection, and therefore one database.
///
/// ```
/// # use iron::orm::{Adapter, sqlite::SqliteAdapter};
/// let adapter = SqliteAdapter::memory().unwrap();
/// assert_eq!(adapter.describe(), "sqlite::memory:");
/// ```
#[derive(Debug, Clone)]
pub struct SqliteAdapter {
    conn: Arc<Mutex<Connection>>,
    schema_cache: Arc<Mutex<SchemaCache>>,
    description: String,
    /// A memory database cannot be opened by another connection, and its
    /// statements take microseconds. Running them inline avoids the blocking
    /// pool's scheduling cost; file databases still always leave the reactor.
    in_memory: bool,
    /// How many transactions this connection currently has open. An outer
    /// transaction is `BEGIN`, every nested one is a `SAVEPOINT`; the count is
    /// what names them and what makes an out-of-order commit an error.
    transaction_depth: Arc<AtomicU32>,
    /// Set when a transaction future was dropped and its `Drop` guard could
    /// not take the connection. The next operation rolls back first.
    needs_recovery: Arc<AtomicBool>,
}

impl SqliteAdapter {
    /// Open (or create) a database file.
    ///
    /// ```no_run
    /// # use iron::orm::sqlite::SqliteAdapter;
    /// # fn main() -> iron::Result<()> {
    /// let adapter = SqliteAdapter::open("db/development.sqlite3")?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn open(path: impl AsRef<Path>) -> Result<SqliteAdapter> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    Error::database(format!(
                        "could not create database directory {}: {err}",
                        parent.display()
                    ))
                })?;
            }
        }
        let description = format!("sqlite:{}", path.display());
        SqliteAdapter::connect(&path, description)
    }

    /// An in-memory database, for tests.
    ///
    /// ```
    /// # use iron::orm::sqlite::SqliteAdapter;
    /// let adapter = SqliteAdapter::memory().unwrap();
    /// assert_eq!(adapter.path(), Some(":memory:"));
    /// ```
    pub fn memory() -> Result<SqliteAdapter> {
        SqliteAdapter::connect(Path::new(":memory:"), "sqlite::memory:".to_string())
    }

    fn connect(path: &Path, description: String) -> Result<SqliteAdapter> {
        let conn = Connection::open(path).map_err(sqlite_error)?;
        // Wait instead of failing when another writer holds the file, and let
        // SQLite do its own journaling; both are what a web app wants.
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        // SQLite reads a double-quoted identifier it does not know as a
        // *string literal* unless this is turned off, so `WHERE "nope" = 'nope'`
        // would match every row. A typo must be an error, not a filter that
        // lets everything through.
        for setting in [
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DML,
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DDL,
        ] {
            let _ = conn.set_db_config(setting, false);
        }
        register_like_function(&conn)?;
        let in_memory = path == Path::new(":memory:");
        if !in_memory {
            let _ = conn.pragma_update(None, "journal_mode", "WAL");
        }
        let mut schema_cache = SchemaCache::default();
        schema_cache.set_verify_version(!in_memory);
        Ok(SqliteAdapter {
            conn: Arc::new(Mutex::new(conn)),
            schema_cache: Arc::new(Mutex::new(schema_cache)),
            description,
            in_memory,
            transaction_depth: Arc::new(AtomicU32::new(0)),
            needs_recovery: Arc::new(AtomicBool::new(false)),
        })
    }

    /// The file this adapter writes to, when it is a file.
    ///
    /// ```
    /// # use iron::orm::sqlite::SqliteAdapter;
    /// assert_eq!(SqliteAdapter::memory().unwrap().path(), Some(":memory:"));
    /// ```
    pub fn path(&self) -> Option<&str> {
        self.description.strip_prefix("sqlite:")
    }

    /// Run one read-only SQL statement with bound parameters.
    ///
    /// This is a raw escape hatch: the SQL is the caller's responsibility,
    /// while every value in `params` is bound, never interpolated. One JSON
    /// object is returned per row, keyed by the column names SQLite reports.
    /// A statement with no result columns (an `INSERT`, `UPDATE` or DDL) is
    /// an error; use the typed query builder for writes.
    ///
    /// ```
    /// # use iron::orm::sqlite::SqliteAdapter;
    /// # use serde_json::json;
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let adapter = SqliteAdapter::memory()?;
    /// let rows = adapter
    ///     .select_raw("SELECT ? AS answer", vec![json!(42)])
    ///     .await?;
    /// assert_eq!(rows[0]["answer"], json!(42));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn select_raw(
        &self,
        sql: &str,
        params: Vec<Json>,
    ) -> Result<Vec<JsonMap<String, Json>>> {
        let sql = sql.to_string();
        self.with(move |conn| {
            let mut statement = conn.prepare(&sql).map_err(sqlite_error)?;
            let columns: Vec<String> = statement
                .column_names()
                .into_iter()
                .map(str::to_string)
                .collect();
            if columns.is_empty() {
                return Err(Error::database(
                    "select_raw needs a statement that returns columns",
                ));
            }
            // `INSERT ... RETURNING` has columns but still writes. The SQLite
            // statement flag is the authority, not the shape of the text.
            if !statement.readonly() {
                return Err(Error::database("select_raw only runs read-only statements"));
            }
            let mut rows = statement
                .query(rusqlite::params_from_iter(params.iter().map(bind)))
                .map_err(sqlite_error)?;
            let mut out = Vec::new();
            while let Some(row) = rows.next().map_err(sqlite_error)? {
                let mut object = JsonMap::with_capacity(columns.len());
                for (index, name) in columns.iter().enumerate() {
                    let value: rusqlite::types::Value = row.get(index).map_err(sqlite_error)?;
                    object.insert(name.clone(), value_from(&value, None));
                }
                out.push(object);
            }
            Ok(out)
        })
        .await
    }

    /// Run `work` holding the connection.
    ///
    /// A file database goes to the blocking pool. A private in-memory database
    /// runs inline: its statements are short, and the handoff costs more than
    /// the statement. A large in-memory query can block a runtime worker.
    async fn with<T, F>(&self, work: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
    {
        if self.in_memory {
            let guard = self
                .conn
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if recover_if_needed(
                &guard,
                self.transaction_depth.as_ref(),
                &self.needs_recovery,
            ) {
                if let Ok(mut cache) = self.schema_cache.lock() {
                    cache.clear();
                }
            }
            return work(&guard);
        }
        let conn = self.conn.clone();
        let schema_cache = self.schema_cache.clone();
        let depth = self.transaction_depth.clone();
        let needs_recovery = self.needs_recovery.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if recover_if_needed(&guard, depth.as_ref(), &needs_recovery) {
                if let Ok(mut cache) = schema_cache.lock() {
                    cache.clear();
                }
            }
            work(&guard)
        })
        .await
        .map_err(|err| Error::database(format!("sqlite worker failed: {err}")))?
    }

    /// Find one row as a typed model without a JSON map per row.
    pub(crate) async fn find_typed<M: Model>(&self, table: &str, id: i64) -> Result<Option<M>> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| find_typed_sync::<M>(conn, &table, id, cache))
            .await
    }

    /// Select rows into typed models without a JSON map per row.
    ///
    /// This is the internal spike seam used by `QueryBuilder::all`,
    /// `first` and `last` when the handle owns this adapter. A model that does
    /// not override `Model::from_sql_row` keeps the JSON path.
    pub(crate) async fn select_typed<M: Model>(
        &self,
        table: &str,
        query: &Query,
    ) -> Result<Vec<M>> {
        let table = table.to_string();
        let query = query.clone();
        self.with_schema(move |conn, cache| select_typed_sync::<M>(conn, &table, &query, cache))
            .await
    }

    /// Run `work` with the connection and its schema memo. A file database
    /// goes to the blocking pool; a private memory database runs inline. The
    /// lock order is always connection, then cache.
    async fn with_schema<T, F>(&self, work: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection, &mut SchemaCache) -> Result<T> + Send + 'static,
    {
        if self.in_memory {
            let guard = self
                .conn
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut cache = self
                .schema_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if recover_if_needed(
                &guard,
                self.transaction_depth.as_ref(),
                &self.needs_recovery,
            ) {
                cache.clear();
            }
            return work(&guard, &mut cache);
        }
        let conn = self.conn.clone();
        let cache = self.schema_cache.clone();
        let depth = self.transaction_depth.clone();
        let needs_recovery = self.needs_recovery.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut cache = cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if recover_if_needed(&guard, depth.as_ref(), &needs_recovery) {
                cache.clear();
            }
            work(&guard, &mut cache)
        })
        .await
        .map_err(|err| Error::database(format!("sqlite worker failed: {err}")))?
    }

    /// Abort a transaction whose future was dropped. `Drop` cannot await, so
    /// this tries the connection once; if it is busy, `needs_recovery` stays
    /// set and the next operation rolls back before doing anything else.
    fn abort_open_transaction(&self, nested: bool) {
        // Called only when a transaction was dropped before commit/rollback.
        self.needs_recovery.store(true, Ordering::SeqCst);
        let Ok(conn) = self.conn.try_lock() else {
            return;
        };
        let depth = self.transaction_depth.load(Ordering::SeqCst);
        if depth == 0 {
            self.needs_recovery.store(false, Ordering::SeqCst);
            return;
        }
        let rolled_back = if nested && depth > 1 {
            let savepoint = format!("iron_sp_{depth}");
            conn.execute_batch(&format!(
                "ROLLBACK TO SAVEPOINT {savepoint}; RELEASE SAVEPOINT {savepoint}"
            ))
            .is_ok()
        } else {
            conn.execute_batch("ROLLBACK").is_ok()
        };
        if !rolled_back {
            return;
        }
        if nested && depth > 1 {
            self.transaction_depth.fetch_sub(1, Ordering::SeqCst);
        } else {
            self.transaction_depth.store(0, Ordering::SeqCst);
        }
        conn.flush_prepared_statement_cache();
        if let Ok(mut cache) = self.schema_cache.lock() {
            cache.clear();
        }
        self.needs_recovery.store(false, Ordering::SeqCst);
    }
}

/// Roll back a connection left inside a transaction by a dropped future. This
/// is the fallback when the synchronous `Drop` abort could not take the lock.
fn recover_if_needed(conn: &Connection, depth: &AtomicU32, flag: &AtomicBool) -> bool {
    if !flag.load(Ordering::SeqCst) {
        return false;
    }
    let _ = conn.execute_batch("ROLLBACK");
    depth.store(0, Ordering::SeqCst);
    flag.store(false, Ordering::SeqCst);
    conn.flush_prepared_statement_cache();
    true
}

#[async_trait]
impl Adapter for SqliteAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        let schema = schema.clone();
        self.with_schema(move |conn, cache| {
            let result = ensure_table_sync(conn, &schema);
            // The migration may have added a column, so no row operation may
            // keep using an older shape or a cached statement's old column
            // list.
            cache.clear();
            conn.flush_prepared_statement_cache();
            result
        })
        .await
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| insert_sync(conn, &table, row, cache))
            .await
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| update_sync(conn, &table, id, changes, cache))
            .await
    }

    async fn update_discarding_row(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<()> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| {
            update_discarding_row_sync(conn, &table, id, changes, cache)
        })
        .await
    }

    async fn update_where(
        &self,
        table: &str,
        query: &Query,
        changes: JsonMap<String, Json>,
    ) -> Result<u64> {
        let table = table.to_string();
        let query = query.clone();
        self.with_schema(move |conn, cache| update_where_sync(conn, &table, &query, changes, cache))
            .await
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        let table = table.to_string();
        self.with(move |conn| {
            let sql = format!(
                "DELETE FROM {} WHERE {} = ?1",
                quote_ident(&table),
                quote_ident("id")
            );
            let deleted = conn.execute(&sql, [id]).map_err(sqlite_error)?;
            Ok(deleted > 0)
        })
        .await
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| find_sync(conn, &table, id, cache))
            .await
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        let table = table.to_string();
        let query = query.clone();
        self.with_schema(move |conn, cache| select_sync(conn, &table, &query, cache))
            .await
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        let table = table.to_string();
        let query = query.clone();
        self.with(move |conn| count_sync(conn, &table, &query))
            .await
    }

    async fn count_distinct(
        &self,
        table: &str,
        query: &Query,
        column: Option<&str>,
    ) -> Result<u64> {
        let table = table.to_string();
        let query = query.clone();
        let column = column.map(str::to_string);
        self.with(move |conn| count_distinct_sync(conn, &table, &query, column.as_deref()))
            .await
    }

    async fn insert_many(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| insert_many_sync(conn, &table, rows, cache))
            .await
    }

    async fn upsert_many(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| upsert_many_sync(conn, &table, rows, cache))
            .await
    }

    async fn project(
        &self,
        table: &str,
        query: &Query,
        columns: &[String],
        distinct: bool,
    ) -> Result<Vec<Vec<Json>>> {
        let table = table.to_string();
        let query = query.clone();
        let columns = columns.to_vec();
        self.with_schema(move |conn, cache| {
            project_sync(conn, &table, &query, &columns, distinct, cache)
        })
        .await
    }

    async fn aggregate(
        &self,
        table: &str,
        query: &Query,
        column: &str,
        function: Aggregate,
    ) -> Result<Option<Json>> {
        let table = table.to_string();
        let query = query.clone();
        let column = column.to_string();
        self.with_schema(move |conn, cache| {
            aggregate_sync(conn, &table, &query, &column, function, cache)
        })
        .await
    }

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        let table = table.to_string();
        let query = query.clone();
        self.with(move |conn| delete_where_sync(conn, &table, &query))
            .await
    }

    async fn drop_table(&self, table: &str) -> Result<()> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| {
            cache.clear();
            conn.flush_prepared_statement_cache();
            conn.execute_batch(&format!("DROP TABLE IF EXISTS {}", quote_ident(&table)))
                .map_err(sqlite_error)
        })
        .await
    }

    async fn tables(&self) -> Result<Vec<String>> {
        self.with(|conn| {
            let mut statement = conn
                .prepare_cached(
                    "SELECT name FROM sqlite_master WHERE type = 'table' \
                     AND name NOT LIKE 'sqlite_%' ORDER BY name",
                )
                .map_err(sqlite_error)?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(sqlite_error)?;
            let mut tables = Vec::new();
            for row in rows {
                tables.push(row.map_err(sqlite_error)?);
            }
            Ok(tables)
        })
        .await
    }

    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        let table = table.to_string();
        self.with_schema(move |conn, cache| {
            cache
                .schema(conn, &table)
                .map(|schema| schema.map(|schema| (*schema).clone()))
        })
        .await
    }

    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        let table = table.to_string();
        let index = index.clone();
        self.with(move |conn| create_index_sync(conn, &table, &index))
            .await
    }

    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        let table = table.to_string();
        let name = name.to_string();
        self.with(move |conn| drop_index_sync(conn, &table, &name))
            .await
    }

    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        let table = table.to_string();
        self.with(move |conn| indexes_sync(conn, &table)).await
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        let table = table.to_string();
        self.with(move |conn| restore_rows_sync(conn, &table, rows))
            .await
    }

    fn supports_transactions(&self) -> bool {
        true
    }

    async fn begin_transaction(&self, nested: bool) -> Result<()> {
        // A dropped transaction may have left the connection inside BEGIN.
        // `with_schema` runs the recovery and clears the cached schema.
        if self.needs_recovery.load(Ordering::SeqCst) {
            self.with_schema(|_conn, _cache| Ok(())).await?;
        }
        let depth = self.transaction_depth.fetch_add(1, Ordering::SeqCst) + 1;
        let result = self
            .with(move |conn| {
                let sql = if nested {
                    format!("SAVEPOINT iron_sp_{depth}")
                } else {
                    "BEGIN IMMEDIATE".to_string()
                };
                conn.execute_batch(&sql).map_err(sqlite_error)
            })
            .await;
        if result.is_err() {
            self.transaction_depth.fetch_sub(1, Ordering::SeqCst);
        }
        result
    }

    async fn commit_transaction(&self, nested: bool) -> Result<()> {
        let depth = self.transaction_depth.load(Ordering::SeqCst);
        if depth == 0 || nested != (depth > 1) {
            return Err(Error::database(
                "commit_transaction does not match the open transaction",
            ));
        }
        let sql = if nested {
            format!("RELEASE SAVEPOINT iron_sp_{depth}")
        } else {
            "COMMIT".to_string()
        };
        self.with(move |conn| conn.execute_batch(&sql).map_err(sqlite_error))
            .await?;
        self.transaction_depth.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }

    async fn rollback_transaction(&self, nested: bool) -> Result<()> {
        let depth = self.transaction_depth.load(Ordering::SeqCst);
        if depth == 0 || nested != (depth > 1) {
            return Err(Error::database(
                "rollback_transaction does not match the open transaction",
            ));
        }
        // A rollback can undo a CREATE TABLE, so the schema memo and the
        // prepared statements may both describe a table that no longer
        // exists. Clearing them makes the next operation read SQLite again.
        self.with_schema(move |conn, cache| {
            if nested {
                let savepoint = format!("iron_sp_{depth}");
                conn.execute_batch(&format!("ROLLBACK TO SAVEPOINT {savepoint}"))
                    .map_err(sqlite_error)?;
                conn.execute_batch(&format!("RELEASE SAVEPOINT {savepoint}"))
                    .map_err(sqlite_error)?;
            } else {
                conn.execute_batch("ROLLBACK").map_err(sqlite_error)?;
            }
            cache.clear();
            conn.flush_prepared_statement_cache();
            Ok(())
        })
        .await?;
        self.transaction_depth.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }

    fn abort_transaction(&self, nested: bool) {
        self.abort_open_transaction(nested);
    }

    fn describe(&self) -> String {
        self.description.clone()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod raw_sql_tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn select_raw_binds_parameters_and_uses_column_names() {
        let adapter = SqliteAdapter::memory().unwrap();
        let rows = adapter
            .select_raw("SELECT ? AS answer, 'x' AS label", vec![json!(42)])
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["answer"], json!(42));
        assert_eq!(rows[0]["label"], json!("x"));
    }

    #[tokio::test]
    async fn select_raw_rejects_a_syntax_error() {
        let adapter = SqliteAdapter::memory().unwrap();
        assert!(adapter.select_raw("SELECT FROM", vec![]).await.is_err());
    }

    #[tokio::test]
    async fn select_raw_rejects_a_statement_without_columns() {
        let adapter = SqliteAdapter::memory().unwrap();
        adapter
            .with(|conn| {
                conn.execute_batch("CREATE TABLE posts (id INTEGER)")
                    .map_err(sqlite_error)
            })
            .await
            .unwrap();
        let error = adapter
            .select_raw("INSERT INTO posts DEFAULT VALUES", vec![])
            .await
            .unwrap_err();
        assert!(error.message().contains("returns columns"), "{error}");
    }

    #[tokio::test]
    async fn select_raw_rejects_a_write_that_returns_rows() {
        let adapter = SqliteAdapter::memory().unwrap();
        adapter
            .with(|conn| {
                conn.execute_batch("CREATE TABLE posts (id INTEGER)")
                    .map_err(sqlite_error)
            })
            .await
            .unwrap();
        let error = adapter
            .select_raw("INSERT INTO posts (id) VALUES (1) RETURNING id", vec![])
            .await
            .unwrap_err();
        assert!(error.message().contains("read-only"), "{error}");
        assert_eq!(
            adapter
                .select_raw("SELECT COUNT(*) AS n FROM posts", vec![])
                .await
                .unwrap()[0]["n"],
            json!(0)
        );
    }
}
