//! Rails-style calls on top of the model trait.
//!
//! Rust has no Ruby keyword arguments, so `Post.find_by(id: 1)` is not a valid
//! Rust expression. This module keeps the shape as close as the language
//! allows:
//!
//! ```text
//! use iron::prelude::*;
//!
//! let post = ar!(Post.find_by(id: 1)).await?;
//! let posts = ar!(Post.where(published: true))?
//!     .order_desc("created_at")
//!     .all()
//!     .await?;
//! let post = create!(Post, title: "Hello", published: true).await?;
//! update!(post, title: "Edited").await?;
//! destroy!(post).await?;
//! ```
//!
//! `ar!` is the literal form: it accepts the Ruby-looking expression inside the
//! macro. The plain Rust forms are [`find_by!`](crate::find_by),
//! [`where_!`](crate::where_), [`create!`](crate::create),
//! [`update!`](crate::update) and the other exported macros.
//!
//! A controller action already runs with its application database in scope.
//! A console, job or test can use [`with_database`], or set the process-wide
//! handle once with [`connect`].
//!
//! This is a call surface over the existing ORM, not a second ORM. Queries,
//! associations, callbacks, validations, dirty tracking and transactions keep
//! their existing implementations. `save`, `create!` and `update!` still do
//! not run validations behind your back; call the model's own `validate`
//! method where the application needs it.
//!
//! The trailing `!` is Rust's macro marker, not Rails' bang. `find_by!`
//! returns `Option`; use `find!` for a 404-raising find. A model declares its
//! associations with `#[model(has_many = "comments:Comment:post_id")]` and
//! friends, and the generated method uses this same active database:
//! `ar!(post.comments)`.
//!
//! The named attributes are application code, not request input. Use
//! `strong_params!` for a user-supplied hash, including `id`, timestamps and
//! foreign keys.

use std::cell::Cell;
use std::future::Future;
use std::mem::ManuallyDrop;
use std::pin::Pin;
use std::sync::OnceLock;
use std::task::{Context, Poll};

use serde_json::Value as Json;

use super::{Database, Model, QueryBuilder};
use crate::error::{Error, Result};

// The database active on this thread while a request action is polled. A scope
// future sets the pointer only around `poll` and the drop of the inner future,
// and restores the previous value before it returns, so a value never leaks
// into another task that runs on the same thread.
thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static CURRENT_DATABASE: Cell<*const Database> = const { Cell::new(std::ptr::null()) };
}

static DEFAULT_DATABASE: OnceLock<Database> = OnceLock::new();

/// Restores the previous database pointer when a poll or drop finishes.
struct DatabaseRestore(*const Database);

impl Drop for DatabaseRestore {
    fn drop(&mut self) {
        let _ = CURRENT_DATABASE.try_with(|cell| cell.set(self.0));
    }
}

fn set_current_database(db: *const Database) -> DatabaseRestore {
    let previous = CURRENT_DATABASE
        .try_with(|cell| cell.replace(db))
        .unwrap_or(std::ptr::null());
    DatabaseRestore(previous)
}

/// The future behind [`with_database`].
///
/// This is a hand-written scope instead of a `tokio::task_local!`: the hot
/// request path pays one thread-local pointer swap per poll instead of
/// swapping an `Option<Database>` in and out of a `RefCell`.
struct DatabaseScope<F> {
    db: Database,
    inner: ManuallyDrop<F>,
}

impl<F: Future> Future for DatabaseScope<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // SAFETY: neither field is moved out of the pinned future. The
        // pointer borrowed from `db` is used only during this poll and is
        // cleared before the function returns.
        let this = unsafe { self.get_unchecked_mut() };
        let _restore = set_current_database(&this.db);
        // SAFETY: `inner` is never moved; it is pinned along with `self`.
        let inner = unsafe { Pin::new_unchecked(&mut *this.inner) };
        inner.poll(cx)
    }
}

impl<F> Drop for DatabaseScope<F> {
    fn drop(&mut self) {
        // The inner future is dropped with the database in scope, as a
        // task-local scope does, so its own drop code can still reach it.
        let _restore = set_current_database(&self.db);
        // SAFETY: `inner` is dropped exactly once here and never read again.
        unsafe { std::ptr::drop_in_place(&mut *self.inner) };
    }
}

