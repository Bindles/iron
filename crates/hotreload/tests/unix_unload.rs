//! R10: Unix unload check and bounded soak.
//!
//! On Linux `/proc/self/maps` and on macOS dyld report whether a generation's
//! staged image is still mapped. The soak swaps eight generations and checks
//! that the old image unmaps once its last `Arc` is dropped.

#![cfg(all(feature = "loader", unix))]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use hotreload::unload::is_image_mapped;
use hotreload::{Reloader, Request};

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "hotreload-unload-{}-{}-{label}",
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
    assert!(status.success(), "unload fixture failed to compile");
    output
}

fn body(reloader: &Reloader) -> String {
    let response = reloader.handle(Request::new("GET", "/")).expect("serving");
    String::from_utf8(response.body).unwrap()
}

#[test]
fn eight_generation_soak_unmaps_old_images_after_drop() {
    let temp = Temp::new("soak");
    let a = compile_guest(&temp, "soak_guest_a", "YQ==");
    let b = compile_guest(&temp, "soak_guest_b", "Yg==");
    let reloader = Reloader::open(&a).expect("open first generation");
    let first = reloader.current();
    let first_path = first.staged_path().expect("staged path").to_path_buf();
    assert_eq!(
        is_image_mapped(&first_path),
        Some(true),
        "the loaded first image is mapped"
    );

    let mut current = first;
    for round in 0..8 {
        let target = if round % 2 == 0 { &b } else { &a };
        let expected = if round % 2 == 0 { "b" } else { "a" };
        let old = current;
        let old_path = old.staged_path().expect("staged path").to_path_buf();
        let new = reloader.reload_from(target).expect("soak swap");
        assert_eq!(body(&reloader), expected, "round {round}");
        assert_eq!(
            is_image_mapped(&old_path),
            Some(true),
            "round {round}: a pinned old image stays mapped"
        );
        drop(old);
        assert_eq!(
            is_image_mapped(&old_path),
            Some(false),
            "round {round}: dropped old image is unmapped"
        );
        let new_path = new.staged_path().expect("staged path").to_path_buf();
        assert_eq!(
            is_image_mapped(&new_path),
            Some(true),
            "round {round}: new image is mapped"
        );
        current = new;
    }
    let last_path = current.staged_path().expect("staged path").to_path_buf();
    drop(current);
    drop(reloader);
    assert_eq!(
        is_image_mapped(&last_path),
        Some(false),
        "dropping the reloader unmaps the last image"
    );
}
