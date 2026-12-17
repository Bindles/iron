//! Media host adapter routes for fixture spec v6.
//!
//! The routes expose the host-owned media policy, memory media store, variant
//! sets and signed-URL payloads built on `iron::media` (`iron_media`). Time
//! checks use the fixture test clock in Unix seconds. The host signs the
//! `iron_media::SignedUrlPayload::signing_input` with HMAC-SHA256 and a fixed
//! conformance secret; no image processing or network access is performed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use iron::media::{
    ContentType, Error as MediaError, Media, MediaStore, MemoryMediaStore, SignedUrlPayload,
    StorageKey, UploadPolicy, Variant, VariantMode, VariantSet,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::fixture::{
    check_allowed_fields, json_error, json_response, lock_fixture, parse_json_object, AppState,
};

type ApiError = (StatusCode, String);
type ApiResult<T> = Result<T, ApiError>;

/// Fixed signing secret used by the conformance fixture for media URLs.
pub(crate) const MEDIA_SIGNING_SECRET: &[u8] = b"iron-media-conformance-secret";

struct Inner {
    policy: UploadPolicy,
    store: MemoryMediaStore,
    keys: BTreeSet<String>,
    variants: BTreeMap<String, VariantSet>,
}

impl Inner {
    fn new() -> Self {
        Inner {
            policy: UploadPolicy::default(),
            store: MemoryMediaStore::new(),
            keys: BTreeSet::new(),
            variants: BTreeMap::new(),
        }
    }
}

/// Host-owned media state shared by the adapter routes.
pub(crate) struct MediaState {
    inner: Mutex<Inner>,
}

impl MediaState {
    /// Default upload policy and an empty media store.
    pub fn new() -> Self {
        MediaState {
            inner: Mutex::new(Inner::new()),
        }
    }

    /// Clear assets and variants and restore the default upload policy.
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

/// The `/media/*` adapter routes. `/files` stays in the main router.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/media/policy", get(policy_get).put(policy_put))
        .route("/media/assets", get(assets_list).post(asset_upload))
        .route("/media/assets/{*key}", get(asset_get).delete(asset_delete))
        .route("/media/variants", post(variant_add))
        .route("/media/signed-urls", post(signed_url_create))
        .route("/media/signed-urls/verify", post(signed_url_verify))
}

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

fn media_error(error: MediaError) -> ApiError {
    let status = match error {
        MediaError::StorageKeyConflict(_)
        | MediaError::DuplicateVariant(_)
        | MediaError::TooManyVariants { .. } => StatusCode::CONFLICT,
        _ => StatusCode::BAD_REQUEST,
    };
    (status, error.to_string())
}

fn required_string(object: &Map<String, Value>, name: &str) -> ApiResult<String> {
    match object.get(name) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(bad(format!("`{name}` must be a string"))),
        None => Err(bad(format!("`{name}` is required"))),
    }
}

fn optional_string(object: &Map<String, Value>, name: &str) -> ApiResult<Option<String>> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(bad(format!("`{name}` must be a string"))),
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

fn parse_key(raw: &str) -> ApiResult<StorageKey> {
    StorageKey::new(raw).map_err(media_error)
}

fn parse_mode(raw: &str) -> ApiResult<VariantMode> {
    match raw {
        "fit" => Ok(VariantMode::Fit),
        "fill" => Ok(VariantMode::Fill),
        "crop" => Ok(VariantMode::Crop),
        _ => Err(bad("`mode` must be fit, fill or crop")),
    }
}

fn policy_json(policy: &UploadPolicy) -> Value {
    let allowed: Vec<&str> = policy
        .allowed_types()
        .iter()
        .map(ContentType::as_str)
        .collect();
    json!({
        "max_bytes": policy.max_bytes(),
        "allowed": allowed,
    })
}

fn media_json(inner: &Inner, media: &Media) -> Value {
    let media = match inner.variants.get(media.key().as_str()) {
        Some(variants) => media.clone().with_variants(variants.clone()),
        None => media.clone(),
    };
    serde_json::to_value(&media).unwrap_or(Value::Null)
}

