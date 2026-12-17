//! HTTP routes for the SaaS proof app.
//!
//! The app mounts one axum router onto an iron `Application`. Tenant
//! resolution uses the same `MemoryTenantStore` and `TenantResolver` installed
//! on the iron host, and `/tenant/probe` is an ordinary iron controller that
//! calls `Context::require_tenant()` to prove the host sees the same tenants.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response as AxumResponse};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use iron::prelude::*;
use iron_policy::{authorize, Action, Policy};
use iron_tenancy::{TenantContext, TenantStore};
use serde_json::{json, Map, Value};

use crate::policy::{Actor, Project, ProjectPolicy, Role};
use crate::state::{delivery_json, AttemptError, ReceiveError, SaasState};

type ApiResult<T> = std::result::Result<T, ApiError>;

/// JSON error response used by the proof app's HTTP handlers.
#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            message: message.into(),
        }
    }

    fn bad(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, message)
    }

    fn unauthorized(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::UNAUTHORIZED, message)
    }

    fn forbidden(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::FORBIDDEN, message)
    }

    fn not_found(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, message)
    }

    fn conflict(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::CONFLICT, message)
    }

    fn internal(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> AxumResponse {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

impl From<iron_policy::Denied> for ApiError {
    fn from(denied: iron_policy::Denied) -> ApiError {
        ApiError::forbidden(denied.to_string())
    }
}

/// An iron controller that uses the framework's `Context::require_tenant`.
///
/// This route checks that the tenant store and resolver configured on the
/// iron host are the same ones the mounted proof routes use.
pub struct TenantProbe {
    ctx: Context,
}

#[iron::controller]
impl TenantProbe {
    async fn index(&mut self) -> iron::Result<Response> {
        let tenant = self.ctx.require_tenant()?;
        Response::json(&json!({
            "tenant": tenant.id().as_str(),
            "name": tenant.tenant().name(),
        }))
    }
}

/// The proof app's mounted router.
pub fn router(state: Arc<SaasState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/projects", get(index_projects).post(create_project))
        .route(
            "/projects/{id}",
            get(show_project)
                .patch(update_project)
                .delete(delete_project),
        )
        .route("/webhooks/endpoint", put(register_endpoint))
        .route("/webhooks/receive", post(receive_webhook))
        .route("/webhooks/deliveries", get(list_deliveries))
        .route("/webhooks/events/latest", get(latest_event))
        .route(
            "/webhooks/deliveries/{id}/attempt",
            post(record_delivery_attempt),
        )
        .route("/internal/jobs/drain", post(internal_drain))
        .route("/internal/schedule/tick", post(internal_tick))
        .route("/internal/job-runs", get(internal_job_runs))
        .route("/internal/schedule-runs", get(internal_schedule_runs))
        .with_state(state)
}

fn tenant_error(error: iron_tenancy::Error) -> ApiError {
    match error {
        iron_tenancy::Error::MissingTenant | iron_tenancy::Error::UnknownTenant(_) => {
            ApiError::not_found("tenant not found")
        }
        iron_tenancy::Error::DisabledTenant(_) => ApiError::forbidden("tenant is disabled"),
        iron_tenancy::Error::StoreUnavailable => {
            ApiError::internal("the tenant store is unavailable")
        }
        other => ApiError::bad(other.to_string()),
    }
}

fn require_tenant(state: &SaasState, headers: &HeaderMap, path: &str) -> ApiResult<TenantContext> {
    state.resolve_tenant(headers, path).map_err(tenant_error)
}

fn require_actor(headers: &HeaderMap, tenant: &str) -> ApiResult<Actor> {
    let user = headers
        .get("x-user")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::unauthorized("missing x-user header"))?;
    if user.len() > 128 {
        return Err(ApiError::bad("x-user must be at most 128 bytes"));
    }
    let role_raw = headers
        .get("x-role")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .ok_or_else(|| ApiError::unauthorized("missing x-role header"))?;
    let role =
        Role::parse(role_raw).ok_or_else(|| ApiError::bad("x-role must be admin or member"))?;
    Ok(Actor {
        id: user.to_string(),
        role,
        tenant: tenant.to_string(),
    })
}

fn require_admin(actor: &Actor) -> ApiResult<()> {
    if actor.role == Role::Admin {
        Ok(())
    } else {
        Err(ApiError::forbidden("this action requires the admin role"))
    }
}

fn parse_json_object(body: &[u8]) -> ApiResult<Map<String, Value>> {
    let value: Value =
        serde_json::from_slice(body).map_err(|_| ApiError::bad("invalid JSON body"))?;
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(ApiError::bad("body must be a JSON object")),
    }
}

