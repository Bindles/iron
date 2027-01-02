//! Bad-input and race tests for the hot reload loader and staging path.

#![cfg(all(feature = "builder", feature = "loader"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hotreload::{Reloaded, Reloader, Request, Watcher};
use hotreload_testkit::TempProject;

mod common;

use common::{copy_fixture, hyper_guest};

const WORKER_TEMPLATE: &str = r##"
#[repr(C)]
pub struct Buffer {
    ptr: *mut u8,
    len: usize,
    cap: usize,
    status: i32,
}

#[no_mangle]
pub extern "C" fn hot_reload_abi() -> u64 { __ABI__ }

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 { 1 }

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {
    let mut bytes = br#"{"status":200,"headers":[],"body":"__BODY__"}"#.to_vec();
    let ptr = bytes.as_mut_ptr();
    let len = bytes.len();
    let cap = bytes.capacity();
    std::mem::forget(bytes);
    Buffer { ptr, len, cap, status: 0 }
}

#[no_mangle]
pub unsafe extern "C" fn hot_reload_free(buffer: Buffer) {
    if !buffer.ptr.is_null() {
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }
}
"##;

fn compile_worker(temp: &TempProject, name: &str, body_b64: &str) -> PathBuf {
    let source = WORKER_TEMPLATE
        .replace("__ABI__", &format!("{:#x}u64", hotreload::ABI_FINGERPRINT))
        .replace("__BODY__", body_b64);
    temp.compile_cdylib(name, &source)
        .unwrap_or_else(|error| panic!("fixture `{name}` did not compile:\n{error}"))
}

fn body(reloader: &Reloader) -> Vec<u8> {
    reloader
        .handle(Request::new("GET", "/"))
        .expect("request succeeds")
        .body
}

fn unique_dir(label: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "hotreload-bad-input-{}-{label}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create test dir");
    dir
}

fn copy_worker(temp: &TempProject, worker: &Path, name: &str) -> PathBuf {
    let path = temp
        .path()
        .join(format!("{name}{}", std::env::consts::DLL_SUFFIX));
    fs::copy(worker, &path).expect("copy worker");
    path
}

#[test]
fn truncated_dll_returns_an_error_and_keeps_serving() {
    let temp = TempProject::new("bad-truncated");
    let good = compile_worker(&temp, "good", "djE=");
    let current = copy_worker(&temp, &good, "current");
    let truncated = temp
        .path()
        .join(format!("truncated{}", std::env::consts::DLL_SUFFIX));
    let bytes = fs::read(&good).expect("read good worker");
    // A cut after the loadable segments can still load on Linux, and a cut
    // inside one can map and then SIGBUS. Cut inside the ELF/PE header so both
    // loaders reject the file before mapping any segment.
    let cut = bytes.len().min(64);
    assert!(
        cut < bytes.len(),
        "the fixture DLL must be larger than 64 bytes"
    );
    fs::write(&truncated, &bytes[..cut]).expect("write truncated worker");
    let reloader = Reloader::open(&current).expect("current loads");
    assert_eq!(body(&reloader), b"v1");

    let error = reloader
        .reload_from_outcome(&truncated)
        .expect_err("a truncated DLL must be rejected");
    println!("TRUNCATED_ERROR: {error}");
    assert_eq!(body(&reloader), b"v1", "old generation must keep serving");
    assert!(!truncated.exists() || truncated.is_file());
}

#[test]
fn random_bytes_with_dll_name_return_an_error_and_keep_serving() {
    let temp = TempProject::new("bad-random");
    let good = compile_worker(&temp, "good", "djE=");
    let current = copy_worker(&temp, &good, "current");
    let garbage = temp
        .path()
        .join(format!("garbage{}", std::env::consts::DLL_SUFFIX));
    let bytes: Vec<u8> = (0..4096u32)
        .map(|index| (index.wrapping_mul(37) & 0xff) as u8)
        .collect();
    fs::write(&garbage, bytes).expect("write garbage worker");
    let reloader = Reloader::open(&current).expect("current loads");
    assert_eq!(body(&reloader), b"v1");

    let error = reloader
        .reload_from_outcome(&garbage)
        .expect_err("random bytes must be rejected");
    println!("RANDOM_ERROR: {error}");
    assert_eq!(body(&reloader), b"v1", "old generation must keep serving");
}

