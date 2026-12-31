# Kani harness results

## R16 pure-rules crate (not re-run)

The harnesses now import the pure rule families from the dependency-free
`crates/iron-rules` crate (`iron_rules::money`, `iron_rules::guard`,
`iron_rules::i18n`, `iron_rules::hotreload` and the new
`iron_rules::change_plan`). The `iron-money`, `iron-state`, `iron-guard`,
`iron-i18n` and `hotreload-cabi` spec modules re-export these functions; the
contract-mutation tests and the ordinary test suite ran green after the move
(see the commit message). `change_plan::change_plan_patches_require_safe_baseline`
was added to `run-all.sh`. Kani is not installed on the Windows host used for
R16 (same limit as before), so the proofs were not run and no before/after
wall-time or memory measurement was taken. The table below is the earlier
`feat/contract-spec-kani` run and is not an R16 measurement. Run
`bash verification/kani/run-all.sh` on Linux/WSL and record the new per-harness
times before claiming a faster proof.

## Tested commit and tree

- Branch: `feat/contract-spec-kani`.
- Base commit: `94eb67ea0d26ba7febb3c2b92d4870bdc04e78d4` (`docs(verification): record Kani harness bounds and results`).
- Tested source: the base commit plus the uncommitted working-tree changes to `crates/iron-money/src/lib.rs`, `crates/iron-money/src/spec.rs`, `crates/hotreload/src/lib.rs`, `crates/hotreload/src/lifecycle.rs` (new), `crates/hotreload/tests/load_generation.rs`, `verification/kani/run-all.sh`, `verification/kani/src/lib.rs`, `verification/kani/src/lifecycle.rs`, `verification/kani/src/money.rs` and `verification/kani/src/state.rs`. Combined SHA-256 of those files at test time: `4db3933415eb7266339eed92b77e1e34365b56f8aa54a7adc41d5d782669c822`. Those changes were not committed when the run was made.
- The `iron-money` allocation/reference paths use a rank scan without a sorted `Vec<usize>`, and `Money::from_decimal` uses a byte scan without `split`. `cargo test -p iron-money` passed (14 unit, 3 contract-mutation and 17 doc tests), and `cargo clippy -p iron-money --all-targets -- -D warnings` passed.
- The new `hotreload::lifecycle` model has 5 unit tests, including an exhaustive reachable-state check on 2027 states. `cargo test -p hotreload-cabi --lib lifecycle::tests` passed, and `cargo test -p hotreload-cabi --test load_generation a_failed_reload_keeps_the_current_generation` passed against a real reloader. `cargo clippy -p hotreload-cabi --lib --tests -- -A unexpected_cfgs -D warnings` passed.

## Environment and command

- Linux guest under QEMU with WHPX: Linux `7.3.9-0-virt` x86_64, 4 vCPUs, 3584 MB guest RAM.
- Kani Rust Verifier `0.69.0` (cargo plugin), CBMC `6.11.0`, `rustc 1.102.0-beta.1 (0330530c0 2026-12-21)`, `cargo 1.102.0-beta.1 (7eba9fe95 2026-12-11)`.
- Command: `bash verification/kani/run-all.sh` (300-second limit per harness by default, terse output, `-Z stubbing`).
- Each harness ran in its own `cargo kani` process with its own log. Total run time was 227 seconds; the run exited with status 0.

## Summary

- Overall: 21 passed, 0 failed and 0 timed out, out of 21 harnesses.
- No harness reached the 300-second limit; the longest took 71 seconds.
- Changes from the earlier red run (recorded for transparency; bounds were reduced, not hidden):
  - `money::allocate_matches_reference_for_small_inputs`: unwind 16 -> 4, total `-1000..=1000` -> `-10..=10`, weights `0..=10` -> `0..=3`; production and reference allocation replaced the symbolic-index sort with a rank scan.
  - `money::from_decimal_round_trips_canonical_text`: unwind 28 -> 8, arbitrary `i64` minor -> `-1000..=1000`, added the `str::trim` identity stub (previously no stubs), `MAX_DECIMAL_PLACES` is 4 (not 3); production parsing replaced `split`/`ends_with` with a byte scan.
  - `state::trigger_matches_the_trace_contract`: unwind 12 -> 8, three events with history limit 2 -> two events with history limit 1; checks the machine state and history records directly instead of cloning `MachineView` values.