fn check_fields(object: &Map<String, Value>, allowed: &[&str]) -> ApiResult<()> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(ApiError::bad(format!("unknown field `{key}`")));
    }
    Ok(())
}

fn required_string(object: &Map<String, Value>, field: &str) -> ApiResult<String> {
    match object.get(field) {
        Some(Value::String(value)) => Ok(value.clone()),
        Some(_) => Err(ApiError::bad(format!("`{field}` must be a string"))),
        None => Err(ApiError::bad(format!("`{field}` is required"))),
    }
}

fn required_name(object: &Map<String, Value>) -> ApiResult<String> {
    let name = required_string(object, "name")?;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad("`name` must not be empty"));
    }
    if trimmed.len() > 120 {
        return Err(ApiError::bad("`name` must be at most 120 bytes"));
    }
    Ok(trimmed.to_string())
}

fn parse_positive_id(raw: &str) -> ApiResult<i64> {
    let id: i64 = raw
        .parse()
        .map_err(|_| ApiError::bad("project id must be a positive integer"))?;
    if id <= 0 {
        return Err(ApiError::bad("project id must be a positive integer"));
    }
    Ok(id)
}

fn project_json(project: &Project) -> Value {
    json!({
        "id": project.id,
        "tenant": project.tenant,
        "name": project.name,
        "owner": project.owner,
        "status": project.status,
    })
}

fn require_internal(state: &SaasState, headers: &HeaderMap) -> ApiResult<()> {
    let token = headers
        .get("x-internal-token")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::unauthorized("missing x-internal-token header"))?;
    if !constant_time_eq(token.as_bytes(), state.internal_token().as_bytes()) {
        return Err(ApiError::unauthorized("invalid internal token"));
    }
    Ok(())
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let max = left.len().max(right.len());
    let mut difference = left.len() ^ right.len();
    for index in 0..max {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        difference |= usize::from(a ^ b);
    }
    difference == 0
}

fn index_project_draft(tenant: &str, actor: &Actor) -> Project {
    Project {
        id: 0,
        tenant: tenant.to_string(),
        name: String::new(),
        owner: actor.id.clone(),
        status: String::new(),
    }
}

async fn health(State(state): State<Arc<SaasState>>) -> AxumResponse {
    let names: Vec<String> = state
        .tenants()
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|tenant| tenant.id().as_str().to_string())
        .collect();
    Json(json!({
        "status": "ok",
        "service": "saas",
        "tenants": names,
    }))
    .into_response()
}

async fn index_projects(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/projects")?;
    let tenant = ctx.id().as_str();
    let actor = require_actor(&headers, tenant)?;
    let policy = ProjectPolicy::new(&actor);
    authorize(&policy, Action::Index, &index_project_draft(tenant, &actor))?;
    let visible = policy.scope(state.list_projects(tenant));
    let projects: Vec<Value> = visible.iter().map(project_json).collect();
    Ok(Json(json!({ "tenant": tenant, "projects": projects })).into_response())
}

async fn create_project(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/projects")?;
    let tenant = ctx.id().as_str().to_string();
    let actor = require_actor(&headers, &tenant)?;
    let object = parse_json_object(&body)?;
    check_fields(&object, &["name"])?;
    let name = required_name(&object)?;

    let policy = ProjectPolicy::new(&actor);
    let draft = Project {
        id: 0,
        tenant: tenant.clone(),
        name: name.clone(),
        owner: actor.id.clone(),
        status: "provisioning".to_string(),
    };
    authorize(&policy, Action::Create, &draft)?;

    let project = state.insert_project(&actor, &name);
    if let Err(error) = state.enqueue_provision(&project) {
        state.delete_project(&tenant, project.id);
        return Err(ApiError::internal(format!(
            "enqueue provisioning job failed: {}",
            error.message()
        )));
    }
    if let Err(error) = state.emit_event(&tenant, "project.created", &project_json(&project)) {
        return Err(ApiError::internal(format!(
            "emit project.created event failed: {}",
            error.message()
        )));
    }
    Ok((
        StatusCode::CREATED,
        Json(json!({ "tenant": tenant, "project": project_json(&project) })),
    )
        .into_response())
}

