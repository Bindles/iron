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
//!   the adapter.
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
//! - **One connection serves the adapter.** Every operation and every clone
//!   of the owning `Database` shares one `Client`; `tokio-postgres` pipelines
//!   statements, but a connection pool is a separate seam. A process that
//!   needs independent connections creates independent `Database` handles.
//! - **`boolean` has no ordering operators in SQL.** A `>`/`<` filter on a
//!   boolean column compares its `0`/`1` value, which is the order the other
//!   adapters use.
//! - **No TLS is negotiated.** `connect` uses `NoTls`; put the server behind
//!   a tunnel or a TLS-terminating proxy when the network is not trusted.
//! - **A JSON column is `JSONB`.** A string stored in a JSON column is still
//!   matched by a `LIKE` filter (the adapter tests `jsonb_typeof` first), and
//!   a structure round-trips as a structure.

use async_trait::async_trait;
use serde_json::{Map as JsonMap, Value as Json};
use tokio_postgres::Client;

use super::adapter::{Adapter, ColumnType, Index, Query, TableSchema};
use iron_foundation::error::{Error, Result};

mod rows;
mod schema;
mod sql;

use schema::{create_index, drop_index, ensure_table, indexes, schema_of, tables};

/// An [`Adapter`] backed by PostgreSQL.
///
/// One connection serves every operation and every clone of the [`Database`]
/// that owns the adapter; the connection task is spawned by
/// [`PostgresAdapter::connect`] and runs for as long as the adapter lives.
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
    client: Client,
    description: String,
}

impl PostgresAdapter {
    /// Open a connection from a libpq-style URL, such as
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
        let (client, connection) = config
            .connect(tokio_postgres::NoTls)
            .await
            .map_err(sql::pg_error)?;
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                eprintln!("postgres connection closed: {error}");
            }
        });
        Ok(PostgresAdapter {
            client,
            description,
        })
    }

    /// The connection this adapter uses, for an application that needs a
    /// statement the adapter does not expose.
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
        &self.client
    }
}

#[async_trait]
impl Adapter for PostgresAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        ensure_table(&self.client, schema).await
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        rows::insert(&self.client, table, row).await
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        rows::update(&self.client, table, id, changes).await
    }

    async fn update_where(
        &self,
        table: &str,
        query: &Query,
        changes: JsonMap<String, Json>,
    ) -> Result<u64> {
        rows::update_where(&self.client, table, query, changes).await
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        let sql = format!(
            "DELETE FROM {} WHERE {} = $1",
            sql::quote_ident(table),
            sql::quote_ident("id")
        );
        let deleted = self
            .client
            .execute(&sql, &[&id])
            .await
            .map_err(sql::pg_error)?;
        Ok(deleted > 0)
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        rows::find(&self.client, table, id).await
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        rows::select(&self.client, table, query).await
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        rows::count(&self.client, table, query).await
    }

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        rows::delete_where(&self.client, table, query).await
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        rows::restore_rows(&self.client, table, rows).await
    }

    async fn drop_table(&self, table: &str) -> Result<()> {
        self.client
            .batch_execute(&format!("DROP TABLE IF EXISTS {}", sql::quote_ident(table)))
            .await
            .map_err(sql::pg_error)
    }

    async fn tables(&self) -> Result<Vec<String>> {
        tables(&self.client).await
    }

    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        schema_of(&self.client, table).await
    }

    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        create_index(&self.client, table, index).await
    }

    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        drop_index(&self.client, table, name).await
    }

    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        indexes(&self.client, table).await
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
