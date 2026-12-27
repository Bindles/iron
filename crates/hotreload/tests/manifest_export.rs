//! Pass/fail tests for the optional worker manifest export.
//!
//! The fixtures are bare `cdylib` workers compiled with `rustc`, so these
//! tests exercise the real loader, validation and reload gate. A worker
//! without `hot_reload_manifest` and the older `hot_reload_routes` export stay
//! covered by the other integration tests.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::time::Duration;

use hotreload::{
    HealthGate, HealthMethod, LoadError, ManifestError, ReloadPolicy, Reloaded, Reloader, Request,
    WorkerManifest, MANIFEST_SCHEMA_VERSION,
};
use hotreload_testkit::TempProject;

const WORKER_TEMPLATE: &str = r##"
#[repr(C)]
pub struct Buffer {
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}

const BODY: &str = "__BODY__";
const FAIL_URI: &str = "__FAIL_URI__";
const MANIFEST: &str = __MANIFEST__;

fn response(status: u16, body_b64: &str) -> Buffer {
    let json = format!("{{\"status\":{status},\"headers\":[],\"body\":\"{body_b64}\"}}");
    let mut bytes = json.into_bytes();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer { ptr, len, cap, status: 0 }
}

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 { __ABI__ }

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 { 1 }

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(request: *const u8, len: usize) -> Buffer {
    let text = if request.is_null() || len == 0 {
        ""
    } else {
        unsafe { std::str::from_utf8(std::slice::from_raw_parts(request, len)).unwrap_or("") }
    };
    if !FAIL_URI.is_empty() && text.contains(&format!("\"uri\":\"{FAIL_URI}\"")) {
        return response(500, "");
    }
    response(200, BODY)
}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {
    if !buffer.ptr.is_null() {
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }
}

__MANIFEST_EXPORT__
"##;

const MANIFEST_EXPORT: &str = r##"
#[no_mangle]
pub extern "C" fn hot_reload_manifest() -> Buffer {
    let mut bytes = MANIFEST.as_bytes().to_vec();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer { ptr, len, cap, status: 0 }
}
"##;

struct WorkerSpec {
    body_b64: &'static str,
    manifest: Option<&'static str>,
    fail_uri: &'static str,
}

impl WorkerSpec {
    fn new(body_b64: &'static str, manifest: Option<&'static str>) -> WorkerSpec {
        WorkerSpec {
            body_b64,
            manifest,
            fail_uri: "",
        }
    }
}

fn compile_worker(temp: &TempProject, spec: WorkerSpec) -> PathBuf {
    let manifest_export = if spec.manifest.is_some() {
        MANIFEST_EXPORT
    } else {
        ""
    };
    let source_text = WORKER_TEMPLATE
        .replace("__ABI__", &format!("{:#x}u64", hotreload::ABI_FINGERPRINT))
        .replace("__BODY__", spec.body_b64)
        .replace(
            "__MANIFEST__",
            &format!("{:?}", spec.manifest.unwrap_or("")),
        )
        .replace("__FAIL_URI__", spec.fail_uri)
        .replace("__MANIFEST_EXPORT__", manifest_export);
    temp.compile_cdylib("hotreload_manifest_worker", &source_text)
        .expect("fixture guest failed to compile")
}

fn body(reloader: &Reloader, uri: &str) -> Vec<u8> {
    reloader
        .handle(Request::new("GET", uri))
        .expect("request succeeds")
        .body
        .to_vec()
}

fn health_policy(path: &str, fail_uri: &str) -> ReloadPolicy {
    let gate = HealthGate::new(HealthMethod::Get, path, Duration::from_millis(200), 0).unwrap();
    let _ = fail_uri;
    ReloadPolicy::default().with_health(gate)
}

const V1_MANIFEST: &str = r#"{
    "schema_version": 1,
    "routes": [
        {"method": "GET", "path": "/"},
        {"method": "get", "path": "/users/:id"}
    ],
    "health": {"method": "GET", "path": "/worker-health"},
    "migrations": ["0001_init", "0002_users"],
    "capabilities": {"stream": true, "styles": true, "cancellation": false, "websocket": true}
}"#;

const V2_MANIFEST: &str = r#"{
    "schema_version": 1,
    "routes": [
        {"method": "GET", "path": "/"},
        {"method": "POST", "path": "/users"}
    ],
    "health": {"method": "HEAD", "path": "/worker-health-v2"},
    "migrations": ["0002_users", "0003_posts"],
    "capabilities": {"stream": true, "styles": false, "cancellation": true}
}"#;

const NO_HEALTH_MANIFEST: &str = r#"{
    "schema_version": 1,
    "routes": [{"method": "GET", "path": "/"}]
}"#;

