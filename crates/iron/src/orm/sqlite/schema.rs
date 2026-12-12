//! Reading a schema from SQLite, creating and extending tables, and inferring
//! a schema from the first row inserted into an unknown table.

use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::Connection;
use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::orm::adapter::{Column, ColumnType, Index, TableSchema};

use super::sql::{declared_type, parse_declared, quote_ident, sqlite_error};

/// One connection's memo of table schemas.
///
/// Every row operation used to ask SQLite whether the table existed and then
/// read `PRAGMA table_info`; a find paid that twice. The cache is cleared by
/// every adapter DDL path (`ensure_table`, `drop_table`) and by an inferred
/// `CREATE TABLE`. For a file database it also checks SQLite's
/// `schema_version` before a hit, so DDL from another connection to the same
/// file clears the memo and the prepared statements instead of leaving a stale
/// column list behind. A private in-memory database skips that query.
#[derive(Debug)]
struct TablePlan {
    schema: Arc<TableSchema>,
    /// Built on the first find; owned by the same entry as the schema, so
    /// there is one invalidation point and one hash lookup.
    find_sql: Option<Arc<str>>,
}

#[derive(Debug)]
pub(super) struct SchemaCache {
    tables: HashMap<String, Option<TablePlan>>,
    version: Option<i64>,
    /// In-memory databases are private to this adapter, so no other
    /// connection can change their schema. Their DDL paths clear the cache
    /// directly, and skipping `PRAGMA schema_version` saves a statement on
    /// every row operation.
    verify_version: bool,
}

impl Default for SchemaCache {
    fn default() -> Self {
        SchemaCache {
            tables: HashMap::new(),
            version: None,
            // Fail safe: a cache that does not know its database is private
            // keeps checking the version.
            verify_version: true,
        }
    }
}

impl SchemaCache {
    pub(super) fn set_verify_version(&mut self, verify: bool) {
        self.verify_version = verify;
    }

    pub(super) fn clear(&mut self) {
        self.tables.clear();
    }

    pub(super) fn schema(
        &mut self,
        conn: &Connection,
        table: &str,
    ) -> Result<Option<Arc<TableSchema>>> {
        if self.verify_version {
            let version = {
                let mut statement = conn
                    .prepare_cached("PRAGMA schema_version")
                    .map_err(sqlite_error)?;
                statement
                    .query_row([], |row| row.get::<_, i64>(0))
                    .map_err(sqlite_error)?
            };
            if self.version != Some(version) {
                self.version = Some(version);
                self.tables.clear();
                // A cached `SELECT *` can hold the old column list. Drop the
                // statements with the schema so SQLite compiles them again.
                conn.flush_prepared_statement_cache();
            }
        }
        if let Some(cached) = self.tables.get(table) {
            return Ok(cached.as_ref().map(|plan| plan.schema.clone()));
        }
        let schema = schema_sync(conn, table)?.map(Arc::new);
        self.tables.insert(
            table.to_string(),
            schema.clone().map(|schema| TablePlan {
                schema,
                find_sql: None,
            }),
        );
        Ok(schema)
    }

    /// The schema and the fixed find SQL for `table`.
    ///
    /// The SQL string is built once per schema generation instead of on
    /// every read. The schema is shared by pointer, so a read does not clone
    /// its column list.
    pub(super) fn find_plan(
        &mut self,
        conn: &Connection,
        table: &str,
    ) -> Result<Option<(Arc<TableSchema>, Arc<str>)>> {
        let Some(schema) = self.schema(conn, table)? else {
            return Ok(None);
        };
        let plan = self
            .tables
            .get_mut(table)
            .and_then(Option::as_mut)
            .expect("schema() inserted the plan");
        let sql = if let Some(sql) = &plan.find_sql {
            sql.clone()
        } else {
            let sql: Arc<str> = format!(
                "SELECT * FROM {} WHERE {} = ?1",
                quote_ident(table),
                quote_ident("id")
            )
            .into();
            plan.find_sql = Some(sql.clone());
            sql
        };
        Ok(Some((schema, sql)))
    }

    pub(super) fn remember(&mut self, table: &str, schema: TableSchema) {
        self.tables.insert(
            table.to_string(),
            Some(TablePlan {
                schema: Arc::new(schema),
                find_sql: None,
            }),
        );
    }
}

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
        .prepare_cached(&format!("PRAGMA table_info({})", quote_ident(table)))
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

/// Create a real SQLite index, checking the table and columns first so the
/// error names the problem rather than SQLite's message.
pub(super) fn create_index_sync(conn: &Connection, table: &str, index: &Index) -> Result<()> {
    if !table_exists(conn, table)? {
        return Err(Error::database(format!(
            "cannot index `{table}`: the table does not exist"
        )));
    }
    if index.columns.is_empty() {
        return Err(Error::database("an index needs at least one column"));
    }
    let schema = schema_sync(conn, table)?;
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
    if let Some(existing) = indexes_sync(conn, table)?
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
    conn.execute_batch(&format!(
        "CREATE {unique}INDEX {} ON {} ({columns})",
        quote_ident(&index.name),
        quote_ident(table)
    ))
    .map_err(sqlite_error)
}

/// Drop an index, checking first so the error names the problem rather than
/// SQLite's message.
pub(super) fn drop_index_sync(conn: &Connection, table: &str, name: &str) -> Result<()> {
    if !table_exists(conn, table)? {
        return Err(Error::database(format!(
            "cannot drop index `{name}`: `{table}` does not exist"
        )));
    }
    if !indexes_sync(conn, table)?
        .iter()
        .any(|index| index.name == name)
    {
        return Err(Error::database(format!(
            "cannot drop index `{name}`: it does not exist on `{table}`"
        )));
    }
    conn.execute_batch(&format!("DROP INDEX {}", quote_ident(name)))
        .map_err(sqlite_error)
}

/// The indexes created with `CREATE INDEX` on a table.
///
/// SQLite's own auto-indexes (a primary key, a `UNIQUE` column constraint)
/// are left out: they were not declared through `add_index`, so they are not
/// part of the schema this adapter reports.
pub(super) fn indexes_sync(conn: &Connection, table: &str) -> Result<Vec<Index>> {
    if !table_exists(conn, table)? {
        return Ok(Vec::new());
    }
    let mut statement = conn
        .prepare_cached(&format!("PRAGMA index_list({})", quote_ident(table)))
        .map_err(sqlite_error)?;
    let listed = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(sqlite_error)?;

    let mut indexes = Vec::new();
    for entry in listed {
        let (name, unique, origin) = entry.map_err(sqlite_error)?;
        if origin != "c" {
            continue;
        }
        let mut info = conn
            .prepare_cached(&format!("PRAGMA index_info({})", quote_ident(&name)))
            .map_err(sqlite_error)?;
        let column_rows = info
            .query_map([], |row| row.get::<_, String>(2))
            .map_err(sqlite_error)?;
        let mut columns = Vec::new();
        for column in column_rows {
            columns.push(column.map_err(sqlite_error)?);
        }
        indexes.push(Index {
            name,
            columns,
            unique: unique != 0,
        });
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
