//! Stable identities for code that crosses a dynamic-library boundary.
//!
//! A host and a worker compiled by different toolchains, or with different
//! Cargo features, can disagree about a type's layout even when their source
//! and package version are identical. This crate turns the compiler's
//! provenance and the enabled features into one `u64` that both sides can
//! compare before calling across the boundary.
//!
//! It is deliberately tiny and dependency-free so an application's
//! `build.rs` and its runtime can share the exact same hashing rule.
//!
//! # In a build script
//!
//! ```ignore
//! // build.rs
//! fn main() {
//!     abi_fingerprint::emit("MY_APP");
//! }
//! ```
//!
//! That writes `MY_APP_RUSTC_PROVENANCE` and `MY_APP_FEATURE_SET`, plus the
//! `cargo:rerun-if-*` directives needed to keep them current.
//!
//! # In the crate
//!
//! ```ignore
//! pub const ABI_FINGERPRINT: u64 = abi_fingerprint::hash(
//!     env!("CARGO_PKG_VERSION"),
//!     env!("MY_APP_RUSTC_PROVENANCE"),
//!     env!("MY_APP_FEATURE_SET"),
//! );
//! ```
//!
//! The two values must be compared before any non-`repr(C)` value or Rust
//! function pointer is exchanged. They are not a security boundary: a worker
//! can lie, so only load libraries you trust.

use std::process::Command;

/// Emit `<prefix>_RUSTC_PROVENANCE` and `<prefix>_FEATURE_SET` for a build
/// script.
///
/// `prefix` should be uppercase, and unique to the crate: for example
/// `"IRON"` produces `IRON_RUSTC_PROVENANCE` and `IRON_FEATURE_SET`.
///
/// The compiler provenance includes only the release, commit hash and host
/// reported by `rustc -vV`. A rebuild timestamp or channel label would make
/// two identical toolchains disagree for no reason.
///
/// The feature set is every enabled `CARGO_FEATURE_*`, lowercased and sorted.
/// It is computed automatically, so adding a feature to `Cargo.toml` cannot be
/// forgotten here.
pub fn emit(prefix: &str) {
    emit_directives();
    println!(
        "cargo:rustc-env={prefix}_RUSTC_PROVENANCE={}",
        rustc_provenance()
    );
    println!("cargo:rustc-env={prefix}_FEATURE_SET={}", feature_set());
}

/// Emit only the compiler provenance for a build script.
///
/// Use this when Cargo features do not change the boundary's layout or wire
/// format — for example a protocol crate whose optional host-side loader is
/// not linked into workers. The consumer still includes a protocol version in
/// the hash itself.
pub fn emit_provenance(prefix: &str) {
    emit_directives();
    println!(
        "cargo:rustc-env={prefix}_RUSTC_PROVENANCE={}",
        rustc_provenance()
    );
}

fn emit_directives() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");
}

fn rustc_provenance() -> String {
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
    let version = String::from_utf8_lossy(&output.stdout);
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
        "{rustc} -vV did not report a release, commit hash or host; \
         refusing an unverifiable ABI fingerprint"
    );
    fields.join("; ")
}

fn feature_set() -> String {
    let mut features: Vec<String> = std::env::vars()
        .filter_map(|(key, _)| key.strip_prefix("CARGO_FEATURE_").map(str::to_lowercase))
        .collect();
    features.sort();
    features.join(",")
}

/// FNV-1a over `version`, a separator, `provenance`, a separator and
/// `feature_set`.
///
/// The order is fixed. [`emit`] and [`emit_provenance`] write the same
/// ingredients under a caller's prefix; this function is the one runtime rule
/// both sides must use.
///
/// ```
/// let host = abi_fingerprint::hash("1.0.0", "release: 1.0; host: x86_64", "sqlite");
/// let worker = abi_fingerprint::hash("1.0.0", "release: 1.0; host: x86_64", "sqlite");
/// assert_eq!(host, worker);
/// assert_ne!(host, abi_fingerprint::hash("1.0.1", "release: 1.0; host: x86_64", "sqlite"));
/// ```
pub const fn hash(version: &str, provenance: &str, feature_set: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    hash = fnv(hash, version.as_bytes());
    hash = fnv(hash, b"\0");
    hash = fnv(hash, provenance.as_bytes());
    hash = fnv(hash, b"\0");
    hash = fnv(hash, feature_set.as_bytes());
    hash
}

const fn fnv(mut hash: u64, bytes: &[u8]) -> u64 {
    let mut index = 0;
    while index < bytes.len() {
        hash ^= bytes[index] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        index += 1;
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_inputs_have_identical_fingerprints() {
        let first = hash("1.0.0", "release: 1.0; host: x86_64", "sqlite,postgres");
        let second = hash("1.0.0", "release: 1.0; host: x86_64", "sqlite,postgres");
        assert_eq!(first, second);
    }

    #[test]
    fn every_ingredient_changes_the_fingerprint() {
        let base = hash("1.0.0", "release: 1.0; host: x86_64", "sqlite");
        assert_ne!(base, hash("1.0.1", "release: 1.0; host: x86_64", "sqlite"));
        assert_ne!(base, hash("1.0.0", "release: 1.1; host: x86_64", "sqlite"));
        assert_ne!(base, hash("1.0.0", "release: 1.0; host: aarch64", "sqlite"));
        assert_ne!(base, hash("1.0.0", "release: 1.0; host: x86_64", ""));
    }

    #[test]
    fn separators_prevent_field_concatenation_collisions() {
        assert_ne!(
            hash("1.0", "0", "x"),
            hash("1.0", "0x", ""),
            "the version/provenance/feature boundaries must be unambiguous"
        );
    }
}
