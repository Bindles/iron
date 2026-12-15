//! The SQL text this adapter builds, and the values it binds.
//!
//! Identifiers are backtick-quoted because MySQL has no placeholder for them;
//! every value is a `?` parameter. A timestamp column is declared `TEXT` and
//! holds RFC 3339 text, which keeps the value byte-for-byte what the other
//! adapters hand back; a column that already exists as a real `datetime` type
//! is read as text by [`select_columns`].

use mysql_async::Value;
use serde_json::Value as Json;

use crate::adapter::{ColumnType, Direction, Query, TableSchema, Where, WhereOp};
use iron_foundation::error::{Error, Result};

/// The bound parameters of one statement.
pub(super) type Params = Vec<Value>;

/// Quote an identifier, which MySQL has no placeholder for.
pub(super) fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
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
///
/// `Timestamp` is `TEXT` on purpose: the value is RFC 3339 text everywhere
/// else in iron, and MySQL's date types would need a calendar dependency only
/// to hand the same string back. `Json` is `JSON`: MariaDB stores it as
/// `LONGTEXT` with a `json_valid` check, MySQL as a native JSON value; either
/// way the adapter reads the text back and parses it.
pub(super) fn declared_type(kind: ColumnType, limit: Option<usize>) -> String {
    match (kind, limit) {
        (ColumnType::Text, Some(limit)) => format!("VARCHAR({limit})"),
        (ColumnType::Text, None) => "TEXT".to_string(),
        (ColumnType::Integer, _) => "INT".to_string(),
        (ColumnType::BigInt, _) => "BIGINT".to_string(),
        (ColumnType::Boolean, _) => "TINYINT(1)".to_string(),
        (ColumnType::Float, _) => "DOUBLE".to_string(),
        (ColumnType::Timestamp, _) => "TEXT".to_string(),
        (ColumnType::Json, _) => "JSON".to_string(),
    }
}

/// Bind one JSON value as a parameter of the column's declared type.
///
/// MySQL's prepared statements are typed by the server, so the schema decides
/// how a value is sent: a number into a `TINYINT(1)` is `0`/`1`, and a JSON
/// structure is sent as its serialized text.
fn bind_typed(value: &Json, kind: ColumnType) -> Result<Value> {
    Ok(match (kind, value) {
        (_, Json::Null) => Value::NULL,
        (ColumnType::Integer, Json::Number(number)) => {
            let value = whole_number(number)?;
            let value = i32::try_from(value).map_err(|_| {
                Error::database(format!("`{value}` does not fit in a 32-bit integer"))
            })?;
            Value::from(value)
        }
        (ColumnType::BigInt, Json::Number(number)) => Value::from(whole_number(number)?),
        (ColumnType::Boolean, Json::Bool(flag)) => Value::from(if *flag { 1i8 } else { 0i8 }),
        (ColumnType::Float, Json::Number(number)) => Value::from(
            number
                .as_f64()
                .ok_or_else(|| Error::database(format!("`{number}` is not a number")))?,
        ),
        (ColumnType::Text | ColumnType::Timestamp, Json::String(text)) => Value::from(text.clone()),
        (ColumnType::Json, value) => {
            Value::from(serde_json::to_string(value).map_err(|error| {
                Error::database(format!("mysql: could not encode JSON: {error}"))
            })?)
        }
        (kind, value) => return Err(Error::database(format!("cannot store {value} as {kind:?}"))),
    })
}

/// Read a JSON number as an integer, accepting `1.0` as `1`.
///
/// `values_equal` compares numbers across representations, so a query that
/// filters `views = 1.0` matches an integer column on the local adapters. SQL
/// would reject a float parameter for an integer column, so the value is
/// converted here when it is whole; a genuinely fractional value is an error.
fn whole_number(number: &serde_json::Number) -> Result<i64> {
    if let Some(integer) = number.as_i64() {
        return Ok(integer);
    }
    if let Some(integer) = number.as_u64() {
        return i64::try_from(integer)
            .map_err(|_| Error::database(format!("`{number}` is out of range")));
    }
    let float = number
        .as_f64()
        .ok_or_else(|| Error::database(format!("`{number}` is not an integer")))?;
    if float.fract() == 0.0 && float >= i64::MIN as f64 && float <= i64::MAX as f64 {
        Ok(float as i64)
    } else {
        Err(Error::database(format!("`{number}` is not an integer")))
    }
}

