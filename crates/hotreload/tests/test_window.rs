//! Pass/fail tests for the post-swap test window and automatic rollback.
//!
//! Fixtures are bare `cdylib` workers compiled by `rustc`, so the tests use the
//! real loader, request path and stream dispatch path.

#![cfg(feature = "loader")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hotreload::{
    DrainDecision, GenerationSource, HandleError, ReloadPolicy, Reloaded, Reloader, Request,
    TestWindowPolicy, DEFAULT_TEST_WINDOW_DURATION, DEFAULT_TEST_WINDOW_REQUESTS,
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
const SLOW_MS: u64 = __SLOW_MS__;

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
    if text.contains("\"uri\":\"/panic\"") {
        return Buffer { ptr: std::ptr::null_mut(), len: 0, cap: 0, status: 2 };
    }
    if text.contains("\"uri\":\"/fail\"") {
        return response(500, "");
    }
    if text.contains("\"uri\":\"/slow\"") && SLOW_MS > 0 {
        std::thread::sleep(std::time::Duration::from_millis(SLOW_MS));
    }
    response(200, BODY)
}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {
    if !buffer.ptr.is_null() {
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }
}
"##;

fn compile_worker(temp: &TempProject, body_b64: &str, slow_ms: u64) -> PathBuf {
    let source_text = WORKER_TEMPLATE
        .replace("__ABI__", &format!("{:#x}u64", hotreload::ABI_FINGERPRINT))
        .replace("__BODY__", body_b64)
        .replace("__SLOW_MS__", &slow_ms.to_string());
    temp.compile_cdylib("hotreload_window_worker", &source_text)
        .expect("fixture guest failed to compile")
}

struct Worker {
    _temp: TempProject,
    path: PathBuf,
}

