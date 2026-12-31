#!/usr/bin/env bash
# Build the in-repo workers and run the shared hotreload kit on all six targets.
# Usage: bash scripts/hot-reload-kit.sh
set -u

cd "$(dirname "$0")/.." || exit 2
ROOT="$PWD"
NATIVE_ROOT="$(pwd -W 2>/dev/null || pwd)"
OUT="$ROOT/target/hotreload-kit"
mkdir -p "$OUT"
failures=0

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) DLL="dll";;
  Darwin*) DLL="dylib";;
  *) DLL="so";;
esac

echo "== building hotreload-kit =="
cargo build -q -p hotreload-cli --bin hotreload-kit || exit 2
KIT="$NATIVE_ROOT/target/debug/hotreload-kit"
if [ -f "$KIT.exe" ]; then KIT="$KIT.exe"; fi

echo "== building Rust fixture workers =="
cargo build -q -p hotreload-demo-guest -p hotreload-iron-guest -p iron-ruby-live -p hotreload-hyper-guest || exit 2
cargo build -q --manifest-path examples/hot-reload/laravel-guest/Cargo.toml --target-dir target/laravel-guest || exit 2

echo "== building C fixture worker =="
CC_BIN="${CC:-}"
if [ -z "$CC_BIN" ]; then
  for candidate in cc gcc clang; do
    if command -v "$candidate" >/dev/null 2>&1; then CC_BIN="$candidate"; break; fi
  done
fi
if [ -z "$CC_BIN" ]; then
  echo "no C compiler found (set CC); C target skipped"
else
  "$CC_BIN" -shared -O2 -I"$ROOT/crates/hotreload/include" -o "$OUT/c_worker.$DLL" "$ROOT/crates/hotreload/tests/fixtures/c_worker.c" || exit 2
fi

run_target() {
  label="$1"; shift
  echo
  echo "== $label =="
  MSYS2_ARG_CONV_EXCL='*' "$KIT" "$@" --label "$label"
  status=$?
  if [ "$status" -ne 0 ]; then
    echo "target $label failed with exit $status"
    failures=$((failures + 1))
  fi
}

if [ -n "$CC_BIN" ]; then
  run_target "C" "$NATIVE_ROOT/target/hotreload-kit/c_worker.$DLL" --probe / --expect-body hello --echo
fi
run_target "Axum" "$NATIVE_ROOT/target/debug/hotreload_demo_guest.$DLL" --probe /health --expect-body "guest is alive"
run_target "iron" "$NATIVE_ROOT/target/debug/hotreload_iron_guest.$DLL" --probe /health --expect-body "iron guest is alive" --max-mib 128
run_target "Tower/Hyper" "$NATIVE_ROOT/target/debug/hotreload_hyper_guest.$DLL" --probe /health --expect-body "hyper tower guest is alive"
run_target "Ruby" "$NATIVE_ROOT/target/debug/iron_ruby_live.$DLL" --probe "/total?nums=%5B1%2C2%2C3%5D" --expect-body '{"result":6,"revision":"8a734207db64"}'
run_target "Laravel" "$NATIVE_ROOT/target/laravel-guest/debug/hotreload_laravel_guest.$DLL" --probe /health --expect-body "laravel guest is alive" --max-mib 512

echo
if [ "$failures" -eq 0 ]; then
  echo "hotreload-kit: all targets passed"
  exit 0
fi
echo "hotreload-kit: $failures target(s) failed"
exit 1
