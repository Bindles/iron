//! In-memory storage.
//!
//! Rows live in `BTreeMap`s keyed by primary key, with declared schemas kept
//! alongside. Queries are evaluated in Rust, so behaviour is identical on every
//! platform and tests never touch the filesystem.

use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{
    apply_query, enforce_limits, row_matches, Adapter, Column, ColumnType, Query, TableSchema,
};
use crate::error::{Error, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Table {
    pub schema: TableSchema,
    pub rows: BTreeMap<i64, JsonMap<String, Json>>,
    pub next_id: i64,
}

impl Table {
    fn new(schema: TableSchema) -> Table {
        Table {
            schema,
            rows: BTreeMap::new(),
            next_id: 1,
        }
    }
}

/// Every table, guarded by one mutex so a multi-statement operation is atomic.
pub type Store = BTreeMap<String, Table>;

/// An in-memory [`Adapter`].
#[derive(Debug)]
pub struct MemoryAdapter {
    store: Mutex<Store>,
}

impl MemoryAdapter {
    pub fn new() -> MemoryAdapter {
        MemoryAdapter {
            store: Mutex::new(BTreeMap::new()),
        }
    }

    /// Build from an existing store, used by the file adapter.
    pub(crate) fn from_store(store: Store) -> MemoryAdapter {
        MemoryAdapter {
            store: Mutex::new(store),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A snapshot of all data, for persistence.
    pub(crate) fn snapshot(&self) -> Store {
        self.lock().clone()
    }

    /// Number of rows in a table (tests).
    pub fn row_count(&self, table: &str) -> usize {
        self.lock()
            .get(table)
            .map(|table| table.rows.len())
            .unwrap_or(0)
    }

    /// Ensure a table exists, inferring a schema from a row when it does not.
    fn table_for_insert<'a>(
        store: &'a mut Store,
        table: &str,
        row: &JsonMap<String, Json>,
    ) -> &'a mut Table {
        store.entry(table.to_string()).or_insert_with(|| {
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
                    kind: infer_type(value),
                    nullable: true,
                    primary_key: false,
                    limit: None,
                });
            }
            Table::new(schema)
        })
    }
}

fn infer_type(value: &Json) -> ColumnType {
    match value {
        Json::Bool(_) => ColumnType::Boolean,
        Json::Number(number) => {
            if number.is_i64() || number.is_u64() {
                ColumnType::Integer
            } else {
                ColumnType::Float
            }
        }
        Json::String(_) => ColumnType::Text,
        Json::Null => ColumnType::Text,
        _ => ColumnType::Json,
    }
}

impl Default for MemoryAdapter {
    fn default() -> Self {
        MemoryAdapter::new()
    }
}

