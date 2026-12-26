//! The handle's own state: the adapter every clone shares, the write lock
//! that serialises writers, and the depth that makes a nested transaction a
//! savepoint. The transactions themselves are in `transaction`, and the
//! associations in `associations`.

use std::sync::Arc;

use super::callbacks::CallbackQueue;
#[cfg(feature = "mysql")]
use super::mysql;
#[cfg(feature = "postgres")]
use super::postgres;
#[cfg(feature = "sqlite")]
use super::sqlite;
use super::{file, memory, Adapter, Index, Migration, Migrator, Model, Query, TableSchema};
use crate::{Error, Result};

/// A database handle. Cheap to clone; the adapter is shared.
///
/// Up to five adapters ship: [`Database::memory`], [`Database::file`],
/// `Database::sqlite`, `Database::postgres` and `Database::mysql`. The three SQL
/// ones are behind the default-on `sqlite`, `postgres` and `mysql` features; a
/// build with none of them has the memory and file adapters only. They are
/// interchangeable because every operation is expressed through
/// [`Adapter`], including [`Database::transaction`] and
/// [`Database::preload`].
///
/// ```
/// # use iron_orm::{Adapter, Database};
/// let db = Database::memory();
/// assert!(db.adapter().describe().starts_with("memory"));
/// ```
#[derive(Clone)]
pub struct Database {
    adapter: Arc<dyn Adapter>,
    /// Serialises writers: one transaction or one write at a time, so a
    /// rollback cannot erase a write that was committed while it ran.
    transactions: Arc<tokio::sync::Mutex<()>>,
    /// Pending `after_commit` / `after_rollback` callbacks for open
    /// transactions. Shared by every clone and nested handle.
    callbacks: Arc<CallbackQueue>,
    /// How many transactions this handle is inside.
    ///
    /// A handle at depth 0 takes the write lock for each write. A handle
    /// inside a transaction already holds it and must not take it again:
    /// `tokio`'s mutex is not reentrant, so doing that would wait on
    /// itself forever. That is also what makes a nested transaction a
    /// savepoint instead of a deadlock.
    depth: u32,
    /// The concrete SQLite adapter, when this handle owns one. The typed-row
    /// path needs the concrete type because `Adapter` is object-safe; a handle
    /// built from an arbitrary `Arc<dyn Adapter>` leaves this empty and keeps
    /// the JSON boundary.
    #[cfg(feature = "sqlite")]
    sqlite: Option<Arc<sqlite::SqliteAdapter>>,
}

impl Database {
    pub(super) fn from_adapter(adapter: Arc<dyn Adapter>) -> Database {
        let adapter = crate::observer::wrap_adapter(adapter);
        Database {
            adapter,
            transactions: Arc::new(tokio::sync::Mutex::new(())),
            callbacks: Arc::new(CallbackQueue::new()),
            depth: 0,
            #[cfg(feature = "sqlite")]
            sqlite: None,
        }
    }

    #[cfg(feature = "sqlite")]
    fn from_sqlite(adapter: sqlite::SqliteAdapter) -> Database {
        let mut database = Database::from_adapter(Arc::new(adapter.clone()));
        database.sqlite = Some(Arc::new(adapter));
        database
    }

    /// The concrete adapter for the typed-row seam, when one is attached.
    #[cfg(feature = "sqlite")]
    pub(crate) fn sqlite_adapter(&self) -> Option<&sqlite::SqliteAdapter> {
        self.sqlite.as_deref()
    }

    /// A handle whose auth tables (`users`, `auth_tokens`, `auth_api_tokens`
    /// and `auth_totp`) use `prefix`.
    ///
    /// Shared tables such as `audit_events` and application tables keep their
    /// names. The prefixed handle uses the JSON adapter path so it works on
    /// every backend; auth tables are small and the SQL hot paths stay on the
    /// application's raw handle.
    pub fn with_table_prefix(&self, prefix: &str) -> Database {
        if prefix.is_empty() {
            return self.clone();
        }
        Database {
            adapter: Arc::new(super::prefix::PrefixedAdapter::new(
                self.adapter.clone(),
                prefix,
            )),
            transactions: self.transactions.clone(),
            callbacks: self.callbacks.clone(),
            depth: self.depth,
            #[cfg(feature = "sqlite")]
            sqlite: None,
        }
    }

    /// This handle, marked as being one transaction deeper.
    ///
    /// The clone shares the adapter and the write lock, so its writes are the
    /// writes a rollback would undo; only its depth changes.
    pub(super) fn nested(&self) -> Database {
        Database {
            adapter: self.adapter.clone(),
            transactions: self.transactions.clone(),
            callbacks: self.callbacks.clone(),
            depth: self.depth + 1,
            #[cfg(feature = "sqlite")]
            sqlite: self.sqlite.clone(),
        }
    }

