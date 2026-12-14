# Fuzzing

The fuzz crate is outside the normal workspace, because it needs nightly and
libFuzzer. It exercises the two parsers that accept untrusted bytes:

```bash
# Protocol v1/v2 JSON, base64 and stream frames.
cargo +nightly fuzz run hotreload_protocol

# Email, token-purpose and TOTP parsing.
cargo +nightly fuzz run auth_parsers --features auth
```

A crash becomes a new regression test before the fix lands. The CI fuzz gate is
separate from the normal test job; it does not run libFuzzer for a fixed time in
`cargo test --workspace`.

## The auth parsers without libFuzzer

`libfuzzer-sys` builds a C++ runtime with MSVC or Clang only. On
`x86_64-pc-windows-gnu` with MinGW g++ the build stops twice: AddressSanitizer
is not supported for this target, and with `--sanitizer none` the runtime's
`FuzzerExtFunctionsWindows.cpp` uses `__pragma` and `__builtin_function_start`,
which MinGW g++ does not provide. Run the libFuzzer target on Linux, or on a
Windows MSVC host with Clang.

`random/` is a small crate with no libFuzzer dependency for the GNU host. It
mutates 22 seeds and checks the same invariants as the libFuzzer target:

```bash
cargo +nightly run --release --manifest-path fuzz/random/Cargo.toml -- 300
```

The argument is the run time in seconds. A panic prints the input and exits
non-zero.

### Run record — 2026-12-14

- Toolchain: `rustc 1.102.0-nightly (d25cb0721 2026-12-06)`,
  `cargo 1.102.0-nightly (17f7fa48a 2026-12-05)`,
  `g++ (MinGW-W64 x86_64-ucrt-posix-seh, built by Brecht Sanders) 16.2.0`.
- Command: `cargo +nightly run --release --manifest-path fuzz/random/Cargo.toml -- 300`
- Result: `auth_parsers_random: iterations=96904185 seconds=300 crashes=0 seeds=22`
- Built from commit `bdd8556`, exit 0. The corpus is the seed list in
  `random/src/main.rs`.
- Not done: no coverage-guided run on this host, so the coverage and corpus
  numbers that libFuzzer reports are absent. Run the target above where it
  builds before a release.