/// Bind a value whose column is not declared, inferring from the JSON.
///
/// This path is only reached by `restore_rows` for a column a migration never
/// declared; an insert or update into an unknown column is a SQL error.
fn bind_inferred(value: &Json) -> Value {
    match value {
        Json::Null => Value::NULL,
        Json::Bool(flag) => Value::from(if *flag { 1i8 } else { 0i8 }),
        Json::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Value::from(integer)
            } else {
                Value::from(number.as_f64().unwrap_or(0.0))
            }
        }
        Json::String(text) => Value::from(text.clone()),
        other => Value::from(other.to_string()),
    }
}

/// Push one value and return its `?` placeholder.
pub(super) fn push_param(
    params: &mut Params,
    value: &Json,
    kind: Option<ColumnType>,
) -> Result<String> {
    let param = match kind {
        Some(kind) => bind_typed(value, kind)?,
        None => bind_inferred(value),
    };
    params.push(param);
    Ok("?".to_string())
}

/// ` WHERE …` for a set of clauses.
///
/// A `table` qualifies every column, so a joined query cannot be ambiguous
/// when both tables have the column.
pub(super) fn where_clause(
    wheres: &[Where],
    table: Option<&str>,
    schema: &TableSchema,
    params: &mut Params,
) -> Result<String> {
    let mut parts: Vec<String> = Vec::new();

    for clause in wheres {
        let kind = schema
            .column(&clause.column)
            .map(|column| column.kind)
            .ok_or_else(|| {
                Error::database(format!(
                    "mysql: no such column `{}` on `{}`",
                    clause.column, schema.name
                ))
            })?;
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
                // `IN (NULL)` never matches in SQL, but `values_equal` says a
                // null is equal to a null, so nulls are handled separately
                // instead of being bound.
                let has_null = items.iter().any(Json::is_null);
                let mut placeholders: Vec<String> = Vec::new();
                for item in items.iter().filter(|item| !item.is_null()) {
                    let coerced = kind.coerce(item.clone())?;
                    placeholders.push(push_param(params, &coerced, Some(kind))?);
                }
                let operator = if clause.op == WhereOp::In {
                    "IN"
                } else {
                    "NOT IN"
                };
                let mut sql = if placeholders.is_empty() {
                    if clause.op == WhereOp::In {
                        "1 = 0".to_string()
                    } else {
                        "1 = 1".to_string()
                    }
                } else {
                    format!("{column} {operator} ({})", placeholders.join(", "))
                };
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
                // `like_matches` folds case and treats a backslash as a
                // literal. MySQL's `LOWER` follows the column collation
                // (`utf8mb4_unicode_ci` here), and `ESCAPE CHAR(1)` names an
                // otherwise impossible control character so `%` and `_` keep
                // their meaning and every other byte, backslash included, is
                // literal.
                match (kind, clause.value.as_str()) {
                    (ColumnType::Text | ColumnType::Timestamp, Some(pattern)) => {
                        let placeholder = push_param(
                            params,
                            &Json::String(pattern.to_string()),
                            Some(ColumnType::Text),
                        )?;
                        parts.push(format!(
                            "LOWER({column}) LIKE LOWER({placeholder}) ESCAPE CHAR(1)"
                        ));
                    }
                    (ColumnType::Json, Some(pattern)) => {
                        let placeholder = push_param(
                            params,
                            &Json::String(pattern.to_string()),
                            Some(ColumnType::Text),
                        )?;
                        parts.push(format!(
                            "(JSON_TYPE({column}) = 'STRING' \
                             AND LOWER(JSON_UNQUOTE({column})) \
                             LIKE LOWER({placeholder}) ESCAPE CHAR(1))"
                        ));
                    }
                    // A null or a non-text value is not a match, exactly as
                    // `row_matches` decides it.
                    _ => parts.push("1 = 0".to_string()),
                }
            }
            // `values_equal` treats `null` as equal only to `null`, so `=`
            // against null has to become `IS NULL` to agree with the other
            // adapters.
            WhereOp::Eq if clause.value.is_null() => parts.push(format!("{column} IS NULL")),
            WhereOp::NotEq if clause.value.is_null() => {
                parts.push(format!("{column} IS NOT NULL"));
            }
            operator => {
                let value = kind.coerce(clause.value.clone())?;
                let sql = match operator {
                    WhereOp::Eq => "=",
                    WhereOp::NotEq => "<>",
                    WhereOp::Gt => ">",
                    WhereOp::Gte => ">=",
                    WhereOp::Lt => "<",
                    WhereOp::Lte => "<=",
                    _ => unreachable!("handled above"),
                };
                // A `TINYINT(1)` boolean is already 0/1, so ordering it
                // compares those values, which is the order the other
                // adapters use.
                let placeholder = push_param(params, &value, Some(kind))?;
                parts.push(format!("{column} {sql} {placeholder}"));
            }
        }
    }

    let sql = if parts.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", parts.join(" AND "))
    };
    Ok(sql)
}