    /// Whether this handle is already inside a transaction.
    ///
    /// A transaction on such a handle is a savepoint: the write lock is held
    /// by the outer transaction and must not be taken again.
    pub(super) fn is_nested(&self) -> bool {
        self.depth > 0
    }

    /// The queue that defers `after_commit` and `after_rollback` until the
    /// enclosing transaction has an outcome.
    pub(super) fn callbacks(&self) -> &CallbackQueue {
        &self.callbacks
    }

    /// Hold the write lock, unless this handle is already inside a
    /// transaction that holds it.
    ///
    /// This is the whole of the serialisation story: every write this
    /// crate performs — `Model::save`, `Model::destroy`, `truncate`,
    /// `delete_all`, `update_all` and a migration run — takes this lock,
    /// and a transaction holds it for its whole closure. Two writers are
    /// therefore never interleaved, which is what makes a rollback exact.
    /// A write that goes straight to an [`Adapter`], bypassing this
    /// handle, is outside that promise.
    pub(crate) async fn writing(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        if self.depth > 0 {
            None
        } else {
            Some(self.transactions.lock().await)
        }
    }

    /// An in-memory database. Ideal for tests and for getting started.
    ///
    /// ```
    /// # use iron_orm::Database;
    /// let db = Database::memory();
    /// ```
    pub fn memory() -> Database {
        Database::from_adapter(Arc::new(memory::MemoryAdapter::new()))
    }

