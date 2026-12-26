//! Storage host adapter routes for fixture spec v11.
//!
//! The routes expose `iron_storage::DiskService` (a local disk adapter rooted
//! in a temporary directory), blob metadata and signed-URL verification at the
//! fixture test clock. Signed URLs use HMAC-SHA256 with the fixed conformance
//! secret; no network access is performed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::Router;
use iron::webhooks::{sign, verify};
use iron_storage::{Blob, DiskService, Service, SignedUrl, SignedUrlError, Signer};
use serde_json::{json, Map, Value};

use crate::fixture::{
    check_allowed_fields, json_error, json_response, lock_fixture, parse_json_object, AppState,
};

type ApiError = (StatusCode, String);
type ApiResult<T> = Result<T, ApiError>;

/// Fixed signing secret used by the conformance fixture for storage URLs.
pub(crate) const STORAGE_SIGNING_SECRET: &[u8] = b"iron-storage-conformance-secret";

const STORAGE_SIGNING_BASE: &str = "/storage/blobs";

#[derive(Debug, Clone)]
struct StoredBlob {
    filename: String,
    content_type: String,
    byte_size: u64,
    checksum: String,
}

struct Inner {
    root: PathBuf,
    service: DiskService,
    metadata: BTreeMap<String, StoredBlob>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Host-owned local disk storage state shared by the adapter routes.
pub(crate) struct StorageState {
    inner: Mutex<Inner>,
}

impl StorageState {
    /// A fresh local disk root and an empty metadata map.
    pub fn new() -> Result<Self, String> {
        let root = create_storage_root()?;
        let service = DiskService::new(&root).map_err(|error| error.to_string())?;
        Ok(StorageState {
            inner: Mutex::new(Inner {
                root,
                service,
                metadata: BTreeMap::new(),
            }),
        })
    }

    /// Delete every stored blob and recreate the local disk root.
    pub fn clear(&self) -> Result<(), String> {
        let mut guard = self.lock();
        match std::fs::remove_dir_all(&guard.root) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("could not clear storage dir: {error}")),
        }
        std::fs::create_dir_all(&guard.root)
            .map_err(|error| format!("could not recreate storage dir: {error}"))?;
        guard.service = DiskService::new(&guard.root).map_err(|error| error.to_string())?;
        guard.metadata.clear();
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn create_storage_root() -> Result<PathBuf, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "iron-conformance-storage-blobs-{}-{counter}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path)
        .map_err(|error| format!("could not create storage temp dir: {error}"))?;
    Ok(path)
}

struct HmacSha256Signer;

impl Signer for HmacSha256Signer {
    fn sign(&self, data: &[u8]) -> String {
        sign(STORAGE_SIGNING_SECRET, data)
    }

    fn verify(&self, data: &[u8], signature: &str) -> bool {
        signature.len() == 64
            && signature
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            && verify(STORAGE_SIGNING_SECRET, data, signature).is_ok()
    }
}

/// The `/storage/*` adapter routes.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/storage/info", get(info))
        .route(
            "/storage/blobs/{*key}",
            put(blob_put).get(blob_get).delete(blob_delete),
        )
        .route("/storage/signed-urls", post(signed_url_create))
        .route("/storage/signed-urls/verify", post(signed_url_verify))
}

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

fn storage_error(error: iron_storage::Error) -> ApiError {
    let status =
        StatusCode::from_u16(error.status().code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, error.message().to_string())
}

