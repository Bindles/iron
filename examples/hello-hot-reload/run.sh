#!/usr/bin/env bash
# Build the iron CLI if needed and start the hot reload example.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
cd "$root"
cargo build --quiet -p iron-cli

iron="$CARGO_TARGET_DIR/debug/iron"
if [ ! -x "$iron" ] && [ -x "$CARGO_TARGET_DIR/debug/iron.exe" ]; then
  iron="$CARGO_TARGET_DIR/debug/iron.exe"
fi
if [ ! -x "$iron" ]; then
  echo "iron binary not found under $CARGO_TARGET_DIR/debug" >&2
  exit 1
fi

cd "$here"
if [ -z "${PORT:-}" ] || [ "${PORT}" = "0" ]; then
  export PORT=3000
fi
exec "$iron" dev --refresh