#[test]
fn manifest_populates_routes_health_migrations_and_capabilities() {
    let first = TempProject::new("v1");
    let second = TempProject::new("v2");
    let bad = TempProject::new("bad-health");
    let v1 = compile_worker(&first, WorkerSpec::new("djE=", Some(V1_MANIFEST)));
    let v2 = compile_worker(&second, WorkerSpec::new("djI=", Some(V2_MANIFEST)));
    let mut bad_spec = WorkerSpec::new("djM=", None);
    bad_spec.manifest = Some(
        r#"{"schema_version":1,"routes":[{"method":"GET","path":"/"}],"health":{"method":"GET","path":"/broken-health"}}"#,
    );
    bad_spec.fail_uri = "/broken-health";
    let bad = compile_worker(&bad, bad_spec);

    // Startup does not probe health, but its manifest metadata is visible.
    let reloader = Reloader::open(&v1).unwrap();
    let journal = reloader.journal();
    assert!(journal.manifest_present);
    assert_eq!(
        journal.manifest_schema_version,
        Some(MANIFEST_SCHEMA_VERSION)
    );
    assert_eq!(
        journal.routes,
        ["GET /", "GET /users/:id"],
        "manifest routes use canonical METHOD /path lines"
    );
    assert_eq!(journal.route_count, 2);
    assert_eq!(journal.route_paths, ["/", "/users/:id"]);
    assert_eq!(journal.migrations, ["0001_init", "0002_users"]);
    assert_eq!(journal.migrations_applied, 2);
    assert_eq!(journal.capabilities.get("stream"), Some(&true));
    assert_eq!(journal.capabilities.get("styles"), Some(&true));
    assert_eq!(journal.capabilities.get("cancellation"), Some(&false));
    assert_eq!(journal.capabilities.get("websocket"), Some(&true));
    assert_eq!(journal.health_path.as_deref(), Some("/worker-health"));
    assert_eq!(journal.health_method.as_deref(), Some("GET"));
    assert_eq!(reloader.route_paths(), ["/", "/users/:id"]);
    assert_eq!(
        reloader.manifest().unwrap().migrations,
        ["0001_init", "0002_users"]
    );
    assert_eq!(body(&reloader, "/"), b"v1");

    // The manifest health path gates the swap even without a host --health flag.
    assert!(matches!(
        reloader.reload_from_outcome(&v2).unwrap(),
        Reloaded::Swapped(_)
    ));
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.health_checks, 1);
    assert_eq!(journal.last_health_ok, Some(true));
    assert_eq!(journal.health_method.as_deref(), Some("HEAD"));
    assert_eq!(journal.health_path.as_deref(), Some("/worker-health-v2"));
    assert_eq!(journal.routes_added, ["POST /users"]);
    assert_eq!(journal.routes_removed, ["GET /users/:id"]);
    assert_eq!(journal.route_paths, ["/", "/users"]);
    assert!(journal.route_changed);
    assert_eq!(journal.migrations, ["0002_users", "0003_posts"]);
    assert_eq!(journal.migrations_applied, 2);
    assert_eq!(journal.capabilities.get("cancellation"), Some(&true));
    assert_eq!(journal.capabilities.get("styles"), Some(&false));

    // A failing manifest health path quarantines the candidate and keeps v2.
    let error = reloader.reload_from_outcome(&bad).unwrap_err();
    assert!(
        matches!(
            &error,
            LoadError::Health { method, path, attempts: 1, detail }
                if method == "GET" && path == "/broken-health" && detail.contains("500")
        ),
        "unexpected error: {error}"
    );
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.state, "quarantined");
    assert!(journal
        .failure_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("/broken-health")));
    // The failed candidate does not replace the serving manifest metadata.
    assert_eq!(journal.health_path.as_deref(), Some("/worker-health-v2"));
    assert_eq!(journal.route_paths, ["/", "/users"]);
}

