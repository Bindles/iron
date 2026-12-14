//! Row operations: insert, find, update, select, count, delete and restore.
//! Each is a synchronous statement; the adapter runs file-backed statements
//! on the blocking pool and private in-memory statements inline.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection};
use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::orm::adapter::{enforce_limits, Aggregate, ColumnType, Query, TableSchema};
use crate::orm::Model;

use super::super::model::run_load_hooks;

use super::schema::{create_table_sync, infer_schema, table_exists, SchemaCache};
use super::sql::{
    bind, join_clause, limit_clause, order_clause_for, query_where_clause, quote_ident, quote_list,
    sqlite_error, value_from,
};

/// The columns a multi-row write must share: one statement cannot invent a
/// value for a row that leaves a column out, so a mixed shape is refused
/// instead of silently filling it with `NULL`.
fn uniform_columns(rows: &[JsonMap<String, Json>]) -> Result<Vec<String>> {
    let columns: Vec<String> = rows[0].keys().cloned().collect();
    for row in rows {
        if row.len() != columns.len() || !columns.iter().all(|column| row.contains_key(column)) {
            return Err(Error::database(
                "a multi-row write needs the same columns in every row",
            ));
        }
    }
    Ok(columns)
}

/// Coerce one row's values to the declared column types, keeping `columns`'s
/// order so every row contributes the same number of bound parameters.
fn stored_values(
    schema: &TableSchema,
    columns: &[String],
    row: &JsonMap<String, Json>,
) -> Result<Vec<SqlValue>> {
    let mut stored = JsonMap::new();
    let mut values = Vec::with_capacity(columns.len());
    for name in columns {
        let value = row
            .get(name)
            .ok_or_else(|| Error::database(format!("a row is missing `{name}`")))?;
        let coerced = match schema.column(name) {
            Some(column) => column.kind.coerce(value.clone())?,
            None => value.clone(),
        };
        stored.insert(name.clone(), coerced.clone());
        values.push(bind(&coerced));
    }
    enforce_limits(schema, &stored)?;
    Ok(values)
}

/// Run a multi-statement write as one unit.
///
/// A savepoint works both inside an existing transaction and on its own, so a
/// later chunk that fails leaves no earlier chunk behind. Without it a
/// 1,000-row write is several statements, and half of them could survive.
fn in_savepoint<T>(conn: &Connection, work: impl FnOnce() -> Result<T>) -> Result<T> {
    static NEXT_SAVEPOINT: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "iron_bulk_{}",
        NEXT_SAVEPOINT.fetch_add(1, Ordering::Relaxed)
    );
    conn.execute_batch(&format!("SAVEPOINT {name}"))
        .map_err(sqlite_error)?;
    match work() {
        Ok(value) => {
            conn.execute_batch(&format!("RELEASE SAVEPOINT {name}"))
                .map_err(sqlite_error)?;
            Ok(value)
        }
        Err(error) => {
            let _ = conn.execute_batch(&format!(
                "ROLLBACK TO SAVEPOINT {name}; RELEASE SAVEPOINT {name}"
            ));
            Err(error)
        }
    }
}

pub(super) fn insert_many_sync(
    conn: &Connection,
    table: &str,
    rows: Vec<JsonMap<String, Json>>,
    cache: &mut SchemaCache,
) -> Result<u64> {
    if rows.is_empty() {
        return Ok(0);
    }
    let columns = uniform_columns(&rows)?;
    let schema = match cache.schema(conn, table)? {
        Some(schema) => schema,
        None => {
            let schema = infer_schema(table, &rows[0]);
            create_table_sync(conn, &schema)?;
            conn.flush_prepared_statement_cache();
            cache.remember(table, schema.clone());
            Arc::new(schema)
        }
    };

    let mut values: Vec<SqlValue> = Vec::with_capacity(rows.len() * columns.len());
    for row in &rows {
        values.extend(stored_values(&schema, &columns, row)?);
    }

    // Stay under SQLite's parameter limit with room for older builds. A row
    // wider than that still works: it is a chunk of one.
    let width = columns.len().max(1);
    let per_statement = (900 / width).max(1);
    in_savepoint(conn, || {
        let mut written = 0u64;
        for chunk in values.chunks(per_statement * width) {
            let row_count = chunk.len() / width;
            let tuple = format!("({})", vec!["?"; width].join(", "));
            let values_sql = vec![tuple; row_count].join(", ");
            let sql = format!(
                "INSERT INTO {} ({}) VALUES {values_sql}",
                quote_ident(table),
                quote_list(&columns)
            );
            conn.execute(&sql, params_from_iter(chunk.iter().cloned()))
                .map_err(sqlite_error)?;
            written += row_count as u64;
        }
        Ok(written)
    })
}

