//! Row operations: insert, find, update, select, count, delete and restore,
//! each a synchronous statement run on the blocking pool by the adapter.

use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection};
use serde_json::{Map as JsonMap, Value as Json};

use crate::adapter::{enforce_limits, Query, TableSchema};
use iron_foundation::error::{Error, Result};

use super::schema::{create_table_sync, infer_schema, schema_sync, table_exists};
use super::sql::{
    bind, join_clause, limit_clause, order_clause_for, query_where_clause, quote_ident, quote_list,
    sqlite_error, value_from,
};

fn row_from_sql(
    columns: &[String],
    values: &[SqlValue],
    schema: Option<&TableSchema>,
) -> JsonMap<String, Json> {
    let mut row = JsonMap::new();
    for (name, value) in columns.iter().zip(values) {
        let kind = schema
            .and_then(|schema| schema.column(name))
            .map(|column| column.kind);
        row.insert(name.clone(), value_from(value, kind));
    }
    row
}

pub(super) fn insert_sync(
    conn: &Connection,
    table: &str,
    row: JsonMap<String, Json>,
) -> Result<JsonMap<String, Json>> {
    let schema = match schema_sync(conn, table)? {
        Some(schema) => schema,
        None => {
            // Inserting into a table nobody declared creates it from the first
            // row, which is what the in-memory adapter does.
            let schema = infer_schema(table, &row);
            create_table_sync(conn, &schema)?;
            schema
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
) -> Result<Option<JsonMap<String, Json>>> {
    if !table_exists(conn, table)? {
        return Ok(None);
    }
    let mut statement = conn
        .prepare(&format!(
            "SELECT * FROM {} WHERE {} = ?1",
            quote_ident(table),
            quote_ident("id")
        ))
        .map_err(sqlite_error)?;
    let columns: Vec<String> = statement
        .column_names()
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    let schema = schema_sync(conn, table)?;
    let mut rows = statement
        .query_map([id], |row| {
            (0..columns.len())
                .map(|index| row.get::<_, SqlValue>(index))
                .collect::<rusqlite::Result<Vec<SqlValue>>>()
        })
        .map_err(sqlite_error)?;

    match rows.next() {
        None => Ok(None),
        Some(values) => {
            let values = values.map_err(sqlite_error)?;
            Ok(Some(row_from_sql(&columns, &values, schema.as_ref())))
        }
    }
}

pub(super) fn update_sync(
    conn: &Connection,
    table: &str,
    id: i64,
    changes: JsonMap<String, Json>,
) -> Result<JsonMap<String, Json>> {
    let schema = schema_sync(conn, table)?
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
        return match find_sync(conn, table, id)? {
            Some(row) => Ok(row),
            None => Err(Error::database(format!("row {id} does not exist"))),
        };
    }

    values.push(SqlValue::Integer(id));
    let sql = format!(
        "UPDATE {} SET {} WHERE {} = ?",
        quote_ident(table),
        assignments.join(", "),
        quote_ident("id")
    );
    let updated = conn
        .execute(&sql, params_from_iter(values))
        .map_err(sqlite_error)?;
    if updated == 0 {
        return Err(Error::database(format!("row {id} does not exist")));
    }
    find_sync(conn, table, id)?
        .ok_or_else(|| Error::database(format!("row {id} disappeared during the update")))
}

pub(super) fn update_where_sync(
    conn: &Connection,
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
    let schema = schema_sync(conn, table)?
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
) -> Result<Vec<JsonMap<String, Json>>> {
    if !table_exists(conn, table)? {
        // Unknown tables are empty rather than an error, which is what the
        // in-memory adapter does and what `Model::all` relies on.
        return Ok(Vec::new());
    }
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
    let mut statement = conn.prepare(&sql).map_err(sqlite_error)?;
    let columns: Vec<String> = statement
        .column_names()
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    let schema = schema_sync(conn, table)?;
    let rows = statement
        .query_map(params_from_iter(values), |row| {
            (0..columns.len())
                .map(|index| row.get::<_, SqlValue>(index))
                .collect::<rusqlite::Result<Vec<SqlValue>>>()
        })
        .map_err(sqlite_error)?;

    let mut out = Vec::new();
    for row in rows {
        let values = row.map_err(sqlite_error)?;
        out.push(row_from_sql(&columns, &values, schema.as_ref()));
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
