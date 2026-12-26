//! The storage contract.
//!
//! Everything the ORM does is expressed through [`Adapter`]: a small set of
//! row operations over JSON objects. Two adapters ship in the box (memory and
//! JSON file); a SQL adapter can be added without touching [`super::Model`] or
//! the query builder.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as Json};

use crate::{Error, Result};

/// The type of a column, used for schema declarations and light coercion.
///
/// ```
/// # use iron_orm::prelude::*;
/// let kind = ColumnType::Json;
/// assert_eq!(kind.as_str(), "json");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColumnType {
    /// A 32-bit whole number.
    Integer,
    /// A 64-bit whole number, used for ids and counts.
    BigInt,
    /// UTF-8 text.
    Text,
    /// `true` or `false`.
    Boolean,
    /// A double-precision number.
    Float,
    /// A timestamp stored as RFC 3339 text.
    Timestamp,
    /// Arbitrary JSON, stored as-is.
    Json,
}

/// One model field, with the column type and nullability the derive inferred.
///
/// This is compile-time metadata. A generic tool such as an admin renders a
/// form from it without reading the live table schema, so the model stays the
/// one declaration.
///
/// ```
/// # use iron_orm::{ColumnType, FieldMeta, Model};
/// # use serde::{Deserialize, Serialize};
/// # #[derive(Serialize, Deserialize, iron_orm::Model)]
/// # #[model(crate = "iron_orm")]
/// # struct Post { id: Option<i64>, title: String }
/// let title = Post::FIELDS
///     .iter()
///     .find(|field| field.name == "title")
///     .unwrap();
/// assert_eq!(title.kind, ColumnType::Text);
/// assert!(!title.nullable);
/// assert!(!title.primary_key);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldMeta {
    /// The Rust field name, which is also the column name.
    pub name: &'static str,
    /// The column type the field maps to.
    pub kind: ColumnType,
    /// True when the field is an `Option<...>`.
    pub nullable: bool,
    /// True for the `id` field.
    pub primary_key: bool,
}

impl ColumnType {
    /// Coerce a JSON value to this type, or explain why it cannot be.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # fn main() -> Result<()> {
    /// let value = ColumnType::Integer.coerce(json!("42"))?;
    /// assert_eq!(value, json!(42));
    /// assert!(ColumnType::Integer.coerce(json!("nope")).is_err());
    /// # Ok(())
    /// # }
    /// ```
    pub fn coerce(self, value: Json) -> Result<Json> {
        match (self, &value) {
            // Null is null for every type, and it must come before the text
            // arm: `null.to_string()` would otherwise store the word "null".
            (_, Json::Null) => Ok(Json::Null),
            (ColumnType::Json, _) => Ok(value),
            (ColumnType::Text, Json::String(_)) => Ok(value),
            (ColumnType::Text, other) => Ok(Json::String(other.to_string())),
            (ColumnType::Integer | ColumnType::BigInt, Json::Number(_)) => Ok(value),
            (ColumnType::Integer | ColumnType::BigInt, Json::String(text)) => text
                .trim()
                .parse::<i64>()
                .map(Json::from)
                .map_err(|_| Error::database(format!("`{text}` is not an integer"))),
            (ColumnType::Boolean, Json::Bool(_)) => Ok(value),
            (ColumnType::Boolean, Json::String(text)) => Ok(Json::Bool(matches!(
                text.as_str(),
                "1" | "true" | "on" | "yes"
            ))),
            (ColumnType::Float, Json::Number(_)) => Ok(value),
            (ColumnType::Float, Json::String(text)) => text
                .trim()
                .parse::<f64>()
                .map(Json::from)
                .map_err(|_| Error::database(format!("`{text}` is not a number"))),
            (ColumnType::Timestamp, Json::String(_)) => Ok(value),
            _ => Err(Error::database(format!("cannot store {value} as {self:?}"))),
        }
    }

    /// The type's name in migrations and schema output.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// assert_eq!(ColumnType::Timestamp.as_str(), "timestamp");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            ColumnType::Integer => "integer",
            ColumnType::BigInt => "bigint",
            ColumnType::Text => "text",
            ColumnType::Boolean => "boolean",
            ColumnType::Float => "float",
            ColumnType::Timestamp => "timestamp",
            ColumnType::Json => "json",
        }
    }
}

/// Reject text longer than a column's declared limit.
///
/// Adapters call this on write, so a `t.string "title", 140` fails at the
/// boundary rather than at render time. SQLite does not enforce `VARCHAR(n)`
/// itself, which is why the check lives here instead of in one adapter.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::adapter::enforce_limits;
/// let mut schema = TableSchema::new("posts");
/// schema.push(Column {
///     name: "title".to_string(),
///     kind: ColumnType::Text,
///     nullable: false,
///     primary_key: false,
///     limit: Some(3),
/// });
/// let row = serde_json::Map::from_iter([("title".to_string(), json!("hello"))]);
/// assert!(enforce_limits(&schema, &row).is_err());
/// ```
pub fn enforce_limits(schema: &TableSchema, row: &JsonMap<String, Json>) -> Result<()> {
    for column in &schema.columns {
        let Some(limit) = column.limit else { continue };
        if let Some(Json::String(text)) = row.get(&column.name) {
            let length = text.chars().count();
            if length > limit {
                return Err(Error::database(format!(
                    "`{}` is limited to {} characters (got {length})",
                    column.name, limit
                )));
            }
        }
    }
    Ok(())
}

/// A declared column.
///
/// ```
/// # use iron_orm::prelude::*;
/// let column = Column {
///     name: "title".to_string(),
///     kind: ColumnType::Text,
///     nullable: false,
///     primary_key: false,
///     limit: Some(140),
/// };
/// assert_eq!(column.limit, Some(140));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    /// The column name as written in the schema.
    pub name: String,
    /// The declared type.
    pub kind: ColumnType,
    /// Whether a row may leave the column null.
    pub nullable: bool,
    /// Whether the column identifies the row.
    pub primary_key: bool,
    /// Maximum number of characters for a text column, from
    /// `t.string "title", 140`. Enforced by the adapter on write.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// A table's declared shape.
