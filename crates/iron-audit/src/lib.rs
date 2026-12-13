//! Framework-neutral audit events, actor context, diffs and history.
//!
//! An audit event records who changed a subject, what action ran, when it ran,
//! and which JSON fields changed. The crate does not know about HTTP, a
//! database or a runtime. A host supplies the actor, request id and timestamp,
//! stores the events, and renders its own viewer.
//!
//! ```rust
//! use iron_audit::{diff, AuditEvent, MemoryAuditStore};
//! use serde_json::json;
//!
//! let before = json!({"title": "Old", "published": false});
//! let after = json!({"title": "New", "published": true});
//! let changes = diff(before.as_object().unwrap(), after.as_object().unwrap());
//!
//! let event = AuditEvent::new("user:7", "update", "post:3", 1_767_225_600_000)
//!     .unwrap()
//!     .with_request_id("req-42")
//!     .with_changes(changes);
//! let store = MemoryAuditStore::new();
//! let stored = store.record(event).unwrap();
//! assert_eq!(stored.id, 1);
//! assert_eq!(store.for_subject("post:3").unwrap().len(), 1);
//! ```
//!
//! # Limits
//!
//! - The store is in memory and is not durable. A database or file adapter is
//!   the host's job.
//! - [`diff`] compares top-level JSON object fields. It does not recurse into
//!   nested objects or arrays; a nested value is one changed field.
//! - A timestamp is a caller-supplied millisecond value. The crate has no
//!   clock, so tests do not sleep and a host can use its own clock.
//! - The store assigns ids in insertion order. A restart starts at 1 again,
//!   because this store has no persistent sequence.
//! - [`restore`] and [`replay`] change only the JSON object the caller passes.
//!   They do not write a database row.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as Json};

/// One field's before and after value.
///
/// A missing value is `None`. This is different from a JSON `null`, which is
/// `Some(Json::Null)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// The top-level field name.
    pub field: String,
    /// The value before the action, or `None` when the field did not exist.
    pub before: Option<Json>,
    /// The value after the action, or `None` when the field was removed.
    pub after: Option<Json>,
}

impl Change {
    /// Build a change for one field.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyField`] when `field` is empty.
    pub fn new(
        field: impl Into<String>,
        before: Option<Json>,
        after: Option<Json>,
    ) -> Result<Self, Error> {
        let field = field.into();
        if field.is_empty() {
            return Err(Error::EmptyField);
        }
        Ok(Change {
            field,
            before,
            after,
        })
    }

    /// Build a field that was added.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyField`] when `field` is empty.
    pub fn added(field: impl Into<String>, value: Json) -> Result<Self, Error> {
        Change::new(field, None, Some(value))
    }

    /// Build a field that was removed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyField`] when `field` is empty.
    pub fn removed(field: impl Into<String>, value: Json) -> Result<Self, Error> {
        Change::new(field, Some(value), None)
    }

    /// Build a field whose value changed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyField`] when `field` is empty.
    pub fn changed(field: impl Into<String>, before: Json, after: Json) -> Result<Self, Error> {
        Change::new(field, Some(before), Some(after))
    }
}

/// One audit event.
///
/// The store assigns [`id`](Self::id). An event built with [`new`](Self::new)
/// has id `0` until a store records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    /// The store-assigned sequence number.
    pub id: u64,
    /// The actor, such as `user:7` or `system`.
    pub actor: String,
    /// The action, such as `create`, `update` or `delete`.
    pub action: String,
    /// The subject, such as `post:3`.
    pub subject: String,
    /// The request or trace id, when the host has one.
    pub request_id: Option<String>,
    /// The caller-supplied time in milliseconds since the Unix epoch.
    pub timestamp_ms: u64,
    /// The changed fields in field-name order.
    pub changes: Vec<Change>,
}