impl AsRef<Path> for Worker {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

fn worker(body_b64: &str) -> Worker {
    let temp = TempProject::new(body_b64);
    let path = compile_worker(&temp, body_b64, 0);
    Worker { _temp: temp, path }
}

fn slow_worker(body_b64: &str, slow_ms: u64) -> Worker {
    let temp = TempProject::new(&format!("slow-{body_b64}"));
    let path = compile_worker(&temp, body_b64, slow_ms);
    Worker { _temp: temp, path }
}

fn window_policy(duration_ms: u64, max_requests: u64, failure_threshold: u32) -> ReloadPolicy {
    let window = TestWindowPolicy::new(
        Duration::from_millis(duration_ms),
        max_requests,
        failure_threshold,
    )
    .expect("valid test window");
    ReloadPolicy::default().with_test_window(window)
}

fn get(reloader: &Reloader, uri: &str) -> Result<hotreload::Response, HandleError> {
    reloader.handle(Request::new("GET", uri))
}

fn body(reloader: &Reloader, uri: &str) -> Vec<u8> {
    get(reloader, uri).expect("request succeeds").body.to_vec()
}

fn now_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

fn wait_for_in_flight(reloader: &Reloader) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while reloader.journal().in_flight == 0 {
        assert!(
            Instant::now() < deadline,
            "request did not enter the generation in time"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn test_window_policy_validation_and_defaults() {
    let window = TestWindowPolicy::default();
    assert_eq!(window.duration, DEFAULT_TEST_WINDOW_DURATION);
    assert_eq!(window.max_requests, DEFAULT_TEST_WINDOW_REQUESTS);
    assert_eq!(window.failure_threshold, 1);
    assert!(TestWindowPolicy::new(Duration::ZERO, 0, 1)
        .unwrap_err()
        .contains("duration or a request limit"));
    assert!(TestWindowPolicy::new(Duration::from_millis(10), 0, 0)
        .unwrap_err()
        .contains("at least 1"));
    assert!(ReloadPolicy::default().test_window.is_none());
}

#[test]
fn a_clean_test_window_passes_by_time_and_by_request_count() {
    // Time-bounded window: no request is needed to retire the old generation.
    let v1 = worker("djE=");
    let v2 = worker("djI=");
    let reloader = Reloader::open_with_policy(v1.path.clone(), window_policy(80, 0, 1)).unwrap();
    assert!(matches!(
        reloader.reload_from_outcome(&v2).unwrap(),
        Reloaded::Swapped(_)
    ));
    let journal = reloader.journal();
    assert_eq!(journal.state, "testing");
    assert!(journal.test_window_active);
    assert_eq!(journal.test_window_state, "testing");
    assert!(journal.test_window_healthy);
    assert_eq!(journal.test_window_ms, 80);
    assert_eq!(journal.test_window_requests, 0);
    assert_eq!(
        journal.live_generations, 2,
        "candidate and ready old generation"
    );
    assert_eq!(journal.pinned_generations, 0, "the reserve is not draining");
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert!(journal.test_window_active);
    assert_eq!(journal.test_window_requests, 1);

    std::thread::sleep(Duration::from_millis(130));
    let journal = reloader.journal();
    assert_eq!(journal.state, "serving");
    assert!(!journal.test_window_active);
    assert_eq!(journal.test_window_state, "passed");
    assert!(journal.test_window_healthy);
    assert_eq!(journal.test_window_requests, 1);
    assert_eq!(journal.rollbacks, 0);
    assert_eq!(journal.live_generations, 1, "old generation was retired");
    assert_eq!(journal.pinned_generations, 0);
    assert!(journal
        .events
        .iter()
        .any(|event| event.kind == "test_window_passed"));
    assert_eq!(body(&reloader, "/"), b"v2");

    // Request-bounded window: the old generation retires on the last request.
    let v1 = worker("djE=");
    let v2 = worker("djI=");
    let reloader = Reloader::open_with_policy(v1.path.clone(), window_policy(0, 2, 1)).unwrap();
    reloader.reload_from(&v2).unwrap();
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert!(journal.test_window_active);
    assert_eq!(journal.test_window_requests, 1);
    assert_eq!(journal.live_generations, 2);
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert!(!journal.test_window_active);
    assert_eq!(journal.test_window_state, "passed");
    assert_eq!(journal.test_window_requests, 2);
    assert_eq!(journal.live_generations, 1);
    assert_eq!(body(&reloader, "/"), b"v2");
}

#[test]
fn a_single_5xx_rolls_back_to_the_previous_generation() {
    let v1 = worker("djE=");
    let v2 = worker("djI=");
    let reloader = Reloader::open_with_policy(v1.path.clone(), window_policy(5000, 10, 1)).unwrap();
    reloader.reload_from(&v2).unwrap();
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.generation, 2);
    assert_eq!(journal.state, "testing");
    assert_eq!(journal.test_window_requests, 1);

    // The failing request returns its 500, then the old generation serves.
    let response = get(&reloader, "/fail").unwrap();
    assert_eq!(response.status, 500);
    let journal = reloader.journal();
    assert_eq!(journal.state, "quarantined");
    assert!(!journal.test_window_active);
    assert_eq!(journal.test_window_state, "rolled_back");
    assert!(!journal.test_window_healthy);
    assert_eq!(journal.generation, 3);
    assert_eq!(journal.rollbacks, 1);
    assert_eq!(journal.test_window_rollbacks, 1);
    assert_eq!(journal.failures, 1);
    assert_eq!(journal.test_window_requests, 2);
    assert_eq!(journal.test_window_failures, 1);
    assert_eq!(journal.test_window_5xx, 1);
    assert_eq!(journal.test_window_panics, 0);
    assert!(
        journal
            .failure_reason
            .as_deref()
            .is_some_and(
                |reason| reason.contains("test window rollback") && reason.contains("HTTP 500")
            ),
        "unexpected reason: {:?}",
        journal.failure_reason
    );
    assert!(journal.events.iter().any(|event| {
        event.kind == "rollback"
            && event
                .failure_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("HTTP 500"))
    }));
    assert_eq!(journal.live_generations, 1);
    assert_eq!(journal.pinned_generations, 0);
    assert_eq!(body(&reloader, "/"), b"v1");
    assert_eq!(reloader.journal().state, "quarantined");
}

#[test]
fn a_panic_rolls_back_and_repeated_failures_roll_back_again() {
    let v1 = worker("djE=");
    let v2 = worker("djI=");
    let v3 = worker("djM=");
    let reloader = Reloader::open_with_policy(v1.path.clone(), window_policy(5000, 0, 1)).unwrap();

    reloader.reload_from(&v2).unwrap();
    let error = get(&reloader, "/panic").unwrap_err();
    assert!(matches!(&error, HandleError::Guest(2)), "got {error:?}");
    let journal = reloader.journal();
    assert_eq!(journal.state, "quarantined");
    assert_eq!(journal.test_window_state, "rolled_back");
    assert_eq!(journal.rollbacks, 1);
    assert_eq!(journal.test_window_rollbacks, 1);
    assert_eq!(journal.test_window_failures, 1);
    assert_eq!(journal.test_window_panics, 1);
    assert_eq!(journal.test_window_5xx, 0);
    assert!(
        journal
            .failure_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("panicked")),
        "unexpected reason: {:?}",
        journal.failure_reason
    );
    assert_eq!(body(&reloader, "/"), b"v1");

