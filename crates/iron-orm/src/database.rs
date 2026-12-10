//! The handle's own state: the adapter every clone shares, the write lock
//! that serialises writers, and the depth that makes a nested transaction a
//! savepoint. The transactions themselves are in `transaction`, and the
//! associations in `associations`.

use std::sync::Arc;

#[cfg(feature = "mysql")]
use super::mysql;
#[cfg(feature = "postgres")]
use super::postgres;
#[cfg(feature = "sqlite")]
use super::sqlite;
use super::{file, memory, Adapter, Migration, Migrator, Model, Query};
use iron_foundation::error::Result;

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
    /// How many transactions this handle is inside.
    ///
    /// A handle at depth 0 takes the write lock for each write. A handle
    /// inside a transaction already holds it and must not take it again:
    /// `tokio`'s mutex is not reentrant, so doing that would wait on
    /// itself forever. That is also what makes a nested transaction a
    /// savepoint instead of a deadlock.
    depth: u32,
}

impl Database {
    fn from_adapter(adapter: Arc<dyn Adapter>) -> Database {
        Database {
            adapter,
            transactions: Arc::new(tokio::sync::Mutex::new(())),
            depth: 0,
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
            depth: self.depth + 1,
        }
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
        Ok(Database::from_adapter(Arc::new(
            sqlite::SqliteAdapter::open(path)?,
        )))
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
        Ok(Database::from_adapter(Arc::new(
            sqlite::SqliteAdapter::memory()?,
        )))
    }

    /// A PostgreSQL database, from a libpq-style connection string.
    ///
    /// The connection is opened once and shared by every clone of this
    /// handle. TLS is not negotiated by this adapter; put the server behind a
    /// tunnel, or a proxy that terminates TLS, when the network is not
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
    /// The connection is opened once and shared by every clone of this
    /// handle. TLS is not negotiated by this adapter; put the server behind a
    /// tunnel, or a proxy that terminates TLS, when the network is not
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
    /// The inherent method has a concrete future. That future is `Send` when
    /// the model is, so generic code in a `Send` context can save a row
    /// without naming the trait's `async fn` future, which carries no `Send`
    /// bound of its own.
    ///
    /// ```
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
    /// assert!(post.id.is_some());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn save<M: Model>(&self, model: &mut M) -> Result<()> {
        super::callbacks::save(model, self).await
    }

    /// Delete a model with the same callbacks as [`Model::destroy`].
    ///
    /// Returns `false` when the record was never persisted. Like
    /// [`Database::save`], the inherent method gives generic callers a
    /// concrete `Send` future.
    ///
    /// ```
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
    /// assert!(db.destroy(&mut post).await?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn destroy<M: Model>(&self, model: &mut M) -> Result<bool> {
        super::callbacks::destroy(model, self).await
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
