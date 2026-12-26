//! The query builder, the Rust counterpart of ActiveRecord relations.
//!
//! ```ignore
//! let drafts = Post::query(&db)
//!     .where_eq("published", false)
//!     .where_like("title", "%rust%")
//!     .order_desc("created_at")
//!     .limit(20)
//!     .all()
//!     .await?;
//! ```
//!
//! This module example is `ignore`d because it is a fragment: `Post` and `db`
//! are the application's. [`QueryBuilder`]'s methods carry the compiled
//! examples.
//!
//! Every method takes `self` and returns `Self`, so a query is built up in one
//! expression and executed by `all`/`first`/`count`/`exists`/`delete_all`.

use std::collections::BTreeMap;
use std::marker::PhantomData;

use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Aggregate, Direction, Order, Query, Where, WhereOp};
use super::Model;
use crate::{Error, Result};

/// A lazily-built query for one model.
///
/// ```
/// # use iron_orm::prelude::*;
/// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
/// # #[model(crate = "iron_orm")]
/// # struct Post { id: Option<i64>, title: String }
/// # fn main() {
/// let db = Database::memory();
/// let builder: QueryBuilder<Post> = Post::query(&db);
/// # assert!(builder.query().is_unrestricted());
/// # }
/// ```
#[derive(Debug)]
pub struct QueryBuilder<M: Model> {
    db: super::Database,
    query: Query,
    /// The column `counts` groups by; `None` for a row query.
    group: Option<String>,
    /// A count comparison `counts` applies to each group.
    having: Option<(WhereOp, u64)>,
    /// Whether duplicate rows or values are collapsed.
    distinct: bool,
    marker: PhantomData<M>,
}

// `#[derive(Clone)]` would require `M: Clone`, which is not needed to clone a
// query: the model type is only a marker.
impl<M: Model> Clone for QueryBuilder<M> {
    fn clone(&self) -> Self {
        QueryBuilder {
            db: self.db.clone(),
            query: self.query.clone(),
            group: self.group.clone(),
            having: self.having,
            distinct: self.distinct,
            marker: PhantomData,
        }
    }
}

impl<M: Model> QueryBuilder<M> {
    /// An unrestricted query for `M` against `db`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = QueryBuilder::<Post>::new(db).where_eq("title", "Hello");
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn new(db: super::Database) -> QueryBuilder<M> {
        QueryBuilder {
            db,
            query: Query::new(),
            group: None,
            having: None,
            distinct: false,
            marker: PhantomData,
        }
    }

