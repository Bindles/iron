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
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rusqlite::Connection;
use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Adapter, Index, Query, TableSchema};
use crate::error::{Error, Result};

mod rows;
mod schema;
mod sql;

use rows::{
    count_sync, delete_where_sync, find_sync, insert_sync, restore_rows_sync, select_sync,
    update_sync, update_where_sync,
};
use schema::{create_index_sync, drop_index_sync, ensure_table_sync, indexes_sync, SchemaCache};
use sql::{quote_ident, register_like_function, sqlite_error};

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
            return work(&guard);
        }
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            work(&guard)
        })
        .await
        .map_err(|err| Error::database(format!("sqlite worker failed: {err}")))?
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
            return work(&guard, &mut cache);
        }
        let conn = self.conn.clone();
        let cache = self.schema_cache.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut cache = cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            work(&guard, &mut cache)
        })
        .await
        .map_err(|err| Error::database(format!("sqlite worker failed: {err}")))?
    }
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

    fn describe(&self) -> String {
        self.description.clone()
    }
}

#[cfg(test)]
mod tests;
