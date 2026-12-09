//! Rails' `accepts_nested_attributes_for` for `has_many`.
//!
//! ```ignore
//! impl NestedAttributes for Post {
//!     type Child = Comment;
//!     fn foreign_key() -> &'static str {
//!         "post_id"
//!     }
//! }
//!
//! let mut post = Post::new("nested");
//! let count = db
//!     .save_with_nested(
//!         &mut post,
//!         vec![
//!             json!({ "body": "one" }),
//!             json!({ "body": "two" }),
//!         ],
//!     )
//!     .await?;
//! ```
//!
//! This module example is `ignore`d because it is a fragment: it names
//! `Post`, `Comment`, `db` and `json!` without defining or importing them.
//! The runnable example is on [`Database::save_with_nested`].
//!
//! # What is added, and what is not
//!
//! The trait is the declaration Rails writes as a class macro: implementing
//! it on the parent says which model the children are and which column on
//! the child points back at the parent. [`Database::save_with_nested`] is
//! the explicit call that replaces the hidden write Rails reaches through
//! `Post.create(comments_attributes: …)`; nothing changes in
//! [`Model::save`], so a save without this call writes no children.
//!
//! Three Rails behaviours are deliberately absent, rather than approximated:
//!
//! - **No `allow_destroy`.** Rails reads `_destroy` only when the
//!   declaration says `allow_destroy: true`; this trait has no such
//!   declaration, so `_destroy` is ignored. A row that is otherwise blank
//!   is rejected before it is read, exactly like a blank nested row Rails
//!   ignores.
//! - **No child collection to return.** Rust has no association proxy, so
//!   the children are written to the database; the caller reads them with
//!   [`Database::has_many`] as it would any other children. Rails updates
//!   `post.comments` in memory instead.
//! - **No nested collection inside a nested collection.** The attributes
//!   are one level of `has_many`; a child that itself accepts nested
//!   attributes can call [`Database::save_with_nested`] for its own
//!   children, but this call does not recurse into it.
//!
//! A posted row may name only the fields a form shows: a new child starts
//! from [`Default`](std::default::Default), and an id names an existing
//! child whose stored row is the base. That is why the child type must be
//! `Default`: `Comment::new(attributes)` in Rails has the same starting
//! point. A child is validated through [`NestedAttributes::validate_child`]
//! before it is written; the default hook does nothing, so an implementation
//! opts into the same rules its own route uses.
//!
//! A child id in the asked-for parent's scope updates that child, as Rails'
//! `fields_for` does. An id that is missing, or whose row names a
//! different parent, is a 404 rather than a re-parented row: Rails finds
//! children through the association, so it cannot see another parent's
//! child, and neither can this call.
//!
//! The parent is saved first, then each child, inside one
//! [`Database::transaction`], so a child that fails to deserialise or
//! fails to save rolls the parent and the earlier children back. The
//! parent's fields (including its id) are put back to their state at the
//! call, because the database rollback alone would leave the Rust value
//! holding an id the rollback removed.

use serde_json::{Map as JsonMap, Value as Json};

use super::{Database, Model, Validation};
use iron_foundation::error::{Error, Result};

/// Rails' `accepts_nested_attributes_for :children`.
///
/// Implement it on the parent; the associated type is the child, and
/// [`foreign_key`](NestedAttributes::foreign_key) is the column on the
/// child that points back at the parent (`"post_id"` for `Post` and
/// `Comment`).
///
/// ```
/// # use iron_orm::{Model, NestedAttributes};
/// # use serde::{Deserialize, Serialize};
/// # #[derive(Serialize, Deserialize, iron_orm::Model)]
/// # #[model(crate = "iron_orm")]
/// # struct Post { id: Option<i64>, title: String }
/// # #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
/// # #[model(crate = "iron_orm")]
/// # struct Comment { id: Option<i64>, post_id: i64, body: String }
/// impl NestedAttributes for Post {
///     type Child = Comment;
///     fn foreign_key() -> &'static str {
///         "post_id"
///     }
/// }
/// ```
pub trait NestedAttributes: Model {
    /// The `has_many` children.
    ///
    /// `Default` is required because a posted row may name only the fields
    /// the form shows: a new child starts from `Child::default()` and the
    /// attributes are written over it, as Rails' `Comment.new(attributes)`
    /// does. An id names an existing child, whose stored row is the base
    /// instead.
    type Child: Model + Default;

    /// The foreign key column on the child, e.g. `"post_id"`.
    ///
    /// ```
    /// # use iron_orm::{Model, NestedAttributes};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64, body: String }
    /// impl NestedAttributes for Post {
    ///     type Child = Comment;
    ///     fn foreign_key() -> &'static str {
    ///         "post_id"
    ///     }
    /// }
    /// assert_eq!(Post::foreign_key(), "post_id");
    /// ```
    fn foreign_key() -> &'static str;

