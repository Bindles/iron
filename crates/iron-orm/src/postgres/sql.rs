//! The SQL text this adapter builds, and the values it binds.
//!
//! Identifiers are quoted because PostgreSQL has no placeholder for them;
//! every value is a `$n` parameter. A timestamp column is declared `TEXT` and
//! holds RFC 3339 text, which keeps the value byte-for-byte what the other
//! adapters hand back; a column that already exists as a real `timestamp`
//! type is read as text by [`select_columns`].

use serde_json::Value as Json;
use tokio_postgres::types::ToSql;

use crate::adapter::{ColumnType, Direction, Query, TableSchema, Where, WhereOp};
use iron_foundation::error::{Error, Result};

/// The bound parameters of one statement.
pub(super) type Params = Vec<Box<dyn ToSql + Sync + Send>>;

/// Quote an identifier, which PostgreSQL has no placeholder for.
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
///
/// `Timestamp` is `TEXT` on purpose: the value is RFC 3339 text everywhere
/// else in iron, and PostgreSQL's timestamp types would need a calendar
/// dependency only to hand the same string back. `Json` is `JSONB` so a
/// structure round-trips as a structure rather than as opaque text.
pub(super) fn declared_type(kind: ColumnType, limit: Option<usize>) -> String {
    match (kind, limit) {
        (ColumnType::Text, Some(limit)) => format!("VARCHAR({limit})"),
        (ColumnType::Text, None) => "TEXT".to_string(),
        (ColumnType::Integer, _) => "INTEGER".to_string(),
        (ColumnType::BigInt, _) => "BIGINT".to_string(),
        (ColumnType::Boolean, _) => "BOOLEAN".to_string(),
        (ColumnType::Float, _) => "DOUBLE PRECISION".to_string(),
        (ColumnType::Timestamp, _) => "TEXT".to_string(),
        (ColumnType::Json, _) => "JSONB".to_string(),
    }
}

