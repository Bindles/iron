//! Flags host adapter routes for fixture spec v3 and v4.
//!
//! The routes define, list and evaluate flags in the host-owned flag store
//! shared with `Application::flags` and expose the core `iron_flags`
//! operations (insert, list, evaluate, kill switch) through HTTP.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::Router;
use iron::flags::{Flag, FlagProvider, MemoryFlags};
use serde_json::{json, Value};

use crate::fixture::{
    check_allowed_fields, json_error, json_response, parse_json_object, require_enabled, AppState,
};

type ApiResult<T> = Result<T, (StatusCode, String)>;

fn bad(message: impl Into<String>) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, message.into())
}

/// The `/flags` feature routes and `/__conformance/flags` test routes.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/flags", get(flags_list))
        .route("/flags/{name}", put(flags_upsert))
        .route("/flags/{name}/evaluate", get(flags_evaluate))
        .route("/__conformance/flags", get(conformance_flags))
        .route("/__conformance/flags/clear", post(conformance_flags_clear))
}

fn flag_value(flag: &Flag) -> Value {
    serde_json::to_value(flag).unwrap_or(Value::Null)
}

fn parse_definition(name: &str, body: &Bytes) -> ApiResult<Flag> {
    let object = parse_json_object(body)?;
    check_allowed_fields(
        &object,
        &["enabled", "percentage", "allow", "deny", "kill_switch"],
    )?;
    let mut flag = Flag::new(name).map_err(|error| bad(error.to_string()))?;
    if let Some(value) = object.get("enabled") {
        let enabled = value
            .as_bool()
            .ok_or_else(|| bad("`enabled` must be a boolean"))?;
        flag = flag.with_enabled(enabled);
    }
    if let Some(value) = object.get("percentage") {
        let percentage = value
            .as_u64()
            .filter(|percentage| *percentage <= 100)
            .and_then(|percentage| u8::try_from(percentage).ok())
            .ok_or_else(|| bad("`percentage` must be an integer from 0 to 100"))?;
        flag = flag
            .with_percentage(percentage)
            .map_err(|error| bad(error.to_string()))?;
    }
    for key in ["allow", "deny"] {
        let Some(value) = object.get(key) else {
            continue;
        };
        let items = value
            .as_array()
            .ok_or_else(|| bad(format!("`{key}` must be an array of strings")))?;
        for item in items {
            let subject = item
                .as_str()
                .ok_or_else(|| bad(format!("`{key}` must be an array of strings")))?;
            flag = if key == "allow" {
                flag.allow_subject(subject)
            } else {
                flag.deny_subject(subject)
            };
        }
    }
    if let Some(value) = object.get("kill_switch") {
        let kill_switch = value
            .as_bool()
            .ok_or_else(|| bad("`kill_switch` must be a boolean"))?;
        flag = flag.with_kill_switch(kill_switch);
    }
    Ok(flag)
}

async fn flags_list(State(state): State<Arc<AppState>>) -> Response {
    let guard = state
        .fixture
        .flags
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let flags: Vec<Value> = guard.iter().map(|(_, flag)| flag_value(flag)).collect();
    json_response(StatusCode::OK, json!({ "flags": flags }))
}

async fn flags_upsert(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
    body: Bytes,
) -> Response {
    let flag = match parse_definition(&name, &body) {
        Ok(flag) => flag,
        Err((status, message)) => return json_error(status, message),
    };
    {
        let mut guard = state
            .fixture
            .flags
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(flag.clone());
    }
    json_response(StatusCode::OK, json!({ "flag": flag_value(&flag) }))
}

async fn flags_evaluate(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    if let Some(key) = params.keys().find(|key| key.as_str() != "subject") {
        return json_error(
            StatusCode::BAD_REQUEST,
            format!("unknown query parameter `{key}`"),
        );
    }
    let Some(subject) = params.get("subject") else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "`subject` query parameter is required",
        );
    };
    let guard = state
        .fixture
        .flags
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let evaluation = guard.evaluate(&name, subject);
    let value = serde_json::to_value(&evaluation).unwrap_or(Value::Null);
    json_response(StatusCode::OK, json!({ "evaluation": value }))
}

async fn conformance_flags(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let guard = state
        .fixture
        .flags
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let flags: Vec<Value> = guard.iter().map(|(_, flag)| flag_value(flag)).collect();
    json_response(StatusCode::OK, Value::Array(flags))
}

async fn conformance_flags_clear(State(state): State<Arc<AppState>>) -> Response {
    if let Some(response) = require_enabled(&state) {
        return response;
    }
    let cleared = {
        let mut guard = state
            .fixture
            .flags
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cleared = guard.len();
        *guard = MemoryFlags::new();
        cleared
    };
    json_response(StatusCode::OK, json!({ "cleared": cleared }))
}