///
/// ```
/// # use iron_orm::prelude::*;
/// let schema = TableSchema::new("posts");
/// assert_eq!(schema.name, "posts");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSchema {
    /// The table name.
    pub name: String,
    /// The declared columns, in declaration order.
    pub columns: Vec<Column>,
}

impl TableSchema {
    /// An empty schema for `name`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// let schema = TableSchema::new("posts");
    /// assert!(schema.columns.is_empty());
    /// ```
    pub fn new(name: impl Into<String>) -> TableSchema {
        TableSchema {
            name: name.into(),
            columns: Vec::new(),
        }
    }

    /// Declare one more column.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// let mut schema = TableSchema::new("posts");
    /// schema.push(Column {
    ///     name: "id".to_string(),
    ///     kind: ColumnType::BigInt,
    ///     nullable: false,
    ///     primary_key: true,
    ///     limit: None,
    /// });
    /// assert!(schema.has_column("id"));
    /// ```
    pub fn push(&mut self, column: Column) {
        self.columns.push(column);
    }

    /// The column named `name`, if it is declared.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # fn main() {
    /// let mut schema = TableSchema::new("posts");
    /// schema.push(Column {
    ///     name: "title".to_string(),
    ///     kind: ColumnType::Text,
    ///     nullable: false,
    ///     primary_key: false,
    ///     limit: None,
    /// });
    /// assert_eq!(schema.column("title").map(|column| column.kind), Some(ColumnType::Text));
    /// assert!(schema.column("nope").is_none());
    /// # }
    /// ```
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|column| column.name == name)
    }

    /// Whether `name` is declared.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// let schema = TableSchema::new("posts");
    /// assert!(!schema.has_column("title"));
    /// ```
    pub fn has_column(&self, name: &str) -> bool {
        self.column(name).is_some()
    }

    /// Add any column that is missing, so `ensure_table` is idempotent.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # fn main() {
    /// let mut schema = TableSchema::new("posts");
    /// let mut other = TableSchema::new("posts");
    /// other.push(Column {
    ///     name: "title".to_string(),
    ///     kind: ColumnType::Text,
    ///     nullable: true,
    ///     primary_key: false,
    ///     limit: None,
    /// });
    /// schema.merge(&other);
    /// assert!(schema.has_column("title"));
    /// # }
    /// ```
    pub fn merge(&mut self, other: &TableSchema) {
        for column in &other.columns {
            if !self.has_column(&column.name) {
                self.columns.push(column.clone());
            }
        }
    }
}

/// A declared index.
///
/// The in-memory and file adapters have no query planner, so an index there
/// is a uniqueness rule and a record; SQLite creates a real index.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::Index;
/// let index = Index {
///     name: "index_posts_on_title".to_string(),
///     columns: vec!["title".to_string()],
///     unique: true,
/// };
/// assert!(index.unique);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    /// The index name.
    pub name: String,
    /// The indexed columns, in order.
    pub columns: Vec<String>,
    /// Whether duplicate values are rejected.
    pub unique: bool,
}

/// The aggregate functions the query builder can push into storage.
///
/// ```
/// # use iron_orm::Aggregate;
/// assert_eq!(Aggregate::Sum, Aggregate::Sum);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aggregate {
    /// The total of a numeric column.
    Sum,
    /// The mean of a numeric column.
    Average,
    /// The smallest value in a column.
    Minimum,
    /// The largest value in a column.
    Maximum,
}

/// Compare two stored values for `MIN`/`MAX`.
///
/// `null` sorts first, then booleans, numbers and strings; numbers compare
/// numerically and strings compare lexicographically. Arrays and objects are
/// not normal column values, so they compare by their JSON text after strings.
fn aggregate_value_order(left: &Json, right: &Json) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    match (left, right) {
        (Json::Null, Json::Null) => Ordering::Equal,
        (Json::Null, _) => Ordering::Less,
        (_, Json::Null) => Ordering::Greater,
        (Json::Bool(left), Json::Bool(right)) => left.cmp(right),
        (Json::Bool(_), _) => Ordering::Less,
        (_, Json::Bool(_)) => Ordering::Greater,
        (Json::Number(left), Json::Number(right)) => left
            .as_f64()
            .partial_cmp(&right.as_f64())
            .unwrap_or(Ordering::Equal),
        (Json::Number(_), _) => Ordering::Less,
        (_, Json::Number(_)) => Ordering::Greater,
        (Json::String(left), Json::String(right)) => left.cmp(right),
        (Json::String(_), _) => Ordering::Less,
        (_, Json::String(_)) => Ordering::Greater,
        (Json::Array(_), _) | (Json::Object(_), _) => left.to_string().cmp(&right.to_string()),
    }
}

/// Comparison operators available to queries.
///
/// ```
/// # use iron_orm::prelude::*;
/// let clause = Where::new("views", WhereOp::Gte, json!(10));
/// assert_eq!(clause.op, WhereOp::Gte);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhereOp {
    /// Equal.
    Eq,
    /// Not equal.
    NotEq,
    /// Greater than.
    Gt,
    /// Greater than or equal.
    Gte,
    /// Less than.
    Lt,
    /// Less than or equal.
    Lte,
    /// SQL `LIKE`: `%` matches any run, `_` one character.
    Like,
    /// Equal to any value in the list.
    In,
    /// Equal to no value in the list.
    NotIn,
    /// The column is null.
    IsNull,
    /// The column is not null.
    IsNotNull,
}

/// One clause of a query.
///
/// ```
/// # use iron_orm::prelude::*;
/// let clause = Where {
///     column: "title".to_string(),
///     op: WhereOp::Eq,
///     value: json!("Hello"),
/// };
/// assert_eq!(clause.column, "title");
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Where {
    /// The column the clause compares.
    pub column: String,
    /// The comparison to apply.
    pub op: WhereOp,
    /// The value, or the list of values for `In`/`NotIn`.
    pub value: Json,
}

