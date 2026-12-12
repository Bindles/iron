//! The fixtures the ORM's tests share: the models, the counting adapter,
//! the seed data, and the `posts` schema and row the adapter tests build by
//! hand.
//!
//! `tests` and `sqlite::tests` both import from here, so neither owns the
//! other's fixtures. Visible only inside `orm`, and only in tests.

use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};
use crate::orm::adapter::{Adapter, Column, ColumnType, TableSchema};
use crate::orm::{Database, Model, Query};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Post {
    pub(super) id: Option<i64>,
    pub(super) title: String,
}

impl Model for Post {
    const COLUMNS: &'static [&'static str] = &["id", "title"];
    fn table_name() -> String {
        "posts".to_string()
    }
    fn id(&self) -> Option<i64> {
        self.id
    }
    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }
    fn from_row(row: Json) -> Result<Self> {
        serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
    }
    fn to_row(&self) -> Result<Json> {
        serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
    }
}

impl Post {
    pub(super) fn new(title: &str) -> Post {
        Post {
            id: None,
            title: title.to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Comment {
    pub(super) id: Option<i64>,
    pub(super) post_id: i64,
    pub(super) body: String,
}

impl Model for Comment {
    const COLUMNS: &'static [&'static str] = &["id", "post_id", "body"];
    fn table_name() -> String {
        "comments".to_string()
    }
    fn id(&self) -> Option<i64> {
        self.id
    }
    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }
    fn from_row(row: Json) -> Result<Self> {
        serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
    }
    fn to_row(&self) -> Result<Json> {
        serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Reply {
    pub(super) id: Option<i64>,
    pub(super) comment_id: i64,
    pub(super) body: String,
}

impl Model for Reply {
    const COLUMNS: &'static [&'static str] = &["id", "comment_id", "body"];
    fn table_name() -> String {
        "replies".to_string()
    }
    fn id(&self) -> Option<i64> {
        self.id
    }
    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }
    fn from_row(row: Json) -> Result<Self> {
        serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
    }
    fn to_row(&self) -> Result<Json> {
        serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Tag {
    pub(super) id: Option<i64>,
    pub(super) name: String,
}

impl Model for Tag {
    const COLUMNS: &'static [&'static str] = &["id", "name"];
    fn table_name() -> String {
        "tags".to_string()
    }
    fn id(&self) -> Option<i64> {
        self.id
    }
    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }
    fn from_row(row: Json) -> Result<Self> {
        serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
    }
    fn to_row(&self) -> Result<Json> {
        serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Tagging {
    pub(super) id: Option<i64>,
    pub(super) post_id: i64,
    pub(super) tag_id: i64,
}

impl Model for Tagging {
    const COLUMNS: &'static [&'static str] = &["id", "post_id", "tag_id"];
    fn table_name() -> String {
        "taggings".to_string()
    }
    fn id(&self) -> Option<i64> {
        self.id
    }
    fn set_id(&mut self, id: i64) {
        self.id = Some(id);
    }
    fn from_row(row: Json) -> Result<Self> {
        serde_json::from_value(row).map_err(|err| Error::database(err.to_string()))
    }
    fn to_row(&self) -> Result<Json> {
        serde_json::to_value(self).map_err(|err| Error::database(err.to_string()))
    }
}

/// Delegates every call, counting reads. Used to prove `preload` runs a
/// fixed number of queries rather than one per parent.
#[derive(Debug)]
pub(super) struct CountingAdapter {
    inner: crate::orm::memory::MemoryAdapter,
    selects: AtomicUsize,
    updates: AtomicUsize,
    update_wheres: AtomicUsize,
    counts: AtomicUsize,
    last_update: Mutex<Option<JsonMap<String, Json>>>,
}

impl CountingAdapter {
    pub(super) fn new() -> CountingAdapter {
        CountingAdapter {
            inner: crate::orm::memory::MemoryAdapter::new(),
            selects: AtomicUsize::new(0),
            updates: AtomicUsize::new(0),
            update_wheres: AtomicUsize::new(0),
            counts: AtomicUsize::new(0),
            last_update: Mutex::new(None),
        }
    }

    pub(super) fn selects(&self) -> usize {
        self.selects.load(AtomicOrdering::SeqCst)
    }

    pub(super) fn updates(&self) -> usize {
        self.updates.load(AtomicOrdering::SeqCst)
    }

    pub(super) fn update_wheres(&self) -> usize {
        self.update_wheres.load(AtomicOrdering::SeqCst)
    }

    pub(super) fn counts(&self) -> usize {
        self.counts.load(AtomicOrdering::SeqCst)
    }

    pub(super) fn last_update(&self) -> Option<JsonMap<String, Json>> {
        self.last_update.lock().unwrap().clone()
    }
}

#[async_trait]
impl Adapter for CountingAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        self.inner.ensure_table(schema).await
    }
    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        self.inner.insert(table, row).await
    }
    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        self.updates.fetch_add(1, AtomicOrdering::SeqCst);
        *self.last_update.lock().unwrap() = Some(changes.clone());
        self.inner.update(table, id, changes).await
    }
    async fn update_where(
        &self,
        table: &str,
        query: &Query,
        changes: JsonMap<String, Json>,
    ) -> Result<u64> {
        self.update_wheres.fetch_add(1, AtomicOrdering::SeqCst);
        self.inner.update_where(table, query, changes).await
    }
    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        self.inner.delete(table, id).await
    }
    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        self.inner.find(table, id).await
    }
    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        self.selects.fetch_add(1, AtomicOrdering::SeqCst);
        self.inner.select(table, query).await
    }
    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        self.counts.fetch_add(1, AtomicOrdering::SeqCst);
        self.inner.count(table, query).await
    }
    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        self.inner.delete_where(table, query).await
    }
    async fn drop_table(&self, table: &str) -> Result<()> {
        self.inner.drop_table(table).await
    }
    async fn tables(&self) -> Result<Vec<String>> {
        self.inner.tables().await
    }
    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        self.inner.schema(table).await
    }
    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        self.inner.restore_rows(table, rows).await
    }
    fn describe(&self) -> String {
        format!("counting({})", self.inner.describe())
    }
}

pub(super) async fn seed(db: &Database) {
    for (title, comments) in [("first", 2), ("second", 1), ("third", 0)] {
        let mut post = Post::new(title);
        post.save(db).await.unwrap();
        let id = post.id.unwrap();
        for body in 0..comments {
            Comment {
                id: None,
                post_id: id,
                body: format!("comment {body}"),
            }
            .save(db)
            .await
            .unwrap();
        }
    }
}

/// The `posts` table the adapter tests declare: every column type, one
/// length limit on `title`, and one required and one nullable column.
pub(super) fn schema() -> TableSchema {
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
        nullable: false,
        primary_key: false,
        limit: Some(140),
    });
    schema.push(Column {
        name: "body".into(),
        kind: ColumnType::Text,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "published".into(),
        kind: ColumnType::Boolean,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "views".into(),
        kind: ColumnType::Integer,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    schema.push(Column {
        name: "metadata".into(),
        kind: ColumnType::Json,
        nullable: true,
        primary_key: false,
        limit: None,
    });
    schema
}

/// One row, as the adapters hand rows around.
pub(super) fn row(pairs: &[(&str, Json)]) -> JsonMap<String, Json> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect()
}
