//! Row operations: insert, find, update, select, count, delete and restore,
//! each a `?`-parameter statement run on a pooled connection.
//!
//! `Conn::exec` prepares a statement once and keeps it in the driver's
//! per-connection LRU cache. Every data statement carries the schema
//! generation in a leading comment, so DDL makes the next execution a new
//! statement instead of reusing a plan that saw the old shape.

use std::sync::Mutex;

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row};
use serde_json::{Map as JsonMap, Value as Json};

use super::schema::{cached_schema, create_table, infer_schema, SchemaCache};
use super::sql::{self, mysql_error, quote_ident, quote_list, Params};
use crate::error::{Error, Result};
use crate::orm::adapter::{enforce_limits, Query};

fn statement(cache: &Mutex<SchemaCache>, sql: String) -> String {
    let generation = cache
        .lock()
        .expect("the MySQL schema cache is not poisoned")
        .generation();
    format!("/* iron schema {generation} */ {sql}")
}

pub(super) async fn insert(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
    row: JsonMap<String, Json>,
) -> Result<JsonMap<String, Json>> {
    let schema = match cached_schema(conn, cache, table).await? {
        Some(schema) => schema,
        None => {
            // Inserting into a table nobody declared creates it from the
            // first row, which is what the other adapters do.
            let schema = infer_schema(table, &row);
            create_table(conn, &schema).await?;
            cache
                .lock()
                .expect("the MySQL schema cache is not poisoned")
                .remember(table, schema.clone());
            std::sync::Arc::new(schema)
        }
    };

    let mut columns: Vec<String> = Vec::new();
    let mut params: Params = Vec::new();
    let mut stored = JsonMap::new();
    for (name, value) in &row {
        if name == "id" {
            continue;
        }
        let kind = schema.column(name).map(|column| column.kind);
        let coerced = match kind {
            Some(kind) => kind.coerce(value.clone())?,
            None => value.clone(),
        };
        stored.insert(name.clone(), coerced.clone());
        columns.push(name.clone());
        sql::push_param(&mut params, &coerced, kind)?;
    }
    enforce_limits(&schema, &stored)?;

    let sql = if columns.is_empty() {
        format!("INSERT INTO {} () VALUES ()", quote_ident(table))
    } else {
        let placeholders = vec!["?"; params.len()].join(", ");
        format!(
            "INSERT INTO {} ({}) VALUES ({placeholders})",
            quote_ident(table),
            quote_list(&columns)
        )
    };
    conn.exec_drop(statement(cache, sql), params)
        .await
        .map_err(mysql_error)?;
    let id = conn.last_insert_id().ok_or_else(|| {
        Error::database(format!("mysql: inserting into `{table}` returned no id"))
    })?;
    let id = i64::try_from(id)
        .map_err(|_| Error::database(format!("mysql: id `{id}` does not fit in an i64")))?;

    let mut returned = stored;
    returned.insert("id".to_string(), Json::from(id));
    Ok(returned)
}

pub(super) async fn find(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
    id: i64,
) -> Result<Option<JsonMap<String, Json>>> {
    let Some(schema) = cached_schema(conn, cache, table).await? else {
        return Ok(None);
    };
    let columns = sql::select_columns(table, &schema, false);
    let sql = format!(
        "SELECT {columns} FROM {} WHERE {} = ?",
        quote_ident(table),
        quote_ident("id")
    );
    let mut rows: Vec<Row> = conn
        .exec(statement(cache, sql), (id,))
        .await
        .map_err(mysql_error)?;
    let Some(mut row) = rows.pop() else {
        return Ok(None);
    };
    super::decode_row(&mut row, &schema).map(Some)
}

pub(super) async fn delete(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
    id: i64,
) -> Result<bool> {
    let sql = format!(
        "DELETE FROM {} WHERE {} = ?",
        quote_ident(table),
        quote_ident("id")
    );
    conn.exec_drop(statement(cache, sql), (id,))
        .await
        .map_err(mysql_error)?;
    Ok(conn.affected_rows() > 0)
}