impl Where {
    /// A clause comparing `column` with `value` under `op`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// let clause = Where::new("published", WhereOp::Eq, json!(true));
    /// assert_eq!(clause.op, WhereOp::Eq);
    /// ```
    pub fn new(column: impl Into<String>, op: WhereOp, value: Json) -> Where {
        Where {
            column: column.into(),
            op,
            value,
        }
    }
}

/// Sort direction.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::Order;
/// let order = Order {
///     column: "title".to_string(),
///     direction: Direction::Asc,
/// };
/// assert_eq!(order.direction.as_str(), "ASC");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Smallest first.
    Asc,
    /// Largest first.
    Desc,
}

impl Direction {
    /// The SQL keyword, `ASC` or `DESC`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// assert_eq!(Direction::Desc.as_str(), "DESC");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Asc => "ASC",
            Direction::Desc => "DESC",
        }
    }
}

/// One `ORDER BY` term.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::Order;
/// let order = Order {
///     column: "views".to_string(),
///     direction: Direction::Desc,
/// };
/// assert_eq!(order.column, "views");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// The column to sort by.
    pub column: String,
    /// The direction to sort in.
    pub direction: Direction,
}

/// An inner-join filter.
///
/// A row of the queried table is returned when a row of `table` has
/// `right == left` for it. The join is a predicate, not a duplicate source:
/// two matching rows still return the parent once, as an `EXISTS` would,
/// which keeps the in-memory and SQLite answers the same.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::Join;
/// let join = Join::new("comments", "id", "post_id");
/// assert_eq!(join.table, "comments");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Join {
    /// The joined table.
    pub table: String,
    /// The column on the joined table.
    pub left: String,
    /// The column on the queried table that must equal `left`.
    pub right: String,
}

impl Join {
    /// A join filter from `table.left` to the queried table's `right`.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// # use iron_orm::Join;
    /// let join = Join::new("comments", "id", "post_id");
    /// assert_eq!(join.left, "id");
    /// assert_eq!(join.right, "post_id");
    /// ```
    pub fn new(
        table: impl Into<String>,
        left: impl Into<String>,
        right: impl Into<String>,
    ) -> Join {
        Join {
            table: table.into(),
            left: left.into(),
            right: right.into(),
        }
    }
}

/// A read/delete query.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::Order;
/// let query = Query {
///     wheres: vec![Where::new("published", WhereOp::Eq, json!(true))],
///     orders: vec![Order {
///         column: "id".to_string(),
///         direction: Direction::Asc,
///     }],
///     limit: Some(10),
///     ..Query::new()
/// };
/// assert_eq!(query.limit, Some(10));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    /// Clauses that are ANDed together.
    pub wheres: Vec<Where>,
    /// OR-ed groups. Each group is ANDed; the base `wheres` is the first
    /// group. Empty means the base clauses alone.
    pub or_groups: Vec<Vec<Where>>,
    /// Groups that are each ANDed with the base filter and with each other.
    /// A group's columns are ORed. This is how a multi-column search combines
    /// with a filter: `title LIKE ? OR body LIKE ?` stays one group.
    pub and_or_groups: Vec<Vec<Where>>,
    /// Inner-join filters, ANDed with the conditions.
    pub joins: Vec<Join>,
    /// Sort terms, applied left to right.
    pub orders: Vec<Order>,
    /// The maximum number of rows to return.
    pub limit: Option<u32>,
    /// How many rows to skip before returning any.
    pub offset: Option<u32>,
}

impl Query {
    /// An unrestricted query: every row, in storage order.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// let query = Query::new();
    /// assert!(query.wheres.is_empty());
    /// ```
    pub fn new() -> Query {
        Query::default()
    }

    /// Whether the query has no conditions, joins, order or paging.
    ///
    /// ```
    /// # use iron_orm::prelude::*;
    /// let mut query = Query::new();
    /// assert!(query.is_unrestricted());
    /// query.limit = Some(1);
    /// assert!(!query.is_unrestricted());
    /// ```
    pub fn is_unrestricted(&self) -> bool {
        self.wheres.is_empty()
            && self.or_groups.is_empty()
            && self.and_or_groups.is_empty()
            && self.joins.is_empty()
            && self.orders.is_empty()
            && self.limit.is_none()
            && self.offset.is_none()
    }
}

/// Storage operations.
///
/// The handle's own adapter can be used as a trait object, which is how a
/// custom backend plugs into [`super::Database`].
///
/// ```
/// # use iron_orm::prelude::*;
/// # fn main() {
/// let db = Database::memory();
/// let adapter: &dyn Adapter = db.adapter();
/// assert!(!adapter.describe().is_empty());
/// # }
/// ```
#[async_trait]
pub trait Adapter: Send + Sync + std::fmt::Debug {
    /// Create the table, or add any columns it is missing.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// assert_eq!(db.tables().await?, vec!["posts".to_string()]);
    /// # Ok(())
    /// # }
    /// ```
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()>;

    /// Insert a row, returning it with `id` (and any defaults) filled in.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"title": "Hello"}).as_object().unwrap().clone();
    /// let stored = db.adapter().insert("posts", row).await?;
    /// assert_eq!(stored["id"], json!(1));
    /// assert_eq!(stored["title"], json!("Hello"));
    /// # Ok(())
    /// # }
    /// ```
    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>>;

    /// Update a row by primary key. Returns the stored row.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"title": "Hello"}).as_object().unwrap().clone();
    /// db.adapter().insert("posts", row).await?;
    /// let changes = json!({"title": "Edited"}).as_object().unwrap().clone();
    /// let stored = db.adapter().update("posts", 1, changes).await?;
    /// assert_eq!(stored["title"], json!("Edited"));
    /// # Ok(())
    /// # }
    /// ```
    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>>;

