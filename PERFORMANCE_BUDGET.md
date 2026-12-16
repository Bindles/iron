# Performance budget

The budget is a regression guard, not a capacity claim. It runs on the CI host
and on a developer machine, and it compares one build with the next on the same
host. The numbers are machine-dependent.

## What is measured

| Check | Source | Budget | Why |
|---|---|---:|---|
| Routed `GET /`, prebuilt router | `cargo bench -p iron-framework --bench request` | 5,000 ns/op | The final recorded run is 3.19 µs, down from 3.34 µs. The target in `RESEARCH_2027.md` is 2.5 µs. |
| Iron overhead over bare axum | same bench | 3,500 ns/op | The final recorded run is 2.04 µs, down from 2.23 µs. The target is 1.5 µs. |
| Routed allocations | `cargo bench -p iron-framework --bench alloc` | 24 allocs/op | The final recorded run is 20.00, down from 26.02. The target is 20. |
| Routed allocation bytes | same bench | 7,200 bytes/op | The final recorded run is 6,559, down from 6,890. The target is 5,500. |
| `current_user` p50 | `cargo bench -p iron-auth-core --bench auth` | 10 µs | Seven-round median is 0.61 µs (0.73 before the request-path change). |
| API-token auth p50 | same bench | 20 µs | Seven-round median is 1.35 µs (1.53 before). |
| Load p50, logging off | `cargo bench -p iron-framework --bench load` | 500 µs | The final fixed-rate run is 99.0 µs on the Windows reference host. The 2027 target is 80 µs. |
| Load p99, logging off | same bench | 2,000 µs | The final fixed-rate run is 194.9 µs. |
| Load working set | same bench | 64 MiB | The final fixed-rate run is 7.9 MiB; the 2027 target is 10 MiB. |
| Load errors | same bench | 0 | A connection or response error fails the load run. |
| Reload detect save | `bun benchmarks/reload/measure.mjs` | 40 ms | Reference-app median 14.0 ms at `a9e9a51` (seven trials, clean tree). |
| Reload rebuild | same harness | 200 ms | Reference-app median 2,031.9 ms; the debug cargo rebuild is over budget. |
| Reload swap, warm, first request | same harness | 10 ms | Reference-app median 240.3 ms; supervised child restart, over budget. |
| Reload paint | same harness | 20 ms | Reference-app median 36.0 ms; over budget. |

The allocation bench counts allocator calls and requested bytes for one
operation. It is more stable than time and catches an allocation regression even
when the clock moves a little. The load budget runs the production hyper-util
accept loop at a fixed rate with the system allocator.

The current published numbers and the Phase 0 A/B are in
[`benchmarks/README.md`](benchmarks/README.md). The allocator decision is to
keep the system allocator. A fresh run measured system at 99.0 µs p50 and
194.9 µs p99 with 7.9 MiB, against mimalloc at 97.6 µs p50 and 191.4 µs p99
with 9.1 MiB. The small latency gain is within run variation; the 15% RSS cost
is not. jemalloc did not link on Windows. The production accept loop stays; its
cost was within run variation and it supplies the connection limits.

## Run it

```bash
node scripts/perf-budget.mjs
```

A full run compiles the release benchmarks, runs the auth bench and runs the
fixed-rate load test. It takes a few minutes. A smoke run proves the parser and
the benches execute; it does not enforce the budget:

```bash
node scripts/perf-budget.mjs --smoke
```

The smoke run is informational because its sample is too small. Pass
`--enforce-smoke` only when testing the gate itself.

The script can also read saved bench output. Add `--skip-auth` and
`--skip-load` when the saved files only cover the request and allocation
benches:

```bash
cargo bench -p iron-framework --bench request > request.txt
cargo bench -p iron-framework --bench alloc > alloc.txt
node scripts/perf-budget.mjs --request-file request.txt --alloc-file alloc.txt \
  --skip-auth --skip-load
```

`--json PATH` writes the measured values, budgets and pass/fail result as JSON.
CI uploads that file with the bench artifacts.

CI uses the absolute ceilings above. For the research brief's >5% regression
rule, run on the same host as a recorded result:

```bash
node scripts/perf-budget.mjs \
  --baseline benchmarks/baseline/2026-12-12-windows.json
```

`--max-regression N` changes the tolerance. The script warns when the baseline
host does not match. The reference file was recorded on Windows; do not use it
as a Linux CI baseline.

## Fixed-rate load

The load benchmark also supports a fixed aggregate rate, an accept-loop choice
and JSON output:

```bash
cargo bench -p iron-framework --bench load -- --accept iron --smoke --rate 200 --json load.json
```

`--accept axum` selects the `axum::serve` baseline. `--accept iron` selects the
production `iron::server` hyper-util loop, which the budget uses. `--rate N`
schedules the whole load at N requests per second. Workers share a start instant
and a request index; each request sleeps until it is due. This is an open-loop
test: a slow server produces errors and missed deadlines instead of slowing the
offered rate. Without `--rate`, the benchmark runs each connection as fast as it
can, as before.

