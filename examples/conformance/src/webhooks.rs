//! Webhooks host adapter routes for fixture spec v5.
//!
//! The routes expose the host-owned webhook endpoint registry, event store,
//! replay guard, delivery log and retry policy built on `iron::webhooks`
//! (`iron_webhooks`). Time-based operations use the fixture test clock.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use iron::webhooks::{
    Delivery, DeliveryAttempt, DeliveryState, Endpoint, Error as WebhookError, Event,
    InMemoryDeliveryLog, ReplayGuard, RetryPolicy, Secret, DEFAULT_DELIVERY_CAPACITY,
    DEFAULT_REPLAY_CAPACITY, DEFAULT_REPLAY_WINDOW_MS,
};
use serde_json::{json, Map, Value};

use crate::fixture::{
    check_allowed_fields, json_error, json_response, lock_fixture, parse_json_object, AppState,
};

type ApiError = (StatusCode, String);
type ApiResult<T> = Result<T, ApiError>;

struct Inner {
    endpoints: BTreeMap<String, Endpoint>,
    events: BTreeMap<String, Event>,
    log: InMemoryDeliveryLog,
    capacity: usize,
    policies: BTreeMap<String, RetryPolicy>,
    guard: ReplayGuard,
    guard_window_ms: u64,
    guard_capacity: usize,
}

/// Host-owned webhook state shared by the adapter routes.
pub(crate) struct WebhooksState {
    inner: Mutex<Inner>,
}

impl WebhooksState {
    /// Empty endpoint and event stores, a default delivery log and replay guard.
    pub fn new() -> Self {
        WebhooksState {
            inner: Mutex::new(Inner::new()),
        }
    }

    /// Clear endpoints, events, deliveries, policies and reset the guard.
    pub fn clear(&self) {
        let mut guard = self.lock();
        *guard = Inner::new();
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Inner {
    fn new() -> Self {
        Inner {
            endpoints: BTreeMap::new(),
            events: BTreeMap::new(),
            log: InMemoryDeliveryLog::new(DEFAULT_DELIVERY_CAPACITY)
                .expect("the default delivery capacity is non-zero"),
            capacity: DEFAULT_DELIVERY_CAPACITY,
            policies: BTreeMap::new(),
            guard: ReplayGuard::new(DEFAULT_REPLAY_WINDOW_MS, DEFAULT_REPLAY_CAPACITY)
                .expect("the default replay guard capacity is non-zero"),
            guard_window_ms: DEFAULT_REPLAY_WINDOW_MS,
            guard_capacity: DEFAULT_REPLAY_CAPACITY,
        }
    }
}

/// The `/webhooks/*` adapter routes. `/webhooks/test` stays in the main router.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/webhooks/endpoints",
            get(endpoints_list).post(endpoints_create),
        )
        .route("/webhooks/endpoints/{id}", get(endpoint_get))
        .route("/webhooks/events", get(events_list).post(events_create))
        .route("/webhooks/events/{id}", get(event_get))
        .route("/webhooks/sign", post(sign_event))
        .route("/webhooks/verify", post(verify_signature))
        .route("/webhooks/guard", get(guard_get).put(guard_put))
        .route("/webhooks/guard/check", post(guard_check))
        .route("/webhooks/log", get(log_get).put(log_put))
        .route("/webhooks/retry", post(retry_schedule))
        .route(
            "/webhooks/deliveries",
            get(deliveries_list).post(deliveries_create),
        )
        .route("/webhooks/deliveries/{id}", get(delivery_get))
        .route(
            "/webhooks/deliveries/{id}/in-flight",
            post(delivery_in_flight),
        )
        .route("/webhooks/deliveries/{id}/attempts", post(delivery_attempt))
        .route("/webhooks/deliveries/{id}/replay", post(delivery_replay))
}

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

fn webhook_error(error: WebhookError) -> ApiError {
    let status = match error {
        WebhookError::UnknownDelivery => StatusCode::NOT_FOUND,
        WebhookError::DuplicateDelivery
        | WebhookError::NotReplayable
        | WebhookError::OutOfOrderAttempt
        | WebhookError::DeliveryCapacity
        | WebhookError::Replay
        | WebhookError::ReplayCapacity => StatusCode::CONFLICT,
        _ => StatusCode::BAD_REQUEST,
    };
    (status, error.to_string())
}

