# Kani harness results

## Tested commit

- Commit: `d837cee55aba0fa88eff1af16b9417053b257517` (`fix(kani): bound string checks and limit each harness run`).
- Harness source and `run-all.sh` match that commit. This results file is added in the following docs commit.

## Environment and command

- Linux guest under QEMU with WHPX: Linux `7.3.9-0-virt` x86_64, 4 vCPUs, 3584 MB guest RAM.
- Kani Rust Verifier `0.69.0` (cargo plugin), `rustc 1.102.0-beta.1 (0330530c0 2026-12-21)`, `cargo 1.102.0-beta.1 (7eba9fe95 2026-12-11)`.
- Command: `bash verification/kani/run-all.sh` (300-second limit per harness, terse output, `-Z stubbing`).
- The runner gave each harness its own `cargo kani` process and log. Total run time was 300 seconds.

## Summary

- Overall: the Kani run is red. 13 passed, 3 failed and 0 timed out, out of 16 harnesses.
- Every failure was `CBMC appears to have run out of memory` in the 3584 MB guest: `money::allocate_matches_reference_for_small_inputs`, `money::from_decimal_round_trips_canonical_text` and `state::trigger_matches_the_trace_contract`.
- A separate 7168 MB guest retry of `money::allocate_matches_reference_for_small_inputs` also ran out of memory (136 seconds). The other harnesses were not changed.

## Per-harness results

| Harness | Loop bound | Input domain and assumptions | Result | Time |
|---|---|---|---|---|
| `guard::limit_new_matches_valid_limit` | Automatic (no explicit `#[kani::unwind]`) | `capacity: u32` arbitrary; rate selected from `0.0`, `-1.0`, `NaN`, `+inf`, `1e-10`, `1e-9`, `1.0` by `kind % 7`; checks `Limit::new` against `spec::valid_limit`. No `assume`. | PASS | 8s |
| `guard::rate_math_follows_the_bounds` | Automatic | Capacity `1..=5`; rate `0.5`, `1.0` or `2.0`; tokens in half steps up to `2 * capacity`; elapsed in quarter steps `0..=3`; checks refill, allow and retry math. No `assume`. | PASS | 4s |
| `i18n::negative_counts_match_their_magnitude` | 8 | All 9 rules; positive count in `1..=1000` via `kani::assume`; compares negative and positive form. Unwind 8 covers the longest form (`memcmp`, 5 bytes). | PASS | 1s |
| `i18n::plural_form_matches_the_cldr_reference` | 8 | All 9 rules; count in `-1000..=1000` via `kani::assume`; checks production form against CLDR reference and allowed forms. Unwind 8 covers the longest form and the 6-entry allowed-form scan. | PASS | 6s |
| `i18n::selected_form_follows_the_count` | 8 | All 9 rules; `Option<i64>` count arbitrary, with `Some` count assumed in `-1000..=1000`; missing count must select `other`. Unwind 8 covers the longest form (`memcmp`, 5 bytes). | PASS | 1s |
| `lifecycle::load_predicates_accept_exact_matches_and_supported_versions` | Automatic | Arbitrary ABI values, protocol versions and status; checks exact ABI match, inclusive protocol range and status zero warm hook. No `assume`. | PASS | 1s |
| `lifecycle::reload_decision_swaps_unless_path_and_signature_match` | Automatic | Arbitrary path flag, optional signature and candidate; checks unchanged versus swap decision. No `assume`. | PASS | 0s |
| `lifecycle::stream_outcome_classifies_head_and_status` | Automatic | Arbitrary head flag and status; checks done, missing-head and guest-code outcomes. No `assume`. | PASS | 0s |
| `lifecycle::sweep_decision_needs_another_pid_and_the_age_threshold` | Automatic | Arbitrary staged name, time, threshold and own PID; checks PID exclusion and age threshold, including the exact threshold. No `assume`. | PASS | 1s |
| `money::allocate_matches_reference_for_small_inputs` | 16 | `total` in `-1000..=1000`, three weights each in `0..=10` via `kani::assume`; checks exact sum, reference allocation and USD currency. No stubs. | FAIL (CBMC out of memory) | 46s |
| `money::checked_arithmetic_matches_exact_results` | Automatic | Arbitrary `i64` left and right values; checks add, subtract, negate and USD/EUR currency mismatch. No `assume`. | PASS | 2s |
| `money::currency_new_accepts_only_three_uppercase_letters` | 8 | Arbitrary three bytes checked with `from_utf8`, plus arbitrary decimals `u8`; checks `Currency::new` against `spec::valid_currency_code` and `spec::valid_decimals`. No `assume`. Unwind 8 covers the three-byte code checks. | PASS | 8s |
| `money::from_decimal_round_trips_canonical_text` | 28 | Arbitrary `i64` minor value; `decimals` assumed `<= MAX_DECIMAL_PLACES` (3); XTS currency; writes the canonical decimal text into a 24-byte buffer, validates UTF-8, parses with `Money::from_decimal` and checks minor and currency. No stubs. | FAIL (CBMC out of memory) | 69s |
| `proofs::normalize_email_is_idempotent` | 13 | 12 symbolic bytes from the representative ASCII alphabet `[b' ', b'\t', b'A', b'a', b'@', b'.', b'0', b'z']`; only ASCII input is covered. Stubs: `str::trim` -> `ascii_trim`, `str::to_lowercase` -> `ascii_lowercase` (fixed 12-byte buffer), `char::is_whitespace` -> `ascii_whitespace`, `char::is_uppercase` -> `ascii_uppercase`. Assumes ASCII so the stubs equal std behavior on this domain; `from_utf8_unchecked` is valid for the ASCII alphabet. Unwind 13 covers 12 bytes plus the exit and 12-byte comparisons. | PASS | 14s |
| `proofs::valid_email_has_no_whitespace_after_normalization` | 13 | Same 12-byte representative ASCII alphabet and ASCII input assumption. Stubs: `str::trim` -> `ascii_trim`, `str::to_lowercase` -> `ascii_lowercase`, `str::contains` -> `ascii_contains`, `str::rsplit_once` -> `ascii_rsplit_once`, `str::starts_with` -> `ascii_starts_with`, `str::ends_with` -> `ascii_ends_with`, `char::is_whitespace` -> `ascii_whitespace`. Byte-wise pattern stubs are exact on ASCII input. Unwind 13 covers 12 bytes plus the exit and comparisons. | PASS | 15s |
| `state::trigger_matches_the_trace_contract` | 12 | Three symbolic events from four event variants, state machine with history limit 2; checks `can` does not mutate, history bounds, chain order, sequences and accepted/refused transitions. No `assume`. | FAIL (CBMC out of memory) | 124s |

## Stub and assumption summary

- No stubs are used outside the two email harnesses.
- The email proofs are bounded to 12-byte inputs built from an 8-symbol representative ASCII alphabet, not all possible 12-byte strings. Their stubs replace Unicode/std behavior with exact ASCII equivalents for trim, case folding, character classes and byte pattern search; Unicode behavior is left to the standard library and is outside these proofs.
- The i18n proofs limit counts to `-1000..=1000`; the money allocation proof limits total and weights; the money canonical decimal proof limits `decimals` to `0..=MAX_DECIMAL_PLACES`.
- No harness is a proof of the whole service. Bounds and assumptions live in the harness source and in the table above.
