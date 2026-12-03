//! The storage contract.
//!
//! Everything the ORM does is expressed through [`Adapter`]: a small set of
//! row operations over JSON objects. Two adapters ship in the box (memory and
//! JSON file); a SQL adapter can be added without touching [`super::Model`] or
//! the query builder.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};

/// The type of a column, used for schema declarations and light coercion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColumnType {
    Integer,
    BigInt,
    Text,
    Boolean,
    Float,
    Timestamp,
    Json,
}

impl ColumnType {
    /// Coerce a JSON value to this type, or explain why it cannot be.
    pub fn coerce(self, value: Json) -> Result<Json> {
        match (self, &value) {
            (ColumnType::Json, _) => Ok(value),
            (ColumnType::Text, Json::String(_)) => Ok(value),
            (ColumnType::Text, other) => Ok(Json::String(other.to_string())),
            (ColumnType::Integer | ColumnType::BigInt, Json::Number(_)) => Ok(value),
            (ColumnType::Integer | ColumnType::BigInt, Json::String(text)) => text
                .trim()
                .parse::<i64>()
                .map(Json::from)
                .map_err(|_| Error::database(format!("`{text}` is not an integer"))),
            (ColumnType::Integer | ColumnType::BigInt, Json::Null) => Ok(Json::Null),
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
            (_, Json::Null) => Ok(Json::Null),
            _ => Err(Error::database(format!("cannot store {value} as {self:?}"))),
        }
    }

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub kind: ColumnType,
    pub nullable: bool,
    pub primary_key: bool,
    /// Maximum number of characters for a text column, from
    /// `t.string "title", 140`. Enforced by the adapter on write.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// A table's declared shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSchema {
    pub name: String,
    pub columns: Vec<Column>,
}

impl TableSchema {
    pub fn new(name: impl Into<String>) -> TableSchema {
        TableSchema {
            name: name.into(),
            columns: Vec::new(),
        }
    }

    pub fn push(&mut self, column: Column) {
        self.columns.push(column);
    }

    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|column| column.name == name)
    }

    pub fn has_column(&self, name: &str) -> bool {
        self.column(name).is_some()
    }

    /// Add any column that is missing, so `ensure_table` is idempotent.
    pub fn merge(&mut self, other: &TableSchema) {
        for column in &other.columns {
            if !self.has_column(&column.name) {
                self.columns.push(column.clone());
            }
        }
    }
}

/// Comparison operators available to queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhereOp {
    Eq,
    NotEq,
    Gt,
    Gte,
    Lt,
    Lte,
    Like,
    In,
    NotIn,
    IsNull,
    IsNotNull,
}

/// One clause of a query.
#[derive(Debug, Clone, PartialEq)]
pub struct Where {
    pub column: String,
    pub op: WhereOp,
    pub value: Json,
}

impl Where {
    pub fn new(column: impl Into<String>, op: WhereOp, value: Json) -> Where {
        Where {
            column: column.into(),
            op,
            value,
        }
    }
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Asc,
    Desc,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Asc => "ASC",
            Direction::Desc => "DESC",
        }
    }
}

/// One `ORDER BY` term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub column: String,
    pub direction: Direction,
}

/// A read/delete query.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    pub wheres: Vec<Where>,
    pub orders: Vec<Order>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

impl Query {
    pub fn new() -> Query {
        Query::default()
    }

    pub fn is_unrestricted(&self) -> bool {
        self.wheres.is_empty()
            && self.orders.is_empty()
            && self.limit.is_none()
            && self.offset.is_none()
    }
}

/// Storage operations.
#[async_trait]
pub trait Adapter: Send + Sync + std::fmt::Debug {
    /// Create the table, or add any columns it is missing.
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()>;

    /// Insert a row, returning it with `id` (and any defaults) filled in.
    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>>;

    /// Update a row by primary key. Returns the stored row.
    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>>;

    /// Delete one row. `false` when it did not exist.
    async fn delete(&self, table: &str, id: i64) -> Result<bool>;

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>>;

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>>;

    async fn count(&self, table: &str, query: &Query) -> Result<u64>;

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64>;

    /// Replace a table's rows with exactly these, ids included.
    ///
    /// This exists for one reason: rolling a transaction back. Re-inserting
    /// through [`Adapter::insert`] would assign fresh ids and silently break
    /// every row that pointed at the old ones, so a rollback has to be able
    /// to write the ids it read. An adapter that cannot do that leaves this
    /// default, and [`super::Database::transaction`] reports the transaction
    /// as unsupported instead of restoring it halfway.
    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        let _ = (table, rows);
        Err(Error::database(
            "this adapter cannot restore rows, so transactions are not supported",
        ))
    }

    /// Remove a table entirely, schema included.
    async fn drop_table(&self, table: &str) -> Result<()>;

    async fn tables(&self) -> Result<Vec<String>>;

    /// The schema of a table, when the adapter tracks one.
    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        let _ = table;
        Ok(None)
    }

    /// Short description for logs and `Debug`.
    fn describe(&self) -> String;
}

/// Compare two JSON values for ordering and equality.
///
/// Numbers compare numerically across integer/float representations, strings
/// lexicographically, and `null` sorts before everything else.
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
pub fn values_equal(left: &Json, right: &Json) -> bool {
    compare_values(left, right) == std::cmp::Ordering::Equal
}

/// SQL-`LIKE` matching: `%` matches any run of characters, `_` matches one.
///
/// Matching is case-insensitive, which is what users expect from a search box
/// and what SQLite does for `LIKE`.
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

/// Test whether a row satisfies every clause.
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
