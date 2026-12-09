//! A JSON-file database.
//!
//! The whole store is a single JSON document. Reads are served from memory,
//! and every mutation rewrites the file through a temporary file plus a rename,
//! so a crash mid-write cannot leave a half-written database behind.
//!
//! This is the persistence layer a development app gets by default. It is
//! deliberately small: one process, one writer, no network. A SQL adapter can
//! replace it behind the same [`Adapter`] trait.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Adapter, Index, Query, TableSchema};
use super::memory::{MemoryAdapter, Store, Table};
use iron_foundation::error::{Error, Result};

/// An [`Adapter`] that persists to a JSON file.
///
/// ```no_run
/// # use iron_orm::file::FileAdapter;
/// # fn main() -> iron_orm::Result<()> {
/// let adapter = FileAdapter::open("db/development.json")?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct FileAdapter {
    path: PathBuf,
    inner: MemoryAdapter,
    /// Serialises writes so two concurrent saves cannot interleave a rename.
    write_lock: Mutex<()>,
}

impl FileAdapter {
    /// Open (or create) a database file, loading whatever is already there.
    ///
    /// ```no_run
    /// # use iron_orm::file::FileAdapter;
    /// # fn main() -> iron_orm::Result<()> {
    /// let adapter = FileAdapter::open("db/development.json")?;
    /// assert!(adapter.path().ends_with("development.json"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn open(path: impl AsRef<Path>) -> Result<FileAdapter> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    Error::database(format!(
                        "could not create database directory {}: {err}",
                        parent.display()
                    ))
                })?;
            }
        }

        let store = if path.exists() {
            let contents = std::fs::read_to_string(&path).map_err(|err| {
                Error::database(format!("could not read {}: {err}", path.display()))
            })?;
            if contents.trim().is_empty() {
                Store::new()
            } else {
                decode(&contents).map_err(|err| {
                    Error::database(format!("{} is not a valid database: {err}", path.display()))
                })?
            }
        } else {
            Store::new()
        };

        let adapter = FileAdapter {
            path,
            inner: MemoryAdapter::from_store(store),
            write_lock: Mutex::new(()),
        };
        Ok(adapter)
    }

    /// The JSON file this adapter persists to.
    ///
    /// ```no_run
    /// # use iron_orm::file::FileAdapter;
    /// # fn main() -> iron_orm::Result<()> {
    /// let adapter = FileAdapter::open("db/development.json")?;
    /// assert_eq!(adapter.path(), std::path::Path::new("db/development.json"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Write the current store to disk atomically.
    fn flush(&self) -> Result<()> {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let store = self.inner.snapshot();
        let encoded = encode(&store)?;
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, encoded).map_err(|err| {
            Error::database(format!("could not write {}: {err}", temporary.display()))
        })?;
        std::fs::rename(&temporary, &self.path).map_err(|err| {
            Error::database(format!("could not replace {}: {err}", self.path.display()))
        })?;
        Ok(())
    }
}

/// The on-disk representation.
#[derive(serde::Serialize, serde::Deserialize)]
struct Document {
    version: u32,
    tables: Store,
}

fn encode(store: &Store) -> Result<String> {
    let document = Document {
        version: 1,
        tables: store.clone(),
    };
    serde_json::to_string_pretty(&document)
        .map_err(|err| Error::database(format!("could not encode database: {err}")))
}

fn decode(contents: &str) -> Result<Store> {
    // Accept both the wrapped document and a bare table map, so a hand-written
    // fixture works.
    if let Ok(document) = serde_json::from_str::<Document>(contents) {
        return Ok(document.tables);
    }
    serde_json::from_str::<Store>(contents)
        .map_err(|err| Error::database(format!("could not decode database: {err}")))
}

#[async_trait]
impl Adapter for FileAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        self.inner.ensure_table(schema).await?;
        self.flush()
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let stored = self.inner.insert(table, row).await?;
        self.flush()?;
        Ok(stored)
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let stored = self.inner.update(table, id, changes).await?;
        self.flush()?;
        Ok(stored)
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        let deleted = self.inner.delete(table, id).await?;
        if deleted {
            self.flush()?;
        }
        Ok(deleted)
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        self.inner.find(table, id).await
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        self.inner.select(table, query).await
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        self.inner.count(table, query).await
    }

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        let deleted = self.inner.delete_where(table, query).await?;
        if deleted > 0 {
            self.flush()?;
        }
        Ok(deleted)
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        self.inner.restore_rows(table, rows).await?;
        self.flush()?;
        Ok(())
    }

    async fn drop_table(&self, table: &str) -> Result<()> {
        self.inner.drop_table(table).await?;
        self.flush()?;
        Ok(())
    }

    async fn tables(&self) -> Result<Vec<String>> {
        self.inner.tables().await
    }

    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        self.inner.schema(table).await
    }

    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        self.inner.create_index(table, index).await?;
        self.flush()
    }

    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        self.inner.drop_index(table, name).await?;
        self.flush()
    }

    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        self.inner.indexes(table).await
    }

    fn describe(&self) -> String {
        format!("file:{}", self.path.display())
    }
}

