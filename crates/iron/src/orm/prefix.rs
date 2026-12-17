//! A table-prefix view over an [`Adapter`].
//!
//! Auth scopes own four tables each. `Database::with_table_prefix` wraps the
//! shared adapter so every model query in that scope resolves `users`,
//! `auth_tokens`, `auth_api_tokens` and `auth_totp` under its prefix, while
//! shared tables such as `audit_events` and application data stay untouched.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Map as JsonMap, Value as Json};

use super::adapter::{Adapter, Aggregate, Index, Query, TableSchema};
use crate::error::Result;

#[derive(Debug)]
pub(super) struct PrefixedAdapter {
    inner: Arc<dyn Adapter>,
    prefix: String,
}

impl PrefixedAdapter {
    pub(super) fn new(inner: Arc<dyn Adapter>, prefix: &str) -> PrefixedAdapter {
        PrefixedAdapter {
            inner,
            prefix: prefix.to_string(),
        }
    }

    fn map(&self, table: &str) -> String {
        match table {
            "users" | "auth_tokens" | "auth_api_tokens" | "auth_totp" => {
                format!("{}{}", self.prefix, table)
            }
            _ => table.to_string(),
        }
    }
}

#[async_trait]
impl Adapter for PrefixedAdapter {
    async fn ensure_table(&self, schema: &TableSchema) -> Result<()> {
        let mapped = TableSchema {
            name: self.map(&schema.name),
            columns: schema.columns.clone(),
        };
        self.inner.ensure_table(&mapped).await
    }

    async fn insert(
        &self,
        table: &str,
        row: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        self.inner.insert(&self.map(table), row).await
    }

    async fn update(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<JsonMap<String, Json>> {
        self.inner.update(&self.map(table), id, changes).await
    }

    async fn update_discarding_row(
        &self,
        table: &str,
        id: i64,
        changes: JsonMap<String, Json>,
    ) -> Result<()> {
        self.inner
            .update_discarding_row(&self.map(table), id, changes)
            .await
    }

    async fn delete(&self, table: &str, id: i64) -> Result<bool> {
        self.inner.delete(&self.map(table), id).await
    }

    async fn find(&self, table: &str, id: i64) -> Result<Option<JsonMap<String, Json>>> {
        self.inner.find(&self.map(table), id).await
    }

    async fn select(&self, table: &str, query: &Query) -> Result<Vec<JsonMap<String, Json>>> {
        self.inner.select(&self.map(table), query).await
    }

    async fn count(&self, table: &str, query: &Query) -> Result<u64> {
        self.inner.count(&self.map(table), query).await
    }

    async fn project(
        &self,
        table: &str,
        query: &Query,
        columns: &[String],
        distinct: bool,
    ) -> Result<Vec<Vec<Json>>> {
        self.inner
            .project(&self.map(table), query, columns, distinct)
            .await
    }

    async fn aggregate(
        &self,
        table: &str,
        query: &Query,
        column: &str,
        function: Aggregate,
    ) -> Result<Option<Json>> {
        self.inner
            .aggregate(&self.map(table), query, column, function)
            .await
    }

    async fn count_distinct(
        &self,
        table: &str,
        query: &Query,
        column: Option<&str>,
    ) -> Result<u64> {
        self.inner
            .count_distinct(&self.map(table), query, column)
            .await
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
        self.inner.delete_where(&self.map(table), query).await
    }

    async fn restore_rows(&self, table: &str, rows: Vec<JsonMap<String, Json>>) -> Result<()> {
        self.inner.restore_rows(&self.map(table), rows).await
    }

    async fn drop_table(&self, table: &str) -> Result<()> {
        self.inner.drop_table(&self.map(table)).await
    }

    async fn tables(&self) -> Result<Vec<String>> {
        self.inner.tables().await
    }

    async fn schema(&self, table: &str) -> Result<Option<TableSchema>> {
        self.inner.schema(&self.map(table)).await
    }

    async fn create_index(&self, table: &str, index: &Index) -> Result<()> {
        self.inner.create_index(&self.map(table), index).await
    }

    async fn drop_index(&self, table: &str, name: &str) -> Result<()> {
        self.inner.drop_index(&self.map(table), name).await
    }

    async fn indexes(&self, table: &str) -> Result<Vec<Index>> {
        self.inner.indexes(&self.map(table)).await
    }

    fn describe(&self) -> String {
        format!("{}(prefix {})", self.inner.describe(), self.prefix)
    }
}