    /// Update a row when the caller does not need the stored row back.
    ///
    /// `save` ignores the returned row. A SQL adapter can then skip a
    /// `RETURNING` clause and its JSON decode. The default keeps every
    /// adapter correct by calling [`update`](Adapter::update) and dropping
    /// the row.
    #[doc(hidden)]
    async fn update_discarding_row(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<()> {
        self.update(table, id, changes).await.map(|_| ())
    }

    /// Update every row a query matches, returning how many changed.
    ///
    /// The default reads the matching ids and updates each row, which is
    /// correct on every adapter. A SQL adapter overrides it with one
    /// statement; `QueryBuilder::update_all` uses the bulk path only when the
    /// query has no limit and no offset. The adapter method itself is defined
    /// as "every match", so it ignores paging on every backend. A joined
    /// query is an error, because `update_all` refuses one before it reaches
    /// an adapter and the SQL adapters would otherwise guess which table the
    /// clauses belong to.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Query, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"title": "Hello"}).as_object().unwrap().clone();
    /// db.adapter().insert("posts", row).await?;
    /// let changes = json!({"title": "Edited"}).as_object().unwrap().clone();
    /// let updated = db.adapter().update_where("posts", &Query::new(), changes).await?;
    /// assert_eq!(updated, 1);
    /// # Ok(())
    /// # }
    /// ```
    async fn update_where(
        &self,
        table: &str,
        query: &Query,
        changes: JsonMap<String, Json>,
    ) -> Result<u64> {
        if changes.is_empty() {
            return Ok(0);
        }
        if !query.joins.is_empty() {
            return Err(Error::database(
                "update_where does not accept a joined query: update the rows a read selects",
            ));
        }
        let mut query = query.clone();
        query.limit = None;
        query.offset = None;
        let rows = self.select(table, &query).await?;
        let mut updated = 0;
        for row in rows {
            if let Some(id) = row.get("id").and_then(Json::as_i64) {
                self.update(table, id, changes.clone()).await?;
                updated += 1;
            }
        }
        Ok(updated)
    }

    /// Delete one row. `false` when it did not exist.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"title": "Hello"}).as_object().unwrap().clone();
    /// db.adapter().insert("posts", row).await?;
    /// assert!(db.adapter().delete("posts", 1).await?);
    /// assert!(!db.adapter().delete("posts", 1).await?);
    /// # Ok(())
    /// # }
    /// ```
    async fn delete(&self, table: &str, id: i64) -> Result<bool>;

    /// One row by primary key, or `None`.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"title": "Hello"}).as_object().unwrap().clone();
    /// db.adapter().insert("posts", row).await?;
    /// assert_eq!(db.adapter().find("posts", 1).await?.unwrap()["title"], json!("Hello"));
    /// assert!(db.adapter().find("posts", 99).await?.is_none());
    /// # Ok(())
    /// # }
    /// ```
    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>>;

    /// Every row matching `query`, after ordering and paging.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Query, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// for title in ["Hello", "World"] {
    ///     let row = json!({"title": title}).as_object().unwrap().clone();
    ///     db.adapter().insert("posts", row).await?;
    /// }
    /// let rows = db.adapter().select("posts", &Query::new()).await?;
    /// assert_eq!(rows.len(), 2);
    /// # Ok(())
    /// # }
    /// ```
    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>>;

    /// How many rows match `query`, ignoring its ordering and paging.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Query, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"title": "Hello"}).as_object().unwrap().clone();
    /// db.adapter().insert("posts", row).await?;
    /// assert_eq!(db.adapter().count("posts", &Query::new()).await?, 1);
    /// # Ok(())
    /// # }
    /// ```
    async fn count(&self, table: &str, query: &Query) -> Result<u64>;

    /// Insert several rows at once, returning how many were written.
    ///
    /// The default inserts one row at a time. A SQL adapter overrides it with
    /// a multi-row `INSERT`, which is the difference between one round trip
    /// and one per row. Every row must have the same columns; that is what a
    /// single statement can write without inventing values for missing ones.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let rows = vec![
    ///     json!({"title": "One"}).as_object().unwrap().clone(),
    ///     json!({"title": "Two"}).as_object().unwrap().clone(),
    /// ];
    /// assert_eq!(db.adapter().insert_many("posts", rows).await?, 2);
    /// # Ok(())
    /// # }
    /// ```
    async fn insert_many(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        let mut written = 0;
        for row in rows {
            self.insert(table, row).await?;
            written += 1;
        }
        Ok(written)
    }

    /// Insert or update rows by primary key, returning how many were written.
    ///
    /// Every row must carry an `id`. The default looks each row up and then
    /// updates or inserts it. A SQL adapter overrides it with one
    /// `INSERT ... ON CONFLICT(id) DO UPDATE` statement.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let rows = vec![json!({"id": 1, "title": "One"}).as_object().unwrap().clone()];
    /// let written = db.adapter().upsert_many("posts", rows.clone()).await?;
    /// assert_eq!(written, 1);
    /// let written = db.adapter().upsert_many("posts", rows).await?;
    /// assert_eq!(written, 1);
    /// # Ok(())
    /// # }
    /// ```
    async fn upsert_many(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        let mut written = 0;
        for row in rows {
            let id = row
                .get("id")
                .and_then(Json::as_i64)
                .ok_or_else(|| Error::database("upsert_many needs an `id` in every row"))?;
            let mut changes = row.clone();
            changes.remove("id");
            if self.find(table, id).await?.is_some() {
                self.update(table, id, changes).await?;
            } else {
                self.insert(table, row).await?;
            }
            written += 1;
        }
        Ok(written)
    }

    /// Read the named columns from every matching row, in order.
    ///
    /// The default reads whole rows and keeps the named values. A SQL adapter
    /// overrides it with a projection, so a pluck of two columns does not
    /// carry every other column over the boundary. `distinct` removes
    /// duplicate tuples, which is Rails' `distinct.pluck`.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Query, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"title": "Hello"}).as_object().unwrap().clone();
    /// db.adapter().insert("posts", row).await?;
    /// let columns = vec!["title".to_string()];
    /// let rows = db.adapter().project("posts", &Query::new(), &columns, false).await?;
    /// assert_eq!(rows[0][0], json!("Hello"));
    /// # Ok(())
    /// # }
    /// ```
    async fn project(
        &self,
        table: &str,
        query: &Query,
        columns: &[String],
        distinct: bool,
    ) -> Result<Vec<Vec<Json>>> {
        let rows = self.select(table, query).await?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let values: Vec<Json> = columns
                .iter()
                .map(|column| row.get(column).cloned().unwrap_or(Json::Null))
                .collect();
            if distinct {
                let key = serde_json::to_string(&values).unwrap_or_default();
                if !seen.insert(key) {
                    continue;
                }
            }
            out.push(values);
        }
        Ok(out)
    }

