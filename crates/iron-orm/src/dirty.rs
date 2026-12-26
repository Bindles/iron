//! Changes since the last load or save, direct column writes, and reload
//! policies.
//!
//! Rails tracks dirty attributes inside the record because every write goes
//! through `ActiveModel::Attribute`. A Rust field is written directly, so
//! there is nothing to hook without making every field a wrapper. `Tracked<M>`
//! is the explicit shape: it holds the row the model was loaded from (or last
//! saved to) and diffs the model against it when asked.
//!
//! ```ignore
//! let mut post: Tracked<Post> = Tracked::load(&db, 1).await?;
//! post.model_mut().title = "Edited".to_string();
//! assert_eq!(post.changed()?, vec!["title".to_string()]);
//!
//! let changes = post.changes()?;
//! assert_eq!(changes.get("title").unwrap().old, json!("Hello"));
//! assert_eq!(changes.get("title").unwrap().new, json!("Edited"));
//!
//! post.save(&db).await?;
//! assert!(!post.is_changed()?);
//! assert!(post.saved_changes().contains("title"));
//! ```
//!
//! This module example is `ignore`d because it is a fragment: it names
//! `Tracked`, `Post`, `Database` and `json!` without defining or importing
//! them. The compiled examples are on [`Tracked`]'s methods.
//!
//! The names map Rails' `ActiveModel::Dirty` like this:
//!
//! | Rails | iron |
//! |---|---|
//! | `changed?` | [`Tracked::is_changed`] |
//! | `changed` | [`Tracked::changed`] |
//! | `changes` | [`Tracked::changes`] |
//! | `saved_changes` | [`Tracked::saved_changes`] |
//! | `update_columns` | [`Tracked::update_columns`] |
//! | `reload` | [`Tracked::reload`] with [`Reload`] |
//!
//! Direct updates and reloads are explicit because a plain model has no
//! baseline to compare against. The primary key is not reported as a change
//! when the adapter assigns it on insert; assigning an id to a persisted
//! record locally is reported, and saving, writing columns or reloading a
//! record whose local id changed is refused rather than targeting another row.
//!
//! Unlike Rails' `update_columns`, a direct write is still recorded in
//! [`Tracked::saved_changes`] so callers can see what went to storage.
//!
//! A new `Tracked` treats its current values as clean, so an insert's
//! `saved_changes` holds only what the write added (the timestamps), not the
//! initial fields or the adapter-assigned id. Rails reports the initial
//! fields too; that difference is deliberate and named here.

use serde_json::{Map as JsonMap, Value as Json};

use super::{Database, Model};
use crate::{Error, Result};

/// One changed column: its value before the change and its value now.
///
/// ```
/// # use iron_orm::Change;
/// # use serde_json::json;
/// let change = Change {
///     column: "title".to_string(),
///     old: json!("Hello"),
///     new: json!("Edited"),
/// };
/// assert_eq!(change.new, json!("Edited"));
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// The column this change belongs to.
    pub column: String,
    /// The value in the baseline: the row loaded or last saved.
    pub old: Json,
    /// The value in the model now.
    pub new: Json,
}

/// The columns that changed, in the model's column order.
///
/// ```
/// # use iron_orm::Changes;
/// let changes = Changes::default();
/// assert!(changes.is_empty());
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    entries: Vec<Change>,
}

impl Changes {
    /// The number of changed columns.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut post = Tracked::new(Post { id: None, title: "a".into() }).unwrap();
    /// # post.model_mut().title = "b".into();
    /// assert_eq!(post.changes().unwrap().len(), 1);
    /// ```
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when no column changed.
    ///
    /// ```
    /// # use iron_orm::Changes;
    /// assert!(Changes::default().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// One column's change, when it changed.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut post = Tracked::new(Post { id: None, title: "a".into() }).unwrap();
    /// # post.model_mut().title = "b".into();
    /// let changes = post.changes().unwrap();
    /// assert_eq!(changes.get("title").unwrap().new, serde_json::json!("b"));
    /// assert!(changes.get("body").is_none());
    /// ```
    pub fn get(&self, column: &str) -> Option<&Change> {
        self.entries.iter().find(|change| change.column == column)
    }

    /// `true` when the column changed.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut post = Tracked::new(Post { id: None, title: "a".into() }).unwrap();
    /// # post.model_mut().title = "b".into();
    /// let changes = post.changes().unwrap();
    /// assert!(changes.contains("title"));
    /// assert!(!changes.contains("body"));
    /// ```
    pub fn contains(&self, column: &str) -> bool {
        self.get(column).is_some()
    }

    /// Every change, in the model's column order.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut post = Tracked::new(Post { id: None, title: "a".into() }).unwrap();
    /// # post.model_mut().title = "b".into();
    /// for change in post.changes().unwrap().iter() {
    ///     assert_eq!(change.column, "title");
    /// }
    /// ```
    pub fn iter(&self) -> impl Iterator<Item = &Change> {
        self.entries.iter()
    }

