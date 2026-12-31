//! The C header is a contract, so a C worker is tested through the real loader.
//!
//! A missing C compiler is reported and skipped: CI environments are not
//! guaranteed to have a C toolchain. If `CC` is set, or a compiler is present
//! but the fixture does not build, the test fails; a broken header cannot hide
//! behind a skip.
//!
//! One hand-written C worker serves a small fixture through the real loader.
//! That is the evidence for the protocol claim: the boundary is bytes and JSON,
//! not Rust.

#![cfg(feature = "loader")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use hotreload::protocol;
use hotreload::{Generation, LoadError, Request};
use serde_json::Value;

struct Temp(PathBuf);

impl Temp {
    fn new(label: &str) -> Temp {
        // The tests run in parallel. A pid and a clock reading alone can repeat
        // on a coarse Windows clock, and a shared directory means one test's
        // cleanup deletes another test's fixture. The counter is unique inside
        // this process; the label makes a leftover directory easy to identify.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hotreload-c-abi-{}-{serial}-{label}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        // `create_dir` fails if the name ever collides. `create_dir_all` would
        // silently share an existing directory and hide the bug again.
        std::fs::create_dir(&root).expect("a fresh fixture directory");
        Temp(root)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn include_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("include")
}

/// The compilers to try. An explicit `CC` is the only candidate, so a broken
/// setup fails instead of silently skipping the contract.
fn compilers() -> Vec<String> {
    if let Ok(explicit) = std::env::var("CC") {
        if !explicit.trim().is_empty() {
            return vec![explicit];
        }
    }
    let mut candidates = Vec::new();
    for candidate in ["cc", "gcc", "clang"] {
        if Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
        {
            candidates.push(candidate.to_string());
        }
    }
    candidates
}

fn run_compiler(compiler: &str, arguments: &[&std::ffi::OsStr]) -> Result<(), String> {
    let result = Command::new(compiler)
        .args(arguments)
        .output()
        .map_err(|error| format!("{compiler}: could not run: {error}"))?;
    if result.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{compiler}: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ))
    }
}

/// Build the fixture `cdylib`, with optional extra preprocessor defines.
fn compile_worker(
    temp: &Temp,
    compiler: &str,
    defines: &[&str],
    name: &str,
) -> Result<PathBuf, String> {
    let source = fixture_root().join("c_worker.c");
    let output = temp
        .0
        .join(format!("{name}{}", std::env::consts::DLL_SUFFIX));
    let mut arguments: Vec<std::ffi::OsString> = vec![
        "-shared".into(),
        "-O2".into(),
        "-Wall".into(),
        "-Wextra".into(),
    ];
    if !cfg!(windows) {
        arguments.push("-fPIC".into());
    }
    for define in defines {
        arguments.push(format!("-D{define}").into());
    }
    arguments.push("-I".into());
    arguments.push(include_dir().into());
    arguments.push("-o".into());
    arguments.push(output.clone().into());
    arguments.push(source.into());
    let borrowed: Vec<&std::ffi::OsStr> = arguments
        .iter()
        .map(|argument| argument.as_os_str())
        .collect();
    run_compiler(compiler, &borrowed)?;
    Ok(output)
}