    /// One aggregate over a column, or `None` when no row matched.
    ///
    /// `Sum` and `Average` need numeric values. `Minimum` and `Maximum`
    /// accept any column and use [`aggregate_value_order`].
    ///
    /// The default reads every matching row and computes the answer in Rust.
    /// A SQL adapter overrides it with `SUM`, `AVG`, `MIN` or `MAX`, so the
    /// work stays where the data is. `Sum` answers `0` for an empty set, as
    /// SQL's `SUM` does through the query builder.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Aggregate, Column, ColumnType, Database, Query, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "views".into(), kind: ColumnType::Integer, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"views": 7}).as_object().unwrap().clone();
    /// db.adapter().insert("posts", row).await?;
    /// let total = db.adapter().aggregate("posts", &Query::new(), "views", Aggregate::Sum).await?;
    /// assert_eq!(total, Some(json!(7)));
    /// # Ok(())
    /// # }
    /// ```
    async fn aggregate(
        &self,
        table: &str,
        query: &Query,
        column: &str,
        function: Aggregate,
    ) -> Result<Option<Json>> {
        let rows = self.select(table, query).await?;
        let mut raw: Vec<Json> = Vec::with_capacity(rows.len());
        for row in rows {
            match row.get(column) {
                None | Some(Json::Null) => continue,
                Some(value) => raw.push(value.clone()),
            }
        }

        match function {
            Aggregate::Sum | Aggregate::Average => {
                let mut values: Vec<f64> = Vec::with_capacity(raw.len());
                let mut integer_sum: Option<i128> = Some(0);
                for value in &raw {
                    let Json::Number(number) = value else {
                        return Err(Error::database(format!(
                            "column `{column}` on `{table}` holds a value that is not a number: {value}"
                        )));
                    };
                    let float = number.as_f64().ok_or_else(|| {
                        Error::database(format!(
                            "column `{column}` on `{table}` holds a value that is not a number: {value}"
                        ))
                    })?;
                    integer_sum = match (
                        integer_sum,
                        number
                            .as_i64()
                            .map(i128::from)
                            .or_else(|| number.as_u64().map(i128::from)),
                    ) {
                        (Some(total), Some(integer)) => total.checked_add(integer),
                        _ => None,
                    };
                    values.push(float);
                }

                if function == Aggregate::Sum {
                    if let Some(total) = integer_sum {
                        if let Ok(total) = i64::try_from(total) {
                            return Ok(Some(Json::from(total)));
                        }
                    }
                    return Ok(Some(Json::from(values.iter().sum::<f64>())));
                }

                if values.is_empty() {
                    return Ok(None);
                }
                let total: f64 = values.iter().sum();
                Ok(Some(Json::from(total / values.len() as f64)))
            }
            Aggregate::Minimum | Aggregate::Maximum => {
                let want_minimum = function == Aggregate::Minimum;
                let mut best: Option<&Json> = None;
                for value in &raw {
                    best = match best {
                        Some(current) => {
                            let ordering = aggregate_value_order(value, current);
                            let replace = if want_minimum {
                                ordering == std::cmp::Ordering::Less
                            } else {
                                ordering == std::cmp::Ordering::Greater
                            };
                            Some(if replace { value } else { current })
                        }
                        None => Some(value),
                    };
                }
                Ok(best.cloned())
            }
        }
    }

