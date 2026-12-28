//! Kit-based tests for the per-OS platform layer.
//!
//! The real unload check runs on the host here. A simulated image handle covers
//! the still-mapped refusal path, which cannot be built reliably from a real
//! library on every OS.

use std::fs;
use std::path::{Path, PathBuf};

use hotreload::platform::{self, ImageProbe, LibraryHandle, UnloadTracker};
use hotreload::staging;
use hotreload::{Reloader, Request};
use hotreload_testkit::TempProject;

fn guest_source(body: &str) -> String {
    format!(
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
    {abi:#x}u64
}}

#[no_mangle]
pub extern "C" fn hot_reload_protocol() -> u32 {{
    1
}}

#[no_mangle]
pub extern "C" fn hot_reload_dispatch(_request: *const u8, _len: usize) -> Buffer {{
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
"##,
        abi = hotreload::ABI_FINGERPRINT
    )
}

fn compile(temp: &TempProject, name: &str, body: &str) -> PathBuf {
    temp.compile_cdylib(name, &guest_source(body))
        .unwrap_or_else(|error| panic!("fixture `{name}` did not compile:\n{error}"))
}

/// One template for a real loaded image. The probe reports this path mapped
/// until the test clears `mapped`, proving the refusal without a leaked image.
struct SimulatedHandle {
    path: PathBuf,
    mapped: bool,
}

impl ImageProbe for SimulatedHandle {
    fn is_mapped(&self, path: &Path) -> bool {
        self.mapped && path == self.path
    }
}

#[test]
fn path_rules_keep_the_platform_extension() {
    let temp = TempProject::new("platform-paths");
    assert_eq!(platform::library_suffix(), std::env::consts::DLL_SUFFIX);

    let so = temp.write("libguest.so", "x");
    let dylib = temp.write("libguest.dylib", "x");
    let dll = temp.write("guest.dll", "x");

    assert_eq!(
        platform::staged_name_for(&so, 99, 3, 1_700_000_000_000).to_string_lossy(),
        "libguest-99-3-1700000000000.so"
    );
    assert_eq!(
        platform::staged_name_for(&dylib, 99, 3, 1_700_000_000_000).to_string_lossy(),
        "libguest-99-3-1700000000000.dylib"
    );
    assert_eq!(
        platform::staged_name_for(&dll, 99, 3, 1_700_000_000_000).to_string_lossy(),
        "guest-99-3-1700000000000.dll"
    );

    let artifact = temp.write(
        &format!("artifact{}", platform::library_suffix()),
        "generation bytes",
    );
    let staged = staging::stage(&artifact).expect("stage the artifact");
    let name = staged
        .file_name()
        .expect("staged name")
        .to_string_lossy()
        .into_owned();
    assert!(name.starts_with("artifact-"), "{name}");
    assert!(name.ends_with(platform::library_suffix()), "{name}");
    assert!(platform::remove_library_file(&staged));
}

#[test]
fn a_library_handle_maps_unloads_and_follows_the_file_lock_rule() {
    let temp = TempProject::new("platform-handle");
    let library = compile(&temp, "platform_handle_guest", "aGVsbG8=");

    // SAFETY: the fixture is a tiny cdylib compiled by this test.
    let handle = unsafe { LibraryHandle::open(&library) }.expect("fixture loads");
    assert_eq!(handle.path(), library.as_path());
    assert!(handle.is_mapped(), "a loaded image is mapped");
    assert!(platform::library_is_mapped(&library));

    if platform::loaded_file_locks_path() {
        assert!(
            !platform::remove_library_file(&library),
            "a mapped DLL must refuse deletion on Windows"
        );
        assert!(library.exists());
    } else {
        assert!(
            platform::remove_library_file(&library),
            "Unix can unlink a mapped library path"
        );
        assert!(!library.exists());
    }

    drop(handle);
    assert!(
        !platform::library_is_mapped(&library),
        "the image is unmapped after the handle drops"
    );
    assert!(platform::remove_library_file(&library));
}

#[test]
fn a_mapped_library_is_found_through_equivalent_path_spellings() {
    let temp = TempProject::new("platform-spellings");
    let compiled = compile(&temp, "platform_spelling_guest", "aGVsbG8=");
    let folder = temp.path().join("folder with spaces");
    fs::create_dir_all(&folder).expect("create a folder with spaces");
    let library = folder.join(compiled.file_name().expect("compiled file name"));
    fs::copy(&compiled, &library).expect("copy the fixture to the spaced folder");

    // SAFETY: the fixture is a tiny cdylib compiled by this test.
    let handle =
        unsafe { LibraryHandle::open(&library) }.expect("fixture loads from a path with spaces");
    assert!(handle.is_mapped());
    assert!(platform::library_is_mapped(&library));

    let text = library.to_string_lossy().into_owned();
    let forward = text.replace('\\', "/");
    assert!(
        platform::library_is_mapped(Path::new(&forward)),
        "forward slashes must name the same image: {forward}"
    );
    let dotted = library
        .parent()
        .expect("library parent")
        .join(".")
        .join(library.file_name().expect("library file name"));
    assert!(
        platform::library_is_mapped(&dotted),
        "a dot segment must name the same image: {}",
        dotted.display()
    );

    if cfg!(windows) {
        let mut chars: Vec<char> = text.chars().collect();
        if chars.len() >= 2 && chars[1] == ':' && chars[0].is_ascii_alphabetic() {
            chars[0] = chars[0].to_ascii_lowercase();
            let lowercase: String = chars.iter().collect();
            assert!(
                platform::library_is_mapped(Path::new(&lowercase)),
                "a lowercase drive letter must name the same image: {lowercase}"
            );
        }
        let verbatim = format!(r"\\?\{text}");
        assert!(
            platform::library_is_mapped(Path::new(&verbatim)),
            "a verbatim path must name the same image: {verbatim}"
        );
    }

    drop(handle);
    assert!(!platform::library_is_mapped(&library));
    assert!(platform::remove_library_file(&library));
}

#[test]
fn a_simulated_still_mapped_handle_is_refused_until_it_unloads() {
    let temp = TempProject::new("platform-simulated");
    let path = temp.write("old-generation.bin", "generation");
    let tracker = UnloadTracker::new();
    tracker.record(path.clone());
    let mut handle = SimulatedHandle {
        path: path.clone(),
        mapped: true,
    };

    let error = tracker
        .check(&handle)
        .expect_err("a still-mapped image must refuse the next check");
    assert_eq!(error.path, path);
    assert_eq!(tracker.still_mapped(), vec![path.clone()]);
    assert!(
        path.exists(),
        "the staged file stays while the image is mapped"
    );

    handle.mapped = false;
    tracker
        .check(&handle)
        .expect("an unmapped image clears the check");
    assert!(tracker.still_mapped().is_empty());
    assert!(!path.exists(), "the staged file is cleaned after unload");
}

#[test]
fn a_real_reload_checks_the_old_image_before_the_next_load() {
    let temp = TempProject::new("platform-reloader");
    let first = compile(&temp, "platform_guest_a", "aGVsbG8=");
    let artifact = temp
        .path()
        .join(format!("platform_guest{}", platform::library_suffix()));
    fs::rename(&first, &artifact).expect("place the first artifact");

    let reloader = Reloader::open(&artifact).expect("the first generation loads");
    let old_staged = fs::read_dir(staging::staging_directory(&artifact))
        .expect("staged directory exists")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("platform_guest-"))
        })
        .expect("the first staged link exists");
    assert!(platform::library_is_mapped(&old_staged));
    assert!(old_staged.exists());

    let second = compile(&temp, "platform_guest_b", "bmV3");
    fs::rename(&second, &artifact).expect("replace the artifact");
    let reloaded = reloader
        .reload_from(&artifact)
        .expect("the second generation loads");
    assert_eq!(reloaded.abi(), hotreload::ABI_FINGERPRINT);

    assert!(
        !platform::library_is_mapped(&old_staged),
        "the old image must be unmapped after the swap"
    );
    assert!(
        !old_staged.exists(),
        "the old staged file is cleaned after unload"
    );
    assert_eq!(reloader.journal().loaded_generations, 2);

    let response = reloader
        .current()
        .handle(Request::new("GET", "/"))
        .expect("the new generation serves");
    assert_eq!(response.status, 200);
    assert_eq!(&response.body[..], b"new");

    let new_staged = fs::read_dir(staging::staging_directory(&artifact))
        .expect("staged directory exists")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("platform_guest-"))
        })
        .expect("the second staged link exists");
    assert_ne!(new_staged, old_staged);
    drop(reloaded);
    drop(reloader);
    assert!(
        !platform::library_is_mapped(&new_staged),
        "the final image is unmapped after the reloader drops"
    );
    assert!(platform::remove_library_file(&new_staged));
}