async fn show_project(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/projects")?;
    let tenant = ctx.id().as_str().to_string();
    let actor = require_actor(&headers, &tenant)?;
    let id = parse_positive_id(&raw_id)?;
    let project = state
        .get_project(&tenant, id)
        .ok_or_else(|| ApiError::not_found("project not found"))?;
    let policy = ProjectPolicy::new(&actor);
    authorize(&policy, Action::Show, &project)?;
    Ok(Json(json!({ "tenant": tenant, "project": project_json(&project) })).into_response())
}

async fn update_project(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    body: Bytes,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/projects")?;
    let tenant = ctx.id().as_str().to_string();
    let actor = require_actor(&headers, &tenant)?;
    let id = parse_positive_id(&raw_id)?;
    let project = state
        .get_project(&tenant, id)
        .ok_or_else(|| ApiError::not_found("project not found"))?;
    let policy = ProjectPolicy::new(&actor);
    authorize(&policy, Action::Update, &project)?;
    let object = parse_json_object(&body)?;
    check_fields(&object, &["name"])?;
    let name = required_name(&object)?;
    let updated = state
        .rename_project(&tenant, id, &name)
        .ok_or_else(|| ApiError::not_found("project not found"))?;
    if let Err(error) = state.emit_event(&tenant, "project.updated", &project_json(&updated)) {
        return Err(ApiError::internal(format!(
            "emit project.updated event failed: {}",
            error.message()
        )));
    }
    Ok(Json(json!({ "tenant": tenant, "project": project_json(&updated) })).into_response())
}

async fn delete_project(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/projects")?;
    let tenant = ctx.id().as_str().to_string();
    let actor = require_actor(&headers, &tenant)?;
    let id = parse_positive_id(&raw_id)?;
    let project = state
        .get_project(&tenant, id)
        .ok_or_else(|| ApiError::not_found("project not found"))?;
    let policy = ProjectPolicy::new(&actor);
    authorize(&policy, Action::Destroy, &project)?;
    let removed = state
        .delete_project(&tenant, id)
        .ok_or_else(|| ApiError::not_found("project not found"))?;
    if let Err(error) = state.emit_event(&tenant, "project.deleted", &project_json(&removed)) {
        return Err(ApiError::internal(format!(
            "emit project.deleted event failed: {}",
            error.message()
        )));
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn register_endpoint(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/webhooks/endpoint")?;
    let tenant = ctx.id().as_str().to_string();
    let actor = require_actor(&headers, &tenant)?;
    require_admin(&actor)?;
    let object = parse_json_object(&body)?;
    check_fields(&object, &["url", "secret"])?;
    let url = required_string(&object, "url")?;
    let secret = required_string(&object, "secret")?;
    let endpoint = state
        .register_endpoint(&tenant, &url, &secret)
        .map_err(|error| ApiError::bad(error.to_string()))?;
    Ok(Json(json!({
        "tenant": tenant,
        "endpoint": {
            "id": endpoint.id(),
            "url": endpoint.url(),
        }
    }))
    .into_response())
}

async fn receive_webhook(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/webhooks/receive")?;
    let tenant = ctx.id().as_str().to_string();
    let event_id = headers
        .get("x-webhook-event-id")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::bad("missing x-webhook-event-id header"))?
        .to_string();
    let signature = headers
        .get("x-webhook-signature")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::bad("missing x-webhook-signature header"))?
        .to_string();
    match state.receive_webhook(&tenant, &event_id, &signature, &body) {
        Ok(accepted) => Ok(Json(json!({
            "accepted": true,
            "tenant": accepted.tenant,
            "event_id": accepted.event_id,
            "topic": accepted.topic,
        }))
        .into_response()),
        Err(ReceiveError::NoEndpoint) => {
            Err(ApiError::not_found("no webhook endpoint for this tenant"))
        }
        Err(ReceiveError::Invalid(message)) => {
            Err(ApiError::new(StatusCode::UNAUTHORIZED, message))
        }
        Err(ReceiveError::BadPayload(message)) => Err(ApiError::bad(message)),
        Err(ReceiveError::Replay) => Err(ApiError::conflict("webhook event was already received")),
        Err(ReceiveError::GuardUnavailable) => Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "replay guard is unavailable",
        )),
        Err(ReceiveError::Internal(message)) => Err(ApiError::internal(message)),
    }
}

