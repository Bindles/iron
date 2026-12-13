//! The durable auth audit sink.
//!
//! `iron-audit` is a framework-neutral in-memory event model; it has no
//! database adapter. Auth needs a durable row for every security event, so this
//! module keeps the core sink contract and writes the `audit_events` table.

use async_trait::async_trait;
use iron_auth_core::{AuditError, AuditSink, AuthAuditEvent};
use serde::{Deserialize, Serialize};

use crate::orm::Database;
use crate::orm::Model as _;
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

    /// The database this sink writes to.
    pub fn database(&self) -> &Database {
        &self.db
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