#[test]
fn manifest_health_wins_over_host_path_and_falls_back_when_absent() {
    let manifest_ok = TempProject::new("manifest-wins-ok");
    let manifest_bad = TempProject::new("manifest-wins-bad");
    let fallback = TempProject::new("host-fallback");
    let no_manifest = TempProject::new("no-manifest");

    // Host path would fail, but the manifest health path passes, so the
    // manifest path wins.
    let mut ok_spec = WorkerSpec::new("djE=", Some(NO_HEALTH_MANIFEST));
    ok_spec.manifest = Some(
        r#"{"schema_version":1,"routes":[{"method":"GET","path":"/"}],"health":{"method":"GET","path":"/worker-health"}}"#,
    );
    ok_spec.fail_uri = "/host-health";
    let ok_worker = compile_worker(&manifest_ok, ok_spec);

    // Host path is healthy, but the manifest health path fails, so the
    // manifest path still wins and the candidate is refused.
    let mut bad_spec = WorkerSpec::new("djI=", Some(NO_HEALTH_MANIFEST));
    bad_spec.manifest = Some(
        r#"{"schema_version":1,"routes":[{"method":"GET","path":"/"}],"health":{"method":"GET","path":"/broken-health"}}"#,
    );
    bad_spec.fail_uri = "/broken-health";
    let bad_worker = compile_worker(&manifest_bad, bad_spec);

    // A manifest without a health block keeps the configured host path.
    let mut fallback_spec = WorkerSpec::new("djM=", Some(NO_HEALTH_MANIFEST));
    fallback_spec.fail_uri = "/host-health";
    let fallback_worker = compile_worker(&fallback, fallback_spec);

    let plain_worker = compile_worker(&no_manifest, WorkerSpec::new("djQ=", None));

    let policy = health_policy("/host-health", "");
    let reloader = Reloader::open_with_policy(&plain_worker, policy).unwrap();
    assert!(!reloader.journal().manifest_present);
    assert_eq!(reloader.journal().route_paths, Vec::<String>::new());
    assert_eq!(
        reloader.journal().health_path.as_deref(),
        Some("/host-health")
    );

    reloader.reload_from(&ok_worker).unwrap();
    let journal = reloader.journal();
    assert_eq!(journal.last_health_ok, Some(true));
    assert_eq!(journal.health_path.as_deref(), Some("/worker-health"));
    assert_eq!(body(&reloader, "/"), b"v1");

    let error = reloader.reload_from_outcome(&bad_worker).unwrap_err();
    assert!(
        matches!(&error, LoadError::Health { path, .. } if path == "/broken-health"),
        "manifest health must take precedence: {error}"
    );
    assert_eq!(body(&reloader, "/"), b"v1");

    reloader.reload_from(&plain_worker).unwrap();
    let error = reloader.reload_from_outcome(&fallback_worker).unwrap_err();
    assert!(
        matches!(&error, LoadError::Health { path, .. } if path == "/host-health"),
        "a manifest without health falls back to the host path: {error}"
    );
}

#[test]
fn malformed_manifests_are_named_load_errors_and_keep_the_old_generation() {
    let good = TempProject::new("good");
    let good_worker = compile_worker(&good, WorkerSpec::new("djE=", None));

    type ManifestCase = (&'static str, &'static str, fn(&ManifestError) -> bool);
    let cases: &[ManifestCase] = &[
        ("bad-json", "{not json", |error| {
            matches!(error, ManifestError::InvalidJson(_))
        }),
        ("bad-version", r#"{"schema_version":2}"#, |error| {
            matches!(
                error,
                ManifestError::UnsupportedSchemaVersion {
                    found: 2,
                    supported: 1
                }
            )
        }),
        (
            "bad-health-method",
            r#"{"schema_version":1,"health":{"method":"POST","path":"/health"}}"#,
            |error| matches!(error, ManifestError::InvalidHealthMethod(method) if method == "POST"),
        ),
        (
            "duplicate-route",
            r#"{"schema_version":1,"routes":[{"method":"GET","path":"/a"},{"method":"get","path":"/a"}]}"#,
            |error| matches!(error, ManifestError::DuplicateRoute { method, path } if method == "GET" && path == "/a"),
        ),
    ];

    let reloader = Reloader::open(&good_worker).unwrap();
    for (label, manifest, expected) in cases {
        let temp = TempProject::new(label);
        let worker = compile_worker(&temp, WorkerSpec::new("djI=", Some(manifest)));
        let error = Reloader::open(&worker).unwrap_err();
        let LoadError::Manifest(manifest_error) = &error else {
            panic!("{label}: expected a named manifest error, got {error}");
        };
        assert!(
            expected(manifest_error),
            "{label}: unexpected error {manifest_error}"
        );
        assert!(
            error.to_string().starts_with("worker manifest: "),
            "{label}: error text should name the manifest: {error}"
        );

        // The bad candidate does not disturb the serving generation.
        let reload_error = reloader.reload_from_outcome(&worker).unwrap_err();
        assert!(
            matches!(reload_error, LoadError::Manifest(_)),
            "{label}: reload should also refuse the manifest: {reload_error}"
        );
        assert_eq!(body(&reloader, "/"), b"v1");
        assert_eq!(reloader.journal().generation, 1);
        assert_eq!(reloader.journal().state, "failed");
        assert!(reloader
            .journal()
            .failure_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("worker manifest")));
    }
}

#[test]
fn a_worker_without_a_manifest_keeps_the_old_behavior() {
    let temp = TempProject::new("no-manifest");
    let worker = compile_worker(&temp, WorkerSpec::new("djE=", None));
    let reloader = Reloader::open(&worker).unwrap();
    let journal = reloader.journal();
    assert!(!journal.manifest_present);
    assert_eq!(journal.manifest_schema_version, None);
    assert_eq!(journal.migrations, Vec::<String>::new());
    assert_eq!(journal.migrations_applied, 0);
    assert_eq!(journal.capabilities.get("stream"), Some(&false));
    assert_eq!(journal.route_paths, Vec::<String>::new());
    assert_eq!(journal.route_count, 0);
    assert!(reloader.manifest().is_none());
    assert_eq!(body(&reloader, "/"), b"v1");

    // The manifest helpers expose the same schema version constant.
    let parsed = WorkerManifest::parse_json(NO_HEALTH_MANIFEST.as_bytes()).unwrap();
    assert_eq!(parsed.schema_version, MANIFEST_SCHEMA_VERSION);
}