    /// The changed column names, in the model's column order.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut post = Tracked::new(Post { id: None, title: "a".into() }).unwrap();
    /// # post.model_mut().title = "b".into();
    /// let changes = post.changes().unwrap();
    /// let names: Vec<&str> = changes.columns().collect();
    /// assert_eq!(names, vec!["title"]);
    /// ```
    pub fn columns(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|change| change.column.as_str())
    }

    fn push(&mut self, change: Change) {
        debug_assert!(!self.contains(&change.column));
        self.entries.push(change);
    }
}

/// What [`Tracked::reload`] does with changes that have not been saved.
///
/// ```
/// # use iron_orm::Reload;
/// let policy = Reload::KeepChanges;
/// assert!(matches!(policy, Reload::KeepChanges));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reload {
    /// Replace every local value with the stored row, like Rails' `reload`.
    DiscardChanges,
    /// Refresh unchanged columns but keep local values for changed ones.
    KeepChanges,
}

/// A model plus the row it was loaded from, so changes are observable.
///
/// `Tracked::new` treats the model's current values as clean.
/// `Tracked::load` loads a record from the database and does the same.
///
/// ```
/// # use iron_orm::{Model, Tracked};
/// # use serde::{Deserialize, Serialize};
/// # #[derive(Serialize, Deserialize, iron_orm::Model)]
/// # #[model(crate = "iron_orm")]
/// # struct Post { id: Option<i64>, title: String }
/// # fn main() -> iron_orm::Result<()> {
/// let tracked = Tracked::new(Post { id: None, title: "Hello".into() })?;
/// assert!(!tracked.is_changed()?);
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Tracked<M: Model> {
    model: M,
    baseline: JsonMap<String, Json>,
    saved: Changes,
}

impl<M: Model> Tracked<M> {
    /// Wrap a model, treating its current values as the baseline.
    ///
    /// This is a clean starting point: changes made through
    /// [`model_mut`](Tracked::model_mut) after this call are tracked. It is
    /// how a new record starts from its defaults, and how an existing model
    /// is wrapped without marking every field changed.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() -> iron_orm::Result<()> {
    /// let tracked = Tracked::new(Post { id: None, title: "Hello".into() })?;
    /// assert_eq!(tracked.model().title, "Hello");
    /// # Ok(())
    /// # }
    /// ```
    pub fn new(model: M) -> Result<Tracked<M>> {
        let baseline = object(model.to_row()?)?;
        Ok(Tracked {
            model,
            baseline,
            saved: Changes::default(),
        })
    }