fn clock_ms(clock: i64) -> ApiResult<u64> {
    u64::try_from(clock)
        .ok()
        .and_then(|seconds| seconds.checked_mul(1000))
        .ok_or_else(|| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "test clock is out of webhook timestamp range".to_string(),
            )
        })
}

fn now_ms(state: &AppState) -> ApiResult<u64> {
    let guard = lock_fixture(&state.fixture);
    clock_ms(guard.clock)
}

fn required_string(object: &Map<String, Value>, name: &str) -> ApiResult<String> {
    match object.get(name) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(bad(format!("`{name}` must be a string"))),
        None => Err(bad(format!("`{name}` is required"))),
    }
}

fn required_u64(object: &Map<String, Value>, name: &str) -> ApiResult<u64> {
    match object.get(name) {
        Some(value) => value
            .as_u64()
            .ok_or_else(|| bad(format!("`{name}` must be a non-negative integer"))),
        None => Err(bad(format!("`{name}` is required"))),
    }
}

fn required_u32(object: &Map<String, Value>, name: &str) -> ApiResult<u32> {
    let value = required_u64(object, name)?;
    u32::try_from(value).map_err(|_| bad(format!("`{name}` is out of range")))
}

fn optional_u64(object: &Map<String, Value>, name: &str) -> ApiResult<Option<u64>> {
    match object.get(name) {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| bad(format!("`{name}` must be a non-negative integer"))),
    }
}

fn endpoint_json(endpoint: &Endpoint) -> Value {
    json!({
        "id": endpoint.id(),
        "url": endpoint.url(),
    })
}

fn event_json(event: &Event) -> Value {
    json!({
        "id": event.id(),
        "topic": event.topic(),
        "payload": String::from_utf8_lossy(event.payload()),
        "created_at_ms": event.created_at_ms(),
    })
}

fn attempt_json(attempt: &DeliveryAttempt) -> Value {
    json!({
        "number": attempt.number,
        "at_ms": attempt.at_ms,
        "status": attempt.status,
        "error": attempt.error,
    })
}

fn delivery_json(delivery: &Delivery) -> Value {
    let state = match delivery.state {
        DeliveryState::Queued => "queued",
        DeliveryState::InFlight => "in_flight",
        DeliveryState::Delivered => "delivered",
        DeliveryState::Failed => "failed",
        DeliveryState::DeadLetter => "dead_letter",
    };
    json!({
        "id": delivery.id,
        "event_id": delivery.event_id,
        "endpoint_id": delivery.endpoint_id,
        "state": state,
        "attempts": delivery.attempts.iter().map(attempt_json).collect::<Vec<_>>(),
        "next_attempt_at_ms": delivery.next_attempt_at_ms,
        "created_at_ms": delivery.created_at_ms,
        "replayed": delivery.replayed,
    })
}

fn guard_json(window_ms: u64, capacity: usize, len: usize) -> Value {
    json!({
        "window_ms": window_ms,
        "capacity": capacity,
        "len": len,
    })
}

fn parse_policy(value: &Value) -> ApiResult<RetryPolicy> {
    let Some(object) = value.as_object() else {
        return Err(bad("`policy` must be an object"));
    };
    check_allowed_fields(object, &["max_attempts", "base_delay_ms", "max_delay_ms"])?;
    let max_attempts = required_u32(object, "max_attempts")?;
    let base_delay_ms = required_u64(object, "base_delay_ms")?;
    let max_delay_ms = required_u64(object, "max_delay_ms")?;
    RetryPolicy::new(max_attempts, base_delay_ms, max_delay_ms).map_err(webhook_error)
}

fn validate_resource_id(kind: &str, id: &str) -> ApiResult<()> {
    if id.contains('/') {
        return Err(bad(format!("`{kind}` must not contain `/`")));
    }
    Ok(())
}

