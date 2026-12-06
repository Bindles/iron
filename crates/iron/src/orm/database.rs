//! The handle's own state: the adapter every clone shares, the write lock
//! that serialises writers, and the depth that makes a nested transaction a
//! savepoint. The transactions themselves are in `transaction`, and the
//! associations in `associations`.

use std::sync::Arc;

use super::{file, memory, sqlite, Adapter, Migration, Migrator, Model, Query};
use crate::error::Result;

/// A database handle. Cheap to clone; the adapter is shared.
///
/// Three adapters ship: [`Database::memory`], [`Database::file`] and
/// [`Database::sqlite`]. They are interchangeable because every operation is
/// expressed through [`Adapter`], including [`Database::transaction`] and
/// [`Database::preload`].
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
    pub fn memory() -> Database {
        Database::from_adapter(Arc::new(memory::MemoryAdapter::new()))
    }

    /// A JSON-file database that reloads its contents on boot and writes
    /// atomically after every mutation.
    pub fn file(path: impl AsRef<std::path::Path>) -> Result<Database> {
        Ok(Database::from_adapter(Arc::new(file::FileAdapter::open(
            path,
        )?)))
    }

    /// A SQLite database. Real SQL, parameterised queries and a schema read
    /// back from the database itself; see [`sqlite`].
    ///
    /// ```ignore
    /// let db = Database::sqlite("db/development.sqlite3")?;
    /// ```
    pub fn sqlite(path: impl AsRef<std::path::Path>) -> Result<Database> {
        Ok(Database::from_adapter(Arc::new(
            sqlite::SqliteAdapter::open(path)?,
        )))
    }

    /// A SQLite database held entirely in memory, which is useful in tests
    /// that want SQL rather than a JSON file.
    pub fn sqlite_memory() -> Result<Database> {
        Ok(Database::from_adapter(Arc::new(
            sqlite::SqliteAdapter::memory()?,
        )))
    }

    /// An in-memory database for a specific environment, keeping the same
    /// shape as [`Database::file`].
    pub fn in_memory() -> Database {
        Database::memory()
    }

    /// A handle over an application-supplied adapter.
    pub fn with_adapter(adapter: Arc<dyn Adapter>) -> Database {
        Database::from_adapter(adapter)
    }

    /// The adapter this handle writes through.
    pub fn adapter(&self) -> &dyn Adapter {
        self.adapter.as_ref()
    }

    /// Run pending migrations, returning the versions that were applied.
    pub async fn migrate(&self, migrations: &[Migration]) -> Result<Vec<String>> {
        Migrator::new(migrations.to_vec()).run(self).await
    }

    /// Every table that exists.
    pub async fn tables(&self) -> Result<Vec<String>> {
        self.adapter.tables().await
    }

    /// Delete every row in a model's table (Rails' `delete_all`, and the basis
    /// of test fixtures).
    pub async fn truncate<M: Model>(&self) -> Result<u64> {
        let _writing = self.writing().await;
        self.adapter()
            .delete_where(&M::table_name(), &Query::new())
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