## Reload life-cycle model

- Source: `crates/hotreload/src/lifecycle.rs`; documentation and host-code mapping: `HOT_RELOAD.md` section "Reload life-cycle model and proof".
- Finite domain: `GENERATION_SLOTS = 3`, `REQUEST_SLOTS = 2`, versions `0..=MAX_VERSION` with `MAX_VERSION = 4`; one current-generation role, one pending-load slot and one previous-good rollback slot.
- Generation states (6): `Loading`, `Ready`, `Current`, `Draining`, `Unloaded`, `Bad`. `Canary` is not modeled because the current host has no canary routing.
- Events (9): `LoadStart`, `LoadOk`, `LoadFail`, `Swap`, `RequestBegin`, `RequestEnd { slot }`, `Cancel`, `Rollback`, `Unload { generation }`.
- Model invariant (`Lifecycle::invariant`): exactly one `Current` generation; `Loading`/`Ready` is exactly the pending slot; the pending version is newer than the current version; `previous_good` is an older `Draining` generation; every request pin points to a `Current` or `Draining` generation; all versions stay in `0..=4`.
- Safety properties proved over the finite domain:
  - No generation unloads while a request holds it: `Unload` rejects a generation with `pins > 0`, and no transition moves a pinned generation to `Unloaded`.
  - A failed load keeps the current generation: `LoadFail` clears the pending slot and leaves `current`, the current slot and active requests unchanged.
  - A swap is atomic: one `Swap` transition changes the ready pending generation to `Current`, the old current to `Draining`, sets `previous_good`, and leaves every request pin on its generation; a candidate with an older or equal version cannot swap.
  - Every request keeps one generation for its whole life; only `RequestEnd` releases its pin and only `RequestBegin` adds a pin to the current generation.
  - Rollback picks the previous good generation; an older build cannot replace a newer one through `Swap`.
- The exhaustive unit test checks all 2027 reachable states and every event (including out-of-range payloads) against the invariant and per-property assertions. The five Kani harnesses prove the same properties inductively over arbitrary states satisfying the invariant.
- Mapping to host code: `LoadStart`/`LoadOk` and `LoadFail` map to `Reloader::reload_from_outcome` staging and `Generation::adopt_staged` before the state lock; `Swap` maps to the single mutex replacement of `state.current`; `RequestBegin`/`RequestEnd` map to `Reloader::current()` cloning and dropping an `Arc<Generation>` around dispatch; `Draining`/`Unload` map to old `Arc` clones keeping the library loaded until the last drop runs `Generation::drop`; `Cancel` maps to discarding an uncommitted staged candidate. `Rollback` is modeled for a future host API; the current `Reloader` has no rollback method.
- Outside the model: dynamic-loader and staging I/O, hashing, worker panics/unwinding, TLS destructors and thread-local state on Unix, untrusted or malicious worker code, OS file locks, the shutdown-hook timeout/leak path, a stream future outliving the synchronous dispatch call, and process teardown.

## Per-harness results

