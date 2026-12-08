//! Records the compiler and enabled features that built this copy of iron.
//!
//! A dynamically loaded worker and its host each compile their own copy of
//! iron. The package version and feature set do not change when the toolchain
//! is switched, but Rust's ABI can. The host compares its `ABI_FINGERPRINT`
//! with the worker's before calling into it, so embedding both identities turns
//! a toolchain or feature mismatch into a refused load instead of undefined
//! behaviour.
//!
//! The rule lives in `abi-fingerprint`, shared with other crates that cross a
//! dynamic-library boundary; this script only supplies iron's prefix.

fn main() {
    abi_fingerprint::emit("IRON");
}