async fn endpoints_list(State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.webhooks.lock();
    let endpoints: Vec<Value> = guard.endpoints.values().map(endpoint_json).collect();
    json_response(StatusCode::OK, json!({ "endpoints": endpoints }))
}

async fn endpoints_create(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["id", "url", "secret"])?;
        let id = required_string(&object, "id")?;
        let url = required_string(&object, "url")?;
        let secret_text = required_string(&object, "secret")?;
        let secret = Secret::new(secret_text).map_err(webhook_error)?;
        let endpoint = Endpoint::new(id, url, secret).map_err(webhook_error)?;
        validate_resource_id("id", endpoint.id())?;
        let value = endpoint_json(&endpoint);
        let mut guard = state.fixture.webhooks.lock();
        if guard.endpoints.contains_key(endpoint.id()) {
            return Err((
                StatusCode::CONFLICT,
                format!("endpoint `{}` already exists", endpoint.id()),
            ));
        }
        guard.endpoints.insert(endpoint.id().to_string(), endpoint);
        Ok(value)
    })();
    match result {
        Ok(endpoint) => json_response(StatusCode::CREATED, json!({ "endpoint": endpoint })),
        Err((status, message)) => json_error(status, message),
    }
}

async fn endpoint_get(Path(id): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.webhooks.lock();
    match guard.endpoints.get(&id) {
        Some(endpoint) => json_response(
            StatusCode::OK,
            json!({ "endpoint": endpoint_json(endpoint) }),
        ),
        None => json_error(
            StatusCode::NOT_FOUND,
            format!("endpoint `{id}` does not exist"),
        ),
    }
}

async fn events_list(State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.webhooks.lock();
    let events: Vec<Value> = guard.events.values().map(event_json).collect();
    json_response(StatusCode::OK, json!({ "events": events }))
}

async fn events_create(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["id", "topic", "payload", "created_at_ms"])?;
        let id = required_string(&object, "id")?;
        let topic = required_string(&object, "topic")?;
        let payload = required_string(&object, "payload")?;
        let created_at_ms = match optional_u64(&object, "created_at_ms")? {
            Some(value) => value,
            None => now_ms(&state)?,
        };
        let event =
            Event::new(id, topic, payload.into_bytes(), created_at_ms).map_err(webhook_error)?;
        validate_resource_id("id", event.id())?;
        let value = event_json(&event);
        let mut guard = state.fixture.webhooks.lock();
        if guard.events.contains_key(event.id()) {
            return Err((
                StatusCode::CONFLICT,
                format!("event `{}` already exists", event.id()),
            ));
        }
        guard.events.insert(event.id().to_string(), event);
        Ok(value)
    })();
    match result {
        Ok(event) => json_response(StatusCode::CREATED, json!({ "event": event })),
        Err((status, message)) => json_error(status, message),
    }
}

async fn event_get(Path(id): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.webhooks.lock();
    match guard.events.get(&id) {
        Some(event) => json_response(StatusCode::OK, json!({ "event": event_json(event) })),
        None => json_error(
            StatusCode::NOT_FOUND,
            format!("event `{id}` does not exist"),
        ),
    }
}

