//! Rails' associations — `has_many`, `has_one`, `belongs_to`,
//! `has_many_through`, `has_and_belongs_to_many` — and the eager loading
//! that removes the N+1 query.

use std::collections::BTreeMap;

use serde_json::Value as Json;

use super::adapter::{Query, Where, WhereOp};
use super::{Database, Model};
use crate::error::Result;

impl Database {
    /// Children of a `has_many` association: `post_id` = `id`.
    pub async fn has_many<Child: Model>(
        &self,
        foreign_key: &str,
        parent_id: i64,
    ) -> Result<Vec<Child>> {
        Child::query(self)
            .where_eq(foreign_key, parent_id)
            .order_asc("id")
            .all()
            .await
    }

    /// The other side of `has_many` with one result: Rails' `has_one`.
    ///
    /// ```ignore
    /// let profile: Option<Profile> = db.has_one::<Profile>("user_id", user_id).await?;
    /// ```
    ///
    /// It takes the first child by `id`, so it is `has_many` narrowed to one
    /// row rather than a separate constraint: a `has_one` that the schema
    /// enforces with a unique index still reads as "the first child".
    pub async fn has_one<Child: Model>(
        &self,
        foreign_key: &str,
        parent_id: i64,
    ) -> Result<Option<Child>> {
        Child::query(self)
            .where_eq(foreign_key, parent_id)
            .order_asc("id")
            .first()
            .await
    }

    /// The other side of `has_many`: `belongs_to`.
    pub async fn belongs_to<Parent: Model>(&self, id: Option<i64>) -> Result<Option<Parent>> {
        match id {
            Some(id) => Parent::find_optional(self, id).await,
            None => Ok(None),
        }
    }

    /// The children's count without loading them: `post.comments.count`.
    pub async fn has_many_count<Child: Model>(
        &self,
        foreign_key: &str,
        parent_id: i64,
    ) -> Result<u64> {
        Child::query(self)
            .where_eq(foreign_key, parent_id)
            .count()
            .await
    }

    /// Rails' `has_many :comments, dependent: :destroy`: delete this parent's
    /// children and return how many were removed.
    ///
    /// ```ignore
    /// db.has_many_dependent::<Comment>("post_id", post_id).await?;
    /// ```
    ///
    /// This is an explicit call, not a hook on `destroy`: a delete that
    /// reaches into another table cannot be derived from the model type
    /// alone, so the caller asks for it. The delete takes the write lock
    /// once, so it cannot interleave with another writer, and it leaves every
    /// other parent's children alone.
    pub async fn has_many_dependent<Child: Model>(
        &self,
        foreign_key: &str,
        parent_id: i64,
    ) -> Result<u64> {
        Child::query(self)
            .where_eq(foreign_key, parent_id)
            .delete_all()
            .await
    }

    /// Children of several parents in two queries: Rails' `includes`.
    ///
    /// ```ignore
    /// let posts = Post::all(&db).await?;
    /// let ids: Vec<i64> = posts.iter().filter_map(|post| post.id).collect();
    /// let comments = db.preload::<Comment>("post_id", &ids).await?;
    /// ```
    ///
    /// The point is what it avoids: one query finds every child whose foreign
    /// key is in `parents`, so `comments[&post.id]` costs two queries for any
    /// number of parents instead of one per parent. That is the N+1 query Rails'
    /// `includes` exists to remove.
    ///
    /// Every parent gets an entry even when it has no children, so the result is
    /// treated as a complete map. Children whose foreign key is missing or not an
    /// integer are left out; they cannot be attached to a parent.
    pub async fn preload<Child: Model>(
        &self,
        foreign_key: &str,
        parents: &[i64],
    ) -> Result<BTreeMap<i64, Vec<Child>>> {
        let mut grouped: BTreeMap<i64, Vec<Child>> = BTreeMap::new();
        for parent in parents {
            grouped.entry(*parent).or_default();
        }
        if grouped.is_empty() {
            return Ok(grouped);
        }

        let mut wanted = parents.to_vec();
        wanted.sort_unstable();
        wanted.dedup();

        let children = Child::query(self)
            .where_in(foreign_key, wanted.iter().copied())
            .order_asc("id")
            .all()
            .await?;

        for child in children {
            let row = child.to_row()?;
            let key = match row.get(foreign_key) {
                Some(Json::Number(number)) => number.as_i64(),
                Some(Json::String(text)) => text.parse::<i64>().ok(),
                _ => None,
            };
            if let Some(key) = key {
                grouped.entry(key).or_default().push(child);
            }
        }
        Ok(grouped)
    }

