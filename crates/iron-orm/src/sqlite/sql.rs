//! The SQL text this adapter builds, and the values it binds.
//!
//! Identifiers are quoted because SQLite has no placeholder for them; every
//! value is bound through `?` instead, so no title can become SQL.

use rusqlite::types::Value as SqlValue;
use rusqlite::Connection;
use serde_json::Value as Json;

use crate::adapter::{like_matches, ColumnType, Direction, Query, Where, WhereOp};
use iron_foundation::error::{Error, Result};

/// The SQL function that stands in for `LIKE`.
///
/// SQLite's `LIKE` folds ASCII only, where [`like_matches`] folds all of
/// Unicode, as the other adapters do. Registering that function makes every
/// adapter answer a pattern the same way, at the cost of the `LIKE` index:
/// SQLite does not use an index across a function call.
const LIKE_FUNCTION: &str = "iron_like";

/// Register [`like_matches`] as SQL, so a pattern folds all of Unicode
/// exactly as the other adapters do.
pub(super) fn register_like_function(conn: &Connection) -> Result<()> {
    conn.create_scalar_function(
        LIKE_FUNCTION,
        2,
        rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
        |context| {
            // `row_matches` compares text with text only: a null or a
            // non-text value is not a match. A `LIKE` against a nullable
            // column must filter that row, not fail the whole query.
            let haystack = context.get::<Option<SqlValue>>(0)?;
            let pattern = context.get::<Option<SqlValue>>(1)?;
            Ok(match (haystack, pattern) {
                (Some(SqlValue::Text(haystack)), Some(SqlValue::Text(pattern))) => {
                    like_matches(&haystack, &pattern)
                }
                _ => false,
            })
        },
    )
    .map_err(sqlite_error)
}

/// Map a `rusqlite` failure to an iron error.
pub(super) fn sqlite_error(error: rusqlite::Error) -> Error {
    Error::database(format!("sqlite: {error}"))
}