#[test]
fn zero_byte_file_returns_an_error_and_keeps_serving() {
    let temp = TempProject::new("bad-zero");
    let good = compile_worker(&temp, "good", "djE=");
    let current = copy_worker(&temp, &good, "current");
    let empty = temp
        .path()
        .join(format!("empty{}", std::env::consts::DLL_SUFFIX));
    fs::write(&empty, b"").expect("write zero-byte worker");
    let reloader = Reloader::open(&current).expect("current loads");
    assert_eq!(body(&reloader), b"v1");

    let error = reloader
        .reload_from_outcome(&empty)
        .expect_err("a zero-byte DLL must be rejected");
    println!("ZERO_BYTE_ERROR: {error}");
    assert_eq!(body(&reloader), b"v1", "old generation must keep serving");
}

#[test]
fn path_with_spaces_and_long_path_near_windows_limit_reloads() {
    let temp = TempProject::new("bad-longpath");
    let v1 = compile_worker(&temp, "v1", "djE=");
    let v2 = compile_worker(&temp, "v2", "djI=");
    let suffix = std::env::consts::DLL_SUFFIX;
    let next_name = format!("next version{suffix}");
    let component = "nested folder with spaces";
    let limit = 248usize;
    let mut dir = temp.path().to_path_buf();
    while dir.join(&next_name).to_str().expect("utf8 path").len() + 1 + component.len() <= limit {
        dir.push(component);
    }
    fs::create_dir_all(&dir).expect("create long folder path");
    let current = dir.join(format!("current version{suffix}"));
    let next = dir.join(&next_name);
    assert!(
        next.to_str().expect("utf8 path").len() <= limit,
        "fixture path must stay near the Windows limit"
    );
    println!("LONG_PATH_LEN: {}", next.to_str().expect("utf8 path").len());
    fs::copy(&v1, &current).expect("copy current into long path");
    fs::copy(&v2, &next).expect("copy next into long path");
    let reloader = Reloader::open(&current).expect("long path current loads");
    assert_eq!(body(&reloader), b"v1");

    let outcome = reloader
        .reload_from_outcome(&next)
        .expect("long path next must reload");
    assert!(matches!(outcome, Reloaded::Swapped(_)));
    assert_eq!(body(&reloader), b"v2");
    drop(reloader);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn swapping_same_file_twice_without_change_is_unchanged() {
    let temp = TempProject::new("bad-twice");
    let v1 = compile_worker(&temp, "v1", "djE=");
    let v2 = compile_worker(&temp, "v2", "djI=");
    let current = copy_worker(&temp, &v1, "current");
    let next = copy_worker(&temp, &v2, "next");
    let reloader = Reloader::open(&current).expect("current loads");
    assert_eq!(body(&reloader), b"v1");

    let first = reloader
        .reload_from_outcome(&next)
        .expect("first swap succeeds");
    assert!(matches!(first, Reloaded::Swapped(_)));
    assert_eq!(body(&reloader), b"v2");

    let second = reloader
        .reload_from_outcome(&next)
        .expect("second reload succeeds");
    assert!(matches!(second, Reloaded::Unchanged));
    assert_eq!(body(&reloader), b"v2");
}

#[test]
fn deleted_dll_after_change_stamp_returns_an_error_and_keeps_serving() {
    let temp = TempProject::new("bad-deleted");
    let v1 = compile_worker(&temp, "v1", "djE=");
    let v2 = compile_worker(&temp, "v2", "djI=");
    let current = copy_worker(&temp, &v1, "current");
    let next = copy_worker(&temp, &v2, "next");
    let reloader = Reloader::open(&current).expect("current loads");
    assert_eq!(body(&reloader), b"v1");
    let watcher = Watcher::new([next.clone()]);
    assert_eq!(watcher.scan().files(), 1, "watcher sees the changed DLL");

    fs::remove_file(&next).expect("delete the changed DLL before reload");
    let error = reloader
        .reload_from_outcome(&next)
        .expect_err("a deleted DLL must return an error");
    println!("DELETED_ERROR: {error}");
    assert_eq!(body(&reloader), b"v1", "old generation must keep serving");
}

// The test restores write access on its own temporary copy for cleanup.
#[allow(clippy::permissions_set_readonly_false)]
#[test]
fn read_only_dll_swaps_and_serves_new_bytes() {
    let temp = TempProject::new("bad-readonly");
    let v1 = compile_worker(&temp, "v1", "djE=");
    let v2 = compile_worker(&temp, "v2", "djI=");
    let current = copy_worker(&temp, &v1, "current");
    let readonly = copy_worker(&temp, &v2, "readonly");
    let mut permissions = fs::metadata(&readonly).expect("metadata").permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&readonly, permissions).expect("make read-only");
    let reloader = Reloader::open(&current).expect("current loads");
    assert_eq!(body(&reloader), b"v1");

    let outcome = reloader.reload_from_outcome(&readonly);
    let mut permissions = fs::metadata(&readonly).expect("metadata").permissions();
    permissions.set_readonly(false);
    let _ = fs::set_permissions(&readonly, permissions);
    let outcome = outcome.expect("read-only DLL must swap");
    assert!(matches!(outcome, Reloaded::Swapped(_)));
    assert_eq!(body(&reloader), b"v2");
    drop(outcome);
    drop(reloader);
    let staging = temp.path().join(".hotreload");
    let leftovers: Vec<_> = fs::read_dir(&staging)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    assert!(
        leftovers.is_empty(),
        "staged read-only copies must be removed on drop: {leftovers:?}"
    );
}

