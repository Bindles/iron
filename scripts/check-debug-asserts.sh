#!/usr/bin/env bash
# Check every debug_assert! site against the reviewed allowlist.
#
# A new debug-only check must be reviewed and added to
# verification/debug-asserts-allowlist.txt with a reason. A stale allowlist
# entry also fails, so removing a debug_assert! updates the list.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

allowlist="verification/debug-asserts-allowlist.txt"
pattern='debug_assert(_eq|_ne)?!'

list_actual() {
  for dir in crates examples fuzz verification benchmarks tools; do
    [ -d "$dir" ] || continue
    grep -rlE "$pattern" "$dir" --include='*.rs' \
      --exclude-dir=target --exclude-dir=node_modules --exclude-dir=vendor 2>/dev/null || true
  done | sort -u | while IFS= read -r file; do
    count="$(grep -oE "$pattern" "$file" | wc -l | tr -d ' ')"
    printf '%s\t%s\n' "$file" "$count"
  done
}

actual="$(list_actual)"
expected="$(tr -d '\r' < "$allowlist" | grep -v '^[[:space:]]*#' | grep -v '^[[:space:]]*$' | awk -F'\t' '{print $1 "\t" $2}' | sort)"

if [ "$actual" != "$expected" ]; then
  {
    echo "debug-assert audit FAILED: debug_assert! sites do not match $allowlist"
    echo "Expected (path<TAB>count):"
    printf '%s\n' "$expected" | sed 's/^/  - /'
    echo "Actual (path<TAB>count):"
    printf '%s\n' "$actual" | sed 's/^/  + /'
  } >&2
  exit 1
fi

files="$(printf '%s\n' "$actual" | grep -c . || true)"
sites="$(printf '%s\n' "$actual" | awk -F'\t' '{total += $2} END {print total + 0}')"
echo "debug-assert audit passed: $sites site(s) in $files file(s) match the allowlist"