async fn sign_event(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["endpoint_id", "event_id"])?;
        let endpoint_id = required_string(&object, "endpoint_id")?;
        let event_id = required_string(&object, "event_id")?;
        let guard = state.fixture.webhooks.lock();
        let endpoint = guard.endpoints.get(&endpoint_id).ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("endpoint `{endpoint_id}` does not exist"),
            )
        })?;
        let event = guard.events.get(&event_id).ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("event `{event_id}` does not exist"),
            )
        })?;
        Ok(json!({
            "header": event.signature_header(endpoint),
            "timestamp_ms": event.created_at_ms(),
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn verify_signature(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["endpoint_id", "header", "body", "window_ms"])?;
        let endpoint_id = required_string(&object, "endpoint_id")?;
        let header = required_string(&object, "header")?;
        let payload = required_string(&object, "body")?;
        let window_ms = optional_u64(&object, "window_ms")?.unwrap_or(DEFAULT_REPLAY_WINDOW_MS);
        let now = now_ms(&state)?;
        let guard = state.fixture.webhooks.lock();
        let endpoint = guard.endpoints.get(&endpoint_id).ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("endpoint `{endpoint_id}` does not exist"),
            )
        })?;
        let verified = iron::webhooks::verify_header(
            endpoint.secret(),
            &header,
            payload.as_bytes(),
            now,
            window_ms,
        )
        .map_err(webhook_error)?;
        Ok(json!({
            "verified": true,
            "timestamp_ms": verified.timestamp_ms,
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn guard_get(State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.webhooks.lock();
    json_response(
        StatusCode::OK,
        json!({ "guard": guard_json(guard.guard_window_ms, guard.guard_capacity, guard.guard.len()) }),
    )
}

async fn guard_put(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["window_ms", "capacity"])?;
        let window_ms = required_u64(&object, "window_ms")?;
        let capacity_u64 = required_u64(&object, "capacity")?;
        let capacity =
            usize::try_from(capacity_u64).map_err(|_| bad("`capacity` is out of range"))?;
        let replay = ReplayGuard::new(window_ms, capacity).map_err(|error| {
            if matches!(error, WebhookError::ReplayCapacity) {
                bad(error.to_string())
            } else {
                webhook_error(error)
            }
        })?;
        let mut guard = state.fixture.webhooks.lock();
        guard.guard = replay;
        guard.guard_window_ms = window_ms;
        guard.guard_capacity = capacity;
        Ok(json!({
            "guard": guard_json(guard.guard_window_ms, guard.guard_capacity, guard.guard.len()),
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn guard_check(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["key"])?;
        let key = required_string(&object, "key")?;
        let now = now_ms(&state)?;
        let guard = state.fixture.webhooks.lock();
        guard
            .guard
            .check_and_record(&key, now)
            .map_err(webhook_error)?;
        Ok(json!({
            "accepted": true,
            "len": guard.guard.len(),
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn log_get(State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.webhooks.lock();
    json_response(
        StatusCode::OK,
        json!({
            "log": {
                "capacity": guard.capacity,
                "len": guard.log.len(),
            }
        }),
    )
}

async fn log_put(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["capacity"])?;
        let capacity_u64 = required_u64(&object, "capacity")?;
        let capacity =
            usize::try_from(capacity_u64).map_err(|_| bad("`capacity` is out of range"))?;
        let log = InMemoryDeliveryLog::new(capacity).map_err(|error| {
            if matches!(error, WebhookError::DeliveryCapacity) {
                bad(error.to_string())
            } else {
                webhook_error(error)
            }
        })?;
        let mut guard = state.fixture.webhooks.lock();
        guard.log = log;
        guard.capacity = capacity;
        guard.policies.clear();
        Ok(json!({
            "log": {
                "capacity": guard.capacity,
                "len": guard.log.len(),
            }
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn retry_schedule(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(
            &object,
            &[
                "max_attempts",
                "base_delay_ms",
                "max_delay_ms",
                "failed_attempts",
            ],
        )?;
        let max_attempts = required_u32(&object, "max_attempts")?;
        let base_delay_ms = required_u64(&object, "base_delay_ms")?;
        let max_delay_ms = required_u64(&object, "max_delay_ms")?;
        let attempts_value = object
            .get("failed_attempts")
            .ok_or_else(|| bad("`failed_attempts` is required"))?;
        let attempts = attempts_value
            .as_array()
            .ok_or_else(|| bad("`failed_attempts` must be an array of integers"))?;
        let mut failed_attempts = Vec::with_capacity(attempts.len());
        for attempt in attempts {
            let value = attempt.as_u64().ok_or_else(|| {
                bad("`failed_attempts` must be an array of non-negative integers")
            })?;
            let value =
                u32::try_from(value).map_err(|_| bad("`failed_attempts` entry is out of range"))?;
            failed_attempts.push(value);
        }
        let policy =
            RetryPolicy::new(max_attempts, base_delay_ms, max_delay_ms).map_err(webhook_error)?;
        let now = now_ms(&state)?;
        let delays: Vec<Value> = failed_attempts
            .iter()
            .map(|attempt| match policy.delay_after(*attempt) {
                Some(delay) => json!(delay),
                None => Value::Null,
            })
            .collect();
        let next_attempts: Vec<Value> = failed_attempts
            .iter()
            .map(|attempt| match policy.next_attempt_at(*attempt, now) {
                Some(next) => json!(next),
                None => Value::Null,
            })
            .collect();
        Ok(json!({
            "delays": delays,
            "next_attempt_at_ms": next_attempts,
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn deliveries_list(State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.webhooks.lock();
    let deliveries: Vec<Value> = guard.log.list().iter().map(delivery_json).collect();
    json_response(StatusCode::OK, json!({ "deliveries": deliveries }))
}

async fn deliveries_create(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["event_id", "endpoint_id", "policy"])?;
        let event_id = required_string(&object, "event_id")?;
        let endpoint_id = required_string(&object, "endpoint_id")?;
        let policy = match object.get("policy") {
            Some(value) => parse_policy(value)?,
            None => RetryPolicy::default(),
        };
        let now = now_ms(&state)?;
        let mut guard = state.fixture.webhooks.lock();
        let event = guard.events.get(&event_id).ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("event `{event_id}` does not exist"),
            )
        })?;
        let endpoint = guard.endpoints.get(&endpoint_id).ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("endpoint `{endpoint_id}` does not exist"),
            )
        })?;
        let delivery = guard
            .log
            .enqueue(event, endpoint, now)
            .map_err(webhook_error)?;
        guard.policies.insert(delivery.id.clone(), policy);
        Ok(delivery_json(&delivery))
    })();
    match result {
        Ok(delivery) => json_response(StatusCode::CREATED, json!({ "delivery": delivery })),
        Err((status, message)) => json_error(status, message),
    }
}

async fn delivery_get(Path(id): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.webhooks.lock();
    match guard.log.get(&id) {
        Some(delivery) => json_response(
            StatusCode::OK,
            json!({ "delivery": delivery_json(&delivery) }),
        ),
        None => json_error(
            StatusCode::NOT_FOUND,
            WebhookError::UnknownDelivery.to_string(),
        ),
    }
}

async fn delivery_in_flight(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let guard = state.fixture.webhooks.lock();
    match guard.log.mark_in_flight(&id) {
        Ok(delivery) => json_response(
            StatusCode::OK,
            json!({ "delivery": delivery_json(&delivery) }),
        ),
        Err(error) => {
            let (status, message) = webhook_error(error);
            json_error(status, message)
        }
    }
}

async fn delivery_attempt(
    Path(id): Path<String>,
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["number", "status", "error"])?;
        let number = required_u32(&object, "number")?;
        let status = match object.get("status") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let raw = value
                    .as_u64()
                    .ok_or_else(|| bad("`status` must be an integer from 0 to 65535"))?;
                let status = u16::try_from(raw)
                    .map_err(|_| bad("`status` must be an integer from 0 to 65535"))?;
                Some(status)
            }
        };
        let error = match object.get("error") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => return Err(bad("`error` must be a string or null")),
        };
        let now = now_ms(&state)?;
        let guard = state.fixture.webhooks.lock();
        let policy = guard.policies.get(&id).copied().unwrap_or_default();
        let attempt = DeliveryAttempt::new(number, now, status, error);
        let delivery = guard
            .log
            .record_attempt(&id, attempt, &policy)
            .map_err(webhook_error)?;
        Ok(delivery_json(&delivery))
    })();
    match result {
        Ok(delivery) => json_response(StatusCode::OK, json!({ "delivery": delivery })),
        Err((status, message)) => json_error(status, message),
    }
}

async fn delivery_replay(Path(id): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let result = (|| {
        let now = now_ms(&state)?;
        let guard = state.fixture.webhooks.lock();
        let delivery = guard.log.replay(&id, now).map_err(webhook_error)?;
        Ok(delivery_json(&delivery))
    })();
    match result {
        Ok(delivery) => json_response(StatusCode::OK, json!({ "delivery": delivery })),
        Err((status, message)) => json_error(status, message),
    }
}