pub(super) fn upsert_many_sync(
    conn: &Connection,
    table: &str,
    rows: Vec<JsonMap<String, Json>>,
    cache: &mut SchemaCache,
) -> Result<u64> {
    if rows.is_empty() {
        return Ok(0);
    }
    let columns = uniform_columns(&rows)?;
    if !columns.iter().any(|column| column == "id") {
        return Err(Error::database(
            "upsert_all needs an `id` in every row: that is the conflict target",
        ));
    }
    let schema = cache
        .schema(conn, table)?
        .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;

    let mut values: Vec<SqlValue> = Vec::with_capacity(rows.len() * columns.len());
    for row in &rows {
        values.extend(stored_values(&schema, &columns, row)?);
    }

    let updates: Vec<String> = columns
        .iter()
        .filter(|column| column.as_str() != "id")
        .map(|column| format!("{0} = excluded.{0}", quote_ident(column)))
        .collect();
    let conflict = if updates.is_empty() {
        "ON CONFLICT(\"id\") DO NOTHING".to_string()
    } else {
        format!("ON CONFLICT(\"id\") DO UPDATE SET {}", updates.join(", "))
    };

    let width = columns.len().max(1);
    let per_statement = (900 / width).max(1);
    in_savepoint(conn, || {
        let mut written = 0u64;
        for chunk in values.chunks(per_statement * width) {
            let row_count = chunk.len() / width;
            let tuple = format!("({})", vec!["?"; width].join(", "));
            let values_sql = vec![tuple; row_count].join(", ");
            let sql = format!(
                "INSERT INTO {} ({}) VALUES {values_sql} {conflict}",
                quote_ident(table),
                quote_list(&columns)
            );
            conn.execute(&sql, params_from_iter(chunk.iter().cloned()))
                .map_err(sqlite_error)?;
            written += row_count as u64;
        }
        Ok(written)
    })
}

pub(super) fn project_sync(
    conn: &Connection,
    table: &str,
    query: &Query,
    columns: &[String],
    distinct: bool,
    cache: &mut SchemaCache,
) -> Result<Vec<Vec<Json>>> {
    let Some(schema) = cache.schema(conn, table)? else {
        return Ok(Vec::new());
    };
    let (wheres, values) = query_where_clause(query, (!query.joins.is_empty()).then_some(table))?;
    let prefix = if query.joins.is_empty() {
        String::new()
    } else {
        format!("{}.", quote_ident(table))
    };
    let projection = columns
        .iter()
        .map(|column| format!("{prefix}{}", quote_ident(column)))
        .collect::<Vec<_>>()
        .join(", ");
    let distinct = if distinct { "DISTINCT " } else { "" };
    let sql = format!(
        "SELECT {distinct}{projection} FROM {}{}{}{}{}",
        quote_ident(table),
        join_clause(table, query),
        wheres,
        order_clause_for(
            if query.joins.is_empty() {
                None
            } else {
                Some(table)
            },
            query
        ),
        limit_clause(query)
    );
    let mut statement = conn.prepare_cached(&sql).map_err(sqlite_error)?;
    let rows = statement
        .query_map(params_from_iter(values), |row| {
            let mut out = Vec::with_capacity(columns.len());
            for (index, name) in columns.iter().enumerate() {
                let value: SqlValue = row.get(index)?;
                let kind = schema.column(name).map(|column| column.kind);
                out.push(value_from(&value, kind));
            }
            Ok(out)
        })
        .map_err(sqlite_error)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(sqlite_error)?);
    }
    Ok(out)
}

