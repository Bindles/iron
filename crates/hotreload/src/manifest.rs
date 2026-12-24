//! Optional worker manifest published through the `hot_reload_manifest` export.
//!
//! A worker may describe its routes, read-only health path, migration names
//! and capability flags in one small versioned JSON block. The host validates
//! it while loading the generation. A worker without the export keeps the old
//! behavior; a malformed manifest refuses the load with a named error.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

/// The C ABI symbol name, without the trailing NUL used by the loader.
pub const MANIFEST_SYMBOL_NAME: &str = "hot_reload_manifest";
/// Current manifest schema version.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
/// Largest manifest block the host accepts. A manifest is metadata, not data.
pub const MAX_MANIFEST_BYTES: usize = 128 * 1024;
/// Largest number of routes a manifest may declare.
pub const MAX_MANIFEST_ROUTES: usize = 1024;

/// One route declared by a worker, with an HTTP method and path pattern.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ManifestRoute {
    /// HTTP method, normalized to uppercase (for example `GET`).
    pub method: String,
    /// Absolute path or path pattern (for example `/users/:id`).
    pub path: String,
}

impl ManifestRoute {
    /// Build a route. The manifest validator normalizes and checks it.
    pub fn new(method: impl Into<String>, path: impl Into<String>) -> ManifestRoute {
        ManifestRoute {
            method: method.into(),
            path: path.into(),
        }
    }

    /// Canonical text used for route listing, fingerprints and warnings.
    pub fn canonical(&self) -> String {
        format!("{} {}", self.method, self.path)
    }
}

/// Read-only health probe declared by a worker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestHealth {
    /// Probe method. Only `GET` and `HEAD` are accepted; `GET` is the default.
    #[serde(default = "default_health_method")]
    pub method: String,
    /// Absolute probe path.
    pub path: String,
}

impl ManifestHealth {
    /// Build a `GET` health probe. The manifest validator normalizes it.
    pub fn get(path: impl Into<String>) -> ManifestHealth {
        ManifestHealth {
            method: default_health_method(),
            path: path.into(),
        }
    }
}

fn default_health_method() -> String {
    "GET".to_string()
}

/// Worker capability flags. The three well-known flags are typed; other
/// boolean flags are kept in `extra` so a later adapter can add one without a
/// schema bump.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestCapabilities {
    /// The worker exports the v2 streaming call and supports streamed bodies.
    #[serde(default)]
    pub stream: bool,
    /// The worker supports state-preserving stylesheet swaps.
    #[serde(default)]
    pub styles: bool,
    /// The worker handles request cancellation.
    #[serde(default)]
    pub cancellation: bool,
    /// Additional boolean capability flags.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, bool>,
}

impl ManifestCapabilities {
    /// Read a capability flag by name.
    pub fn get(&self, name: &str) -> bool {
        match name {
            "stream" => self.stream,
            "styles" => self.styles,
            "cancellation" => self.cancellation,
            other => self.extra.get(other).copied().unwrap_or(false),
        }
    }

    /// All flags, including the known three, as one map.
    pub fn flags(&self) -> BTreeMap<String, bool> {
        let mut flags = self.extra.clone();
        flags.insert("stream".into(), self.stream);
        flags.insert("styles".into(), self.styles);
        flags.insert("cancellation".into(), self.cancellation);
        flags
    }
}

/// Versioned optional manifest exported by a worker as JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerManifest {
    /// Manifest schema version. Must equal [`MANIFEST_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Routes with their HTTP methods.
    #[serde(default)]
    pub routes: Vec<ManifestRoute>,
    /// Read-only health probe, when the worker has one.
    #[serde(default)]
    pub health: Option<ManifestHealth>,
    /// Migration names in declaration order.
    #[serde(default)]
    pub migrations: Vec<String>,
    /// Capability flags.
    #[serde(default)]
    pub capabilities: ManifestCapabilities,
}

/// Named validation failure for a worker manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    /// The exported bytes are not valid JSON or do not match the schema.
    InvalidJson(String),
    /// The manifest names a schema version this host does not support.
    UnsupportedSchemaVersion {
        /// The version in the manifest.
        found: u32,
        /// The version this host supports.
        supported: u32,
    },
    /// The export returned a non-zero buffer status.
    ExportStatus(i32),
    /// The export returned an impossible or oversized buffer.
    ExportShape(String),
    /// A route has an invalid method or path.
    InvalidRoute {
        /// Zero-based route index.
        index: usize,
        /// What failed validation.
        reason: String,
    },
    /// Two routes declare the same method and path.
    DuplicateRoute {
        /// Normalized method.
        method: String,
        /// Normalized path.
        path: String,
    },
    /// The health method is not read-only.
    InvalidHealthMethod(String),
    /// The health path is not a valid absolute path.
    InvalidHealthPath {
        /// The supplied path.
        path: String,
        /// What failed validation.
        reason: String,
    },
    /// A migration name is empty or contains bad characters.
    InvalidMigrationName {
        /// Zero-based migration index.
        index: usize,
        /// What failed validation.
        reason: String,
    },
}

