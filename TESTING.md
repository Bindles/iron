# Deep checks

The normal gate is `cargo test --workspace` plus clippy and the site checks. It
must stay fast. The `hotreload` job in `ci.yml` also runs the staging,
staged-load and swap tests on Ubuntu and macOS, because the hard-link caveat
differs on Unix. Three deeper checks run weekly or on demand in
`.github/workflows/deep-checks.yml`, and the same checks can run locally with
`scripts/deep-checks.sh`.

These are bounded checks. They are not a 30-day fuzzing campaign, a security
audit or a proof of the whole server.

## What each tool covers

| Check | Scope | Why it is useful | Limit |
|---|---|---|---|
| Miri | `hotreload-cabi` protocol unit tests | Finds undefined behaviour in the pure codec: slices, pointer lengths and frame decoding. | Miri does not run the dynamic loader, networking or real `cdylib` calls. On Windows the Miri standard-library rebuild can fail with a missing sysroot path; the CI job runs on Linux. |
| Kani | `verification/kani` | Bounded proofs for the public email normalizer (idempotence and whitespace bounds), the pure hot-reload CSP kernel (policy edits add only the client or overlay-style hash and narrow connect paths, never `'unsafe-inline'`; safe hash and host sources; comma rejection and parse/render round trip) and the pure hot-reload status kernel (build gates, generation and trace increments, runtime-error dedup, error truncation on a character boundary). | Each proof is bounded to small inputs (12-byte emails, small symbolic policies and hosts, short path lists and status messages). It does not cover HTTP, HTML scanning, route sanitizing, SHA-256 or the whole server, and Kani needs Linux or WSL. |
| cargo-fuzz | `fuzz/fuzz_targets/hotreload_protocol.rs` and `auth_parsers.rs` | Runs the untrusted-input decoders and parsers with libFuzzer. | The CI smoke run is 60 seconds per target. A clean run is not coverage of every input. |
| Loom | Not wired | Loom is only sound on code that uses `loom` primitives. The current queues use `std`/`tokio` synchronization directly. | A future hand-written synchronization primitive should add a loom test next to it. |

The checks do not replace the normal unit, integration, browser or benchmark
gates.

## Run locally

```bash
./scripts/deep-checks.sh --all
```

The script never installs tools. It reports a missing tool as `SKIP` and a
present tool's failure as `FAIL`.

The Miri component is installed with:

```bash
rustup toolchain install nightly --profile minimal --component miri
```

Kani and cargo-fuzz are separate installs:

```bash
cargo install --locked kani-verifier
cargo kani setup
cargo install --locked cargo-fuzz
```

`cargo kani setup` downloads the solver that Kani owns. The install command
alone is not enough for the weekly job.

Fuzzing needs a nightly compiler:

```bash
rustup toolchain install nightly --profile minimal
```

## CI behaviour

- The workflow runs weekly and on `workflow_dispatch`.
- Miri runs the protocol test filter only.
- Kani runs the standalone proof crate, so a normal workspace build does not
  link the solver.
- Fuzzing runs two 60-second smoke campaigns. A finding fails the job and keeps
  the crashing input in the `fuzz/artifacts` directory for a follow-up.
- The workflow does not claim 30 days of continuous fuzzing. A release gate
  needs a separate long-running campaign with the raw logs retained.

## Adding a Loom test

A loom test must sit next to the synchronization it checks and use
`loom::sync` types in place of the runtime types. Do not wrap a `tokio` channel
in loom: it will not explore the runtime's own interleavings. When such a
primitive is added, add a `loom` job to the workflow and a row to the table
above.

## Hot-reload CSP tests

The CSP policy record lives in the pure `crates/hotreload-csp` crate, not in
the HTTP middleware. Three layers keep it honest:

- `cargo test -p hotreload-csp` runs the specification tests in `tests/spec.rs`
  and the contract-mutation tests in `tests/contract_mutations.rs`. Each
  mutation test gives a checker a set of wrong implementations (an added
  `'unsafe-inline'` or wildcard, a dropped source, a changed `default-src`, a
  skipped `'none'` cleanup, a duplicated hash, a wildcard host, a broader
  connect source, a comma-splitting parse) and requires the checker to reject
  them. A weak checker fails the test.
- `cargo test -p hotreload-axum` still exercises the HTTP layer: header and
  meta-tag rewriting, the injected script and overlay-style hashes, sandbox and comma guards, and
  the untouched-response cases through `inject` and `LiveReload::wrap`.
- `verification/kani/src/csp_proofs.rs` holds bounded Kani harnesses for the
  policy edits, the hash and host source builders, and a small parse/render
  round trip. They run in the Linux `deep-checks` job with
  `cargo kani --manifest-path verification/kani/Cargo.toml`. Kani cannot run
  natively on Windows; a Windows stub compile checks only that the harnesses
  type-check, never that a proof holds.

The Kani harnesses are bounded: directives are chosen from six names, each
directive has at most two sources from eight tokens, hosts are at most seven
characters from a small alphabet, and parse inputs are at most six characters.
They do not model HTTP, the meta-tag scanner, HTML escaping or SHA-256; those
stay with their integration tests.

## Hot-reload status tests

The host status transitions live in the pure `crates/hotreload-plan` crate, not
in the HTTP middleware. `hotreload-axum` calls `hotreload_plan::step` for each
build or refresh event and keeps only the host fields (`session`, `last_reload`,
`trace_tag`) outside the snapshot.

- `cargo test -p hotreload-plan` runs the specification tests in `tests/spec.rs`
  and the contract-mutation tests in `tests/contract_mutations.rs`. Each
  mutation test gives a checker wrong transitions (no generation or trace
  increment, a cleared error or runtime error, a missing build gate, the wrong
  mode, change or paths, a lost runtime-error dedup, a wrong truncation
  boundary) and requires the checker to reject them.
- `cargo test -p hotreload-axum` still exercises the HTTP layer and the status
  JSON, including the session id, route scope, canary load, unchanged artifact
  and the truncated error overlay.
- `verification/kani/src/live_plan.rs` holds bounded Kani harnesses for every
  transition and for `truncate_error_to` on a four-character input from 1- to
  4-byte UTF-8 characters with limits 0..=8 bytes. They run in the Linux
  `deep-checks` job with `cargo kani --manifest-path verification/kani/Cargo.toml`.
  Kani cannot run natively on Windows; a Windows stub compile checks only that
  the harnesses type-check, never that a proof holds.

The browser client decision tables (change plan, route match, baseline and
response guards) live in `hotreload-axum::decisions` with the shared
`tests/decisions_cases.json` fixture; see the CSP section above for the proof
limits that also apply here.
