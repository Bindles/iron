//! Reading the schema from PostgreSQL, creating and extending tables, and
//! index bookkeeping.
//!
//! PostgreSQL is the catalogue: a column's declared type comes from
//! `information_schema.columns`, its primary key from
//! `information_schema.table_constraints`, and its indexes from
//! `pg_index`. The adapter stores nothing of its own about a table, so two
//! processes pointed at the same database agree about its shape.
//!
//! The rows still come from the catalogue, but they are remembered per
//! adapter. A point read asks the cache first, so after warm-up it sends one
//! data statement instead of a table-exists query and a schema query as well.
//! Every adapter DDL path clears the cache; `PostgresAdapter::refresh_schema`
//! clears it after external DDL.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use deadpool_postgres::ClientWrapper;
use serde_json::{Map as JsonMap, Value as Json};

use super::sql::{declared_type, pg_error, quote_ident};
use crate::error::{Error, Result};
use crate::orm::adapter::{Column, ColumnType, Index, TableSchema};

/// One adapter's memo of table schemas.
///
/// A cached `None` means the catalogue said the table was absent. The entry is
/// cleared by every DDL path, so a table created through this adapter is seen
/// immediately.
#[derive(Debug, Default)]
pub(super) struct SchemaCache {
    tables: HashMap<String, Option<Arc<TableSchema>>>,
}

