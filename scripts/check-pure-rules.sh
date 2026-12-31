#!/usr/bin/env bash
# Verify that the pure rules crate has no dependencies and no allocator, std or
# I/O in its non-test source. Run from the repository root.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
crate="$root/crates/iron-rules"

status=0
if awk '
  /^\[dependencies\]/ { in_dep = 1; next }
  /^\[/ { in_dep = 0 }
  in_dep && /^[[:space:]]*[^#[:space:]]/ { print "forbidden dependency: " $0; bad = 1 }
  END { exit bad ? 1 : 0 }
' "$crate/Cargo.toml"; then
  :
else
  status=1
fi

for file in "$crate"/src/*.rs; do
  if awk '
    /^#\[cfg\(test\)\]/ { exit }
    /std::|alloc::|extern crate (std|alloc)|use std|use alloc|std::io|std::fs|std::net|std::time/ {
      print FILENAME ":" NR ": forbidden pure-source token: " $0
      bad = 1
    }
    END { exit bad ? 1 : 0 }
  ' "$file"; then
    :
  else
    status=1
  fi
done

if [ "$status" -ne 0 ]; then
  echo "check-pure-rules: FAILED" >&2
  exit 1
fi
echo "check-pure-rules: ok (no dependencies; no allocator, std or I/O in non-test source)"