    // A second bad generation starts a new window and rolls back too.
    reloader.reload_from(&v3).unwrap();
    let journal = reloader.journal();
    assert_eq!(journal.state, "testing");
    assert!(journal.test_window_active);
    assert_eq!(journal.generation, 4);
    let response = get(&reloader, "/fail").unwrap();
    assert_eq!(response.status, 500);
    let journal = reloader.journal();
    assert_eq!(journal.rollbacks, 2);
    assert_eq!(journal.test_window_rollbacks, 2);
    assert_eq!(journal.test_window_state, "rolled_back");
    assert_eq!(journal.generation, 5);
    assert_eq!(body(&reloader, "/"), b"v1");
}

#[test]
fn rollback_keeps_an_in_flight_candidate_request_until_it_finishes() {
    let v1 = worker("djE=");
    let v2 = slow_worker("djI=", 300);
    let reloader =
        Arc::new(Reloader::open_with_policy(v1.path.clone(), window_policy(5000, 0, 1)).unwrap());
    reloader.reload_from(&v2).unwrap();
    assert_eq!(reloader.journal().state, "testing");

    let slow_reloader = Arc::clone(&reloader);
    let slow = std::thread::spawn(move || body(&slow_reloader, "/slow"));
    wait_for_in_flight(&reloader);

    let response = get(&reloader, "/fail").unwrap();
    assert_eq!(response.status, 500);
    let journal = reloader.journal();
    assert_eq!(journal.state, "quarantined");
    assert_eq!(journal.test_window_state, "rolled_back");
    assert_eq!(
        journal.live_generations, 2,
        "old primary plus pinned candidate"
    );
    assert_eq!(journal.pinned_generations, 1);
    assert!(matches!(
        reloader.check_drain(now_ms()),
        DrainDecision::Continue { pinned: 1, .. }
    ));
    assert_eq!(body(&reloader, "/"), b"v1");

    // The old request keeps the candidate mapped and still returns its body.
    assert_eq!(slow.join().unwrap(), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.live_generations, 1);
    assert_eq!(journal.pinned_generations, 0);
    assert_eq!(reloader.check_drain(now_ms()), DrainDecision::Clear);
}

#[test]
fn passing_window_retires_the_old_generation_through_drain() {
    let v1 = slow_worker("djE=", 300);
    let v2 = worker("djI=");
    let reloader =
        Arc::new(Reloader::open_with_policy(v1.path.clone(), window_policy(5000, 1, 1)).unwrap());

    let old_reloader = Arc::clone(&reloader);
    let old_request = std::thread::spawn(move || body(&old_reloader, "/slow"));
    wait_for_in_flight(&reloader);
    reloader.reload_from(&v2).unwrap();
    assert_eq!(body(&reloader, "/"), b"v2");
    let journal = reloader.journal();
    assert_eq!(journal.test_window_state, "passed");
    assert_eq!(
        journal.live_generations, 2,
        "old request still pins the old image"
    );
    assert_eq!(journal.pinned_generations, 1);
    assert!(matches!(
        reloader.check_drain(now_ms()),
        DrainDecision::Continue { pinned: 1, .. }
    ));

    assert_eq!(old_request.join().unwrap(), b"v1");
    let journal = reloader.journal();
    assert_eq!(journal.live_generations, 1);
    assert_eq!(journal.pinned_generations, 0);
    assert_eq!(reloader.check_drain(now_ms()), DrainDecision::Clear);
    assert_eq!(body(&reloader, "/"), b"v2");
}