    /// Rails' `has_many :tags, through: :taggings`.
    ///
    /// `join_key` is the column on the join model that points at the parent
    /// (`post_id` on `Tagging`) and `target_key` is the column that points at
    /// the target (`tag_id`). Two queries: the join rows, then the targets.
    ///
    /// ```ignore
    /// let tags: Vec<Tag> = db
    ///     .has_many_through::<Tagging, Tag>("post_id", post_id, "tag_id")
    ///     .await?;
    /// ```
    ///
    /// It deduplicates, so the same tag reached twice appears once, and it
    /// orders by the target's `id`, which is what Rails' default `order` does.
    /// It does not load the join rows into the result, and it has no
    /// equivalent of `through` conditions (`where` on the association) or of
    /// eager loading a `through` association for many parents at once.
    pub async fn has_many_through<Through: Model, Target: Model>(
        &self,
        join_key: &str,
        parent_id: i64,
        target_key: &str,
    ) -> Result<Vec<Target>> {
        let joins = Through::query(self)
            .where_eq(join_key, parent_id)
            .order_asc("id")
            .all()
            .await?;

        let rows: Vec<Json> = joins
            .iter()
            .map(|join| join.to_row())
            .collect::<Result<Vec<_>>>()?;
        let ids = target_ids(rows.iter(), target_key);
        if ids.is_empty() {
            return Ok(Vec::new());
        }

        Target::query(self)
            .where_in("id", ids)
            .order_asc("id")
            .all()
            .await
    }

    /// Rails' `has_and_belongs_to_many`, whose join table has no model.
    ///
    /// ```ignore
    /// let tags: Vec<Tag> = db
    ///     .has_and_belongs_to_many::<Tag>("posts_tags", "post_id", post_id, "tag_id")
    ///     .await?;
    /// ```
    ///
    /// This is [`Database::has_many_through`] without the join model: the
    /// join rows are read from `join_table` through the adapter, so a table
    /// holding nothing but the two foreign keys works as Rails' join table
    /// does. Two queries, deduplicated and ordered by the target's `id`; a
    /// join table that does not exist yet reads as no rows, so that is an
    /// empty result rather than an error.
    ///
    /// A target id that is missing, null or not an integer is left out; it
    /// cannot name a target.
    pub async fn has_and_belongs_to_many<Target: Model>(
        &self,
        join_table: &str,
        parent_key: &str,
        parent_id: i64,
        target_key: &str,
    ) -> Result<Vec<Target>> {
        let joins = self
            .adapter()
            .select(
                join_table,
                &Query {
                    wheres: vec![Where::new(parent_key, WhereOp::Eq, Json::from(parent_id))],
                    ..Query::new()
                },
            )
            .await?;

        let rows: Vec<Json> = joins.into_iter().map(Json::Object).collect();
        let ids = target_ids(rows.iter(), target_key);
        if ids.is_empty() {
            return Ok(Vec::new());
        }

        Target::query(self)
            .where_in("id", ids)
            .order_asc("id")
            .all()
            .await
    }
}

/// The target ids named by join rows, deduplicated and ordered.
///
/// A target id may be a number or a numeric string; anything else — missing,
/// null, not an integer — cannot name a target and is left out. Shared by
/// `has_many_through` and `has_and_belongs_to_many` so both read a join table
/// the same way.
fn target_ids<'a>(rows: impl Iterator<Item = &'a Json>, target_key: &str) -> Vec<i64> {
    let mut ids: Vec<i64> = Vec::new();
    for row in rows {
        match row.get(target_key) {
            Some(Json::Number(number)) => {
                if let Some(id) = number.as_i64() {
                    ids.push(id);
                }
            }
            Some(Json::String(text)) => {
                if let Ok(id) = text.parse::<i64>() {
                    ids.push(id);
                }
            }
            _ => {}
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}
