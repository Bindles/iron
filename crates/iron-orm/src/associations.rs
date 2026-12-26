//! Rails' associations — `has_many`, `has_one`, `belongs_to`,
//! `has_many_through`, `has_and_belongs_to_many` — and the eager loading
//! that removes the N+1 query.

use std::collections::BTreeMap;

use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Direction, Order, Query, Where, WhereOp};
use super::{Database, Model};
use crate::Result;

impl Database {
    /// Children of a `has_many` association: `post_id` = `id`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64, body: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let id = post.id.unwrap();
    /// Comment { id: None, post_id: id, body: "Nice".into() }.save(&db).await?;
    /// let comments: Vec<Comment> = db.has_many("post_id", id).await?;
    /// assert_eq!(comments.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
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

    /// Rails' association scope: `has_many :comments, -> { where(published: true) }`.
    ///
    /// iron has no association proxy to hang a condition on, so the
    /// conditions are passed at the call site and ANDed with the foreign
    /// key in one query, ordered by `id`. With no conditions this is
    /// [`Database::has_many`].
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64, body: String, published: bool }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let id = post.id.unwrap();
    /// Comment { id: None, post_id: id, body: "Draft".into(), published: false }.save(&db).await?;
    /// let drafts = db
    ///     .has_many_where::<Comment>(
    ///         "post_id",
    ///         id,
    ///         &[Where::new("published", WhereOp::Eq, json!(false))],
    ///     )
    ///     .await?;
    /// assert_eq!(drafts.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A condition that matches no row is an empty result, not an error.
    /// There is no `unscope`, no conditional association and no chained
    /// `where` on the returned children, because there is no proxy to
    /// chain on; a condition is one more clause in this call's query.
    pub async fn has_many_where<Child: Model>(
        &self,
        foreign_key: &str,
        parent_id: i64,
        conditions: &[Where],
    ) -> Result<Vec<Child>> {
        let mut wheres = Vec::with_capacity(conditions.len() + 1);
        wheres.push(Where::new(foreign_key, WhereOp::Eq, Json::from(parent_id)));
        wheres.extend(conditions.iter().cloned());

        let rows = self
            .adapter()
            .select(
                &Child::table_name(),
                &Query {
                    wheres,
                    orders: vec![Order {
                        column: "id".to_string(),
                        direction: Direction::Asc,
                    }],
                    ..Query::new()
                },
            )
            .await?;

        rows.into_iter()
            .map(|row| Child::from_row_loaded(Json::Object(row)))
            .collect()
    }

    /// One equality condition, the common case of [`Database::has_many_where`].
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64, published: bool }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let id = post.id.unwrap();
    /// Comment { id: None, post_id: id, published: false }.save(&db).await?;
    /// let drafts = db
    ///     .has_many_where_eq::<Comment>("post_id", id, "published", false)
    ///     .await?;
    /// assert_eq!(drafts.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn has_many_where_eq<Child: Model>(
        &self,
        foreign_key: &str,
        parent_id: i64,
        column: &str,
        value: impl Into<Json>,
    ) -> Result<Vec<Child>> {
        self.has_many_where::<Child>(
            foreign_key,
            parent_id,
            &[Where::new(column, WhereOp::Eq, value.into())],
        )
        .await
    }

    /// The other side of `has_many` with one result: Rails' `has_one`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct User { id: Option<i64>, name: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Profile { id: Option<i64>, user_id: i64, bio: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut user = User { id: None, name: "Ada".into() };
    /// user.save(&db).await?;
    /// let id = user.id.unwrap();
    /// Profile { id: None, user_id: id, bio: "Engineer".into() }.save(&db).await?;
    /// let profile: Option<Profile> = db.has_one("user_id", id).await?;
    /// assert_eq!(profile.unwrap().bio, "Engineer");
    /// # Ok(())
    /// # }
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
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let parent: Option<Post> = db.belongs_to(post.id).await?;
    /// assert_eq!(parent.unwrap().title, "Hello");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn belongs_to<Parent: Model>(&self, id: Option<i64>) -> Result<Option<Parent>> {
        match id {
            Some(id) => Parent::find_optional(self, id).await,
            None => Ok(None),
        }
    }

    /// The children's count without loading them: `post.comments.count`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let id = post.id.unwrap();
    /// Comment { id: None, post_id: id }.save(&db).await?;
    /// let count = db.has_many_count::<Comment>("post_id", id).await?;
    /// assert_eq!(count, 1);
    /// # Ok(())
    /// # }
    /// ```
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
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let id = post.id.unwrap();
    /// Comment { id: None, post_id: id }.save(&db).await?;
    /// let removed = db.has_many_dependent::<Comment>("post_id", id).await?;
    /// assert_eq!(removed, 1);
    /// # Ok(())
    /// # }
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
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let ids = vec![post.id.unwrap()];
    /// Comment { id: None, post_id: ids[0] }.save(&db).await?;
    /// let comments = db.preload::<Comment>("post_id", &ids).await?;
    /// assert_eq!(comments[&ids[0]].len(), 1);
    /// # Ok(())
    /// # }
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

        let wanted = distinct_ids(parents);

        let children = Child::query(self)
            .where_in(foreign_key, wanted.iter().copied())
            .order_asc("id")
            .all()
            .await?;

        for child in children {
            let row = child.to_row()?;
            let Json::Object(object) = &row else {
                continue;
            };
            if let Some(key) = row_id(object, foreign_key) {
                grouped.entry(key).or_default().push(child);
            }
        }
        Ok(grouped)
    }

    /// One child per parent in one query: Rails' `includes` for `has_one`.
    ///
    /// The result is keyed by the parent id. A parent with no child is
    /// absent, and when two rows share a foreign key the first by `id` wins,
    /// exactly as [`Database::has_one`] reads it. No parents means no query
    /// and an empty map.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct User { id: Option<i64>, name: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Profile { id: Option<i64>, user_id: i64, bio: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut user = User { id: None, name: "Ada".into() };
    /// user.save(&db).await?;
    /// let ids = vec![user.id.unwrap()];
    /// Profile { id: None, user_id: ids[0], bio: "Engineer".into() }.save(&db).await?;
    /// let profiles = db.preload_has_one::<Profile>("user_id", &ids).await?;
    /// assert_eq!(profiles[&ids[0]].bio, "Engineer");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn preload_has_one<Child: Model>(
        &self,
        foreign_key: &str,
        parents: &[i64],
    ) -> Result<BTreeMap<i64, Child>> {
        let wanted = distinct_ids(parents);
        if wanted.is_empty() {
            return Ok(BTreeMap::new());
        }

        let children = Child::query(self)
            .where_in(foreign_key, wanted.iter().copied())
            .order_asc("id")
            .all()
            .await?;

        let mut by_parent = BTreeMap::new();
        for child in children {
            let row = child.to_row()?;
            let Json::Object(object) = &row else {
                continue;
            };
            if let Some(key) = row_id(object, foreign_key) {
                by_parent.entry(key).or_insert(child);
            }
        }
        Ok(by_parent)
    }

    /// Parents of several children in one query: Rails' `includes` for
    /// `belongs_to`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let ids = vec![post.id.unwrap()];
    /// Comment { id: None, post_id: ids[0] }.save(&db).await?;
    /// let posts = db.preload_belongs_to::<Post>(&ids).await?;
    /// if let Some(post) = posts.get(&ids[0]) {
    ///     assert_eq!(post.title, "Hello");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// The result is keyed by the parent's `id`. Every id that names a row
    /// gets an entry; two children pointing at one parent share it. Ids are
    /// deduplicated before the one query, so a repeated foreign key costs
    /// nothing.
    ///
    /// An id that names no row — a stale foreign key — is left out, which
    /// is the `nil` Rails' `belongs_to` returns for it. That is a map
    /// lookup, not the `RecordNotFound` a `find` would raise, so a missing
    /// parent cannot turn a listing into an error.
    ///
    /// This is the other direction from [`Database::preload`]: `preload`
    /// reads the child's table once for every parent's children, and this
    /// reads the parent's table once for every child's parent.
    pub async fn preload_belongs_to<Parent: Model>(
        &self,
        ids: &[i64],
    ) -> Result<BTreeMap<i64, Parent>> {
        let wanted = distinct_ids(ids);
        if wanted.is_empty() {
            return Ok(BTreeMap::new());
        }

        let parents = Parent::query(self)
            .where_in("id", wanted.iter().copied())
            .order_asc("id")
            .all()
            .await?;

        let mut by_id = BTreeMap::new();
        for parent in parents {
            if let Some(id) = parent.id() {
                by_id.insert(id, parent);
            }
        }
        Ok(by_id)
    }

    /// Rails' `includes(:tags)` for `has_many :tags, through: :taggings`
    /// across many parents, in two queries.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Tag { id: Option<i64>, name: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Tagging { id: Option<i64>, post_id: i64, tag_id: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let ids = vec![post.id.unwrap()];
    /// let mut tag = Tag { id: None, name: "rust".into() };
    /// tag.save(&db).await?;
    /// Tagging { id: None, post_id: ids[0], tag_id: tag.id.unwrap() }.save(&db).await?;
    /// let tags = db
    ///     .preload_through::<Tagging, Tag>("post_id", &ids, "tag_id")
    ///     .await?;
    /// assert_eq!(tags[&ids[0]].len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// This is what it avoids: one query reads every join row whose
    /// `join_key` is in `parents`, and one reads every target they name, so
    /// any number of parents costs two queries instead of one per parent
    /// (`includes` and the N+1 it removes). The result is a map rather than
    /// an association proxy: every parent gets an entry, even one with no
    /// children, so the map is complete. Children are deduplicated and
    /// ordered by the target's `id`, Rails' default `order`.
    ///
    /// Two divergences are deliberate rather than approximated:
    ///
    /// - **Values are not shared between parents.** A target reached from
    ///   two parents is read twice, once per parent, because Rust ownership
    ///   has no shared instance to hand both; Rails returns the one object
    ///   it loaded. Adding `Clone` to every model to approximate that
    ///   would narrow the trait for a nicety.
    /// - **No nested includes.** A target that itself has children is one
    ///   query per target when they are loaded; [`Database::preload_nested`]
    ///   is the two-level loader for a plain `has_many`. Conditions on the
    ///   target are [`Database::preload_through_where`]'s job, not this
    ///   call's.
    ///
    /// A target id in a join row may be an integer or a numeric string;
    /// a missing, null, fractional or non-numeric id names no target and
    /// is skipped, as [`Database::has_many_through`] skips it. A target
    /// row that no longer exists (a stale join row) is left out of its
    /// parent's list rather than reported: the join is not the record.
    /// A join table with no matching rows reads as empty; no parents
    /// means no queries and an empty map, and parents with no join rows
    /// cost only the join query because there is nothing to look up.
    pub async fn preload_through<Through: Model, Target: Model>(
        &self,
        join_key: &str,
        parents: &[i64],
        target_key: &str,
    ) -> Result<BTreeMap<i64, Vec<Target>>> {
        self.preload_through_where::<Through, Target>(join_key, parents, target_key, &[])
            .await
    }

    /// [`Database::preload_through`] with Rails' association scope on the
    /// target: `has_many :tags, -> { where(active: true) }, through: :taggings`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Tag { id: Option<i64>, name: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Tagging { id: Option<i64>, post_id: i64, tag_id: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let ids = vec![post.id.unwrap()];
    /// let mut tag = Tag { id: None, name: "rust".into() };
    /// tag.save(&db).await?;
    /// Tagging { id: None, post_id: ids[0], tag_id: tag.id.unwrap() }.save(&db).await?;
    /// let tags = db
    ///     .preload_through_where::<Tagging, Tag>(
    ///         "post_id",
    ///         &ids,
    ///         "tag_id",
    ///         &[Where::new("name", WhereOp::Eq, json!("rust"))],
    ///     )
    ///     .await?;
    /// assert_eq!(tags[&ids[0]].len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// The conditions are ANDed onto the target query, not the join table's:
    /// a join row pointing at a target that does not match is followed and
    /// then dropped with the target. That keeps the shape of
    /// [`Database::preload_through`] — two queries, a complete map, no
    /// duplicate parents — and a condition that matches nothing gives empty
    /// lists, not an error. With no conditions this is exactly
    /// `preload_through`.
    pub async fn preload_through_where<Through: Model, Target: Model>(
        &self,
        join_key: &str,
        parents: &[i64],
        target_key: &str,
        conditions: &[Where],
    ) -> Result<BTreeMap<i64, Vec<Target>>> {
        let mut grouped: BTreeMap<i64, Vec<Target>> = BTreeMap::new();
        for parent in parents {
            grouped.entry(*parent).or_default();
        }
        if grouped.is_empty() {
            return Ok(grouped);
        }

        let wanted: Vec<i64> = grouped.keys().copied().collect();
        let joins = self
            .adapter()
            .select(
                &Through::table_name(),
                &Query {
                    wheres: vec![Where::new(
                        join_key,
                        WhereOp::In,
                        Json::Array(wanted.iter().copied().map(Json::from).collect()),
                    )],
                    orders: vec![Order {
                        column: "id".to_string(),
                        direction: Direction::Asc,
                    }],
                    ..Query::new()
                },
            )
            .await?;

        let mut ids_by_parent: BTreeMap<i64, Vec<i64>> =
            wanted.iter().map(|parent| (*parent, Vec::new())).collect();
        for join in joins {
            let (Some(parent), Some(target)) = (row_id(&join, join_key), row_id(&join, target_key))
            else {
                continue;
            };
            if let Some(ids) = ids_by_parent.get_mut(&parent) {
                ids.push(target);
            }
        }
        for ids in ids_by_parent.values_mut() {
            *ids = distinct_ids(ids);
        }

        let flattened: Vec<i64> = ids_by_parent.values().flatten().copied().collect();
        let all_ids = distinct_ids(&flattened);
        if all_ids.is_empty() {
            return Ok(grouped);
        }

        let mut wheres = vec![Where::new(
            "id",
            WhereOp::In,
            Json::Array(all_ids.iter().copied().map(Json::from).collect()),
        )];
        wheres.extend(conditions.iter().cloned());
        let targets = self
            .adapter()
            .select(
                &Target::table_name(),
                &Query {
                    wheres,
                    orders: vec![Order {
                        column: "id".to_string(),
                        direction: Direction::Asc,
                    }],
                    ..Query::new()
                },
            )
            .await?;
        let mut rows_by_id: BTreeMap<i64, Json> = BTreeMap::new();
        for row in targets {
            if let Some(id) = row_id(&row, "id") {
                rows_by_id.insert(id, Json::Object(row));
            }
        }

        for (parent, ids) in ids_by_parent {
            let mut targets = Vec::new();
            for id in ids {
                if let Some(row) = rows_by_id.get(&id) {
                    targets.push(Target::from_row_loaded(row.clone())?);
                }
            }
            grouped.insert(parent, targets);
        }
        Ok(grouped)
    }

    /// Nested eager loading: Rails' `includes(comments: :replies)` for plain
    /// `has_many` associations, two levels deep in two queries.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64, body: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Reply { id: Option<i64>, comment_id: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let post_ids = vec![post.id.unwrap()];
    /// let mut comment = Comment { id: None, post_id: post_ids[0], body: "Nice".into() };
    /// comment.save(&db).await?;
    /// Reply { id: None, comment_id: comment.id.unwrap() }.save(&db).await?;
    /// let nested = db
    ///     .preload_nested::<Comment, Reply>("post_id", &post_ids, "comment_id")
    ///     .await?;
    /// for (comment, replies) in &nested[&post_ids[0]] {
    ///     assert_eq!(comment.body, "Nice");
    ///     assert_eq!(replies.len(), 1);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// `foreign_key` is the child's column that points at the parent
    /// (`comments.post_id`), and `child_key` is the grandchild's column that
    /// points at the child (`replies.comment_id`). The first query reads every
    /// child of every parent, the second reads every grandchild of every child
    /// it found, so any number of parents and children costs two queries
    /// rather than one per child. A parent with no children, and a child with
    /// no grandchildren, get empty vectors.
    ///
    /// The result keeps the pairing: each child is returned with its own
    /// grandchildren, and a child that has no `id` keeps an empty list. Every
    /// parent gets an entry, so the map is complete. Children and
    /// grandchildren are ordered by `id`, as [`Database::preload`] orders them;
    /// grandchildren are not shared between children, for the ownership reason
    /// [`Database::preload_through`] names.
    pub async fn preload_nested<Child: Model, Grandchild: Model>(
        &self,
        foreign_key: &str,
        parents: &[i64],
        child_key: &str,
    ) -> Result<BTreeMap<i64, Vec<(Child, Vec<Grandchild>)>>> {
        let children = self.preload::<Child>(foreign_key, parents).await?;
        let child_ids: Vec<i64> = children
            .values()
            .flatten()
            .filter_map(|child| child.id())
            .collect();
        let mut grandchildren = self.preload::<Grandchild>(child_key, &child_ids).await?;

        let mut nested: BTreeMap<i64, Vec<(Child, Vec<Grandchild>)>> = BTreeMap::new();
        for (parent, children) in children {
            let mut pairs = Vec::with_capacity(children.len());
            for child in children {
                let replies = child
                    .id()
                    .and_then(|id| grandchildren.remove(&id))
                    .unwrap_or_default();
                pairs.push((child, replies));
            }
            nested.insert(parent, pairs);
        }
        Ok(nested)
    }

    /// Rails' `has_many :tags, through: :taggings`.
    ///
    /// `join_key` is the column on the join model that points at the parent
    /// (`post_id` on `Tagging`) and `target_key` is the column that points at
    /// the target (`tag_id`). Two queries: the join rows, then the targets.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Tag { id: Option<i64>, name: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Tagging { id: Option<i64>, post_id: i64, tag_id: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut post = Post { id: None, title: "Hello".into() };
    /// post.save(&db).await?;
    /// let id = post.id.unwrap();
    /// let mut tag = Tag { id: None, name: "rust".into() };
    /// tag.save(&db).await?;
    /// Tagging { id: None, post_id: id, tag_id: tag.id.unwrap() }.save(&db).await?;
    /// let tags: Vec<Tag> = db
    ///     .has_many_through::<Tagging, Tag>("post_id", id, "tag_id")
    ///     .await?;
    /// assert_eq!(tags.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// It deduplicates, so the same tag reached twice appears once, and it
    /// orders by the target's `id`, which is what Rails' default `order` does.
    /// It does not load the join rows into the result, and it has no
    /// equivalent of `through` conditions (`where` on the association). For
    /// many parents, use [`Database::preload_through`], which is the eager
    /// loading this method does not do.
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
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Tag { id: Option<i64>, name: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut tag = Tag { id: None, name: "rust".into() };
    /// tag.save(&db).await?;
    /// let row = serde_json::Map::from_iter([
    ///     ("post_id".to_string(), json!(1)),
    ///     ("tag_id".to_string(), json!(tag.id.unwrap())),
    /// ]);
    /// db.adapter().insert("posts_tags", row).await?;
    /// let tags: Vec<Tag> = db
    ///     .has_and_belongs_to_many::<Tag>("posts_tags", "post_id", 1, "tag_id")
    ///     .await?;
    /// assert_eq!(tags.len(), 1);
    /// # Ok(())
    /// # }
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

/// The ids a loader reads, sorted and deduplicated.
fn distinct_ids(ids: &[i64]) -> Vec<i64> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The integer a row names in `column`: a JSON number or a numeric string.
///
/// Missing, null, fractional and non-numeric values name no row. Shared by
/// [`Database::preload_through`]'s join and target reads, so both skip the
/// same values `has_many_through` skips.
fn row_id(row: &JsonMap<String, Json>, column: &str) -> Option<i64> {
    match row.get(column) {
        Some(Json::Number(number)) => number.as_i64(),
        Some(Json::String(text)) => text.parse::<i64>().ok(),
        _ => None,
    }
}

/// The target ids named by join rows, deduplicated and ordered.
///
/// A target id may be a number or a numeric string; anything else — missing,
/// null, not an integer — cannot name a target and is left out. Shared by
/// `has_many_through` and `has_and_belongs_to_many` so both read a join table
/// the same way.
fn target_ids<'a>(rows: impl Iterator<Item = &'a Json>, target_key: &str) -> Vec<i64> {
    let ids: Vec<i64> = rows
        .filter_map(|row| match row {
            Json::Object(object) => row_id(object, target_key),
            _ => None,
        })
        .collect();
    distinct_ids(&ids)
}