/// Build a `Table` value for a fixture file. Used by tests.
///
/// ```
/// # use iron_orm::file::table_from_rows;
/// # use iron_orm::TableSchema;
/// # use serde_json::json;
/// let schema = TableSchema::new("posts");
/// let rows = vec![json!({ "title": "Hello" }).as_object().unwrap().clone()];
/// let table = table_from_rows(schema, rows);
/// assert_eq!(table.rows.len(), 1);
/// ```
pub fn table_from_rows(schema: TableSchema, rows: Vec<JsonMap<String, Json>>) -> Table {
    let mut table = Table {
        schema,
        rows: Default::default(),
        next_id: 1,
        indexes: Vec::new(),
    };
    for row in rows {
        let id = table.next_id;
        table.next_id += 1;
        let mut row = row;
        row.insert("id".to_string(), Json::from(id));
        table.rows.insert(id, row);
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{Adapter, Where, WhereOp};
    use serde_json::json;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "iron-test-{}-{}.json",
            name,
            uuid::Uuid::new_v4().simple()
        ))
    }

    fn row(pairs: &[(&str, Json)]) -> JsonMap<String, Json> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect()
    }

    #[tokio::test]
    async fn persists_across_reopens() {
        let path = temp_path("persist");
        {
            let adapter = FileAdapter::open(&path).unwrap();
            adapter
                .insert("posts", row(&[("title", json!("Hello"))]))
                .await
                .unwrap();
        }
        {
            let adapter = FileAdapter::open(&path).unwrap();
            let found = adapter.find("posts", 1).await.unwrap().unwrap();
            assert_eq!(found.get("title"), Some(&json!("Hello")));
            let rows = adapter.select("posts", &Query::new()).await.unwrap();
            assert_eq!(rows.len(), 1);
        }
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn delete_is_persisted() {
        let path = temp_path("delete");
        {
            let adapter = FileAdapter::open(&path).unwrap();
            adapter
                .insert("posts", row(&[("title", json!("a"))]))
                .await
                .unwrap();
            adapter.delete("posts", 1).await.unwrap();
        }
        let adapter = FileAdapter::open(&path).unwrap();
        assert!(adapter.find("posts", 1).await.unwrap().is_none());
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn creates_missing_directories() {
        let path = std::env::temp_dir()
            .join(format!("iron-nested-{}", uuid::Uuid::new_v4().simple()))
            .join("db.json");
        let adapter = FileAdapter::open(&path).unwrap();
        adapter
            .insert("posts", row(&[("title", json!("a"))]))
            .await
            .unwrap();
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn malformed_files_are_reported() {
        let path = temp_path("malformed");
        std::fs::write(&path, "{not json").unwrap();
        let error = FileAdapter::open(&path).unwrap_err();
        assert!(error.message().contains("not a valid database"));
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn updates_and_filtered_deletes_persist() {
        let path = temp_path("update");
        {
            let adapter = FileAdapter::open(&path).unwrap();
            adapter
                .insert(
                    "posts",
                    row(&[("title", json!("a")), ("draft", json!(true))]),
                )
                .await
                .unwrap();
            adapter
                .insert(
                    "posts",
                    row(&[("title", json!("b")), ("draft", json!(false))]),
                )
                .await
                .unwrap();
            adapter
                .update("posts", 1, row(&[("title", json!("z"))]))
                .await
                .unwrap();
            let query = Query {
                wheres: vec![Where::new("draft", WhereOp::Eq, json!(true))],
                ..Query::new()
            };
            assert_eq!(adapter.delete_where("posts", &query).await.unwrap(), 1);
        }
        let adapter = FileAdapter::open(&path).unwrap();
        let rows = adapter.select("posts", &Query::new()).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].get("title"), Some(&json!("b")));
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn accepts_a_bare_table_map_fixture() {
        let path = temp_path("bare");
        std::fs::write(
            &path,
            r#"{"posts":{"schema":{"name":"posts","columns":[]},"rows":{"1":{"id":1,"title":"fixture"}},"next_id":2}}"#,
        )
        .unwrap();
        let adapter = FileAdapter::open(&path).unwrap();
        let found = adapter.find("posts", 1).await.unwrap().unwrap();
        assert_eq!(found.get("title"), Some(&json!("fixture")));
        let _ = std::fs::remove_file(path);
    }
}