#[test]
fn canary_promotion_starts_a_test_window_and_rolls_back() {
    let v1 = worker("djE=");
    let v2 = worker("djI=");
    let policy = window_policy(5000, 10, 1).with_canary(true);
    let reloader = Reloader::open_with_policy(v1.path.clone(), policy).unwrap();

    // A canary load does not start a test window until promotion.
    assert!(matches!(
        reloader.reload_from_outcome(&v2).unwrap(),
        Reloaded::Canary(_)
    ));
    let journal = reloader.journal();
    assert_eq!(journal.state, "canary_ready");
    assert!(journal.canary_ready);
    assert!(!journal.test_window_active);
    assert_eq!(journal.test_window_state, "idle");
    assert_eq!(body(&reloader, "/"), b"v1");

    // Canary rollback is not a test-window rollback.
    reloader.rollback_canary().unwrap();
    let journal = reloader.journal();
    assert_eq!(journal.rollbacks, 1);
    assert_eq!(journal.test_window_rollbacks, 0);
    assert_eq!(journal.state, "serving");

    // Promotion starts the trial; a 5xx rolls the promoted candidate back.
    assert!(matches!(
        reloader.reload_from_outcome(&v2).unwrap(),
        Reloaded::Canary(_)
    ));
    reloader.promote_canary().unwrap();
    let journal = reloader.journal();
    assert_eq!(journal.state, "testing");
    assert!(journal.test_window_active);
    assert_eq!(journal.live_generations, 2);
    assert_eq!(journal.pinned_generations, 0);
    assert_eq!(body(&reloader, "/"), b"v2");
    assert_eq!(get(&reloader, "/fail").unwrap().status, 500);
    let journal = reloader.journal();
    assert_eq!(journal.state, "quarantined");
    assert_eq!(journal.test_window_state, "rolled_back");
    assert!(!journal.canary_ready);
    assert_eq!(journal.rollbacks, 2);
    assert_eq!(journal.test_window_rollbacks, 1);
    assert!(journal
        .failure_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("test window rollback")));
    assert_eq!(body(&reloader, "/"), b"v1");
}

#[test]
fn stream_dispatch_5xx_rolls_back_immediately_and_clean_stream_counts() {
    let v1 = worker("djE=");
    let v2 = worker("djI=");
    let v3 = worker("djM=");
    let reloader = Reloader::open_with_policy(v1.path.clone(), window_policy(5000, 10, 1)).unwrap();
    reloader.reload_from(&v2).unwrap();

    // The v1 fixture has no stream export, so dispatch_stream falls back to the
    // buffered call and emits a head. A 5xx head triggers rollback at once.
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let collected = Arc::clone(&events);
    reloader
        .dispatch_stream(
            Request::new("GET", "/fail"),
            Box::new(move |event| {
                collected.lock().unwrap().push(event);
                true
            }),
        )
        .unwrap();
    let events = events.lock().unwrap();
    assert!(events.iter().any(|event| matches!(
        event,
        hotreload::protocol::StreamEvent::Head(head) if head.status == 500
    )));
    drop(events);
    let journal = reloader.journal();
    assert_eq!(journal.test_window_state, "rolled_back");
    assert_eq!(journal.test_window_5xx, 1);
    assert_eq!(journal.test_window_rollbacks, 1);
    assert_eq!(body(&reloader, "/"), b"v1");

    // A clean streamed request counts toward the window after it finishes.
    reloader.reload_from(&v3).unwrap();
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let collected = Arc::clone(&events);
    reloader
        .dispatch_stream(
            Request::new("GET", "/ok"),
            Box::new(move |event| {
                collected.lock().unwrap().push(event);
                true
            }),
        )
        .unwrap();
    let events = events.lock().unwrap();
    assert!(events.iter().any(
        |event| matches!(event, hotreload::protocol::StreamEvent::Head(head) if head.status == 200)
    ));
    drop(events);
    let journal = reloader.journal();
    assert_eq!(journal.state, "testing");
    assert!(journal.test_window_active);
    assert_eq!(journal.test_window_requests, 1);
    assert_eq!(journal.test_window_failures, 0);
    assert_eq!(body(&reloader, "/"), b"v3");
}

#[test]
fn a_failure_below_the_threshold_still_lets_the_window_pass() {
    let v1 = worker("djE=");
    let v2 = worker("djI=");
    let reloader = Reloader::open_with_policy(v1.path.clone(), window_policy(5000, 2, 2)).unwrap();
    reloader.reload_from(&v2).unwrap();

    assert_eq!(get(&reloader, "/fail").unwrap().status, 500);
    let journal = reloader.journal();
    assert!(journal.test_window_active);
    assert!(!journal.test_window_healthy);
    assert_eq!(journal.test_window_requests, 1);
    assert_eq!(journal.test_window_failures, 1);
    assert_eq!(journal.test_window_5xx, 1);
    assert_eq!(journal.rollbacks, 0);
    assert_eq!(body(&reloader, "/"), b"v2");

    let journal = reloader.journal();
    assert!(!journal.test_window_active);
    assert_eq!(journal.test_window_state, "passed");
    assert!(!journal.test_window_healthy, "the window saw one failure");
    assert_eq!(journal.test_window_requests, 2);
    assert_eq!(journal.test_window_failures, 1);
    assert_eq!(journal.rollbacks, 0);
    assert_eq!(journal.live_generations, 1);
    assert_eq!(body(&reloader, "/"), b"v2");
}