pub(super) fn aggregate_sync(
    conn: &Connection,
    table: &str,
    query: &Query,
    column: &str,
    function: Aggregate,
    cache: &mut SchemaCache,
) -> Result<Option<Json>> {
    if !table_exists(conn, table)? {
        return Ok(None);
    }
    let Some(schema) = cache.schema(conn, table)? else {
        return Ok(None);
    };
    let kind = schema
        .column(column)
        .ok_or_else(|| Error::database(format!("unknown column `{column}` on `{table}`")))?
        .kind;
    // SUM and AVG need numbers. MIN and MAX work for text, dates and any
    // other comparable declared type, as SQLite's own functions do.
    if matches!(function, Aggregate::Sum | Aggregate::Average)
        && !matches!(
            kind,
            ColumnType::Integer | ColumnType::BigInt | ColumnType::Float
        )
    {
        return Err(Error::database(format!(
            "column `{column}` on `{table}` is not numeric"
        )));
    }

    let (wheres, values) = query_where_clause(query, (!query.joins.is_empty()).then_some(table))?;
    let column_sql = if query.joins.is_empty() {
        quote_ident(column)
    } else {
        format!("{}.{}", quote_ident(table), quote_ident(column))
    };
    let function_sql = match function {
        Aggregate::Sum => "SUM",
        Aggregate::Average => "AVG",
        Aggregate::Minimum => "MIN",
        Aggregate::Maximum => "MAX",
    };

    // A limit or offset decides which rows are aggregated, so the aggregate
    // runs over that selected set. The order is part of that selection: with
    // no order, a limit would pick an arbitrary row.
    let sql = if query.limit.is_some() || query.offset.is_some() {
        let inner = format!(
            "SELECT {column_sql} FROM {}{}{}{}{}",
            quote_ident(table),
            join_clause(table, query),
            wheres,
            order_clause_for(
                if query.joins.is_empty() {
                    None
                } else {
                    Some(table)
                },
                query
            ),
            limit_clause(query)
        );
        format!(
            "SELECT {function_sql}({}) FROM ({inner})",
            quote_ident(column)
        )
    } else {
        format!(
            "SELECT {function_sql}({column_sql}) FROM {}{}{}",
            quote_ident(table),
            join_clause(table, query),
            wheres
        )
    };

    use rusqlite::OptionalExtension as _;
    let value: Option<SqlValue> = conn
        .query_row(&sql, params_from_iter(values), |row| row.get(0))
        .optional()
        .map_err(sqlite_error)?
        .flatten();
    Ok(value.map(|value| value_from(&value, Some(kind))))
}

pub(super) fn count_distinct_sync(
    conn: &Connection,
    table: &str,
    query: &Query,
    column: Option<&str>,
) -> Result<u64> {
    if !table_exists(conn, table)? {
        return Ok(0);
    }
    let (wheres, values) = query_where_clause(query, (!query.joins.is_empty()).then_some(table))?;
    let target = match column {
        Some(column) => format!("{}.{}", quote_ident(table), quote_ident(column)),
        None => format!("{}.{}", quote_ident(table), quote_ident("id")),
    };
    let sql = format!(
        "SELECT COUNT(DISTINCT {target}) FROM {}{}{}",
        quote_ident(table),
        join_clause(table, query),
        wheres
    );
    let count: i64 = conn
        .query_row(&sql, params_from_iter(values), |row| row.get(0))
        .map_err(sqlite_error)?;
    Ok(count.max(0) as u64)
}

/// Build the JSON row directly from SQLite, without an intermediate value
/// vector. A find used to allocate one `Vec<SqlValue>` and then walk it again.
pub(super) fn row_from_sql(
    row: &rusqlite::Row<'_>,
    schema: &TableSchema,
) -> rusqlite::Result<JsonMap<String, Json>> {
    let mut object = JsonMap::with_capacity(schema.columns.len());
    for (index, column) in schema.columns.iter().enumerate() {
        let value: SqlValue = row.get(index)?;
        object.insert(column.name.clone(), value_from(&value, Some(column.kind)));
    }
    Ok(object)
}