async fn list_deliveries(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/webhooks/deliveries")?;
    let tenant = ctx.id().as_str().to_string();
    let actor = require_actor(&headers, &tenant)?;
    require_admin(&actor)?;
    let deliveries: Vec<Value> = state
        .deliveries_for(&tenant)
        .iter()
        .map(delivery_json)
        .collect();
    Ok(Json(json!({ "tenant": tenant, "deliveries": deliveries })).into_response())
}

async fn latest_event(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/webhooks/events/latest")?;
    let tenant = ctx.id().as_str().to_string();
    let actor = require_actor(&headers, &tenant)?;
    require_admin(&actor)?;
    let event = state
        .latest_event(&tenant)
        .ok_or_else(|| ApiError::not_found("no webhook event has been emitted for this tenant"))?;
    Ok(Json(json!({ "tenant": tenant, "event": event })).into_response())
}

async fn record_delivery_attempt(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
    Path(delivery_id): Path<String>,
    body: Bytes,
) -> ApiResult<AxumResponse> {
    let ctx = require_tenant(&state, &headers, "/webhooks/deliveries/attempt")?;
    let tenant = ctx.id().as_str().to_string();
    let actor = require_actor(&headers, &tenant)?;
    require_admin(&actor)?;
    let object = parse_json_object(&body)?;
    check_fields(&object, &["status", "now_ms"])?;
    let status = object
        .get("status")
        .and_then(Value::as_u64)
        .ok_or_else(|| ApiError::bad("`status` is required and must be an integer"))?;
    let status = u16::try_from(status)
        .ok()
        .filter(|status| (100..=599).contains(status))
        .ok_or_else(|| ApiError::bad("`status` must be an HTTP status between 100 and 599"))?;
    let now_ms = match object.get("now_ms") {
        Some(Value::Number(number)) => number
            .as_u64()
            .ok_or_else(|| ApiError::bad("`now_ms` must be a non-negative integer"))?,
        Some(_) => return Err(ApiError::bad("`now_ms` must be a non-negative integer")),
        None => state.now_ms(),
    };
    match state.attempt_delivery(&tenant, &delivery_id, status, now_ms) {
        Ok(delivery) => Ok(
            Json(json!({ "tenant": tenant, "delivery": delivery_json(&delivery) })).into_response(),
        ),
        Err(AttemptError::UnknownDelivery) => Err(ApiError::not_found("delivery not found")),
        Err(AttemptError::Terminal) => Err(ApiError::conflict("delivery is already terminal")),
        Err(AttemptError::Conflict(message)) => Err(ApiError::conflict(message)),
        Err(AttemptError::Internal(message)) => Err(ApiError::internal(message)),
    }
}

async fn internal_drain(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
) -> ApiResult<AxumResponse> {
    require_internal(&state, &headers)?;
    let report = state.drain_jobs().await;
    Ok(Json(report).into_response())
}

async fn internal_tick(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<AxumResponse> {
    require_internal(&state, &headers)?;
    let object = parse_json_object(&body)?;
    check_fields(&object, &["now"])?;
    let now = object
        .get("now")
        .and_then(Value::as_i64)
        .ok_or_else(|| ApiError::bad("`now` is required and must be an integer"))?;
    let report = state
        .tick_schedules(now)
        .map_err(|error| ApiError::internal(error.message()))?;
    Ok(Json(
        serde_json::to_value(&report).map_err(|error| {
            ApiError::internal(format!("serialize tick report failed: {error}"))
        })?,
    )
    .into_response())
}

async fn internal_job_runs(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
) -> ApiResult<AxumResponse> {
    require_internal(&state, &headers)?;
    let runs = state
        .job_runs()
        .map_err(|error| ApiError::internal(error.message()))?;
    Ok(Json(json!({ "runs": runs })).into_response())
}

async fn internal_schedule_runs(
    State(state): State<Arc<SaasState>>,
    headers: HeaderMap,
) -> ApiResult<AxumResponse> {
    require_internal(&state, &headers)?;
    let runs = state
        .schedule_runs()
        .map_err(|error| ApiError::internal(error.message()))?;
    Ok(Json(json!({ "runs": runs })).into_response())
}
