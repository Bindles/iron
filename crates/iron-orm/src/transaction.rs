//! Transactions: `BEGIN`/`COMMIT` on SQLite, a snapshot fallback on the memory
//! and file adapters, and a savepoint for every nested transaction.
//!
//! The write lock lives on the handle (`Database::writing`); this module only
//! runs the protocol around it.

use futures_util::FutureExt;
use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Index, Query, TableSchema};
use super::callbacks::{CallbackFrame, CallbackOutcome};
use super::Database;
use crate::{Error, Result};

/// Aborts a native transaction whose future is dropped before the explicit
/// commit or rollback runs. `Drop` is synchronous; the adapter decides how
/// much it can do without awaiting.
struct AbortOnDrop<'a> {
    db: &'a Database,
    nested: bool,
    armed: bool,
}

impl Drop for AbortOnDrop<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.db.adapter().abort_transaction(self.nested);
        }
    }
}

/// Finish a committed transaction frame: a savepoint merges its hooks into
/// its parent, and the outermost transaction runs `after_commit`.
fn finish_callbacks(
    db: &Database,
    pending: Vec<super::callbacks::TransactionCallback>,
    nested: bool,
    outcome: CallbackOutcome,
) -> Result<()> {
    match outcome {
        CallbackOutcome::Commit if nested => {
            db.callbacks().merge_frame(pending);
            Ok(())
        }
        _ => super::callbacks::run_callbacks(pending, outcome),
    }
}

/// Run `after_rollback` after the rollback has finished, then keep the
/// original transaction error. If a rollback hook also fails, both messages
/// are reported.
fn finish_rollback<T>(
    pending: Vec<super::callbacks::TransactionCallback>,
    original: Error,
) -> Result<T> {
    match super::callbacks::run_callbacks(pending, CallbackOutcome::Rollback) {
        Ok(()) => Err(original),
        Err(hook) => Err(Error::database(format!(
            "transaction rolled back ({}) and after_rollback failed ({})",
            original.message(),
            hook.message()
        ))),
    }
}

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
    /// A SQL adapter that reports
    /// [`supports_transactions`](super::Adapter::supports_transactions) runs
    /// the database's own `BEGIN`/`COMMIT`, and a nested call becomes a
    /// `SAVEPOINT`. SQLite does, so a transaction there costs one round trip
    /// rather than a copy of the database.
    ///
    /// The memory and file adapters keep the snapshot promise: the database is
    /// copied before `work` runs and restored if it fails. That is correct for
    /// any adapter, because it is built on
    /// [`Adapter::tables`](super::Adapter::tables),
    /// [`Adapter::select`](super::Adapter::select) and
    /// [`Adapter::restore_rows`](super::Adapter::restore_rows) rather than on
    /// per-adapter `BEGIN`/`COMMIT`. The price is that such a transaction
    /// costs a full copy of the database.
    ///
    /// Either way a transaction serialises writers: a second transaction
    /// waits for the first to finish, and so does a write made outside one
    /// through this handle.
    ///
    /// Transactions **nest**. On a native adapter a nested transaction is a
    /// savepoint: it rolls back only its own writes and leaves the outer one
    /// running. The snapshot path takes its own snapshot and restores only
    /// that when it fails. Without nesting, the inner call would wait for the
    /// write lock its own caller is holding.
    ///
    /// Neither path is MVCC. The snapshot path never blocks readers, but a
    /// reader can see the database mid-restore. On SQLite the shared
    /// connection serialises reads while a transaction is open.
    ///
    /// If the future is dropped before it finishes, a drop guard aborts the
    /// transaction. When the connection is busy, the adapter marks it for
    /// recovery and the next operation rolls back first.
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
        let writing = self.writing().await;
        let nested = self.is_nested();

        if self.adapter().supports_transactions() {
            // If this future is dropped (a request deadline, a `select!`),
            // `Drop` aborts the transaction. Without it the connection stays
            // inside BEGIN and the next transaction cannot start.
            // Armed before `BEGIN`: a drop while that await is in flight can
            // still leave the connection inside the transaction.
            let mut callbacks = CallbackFrame::new(self.callbacks());
            let mut abort = AbortOnDrop {
                db: self,
                nested,
                armed: true,
            };
            self.adapter().begin_transaction(nested).await?;
            let inner = self.nested();
            // A panic rolls back like an error and then resumes unwinding: a
            // panic is a bug and must stay visible, but it must not leave half
            // a write applied.
            let outcome = std::panic::AssertUnwindSafe(work(inner))
                .catch_unwind()
                .await;
            return match outcome {
                Ok(Ok(value)) => match self.adapter().commit_transaction(nested).await {
                    Ok(()) => {
                        abort.armed = false;
                        let pending = callbacks.take();
                        drop(writing);
                        finish_callbacks(self, pending, nested, CallbackOutcome::Commit)?;
                        Ok(value)
                    }
                    Err(commit) => {
                        // A failed COMMIT may leave the transaction open; a
                        // rollback makes the connection usable again. If that
                        // fails too, the drop guard tries once more.
                        let rolled_back = self.adapter().rollback_transaction(nested).await.is_ok();
                        if rolled_back {
                            abort.armed = false;
                        }
                        let pending = callbacks.take();
                        drop(writing);
                        if rolled_back {
                            return finish_rollback(pending, commit);
                        }
                        let _ = super::callbacks::run_callbacks(pending, CallbackOutcome::Rollback);
                        Err(commit)
                    }
                },
                Ok(Err(error)) => match self.adapter().rollback_transaction(nested).await {
                    Ok(()) => {
                        abort.armed = false;
                        let pending = callbacks.take();
                        drop(writing);
                        finish_rollback(pending, error)
                    }
                    Err(rollback) => {
                        let pending = callbacks.take();
                        drop(writing);
                        let _ = super::callbacks::run_callbacks(pending, CallbackOutcome::Rollback);
                        Err(Error::database(format!(
                            "transaction failed ({}) and could not be rolled back: {}",
                            error.message(),
                            rollback.message()
                        )))
                    }
                },
                Err(panic) => {
                    if self.adapter().rollback_transaction(nested).await.is_ok() {
                        abort.armed = false;
                    }
                    let pending = callbacks.take();
                    drop(writing);
                    let _ = super::callbacks::run_callbacks(pending, CallbackOutcome::Rollback);
                    std::panic::resume_unwind(panic);
                }
            };
        }

        let snapshot = self.snapshot().await?;
        let mut callbacks = CallbackFrame::new(self.callbacks());
        let inner = self.nested();

        let outcome = std::panic::AssertUnwindSafe(work(inner))
            .catch_unwind()
            .await;

        match outcome {
            Ok(Ok(value)) => {
                let pending = callbacks.take();
                drop(writing);
                finish_callbacks(self, pending, nested, CallbackOutcome::Commit)?;
                Ok(value)
            }
            Ok(Err(error)) => {
                let restored = self.restore(&snapshot).await;
                let pending = callbacks.take();
                drop(writing);
                match restored {
                    Ok(()) => finish_rollback(pending, error),
                    Err(rollback) => {
                        let _ = super::callbacks::run_callbacks(pending, CallbackOutcome::Rollback);
                        Err(Error::database(format!(
                            "transaction failed ({}) and could not be rolled back: {}",
                            error.message(),
                            rollback.message()
                        )))
                    }
                }
            }
            Err(panic) => {
                let _ = self.restore(&snapshot).await;
                let pending = callbacks.take();
                drop(writing);
                let _ = super::callbacks::run_callbacks(pending, CallbackOutcome::Rollback);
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