| Harness | Loop bound | Input domain and assumptions | Result | Time |
|---|---|---|---|---|
| `guard::limit_new_matches_valid_limit` | Automatic (no explicit `#[kani::unwind]`) | `capacity: u32` arbitrary; rate selected from `0.0`, `-1.0`, `NaN`, `+inf`, `1e-10`, `1e-9`, `1.0` by `kind % 7`; checks `Limit::new` against `spec::valid_limit`. No `assume`, no stubs. | PASS | 8s |
| `guard::rate_math_follows_the_bounds` | Automatic | Capacity `1..=5`; rate `0.5`, `1.0` or `2.0`; tokens in half steps up to `2 * capacity`; elapsed in quarter steps `0..=3`; checks refill, allow and retry math. No `assume`, no stubs. | PASS | 4s |
| `i18n::negative_counts_match_their_magnitude` | 8 | All 9 rules; positive count in `1..=1000` via `kani::assume`; compares negative and positive form. Unwind 8 covers the longest form (`memcmp`, 5 bytes). No stubs. | PASS | 1s |
| `i18n::plural_form_matches_the_cldr_reference` | 8 | All 9 rules; count in `-1000..=1000` via `kani::assume`; checks production form against CLDR reference and allowed forms. Unwind 8 covers the longest form and the 6-entry allowed-form scan. No stubs. | PASS | 6s |
| `i18n::selected_form_follows_the_count` | 8 | All 9 rules; `Option<i64>` count arbitrary, with `Some` count assumed in `-1000..=1000`; missing count must select `other`. Unwind 8 covers the longest form (`memcmp`, 5 bytes). No stubs. | PASS | 1s |
| `lifecycle::load_predicates_accept_exact_matches_and_supported_versions` | Automatic | Arbitrary ABI values, protocol versions and status; checks exact ABI match, inclusive protocol range and status zero warm hook. No `assume`, no stubs. | PASS | 1s |
| `lifecycle::reload_decision_swaps_unless_path_and_signature_match` | Automatic | Arbitrary path flag, optional signature and candidate; checks unchanged versus swap decision. No `assume`, no stubs. | PASS | 0s |
| `lifecycle::stream_outcome_classifies_head_and_status` | Automatic | Arbitrary head flag and status; checks done, missing-head and guest-code outcomes. No `assume`, no stubs. | PASS | 0s |
| `lifecycle::sweep_decision_needs_another_pid_and_the_age_threshold` | Automatic | Arbitrary staged name, time, threshold and own PID; checks PID exclusion and age threshold, including the exact threshold. No `assume`, no stubs. | PASS | 1s |
| `lifecycle::reload_lifecycle_invariants_are_inductive` | 8 | Initial state and arbitrary `Lifecycle` satisfying `invariant()` (3 generation slots, 2 request pins, versions `0..=4`); arbitrary event from the 9 variants with payload `0..=3`; checks initial invariant, preservation after one transition, and request-pin lifetime. No stubs. | PASS | 7s |
| `lifecycle::reload_lifecycle_never_unloads_a_held_generation` | 8 | Same invariant state/event domain; valid generation id `0..=2`; checks that an unload for a pinned generation is rejected and that no transition leaves a pinned generation `Unloaded`. No stubs. | PASS | 6s |
| `lifecycle::reload_lifecycle_failed_load_keeps_current_generation` | 8 | Same invariant state/event domain; if `LoadFail` is accepted, checks that `current`, the current slot and active requests are unchanged and the pending slot is cleared. No stubs. | PASS | 3s |
| `lifecycle::reload_lifecycle_swap_is_atomic` | 8 | Same invariant state/event domain; if `Swap` is accepted, checks pending -> `Current`, old current -> `Draining`, `previous_good`, exactly one `Current`, unchanged request pins and increased version; checks an equal-version candidate is rejected. No stubs. | PASS | 3s |
| `lifecycle::reload_lifecycle_requests_keep_their_generation` | 8 | Same invariant state/event domain with an arbitrary event; checks each request slot keeps the same generation across arbitrary transitions and changes only through the matching `RequestEnd` or a `RequestBegin` on the current generation. No stubs. | PASS | 6s |
| `money::allocate_matches_reference_for_small_inputs` | 4 | Four symbolic `u8` values: `total = raw % 21 - 10`, so `-10..=10`; each of the three weights is `raw % 4`, so `0..=3`. Checks length 3, exact sum, reference allocation and USD currency for every nonzero-weight result; checks `ZeroWeight` when all weights are zero. No `assume`, no stubs. | PASS | 71s |
| `money::checked_arithmetic_matches_exact_results` | Automatic | Arbitrary `i64` left and right values; checks add, subtract, negate and USD/EUR currency mismatch. No `assume`, no stubs. | PASS | 1s |
| `money::currency_new_accepts_only_three_uppercase_letters` | 8 | Arbitrary three bytes checked with `from_utf8`, plus arbitrary decimals `u8`; checks `Currency::new` against `spec::valid_currency_code` and `spec::valid_decimals`. No `assume`, no stubs. Unwind 8 covers the three-byte code checks. | PASS | 9s |
| `money::from_decimal_round_trips_canonical_text` | 8 | `raw u16` gives `minor = raw % 2_001 - 1_000`, so `-1_000..=1_000`; `decimals` is an arbitrary `u8` with `kani::assume(decimals <= MAX_DECIMAL_PLACES)` (`MAX_DECIMAL_PLACES` is 4); XTS currency. Writes the canonical decimal text into a 24-byte buffer, proves every byte is ASCII, asserts the text has no first/last ASCII whitespace, then parses with `Money::from_decimal` and checks minor and currency. Stub: `str::trim` -> `canonical_trim` (identity), exact because canonical text has no surrounding whitespace. | PASS | 38s |
| `proofs::normalize_email_is_idempotent` | 13 | 12 symbolic bytes from the 8-symbol representative ASCII alphabet `[b' ', b'\t', b'A', b'a', b'@', b'.', b'0', b'z']` (8^12 possible strings; not all 12-byte strings and no Unicode). Checks normalization is idempotent, equals its trimmed form, and contains no uppercase characters. Stubs: `str::trim` -> `ascii_trim`, `str::to_lowercase` -> `ascii_lowercase` (fixed 12-byte buffer), `char::is_whitespace` -> `ascii_whitespace`, `char::is_uppercase` -> `ascii_uppercase`. Input bytes are ASCII, so the stubs equal std behavior on this domain; `from_utf8_unchecked` is valid for the alphabet. Unwind 13 covers 12 bytes plus the loop exit and 12-byte comparisons. | PASS | 14s |
| `proofs::valid_email_has_no_whitespace_after_normalization` | 13 | Same 12-byte 8-symbol representative ASCII alphabet, with no Unicode inputs. For every input `AuthUser::valid_email` accepts, checks the normalized text contains no whitespace and has length at most 254. Stubs: `str::trim` -> `ascii_trim`, `str::to_lowercase` -> `ascii_lowercase`, `str::contains` -> `ascii_contains`, `str::rsplit_once` -> `ascii_rsplit_once`, `str::starts_with` -> `ascii_starts_with`, `str::ends_with` -> `ascii_ends_with`, `char::is_whitespace` -> `ascii_whitespace`. Byte-wise pattern stubs are exact on ASCII input. Unwind 13 covers 12 bytes plus the loop exit and comparisons. | PASS | 14s |
| `state::trigger_matches_the_trace_contract` | 8 | Two symbolic events from four variants (`Submit`, `Approve`, `Archive`, `Unknown`) on a three-rule machine with a one-entry history limit. Checks `can` leaves state and history (length and last record) unchanged; `trigger` agrees with `can`; history length is at most 1; an accepted event writes one record with the expected `from`, `to`, `event` and next sequence; a refused event returns `NoTransition` and leaves state and history unchanged. No `assume`, no stubs. | PASS | 33s |

