//! The loader is tested against a real dynamic library, not a mock.
//!
//! The fixture is deliberately not a `hotreload` worker: it is a bare
//! `rustc` cdylib with the same four C exports and a hard-coded JSON response.
//! That proves the ABI is bytes and symbols, not a Rust crate agreeing with
//! itself at compile time.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::process::Command;

use hotreload::{Generation, LoadError, Request};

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
fn a_raw_cdylib_can_be_loaded_and_called() {
    let temp = Temp::new("load");
    let library = compile_guest(&temp, hotreload::ABI_FINGERPRINT);
    // SAFETY: the fixture was built by the same compiler and exports the
    // documented ABI.
    let generation = unsafe { Generation::load(&library) }.unwrap();
    assert_eq!(generation.abi(), hotreload::ABI_FINGERPRINT);
    assert_eq!(generation.protocol(), hotreload::protocol::PROTOCOL_VERSION);
    let response = generation
        .handle(Request::new("GET", "/"))
        .expect("fixture returns a response");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello");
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

    let second = compile_guest_with_body(&temp, hotreload::ABI_FINGERPRINT, "bmV3");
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