/// One named attribute for a finder, create or update call.
///
/// The macros pass `(stringify!(field), json_value)` pairs; application code
/// normally does not build this type by hand.
pub type Attributes = Vec<(&'static str, Json)>;

/// Set the process-wide database used when no scoped database is active.
///
/// Controllers do not need this: each action runs inside [`with_database`].
/// A console, background job or test process can set one handle once.
///
/// # Errors
///
/// Returns an error when a default database is already set. Use
/// [`with_database`] for a temporary override instead.
pub fn connect(db: Database) -> Result<()> {
    DEFAULT_DATABASE
        .set(db)
        .map_err(|_| Error::internal("the ActiveRecord database is already configured"))
}

/// Run `future` with `db` as the database for Rails-style calls.
///
/// The scope is task-local, so two tests or two requests can use different
/// databases without sharing state.
pub async fn with_database<F, T>(db: Database, future: F) -> T
where
    F: Future<Output = T>,
{
    DatabaseScope {
        db,
        inner: ManuallyDrop::new(future),
    }
    .await
}

/// The database this task uses for Rails-style calls.
///
/// A controller gets one from the application. Other code gets one from
/// [`with_database`] or [`connect`].
pub fn database() -> Result<Database> {
    let db = CURRENT_DATABASE
        .try_with(Cell::get)
        .unwrap_or(std::ptr::null());
    if !db.is_null() {
        // SAFETY: a non-null pointer is set only by a `DatabaseScope` while it
        // polls or drops its inner future, and it points to that scope's
        // pinned database, which outlives the call.
        return Ok(unsafe { (&*db).clone() });
    }
    DEFAULT_DATABASE.get().cloned().ok_or_else(|| {
        Error::internal(
            "no ActiveRecord database is active: call connect(db) or use with_database(db, ...)",
        )
    })
}

/// Convert one macro value to a JSON value.
///
/// This is public only because the exported macros expand in the caller's
/// crate. It is not part of the application API.
#[doc(hidden)]
pub fn value<T: Into<Json>>(value: T) -> Json {
    value.into()
}

/// Find a record by primary key.
pub async fn find<M: Model>(id: i64) -> Result<M> {
    let db = database()?;
    M::find(&db, id).await
}

/// Find the first record matching every named attribute.
pub async fn find_by<M: Model>(attributes: Attributes) -> Result<Option<M>> {
    let db = database()?;
    M::find_by_all(db, attributes).await
}

/// Find a record by named attributes, or create it when none matches.
///
/// This is not atomic: two callers can both miss and insert. Add a unique
/// index when the row must be unique.
pub async fn find_or_create_by<M: Model>(attributes: Attributes) -> Result<M> {
    if let Some(found) = find_by::<M>(attributes.clone()).await? {
        return Ok(found);
    }
    create::<M>(attributes).await
}

/// Start a query restricted by every named attribute.
pub fn filter<M: Model>(attributes: Attributes) -> Result<QueryBuilder<M>> {
    M::where_all(database()?, attributes)
}

/// Create and save a record from named attributes.
pub async fn create<M: Model>(attributes: Attributes) -> Result<M> {
    let db = database()?;
    M::create_attrs(db, attributes).await
}

/// Save a record with the active database.
pub async fn save<M: Model>(record: &mut M) -> Result<()> {
    let db = database()?;
    record.save(&db).await
}

/// Assign named attributes and save a record with the active database.
pub async fn update<M: Model>(record: &mut M, attributes: Attributes) -> Result<()> {
    let db = database()?;
    record.update_attrs(db, attributes).await
}

/// Delete a record with the active database.
pub async fn destroy<M: Model>(record: &mut M) -> Result<bool> {
    let db = database()?;
    record.destroy(&db).await
}

/// Every record, ordered by primary key, using the active database.
pub async fn all<M: Model>() -> Result<Vec<M>> {
    let db = database()?;
    M::all(&db).await
}

/// The first record, ordered by primary key, using the active database.
pub async fn first<M: Model>() -> Result<Option<M>> {
    let db = database()?;
    M::first(&db).await
}

/// The number of records, using the active database.
pub async fn count<M: Model>() -> Result<u64> {
    let db = database()?;
    M::count(&db).await
}

/// Find a record by primary key.
///
/// ```text
/// let post = find!(Post, 1).await?;
/// ```
#[macro_export]
macro_rules! find {
    ($model:ty, $id:expr $(,)?) => {
        $crate::orm::active_record::find::<$model>($id)
    };
}

/// Find the first record matching named attributes.
///
/// ```text
/// let post = find_by!(Post, id: 1).await?;
/// ```
#[macro_export]
macro_rules! find_by {
    ($model:ty, $($field:ident : $value:expr),+ $(,)?) => {
        $crate::orm::active_record::find_by::<$model>(vec![
            $( (stringify!($field), $crate::orm::active_record::value($value)) ),+
        ])
    };
}

/// Find a record by named attributes, or create it when none matches.
///
/// ```text
/// let post = find_or_create_by!(Post, title: "Hello").await?;
/// ```
#[macro_export]
macro_rules! find_or_create_by {
    ($model:ty, $($field:ident : $value:expr),+ $(,)?) => {
        $crate::orm::active_record::find_or_create_by::<$model>(vec![
            $( (stringify!($field), $crate::orm::active_record::value($value)) ),+
        ])
    };
}

/// Start a query with named equality conditions.
///
/// ```text
/// let posts = where_!(Post, published: true)?.order_desc("id").all().await?;
/// ```
#[macro_export]
macro_rules! where_ {
    ($model:ty, $($field:ident : $value:expr),+ $(,)?) => {
        $crate::orm::active_record::filter::<$model>(vec![
            $( (stringify!($field), $crate::orm::active_record::value($value)) ),+
        ])
    };
}

/// Create and save a record from named attributes.
///
/// ```text
/// let post = create!(Post, title: "Hello", published: true).await?;
/// ```
#[macro_export]
macro_rules! create {
    ($model:ty $(, $field:ident : $value:expr)* $(,)?) => {
        $crate::orm::active_record::create::<$model>(vec![
            $( (stringify!($field), $crate::orm::active_record::value($value)) ),*
        ])
    };
}

/// Assign named attributes and save an existing record.
///
/// ```text
/// update!(post, title: "Edited").await?;
/// ```
#[macro_export]
macro_rules! update {
    ($record:expr, $($field:ident : $value:expr),+ $(,)?) => {
        $crate::orm::active_record::update(&mut $record, vec![
            $( (stringify!($field), $crate::orm::active_record::value($value)) ),+
        ])
    };
}

/// Save an existing record with the active database.
///
/// ```text
/// save!(post).await?;
/// ```
#[macro_export]
macro_rules! save {
    ($record:expr $(,)?) => {
        $crate::orm::active_record::save(&mut $record)
    };
}

/// Delete an existing record with the active database.
///
/// ```text
/// let deleted = destroy!(post).await?;
/// ```
#[macro_export]
macro_rules! destroy {
    ($record:expr $(,)?) => {
        $crate::orm::active_record::destroy(&mut $record)
    };
}

/// Every record, using the active database.
///
/// ```text
/// let posts = all!(Post).await?;
/// ```
#[macro_export]
macro_rules! all {
    ($model:ty $(,)?) => {
        $crate::orm::active_record::all::<$model>()
    };
}

/// The first record, using the active database.
///
/// ```text
/// let first = first!(Post).await?;
/// ```
#[macro_export]
macro_rules! first {
    ($model:ty $(,)?) => {
        $crate::orm::active_record::first::<$model>()
    };
}

/// The number of records, using the active database.
///
/// ```text
/// let count = count!(Post).await?;
/// ```
#[macro_export]
macro_rules! count {
    ($model:ty $(,)?) => {
        $crate::orm::active_record::count::<$model>()
    };
}

/// Accept the literal Rails-looking expression inside a Rust macro.
///
/// ```text
/// let post = ar!(Post.find_by(id: 1)).await?;
/// let posts = ar!(Post.where(published: true))?.order_desc("id").all().await?;
/// let post = ar!(Post.create(title: "Hello", published: true)).await?;
/// ar!(post.update(title: "Edited")).await?;
/// ar!(post.destroy).await?;
/// ```
///
/// `ar!` is the closest Rust can get to Ruby's call syntax. Outside it, use
/// [`find_by!`](crate::find_by), [`where_!`](crate::where_) and the other
/// exported macros.
#[macro_export]
macro_rules! ar {
    ($model:ident . find ( $id:expr $(,)? )) => {
        $crate::find!($model, $id)
    };
    ($model:ident . find_by ( $($field:ident : $value:expr),+ $(,)? )) => {
        $crate::find_by!($model, $($field: $value),+)
    };
    ($model:ident . find_or_create_by ( $($field:ident : $value:expr),+ $(,)? )) => {
        $crate::find_or_create_by!($model, $($field: $value),+)
    };
    ($model:ident . where ( $($field:ident : $value:expr),+ $(,)? )) => {
        $crate::where_!($model, $($field: $value),+)
    };
    ($model:ident . create ( $($field:ident : $value:expr),* $(,)? )) => {
        $crate::create!($model, $($field: $value),*)
    };
    ($record:ident . update ( $($field:ident : $value:expr),+ $(,)? )) => {
        $crate::update!($record, $($field: $value),+)
    };
    ($record:ident . destroy) => {
        $crate::destroy!($record)
    };
    ($record:ident . save) => {
        $crate::save!($record)
    };
    ($model:ident . all) => {
        $crate::all!($model)
    };
    ($model:ident . first) => {
        $crate::first!($model)
    };
    ($model:ident . count) => {
        $crate::count!($model)
    };
    // Generated `has_many`, `has_one` and `belongs_to` methods. The exact
    // Rails field access `post.comments` cannot run a database query in Rust;
    // this calls the generated `comments()` method.
    ($record:ident . $association:ident) => {
        $record.$association()
    };
}
