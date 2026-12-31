//! Integration tests for R08 stream cancellation with a real cdylib worker.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use hotreload::{CancellationToken, HandleError, Reloader, Request};

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-cancel-{}-{label}-{:x}",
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

fn compile_guest(temp: &Temp) -> PathBuf {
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

type EmitFn = unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize) -> i32;
type CancelFn = unsafe extern "C" fn(*mut std::ffi::c_void) -> i32;

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 {{
    {}
}}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {{
    3
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {{
    let mut bytes = br#"{{"status":200,"headers":[],"body":"aGk="}}"#.to_vec();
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

#[no_mangle]
pub extern "C" fn hot_reload_dispatch_stream_cancel(
    _request: *const u8,
    _len: usize,
    emit: Option<EmitFn>,
    context: *mut std::ffi::c_void,
    cancel: Option<CancelFn>,
    cancel_context: *mut std::ffi::c_void,
) -> i32 {{
    let Some(emit) = emit else {{ return 3; }};
    let head = b"\0{{\"status\":200,\"headers\":[],\"body\":\"\"}}";
    if unsafe {{ emit(context, head.as_ptr(), head.len()) }} != 0 {{
        return 0;
    }}
    loop {{
        if let Some(cancel) = cancel {{
            if unsafe {{ cancel(cancel_context) }} != 0 {{
                return 0;
            }}
        }}
        std::thread::sleep(std::time::Duration::from_millis(2));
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
        .arg("--crate-name=hotreload_cancel_guest")
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc is available");
    assert!(status.success(), "fixture guest failed to compile");
    output
}

#[test]
fn cancelling_a_streamed_call_stops_the_worker_and_releases_the_pin() {
    let temp = Temp::new("stream");
    let library = compile_guest(&temp);
    let reloader = Arc::new(Reloader::open(&library).expect("open"));
    let generation = reloader.current();
    assert_eq!(generation.protocol(), 3);
    assert!(generation.supports_streaming());
    assert!(generation.supports_cancellation());

    let token = CancellationToken::new();
    let worker_token = token.clone();
    let worker_reloader = Arc::clone(&reloader);
    let call = std::thread::spawn(move || {
        let mut heads = 0_u32;
        let result = worker_reloader.dispatch_stream_cancel(
            Request::new("GET", "/stream"),
            worker_token,
            |event| {
                if matches!(event, hotreload::protocol::StreamEvent::Head(_)) {
                    heads += 1;
                }
                true
            },
        );
        (result, heads)
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while reloader.in_flight() == 0 {
        assert!(std::time::Instant::now() < deadline, "stream did not start");
        std::thread::sleep(Duration::from_millis(5));
    }
    token.cancel();
    let (result, heads) = call.join().expect("stream thread finished");
    assert!(matches!(result, Err(HandleError::Cancelled)));
    assert!(
        heads >= 1,
        "the response head was delivered before cancellation"
    );
    assert_eq!(
        reloader.in_flight(),
        0,
        "pin is released after the worker stops"
    );
    assert_eq!(reloader.cancelled_calls(), 1);
    assert_eq!(reloader.current().protocol(), 3, "generation stays loaded");
}

#[test]
fn cancelling_before_the_call_stops_at_the_emit_fallback() {
    let temp = Temp::new("stream-pre");
    let library = compile_guest(&temp);
    let reloader = Arc::new(Reloader::open(&library).expect("open"));

    let token = CancellationToken::new();
    token.cancel();
    let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen_events = std::sync::Arc::clone(&seen);
    let result =
        reloader.dispatch_stream_cancel(Request::new("GET", "/stream"), token, move |_event| {
            seen_events.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            true
        });
    assert!(matches!(result, Err(HandleError::Cancelled)));
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(reloader.in_flight(), 0);
    assert_eq!(reloader.cancelled_calls(), 1);
}
