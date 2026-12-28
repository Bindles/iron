//! Pass/fail tests for the hotspike safeguards in `Reloader`.
//!
//! Each fixture is a bare `cdylib` compiled by `rustc` with the C ABI. That
//! keeps the test framework-neutral and exercises the real loader, not a mock.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hotreload::{
    DrainDecision, HealthGate, HealthMethod, LoadError, ReloadPolicy, Reloaded, Reloader, Request,
};
use hotreload_testkit::TempProject;

#[derive(Clone, Copy)]
struct WorkerSpec {
    body_b64: &'static str,
    routes: Option<&'static str>,
    health_plan: &'static [u16],
    health_delay_ms: u64,
    slow_delay_ms: u64,
}

impl WorkerSpec {
    fn new(body_b64: &'static str) -> WorkerSpec {
        WorkerSpec {
            body_b64,
            routes: None,
            health_plan: &[200],
            health_delay_ms: 0,
            slow_delay_ms: 0,
        }
    }
}

const WORKER_TEMPLATE: &str = r##"
use std::sync::atomic::{AtomicUsize, Ordering};

#[repr(C)]
pub struct Buffer {
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}

const BODY: &str = "__BODY__";
const HEALTH_PLAN: &[u16] = &[__HEALTH_PLAN__];
const HEALTH_DELAY_MS: u64 = __HEALTH_DELAY_MS__;
const SLOW_DELAY_MS: u64 = __SLOW_DELAY_MS__;
static HEALTH_CALLS: AtomicUsize = AtomicUsize::new(0);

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
    if text.contains("\"uri\":\"/health\"") {
        if HEALTH_DELAY_MS > 0 {
            std::thread::sleep(std::time::Duration::from_millis(HEALTH_DELAY_MS));
        }
        let index = HEALTH_CALLS.fetch_add(1, Ordering::SeqCst);
        let status = HEALTH_PLAN
            .get(index)
            .copied()
            .unwrap_or_else(|| HEALTH_PLAN.last().copied().unwrap_or(200));
        return response(status, "");
    }
    if text.contains("\"uri\":\"/slow\"") && SLOW_DELAY_MS > 0 {
        std::thread::sleep(std::time::Duration::from_millis(SLOW_DELAY_MS));
    }
    response(200, BODY)
}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {
    if !buffer.ptr.is_null() {
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }
}

__ROUTES_EXPORT__
"##;

const ROUTES_TEMPLATE: &str = r##"
const ROUTES: &str = __ROUTES__;

#[no_mangle]
pub extern "C" fn hot_reload_routes() -> Buffer {
    let mut bytes = ROUTES.as_bytes().to_vec();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer { ptr, len, cap, status: 0 }
}
"##;

fn compile_worker(temp: &TempProject, spec: WorkerSpec) -> PathBuf {
    let routes_export = spec
        .routes
        .map(|routes| ROUTES_TEMPLATE.replace("__ROUTES__", &format!("{routes:?}")))
        .unwrap_or_default();
    let health_plan = spec
        .health_plan
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let source_text = WORKER_TEMPLATE
        .replace("__ABI__", &format!("{:#x}u64", hotreload::ABI_FINGERPRINT))
        .replace("__BODY__", spec.body_b64)
        .replace("__HEALTH_PLAN__", &health_plan)
        .replace("__HEALTH_DELAY_MS__", &spec.health_delay_ms.to_string())
        .replace("__SLOW_DELAY_MS__", &spec.slow_delay_ms.to_string())
        .replace("__ROUTES_EXPORT__", &routes_export);
    temp.compile_cdylib("hotreload_safeguard_worker", &source_text)
        .expect("fixture guest failed to compile")
}

fn body(reloader: &Reloader, uri: &str) -> Vec<u8> {
    reloader
        .handle(Request::new("GET", uri))
        .expect("request succeeds")
        .body
        .to_vec()
}

fn canary_body(reloader: &Reloader, header: &str, value: &str) -> Vec<u8> {
    let mut request = Request::new("GET", "/");
    request
        .headers
        .push((header.to_string(), value.to_string()));
    reloader
        .handle(request)
        .expect("canary request succeeds")
        .body
        .to_vec()
}

fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "condition did not become true within 3 s"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn default_policy_reloads_a_simple_worker() {
    let first = TempProject::new("default-first");
    let second = TempProject::new("default-second");
    let v1 = compile_worker(&first, WorkerSpec::new("djE="));
    let v2 = compile_worker(&second, WorkerSpec::new("djI="));
    let reloader = Reloader::open(&v1).unwrap();
    assert!(reloader.policy().health.is_none());
    assert!(!reloader.policy().canary);
    assert_eq!(body(&reloader, "/"), b"v1");
    assert!(matches!(
        reloader.reload_from_outcome(&v2).unwrap(),
        Reloaded::Swapped(_)
    ));
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.schema_version, hotreload::JOURNAL_SCHEMA_VERSION);
    assert_eq!(journal.generation, 2);
    assert_eq!(journal.state, "serving");
    assert_eq!(journal.reloads, 1);
    let before = reloader.current();
    assert!(matches!(
        reloader.reload_from_outcome(&v2).unwrap(),
        Reloaded::Unchanged
    ));
    assert!(Arc::ptr_eq(&before, &reloader.current()));
    assert_eq!(reloader.journal().generation, 2);
}

#[test]
fn health_gate_rejects_bad_candidates_and_retries_transient_failures() {
    let v1_temp = TempProject::new("health-v1");
    let v2_temp = TempProject::new("health-v2");
    let bad_temp = TempProject::new("health-bad");
    let retry_temp = TempProject::new("health-retry");
    let slow_temp = TempProject::new("health-slow");
    let v1 = compile_worker(&v1_temp, WorkerSpec::new("djE="));
    let v2 = compile_worker(&v2_temp, WorkerSpec::new("djI="));
    let mut bad_spec = WorkerSpec::new("djM=");
    bad_spec.health_plan = &[500];
    let bad = compile_worker(&bad_temp, bad_spec);
    let mut retry_spec = WorkerSpec::new("djQ=");
    retry_spec.health_plan = &[503, 200];
    let retry = compile_worker(&retry_temp, retry_spec);
    let mut slow_spec = WorkerSpec::new("djU=");
    slow_spec.health_delay_ms = 400;
    let slow = compile_worker(&slow_temp, slow_spec);

    let gate =
        HealthGate::new(HealthMethod::Get, "/health", Duration::from_millis(200), 0).unwrap();
    let policy = ReloadPolicy::default().with_health(gate);
    let reloader = Reloader::open_with_policy(&v1, policy).unwrap();

    // Pass: candidate answers 200.
    reloader.reload_from(&v2).unwrap();
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.state, "serving");
    assert_eq!(journal.last_health_ok, Some(true));
    assert_eq!(journal.health_checks, 1);
    assert_eq!(journal.health_failures, 0);

    // Fail: candidate answers 500; old generation stays and candidate is quarantined.
    let error = reloader.reload_from_outcome(&bad).unwrap_err();
    assert!(
        matches!(&error, LoadError::Health { path, attempts: 1, detail, .. }
            if path == "/health" && detail.contains("500")),
        "unexpected error: {error}"
    );
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.state, "quarantined");
    assert_eq!(journal.generation, 2);
    wait_until(|| reloader.journal().live_generations == 1);
    assert_eq!(
        reloader.journal().live_generations,
        1,
        "quarantined candidate unloaded"
    );
    let journal = reloader.journal();
    assert_eq!(journal.pinned_generations, 0);
    assert_eq!(journal.last_health_ok, Some(false));
    assert_eq!(journal.health_failures, 1);
    assert!(journal
        .failure_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("/health") && reason.contains("500")));

    // Pass with one retry: first probe is 503, second is 200.
    let retry_gate =
        HealthGate::new(HealthMethod::Get, "/health", Duration::from_millis(200), 1).unwrap();
    let retry_policy = ReloadPolicy::default().with_health(retry_gate);
    let retry_reloader = Reloader::open_with_policy(&v2, retry_policy).unwrap();
    retry_reloader.reload_from(&retry).unwrap();
    assert_eq!(body(&retry_reloader, "/"), b"v4");
    let journal = retry_reloader.journal();
    assert_eq!(journal.last_health_ok, Some(true));
    assert_eq!(journal.health_checks, 2);
    assert_eq!(journal.health_failures, 1);

    // Fail on timeout: no response inside 40 ms.
    let timeout_gate =
        HealthGate::new(HealthMethod::Head, "/health", Duration::from_millis(40), 0).unwrap();
    let timeout_policy = ReloadPolicy::default().with_health(timeout_gate);
    let timeout_reloader = Reloader::open_with_policy(&v2, timeout_policy).unwrap();
    let error = timeout_reloader.reload_from_outcome(&slow).unwrap_err();
    assert!(
        matches!(&error, LoadError::Health { method, detail, .. }
            if method == "HEAD" && detail.contains("no response within")),
        "unexpected timeout error: {error}"
    );
    assert_eq!(body(&timeout_reloader, "/"), b"v2");
    assert_eq!(timeout_reloader.journal().state, "quarantined");
    wait_until(|| timeout_reloader.journal().live_generations == 1);
}