impl AuditEvent {
    /// Build an event without a request id or changes.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyActor`], [`Error::EmptyAction`] or
    /// [`Error::EmptySubject`] when a required label is empty.
    pub fn new(
        actor: impl Into<String>,
        action: impl Into<String>,
        subject: impl Into<String>,
        timestamp_ms: u64,
    ) -> Result<Self, Error> {
        let actor = actor.into();
        let action = action.into();
        let subject = subject.into();
        if actor.is_empty() {
            return Err(Error::EmptyActor);
        }
        if action.is_empty() {
            return Err(Error::EmptyAction);
        }
        if subject.is_empty() {
            return Err(Error::EmptySubject);
        }
        Ok(AuditEvent {
            id: 0,
            actor,
            action,
            subject,
            request_id: None,
            timestamp_ms,
            changes: Vec::new(),
        })
    }

    /// Attach a request or trace id.
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    /// Attach the changed fields.
    ///
    /// The caller normally gets these from [`diff`]. The event does not
    /// reorder them; use [`diff`] when deterministic order matters.
    pub fn with_changes(mut self, changes: Vec<Change>) -> Self {
        self.changes = changes;
        self
    }
}

/// A store failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The actor label is empty.
    EmptyActor,
    /// The action label is empty.
    EmptyAction,
    /// The subject label is empty.
    EmptySubject,
    /// A change has an empty field name.
    EmptyField,
    /// The store can no longer assign a unique id.
    IdExhausted,
    /// The store lock was poisoned by a panic in another thread.
    Poisoned,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Error::EmptyActor => "an audit actor must not be empty",
            Error::EmptyAction => "an audit action must not be empty",
            Error::EmptySubject => "an audit subject must not be empty",
            Error::EmptyField => "an audit change field must not be empty",
            Error::IdExhausted => "the audit store has no id left",
            Error::Poisoned => "the audit store lock is poisoned",
        })
    }
}

impl std::error::Error for Error {}

/// A storage contract for audit events.
///
/// A database adapter can implement this trait. The memory store is the
/// in-process adapter and the conformance fixture for host adapters.
pub trait AuditStore {
    /// Append one event and return it with its assigned id.
    ///
    /// # Errors
    ///
    /// A store may reject invalid labels or report its own storage failure.
    fn append(&self, event: AuditEvent) -> Result<AuditEvent, Error>;

    /// Return every event in insertion order.
    ///
    /// # Errors
    ///
    /// A store may report a storage or lock failure.
    fn events(&self) -> Result<Vec<AuditEvent>, Error>;

    /// Return the events for one subject in insertion order.
    ///
    /// # Errors
    ///
    /// A store may report a storage or lock failure.
    fn for_subject(&self, subject: &str) -> Result<Vec<AuditEvent>, Error>;
}

#[derive(Debug, Default)]
struct State {
    next_id: u64,
    events: Vec<AuditEvent>,
    by_subject: BTreeMap<String, Vec<usize>>,
}

/// A cloneable in-memory audit store.
///
/// Clones share one event list and one id sequence. The store is safe to use
/// from several threads. It keeps every event until [`clear`](Self::clear).
#[derive(Debug, Clone, Default)]
pub struct MemoryAuditStore {
    state: Arc<Mutex<State>>,
}

impl MemoryAuditStore {
    /// Build an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one event and return it with its assigned id.
    ///
    /// The store assigns a new id even when the input has a non-zero id.
    ///
    /// # Errors
    ///
    /// Returns an empty-label error for an invalid event, [`Error::IdExhausted`]
    /// when the id sequence is full, or [`Error::Poisoned`] when another
    /// thread panicked while holding the store lock.
    pub fn record(&self, event: AuditEvent) -> Result<AuditEvent, Error> {
        validate(&event)?;
        let mut state = self.state.lock().map_err(|_| Error::Poisoned)?;
        let id = state.next_id.checked_add(1).ok_or(Error::IdExhausted)?;
        state.next_id = id;
        let mut stored = event;
        stored.id = id;
        let index = state.events.len();
        state.events.push(stored.clone());
        state
            .by_subject
            .entry(stored.subject.clone())
            .or_default()
            .push(index);
        Ok(stored)
    }