    /// Whether a nested row is thrown away before it is read.
    ///
    /// The default is Rails' `reject_if: :all_blank`: every key other
    /// than `id` and `_destroy` is null, `false`, an empty string, or an
    /// empty array/object. There is one divergence: Rails does not count
    /// an id as blank, so a row holding only an id is not rejected;
    /// here an id with nothing to write is blank, because there is
    /// nothing to write.
    ///
    /// ```
    /// # use iron_orm::{Model, NestedAttributes};
    /// # use serde::{Deserialize, Serialize};
    /// # use serde_json::json;
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64, body: String }
    /// # impl NestedAttributes for Post {
    /// #     type Child = Comment;
    /// #     fn foreign_key() -> &'static str { "post_id" }
    /// # }
    /// assert!(Post::reject_if_blank(&json!({ "body": "" })));
    /// assert!(!Post::reject_if_blank(&json!({ "body": "one" })));
    /// ```
    fn reject_if_blank(row: &Json) -> bool {
        reject_all_blank(row)
    }

    /// Validate one child before it is written.
    ///
    /// Validation is explicit in iron, so the default returns an empty
    /// [`Validation`]. An implementation that wants the nested path to
    /// enforce what the child's own route enforces calls the model's
    /// `validate` here; a non-empty result is a 422 and rolls the parent and
    /// the earlier children back.
    ///
    /// ```
    /// # use iron_orm::{Model, NestedAttributes};
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64, body: String }
    /// # impl NestedAttributes for Post {
    /// #     type Child = Comment;
    /// #     fn foreign_key() -> &'static str { "post_id" }
    /// # }
    /// let errors = Post::validate_child(&Comment::default());
    /// assert!(errors.is_empty());
    /// ```
    fn validate_child(child: &Self::Child) -> Validation {
        let _ = child;
        Validation::new()
    }
}

impl Database {
    /// Rails' `Post.create(comments_attributes: […])`, as an explicit
    /// call.
    ///
    /// The parent is inserted or updated, then each non-blank row is
    /// read as a child of this parent and saved; the number of children
    /// written is returned. Everything runs in one transaction, and the
    /// parent is restored to its prior value (id included) if anything
    /// fails. Blank rows are skipped before they are deserialised, so
    /// `{ "body": "" }` is not an error. A row that is not a JSON object
    /// is a 422, as is a child that does not deserialise; an id that
    /// names no child of this parent is a 404.
    ///
    /// ```no_run
    /// # use iron_orm::{Database, Model, NestedAttributes};
    /// # use serde::{Deserialize, Serialize};
    /// # use serde_json::json;
    /// # #[derive(Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(Default, Serialize, Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64, body: String }
    /// # impl NestedAttributes for Post {
    /// #     type Child = Comment;
    /// #     fn foreign_key() -> &'static str { "post_id" }
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "nested".into() };
    /// let count = db
    ///     .save_with_nested(
    ///         &mut post,
    ///         vec![json!({ "body": "one" }), json!({ "body": "two" })],
    ///     )
    ///     .await?;
    /// assert_eq!(count, 2);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn save_with_nested<P: NestedAttributes>(
        &self,
        parent: &mut P,
        attributes: Vec<Json>,
    ) -> Result<usize> {
        // Kept so a failed transaction can put the Rust value back too.
        let baseline = parent.to_row()?;

        let parent_row = &mut *parent;
        let outcome = self
            .transaction(|db| async move {
                parent_row.save(&db).await?;
                let parent_id = parent_row.id().ok_or_else(|| {
                    Error::database(format!(
                        "{} was saved without a primary key",
                        model_name::<P>()
                    ))
                })?;

                let mut written = 0;
                for row in attributes {
                    if P::reject_if_blank(&row) {
                        continue;
                    }
                    let row = read_row::<P>(row)?;
                    let mut child = child_from_row::<P>(&db, parent_id, row).await?;
                    let errors = P::validate_child(&child);
                    if !errors.is_empty() {
                        return Err(Error::unprocessable(format!(
                            "invalid {} attributes: {}",
                            model_name::<P::Child>(),
                            errors.full_messages().join(", ")
                        )));
                    }
                    child.save(&db).await?;
                    written += 1;
                }
                Ok(written)
            })
            .await;

        match outcome {
            Ok(written) => Ok(written),
            Err(error) => {
                // The snapshot restored the rows; this restores the
                // parent, whose `save` assigned an id the rollback
                // removed.
                match P::from_row(baseline) {
                    Ok(restored) => *parent = restored,
                    Err(restore) => {
                        return Err(Error::database(format!(
                            "{} could not be restored after a nested save failed ({}): {}",
                            model_name::<P>(),
                            error.message(),
                            restore.message()
                        )))
                    }
                }
                Err(error)
            }
        }
    }
}