fn signed_url_error(error: &SignedUrlError) -> ApiError {
    let error = error.to_error();
    let status = StatusCode::from_u16(error.status().code()).unwrap_or(StatusCode::BAD_REQUEST);
    (status, error.message().to_string())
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

fn blob_json(blob: &StoredBlob, key: &str) -> Value {
    json!({
        "key": key,
        "filename": blob.filename,
        "content_type": blob.content_type,
        "byte_size": blob.byte_size,
        "checksum": blob.checksum,
    })
}

async fn info(State(state): State<Arc<AppState>>) -> Response {
    // Touch the adapter state so the route never reports an uninitialised store.
    let _guard = state.fixture.storage.lock();
    json_response(StatusCode::OK, json!({ "adapter": "disk" }))
}

async fn blob_put(
    Path(key): Path<String>,
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream")
        .to_string();
    let filename = key.rsplit('/').next().unwrap_or(&key).to_string();
    let blob = Blob::with_key(key.clone(), filename.clone(), content_type.clone(), &body);
    let stored = StoredBlob {
        filename,
        content_type,
        byte_size: blob.byte_size,
        checksum: blob.checksum.clone(),
    };
    let result = async {
        let service = { state.fixture.storage.lock().service.clone() };
        service.upload(&blob, &body).await.map_err(storage_error)?;
        let mut guard = state.fixture.storage.lock();
        guard.metadata.insert(key.clone(), stored.clone());
        Ok::<Value, ApiError>(json!({
            "blob": blob_json(&stored, &key),
            "adapter": "disk",
        }))
    }
    .await;
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn blob_get(Path(key): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let service = { state.fixture.storage.lock().service.clone() };
    match service.download(&key).await {
        Ok(bytes) => {
            let content_type = state
                .fixture
                .storage
                .lock()
                .metadata
                .get(&key)
                .map(|blob| blob.content_type.clone())
                .unwrap_or_else(|| "application/octet-stream".to_string());
            let content_type = HeaderValue::from_str(&content_type)
                .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, content_type)
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(error) => {
            let (status, message) = storage_error(error);
            json_error(status, message)
        }
    }
}

async fn blob_delete(Path(key): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let service = { state.fixture.storage.lock().service.clone() };
    match service.delete(&key).await {
        Ok(()) => {
            state.fixture.storage.lock().metadata.remove(&key);
            json_response(StatusCode::OK, json!({ "removed": true, "key": key }))
        }
        Err(error) => {
            let (status, message) = storage_error(error);
            json_error(status, message)
        }
    }
}

async fn signed_url_create(State(_state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["key", "expires_at"])?;
        let key = required_string(&object, "key")?;
        let expires_at = required_u64(&object, "expires_at")?;
        let url = SignedUrl::new(key.clone(), "GET", expires_at, &HmacSha256Signer)
            .map_err(storage_error)?;
        let signature = url.signature().to_string();
        let url_path = url.url(STORAGE_SIGNING_BASE);
        Ok::<Value, ApiError>(json!({
            "signed_url": {
                "url": url_path,
                "key": key,
                "method": "GET",
                "expires_at": expires_at,
                "signature": signature,
            }
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn signed_url_verify(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["key", "expires_at", "signature", "method"])?;
        let key = required_string(&object, "key")?;
        let expires_at = required_u64(&object, "expires_at")?;
        let signature = required_string(&object, "signature")?;
        let method = match object.get("method") {
            None => "GET".to_string(),
            Some(Value::String(text)) => text.clone(),
            Some(_) => return Err(bad("`method` must be a string")),
        };
        let now = {
            let guard = lock_fixture(&state.fixture);
            u64::try_from(guard.clock).map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "test clock is out of storage time range".to_string(),
                )
            })?
        };
        // Signed URLs issued by the fixture are always for GET. Parse a GET
        // token first so `method` is the method of the request being checked
        // and a non-GET request reaches the WrongMethod error.
        let token_method = if method.is_empty() { "" } else { "GET" };
        let parsed = SignedUrl::parse(&key, token_method, &expires_at.to_string(), &signature)
            .map_err(|error| signed_url_error(&error))?;
        parsed
            .verify_for(&method, &HmacSha256Signer, now)
            .map_err(|error| signed_url_error(&error))?;
        Ok::<Value, ApiError>(json!({
            "verified": true,
            "key": key,
            "method": method.to_ascii_uppercase(),
            "expires_at": expires_at,
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron::{Request, Status};

    async fn body_json(app: &iron::Application, request: iron::Request) -> (Status, Value) {
        let response = app.call(request).await;
        let value: Value = serde_json::from_str(&response.body_string())
            .unwrap_or_else(|_| Value::String(response.body_string()));
        (response.status, value)
    }

    #[tokio::test]
    async fn storage_routes_round_trip_sign_expire_and_reset() {
        let app = crate::build_app(true).expect("fixture app");

        let (status, info) = body_json(&app, Request::get("/storage/info")).await;
        assert_eq!(status, Status::OK);
        assert_eq!(info, json!({ "adapter": "disk" }));

        let put = app
            .call(
                Request::put("/storage/blobs/reports/2026/hello.txt")
                    .header("content-type", "text/plain")
                    .body(b"hello storage".to_vec()),
            )
            .await;
        assert_eq!(put.status, Status::OK);
        let put_body: Value = serde_json::from_str(&put.body_string()).unwrap();
        assert_eq!(
            put_body,
            json!({
                "adapter": "disk",
                "blob": {
                    "key": "reports/2026/hello.txt",
                    "filename": "hello.txt",
                    "content_type": "text/plain",
                    "byte_size": 13,
                    "checksum": "2af83e1b2bc5ec9a"
                }
            })
        );

        let get = app
            .call(Request::get("/storage/blobs/reports/2026/hello.txt"))
            .await;
        assert_eq!(get.status, Status::OK);
        assert_eq!(get.headers.get("content-type"), Some("text/plain"));
        assert_eq!(get.body_string(), "hello storage");

        let create = app
            .call(
                Request::post("/storage/signed-urls")
                    .json(r#"{"key":"reports/2026/hello.txt","expires_at":1767225660}"#),
            )
            .await;
        assert_eq!(create.status, Status::OK);
        let created: Value = serde_json::from_str(&create.body_string()).unwrap();
        assert_eq!(
            created["signed_url"],
            json!({
                "url": "/storage/blobs/reports/2026/hello.txt?expires=1767225660&signature=1bb164b03786cacb86b49efbacf20ecdf56a5cf648de58001ba384db54c1d11d",
                "key": "reports/2026/hello.txt",
                "method": "GET",
                "expires_at": 1767225660,
                "signature": "1bb164b03786cacb86b49efbacf20ecdf56a5cf648de58001ba384db54c1d11d"
            })
        );
        let verify_request = r#"{"key":"reports/2026/hello.txt","expires_at":1767225660,"signature":"1bb164b03786cacb86b49efbacf20ecdf56a5cf648de58001ba384db54c1d11d"}"#;
        let (status, verify) = body_json(
            &app,
            Request::post("/storage/signed-urls/verify").json(verify_request),
        )
        .await;
        assert_eq!(status, Status::OK);
        assert_eq!(verify["verified"], json!(true));

        let (status, _) = body_json(
            &app,
            Request::post("/__conformance/clock").json(r#"{"advance":60}"#),
        )
        .await;
        assert_eq!(status, Status::OK);
        let (status, verify) = body_json(
            &app,
            Request::post("/storage/signed-urls/verify").json(verify_request),
        )
        .await;
        assert_eq!(status, Status::OK, "expiry is inclusive: {verify}");

        let (status, _) = body_json(
            &app,
            Request::post("/__conformance/clock").json(r#"{"advance":1}"#),
        )
        .await;
        assert_eq!(status, Status::OK);
        let (status, verify) = body_json(
            &app,
            Request::post("/storage/signed-urls/verify").json(verify_request),
        )
        .await;
        assert_eq!(status, Status::FORBIDDEN);
        assert_eq!(
            verify["error"],
            json!("the signed request expired at 1767225660 (now 1767225661)")
        );

        let reset = app.call(Request::post("/__conformance/reset")).await;
        assert_eq!(reset.status, Status::OK);
        let (status, missing) =
            body_json(&app, Request::get("/storage/blobs/reports/2026/hello.txt")).await;
        assert_eq!(status, Status::NOT_FOUND);
        assert_eq!(
            missing["error"],
            json!("ActiveStorage::FileNotFoundError: no blob is stored under `reports/2026/hello.txt`")
        );
    }
}