pub(super) async fn update(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
    id: i64,
    changes: JsonMap<String, Json>,
) -> Result<JsonMap<String, Json>> {
    let schema = cached_schema(conn, cache, table)
        .await?
        .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;

    let mut assignments: Vec<String> = Vec::new();
    let mut params: Params = Vec::new();
    let mut stored = JsonMap::new();
    for (name, value) in &changes {
        if name == "id" {
            continue;
        }
        let kind = schema.column(name).map(|column| column.kind);
        let coerced = match kind {
            Some(kind) => kind.coerce(value.clone())?,
            None => value.clone(),
        };
        stored.insert(name.clone(), coerced.clone());
        let placeholder = sql::push_param(&mut params, &coerced, kind)?;
        assignments.push(format!("{} = {placeholder}", quote_ident(name)));
    }
    enforce_limits(&schema, &stored)?;

    if assignments.is_empty() {
        // Nothing to write: prove the row exists instead of reporting a
        // successful update of no columns.
        return match find(conn, cache, table, id).await? {
            Some(row) => Ok(row),
            None => Err(Error::database(format!("row {id} does not exist"))),
        };
    }

    params.push(mysql_async::Value::from(id));
    let sql = format!(
        "UPDATE {} SET {} WHERE {} = ?",
        quote_ident(table),
        assignments.join(", "),
        quote_ident("id")
    );
    conn.exec_drop(statement(cache, sql), params)
        .await
        .map_err(mysql_error)?;
    // MySQL reports zero affected rows when the new values are the old ones,
    // so a zero is not proof the row is missing; read it back to decide.
    match find(conn, cache, table, id).await? {
        Some(row) => Ok(row),
        None => Err(Error::database(format!("row {id} does not exist"))),
    }
}

/// Update every matching row in one statement.
///
/// The query is rendered by the same `WHERE` builder a read uses, so `IN`,
/// `LIKE`, `and_or_groups` and null handling behave identically. A joined
/// query is refused: MySQL's `UPDATE ... JOIN` would make the argument order
/// of the join columns matter, and `update_all` never sends one.
pub(super) async fn update_where(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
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
    let schema = cached_schema(conn, cache, table)
        .await?
        .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;

    let mut assignments: Vec<String> = Vec::new();
    let mut params: Params = Vec::new();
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
        let placeholder = sql::push_param(&mut params, &coerced, Some(column.kind))?;
        assignments.push(format!("{} = {placeholder}", quote_ident(name)));
    }
    enforce_limits(&schema, &stored)?;
    if assignments.is_empty() {
        return Ok(0);
    }

    let wheres = sql::query_where_clause(query, None, &schema, &mut params)?;
    let sql = format!(
        "UPDATE {} SET {}{wheres}",
        quote_ident(table),
        assignments.join(", ")
    );
    conn.exec_drop(statement(cache, sql), params)
        .await
        .map_err(mysql_error)?;
    Ok(conn.affected_rows())
}

pub(super) async fn select(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
    query: &Query,
) -> Result<Vec<JsonMap<String, Json>>> {
    let Some(schema) = cached_schema(conn, cache, table).await? else {
        // Unknown tables are empty rather than an error, which is what the
        // in-memory adapter does and what `Model::all` relies on.
        return Ok(Vec::new());
    };

    let mut params: Params = Vec::new();
    let qualify = !query.joins.is_empty();
    let wheres = sql::query_where_clause(query, qualify.then_some(table), &schema, &mut params)?;
    let distinct = if query.joins.is_empty() {
        ""
    } else {
        "DISTINCT "
    };
    let columns = sql::select_columns(table, &schema, qualify);
    let sql = format!(
        "SELECT {distinct}{columns} FROM {}{}{}{}{}",
        quote_ident(table),
        sql::join_clause(table, query),
        wheres,
        sql::order_clause_for(qualify.then_some(table), query),
        sql::limit_clause(query)
    );
    let rows: Vec<Row> = conn
        .exec(statement(cache, sql), params)
        .await
        .map_err(mysql_error)?;
    rows.into_iter()
        .map(|mut row| super::decode_row(&mut row, &schema))
        .collect()
}