    /// Count distinct rows, or distinct values of `column` when one is named.
    ///
    /// The default reads the matching rows and counts unique ids or values.
    /// A SQL adapter overrides it with `COUNT(DISTINCT ...)`.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Query, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "published".into(), kind: ColumnType::Boolean, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// for published in [true, true, false] {
    ///     let row = json!({"published": published}).as_object().unwrap().clone();
    ///     db.adapter().insert("posts", row).await?;
    /// }
    /// let distinct = db.adapter().count_distinct("posts", &Query::new(), Some("published")).await?;
    /// assert_eq!(distinct, 2);
    /// # Ok(())
    /// # }
    /// ```
    async fn count_distinct(
        &self,
        table: &str,
        query: &Query,
        column: Option<&str>,
    ) -> Result<u64> {
        let rows = self.select(table, query).await?;
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            let key = match column {
                Some(column) => serde_json::to_string(row.get(column).unwrap_or(&Json::Null))
                    .unwrap_or_default(),
                None => serde_json::to_string(&row).unwrap_or_default(),
            };
            seen.insert(key);
        }
        Ok(seen.len() as u64)
    }

    /// Whether this adapter can run a real transaction of its own.
    ///
    /// The default is `false`, and [`Database::transaction`](super::Database::transaction)
    /// then keeps its snapshot promise. A SQL adapter returns `true` and
    /// implements [`Adapter::begin_transaction`] and friends, so a transaction
    /// is `BEGIN`/`COMMIT` rather than a full copy.
    ///
    /// ```
    /// # use iron_orm::{memory::MemoryAdapter, Adapter};
    /// assert!(!MemoryAdapter::new().supports_transactions());
    /// ```
    fn supports_transactions(&self) -> bool {
        false
    }

    /// Start a transaction, or a savepoint when `nested` is true.
    ///
    /// Only called when [`Adapter::supports_transactions`] returns `true`.
    /// The default is an error so a new adapter cannot silently claim the
    /// capability without implementing the protocol.
    async fn begin_transaction(&self, nested: bool) -> Result<()> {
        let _ = nested;
        Err(Error::database(
            "this adapter does not support native transactions",
        ))
    }

    /// Commit the transaction `begin_transaction` started.
    ///
    /// Only called when [`Adapter::supports_transactions`] returns `true`.
    async fn commit_transaction(&self, nested: bool) -> Result<()> {
        let _ = nested;
        Err(Error::database(
            "this adapter does not support native transactions",
        ))
    }

    /// Roll back the transaction `begin_transaction` started.
    ///
    /// Only called when [`Adapter::supports_transactions`] returns `true`.
    async fn rollback_transaction(&self, nested: bool) -> Result<()> {
        let _ = nested;
        Err(Error::database(
            "this adapter does not support native transactions",
        ))
    }

    /// Best-effort synchronous abort for a transaction whose future was
    /// dropped before it could commit or roll back.
    ///
    /// Called from `Drop`, so it cannot await. The default does nothing; a
    /// SQL adapter rolls back now when it can, or marks the connection for
    /// recovery on the next operation.
    fn abort_transaction(&self, _nested: bool) {}

    /// Delete every row matching `query`, returning how many were removed.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Query, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let row = json!({"title": "Hello"}).as_object().unwrap().clone();
    /// db.adapter().insert("posts", row).await?;
    /// assert_eq!(db.adapter().delete_where("posts", &Query::new()).await?, 1);
    /// assert_eq!(db.adapter().count("posts", &Query::new()).await?, 0);
    /// # Ok(())
    /// # }
    /// ```
    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64>;

    /// Replace a table's rows with exactly these, ids included.
    ///
    /// This exists for one reason: rolling a transaction back. Re-inserting
    /// through [`Adapter::insert`] would assign fresh ids and silently break
    /// every row that pointed at the old ones, so a rollback has to be able
    /// to write the ids it read. An adapter that cannot do that leaves this
    /// default, and [`super::Database::transaction`] reports the transaction
    /// as unsupported instead of restoring it halfway.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Query, TableSchema};
    /// # use serde_json::json;
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// for title in ["one", "two"] {
    ///     let row = json!({"title": title}).as_object().unwrap().clone();
    ///     db.adapter().insert("posts", row).await?;
    /// }
    /// let snapshot = db.adapter().select("posts", &Query::new()).await?;
    /// db.adapter().delete_where("posts", &Query::new()).await?;
    /// db.adapter().restore_rows("posts", snapshot).await?;
    /// let restored = db.adapter().select("posts", &Query::new()).await?;
    /// assert_eq!(restored.len(), 2);
    /// assert_eq!(restored[1]["id"], json!(2));
    /// # Ok(())
    /// # }
    /// ```
    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        let _ = (table, rows);
        Err(Error::database(
            "this adapter cannot restore rows, so transactions are not supported",
        ))
    }

    /// Remove a table entirely, schema included.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// db.adapter().drop_table("posts").await?;
    /// assert!(db.tables().await?.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    async fn drop_table(&self, table: &str) -> Result<()>;

    /// Every table the adapter knows, in a stable order.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// assert!(db.adapter().tables().await?.contains(&"posts".to_string()));
    /// # Ok(())
    /// # }
    /// ```
    async fn tables(&self) -> Result<Vec<String>>;

    /// The schema of a table, when the adapter tracks one.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, TableSchema};
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let stored = db.adapter().schema("posts").await?.unwrap();
    /// assert!(stored.has_column("title"));
    /// assert!(db.adapter().schema("missing").await?.is_none());
    /// # Ok(())
    /// # }
    /// ```
    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        let _ = table;
        Ok(None)
    }

    /// Create an index, or report why it cannot exist.
    ///
    /// An adapter that scans rows instead of planning a query still records
    /// the index and enforces `unique`, so the behaviour is the same on every
    /// backend. The default is for an adapter that cannot do either.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Index, TableSchema};
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let index = Index {
    ///     name: "index_posts_on_title".into(),
    ///     columns: vec!["title".into()],
    ///     unique: true,
    /// };
    /// db.adapter().create_index("posts", &index).await?;
    /// assert_eq!(db.adapter().indexes("posts").await?, vec![index]);
    /// # Ok(())
    /// # }
    /// ```
    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        let _ = (table, index);
        Err(Error::database("this adapter does not support indexes"))
    }

    /// Drop an index by name, or report why it is not there.
    ///
    /// The default is for an adapter that cannot drop indexes.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Index, TableSchema};
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// let index = Index {
    ///     name: "index_posts_on_title".into(),
    ///     columns: vec!["title".into()],
    ///     unique: false,
    /// };
    /// db.adapter().create_index("posts", &index).await?;
    /// db.adapter().drop_index("posts", &index.name).await?;
    /// assert!(db.adapter().indexes("posts").await?.is_empty());
    /// # Ok(())
    /// # }
    /// ```
    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        let _ = (table, name);
        Err(Error::database("this adapter does not support indexes"))
    }

    /// The indexes declared on a table, in creation order.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Column, ColumnType, Database, Index, TableSchema};
    /// # fn schema() -> TableSchema {
    /// #     let mut schema = TableSchema::new("posts");
    /// #     schema.push(Column { name: "id".into(), kind: ColumnType::BigInt, nullable: false, primary_key: true, limit: None });
    /// #     schema.push(Column { name: "title".into(), kind: ColumnType::Text, nullable: true, primary_key: false, limit: None });
    /// #     schema
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron_orm::Result<()> {
    /// let db = Database::memory();
    /// db.adapter().ensure_table(&schema()).await?;
    /// assert!(db.adapter().indexes("posts").await?.is_empty());
    /// let index = Index { name: "index_posts_on_title".into(), columns: vec!["title".into()], unique: false };
    /// db.adapter().create_index("posts", &index).await?;
    /// assert_eq!(db.adapter().indexes("posts").await?, vec![index]);
    /// # Ok(())
    /// # }
    /// ```
    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        let _ = table;
        Ok(Vec::new())
    }

    /// Short description for logs and `Debug`.
    ///
    /// ```
    /// # use iron_orm::{Adapter, Database};
    /// let db = Database::memory();
    /// assert!(!db.adapter().describe().is_empty());
    /// ```
    fn describe(&self) -> String;
}