#[test]
fn canary_is_isolated_then_promotes_or_rolls_back() {
    let v1_temp = TempProject::new("canary-v1");
    let v2_temp = TempProject::new("canary-v2");
    let v3_temp = TempProject::new("canary-v3");
    let v1 = compile_worker(&v1_temp, WorkerSpec::new("djE="));
    let v2 = compile_worker(&v2_temp, WorkerSpec::new("djI="));
    let v3 = compile_worker(&v3_temp, WorkerSpec::new("djM="));
    let identity_v1 = hotreload::staging::artifact_identity(&v1).unwrap();
    let identity_v2 = hotreload::staging::artifact_identity(&v2).unwrap();
    let policy = ReloadPolicy::default().with_canary(true);
    let reloader = Reloader::open_with_policy(&v1, policy).unwrap();

    // Fail path: promote/rollback without a canary is a conflict.
    assert!(matches!(
        reloader.promote_canary(),
        Err(LoadError::NoCanary)
    ));
    assert!(matches!(
        reloader.rollback_canary(),
        Err(LoadError::NoCanary)
    ));

    // Pass path: v2 loads as a canary; normal traffic stays on v1.
    let outcome = reloader.reload_from_outcome(&v2).unwrap();
    assert!(matches!(outcome, Reloaded::Canary(_)));
    assert_eq!(body(&reloader, "/"), b"v1");
    assert_eq!(canary_body(&reloader, "X-HotReload-Canary", "1"), b"v2");
    assert_eq!(canary_body(&reloader, "X-Hotspike-Canary", "true"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.generation, 1);
    assert_eq!(journal.state, "canary_ready");
    assert!(journal.canary_ready);
    assert_eq!(journal.canary_generation, Some(2));
    assert_eq!(journal.artifact_identity, Some(identity_v1.text()));
    assert_eq!(journal.canary_artifact_identity, Some(identity_v2.text()));
    assert_eq!(journal.live_generations, 2);
    assert_eq!(
        journal.pinned_generations, 0,
        "a ready canary is not pinned"
    );

    // Promote: normal traffic moves to v2 and generation advances.
    let promoted = reloader.promote_canary().unwrap();
    assert_eq!(promoted.abi(), hotreload::ABI_FINGERPRINT);
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.generation, 2);
    assert!(!journal.canary_ready);
    assert_eq!(journal.state, "serving");
    assert_eq!(journal.artifact_identity, Some(identity_v2.text()));
    assert_eq!(journal.canary_artifact_identity, None);
    assert!(journal.events.iter().any(|event| event.kind == "promote"));

    // Rollback: v3 canary is discarded; primary stays v2.
    assert!(matches!(
        reloader.reload_from_outcome(&v3).unwrap(),
        Reloaded::Canary(_)
    ));
    assert_eq!(canary_body(&reloader, "X-HotReload-Canary", "1"), b"v3");
    reloader.rollback_canary().unwrap();
    assert_eq!(body(&reloader, "/"), b"v2");
    assert_eq!(canary_body(&reloader, "X-HotReload-Canary", "1"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.generation, 2);
    assert_eq!(journal.rollbacks, 1);
    assert!(!journal.canary_ready);
    assert!(matches!(
        reloader.promote_canary(),
        Err(LoadError::NoCanary)
    ));
}

#[test]
fn canary_promotion_rechecks_health_and_keeps_the_candidate_on_failure() {
    let v1_temp = TempProject::new("promote-health-v1");
    let v2_temp = TempProject::new("promote-health-v2");
    let v1 = compile_worker(&v1_temp, WorkerSpec::new("djE="));
    let mut spec = WorkerSpec::new("djI=");
    // First health call passes for the canary load; the promotion probe fails.
    spec.health_plan = &[200, 503];
    let v2 = compile_worker(&v2_temp, spec);
    let gate =
        HealthGate::new(HealthMethod::Get, "/health", Duration::from_millis(200), 0).unwrap();
    let policy = ReloadPolicy::default().with_canary(true).with_health(gate);
    let reloader = Reloader::open_with_policy(&v1, policy).unwrap();
    assert!(matches!(
        reloader.reload_from_outcome(&v2).unwrap(),
        Reloaded::Canary(_)
    ));
    let error = reloader.promote_canary().unwrap_err();
    assert!(
        matches!(&error, LoadError::Health { detail, .. } if detail.contains("503")),
        "unexpected error: {error}"
    );
    assert_eq!(body(&reloader, "/"), b"v1");
    assert_eq!(canary_body(&reloader, "X-HotReload-Canary", "1"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.generation, 1);
    assert!(journal.canary_ready);
    assert_eq!(journal.state, "canary_ready");
    assert_eq!(journal.last_health_ok, Some(false));
    assert!(journal
        .failure_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("503")));
    reloader.rollback_canary().unwrap();
    assert_eq!(body(&reloader, "/"), b"v1");
}

#[test]
fn route_fingerprint_reports_added_removed_and_unchanged_routes() {
    let v1_temp = TempProject::new("routes-v1");
    let v2_temp = TempProject::new("routes-v2");
    let v3_temp = TempProject::new("routes-v3");
    let mut spec1 = WorkerSpec::new("djE=");
    spec1.routes = Some("GET /\nGET /health\nGET /users\n");
    let mut spec2 = WorkerSpec::new("djI=");
    spec2.routes = Some("GET /\nGET /health\nGET /admin\n");
    let mut spec3 = WorkerSpec::new("djM=");
    spec3.routes = Some("GET /admin\nGET /health\nGET /\n");
    let v1 = compile_worker(&v1_temp, spec1);
    let v2 = compile_worker(&v2_temp, spec2);
    let v3 = compile_worker(&v3_temp, spec3);
    let reloader = Reloader::open(&v1).unwrap();
    let initial = reloader.journal();
    assert_eq!(initial.route_count, 3);
    let initial_fingerprint = initial.route_fingerprint.clone().expect("fingerprint");
    assert_eq!(initial_fingerprint.len(), 16);

    reloader.reload_from(&v2).unwrap();
    let changed = reloader.journal();
    assert_eq!(changed.route_count, 3);
    assert_ne!(
        changed.route_fingerprint.as_deref(),
        Some(initial_fingerprint.as_str())
    );
    assert!(changed.route_changed);
    assert_eq!(changed.routes_added, ["GET /admin"]);
    assert_eq!(changed.routes_removed, ["GET /users"]);
    assert!(changed
        .events
        .iter()
        .any(|event| event.kind == "reload" && event.route_changed));

    // Same routes in a different line order are unchanged after sorting.
    reloader.reload_from(&v3).unwrap();
    let same = reloader.journal();
    assert!(!same.route_changed);
    assert!(same.routes_added.is_empty());
    assert!(same.routes_removed.is_empty());
    assert_eq!(same.route_fingerprint, changed.route_fingerprint);
}

#[test]
fn reload_journal_records_success_failure_and_bounded_events() {
    let v1_temp = TempProject::new("journal-v1");
    let v2_temp = TempProject::new("journal-v2");
    let v1 = compile_worker(&v1_temp, WorkerSpec::new("djE="));
    let v2 = compile_worker(&v2_temp, WorkerSpec::new("djI="));
    let reloader = Reloader::open(&v1).unwrap();
    let initial = reloader.journal();
    assert_eq!(initial.schema_version, hotreload::JOURNAL_SCHEMA_VERSION);
    assert_eq!(initial.generation, 1);
    assert_eq!(initial.state, "serving");
    assert_eq!(initial.health_path, None);
    assert!(initial.events.iter().any(|event| event.kind == "startup"));

    reloader.begin_reload();
    assert_eq!(reloader.journal().state, "building");
    reloader.reload_from(&v2).unwrap();
    let success = reloader.journal();
    assert_eq!(success.generation, 2);
    assert_eq!(success.reloads, 1);
    assert_eq!(success.failures, 0);
    assert!(success.last_success_unix_ms.is_some());
    assert!(success.events.iter().any(|event| event.kind == "reload"));
    let json: serde_json::Value =
        serde_json::from_str(&reloader.journal_json()).expect("journal is JSON");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["generation"], 2);
    assert_eq!(json["state"], "serving");

    let missing = v2.with_file_name("missing-worker.so");
    let error = reloader.reload_from_outcome(&missing).unwrap_err();
    assert!(matches!(error, LoadError::Stage(_)));
    let failed = reloader.journal();
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.generation, 2);
    assert_eq!(failed.failures, 1);
    assert!(failed.failure_reason.is_some());
    assert!(failed.events.iter().any(|event| event.kind == "failure"));
    assert!(failed.events.len() <= 32);
}