impl fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::InvalidJson(reason) => {
                write!(formatter, "invalid manifest JSON: {reason}")
            }
            ManifestError::UnsupportedSchemaVersion { found, supported } => write!(
                formatter,
                "unsupported manifest schema version {found}; this host supports schema version {supported}"
            ),
            ManifestError::ExportStatus(status) => {
                write!(formatter, "manifest export failed with buffer status {status}")
            }
            ManifestError::ExportShape(reason) => {
                write!(formatter, "manifest export returned an invalid buffer: {reason}")
            }
            ManifestError::InvalidRoute { index, reason } => {
                write!(formatter, "route {index} is invalid: {reason}")
            }
            ManifestError::DuplicateRoute { method, path } => {
                write!(formatter, "duplicate route {method} {path}")
            }
            ManifestError::InvalidHealthMethod(method) => write!(
                formatter,
                "health method {method:?} is not read-only; only GET and HEAD are allowed"
            ),
            ManifestError::InvalidHealthPath { path, reason } => {
                write!(formatter, "health path {path:?} is invalid: {reason}")
            }
            ManifestError::InvalidMigrationName { index, reason } => {
                write!(formatter, "migration name {index} is invalid: {reason}")
            }
        }
    }
}

impl std::error::Error for ManifestError {}

impl WorkerManifest {
    /// Parse and validate manifest JSON bytes.
    pub fn parse_json(bytes: &[u8]) -> Result<WorkerManifest, ManifestError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(ManifestError::InvalidJson(format!(
                "manifest is {} bytes; the limit is {MAX_MANIFEST_BYTES} bytes",
                bytes.len()
            )));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|error| ManifestError::InvalidJson(format!("not UTF-8: {error}")))?;
        let mut manifest: WorkerManifest = serde_json::from_str(text)
            .map_err(|error| ManifestError::InvalidJson(error.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Validate and normalize this manifest in place.
    pub fn validate(&mut self) -> Result<(), ManifestError> {
        if self.schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(ManifestError::UnsupportedSchemaVersion {
                found: self.schema_version,
                supported: MANIFEST_SCHEMA_VERSION,
            });
        }
        if self.routes.len() > MAX_MANIFEST_ROUTES {
            return Err(ManifestError::InvalidRoute {
                index: MAX_MANIFEST_ROUTES,
                reason: format!(
                    "manifest declares {} routes; the limit is {MAX_MANIFEST_ROUTES}",
                    self.routes.len()
                ),
            });
        }
        let mut seen = BTreeSet::new();
        for (index, route) in self.routes.iter_mut().enumerate() {
            route.method =
                normalize_method(&route.method).ok_or_else(|| ManifestError::InvalidRoute {
                    index,
                    reason: format!("method {:?} is not an HTTP token", route.method),
                })?;
            validate_route_path(&route.path).map_err(|reason| ManifestError::InvalidRoute {
                index,
                reason: format!("path {:?}: {reason}", route.path),
            })?;
            let key = (route.method.clone(), route.path.clone());
            if !seen.insert(key) {
                return Err(ManifestError::DuplicateRoute {
                    method: route.method.clone(),
                    path: route.path.clone(),
                });
            }
        }
        if let Some(health) = self.health.as_mut() {
            let method = normalize_method(&health.method)
                .ok_or_else(|| ManifestError::InvalidHealthMethod(health.method.clone()))?;
            if !matches!(method.as_str(), "GET" | "HEAD") {
                return Err(ManifestError::InvalidHealthMethod(health.method.clone()));
            }
            health.method = method;
            validate_health_path(&health.path).map_err(|reason| {
                ManifestError::InvalidHealthPath {
                    path: health.path.clone(),
                    reason,
                }
            })?;
        }
        for (index, migration) in self.migrations.iter().enumerate() {
            let trimmed = migration.trim();
            if trimmed.is_empty()
                || trimmed.len() > 256
                || trimmed
                    .chars()
                    .any(|character| character.is_whitespace() || character.is_control())
            {
                return Err(ManifestError::InvalidMigrationName {
                    index,
                    reason: format!(
                        "name {migration:?} must be 1..=256 characters with no whitespace or control characters"
                    ),
                });
            }
        }
        Ok(())
    }

    /// Canonical sorted route listing (`METHOD /path`), one line per route.
    pub fn route_listing(&self) -> Vec<String> {
        let mut listing: Vec<String> = self.routes.iter().map(ManifestRoute::canonical).collect();
        listing.sort();
        listing.dedup();
        listing
    }

    /// Unique route paths in declaration order, for browser route scoping.
    pub fn route_paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        for route in &self.routes {
            if !paths.contains(&route.path) {
                paths.push(route.path.clone());
            }
        }
        paths
    }

    /// Migration names in declaration order.
    pub fn migration_names(&self) -> &[String] {
        &self.migrations
    }

    /// Encode this manifest as compact JSON for an export buffer.
    pub fn to_json_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_else(|_| b"{}".to_vec())
    }
}

