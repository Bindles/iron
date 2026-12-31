# Verify skill

This is the agent workflow for contracts, executable specs, Kani harnesses and
contract-mutation tests. Its structure is borrowed from Rattle's
`skills/rattle/SKILL.md` and `skills/antt/SKILL.md`; Iron does not depend on
Rattle, AnTT or their toolchain.

## When to use it

Use this workflow before you change:

- a pure rule with written contracts: money arithmetic and allocation
  (`iron-money`), state transitions (`iron-state`), rate limits and idempotency
  (`iron-guard`), plural selection and interpolation (`iron-i18n`);
- action naming, parsing or denial mapping (`iron-policy`);
- generation loading, reload swap or unchanged decisions, streaming status and
  staged-file cleanup (`hotreload-cabi`);
- a `spec` module, a Kani harness or a contract-mutation test.

Do not put I/O, clocks, locks, the async runtime or the database in a harness.
Those paths stay with ordinary tests.

## Where things live

The pure rules live in the dependency-free `no_std` crate `crates/iron-rules`
(no dependencies, no allocator, no I/O; values, fixed buffers and slices only).
The contract `spec` modules re-export these functions or wrap them where a
`String`, `Duration`, `Vec` or framework error is part of the public view.
`iron-policy::spec` stays in `iron-policy` because its `Action` and
`Denied` carry framework-owned types. The ownership rule and forbidden-
dependency check are in `crates/iron-rules/README.md` and
`scripts/check-pure-rules.sh`.

| Area | Contract docs | Spec view | Contract mutations | Kani harness |
|---|---|---|---|---|
| `iron-money` | `crates/iron-money/src/lib.rs` | `src/spec.rs` | `tests/contract_mutations.rs` | `verification/kani/src/money.rs` |
| `iron-state` | `crates/iron-state/src/lib.rs` | `src/spec.rs` | `tests/contract_mutations.rs` | `verification/kani/src/state.rs` |
| `iron-guard` | `crates/iron-guard/src/lib.rs` | `src/spec.rs` | `tests/contract_mutations.rs` | `verification/kani/src/guard.rs` |
| `iron-i18n` | `crates/iron-i18n/src/lib.rs` | `src/spec.rs` | `tests/contract_mutations.rs` | `verification/kani/src/i18n.rs` |
| `iron-policy` | `crates/iron-policy/src/lib.rs` | `src/spec.rs` | `tests/contract_mutations.rs` | none (depends on the framework) |
| `hotreload-cabi` | `crates/hotreload/src/{loader,reloader,staging}.rs` | `src/spec.rs` | `tests/contract_mutations.rs` | `verification/kani/src/lifecycle.rs` |

The `spec` modules are public and unconditional so docs, tests and harnesses
share one vocabulary. A spec function is total, panic-free and free of I/O,
clocks and global state.

## Fast checks

Run the smallest set that covers the files you touched:

```bash
cargo test -p iron-money -p iron-state -p iron-guard -p iron-i18n -p iron-policy -p hotreload-cabi
cargo clippy --no-deps -p iron-money -p iron-state -p iron-guard -p iron-i18n -p iron-policy -p hotreload-cabi --all-targets -- -D warnings
cargo fmt --all -- --check
bash scripts/check-debug-asserts.sh
cargo check --manifest-path verification/kani/Cargo.toml
```

`cargo check` on the Kani crate checks only its non-Kani shell. The `#[cfg(kani)]`
harness modules compile and run only under `cargo kani`.

## Full gate

Kani runs on Linux, macOS, WSL or the weekly `deep-checks` workflow:

```bash
bash verification/kani/run-all.sh
./scripts/deep-checks.sh --kani
```

`run-all.sh` runs each harness in its own process with a time limit (300 seconds
by default; set `KANI_HARNESS_TIMEOUT` to change it). Set `KANI_LOG_DIR` to keep
one log per harness. The current tested source revision (commit and any working-tree changes), loop
bounds, input assumptions and per-harness pass/fail results are in
`verification/kani/RESULTS.md`.

The Kani crate is outside the main workspace, so a normal build never links a
solver. CI runs `bash verification/kani/run-all.sh` in the weekly job, and runs
the fast debug-assert audit in the `agents` job.

## AnTT-only experiment (not in CI)

`verification/antt/` holds a small, standalone AnTT model of the hot-reload
`changePlan` table and one money-allocation correction-step lemma. It needs
AnTT on Linux or WSL and is not wired into cargo tests, Kani or CI. See
`verification/antt/README.md` for scope and `verification/antt/RESULTS.md` for
the recorded run and proof effort.

## Work loop

1. State the claim in fixed sections: **Requires**, **Ensures**, **Panics**,
   **Effects** and **Termination**. Say that a precondition is the caller's
   contract. For state changes, name the old and new state, not only the
   result.
2. Put the reference rule in `src/spec.rs` as total, panic-free functions over
   plain values or views. Name the cases: `Ok`/`Err`, `Some`/`None`, hit/miss,
   refusal/accepted.
3. Connect production to the spec where that removes duplication. Keep an
   independent reference where equivalence is the claim (for example the CLDR
   plural table and money allocation).
