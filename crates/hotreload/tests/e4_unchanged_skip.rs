//! E4 acceptance test: identical artifact bytes skip the load and keep the
//! current generation, while changed bytes still swap.
//!
//! Each fixture is a bare `cdylib` compiled by `rustc` with the C ABI, so the
//! real loader and staging path run without a framework.

#![cfg(feature = "loader")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hotreload::{Reloaded, Reloader, Request};
use hotreload_testkit::TempProject;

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
static CALLS: AtomicUsize = AtomicUsize::new(0);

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
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {
    CALLS.fetch_add(1, Ordering::SeqCst);
    response(200, BODY)
}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {
    if !buffer.ptr.is_null() {
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }
}
"##;

fn compile_worker(temp: &TempProject, body_b64: &str) -> PathBuf {
    let source = WORKER_TEMPLATE
        .replace("__ABI__", &format!("{:#x}u64", hotreload::ABI_FINGERPRINT))
        .replace("__BODY__", body_b64);
    temp.compile_cdylib("hotreload_e4_worker", &source)
        .expect("fixture guest failed to compile")
}

fn body(reloader: &Reloader) -> Vec<u8> {
    reloader
        .handle(Request::new("GET", "/"))
        .expect("request succeeds")
        .body
        .to_vec()
}

fn staged_files(artifact: &Path) -> usize {
    let dir = artifact
        .parent()
        .expect("artifact directory")
        .join(".hotreload");
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().is_file())
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn unchanged_artifact_skips_load_and_keeps_the_generation() {
    let first = TempProject::new("e4-unchanged-v1");
    let second = TempProject::new("e4-unchanged-v2");
    let v1 = compile_worker(&first, "djE=");
    let v2 = compile_worker(&second, "djI=");
    let identity_v1 = hotreload::staging::artifact_identity(&v1).unwrap();
    let identity_v2 = hotreload::staging::artifact_identity(&v2).unwrap();
    assert_ne!(identity_v1, identity_v2);

    let reloader = Reloader::open(&v1).unwrap();
    let generation_before = reloader.journal();
    let current_before = Arc::clone(&reloader.current());
    let staged_before = staged_files(&v1);
    assert_eq!(body(&reloader), b"v1");

    // The same bytes at the same path: no load, no swap, no new generation.
    let outcome = reloader.reload_from_outcome(&v1).unwrap();
    assert!(
        matches!(outcome, Reloaded::Unchanged),
        "identical artifact bytes must skip the load"
    );
    assert!(Arc::ptr_eq(&current_before, &reloader.current()));
    let unchanged = reloader.journal();
    assert_eq!(unchanged.generation, generation_before.generation);
    assert_eq!(unchanged.reloads, generation_before.reloads);
    assert_eq!(unchanged.state, "serving");
    assert_eq!(unchanged.events.len(), generation_before.events.len());
    assert_eq!(
        staged_files(&v1),
        staged_before,
        "the skipped snapshot must leave no extra staged link"
    );
    assert_eq!(body(&reloader), b"v1");

    // Different bytes still swap and become the new identity.
    let outcome = reloader.reload_from_outcome(&v2).unwrap();
    assert!(
        matches!(outcome, Reloaded::Swapped(_)),
        "changed artifact bytes must load"
    );
    let swapped = reloader.journal();
    assert_eq!(swapped.generation, generation_before.generation + 1);
    assert_eq!(swapped.reloads, generation_before.reloads + 1);
    assert_eq!(swapped.artifact_identity, Some(identity_v2.text()));
    assert_eq!(body(&reloader), b"v2");

    // Re-reading the new bytes is again a skip.
    let current_after = Arc::clone(&reloader.current());
    let outcome = reloader.reload_from_outcome(&v2).unwrap();
    assert!(matches!(outcome, Reloaded::Unchanged));
    assert!(Arc::ptr_eq(&current_after, &reloader.current()));
    assert_eq!(reloader.journal().generation, swapped.generation);
    assert_eq!(reloader.journal().reloads, swapped.reloads);
}

#[test]
fn a_bad_staged_build_leaves_the_running_code_untouched() {
    let first = TempProject::new("e4-bad-v1");
    let second = TempProject::new("e4-bad-v2");
    let v1 = compile_worker(&first, "djE=");
    let v2 = compile_worker(&second, "djI=");

    let reloader = Reloader::open(&v1).unwrap();
    assert_eq!(body(&reloader), b"v1");
    let current_before = Arc::clone(&reloader.current());
    let generation_before = reloader.journal().generation;

    // Corrupt the staged build in place so it can never be mapped. A bad
    // staged build must not reach the live process: the running generation
    // stays, and the reload reports an error.
    std::fs::write(&v2, b"not a valid library").unwrap();
    let result = reloader.reload_from_outcome(&v2);
    assert!(result.is_err(), "a corrupt staged build must fail to load");
    assert!(Arc::ptr_eq(&current_before, &reloader.current()));
    assert_eq!(reloader.journal().generation, generation_before);
    assert_eq!(body(&reloader), b"v1");
}

#[test]
fn a_good_staged_build_swaps_cleanly() {
    let first = TempProject::new("e4-good-v1");
    let second = TempProject::new("e4-good-v2");
    let v1 = compile_worker(&first, "djE=");
    let v2 = compile_worker(&second, "djI=");

    let reloader = Reloader::open(&v1).unwrap();
    assert_eq!(body(&reloader), b"v1");
    let generation_before = reloader.journal().generation;

    let outcome = reloader.reload_from_outcome(&v2).unwrap();
    assert!(matches!(outcome, Reloaded::Swapped(_)));
    assert_eq!(reloader.journal().generation, generation_before + 1);
    assert_eq!(body(&reloader), b"v2");
}