fn normalize_method(method: &str) -> Option<String> {
    let trimmed = method.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.bytes().all(|byte| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
            )
    }) {
        return None;
    }
    Some(trimmed.to_ascii_uppercase())
}

fn validate_route_path(path: &str) -> Result<(), String> {
    if !path.starts_with('/') {
        return Err("must start with '/'".into());
    }
    if path.len() > 512 {
        return Err("is longer than 512 characters".into());
    }
    if path
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("must not contain whitespace or control characters".into());
    }
    if path.contains('?') || path.contains('#') {
        return Err("must not include a query or fragment".into());
    }
    Ok(())
}

fn validate_health_path(path: &str) -> Result<(), String> {
    if !path.starts_with('/') {
        return Err("must start with '/'".into());
    }
    if path.len() > 1024 {
        return Err("is longer than 1024 characters".into());
    }
    if path
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("must not contain whitespace or control characters".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_manifest_is_validated_and_normalized() {
        let manifest = WorkerManifest::parse_json(
            br#"{
                "schema_version": 1,
                "routes": [
                    {"method": "get", "path": "/"},
                    {"method": "POST", "path": "/users/:id"}
                ],
                "health": {"path": "/health"},
                "migrations": ["0001_init", "0002_users"],
                "capabilities": {"stream": true, "styles": false, "cancellation": true, "websocket": true}
            }"#,
        )
        .unwrap();
        assert_eq!(manifest.routes[0].method, "GET");
        assert_eq!(manifest.route_listing(), ["GET /", "POST /users/:id"]);
        assert_eq!(manifest.route_paths(), ["/", "/users/:id"]);
        assert_eq!(manifest.health.as_ref().unwrap().method, "GET");
        assert_eq!(manifest.migrations, ["0001_init", "0002_users"]);
        assert!(manifest.capabilities.stream);
        assert!(manifest.capabilities.cancellation);
        assert!(!manifest.capabilities.styles);
        assert!(manifest.capabilities.get("websocket"));
    }

    #[test]
    fn manifest_errors_are_named() {
        let malformed = WorkerManifest::parse_json(b"{not json").unwrap_err();
        assert!(matches!(malformed, ManifestError::InvalidJson(_)));

        let version = WorkerManifest::parse_json(br#"{"schema_version": 2}"#).unwrap_err();
        assert!(matches!(
            version,
            ManifestError::UnsupportedSchemaVersion {
                found: 2,
                supported: 1
            }
        ));
        assert!(version
            .to_string()
            .contains("unsupported manifest schema version 2"));

        let duplicate = WorkerManifest::parse_json(
            br#"{"schema_version":1,"routes":[{"method":"GET","path":"/a"},{"method":"get","path":"/a"}]}"#,
        )
        .unwrap_err();
        assert!(matches!(duplicate, ManifestError::DuplicateRoute { .. }));
        assert!(duplicate.to_string().contains("duplicate route GET /a"));

        let bad_path = WorkerManifest::parse_json(
            br#"{"schema_version":1,"routes":[{"method":"GET","path":"users"}]}"#,
        )
        .unwrap_err();
        assert!(matches!(bad_path, ManifestError::InvalidRoute { .. }));

        let bad_health = WorkerManifest::parse_json(
            br#"{"schema_version":1,"health":{"method":"POST","path":"/health"}}"#,
        )
        .unwrap_err();
        assert!(matches!(bad_health, ManifestError::InvalidHealthMethod(_)));
        assert!(bad_health.to_string().contains("not read-only"));

        let bad_health_path = WorkerManifest::parse_json(
            br#"{"schema_version":1,"health":{"method":"GET","path":"health"}}"#,
        )
        .unwrap_err();
        assert!(matches!(
            bad_health_path,
            ManifestError::InvalidHealthPath { .. }
        ));
    }
}
