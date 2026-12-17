//! Tenancy host adapter routes for fixture spec v4.
//!
//! The routes expose the host-owned tenant registry and tenant-scoped item
//! store built on `iron::tenancy` (`iron_tenancy`). Resolution is fixed to the
//! spec contract: subdomains below `example.test` and the path prefix `t`, with
//! the host header winning over the path.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use iron::tenancy::{
    Error as TenancyError, MemoryTenantStore, Tenant, TenantContext, TenantId, TenantResolver,
    TenantStore,
};
use serde_json::{json, Map, Value};

use crate::fixture::{
    check_allowed_fields, json_error, json_response, parse_json_object, AppState,
};

type ApiError = (StatusCode, String);
type ApiResult<T> = Result<T, ApiError>;

const BASE_DOMAIN: &str = "example.test";
const PATH_PREFIX: &str = "t";
const MAX_ITEM_KEY_LEN: usize = 128;

struct Inner {
    store: MemoryTenantStore,
    items: BTreeMap<String, BTreeMap<String, String>>,
}

/// Host-owned tenancy state shared by the adapter routes.
pub(crate) struct TenancyState {
    inner: Mutex<Inner>,
}

impl TenancyState {
    /// A registry with no tenants and no items.
    pub fn new() -> Self {
        TenancyState {
            inner: Mutex::new(Inner {
                store: MemoryTenantStore::new(),
                items: BTreeMap::new(),
            }),
        }
    }

    /// Clear the registry and every tenant's items.
    pub fn clear(&self) {
        let mut guard = self.lock();
        guard.store = MemoryTenantStore::new();
        guard.items.clear();
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn resolver() -> TenantResolver {
        TenantResolver::subdomain(BASE_DOMAIN)
            .expect("the fixture base domain is valid")
            .with_path_prefix(PATH_PREFIX)
            .expect("the fixture path prefix is valid")
    }
}

/// The `/tenants` registry routes and tenant-scoped item routes.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/tenants", get(tenants_list).post(tenants_create))
        .route("/tenants/{id}", get(tenant_get).delete(tenant_remove))
        .route("/tenancy/items", get(items_list))
        .route("/tenancy/items/{key}", get(item_get).put(item_put))
        .route("/t/{tenant}/tenancy/items", get(items_list))
        .route(
            "/t/{tenant}/tenancy/items/{key}",
            get(item_get).put(item_put),
        )
}

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

fn tenancy_error(error: TenancyError) -> ApiError {
    let status = match error {
        TenancyError::DuplicateTenant(_) => StatusCode::CONFLICT,
        TenancyError::UnknownTenant(_) => StatusCode::NOT_FOUND,
        TenancyError::DisabledTenant(_) => StatusCode::FORBIDDEN,
        TenancyError::StoreUnavailable => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::BAD_REQUEST,
    };
    (status, error.to_string())
}

fn tenant_json(tenant: &Tenant) -> Value {
    json!({
        "id": tenant.id().as_str(),
        "name": tenant.name(),
        "active": tenant.is_active(),
    })
}

fn item_json(tenant: &str, key: &str, value: &str) -> Value {
    json!({
        "tenant": tenant,
        "key": key,
        "value": value,
    })
}

fn required_string(object: &Map<String, Value>, name: &str) -> ApiResult<String> {
    match object.get(name) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(bad(format!("`{name}` must be a string"))),
        None => Err(bad(format!("`{name}` is required"))),
    }
}

fn parse_tenant_id(raw: &str) -> ApiResult<TenantId> {
    TenantId::new(raw).map_err(tenancy_error)
}

fn resolve_tenant(state: &AppState, headers: &HeaderMap, uri: &Uri) -> ApiResult<String> {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    let guard = state.fixture.tenancy.lock();
    let resolver = TenancyState::resolver();
    TenantContext::resolve(&guard.store, &resolver, host, uri.path())
        .map(|context| context.id().as_str().to_string())
        .map_err(tenancy_error)
}