pub(super) fn insert_sync(
    conn: &Connection,
    table: &str,
    row: JsonMap<String, Json>,
    cache: &mut SchemaCache,
) -> Result<JsonMap<String, Json>> {
    let schema = match cache.schema(conn, table)? {
        Some(schema) => schema,
        None => {
            // Inserting into a table nobody declared creates it from the first
            // row, which is what the in-memory adapter does.
            let schema = infer_schema(table, &row);
            create_table_sync(conn, &schema)?;
            conn.flush_prepared_statement_cache();
            cache.remember(table, schema.clone());
            std::sync::Arc::new(schema)
        }
    };

    let mut columns: Vec<String> = Vec::new();
    let mut values: Vec<SqlValue> = Vec::new();
    let mut stored = JsonMap::new();
    for (name, value) in &row {
        if name == "id" {
            continue;
        }
        let coerced = match schema.column(name) {
            Some(column) => column.kind.coerce(value.clone())?,
            None => value.clone(),
        };
        stored.insert(name.clone(), coerced.clone());
        columns.push(name.clone());
        values.push(bind(&coerced));
    }
    enforce_limits(&schema, &stored)?;

    let sql = if columns.is_empty() {
        format!("INSERT INTO {} DEFAULT VALUES", quote_ident(table))
    } else {
        let placeholders = vec!["?"; columns.len()].join(", ");
        format!(
            "INSERT INTO {} ({}) VALUES ({placeholders})",
            quote_ident(table),
            quote_list(&columns)
        )
    };
    conn.execute(&sql, params_from_iter(values))
        .map_err(sqlite_error)?;
    let id = conn.last_insert_rowid();

    let mut returned = stored;
    returned.insert("id".to_string(), Json::from(id));
    Ok(returned)
}

pub(super) fn find_sync(
    conn: &Connection,
    table: &str,
    id: i64,
    cache: &mut SchemaCache,
) -> Result<Option<JsonMap<String, Json>>> {
    let Some((schema, sql)) = cache.find_plan(conn, table)? else {
        return Ok(None);
    };
    use rusqlite::OptionalExtension as _;

    let mut statement = conn.prepare_cached(&sql).map_err(sqlite_error)?;
    statement
        .query_row([id], |row| row_from_sql(row, &schema))
        .optional()
        .map_err(sqlite_error)
}

pub(super) fn update_sync(
    conn: &Connection,
    table: &str,
    id: i64,
    changes: JsonMap<String, Json>,
    cache: &mut SchemaCache,
) -> Result<JsonMap<String, Json>> {
    let (schema, sql, values) = update_plan(conn, table, id, changes, cache, true)?;
    if sql.is_empty() {
        // Nothing to write: prove the row exists instead of reporting a
        // successful update of no columns.
        return match find_sync(conn, table, id, cache)? {
            Some(row) => Ok(row),
            None => Err(Error::database(format!("row {id} does not exist"))),
        };
    }

    use rusqlite::OptionalExtension as _;
    // The updated row comes back from the same statement, so an update does
    // not prepare and run a second `SELECT` for the row it just wrote. The
    // statement is cached: a whole-row save reuses one shape, while a tracked
    // or direct write creates one shape per column set.
    let mut statement = conn.prepare_cached(&sql).map_err(sqlite_error)?;
    statement
        .query_row(params_from_iter(values), |row| row_from_sql(row, &schema))
        .optional()
        .map_err(sqlite_error)?
        .ok_or_else(|| Error::database(format!("row {id} does not exist")))
}

pub(super) fn update_discarding_row_sync(
    conn: &Connection,
    table: &str,
    id: i64,
    changes: JsonMap<String, Json>,
    cache: &mut SchemaCache,
) -> Result<()> {
    let (_, sql, values) = update_plan(conn, table, id, changes, cache, false)?;
    if sql.is_empty() {
        return match find_sync(conn, table, id, cache)? {
            Some(_) => Ok(()),
            None => Err(Error::database(format!("row {id} does not exist"))),
        };
    }
    let updated = conn
        .prepare_cached(&sql)
        .map_err(sqlite_error)?
        .execute(params_from_iter(values))
        .map_err(sqlite_error)?;
    if updated == 0 {
        return Err(Error::database(format!("row {id} does not exist")));
    }
    Ok(())
}