/// Quote an identifier, which SQLite has no placeholder for.
pub(super) fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Quote a list of identifiers for an `INSERT` column list.
pub(super) fn quote_list(names: &[String]) -> String {
    names
        .iter()
        .map(|name| quote_ident(name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The SQL type a declared column is created with.
pub(super) fn declared_type(kind: ColumnType, limit: Option<usize>) -> String {
    match (kind, limit) {
        (ColumnType::Text, Some(limit)) => format!("VARCHAR({limit})"),
        (ColumnType::Text, None) => "TEXT".to_string(),
        (ColumnType::Integer, _) => "INTEGER".to_string(),
        (ColumnType::BigInt, _) => "BIGINT".to_string(),
        (ColumnType::Boolean, _) => "BOOLEAN".to_string(),
        (ColumnType::Float, _) => "REAL".to_string(),
        (ColumnType::Timestamp, _) => "DATETIME".to_string(),
        (ColumnType::Json, _) => "JSON".to_string(),
    }
}

/// Read a declared type back, including a `VARCHAR(n)` length limit.
pub(super) fn parse_declared(raw: &str) -> (ColumnType, Option<usize>) {
    let upper = raw.trim().to_ascii_uppercase();
    let limit = upper.find('(').and_then(|open| {
        let rest = &upper[open + 1..];
        let close = rest.find(')')?;
        rest[..close].trim().parse::<usize>().ok()
    });
    let kind = if upper.starts_with("VARCHAR") {
        ColumnType::Text
    } else if upper.starts_with("BIGINT") {
        ColumnType::BigInt
    } else if upper.starts_with("INT") {
        ColumnType::Integer
    } else if upper.starts_with("BOOL") {
        ColumnType::Boolean
    } else if upper.starts_with("REAL") || upper.starts_with("FLOAT") || upper.starts_with("DOUBLE")
    {
        ColumnType::Float
    } else if upper.starts_with("DATETIME") || upper.starts_with("TIMESTAMP") {
        ColumnType::Timestamp
    } else if upper.starts_with("JSON") {
        ColumnType::Json
    } else {
        ColumnType::Text
    };
    (kind, limit)
}

/// Bind one JSON value as a SQL parameter.
pub(super) fn bind(value: &Json) -> SqlValue {
    match value {
        Json::Null => SqlValue::Null,
        Json::Bool(flag) => SqlValue::Integer(i64::from(*flag)),
        Json::Number(number) => {
            if let Some(integer) = number.as_i64() {
                SqlValue::Integer(integer)
            } else if let Some(float) = number.as_f64() {
                SqlValue::Real(float)
            } else {
                SqlValue::Text(number.to_string())
            }
        }
        Json::String(text) => SqlValue::Text(text.clone()),
        // A structured value is stored as its JSON text. Declaring the column
        // `json` (or `t.json`) makes it read back as a structure.
        other => SqlValue::Text(other.to_string()),
    }
}

/// Read one SQL value back, through the declared column type.
pub(super) fn value_from(value: &SqlValue, kind: Option<ColumnType>) -> Json {
    match (kind, value) {
        (_, SqlValue::Null) => Json::Null,
        (Some(ColumnType::Boolean), SqlValue::Integer(integer)) => Json::Bool(*integer != 0),
        (Some(ColumnType::Float), SqlValue::Integer(integer)) => Json::from(*integer as f64),
        (Some(ColumnType::Text | ColumnType::Timestamp), SqlValue::Integer(integer)) => {
            Json::String(integer.to_string())
        }
        (Some(ColumnType::Json), SqlValue::Text(text)) => {
            serde_json::from_str(text).unwrap_or_else(|_| Json::String(text.clone()))
        }
        (_, SqlValue::Integer(integer)) => Json::from(*integer),
        (_, SqlValue::Real(float)) => Json::from(*float),
        (_, SqlValue::Text(text)) => Json::String(text.clone()),
        (_, SqlValue::Blob(bytes)) => Json::String(String::from_utf8_lossy(bytes).into_owned()),
    }
}

/// `(sql, values)` for a set of clauses.
///
/// A `table` qualifies every column, so a joined query cannot be ambiguous
/// when both tables have the column.
pub(super) fn where_clause(
    wheres: &[Where],
    table: Option<&str>,
) -> Result<(String, Vec<SqlValue>)> {
    let mut parts: Vec<String> = Vec::new();
    let mut values: Vec<SqlValue> = Vec::new();

    for clause in wheres {
        let column = match table {
            Some(table) => format!("{}.{}", quote_ident(table), quote_ident(&clause.column)),
            None => quote_ident(&clause.column),
        };
        match clause.op {
            WhereOp::IsNull => parts.push(format!("{column} IS NULL")),
            WhereOp::IsNotNull => parts.push(format!("{column} IS NOT NULL")),
            WhereOp::In | WhereOp::NotIn => {
                let items = clause.value.as_array().ok_or_else(|| {
                    Error::database(format!(
                        "`{}` needs a list of values, got {}",
                        clause.column, clause.value
                    ))
                })?;
                // `IN (NULL)` never matches in SQL, but `values_equal`
                // says a null is equal to a null, so nulls are handled
                // separately instead of being bound. MySQL and PostgreSQL
                // build the same shape; without it SQLite's three-valued
                // logic would make `NOT IN (..., NULL)` return no rows.
                let has_null = items.iter().any(Json::is_null);
                let non_null: Vec<&Json> = items.iter().filter(|item| !item.is_null()).collect();
                let operator = if clause.op == WhereOp::In {
                    "IN"
                } else {
                    "NOT IN"
                };
                let mut sql = if non_null.is_empty() {
                    // `IN ()` is a syntax error in SQLite, so an empty list
                    // is decided here: nothing is in it, everything is not.
                    if clause.op == WhereOp::In {
                        "1 = 0".to_string()
                    } else {
                        "1 = 1".to_string()
                    }
                } else {
                    let placeholders = vec!["?"; non_null.len()].join(", ");
                    format!("{column} {operator} ({placeholders})")
                };
                values.extend(non_null.into_iter().map(bind));
                if has_null {
                    sql = if clause.op == WhereOp::In {
                        format!("({sql} OR {column} IS NULL)")
                    } else {
                        format!("({sql} AND {column} IS NOT NULL)")
                    };
                }
                parts.push(sql);
            }
            WhereOp::Like => {
                parts.push(format!("{LIKE_FUNCTION}({column}, ?)"));
                values.push(bind(&clause.value));
            }
            // `values_equal` treats `null` as equal only to `null`, so `=`
            // against null has to become `IS NULL` to agree with the other
            // adapters.
            WhereOp::Eq if clause.value.is_null() => parts.push(format!("{column} IS NULL")),
            WhereOp::NotEq if clause.value.is_null() => parts.push(format!("{column} IS NOT NULL")),
            operator => {
                let sql = match operator {
                    WhereOp::Eq => "=",
                    WhereOp::NotEq => "<>",
                    WhereOp::Gt => ">",
                    WhereOp::Gte => ">=",
                    WhereOp::Lt => "<",
                    WhereOp::Lte => "<=",
                    _ => unreachable!("handled above"),
                };
                parts.push(format!("{column} {sql} ?"));
                values.push(bind(&clause.value));
            }
        }
    }

    let sql = if parts.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", parts.join(" AND "))
    };
    Ok((sql, values))
}

/// One AND-of-OR group: its clauses are ORed with each other.
///
/// `where_clause` ANDs its input, which is right for `wheres` and wrong for a
/// search group. Rendering each clause alone and joining with `OR` keeps the
/// bind order the same as the text.
pub(super) fn where_group_clause(
    group: &[Where],
    table: Option<&str>,
) -> Result<(String, Vec<SqlValue>)> {
    let mut parts: Vec<String> = Vec::new();
    let mut values: Vec<SqlValue> = Vec::new();
    for clause in group {
        let (sql, mut clause_values) = where_clause(std::slice::from_ref(clause), table)?;
        let clause = sql.strip_prefix(" WHERE ").unwrap_or(&sql);
        parts.push(clause.to_string());
        values.append(&mut clause_values);
    }
    Ok((parts.join(" OR "), values))
}

/// ` WHERE …` for a whole query, including its OR groups.
///
/// The base `wheres` is the first group, so `where(a).or(where(b))` becomes
/// `WHERE (a) OR (b)`, and `.or(where(b))` on an unrestricted query becomes
/// `WHERE (1 = 1) OR (b)`, which matches every row, as the in-memory matcher
/// does.
pub(super) fn query_where_clause(
    query: &Query,
    table: Option<&str>,
) -> Result<(String, Vec<SqlValue>)> {
    let mut parts: Vec<String> = Vec::new();
    let mut values: Vec<SqlValue> = Vec::new();

    if !query.or_groups.is_empty() {
        let mut groups: Vec<String> = Vec::new();
        for group in std::iter::once(&query.wheres).chain(query.or_groups.iter()) {
            let (sql, mut group_values) = where_clause(group, table)?;
            let clauses = sql.strip_prefix(" WHERE ").unwrap_or(&sql);
            groups.push(if clauses.is_empty() {
                "1 = 1".to_string()
            } else {
                format!("({clauses})")
            });
            values.append(&mut group_values);
        }
        parts.push(format!("({})", groups.join(" OR ")));
    } else if !query.wheres.is_empty() {
        let (sql, mut base_values) = where_clause(&query.wheres, table)?;
        let clauses = sql.strip_prefix(" WHERE ").unwrap_or(&sql);
        parts.push(format!("({clauses})"));
        values.append(&mut base_values);
    }

    for group in &query.and_or_groups {
        let (clauses, mut group_values) = where_group_clause(group, table)?;
        parts.push(if clauses.is_empty() {
            "1 = 1".to_string()
        } else {
            format!("({clauses})")
        });
        values.append(&mut group_values);
    }

    if parts.is_empty() {
        Ok((String::new(), Vec::new()))
    } else {
        Ok((format!(" WHERE {}", parts.join(" AND ")), values))
    }
}

/// ` INNER JOIN …` for every join on a query, or nothing.
///
/// The queried table's column is on the left and the joined table's on the
/// right, which is the shape the in-memory adapter evaluates.
pub(super) fn join_clause(table: &str, query: &Query) -> String {
    query
        .joins
        .iter()
        .map(|join| {
            format!(
                " INNER JOIN {} ON {}.{} = {}.{}",
                quote_ident(&join.table),
                quote_ident(table),
                quote_ident(&join.left),
                quote_ident(&join.table),
                quote_ident(&join.right)
            )
        })
        .collect()
}

/// ` ORDER BY …` with the queried table as a prefix when a join makes an
/// unqualified column ambiguous.
pub(super) fn order_clause_for(table: Option<&str>, query: &Query) -> String {
    if query.orders.is_empty() {
        return String::new();
    }
    let terms: Vec<String> = query
        .orders
        .iter()
        .map(|order| {
            let direction = match order.direction {
                Direction::Asc => "ASC",
                Direction::Desc => "DESC",
            };
            match table {
                Some(table) => format!(
                    "{}.{} {direction}",
                    quote_ident(table),
                    quote_ident(&order.column)
                ),
                None => format!("{} {direction}", quote_ident(&order.column)),
            }
        })
        .collect();
    format!(" ORDER BY {}", terms.join(", "))
}

/// ` LIMIT … OFFSET …`, or nothing when neither is set.
pub(super) fn limit_clause(query: &Query) -> String {
    match (query.limit, query.offset) {
        (Some(limit), Some(offset)) => format!(" LIMIT {limit} OFFSET {offset}"),
        // An offset with no limit still needs a `LIMIT` in SQLite; `-1`
        // means "no limit".
        (None, Some(offset)) => format!(" LIMIT -1 OFFSET {offset}"),
        (Some(limit), None) => format!(" LIMIT {limit}"),
        (None, None) => String::new(),
    }
}
