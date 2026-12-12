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