    /// The underlying query, for inspection in tests.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let builder = Post::query(&db).where_eq("title", "Hello");
    /// assert_eq!(builder.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn query(&self) -> &Query {
        &self.query
    }

    fn push(mut self, column: &str, op: WhereOp, value: Json) -> Self {
        self.query.wheres.push(Where::new(column, op, value));
        self
    }

    /// `where(column = value)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, published: bool }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_eq("published", true);
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_eq(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Eq, value.into())
    }

    /// `where(column != value)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_not("title", "Draft");
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_not(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::NotEq, value.into())
    }

    /// `where(column > value)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_gt("views", 10);
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_gt(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Gt, value.into())
    }

    /// `where(column >= value)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_gte("views", 10);
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_gte(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Gte, value.into())
    }

    /// `where(column < value)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_lt("views", 10);
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_lt(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Lt, value.into())
    }

    /// `where(column <= value)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_lte("views", 10);
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_lte(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Lte, value.into())
    }

    /// `%` is a wildcard: `where_like("title", "%rust%")`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_like("title", "%rust%");
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_like(self, column: &str, pattern: &str) -> Self {
        self.push(column, WhereOp::Like, Json::String(pattern.to_string()))
    }

    /// Match if any of `columns` is `LIKE` `pattern`.
    ///
    /// The columns form one OR group that is ANDed with the other filters,
    /// which is what a multi-column search box needs: `title LIKE ? OR body
    /// LIKE ?`, alongside `published = true`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, body: String }
    /// let query = Post::query(&Database::memory()).where_any(&["title", "body"], "%rust%");
    /// assert_eq!(query.query().and_or_groups.len(), 1);
    /// ```
    pub fn where_any(mut self, columns: &[&str], pattern: &str) -> Self {
        let group = columns
            .iter()
            .map(|column| Where::new(*column, WhereOp::Like, Json::String(pattern.to_string())))
            .collect();
        self.query.and_or_groups.push(group);
        self
    }

    /// `where(column IN values)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_in("id", [1, 2, 3]);
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_in<I>(self, column: &str, values: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<Json>,
    {
        let values: Vec<Json> = values.into_iter().map(Into::into).collect();
        self.push(column, WhereOp::In, Json::Array(values))
    }

    /// `where(column NOT IN values)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_not_in("id", [1, 2]);
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_not_in<I>(self, column: &str, values: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<Json>,
    {
        let values: Vec<Json> = values.into_iter().map(Into::into).collect();
        self.push(column, WhereOp::NotIn, Json::Array(values))
    }

    /// `where(column IS NULL)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, body: Option<String> }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_null("body");
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_null(self, column: &str) -> Self {
        self.push(column, WhereOp::IsNull, Json::Null)
    }

    /// `where(column IS NOT NULL)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, body: Option<String> }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).where_not_null("body");
    /// # assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn where_not_null(self, column: &str) -> Self {
        self.push(column, WhereOp::IsNotNull, Json::Null)
    }

    /// Combine this query with another, OR-ing their conditions.
    ///
    /// `where_eq("a", 1).or(where_eq("b", 2))` matches rows satisfying
    /// either side. The other query contributes only its conditions: its
    /// order, limit and offset are ignored, as Rails' `or` ignores a
    /// relation's order. Both sides must carry the same joins, or the call
    /// returns an error: a join on one side alone would narrow the union.
    ///
    /// An empty side matches everything, so `.or(...)` on an unrestricted
    /// query is that query — the OR has a group with no conditions.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .where_eq("title", "Hello")
    ///     .or(Post::query(&db).where_gt("views", 10))?;
    /// # assert_eq!(query.query().or_groups.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    pub fn or(mut self, other: QueryBuilder<M>) -> Result<Self> {
        // Both sides have to stand on the same joins: `(a OR b) AND join` is
        // only the union when the join holds for both sides, so a query with
        // a different join is refused instead of silently narrowing the OR.
        if self.query.joins != other.query.joins {
            return Err(Error::database(
                "or() cannot combine queries with different joins",
            ));
        }
        // The base `wheres` is already the first group; the other query's
        // conditions become one more group, and its own OR groups stay groups.
        self.query.or_groups.push(other.query.wheres);
        self.query.or_groups.extend(other.query.or_groups);
        Ok(self)
    }

    /// Remove every condition on `column`.
    ///
    /// The clause can be in the base `WHERE`, in an `or()` group, or in a
    /// `where_any` group. A group that becomes empty is dropped: an empty OR
    /// group would match every row, which is not what removing one column
    /// means.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .where_eq("title", "Hello")
    ///     .where_gt("views", 10)
    ///     .unscope("title");
    /// assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn unscope(mut self, column: &str) -> Self {
        self.query.wheres.retain(|clause| clause.column != column);
        for group in &mut self.query.or_groups {
            group.retain(|clause| clause.column != column);
        }
        self.query.or_groups.retain(|group| !group.is_empty());
        for group in &mut self.query.and_or_groups {
            group.retain(|clause| clause.column != column);
        }
        self.query.and_or_groups.retain(|group| !group.is_empty());
        // An empty first group is `1 = 1`, so an OR would match everything.
        // Promote the first remaining branch so the OR keeps its meaning.
        if self.query.wheres.is_empty() && !self.query.or_groups.is_empty() {
            self.query.wheres = self.query.or_groups.remove(0);
        }
        self
    }

    /// Remove every `WHERE` condition, including `or()` and `where_any`
    /// groups. Order, limit, offset and joins stay.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .where_eq("title", "Hello")
    ///     .order_asc("id")
    ///     .unscope_where();
    /// assert!(query.query().wheres.is_empty());
    /// assert_eq!(query.query().orders.len(), 1);
    /// # }
    /// ```
    pub fn unscope_where(mut self) -> Self {
        self.query.wheres.clear();
        self.query.or_groups.clear();
        self.query.and_or_groups.clear();
        self
    }

    /// Rails' name for removing every `WHERE` condition: `except(:where)`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .where_eq("title", "Hello")
    ///     .except_where();
    /// assert!(query.query().wheres.is_empty());
    /// # }
    /// ```
    pub fn except_where(self) -> Self {
        self.unscope_where()
    }

    /// Remove every `ORDER BY` term. Filters, limit and offset stay.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .where_gt("views", 1)
    ///     .order_desc("views")
    ///     .unscope_order();
    /// assert!(query.query().orders.is_empty());
    /// assert_eq!(query.query().wheres.len(), 1);
    /// # }
    /// ```
    pub fn unscope_order(mut self) -> Self {
        self.query.orders.clear();
        self
    }

    /// Remove `limit`. Filters, order and offset stay.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .order_desc("views")
    ///     .limit(10)
    ///     .offset(20)
    ///     .unscope_limit();
    /// assert_eq!(query.query().limit, None);
    /// assert_eq!(query.query().offset, Some(20));
    /// # }
    /// ```
    pub fn unscope_limit(mut self) -> Self {
        self.query.limit = None;
        self
    }

    /// Remove `offset`. Filters, order and limit stay.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .limit(10)
    ///     .offset(20)
    ///     .unscope_offset();
    /// assert_eq!(query.query().limit, Some(10));
    /// assert_eq!(query.query().offset, None);
    /// # }
    /// ```
    pub fn unscope_offset(mut self) -> Self {
        self.query.offset = None;
        self
    }

    /// Combine another builder into this one with `AND`.
    ///
    /// Base `wheres`, `and_or_groups`, joins and orders are appended, the
    /// other builder's limit/offset win when they are set, and `distinct` is
    /// kept if either side has it. The other builder's database is ignored:
    /// both builders must describe the same model and connection.
    ///
    /// Either builder with `or()` groups, `group_by` or `having` is refused,
    /// because those cannot be combined without changing what the query means.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64, published: bool }
    /// # fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .where_eq("published", true)
    ///     .merge(Post::query(&db).where_gt("views", 10))?;
    /// assert_eq!(query.query().wheres.len(), 2);
    /// # Ok(())
    /// # }
    /// ```
    pub fn merge(mut self, other: QueryBuilder<M>) -> Result<Self> {
        if !self.query.or_groups.is_empty() || !other.query.or_groups.is_empty() {
            return Err(Error::database(
                "merge cannot combine a builder with or() groups",
            ));
        }
        if self.group.is_some()
            || self.having.is_some()
            || other.group.is_some()
            || other.having.is_some()
        {
            return Err(Error::database("merge cannot combine a grouped count"));
        }
        self.query.wheres.extend(other.query.wheres);
        self.query.and_or_groups.extend(other.query.and_or_groups);
        self.query.joins.extend(other.query.joins);
        self.query.orders.extend(other.query.orders);
        if other.query.limit.is_some() {
            self.query.limit = other.query.limit;
        }
        if other.query.offset.is_some() {
            self.query.offset = other.query.offset;
        }
        self.distinct |= other.distinct;
        Ok(self)
    }

    /// Restrict to rows that have a matching row in another table.
    ///
    /// `Post::query(&db).joins::<Comment>("id", "post_id")` returns posts
    /// that have at least one comment: an inner join used as a predicate.
    /// Two matching comments still return the post once, which keeps the
    /// in-memory and SQLite answers the same (`EXISTS`, not a duplicate
    /// source). `left` is this model's column, `right` the other table's.
    ///
    /// A joined query can be read (`all`, `first`, `count`, aggregates) but
    /// not bulk-written: `delete_all` and `update_all` report that a join is
    /// not a target.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Comment { id: Option<i64>, post_id: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).joins::<Comment>("id", "post_id");
    /// # assert_eq!(query.query().joins.len(), 1);
    /// # }
    /// ```
    pub fn joins<Other: Model>(mut self, left: &str, right: &str) -> Self {
        self.query
            .joins
            .push(super::adapter::Join::new(Other::table_name(), left, right));
        self
    }

    /// Collapse duplicate rows in the results that read values.
    ///
    /// `count()` then counts distinct rows, and `pluck`/`pluck_many` return
    /// each distinct value (or tuple) once, which is Rails'
    /// `distinct.count` and `distinct.pluck`. `all()` already reads each
    /// stored row once, so it has nothing to collapse.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, published: bool }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).distinct();
    /// # assert_eq!(query.query().wheres.len(), 0);
    /// # }
    /// ```
    pub fn distinct(mut self) -> Self {
        self.distinct = true;
        self
    }

    /// Append an `ORDER BY` term.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).order("views", Direction::Desc);
    /// # assert_eq!(query.query().orders.len(), 1);
    /// # }
    /// ```
    pub fn order(self, column: &str, direction: Direction) -> Self {
        let mut builder = self;
        builder.query.orders.push(Order {
            column: column.to_string(),
            direction,
        });
        builder
    }

    /// Append an ascending `ORDER BY` term.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).order_asc("title").order_asc("id");
    /// assert_eq!(query.query().orders.len(), 2);
    /// # }
    /// ```
    pub fn order_asc(self, column: &str) -> Self {
        self.order(column, Direction::Asc)
    }

    /// Append a descending `ORDER BY` term.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).order_desc("views");
    /// # assert_eq!(query.query().orders.len(), 1);
    /// # }
    /// ```
    pub fn order_desc(self, column: &str) -> Self {
        self.order(column, Direction::Desc)
    }

    /// Replace every order with one column and direction.
    ///
    /// `order_*` appends, as Rails does; `reorder` is how the order a caller
    /// already set — or the `id` order `all` falls back to — is thrown away.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db)
    ///     .order_asc("id")
    ///     .reorder("views", Direction::Desc);
    /// assert_eq!(query.query().orders.len(), 1);
    /// # }
    /// ```
    pub fn reorder(mut self, column: &str, direction: Direction) -> Self {
        self.query.orders.clear();
        self.query.orders.push(Order {
            column: column.to_string(),
            direction,
        });
        self
    }

    /// Replace the order with one ascending column.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).order_desc("id").reorder_asc("title");
    /// assert_eq!(query.query().orders.len(), 1);
    /// # }
    /// ```
    pub fn reorder_asc(self, column: &str) -> Self {
        self.reorder(column, Direction::Asc)
    }

    /// Replace the order with one descending column.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).reorder_desc("views");
    /// # assert_eq!(query.query().orders.len(), 1);
    /// # }
    /// ```
    pub fn reorder_desc(self, column: &str) -> Self {
        self.reorder(column, Direction::Desc)
    }

    /// Return at most `limit` rows.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).limit(20);
    /// assert_eq!(query.query().limit, Some(20));
    /// # }
    /// ```
    pub fn limit(mut self, limit: u32) -> Self {
        self.query.limit = Some(limit);
        self
    }

    /// Skip `offset` rows before returning any.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).limit(20).offset(40);
    /// assert_eq!(query.query().offset, Some(40));
    /// # }
    /// ```
    pub fn offset(mut self, offset: u32) -> Self {
        self.query.offset = Some(offset);
        self
    }

    /// Page `page` (1-based) of `per_page` rows.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # fn main() {
    /// let db = Database::memory();
    /// let second = Post::query(&db).page(2, 25);
    /// assert_eq!(second.query().offset, Some(25));
    /// let deep = Post::query(&db).page(u32::MAX, 100);
    /// assert_eq!(deep.query().offset, Some(u32::MAX));
    /// # }
    /// ```
    pub fn page(mut self, page: u32, per_page: u32) -> Self {
        let page = page.max(1);
        self.query.limit = Some(per_page);
        // A hostile page number must not overflow into a small offset. The
        // adapter still sees an `OFFSET`, so callers also check the count
        // before running a page far beyond the end.
        self.query.offset = Some(page.saturating_sub(1).saturating_mul(per_page));
        self
    }

    // ----- execution ------------------------------------------------------

    /// Run the query.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let posts = Post::query(&db).order_desc("views").all().await?;
    /// # assert!(posts.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn all(mut self) -> Result<Vec<M>> {
        if self.query.orders.is_empty() {
            // Rails orders by primary key when no order is given, which makes
            // `Post.all` stable instead of adapter-dependent.
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        self.load().await
    }

    /// Run the query and build models, using the typed SQLite path when this
    /// handle owns a SQLite adapter. Other adapters keep the JSON boundary.
    async fn load(self) -> Result<Vec<M>> {
        #[cfg(feature = "sqlite")]
        if let Some(sqlite) = self.db.sqlite_adapter() {
            let table = M::table_name();
            return crate::observer::traced_query(
                || format!("select {table}"),
                sqlite.select_typed::<M>(&table, &self.query),
                |rows| rows.len(),
            )
            .await;
        }
        let rows = self
            .db
            .adapter()
            .select(&M::table_name(), &self.query)
            .await?;
        rows.into_iter()
            .map(|row| M::from_row_loaded(Json::Object(row)))
            .collect()
    }

    /// Walk every matching row in id order, one batch at a time.
    ///
    /// The query's own order, limit and offset are ignored: the walk needs a
    /// stable key, so it orders by `id` and pages with `id > last`. A batch of
    /// zero is an error. The callback can stop the walk by returning an error.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut seen = 0;
    /// Post::query(&db)
    ///     .find_each(500, |_post| {
    ///         seen += 1;
    ///         Ok(())
    ///     })
    ///     .await?;
    /// # assert_eq!(seen, 0);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn find_each(
        self,
        batch: u32,
        mut visit: impl FnMut(&M) -> Result<()>,
    ) -> Result<()> {
        self.in_batches(batch, |rows| {
            for model in &rows {
                visit(model)?;
            }
            Ok(())
        })
        .await
    }

    /// Walk every matching row in id order, one `Vec` of models at a time.
    ///
    /// This is [`QueryBuilder::find_each`] with the batch handed over instead
    /// of one row at a time, so a caller that wants the whole batch (a bulk
    /// update, a JSON response) does not rebuild it. The query's own order,
    /// limit and offset are ignored: the cursor is the last id, so a later
    /// batch does not skip or repeat a row. A batch of zero is an error, and
    /// the callback can stop the walk by returning an error.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut batches = 0;
    /// Post::query(&db).in_batches(500, |_posts| {
    ///     batches += 1;
    ///     Ok(())
    /// })
    /// .await?;
    /// # assert_eq!(batches, 0);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn in_batches(
        self,
        batch: u32,
        mut visit: impl FnMut(Vec<M>) -> Result<()>,
    ) -> Result<()> {
        if batch == 0 {
            return Err(Error::database(
                "in_batches needs a batch size of at least 1",
            ));
        }
        let batch_size = batch as usize;
        let base = self.query;
        let mut last = 0i64;
        loop {
            let mut page = base.clone();
            page.orders = vec![Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            }];
            // A cursor that is ANDed with the rest, not a `wheres` entry: an
            // `or()` group would bypass a base clause and return old ids again.
            page.and_or_groups
                .push(vec![Where::new("id", WhereOp::Gt, Json::from(last))]);
            // One extra row says whether another page exists without a second
            // count query, so an exact multiple costs no empty round trip.
            page.limit = Some(batch.saturating_add(1));
            page.offset = None;
            let rows = self.db.adapter().select(&M::table_name(), &page).await?;
            let has_more = rows.len() > batch_size;
            let mut models = Vec::with_capacity(rows.len().min(batch_size));
            for row in rows.into_iter().take(batch_size) {
                let model = M::from_row_loaded(Json::Object(row))?;
                last = model
                    .id()
                    .ok_or_else(|| Error::database("in_batches got a row without a primary key"))?;
                models.push(model);
            }
            if !models.is_empty() {
                visit(models)?;
            }
            if !has_more {
                break;
            }
        }
        Ok(())
    }

    /// The first row, or `None`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let first = Post::query(&db).first().await?;
    /// # assert!(first.is_none());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn first(mut self) -> Result<Option<M>> {
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        self.query.limit = Some(1);
        let mut rows = self.load().await?;
        Ok(rows.pop())
    }

    /// The last row, or `None`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let last = Post::query(&db).last().await?;
    /// # assert!(last.is_none());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn last(mut self) -> Result<Option<M>> {
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Desc,
            });
        }
        self.query.limit = Some(1);
        let mut rows = self.load().await?;
        Ok(rows.pop())
    }

    /// The single matching row, erroring when there is none.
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
    /// let found = Post::query(&db).where_eq("title", "Hello").one().await?;
    /// assert_eq!(found.title, "Hello");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn one(self) -> Result<M> {
        self.first()
            .await?
            .ok_or_else(|| Error::not_found(format!("no {} matched the query", M::table_name())))
    }

    /// The one and only matching row.
    ///
    /// Rails 7.1 added `sole` for a query that must match exactly one row: a
    /// missing row is a 404, and more than one is a 409 instead of quietly
    /// returning the first. The query stops after two rows, so an ambiguous
    /// query answers without reading the rest.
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
    /// let found = Post::query(&db).where_eq("title", "Hello").sole().await?;
    /// # assert_eq!(found.title, "Hello");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn sole(mut self) -> Result<M> {
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        self.query.limit = Some(2);
        let rows = self
            .db
            .adapter()
            .select(&M::table_name(), &self.query)
            .await?;
        match rows.len() {
            0 => Err(Error::not_found(format!(
                "no {} matched the query",
                M::table_name()
            ))),
            1 => {
                let row = rows.into_iter().next().expect("one row");
                M::from_row_loaded(Json::Object(row))
            }
            _ => Err(Error::conflict(format!(
                "more than one {} matched the query",
                M::table_name()
            ))),
        }
    }

    /// The one row matching `column = value`, or a 404 or 409.
    ///
    /// This is Rails' `find_sole_by`; see [`QueryBuilder::sole`] for the
    /// conflict rule.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let found = Post::query(&db).find_sole_by("title", "Hello").await;
    /// assert!(found.is_err());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn find_sole_by(self, column: &str, value: impl Into<Json>) -> Result<M> {
        self.where_eq(column, value).sole().await
    }

    /// The first matching row, with the builder's conditions applied.
    ///
    /// This is Rails' `find_by`, which is `where(...).take`: an order already
    /// on the builder decides which match is first, and `id` decides when
    /// there is none.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let found = Post::query(&db).find_by("title", "Hello").await?;
    /// # assert!(found.is_none());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn find_by(self, column: &str, value: impl Into<Json>) -> Result<Option<M>> {
        self.where_eq(column, value).first().await
    }

    /// Find the first row matching this builder and `column`, or create one.
    ///
    /// The closure builds the new model; `column` is set to `value` in its row
    /// before it is saved, so a lookup column cannot be forgotten. The
    /// builder's other conditions are predicates, not attributes: they are not
    /// copied into the new row, which is how Rails reads a relation's
    /// `find_or_create_by`.
    ///
    /// Two concurrent callers can both miss and both insert: there is no
    /// unique constraint here, so the race is named rather than hidden. Add an
    /// index (or a database-level uniqueness rule) when the row must be unique.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let post = Post::query(&db)
    ///     .find_or_create_by("title", "Hello", || Post {
    ///         id: None,
    ///         title: String::new(),
    ///         views: 0,
    ///     })
    ///     .await?;
    /// assert_eq!(post.title, "Hello");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn find_or_create_by(
        self,
        column: &str,
        value: impl Into<Json>,
        build: impl FnOnce() -> M,
    ) -> Result<M> {
        require_column::<M>(column)?;
        let mut value = value.into();
        // Use the declared column's rules when they are known, so `"10"`
        // finds a numeric 10 instead of missing and inserting a second row.
        if let Some(schema) = self.db.adapter().schema(&M::table_name()).await? {
            if let Some(schema_column) = schema.column(column) {
                value = schema_column.kind.coerce(value)?;
            }
        }
        if let Some(found) = self.clone().find_by(column, value.clone()).await? {
            return Ok(found);
        }

        let mut row = build().to_row()?;
        let Json::Object(object) = &mut row else {
            return Err(Error::database("model did not serialise to an object"));
        };
        object.insert(column.to_string(), value);
        let mut model = M::from_row(row)?;
        model.save(&self.db).await?;
        Ok(model)
    }

    /// Find the first matching row, or build one without saving it.
    ///
    /// This is Rails' `find_or_initialize_by`: the second value of the tuple
    /// is `true` when the model was built and not persisted. The caller
    /// decides whether to save it, which is the difference from
    /// [`QueryBuilder::find_or_create_by`].
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let (post, new) = Post::query(&db)
    ///     .find_or_initialize_by("title", "Hello", || Post {
    ///         id: None,
    ///         title: String::new(),
    ///         views: 0,
    ///     })
    ///     .await?;
    /// assert!(new);
    /// assert_eq!(post.title, "Hello");
    /// assert_eq!(Post::count(&db).await?, 0);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn find_or_initialize_by(
        self,
        column: &str,
        value: impl Into<Json>,
        build: impl FnOnce() -> M,
    ) -> Result<(M, bool)> {
        require_column::<M>(column)?;
        let mut value: Json = value.into();
        // Use the declared column's rules, as `find_or_create_by` does, so
        // `"10"` finds a numeric 10 instead of building a duplicate.
        if let Some(schema) = self.db.adapter().schema(&M::table_name()).await? {
            if let Some(schema_column) = schema.column(column) {
                value = schema_column.kind.coerce(value)?;
            }
        }
        if let Some(found) = self.clone().find_by(column, value.clone()).await? {
            return Ok((found, false));
        }
        let mut row = build().to_row()?;
        let Json::Object(object) = &mut row else {
            return Err(Error::database("model did not serialise to an object"));
        };
        object.insert(column.to_string(), value);
        Ok((M::from_row(row)?, true))
    }

    /// Insert a row, or find the row that made the insert fail.
    ///
    /// This is Rails' `create_or_find_by`: it inserts first and only reads
    /// when the insert fails, which is the opposite order from
    /// [`QueryBuilder::find_or_create_by`]. A unique index turns a concurrent
    /// insert into one winner and one reader; without one, both callers insert
    /// and this cannot tell them apart. An insert that fails for another
    /// reason (a missing required column, a broken constraint) is returned
    /// unchanged when no matching row exists.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let build = || Post { id: None, title: "Hello".into(), views: 0 };
    /// let post = Post::query(&db).create_or_find_by("title", "Hello", build).await?;
    /// assert_eq!(post.title, "Hello");
    /// # Ok(())
    /// # }
    /// ```
    pub async fn create_or_find_by(
        self,
        column: &str,
        value: impl Into<Json>,
        build: impl FnOnce() -> M,
    ) -> Result<M> {
        require_column::<M>(column)?;
        let mut value = value.into();
        if let Some(schema) = self.db.adapter().schema(&M::table_name()).await? {
            if let Some(schema_column) = schema.column(column) {
                value = schema_column.kind.coerce(value)?;
            }
        }
        let mut row = build().to_row()?;
        let Json::Object(object) = &mut row else {
            return Err(Error::database("model did not serialise to an object"));
        };
        object.insert(column.to_string(), value.clone());
        let mut model = M::from_row(row)?;
        match model.save(&self.db).await {
            Ok(()) => Ok(model),
            // Only a uniqueness conflict on this column is the race this
            // method is for. A hook error or another index must not be
            // hidden behind an unrelated row.
            Err(insert_error) if insert_error.is_unique_violation_on(column) => {
                match self.clone().find_by(column, value).await? {
                    Some(found) => Ok(found),
                    None => Err(insert_error),
                }
            }
            Err(insert_error) => Err(insert_error),
        }
    }

    /// How many rows match, without loading them.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, published: bool }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let published = Post::query(&db).where_eq("published", true).count().await?;
    /// # assert_eq!(published, 0);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn count(self) -> Result<u64> {
        if self.distinct {
            return self
                .db
                .adapter()
                .count_distinct(&M::table_name(), &self.query, None)
                .await;
        }
        self.db.adapter().count(&M::table_name(), &self.query).await
    }

    /// Whether at least one row matches.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let any = Post::query(&db).where_eq("title", "Hello").exists().await?;
    /// # assert!(!any);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn exists(mut self) -> Result<bool> {
        // `EXISTS` is a question about one row, not a count: stop after the
        // first match instead of asking SQLite to count every one.
        self.query.limit = Some(1);
        self.query.offset = None;
        let rows = self
            .db
            .adapter()
            .select(&M::table_name(), &self.query)
            .await?;
        Ok(!rows.is_empty())
    }

    /// Whether at least one row matches.
    ///
    /// This is Rails' `any?`: the same question as [`QueryBuilder::exists`],
    /// named for a collection.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// assert!(!Post::query(&db).any().await?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn any(self) -> Result<bool> {
        self.exists().await
    }

    /// Whether no row matches.
    ///
    /// This is Rails' `none?`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// assert!(Post::query(&db).none().await?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn none(self) -> Result<bool> {
        Ok(!self.exists().await?)
    }

    /// `SELECT COUNT(*)` for a page of results, in one call.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let (total, page) = Post::query(&db).page(1, 20).count_and_all().await?;
    /// # assert_eq!(total, 0);
    /// # assert!(page.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn count_and_all(self) -> Result<(u64, Vec<M>)> {
        let total = self.clone().count().await?;
        let rows = self.all().await?;
        Ok((total, rows))
    }

    /// Every matching row, ordered by `id` when the builder has no order.
    ///
    /// That is the default `all` applies, and the reason the aggregates
    /// below are stable instead of adapter-dependent.
    async fn rows(mut self) -> Result<Vec<JsonMap<String, Json>>> {
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        self.db
            .adapter()
            .select(&M::table_name(), &self.query)
            .await
    }

    /// One column from every matching row, in the builder's order.
    ///
    /// A SQL adapter projects the column in the statement, so a pluck does
    /// not carry every other column over the boundary; the memory and file
    /// adapters read whole rows. `distinct().pluck(...)` collapses duplicate
    /// values.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let titles = Post::query(&db).order_asc("title").pluck("title").await?;
    /// # assert!(titles.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn pluck(self, column: &str) -> Result<Vec<Json>> {
        require_column::<M>(column)?;
        let mut rows = self.pluck_many(&[column]).await?;
        Ok(rows
            .drain(..)
            .map(|mut row| row.pop().unwrap_or(Json::Null))
            .collect())
    }

    /// Several columns from every matching row, in the builder's order.
    ///
    /// This is Rails' `pluck(:id, :title)` without the splat: one row of
    /// values per match, in the column order the caller names. A SQL adapter
    /// selects only these columns.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let rows = Post::query(&db).pluck_many(&["id", "title"]).await?;
    /// # assert!(rows.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn pluck_many(mut self, columns: &[&str]) -> Result<Vec<Vec<Json>>> {
        if columns.is_empty() {
            return Err(Error::database("pluck_many needs at least one column"));
        }
        for column in columns {
            require_column::<M>(column)?;
        }
        // The default row order keeps a plain pluck stable. A distinct pluck
        // cannot order by a column it does not return, so it keeps storage
        // order, exactly as Rails' `distinct.pluck` does.
        if self.query.orders.is_empty() && !self.distinct {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        let columns: Vec<String> = columns.iter().map(|column| column.to_string()).collect();
        self.db
            .adapter()
            .project(&M::table_name(), &self.query, &columns, self.distinct)
            .await
    }

    /// The sum of one numeric column, and `0` when nothing matches.
    ///
    /// A SQL adapter computes `SUM` in the statement; the memory and file
    /// adapters read the rows and add them. `NULL` is skipped, as SQL's `SUM`
    /// skips it, integer values stay integers unless they overflow, and a
    /// non-numeric value is an error rather than a quietly wrong total.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let total = Post::query(&db).sum("views").await?;
    /// assert_eq!(total, json!(0));
    /// # Ok(())
    /// # }
    /// ```
    pub async fn sum(mut self, column: &str) -> Result<Json> {
        require_column::<M>(column)?;
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        let total = self
            .db
            .adapter()
            .aggregate(&M::table_name(), &self.query, column, Aggregate::Sum)
            .await?;
        // SQL's SUM is NULL over no rows; the query builder has always
        // answered 0 there, and that is the friendlier total.
        Ok(total.unwrap_or_else(|| Json::from(0)))
    }

    /// The mean of one numeric column, or `None` when nothing matches.
    ///
    /// A SQL adapter computes `AVG` in the statement; the other adapters
    /// read the rows. The result is `f64`, so a sum beyond 2^53 loses
    /// precision, which a decimal type would not.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mean = Post::query(&db).average("views").await?;
    /// # assert!(mean.is_none());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn average(mut self, column: &str) -> Result<Option<f64>> {
        require_column::<M>(column)?;
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        match self
            .db
            .adapter()
            .aggregate(&M::table_name(), &self.query, column, Aggregate::Average)
            .await?
        {
            Some(Json::Number(number)) => Ok(number.as_f64()),
            Some(other) => Err(Error::database(format!(
                "AVG returned a value that is not a number: {other}"
            ))),
            None => Ok(None),
        }
    }

    /// The smallest value of one column, or `None` when nothing matches.
    ///
    /// `NULL` is skipped, and the value comes back as it was stored rather
    /// than re-derived from an `f64`, so an integer stays an integer.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let smallest = Post::query(&db).minimum("views").await?;
    /// # assert!(smallest.is_none());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn minimum(mut self, column: &str) -> Result<Option<Json>> {
        require_column::<M>(column)?;
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        self.db
            .adapter()
            .aggregate(&M::table_name(), &self.query, column, Aggregate::Minimum)
            .await
    }

    /// Group matching rows by one column and count each group.
    ///
    /// `group_by("published").counts()` is Rails' `group(:published).count`:
    /// a map from the group's value to how many rows have it. Values are
    /// rendered as keys (`true`, `42`, the text itself), in key order; a
    /// string that spells a number therefore shares a key with that number,
    /// which the string-keyed map cannot tell apart.
    ///
    /// [`QueryBuilder::having`] filters the groups. `counts` is the only
    /// execution point that reads the grouping; `all`, `count` and the
    /// aggregates are row operations and ignore it, so use `counts` when a
    /// result is per group.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, published: bool }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let counts = Post::query(&db).group_by("published").counts().await?;
    /// # assert!(counts.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn counts(self) -> Result<BTreeMap<String, u64>> {
        let group = self
            .group
            .clone()
            .ok_or_else(|| Error::database("counts() needs group_by(column)"))?;
        require_column::<M>(&group)?;
        let having = self.having;
        if let Some((op, _)) = having {
            if !matches!(
                op,
                WhereOp::Eq
                    | WhereOp::NotEq
                    | WhereOp::Gt
                    | WhereOp::Gte
                    | WhereOp::Lt
                    | WhereOp::Lte
            ) {
                return Err(Error::database(
                    "having takes a comparison (Eq, NotEq, Gt, Gte, Lt or Lte)",
                ));
            }
        }

        let rows = self.rows().await?;
        let mut counts: BTreeMap<String, u64> = BTreeMap::new();
        for row in rows {
            let value = row.get(&group).cloned().unwrap_or(Json::Null);
            *counts.entry(group_key(&value)).or_default() += 1;
        }
        if let Some((op, threshold)) = having {
            counts.retain(|_, count| compare_count(*count, op, threshold));
        }
        Ok(counts)
    }

    /// Group matching rows by `column` before [`QueryBuilder::counts`].
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, published: bool }
    /// # fn main() {
    /// let db = Database::memory();
    /// let query = Post::query(&db).group_by("published");
    /// # assert_eq!(query.query().wheres.len(), 0);
    /// # }
    /// ```
    pub fn group_by(mut self, column: &str) -> Self {
        self.group = Some(column.to_string());
        self
    }

    /// Keep only groups whose count satisfies `op threshold`.
    ///
    /// `having(WhereOp::Gt, 1)` keeps groups with more than one row, which is
    /// Rails' `having("count(*) > 1")` without the SQL string.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, published: bool }
    /// # fn main() {
    /// let db = Database::memory();
    /// let busy = Post::query(&db)
    ///     .group_by("published")
    ///     .having(WhereOp::Gt, 1);
    /// # assert_eq!(busy.query().wheres.len(), 0);
    /// # }
    /// ```
    pub fn having(mut self, op: WhereOp, threshold: u64) -> Self {
        self.having = Some((op, threshold));
        self
    }

    /// The largest value of one column, or `None` when nothing matches. The
    /// same `NULL` and storage rules as `minimum`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let largest = Post::query(&db).maximum("views").await?;
    /// # assert!(largest.is_none());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn maximum(mut self, column: &str) -> Result<Option<Json>> {
        require_column::<M>(column)?;
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        self.db
            .adapter()
            .aggregate(&M::table_name(), &self.query, column, Aggregate::Maximum)
            .await
    }

    /// Delete every matching row, returning how many were removed.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, published: bool }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let removed = Post::query(&db).where_eq("published", false).delete_all().await?;
    /// # assert_eq!(removed, 0);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn delete_all(self) -> Result<u64> {
        let _writing = self.db.writing().await;
        self.db
            .adapter()
            .delete_where(&M::table_name(), &self.query)
            .await
    }

    /// Update every matching row with the same changes.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, published: bool, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let mut changes = serde_json::Map::new();
    /// changes.insert("views".to_string(), json!(0));
    /// let updated = Post::query(&db).where_eq("published", false).update_all(changes).await?;
    /// # assert_eq!(updated, 0);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn update_all(self, changes: JsonMap<String, Json>) -> Result<u64> {
        if !self.query.joins.is_empty() {
            return Err(Error::database(
                "update_all does not accept a joined query: update the rows a read selects",
            ));
        }
        if changes.is_empty() {
            return Ok(0);
        }
        // The model knows its columns; the adapters do not agree on what an
        // unknown one does, and SQLite would reject it only after the write
        // has started. Check once, before the backend sees the change set.
        for column in changes.keys() {
            if column != "id" && !M::COLUMNS.contains(&column.as_str()) {
                return Err(Error::database(format!(
                    "unknown column `{column}` on `{}`",
                    M::table_name()
                )));
            }
        }
        // `all` consumes the builder, so keep the handle before taking
        // anything from the builder that is being moved.
        let db = self.db.clone();
        let _writing = db.writing().await;
        // One statement when the query has no paging. With a limit or an
        // offset the matched set is still correct only in the row loop, so
        // the bulk path must not run.
        if self.query.limit.is_none() && self.query.offset.is_none() {
            return db
                .adapter()
                .update_where(&M::table_name(), &self.query, changes)
                .await;
        }
        let rows = self.all().await?;
        let mut updated = 0;
        for row in rows {
            if let Some(id) = row.id() {
                db.adapter()
                    .update(&M::table_name(), id, changes.clone())
                    .await?;
                updated += 1;
            }
        }
        Ok(updated)
    }

    /// Insert many rows in one write, without callbacks or timestamps.
    ///
    /// This is Rails' `Post.insert_all`: multi-row `INSERT` statements on a
    /// SQL adapter, inside one savepoint, and one insert per row elsewhere.
    /// Every row must name the same
    /// columns, because one statement cannot invent a value for a row that
    /// leaves a column out. An `id` is kept when a row carries one; otherwise
    /// the database assigns it. Nothing is returned but the count, so a row's
    /// assigned id is not reported.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let rows = vec![
    ///     json!({"title": "One", "views": 0}).as_object().unwrap().clone(),
    ///     json!({"title": "Two", "views": 0}).as_object().unwrap().clone(),
    /// ];
    /// assert_eq!(Post::query(&db).insert_all(rows).await?, 2);
    /// assert_eq!(Post::count(&db).await?, 2);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn insert_all(self, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        check_bulk_columns::<M>(&rows)?;
        if !self.query.is_unrestricted() {
            return Err(Error::database(
                "insert_all writes the rows it is given; call it on a bare query",
            ));
        }
        if rows.is_empty() {
            return Ok(0);
        }
        let _writing = self.db.writing().await;
        self.db.adapter().insert_many(&M::table_name(), rows).await
    }

    /// Insert or update many rows by primary key, in one write where possible.
    ///
    /// This is Rails' `Post.upsert_all` with one restriction: every row must
    /// carry an `id`, which is the conflict target. A SQL adapter writes
    /// multi-row `INSERT ... ON CONFLICT(id) DO UPDATE` chunks inside one
    /// savepoint; the other
    /// adapters look each id up and update or insert it. Callbacks and
    /// timestamps do not run, as with `insert_all`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # #[derive(serde::Serialize, serde::Deserialize, iron_orm::Model)]
    /// # #[model(crate = "iron_orm")]
    /// # struct Post { id: Option<i64>, title: String, views: i64 }
    /// # #[tokio::main] async fn main() -> Result<()> {
    /// let db = Database::memory();
    /// let rows = vec![json!({"id": 1, "title": "One", "views": 0}).as_object().unwrap().clone()];
    /// assert_eq!(Post::query(&db).upsert_all(rows.clone()).await?, 1);
    /// assert_eq!(Post::query(&db).upsert_all(rows).await?, 1);
    /// assert_eq!(Post::count(&db).await?, 1);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn upsert_all(self, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        check_bulk_columns::<M>(&rows)?;
        if !self.query.is_unrestricted() {
            return Err(Error::database(
                "upsert_all writes the rows it is given; call it on a bare query",
            ));
        }
        if rows.is_empty() {
            return Ok(0);
        }
        for row in &rows {
            if !row.contains_key("id") {
                return Err(Error::database(
                    "upsert_all needs an `id` in every row: that is the conflict target",
                ));
            }
        }
        let _writing = self.db.writing().await;
        self.db.adapter().upsert_many(&M::table_name(), rows).await
    }
}

