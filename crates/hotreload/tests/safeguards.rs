//! Integration tests for the R04 generic-host safeguards.
//!
//! These tests use real `rustc` cdylib fixtures and the real `Reloader`.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use hotreload::{HealthGate, LoadError, Reloader, Request};

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-safeguards-{}-{label}-{:x}",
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

fn compile_guest(temp: &Temp, status: u16, body: &str) -> PathBuf {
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

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 {{
    {}
}}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {{
    1
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {{
    let mut bytes = br#"{{"status":{status},"headers":[],"body":"{body}"}}"#.to_vec();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer {{ ptr, len, cap, status: 0 }}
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
        .arg("--crate-name=hotreload_safeguards_guest")
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc is available");
    assert!(status.success(), "fixture guest failed to compile");
    output
}

fn body(reloader: &Reloader) -> Vec<u8> {
    reloader
        .handle(Request::new("GET", "/"))
        .expect("request succeeds")
        .body
}

#[test]
fn default_policy_reloads_a_simple_worker() {
    let temp = Temp::new("default");
    let library = compile_guest(&temp, 200, "aGVsbG8=");
    let reloader = Arc::new(Reloader::open(&library).expect("open"));
    assert_eq!(body(&reloader), b"hello");
    assert_eq!(reloader.in_flight(), 0);

    let replacement = Temp::new("default-next");
    let next = compile_guest(&replacement, 200, "bmV3");
    std::fs::rename(&next, &library).expect("replace artifact");
    reloader.reload().expect("reload");
    assert_eq!(body(&reloader), b"new");
    assert_eq!(reloader.in_flight(), 0);
}

#[test]
fn health_gate_rejects_bad_candidate_and_keeps_primary() {
    let temp = Temp::new("health");
    let library = compile_guest(&temp, 200, "aGVsbG8=");
    let reloader = Arc::new(Reloader::open(&library).expect("open"));
    reloader.set_health_gate(Some(
        HealthGate::new("GET", "/health").unwrap().with_retries(1),
    ));
    assert_eq!(body(&reloader), b"hello");

    let bad = Temp::new("health-bad");
    let bad_library = compile_guest(&bad, 503, "YmFk");
    std::fs::rename(&bad_library, &library).expect("replace artifact");
    let error = reloader.reload().expect_err("503 must fail the gate");
    assert!(matches!(error, LoadError::Unhealthy(_)));
    assert_eq!(
        body(&reloader),
        b"hello",
        "the old generation keeps serving"
    );

    let good = Temp::new("health-good");
    let good_library = compile_guest(&good, 200, "bmV3");
    std::fs::rename(&good_library, &library).expect("replace artifact");
    reloader.reload().expect("healthy candidate swaps");
    assert_eq!(body(&reloader), b"new");
}

#[test]
fn canary_is_isolated_then_promotes_or_rolls_back() {
    let temp = Temp::new("canary");
    let library = compile_guest(&temp, 200, "aGVsbG8=");
    let reloader = Arc::new(Reloader::open(&library).expect("open"));
    reloader.set_health_gate(Some(HealthGate::new("GET", "/health").unwrap()));

    let candidate = Temp::new("canary-next");
    let candidate_path = compile_guest(&candidate, 200, "bmV3");
    reloader
        .load_canary_from(&candidate_path)
        .expect("canary loads");
    assert!(reloader.canary().is_some());
    assert_eq!(body(&reloader), b"hello", "normal traffic stays on primary");

    reloader.promote_canary().expect("promote");
    assert!(reloader.canary().is_none());
    assert_eq!(body(&reloader), b"new");

    let rollback_candidate = Temp::new("canary-rollback");
    let rollback_path = compile_guest(&rollback_candidate, 200, "cm9sbGJhY2s=");
    reloader
        .load_canary_from(&rollback_path)
        .expect("second canary loads");
    assert!(reloader.rollback_canary());
    assert!(reloader.canary().is_none());
    assert_eq!(body(&reloader), b"new", "rollback keeps the primary");
    assert!(!reloader.rollback_canary());
}