/// Bind one JSON value as a parameter of the column's declared type.
///
/// The type is not optional: PostgreSQL will not compare an `INTEGER` column
/// with a text parameter, so the schema decides how the value is sent.
fn bind_typed(value: &Json, kind: ColumnType) -> Result<Box<dyn ToSql + Sync + Send>> {
    Ok(match (kind, value) {
        (_, Json::Null) => match kind {
            ColumnType::Integer => Box::new(None::<i32>),
            ColumnType::BigInt => Box::new(None::<i64>),
            ColumnType::Boolean => Box::new(None::<bool>),
            ColumnType::Float => Box::new(None::<f64>),
            ColumnType::Json => Box::new(None::<Json>),
            ColumnType::Text | ColumnType::Timestamp => Box::new(None::<String>),
        },
        (ColumnType::Integer, Json::Number(number)) => {
            let value = whole_number(number)?;
            let value = i32::try_from(value).map_err(|_| {
                Error::database(format!("`{value}` does not fit in a 32-bit integer"))
            })?;
            Box::new(value)
        }
        (ColumnType::BigInt, Json::Number(number)) => Box::new(whole_number(number)?),
        (ColumnType::Boolean, Json::Bool(flag)) => Box::new(*flag),
        (ColumnType::Float, Json::Number(number)) => Box::new(
            number
                .as_f64()
                .ok_or_else(|| Error::database(format!("`{number}` is not a number")))?,
        ),
        (ColumnType::Text | ColumnType::Timestamp, Json::String(text)) => Box::new(text.clone()),
        (ColumnType::Json, value) => Box::new(value.clone()),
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
fn bind_inferred(value: &Json) -> Box<dyn ToSql + Sync + Send> {
    match value {
        Json::Null => Box::new(None::<String>),
        Json::Bool(flag) => Box::new(*flag),
        Json::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Box::new(integer)
            } else {
                Box::new(number.as_f64().unwrap_or(0.0))
            }
        }
        Json::String(text) => Box::new(text.clone()),
        other => Box::new(other.to_string()),
    }
}

/// Push one value and return its `$n` placeholder.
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
    Ok(format!("${}", params.len()))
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
                    "postgres: no such column `{}` on `{}`",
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
                // `like_matches` folds all of Unicode and treats a backslash
                // as a literal. SQL `lower` follows the server's collation
                // (ASCII only on a C-locale cluster), and `ESCAPE` names an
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
                            "lower({column}::text) LIKE lower({placeholder}) ESCAPE E'\\001'"
                        ));
                    }
                    (ColumnType::Json, Some(pattern)) => {
                        let placeholder = push_param(
                            params,
                            &Json::String(pattern.to_string()),
                            Some(ColumnType::Text),
                        )?;
                        parts.push(format!(
                            "(jsonb_typeof(({column})::jsonb) = 'string' \
                             AND lower(({column})::jsonb #>> '{{}}') \
                             LIKE lower({placeholder}) ESCAPE E'\\001')"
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
                // PostgreSQL has no ordering operators for `boolean`;
                // comparing the 0/1 value is the ordering the other adapters
                // use.
                if kind == ColumnType::Boolean
                    && matches!(
                        operator,
                        WhereOp::Gt | WhereOp::Gte | WhereOp::Lt | WhereOp::Lte
                    )
                {
                    let flag = value.as_bool().unwrap_or(false);
                    let placeholder = push_param(
                        params,
                        &Json::from(i64::from(flag)),
                        Some(ColumnType::BigInt),
                    )?;
                    parts.push(format!("({column}::int {sql} {placeholder})"));
                } else {
                    let placeholder = push_param(params, &value, Some(kind))?;
                    parts.push(format!("{column} {sql} {placeholder}"));
                }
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
/// A declared timestamp is cast to text, so a `timestamp` column that already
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
                ColumnType::Timestamp => format!("{name}::text AS {}", quote_ident(&column.name)),
                _ => name,
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// ` ORDER BY …`, with nulls ordered as `compare_values` orders them.
///
/// PostgreSQL puts nulls last for `ASC` by default and first for `DESC`;
/// `compare_values` puts them first in both directions, so each term names
/// its null placement explicitly.
pub(super) fn order_clause_for(table: Option<&str>, query: &Query) -> String {
    if query.orders.is_empty() {
        return String::new();
    }
    let terms: Vec<String> = query
        .orders
        .iter()
        .map(|order| {
            let (direction, nulls) = match order.direction {
                Direction::Asc => ("ASC", "NULLS FIRST"),
                Direction::Desc => ("DESC", "NULLS LAST"),
            };
            match table {
                Some(table) => format!(
                    "{}.{} {direction} {nulls}",
                    quote_ident(table),
                    quote_ident(&order.column)
                ),
                None => format!("{} {direction} {nulls}", quote_ident(&order.column)),
            }
        })
        .collect();
    format!(" ORDER BY {}", terms.join(", "))
}

/// ` LIMIT … OFFSET …`, or nothing when neither is set.
pub(super) fn limit_clause(query: &Query) -> String {
    let mut sql = String::new();
    if let Some(limit) = query.limit {
        sql.push_str(&format!(" LIMIT {limit}"));
    }
    if let Some(offset) = query.offset {
        sql.push_str(&format!(" OFFSET {offset}"));
    }
    sql
}

/// Map a `tokio-postgres` failure to an iron error.
///
/// The server's message and SQLSTATE are what make a failure diagnosable;
/// `Display` for a `DbError` alone is just "db error".
pub(super) fn pg_error(error: tokio_postgres::Error) -> Error {
    match error.as_db_error() {
        Some(db_error) => Error::database(format!(
            "postgres: {} (SQLSTATE {})",
            db_error.message(),
            db_error.code().code()
        )),
        None => Error::database(format!("postgres: {error}")),
    }
}