/// Build and load the fixture. Skips only when no compiler exists at all.
fn load_worker(temp: &Temp) -> Option<Generation> {
    let candidates = compilers();
    if candidates.is_empty() {
        eprintln!("skipping C ABI test: no C compiler on PATH (set CC to require it)");
        return None;
    }
    let mut failures = Vec::new();
    let mut library = None;
    for compiler in &candidates {
        match compile_worker(temp, compiler, &[], "c_worker") {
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
    Some(unsafe { Generation::load(&library) }.expect("C worker loads"))
}

#[test]
fn the_published_header_matches_the_rust_magic() {
    let header = include_str!("../include/hotreload.h").to_ascii_lowercase();
    assert!(
        header.contains(&format!("0x{:016x}", hotreload::ABI_FINGERPRINT)),
        "the C header and Rust ABI magic drifted"
    );
    assert!(
        header.contains(&format!(
            "#define hot_reload_protocol {}u",
            hotreload::protocol::PROTOCOL_VERSION
        )),
        "the C header and protocol version drifted"
    );
}

#[test]
fn the_c_worker_passes_the_protocol_cases() {
    let temp = Temp::new("protocol");
    let Some(c_worker) = load_worker(&temp) else {
        return;
    };
    assert_eq!(c_worker.abi(), hotreload::ABI_FINGERPRINT);
    assert_eq!(c_worker.protocol(), protocol::PROTOCOL_VERSION);

    let cases: Value =
        serde_json::from_str(include_str!("fixtures/protocol_cases.json")).expect("valid fixture");
    let cases = cases["cases"].as_array().expect("cases array");
    assert_eq!(cases.len(), 3, "the C fixture has 3 cases");

    for case in cases {
        let name = case["name"].as_str().expect("case name");
        let request = request_from(&case["request"]);
        let expect = &case["expect"];
        let expected_status = expect["status"].as_u64().expect("status") as u16;
        let expected_body = STANDARD
            .decode(expect["body"].as_str().expect("body"))
            .expect("fixture body is base64");

        let response = c_worker
            .handle(request)
            .unwrap_or_else(|error| panic!("{name}: C worker failed: {error}"));
        assert_eq!(
            response.status,
            expected_status,
            "{name}: status\nbody: {}",
            String::from_utf8_lossy(&response.body)
        );
        assert_eq!(
            response.body,
            expected_body,
            "{name}: body\ngot: {}",
            String::from_utf8_lossy(&response.body)
        );
        for (header, want) in expect["headers"].as_object().into_iter().flatten() {
            let want = want.as_str().expect("header value");
            let got = response
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(header))
                .map(|(_, value)| value.as_str());
            assert_eq!(got, Some(want), "{name}: header {header}");
        }
    }
}

fn request_from(value: &Value) -> Request {
    Request {
        method: value["method"].as_str().unwrap_or("GET").to_string(),
        uri: value["uri"].as_str().unwrap_or("/").to_string(),
        headers: value["headers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|pair| {
                (
                    pair[0].as_str().unwrap_or_default().to_string(),
                    pair[1].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect(),
        body: STANDARD
            .decode(value["body"].as_str().unwrap_or_default())
            .unwrap_or_default(),
    }
}

#[test]
fn protocol_and_abi_mismatches_are_named_refusals() {
    let candidates = compilers();
    if candidates.is_empty() {
        eprintln!("skipping: no C compiler on PATH (set CC to require it)");
        return;
    }
    let compiler = &candidates[0];
    let temp = Temp::new("mismatch");

    let built = compile_worker(
        &temp,
        compiler,
        &["HOT_RELOAD_PROTOCOL_OVERRIDE=99"],
        "future",
    )
    .expect("future-protocol fixture builds");
    let error = unsafe { Generation::load(&built) }.expect_err("protocol 99 is refused");
    match error {
        LoadError::ProtocolMismatch { host, guest } => {
            assert_eq!(host, protocol::PROTOCOL_VERSION);
            assert_eq!(guest, 99);
            let message = LoadError::ProtocolMismatch { host, guest }.to_string();
            assert!(message.contains("99"), "{message}");
            assert!(message.contains("does not match host"), "{message}");
        }
        other => panic!("expected a protocol refusal, got {other:?}"),
    }

    let foreign = compile_worker(
        &temp,
        compiler,
        &["HOT_RELOAD_ABI_OVERRIDE=0x686f745f72656c02ULL"],
        "foreign",
    )
    .expect("wrong-ABI fixture builds");
    let error = unsafe { Generation::load(&foreign) }.expect_err("a foreign ABI is refused");
    match error {
        LoadError::AbiMismatch { host, guest } => {
            assert_eq!(host, hotreload::ABI_FINGERPRINT);
            assert_eq!(guest, 0x686f_745f_7265_6c02);
            let message = LoadError::AbiMismatch { host, guest }.to_string();
            assert!(message.contains("C header"), "{message}");
        }
        other => panic!("expected an ABI refusal, got {other:?}"),
    }
}
