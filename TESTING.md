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
| Kani | `verification/kani` | Bounded proofs for the public email normalizer and validator over 12-byte inputs from a representative ASCII alphabet, the pure hot-reload CSP kernel (policy edits add only the client or overlay-style hash and narrow connect paths, never `'unsafe-inline'`; safe hash and host sources; comma rejection and parse/render round trip), plus the pure contract views of `iron-money` (checked arithmetic, currency validation, small allocations, canonical decimal round trip), `iron-state` (trigger/can trace rules, history window), `iron-guard` (limit validation, refill/allow/retry math), `iron-i18n` (CLDR plural rules, form selection and negative magnitudes over bounded counts) and `hotreload-cabi` (ABI, protocol and warm load decisions, reload swap decision, stream status, staging sweep decision and a finite reload life-cycle model for load, swap, request pins, drain, cancel, rollback and unload). | The tested source revision (commit and any working-tree changes), loop bounds, input domains, stubs and per-harness pass/fail results are recorded in `verification/kani/RESULTS.md`. Each proof is bounded to small inputs (12-byte emails, small symbolic policies and hosts); the allocation proof limits total and weights; the i18n proofs limit counts to `-1000..=1000`; the state proof runs three events under a two-entry history limit. None of these covers HTTP, HTML scanning, SHA-256 or the whole server. `iron-state` guard rejection, `iron-i18n` locale lookup and interpolation, `iron-policy` wrappers, the idempotency action table, the lock-backed `iron-guard` stores, `hotreload-cabi` dynamic loading, staging I/O, worker panic/TLS behavior and the watcher are covered by tests and contract-mutation tests, not Kani; its reload life-cycle model covers pure state transitions only, and Kani needs Linux or WSL. |
| cargo-fuzz | `fuzz/fuzz_targets/hotreload_protocol.rs` and `auth_parsers.rs` | Runs the untrusted-input decoders and parsers with libFuzzer. | The CI smoke run is 60 seconds per target. A clean run is not coverage of every input. |
| Loom | Not wired | Loom is only sound on code that uses `loom` primitives. The current queues use `std`/`tokio` synchronization directly. | A future hand-written synchronization primitive should add a loom test next to it. |

The checks do not replace the normal unit, integration, browser or benchmark
gates.

## Contracts, specs and mutation tests

`iron-money`, `iron-state`, `iron-guard`, `iron-i18n`, `iron-policy` and
`hotreload-cabi` carry fixed contract sections (Requires, Ensures, Panics,
Effects, Termination), a public total `spec` module, and contract-mutation
tests that accept the real function and reject deliberate bugs.
`verification/README.md` is the agent workflow: fast commands, the full gate,
triage and integrity rules.

```bash
cargo test -p iron-money -p iron-state -p iron-guard -p iron-i18n -p iron-policy -p hotreload-cabi
bash scripts/check-debug-asserts.sh
```

## Debug assertions

A check whose failure corrupts state, security or a public result must be
`assert!` in every build. `debug_assert!` is only for benign internal facts
behind a private or crate-private API, and each site needs an entry in
`verification/debug-asserts-allowlist.txt`.
`bash scripts/check-debug-asserts.sh` fails when a site is added, removed or
duplicated without updating the list; CI runs it in the `agents` job. The
optional release-like profile check is:

```bash
RUSTFLAGS="-C overflow-checks=on -C debug-assertions=on" cargo test --workspace
RUSTFLAGS="-C overflow-checks=off -C debug-assertions=off" cargo test --workspace
```

It is not wired into CI today.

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
alone is not enough for the weekly job. To run the harnesses with a time limit
per harness, use:

```bash
bash verification/kani/run-all.sh
```

Set `KANI_HARNESS_TIMEOUT` to change the 300-second default, and set
`KANI_LOG_DIR` to keep one log per harness. The current bounds, assumptions and
results are in `verification/kani/RESULTS.md`.

Fuzzing needs a nightly compiler:

```bash
rustup toolchain install nightly --profile minimal
```

## CI behaviour

- The workflow runs weekly and on `workflow_dispatch`.
- Miri runs the protocol test filter only.
- Kani runs the standalone proof crate through `verification/kani/run-all.sh`,
  which gives each harness its own time limit. A normal workspace build does not
  link the solver. The bounds, assumptions and results are in
  `verification/kani/RESULTS.md`.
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
