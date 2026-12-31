//! Optional worker manifest.
//!
//! A worker may publish a small versioned JSON block with its routes, health
//! probe, migrations and capabilities. The manifest is optional: a worker
//! without one keeps working. When present it lets the host warn about removed
//! routes, request the declared read-only health path, and report the route
//! paths in the browser status so route-scoped refresh works for every adapter.
//!
//! A worker can export the manifest over the C ABI with
//! [`export_manifest!`](crate::export_manifest) or the lower-level
//! [`guest::manifest_buffer`](crate::guest::manifest_buffer) helper. The host
//! reads the optional `hot_reload_manifest` symbol through
//! [`Generation::manifest_json`](crate::Generation::manifest_json).

use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The only manifest schema version this host understands.
pub const SCHEMA_VERSION: u32 = 1;

/// Capabilities a worker may advertise. Unknown capabilities are accepted so a
/// newer worker can still load on an older host.
pub const KNOWN_CAPABILITIES: &[&str] = &["stream", "styles", "cancellation", "manifest"];

/// One HTTP route the worker serves.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Route {
    /// Uppercase HTTP method, such as `GET` or `POST`.
    pub method: String,
    /// Absolute path beginning with `/`.
    pub path: String,
}

/// The read-only health probe the host may call before a swap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    /// `GET` or `HEAD`.
    pub method: String,
    /// Absolute path beginning with `/`.
    pub path: String,
}

/// A versioned worker manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerManifest {
    /// Must equal [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Routes the worker serves.
    #[serde(default)]
    pub routes: Vec<Route>,
    /// Optional read-only health probe.
    #[serde(default)]
    pub health: Option<Health>,
    /// Sorts of named migrations that apply before serving the generation.
    #[serde(default)]
    pub migrations: Vec<String>,
    /// Capability flags such as `stream`, `styles` and `cancellation`.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// A named manifest failure. Every rejection case has its own variant so the
/// host can report what was wrong with the worker manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    /// The manifest file could not be read.
    Io(String),
    /// The bytes are not valid JSON or do not match the schema shape.
    MalformedJson(String),
    /// The `schema_version` field is missing.
    MissingSchemaVersion,
    /// The schema version is not supported by this host.
    UnsupportedSchema(u64),
    /// The same method and path appears more than once.
    DuplicateRoute { method: String, path: String },
    /// A route method is not an uppercase HTTP token.
    InvalidRouteMethod { method: String },
    /// A route path does not begin with `/` or contains whitespace.
    InvalidPath { field: String, path: String },
    /// A health method other than `GET` or `HEAD` was requested.
    NonReadOnlyHealthMethod { method: String },
    /// A migration name is empty.
    EmptyMigrationName,
    /// A capability name is empty or contains an invalid character.
    InvalidCapability { name: String },
}

impl fmt::Display for ManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ManifestError::Io(message) => {
                write!(formatter, "could not read worker manifest: {message}")
            }
            ManifestError::MalformedJson(message) => {
                write!(formatter, "malformed worker manifest JSON: {message}")
            }
            ManifestError::MissingSchemaVersion => {
                write!(formatter, "worker manifest is missing schema_version")
            }
            ManifestError::UnsupportedSchema(version) => write!(
                formatter,
                "unsupported worker manifest schema version {version}; supported: {SCHEMA_VERSION}"
            ),
            ManifestError::DuplicateRoute { method, path } => {
                write!(formatter, "duplicate worker manifest route {method} {path}")
            }
            ManifestError::InvalidRouteMethod { method } => {
                write!(formatter, "invalid worker manifest route method {method:?}")
            }
            ManifestError::InvalidPath { field, path } => {
                write!(formatter, "invalid worker manifest {field} path {path:?}")
            }
            ManifestError::NonReadOnlyHealthMethod { method } => write!(
                formatter,
                "worker manifest health method {method:?} is not read-only; use GET or HEAD"
            ),
            ManifestError::EmptyMigrationName => {
                write!(formatter, "worker manifest has an empty migration name")
            }
            ManifestError::InvalidCapability { name } => {
                write!(formatter, "invalid worker manifest capability {name:?}")
            }
        }
    }
}

impl std::error::Error for ManifestError {}

/// A change between the serving manifest and the candidate manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteDiff {
    /// Routes only in the candidate.
    pub added: Vec<Route>,
    /// Routes only in the serving manifest.
    pub removed: Vec<Route>,
}