## Email harness scope

The two email harnesses are bounded ASCII proofs, not proofs over all inputs or over Unicode:

- They quantify over 12-byte strings built from the 8-symbol alphabet `[b' ', b'\t', b'A', b'a', b'@', b'.', b'0', b'z']`. They do not cover arbitrary 12-byte strings, strings longer than 12 bytes, or non-ASCII/Unicode characters.
- `normalize_email_is_idempotent` checks idempotence, trimmed output and absence of uppercase characters after normalization on that domain.
- `valid_email_has_no_whitespace_after_normalization` checks that inputs accepted as valid by `valid_email` normalize to text with no whitespace and length at most 254 on that domain.
- The std string and character operations used by those paths are replaced by ASCII stubs that are exact on this alphabet. Unicode case folding, Unicode whitespace and other inputs remain std behavior covered by the test suite, not by Kani.

## Stub and assumption summary

- Stubs are used only in the two email harnesses and `money::from_decimal_round_trips_canonical_text`.
- The i18n proofs limit counts to `-1000..=1000`; the allocation proof limits `total` and weights as listed above; the canonical decimal proof limits `minor`, `decimals` and surrounding whitespace; the state proof limits events to two and history to one entry. The reload life-cycle harnesses use the finite model domain above and assume `Lifecycle::invariant()` on the arbitrary before-state; `Lifecycle::new()` is checked to satisfy it, so the property holds for all reachable states. No other harness uses `kani::assume` or stubs.
- No harness is a proof of the whole service. Bounds and assumptions live in the harness source and in the table above.