    /// A JSON-file database that reloads its contents on boot and writes
    /// atomically after every mutation.
    ///
    /// ```no_run
    /// # use iron_orm::Database;
    /// # fn main() -> iron_orm::Result<()> {
    /// let db = Database::file("db/development.json")?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn file(path: impl AsRef<std::path::Path>) -> Result<Database> {
        Ok(Database::from_adapter(Arc::new(file::FileAdapter::open(
            path,
        )?)))
    }

    /// A SQLite database. Real SQL, parameterised queries and a schema read
    /// back from the database itself; see [`sqlite`].
    ///
    /// ```no_run
    /// # use iron_orm::Database;
    /// # fn main() -> iron_orm::Result<()> {
    /// let db = Database::sqlite("db/development.sqlite3")?;
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "sqlite")]
    pub fn sqlite(path: impl AsRef<std::path::Path>) -> Result<Database> {
        Ok(Database::from_sqlite(sqlite::SqliteAdapter::open(path)?))
    }

    /// A SQLite database held entirely in memory, which is useful in tests
    /// that want SQL rather than a JSON file.
    ///
    /// ```
    /// # use iron_orm::Database;
    /// # fn main() -> iron_orm::Result<()> {
    /// let db = Database::sqlite_memory()?;
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "sqlite")]
    pub fn sqlite_memory() -> Result<Database> {
        Ok(Database::from_sqlite(sqlite::SqliteAdapter::memory()?))
    }

    /// A PostgreSQL database, from a libpq-style connection string.
    ///
    /// The adapter owns a bounded connection pool; every clone of this handle
    /// shares it. TLS is not negotiated by this adapter; put the server behind
    /// a tunnel, or a proxy that terminates TLS, when the network is not
    /// trusted.
    ///
    /// ```no_run
    /// # use iron_orm::Database;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::postgres("postgresql://postgres@127.0.0.1:5432/blog").await?;
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "postgres")]
    pub async fn postgres(url: impl AsRef<str>) -> Result<Database> {
        Ok(Database::from_adapter(Arc::new(
            postgres::PostgresAdapter::connect(url.as_ref()).await?,
        )))
    }

    /// A MySQL or MariaDB database, from a MySQL URL.
    ///
    /// The adapter owns a bounded connection pool; every clone of this handle
    /// shares it. TLS is not negotiated by this adapter; put the server behind
    /// a tunnel, or a proxy that terminates TLS, when the network is not
    /// trusted.
    ///
    /// ```no_run
    /// # use iron_orm::Database;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::mysql("mysql://root@127.0.0.1:3306/blog").await?;
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "mysql")]
    pub async fn mysql(url: impl AsRef<str>) -> Result<Database> {
        Ok(Database::from_adapter(Arc::new(
            mysql::MysqlAdapter::connect(url.as_ref()).await?,
        )))
    }

    /// An in-memory database for a specific environment, keeping the same
    /// shape as [`Database::file`].
    ///
    /// ```
    /// # use iron_orm::Database;
    /// let db = Database::in_memory();
    /// ```
    pub fn in_memory() -> Database {
        Database::memory()
    }

    /// A handle over an application-supplied adapter.
    ///
    /// ```
    /// # use std::sync::Arc;
    /// # use iron_orm::{Database, memory::MemoryAdapter};
    /// let db = Database::with_adapter(Arc::new(MemoryAdapter::new()));
    /// ```
    pub fn with_adapter(adapter: Arc<dyn Adapter>) -> Database {
        Database::from_adapter(adapter)
    }

    /// The adapter this handle writes through.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Database};
    /// let db = Database::memory();
    /// assert!(db.adapter().describe().starts_with("memory"));
    /// ```
    pub fn adapter(&self) -> &dyn Adapter {
        self.adapter.as_ref()
    }

    /// Run pending migrations, returning the versions that were applied.
    ///
    /// ```
    /// # use iron_orm::Database;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let applied = db.migrate(&[]).await?;
    /// assert!(applied.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn migrate(&self, migrations: &[Migration]) -> Result<Vec<String>> {
        Migrator::new(migrations.to_vec()).run(self).await
    }

    /// Every table that exists.
    ///
    /// ```
    /// # use iron_orm::Database;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let tables = Database::memory().tables().await?;
    /// assert!(tables.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn tables(&self) -> Result<Vec<String>> {
        self.adapter.tables().await
    }

    /// Delete every row in a model's table (Rails' `delete_all`, and the basis
    /// of test fixtures).
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let deleted = db.truncate::<Post>().await?;
    /// assert_eq!(deleted, 0);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn truncate<M: Model>(&self) -> Result<u64> {
        let _writing = self.writing().await;
        self.adapter()
            .delete_where(&M::table_name(), &Query::new())
            .await
    }

    /// Save a model with the same callbacks and timestamps as [`Model::save`].
    ///
    /// The inherent method gives a generic caller a concrete `Send` future;
    /// a trait `async fn` does not promise one. An admin or another generic
    /// tool uses this instead of `row.save(db)`.
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// db.save(&mut post).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn save<M: Model>(&self, model: &mut M) -> Result<()> {
        super::callbacks::save(model, self).await
    }

    /// Delete a model with the same callbacks as [`Model::destroy`].
    ///
    /// Returns `false` when the record was never persisted.
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// assert!(!db.destroy(&mut post).await?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn destroy<M: Model>(&self, model: &mut M) -> Result<bool> {
        super::callbacks::destroy(model, self).await
    }

    /// A schema-only dump of every table and its indexes.
    ///
    /// The shape is `{"tables": {name: {"schema": ..., "indexes": [...]}}}`.
    /// It holds no rows, so it is the schema half of a backup: pair it with the
    /// data you already keep, or use it to create an empty database with the
    /// same shape. Tables are sorted by name.
    ///
    /// ```
    /// # use iron_orm::Database;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let dump = Database::memory().schema_dump().await?;
    /// assert!(dump["tables"].is_object());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn schema_dump(&self) -> Result<serde_json::Value> {
        let mut tables = self.adapter.tables().await?;
        tables.sort();
        let mut dumped = serde_json::Map::new();
        for table in tables {
            let schema =
                self.adapter.schema(&table).await?.ok_or_else(|| {
                    Error::database(format!("table `{table}` has no schema to dump"))
                })?;
            let indexes = self.adapter.indexes(&table).await?;
            dumped.insert(
                table,
                serde_json::json!({"schema": schema, "indexes": indexes}),
            );
        }
        Ok(serde_json::json!({"tables": dumped}))
    }

    /// Create the tables and indexes in a [`Database::schema_dump`].
    ///
    /// It adds missing tables and indexes and leaves existing tables and rows
    /// alone. Running it twice is safe. A dump without an object under
    /// `"tables"` is refused before anything is written.
    ///
    /// ```
    /// # use iron_orm::Database;
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let source = Database::memory();
    /// let dump = source.schema_dump().await?;
    /// Database::memory().restore_schema(&dump).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn restore_schema(&self, dump: &serde_json::Value) -> Result<()> {
        let tables = dump
            .get("tables")
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| Error::database("a schema dump needs an object under `tables`"))?
            .clone();

        // One transaction: a bad later table or index leaves no earlier one
        // behind, and the restore takes the same writer lock as every write.
        self.transaction(|db| async move {
            for (table, entry) in &tables {
                let schema_value = entry.get("schema").ok_or_else(|| {
                    Error::database(format!("the schema dump for `{table}` has no `schema`"))
                })?;
                let mut schema: TableSchema = serde_json::from_value(schema_value.clone())
                    .map_err(|error| {
                        Error::database(format!(
                            "the schema dump for `{table}` is invalid: {error}"
                        ))
                    })?;
                // The map key is the table that exists; the embedded name is
                // only a hint, so a moved dump cannot create a second table by
                // accident.
                schema.name = table.clone();
                db.adapter().ensure_table(&schema).await?;

                let indexes: Vec<Index> = match entry.get("indexes") {
                    Some(value) => serde_json::from_value(value.clone()).map_err(|error| {
                        Error::database(format!("the index dump for `{table}` is invalid: {error}"))
                    })?,
                    None => Vec::new(),
                };
                let existing = db.adapter().indexes(table).await?;
                for index in indexes {
                    if let Some(current) = existing.iter().find(|it| it.name == index.name) {
                        if current.columns != index.columns || current.unique != index.unique {
                            return Err(Error::database(format!(
                                "index `{}` already exists with a different definition",
                                index.name
                            )));
                        }
                        continue;
                    }
                    db.adapter().create_index(table, &index).await?;
                }
            }
            Ok(())
        })
        .await
    }
}

impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Database")
            .field("adapter", &self.adapter.describe())
            .finish()
    }
}

impl Default for Database {
    fn default() -> Self {
        Database::memory()
    }
}

#[cfg(test)]
mod schema_dump_tests {
    use super::Database;
    use crate::{Column, ColumnType, Index, Query, TableSchema};
    use serde_json::json;

    fn posts_schema() -> TableSchema {
        let mut schema = TableSchema::new("posts");
        schema.push(Column {
            name: "id".to_string(),
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
            limit: None,
        });
        schema.push(Column {
            name: "title".to_string(),
            kind: ColumnType::Text,
            nullable: false,
            primary_key: false,
            limit: None,
        });
        schema
    }

    fn title_index() -> Index {
        Index {
            name: "index_posts_on_title".to_string(),
            columns: vec!["title".to_string()],
            unique: true,
        }
    }

    async fn round_trip(source: Database, fresh: Database) {
        source
            .adapter()
            .ensure_table(&posts_schema())
            .await
            .unwrap();
        source
            .adapter()
            .create_index("posts", &title_index())
            .await
            .unwrap();

        let dump = source.schema_dump().await.unwrap();
        restores_the_shape(&fresh, &dump).await;
    }

    async fn restores_the_shape(fresh: &Database, dump: &serde_json::Value) {
        fresh.restore_schema(dump).await.unwrap();
        let schema = fresh.adapter().schema("posts").await.unwrap().unwrap();
        assert_eq!(schema.name, "posts");
        assert!(schema.columns.iter().any(|column| column.name == "title"));
        // SQLite reads `BIGINT` back as `INTEGER`, so compare the dump to a
        // second dump, not to the schema this test asked for.
        assert_eq!(&fresh.schema_dump().await.unwrap(), dump);
        assert!(fresh
            .adapter()
            .indexes("posts")
            .await
            .unwrap()
            .iter()
            .any(|index| index.name == "index_posts_on_title" && index.unique));

        // A second restore is idempotent, and it must not delete a row.
        fresh
            .adapter()
            .insert(
                "posts",
                json!({"title": "kept"}).as_object().unwrap().clone(),
            )
            .await
            .unwrap();
        fresh.restore_schema(dump).await.unwrap();
        let rows = fresh
            .adapter()
            .select("posts", &Query::new())
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["title"], json!("kept"));
    }

    #[tokio::test]
    async fn schema_dump_round_trips_on_memory() {
        round_trip(Database::memory(), Database::memory()).await;
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn schema_dump_round_trips_on_sqlite() {
        round_trip(
            Database::sqlite_memory().unwrap(),
            Database::sqlite_memory().unwrap(),
        )
        .await;
    }

    async fn bad_later_table_rolls_back(fresh: Database) {
        let source = Database::memory();
        source
            .adapter()
            .ensure_table(&posts_schema())
            .await
            .unwrap();
        let mut dump = source.schema_dump().await.unwrap();
        // `tables` is sorted: `posts` is created first, then this entry fails
        // to deserialize. The restore must not leave `posts` behind.
        dump["tables"]["zz_bad"] = json!({"schema": "not a schema"});
        assert!(fresh.restore_schema(&dump).await.is_err());
        assert!(fresh.adapter().schema("posts").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_bad_later_table_rolls_the_restore_back_on_memory() {
        bad_later_table_rolls_back(Database::memory()).await;
    }

    #[cfg(feature = "sqlite")]
    #[tokio::test]
    async fn a_bad_later_table_rolls_the_restore_back_on_sqlite() {
        bad_later_table_rolls_back(Database::sqlite_memory().unwrap()).await;
    }

    #[tokio::test]
    async fn restore_rejects_a_dump_without_tables() {
        let db = Database::memory();
        assert!(db.restore_schema(&json!({"not_tables": {}})).await.is_err());
        assert!(db.restore_schema(&json!({"tables": []})).await.is_err());
    }
}