    /// Load a record by primary key and track changes from that row.
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut post = Tracked::<Post>::load(&db, 1).await?;
    /// post.model_mut().title = "Edited".into();
    /// assert!(post.is_changed()?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn load(db: &Database, id: i64) -> Result<Tracked<M>> {
        Tracked::new(M::find(db, id).await?)
    }

    /// The wrapped model.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let tracked = Tracked::new(Post { id: None, title: "Hello".into() }).unwrap();
    /// assert_eq!(tracked.model().title, "Hello");
    /// ```
    pub fn model(&self) -> &M {
        &self.model
    }

    /// The wrapped model, for mutation.
    ///
    /// A write through this reference is visible to [`changes`](Tracked::changes)
    /// because the model is diffed against the baseline, not intercepted.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut tracked = Tracked::new(Post { id: None, title: "Hello".into() }).unwrap();
    /// tracked.model_mut().title = "Edited".into();
    /// assert_eq!(tracked.changed().unwrap(), vec!["title".to_string()]);
    /// ```
    pub fn model_mut(&mut self) -> &mut M {
        &mut self.model
    }

    /// Unwrap the model, dropping the baseline.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let tracked = Tracked::new(Post { id: None, title: "Hello".into() }).unwrap();
    /// assert_eq!(tracked.into_inner().title, "Hello");
    /// ```
    pub fn into_inner(self) -> M {
        self.model
    }

    /// The columns that differ from the baseline, in column order.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut tracked = Tracked::new(Post { id: None, title: "Hello".into() }).unwrap();
    /// # tracked.model_mut().title = "Edited".into();
    /// let changes = tracked.changes().unwrap();
    /// assert_eq!(changes.get("title").unwrap().old, serde_json::json!("Hello"));
    /// assert_eq!(changes.get("title").unwrap().new, serde_json::json!("Edited"));
    /// ```
    pub fn changes(&self) -> Result<Changes> {
        let current = object(self.model.to_row()?)?;
        Ok(diff::<M>(&self.baseline, &current))
    }

    /// The names of the columns that differ from the baseline.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut tracked = Tracked::new(Post { id: None, title: "Hello".into() }).unwrap();
    /// # tracked.model_mut().title = "Edited".into();
    /// assert_eq!(tracked.changed().unwrap(), vec!["title".to_string()]);
    /// ```
    pub fn changed(&self) -> Result<Vec<String>> {
        Ok(self.changes()?.columns().map(str::to_string).collect())
    }

    /// `true` when the model differs from the baseline.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut tracked = Tracked::new(Post { id: None, title: "Hello".into() }).unwrap();
    /// assert!(!tracked.is_changed().unwrap());
    /// tracked.model_mut().title = "Edited".into();
    /// assert!(tracked.is_changed().unwrap());
    /// ```
    pub fn is_changed(&self) -> Result<bool> {
        Ok(!self.changes()?.is_empty())
    }

    /// The changes the last successful [`save`](Tracked::save) or
    /// [`update_columns`](Tracked::update_columns) wrote.
    ///
    /// It is empty for a model that has not been written since it was
    /// tracked, and survives later local changes until the next write.
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut post = Tracked::<Post>::load(&db, 1).await?;
    /// post.model_mut().title = "Edited".into();
    /// post.save(&db).await?;
    /// assert!(post.saved_changes().contains("title"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn saved_changes(&self) -> &Changes {
        &self.saved
    }

    /// The value a column had in the baseline, or its current value when it
    /// did not change.
    ///
    /// This is Rails' `attribute_was`. `None` means the column is not part of
    /// the model's row at all. `"id"` is included: a new tracked record has
    /// no baseline id until its first save.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut tracked = Tracked::new(Post { id: None, title: "Hello".into() }).unwrap();
    /// tracked.model_mut().title = "Edited".into();
    /// assert_eq!(tracked.attribute_was("title").unwrap(), Some(serde_json::json!("Hello")));
    /// assert_eq!(tracked.attribute_was("nope").unwrap(), None);
    /// ```
    pub fn attribute_was(&self, column: &str) -> Result<Option<Json>> {
        let current = object(self.model.to_row()?)?;
        if !self.baseline.contains_key(column) && !current.contains_key(column) {
            return Ok(None);
        }
        match diff::<M>(&self.baseline, &current).get(column) {
            Some(change) => Ok(Some(change.old.clone())),
            None => Ok(Some(
                current
                    .get(column)
                    .or_else(|| self.baseline.get(column))
                    .cloned()
                    .unwrap_or(Json::Null),
            )),
        }
    }

    /// Put every attribute back to its baseline value.
    ///
    /// This is Rails' `restore_attributes`: local changes are discarded, and
    /// `saved_changes` keeps the changes the last write made. An id assigned
    /// locally is restored too, which makes the record addressable again.
    ///
    /// ```
    /// # use iron_orm::{Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # let mut tracked = Tracked::new(Post { id: None, title: "Hello".into() }).unwrap();
    /// tracked.model_mut().title = "Edited".into();
    /// tracked.restore_attributes().unwrap();
    /// assert_eq!(tracked.model().title, "Hello");
    /// assert!(!tracked.is_changed().unwrap());
    /// ```
    pub fn restore_attributes(&mut self) -> Result<()> {
        self.model = M::from_row(Json::Object(self.baseline.clone()))?;
        Ok(())
    }

    /// The primary key in the baseline, when the model still has it.
    ///
    /// `None` means nobody has saved this tracked model yet. A local id on
    /// an unsaved tracked model, or a changed id on a saved one, is an
    /// error: letting it through would make `save`, `update_columns` or
    /// `reload` target another record.
    fn identity(&self) -> Result<Option<i64>> {
        match self.baseline.get("id").and_then(Json::as_i64) {
            None => match self.model.id() {
                Some(_) => Err(Error::database(
                    "cannot assign a primary key to a new tracked record",
                )),
                None => Ok(None),
            },
            Some(stored) => match self.model.id() {
                Some(id) if id == stored => Ok(Some(stored)),
                _ => Err(Error::database(
                    "cannot change the primary key of a tracked record",
                )),
            },
        }
    }

    /// Save the model, then make its row the new baseline.
    ///
    /// The callbacks and timestamps are [`Model::save`]'s, unchanged. Only
    /// the columns that differ from the baseline are written; the saved
    /// changes describe what was actually written. A change made by an
    /// `after_*` hook stays changed, so the next save writes it.
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut post = Tracked::<Post>::load(&db, 1).await?;
    /// post.model_mut().title = "Edited".into();
    /// post.save(&db).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn save(&mut self, db: &Database) -> Result<()> {
        self.identity()?;
        let stored = super::callbacks::save_changes(&mut self.model, db, &self.baseline).await?;
        // Use what storage wrote, not the model after the `after_*` hooks.
        // A field a late hook changed stays a change, so the next save
        // writes it instead of marking it clean and dropping it.
        self.saved = diff::<M>(&self.baseline, &stored);
        self.baseline = stored;
        Ok(())
    }

    /// Write only the named columns, without callbacks or timestamps.
    ///
    /// This is Rails' `update_columns` shape: the values go straight to the
    /// adapter. Local changes to other columns stay local and stay changed.
    /// The primary key cannot be changed this way; assigning it locally is
    /// then reported by [`changed`](Tracked::changed).
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut post = Tracked::<Post>::load(&db, 1).await?;
    /// let mut columns = serde_json::Map::new();
    /// columns.insert("title".to_string(), serde_json::json!("Edited"));
    /// post.update_columns(&db, columns).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn update_columns(
        &mut self,
        db: &Database,
        columns: JsonMap<String, Json>,
    ) -> Result<()> {
        let id = self.identity()?.ok_or_else(|| {
            Error::database(format!(
                "cannot update columns of an unsaved {}",
                iron_foundation::inflect::demodulize(std::any::type_name::<M>())
            ))
        })?;
        if columns.is_empty() {
            return Ok(());
        }
        if columns.contains_key("id") {
            return Err(Error::database(
                "update_columns cannot change the primary key",
            ));
        }

        let table = M::table_name();
        let _writing = db.writing().await;
        let stored = db.adapter().update(&table, id, columns.clone()).await?;

        // Only the named columns move the baseline; every other local change
        // stays a change relative to the old row.
        let previous = self.baseline.clone();
        for column in columns.keys() {
            if let Some(value) = stored.get(column) {
                self.baseline.insert(column.clone(), value.clone());
            }
        }
        self.saved = diff::<M>(&previous, &self.baseline);

        // Refresh the named fields from the stored row, but leave the local
        // values of every other column untouched.
        let mut merged = object(self.model.to_row()?)?;
        for column in columns.keys() {
            if let Some(value) = stored.get(column) {
                merged.insert(column.clone(), value.clone());
            }
        }
        self.model = M::from_row(Json::Object(merged))?;
        Ok(())
    }

    /// Re-read the row from storage, keeping or dropping local changes.
    ///
    /// `DiscardChanges` is Rails' `reload`: the model becomes the stored
    /// row. `KeepChanges` refreshes the unchanged columns and keeps local
    /// values for changed ones, so nothing is silently lost. Both make the
    /// stored row the new baseline and clear `saved_changes`.
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model, Reload, Tracked};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut post = Tracked::<Post>::load(&db, 1).await?;
    /// post.reload(&db, Reload::DiscardChanges).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn reload(&mut self, db: &Database, policy: Reload) -> Result<()> {
        let id = self.identity()?.ok_or_else(|| {
            Error::not_found(format!(
                "Couldn't find {} without a primary key",
                iron_foundation::inflect::demodulize(std::any::type_name::<M>())
            ))
        })?;
        let stored = db
            .adapter()
            .find(&M::table_name(), id)
            .await?
            .ok_or_else(|| {
                Error::not_found(format!(
                    "Couldn't find {} with 'id'={id}",
                    iron_foundation::inflect::demodulize(std::any::type_name::<M>())
                ))
            })?;

        let local = object(self.model.to_row()?)?;
        match policy {
            Reload::DiscardChanges => {
                self.model = M::from_row_loaded(Json::Object(stored.clone()))?;
            }
            Reload::KeepChanges => {
                let mut merged = stored.clone();
                let changes = diff::<M>(&self.baseline, &local);
                for change in changes.iter() {
                    if let Some(value) = local.get(&change.column) {
                        merged.insert(change.column.clone(), value.clone());
                    }
                }
                self.model = M::from_row_loaded(Json::Object(merged))?;
            }
        }

        self.baseline = stored;
        self.saved = Changes::default();
        Ok(())
    }
}

fn object(value: Json) -> Result<JsonMap<String, Json>> {
    match value {
        Json::Object(map) => Ok(map),
        other => Err(Error::database(format!(
            "a model row must serialise to an object, got {other}"
        ))),
    }
}

fn diff<M: Model>(baseline: &JsonMap<String, Json>, current: &JsonMap<String, Json>) -> Changes {
    let mut changes = Changes::default();
    for column in M::COLUMNS {
        let old = baseline.get(*column).cloned().unwrap_or(Json::Null);
        let new = current.get(*column).cloned().unwrap_or(Json::Null);
        // The adapter assigns the primary key on insert. That assignment is
        // not a local change; changing an existing id still is.
        if *column == "id" && old.is_null() && !new.is_null() {
            continue;
        }
        if old != new {
            changes.push(Change {
                column: (*column).to_string(),
                old,
                new,
            });
        }
    }
    changes
}
