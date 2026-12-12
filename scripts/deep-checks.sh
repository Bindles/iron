#!/usr/bin/env bash
# Run the bounded Phase 3 checks that are available on this host.
#
# The script does not install tools. A missing Miri, Kani or cargo-fuzz is
# reported as a skip, not hidden as a pass. A tool that is present and fails
# makes the script fail.
#
# Usage:
#   ./scripts/deep-checks.sh [--miri] [--kani] [--fuzz] [--all]
#
# Environment:
#   FUZZ_SECONDS  seconds per fuzz target (default 60)
#   FUZZ_RSS_MB   libFuzzer RSS limit (default 2048)

set -u

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

run_miri=0
run_kani=0
run_fuzz=0
if [ "$#" -eq 0 ]; then
  run_miri=1
  run_kani=1
  run_fuzz=1
fi

for arg in "$@"; do
  case "$arg" in
    --miri) run_miri=1 ;;
    --kani) run_kani=1 ;;
    --fuzz) run_fuzz=1 ;;
    --all) run_miri=1; run_kani=1; run_fuzz=1 ;;
    -h|--help)
      sed -n '1,20p' "$0"
      exit 0
      ;;
    *)
      echo "deep-checks: unknown argument $arg" >&2
      exit 2
      ;;
  esac
done

failures=0
skips=0

note() {
  printf '%s\n' "$*"
}

skip() {
  skips=$((skips + 1))
  note "SKIP: $*"
}

fail() {
  failures=$((failures + 1))
  note "FAIL: $*"
}

if [ "$run_miri" -eq 1 ]; then
  if cargo +nightly miri --version >/dev/null 2>&1; then
    note "== Miri: hotreload protocol tests =="
    if ! MIRIFLAGS="-Zmiri-disable-isolation" \
      cargo +nightly miri test -p hotreload-cabi --lib protocol::tests
    then
      fail "Miri"
    fi
  else
    skip "Miri is not installed for the nightly toolchain (rustup component add miri)"
  fi
fi

if [ "$run_kani" -eq 1 ]; then
  if cargo kani --version >/dev/null 2>&1; then
    note "== Kani: verification/kani =="
    if ! cargo kani --manifest-path verification/kani/Cargo.toml; then
      fail "Kani"
    fi
  else
    skip "Kani is not installed (cargo install --locked kani-verifier && cargo kani setup)"
  fi
fi

if [ "$run_fuzz" -eq 1 ]; then
  if cargo fuzz --version >/dev/null 2>&1 && cargo +nightly --version >/dev/null 2>&1; then
    seconds="${FUZZ_SECONDS:-60}"
    rss="${FUZZ_RSS_MB:-2048}"
    note "== Fuzz: hotreload_protocol (${seconds}s) =="
    if ! (cd fuzz && cargo +nightly fuzz run hotreload_protocol -- \
      -max_total_time="$seconds" -rss_limit_mb="$rss" -timeout=10); then
      fail "fuzz hotreload_protocol"
    fi
    note "== Fuzz: auth_parsers (${seconds}s) =="
    if ! (cd fuzz && cargo +nightly fuzz run auth_parsers --features auth -- \
      -max_total_time="$seconds" -rss_limit_mb="$rss" -timeout=10); then
      fail "fuzz auth_parsers"
    fi
  else
    skip "cargo-fuzz or a nightly toolchain is not installed"
  fi
fi

note ""
if [ "$failures" -ne 0 ]; then
  note "deep-checks: $failures check(s) failed; $skips skipped"
  exit 1
fi
note "deep-checks: no failures; $skips check(s) skipped"
