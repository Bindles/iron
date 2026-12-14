//! The durable auth audit sink.
//!
//! `iron-audit` is a framework-neutral in-memory event model; it has no
//! database adapter. Auth needs a durable row for every security event, so this
//! module keeps the core sink contract and writes the `audit_events` table.

use async_trait::async_trait;
use iron_auth_core::{
    AuditCounters, AuditError, AuditFilter, AuditQuery, AuditResult, AuditSink, AuthAuditEvent,
};
use serde::{Deserialize, Serialize};

use crate::orm::Model as _;
use crate::orm::{Database, QueryBuilder};
use crate::Model;

/// One persisted auth security event.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
#[model(table = "audit_events")]
pub(crate) struct AuthAuditEventRow {
    /// The store-assigned sequence number.
    pub id: Option<i64>,
    /// The account, or `None` when the account is unknown or deleted.
    pub user_id: Option<i64>,
    /// The stable action name.
    pub action: String,
    /// `success` or `failure`.
    pub result: String,
    /// The client address, when known.
    pub ip: Option<String>,
    /// The client user agent, when known.
    pub user_agent: Option<String>,
    /// Safe JSON labels.
    pub metadata: Option<String>,
    /// Creation time.
    pub created_at: String,
    /// Update time. Audit rows are append-only in practice.
    pub updated_at: String,
}

/// Writes auth audit events to iron's `audit_events` table.
#[derive(Clone)]
pub struct IronAuditSink {
    db: Database,
}

impl IronAuditSink {
    /// Build a sink over an iron database.
    pub fn new(db: Database) -> IronAuditSink {
        IronAuditSink { db }
    }
}

#[async_trait]
impl AuditSink for IronAuditSink {
    async fn record(&self, event: AuthAuditEvent) -> Result<(), AuditError> {
        let metadata = if event.metadata.is_empty() {
            None
        } else {
            Some(
                serde_json::to_string(&event.metadata)
                    .map_err(|error| AuditError::backend(error.to_string()))?,
            )
        };
        let mut row = AuthAuditEventRow {
            id: None,
            user_id: event.user_id,
            action: event.action,
            result: event.result.as_str().to_string(),
            ip: event.ip,
            user_agent: event.user_agent,
            metadata,
            created_at: event.created_at,
            updated_at: String::new(),
        };
        row.save(&self.db)
            .await
            .map_err(|error| AuditError::backend(error.to_string()))?;
        Ok(())
    }
}

#[async_trait]
impl AuditQuery for IronAuditSink {
    async fn query(&self, filter: AuditFilter) -> Result<Vec<AuthAuditEvent>, AuditError> {
        let mut rows = filtered(&self.db, &filter)
            .order_desc("id")
            .limit(filter.page_size() as u32)
            .all()
            .await
            .map_err(|error| AuditError::backend(error.to_string()))?;
        // The page holds the newest matches; the reader sees them oldest first.
        rows.reverse();
        Ok(rows.into_iter().map(event_from).collect())
    }

    async fn counters(&self, filter: AuditFilter) -> Result<AuditCounters, AuditError> {
        Ok(AuditCounters {
            success: count(
                filtered(&self.db, &filter).where_eq("result", AuditResult::Success.as_str()),
            )
            .await?,
            failure: count(
                filtered(&self.db, &filter).where_eq("result", AuditResult::Failure.as_str()),
            )
            .await?,
            lockout: count(filtered(&self.db, &filter).where_eq("action", "auth.lockout")).await?,
            reset: count(filtered(&self.db, &filter).where_eq("action", "auth.password_reset"))
                .await?,
        })
    }
}

fn filtered(db: &Database, filter: &AuditFilter) -> QueryBuilder<AuthAuditEventRow> {
    let mut query = AuthAuditEventRow::query(db);
    if let Some(user_id) = filter.user_id {
        query = query.where_eq("user_id", user_id);
    }
    if let Some(action) = &filter.action {
        query = query.where_eq("action", action.clone());
    }
    if let Some(result) = filter.result {
        query = query.where_eq("result", result.as_str());
    }
    // The core spells times as `YYYY-MM-DD HH:MM:SS` UTC; an iron row keeps
    // its RFC 3339 spelling. Compare in the stored spelling, not by text.
    if let Some(since) = &filter.since {
        query = query.where_gte("created_at", stored_timestamp(since));
    }
    if let Some(until) = &filter.until {
        query = query.where_lte("created_at", stored_timestamp(until));
    }
    query
}

/// Translate a core timestamp into the RFC 3339 spelling a row stores.
///
/// A value that is not a time is passed through, so a malformed bound returns
/// nothing instead of silently matching everything.
fn stored_timestamp(value: &str) -> String {
    crate::time::unix_from(value)
        .map(|seconds| crate::time::UtcTime::from_unix(seconds).to_rfc3339())
        .unwrap_or_else(|| value.to_string())
}

/// Translate a stored timestamp into the core spelling.
fn core_timestamp(value: &str) -> String {
    crate::time::unix_from(value)
        .map(|seconds| crate::time::UtcTime::from_unix(seconds).to_db())
        .unwrap_or_else(|| value.to_string())
}

async fn count(query: QueryBuilder<AuthAuditEventRow>) -> Result<u64, AuditError> {
    query
        .count()
        .await
        .map_err(|error| AuditError::backend(error.to_string()))
}

fn event_from(row: AuthAuditEventRow) -> AuthAuditEvent {
    AuthAuditEvent {
        user_id: row.user_id,
        action: row.action,
        result: match row.result.as_str() {
            "failure" => AuditResult::Failure,
            _ => AuditResult::Success,
        },
        ip: row.ip,
        user_agent: row.user_agent,
        metadata: row
            .metadata
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default(),
        created_at: core_timestamp(&row.created_at),
    }
}