impl WorkerManifest {
    /// Parse and validate manifest bytes.
    pub fn parse(bytes: &[u8]) -> Result<WorkerManifest, ManifestError> {
        let value: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|error| ManifestError::MalformedJson(error.to_string()))?;
        let version = value
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
            .ok_or(ManifestError::MissingSchemaVersion)?;
        if version != u64::from(SCHEMA_VERSION) {
            return Err(ManifestError::UnsupportedSchema(version));
        }
        let manifest: WorkerManifest = serde_json::from_value(value)
            .map_err(|error| ManifestError::MalformedJson(error.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Read and validate a manifest file.
    pub fn load(path: impl AsRef<Path>) -> Result<WorkerManifest, ManifestError> {
        let bytes =
            std::fs::read(path.as_ref()).map_err(|error| ManifestError::Io(error.to_string()))?;
        WorkerManifest::parse(&bytes)
    }

    /// Serialize the manifest as compact JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Check every invariant and return the first named error.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ManifestError::UnsupportedSchema(u64::from(
                self.schema_version,
            )));
        }
        let mut routes: Vec<(String, String)> = Vec::with_capacity(self.routes.len());
        for route in &self.routes {
            validate_method(&route.method)?;
            validate_path("route", &route.path)?;
            let key = (route.method.clone(), route.path.clone());
            if routes.contains(&key) {
                return Err(ManifestError::DuplicateRoute {
                    method: route.method.clone(),
                    path: route.path.clone(),
                });
            }
            routes.push(key);
        }
        if let Some(health) = &self.health {
            if health.method != "GET" && health.method != "HEAD" {
                return Err(ManifestError::NonReadOnlyHealthMethod {
                    method: health.method.clone(),
                });
            }
            validate_path("health", &health.path)?;
        }
        for migration in &self.migrations {
            if migration.trim().is_empty() {
                return Err(ManifestError::EmptyMigrationName);
            }
        }
        for capability in &self.capabilities {
            let valid = !capability.is_empty()
                && capability.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'_' | b'-')
                });
            if !valid {
                return Err(ManifestError::InvalidCapability {
                    name: capability.clone(),
                });
            }
        }
        Ok(())
    }

    /// Unique sorted route paths plus the health path, for `status.paths`.
    pub fn status_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.routes.iter().map(|route| route.path.clone()).collect();
        if let Some(health) = &self.health {
            paths.push(health.path.clone());
        }
        paths.sort();
        paths.dedup();
        paths
    }

    /// The declared health probe, if any.
    pub fn health_probe(&self) -> Option<(&str, &str)> {
        self.health
            .as_ref()
            .map(|health| (health.method.as_str(), health.path.as_str()))
    }

    /// Build the declared read-only health request for a pre-swap gate.
    pub fn health_request(&self) -> Option<crate::Request> {
        self.health_probe()
            .map(|(method, path)| crate::Request::new(method, path))
    }

    /// Whether a worker response is a passing health check.
    pub fn health_ok(response: &crate::Response) -> bool {
        (200..400).contains(&response.status)
    }

    /// Capability names this host does not know. These are non-fatal.
    pub fn unknown_capabilities(&self) -> Vec<&str> {
        self.capabilities
            .iter()
            .map(String::as_str)
            .filter(|name| !KNOWN_CAPABILITIES.contains(name))
            .collect()
    }

    /// Compare this (serving) manifest with a candidate manifest.
    pub fn route_diff(&self, candidate: &WorkerManifest) -> RouteDiff {
        let mut diff = RouteDiff::default();
        for route in &candidate.routes {
            if !self.routes.contains(route) {
                diff.added.push(route.clone());
            }
        }
        for route in &self.routes {
            if !candidate.routes.contains(route) {
                diff.removed.push(route.clone());
            }
        }
        diff.added.sort();
        diff.removed.sort();
        diff
    }

    /// Human-readable route-removal warnings. Empty when no route was removed.
    pub fn removal_warnings(&self, candidate: &WorkerManifest) -> Vec<String> {
        self.route_diff(candidate)
            .removed
            .iter()
            .map(|route| {
                format!(
                    "hotreload: warning: route removed: {} {}",
                    route.method, route.path
                )
            })
            .collect()
    }
}

fn validate_method(method: &str) -> Result<(), ManifestError> {
    let valid = !method.is_empty()
        && method
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || matches!(byte, b'-' | b'_'));
    if valid {
        Ok(())
    } else {
        Err(ManifestError::InvalidRouteMethod {
            method: method.to_string(),
        })
    }
}