/// Build one prepared-update shape. `save` and a caller that needs the stored
/// row share every validation, coercion and assignment here; only the final
/// statement differs (`RETURNING *` or not).
fn update_plan(
    conn: &Connection,
    table: &str,
    id: i64,
    changes: JsonMap<String, Json>,
    cache: &mut SchemaCache,
    returning: bool,
) -> Result<(Arc<TableSchema>, String, Vec<SqlValue>)> {
    let schema = cache
        .schema(conn, table)?
        .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;

    let mut assignments: Vec<String> = Vec::new();
    let mut values: Vec<SqlValue> = Vec::new();
    let mut stored = JsonMap::new();
    for (name, value) in &changes {
        if name == "id" {
            continue;
        }
        let coerced = match schema.column(name) {
            Some(column) => column.kind.coerce(value.clone())?,
            None => value.clone(),
        };
        stored.insert(name.clone(), coerced.clone());
        assignments.push(format!("{} = ?", quote_ident(name)));
        values.push(bind(&coerced));
    }
    enforce_limits(&schema, &stored)?;

    if assignments.is_empty() {
        return Ok((schema, String::new(), values));
    }
    values.push(SqlValue::Integer(id));
    let sql = format!(
        "UPDATE {} SET {} WHERE {} = ?{}",
        quote_ident(table),
        assignments.join(", "),
        quote_ident("id"),
        if returning { " RETURNING *" } else { "" }
    );
    Ok((schema, sql, values))
}

pub(super) fn update_where_sync(
    conn: &Connection,
    table: &str,
    query: &Query,
    changes: JsonMap<String, Json>,
    cache: &mut SchemaCache,
) -> Result<u64> {
    if changes.is_empty() {
        return Ok(0);
    }
    if !query.joins.is_empty() {
        return Err(Error::database(
            "update_where does not accept a joined query: update the rows a read selects",
        ));
    }
    let schema = cache
        .schema(conn, table)?
        .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;

    let mut assignments: Vec<String> = Vec::new();
    let mut values: Vec<SqlValue> = Vec::new();
    let mut stored = JsonMap::new();
    for (name, value) in &changes {
        if name == "id" {
            continue;
        }
        let column = schema
            .column(name)
            .ok_or_else(|| Error::database(format!("unknown column `{name}` on `{table}`")))?;
        let coerced = column.kind.coerce(value.clone())?;
        stored.insert(name.clone(), coerced.clone());
        assignments.push(format!("{} = ?", quote_ident(name)));
        values.push(bind(&coerced));
    }
    enforce_limits(&schema, &stored)?;
    if assignments.is_empty() {
        return Ok(0);
    }

    let (wheres, mut where_values) = query_where_clause(query, None)?;
    values.append(&mut where_values);
    let sql = format!(
        "UPDATE {} SET {}{}",
        quote_ident(table),
        assignments.join(", "),
        wheres
    );
    let updated = conn
        .execute(&sql, params_from_iter(values))
        .map_err(sqlite_error)?;
    Ok(updated as u64)
}

/// The SQL and bound values for a row select.
fn select_plan(table: &str, query: &Query) -> Result<(String, Vec<SqlValue>)> {
    let (wheres, values) = query_where_clause(query, (!query.joins.is_empty()).then_some(table))?;
    let distinct = if query.joins.is_empty() {
        ""
    } else {
        "DISTINCT "
    };
    let sql = format!(
        "SELECT {distinct}{}.* FROM {}{}{}{}{}",
        quote_ident(table),
        quote_ident(table),
        join_clause(table, query),
        wheres,
        order_clause_for(
            if query.joins.is_empty() {
                None
            } else {
                Some(table)
            },
            query
        ),
        limit_clause(query)
    );
    Ok((sql, values))
}

pub(super) fn select_sync(
    conn: &Connection,
    table: &str,
    query: &Query,
    cache: &mut SchemaCache,
) -> Result<Vec<JsonMap<String, Json>>> {
    let Some(schema) = cache.schema(conn, table)? else {
        // Unknown tables are empty rather than an error, which is what the
        // in-memory adapter does and what `Model::all` relies on.
        return Ok(Vec::new());
    };
    let (sql, values) = select_plan(table, query)?;
    let mut statement = conn.prepare_cached(&sql).map_err(sqlite_error)?;
    let rows = statement
        .query_map(params_from_iter(values), |row| row_from_sql(row, &schema))
        .map_err(sqlite_error)?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(sqlite_error)?);
    }
    Ok(out)
}

