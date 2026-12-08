//! Records the compiler and enabled features that built this copy of iron.
//!
//! A dynamically loaded worker and its host each compile their own copy of
//! iron. The package version and feature set do not change when the toolchain
//! is switched, but Rust's ABI can. The host compares its `ABI_FINGERPRINT`
//! with the worker's before calling into it, so embedding both identities turns
//! a toolchain or feature mismatch into a refused load instead of undefined
//! behaviour.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");

    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    let output = Command::new(&rustc)
        .arg("-vV")
        .output()
        .unwrap_or_else(|error| {
            panic!("could not run {rustc} -vV for the ABI fingerprint: {error}")
        });
    assert!(
        output.status.success(),
        "{rustc} -vV failed while computing the ABI fingerprint"
    );
    let version = String::from_utf8_lossy(&output.stdout).into_owned();

    // Only the ABI-relevant lines: a rebuild timestamp or channel label would
    // make two identical toolchains disagree for no reason.
    let mut fields = Vec::new();
    for line in version.lines() {
        if line.starts_with("release:")
            || line.starts_with("commit-hash:")
            || line.starts_with("host:")
        {
            fields.push(line.trim().to_string());
        }
    }
    assert!(
        !fields.is_empty(),
        "{rustc} -vV did not report a release, commit hash or host; refusing an unverifiable ABI fingerprint"
    );
    let provenance = fields.join("; ");
    println!("cargo:rustc-env=IRON_RUSTC_PROVENANCE={provenance}");

    // Every enabled Cargo feature, sorted and hashed into the ABI value. This
    // is automatic: a new driver feature cannot be added to Cargo.toml and
    // forgotten here.
    let mut features: Vec<String> = std::env::vars()
        .filter_map(|(key, _)| key.strip_prefix("CARGO_FEATURE_").map(str::to_lowercase))
        .collect();
    features.sort();
    println!("cargo:rustc-env=IRON_FEATURE_SET={}", features.join(","));
}
