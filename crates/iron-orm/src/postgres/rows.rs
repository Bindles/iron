//! Row operations: insert, find, update, select, count, delete and restore,
//! each a `$n`-parameter statement run on the adapter's connection.

use serde_json::{Map as JsonMap, Value as Json};
use tokio_postgres::types::ToSql;
use tokio_postgres::Client;

use super::schema::{create_table, infer_schema, schema_of, table_exists};
use super::sql::{self, pg_error, quote_ident, quote_list, Params};
use crate::adapter::{enforce_limits, Query};
use iron_foundation::error::{Error, Result};

fn param_refs(params: &Params) -> Vec<&(dyn ToSql + Sync)> {
    params
        .iter()
        .map(|param| param.as_ref() as &(dyn ToSql + Sync))
        .collect()
}

pub(super) async fn insert(
    client: &Client,
    table: &str,
    row: JsonMap<String, Json>,
) -> Result<JsonMap<String, Json>> {
    let schema = match schema_of(client, table).await? {
        Some(schema) => schema,
        None => {
            // Inserting into a table nobody declared creates it from the
            // first row, which is what the other adapters do.
            let schema = infer_schema(table, &row);
            create_table(client, &schema).await?;
            schema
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
        format!(
            "INSERT INTO {} DEFAULT VALUES RETURNING {}::bigint",
            quote_ident(table),
            quote_ident("id")
        )
    } else {
        let placeholders = (1..=params.len())
            .map(|index| format!("${index}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "INSERT INTO {} ({}) VALUES ({placeholders}) RETURNING {}::bigint",
            quote_ident(table),
            quote_list(&columns),
            quote_ident("id")
        )
    };
    let returned = client
        .query_one(&sql, &param_refs(&params))
        .await
        .map_err(pg_error)?;
    let id: i64 = returned.get(0);

    let mut returned = stored;
    returned.insert("id".to_string(), Json::from(id));
    Ok(returned)
}

pub(super) async fn find(
    client: &Client,
    table: &str,
    id: i64,
) -> Result<Option<JsonMap<String, Json>>> {
    if !table_exists(client, table).await? {
        return Ok(None);
    }
    let Some(schema) = schema_of(client, table).await? else {
        return Ok(None);
    };
    let columns = sql::select_columns(table, &schema, false);
    let sql = format!(
        "SELECT {columns} FROM {} WHERE {} = $1",
        quote_ident(table),
        quote_ident("id")
    );
    let row = client.query_opt(&sql, &[&id]).await.map_err(pg_error)?;
    row.map(|row| super::decode_row(&row, &schema)).transpose()
}

pub(super) async fn update(
    client: &Client,
    table: &str,
    id: i64,
    changes: JsonMap<String, Json>,
) -> Result<JsonMap<String, Json>> {
    let schema = schema_of(client, table)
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
        return match find(client, table, id).await? {
            Some(row) => Ok(row),
            None => Err(Error::database(format!("row {id} does not exist"))),
        };
    }

    params.push(Box::new(id));
    let sql = format!(
        "UPDATE {} SET {} WHERE {} = ${} RETURNING {}",
        quote_ident(table),
        assignments.join(", "),
        quote_ident("id"),
        params.len(),
        sql::select_columns(table, &schema, false)
    );
    let row = client
        .query_opt(&sql, &param_refs(&params))
        .await
        .map_err(pg_error)?;
    match row {
        Some(row) => super::decode_row(&row, &schema),
        None => Err(Error::database(format!("row {id} does not exist"))),
    }
}

/// Update every matching row in one statement.
///
/// The query is rendered by the same `WHERE` builder a read uses, so `IN`,
/// `LIKE`, `and_or_groups` and null handling behave identically. A joined
/// query is refused: `UPDATE ... FROM` would make the argument order of the
/// join columns matter, and `update_all` never sends one.
pub(super) async fn update_where(
    client: &Client,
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
    let schema = schema_of(client, table)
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
    client
        .execute(&sql, &param_refs(&params))
        .await
        .map_err(pg_error)
}

pub(super) async fn select(
    client: &Client,
    table: &str,
    query: &Query,
) -> Result<Vec<JsonMap<String, Json>>> {
    if !table_exists(client, table).await? {
        // Unknown tables are empty rather than an error, which is what the
        // in-memory adapter does and what `Model::all` relies on.
        return Ok(Vec::new());
    }
    let Some(schema) = schema_of(client, table).await? else {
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
    let rows = client
        .query(&sql, &param_refs(&params))
        .await
        .map_err(pg_error)?;
    rows.iter()
        .map(|row| super::decode_row(row, &schema))
        .collect()
}

pub(super) async fn count(client: &Client, table: &str, query: &Query) -> Result<u64> {
    if !table_exists(client, table).await? {
        return Ok(0);
    }
    let Some(schema) = schema_of(client, table).await? else {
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
        "SELECT {count}::bigint FROM {}{}{}",
        quote_ident(table),
        sql::join_clause(table, query),
        wheres
    );
    let row = client
        .query_one(&sql, &param_refs(&params))
        .await
        .map_err(pg_error)?;
    let count: i64 = row.get(0);
    Ok(count.max(0) as u64)
}

pub(super) async fn delete_where(client: &Client, table: &str, query: &Query) -> Result<u64> {
    if !table_exists(client, table).await? {
        return Ok(0);
    }
    if !query.joins.is_empty() {
        return Err(Error::database(
            "delete_all does not accept a joined query: delete the rows a read selects",
        ));
    }
    let schema = schema_of(client, table)
        .await?
        .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;

    let mut params: Params = Vec::new();
    let wheres = sql::query_where_clause(query, None, &schema, &mut params)?;
    let sql = format!("DELETE FROM {}{wheres}", quote_ident(table));
    client
        .execute(&sql, &param_refs(&params))
        .await
        .map_err(pg_error)
}

pub(super) async fn restore_rows(
    client: &Client,
    table: &str,
    rows: Vec<JsonMap<String, Json>>,
) -> Result<()> {
    if !table_exists(client, table).await? {
        return Err(Error::database(format!(
            "cannot restore rows into `{table}`: the table does not exist"
        )));
    }
    let schema = schema_of(client, table)
        .await?
        .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;

    client
        .batch_execute(&format!("DELETE FROM {}", quote_ident(table)))
        .await
        .map_err(pg_error)?;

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
        let placeholders = (1..=params.len())
            .map(|index| format!("${index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "INSERT INTO {} ({}) VALUES ({placeholders})",
            quote_ident(table),
            quote_list(&columns)
        );
        client
            .execute(&sql, &param_refs(&params))
            .await
            .map_err(pg_error)?;
    }

    // Restoring rows writes their ids explicitly, which leaves the sequence
    // behind; move it past the largest id so the next generated id cannot
    // collide with a restored one. An empty table restarts at 1.
    let id = quote_ident("id");
    let sequence_sql = format!(
        "SELECT setval( \
             pg_get_serial_sequence($1, 'id'), \
             GREATEST(COALESCE((SELECT MAX({id}) FROM {table}), 0), 1), \
             (SELECT MAX({id}) FROM {table}) IS NOT NULL \
         ) WHERE pg_get_serial_sequence($1, 'id') IS NOT NULL",
        table = quote_ident(table)
    );
    client
        .query_opt(&sequence_sql, &[&table])
        .await
        .map_err(pg_error)?;
    Ok(())
}
