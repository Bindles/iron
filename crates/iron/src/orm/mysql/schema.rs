//! Reading the schema from MySQL, creating and extending tables, and index
//! bookkeeping.
//!
//! MySQL is the catalogue: a column's declared type comes from
//! `information_schema.columns`, its primary key from `COLUMN_KEY`, and its
//! indexes from `information_schema.statistics`. The adapter stores nothing of
//! its own about a table, so two processes pointed at the same database agree
//! about its shape. Only the connection's current database is visible.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row};
use serde_json::{Map as JsonMap, Value as Json};

use super::sql::{declared_type, mysql_error, quote_ident};
use crate::error::{Error, Result};
use crate::orm::adapter::{Column, ColumnType, Index, TableSchema};

/// One adapter's memo of table schemas.
///
/// A point read used to ask `information_schema.tables` and then run the
/// five-way `information_schema.columns` query. On a local MariaDB server
/// that schema query takes about 0.4 s, so the cache removes most of the
/// point-read latency. Every adapter DDL path clears it.
#[derive(Debug, Default)]
pub(super) struct SchemaCache {
    tables: HashMap<String, Option<Arc<TableSchema>>>,
    generation: u64,
}

impl SchemaCache {
    pub(super) fn clear(&mut self) {
        self.tables.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn remember(&mut self, table: &str, schema: TableSchema) {
        self.tables
            .insert(table.to_string(), Some(Arc::new(schema)));
    }

    fn get(&self, table: &str) -> Option<Option<Arc<TableSchema>>> {
        self.tables.get(table).cloned()
    }

    fn insert(&mut self, table: &str, schema: Option<Arc<TableSchema>>) {
        self.tables.insert(table.to_string(), schema);
    }
}

/// One table's schema, read from the catalogue at most once per generation.
pub(super) async fn cached_schema(
    conn: &mut Conn,
    cache: &Mutex<SchemaCache>,
    table: &str,
) -> Result<Option<Arc<TableSchema>>> {
    if let Some(cached) = cache
        .lock()
        .expect("the MySQL schema cache is not poisoned")
        .get(table)
    {
        return Ok(cached);
    }

    let schema = schema_of(conn, table).await?.map(Arc::new);
    cache
        .lock()
        .expect("the MySQL schema cache is not poisoned")
        .insert(table, schema.clone());
    Ok(schema)
}

/// Whether a table exists in the current database.
pub(super) async fn table_exists(conn: &mut Conn, table: &str) -> Result<bool> {
    let rows: Vec<Row> = conn
        .exec(
            "SELECT 1 FROM information_schema.tables \
             WHERE table_schema = DATABASE() AND table_name = ?",
            (table,),
        )
        .await
        .map_err(mysql_error)?;
    Ok(!rows.is_empty())
}

/// The table's declared shape, read back from MySQL.
pub(super) async fn schema_of(conn: &mut Conn, table: &str) -> Result<Option<TableSchema>> {
    let mut rows: Vec<Row> = conn
        .exec(
            "SELECT c.column_name, c.data_type, c.column_type, c.is_nullable, \
                    c.column_key, c.character_maximum_length, \
                    EXISTS ( \
                        SELECT 1 FROM information_schema.table_constraints tc \
                        JOIN information_schema.check_constraints cc \
                          ON tc.constraint_schema = cc.constraint_schema \
                         AND tc.constraint_name = cc.constraint_name \
                        WHERE tc.table_schema = c.table_schema \
                          AND tc.table_name = c.table_name \
                          AND tc.constraint_type = 'CHECK' \
                          AND cc.constraint_name = c.column_name \
                          AND cc.check_clause LIKE 'json_valid(%' \
                    ) AS is_json \
             FROM information_schema.columns c \
             WHERE c.table_schema = DATABASE() AND c.table_name = ? \
             ORDER BY c.ordinal_position",
            (table,),
        )
        .await
        .map_err(mysql_error)?;

    if rows.is_empty() {
        return Ok(None);
    }

    let mut schema = TableSchema::new(table);
    for row in &mut rows {
        let name: String = row
            .take("column_name")
            .ok_or_else(|| Error::database("mysql: a column has no name"))?;
        let data_type: String = row
            .take("data_type")
            .ok_or_else(|| Error::database("mysql: a column has no type"))?;
        let column_type: String = row
            .take("column_type")
            .ok_or_else(|| Error::database("mysql: a column has no type"))?;
        let nullable: String = row
            .take("is_nullable")
            .ok_or_else(|| Error::database("mysql: a column has no nullability"))?;
        let primary_key: String = row
            .take("column_key")
            .ok_or_else(|| Error::database("mysql: a column has no key flag"))?;
        let limit: Option<i64> = row
            .take::<Option<i64>, _>("character_maximum_length")
            .flatten();
        let is_json: i64 = row
            .take("is_json")
            .ok_or_else(|| Error::database("mysql: a column has no JSON flag"))?;
        let (kind, limit) = kind_from(&data_type, &column_type, is_json != 0, limit);
        schema.push(Column {
            name,
            kind,
            nullable: nullable == "YES",
            primary_key: primary_key == "PRI",
            limit,
        });
    }
    Ok(Some(schema))
}

/// The `ColumnType` a MySQL type corresponds to.
///
/// MariaDB reports `JSON` as `longtext` plus a `json_valid` check constraint,
/// which is what the `is_json` flag detects; MySQL 8 reports a native `json`
/// type. A `datetime`/`timestamp` column is mapped to
/// [`ColumnType::Timestamp`] and read as text (see `select_columns`).
fn kind_from(
    data_type: &str,
    column_type: &str,
    is_json: bool,
    limit: Option<i64>,
) -> (ColumnType, Option<usize>) {
    if is_json || data_type == "json" {
        return (ColumnType::Json, None);
    }
    let kind = match data_type {
        "tinyint" if column_type.starts_with("tinyint(1)") => ColumnType::Boolean,
        "tinyint" | "smallint" | "mediumint" | "int" | "integer" => ColumnType::Integer,
        "bigint" => ColumnType::BigInt,
        "float" | "double" | "decimal" | "numeric" | "real" => ColumnType::Float,
        "datetime" | "timestamp" | "date" => ColumnType::Timestamp,
        _ => ColumnType::Text,
    };
    let limit = if matches!(data_type, "varchar" | "char") {
        limit.and_then(|limit| usize::try_from(limit).ok())
    } else {
        None
    };
    (kind, limit)
}

/// Create a table from a declared schema.
pub(super) async fn create_table(conn: &mut Conn, schema: &TableSchema) -> Result<()> {
    let mut definitions: Vec<String> = Vec::new();
    for column in &schema.columns {
        if column.primary_key && matches!(column.kind, ColumnType::Integer | ColumnType::BigInt) {
            // A generated key: MySQL assigns it, and an explicit id written by
            // `restore_rows` is still accepted.
            definitions.push(format!(
                "{} {} NOT NULL AUTO_INCREMENT PRIMARY KEY",
                quote_ident(&column.name),
                declared_type(column.kind, column.limit)
            ));
        } else {
            let mut definition = format!(
                "{} {}",
                quote_ident(&column.name),
                declared_type(column.kind, column.limit)
            );
            if !column.nullable {
                definition.push_str(" NOT NULL");
            }
            definitions.push(definition);
        }
    }
    if definitions.is_empty() {
        // A table with no columns is not valid SQL; every real table starts
        // with a primary key, as `create_table` emits.
        definitions.push(format!(
            "{} BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY",
            quote_ident("id")
        ));
    }
    conn.query_drop(format!(
        "CREATE TABLE IF NOT EXISTS {} ({}) \
         ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci",
        quote_ident(&schema.name),
        definitions.join(", ")
    ))
    .await
    .map_err(mysql_error)
}

/// Create a table, or add any column it is missing.
pub(super) async fn ensure_table(conn: &mut Conn, schema: &TableSchema) -> Result<()> {
    if !table_exists(conn, &schema.name).await? {
        return create_table(conn, schema).await;
    }
    let existing = schema_of(conn, &schema.name)
        .await?
        .unwrap_or_else(|| TableSchema::new(&schema.name));
    for column in &schema.columns {
        if existing.has_column(&column.name) {
            continue;
        }
        if !column.nullable {
            return Err(Error::database(format!(
                "cannot add required column `{}` to the existing table `{}`: MySQL cannot add a \
                 NOT NULL column without a default, so add it as nullable and backfill it",
                column.name, schema.name
            )));
        }
        conn.query_drop(format!(
            "ALTER TABLE {} ADD COLUMN {} {}",
            quote_ident(&schema.name),
            quote_ident(&column.name),
            declared_type(column.kind, column.limit)
        ))
        .await
        .map_err(mysql_error)?;
    }
    Ok(())
}

/// Every table in the current database, in a stable order.
pub(super) async fn tables(conn: &mut Conn) -> Result<Vec<String>> {
    let rows: Vec<Row> = conn
        .query(
            "SELECT table_name FROM information_schema.tables \
             WHERE table_schema = DATABASE() AND table_type = 'BASE TABLE' \
             ORDER BY table_name",
        )
        .await
        .map_err(mysql_error)?;
    Ok(rows
        .into_iter()
        .filter_map(|mut row| row.take::<String, _>("table_name"))
        .collect())
}

/// Create an index, checking the table and columns first so the error names
/// the problem rather than MySQL's message.
pub(super) async fn create_index(conn: &mut Conn, table: &str, index: &Index) -> Result<()> {
    if !table_exists(conn, table).await? {
        return Err(Error::database(format!(
            "cannot index `{table}`: the table does not exist"
        )));
    }
    if index.columns.is_empty() {
        return Err(Error::database("an index needs at least one column"));
    }
    let schema = schema_of(conn, table).await?;
    for column in &index.columns {
        if !schema
            .as_ref()
            .is_some_and(|schema| schema.has_column(column))
        {
            return Err(Error::database(format!(
                "cannot index `{column}`: `{table}` has no such column"
            )));
        }
    }
    if let Some(existing) = indexes(conn, table)
        .await?
        .into_iter()
        .find(|existing| existing.name == index.name)
    {
        return if existing == *index {
            Ok(())
        } else {
            Err(Error::database(format!(
                "index `{}` already exists with a different definition",
                index.name
            )))
        };
    }

    let unique = if index.unique { "UNIQUE " } else { "" };
    let columns = index
        .columns
        .iter()
        .map(|column| quote_ident(column))
        .collect::<Vec<_>>()
        .join(", ");
    conn.query_drop(format!(
        "CREATE {unique}INDEX {} ON {} ({columns})",
        quote_ident(&index.name),
        quote_ident(table)
    ))
    .await
    .map_err(mysql_error)
}

/// Drop an index, checking first so the error names the problem rather than
/// MySQL's message.
pub(super) async fn drop_index(conn: &mut Conn, table: &str, name: &str) -> Result<()> {
    if !table_exists(conn, table).await? {
        return Err(Error::database(format!(
            "cannot drop index `{name}`: `{table}` does not exist"
        )));
    }
    if !indexes(conn, table)
        .await?
        .iter()
        .any(|index| index.name == name)
    {
        return Err(Error::database(format!(
            "cannot drop index `{name}`: it does not exist on `{table}`"
        )));
    }
    conn.query_drop(format!(
        "ALTER TABLE {} DROP INDEX {}",
        quote_ident(table),
        quote_ident(name)
    ))
    .await
    .map_err(mysql_error)
}

/// The indexes created with `CREATE INDEX` on a table.
///
/// A primary-key index is left out: it was not declared through `add_index`,
/// so it is not part of the schema this adapter reports. The rows are grouped
/// in index-name order, with each index's columns in `SEQ_IN_INDEX` order.
pub(super) async fn indexes(conn: &mut Conn, table: &str) -> Result<Vec<Index>> {
    if !table_exists(conn, table).await? {
        return Ok(Vec::new());
    }
    let mut rows: Vec<Row> = conn
        .exec(
            "SELECT index_name, non_unique, column_name \
             FROM information_schema.statistics \
             WHERE table_schema = DATABASE() AND table_name = ? \
               AND index_name <> 'PRIMARY' \
             ORDER BY index_name, seq_in_index",
            (table,),
        )
        .await
        .map_err(mysql_error)?;

    let mut indexes: Vec<Index> = Vec::new();
    for row in &mut rows {
        let name: String = row
            .take("index_name")
            .ok_or_else(|| Error::database("mysql: an index has no name"))?;
        let non_unique: i64 = row
            .take("non_unique")
            .ok_or_else(|| Error::database("mysql: an index has no uniqueness flag"))?;
        let column: String = row
            .take("column_name")
            .ok_or_else(|| Error::database("mysql: an index has no column"))?;
        match indexes.iter_mut().find(|index| index.name == name) {
            Some(index) => index.columns.push(column),
            None => indexes.push(Index {
                name,
                unique: non_unique == 0,
                columns: vec![column],
            }),
        }
    }
    Ok(indexes)
}

/// Infer a schema from a row, the way the in-memory adapter does.
pub(super) fn infer_schema(table: &str, row: &JsonMap<String, Json>) -> TableSchema {
    let mut schema = TableSchema::new(table);
    schema.push(Column {
        name: "id".to_string(),
        kind: ColumnType::BigInt,
        nullable: false,
        primary_key: true,
        limit: None,
    });
    for (name, value) in row {
        if name == "id" {
            continue;
        }
        schema.push(Column {
            name: name.clone(),
            kind: match value {
                Json::Bool(_) => ColumnType::Boolean,
                // MySQL's `BIGINT` is 64-bit, so the network adapter infers
                // `BIGINT` rather than narrowing the value.
                Json::Number(number) if number.is_i64() || number.is_u64() => ColumnType::BigInt,
                Json::Number(_) => ColumnType::Float,
                Json::String(_) => ColumnType::Text,
                Json::Null => ColumnType::Text,
                _ => ColumnType::Json,
            },
            nullable: true,
            primary_key: false,
            limit: None,
        });
    }
    schema
}