#[test]
fn reload_journal_records_stable_artifact_identity_and_in_place_rewrite_is_named() {
    use std::io::{Seek, SeekFrom, Write};

    let v1_temp = TempProject::new("identity-v1");
    let v2_temp = TempProject::new("identity-v2");
    let v1 = compile_worker(&v1_temp, WorkerSpec::new("djE="));
    let v2 = compile_worker(&v2_temp, WorkerSpec::new("djI="));
    let identity_v1 = hotreload::staging::artifact_identity(&v1).unwrap();
    let identity_v2 = hotreload::staging::artifact_identity(&v2).unwrap();
    assert_ne!(identity_v1, identity_v2);

    let reloader = Reloader::open(&v1).unwrap();
    let initial = reloader.journal();
    assert_eq!(initial.artifact_identity, Some(identity_v1.text()));
    assert_eq!(
        initial.artifact_hash_algorithm,
        hotreload::staging::ARTIFACT_HASH_ALGORITHM
    );
    assert_eq!(initial.canary_artifact_identity, None);
    let json: serde_json::Value =
        serde_json::from_str(&reloader.journal_json()).expect("journal is JSON");
    assert_eq!(json["artifact_identity"], identity_v1.text());
    assert_eq!(
        json["artifact_hash_algorithm"],
        hotreload::staging::ARTIFACT_HASH_ALGORITHM
    );

    reloader.reload_from(&v2).unwrap();
    let swapped = reloader.journal();
    assert_eq!(swapped.artifact_identity, Some(identity_v2.text()));
    assert!(matches!(
        reloader.reload_from_outcome(&v2).unwrap(),
        Reloaded::Unchanged
    ));
    assert_eq!(
        reloader.journal().artifact_identity,
        Some(identity_v2.text())
    );

    // A same-size in-place rewrite changes the source snapshot and must not
    // leave a staged name that could be loaded. Use a fresh source that is not
    // mapped by the reloader (Windows locks a loaded DLL against writes).
    let rewrite_source = std::env::temp_dir().join(format!(
        "hotreload-identity-rewrite-{}-{}.bin",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::write(&rewrite_source, b"generation bytes").unwrap();
    let staged = hotreload::staging::stage_snapshot(&rewrite_source).expect("stage snapshot");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(&rewrite_source)
        .unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(b"different bytes!").unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    drop(file);
    let error = staged.verify().unwrap_err();
    assert!(
        error.to_string().contains("artifact-changed-in-place"),
        "{error}"
    );
    assert!(!staged.path().exists());
    let _ = std::fs::remove_file(&rewrite_source);
}

#[test]
fn drain_bound_warns_once_kills_on_timeout_and_clears_after_in_flight_finishes() {
    let v1_temp = TempProject::new("drain-v1");
    let v2_temp = TempProject::new("drain-v2");
    let mut slow_spec = WorkerSpec::new("djE=");
    slow_spec.slow_delay_ms = 300;
    let v1 = compile_worker(&v1_temp, slow_spec);
    let v2 = compile_worker(&v2_temp, WorkerSpec::new("djI="));
    let policy = ReloadPolicy::default()
        .with_drain_bounds(Duration::from_millis(20), Duration::from_millis(60));
    let reloader = Arc::new(Reloader::open_with_policy(&v1, policy).unwrap());

    // No old generation: the drain bound is clear.
    assert_eq!(reloader.check_drain(1_000), DrainDecision::Clear);

    // A slow in-flight request pins v1 while v2 becomes primary.
    let request_reloader = Arc::clone(&reloader);
    let in_flight = std::thread::spawn(move || {
        request_reloader
            .handle(Request::new("GET", "/slow"))
            .expect("slow request succeeds")
            .body
            .to_vec()
    });
    wait_until(|| reloader.journal().in_flight == 1);
    let before_swap = reloader.journal();
    assert_eq!(before_swap.in_flight, 1);
    assert_eq!(before_swap.live_generations, 1);
    reloader.reload_from(&v2).unwrap();
    let pinned = reloader.journal();
    assert_eq!(pinned.generation, 2);
    assert_eq!(pinned.live_generations, 2);
    assert_eq!(pinned.pinned_generations, 1);
    assert_eq!(body(&reloader, "/"), b"v2");

    let t0 = 10_000u64;
    assert_eq!(
        reloader.check_drain(t0),
        DrainDecision::Continue {
            pinned: 1,
            since_unix_ms: t0,
            elapsed_ms: 0
        }
    );
    assert!(matches!(
        reloader.check_drain(t0 + 25),
        DrainDecision::Warn { pinned: 1, .. }
    ));
    // The warning is emitted once, not on every poll.
    assert!(matches!(
        reloader.check_drain(t0 + 30),
        DrainDecision::Continue { pinned: 1, .. }
    ));
    assert!(matches!(
        reloader.check_drain(t0 + 70),
        DrainDecision::Kill { pinned: 1, .. }
    ));
    let killed = reloader.journal();
    assert_eq!(killed.drain_warnings, 1);
    assert_eq!(killed.state, "restart_required");
    assert!(killed
        .failure_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("drain kill bound")));

    let old_body = in_flight.join().unwrap();
    assert_eq!(old_body, b"v1", "the old generation finishes its request");
    wait_until(|| {
        let journal = reloader.journal();
        journal.in_flight == 0 && journal.pinned_generations == 0
    });
    // A later poll after the old generation is gone clears the interval.
    assert_eq!(reloader.check_drain(t0 + 500), DrainDecision::Clear);
    assert_eq!(reloader.journal().pinned_generations, 0);
}

#[test]
fn generation_cap_allows_loads_until_the_limit_then_refuses_without_unloading_primary() {
    let v1_temp = TempProject::new("cap-v1");
    let v2_temp = TempProject::new("cap-v2");
    let v3_temp = TempProject::new("cap-v3");
    let v1 = compile_worker(&v1_temp, WorkerSpec::new("djE="));
    let v2 = compile_worker(&v2_temp, WorkerSpec::new("djI="));
    let v3 = compile_worker(&v3_temp, WorkerSpec::new("djM="));
    let policy = ReloadPolicy::default().with_max_generations(2);
    let reloader = Reloader::open_with_policy(&v1, policy).unwrap();
    let initial = reloader.journal();
    assert_eq!(initial.loaded_generations, 1);
    assert_eq!(initial.max_generations, 2);

    // Pass: one reload reaches the cap without error.
    reloader.reload_from(&v2).unwrap();
    let at_cap = reloader.journal();
    assert_eq!(at_cap.generation, 2);
    assert_eq!(at_cap.loaded_generations, 2);
    assert_eq!(at_cap.live_generations, 1);
    assert_eq!(body(&reloader, "/"), b"v2");

    // Fail: the next distinct artifact is refused before loading.
    let error = reloader.reload_from_outcome(&v3).unwrap_err();
    assert!(matches!(
        error,
        LoadError::GenerationLimit {
            loaded: 2,
            limit: 2
        }
    ));
    assert_eq!(body(&reloader, "/"), b"v2");
    let refused = reloader.journal();
    assert_eq!(refused.generation, 2);
    assert_eq!(refused.loaded_generations, 2);
    assert_eq!(refused.live_generations, 1);
    assert_eq!(refused.max_generations, 2);
    assert_eq!(refused.state, "restart_required");
    assert!(refused
        .failure_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("generation limit reached")));
    assert!(matches!(
        reloader.reload_from(&v3),
        Err(LoadError::GenerationLimit { .. })
    ));
}