4. Add or update Kani harnesses for loop-free kernels. Bound every loop and
   every string input, and comment the bound. Do not assume termination or
   liveness from a harness.
5. Add contract-mutation cases. Every checker must accept the real function
   and reject every mutant: off-by-one, wrong default, skipped update, swapped
   branch, wrong sign or wrong action.
6. Run the fast checks. Run the full gate on Linux, WSL or CI. Record any
   check you could not run as unverified, not as passed.

## Triage a failed check

| Failure | Meaning | Action |
|---|---|---|
| The real function fails a spec assertion | The implementation violates the contract | Fix the implementation. Change the contract only in a separate reviewed change. |
| Kani fails on a spec assertion the tests passed | Missing invariant, callee postcondition, harness precondition or too-small bound | Add the missing fact or fix the bound. Never add an `assume` to hide a real counterexample. |
| A mutant passes its checker | Weak contract or weak checker | Add the missing case or strengthen the checker. |
| Kani times out or hits a step limit | Unknown, not pass | Shrink the domain, add a justified bound, or report the check as not run. |
| `cargo install --locked kani-verifier` on Windows fails with `error[E0433]: cannot find unix in os` or `error[E0599]: no method named arg0` | Kani uses Unix-only APIs for the installer | Run Kani on Linux, WSL or CI. On Windows only `cargo check` the harness crate. |
| `cargo check --manifest-path verification/kani/Cargo.toml` passes on Windows | Only the non-Kani crate shell compiled; the `#[cfg(kani)]` harness modules were not checked and no proof ran | Do not report it as a harness compile or a proof pass. |
| `SKIP: Kani is not installed` from `scripts/deep-checks.sh` | The tool is missing | The check did not run; report it as skipped. |

## Integrity rules

- Never weaken a contract, strengthen a precondition, add an `assume`, skip a
  harness or delete a mutant to get a green result.
- Each `assume` is a reviewed trust boundary. Comment the bound it enforces.
- A harness proves what it asserts inside its bound only. Do not claim
  whole-service correctness, concurrency safety, data persistence or liveness.
- Passing tests and proofs do not show the spec is right. Mutation tests only
  show the checker rejects those mutants; review the spec against the docs.
- A `spec` function must not panic on any input in its stated domain. Use
  checked access or prove the bound.
- Keep the lock-backed `iron-guard` stores, filesystem loaders and the render
  context out of Kani. Test them directly.

## Debug assertions

A check whose failure corrupts state, security or a public result must be
`assert!` in every build. `debug_assert!` is only for a benign internal fact
sealed behind a private or crate-private API. Never use it for `unsafe`
preconditions, user input or anything that changes results.

`bash scripts/check-debug-asserts.sh` compares every `debug_assert!` site with
`verification/debug-asserts-allowlist.txt`. A new, removed or duplicated site
fails until the allowlist is updated with a reason. CI runs the check in the
`agents` job. The current allowlist is four sites:

| Site | Why it is debug-only |
|---|---|
| `crates/iron/src/http.rs` `insert_static` | crate-private; `HeaderName::from_static` enforces the lowercase rule in every build |
| `crates/iron/src/middleware/trace.rs` trace buffer | the buffer drops an invalid trace in every build; no state or response changes |
| `crates/iron/src/orm/dirty.rs` `push` | private helper behind `Tracked`; callers push one change per column, so a duplicate needs an internal caller bug |
| `crates/iron-orm/src/dirty.rs` `push` | same private helper in the split crate |

For a release-like profile check, run the workspace tests once with overflow
checks and debug assertions on, then once with both off:

```bash
RUSTFLAGS="-C overflow-checks=on -C debug-assertions=on" cargo test --workspace
RUSTFLAGS="-C overflow-checks=off -C debug-assertions=off" cargo test --workspace
```

This second pair is not wired into CI today.

## Current limits

- Kani cannot install natively on this Windows host. `cargo check` checks only
  the non-Kani crate shell, not the harness modules; the harnesses compile and
  run in the Linux `deep-checks` job or on WSL.
- Each Kani harness proves only its recorded bound and input domain. The
  current loop bounds, input assumptions, stubs and pass/fail results are in
  `verification/kani/RESULTS.md`; update that file when a harness changes.
- `iron-i18n` computes plural categories in Kani for every rule over the count
  range recorded in `verification/kani/RESULTS.md`, but locale subtag parsing
  and interpolation are string scans covered by tests and mutation checks, not
  Kani.
- `iron-policy` depends on the full framework, so it stays out of the Kani
  crate; its pure wrappers have spec and contract-mutation tests only.
- The `hotreload-cabi` proofs cover the ABI, protocol and warm load
  predicates, the reload swap decision, the stream status decision, the
  staging sweep decision and the finite life-cycle model in
  `crates/hotreload/src/lifecycle.rs`. The model uses three generation slots,
  two request pins and versions `0..=4`; it does not cover dynamic loading,
  OS unload behavior, worker panics, TLS destructors or untrusted worker code.
  Dynamic loading, staging I/O and the watcher stay in
  unit and contract-mutation tests.