#[test]
fn swap_while_warm_thread_reads_old_file_is_correct() {
    let dir = unique_dir("warm-race");
    let current = copy_fixture(hyper_guest(true), &dir, "current");
    let old_copy = dir.join(format!("old{}", std::env::consts::DLL_SUFFIX));
    let next = copy_fixture(hyper_guest(false), &dir, "next");
    fs::copy(hyper_guest(true), &old_copy).expect("copy cold old plugin");
    let reloader = Reloader::open(&current).expect("current loads");
    assert!(body_text(&reloader).contains("next"));

    hotreload::watch::warm_artifact(&old_copy);
    std::thread::sleep(std::time::Duration::from_millis(20));
    let outcome = reloader
        .reload_from_outcome(&next)
        .expect("swap must succeed while old warm read runs");
    assert!(matches!(outcome, Reloaded::Swapped(_)));
    let served = body_text(&reloader);
    assert!(
        served.contains("hyper tower guest") && !served.contains("next"),
        "new bytes must be served, got {served:?}"
    );
    drop(reloader);
    let _ = fs::remove_dir_all(&dir);
}

fn body_text(reloader: &Reloader) -> String {
    String::from_utf8(body(reloader)).expect("fixture body is UTF-8")
}

#[test]
fn one_changed_byte_in_middle_of_dll_is_caught_by_identity() {
    let temp = TempProject::new("bad-middle-byte");
    let worker = compile_worker(&temp, "v1", "djE=");
    let copy = copy_worker(&temp, &worker, "candidate");
    let before = hotreload::staging::artifact_identity(&copy).expect("identity before change");
    let mut bytes = fs::read(&copy).expect("read candidate DLL");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
    fs::write(&copy, &bytes).expect("write changed candidate DLL");
    let after = hotreload::staging::artifact_identity(&copy).expect("identity after change");
    assert_eq!(before.len(), after.len());
    assert_ne!(
        before, after,
        "one changed byte in the middle of the DLL must change the identity"
    );

    // Stage the changed DLL, then check it against the pre-change identity.
    // The strict identity check must reject it, not treat it as unchanged.
    let staged = hotreload::staging::stage_snapshot(&copy).expect("changed DLL stages");
    let error = staged
        .verify_identity(before)
        .expect_err("a changed middle byte must be caught by the identity check");
    assert!(
        error.to_string().starts_with("artifact-changed-in-place"),
        "{error}"
    );
    assert!(!staged.path().exists());
}
