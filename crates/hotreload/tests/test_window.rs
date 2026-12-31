//! Pass/fail tests for the R06 post-swap test window and automatic rollback.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use hotreload::{Reloader, Request, TestWindowPolicy};

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-window-{}-{label}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        Temp(root)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn compile_guest(temp: &Temp, body: &str) -> PathBuf {
    let source = temp.0.join("guest.rs");
    let output = temp
        .0
        .join(format!("guest{}", std::env::consts::DLL_SUFFIX));
    let source_text = format!(
        r##"
#[repr(C)]
pub struct Buffer {{
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}}

fn response(status: u16, body_b64: &str) -> Buffer {{
    let json = format!("{{{{\"status\":{{status}},\"headers\":[],\"body\":\"{{body_b64}}\"}}}}");
    let mut bytes = json.into_bytes();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer {{ ptr, len, cap, status: 0 }}
}}

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 {{
    {}
}}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {{
    1
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(request: *const u8, len: usize) -> Buffer {{
    let text = if request.is_null() || len == 0 {{
        ""
    }} else {{
        unsafe {{ std::str::from_utf8(std::slice::from_raw_parts(request, len)).unwrap_or("") }}
    }};
    if text.contains("\"uri\":\"/panic\"") {{
        return Buffer {{ ptr: std::ptr::null_mut(), len: 0, cap: 0, status: 2 }};
    }}
    if text.contains("\"uri\":\"/fail\"") {{
        return response(500, "");
    }}
    if text.contains("\"uri\":\"/slow\"") {{
        std::thread::sleep(std::time::Duration::from_millis(120));
    }}
    response(200, "{body}")
}}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {{
    if !buffer.ptr.is_null() {{
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }}
}}
"##,
        hotreload::ABI_FINGERPRINT
    );
    std::fs::write(&source, source_text).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .arg("--edition=2021")
        .arg("--crate-type=cdylib")
        .arg("--crate-name=hotreload_window_guest")
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc is available");
    assert!(status.success(), "fixture guest failed to compile");
    output
}

fn body(reloader: &Reloader, uri: &str) -> Vec<u8> {
    reloader
        .handle(Request::new("GET", uri))
        .expect("request succeeds")
        .body
}

fn policy(duration_ms: u64, max_requests: u64, failure_threshold: u32) -> TestWindowPolicy {
    TestWindowPolicy::new(duration_ms, max_requests, failure_threshold).unwrap()
}

fn compile_pair(label: &str) -> (Temp, Temp, Reloader) {
    let old = Temp::new(&format!("{label}-old"));
    let old_lib = compile_guest(&old, "aGVsbG8=");
    let reloader = Reloader::open(&old_lib).expect("open old");
    let new = Temp::new(&format!("{label}-new"));
    (old, new, reloader)
}

#[test]
fn window_policy_validation_and_opt_in_defaults() {
    let window = TestWindowPolicy::default();
    assert!(window.duration_ms > 0);
    assert!(window.max_requests > 0);
    assert_eq!(window.failure_threshold, 1);
    assert!(TestWindowPolicy::new(0, 0, 1)
        .unwrap_err()
        .to_string()
        .contains("duration or a request limit"));
    assert!(TestWindowPolicy::new(10, 0, 0)
        .unwrap_err()
        .to_string()
        .contains("at least 1"));

    let (_old, new, reloader) = compile_pair("default-off");
    assert_eq!(reloader.test_window_status().state, "idle");
    let path = reloader.path();
    let new_lib = compile_guest(&new, "bmV3");
    std::fs::rename(&new_lib, &path).expect("replace artifact");
    reloader.reload().expect("reload without window");
    let status = reloader.test_window_status();
    assert!(!status.active);
    assert_eq!(status.state, "idle");
    assert_eq!(body(&reloader, "/"), b"new");
}

#[test]
fn a_clean_window_passes_by_time_and_by_request_count() {
    let old = Temp::new("pass-old");
    let old_lib = compile_guest(&old, "aGVsbG8=");
    let reloader = Reloader::open(&old_lib).expect("open");
    reloader.set_test_window(Some(policy(60, 0, 1)));

    let next = Temp::new("pass-next");
    let next_lib = compile_guest(&next, "bmV3");
    std::fs::rename(&next_lib, &old_lib).expect("replace artifact");
    reloader.reload().expect("reload");
    let status = reloader.test_window_status();
    assert!(status.active);
    assert_eq!(status.state, "testing");
    assert_eq!(status.requests, 0);
    assert_eq!(body(&reloader, "/"), b"new");
    assert_eq!(reloader.test_window_status().requests, 1);
    std::thread::sleep(Duration::from_millis(90));
    let status = reloader.test_window_status();
    assert!(!status.active);
    assert_eq!(status.state, "passed");
    assert_eq!(status.rollbacks, 0);
    assert!(status
        .events
        .iter()
        .any(|event| event == "test_window_passed"));
    assert_eq!(body(&reloader, "/"), b"new");

    let request_reloader = Reloader::open(&old_lib).expect("open request window");
    request_reloader.set_test_window(Some(policy(0, 2, 1)));
    let next2 = Temp::new("pass-next2");
    let next2_lib = compile_guest(&next2, "djI=");
    std::fs::rename(&next2_lib, &old_lib).expect("replace artifact");
    request_reloader.reload().expect("reload request window");
    assert_eq!(body(&request_reloader, "/"), b"v2");
    assert!(request_reloader.test_window_status().active);
    assert_eq!(body(&request_reloader, "/"), b"v2");
    let status = request_reloader.test_window_status();
    assert!(!status.active);
    assert_eq!(status.state, "passed");
    assert_eq!(status.requests, 2);
}

#[test]
fn a_single_5xx_rolls_back_to_the_previous_generation() {
    let (_old, new, reloader) = compile_pair("5xx");
    // Put the candidate at the reloader's own path by replacing its artifact.
    let path = reloader.path();
    let new_lib = compile_guest(&new, "YmFk");
    std::fs::rename(&new_lib, &path).expect("replace artifact");
    reloader.set_test_window(Some(policy(5_000, 10, 1)));
    reloader.reload().expect("reload");
    assert_eq!(body(&reloader, "/"), b"bad");
    let failed = reloader
        .handle(Request::new("GET", "/fail"))
        .expect("5xx is a response");
    assert_eq!(failed.status, 500);
    let status = reloader.test_window_status();
    assert_eq!(status.state, "rolled_back");
    assert_eq!(status.rollbacks, 1);
    assert!(!status.active);
    assert_eq!(status.server_errors, 1);
    assert!(status.last_reason.unwrap().contains("5xx"));
    assert!(status.events.iter().any(|event| event.contains("rollback")));
    assert_eq!(
        body(&reloader, "/"),
        b"hello",
        "old generation serves again"
    );
}

#[test]
fn a_panic_rolls_back_and_repeated_rollbacks_are_counted() {
    let (_old, new, reloader) = compile_pair("panic");
    let path = reloader.path();
    let new_lib = compile_guest(&new, "YmFk");
    std::fs::rename(&new_lib, &path).expect("replace artifact");
    reloader.set_test_window(Some(policy(5_000, 10, 1)));
    reloader.reload().expect("reload");
    assert!(reloader.handle(Request::new("GET", "/panic")).is_err());
    let status = reloader.test_window_status();
    assert_eq!(status.state, "rolled_back");
    assert_eq!(status.rollbacks, 1);
    assert_eq!(status.panics, 1);
    assert!(status.last_reason.unwrap().contains("panic"));
    assert_eq!(body(&reloader, "/"), b"hello");

    let again = Temp::new("panic-again");
    let again_lib = compile_guest(&again, "YmFk");
    std::fs::rename(&again_lib, &path).expect("replace artifact");
    reloader.reload().expect("second reload");
    assert!(reloader.handle(Request::new("GET", "/panic")).is_err());
    let status = reloader.test_window_status();
    assert_eq!(status.rollbacks, 2);
    assert_eq!(body(&reloader, "/"), b"hello");
}

#[test]
fn rollback_keeps_a_pinned_request_and_canary_promotion_uses_the_window() {
    let (_old, new, reloader) = compile_pair("pinned");
    let reloader = Arc::new(reloader);
    let path = reloader.path();
    let new_lib = compile_guest(&new, "YmFk");
    std::fs::rename(&new_lib, &path).expect("replace artifact");
    reloader.set_test_window(Some(policy(5_000, 10, 1)));
    reloader.reload().expect("reload");

    let slow_reloader = Arc::clone(&reloader);
    let slow = std::thread::spawn(move || body(&slow_reloader, "/slow"));
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while reloader.in_flight() == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "slow request did not start"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let failed = reloader
        .handle(Request::new("GET", "/fail"))
        .expect("5xx is a response");
    assert_eq!(failed.status, 500);
    assert_eq!(
        slow.join().unwrap(),
        b"bad",
        "pinned request keeps its generation"
    );
    assert_eq!(reloader.test_window_status().rollbacks, 1);
    assert_eq!(body(&reloader, "/"), b"hello");

    // A healthy canary promoted with a window still retires cleanly.
    let canary = Temp::new("pinned-canary");
    let canary_lib = compile_guest(&canary, "Y2FuYXJ5");
    reloader.set_test_window(Some(policy(0, 1, 1)));
    reloader.load_canary_from(&canary_lib).expect("load canary");
    reloader.promote_canary().expect("promote canary");
    let status = reloader.test_window_status();
    assert!(status.active);
    assert_eq!(status.state, "testing");
    assert_eq!(body(&reloader, "/"), b"canary");
    let status = reloader.test_window_status();
    assert_eq!(status.state, "passed");
    assert!(!status.active);
}