The JSON contains requests, errors, throughput, p50, p99, mean, max, CPU time,
working set and peak for the three logging phases. The reproducible A/B harness
is:

```bash
node scripts/bench-harness.mjs --allow-unavailable
```

It builds the system, jemalloc and mimalloc variants and compares them on the
same fixed-rate workload. On Windows, `--allow-unavailable` records that
jemalloc cannot link instead of stopping the other runs.

## Reload bar (`examples/reference`)

H-01/H-02 measure the four stages of the 270 ms split through the real
`iron dev --refresh` loop on the reference app. This is the supervised
process-restart path (cargo rebuild, new child process, proxy port switch), not
the in-process `cdylib` generation swap in `crates/hotreload`.

Measured on **2026-12-16** at commit `a9e9a51` (clean tree, branch
`hot-reload/behold`) on the Windows reference host: Windows 11 Home 10.0.26300,
Intel Core i5-11400 @ 2.60 GHz (12 logical cores), 15.7 GiB; rustc/cargo
1.100.1, Bun 1.4.2, Playwright 1.55.0 headless Chromium. Seven trials:

| Stage | Budget | Median | Within budget |
|---|---:|---:|---|
| Detect the save | 40 ms | **14.0 ms** | yes |
| Rebuild | 200 ms | 2,031.9 ms | no |
| Swap, warm, first request | 10 ms | 240.3 ms | no |
| Paint the change | 20 ms | 36.0 ms | no |
| **Total** | **270 ms** | **2,327.1 ms** | no |

Safety checks in the same run: 493 old-generation HTTP 200 responses through a
build with 0 failures; a failed build kept the old generation at HTTP 200 with
the compiler error in `/__hotreload/status` and an unchanged generation counter.
Raw trials, machine data and the method are in
[`benchmarks/reload/results/a9e9a51.json`](benchmarks/reload/results/a9e9a51.json),
[`benchmarks/reload/README.md`](benchmarks/reload/README.md) and
[`SUBDOCTRINE.md`](SUBDOCTRINE.md).

The previous baseline at `9f6ef8f` was 22.0 / 2,528.7 / 333.9 / 51.0 ms
(total 2,927.3 ms). A same-session control at the branch point `d6871ab`
before these changes measured 14.0 / 3,495.0 / 383.3 / 30.0 ms (total
3,957.4 ms), in
[`benchmarks/reload/results/d6871ab.json`](benchmarks/reload/results/d6871ab.json).
This pass adds three changes to `iron dev`:

- **Rebuild** uses `cargo rustc --bin <package> -- -C linker=<rust-lld path>`
  for the app binary only, so Cargo dependency fingerprints stay shared with
  plain `cargo build` and `cargo test`. `IRON_DEV_NO_FAST_LINKER=1` keeps the
  system linker.
- **Swap** probes the new child with a 5 ms connect timeout instead of 100 ms
  (Windows makes a failed connect wait for the full timeout); this removes up
  to ~100 ms of detection lag. About 230-250 ms remains as the Windows
  first-execution scan of each freshly linked exe: measured independent of path
  and exe size, while the child itself answers in 25-55 ms once cached.
  `IRON_DEV_TIMING=1` prints the reserve/spawn/probe/ready/stop-old breakdown.
- **Paint** sets `TCP_NODELAY` on proxy and upstream connections and reloads
  before overlay cleanup. The probe still waits two animation frames, a
  17-33 ms floor at 60 Hz.

Only detect meets its budget on this supervised process-restart path. The
in-process `cdylib` swap is a different path measured in `HOT_RELOAD.md`.

Run it from the repository root on a clean tree:

```bash
bun benchmarks/reload/measure.mjs --playwright-dir /path/to/gate-tools \
  --out benchmarks/reload/results/$(git rev-parse --short HEAD).json
```

The harness is a baseline, not a CI gate yet.

## Override

A reviewed regression can be accepted for one CI run with a reason:

```bash
node scripts/perf-budget.mjs --override "temporary allocator experiment"
```

`PERF_BUDGET_OVERRIDE` does the same in CI. The reason is written to the console
and to the JSON. Do not make the override permanent; change the budget in a
reviewed commit if the new cost is deliberate.

## Not covered yet

This pass covers the request, allocation, auth and fixed-rate load paths. It
does not yet put a ceiling on binary size, cold start, or a DB-backed fixture
app. The reload bar is recorded as a baseline in `benchmarks/reload/README.md`,
but no gate enforces it yet; the `hot-paths` CI job still records swap timings.

## Limits

- The CI job runs on Linux. The local reference values above are from Windows;
  use the Linux job for the shared budget.
- The request and allocation benches run in one process. They measure the
  framework path, not a database or a network round trip.
- The load benchmark's client and server share one host, so its throughput is a
  lower bound. Its RSS and CPU numbers belong to the separate server process.
- The allocator feature names are `bench-jemalloc` and `bench-mimalloc`. They
  are benchmark-only and mutually exclusive; normal builds use the system
  allocator.