fn asset_by_key(inner: &Inner, key: &StorageKey) -> ApiResult<Value> {
    match inner.store.metadata(key).map_err(media_error)? {
        Some(media) => Ok(media_json(inner, &media)),
        None => Err((
            StatusCode::NOT_FOUND,
            format!("asset `{}` does not exist", key.as_str()),
        )),
    }
}

fn missing_asset(key: &StorageKey) -> ApiError {
    (
        StatusCode::NOT_FOUND,
        format!("asset `{}` does not exist", key.as_str()),
    )
}

fn clock_seconds(state: &AppState) -> ApiResult<u64> {
    let guard = lock_fixture(&state.fixture);
    u64::try_from(guard.clock).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "test clock is out of media time range".to_string(),
        )
    })
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> Vec<u8> {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        let digest = Sha256::digest(key);
        block[..digest.len()].copy_from_slice(&digest);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    for byte in &block {
        inner.update([byte ^ 0x36]);
    }
    inner.update(message);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    for byte in &block {
        outer.update([byte ^ 0x5c]);
    }
    outer.update(inner_digest);
    outer.finalize().to_vec()
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    output
}

fn media_signature(input: &str) -> String {
    hex_lower(&hmac_sha256(MEDIA_SIGNING_SECRET, input.as_bytes()))
}

fn equal_signatures(expected: &str, supplied: &str) -> bool {
    let expected = expected.as_bytes();
    let supplied = supplied.as_bytes();
    if expected.len() != supplied.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in expected.iter().zip(supplied.iter()) {
        difference |= left ^ right;
    }
    difference == 0
}

async fn policy_get(State(state): State<Arc<AppState>>) -> Response {
    let guard = state.fixture.media.lock();
    json_response(
        StatusCode::OK,
        json!({ "policy": policy_json(&guard.policy) }),
    )
}