#[async_trait]
impl Adapter for MemoryAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        let mut store = self.lock();
        match store.get_mut(&schema.name) {
            Some(table) => table.schema.merge(schema),
            None => {
                store.insert(schema.name.clone(), Table::new(schema.clone()));
            }
        }
        Ok(())
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let mut store = self.lock();
        let table = MemoryAdapter::table_for_insert(&mut store, table, &row);
        let id = table.next_id;
        table.next_id += 1;

        let mut stored = row;
        stored.insert("id".to_string(), Json::from(id));

        // Reject values that contradict a declared column type or length.
        for column in &table.schema.columns {
            if let Some(value) = stored.get(&column.name) {
                let coerced = column.kind.coerce(value.clone())?;
                stored.insert(column.name.clone(), coerced);
            }
        }
        enforce_limits(&table.schema, &stored)?;

        table.rows.insert(id, stored.clone());
        Ok(stored)
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let mut store = self.lock();
        let table = store
            .get_mut(table)
            .ok_or_else(|| Error::database(format!("table `{table}` does not exist")))?;
        let row = table
            .rows
            .get_mut(&id)
            .ok_or_else(|| Error::database(format!("row {id} does not exist")))?;
        for (key, value) in changes {
            if key == "id" {
                continue;
            }
            if let Some(column) = table.schema.column(&key) {
                row.insert(key, column.kind.coerce(value)?);
            } else {
                row.insert(key, value);
            }
        }
        enforce_limits(&table.schema, row)?;
        Ok(row.clone())
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        let mut store = self.lock();
        Ok(store
            .get_mut(table)
            .map(|table| table.rows.remove(&id).is_some())
            .unwrap_or(false))
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        let store = self.lock();
        Ok(store
            .get(table)
            .and_then(|table| table.rows.get(&id).cloned()))
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        let store = self.lock();
        let Some(stored) = store.get(table) else {
            return Ok(Vec::new());
        };
        let mut rows: Vec<JsonMap<String, Json>> = stored
            .rows
            .values()
            .filter(|row| row_matches(row, &query.wheres))
            .cloned()
            .collect();
        apply_query(&mut rows, query);
        Ok(rows)
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        let store = self.lock();
        let Some(stored) = store.get(table) else {
            return Ok(0);
        };
        Ok(stored
            .rows
            .values()
            .filter(|row| row_matches(row, &query.wheres))
            .count() as u64)
    }

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        let mut store = self.lock();
        let Some(stored) = store.get_mut(table) else {
            return Ok(0);
        };
        let doomed: Vec<i64> = stored
            .rows
            .iter()
            .filter(|(_, row)| row_matches(row, &query.wheres))
            .map(|(id, _)| *id)
            .collect();
        for id in &doomed {
            stored.rows.remove(id);
        }
        Ok(doomed.len() as u64)
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        let mut store = self.lock();
        let stored = store.get_mut(table).ok_or_else(|| {
            Error::database(format!(
                "cannot restore rows into `{table}`: the table does not exist"
            ))
        })?;
        stored.rows.clear();
        let mut next_id = 1;
        for row in rows {
            let id = row
                .get("id")
                .and_then(|value| value.as_i64())
                .ok_or_else(|| {
                    Error::database(format!("a restored `{table}` row has no integer `id`"))
                })?;
            next_id = next_id.max(id + 1);
            stored.rows.insert(id, row);
        }
        // Ids assigned before the snapshot are handed out again after a
        // rollback, which is what makes the restore exact.
        stored.next_id = next_id;
        Ok(())
    }

    async fn drop_table(&self, table: &str) -> Result<()> {
        self.lock().remove(table);
        Ok(())
    }

    async fn tables(&self) -> Result<Vec<String>> {
        Ok(self.lock().keys().cloned().collect())
    }

    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        Ok(self.lock().get(table).map(|table| table.schema.clone()))
    }

    fn describe(&self) -> String {
        "memory".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orm::adapter::{Direction, Order, Where, WhereOp};
    use serde_json::json;

    fn row(pairs: &[(&str, Json)]) -> JsonMap<String, Json> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect()
    }

    #[tokio::test]
    async fn inserts_assigns_ids_and_finds() {
        let adapter = MemoryAdapter::new();
        let stored = adapter
            .insert("posts", row(&[("title", json!("Hello"))]))
            .await
            .unwrap();
        assert_eq!(stored.get("id"), Some(&json!(1)));

        let second = adapter
            .insert("posts", row(&[("title", json!("Second"))]))
            .await
            .unwrap();
        assert_eq!(second.get("id"), Some(&json!(2)));

        let found = adapter.find("posts", 1).await.unwrap().unwrap();
        assert_eq!(found.get("title"), Some(&json!("Hello")));
        assert!(adapter.find("posts", 99).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn update_merges_changes() {
        let adapter = MemoryAdapter::new();
        adapter
            .insert("posts", row(&[("title", json!("a")), ("body", json!("b"))]))
            .await
            .unwrap();
        let updated = adapter
            .update("posts", 1, row(&[("title", json!("c"))]))
            .await
            .unwrap();
        assert_eq!(updated.get("title"), Some(&json!("c")));
        assert_eq!(updated.get("body"), Some(&json!("b")));
        assert!(adapter
            .update("posts", 42, row(&[("title", json!("x"))]))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn selects_with_filters_ordering_and_paging() {
        let adapter = MemoryAdapter::new();
        for (title, views) in [("a", 3), ("b", 1), ("c", 2)] {
            adapter
                .insert(
                    "posts",
                    row(&[("title", json!(title)), ("views", json!(views))]),
                )
                .await
                .unwrap();
        }
        let query = Query {
            orders: vec![Order {
                column: "views".to_string(),
                direction: Direction::Desc,
            }],
            limit: Some(2),
            ..Query::new()
        };
        let rows = adapter.select("posts", &query).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("title"), Some(&json!("a")));
        assert_eq!(rows[1].get("title"), Some(&json!("c")));

        let filtered = Query {
            wheres: vec![Where::new("views", WhereOp::Gte, json!(2))],
            ..Query::new()
        };
        assert_eq!(adapter.count("posts", &filtered).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn deletes() {
        let adapter = MemoryAdapter::new();
        adapter
            .insert("posts", row(&[("title", json!("a"))]))
            .await
            .unwrap();
        adapter
            .insert("posts", row(&[("title", json!("b"))]))
            .await
            .unwrap();
        assert!(adapter.delete("posts", 1).await.unwrap());
        assert!(!adapter.delete("posts", 1).await.unwrap());
        assert_eq!(adapter.count("posts", &Query::new()).await.unwrap(), 1);
        assert_eq!(
            adapter.delete_where("posts", &Query::new()).await.unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn unknown_tables_are_empty_not_errors() {
        let adapter = MemoryAdapter::new();
        assert!(adapter
            .select("nope", &Query::new())
            .await
            .unwrap()
            .is_empty());
        assert_eq!(adapter.count("nope", &Query::new()).await.unwrap(), 0);
        assert_eq!(
            adapter.delete_where("nope", &Query::new()).await.unwrap(),
            0
        );
        assert!(adapter.find("nope", 1).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn schema_is_inferred_from_the_first_row() {
        let adapter = MemoryAdapter::new();
        adapter
            .insert(
                "posts",
                row(&[
                    ("title", json!("x")),
                    ("published", json!(true)),
                    ("views", json!(1)),
                ]),
            )
            .await
            .unwrap();
        let schema = adapter.schema("posts").await.unwrap().unwrap();
        assert_eq!(
            schema.column("published").unwrap().kind,
            ColumnType::Boolean
        );
        assert_eq!(schema.column("views").unwrap().kind, ColumnType::Integer);
        assert_eq!(schema.column("title").unwrap().kind, ColumnType::Text);
    }

    #[tokio::test]
    async fn declared_schemas_are_preserved_and_merged() {
        let adapter = MemoryAdapter::new();
        let mut schema = TableSchema::new("posts");
        schema.push(Column {
            name: "id".into(),
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
            limit: None,
        });
        adapter.ensure_table(&schema).await.unwrap();
        let mut extended = schema.clone();
        extended.push(Column {
            name: "title".into(),
            kind: ColumnType::Text,
            nullable: false,
            primary_key: false,
            limit: None,
        });
        adapter.ensure_table(&extended).await.unwrap();

        let stored = adapter.schema("posts").await.unwrap().unwrap();
        assert_eq!(stored.columns.len(), 2);
    }

    #[tokio::test]
    async fn declared_limits_are_enforced_on_insert_and_update() {
        let adapter = MemoryAdapter::new();
        let mut schema = TableSchema::new("posts");
        schema.push(Column {
            name: "id".into(),
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
            limit: None,
        });
        schema.push(Column {
            name: "title".into(),
            kind: ColumnType::Text,
            nullable: true,
            primary_key: false,
            limit: Some(5),
        });
        adapter.ensure_table(&schema).await.unwrap();
        adapter
            .insert("posts", row(&[("title", json!("abcde"))]))
            .await
            .unwrap();

        let error = adapter
            .insert("posts", row(&[("title", json!("abcdef"))]))
            .await
            .unwrap_err();
        assert!(error.message().contains("limited to 5"));

        let error = adapter
            .update("posts", 1, row(&[("title", json!("toolong"))]))
            .await
            .unwrap_err();
        assert!(error.message().contains("limited to 5"));
    }

    #[tokio::test]
    async fn drop_table_removes_the_rows_and_the_schema() {
        let adapter = MemoryAdapter::new();
        adapter
            .insert("posts", row(&[("title", json!("a"))]))
            .await
            .unwrap();
        adapter.drop_table("posts").await.unwrap();
        assert!(adapter.schema("posts").await.unwrap().is_none());
        assert_eq!(adapter.row_count("posts"), 0);
    }

    #[tokio::test]
    async fn type_mismatches_are_reported() {
        let adapter = MemoryAdapter::new();
        let mut schema = TableSchema::new("posts");
        schema.push(Column {
            name: "id".into(),
            kind: ColumnType::BigInt,
            nullable: false,
            primary_key: true,
            limit: None,
        });
        schema.push(Column {
            name: "views".into(),
            kind: ColumnType::Integer,
            nullable: true,
            primary_key: false,
            limit: None,
        });
        adapter.ensure_table(&schema).await.unwrap();
        let error = adapter
            .insert("posts", row(&[("views", json!("many"))]))
            .await
            .unwrap_err();
        assert!(error.message().contains("integer"));
    }
}