/// One AND-of-OR group: its clauses are ORed with each other.
pub(super) fn where_group_clause(
    group: &[Where],
    table: Option<&str>,
    schema: &TableSchema,
    params: &mut Params,
) -> Result<String> {
    let mut parts: Vec<String> = Vec::new();
    for clause in group {
        let sql = where_clause(std::slice::from_ref(clause), table, schema, params)?;
        let clause = sql.strip_prefix(" WHERE ").unwrap_or(&sql);
        parts.push(clause.to_string());
    }
    Ok(parts.join(" OR "))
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
    schema: &TableSchema,
    params: &mut Params,
) -> Result<String> {
    let mut parts: Vec<String> = Vec::new();

    if !query.or_groups.is_empty() {
        let mut groups: Vec<String> = Vec::new();
        for group in std::iter::once(&query.wheres).chain(query.or_groups.iter()) {
            let sql = where_clause(group, table, schema, params)?;
            let clauses = sql.strip_prefix(" WHERE ").unwrap_or(&sql);
            groups.push(if clauses.is_empty() {
                "1 = 1".to_string()
            } else {
                format!("({clauses})")
            });
        }
        parts.push(format!("({})", groups.join(" OR ")));
    } else if !query.wheres.is_empty() {
        let sql = where_clause(&query.wheres, table, schema, params)?;
        let clauses = sql.strip_prefix(" WHERE ").unwrap_or(&sql);
        parts.push(format!("({clauses})"));
    }

    for group in &query.and_or_groups {
        let clauses = where_group_clause(group, table, schema, params)?;
        parts.push(if clauses.is_empty() {
            "1 = 1".to_string()
        } else {
            format!("({clauses})")
        });
    }

    if parts.is_empty() {
        Ok(String::new())
    } else {
        Ok(format!(" WHERE {}", parts.join(" AND ")))
    }
}

/// ` INNER JOIN …` for every join on a query, or nothing.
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

/// The column list a `SELECT` asks for.
///
/// A declared timestamp is cast to text, so a `datetime` column that already
/// exists in the database reads back as a string instead of failing for want
/// of a calendar type.
pub(super) fn select_columns(table: &str, schema: &TableSchema, qualify: bool) -> String {
    if schema.columns.is_empty() {
        return "*".to_string();
    }
    schema
        .columns
        .iter()
        .map(|column| {
            let name = match qualify {
                true => format!("{}.{}", quote_ident(table), quote_ident(&column.name)),
                false => quote_ident(&column.name),
            };
            match column.kind {
                ColumnType::Timestamp => {
                    format!("CAST({name} AS CHAR) AS {}", quote_ident(&column.name))
                }
                _ => name,
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// ` ORDER BY …`, with nulls ordered as `compare_values` orders them.
///
/// MySQL puts nulls first for `ASC` and last for `DESC`, which is exactly the
/// order the in-memory matcher uses; neither MySQL nor MariaDB supports
/// `NULLS FIRST`/`NULLS LAST` syntax, and none is needed.
pub(super) fn order_clause_for(table: Option<&str>, query: &Query) -> String {
    if query.orders.is_empty() {
        return String::new();
    }
    let terms: Vec<String> = query
        .orders
        .iter()
        .map(|order| {
            let name = match table {
                Some(table) => {
                    format!("{}.{}", quote_ident(table), quote_ident(&order.column))
                }
                None => quote_ident(&order.column),
            };
            let direction = match order.direction {
                Direction::Asc => "ASC",
                Direction::Desc => "DESC",
            };
            format!("{name} {direction}")
        })
        .collect();
    format!(" ORDER BY {}", terms.join(", "))
}

/// ` LIMIT … OFFSET …`, or nothing when neither is set.
///
/// MySQL has no `OFFSET` without `LIMIT`; the documented maximum row count is
/// the portable spelling of "no limit".
pub(super) fn limit_clause(query: &Query) -> String {
    match (query.limit, query.offset) {
        (None, None) => String::new(),
        (Some(limit), None) => format!(" LIMIT {limit}"),
        (Some(limit), Some(offset)) => format!(" LIMIT {limit} OFFSET {offset}"),
        (None, Some(offset)) => format!(" LIMIT 18446744073709551615 OFFSET {offset}"),
    }
}

/// Map a `mysql_async` failure to an iron error.
///
/// The server's message is what makes a failure diagnosable; the driver's
/// `Display` includes the server error number and SQLSTATE when there is one.
pub(super) fn mysql_error(error: mysql_async::Error) -> Error {
    Error::database(format!("mysql: {error}"))
}