async fn policy_put(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["max_bytes", "allowed"])?;
        let max_bytes = required_u64(&object, "max_bytes")?;
        let mut policy = UploadPolicy::new(max_bytes).map_err(media_error)?;
        let allowed = match object.get("allowed") {
            Some(Value::Array(items)) => items,
            Some(_) => return Err(bad("`allowed` must be an array of strings")),
            None => return Err(bad("`allowed` is required")),
        };
        for item in allowed {
            let Some(value) = item.as_str() else {
                return Err(bad("`allowed` must be an array of strings"));
            };
            policy = policy.allow(value).map_err(media_error)?;
        }
        let mut guard = state.fixture.media.lock();
        guard.policy = policy;
        Ok(json!({ "policy": policy_json(&guard.policy) }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn assets_list(State(state): State<Arc<AppState>>) -> Response {
    let result = (|| {
        let guard = state.fixture.media.lock();
        let mut assets = Vec::with_capacity(guard.keys.len());
        for raw in &guard.keys {
            let key = parse_key(raw)?;
            if let Some(media) = guard.store.metadata(&key).map_err(media_error)? {
                assets.push(media_json(&guard, &media));
            }
        }
        Ok(json!({ "assets": assets }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn asset_upload(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(
            &object,
            &["file_name", "content_type", "size", "data", "checksum"],
        )?;
        let file_name = required_string(&object, "file_name")?;
        let content_type = required_string(&object, "content_type")?;
        let size = required_u64(&object, "size")?;
        let data = required_string(&object, "data")?;
        let checksum = optional_string(&object, "checksum")?;
        let mut guard = state.fixture.media.lock();
        let media = match checksum.as_deref() {
            Some(checksum) => {
                Media::new_with_checksum(&guard.policy, &file_name, &content_type, size, checksum)
            }
            None => Media::new(&guard.policy, &file_name, &content_type, size),
        }
        .map_err(media_error)?;
        let existed = guard
            .store
            .metadata(media.key())
            .map_err(media_error)?
            .is_some();
        guard
            .store
            .put(&media, data.as_bytes())
            .map_err(media_error)?;
        guard.keys.insert(media.key().as_str().to_string());
        let asset = asset_by_key(&guard, media.key())?;
        let status = if existed {
            StatusCode::OK
        } else {
            StatusCode::CREATED
        };
        Ok((status, json!({ "asset": asset })))
    })();
    match result {
        Ok((status, value)) => json_response(status, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn asset_get(Path(key): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let result = (|| {
        let key = parse_key(&key)?;
        let guard = state.fixture.media.lock();
        let asset = asset_by_key(&guard, &key)?;
        Ok(json!({ "asset": asset }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn asset_delete(Path(key): Path<String>, State(state): State<Arc<AppState>>) -> Response {
    let result = (|| {
        let key = parse_key(&key)?;
        let mut guard = state.fixture.media.lock();
        if !guard.store.remove(&key).map_err(media_error)? {
            return Err(missing_asset(&key));
        }
        guard.keys.remove(key.as_str());
        guard.variants.remove(key.as_str());
        Ok(json!({ "removed": true }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn variant_add(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["key", "name", "width", "height", "mode"])?;
        let key = parse_key(&required_string(&object, "key")?)?;
        let name = required_string(&object, "name")?;
        let width = required_u32(&object, "width")?;
        let height = required_u32(&object, "height")?;
        let mode = parse_mode(&required_string(&object, "mode")?)?;
        let mut guard = state.fixture.media.lock();
        if guard.store.metadata(&key).map_err(media_error)?.is_none() {
            return Err(missing_asset(&key));
        }
        let variant = Variant::new(name, width, height, mode).map_err(media_error)?;
        {
            let variants = guard.variants.entry(key.as_str().to_string()).or_default();
            variants.push(variant).map_err(media_error)?;
        }
        let asset = asset_by_key(&guard, &key)?;
        Ok(json!({ "asset": asset }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::CREATED, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn signed_url_create(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["key", "expires_at", "variant"])?;
        let key = parse_key(&required_string(&object, "key")?)?;
        let expires_at = required_u64(&object, "expires_at")?;
        let variant = optional_string(&object, "variant")?;
        let guard = state.fixture.media.lock();
        if guard.store.metadata(&key).map_err(media_error)?.is_none() {
            return Err(missing_asset(&key));
        }
        let mut payload = SignedUrlPayload::new(key.clone(), expires_at);
        if let Some(name) = variant {
            payload = payload.with_variant(name.clone()).map_err(media_error)?;
            let declared = guard
                .variants
                .get(key.as_str())
                .is_some_and(|set| set.get(&name).is_some());
            if !declared {
                return Err((
                    StatusCode::NOT_FOUND,
                    format!("variant `{name}` does not exist"),
                ));
            }
        }
        let payload_text = payload.encode().map_err(media_error)?;
        let signature = media_signature(&payload_text);
        let url = format!("https://media.conformance.test/{payload_text}?signature={signature}");
        Ok(json!({
            "signed_url": {
                "url": url,
                "payload": payload_text,
                "signature": signature,
                "key": key.as_str(),
                "expires_at": expires_at,
                "variant": payload.variant(),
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
        check_allowed_fields(&object, &["payload", "signature"])?;
        let payload_text = required_string(&object, "payload")?;
        let signature = required_string(&object, "signature")?;
        let payload = SignedUrlPayload::decode(&payload_text).map_err(media_error)?;
        let signing_input = payload.signing_input().map_err(media_error)?;
        let expected = media_signature(&signing_input);
        if !equal_signatures(&expected, &signature) {
            return Err(bad("the media signature is invalid"));
        }
        let now = clock_seconds(&state)?;
        payload.validate_at(now).map_err(media_error)?;
        Ok(json!({
            "verified": true,
            "key": payload.key().as_str(),
            "expires_at": payload.expires_at(),
            "variant": payload.variant(),
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}