    /// Return every event in insertion order.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] when another thread panicked while holding
    /// the store lock.
    pub fn events(&self) -> Result<Vec<AuditEvent>, Error> {
        Ok(self
            .state
            .lock()
            .map_err(|_| Error::Poisoned)?
            .events
            .clone())
    }

    /// Return the events for one subject in insertion order.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] when another thread panicked while holding
    /// the store lock.
    pub fn for_subject(&self, subject: &str) -> Result<Vec<AuditEvent>, Error> {
        let state = self.state.lock().map_err(|_| Error::Poisoned)?;
        let Some(indices) = state.by_subject.get(subject) else {
            return Ok(Vec::new());
        };
        Ok(indices
            .iter()
            .map(|index| state.events[*index].clone())
            .collect())
    }

    /// Number of stored events.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] when another thread panicked while holding
    /// the store lock.
    pub fn len(&self) -> Result<usize, Error> {
        Ok(self.state.lock().map_err(|_| Error::Poisoned)?.events.len())
    }

    /// Whether the store has no events.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] when another thread panicked while holding
    /// the store lock.
    pub fn is_empty(&self) -> Result<bool, Error> {
        self.len().map(|len| len == 0)
    }

    /// Remove every event and reset the next id to 1.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Poisoned`] when another thread panicked while holding
    /// the store lock.
    pub fn clear(&self) -> Result<(), Error> {
        let mut state = self.state.lock().map_err(|_| Error::Poisoned)?;
        state.events.clear();
        state.by_subject.clear();
        state.next_id = 0;
        Ok(())
    }
}

impl AuditStore for MemoryAuditStore {
    fn append(&self, event: AuditEvent) -> Result<AuditEvent, Error> {
        self.record(event)
    }

    fn events(&self) -> Result<Vec<AuditEvent>, Error> {
        MemoryAuditStore::events(self)
    }

    fn for_subject(&self, subject: &str) -> Result<Vec<AuditEvent>, Error> {
        MemoryAuditStore::for_subject(self, subject)
    }
}

fn validate(event: &AuditEvent) -> Result<(), Error> {
    if event.actor.is_empty() {
        return Err(Error::EmptyActor);
    }
    if event.action.is_empty() {
        return Err(Error::EmptyAction);
    }
    if event.subject.is_empty() {
        return Err(Error::EmptySubject);
    }
    if event.changes.iter().any(|change| change.field.is_empty()) {
        return Err(Error::EmptyField);
    }
    Ok(())
}

/// Compare two JSON objects and return the top-level changes.
///
/// Fields are returned in name order. A field present on only one side is an
/// addition or a removal. A field whose value differs is a change. An equal
/// field is omitted. A JSON `null` is a value, so it is different from a
/// missing field.
///
/// ```rust
/// use iron_audit::diff;
/// use serde_json::json;
///
/// let before = json!({"a": 1, "b": 2});
/// let after = json!({"a": 1, "b": 3, "c": 4});
/// let changes = diff(before.as_object().unwrap(), after.as_object().unwrap());
/// assert_eq!(changes.len(), 2);
/// assert_eq!(changes[0].field, "b");
/// assert_eq!(changes[1].field, "c");
/// ```
pub fn diff(before: &JsonMap<String, Json>, after: &JsonMap<String, Json>) -> Vec<Change> {
    let fields: BTreeSet<&str> = before
        .keys()
        .chain(after.keys())
        .map(String::as_str)
        .collect();
    let mut changes = Vec::with_capacity(fields.len());
    for field in fields {
        let old = before.get(field);
        let new = after.get(field);
        if old == new {
            continue;
        }
        changes.push(Change {
            field: field.to_string(),
            before: old.cloned(),
            after: new.cloned(),
        });
    }
    changes
}