fn validate_path(field: &str, path: &str) -> Result<(), ManifestError> {
    let valid = path.starts_with('/') && !path.chars().any(char::is_whitespace);
    if valid {
        Ok(())
    } else {
        Err(ManifestError::InvalidPath {
            field: field.to_string(),
            path: path.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> WorkerManifest {
        WorkerManifest {
            schema_version: 1,
            routes: vec![
                Route {
                    method: "GET".into(),
                    path: "/".into(),
                },
                Route {
                    method: "POST".into(),
                    path: "/submit".into(),
                },
            ],
            health: Some(Health {
                method: "GET".into(),
                path: "/health".into(),
            }),
            migrations: vec!["0001_init".into()],
            capabilities: vec!["stream".into(), "styles".into()],
        }
    }

    #[test]
    fn valid_manifest_round_trips_and_exposes_routes() {
        let manifest = sample();
        manifest.validate().unwrap();
        let parsed = WorkerManifest::parse(manifest.to_json().as_bytes()).unwrap();
        assert_eq!(parsed, manifest);
        assert_eq!(parsed.health_probe(), Some(("GET", "/health")));
        let request = parsed.health_request().unwrap();
        assert_eq!(
            (request.method.as_str(), request.uri.as_str()),
            ("GET", "/health")
        );
        assert!(WorkerManifest::health_ok(&crate::Response::text(204, "")));
        assert!(!WorkerManifest::health_ok(&crate::Response::text(503, "")));
        assert_eq!(parsed.status_paths(), vec!["/", "/health", "/submit"]);
        assert!(parsed.unknown_capabilities().is_empty());
    }

    #[test]
    fn missing_or_unknown_schema_version_is_named() {
        assert_eq!(
            WorkerManifest::parse(b"{}"),
            Err(ManifestError::MissingSchemaVersion)
        );
        assert_eq!(
            WorkerManifest::parse(br#"{"schema_version": 2}"#),
            Err(ManifestError::UnsupportedSchema(2))
        );
    }

    #[test]
    fn malformed_json_is_named() {
        assert!(matches!(
            WorkerManifest::parse(b"{not json"),
            Err(ManifestError::MalformedJson(_))
        ));
        assert!(matches!(
            WorkerManifest::parse(br#"{"schema_version": 1, "routes": "no"}"#),
            Err(ManifestError::MalformedJson(_))
        ));
    }

    #[test]
    fn duplicate_routes_and_invalid_paths_are_rejected() {
        let mut manifest = sample();
        manifest.routes.push(Route {
            method: "GET".into(),
            path: "/".into(),
        });
        assert_eq!(
            manifest.validate(),
            Err(ManifestError::DuplicateRoute {
                method: "GET".into(),
                path: "/".into()
            })
        );
        let mut manifest = sample();
        manifest.routes[0].path = "no-leading-slash".into();
        assert!(matches!(
            manifest.validate(),
            Err(ManifestError::InvalidPath { .. })
        ));
        let mut manifest = sample();
        manifest.routes[0].path = "/has space".into();
        assert!(matches!(
            manifest.validate(),
            Err(ManifestError::InvalidPath { .. })
        ));
        let mut manifest = sample();
        manifest.routes[0].method = "get".into();
        assert!(matches!(
            manifest.validate(),
            Err(ManifestError::InvalidRouteMethod { .. })
        ));
    }

    #[test]
    fn health_must_be_read_only() {
        let mut manifest = sample();
        manifest.health = Some(Health {
            method: "POST".into(),
            path: "/health".into(),
        });
        assert_eq!(
            manifest.validate(),
            Err(ManifestError::NonReadOnlyHealthMethod {
                method: "POST".into()
            })
        );
        manifest.health = Some(Health {
            method: "HEAD".into(),
            path: "/health".into(),
        });
        manifest.validate().unwrap();
    }

    #[test]
    fn migrations_and_capabilities_are_validated() {
        let mut manifest = sample();
        manifest.migrations.push("  ".into());
        assert_eq!(manifest.validate(), Err(ManifestError::EmptyMigrationName));
        let mut manifest = sample();
        manifest.capabilities.push("Bad Cap".into());
        assert!(matches!(
            manifest.validate(),
            Err(ManifestError::InvalidCapability { .. })
        ));
        let mut manifest = sample();
        manifest.capabilities.push("future-flag".into());
        manifest.validate().unwrap();
        assert_eq!(manifest.unknown_capabilities(), vec!["future-flag"]);
    }

    #[test]
    fn route_removal_produces_non_fatal_warning() {
        let old = sample();
        let mut new = sample();
        new.routes.retain(|route| route.path != "/submit");
        new.routes.push(Route {
            method: "GET".into(),
            path: "/new".into(),
        });
        let diff = old.route_diff(&new);
        assert_eq!(
            diff.added,
            vec![Route {
                method: "GET".into(),
                path: "/new".into()
            }]
        );
        assert_eq!(
            diff.removed,
            vec![Route {
                method: "POST".into(),
                path: "/submit".into()
            }]
        );
        assert_eq!(
            old.removal_warnings(&new),
            vec!["hotreload: warning: route removed: POST /submit"]
        );
    }

    #[test]
    fn optional_fields_default_and_empty_manifest_is_valid() {
        let manifest = WorkerManifest::parse(br#"{"schema_version": 1}"#).unwrap();
        assert!(manifest.routes.is_empty());
        assert_eq!(manifest.health_probe(), None);
        assert!(manifest.status_paths().is_empty());
        assert!(manifest.removal_warnings(&sample()).is_empty());
    }
}