pub(super) async fn count(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
    query: &Query,
) -> Result<u64> {
    let Some(schema) = cached_schema(conn, cache, table).await? else {
        return Ok(0);
    };

    let mut params: Params = Vec::new();
    let qualify = !query.joins.is_empty();
    let wheres = sql::query_where_clause(query, qualify.then_some(table), &schema, &mut params)?;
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
        "SELECT {count} AS n FROM {}{}{}",
        quote_ident(table),
        sql::join_clause(table, query),
        wheres
    );
    let mut rows: Vec<Row> = conn
        .exec(statement(cache, sql), params)
        .await
        .map_err(mysql_error)?;
    let row = rows
        .pop()
        .ok_or_else(|| Error::database("mysql: COUNT returned no row"))?;
    let count: i64 = row
        .get("n")
        .ok_or_else(|| Error::database("mysql: COUNT returned no number"))?;
    Ok(count.max(0) as u64)
}

pub(super) async fn delete_where(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
    query: &Query,
) -> Result<u64> {
    if !query.joins.is_empty() {
        return Err(Error::database(
            "delete_all does not accept a joined query: delete the rows a read selects",
        ));
    }
    let Some(schema) = cached_schema(conn, cache, table).await? else {
        return Ok(0);
    };

    let mut params: Params = Vec::new();
    let wheres = sql::query_where_clause(query, None, &schema, &mut params)?;
    let sql = format!("DELETE FROM {}{wheres}", quote_ident(table));
    conn.exec_drop(statement(cache, sql), params)
        .await
        .map_err(mysql_error)?;
    Ok(conn.affected_rows())
}

pub(super) async fn restore_rows(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
    rows: Vec<JsonMap<String, Json>>,
) -> Result<()> {
    let schema = cached_schema(conn, cache, table)
        .await?
        .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;

    conn.query_drop(statement(
        cache,
        format!("DELETE FROM {}", quote_ident(table)),
    ))
    .await
    .map_err(mysql_error)?;

    for row in rows {
        let columns: Vec<String> = row.keys().cloned().collect();
        if columns.is_empty() {
            continue;
        }
        let mut params: Params = Vec::new();
        for (name, value) in &row {
            let kind = schema.column(name).map(|column| column.kind);
            let coerced = match kind {
                Some(kind) => kind.coerce(value.clone())?,
                None => value.clone(),
            };
            sql::push_param(&mut params, &coerced, kind)?;
        }
        let placeholders = vec!["?"; params.len()].join(", ");
        let sql = format!(
            "INSERT INTO {} ({}) VALUES ({placeholders})",
            quote_ident(table),
            quote_list(&columns)
        );
        conn.exec_drop(statement(cache, sql), params)
            .await
            .map_err(mysql_error)?;
    }

    // Restoring rows writes their ids explicitly, which leaves AUTO_INCREMENT
    // behind; move it past the largest id so the next generated id cannot
    // collide with a restored one. An empty table restarts at 1.
    if schema.has_column("id") {
        let mut rows: Vec<Row> = conn
            .query(statement(
                cache,
                format!(
                    "SELECT MAX({}) AS max_id FROM {}",
                    quote_ident("id"),
                    quote_ident(table)
                ),
            ))
            .await
            .map_err(mysql_error)?;
        let max: Option<i64> = rows
            .pop()
            .and_then(|row| row.get::<Option<i64>, _>("max_id"))
            .flatten();
        let next = max.map_or(1, |max| max.saturating_add(1));
        conn.query_drop(format!(
            "ALTER TABLE {} AUTO_INCREMENT = {next}",
            quote_ident(table)
        ))
        .await
        .map_err(mysql_error)?;
    }
    Ok(())
}
