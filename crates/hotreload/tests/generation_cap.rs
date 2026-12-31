//! R10: the generation cap refuses a new load without unloading the serving
//! generation, and an unchanged artifact does not spend cap budget.

#![cfg(feature = "loader")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use hotreload::{LoadError, Reloader, Request};

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "hotreload-cap-{}-{}-{label}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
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

fn compile_guest(temp: &Temp, name: &str, body_base64: &str) -> PathBuf {
    let source = temp.0.join(format!("{name}.rs"));
    let output = temp
        .0
        .join(format!("{name}{}", std::env::consts::DLL_SUFFIX));
    let text = format!(
        r##"
#[repr(C)]
pub struct Buffer {{ ptr: *mut u8, len: usize, cap: usize, status: i32 }}

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 {{ {} }}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {{ 3 }}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {{
    let mut bytes = br#"{{"status":200,"headers":[],"body":"{}"}}"#.to_vec();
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
        hotreload::ABI_FINGERPRINT,
        body_base64
    );
    std::fs::write(&source, text).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .arg("--edition=2021")
        .arg("--crate-type=cdylib")
        .arg("--crate-name")
        .arg(name)
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc is available");
    assert!(status.success(), "generation cap fixture failed to compile");
    output
}

fn body(reloader: &Reloader) -> String {
    let response = reloader.handle(Request::new("GET", "/")).expect("serving");
    String::from_utf8(response.body).unwrap()
}

#[test]
fn generation_cap_refuses_a_new_load_and_keeps_the_serving_generation() {
    let temp = Temp::new("cap");
    let a = compile_guest(&temp, "guest_a", "YQ==");
    let b = compile_guest(&temp, "guest_b", "Yg==");
    let c = compile_guest(&temp, "guest_c", "Yw==");

    let reloader = Reloader::open(&a).expect("open");
    reloader.set_max_generations(2);
    assert_eq!(reloader.max_generations(), 2);
    assert_eq!(reloader.loaded_generations(), 1);
    assert_eq!(body(&reloader), "a");

    // An unchanged artifact is not a new generation and does not spend cap.
    reloader
        .reload_from(&a)
        .expect("unchanged reload is allowed");
    assert_eq!(reloader.loaded_generations(), 1);

    reloader
        .reload_from(&b)
        .expect("second generation fits the cap");
    assert_eq!(reloader.loaded_generations(), 2);
    assert_eq!(body(&reloader), "b");

    let refused = reloader
        .reload_from(&c)
        .expect_err("cap refuses the third load");
    assert!(matches!(
        refused,
        LoadError::GenerationCapReached { limit: 2 }
    ));
    assert_eq!(
        reloader.loaded_generations(),
        2,
        "a refusal does not count as loaded"
    );
    assert_eq!(
        body(&reloader),
        "b",
        "the serving generation stays alive and answers"
    );
}

#[test]
fn cap_of_one_refuses_a_changed_artifact_but_keeps_serving() {
    let temp = Temp::new("one");
    let a = compile_guest(&temp, "guest_one_a", "YQ==");
    let b = compile_guest(&temp, "guest_one_b", "Yg==");
    let reloader = Reloader::open(&a).expect("open");
    reloader.set_max_generations(1);
    let refused = reloader.reload_from(&b).expect_err("cap 1 refuses a swap");
    assert!(matches!(
        refused,
        LoadError::GenerationCapReached { limit: 1 }
    ));
    assert_eq!(body(&reloader), "a");
}
