//! Audit host adapter routes for fixture spec v2.
//!
//! The routes record into the host-owned audit store shared with
//! `Application::audit` and expose the core `iron_audit` operations
//! (record, list, subject filter, restore, replay) through HTTP.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use iron::audit::{AuditEvent, Error as AuditError};
use serde_json::{json, Map, Value};

use crate::fixture::{json_error, json_response, lock_fixture, require_enabled, AppState};

type ApiResult<T> = Result<T, (StatusCode, String)>;

fn bad(message: impl Into<String>) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, message.into())
}

fn not_found() -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, "not found".to_string())
}

fn audit_status(error: AuditError) -> (StatusCode, String) {
    let status = match error {
        AuditError::EmptyActor
        | AuditError::EmptyAction
        | AuditError::EmptySubject
        | AuditError::EmptyField => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, error.to_string())
}

/// The `/audit` feature routes and `/__conformance/audit` test routes.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/audit", get(audit_list).post(audit_record))
        .route("/audit/{id}/restore", post(audit_restore))
        .route("/audit/{id}/replay", post(audit_replay))
        .route("/__conformance/audit", get(conformance_audit))
        .route("/__conformance/audit/clear", post(conformance_audit_clear))
}

fn audit_event_value(event: &AuditEvent) -> Value {
    serde_json::to_value(event).unwrap_or(Value::Null)
}

fn parse_object_body(body: &Bytes) -> ApiResult<Map<String, Value>> {
    let value: Value = serde_json::from_slice(body).map_err(|_| bad("invalid JSON"))?;
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(bad("body must be a JSON object")),
    }
}

fn check_allowed(object: &Map<String, Value>, allowed: &[&str]) -> ApiResult<()> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(bad(format!("unknown field `{key}`")));
    }
    Ok(())
}

fn label(object: &Map<String, Value>, name: &str) -> ApiResult<String> {
    match object.get(name) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(bad(format!("`{name}` must be a string"))),
        None => Err(bad(format!("`{name}` is required"))),
    }
}

async fn audit_record(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match record_event(&state, &headers, &body) {
        Ok(event) => json_response(StatusCode::CREATED, json!({ "event": event })),
        Err((status, message)) => json_error(status, message),
    }
}

fn record_event(state: &AppState, headers: &HeaderMap, body: &Bytes) -> ApiResult<Value> {
    let object = parse_object_body(body)?;
    check_allowed(&object, &["actor", "action", "subject", "before", "after"])?;
    let actor = label(&object, "actor")?;
    let action = label(&object, "action")?;
    let subject = label(&object, "subject")?;
    let changes = match (object.get("before"), object.get("after")) {
        (None, None) => Vec::new(),
        (Some(before), Some(after)) => {
            let before = before
                .as_object()
                .ok_or_else(|| bad("`before` must be an object"))?;
            let after = after
                .as_object()
                .ok_or_else(|| bad("`after` must be an object"))?;
            iron::audit::diff(before, after)
        }
        _ => return Err(bad("`before` and `after` must be provided together")),
    };
    let request_id = headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let guard = lock_fixture(&state.fixture);
    let timestamp_ms = u64::try_from(guard.clock)
        .ok()
        .and_then(|seconds| seconds.checked_mul(1000))
        .ok_or_else(|| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "test clock is out of audit timestamp range".to_string(),
            )
        })?;
    let event = AuditEvent::new(actor, action, subject, timestamp_ms).map_err(audit_status)?;
    let mut event = event.with_changes(changes);
    if let Some(request_id) = request_id {
        event = event.with_request_id(request_id);
    }
    let stored = guard.audit.record(event).map_err(audit_status)?;
    Ok(audit_event_value(&stored))
}

async fn audit_list(
    State(state): State<Arc<AppState>>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    match list_events(&state, &params) {
        Ok(events) => json_response(StatusCode::OK, json!({ "events": events })),
        Err((status, message)) => json_error(status, message),
    }
}

fn list_events(state: &AppState, params: &BTreeMap<String, String>) -> ApiResult<Vec<Value>> {
    if let Some(key) = params.keys().find(|key| key.as_str() != "subject") {
        return Err(bad(format!("unknown query parameter `{key}`")));
    }
    let guard = lock_fixture(&state.fixture);
    let events = match params.get("subject") {
        Some(subject) => guard.audit.for_subject(subject),
        None => guard.audit.events(),
    }
    .map_err(audit_status)?;
    Ok(events.iter().map(audit_event_value).collect())
}

enum AuditTransform {
    Restore,
    Replay,
}

async fn audit_restore(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    match transform_event(&state, &id, &body, AuditTransform::Restore) {
        Ok(target) => json_response(StatusCode::OK, json!({ "target": target })),
        Err((status, message)) => json_error(status, message),
    }
}

async fn audit_replay(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    match transform_event(&state, &id, &body, AuditTransform::Replay) {
        Ok(target) => json_response(StatusCode::OK, json!({ "target": target })),
        Err((status, message)) => json_error(status, message),
    }
}

fn transform_event(
    state: &AppState,
    id_text: &str,
    body: &Bytes,
    transform: AuditTransform,
) -> ApiResult<Value> {
    let Some(id) = id_text.parse::<u64>().ok() else {
        return Err(not_found());
    };
    let event = {
        let guard = lock_fixture(&state.fixture);
        guard
            .audit
            .events()
            .map_err(audit_status)?
            .into_iter()
            .find(|event| event.id == id)
    };
    let Some(event) = event else {
        return Err(not_found());
    };
    let object = parse_object_body(body)?;
    check_allowed(&object, &["target"])?;
    let target = object
        .get("target")
        .ok_or_else(|| bad("`target` is required"))?;
    let Some(mut target) = target.as_object().cloned() else {
        return Err(bad("`target` must be an object"));
    };
    match transform {
        AuditTransform::Restore => iron::audit::restore(&event, &mut target),
        AuditTransform::Replay => iron::audit::replay(&event, &mut target),
    }
    Ok(Value::Object(target))
}

async fn conformance_audit(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let guard = lock_fixture(&state.fixture);
    match guard.audit.events().map_err(audit_status) {
        Ok(events) => {
            let events: Vec<Value> = events.iter().map(audit_event_value).collect();
            json_response(StatusCode::OK, Value::Array(events))
        }
        Err((status, message)) => json_error(status, message),
    }
}

async fn conformance_audit_clear(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let result = (|| -> ApiResult<usize> {
        let guard = lock_fixture(&state.fixture);
        let cleared = guard.audit.len().map_err(audit_status)?;
        guard.audit.clear().map_err(audit_status)?;
        Ok(cleared)
    })();
    match result {
        Ok(cleared) => json_response(StatusCode::OK, json!({ "cleared": cleared })),
        Err((status, message)) => json_error(status, message),
    }
}