fn item_key(uri: &Uri) -> ApiResult<String> {
    let segments: Vec<&str> = uri
        .path()
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let key = match segments.as_slice() {
        ["tenancy", "items", key] | ["t", _, "tenancy", "items", key] => *key,
        _ => return Err((StatusCode::NOT_FOUND, "not found".to_string())),
    };
    if key.is_empty() {
        return Err(bad("an item key is required"));
    }
    if key.len() > MAX_ITEM_KEY_LEN {
        return Err(bad(format!(
            "an item key must be at most {MAX_ITEM_KEY_LEN} bytes"
        )));
    }
    Ok(key.to_string())
}

async fn tenants_list(State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.tenancy.lock();
    match guard.store.list() {
        Ok(tenants) => {
            let tenants: Vec<Value> = tenants.iter().map(tenant_json).collect();
            json_response(StatusCode::OK, json!({ "tenants": tenants }))
        }
        Err(error) => {
            let (status, message) = tenancy_error(error);
            json_error(status, message)
        }
    }
}

fn create_tenant(state: &AppState, body: &Bytes) -> ApiResult<Tenant> {
    let object = parse_json_object(body)?;
    check_allowed_fields(&object, &["id", "name", "active"])?;
    let id_text = required_string(&object, "id")?;
    let name = required_string(&object, "name")?;
    let active = match object.get("active") {
        None => true,
        Some(Value::Bool(active)) => *active,
        Some(_) => return Err(bad("`active` must be a boolean")),
    };
    let id = parse_tenant_id(&id_text)?;
    let tenant = Tenant::new(id, name)
        .map_err(tenancy_error)?
        .with_active(active);
    let guard = state.fixture.tenancy.lock();
    guard.store.insert(tenant.clone()).map_err(tenancy_error)?;
    Ok(tenant)
}

async fn tenants_create(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    match create_tenant(&state, &body) {
        Ok(tenant) => json_response(
            StatusCode::CREATED,
            json!({ "tenant": tenant_json(&tenant) }),
        ),
        Err((status, message)) => json_error(status, message),
    }
}

async fn tenant_get(Path(id_text): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let result = (|| {
        let id = parse_tenant_id(&id_text)?;
        let guard = state.fixture.tenancy.lock();
        match guard.store.get(&id).map_err(tenancy_error)? {
            Some(tenant) => Ok(json!({ "tenant": tenant_json(&tenant) })),
            None => Err((
                StatusCode::NOT_FOUND,
                format!("tenant `{}` does not exist", id.as_str()),
            )),
        }
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn tenant_remove(
    Path(id_text): Path<String>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let result = (|| {
        let id = parse_tenant_id(&id_text)?;
        let mut guard = state.fixture.tenancy.lock();
        let removed = guard.store.remove(&id).map_err(tenancy_error)?;
        if removed {
            guard.items.remove(id.as_str());
        }
        Ok(json!({ "removed": removed }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn items_list(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    let result = (|| {
        let tenant = resolve_tenant(&state, &headers, &uri)?;
        let guard = state.fixture.tenancy.lock();
        let items: Vec<Value> = guard
            .items
            .get(&tenant)
            .map(|items| {
                items
                    .iter()
                    .map(|(key, value)| item_json(&tenant, key, value))
                    .collect()
            })
            .unwrap_or_default();
        Ok(json!({ "items": items }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn item_get(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    let result = (|| {
        let tenant = resolve_tenant(&state, &headers, &uri)?;
        let key = item_key(&uri)?;
        let guard = state.fixture.tenancy.lock();
        match guard.items.get(&tenant).and_then(|items| items.get(&key)) {
            Some(value) => Ok(json!({ "item": item_json(&tenant, &key, value) })),
            None => Err((StatusCode::NOT_FOUND, format!("item `{key}` not found"))),
        }
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn item_put(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
    body: Bytes,
) -> Response {
    let result = (|| {
        let tenant = resolve_tenant(&state, &headers, &uri)?;
        let key = item_key(&uri)?;
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["value"])?;
        let value = required_string(&object, "value")?;
        let mut guard = state.fixture.tenancy.lock();
        guard
            .items
            .entry(tenant.clone())
            .or_default()
            .insert(key.clone(), value.clone());
        Ok(json!({ "item": item_json(&tenant, &key, &value) }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}
