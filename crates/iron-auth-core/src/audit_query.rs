//! Read-side queries and counters over the audit events.
//!
//! [`AuditSink`] is the write side: it accepts one event and never fails an
//! auth decision. This module is the operator side: select the recorded events
//! and count them. A sink that can answer reads implements [`AuditQuery`]; the
//! memory sink does, and iron's durable sink does.
//!
//! Counters come from the event log, so they answer "what happened". A count
//! of active sessions is a property of the session store, not of this log, and
//! belongs to the host's session directory.

use async_trait::async_trait;

use crate::audit::{AuditError, AuditResult, AuditSink, AuthAuditEvent, MemoryAuditSink};

/// The page size a filter uses when it does not name one.
pub const DEFAULT_AUDIT_LIMIT: usize = 100;

/// The largest page one query returns, so one request cannot read the table.
pub const MAX_AUDIT_LIMIT: usize = 1_000;

/// Which recorded events to select.
///
/// Every field is optional. Time bounds are inclusive and use the core's
/// `YYYY-MM-DD HH:MM:SS` UTC spelling, the same text stored in the event.
#[derive(Debug, Clone)]
pub struct AuditFilter {
    /// Only this account's events.
    pub user_id: Option<i64>,
    /// Only this action, such as `auth.sign_in`.
    pub action: Option<String>,
    /// Only successes or only failures.
    pub result: Option<AuditResult>,
    /// Events at or after this time.
    pub since: Option<String>,
    /// Events at or before this time.
    pub until: Option<String>,
    /// How many events the page holds.
    limit: usize,
}

impl Default for AuditFilter {
    fn default() -> Self {
        AuditFilter {
            user_id: None,
            action: None,
            result: None,
            since: None,
            until: None,
            limit: DEFAULT_AUDIT_LIMIT,
        }
    }
}

impl AuditFilter {
    /// An empty filter with the default page size.
    pub fn new() -> Self {
        Self::default()
    }

    /// Only this account's events.
    pub fn user(mut self, user_id: i64) -> Self {
        self.user_id = Some(user_id);
        self
    }

    /// Only this action.
    pub fn action(mut self, action: impl Into<String>) -> Self {
        self.action = Some(action.into());
        self
    }

    /// Only successes or only failures.
    pub fn result(mut self, result: AuditResult) -> Self {
        self.result = Some(result);
        self
    }

    /// Events at or after `at`.
    pub fn since(mut self, at: impl Into<String>) -> Self {
        self.since = Some(at.into());
        self
    }

    /// Events at or before `at`.
    pub fn until(mut self, at: impl Into<String>) -> Self {
        self.until = Some(at.into());
        self
    }

    /// How many events the page holds. Zero becomes one.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }

    /// The page size after clamping, between one and [`MAX_AUDIT_LIMIT`].
    pub fn page_size(&self) -> usize {
        self.limit.clamp(1, MAX_AUDIT_LIMIT)
    }

    /// Whether one event passes every set bound.
    pub fn matches(&self, event: &AuthAuditEvent) -> bool {
        if self.user_id.is_some_and(|id| event.user_id != Some(id)) {
            return false;
        }
        if let Some(action) = &self.action {
            if &event.action != action {
                return false;
            }
        }
        if self.result.is_some_and(|result| event.result != result) {
            return false;
        }
        if let Some(since) = &self.since {
            if &event.created_at < since {
                return false;
            }
        }
        if let Some(until) = &self.until {
            if &event.created_at > until {
                return false;
            }
        }
        true
    }
}

/// Counts over the events a filter selects.
///
/// `success` and `failure` count every result; `lockout` and `reset` count
/// their actions whatever the result, so a refused reset request still shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuditCounters {
    /// Events that completed.
    pub success: u64,
    /// Events that were refused or failed.
    pub failure: u64,
    /// `auth.lockout` events.
    pub lockout: u64,
    /// `auth.password_reset` events.
    pub reset: u64,
}

/// Reads recorded audit events.
///
/// Implemented by a sink that keeps its events where they can be read back.
/// The service only needs [`AuditSink`]; an operator tool asks for this.
#[async_trait]
pub trait AuditQuery: AuditSink {
    /// The matching events, oldest first, at most [`AuditFilter::page_size`].
    ///
    /// A page holds the newest matches. Order within the page is oldest first
    /// so a reader can show it like a log.
    async fn query(&self, filter: AuditFilter) -> Result<Vec<AuthAuditEvent>, AuditError>;

    /// Counts over every matching event, not only one page.
    async fn counters(&self, filter: AuditFilter) -> Result<AuditCounters, AuditError>;
}

#[async_trait]
impl AuditQuery for MemoryAuditSink {
    async fn query(&self, filter: AuditFilter) -> Result<Vec<AuthAuditEvent>, AuditError> {
        let page = filter.page_size();
        let mut matched: Vec<AuthAuditEvent> = self
            .events()
            .into_iter()
            .filter(|event| filter.matches(event))
            .collect();
        if matched.len() > page {
            matched.drain(..matched.len() - page);
        }
        Ok(matched)
    }

    async fn counters(&self, filter: AuditFilter) -> Result<AuditCounters, AuditError> {
        let mut counters = AuditCounters::default();
        for event in self.events() {
            if !filter.matches(&event) {
                continue;
            }
            match event.result {
                AuditResult::Success => counters.success += 1,
                AuditResult::Failure => counters.failure += 1,
            }
            if event.action == "auth.lockout" {
                counters.lockout += 1;
            }
            if event.action == "auth.password_reset" {
                counters.reset += 1;
            }
        }
        Ok(counters)
    }
}
