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
//! Every method takes `self` and returns `Self`, so a query is built up in one
//! expression and executed by `all`/`first`/`count`/`exists`/`delete_all`.

use std::marker::PhantomData;

use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Direction, Order, Query, Where, WhereOp};
use super::Model;
use crate::error::{Error, Result};

/// A lazily-built query for one model.
#[derive(Debug)]
pub struct QueryBuilder<M: Model> {
    db: super::Database,
    query: Query,
    marker: PhantomData<M>,
}

// `#[derive(Clone)]` would require `M: Clone`, which is not needed to clone a
// query: the model type is only a marker.
impl<M: Model> Clone for QueryBuilder<M> {
    fn clone(&self) -> Self {
        QueryBuilder {
            db: self.db.clone(),
            query: self.query.clone(),
            marker: PhantomData,
        }
    }
}

impl<M: Model> QueryBuilder<M> {
    pub fn new(db: super::Database) -> QueryBuilder<M> {
        QueryBuilder {
            db,
            query: Query::new(),
            marker: PhantomData,
        }
    }

    /// The underlying query, for inspection in tests.
    pub fn query(&self) -> &Query {
        &self.query
    }

    fn push(mut self, column: &str, op: WhereOp, value: Json) -> Self {
        self.query.wheres.push(Where::new(column, op, value));
        self
    }