/// Compare two JSON values for ordering and equality.
///
/// Numbers compare numerically across integer/float representations, strings
/// lexicographically, and `null` sorts before everything else.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::adapter::compare_values;
/// assert_eq!(compare_values(&json!(1), &json!(2)), std::cmp::Ordering::Less);
/// assert_eq!(compare_values(&json!(null), &json!(0)), std::cmp::Ordering::Less);
/// ```
pub fn compare_values(left: &Json, right: &Json) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (left, right) {
        (Json::Null, Json::Null) => Ordering::Equal,
        (Json::Null, _) => Ordering::Less,
        (_, Json::Null) => Ordering::Greater,
        (Json::Number(a), Json::Number(b)) => {
            let a = a.as_f64().unwrap_or(f64::NAN);
            let b = b.as_f64().unwrap_or(f64::NAN);
            a.partial_cmp(&b).unwrap_or(Ordering::Equal)
        }
        (Json::Bool(a), Json::Bool(b)) => a.cmp(b),
        (Json::String(a), Json::String(b)) => a.cmp(b),
        (Json::Array(a), Json::Array(b)) => a.len().cmp(&b.len()),
        (Json::Object(_), Json::Object(_)) => Ordering::Equal,
        _ => type_rank(left).cmp(&type_rank(right)),
    }
}

fn type_rank(value: &Json) -> u8 {
    match value {
        Json::Null => 0,
        Json::Bool(_) => 1,
        Json::Number(_) => 2,
        Json::String(_) => 3,
        Json::Array(_) => 4,
        Json::Object(_) => 5,
    }
}

/// Equality that treats `1` and `1.0` as equal, and `"1"` as distinct.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::adapter::values_equal;
/// assert!(values_equal(&json!(1), &json!(1.0)));
/// assert!(!values_equal(&json!(1), &json!("1")));
/// ```
pub fn values_equal(left: &Json, right: &Json) -> bool {
    compare_values(left, right) == std::cmp::Ordering::Equal
}

