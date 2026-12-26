//! Query observers for hosts that trace database work.
//!
//! The ORM records one query event per adapter operation and per typed
//! SQLite query. It does nothing with those events unless a host installs an
//! observer. `iron` installs its development trace recorder; a standalone
//! `iron-orm` user pays one `OnceLock` load per query and gets no events.

use std::fmt;
#[cfg(feature = "sqlite")]
use std::future::Future;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use serde_json::{Map as JsonMap, Value as Json};

use crate::adapter::{Adapter, Aggregate, Index, Query, TableSchema};
use crate::Result;

/// A host hook that turns ORM query work into trace events.
///
/// `iron` implements this for its development trace. A host installs one
/// observer for the whole process with [`set`]; a second call is refused.
pub trait QueryObserver: Send + Sync {
    /// Start a query span. Return `None` when no trace is active on this task.
    fn started_ms(&self) -> Option<f64>;

    /// Record one finished query: its start mark, name and row count.
    fn finish_query(&self, started: f64, name: &str, rows: usize);
}

static OBSERVER: OnceLock<&'static dyn QueryObserver> = OnceLock::new();

/// Install the process-wide query observer.
///
/// Returns `false` when an observer is already installed.
pub fn set(observer: &'static dyn QueryObserver) -> bool {
    OBSERVER.set(observer).is_ok()
}

fn started_ms() -> Option<f64> {
    OBSERVER.get().and_then(|observer| observer.started_ms())
}

fn finish_query(started: Option<f64>, name: impl FnOnce() -> String, rows: usize) {
    if let (Some(observer), Some(start)) = (OBSERVER.get(), started) {
        let name = name();
        observer.finish_query(start, &name, rows);
    }
}

/// Time one ORM query when an observer has a trace active.
#[cfg(feature = "sqlite")]
pub(crate) async fn traced_query<T>(
    name: impl FnOnce() -> String,
    future: impl Future<Output = Result<T>>,
    rows: impl FnOnce(&T) -> usize,
) -> Result<T> {
    let started = started_ms();
    let result = future.await;
    if let Some(start) = started {
        let count = match &result {
            Ok(value) => rows(value),
            Err(_) => 0,
        };
        finish_query(Some(start), name, count);
    }
    result
}

/// Wrap an adapter so each ORM query adds a `query` event to the active trace.
pub(crate) fn wrap_adapter(adapter: Arc<dyn Adapter>) -> Arc<dyn Adapter> {
    Arc::new(TraceAdapter { inner: adapter })
}

struct TraceAdapter {
    inner: Arc<dyn Adapter>,
}

impl fmt::Debug for TraceAdapter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TraceAdapter")
            .field("inner", &self.inner)
            .finish()
    }
}

