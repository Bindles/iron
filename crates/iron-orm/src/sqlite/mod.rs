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
//! - **Reading and writing block.** `rusqlite` is synchronous, so every
//!   operation runs on `tokio`'s blocking pool rather than stalling the
//!   reactor. The connection itself is behind a mutex, which serialises
//!   statements the way a single-connection pool would. The five-second
//!   busy timeout is requested, not guaranteed: if SQLite refuses it, the
//!   connection continues with SQLite's default timeout.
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
use iron_foundation::error::{Error, Result};

mod rows;
mod schema;
mod sql;

use rows::{
    count_sync, delete_where_sync, find_sync, insert_sync, restore_rows_sync, select_sync,
    update_sync, update_where_sync,
};
use schema::{create_index_sync, drop_index_sync, ensure_table_sync, indexes_sync, schema_sync};
use sql::{quote_ident, register_like_function, sqlite_error};

/// An [`Adapter`] backed by SQLite.
///
/// Cheap to clone: clones share one connection, and therefore one database.
///
/// ```
/// # use iron_orm::{Adapter, sqlite::SqliteAdapter};
/// let adapter = SqliteAdapter::memory().unwrap();
/// assert_eq!(adapter.describe(), "sqlite::memory:");
/// ```
#[derive(Debug, Clone)]
pub struct SqliteAdapter {
    conn: Arc<Mutex<Connection>>,
    description: String,
}

impl SqliteAdapter {
    /// Open (or create) a database file.
    ///
    /// ```no_run
    /// # use iron_orm::sqlite::SqliteAdapter;
    /// # fn main() -> iron_orm::Result<()> {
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
    /// # use iron_orm::sqlite::SqliteAdapter;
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
        if path != Path::new(":memory:") {
            let _ = conn.pragma_update(None, "journal_mode", "WAL");
        }
        Ok(SqliteAdapter {
            conn: Arc::new(Mutex::new(conn)),
            description,
        })
    }

    /// The file this adapter writes to, when it is a file.
    ///
    /// ```
    /// # use iron_orm::sqlite::SqliteAdapter;
    /// assert_eq!(SqliteAdapter::memory().unwrap().path(), Some(":memory:"));
    /// ```
    pub fn path(&self) -> Option<&str> {
        self.description.strip_prefix("sqlite:")
    }

    /// Run `work` on the blocking pool, holding the connection.
    ///
    /// This is the whole of the async story for this adapter: `rusqlite` is
    /// synchronous, and a statement must not run on a reactor thread.
    async fn with<T, F>(&self, work: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            work(&guard)
        })
        .await
        .map_err(|err| Error::database(format!("sqlite worker failed: {err}")))?
    }
}

#[async_trait]
impl Adapter for SqliteAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        let schema = schema.clone();
        self.with(move |conn| ensure_table_sync(conn, &schema))
            .await
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let table = table.to_string();
        self.with(move |conn| insert_sync(conn, &table, row)).await
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let table = table.to_string();
        self.with(move |conn| update_sync(conn, &table, id, changes))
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
        self.with(move |conn| update_where_sync(conn, &table, &query, changes))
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
        self.with(move |conn| find_sync(conn, &table, id)).await
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        let table = table.to_string();
        let query = query.clone();
        self.with(move |conn| select_sync(conn, &table, &query))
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
        self.with(move |conn| {
            conn.execute_batch(&format!("DROP TABLE IF EXISTS {}", quote_ident(&table)))
                .map_err(sqlite_error)
        })
        .await
    }

    async fn tables(&self) -> Result<Vec<String>> {
        self.with(|conn| {
            let mut statement = conn
                .prepare(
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
        self.with(move |conn| schema_sync(conn, &table)).await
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
