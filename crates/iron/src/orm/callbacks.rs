//! Rails' callback order around a write.
//!
//! The hooks themselves are defaulted methods on [`Model`]: a hand-written
//! model declares one by implementing it, a derived model names it in
//! `#[model(before_save = "method")]`, and this module is what runs them in
//! the order Rails runs them.
//!
//! | Around | Order |
//! |---|---|
//! | `save` (insert) | `before_save`, `before_create`, write, `after_create`, `after_save` |
//! | `save` (update) | `before_save`, `before_update`, write, `after_update`, `after_save` |
//! | `destroy` | `before_destroy`, delete, `after_destroy` |
//! | commit | queued `after_commit` hooks, once the outermost transaction commits |
//! | rollback | queued `after_rollback` hooks, after the rollback finishes |
//!
//! `after_commit` and `after_rollback` are transaction hooks: a write outside
//! a transaction commits immediately and runs `after_commit` before `save`
//! or `destroy` returns; a write inside a transaction is queued until the
//! outermost transaction has an outcome. A nested savepoint that commits
//! merges its queue into its parent; a savepoint that rolls back runs
//! `after_rollback` for its own records and leaves the parent's queue alone.
//!
//! A `before_*` error stops the save or the destroy before it happens; an
//! `after_*` error returns the error with the write already done, and only
//! [`Database::transaction`] rolls that write back. That last part is the
//! one place this differs from Rails, which wraps every save in a
//! transaction of its own: a snapshot is the cost, and `save` does not pay
//! it unless it is asked to.
//!
//! A hook is a synchronous method and receives no database handle, so it
//! edits its own record rather than writing another one: Rails'
//! `after_create :create_profile` is done after `save` returns here. Because
//! a hook cannot write, `save` holds the write lock while the hooks run, so
//! no second writer can commit between a `before_*` hook and the write it
//! guards.
//!
//! A load is separate: `from_row` (or `from_sql_row`), then `after_find`, then
//! `after_initialize`. A new record runs only `after_initialize`, through
//! [`Model::initialize_new`]; `save` calls it on an insert, because a bare
//! struct literal cannot. A direct write runs no load hook.
//!
//! An update of a model with a `lock_version` column is guarded: the statement
//! matches the version the record was loaded with, writes the next one, and a
//! version another write already moved is a `stale object` error.
//! `update_columns` and `touch` do not check it, as in Rails.

use std::sync::Mutex;

use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Query, Where, WhereOp};
use super::Database;
use super::Model;
use crate::error::{Error, Result};

/// The outcome a deferred transaction hook observes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallbackOutcome {
    Commit,
    Rollback,
}

pub(super) type TransactionCallback = Box<dyn FnOnce(CallbackOutcome) -> Result<()> + Send>;

/// Pending transaction hooks, one frame per open transaction or savepoint.
///
/// The database's write lock serialises transactions, so the stack belongs to
/// the one active transaction; every clone and nested handle shares it.
pub(super) struct CallbackQueue {
    frames: Mutex<Vec<Vec<TransactionCallback>>>,
}

