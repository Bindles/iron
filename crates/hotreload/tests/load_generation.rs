//! The loader is tested against a real dynamic library, not a mock.
//!
//! The fixture is deliberately not a `hotreload` worker: it is a bare
//! `rustc` cdylib with the same four C exports and a hard-coded JSON response.
//! That proves the ABI is bytes and symbols, not a Rust crate agreeing with
//! itself at compile time.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use hotreload::protocol::StreamEvent;
use hotreload::{Generation, LoadError, Reloader, Request};

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-loader-{}-{label}-{:x}",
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

fn compile_guest(temp: &Temp, abi: u64) -> PathBuf {
    compile_guest_with_body(temp, abi, "aGVsbG8=")
}

fn compile_guest_with_body(temp: &Temp, abi: u64, body: &str) -> PathBuf {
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
    {abi}
}}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {{
    1
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {{
    // 200, no headers, a base64 body supplied by the test.
    let mut bytes = br#"{{"status":200,"headers":[],"body":"{body}"}}"#.to_vec();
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
"##
    );
    std::fs::write(&source, source_text).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .arg("--edition=2021")
        .arg("--crate-type=cdylib")
        .arg("--crate-name=hotreload_test_guest")
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc is available");
    assert!(status.success(), "fixture guest failed to compile");
    output
}

#[test]
fn two_staged_generations_load_and_the_first_drops_cleanly() {
    let temp = Temp::new("two-gen");
    let library = compile_guest(&temp, hotreload::ABI_FINGERPRINT);
    let reloader = Reloader::open(&library).expect("first generation loads");
    let first = reloader.current();
    assert_eq!(
        first.handle(Request::new("GET", "/")).unwrap().body,
        b"hello"
    );

    let replacement = Temp::new("two-gen-next");
    let next = compile_guest_with_body(&replacement, hotreload::ABI_FINGERPRINT, "bmV3");
    std::fs::rename(&next, &library).expect("source replacement");
    let second = reloader
        .reload_from(&library)
        .expect("second generation loads");
    assert_eq!(
        second.handle(Request::new("GET", "/")).unwrap().body,
        b"new"
    );
    assert_eq!(
        first.handle(Request::new("GET", "/")).unwrap().body,
        b"hello",
        "the first generation still serves while it is held"
    );

    drop(first);
    assert_eq!(
        second.handle(Request::new("GET", "/")).unwrap().body,
        b"new",
        "the second generation serves after the first drops"
    );
    drop(second);
    drop(reloader);
}

#[test]
fn a_loaded_staged_generation_survives_a_source_replacement() {
    let temp = Temp::new("staged-link");
    let library = compile_guest(&temp, hotreload::ABI_FINGERPRINT);
    let generation = Generation::load_staged(&library).expect("staged fixture loads");

    // The build replaces its output path. The staged hard link must keep the
    // old image, so the loaded generation still serves the old body.
    let replacement = Temp::new("replacement");
    let next = compile_guest_with_body(&replacement, hotreload::ABI_FINGERPRINT, "bmV3");
    std::fs::rename(&next, &library).expect("source replacement");
    let response = generation
        .handle(Request::new("GET", "/"))
        .expect("the staged generation still serves");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello");
}

#[test]
fn a_raw_cdylib_can_be_loaded_and_called() {
    let temp = Temp::new("load");
    let library = compile_guest(&temp, hotreload::ABI_FINGERPRINT);
    // SAFETY: the fixture was built by the same compiler and exports the
    // documented ABI.
    let generation = unsafe { Generation::load(&library) }.unwrap();
    assert_eq!(generation.abi(), hotreload::ABI_FINGERPRINT);
    assert_eq!(generation.protocol(), 1);
    assert!(
        !generation.supports_streaming(),
        "a v1 fixture has no stream symbol"
    );
    let response = generation
        .handle(Request::new("GET", "/"))
        .expect("fixture returns a response");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello");

    let mut events = Vec::new();
    generation
        .dispatch_stream(Request::new("GET", "/"), |event| {
            events.push(event);
            true
        })
        .expect("a v1 worker streams through the fallback");
    assert!(matches!(&events[0], StreamEvent::Head(head) if head.status == 200));
    assert_eq!(events[1], StreamEvent::Body(b"hello".to_vec()));
}

fn compile_stream_guest(temp: &Temp) -> PathBuf {
    let source = temp.0.join("stream_guest.rs");
    let output = temp
        .0
        .join(format!("stream_guest{}", std::env::consts::DLL_SUFFIX));
    let source_text = format!(
        r##"
use std::ffi::c_void;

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
    2
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {{
    Buffer {{ ptr: std::ptr::null_mut(), len: 0, cap: 0, status: 1 }}
}}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(_buffer: Buffer) {{}}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_dispatch_stream(
    _request: *const u8,
    _len: usize,
    emit: unsafe extern "C" fn(*mut c_void, *const u8, usize) -> i32,
    context: *mut c_void,
) -> i32 {{
    let mut head = vec![0u8];
    head.extend_from_slice(br#"{{"status":200,"headers":[["content-type","text/event-stream"]],"body":""}}"#);
    if emit(context, head.as_ptr(), head.len()) != 0 {{ return 4; }}
    for chunk in [b"data: one\n\n".as_slice(), b"data: two\n\n".as_slice()] {{
        let mut frame = vec![1u8];
        frame.extend_from_slice(chunk);
        if emit(context, frame.as_ptr(), frame.len()) != 0 {{ return 4; }}
    }}
    0
}}
"##,
        hotreload::ABI_FINGERPRINT
    );
    std::fs::write(&source, source_text).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .arg("--edition=2021")
        .arg("--crate-type=cdylib")
        .arg("--crate-name=hotreload_stream_guest")
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc is available");
    assert!(status.success(), "stream fixture failed to compile");
    output
}

#[test]
fn a_v2_cdylib_streams_through_the_loader() {
    let temp = Temp::new("stream");
    let library = compile_stream_guest(&temp);
    // SAFETY: the fixture is built by the same compiler and exports the
    // documented v2 stream ABI.
    let generation = unsafe { Generation::load(&library) }.expect("stream fixture loads");
    assert_eq!(generation.protocol(), 2);
    assert!(generation.supports_streaming());

    let mut events = Vec::new();
    generation
        .dispatch_stream(Request::new("GET", "/events"), |event| {
            events.push(event);
            true
        })
        .expect("the v2 stream succeeds");
    assert_eq!(events.len(), 3);
    assert!(matches!(&events[0], StreamEvent::Head(head) if head.status == 200));
    assert_eq!(events[1], StreamEvent::Body(b"data: one\n\n".to_vec()));
    assert_eq!(events[2], StreamEvent::Body(b"data: two\n\n".to_vec()));
}

#[test]
fn a_v2_stream_stops_when_the_host_closes() {
    let temp = Temp::new("stream-close");
    let library = compile_stream_guest(&temp);
    // SAFETY: the fixture is built by the same compiler and exports the
    // documented v2 stream ABI.
    let generation = unsafe { Generation::load(&library) }.expect("stream fixture loads");

    let mut events = Vec::new();
    generation
        .dispatch_stream(Request::new("GET", "/events"), |event| {
            events.push(event);
            false
        })
        .expect("a closed receiver is not a worker failure");
    assert_eq!(
        events.len(),
        1,
        "the worker stops at the frame the host refused"
    );
    assert!(matches!(&events[0], StreamEvent::Head(head) if head.status == 200));
}

#[test]
fn a_worker_with_a_different_abi_is_refused() {
    let temp = Temp::new("mismatch");
    let library = compile_guest(&temp, hotreload::ABI_FINGERPRINT ^ 1);
    // SAFETY: this is exactly the load we expect to reject before a call.
    let error = unsafe { Generation::load(&library) }.unwrap_err();
    assert!(matches!(error, LoadError::AbiMismatch { .. }));
}

#[test]
fn staged_loading_leaves_the_build_artifact_in_place() {
    let temp = Temp::new("staged");
    let library = compile_guest(&temp, hotreload::ABI_FINGERPRINT);
    {
        let generation = Generation::load_staged(&library).unwrap();
        assert_eq!(generation.abi(), hotreload::ABI_FINGERPRINT);
    }
    assert!(
        library.is_file(),
        "the original build artifact must remain replaceable"
    );
}

#[test]
fn a_reload_updates_the_path_and_keeps_an_old_generation_alive() {
    let temp = Temp::new("swap");
    let first = compile_guest_with_body(&temp, hotreload::ABI_FINGERPRINT, "b2xk");
    let reloader = hotreload::Reloader::open(&first).unwrap();
    assert_eq!(reloader.path(), first);
    let in_flight = reloader.current();
    assert_eq!(
        in_flight.handle(Request::new("GET", "/")).unwrap().body,
        b"old"
    );

    // Windows locks a loaded DLL, so the second generation lives at a
    // different path. A Unix build could overwrite the first; the loader
    // contract does not depend on that detail.
    let second_temp = Temp::new("swap-second");
    let second = compile_guest_with_body(&second_temp, hotreload::ABI_FINGERPRINT, "bmV3");
    reloader.reload_from(&second).unwrap();
    assert_eq!(reloader.path(), second);
    assert_eq!(
        reloader.handle(Request::new("GET", "/")).unwrap().body,
        b"new"
    );
    assert_eq!(
        in_flight.handle(Request::new("GET", "/")).unwrap().body,
        b"old",
        "an already-cloned generation stays usable after the swap"
    );
}

#[test]
fn a_failed_reload_keeps_the_current_generation() {
    let temp = Temp::new("failed-reload");
    let first = compile_guest_with_body(&temp, hotreload::ABI_FINGERPRINT, "b2xk");
    let reloader = hotreload::Reloader::open(&first).unwrap();
    let before = reloader.current();

    let bad_temp = Temp::new("failed-reload-bad");
    let bad = compile_guest_with_body(&bad_temp, hotreload::ABI_FINGERPRINT ^ 1, "bmV3");
    let error = reloader.reload_from(&bad).unwrap_err();
    assert!(matches!(error, LoadError::AbiMismatch { .. }));

    assert!(
        Arc::ptr_eq(&before, &reloader.current()),
        "a failed load must keep the current Arc"
    );
    assert_eq!(reloader.path(), first);
    assert_eq!(
        reloader.handle(Request::new("GET", "/")).unwrap().body,
        b"old"
    );
}
