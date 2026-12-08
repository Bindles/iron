//! The C header is a contract, so a C worker is tested through the real loader.
//!
//! A missing C compiler is reported and skipped: CI environments are not
//! guaranteed to have a C toolchain. If a compiler is present but the fixture
//! does not build, the test fails; a broken header cannot hide behind a skip.

#![cfg(feature = "loader")]

use std::path::{Path, PathBuf};
use std::process::Command;

use hotreload::{Generation, Request};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        let root = std::env::temp_dir().join(format!(
            "hotreload-c-abi-{}-{:x}",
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

fn compilers() -> Vec<String> {
    let mut candidates = Vec::new();
    if let Ok(explicit) = std::env::var("CC") {
        candidates.push(explicit);
    }
    for candidate in ["cc", "gcc", "clang"] {
        if !candidates.iter().any(|known| known == candidate) {
            candidates.push(candidate.to_string());
        }
    }
    candidates.retain(|candidate| {
        Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    });
    candidates
}

fn compile_worker(temp: &Temp, compiler: &str) -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = root.join("tests/fixtures/c_worker.c");
    let include = root.join("include");
    let output = temp
        .0
        .join(format!("c_worker{}", std::env::consts::DLL_SUFFIX));
    let mut command = Command::new(compiler);
    command.arg("-shared");
    if !cfg!(windows) {
        command.arg("-fPIC");
    }
    command
        .arg("-O2")
        .arg("-I")
        .arg(include)
        .arg("-o")
        .arg(&output)
        .arg(&source);
    let result = command
        .output()
        .map_err(|error| format!("{compiler}: could not run: {error}"))?;
    if !result.status.success() {
        return Err(format!(
            "{compiler}: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Ok(output)
}

#[test]
fn the_published_header_matches_the_rust_magic() {
    let header = include_str!("../include/hotreload.h").to_ascii_lowercase();
    assert!(
        header.contains(&format!("0x{:016x}", hotreload::ABI_FINGERPRINT)),
        "the C header and Rust ABI magic drifted"
    );
    assert!(
        header.contains("#define hot_reload_protocol 1u"),
        "the C header and protocol version drifted"
    );
}

#[test]
fn a_c_worker_loads_and_returns_a_response_through_the_public_header() {
    let temp = Temp::new();
    let compilers = compilers();
    if compilers.is_empty() {
        eprintln!("skipping C ABI test: no C compiler on PATH (set CC to require it)");
        return;
    }
    let mut failures = Vec::new();
    let mut library = None;
    for compiler in &compilers {
        match compile_worker(&temp, compiler) {
            Ok(built) => {
                library = Some(built);
                break;
            }
            Err(error) => failures.push(error),
        }
    }
    let library = library.unwrap_or_else(|| {
        panic!(
            "a C compiler is present but the C fixture did not build:\n{}",
            failures.join("\n")
        )
    });
    // SAFETY: this fixture is built from the header in this repository.
    let generation = unsafe { Generation::load(&library) }.expect("C worker loads");
    assert_eq!(generation.abi(), hotreload::ABI_FINGERPRINT);
    assert_eq!(generation.protocol(), hotreload::protocol::PROTOCOL_VERSION);
    let response = generation
        .handle(Request::new("GET", "/"))
        .expect("C worker returns a valid response");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello");
}
