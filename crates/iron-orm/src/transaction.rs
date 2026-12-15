//! Transactions: a snapshot taken before `work`, restored when it fails, and a
//! savepoint for every nested transaction.
//!
//! The write lock lives on the handle (`Database::writing`); this module only
//! runs the protocol around it.

use futures_util::FutureExt;
use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Index, Query, TableSchema};
use super::Database;
use iron_foundation::error::{Error, Result};

impl Database {
    /// Run `work` as one transaction: either every write in it survives, or
    /// none of them do.
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// # let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// db.transaction(|db| async move {
    ///     post.save(&db).await?;
    ///     Ok(())
    /// })
    /// .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// This is a snapshot transaction, and the limitation is worth stating
    /// plainly: it copies the database before `work` runs and restores that copy
    /// if `work` returns an error. That is correct for every adapter, because
    /// it is built on [`Adapter::tables`](super::Adapter::tables),
    /// [`Adapter::select`](super::Adapter::select) and
    /// [`Adapter::restore_rows`](super::Adapter::restore_rows) rather than on
    /// per-adapter `BEGIN`/`COMMIT`.
    ///
    /// The price is that a transaction costs a full copy of the database, and
    /// that it serialises writers: a second transaction waits for the first
    /// to finish, and so does a write made outside one through this handle.
    /// For a large database a real SQL transaction (or a `begin`/`commit`
    /// pair on a connection pool) would be better; for a JSON-file database,
    /// or for the size of database that fits in one, this is exact and needs
    /// nothing from the adapter beyond what it already implements.
    ///
    /// Transactions **nest**, and a nested transaction is a savepoint: it
    /// takes its own snapshot, restores only that snapshot when it fails,
    /// and leaves the outer transaction running. Without that, the inner
    /// call would wait for the write lock its own caller is holding.
    ///
    /// Readers are never blocked, so this is not MVCC: they see committed
    /// data. A rollback is not atomic with respect to a reader that runs
    /// while the snapshot is being rebuilt, so that reader can see the
    /// database mid-restore — a window that a database needing row-level
    /// isolation should not accept.
    ///
    /// Do not await a write on a *different* handle from inside `work`: a
    /// handle at depth 0 waits for the write lock this transaction is
    /// holding, so `tokio::spawn(…).await` there deadlocks. Only the handle
    /// `work` receives is inside the transaction.
    ///
    /// A `Database` is cloned into `work`, because the closure cannot borrow
    /// the handle across an `await`; the clone shares the same adapter and
    /// carries the transaction depth, so writes in `work` are the writes
    /// being rolled back.
    pub async fn transaction<F, Fut, T>(&self, work: F) -> Result<T>
    where
        F: FnOnce(Database) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        let _writing = self.writing().await;
        let snapshot = self.snapshot().await?;
        let inner = self.nested();

        // A panic rolls back like an error and then resumes unwinding: a
        // panic is a bug and must stay visible, but it must not leave half a
        // write applied. Without this it unwinds straight through `restore`.
        let outcome = std::panic::AssertUnwindSafe(work(inner))
            .catch_unwind()
            .await;

        match outcome {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => match self.restore(&snapshot).await {
                Ok(()) => Err(error),
                Err(rollback) => Err(Error::database(format!(
                    "transaction failed ({}) and could not be rolled back: {}",
                    error.message(),
                    rollback.message()
                ))),
            },
            Err(panic) => {
                let _ = self.restore(&snapshot).await;
                std::panic::resume_unwind(panic);
            }
        }
    }

    /// Every table, schema, row and index. The snapshot
    /// [`Database::transaction`] restores.
    ///
    /// Indexes are part of the snapshot because rebuilding a table drops
    /// them: a rollback that forgot them would leave a `UNIQUE` constraint
    /// unenforced after a failed transaction.
    async fn snapshot(&self) -> Result<Json> {
        let adapter = self.adapter();
        let mut tables = JsonMap::new();
        for table in adapter.tables().await? {
            let schema = adapter.schema(&table).await?;
            let rows = adapter.select(&table, &Query::new()).await?;
            let indexes = adapter.indexes(&table).await?;
            tables.insert(
                table,
                serde_json::json!({
                    "schema": schema,
                    "rows": rows,
                    "indexes": indexes,
                }),
            );
        }
        Ok(Json::Object(tables))
    }

    /// Bring the database back to a snapshot: tables that appeared after it are
    /// dropped, and every table it holds is rebuilt from its schema and rows.
    async fn restore(&self, snapshot: &Json) -> Result<()> {
        let adapter = self.adapter();
        let Json::Object(tables) = snapshot else {
            return Err(Error::database(
                "a database snapshot must be a JSON object of tables",
            ));
        };

        for table in adapter.tables().await? {
            if !tables.contains_key(&table) {
                adapter.drop_table(&table).await?;
            }
        }

        for (table, entry) in tables {
            let rows: Vec<JsonMap<String, Json>> = entry
                .get("rows")
                .and_then(|value| value.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_object().cloned())
                        .collect()
                })
                .unwrap_or_default();

            // Rebuild the table from its schema, so a migration that ran
            // inside the transaction is undone as well as its rows.
            let schema = entry
                .get("schema")
                .and_then(|value| serde_json::from_value::<TableSchema>(value.clone()).ok())
                .ok_or_else(|| Error::database(format!("snapshot for `{table}` has no schema")))?;
            adapter.drop_table(table).await?;
            adapter.ensure_table(&schema).await?;
            adapter.restore_rows(table, rows).await?;

            // Rebuilding the table dropped its indexes; put them back after
            // the rows so a unique index sees the complete, valid table.
            if let Some(indexes) = entry
                .get("indexes")
                .and_then(|value| serde_json::from_value::<Vec<Index>>(value.clone()).ok())
            {
                for index in indexes {
                    adapter.create_index(table, &index).await?;
                }
            }
        }
        Ok(())
    }
}
