//! Auth audit events and the sink contract.
//!
//! The core decides which security events happen; a host decides where they go.
//! A sink must never receive a password, a raw token, or a full session id.
//! Audit delivery is best effort: a sink failure must not change an auth
//! decision.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Whether an audited operation succeeded or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditResult {
    /// The operation completed.
    Success,
    /// The operation was refused or failed.
    Failure,
}

impl AuditResult {
    /// The stable label written to storage.
    pub fn as_str(self) -> &'static str {
        match self {
            AuditResult::Success => "success",
            AuditResult::Failure => "failure",
        }
    }
}

/// One auth security event.
///
/// `metadata` is deliberately a string map. Callers add only safe labels such
/// as `reason`, `method`, or `email`. Never add a password, token, digest, or
/// session id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthAuditEvent {
    /// The account the event belongs to, when known.
    pub user_id: Option<i64>,
    /// A stable action name, such as `auth.sign_in`.
    pub action: String,
    /// Whether the action succeeded.
    pub result: AuditResult,
    /// The client address, when the host supplied one.
    pub ip: Option<String>,
    /// The client user agent, when the host supplied one.
    pub user_agent: Option<String>,
    /// Safe, non-secret labels.
    pub metadata: BTreeMap<String, String>,
    /// When the event happened, in the auth timestamp format.
    pub created_at: String,
}

impl AuthAuditEvent {
    /// Build an event for an action and result.
    pub fn new(action: impl Into<String>, result: AuditResult) -> Self {
        AuthAuditEvent {
            user_id: None,
            action: action.into(),
            result,
            ip: None,
            user_agent: None,
            metadata: BTreeMap::new(),
            created_at: crate::time::now(),
        }
    }

    /// Attach an account id.
    pub fn with_user(mut self, user_id: i64) -> Self {
        self.user_id = Some(user_id);
        self
    }

    /// Attach an optional account id.
    pub fn with_user_id(mut self, user_id: Option<i64>) -> Self {
        self.user_id = user_id;
        self
    }

    /// Attach a client address.
    pub fn with_ip(mut self, ip: Option<&str>) -> Self {
        self.ip = ip.filter(|ip| !ip.is_empty()).map(str::to_string);
        self
    }

    /// Attach a client user agent.
    pub fn with_user_agent(mut self, user_agent: Option<&str>) -> Self {
        self.user_agent = user_agent
            .filter(|agent| !agent.is_empty())
            .map(str::to_string);
        self
    }

    /// Add one safe metadata label.
    pub fn with_metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }
}

/// A sink failure.
///
/// The message is for logs, not for a client. The service ignores it so an
/// audit outage cannot turn a valid sign-in into a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditError {
    message: String,
}

impl AuditError {
    /// Build a backend failure.
    pub fn backend(message: impl Into<String>) -> Self {
        AuditError {
            message: message.into(),
        }
    }

    /// The failure detail.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for AuditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for AuditError {}

/// Receives auth audit events.
#[async_trait]
pub trait AuditSink: Send + Sync {
    /// Store or forward one event.
    async fn record(&self, event: AuthAuditEvent) -> Result<(), AuditError>;
}

/// A sink that discards every event.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopAuditSink;

#[async_trait]
impl AuditSink for NoopAuditSink {
    async fn record(&self, _event: AuthAuditEvent) -> Result<(), AuditError> {
        Ok(())
    }
}

/// A process-local sink for tests and demos.
#[derive(Debug, Clone, Default)]
pub struct MemoryAuditSink {
    events: Arc<Mutex<Vec<AuthAuditEvent>>>,
}

impl MemoryAuditSink {
    /// Create an empty sink.
    pub fn new() -> Self {
        Self::default()
    }

    /// Every event recorded so far, oldest first.
    pub fn events(&self) -> Vec<AuthAuditEvent> {
        self.events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }

    /// Remove every recorded event.
    pub fn clear(&self) {
        if let Ok(mut events) = self.events.lock() {
            events.clear();
        }
    }
}

#[async_trait]
impl AuditSink for MemoryAuditSink {
    async fn record(&self, event: AuthAuditEvent) -> Result<(), AuditError> {
        let mut events = self
            .events
            .lock()
            .map_err(|_| AuditError::backend("audit memory sink lock poisoned"))?;
        events.push(event);
        Ok(())
    }
}
