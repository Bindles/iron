//! Reading a schema from SQLite, creating and extending tables, and inferring
//! a schema from the first row inserted into an unknown table.

use rusqlite::Connection;
use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::orm::adapter::{Column, ColumnType, TableSchema};

use super::sql::{declared_type, parse_declared, quote_ident, sqlite_error};

pub(super) fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let found: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .map_err(sqlite_error)?;
    Ok(found > 0)
}

pub(super) fn schema_sync(conn: &Connection, table: &str) -> Result<Option<TableSchema>> {
    if !table_exists(conn, table)? {
        return Ok(None);
    }
    let mut statement = conn
        .prepare(&format!("PRAGMA table_info({})", quote_ident(table)))
        .map_err(sqlite_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(5)?,
            ))
        })
        .map_err(sqlite_error)?;

    let mut schema = TableSchema::new(table);
    for row in rows {
        let (name, declared, not_null, primary_key) = row.map_err(sqlite_error)?;
        let (kind, limit) = parse_declared(&declared);
        schema.push(Column {
            name,
            kind,
            // SQLite reports an `INTEGER PRIMARY KEY` as nullable, because it
            // assigns the value itself; the declared schema says otherwise.
            nullable: not_null == 0,
            primary_key: primary_key > 0,
            limit,
        });
    }
    Ok(Some(schema))
}

pub(super) fn create_table_sync(conn: &Connection, schema: &TableSchema) -> Result<()> {
    let mut definitions: Vec<String> = Vec::new();
    for column in &schema.columns {
        if column.primary_key && matches!(column.kind, ColumnType::Integer | ColumnType::BigInt) {
            definitions.push(format!(
                "{} INTEGER PRIMARY KEY AUTOINCREMENT",
                quote_ident(&column.name)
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
        // with a primary key, and this matches what `create_table` emits.
        definitions.push("\"id\" INTEGER PRIMARY KEY AUTOINCREMENT".to_string());
    }
    conn.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS {} ({})",
        quote_ident(&schema.name),
        definitions.join(", ")
    ))
    .map_err(sqlite_error)
}

pub(super) fn ensure_table_sync(conn: &Connection, schema: &TableSchema) -> Result<()> {
    if !table_exists(conn, &schema.name)? {
        return create_table_sync(conn, schema);
    }
    let existing =
        schema_sync(conn, &schema.name)?.unwrap_or_else(|| TableSchema::new(&schema.name));
    for column in &schema.columns {
        if existing.has_column(&column.name) {
            continue;
        }
        if !column.nullable {
            return Err(Error::database(format!(
                "cannot add required column `{}` to the existing table `{}`: SQLite cannot add a \
                 NOT NULL column without a default, so add it as nullable and backfill it",
                column.name, schema.name
            )));
        }
        conn.execute_batch(&format!(
            "ALTER TABLE {} ADD COLUMN {} {}",
            quote_ident(&schema.name),
            quote_ident(&column.name),
            declared_type(column.kind, column.limit)
        ))
        .map_err(sqlite_error)?;
    }
    Ok(())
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
                Json::Number(number) if number.is_i64() || number.is_u64() => ColumnType::Integer,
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