/// SQL-`LIKE` matching: `%` matches any run of characters, `_` matches one.
///
/// Matching is case-insensitive, which is what users expect from a search box
/// and what SQLite does for `LIKE`.
///
/// ```
/// # use iron_orm::adapter::like_matches;
/// assert!(like_matches("Hello world", "%WORLD%"));
/// assert!(like_matches("abc", "a_c"));
/// assert!(!like_matches("abc", "a_d"));
/// ```
pub fn like_matches(haystack: &str, pattern: &str) -> bool {
    let haystack: Vec<char> = haystack.to_lowercase().chars().collect();
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    // Classic two-pointer wildcard match with backtracking on `%`.
    let (mut h, mut p) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while h < haystack.len() {
        if p < pattern.len() && (pattern[p] == '_' || pattern[p] == haystack[h]) {
            h += 1;
            p += 1;
        } else if p < pattern.len() && pattern[p] == '%' {
            star = Some(p);
            mark = h;
            p += 1;
        } else if let Some(star_index) = star {
            p = star_index + 1;
            mark += 1;
            h = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '%' {
        p += 1;
    }
    p == pattern.len()
}

/// Test whether a row satisfies a query's conditions.
///
/// Without `or_groups` this is [`row_matches`] on `wheres`. Otherwise the
/// base `wheres` is the first group, every group is ANDed internally and the
/// groups are ORed. An empty base with groups matches every row, which is
/// what `.or(...)` on an unrestricted query means.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::adapter::query_matches;
/// let row = serde_json::Map::from_iter([("published".to_string(), json!(true))]);
/// let query = Query {
///     wheres: vec![Where::new("published", WhereOp::Eq, json!(true))],
///     ..Query::new()
/// };
/// assert!(query_matches(&row, &query));
/// ```
pub fn query_matches(row: &JsonMap<String, Json>, query: &Query) -> bool {
    let base = if query.or_groups.is_empty() {
        row_matches(row, &query.wheres)
    } else {
        row_matches(row, &query.wheres)
            || query.or_groups.iter().any(|group| row_matches(row, group))
    };
    base && query.and_or_groups.iter().all(|group| {
        group
            .iter()
            .any(|clause| row_matches(row, std::slice::from_ref(clause)))
    })
}

/// Test whether a row satisfies every clause.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::adapter::row_matches;
/// let row = serde_json::Map::from_iter([("views".to_string(), json!(12))]);
/// let clauses = [Where::new("views", WhereOp::Gt, json!(10))];
/// assert!(row_matches(&row, &clauses));
/// ```
pub fn row_matches(row: &JsonMap<String, Json>, wheres: &[Where]) -> bool {
    wheres.iter().all(|clause| {
        let value = row.get(&clause.column).unwrap_or(&Json::Null);
        match clause.op {
            WhereOp::Eq => values_equal(value, &clause.value),
            WhereOp::NotEq => !values_equal(value, &clause.value),
            WhereOp::Gt => compare_values(value, &clause.value) == std::cmp::Ordering::Greater,
            WhereOp::Gte => compare_values(value, &clause.value) != std::cmp::Ordering::Less,
            WhereOp::Lt => compare_values(value, &clause.value) == std::cmp::Ordering::Less,
            WhereOp::Lte => compare_values(value, &clause.value) != std::cmp::Ordering::Greater,
            WhereOp::Like => match (value, &clause.value) {
                (Json::String(haystack), Json::String(pattern)) => like_matches(haystack, pattern),
                _ => false,
            },
            WhereOp::In => clause
                .value
                .as_array()
                .map(|items| items.iter().any(|item| values_equal(value, item)))
                .unwrap_or(false),
            WhereOp::NotIn => clause
                .value
                .as_array()
                .map(|items| !items.iter().any(|item| values_equal(value, item)))
                .unwrap_or(true),
            WhereOp::IsNull => value.is_null(),
            WhereOp::IsNotNull => !value.is_null(),
        }
    })
}

/// Apply ordering, offset and limit to a result set.
///
/// ```
/// # use iron_orm::prelude::*;
/// # use iron_orm::Order;
/// # use iron_orm::adapter::apply_query;
/// let mut rows = vec![
///     serde_json::Map::from_iter([("n".to_string(), json!(2))]),
///     serde_json::Map::from_iter([("n".to_string(), json!(1))]),
/// ];
/// let query = Query {
///     orders: vec![Order {
///         column: "n".to_string(),
///         direction: Direction::Asc,
///     }],
///     limit: Some(1),
///     ..Query::new()
/// };
/// apply_query(&mut rows, &query);
/// assert_eq!(rows.len(), 1);
/// assert_eq!(rows[0].get("n"), Some(&json!(1)));
/// ```
pub fn apply_query(rows: &mut Vec<JsonMap<String, Json>>, query: &Query) {
    for order in query.orders.iter().rev() {
        rows.sort_by(|a, b| {
            let left = a.get(&order.column).unwrap_or(&Json::Null);
            let right = b.get(&order.column).unwrap_or(&Json::Null);
            let ordering = compare_values(left, right);
            match order.direction {
                Direction::Asc => ordering,
                Direction::Desc => ordering.reverse(),
            }
        });
    }
    if let Some(offset) = query.offset {
        let offset = offset as usize;
        if offset >= rows.len() {
            rows.clear();
        } else {
            rows.drain(..offset);
        }
    }
    if let Some(limit) = query.limit {
        rows.truncate(limit as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coerces_column_types() {
        assert_eq!(ColumnType::Integer.coerce(json!("42")).unwrap(), json!(42));
        assert!(ColumnType::Integer.coerce(json!("nope")).is_err());
        assert_eq!(
            ColumnType::Boolean.coerce(json!("on")).unwrap(),
            json!(true)
        );
        assert_eq!(ColumnType::Text.coerce(json!(42)).unwrap(), json!("42"));
        assert_eq!(
            ColumnType::Integer.coerce(json!(null)).unwrap(),
            json!(null)
        );
        // Null is not the string "null", even for a text column.
        assert_eq!(ColumnType::Text.coerce(json!(null)).unwrap(), json!(null));
        assert_eq!(ColumnType::Text.coerce(json!(true)).unwrap(), json!("true"));
    }

    #[test]
    fn like_matching_supports_wildcards() {
        assert!(like_matches("Hello world", "%world%"));
        assert!(like_matches("Hello world", "hello%"));
        assert!(like_matches("Hello world", "%LD"));
        assert!(like_matches("abc", "a_c"));
        assert!(!like_matches("abc", "a_d"));
        assert!(like_matches("anything", "%"));
        assert!(!like_matches("abc", "abcd"));
    }

    #[test]
    fn row_matching_covers_every_operator() {
        let row = JsonMap::from_iter([
            ("id".to_string(), json!(1)),
            ("title".to_string(), json!("Hello")),
            ("views".to_string(), json!(10)),
            ("published".to_string(), json!(true)),
            ("deleted_at".to_string(), json!(null)),
        ]);
        assert!(row_matches(
            &row,
            &[Where::new("title", WhereOp::Eq, json!("Hello"))]
        ));
        assert!(row_matches(
            &row,
            &[Where::new("title", WhereOp::Like, json!("%ell%"))]
        ));
        assert!(row_matches(
            &row,
            &[Where::new("views", WhereOp::Gt, json!(9))]
        ));
        assert!(row_matches(
            &row,
            &[Where::new("views", WhereOp::Lte, json!(10))]
        ));
        assert!(row_matches(
            &row,
            &[Where::new("published", WhereOp::Eq, json!(true))]
        ));
        assert!(row_matches(
            &row,
            &[Where::new("deleted_at", WhereOp::IsNull, json!(null))]
        ));
        assert!(row_matches(
            &row,
            &[Where::new("id", WhereOp::In, json!([1, 2, 3]))]
        ));
        assert!(!row_matches(
            &row,
            &[Where::new("id", WhereOp::NotIn, json!([1]))]
        ));
        assert!(!row_matches(
            &row,
            &[Where::new("missing", WhereOp::IsNotNull, json!(null))]
        ));
    }

    #[test]
    fn ordering_and_paging() {
        let mut rows = vec![
            JsonMap::from_iter([("n".to_string(), json!(3))]),
            JsonMap::from_iter([("n".to_string(), json!(1))]),
            JsonMap::from_iter([("n".to_string(), json!(2))]),
        ];
        let query = Query {
            orders: vec![Order {
                column: "n".to_string(),
                direction: Direction::Asc,
            }],
            limit: Some(2),
            offset: Some(1),
            ..Query::new()
        };
        apply_query(&mut rows, &query);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("n"), Some(&json!(2)));
        assert_eq!(rows[1].get("n"), Some(&json!(3)));
    }

    #[test]
    fn numbers_compare_across_representations() {
        assert!(values_equal(&json!(1), &json!(1.0)));
        assert!(!values_equal(&json!("1"), &json!(1)));
        assert_eq!(
            compare_values(&json!(null), &json!(0)),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn schema_merge_is_idempotent() {
        let mut schema = TableSchema::new("posts");
        schema.push(Column {
            name: "id".into(),
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
            limit: None,
        });
        let extra = TableSchema {
            name: "posts".into(),
            columns: vec![
                Column {
                    name: "id".into(),
                    kind: ColumnType::BigInt,
                    nullable: false,
                    primary_key: true,
                    limit: None,
                },
                Column {
                    name: "title".into(),
                    kind: ColumnType::Text,
                    nullable: true,
                    primary_key: false,
                    limit: None,
                },
            ],
        };
        schema.merge(&extra);
        assert_eq!(schema.columns.len(), 2);
    }
}