/// Check every column in every bulk row against the model.
///
/// A bulk write bypasses the model, so this is the only place that can name a
/// typo before the backend does. The adapters disagree about an unknown
/// column, and SQLite would reject it only after the write has started.
fn check_bulk_columns<M: Model>(rows: &[JsonMap<String, Json>]) -> Result<()> {
    let Some(first) = rows.first() else {
        return Ok(());
    };
    for row in rows {
        if row.len() != first.len() || !first.keys().all(|column| row.contains_key(column)) {
            return Err(Error::database(
                "a multi-row write needs the same columns in every row",
            ));
        }
        for column in row.keys() {
            if !M::COLUMNS.contains(&column.as_str()) {
                return Err(Error::database(format!(
                    "unknown column `{column}` on `{}`",
                    M::table_name()
                )));
            }
        }
    }
    Ok(())
}

/// Check that a column belongs to the model, naming both when it does not.
///
/// The adapters disagree about an unknown column — SQLite errors, the in-memory
/// adapter answers no rows — and an empty table cannot tell a typo from a
/// column that is genuinely empty. `pluck` and the aggregates ask the model
/// itself, which is the only place that knows.
fn require_column<M: Model>(column: &str) -> Result<()> {
    if M::COLUMNS.contains(&column) {
        Ok(())
    } else {
        Err(Error::database(format!(
            "unknown column `{column}` on `{}`",
            M::table_name()
        )))
    }
}

