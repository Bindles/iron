#!/bin/sh
# Run the AnTT experiment on Linux or WSL.  POSIX sh: Alpine's busybox sh can
# run it too (the QEMU Linux run used that).
#
# Required environment:
#   ANTT_BIN  path to the antt checker (default: antt)
#   ANTT_LIB  path to AnTT's lib/ folder (default: ./lib beside this script,
#             if present)
# Optional:
#   ANTT_OUT_DIR  directory for check logs and JSON reports
#   ANTT_NO_MEASURE=1  skip the /proc peak-RSS sampler

set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
antt_bin=${ANTT_BIN:-antt}
antt_lib=${ANTT_LIB:-}

if [ -z "$antt_lib" ]; then
  if [ -d "$here/lib" ]; then
    antt_lib="$here/lib"
  else
    echo "set ANTT_LIB to the AnTT lib/ folder (or place it at $here/lib)" >&2
    exit 2
  fi
fi

if [ ! -d "$antt_lib" ]; then
  echo "ANTT_LIB is not a directory: $antt_lib" >&2
  exit 2
fi

work=${TMPDIR:-/tmp}/iron-antt-run.$$
trap 'rm -rf "$work"' EXIT HUP INT TERM
mkdir -p "$work/src"
cp "$here/src/"*.antt "$work/src/"

# The committed antt-project.json mounts ./lib for convenience; here we point
# the std mount at the supplied AnTT library folder.
cat > "$work/antt-project.json" <<EOF
{"name": "iron-antt-experiment", "mounts": {"std": "$antt_lib"}, "native-extensions": ["nat"]}
EOF

if [ -n "${ANTT_OUT_DIR:-}" ]; then
  mkdir -p "$ANTT_OUT_DIR"
fi

cd "$work"

echo "antt_bin=$antt_bin"
echo "antt_lib=$antt_lib"
"$antt_bin" --version 2>&1 || true

# Milliseconds since boot, from /proc/uptime (10 ms resolution); falls back
# to whole seconds when /proc/uptime or awk is unavailable.
now_ms() {
  if command -v awk >/dev/null 2>&1 && [ -r /proc/uptime ]; then
    awk '{ printf "%d\n", $1 * 1000 }' /proc/uptime
  else
    echo $(( $(date +%s) * 1000 ))
  fi
}

# Run a command, print its output, and record wall time and sampled peak RSS
# from /proc/<pid>/status (VmHWM, KiB).  The sampler is approximate: it polls
# until the process exits.
run_measured() {
  label=$1
  shift
  out=$1
  shift
  start_ms=$(now_ms 2>/dev/null || echo 0)
  if [ "${ANTT_NO_MEASURE:-0}" = "1" ]; then
    set +e
    "$@" > "$out" 2>&1
    status=$?
    set -e
    peak=0
  else
    "$@" > "$out" 2>&1 &
    pid=$!
    peak=0
    while kill -0 "$pid" 2>/dev/null; do
      hwm=$(sed -n 's/^VmHWM:[[:space:]]*\([0-9]*\).*/\1/p' "/proc/$pid/status" 2>/dev/null || true)
      if [ -n "$hwm" ] && [ "$hwm" -gt "$peak" ] 2>/dev/null; then
        peak=$hwm
      fi
      sleep 0.02 2>/dev/null || sleep 1
    done
    set +e
    wait "$pid"
    status=$?
    set -e
  fi
  end_ms=$(now_ms 2>/dev/null || echo 0)
  elapsed_ms=$(( end_ms - start_ms ))
  if [ "$elapsed_ms" -lt 0 ] 2>/dev/null; then
    elapsed_ms=0
  fi
  cat "$out"
  echo "MEASURE $label status=$status wall_ms=$elapsed_ms peak_rss_kib=$peak"
  LAST_STATUS=$status
  LAST_WALL_MS=$elapsed_ms
  LAST_PEAK_KIB=$peak
}

# Cold check: --no-cache skips reading and writing the on-disk cache.
run_measured "cold-check" "$work/cold-check.log" "$antt_bin" check --no-cache src
cold_status=$LAST_STATUS
cold_wall=$LAST_WALL_MS
cold_peak=$LAST_PEAK_KIB
if [ -n "${ANTT_OUT_DIR:-}" ]; then
  cp "$work/cold-check.log" "$ANTT_OUT_DIR/cold-check.log"
fi

if [ "$cold_status" -ne 0 ]; then
  echo "cold check failed with status $cold_status" >&2
  exit "$cold_status"
fi

# Second full check with the cache enabled: this writes the cache.
run_measured "cache-write-check" "$work/cache-write-check.log" "$antt_bin" check src
cache_write_status=$LAST_STATUS
cache_write_wall=$LAST_WALL_MS
cache_write_peak=$LAST_PEAK_KIB

# Third check: should hit the cache written above.
run_measured "cached-check" "$work/cached-check.log" "$antt_bin" check src
cached_status=$LAST_STATUS
cached_wall=$LAST_WALL_MS
cached_peak=$LAST_PEAK_KIB

# Per-declaration kernel steps for each file.
for file in ChangePlan MoneyAllocation; do
  run_measured "report-$file" "$work/report-$file.json" "$antt_bin" report "src/$file.antt"
  report_status=$LAST_STATUS
  report_wall=$LAST_WALL_MS
  report_peak=$LAST_PEAK_KIB
  if [ -n "${ANTT_OUT_DIR:-}" ]; then
    cp "$work/report-$file.json" "$ANTT_OUT_DIR/report-$file.json"
  fi
  if [ "$report_status" -ne 0 ]; then
    echo "report for $file failed with status $report_status" >&2
    exit "$report_status"
  fi
done

echo "SUMMARY cold_check_status=$cold_status cold_wall_ms=$cold_wall cold_peak_rss_kib=$cold_peak"
echo "SUMMARY cache_write_check_status=$cache_write_status cache_write_wall_ms=$cache_write_wall cache_write_peak_rss_kib=$cache_write_peak"
echo "SUMMARY cached_check_status=$cached_status cached_wall_ms=$cached_wall cached_peak_rss_kib=$cached_peak"
