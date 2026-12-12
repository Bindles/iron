//! Row operations: insert, find, update, select, count, delete and restore.
//! Each is a synchronous statement; the adapter runs file-backed statements
//! on the blocking pool and private in-memory statements inline.

use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection};
use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::orm::adapter::{enforce_limits, Query, TableSchema};

use super::schema::{create_table_sync, infer_schema, table_exists, SchemaCache};
use super::sql::{
    bind, join_clause, limit_clause, order_clause_for, query_where_clause, quote_ident, quote_list,
    sqlite_error, value_from,
};

/// Build the JSON row directly from SQLite, without an intermediate value
/// vector. A find used to allocate one `Vec<SqlValue>` and then walk it again.
fn row_from_sql(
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
        // Nothing to write: prove the row exists instead of reporting a
        // successful update of no columns.
        return match find_sync(conn, table, id, cache)? {
            Some(row) => Ok(row),
            None => Err(Error::database(format!("row {id} does not exist"))),
        };
    }

    values.push(SqlValue::Integer(id));
    let sql = format!(
        "UPDATE {} SET {} WHERE {} = ? RETURNING *",
        quote_ident(table),
        assignments.join(", "),
        quote_ident("id")
    );
    use rusqlite::OptionalExtension as _;
    // The updated row comes back from the same statement, so an update no
    // longer prepares and runs a second `SELECT` for the row it just wrote.
    conn.query_row(&sql, params_from_iter(values), |row| {
        row_from_sql(row, &schema)
    })
    .optional()
    .map_err(sqlite_error)?
    .ok_or_else(|| Error::database(format!("row {id} does not exist")))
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