#[async_trait]
impl Adapter for TraceAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        self.inner.ensure_table(schema).await
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let started = started_ms();
        let result = self.inner.insert(table, row).await;
        finish_query(
            started,
            || format!("insert {table}"),
            usize::from(result.is_ok()),
        );
        result
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        let started = started_ms();
        let result = self.inner.update(table, id, changes).await;
        finish_query(
            started,
            || format!("update {table}"),
            usize::from(result.is_ok()),
        );
        result
    }

    async fn update_discarding_row(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<()> {
        let started = started_ms();
        let result = self.inner.update_discarding_row(table, id, changes).await;
        finish_query(
            started,
            || format!("update {table}"),
            usize::from(result.is_ok()),
        );
        result
    }

    async fn update_where(
        &self,
        table: &str,
        query: &Query,
        changes: JsonMap<String, Json>,
    ) -> Result<u64> {
        let started = started_ms();
        let result = self.inner.update_where(table, query, changes).await;
        let rows = result
            .as_ref()
            .map(|count| usize::try_from(*count).unwrap_or(usize::MAX))
            .unwrap_or(0);
        finish_query(started, || format!("update {table}"), rows);
        result
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        let started = started_ms();
        let result = self.inner.delete(table, id).await;
        let rows = result
            .as_ref()
            .map(|deleted| usize::from(*deleted))
            .unwrap_or(0);
        finish_query(started, || format!("delete {table}"), rows);
        result
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        let started = started_ms();
        let result = self.inner.find(table, id).await;
        let rows = result
            .as_ref()
            .map(|row| usize::from(row.is_some()))
            .unwrap_or(0);
        finish_query(started, || format!("find {table}"), rows);
        result
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        let started = started_ms();
        let result = self.inner.select(table, query).await;
        let rows = result.as_ref().map(Vec::len).unwrap_or(0);
        finish_query(started, || format!("select {table}"), rows);
        result
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        let started = started_ms();
        let result = self.inner.count(table, query).await;
        let rows = result
            .as_ref()
            .map(|count| usize::try_from(*count).unwrap_or(usize::MAX))
            .unwrap_or(0);
        finish_query(started, || format!("count {table}"), rows);
        result
    }

    async fn insert_many(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        let count = rows.len();
        let started = started_ms();
        let result = self.inner.insert_many(table, rows).await;
        let written = result
            .as_ref()
            .map(|written| usize::try_from(*written).unwrap_or(count))
            .unwrap_or(0);
        finish_query(started, || format!("insert {table}"), written);
        result
    }

    async fn upsert_many(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<u64> {
        let count = rows.len();
        let started = started_ms();
        let result = self.inner.upsert_many(table, rows).await;
        let written = result
            .as_ref()
            .map(|written| usize::try_from(*written).unwrap_or(count))
            .unwrap_or(0);
        finish_query(started, || format!("upsert {table}"), written);
        result
    }

    async fn project(
        &self,
        table: &str,
        query: &Query,
        columns: &[String],
        distinct: bool,
    ) -> Result<Vec<Vec<Json>>> {
        let started = started_ms();
        let result = self.inner.project(table, query, columns, distinct).await;
        let rows = result.as_ref().map(Vec::len).unwrap_or(0);
        finish_query(started, || format!("select {table}"), rows);
        result
    }

    async fn aggregate(
        &self,
        table: &str,
        query: &Query,
        column: &str,
        function: Aggregate,
    ) -> Result<Option<Json>> {
        let started = started_ms();
        let result = self.inner.aggregate(table, query, column, function).await;
        let rows = result
            .as_ref()
            .map(|value| usize::from(value.is_some()))
            .unwrap_or(0);
        finish_query(started, || format!("aggregate {table}"), rows);
        result
    }

    async fn count_distinct(
        &self,
        table: &str,
        query: &Query,
        column: Option<&str>,
    ) -> Result<u64> {
        let started = started_ms();
        let result = self.inner.count_distinct(table, query, column).await;
        let rows = result
            .as_ref()
            .map(|count| usize::try_from(*count).unwrap_or(usize::MAX))
            .unwrap_or(0);
        finish_query(started, || format!("count {table}"), rows);
        result
    }

    fn supports_transactions(&self) -> bool {
        self.inner.supports_transactions()
    }

    async fn begin_transaction(&self, nested: bool) -> Result<()> {
        self.inner.begin_transaction(nested).await
    }

    async fn commit_transaction(&self, nested: bool) -> Result<()> {
        self.inner.commit_transaction(nested).await
    }

    async fn rollback_transaction(&self, nested: bool) -> Result<()> {
        self.inner.rollback_transaction(nested).await
    }

    fn abort_transaction(&self, nested: bool) {
        self.inner.abort_transaction(nested)
    }

    async fn delete_where(&self, table: &str, query: &Query) -> Result<u64> {
        let started = started_ms();
        let result = self.inner.delete_where(table, query).await;
        let rows = result
            .as_ref()
            .map(|count| usize::try_from(*count).unwrap_or(usize::MAX))
            .unwrap_or(0);
        finish_query(started, || format!("delete {table}"), rows);
        result
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        let count = rows.len();
        let started = started_ms();
        let result = self.inner.restore_rows(table, rows).await;
        finish_query(
            started,
            || format!("insert {table}"),
            if result.is_ok() { count } else { 0 },
        );
        result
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

    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        self.inner.create_index(table, index).await
    }

    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        self.inner.drop_index(table, name).await
    }

    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        self.inner.indexes(table).await
    }

    fn describe(&self) -> String {
        self.inner.describe()
    }
}
