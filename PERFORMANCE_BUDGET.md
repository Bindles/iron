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
| Reload detect save | `bun benchmarks/reload/measure.mjs` | 40 ms | Reference-app median 12.0 ms at `ca6e32a` (seven trials, clean tree). |
| Reload rebuild | same harness | 200 ms | Reference-app median 1,568.3 ms; the stripped cargo rebuild is over budget. |
| Reload swap, warm, first request | same harness | 10 ms | Reference-app median 232.2 ms; supervised child restart, over budget. |
| Reload paint | same harness | 20 ms | Reference-app median 26.0 ms (double-rAF floor; DOM update 4.0 ms); over budget. |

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

Measured on **2026-12-16** at commit `ca6e32a` (clean tree, branch
`hot-reload/behold`) on the Windows reference host: Windows 11 Home 10.0.26300,
Intel Core i5-11400 @ 2.60 GHz (12 logical cores), 15.7 GiB; rustc/cargo
1.100.1, Bun 1.4.2, Playwright 1.55.0 headless Chromium. Seven trials:

| Stage | Budget | Median | Within budget |
|---|---:|---:|---|
| Detect the save | 40 ms | **12.0 ms** | yes |
| Rebuild | 200 ms | 1,568.3 ms | no |
| Swap, warm, first request | 10 ms | 232.2 ms | no |
| Paint the change | 20 ms | 26.0 ms | no |
| **Total** | **270 ms** | **1,841.5 ms** | no |

The harness also records a diagnostic `dom_update_ms`: the first time a
`MutationObserver` sees `#edition` with the new text. Its median is 4.0 ms; it
has no budget and is not added to the total.

Safety checks in the same run: 310 old-generation HTTP 200 responses through a
build with 0 failures; a failed build kept the old generation at HTTP 200 with
the compiler error in `/__hotreload/status` and an unchanged generation counter.
Raw trials, machine data and the method are in
[`benchmarks/reload/results/ca6e32a.json`](benchmarks/reload/results/ca6e32a.json),
[`benchmarks/reload/README.md`](benchmarks/reload/README.md) and
[`SUBDOCTRINE.md`](SUBDOCTRINE.md).

The previous published run at `a9e9a51` was 14.0 / 2,031.9 / 240.3 / 36.0 ms
(total 2,327.1 ms); the baseline at `9f6ef8f` was 22.0 / 2,528.7 / 333.9 /
51.0 ms (total 2,927.3 ms), and a same-session control at `d6871ab` was
14.0 / 3,495.0 / 383.3 / 30.0 ms (total 3,957.4 ms) in
[`benchmarks/reload/results/d6871ab.json`](benchmarks/reload/results/d6871ab.json).
This pass adds:

- **Rebuild** keeps the final-unit `cargo rustc --bin <package> -- -C
  linker=<rust-lld path>` and now also passes `-C strip=symbols -C debuginfo=0`
  to the same final unit. The reference exe drops from 137 MB to 10 MB and the
  rebuild median drops from 2,031.9 ms to 1,568.3 ms. Dependency fingerprints
  stay shared with plain builds. `IRON_DEV_NO_FAST_LINKER=1` keeps the system
  linker.
- **Paint** swaps the body of a script-free page in place instead of
  navigating: the EventSource stays open and the new HTML shows without a
  document load. Pages with application scripts, a changed `<head>`, a
  redirected or non-HTML response, a failed fetch or missing
  `DOMParser`/`fetch` fall back to a full reload. The harness probe re-arms for
  each expected edition and records `dom_update_ms` alongside paint.
- **Swap** still uses the 5 ms probe and supervised child restart; about
  230-250 ms is the Windows first-execution scan of each freshly linked exe
  (measured independent of path and exe size; the child itself answers in
  25-55 ms once cached). A bug in the previous audit fix made the early-exit
  check report "exited" while the child was alive; this pass fixes it so swaps
  work again.

Only detect meets its budget on this supervised process-restart path. Paint is
26.0 ms against a 20 ms budget, close to the 17-33 ms double-rAF floor at
60 Hz even though the text reaches the DOM in 4.0 ms. The in-process `cdylib`
swap is a different path measured in `HOT_RELOAD.md`.

### Reload speed experiments (2026-12-16)

These were tested on this host during the speed pass and were not adopted:

| Experiment | Result | Why not adopted |
|---|---|---|
| Nightly 1.102.0 + `rustc-codegen-cranelift` | Steady reference rebuild ~1.40-1.41 s vs stable stripped ~1.62 s (`cargo check` ~0.62 s, so codegen is a small share); `-Zthreads=8` and `-C prefer-dynamic` gave no incremental gain | 5-10% gain did not justify a nightly toolchain requirement; Cranelift also lacks Windows unwind/dylib support |
| In-process `cdylib` worker prototype | cdylib build 1.8 s median; 10.1 MB DLL; fresh-content first `dlopen` 249.5 ms median vs 1.0 ms cached; `start` → first HTTP 200 11.9 ms; `stop` 0.9 ms | Fresh DLL content pays the same ~250 ms Windows first-load scan as a fresh exe, so swap is no faster and build is slower |
| Tiny fresh-image probes | 5 MB fresh exe ~89 ms vs 15 ms cached; stripped 10 MB app exe copy still ~250-300 ms; 5 MB fresh DLL ~55 ms vs ~1 ms cached | The scan follows content/complexity, not debug size or path; no supported programmatic bypass without admin (Dev Drive or exclusion) |
| Paint prototypes | Synthetic page: full reload double-rAF ~38 ms, fetch + DOM swap ~22 ms, SSE-pushed HTML ~23 ms; FCP ~9 ms; Chromium uncapping flags changed the probe but not the real frame cadence | Used the in-place DOM swap; kept default headless pacing for an honest double-rAF number |
| Published cutting-edge hot patchers (Dioxus `subsecond`, `rustd`, `blaze`, `Relax`) | Reported sub-500 ms function-level patches on Linux/macOS; Windows support is MSVC-only or untested, and workspace-crate patching is limited/experimental | Not verified on Windows GNU; too risky to ship in `iron dev` |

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
