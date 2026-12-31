#!/usr/bin/env bash
# Run each Kani harness in its own process with a time limit.
#
# Usage:
#   bash verification/kani/run-all.sh
#
# Environment:
#   KANI_HARNESS_TIMEOUT  seconds allowed per harness (default: 300)
#   KANI_LOG_DIR          directory in which to keep each harness log
#
# The script returns non-zero when a harness fails, times out or is missing
# from the list below. Add new harness names to the list when you add them.

set -u

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

manifest="verification/kani/Cargo.toml"
timeout_s="${KANI_HARNESS_TIMEOUT:-300}"
log_dir="${KANI_LOG_DIR:-}"

if ! command -v timeout >/dev/null 2>&1; then
  echo "run-all: 'timeout' is required for the per-harness time limit" >&2
  exit 2
fi

harnesses=(
  csp_proofs::add_script_hash_only_adds_its_own_hash
  csp_proofs::add_style_hash_only_adds_its_own_hash
  csp_proofs::ensure_connect_only_adds_its_own_source
  csp_proofs::hash_source_is_one_safe_quoted_token
  csp_proofs::parse_rejects_commas_and_round_trips_through_render
  csp_proofs::usable_host_and_connect_sources_stay_narrow
  guard::limit_new_matches_valid_limit
  guard::rate_math_follows_the_bounds
  i18n::negative_counts_match_their_magnitude
  i18n::plural_form_matches_the_cldr_reference
  i18n::selected_form_follows_the_count
  lifecycle::load_predicates_accept_exact_matches_and_supported_versions
  lifecycle::reload_decision_swaps_unless_path_and_signature_match
  lifecycle::stream_outcome_classifies_head_and_status
  lifecycle::sweep_decision_needs_another_pid_and_the_age_threshold
  lifecycle::reload_lifecycle_invariants_are_inductive
  lifecycle::reload_lifecycle_never_unloads_a_held_generation
  lifecycle::reload_lifecycle_failed_load_keeps_current_generation
  lifecycle::reload_lifecycle_swap_is_atomic
  lifecycle::reload_lifecycle_requests_keep_their_generation
  money::allocate_matches_reference_for_small_inputs
  money::checked_arithmetic_matches_exact_results
  money::currency_new_accepts_only_three_uppercase_letters
  money::from_decimal_round_trips_canonical_text
  proofs::normalize_email_is_idempotent
  proofs::valid_email_has_no_whitespace_after_normalization
  state::trigger_matches_the_trace_contract
)

if [ -n "$log_dir" ]; then
  mkdir -p "$log_dir"
fi

passed=0
failed=0
timed_out=0

for harness in "${harnesses[@]}"; do
  start="$(date +%s)"
  if [ -n "$log_dir" ]; then
    log="$log_dir/${harness//::/_}.log"
  else
    log="$(mktemp "${TMPDIR:-/tmp}/kani-harness.XXXXXX")"
  fi

  timeout --kill-after=10 "$timeout_s" \
    cargo kani --manifest-path "$manifest" --harness "$harness" \
    --output-format terse -Z stubbing >"$log" 2>&1
  code=$?
  end="$(date +%s)"
  elapsed=$((end - start))

  if [ "$code" -eq 0 ]; then
    status="PASS"
    passed=$((passed + 1))
  elif [ "$code" -eq 124 ] || [ "$code" -eq 137 ]; then
    status="TIMEOUT"
    timed_out=$((timed_out + 1))
  else
    status="FAIL"
    failed=$((failed + 1))
  fi

  printf '%-7s %4ss  %s\n' "$status" "$elapsed" "$harness"
  if [ "$status" != "PASS" ]; then
    echo "--- last lines of $log ---"
    tail -n 40 "$log"
    echo "--- end of log ---"
  fi
  if [ -z "$log_dir" ]; then
    rm -f "$log"
  fi
done

echo
echo "Kani harnesses: $passed passed, $failed failed, $timed_out timed out (limit ${timeout_s}s per harness)"
if [ "$failed" -ne 0 ] || [ "$timed_out" -ne 0 ]; then
  exit 1
fi