    pub fn where_eq(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Eq, value.into())
    }

    pub fn where_not(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::NotEq, value.into())
    }

    pub fn where_gt(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Gt, value.into())
    }

    pub fn where_gte(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Gte, value.into())
    }

    pub fn where_lt(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Lt, value.into())
    }

    pub fn where_lte(self, column: &str, value: impl Into<Json>) -> Self {
        self.push(column, WhereOp::Lte, value.into())
    }

    /// `%` is a wildcard: `where_like("title", "%rust%")`.
    pub fn where_like(self, column: &str, pattern: &str) -> Self {
        self.push(column, WhereOp::Like, Json::String(pattern.to_string()))
    }

    pub fn where_in<I>(self, column: &str, values: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<Json>,
    {
        let values: Vec<Json> = values.into_iter().map(Into::into).collect();
        self.push(column, WhereOp::In, Json::Array(values))
    }

    pub fn where_not_in<I>(self, column: &str, values: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<Json>,
    {
        let values: Vec<Json> = values.into_iter().map(Into::into).collect();
        self.push(column, WhereOp::NotIn, Json::Array(values))
    }

    pub fn where_null(self, column: &str) -> Self {
        self.push(column, WhereOp::IsNull, Json::Null)
    }

    pub fn where_not_null(self, column: &str) -> Self {
        self.push(column, WhereOp::IsNotNull, Json::Null)
    }

    pub fn order(self, column: &str, direction: Direction) -> Self {
        let mut builder = self;
        builder.query.orders.push(Order {
            column: column.to_string(),
            direction,
        });
        builder
    }

    pub fn order_asc(self, column: &str) -> Self {
        self.order(column, Direction::Asc)
    }

    pub fn order_desc(self, column: &str) -> Self {
        self.order(column, Direction::Desc)
    }

    /// Replace every order with one column and direction.
    ///
    /// `order_*` appends, as Rails does; `reorder` is how the order a caller
    /// already set — or the `id` order `all` falls back to — is thrown away.
    pub fn reorder(mut self, column: &str, direction: Direction) -> Self {
        self.query.orders.clear();
        self.query.orders.push(Order {
            column: column.to_string(),
            direction,
        });
        self
    }

    pub fn reorder_asc(self, column: &str) -> Self {
        self.reorder(column, Direction::Asc)
    }

    pub fn reorder_desc(self, column: &str) -> Self {
        self.reorder(column, Direction::Desc)
    }

    pub fn limit(mut self, limit: u32) -> Self {
        self.query.limit = Some(limit);
        self
    }

    pub fn offset(mut self, offset: u32) -> Self {
        self.query.offset = Some(offset);
        self
    }

    /// Page `page` (1-based) of `per_page` rows.
    pub fn page(mut self, page: u32, per_page: u32) -> Self {
        let page = page.max(1);
        self.query.limit = Some(per_page);
        self.query.offset = Some((page - 1) * per_page);
        self
    }

    // ----- execution ------------------------------------------------------

    /// Run the query.
    pub async fn all(mut self) -> Result<Vec<M>> {
        if self.query.orders.is_empty() {
            // Rails orders by primary key when no order is given, which makes
            // `Post.all` stable instead of adapter-dependent.
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        let rows = self
            .db
            .adapter()
            .select(&M::table_name(), &self.query)
            .await?;
        rows.into_iter()
            .map(|row| M::from_row(Json::Object(row)))
            .collect()
    }

    pub async fn first(mut self) -> Result<Option<M>> {
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Asc,
            });
        }
        self.query.limit = Some(1);
        let mut rows = self
            .db
            .adapter()
            .select(&M::table_name(), &self.query)
            .await?;
        match rows.pop() {
            Some(row) => Ok(Some(M::from_row(Json::Object(row))?)),
            None => Ok(None),
        }
    }

    pub async fn last(mut self) -> Result<Option<M>> {
        if self.query.orders.is_empty() {
            self.query.orders.push(Order {
                column: "id".to_string(),
                direction: Direction::Desc,
            });
        }
        self.query.limit = Some(1);
        let mut rows = self
            .db
            .adapter()
            .select(&M::table_name(), &self.query)
            .await?;
        match rows.pop() {
            Some(row) => Ok(Some(M::from_row(Json::Object(row))?)),
            None => Ok(None),
        }
    }

    /// The single matching row, erroring when there is none.
    pub async fn one(self) -> Result<M> {
        self.first()
            .await?
            .ok_or_else(|| Error::not_found(format!("no {} matched the query", M::table_name())))
    }

    /// The first matching row, with the builder's conditions applied.
    ///
    /// This is Rails' `find_by`, which is `where(...).take`: an order already
    /// on the builder decides which match is first, and `id` decides when
    /// there is none.
    pub async fn find_by(self, column: &str, value: impl Into<Json>) -> Result<Option<M>> {
        self.where_eq(column, value).first().await
    }

    pub async fn count(self) -> Result<u64> {
        self.db.adapter().count(&M::table_name(), &self.query).await
    }

    pub async fn exists(self) -> Result<bool> {
        Ok(self.count().await? > 0)
    }

    /// `SELECT COUNT(*)` for a page of results, in one call.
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
    /// The adapter has no projection, so this reads whole rows and keeps one
    /// value from each: O(rows) values, and O(rows) full rows over the
    /// adapter boundary.
    pub async fn pluck(self, column: &str) -> Result<Vec<Json>> {
        require_column::<M>(column)?;
        let rows = self.rows().await?;
        Ok(rows
            .into_iter()
            .map(|row| row.get(column).cloned().unwrap_or(Json::Null))
            .collect())
    }

    /// The sum of one numeric column, and `0` when nothing matches.
    ///
    /// The adapter has no `SUM`, so every matching row is read and added
    /// here: O(rows) rows, and O(rows) work. `NULL` is skipped, as SQL's
    /// `SUM` skips it, integer values stay integers unless they overflow,
    /// and a non-numeric value is an error rather than a quietly wrong
    /// total.
    pub async fn sum(self, column: &str) -> Result<Json> {
        require_column::<M>(column)?;
        let rows = self.rows().await?;
        Ok(Numbers::of::<M>(column, rows)?.sum())
    }

    /// The mean of one numeric column, or `None` when nothing matches.
    ///
    /// O(rows), and computed in `f64` for the same reason `sum` is computed
    /// here: there is no `AVG` to defer to. A sum beyond 2^53 loses
    /// precision, which a decimal type or SQL's `AVG` would not.
    pub async fn average(self, column: &str) -> Result<Option<f64>> {
        require_column::<M>(column)?;
        let rows = self.rows().await?;
        Ok(Numbers::of::<M>(column, rows)?.average())
    }

    /// The smallest value of one numeric column, or `None` when nothing
    /// matches.
    ///
    /// `NULL` is skipped, and the value comes back as it was stored rather
    /// than re-derived from an `f64`, so an integer stays an integer.
    pub async fn minimum(self, column: &str) -> Result<Option<Json>> {
        require_column::<M>(column)?;
        let rows = self.rows().await?;
        Ok(Numbers::of::<M>(column, rows)?.minimum())
    }

    /// The largest value of one numeric column, or `None` when nothing
    /// matches. The same `NULL` and storage rules as `minimum`.
    pub async fn maximum(self, column: &str) -> Result<Option<Json>> {
        require_column::<M>(column)?;
        let rows = self.rows().await?;
        Ok(Numbers::of::<M>(column, rows)?.maximum())
    }

    /// Delete every matching row, returning how many were removed.
    pub async fn delete_all(self) -> Result<u64> {
        let _writing = self.db.writing().await;
        self.db
            .adapter()
            .delete_where(&M::table_name(), &self.query)
            .await
    }

    /// Update every matching row with the same changes.
    pub async fn update_all(self, changes: JsonMap<String, Json>) -> Result<u64> {
        // `all` consumes the builder, so keep the handle before taking
        // anything from the builder that is being moved.
        let db = self.db.clone();
        let _writing = db.writing().await;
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

/// One numeric column, read out of rows.
///
/// `minimum` and `maximum` return a value as it was stored, so each `f64` (used
/// for comparison and for the mean) is paired with the JSON it came from.
struct Numbers {
    values: Vec<(f64, Json)>,
    /// The exact total while every value is an integer, and `None` once a
    /// float appears, because the sum then has to be a float too.
    integer_sum: Option<i128>,
}

impl Numbers {
    fn of<M: Model>(column: &str, rows: Vec<JsonMap<String, Json>>) -> Result<Numbers> {
        let mut values: Vec<(f64, Json)> = Vec::with_capacity(rows.len());
        let mut integer_sum: Option<i128> = Some(0);

        for row in rows {
            let value = match row.get(column) {
                // SQL's aggregates skip NULL, and so does this.
                None | Some(Json::Null) => continue,
                Some(value) => value,
            };
            let Json::Number(number) = value else {
                return Err(non_numeric::<M>(column, value));
            };
            let float = number
                .as_f64()
                .ok_or_else(|| non_numeric::<M>(column, value))?;
            let integer = number
                .as_i64()
                .map(i128::from)
                .or_else(|| number.as_u64().map(i128::from));
            integer_sum = match (integer_sum, integer) {
                (Some(total), Some(integer)) => total.checked_add(integer),
                _ => None,
            };
            values.push((float, value.clone()));
        }

        Ok(Numbers {
            values,
            integer_sum,
        })
    }

    fn sum(&self) -> Json {
        if let Some(total) = self.integer_sum {
            if let Ok(total) = i64::try_from(total) {
                return Json::from(total);
            }
        }
        Json::from(self.values.iter().map(|(value, _)| value).sum::<f64>())
    }

    fn average(&self) -> Option<f64> {
        if self.values.is_empty() {
            return None;
        }
        Some(self.values.iter().map(|(value, _)| value).sum::<f64>() / self.values.len() as f64)
    }

    fn minimum(&self) -> Option<Json> {
        self.extreme(|candidate, current| candidate < current)
    }

    fn maximum(&self) -> Option<Json> {
        self.extreme(|candidate, current| candidate > current)
    }

    /// The value `preferred` picks out of the column, in its stored form.
    fn extreme(&self, preferred: impl Fn(f64, f64) -> bool) -> Option<Json> {
        let mut best: Option<&(f64, Json)> = None;
        for value in &self.values {
            best = match best {
                Some(current) if !preferred(value.0, current.0) => Some(current),
                _ => Some(value),
            };
        }
        best.map(|(_, json)| json.clone())
    }
}

/// The error for a column that holds something other than a number.
fn non_numeric<M: Model>(column: &str, value: &Json) -> Error {
    Error::database(format!(
        "column `{column}` on `{}` holds a value that is not a number: {value}",
        M::table_name()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orm::{Database, Model};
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
        assert_eq!(error.status(), crate::http::Status::NOT_FOUND);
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
            .ensure_table(&crate::orm::TableSchema::new("posts"))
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
    async fn a_non_numeric_column_is_an_error_naming_the_column() {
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
        assert!(Post::query(&db)
            .minimum("title")
            .await
            .unwrap_err()
            .message()
            .contains("title"));
        assert!(Post::query(&db)
            .maximum("title")
            .await
            .unwrap_err()
            .message()
            .contains("title"));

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
}