/// Rails' `reject_if: :all_blank`.
///
/// Exposed so an implementation of
/// [`NestedAttributes::reject_if_blank`] can add its own rule and still
/// call this one. A row that is not an object is not blank: it is
/// malformed and has to be reported rather than skipped.
///
/// ```
/// # use iron_orm::reject_all_blank;
/// # use serde_json::json;
/// assert!(reject_all_blank(&json!({ "body": "" })));
/// assert!(!reject_all_blank(&json!({ "body": "one" })));
/// ```
pub fn reject_all_blank(row: &Json) -> bool {
    let Json::Object(object) = row else {
        return false;
    };
    object
        .iter()
        .all(|(key, value)| key == "id" || key == "_destroy" || blank_value(value))
}

/// Ruby's `blank?` for the JSON values attributes carry.
fn blank_value(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::Bool(boolean) => !*boolean,
        Json::String(text) => text.trim().is_empty(),
        Json::Array(items) => items.is_empty(),
        Json::Object(object) => object.is_empty(),
        Json::Number(_) => false,
    }
}

/// A nested row has to be an object of attributes.
fn read_row<P: NestedAttributes>(row: Json) -> Result<JsonMap<String, Json>> {
    match row {
        Json::Object(object) => Ok(object),
        other => Err(Error::unprocessable(format!(
            "{} attributes must be objects, not {}",
            model_name::<P::Child>(),
            kind(&other)
        ))),
    }
}

/// The child row an attribute row describes, with its foreign key set and
/// an existing child read first so fields the row omits keep their
/// stored value, as Rails' nested assignment does.
async fn child_from_row<P: NestedAttributes>(
    db: &Database,
    parent_id: i64,
    mut attributes: JsonMap<String, Json>,
) -> Result<P::Child> {
    let id = nested_id::<P>(&attributes)?;
    attributes.remove("_destroy");

    let mut row = match id {
        Some(id) => {
            let existing = P::Child::find_optional(db, id)
                .await?
                .ok_or_else(|| missing_child::<P>(id, parent_id))?;
            let stored = object_of(existing.to_row()?)?;
            if !belongs_to(&stored, P::foreign_key(), parent_id) {
                return Err(missing_child::<P>(id, parent_id));
            }
            stored
        }
        // A new child starts from the model's defaults, so a posted row can
        // omit a column the form does not show (a timestamp, a defaulted
        // status) without the deserialiser seeing a partial object.
        None => object_of(P::Child::default().to_row()?)?,
    };

    for (key, value) in attributes {
        if key != "id" {
            row.insert(key, value);
        }
    }
    row.insert(P::foreign_key().to_string(), Json::Number(parent_id.into()));

    P::Child::from_row(Json::Object(row)).map_err(|error| {
        Error::unprocessable(format!(
            "invalid attributes for {}: {}",
            model_name::<P::Child>(),
            error.message()
        ))
    })
}

/// The `id` a nested row names: an integer, a numeric string, or none.
fn nested_id<P: NestedAttributes>(attributes: &JsonMap<String, Json>) -> Result<Option<i64>> {
    match attributes.get("id") {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(text)) if text.is_empty() => Ok(None),
        Some(Json::String(text)) => text.parse::<i64>().map(Some).map_err(|_| {
            Error::bad_request(format!(
                "invalid id `{text}` for {} attributes",
                model_name::<P::Child>()
            ))
        }),
        Some(Json::Number(number)) => number.as_i64().map(Some).ok_or_else(|| {
            Error::bad_request(format!(
                "invalid id `{number}` for {} attributes",
                model_name::<P::Child>()
            ))
        }),
        Some(other) => Err(Error::bad_request(format!(
            "invalid id {} for {} attributes",
            kind(other),
            model_name::<P::Child>()
        ))),
    }
}

fn object_of(row: Json) -> Result<JsonMap<String, Json>> {
    match row {
        Json::Object(object) => Ok(object),
        other => Err(Error::database(format!(
            "a stored row is not an object but {}",
            kind(&other)
        ))),
    }
}

fn belongs_to(row: &JsonMap<String, Json>, foreign_key: &str, parent_id: i64) -> bool {
    match row.get(foreign_key) {
        Some(Json::Number(number)) => number.as_i64() == Some(parent_id),
        Some(Json::String(text)) => text.parse::<i64>().ok() == Some(parent_id),
        _ => false,
    }
}

fn missing_child<P: NestedAttributes>(id: i64, parent_id: i64) -> Error {
    Error::not_found(format!(
        "Couldn't find {} with 'id'={id} for {} with 'id'={parent_id}",
        model_name::<P::Child>(),
        model_name::<P>()
    ))
}

fn model_name<M: Model>() -> String {
    iron_foundation::inflect::demodulize(std::any::type_name::<M>()).to_string()
}

fn kind(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "a boolean",
        Json::Number(_) => "a number",
        Json::String(_) => "a string",
        Json::Array(_) => "an array",
        Json::Object(_) => "an object",
    }
}