impl CallbackQueue {
    pub(super) fn new() -> CallbackQueue {
        CallbackQueue {
            frames: Mutex::new(Vec::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Vec<TransactionCallback>>> {
        self.frames
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn begin_frame(&self) {
        self.lock().push(Vec::new());
    }

    pub(super) fn finish_frame(&self) -> Vec<TransactionCallback> {
        self.lock().pop().unwrap_or_default()
    }

    /// Queue a hook in the current transaction frame.
    pub(super) fn queue(&self, callback: TransactionCallback) {
        let mut frames = self.lock();
        if let Some(frame) = frames.last_mut() {
            frame.push(callback);
            return;
        }
        drop(frames);
        // A handle at depth 0 never queues; this fallback only protects
        // against a lost frame and runs the hook as a committed write.
        let _ = callback(CallbackOutcome::Commit);
    }

    /// Move a committed savepoint's hooks into its parent transaction.
    pub(super) fn merge_frame(&self, frame: Vec<TransactionCallback>) {
        let mut frames = self.lock();
        if let Some(parent) = frames.last_mut() {
            parent.extend(frame);
            return;
        }
        drop(frames);
        let _ = run_callbacks(frame, CallbackOutcome::Commit);
    }
}

/// Run every hook in order. Each hook runs even if an earlier one fails; the
/// first error is returned after all hooks have had their chance.
pub(super) fn run_callbacks(
    frame: Vec<TransactionCallback>,
    outcome: CallbackOutcome,
) -> Result<()> {
    let mut first_error = None;
    for callback in frame {
        if let Err(error) = callback(outcome) {
            if first_error.is_none() {
                first_error = Some(error);
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// One transaction's frame. If the transaction future is dropped before an
/// outcome, the guard pops the frame and runs its rollback hooks.
pub(super) struct CallbackFrame<'a> {
    queue: &'a CallbackQueue,
    armed: bool,
}

impl<'a> CallbackFrame<'a> {
    pub(super) fn new(queue: &'a CallbackQueue) -> CallbackFrame<'a> {
        queue.begin_frame();
        CallbackFrame { queue, armed: true }
    }

    pub(super) fn take(&mut self) -> Vec<TransactionCallback> {
        self.armed = false;
        self.queue.finish_frame()
    }
}

impl Drop for CallbackFrame<'_> {
    fn drop(&mut self) {
        if self.armed {
            let frame = self.queue.finish_frame();
            let _ = run_callbacks(frame, CallbackOutcome::Rollback);
        }
    }
}

/// Queue the model's `after_commit` / `after_rollback` hooks using a decoded
/// copy of its current row. The hooks run on that copy after the transaction
/// outcome, not on the caller's value.
fn enqueue_model_callbacks<M: Model>(db: &Database, row: Json) {
    db.callbacks().queue(Box::new(move |outcome| {
        let mut model = M::from_row(row)?;
        match outcome {
            CallbackOutcome::Commit => model.after_commit(),
            CallbackOutcome::Rollback => model.after_rollback(),
        }
    }));
}

/// Save with the callbacks: `before_save`, then `before_create` or
/// `before_update`, the write, then `after_create` or `after_update`, then
/// `after_save`.
pub(super) async fn save<M: Model>(model: &mut M, db: &Database) -> Result<()> {
    save_inner(model, db, None).await.map(|_| ())
}

/// Save with the callbacks, writing only the columns that differ from
/// `baseline`, and return the row as storage now holds it.
///
/// A tracked record knows the row it was loaded from, so it can send an
/// `UPDATE` for the columns it changed instead of the whole row. The
/// filtering happens after the hooks, so a field a hook edits is written
/// too. A hook that edits a field after the write changes only the model;
/// the returned baseline keeps that field changed, so a later save writes
/// it instead of losing it.
pub(super) async fn save_changes<M: Model>(
    model: &mut M,
    db: &Database,
    baseline: &JsonMap<String, Json>,
) -> Result<JsonMap<String, Json>> {
    save_inner(model, db, Some(baseline))
        .await?
        .ok_or_else(|| Error::database("a tracked save did not return its stored row"))
}

async fn save_inner<M: Model>(
    model: &mut M,
    db: &Database,
    baseline: Option<&JsonMap<String, Json>>,
) -> Result<Option<JsonMap<String, Json>>> {
    // A write outside a transaction takes the write lock, so it cannot be
    // committed halfway through someone else's rollback.
    let _writing = db.writing().await;

    // A literal has no constructor to intercept, so the first save is the
    // closest point to Rails' `new`: run after_initialize once, before the
    // save hooks. An update has an id and does not run it.
    if model.id().is_none() {
        model.initialize_new()?;
    }

    model.before_save()?;
    let inserting = model.id().is_none();
    if inserting {
        model.before_create()?;
    } else {
        model.before_update()?;
    }

    let now = crate::time::now_rfc3339();
    let table = M::table_name();
    let stored = match model.id() {
        Some(id) => {
            model.set_timestamps("", &now);
            let row = model.to_row()?;
            let mut changes = into_object(row)?;
            let lock_version = if M::COLUMNS.contains(&"lock_version") {
                let old = changes
                    .get("lock_version")
                    .and_then(Json::as_i64)
                    .ok_or_else(|| {
                        Error::database(format!(
                            "`{}` has a lock_version column that is not an integer",
                            M::table_name()
                        ))
                    })?;
                changes.insert("lock_version".to_string(), Json::from(old + 1));
                Some(old)
            } else {
                None
            };
            let stored = if let Some(baseline) = baseline {
                changes.retain(|column, value| baseline.get(column) != Some(value));
                let mut stored = baseline.clone();
                for (column, value) in &changes {
                    stored.insert(column.clone(), value.clone());
                }
                Some(stored)
            } else {
                None
            };
            if let Some(old) = lock_version {
                // One statement checks the version and writes the next one, so
                // two writers cannot both pass the check on a SQL adapter.
                let query = Query {
                    wheres: vec![
                        Where::new("id", WhereOp::Eq, Json::from(id)),
                        Where::new("lock_version", WhereOp::Eq, Json::from(old)),
                    ],
                    ..Query::new()
                };
                let updated = db.adapter().update_where(&table, &query, changes).await?;
                if updated != 1 {
                    return Err(Error::Conflict(format!(
                        "stale object: `{table}` row {id} no longer has lock_version {old}"
                    )));
                }
                let mut row = model.to_row()?;
                let Json::Object(object) = &mut row else {
                    return Err(Error::database("model did not serialise to an object"));
                };
                object.insert("lock_version".to_string(), Json::from(old + 1));
                *model = M::from_row(row)?;
            } else {
                // `save` does not use the stored row. On SQLite this skips
                // `RETURNING *` and decoding every column just to throw it away.
                db.adapter()
                    .update_discarding_row(&table, id, changes)
                    .await?;
            }
            model.after_update()?;
            stored
        }
        None => {
            model.set_timestamps(&now, &now);
            let row = model.to_row()?;
            let mut object = into_object(row)?;
            object.remove("id");
            let created = db.adapter().insert(&table, object).await?;
            if let Some(id) = created.get("id").and_then(|value| value.as_i64()) {
                model.set_id(id);
            }
            // `after_create` sees the primary key the insert assigned.
            model.after_create()?;
            if baseline.is_some() {
                Some(created)
            } else {
                None
            }
        }
    };

    model.after_save()?;
    if db.is_nested() {
        let row = model.to_row()?;
        enqueue_model_callbacks::<M>(db, row);
    } else {
        model.after_commit()?;
    }
    Ok(stored)
}

/// Destroy with the callbacks: `before_destroy`, the delete,
/// `after_destroy`.
///
/// The hooks run even for a record that was never persisted, which is what
/// Rails does: `destroy` on a new record still fires them.
pub(super) async fn destroy<M: Model>(model: &mut M, db: &Database) -> Result<bool> {
    let _writing = db.writing().await;

    model.before_destroy()?;
    let row = model.to_row()?;
    let destroyed = match model.id() {
        Some(id) => db.adapter().delete(&M::table_name(), id).await?,
        None => false,
    };
    model.after_destroy()?;
    if destroyed {
        if db.is_nested() {
            enqueue_model_callbacks::<M>(db, row);
        } else {
            model.after_commit()?;
        }
    }
    Ok(destroyed)
}

fn into_object(value: Json) -> Result<JsonMap<String, Json>> {
    match value {
        Json::Object(object) => Ok(object),
        other => Err(Error::database(format!(
            "a model row must serialise to an object, got {other}"
        ))),
    }
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use super::*;
    use crate::orm::testing::Post;
    use crate::orm::{Column, ColumnType, TableSchema};
    use serde::{Deserialize, Serialize};

    /// A model that records every callback it receives, and fails the one
    /// named in `fail`.
    ///
    /// The log and the failure live on the model itself rather than in a
    /// shared static, so the tests that use them stay independent and can
    /// run in parallel.
    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    struct Callback {
        id: Option<i64>,
        title: String,
        #[serde(skip)]
        log: Vec<&'static str>,
        #[serde(skip)]
        fail: Option<&'static str>,
        #[serde(skip)]
        late_title: Option<String>,
    }

    impl Callback {
        fn new(title: &str) -> Callback {
            Callback {
                id: None,
                title: title.to_string(),
                log: Vec::new(),
                fail: None,
                late_title: None,
            }
        }

        fn record(&mut self, name: &'static str) -> Result<()> {
            self.log.push(name);
            if self.fail == Some(name) {
                return Err(Error::database(format!("callback `{name}` aborted")));
            }
            Ok(())
        }
    }

    impl Model for Callback {
        const COLUMNS: &'static [&'static str] = &["id", "title"];

        fn table_name() -> String {
            "callbacks".to_string()
        }

        fn id(&self) -> Option<i64> {
            self.id
        }

        fn set_id(&mut self, id: i64) {
            self.id = Some(id);
        }

        fn from_row(row: Json) -> Result<Self> {
            serde_json::from_value(row).map_err(|error| Error::database(error.to_string()))
        }

        fn to_row(&self) -> Result<Json> {
            serde_json::to_value(self).map_err(|error| Error::database(error.to_string()))
        }

        fn before_save(&mut self) -> Result<()> {
            self.record("before_save")
        }

        fn before_create(&mut self) -> Result<()> {
            self.record("before_create")
        }

        fn before_update(&mut self) -> Result<()> {
            self.record("before_update")
        }

        fn after_create(&mut self) -> Result<()> {
            // The insert assigned the id before this hook ran.
            assert!(self.id.is_some(), "after_create without a primary key");
            self.record("after_create")
        }

        fn after_update(&mut self) -> Result<()> {
            if let Some(title) = self.late_title.take() {
                self.title = title;
            }
            self.record("after_update")
        }

        fn before_destroy(&mut self) -> Result<()> {
            self.record("before_destroy")
        }

        fn after_destroy(&mut self) -> Result<()> {
            self.record("after_destroy")
        }

        fn after_save(&mut self) -> Result<()> {
            self.record("after_save")
        }
    }

    fn schema() -> TableSchema {
        let mut schema = TableSchema::new("callbacks");
        schema.push(Column {
            name: "id".into(),
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
            limit: None,
        });
        schema.push(Column {
            name: "title".into(),
            kind: ColumnType::Text,
            nullable: false,
            primary_key: false,
            limit: Some(140),
        });
        schema
    }

    async fn databases() -> Vec<Database> {
        let databases = vec![Database::memory(), Database::sqlite_memory().unwrap()];
        for db in &databases {
            db.adapter().ensure_table(&schema()).await.unwrap();
        }
        databases
    }

    #[tokio::test]
    async fn callbacks_run_in_rails_order_around_an_insert() {
        for db in databases().await {
            let mut model = Callback::new("first");
            model.save(&db).await.unwrap();

            assert_eq!(
                model.log,
                ["before_save", "before_create", "after_create", "after_save"]
            );
            // Every hook ran on the same, inserted record: `after_create`
            // saw the id, and the row is stored once.
            assert!(model.id.is_some());
            assert_eq!(Callback::count(&db).await.unwrap(), 1);
        }
    }

    #[tokio::test]
    async fn callbacks_run_in_rails_order_around_an_update() {
        for db in databases().await {
            let mut model = Callback::new("first");
            model.save(&db).await.unwrap();

            model.log.clear();
            model.title = "edited".to_string();
            model.save(&db).await.unwrap();

            assert_eq!(
                model.log,
                ["before_save", "before_update", "after_update", "after_save"]
            );
            // An update keeps the id and does not insert a second row.
            assert_eq!(Callback::count(&db).await.unwrap(), 1);
            assert_eq!(
                Callback::find(&db, model.id.unwrap()).await.unwrap().title,
                "edited"
            );
        }
    }

    #[tokio::test]
    async fn a_before_hook_error_stops_the_write_before_it_happens() {
        for db in databases().await {
            let mut model = Callback::new("first");
            model.fail = Some("before_create");
            let error = model.save(&db).await.unwrap_err();
            assert!(
                error.message().contains("before_create"),
                "{}",
                error.message()
            );

            assert_eq!(model.log, ["before_save", "before_create"]);
            assert_eq!(Callback::count(&db).await.unwrap(), 0);
        }
    }

    #[tokio::test]
    async fn a_before_destroy_error_keeps_the_row() {
        let db = Database::memory();
        let mut model = Callback::new("first");
        model.save(&db).await.unwrap();

        model.fail = Some("before_destroy");
        assert!(model.destroy(&db).await.is_err());
        assert_eq!(Callback::count(&db).await.unwrap(), 1);

        model.fail = None;
        assert!(model.destroy(&db).await.unwrap());
        assert_eq!(Callback::count(&db).await.unwrap(), 0);
        assert_eq!(
            model.log,
            [
                "before_save",
                "before_create",
                "after_create",
                "after_save",
                "before_destroy",
                "before_destroy",
                "after_destroy"
            ]
        );
    }

    #[tokio::test]
    async fn an_after_hook_error_inside_a_transaction_rolls_the_write_back() {
        // The insert happened before `after_save` failed; the transaction
        // reaches back over both, which is what Rails' own save transaction
        // does for it.
        let db = Database::memory();
        let result = db
            .transaction(|db| async move {
                let mut model = Callback::new("first");
                model.fail = Some("after_save");
                model.save(&db).await
            })
            .await;

        assert!(result.is_err());
        assert!(Callback::all(&db).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_tracked_save_keeps_an_after_update_change_dirty() {
        use crate::orm::Tracked;
        use serde_json::json;

        let db = Database::sqlite_memory().unwrap();
        db.adapter().ensure_table(&schema()).await.unwrap();
        let mut model = Callback::new("first");
        model.save(&db).await.unwrap();
        let id = model.id.unwrap();

        let mut tracked: Tracked<Callback> = Tracked::load(&db, id).await.unwrap();
        tracked.model_mut().title = "edited".to_string();
        tracked.model_mut().late_title = Some("late".to_string());
        tracked.save(&db).await.unwrap();

        // The write used `edited`; `after_update` then changed the model.
        // That late value was never stored, so it must not become clean.
        assert_eq!(Callback::find(&db, id).await.unwrap().title, "edited");
        assert_eq!(tracked.model().title, "late");
        assert_eq!(tracked.changed().unwrap(), vec!["title".to_string()]);
        assert_eq!(
            tracked.saved_changes().get("title").unwrap().new,
            json!("edited")
        );

        tracked.save(&db).await.unwrap();
        assert_eq!(Callback::find(&db, id).await.unwrap().title, "late");
        assert!(!tracked.is_changed().unwrap());
    }

    #[tokio::test]
    async fn a_model_without_callbacks_saves_normally() {
        // `Post` implements `Model` without any hook, so its save is the
        // plain write it always was.
        let db = Database::memory();
        let mut post = Post::new("plain");
        post.save(&db).await.unwrap();
        assert_eq!(Post::count(&db).await.unwrap(), 1);
    }
}
