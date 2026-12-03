//! # rust-anything
//!
//! Proofs for Rust code.
//!
//! Where a reverse-engineering tool takes a binary apart and reports what it
//! found, `rust-anything` takes source and reports what it can *prove* — and,
//! just as importantly, what it cannot. Every stage makes exactly one claim,
//! and every claim has a verdict:
//!
//! | Stage | Runs | Claims |
//! |---|---|---|
//! | `parse` | [`syn::parse_file`] on every `.rs` file | the sources are syntactically valid |
//! | `build` | `cargo check --all-targets` | every target type-checks |
//! | `lint` | `cargo clippy -- -D warnings` | nothing trips a denied lint |
//! | `test` | `cargo test` | the behaviour the tests assert holds |
//!
//! A stage that could not run — no cargo, no clippy, an earlier stage already
//! failed — is reported as `skipped` with its reason, never as `proved`.
//! Reports carry a digest of the exact sources they are about, so a
//! certificate cannot be mistaken for a claim about different code.
//!
//! `prove-fn` goes one step further for a single function: it copies the
//! file into a generated harness and checks *every* input in a declared
//! integer domain, which is a proof about inputs rather than about tests.
//!
//! ```text
//! rust-anything prove
//! rust-anything prove crates/ironrails --stages parse,build --json
//! rust-anything prove-fn src/math.rs --fn abs --domain -10..=10 --invariant "result >= x"
//! rust-anything explain
//! ```
//!
//! The binary is a thin shell over [`prove`], [`prove_fn`] and [`stage`]; the
//! parts that decide are library code with tests that never need to spawn
//! `cargo`.

pub mod cli;
pub mod explain;
pub mod process;
pub mod prove;
pub mod prove_fn;
pub mod report;
pub mod sources;
pub mod stage;

pub use stage::{parse_stages, Stage, StageReport, Verdict};

/// The version of the tool, for `--version` and every certificate.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_version_is_the_package_version() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
        assert!(!super::version().is_empty());
    }
}