impl SchemaCache {
    pub(super) fn clear(&mut self) {
        self.tables.clear();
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
    client: &ClientWrapper,
    cache: &Mutex<SchemaCache>,
    table: &str,
) -> Result<Option<Arc<TableSchema>>> {
    if let Some(cached) = cache
        .lock()
        .expect("the PostgreSQL schema cache is not poisoned")
        .get(table)
    {
        return Ok(cached);
    }

    let schema = schema_of(client, table).await?.map(Arc::new);
    cache
        .lock()
        .expect("the PostgreSQL schema cache is not poisoned")
        .insert(table, schema.clone());
    Ok(schema)
}

/// Whether a table exists in the schema this adapter uses.
pub(super) async fn table_exists(client: &ClientWrapper, table: &str) -> Result<bool> {
    let row = client
        .query_opt(
            "SELECT 1 FROM information_schema.tables \
             WHERE table_schema = 'public' AND table_name = $1",
            &[&table],
        )
        .await
        .map_err(pg_error)?;
    Ok(row.is_some())
}

/// The table's declared shape, read back from PostgreSQL.
pub(super) async fn schema_of(client: &ClientWrapper, table: &str) -> Result<Option<TableSchema>> {
    let rows = client
        .query(
            "SELECT c.column_name, c.data_type, c.is_nullable, \
                    c.character_maximum_length, \
                    EXISTS ( \
                        SELECT 1 FROM information_schema.table_constraints tc \
                        JOIN information_schema.key_column_usage kcu \
                          ON tc.constraint_name = kcu.constraint_name \
                         AND tc.table_schema = kcu.table_schema \
                        WHERE tc.constraint_type = 'PRIMARY KEY' \
                          AND tc.table_schema = c.table_schema \
                          AND tc.table_name = c.table_name \
                          AND kcu.column_name = c.column_name \
                    ) AS is_primary \
             FROM information_schema.columns c \
             WHERE c.table_schema = 'public' AND c.table_name = $1 \
             ORDER BY c.ordinal_position",
            &[&table],
        )
        .await
        .map_err(pg_error)?;

    if rows.is_empty() {
        return Ok(None);
    }

    let mut schema = TableSchema::new(table);
    for row in rows {
        let name: String = row.get(0);
        let data_type: String = row.get(1);
        let nullable: String = row.get(2);
        let limit: Option<i32> = row.get(3);
        let primary_key: bool = row.get(4);
        let (kind, limit) = kind_from(&data_type, limit);
        schema.push(Column {
            name,
            kind,
            nullable: nullable == "YES",
            primary_key,
            limit,
        });
    }
    Ok(Some(schema))
}

/// The `ColumnType` a PostgreSQL `data_type` corresponds to.
///
/// A `timestamp` column is mapped to [`ColumnType::Timestamp`]; its value is
/// read as text (see `select_columns`) because iron does not depend on a
/// calendar type. The columns this adapter creates itself never use a
/// `timestamp` type, so an application's own timestamp column is the only
/// way to see this mapping.
fn kind_from(data_type: &str, limit: Option<i32>) -> (ColumnType, Option<usize>) {
    let kind = match data_type {
        "integer" => ColumnType::Integer,
        "bigint" => ColumnType::BigInt,
        "boolean" => ColumnType::Boolean,
        "double precision" | "real" | "numeric" => ColumnType::Float,
        "json" | "jsonb" => ColumnType::Json,
        "timestamp with time zone" | "timestamp without time zone" | "date" => {
            ColumnType::Timestamp
        }
        _ => ColumnType::Text,
    };
    let limit = if kind == ColumnType::Text {
        limit.and_then(|limit| usize::try_from(limit).ok())
    } else {
        None
    };
    (kind, limit)
}

/// Create a table from a declared schema.
pub(super) async fn create_table(client: &ClientWrapper, schema: &TableSchema) -> Result<()> {
    let mut definitions: Vec<String> = Vec::new();
    for column in &schema.columns {
        if column.primary_key && matches!(column.kind, ColumnType::Integer | ColumnType::BigInt) {
            // A generated key: PostgreSQL assigns it, and an explicit id
            // written by `restore_rows` is still accepted.
            let serial = if column.kind == ColumnType::BigInt {
                "BIGSERIAL"
            } else {
                "SERIAL"
            };
            definitions.push(format!(
                "{} {serial} PRIMARY KEY",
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
        // with a primary key, as `create_table` emits.
        definitions.push(format!("{} BIGSERIAL PRIMARY KEY", quote_ident("id")));
    }
    client
        .batch_execute(&format!(
            "CREATE TABLE IF NOT EXISTS {} ({})",
            quote_ident(&schema.name),
            definitions.join(", ")
        ))
        .await
        .map_err(pg_error)
}

/// Create a table, or add any column it is missing.
pub(super) async fn ensure_table(client: &ClientWrapper, schema: &TableSchema) -> Result<()> {
    if !table_exists(client, &schema.name).await? {
        return create_table(client, schema).await;
    }
    let existing = schema_of(client, &schema.name)
        .await?
        .unwrap_or_else(|| TableSchema::new(&schema.name));
    for column in &schema.columns {
        if existing.has_column(&column.name) {
            continue;
        }
        if !column.nullable {
            return Err(Error::database(format!(
                "cannot add required column `{}` to the existing table `{}`: PostgreSQL cannot \
                 add a NOT NULL column without a default, so add it as nullable and backfill it",
                column.name, schema.name
            )));
        }
        client
            .batch_execute(&format!(
                "ALTER TABLE {} ADD COLUMN {} {}",
                quote_ident(&schema.name),
                quote_ident(&column.name),
                declared_type(column.kind, column.limit)
            ))
            .await
            .map_err(pg_error)?;
    }
    Ok(())
}

/// Every table in the schema this adapter uses, in a stable order.
pub(super) async fn tables(client: &ClientWrapper) -> Result<Vec<String>> {
    let rows = client
        .query(
            "SELECT tablename FROM pg_tables WHERE schemaname = 'public' ORDER BY tablename",
            &[],
        )
        .await
        .map_err(pg_error)?;
    Ok(rows.iter().map(|row| row.get::<_, String>(0)).collect())
}

/// Create an index, checking the table and columns first so the error names
/// the problem rather than PostgreSQL's message.
pub(super) async fn create_index(client: &ClientWrapper, table: &str, index: &Index) -> Result<()> {
    if !table_exists(client, table).await? {
        return Err(Error::database(format!(
            "cannot index `{table}`: the table does not exist"
        )));
    }
    if index.columns.is_empty() {
        return Err(Error::database("an index needs at least one column"));
    }
    let schema = schema_of(client, table).await?;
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
    if let Some(existing) = indexes(client, table)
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
    client
        .batch_execute(&format!(
            "CREATE {unique}INDEX {} ON {} ({columns})",
            quote_ident(&index.name),
            quote_ident(table)
        ))
        .await
        .map_err(pg_error)
}

/// Drop an index, checking first so the error names the problem rather than
/// PostgreSQL's message.
pub(super) async fn drop_index(client: &ClientWrapper, table: &str, name: &str) -> Result<()> {
    if !table_exists(client, table).await? {
        return Err(Error::database(format!(
            "cannot drop index `{name}`: `{table}` does not exist"
        )));
    }
    if !indexes(client, table)
        .await?
        .iter()
        .any(|index| index.name == name)
    {
        return Err(Error::database(format!(
            "cannot drop index `{name}`: it does not exist on `{table}`"
        )));
    }
    client
        .batch_execute(&format!("DROP INDEX {}", quote_ident(name)))
        .await
        .map_err(pg_error)
}

/// The indexes created with `CREATE INDEX` on a table.
///
/// A primary-key index is left out: it was not declared through `add_index`,
/// so it is not part of the schema this adapter reports. Creation order is
/// `pg_index.indexrelid` order, which is the order PostgreSQL assigned.
pub(super) async fn indexes(client: &ClientWrapper, table: &str) -> Result<Vec<Index>> {
    if !table_exists(client, table).await? {
        return Ok(Vec::new());
    }
    let rows = client
        .query(
            "SELECT i.relname AS index_name, ix.indisunique AS is_unique, \
                    array_agg(a.attname::text ORDER BY k.ord) AS columns \
             FROM pg_class t \
             JOIN pg_index ix ON t.oid = ix.indrelid \
             JOIN pg_class i ON i.oid = ix.indexrelid \
             JOIN LATERAL unnest(ix.indkey) WITH ORDINALITY AS k(attnum, ord) ON true \
             JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum \
             WHERE t.relname = $1 AND t.relkind = 'r' \
               AND t.relnamespace = 'public'::regnamespace \
               AND NOT ix.indisprimary \
             GROUP BY i.oid, i.relname, ix.indisunique \
             ORDER BY i.oid",
            &[&table],
        )
        .await
        .map_err(pg_error)?;

    Ok(rows
        .iter()
        .map(|row| Index {
            name: row.get(0),
            unique: row.get(1),
            columns: row.get(2),
        })
        .collect())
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
                // SQLite's inferred `INTEGER` is 64-bit, so the network
                // adapter infers `BIGINT` rather than narrowing the value.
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