/// A group value rendered as a map key.
///
/// Strings stay as they are, `null` and booleans spell themselves, and a
/// number uses its JSON spelling. The map cannot distinguish the string
/// `"1"` from the number `1`; that is a property of a string-keyed map, not
/// of the grouping.
fn group_key(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Whether a group count satisfies a `having` comparison.
fn compare_count(count: u64, op: WhereOp, threshold: u64) -> bool {
    match op {
        WhereOp::Eq => count == threshold,
        WhereOp::NotEq => count != threshold,
        WhereOp::Gt => count > threshold,
        WhereOp::Gte => count >= threshold,
        WhereOp::Lt => count < threshold,
        WhereOp::Lte => count <= threshold,
        _ => false,
    }
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::testing::CountingAdapter;
    use crate::{Database, Model};
    use serde::{Deserialize, Serialize};
    use serde_json::json;

    #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
    struct Post {
        id: Option<i64>,
        title: String,
        views: i64,
        published: bool,
        created_at: String,
        updated_at: String,
    }

    impl Model for Post {
        const COLUMNS: &'static [&'static str] = &[
            "id",
            "title",
            "views",
            "published",
            "created_at",
            "updated_at",
        ];

        fn table_name() -> String {
            "posts".to_string()
        }

        fn id(&self) -> Option<i64> {
            self.id
        }

        fn set_id(&mut self, id: i64) {
            self.id = Some(id);
        }

        fn from_row(row: Json) -> Result<Self> {
            serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
        }

        fn to_row(&self) -> Result<Json> {
            serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
        }

        fn set_timestamps(&mut self, created: &str, updated: &str) {
            if !created.is_empty() {
                self.created_at = created.to_string();
            }
            self.updated_at = updated.to_string();
        }
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct Comment {
        id: Option<i64>,
        post_id: i64,
        body: String,
    }

    impl Model for Comment {
        const COLUMNS: &'static [&'static str] = &["id", "post_id", "body"];

        fn table_name() -> String {
            "comments".to_string()
        }

        fn id(&self) -> Option<i64> {
            self.id
        }

        fn set_id(&mut self, id: i64) {
            self.id = Some(id);
        }

        fn from_row(row: Json) -> Result<Self> {
            serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
        }

        fn to_row(&self) -> Result<Json> {
            serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
        }
    }

    impl Post {
        fn new(title: &str, views: i64, published: bool) -> Post {
            Post {
                id: None,
                title: title.to_string(),
                views,
                published,
                created_at: String::new(),
                updated_at: String::new(),
            }
        }
    }

    async fn seeded() -> Database {
        let db = Database::memory();
        for (title, views, published) in [
            ("Rust intro", 10, true),
            ("Rails intro", 5, true),
            ("Draft post", 1, false),
        ] {
            Post::new(title, views, published).save(&db).await.unwrap();
        }
        db
    }

    #[tokio::test]
    async fn saves_insert_and_update_with_timestamps() {
        let db = Database::memory();
        let mut post = Post::new("Hello", 0, false);
        post.save(&db).await.unwrap();
        assert_eq!(post.id, Some(1));
        assert!(!post.created_at.is_empty());
        assert!(!post.updated_at.is_empty());

        let created_at = post.created_at.clone();
        post.title = "Edited".to_string();
        post.views = 7;
        post.save(&db).await.unwrap();
        assert_eq!(post.created_at, created_at);
        let reloaded = Post::find(&db, 1).await.unwrap();
        assert_eq!(reloaded.title, "Edited");
        assert_eq!(reloaded.views, 7);
    }

    #[tokio::test]
    async fn finds_and_404s() {
        let db = seeded().await;
        let post = Post::find(&db, 2).await.unwrap();
        assert_eq!(post.title, "Rails intro");

        let error = Post::find(&db, 99).await.unwrap_err();
        assert_eq!(error.status(), iron_foundation::http::Status::NOT_FOUND);
        assert!(error.message().contains("id'=99"));
        assert!(Post::find_optional(&db, 99).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn filters_orders_and_pages() {
        let db = seeded().await;
        let published = Post::query(&db)
            .where_eq("published", true)
            .all()
            .await
            .unwrap();
        assert_eq!(published.len(), 2);

        let ordered = Post::query(&db).order_desc("views").all().await.unwrap();
        assert_eq!(ordered[0].title, "Rust intro");
        assert_eq!(ordered[2].title, "Draft post");

        let page = Post::query(&db)
            .order_asc("id")
            .page(2, 2)
            .all()
            .await
            .unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].title, "Draft post");

        let searched = Post::query(&db)
            .where_like("title", "%intro%")
            .all()
            .await
            .unwrap();
        assert_eq!(searched.len(), 2);

        let total = Post::query(&db)
            .where_eq("published", true)
            .count()
            .await
            .unwrap();
        assert_eq!(total, 2);
    }

    #[tokio::test]
    async fn first_last_and_exists() {
        let db = seeded().await;
        assert_eq!(Post::first(&db).await.unwrap().unwrap().title, "Rust intro");
        assert_eq!(Post::last(&db).await.unwrap().unwrap().title, "Draft post");
        assert!(Post::exists(&db, 1).await.unwrap());
        assert!(!Post::exists(&db, 42).await.unwrap());
        assert!(Post::query(&db)
            .where_eq("views", 999)
            .first()
            .await
            .unwrap()
            .is_none());
        assert!(Post::query(&db).where_eq("views", 999).one().await.is_err());
    }

    #[tokio::test]
    async fn destroys_rows() {
        let db = seeded().await;
        let mut post = Post::find(&db, 1).await.unwrap();
        assert!(post.destroy(&db).await.unwrap());
        assert_eq!(Post::count(&db).await.unwrap(), 2);
        assert!(!post.destroy(&db).await.unwrap());
    }

    #[tokio::test]
    async fn delete_all_and_update_all() {
        let db = seeded().await;
        let removed = Post::query(&db)
            .where_eq("published", false)
            .delete_all()
            .await
            .unwrap();
        assert_eq!(removed, 1);

        let mut changes = JsonMap::new();
        changes.insert("views".to_string(), json!(0));
        let updated = Post::query(&db).update_all(changes).await.unwrap();
        assert_eq!(updated, 2);
        assert!(Post::query(&db)
            .all()
            .await
            .unwrap()
            .iter()
            .all(|post| post.views == 0));
    }

    #[tokio::test]
    async fn update_all_uses_one_bulk_call_until_paged() {
        let counting = Arc::new(CountingAdapter::new());
        let db = Database::with_adapter(counting.clone());
        for (title, views, published) in [("a", 0, false), ("b", 0, false), ("c", 0, true)] {
            Post::new(title, views, published).save(&db).await.unwrap();
        }

        let mut changes = JsonMap::new();
        changes.insert("published".to_string(), json!(true));
        assert_eq!(
            Post::query(&db)
                .where_eq("published", false)
                .update_all(changes.clone())
                .await
                .unwrap(),
            2
        );
        assert_eq!(counting.update_wheres(), 1, "one bulk call");
        assert_eq!(counting.updates(), 0, "no per-row update");

        // A limited update still touches only the rows it selects, so it must
        // use the row loop even though a bulk statement would be faster.
        assert_eq!(
            Post::query(&db)
                .limit(1)
                .update_all(changes.clone())
                .await
                .unwrap(),
            1
        );
        assert_eq!(counting.update_wheres(), 1, "no bulk call with a limit");
        assert_eq!(counting.updates(), 1, "one row update");

        // Empty changes and a typo never reach the adapter.
        assert_eq!(
            Post::query(&db).update_all(JsonMap::new()).await.unwrap(),
            0
        );
        let mut unknown = JsonMap::new();
        unknown.insert("nope".to_string(), json!(1));
        let error = Post::query(&db).update_all(unknown).await.unwrap_err();
        assert!(error.message().contains("nope"), "{}", error.message());
        assert_eq!(counting.update_wheres(), 1);
        assert_eq!(counting.updates(), 1);

        // A joined update is refused before any adapter call.
        let mut joined_changes = JsonMap::new();
        joined_changes.insert("views".to_string(), json!(0));
        let joined = Post::query(&db).joins::<Comment>("id", "post_id");
        assert!(joined.update_all(joined_changes).await.is_err());
        assert_eq!(counting.update_wheres(), 1);
        assert_eq!(counting.updates(), 1);
    }

    #[tokio::test]
    async fn update_all_agrees_on_memory_file_and_sqlite() {
        async fn exercise(db: &Database) -> (u64, Vec<String>) {
            for (title, views, published) in [("a", 0, false), ("b", 0, false), ("c", 0, true)] {
                Post::new(title, views, published).save(db).await.unwrap();
            }
            let mut changes = JsonMap::new();
            changes.insert("views".to_string(), json!(7));
            let updated = Post::query(db)
                .where_eq("published", false)
                .update_all(changes)
                .await
                .unwrap();
            let mut titles: Vec<String> = Post::query(db)
                .where_eq("views", 7)
                .all()
                .await
                .unwrap()
                .into_iter()
                .map(|post| post.title)
                .collect();
            titles.sort();
            (updated, titles)
        }

        let expected = (2, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(exercise(&Database::memory()).await, expected);
        assert_eq!(
            exercise(&Database::sqlite_memory().unwrap()).await,
            expected
        );

        let path = std::env::temp_dir().join(format!(
            "iron-update-all-{}.json",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let file_db = Database::file(&path).unwrap();
        assert_eq!(exercise(&file_db).await, expected);
        drop(file_db);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn count_and_all_returns_both() {
        let db = seeded().await;
        let (total, page) = Post::query(&db).page(1, 2).count_and_all().await.unwrap();
        assert_eq!(total, 3);
        assert_eq!(page.len(), 2);
    }

    #[tokio::test]
    async fn associations_use_foreign_keys() {
        let db = Database::memory();
        // Comments reference posts through `post_id`.
        #[derive(Debug, Clone, Serialize, Deserialize)]
        struct Comment {
            id: Option<i64>,
            post_id: i64,
            body: String,
            created_at: String,
            updated_at: String,
        }
        impl Model for Comment {
            const COLUMNS: &'static [&'static str] =
                &["id", "post_id", "body", "created_at", "updated_at"];
            fn table_name() -> String {
                "comments".to_string()
            }
            fn id(&self) -> Option<i64> {
                self.id
            }
            fn set_id(&mut self, id: i64) {
                self.id = Some(id);
            }
            fn from_row(row: Json) -> Result<Self> {
                serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
            }
            fn to_row(&self) -> Result<Json> {
                serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
            }
            fn set_timestamps(&mut self, created: &str, updated: &str) {
                if !created.is_empty() {
                    self.created_at = created.to_string();
                }
                self.updated_at = updated.to_string();
            }
        }

        let mut post = Post::new("Parent", 0, true);
        post.save(&db).await.unwrap();
        let post_id = post.id.unwrap();
        for body in ["first", "second"] {
            Comment {
                id: None,
                post_id,
                body: body.to_string(),
                created_at: String::new(),
                updated_at: String::new(),
            }
            .save(&db)
            .await
            .unwrap();
        }

        let comments: Vec<Comment> = db.has_many("post_id", post_id).await.unwrap();
        assert_eq!(comments.len(), 2);
        let parent: Option<Post> = db.belongs_to(Some(post_id)).await.unwrap();
        assert_eq!(parent.unwrap().title, "Parent");
        let missing: Option<Post> = db.belongs_to(None).await.unwrap();
        assert!(missing.is_none());
    }

    #[tokio::test]
    async fn truncate_clears_a_table() {
        let db = seeded().await;
        assert_eq!(db.truncate::<Post>().await.unwrap(), 3);
        assert_eq!(Post::count(&db).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn reload_discards_local_changes() {
        let db = seeded().await;
        let mut post = Post::find(&db, 1).await.unwrap();
        post.title = "local only".to_string();
        post.reload(&db).await.unwrap();
        assert_eq!(post.title, "Rust intro");
    }

    #[tokio::test]
    async fn adapters_agree_on_behaviour() {
        let db = Database::memory();
        db.adapter()
            .ensure_table(&crate::TableSchema::new("posts"))
            .await
            .unwrap();
        assert_eq!(db.tables().await.unwrap(), vec!["posts".to_string()]);
    }

    fn titles(posts: Vec<Post>) -> Vec<String> {
        posts.into_iter().map(|post| post.title).collect()
    }

    #[tokio::test]
    async fn reorder_replaces_the_order() {
        let db = seeded().await;

        // `order_asc` appends a second key; `reorder_desc` throws both away.
        let reordered = Post::query(&db)
            .order_asc("title")
            .reorder_desc("views")
            .all()
            .await
            .unwrap();
        assert_eq!(
            titles(reordered),
            vec!["Rust intro", "Rails intro", "Draft post"]
        );

        let ascending = Post::query(&db)
            .reorder("views", Direction::Asc)
            .all()
            .await
            .unwrap();
        assert_eq!(
            titles(ascending),
            vec!["Draft post", "Rails intro", "Rust intro"]
        );

        // The two shorter spellings do the same as the full one.
        let short = Post::query(&db)
            .reorder_desc("id")
            .reorder_asc("views")
            .all()
            .await
            .unwrap();
        assert_eq!(
            titles(short),
            vec!["Draft post", "Rails intro", "Rust intro"]
        );
    }

    #[tokio::test]
    async fn find_by_takes_the_first_match() {
        let db = seeded().await;

        let post = Post::query(&db)
            .find_by("title", "Rails intro")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(post.views, 5);

        // The builder's other conditions apply first.
        assert!(Post::query(&db)
            .where_eq("published", true)
            .find_by("views", 1)
            .await
            .unwrap()
            .is_none());

        // And its order decides which match comes first.
        let busiest = Post::query(&db)
            .order_desc("views")
            .find_by("published", true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(busiest.title, "Rust intro");
    }

    #[tokio::test]
    async fn or_matches_either_side_on_memory_and_sqlite() {
        async fn script(db: &Database) -> Vec<String> {
            for (title, views, published) in [
                ("Rust intro", 10, true),
                ("Rails intro", 5, true),
                ("Draft post", 1, false),
            ] {
                Post::new(title, views, published).save(db).await.unwrap();
            }
            let rows = Post::query(db)
                .where_eq("title", "Rust intro")
                .or(Post::query(db).where_eq("title", "Draft post"))
                .unwrap()
                .all()
                .await
                .unwrap();
            rows.into_iter().map(|post| post.title).collect()
        }

        assert_eq!(
            script(&Database::memory()).await,
            vec!["Rust intro", "Draft post"]
        );
        assert_eq!(
            script(&Database::sqlite_memory().unwrap()).await,
            vec!["Rust intro", "Draft post"]
        );
    }

    #[tokio::test]
    async fn or_composes_with_other_conditions_and_counts() {
        let db = seeded().await;
        let query = || {
            Post::query(&db)
                .where_eq("published", true)
                .or(Post::query(&db).where_lt("views", 2))
                .unwrap()
        };
        assert_eq!(query().count().await.unwrap(), 3);
        assert_eq!(query().all().await.unwrap().len(), 3);

        // An unrestricted side matches everything, as `1 = 1` does.
        let everything = Post::query(&db)
            .or(Post::query(&db).where_eq("views", 999))
            .unwrap()
            .all()
            .await
            .unwrap();
        assert_eq!(everything.len(), 3);
    }

    #[tokio::test]
    async fn or_refuses_queries_with_different_joins() {
        let db = Database::memory();
        let alone = Post::query(&db);
        let joined = Post::query(&db).joins::<Comment>("id", "post_id");
        assert!(alone.or(joined).is_err());

        let left = Post::query(&db).joins::<Comment>("id", "post_id");
        let right = Post::query(&db);
        assert!(left.or(right).is_err());
    }

    #[tokio::test]
    async fn find_or_create_by_finds_then_creates() {
        let db = seeded().await;

        let found = Post::query(&db)
            .find_or_create_by("title", "Rails intro", || Post::new("unused", 0, false))
            .await
            .unwrap();
        assert_eq!(found.views, 5);
        assert_eq!(Post::count(&db).await.unwrap(), 3);

        let created = Post::query(&db)
            .find_or_create_by("title", "New", || Post::new("ignored", 3, true))
            .await
            .unwrap();
        assert_eq!(created.title, "New");
        assert_eq!(created.views, 3);
        assert!(created.id.is_some());
        assert_eq!(Post::count(&db).await.unwrap(), 4);

        assert!(Post::query(&db)
            .find_or_create_by("nope", 1, || Post::new("x", 0, false))
            .await
            .is_err());

        // The lookup value is coerced to the declared column, so a numeric
        // string finds the number instead of inserting a second row.
        let coerced = Post::query(&db)
            .find_or_create_by("views", "5", || Post::new("unused", 0, false))
            .await
            .unwrap();
        assert_eq!(coerced.title, "Rails intro");
        assert_eq!(Post::count(&db).await.unwrap(), 4);
    }

    #[tokio::test]
    async fn counts_groups_and_having_filters_groups() {
        for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
            for (title, views, published) in [
                ("Rust intro", 10, true),
                ("Rails intro", 5, true),
                ("Draft post", 1, false),
            ] {
                Post::new(title, views, published).save(&db).await.unwrap();
            }

            let counts = Post::query(&db)
                .group_by("published")
                .counts()
                .await
                .unwrap();
            assert_eq!(counts.get("true"), Some(&2));
            assert_eq!(counts.get("false"), Some(&1));

            let busy = Post::query(&db)
                .group_by("published")
                .having(WhereOp::Gt, 1)
                .counts()
                .await
                .unwrap();
            assert_eq!(busy.len(), 1);
            assert_eq!(busy.get("true"), Some(&2));

            assert!(Post::query(&db).counts().await.is_err());
            assert!(Post::query(&db).group_by("nope").counts().await.is_err());
            assert!(Post::query(&db)
                .group_by("published")
                .having(WhereOp::In, 1)
                .counts()
                .await
                .is_err());
        }
    }

    #[tokio::test]
    async fn joins_filters_by_an_existing_row_without_duplicates() {
        async fn script(db: &Database) -> (Vec<String>, u64) {
            let mut with = Post::new("with comments", 0, true);
            with.save(db).await.unwrap();
            let mut without = Post::new("without comments", 0, true);
            without.save(db).await.unwrap();

            for body in ["one", "two"] {
                Comment {
                    id: None,
                    post_id: with.id.unwrap(),
                    body: body.to_string(),
                }
                .save(db)
                .await
                .unwrap();
            }

            let posts = Post::query(db)
                .joins::<Comment>("id", "post_id")
                .all()
                .await
                .unwrap();
            let count = Post::query(db)
                .joins::<Comment>("id", "post_id")
                .count()
                .await
                .unwrap();
            // The same joins on both sides are structurally compatible, so
            // `or` is allowed and the join is the shared context.
            let either: Vec<String> = Post::query(db)
                .joins::<Comment>("id", "post_id")
                .where_eq("title", "with comments")
                .or(Post::query(db)
                    .joins::<Comment>("id", "post_id")
                    .where_eq("title", "without comments"))
                .unwrap()
                .all()
                .await
                .unwrap()
                .into_iter()
                .map(|post| post.title)
                .collect();
            assert_eq!(either, vec!["with comments"]);

            let update_refused = Post::query(db)
                .joins::<Comment>("id", "post_id")
                .update_all(serde_json::Map::new())
                .await
                .is_err();
            let delete_refused = Post::query(db)
                .joins::<Comment>("id", "post_id")
                .delete_all()
                .await
                .is_err();
            assert!(update_refused && delete_refused);
            (posts.into_iter().map(|post| post.title).collect(), count)
        }

        let memory = script(&Database::memory()).await;
        let sqlite = script(&Database::sqlite_memory().unwrap()).await;
        assert_eq!(memory, (vec!["with comments".to_string()], 1));
        assert_eq!(sqlite, memory);
    }

    #[tokio::test]
    async fn pluck_reads_one_column_in_order() {
        let db = seeded().await;

        let views = Post::query(&db)
            .order_desc("views")
            .pluck("views")
            .await
            .unwrap();
        assert_eq!(views, vec![json!(10), json!(5), json!(1)]);

        // No order: `id`, the same default `all` uses.
        assert_eq!(
            Post::query(&db).pluck("title").await.unwrap(),
            vec![
                json!("Rust intro"),
                json!("Rails intro"),
                json!("Draft post")
            ]
        );

        // Paging belongs to the query, not to the results.
        assert_eq!(
            Post::query(&db).page(2, 2).pluck("title").await.unwrap(),
            vec![json!("Draft post")]
        );

        let unknown = Post::query(&db).pluck("nope").await.unwrap_err();
        assert!(unknown.message().contains("unknown column `nope`"));
    }

    #[tokio::test]
    async fn aggregates_compute_over_numbers() {
        let db = seeded().await;

        assert_eq!(Post::query(&db).sum("views").await.unwrap(), json!(16));
        assert_eq!(
            Post::query(&db).average("views").await.unwrap(),
            Some(16.0 / 3.0)
        );
        assert_eq!(
            Post::query(&db).minimum("views").await.unwrap(),
            Some(json!(1))
        );
        assert_eq!(
            Post::query(&db).maximum("views").await.unwrap(),
            Some(json!(10))
        );

        // A filter applies to the aggregate too.
        assert_eq!(
            Post::query(&db)
                .where_eq("published", true)
                .sum("views")
                .await
                .unwrap(),
            json!(15)
        );
        assert_eq!(
            Post::query(&db)
                .where_eq("published", false)
                .average("views")
                .await
                .unwrap(),
            Some(1.0)
        );
        assert!(Post::query(&db)
            .where_eq("views", 999)
            .minimum("views")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn aggregates_of_an_empty_table() {
        let db = Database::memory();

        assert_eq!(Post::query(&db).sum("views").await.unwrap(), json!(0));
        assert!(Post::query(&db).average("views").await.unwrap().is_none());
        assert!(Post::query(&db).minimum("views").await.unwrap().is_none());
        assert!(Post::query(&db).maximum("views").await.unwrap().is_none());
        assert!(Post::query(&db).pluck("views").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_non_numeric_column_is_an_error_for_sum_and_average() {
        let db = seeded().await;

        let error = Post::query(&db).sum("title").await.unwrap_err();
        assert!(error.message().contains("column `title`"));
        assert!(error.message().contains("not a number"));
        assert!(Post::query(&db)
            .average("title")
            .await
            .unwrap_err()
            .message()
            .contains("title"));
        // MIN/MAX order any comparable value, as Rails does.
        assert_eq!(
            Post::query(&db).minimum("title").await.unwrap(),
            Some(json!("Draft post"))
        );
        assert_eq!(
            Post::query(&db).maximum("title").await.unwrap(),
            Some(json!("Rust intro"))
        );

        // A typo is named, on an empty table too, where no row can be
        // checked: the model knows its own columns.
        let unknown = Post::query(&db).sum("nope").await.unwrap_err();
        assert!(unknown.message().contains("unknown column `nope`"));
    }

    #[tokio::test]
    async fn aggregates_agree_on_the_in_memory_and_sqlite_adapters() {
        async fn script(db: &Database) -> Vec<Json> {
            for (title, views, published) in [
                ("Rust intro", 10, true),
                ("Rails intro", 5, true),
                ("Draft post", 1, false),
            ] {
                Post::new(title, views, published).save(db).await.unwrap();
            }

            let mut results = Vec::new();
            results.push(Post::query(db).sum("views").await.unwrap());
            results.push(Post::query(db).maximum("views").await.unwrap().unwrap());
            results.push(Post::query(db).minimum("views").await.unwrap().unwrap());
            results.push(json!(Post::query(db).average("views").await.unwrap()));
            results.extend(
                Post::query(db)
                    .order_desc("views")
                    .pluck("title")
                    .await
                    .unwrap(),
            );
            results
        }

        let memory = Database::memory();
        let sqlite = Database::sqlite_memory().unwrap();
        assert_eq!(script(&memory).await, script(&sqlite).await);
    }

    #[tokio::test]
    async fn find_each_makes_progress_through_an_or_query() {
        let db = Database::memory();
        for i in 0..5 {
            Post::new(&format!("post {i}"), i, false)
                .save(&db)
                .await
                .unwrap();
        }

        let mut seen = Vec::new();
        let walked = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            Post::query(&db)
                .where_eq("views", 0)
                .or(Post::query(&db).where_eq("published", false))
                .unwrap()
                .find_each(2, |post| {
                    seen.push(post.id.unwrap());
                    Ok(())
                })
                .await
        })
        .await
        .expect("a query with or() must still make progress");
        walked.unwrap();
        assert_eq!(seen.len(), 5);
    }

    #[tokio::test]
    async fn find_each_pages_by_id_and_ignores_the_query_order() {
        let db = Database::memory();
        for i in 0..1_001 {
            Post::new(&format!("post {i}"), i, i % 2 == 0)
                .save(&db)
                .await
                .unwrap();
        }

        let mut seen = Vec::new();
        Post::query(&db)
            .order_desc("views")
            .find_each(500, |post| {
                seen.push(post.id.unwrap());
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(seen.len(), 1_001);
        assert!(
            seen.windows(2).all(|pair| pair[0] < pair[1]),
            "the walk is in id order whatever order the query asked for"
        );

        // A filter is honoured, and a zero batch is refused before any query.
        let mut published = 0;
        Post::query(&db)
            .where_eq("published", true)
            .find_each(100, |_post| {
                published += 1;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(published, 501);
        assert!(Post::query(&db).find_each(0, |_post| Ok(())).await.is_err());
    }

    #[tokio::test]
    async fn find_each_on_an_empty_table_visits_nothing() {
        let db = Database::memory();
        let mut seen = 0;
        Post::query(&db)
            .find_each(10, |_post| {
                seen += 1;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(seen, 0);
    }

    #[tokio::test]
    async fn a_find_each_callback_error_stops_the_walk() {
        let db = seeded().await;
        let mut seen = 0;
        let error = Post::query(&db)
            .find_each(2, |_post| {
                seen += 1;
                Err(Error::database("stop"))
            })
            .await
            .unwrap_err();
        assert!(error.message().contains("stop"));
        assert_eq!(seen, 1);
    }

    #[tokio::test]
    async fn find_each_reads_no_extra_page_on_an_exact_multiple() {
        let counting = Arc::new(CountingAdapter::new());
        let db = Database::with_adapter(counting.clone());
        for i in 0..4 {
            Post::new(&format!("post {i}"), i, false)
                .save(&db)
                .await
                .unwrap();
        }

        let before = counting.selects();
        let mut seen = 0;
        Post::query(&db)
            .find_each(2, |_post| {
                seen += 1;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(seen, 4);
        assert_eq!(
            counting.selects() - before,
            2,
            "an exact multiple needs two selects, not a third empty page"
        );
    }

    #[tokio::test]
    async fn unscope_strips_one_column_from_every_group() {
        let db = seeded().await;
        let query = Post::query(&db)
            .where_eq("published", true)
            .where_eq("title", "Rust intro")
            .or(Post::query(&db).where_eq("title", "Draft post"))
            .unwrap()
            .where_any(&["title", "views"], "%intro%")
            .unscope("title");

        assert_eq!(query.query().wheres.len(), 1);
        assert_eq!(query.query().wheres[0].column, "published");
        // The only clause in this OR group was `title`, so the group is gone.
        assert!(query.query().or_groups.is_empty());
        assert_eq!(query.query().and_or_groups.len(), 1);
        assert_eq!(query.query().and_or_groups[0].len(), 1);
        assert_eq!(query.query().and_or_groups[0][0].column, "views");

        // `title = A OR views = 1` minus `title` must be `views = 1`, not
        // `1 = 1`.
        let rows = Post::query(&db)
            .where_eq("title", "Rust intro")
            .or(Post::query(&db).where_eq("views", 1))
            .unwrap()
            .unscope("title")
            .all()
            .await
            .unwrap();
        assert_eq!(titles(rows), vec!["Draft post"]);
    }

    #[tokio::test]
    async fn unscope_where_and_except_where_clear_filters_but_not_the_window() {
        let db = seeded().await;
        let base = Post::query(&db)
            .where_eq("published", true)
            .or(Post::query(&db).where_eq("title", "Draft post"))
            .unwrap()
            .where_any(&["title", "views"], "%intro%")
            .order_desc("views")
            .limit(1);

        let cleared = base.clone().unscope_where();
        assert!(cleared.query().wheres.is_empty());
        assert!(cleared.query().or_groups.is_empty());
        assert!(cleared.query().and_or_groups.is_empty());
        assert_eq!(cleared.query().orders.len(), 1);
        assert_eq!(cleared.query().limit, Some(1));

        let excepted = base.except_where();
        assert!(excepted.query().wheres.is_empty());
        assert!(excepted.query().or_groups.is_empty());
        assert!(excepted.query().and_or_groups.is_empty());
        assert_eq!(excepted.query().orders.len(), 1);
        assert_eq!(excepted.query().limit, Some(1));
    }

    #[tokio::test]
    async fn unscope_order_keeps_filters_and_paging() {
        let db = seeded().await;
        let query = Post::query(&db)
            .where_eq("published", true)
            .order_desc("views")
            .limit(2)
            .offset(1);

        let stripped = query.clone().unscope_order();
        assert!(stripped.query().orders.is_empty());
        assert_eq!(stripped.query().wheres.len(), 1);
        assert_eq!(stripped.query().limit, Some(2));
        assert_eq!(stripped.query().offset, Some(1));

        let unlimited = query.clone().unscope_limit();
        assert_eq!(unlimited.query().limit, None);
        assert_eq!(unlimited.query().offset, Some(1));
        assert_eq!(unlimited.query().orders.len(), 1);
        assert_eq!(unlimited.query().wheres.len(), 1);

        let unoffset = query.unscope_offset();
        assert_eq!(unoffset.query().limit, Some(2));
        assert_eq!(unoffset.query().offset, None);
    }

    #[tokio::test]
    async fn merge_ands_conditions_and_takes_the_other_window() {
        async fn script(db: &Database) -> Vec<String> {
            for (title, views, published) in [
                ("Rust intro", 10, true),
                ("Rails intro", 5, true),
                ("Draft post", 1, false),
            ] {
                Post::new(title, views, published).save(db).await.unwrap();
            }

            let merged = Post::query(db)
                .where_eq("published", true)
                .merge(Post::query(db).where_gt("views", 4))
                .unwrap()
                .order_desc("views")
                .all()
                .await
                .unwrap();
            let titles = titles(merged);
            assert_eq!(titles, vec!["Rust intro", "Rails intro"]);

            let limited = Post::query(db).merge(Post::query(db).limit(1)).unwrap();
            assert_eq!(limited.query().limit, Some(1));
            let distinct = Post::query(db).merge(Post::query(db).distinct()).unwrap();
            assert!(distinct.distinct);

            // A builder with OR groups or a grouped count cannot be merged
            // without changing what it means.
            let with_or = Post::query(db).or(Post::query(db)).unwrap();
            assert!(Post::query(db).merge(with_or).is_err());
            let self_or = Post::query(db)
                .where_eq("views", 10)
                .or(Post::query(db).where_eq("views", 5))
                .unwrap();
            assert!(self_or.merge(Post::query(db)).is_err());
            assert!(Post::query(db)
                .merge(Post::query(db).group_by("published"))
                .is_err());

            titles
        }

        assert_eq!(
            script(&Database::memory()).await,
            vec!["Rust intro", "Rails intro"]
        );
        assert_eq!(
            script(&Database::sqlite_memory().unwrap()).await,
            vec!["Rust intro", "Rails intro"]
        );
    }
}
