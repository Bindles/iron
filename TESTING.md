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
| Kani | `verification/kani` | Bounded proofs for pure kernels: the public email normalizer (idempotence and whitespace bounds) and the hot-reload plan (status transitions, client decision order and bounded error truncation). | The email proof is limited to 12-byte inputs and truncation to a small bound. The hot-reload host, DOM, network and CSP layer are outside Kani. |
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

## Hot-reload client plan tests

`crates/hotreload-axum/tests/live_client.test.mjs` loads the pure `planStatus`
function from `live.js` and checks the shared cases in
`crates/hotreload-axum/tests/live_plan_cases.json`. The same fixture is checked
against `hotreload_plan::client_step` in Rust, so a change to one side without
the other fails the tests. The `live-client` job in `ci.yml` runs this test
with Bun.

```bash
bun test crates/hotreload-axum/tests/live_client.test.mjs
```

## Adding a Loom test

A loom test must sit next to the synchronization it checks and use
`loom::sync` types in place of the runtime types. Do not wrap a `tokio` channel
in loom: it will not explore the runtime's own interleavings. When such a
primitive is added, add a `loom` job to the workflow and a row to the table
above.
