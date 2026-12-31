//! Integration tests for the R05 pre-swap health gate from the worker manifest.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use hotreload::{HealthGate, LoadError, Reloader, Request};

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-manifest-health-{}-{label}-{:x}",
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

fn compile_guest(temp: &Temp, health_mode: &str, body: &str) -> PathBuf {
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
pub extern "C" fn hot_reload_manifest() -> Buffer {{
    let json = r#"{{"schema_version":1,"routes":[{{"method":"GET","path":"/"}}],"health":{{"method":"GET","path":"/health"}}}}"#;
    let mut bytes = json.as_bytes().to_vec();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer {{ ptr, len, cap, status: 0 }}
}}

static HEALTH_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(request: *const u8, len: usize) -> Buffer {{
    let text = if request.is_null() || len == 0 {{
        ""
    }} else {{
        unsafe {{ std::str::from_utf8(std::slice::from_raw_parts(request, len)).unwrap_or("") }}
    }};
    if text.contains("\"uri\":\"/health\"") {{
        if "{health_mode}" == "retry" {{
            let call = HEALTH_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if call == 0 {{
                return response(503, "");
            }}
        }}
        if "{health_mode}" == "fail" {{
            return response(503, "");
        }}
        return response(200, "");
    }}
    if text.contains("\"uri\":\"/ignored\"") {{
        return response(503, "");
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
        .arg("--crate-name=hotreload_manifest_health_guest")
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

fn open_primary(label: &str) -> (Temp, Arc<Reloader>) {
    let temp = Temp::new(label);
    let library = compile_guest(&temp, "ok", "aGVsbG8=");
    let reloader = Arc::new(Reloader::open(&library).expect("open primary"));
    (temp, reloader)
}

#[test]
fn manifest_health_probe_rejects_unhealthy_candidate_without_host_gate() {
    let (_temp, reloader) = open_primary("reject");
    let path = reloader.path();
    assert_eq!(body(&reloader), b"hello");

    let bad = Temp::new("reject-bad");
    let bad_library = compile_guest(&bad, "fail", "YmFk");
    std::fs::rename(&bad_library, &path).expect("replace artifact");
    let error = reloader
        .reload()
        .expect_err("manifest health 503 must fail");
    assert!(matches!(error, LoadError::Unhealthy(_)));
    assert_eq!(body(&reloader), b"hello", "candidate never takes traffic");

    let good = Temp::new("reject-good");
    let good_library = compile_guest(&good, "ok", "bmV3");
    std::fs::rename(&good_library, &path).expect("replace artifact");
    reloader.reload().expect("healthy manifest candidate swaps");
    assert_eq!(body(&reloader), b"new");
}

#[test]
fn manifest_health_uses_host_timeout_and_retry_settings() {
    let (_temp, reloader) = open_primary("retry");
    let path = reloader.path();
    let gate = HealthGate::new("GET", "/ignored")
        .unwrap()
        .with_timeout(500)
        .unwrap()
        .with_retries(1);
    reloader.set_health_gate(Some(gate));

    let candidate = Temp::new("retry-candidate");
    let candidate_library = compile_guest(&candidate, "retry", "bmV3");
    std::fs::rename(&candidate_library, &path).expect("replace artifact");
    reloader
        .reload()
        .expect("manifest /health is used and the host retry lets the second attempt pass");
    assert_eq!(body(&reloader), b"new");
}

#[test]
fn manifest_health_probe_gates_canary_load_and_promotion() {
    let (_temp, reloader) = open_primary("canary");
    let bad = Temp::new("canary-bad");
    let bad_library = compile_guest(&bad, "fail", "YmFk");
    let error = reloader
        .load_canary_from(&bad_library)
        .expect_err("unhealthy canary must not become ready");
    assert!(matches!(error, LoadError::Unhealthy(_)));
    assert!(reloader.canary().is_none());
    assert_eq!(body(&reloader), b"hello");

    let good = Temp::new("canary-good");
    let good_library = compile_guest(&good, "ok", "bmV3");
    reloader
        .load_canary_from(&good_library)
        .expect("healthy canary loads");
    assert!(reloader.canary().is_some());
    assert_eq!(body(&reloader), b"hello", "canary stays isolated");
    reloader.promote_canary().expect("healthy canary promotes");
    assert_eq!(body(&reloader), b"new");
}