/// Restore a JSON object to the state before an event.
///
/// Every recorded `before` value is written back. A field whose `before` is
/// `None` is removed. The operation changes only `target`.
///
/// ```rust
/// use iron_audit::{diff, restore, AuditEvent};
/// use serde_json::json;
///
/// let before = json!({"title": "Old"});
/// let after = json!({"title": "New"});
/// let changes = diff(before.as_object().unwrap(), after.as_object().unwrap());
/// let event = AuditEvent::new("user:1", "update", "post:1", 1).unwrap().with_changes(changes);
/// let mut current = after;
/// restore(&event, current.as_object_mut().unwrap());
/// assert_eq!(current, before);
/// ```
pub fn restore(event: &AuditEvent, target: &mut JsonMap<String, Json>) {
    for change in event.changes.iter().rev() {
        match &change.before {
            Some(value) => {
                target.insert(change.field.clone(), value.clone());
            }
            None => {
                target.remove(&change.field);
            }
        }
    }
}

/// Apply a JSON object to the state after an event.
///
/// Every recorded `after` value is written. A field whose `after` is `None` is
/// removed. The operation changes only `target`.
///
/// ```rust
/// use iron_audit::{diff, replay, AuditEvent};
/// use serde_json::json;
///
/// let before = json!({"title": "Old"});
/// let after = json!({"title": "New"});
/// let changes = diff(before.as_object().unwrap(), after.as_object().unwrap());
/// let event = AuditEvent::new("user:1", "update", "post:1", 1).unwrap().with_changes(changes);
/// let mut current = before;
/// replay(&event, current.as_object_mut().unwrap());
/// assert_eq!(current, after);
/// ```
pub fn replay(event: &AuditEvent, target: &mut JsonMap<String, Json>) {
    for change in &event.changes {
        match &change.after {
            Some(value) => {
                target.insert(change.field.clone(), value.clone());
            }
            None => {
                target.remove(&change.field);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(action: &str, subject: &str) -> AuditEvent {
        AuditEvent::new("user:7", action, subject, 1_767_225_600_000).unwrap()
    }

    #[test]
    fn rejects_empty_labels_and_fields() {
        assert_eq!(
            AuditEvent::new("", "update", "post:1", 1).unwrap_err(),
            Error::EmptyActor
        );
        assert_eq!(
            AuditEvent::new("user:1", "", "post:1", 1).unwrap_err(),
            Error::EmptyAction
        );
        assert_eq!(
            AuditEvent::new("user:1", "update", "", 1).unwrap_err(),
            Error::EmptySubject
        );
        assert_eq!(
            Change::new("", None, Some(json!(1))).unwrap_err(),
            Error::EmptyField
        );
    }

    #[test]
    fn diff_reports_add_remove_and_change_in_name_order() {
        let before = json!({"title": "Old", "draft": true, "body": "Text"});
        let after = json!({"title": "New", "draft": true, "cover": "a.png"});
        let changes = diff(before.as_object().unwrap(), after.as_object().unwrap());

        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0].field, "body");
        assert_eq!(changes[0].after, None);
        assert_eq!(changes[1].field, "cover");
        assert_eq!(changes[1].before, None);
        assert_eq!(changes[2].field, "title");
        assert_eq!(changes[2].before, Some(json!("Old")));
        assert_eq!(changes[2].after, Some(json!("New")));
    }

    #[test]
    fn diff_distinguishes_null_from_missing() {
        let before = json!({"a": null});
        let after = json!({});
        let changes = diff(before.as_object().unwrap(), after.as_object().unwrap());
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].before, Some(Json::Null));
        assert_eq!(changes[0].after, None);
    }

    #[test]
    fn equal_objects_have_no_changes() {
        let value = json!({"a": 1, "b": [1, 2]});
        assert!(diff(value.as_object().unwrap(), value.as_object().unwrap()).is_empty());
    }

    #[test]
    fn store_assigns_ids_and_keeps_order() {
        let store = MemoryAuditStore::new();
        let first = store.record(event("create", "post:1")).unwrap();
        let second = store.record(event("update", "post:1")).unwrap();

        assert_eq!(first.id, 1);
        assert_eq!(second.id, 2);
        assert_eq!(store.len().unwrap(), 2);
        assert_eq!(store.events().unwrap(), vec![first, second]);
    }

    #[test]
    fn clones_share_events_and_id_sequence() {
        let store = MemoryAuditStore::new();
        let clone = store.clone();
        let first = store.record(event("create", "post:1")).unwrap();
        let second = clone.record(event("delete", "post:2")).unwrap();

        assert_eq!(first.id, 1);
        assert_eq!(second.id, 2);
        assert_eq!(store.events().unwrap().len(), 2);
    }

    #[test]
    fn filters_by_subject() {
        let store = MemoryAuditStore::new();
        store.record(event("create", "post:1")).unwrap();
        store.record(event("create", "post:2")).unwrap();
        store.record(event("update", "post:1")).unwrap();

        let events = store.for_subject("post:1").unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].action, "create");
        assert_eq!(events[1].action, "update");
    }

    #[test]
    fn restore_and_replay_round_trip() {
        let before = json!({"title": "Old", "gone": 1});
        let after = json!({"title": "New", "added": true});
        let changes = diff(before.as_object().unwrap(), after.as_object().unwrap());
        let event = event("update", "post:3").with_changes(changes);

        let mut current = after.clone();
        restore(&event, current.as_object_mut().unwrap());
        assert_eq!(current, before);

        replay(&event, current.as_object_mut().unwrap());
        assert_eq!(current, after);
    }

    #[test]
    fn clear_resets_events_and_ids() {
        let store = MemoryAuditStore::new();
        store.record(event("create", "post:1")).unwrap();
        store.clear().unwrap();
        assert!(store.is_empty().unwrap());
        assert_eq!(store.events().unwrap(), Vec::new());

        let next = store.record(event("create", "post:1")).unwrap();
        assert_eq!(next.id, 1);
    }

    #[test]
    fn the_store_is_object_safe() {
        let store: Box<dyn AuditStore> = Box::new(MemoryAuditStore::new());
        let stored = store.append(event("create", "post:1")).unwrap();
        assert_eq!(stored.id, 1);
        assert_eq!(store.events().unwrap().len(), 1);
    }

    #[test]
    fn events_serialize_and_deserialize() {
        let stored = event("update", "post:1").with_changes(vec![Change::changed(
            "title",
            json!("Old"),
            json!("New"),
        )
        .unwrap()]);
        let text = serde_json::to_string(&stored).unwrap();
        let back: AuditEvent = serde_json::from_str(&text).unwrap();
        assert_eq!(stored, back);
    }

    #[test]
    fn invalid_events_are_rejected_directly() {
        let store = MemoryAuditStore::new();
        let mut event = event("update", "post:1");
        event.actor.clear();
        assert_eq!(store.record(event).unwrap_err(), Error::EmptyActor);
        assert!(store.is_empty().unwrap());
    }

    #[test]
    fn added_and_removed_helpers_build_valid_changes() {
        let added = Change::added("title", json!("New")).unwrap();
        assert_eq!(added.before, None);
        assert_eq!(added.after, Some(json!("New")));

        let removed = Change::removed("draft", json!(true)).unwrap();
        assert_eq!(removed.before, Some(json!(true)));
        assert_eq!(removed.after, None);
    }

    #[test]
    fn request_id_is_optional() {
        let plain = event("create", "post:1");
        assert_eq!(plain.request_id, None);
        let traced = plain.with_request_id("req-1");
        assert_eq!(traced.request_id.as_deref(), Some("req-1"));
    }
}