/// Find one row through the model's SQLite decoder. A model that keeps the
/// default decoder still builds the JSON object; a typed override skips it.
pub(super) fn find_typed_sync<M: Model>(
    conn: &Connection,
    table: &str,
    id: i64,
    cache: &mut SchemaCache,
) -> Result<Option<M>> {
    let Some((schema, sql)) = cache.find_plan(conn, table)? else {
        return Ok(None);
    };
    let mut statement = conn.prepare_cached(&sql).map_err(sqlite_error)?;
    let mut rows = statement.query([id]).map_err(sqlite_error)?;
    let Some(row) = rows.next().map_err(sqlite_error)? else {
        return Ok(None);
    };
    let mut model = M::from_sql_row(row, &schema)?;
    run_load_hooks(&mut model)?;
    Ok(Some(model))
}

/// Select rows through the model's SQLite decoder. A model that keeps the
/// default decoder still builds the JSON object; a typed override skips it.
pub(super) fn select_typed_sync<M: Model>(
    conn: &Connection,
    table: &str,
    query: &Query,
    cache: &mut SchemaCache,
) -> Result<Vec<M>> {
    let Some(schema) = cache.schema(conn, table)? else {
        return Ok(Vec::new());
    };
    let (sql, values) = select_plan(table, query)?;
    let mut statement = conn.prepare_cached(&sql).map_err(sqlite_error)?;
    let mut rows = statement
        .query(params_from_iter(values))
        .map_err(sqlite_error)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(sqlite_error)? {
        let mut model = M::from_sql_row(row, &schema)?;
        run_load_hooks(&mut model)?;
        out.push(model);
    }
    Ok(out)
}

pub(super) fn count_sync(conn: &Connection, table: &str, query: &Query) -> Result<u64> {
    if !table_exists(conn, table)? {
        return Ok(0);
    }
    let (wheres, values) = query_where_clause(query, (!query.joins.is_empty()).then_some(table))?;
    let count = if query.joins.is_empty() {
        "COUNT(*)".to_string()
    } else {
        format!(
            "COUNT(DISTINCT {}.{})",
            quote_ident(table),
            quote_ident("id")
        )
    };
    let sql = format!(
        "SELECT {count} FROM {}{}{}",
        quote_ident(table),
        join_clause(table, query),
        wheres
    );
    let count: i64 = conn
        .query_row(&sql, params_from_iter(values), |row| row.get(0))
        .map_err(sqlite_error)?;
    Ok(count.max(0) as u64)
}

pub(super) fn delete_where_sync(conn: &Connection, table: &str, query: &Query) -> Result<u64> {
    if !table_exists(conn, table)? {
        return Ok(0);
    }
    if !query.joins.is_empty() {
        return Err(Error::database(
            "delete_all does not accept a joined query: delete the rows a read selects",
        ));
    }
    let (wheres, values) = query_where_clause(query, None)?;
    let sql = format!("DELETE FROM {}{}", quote_ident(table), wheres);
    let deleted = conn
        .execute(&sql, params_from_iter(values))
        .map_err(sqlite_error)?;
    Ok(deleted as u64)
}

pub(super) fn restore_rows_sync(
    conn: &Connection,
    table: &str,
    rows: Vec<JsonMap<String, Json>>,
) -> Result<()> {
    if !table_exists(conn, table)? {
        return Err(Error::database(format!(
            "cannot restore rows into `{table}`: the table does not exist"
        )));
    }
    conn.execute(&format!("DELETE FROM {}", quote_ident(table)), [])
        .map_err(sqlite_error)?;

    for row in rows {
        let columns: Vec<String> = row.keys().cloned().collect();
        let values: Vec<SqlValue> = row.values().map(bind).collect();
        let placeholders = vec!["?"; columns.len()].join(", ");
        let sql = format!(
            "INSERT INTO {} ({}) VALUES ({placeholders})",
            quote_ident(table),
            quote_list(&columns)
        );
        conn.execute(&sql, params_from_iter(values))
            .map_err(sqlite_error)?;
    }
    Ok(())
}
