# Performance budget

## Review summary: hot reload (`perf/single-identity-hash`)

- **What changed**: one fixed content identity hash per staged reload; Windows change-time check without a data-access open; one bounded background warm worker; read-only DLLs staged as copies; background hash while a path-changing candidate loads; a real 10-swap demo and bad-input tests.
- **Measured gains**: cold first swap 239.7 ms -> 21.6 ms with a 300 ms warm head start (5-run means, 20 MB demo DLL); real 10-swap demo mean 34.6 ms -> 10.8 ms and first swap 257.8 ms -> 20.1 ms; steady 10-swap mean 8.64 ms -> 7.94 ms.
- **Risks**:
  - First-swap gain depends on the 300 ms head start; less time gives less gain.
  - Background hash overlap applies only when the target path changes; same-path reloads hash first.
  - The fixed 64-bit identity hash is a change detector, not a security token.
  - Read-only DLLs are copied instead of hard-linked, so each stage costs one file copy.

The budget is a regression guard, not a capacity claim. It runs on the CI host
and on a developer machine, and it compares one build with the next on the same
host. The numbers are machine-dependent.

## What is measured

| Check | Source | Budget | Why |
|---|---|---:|---|
| Routed `GET /`, prebuilt router | `cargo bench -p iron-framework --bench request` | 5,000 ns/op | The last recorded run (2026-12-25 route-table pass, `33aabc40`) is 2.43 µs (2,425.8 ns; 2.37 µs at `47d9d457`). The `RESEARCH_2027.md` target of 2.5 µs is met. |
| Iron overhead over bare axum | same bench | 3,500 ns/op | The last recorded run is 1.32 µs (1,320.4 ns; 1.28 µs at `47d9d457`). The target of 1.5 µs is met. |
| Routed allocations | `cargo bench -p iron-framework --bench alloc` | 24 allocs/op | The last recorded run is 19.00, down from 23.00 at `f3552407`. The target of 20 is met. |
| Routed allocation bytes | same bench | 7,200 bytes/op | The last recorded run is 4,869 (4,837 at `47d9d457`), down from 11,969 at `f3552407`. The target of 5,500 is met. |
| `current_user` p50 | `cargo bench -p iron-auth-core --bench auth` | 10 µs | Seven-round median is 0.61 µs (0.73 before the request-path change). |
| API-token auth p50 | same bench | 20 µs | Seven-round median is 1.35 µs (1.53 before). |
| Load p50, logging off | `cargo bench -p iron-framework --bench load` | 500 µs | The 2026-12-25 precise fixed-rate run is 48.7 µs on the Windows reference host (97.8 µs with the earlier sleep-scheduled client; 99.0 µs before). The 2027 target of 80 µs is met. |
| Load p99, logging off | same bench | 2,000 µs | The 2026-12-25 precise fixed-rate run is 130.8 µs. |
| Load working set | same bench | 64 MiB | The 2026-12-25 precise fixed-rate run is 8.0 MiB; the 2027 target is 10 MiB and is met. |
| Load errors | same bench | 0 | A connection or response error fails the load run. |
| Release CLI binary (`iron`) | `cargo build --release -p iron-cli --locked`, then the file size | 7,815,552 bytes | Ceiling is 75% of the 10,420,736-byte Windows baseline at `77481805` (the `RESEARCH_2027.md` −25% target). The 2026-12-26 Windows build is 6,833,152 bytes (`sha256 d9197e02…`) after the first-run text fix (+2,048 over 6,831,104 at the scaffold nav link and generated-README fix, `sha256 a5528d07…`; 6,828,032 after the ORM move, `sha256 8dcedc5a…`; 6,827,520 at the budget gate, `sha256 4dce079a…`; 6,849,536 at the binary-size pass, `sha256 28a60d6c…`): `iron-cli` no longer pulls SQL drivers or auth, `iron` now re-exports the single `crates/iron-orm` crate instead of compiling a second ORM copy, and `iron-cli` plus the cold CLI tooling crates build with `opt-level = "s"` while the framework, runtime and crypto crates stay at `opt-level = 3`. `scripts/perf-budget.mjs` checks the size and SHA-256 of `target/release/iron` (`iron.exe` on Windows); the CI budget job builds the release CLI on `ubuntu-latest` first. Raw files: `benchmarks/results/2026-12-26-windows-binary-size.txt`, `benchmarks/results/2026-12-26-windows-orm-perf-budget.json`, `benchmarks/results/2026-12-26-windows-readme-perf-budget.json`, `benchmarks/results/2026-12-26-windows-first-run-perf-budget.json` (latest full gate, all rows pass: routed 3,250.6 ns, overhead 1,908.2 ns, 19 allocations / 4,869 bytes, binary 6,833,152 / 7,815,552, auth 1.2 / 1.9 µs, cold start 26.1 ms, browse 0.8 ms, read 0.6 ms, load p50 63.4 µs / p99 240.3 µs / 8.1 MiB, 0 errors). |
| Cold start, DB fixture | `benchmarks/frameworks/fixture/iron-budget.mjs` (run by `scripts/perf-budget.mjs`) | 250 ms | `iron-fixture-server` (`crud-auth-upload-v1`), process spawn to the first `200 ok` from `GET /health`, polled every 20 ms, 5 trials, median. Five independent Windows runs on 2026-12-26 gave medians 62.51-124.00 ms (median of run medians 89.50 ms); run 3 had two shared-host outliers (887.8 and 582.2 ms) that its median ignored; the clean 2026-12-13 run measured 46.66 ms. The ceiling is about 2x the slowest run median, to absorb shared-host stalls while still catching regressions. Raw runs: `benchmarks/results/2026-12-26-windows-fixture-budget*.json` and `.txt`. |
| DB fixture browse p50 | same harness | 3 ms | Signed-in `GET /posts` (20-row query, HTML) at 400 requests/s open loop, 100 requests, 3 trials, median of trial p50 values. Five Windows runs on 2026-12-26 gave 0.90-1.56 ms (median 1.22 ms); the clean 2026-12-13 run measured 0.62 ms. |
| DB fixture read p50 | same harness | 3 ms | Signed-in `GET /posts/7` (one-row query, HTML), same load and method. Five Windows runs on 2026-12-26 gave 0.70-1.36 ms (median 0.87 ms); the clean 2026-12-13 run measured 0.59 ms. |
| Reload detect save | `bun benchmarks/reload/measure.mjs` | 40 ms | Reference-app median 4.0 ms at `109abf9` (seven trials, clean tree; raw 3-10 ms plus shared-host outliers at 53 and 67 ms; median 4.0 ms; previous: 8.0 ms at `7a2b60d`, 8.0 ms at `8584291`, 8.0 ms at `9665c00`, 8.0 ms at `0d491d0`, 2.0 ms at `58874fa`, 2.0 ms at `fcfd795`, 8.0 ms at `b2cb2bd`, 9.0 ms at `38125f3`, 3.0 ms at `d967367`, 8.0 ms at `0ed78dc`). |
| Reload rebuild | same harness | 200 ms | Reference-app median 2.1 ms at `109abf9` (raw 1.7-180.3 ms: trial 1 was a shared-host outlier at 180.3 ms on the persistent rustc worker because the literal length changed; trials 2-7 were 1.7-2.6 ms on the guarded literal fast path with 0.2-0.4 ms literal patch), within budget; the general non-literal controller compile runs warm on the worker at about 130-157 ms (soak unloaded compile median 149.8 ms at `8b7d1d1`, 131.8 ms at normal priority; 133.0 ms rebuild at `1a95111`), down from the roughly 180-210 ms fresh-rustc floor (trial 1 120.6 ms / soak 125.5 ms at `7a2b60d`, 125.7 ms / soak 126.1 ms at `8584291`, 176.1 ms at `9665c00`, soak 181.4 ms there, 207.6 ms in the prior soak pass; 187.1 ms at `58874fa`, 181.0 ms at `fcfd795`, 182.2 ms at `b2cb2bd`, 182.1 ms at `38125f3`, 203.9 ms at `d967367`, 173.7 ms at `0ed78dc`); hot-slice compile flags did not show a clean win in pass 15 and were not changed. |
| Reload swap, warm, first request | same harness | 10 ms | Reference-app median 1.6 ms at `109abf9` (raw 1.5-2.2 ms; 3.5 ms at `7a2b60d`, 3.9 ms at `8584291`, 4.0 ms at `9665c00`, 3.9 ms at `0d491d0`, 4.1 ms at `58874fa`, 4.0 ms at `fcfd795`, 4.1 ms at `b2cb2bd`, 4.2 ms at `38125f3`, 4.4 ms at `d967367`, 3.5 ms at `0ed78dc`); cached scaffold image + host slot activation, binary-search PE export lookup and route payload action omission, within budget. |
| Reload paint | same harness | 20 ms | Reference-app median 10.0 ms at `109abf9` (raw 6-21 ms; first-frame probe: 0 ms timer after the first animation frame following the DOM change, after that frame's renderer paint; display presentation is not observable from the page; DOM update 4.0 ms; two-frame diagnostic 25.0 ms), within budget; 15.0 ms at `7a2b60d` (two-frame diagnostic 32.0 ms), 15.0 ms at `8584291`, 15.0 ms at `9665c00`, 17.0 ms at `0d491d0` (raw 5-19 ms; DOM update 4.0 ms), 14.0 ms at `58874fa` (two-frame diagnostic 30.0 ms), 9.0 ms at `fcfd795` (two-frame diagnostic 24.0 ms). Earlier runs used the two-frame definition (11.0 ms at `b2cb2bd` on the first-frame probe with two-frame diagnostic 26.0 ms; 32.0 ms at `38125f3`, best 23.0 ms; over budget). |

Pass 16 (`8b7d1d1`) keeps the hardened guarded literal fast path (now also
accepting decoded same-length escaped and raw `str` literals), covers every
simple controller plus `routes.rs` on persistent controller and route workers,
stops idle workers after five minutes, reports a failed controller compile
without a full-plugin retry, and samples host plus both workers in the soak.
The clean ten-phase soak at `8b7d1d1` recorded 15 unloaded controller reloads at
157 ms median (rebuild 152.0 ms, compile 149.8 ms), 15 literal patches at 6 ms
(rebuild 1.8 ms, patch 0.2 ms), failed controller edit 884 ms with no full
plugin retry and 241 ms recovery on the prestarted worker, route add/remove
161/147 ms, worker idle stop/restart at 10 s (8.8 s observed) with `GET /`
still 200, 30-generation combined host+worker memory delta +3.62 / +2.49 MiB
(workers +2.42 / +0.97 MiB; ~85 MB working/34 MB private controller and ~61 MB
working/9 MB private routes), and 3,095 concurrent requests with 0 bad
responses through 8 hot compiles (201.8 ms loaded vs 149.8 ms unloaded, ratio
1.35) and 7 literal patches; the normal-priority clean comparison recorded
186.8 ms loaded vs 131.8 ms unloaded (ratio 1.42) with 3,562 requests and 0
bad, and across paired runs above-normal held ratio 1.35-1.41 against
1.44-1.61 at normal. Absolute times were slower in the clean above-normal run,
so no absolute speedup is claimed; the default is above-normal
(`IRON_DEV_WORKER_PRIORITY` overrides). A clean route run at `8b7d1d1`
measured detect 3.0, rebuild 139.1 (compile 138.0), swap 1.4, request 4.0 ms,
total 147.5 ms against 545.9 ms fallback, all 7 trials hot. Raw results:
`benchmarks/reload/results/soak-8b7d1d1.json`,
`soak-normal-8b7d1d1.json`, `routes-8b7d1d1.json`.

The `109abf9` clean run keeps the hardened guarded literal fast path and the
persistent rustc workers for both controller and route hot slices. Host
activation is faster in pass 15: the thin host binary-searches sorted PE
export tables for imported hot-object symbols, and a routes-only payload omits
cached action objects once the host action slots hold the current actions.
This cut controller swap/warm from 3.5 ms at `7a2b60d` to 1.6 ms and route swap
from 6.1 ms at `7a2b60d` to 1.4 ms at `0511ae3`. Hot-slice compile rebuild is
unchanged: codegen-unit, incremental-off and `mir-opt-level` probes are
recorded in the pass 15 experiments below and were not adopted. On Windows
x86_64 the controller slice and the route slice each keep an isolated `iron`
child in worker mode; each child loads the toolchain's
`rustc_driver-<hash>.dll` once, finds the exported
`rustc_driver_impl::run_compiler` symbol in the PE export table, and calls it
again for each edit through a handcrafted no-op `Callbacks` vtable. Warm args,
cwd and environment are fixed per worker and checked before each compile; the
worker control variables are removed before rustc sees the environment. Any
compile error aborts the worker process (rustc unwinds across the driver DLL),
so that edit falls back to normal captured rustc replay. For a controller
edit a replacement worker starts while the fallback runs and is kept after a
failed build so the next edit is warm; a route compile failure retires the hot
plan and recovers through the full plugin, and skips spawning a replacement.
Missing DLL/export, unsupported platform,
non-Unicode args, worker crash or a 30 s timeout fall back to normal rustc; a
spurious worker failure whose normal compile succeeds disables that worker for
the session. The driver callback vtable and symbol shape are compiler
internals, so the workers are best effort and each warm self-test must
produce objects before it is trusted. A route edit dropped from the 176.9 ms
baseline route rebuild at `8584291` (hot compile 175.8 ms) to 130.2 ms
rebuild median on the route worker at `7a2b60d`; the clean route run at
`0511ae3` (code `109abf9`) measured rebuild 137.6 ms on the route worker.

When a controller edit changes only string-literal contents inside a direct
`const NAME: &str = "...";` initializer (plain, escaped `\n`/`\xNN`/`\u{...}`
and raw `str` literals; no byte/C strings or raw source CR/LF), keeps decoded
byte length, stays byte-identical outside literals, and the constant is passed
only as a bare runtime argument (no other const/static items, const
functions/blocks, `match`/`if let`/`while let`, attributes, local macros or
method/index uses), the hot slice patches cached action-object `.rdata` bytes.
The CLI object patch requires one unique occurrence in `.rdata`, exactly one
matching section-relative `ADDR64` descriptor (zero-offset section-base symbol,
addend at the hit and equal descriptor length) and rejects overlap between
payload and descriptor spans; any failed check falls back to captured rustc.
The reported rebuild median is the literal-patch median; trial 1 and all code,
length, byte/C-string, compile-time-sensitive or comment/whitespace edits still
compile, now warm on the worker at roughly 130-157 ms. Pass 16 clean soak at
`8b7d1d1` (`benchmarks/reload/results/soak-8b7d1d1.json`) recorded 15 unloaded
controller reloads at 157 ms median (rebuild 152.0 ms, compile 149.8 ms), 15
literal patches at 6 ms reload median (rebuild 1.8 ms, patch 0.2 ms), failed
controller edit 884 ms with no full-plugin retry and 241 ms recovery (rebuild
228.1 ms) on the prestarted worker, route add/remove 161/147 ms, 3,095
concurrent requests through 8 hot compiles (201.8 ms loaded vs 149.8 ms
unloaded, ratio 1.35) and 7 literal patches with 0 bad responses and 14
editions, 30 generations with combined host+worker memory +3.62 / +2.49 MiB
(workers +2.42 / +0.97 MiB; ~85 MB working/34 MB private controller and
~61 MB/9 MB routes), and worker idle stop/restart at 10 s (8.8 s observed)
with the page still at 200 and 225 ms restart. Normal-priority comparison
`soak-normal-8b7d1d1.json`: 186.8 ms loaded vs 131.8 ms unloaded (ratio 1.42),
3,562 requests, 0 bad. Pass 15 soak at `1a95111` (code `109abf9`) recorded 15
unloaded length-changing controller reloads at 150 ms median (rebuild
133.0 ms), 15 literal patches at 6 ms reload median, 3,635 concurrent requests
with 0 bad responses and 14 editions, failed build recovery in 240 ms (rebuild
223.5 ms), rapid saves converged in 245 ms, route add/remove 153/161 ms,
controller then route add/remove 130/144/144 ms with `about_served_edition`
true, and 30 generations on one host pid with +1.38 MiB working / +1.48 MiB
private host memory; workers were not sampled in that run. Duplicate-route
failure kept generation 84 serving with `/about` 404 and recovered in 533 ms
(post-recovery route add 530 ms). Previous soak
`benchmarks/reload/results/soak-7a2b60d.json` recorded 15 unloaded controller
reloads at 137 ms median (rebuild 125.5 ms), 15 literal patches at 8 ms
median, 3,926 concurrent requests with 0 bad responses, route add/remove
144/142 ms, and +1.58 MiB working / +2.10 MiB private.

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

A full run compiles the release benchmarks, runs the auth bench, runs the
fixed-rate load test and checks the release CLI binary size. Build the CLI
first (`cargo build --release -p iron-cli --locked`); the script reads
`target/release/iron` or `target/release/iron.exe` by default. It takes a few
minutes. A smoke run proves the parser and the benches execute; it does not
enforce the budget:

```bash
node scripts/perf-budget.mjs --smoke
```

The smoke run is informational because its sample is too small. Pass
`--enforce-smoke` only when testing the gate itself.

The script can also read saved bench output. Add `--skip-auth`, `--skip-load`
and `--skip-binary` when the saved files only cover the request and allocation
benches:

```bash
cargo bench -p iron-framework --bench request > request.txt
cargo bench -p iron-framework --bench alloc > alloc.txt
node scripts/perf-budget.mjs --request-file request.txt --alloc-file alloc.txt \
  --skip-auth --skip-load --skip-binary
```

`--json PATH` writes the measured values, budgets and pass/fail result as JSON.
CI uploads that file with the bench artifacts.

The binary check sizes `target/release/iron.exe` on Windows and
`target/release/iron` elsewhere. Pass `--binary PATH` for another file or
`--skip-binary` to skip it. CI builds the release CLI in the budget job before
the run. The check fails when the file is larger than 7,815,552 bytes and
records the file's SHA-256 in the JSON.

The reload bar has its own gate on a recorded or live harness result:

```bash
bun benchmarks/reload/gate.mjs --result benchmarks/reload/results/<commit>.json
```

Add `--run --playwright-dir DIR` to run `benchmarks/reload/measure.mjs` first
and gate the fresh result. `--json PATH` writes the gate report. The gate reads
the reload rows of this file and fails when the document, `budgets.mjs` and the
recorded result disagree; see `benchmarks/reload/README.md`.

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
and a request index; each request waits until it is due, sleeping for long gaps
and spinning for the final scheduling window (1 ms on Windows, 100 µs
elsewhere). The spin keeps sub-millisecond spacing from bunching when Windows
timer granularity wakes a plain sleep late; the earlier sleep-scheduled client
measured 97.8 µs p50 against 48.7 µs with the precise wait. This is an open-loop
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
`iron dev --refresh` loop on the reference app. Source-only edits on Windows GNU
now use the persistent thin-plugin host (the guarded hot slice maps objects
directly in the host; same-length plain string literal controller edits patch
cached objects without rustc; other plugins compile+link and activate); other
edits fall back to the supervised process-restart path (cargo rebuild, new
child process, proxy port switch). Both are separate from the in-process `cdylib`
generation swap in `crates/hotreload`.

Measured on **2026-12-18** at commit `109abf9` (clean tree, branch
`auth/mail-templates`) on the Windows reference host: Windows 11 Home 10.0.26300,
Intel Core i5-11400 @ 2.60 GHz (12 logical cores), 15.7 GiB; rustc/cargo
1.100.1, Bun 1.4.2, Playwright 1.55.0 headless Chromium. Seven trials:

| Stage | Budget | Median | Within budget |
|---|---:|---:|---|
| Detect the save | 40 ms | **4.0 ms** | yes (two shared-host outliers at 53 and 67 ms) |
| Rebuild | 200 ms | **2.1 ms** | yes (trial 1 worker outlier 180.3 ms; trials 2-7 literal patch 1.7-2.6 ms) |
| Swap, warm, first request | 10 ms | **1.6 ms** | yes (raw 1.5-2.2 ms) |
| Paint the change | 20 ms | **10.0 ms** | yes (raw 6-21 ms) |
| **Total** | **270 ms** | **30.3 ms** | yes (trial 1 total 195.9 ms; detect outliers also give 80.1 and 62.5 ms trials) |

Trial 1 changed the literal length from the warmup value and ran the
persistent controller worker (`rebuild_path: hot-compile`, compile 178.4 ms,
rebuild 180.3 ms); trials 2-7 changed only the same-length `EDITION` string
literal (`literal-patch`, literal patch 0.2-0.4 ms each, rebuild 1.7-2.6 ms).
The median is the literal-patch median; general non-literal controller
compiles run warm on the worker at about 130-150 ms (soak unloaded controller
rebuild median 133.0 ms at `1a95111`), down from the roughly 180-210 ms
fresh-rustc floor. Trial 1's 180.3 ms was a shared-host outlier, not a code
regression; the soak at the same code measured controller rebuild
127.2-150.7 ms (reload 132-209 ms). Each trial
records `rebuild_path`, `hot_compile_ms` and `literal_patch_ms` from the stderr
timing line.

The harness also records two diagnostics: `dom_update_ms`, the first time a
`MutationObserver` sees `#edition` with the new text (median 4.0 ms, raw 4-5),
and `paint_two_frames_ms`, `Date.now()` two animation frames after `#edition`
changes (median 25.0 ms, raw 20-38 ms; the paint definition used by earlier
runs). Neither has a budget or enters the total.

Safety checks in the same run: 27 old-generation HTTP 200 responses through a
build (35 requests during the check) with 0 failures; a failed build kept the
old generation at HTTP 200 with the compiler error in `/__hotreload/status`
and an unchanged generation counter (generation 2). Raw trials, machine data
and the method are in
[`benchmarks/reload/results/109abf9.json`](benchmarks/reload/results/109abf9.json),
[`benchmarks/reload/README.md`](benchmarks/reload/README.md) and
[`SUBDOCTRINE.md`](SUBDOCTRINE.md).

The reload gate passes every row of this run. After a probe review, `paint_ms`
records a 0 ms timer after the first animation-frame callback following the
DOM change (after that frame's renderer paint; display presentation is not
observable from the page); the old two-frame timestamp stays as the
`paint_two_frames_ms` diagnostic. The official paint wait no longer waits for
the diagnostic, and probe stamps carry their expected edition. The budgets, the
total formula and the gate logic are unchanged. Rebuild raw trials were
1.7-180.3 ms (median 2.1 ms; trial 1 180.3 ms on the worker); the local soak
(`benchmarks/reload/soak.mjs`, `results/soak-1a95111.json`) recorded 15 unloaded
length-changing controller reloads at 150 ms median (rebuild 133.0 ms) and 15
literal patches at 6 ms reload median (rebuild 1.7 ms, patch 0.2 ms); its
concurrent phase mixed 8 hot-compiles and 7 literal patches through 3,635
requests with 0 bad responses. Host activation fell in pass 15: binary-search
PE export lookup plus route payloads that omit unchanged action objects once
action slots are current; controller swap/warm fell from 3.5 ms at `7a2b60d`
to 1.6 ms, and route swap from 6.1 ms to 1.4 ms. Hot-slice compiles use a pruned
`-L` search path
(one flat metadata directory plus the direct, proc-macro and native
directories; interleaved scratch probe 142.7 vs 171.5 ms median, 7 samples
each). The previous clean run at `7a2b60d` measured
8.0 / 1.6 / 3.5 / 15.0 ms, total 29.0 ms; before it `8584291` measured
8.0 / 1.7 / 3.9 / 15.0 ms, total 29.4 ms; before it `9665c00` measured
8.0 / 1.6 / 4.0 / 15.0 ms, total 29.1 ms (two-frame diagnostic 31.0 ms; trial 1
176.1 ms rustc rebuild); before it `0d491d0` measured
8.0 / 1.6 / 3.9 / 17.0 ms, total 30.5 ms; `58874fa` measured
2.0 / 187.1 / 4.1 / 14.0 ms, total 210.8 ms; `fcfd795` measured
2.0 / 181.0 / 4.0 / 9.0 ms, total 195.7 ms; `b2cb2bd` measured
8.0 / 182.2 / 4.1 / 11.0 ms, total 211.5 ms; `38125f3` (two-frame paint
definition) measured 9.0 / 182.1 / 4.2 / 32.0 ms, total 228.6 ms, and failed
paint only. Earlier paint medians (23.0-51.0 ms) used the two-frame definition
and compare with the new diagnostic. The CI job `reload`
(`.github/workflows/ci.yml`) runs on `windows-latest` with the Windows GNU Rust
host toolchain, MinGW, Bun and Playwright 1.55.0 Chromium. It runs
`gate.test.mjs`, checks the latest recorded clean run (`gate.mjs --latest`),
and runs the live benchmark through `gate.mjs --run`, uploading the raw result
and gate report as the `reload-live` artifact. The CI runner is GitHub's
`windows-latest` host, not the Windows reference host; the same absolute
budgets apply. Card A2-08 closed on 2026-12-20 with live CI run `50629977150`
(Reload gate job `156226328109`, commit `f4d513c`): 11 gate tests pass and the
live 7-trial run measured medians detect 1.0, rebuild 1.3, swap/warm 1.5,
paint 10.0, total 12.9 ms against 40/200/10/20/270 ms budgets; both safety
checks pass and the `reload-live` artifact uploaded.

The route-edit benchmark (`bun benchmarks/reload/routes.mjs`, spike note
[`benchmarks/reload/ROUTES.md`](benchmarks/reload/ROUTES.md)) measured a
`routes.rs` edit at commit `0511ae3` (code `109abf9`)
([`benchmarks/reload/results/routes-0511ae3.json`](benchmarks/reload/results/routes-0511ae3.json)):
detect 3.0, rebuild 137.6 (hot compile 136.4), swap 1.4, request 4.0 ms, total
148.0 ms median over seven hot-path trials (raw 141.9-149.3 ms), against
531.8 ms total (rebuild 524.5 ms, shared-host noise) for one full plugin
fallback edit in the same run. Host activation cuts swap from 6.1 ms at
`7a2b60d` to 1.4 ms; route rebuild remains rustc compile on the route worker
and did not improve (137.6 ms here; 130.2 ms at `7a2b60d`, hot compile 129.1).
The route slice uses its own persistent worker (baseline rebuild
176.9 ms, hot compile 175.8 ms at `8584291`). The previous clean run at
`7a2b60d` measured total 142.9 ms (rebuild 130.2, swap 6.1) against 500.1 ms
for the fallback; before it, `8584291` measured total
191.2 ms (rebuild 176.9) against 496.5 ms for the fallback; at `9665c00` total
was 199.5 ms against 481.3 ms for the fallback; the run at `0d491d0` measured
total 201.6 ms against
501.6 ms for the fallback
([`benchmarks/reload/results/routes-0d491d0.json`](benchmarks/reload/results/routes-0d491d0.json));
the run at `b75d0ca` measured total 206.1 ms (rebuild 188.8, hot compile 187.5)
against 505.9 ms for the fallback
([`benchmarks/reload/results/routes-b75d0ca.json`](benchmarks/reload/results/routes-b75d0ca.json));
the run at `3d6be46` measured total 202.8 ms (rebuild 189.9, hot compile 188.5)
against 500.1 ms
([`benchmarks/reload/results/routes-3d6be46.json`](benchmarks/reload/results/routes-3d6be46.json));
the run at `9998387` measured total 253.7 ms (rebuild 238.3, hot compile 236.2)
against 554.2 ms
([`benchmarks/reload/results/routes-9998387.json`](benchmarks/reload/results/routes-9998387.json)).
It has no budget row.

The clean run at `d967367` measured 3.0 / 203.9 / 4.4 / 26.0 ms
(total 244.6 ms) in
[`benchmarks/reload/results/d967367.json`](benchmarks/reload/results/d967367.json).
The previous published run at `0ed78dc` measured 8.0 / 173.7 / 3.5 / 27.0 ms
(total 211.3 ms) in
[`benchmarks/reload/results/0ed78dc.json`](benchmarks/reload/results/0ed78dc.json).
The clean run at `53309e0` measured 8.0 / 187.0 / 3.4 / 30.0 ms (total
228.6 ms) in [`benchmarks/reload/results/53309e0.json`](benchmarks/reload/results/53309e0.json);
the clean run at `77b751f` measured 2.0 / 220.4 / 1.0 / 24.0 ms (total
245.0 ms) in [`benchmarks/reload/results/77b751f.json`](benchmarks/reload/results/77b751f.json);
the clean run at `895e6b2` measured 8.0 / 223.5 / 1.0 / 29.0 ms (total
260.7 ms) in [`benchmarks/reload/results/895e6b2.json`](benchmarks/reload/results/895e6b2.json);
`0a9f515` measured 3.0 / 409.8 / 24.6 / 27.0 ms (total 462.7 ms) in
[`benchmarks/reload/results/0a9f515.json`](benchmarks/reload/results/0a9f515.json);
the first clean run at `6d73d5a` measured 8.0 / 422.4 / 24.6 / 29.0 ms (total
479.9 ms) in [`benchmarks/reload/results/6d73d5a.json`](benchmarks/reload/results/6d73d5a.json),
and `cf6cbc4` measured 12.0 / 915.6 / 232.8 / 29.0 ms (total 1,192.6 ms) in
[`benchmarks/reload/results/cf6cbc4.json`](benchmarks/reload/results/cf6cbc4.json).

The pre-hardening run at `57b302c` was 16.0 / 937.1 / 229.3 / 23.0 ms (total
1,207.4 ms) in
[`benchmarks/reload/results/57b302c.json`](benchmarks/reload/results/57b302c.json).
The previous published pass at `ca6e32a` was 12.0 / 1,568.3 / 232.2 / 26.0 ms
(total 1,841.5 ms) in
[`benchmarks/reload/results/ca6e32a.json`](benchmarks/reload/results/ca6e32a.json).
Earlier: `a9e9a51` was 14.0 / 2,031.9 / 240.3 / 36.0 ms (total 2,327.1 ms); the
baseline at `9f6ef8f` was 22.0 / 2,528.7 / 333.9 / 51.0 ms (total 2,927.3 ms),
and a same-session control at `d6871ab` was 14.0 / 3,495.0 / 383.3 / 30.0 ms
(total 3,957.4 ms) in
[`benchmarks/reload/results/d6871ab.json`](benchmarks/reload/results/d6871ab.json).
The `7a2b60d` pass adds the route-slice worker:

- **Persistent rustc worker for route hot slices.** A route edit paid fresh
  rustc startup on every save: profiling real `/about` add/remove edits showed
  rustc compile was almost the whole rebuild, and the committed clean
  seven-trial baseline at `8584291` measured route rebuild median 176.9 ms
  (hot compile 175.8 ms). A second isolated worker is now warmed for the route
  slice during setup; controller and route workers share the same
  warm/start/fallback helpers, fixed args/cwd/env check and normal rustc
  fallback. A route compile error aborts the worker, falls back to normal
  rustc and keeps the old generation serving (manual check: `GET /` stayed
  200); the existing route failure path still retires the hot plan and
  rebuilds the full plugin (route failures skip spawning a replacement
  worker). Clean
  route run at `7a2b60d`: detect 3.0, rebuild 130.2 (hot compile 129.1, raw
  127.0-133.1), swap 6.1, request 3.0 ms, total 142.9 ms (raw 140.6-144.9)
  against 500.1 ms fallback; route rebuild fell about 26% and total about 25%
  from `8584291`'s 176.9 ms / 191.2 ms. All seven trials used the hot path and
  all page/route checks passed.
- **Clean controller run at `7a2b60d`.** 8.0 / 1.6 / 3.5 / 15.0 ms, total
  29.0 ms (two-frame diagnostic 32.0 ms; trial 1 120.6 ms rebuild on the
  worker, compile 118.9 ms; trials 2-7 1.5-1.7 ms literal patch; detect raw
  7-9 ms plus one 65 ms outlier); all five gate rows and both safety checks
  pass.
- **Clean nine-phase soak at `7a2b60d`.** 15 unloaded controller reloads median
  137 ms (rebuild 125.5 ms), 15 literal reloads median 8 ms (rebuild 1.6 ms,
  patch 0.2 ms), 15 mixed reloads under 16 concurrent GET / workers (8 hot
  compiles, 7 literal patches) with 3,926 requests, 0 bad responses and 14
  editions seen; failed build kept generation 1 serving and recovered in
  206 ms (rebuild 194.0 ms), route add/remove 144/142 ms (rebuild
  131.0/132.6 ms), controller edit then route add/remove 146/140/141 ms, rapid
  saves converged in 232 ms, 30 generations on one host pid with same-host/all-
  hot-slot indirect evidence and +1.58 MiB working / +2.10 MiB private host
  memory, and duplicate-route failure kept generation 84 serving and recovered
  in 481 ms (post-recovery route add 486 ms). The host memory sample excludes
  both worker children.
- **Limits.** Keeping a controller worker and a route worker resident costs two
  compiler DLL child processes (the controller-worker prototype measured near
  90-100 MB working set over 80 compiles; route-worker memory and the
  two-worker total were not separately measured, and the soak memory sample
  covers only the thin host). Both workers
  are Windows x86_64 only and rely on rustc driver internals, so they are best
  effort with normal rustc fallback. The first compile after a worker restart
  is about the old rustc cost (194.0 ms recovery rebuild), route compile errors
  still retire the hot plan for the session and recover via the full plugin
  (533 ms in the `1a95111` soak; 481 ms in the `7a2b60d` soak), and
  concurrency slows hot compiles (mixed soak rebuild median 183.9 ms under 16
  GET workers at `1a95111`; 179.3 ms at `7a2b60d`). Routes still have no literal
  fast path.

The pass 15 change (`109abf9`) cuts host activation and probes hot-slice compile
flags:

- **Binary-search PE export lookup (adopted).** `pe_loader::manual_symbol`
  now binary-searches the sorted export name table instead of scanning every
  export name for each imported symbol. Interleaved scratch probe: symbol
  phase 2.4-3.8 ms -> 0.2-0.3 ms per image; controller host load+build
  2.7-3.9 ms -> 0.6-0.9 ms; route host load+build 1.2-1.4 ms -> 0.6-0.8 ms.
  These scratch probe logs were temporary and are not archived; the clean
  gate, route and soak JSON results are the committed evidence. Clean
  controller swap/warm 3.5 ms at `7a2b60d` -> 1.6 ms; clean route swap
  6.1 ms at `7a2b60d` -> 1.4 ms at `0511ae3`. A sorted multi-export unit test
  covers the binary search.
- **Route payload omits unchanged action objects (adopted).** When the host
  action slots are already current (after a controller hot activation or first
  route activation), a routes-only payload sends zero action objects and the
  host keeps its active slots; a route edit before any controller hot
  activation still carries the cached action objects. The CLI sets the flag
  only after the activation reply confirms success and resets it on any
  activation error, controller fallback or preflight failure; the host rejects
  a zero-action route payload until it has written an action image. Tests
  cover the flag transitions, host rejection and the zero-action round-trip.
  The soak controller-then-route phase (130/144/144 ms)
  verified `about_served_edition: true`, so the route served the new action
  with no action objects in the route payload.
- **Hot-slice compile flag experiments (not adopted).** `codegen-units=3`
  beat `cgu5` on comment-only route probes (79-89 vs 103-107 ms) but did not on
  real `/about` add/remove edits: 135.1 ms median vs 133.8 ms for `cgu5`, and
  controller edits 132.2 ms vs 131.0 ms, so it was reverted to five units.
  `cgu2` was mixed; `cgu11` measured controller 181 vs 138 ms and route
  199 vs 103 ms; `cgu1` and `-C mir-opt-level=0` failed the hot path and fell
  back; incremental off measured controller 142.6 vs 137.8 ms and route
  198.9 vs 103.4 ms. General hot-slice compile rebuild is unchanged, and the
  gate passes through the literal patch trials 2-7 (1.7-2.6 ms).
- **Clean controller run at `109abf9`.** 4.0 / 2.1 / 1.6 / 10.0 ms, total
  30.3 ms (two-frame diagnostic 25.0 ms; trial 1 180.3 ms rebuild on the
  worker, compile 178.4 ms; trials 2-7 1.7-2.6 ms literal patch; detect raw
  4, 67, 10, 3, 3, 53, 4 ms; total raw 195.9, 80.1, 30.3, 27.5, 27.6, 62.5,
  14.5 ms); all five gate rows and both safety checks pass.
- **Clean route run at `0511ae3` (code `109abf9`).** detect 3.0, rebuild
  137.6 (hot compile 136.4, raw 132.5-139.9), swap 1.4 (1.3-1.6), request 4.0,
  total 148.0 ms (raw 141.9-149.3) against 531.8 ms fallback (rebuild
  524.5 ms); all 7 trials used the hot path and all page/route checks passed.
- **Clean nine-phase soak at `1a95111` (code `109abf9`).** 15 unloaded
  controller reloads median 150 ms (reload raw 132-209; rebuild 133.0 ms, raw
  127.2-150.7), 15 literal reloads median 6 ms (reload raw 5-63; rebuild
  1.7 ms, patch 0.2 ms), 15 mixed reloads
  under 16 concurrent `GET /` workers (8 hot compiles, 7 literal patches) with
  3,635 requests, 0 bad responses and 14 editions, failed build kept
  generation 1 and recovered in 240 ms (rebuild 223.5 ms), rapid saves
  converged in 245 ms, route add/remove 153/161 ms (rebuild 149.2/156.3),
  controller edit then route add/remove 130/144/144 ms (`about_served_edition`
  true), 30 generations on one host pid with +1.38 MiB working / +1.48 MiB
  private host memory (excludes workers), and duplicate-route failure kept
  generation 84 serving with `/about` 404 and recovered through the full
  plugin in 533 ms (post-recovery route add 530 ms).
- **Limits.** Host activation cuts do not reduce rustc compile time; rebuild
  probes on codegen units, incremental mode and `mir-opt-level` did not produce
  an adopted win. Shared-host noise can still move controller compile, detect
  and paint by tens of milliseconds (trial 1 180.3 ms here against soak median
  133.0 ms); compare medians, soak ranges and raw trials together. These three
  runs are local Windows reference-host runs, not CI.

The `8584291` pass adds the persistent rustc worker for controller hot slices:

- **Persistent rustc worker for controller hot slices.** A single isolated
  `iron` child loads the toolchain's `rustc_driver-<hash>.dll` and calls its
  exported `run_compiler` again for each controller edit through a handcrafted
  no-op `Callbacks` vtable, removing repeated rustc startup and driver page-in.
  The warm args, cwd and environment are checked before each compile and worker
  control variables are removed before rustc sees the environment. Compile
  errors abort the worker, so that edit falls back to normal captured rustc
  replay; a replacement worker starts during the fallback and is kept after a
  failed build. Missing DLL/export, unsupported platform, non-Unicode args,
  worker crash or timeout fall back to normal rustc; a spurious worker failure
  whose normal compile succeeds disables the worker for the session. The
  driver vtable and symbol shape are compiler internals, so the worker is best
  effort and the warm self-test must produce objects before it is trusted.
  Steady controller compiles drop from ~180 ms fresh rustc to ~120-130 ms
  (trial 1 125.7 ms rebuild, compile 124.1 ms; soak median 126.1 ms rebuild,
  138 ms reload). The worker child keeps the driver resident (prototype working
  set near 90-100 MB over 80 compiles); the soak memory sample covers only the
  thin host. The first compile after a worker restart is about the old cost
  (194.6 ms recovery rebuild in the soak), and concurrent GET load still slows
  hot compiles (177.1 ms median under 16 workers). Routes still compile on
  normal captured rustc.
- **Clean controller run at `8584291`.** 8.0 / 1.7 / 3.9 / 15.0 ms, total
  29.4 ms (two-frame diagnostic 30.0 ms); trial 1 was 125.7 ms rebuild on the
  worker (compile 124.1 ms) and trials 2-7 were 1.5-1.8 ms on literal patch
  (patch 0.2-0.3 ms); detect raw 3-9 ms; all five gate rows and both safety
  checks pass.
- **Clean nine-phase soak at `8584291`.** 15 unloaded controller reloads median
  138 ms (rebuild 126.1 ms, raw rebuild 122.1-152.9 ms), 15 literal reloads
  median 8 ms (rebuild 1.5 ms, patch 0.2 ms), 15 mixed reloads under 16
  concurrent GET / workers (8 hot compiles, 7 literal patches) with 3,962
  requests, 0 bad responses and 14 editions seen; failed build kept generation
  1 serving and recovered in 208 ms (rebuild 194.6 ms), route add/remove
  194/187 ms, controller edit then route add/remove 140/204/210 ms, rapid saves
  converging in 221 ms, 30 generations on one host pid with same-host/all-hot-
  slot indirect evidence and +1.05 MiB working / +1.09 MiB private host memory,
  and duplicate-route failure keeping generation 84 serving and recovering in
  487 ms (post-recovery route add 492 ms).
- **Clean route run at `8584291`.** Detect 3.0, rebuild 176.9 (hot compile
  175.8), swap 6.2, request 4.0 ms, total 191.2 ms against 496.5 ms fallback;
  seven hot-path trials, all page and route checks pass; routes unchanged.

The `9665c00` pass hardens the pass-10 literal fast path and records the
then-current runs:

- **Literal guard and COFF checks hardened.** The guard now accepts only direct
  `const NAME: &str = "...";` initializers whose constant is passed only as a
  bare runtime argument, rejects raw CR/LF, and rejects other const/static
  items, const functions/blocks, patterns, attributes, local macros and
  method/index uses that could freeze a value at compile time. The CLI object
  patch requires exactly one matching `.rdata` descriptor whose symbol is the
  zero-offset section base and rejects overlap between payload and descriptor
  spans. Unit tests cover the guard cases and malformed-object descriptors.
  Clean controller run: 8.0 / 1.6 / 4.0 / 15.0 ms, total 29.1 ms (trial 1
  176.1 ms rustc rebuild; trials 2-7 1.5-2.1 ms literal patch; two-frame
  diagnostic 31.0 ms); all five gate rows and both safety checks pass.
- **Harness evidence, nine-phase soak and routes.** `measure.mjs` enables
  `IRON_DEV_TIMING=1`, records `rebuild_path`/`hot_compile_ms`/
  `literal_patch_ms` per trial, and polls `/__hotreload/status` for the settled
  failed-build error so the hot-slice retry timing line cannot race the check.
  `benchmarks/reload/soak.mjs` now alternates rustc hot compiles and literal
  patches during concurrent traffic: 5,189 requests, 0 bad responses, 14
  editions seen (8 hot compiles, 7 literal patches), 15 unloaded controller
  reloads median 195 ms (rebuild 181.4 ms), 15 literal reloads median 9 ms
  (rebuild 1.7 ms, patch 0.3 ms), failed build recovery in 182 ms, route add/
  remove 208/214 ms, controller edit then route add/remove 221/217/212 ms,
  rapid saves converging in 351 ms, 30 generations (15 hot compiles, 15 literal
  patches) on one host pid with +1.66 MiB working / +2.21 MiB private, and
  duplicate-route failure keeping generation 84 serving and recovering in
  485 ms (post-recovery route add 496 ms).
- **Clean route run at `9665c00`.** Detect 3.0, rebuild 184.1 (hot compile
  183.0), swap 6.6, request 4.0 ms, total 199.5 ms against 481.3 ms fallback;
  seven hot-path trials, all page and route checks pass.
- **Not changed.** General non-literal controller compiles still use captured
  rustc at roughly 180-210 ms depending on host noise; the earlier type-erasure,
  `opt-level=1`, frontend tuning and unstable-flag probes gave no stable win.
  Routes still compile on rustc.

The `0d491d0` pass introduced:

- **Guarded literal fast path (hardened in `9665c00`).** Same-length plain
  string-literal controller edits patch cached action-object `.rdata` bytes
  after a byte-exact guard outside literals and a COFF relocation/descriptor-
  length/overlap check; anything else runs captured rustc. Clean controller run
  at `0d491d0`: 8.0 / 1.6 / 3.9 / 17.0 ms, total 30.5 ms (trial 1 181.1 ms
  rustc rebuild; trials 2-7 1.5-2.0 ms literal patch; two-frame diagnostic
  31.0 ms); all five gate rows and both safety checks pass.
- **Harness evidence and soak harness.** `measure.mjs` now enables
  `IRON_DEV_TIMING=1`, records `rebuild_path`/`hot_compile_ms`/
  `literal_patch_ms` per trial, and polls `/__hotreload/status` for the settled
  failed-build error so the hot-slice retry timing line cannot race the check.
  `benchmarks/reload/soak.mjs` is a reproducible local soak: 15 unloaded
  controller reloads median 221 ms (rebuild 207.6 ms), 15 literal reloads
  median 9 ms (rebuild 1.7 ms, patch 0.2 ms), 8,627 concurrent requests through
  15 reloads with 0 bad responses and 16 editions seen, failed build kept
  generation 1 and recovered in 179 ms, route add/remove 244/229 ms, route add/
  remove after a controller edit 226/226 ms, rapid saves converging in 409 ms,
  30 generations (15 hot compiles, 15 literal patches) on one host pid with
  +1.84 MiB working / +2.34 MiB private, and duplicate-route failure keeping
  generation 84 serving with `/about` 404 and recovering in 592 ms (post-
  recovery route add 577 ms).
- **Clean route run at `0d491d0`.** Detect 3.0, rebuild 187.3 (hot compile
  186.2), swap 6.7, request 3.0 ms, total 201.6 ms against 501.6 ms fallback;
  seven hot-path trials, all page and route checks pass.

The `58874fa` pass adds (with follow-up fixes in `3d6be46` and `b75d0ca`):

- **Router registration split.** `Router::register_with<C>` is a small generic
  wrapper around the non-generic `register_handler` core, so route setup is
  not monomorphized per controller type. Route-slice scratch probe: 194.3 ms
  median, down from 236.2 ms; clean route benchmark at `b75d0ca`: rebuild
  188.8 ms (hot compile 187.5), total 206.1 ms, down from 238.3 and 253.7 ms
  at `9998387`; full plugin fallback 505.9 ms, down from 554.2 ms (earlier
  clean run at `3d6be46`: 202.8 ms against 500.1 ms). Controller compile time
  is unchanged.
- **Thin-host scaffold cache and slot ordering.** The host caches the mapped
  scaffold image after the first hot activation and reuses it (local soak:
  30 generations on one host pid on the hot-slot path, indirect evidence only;
  no direct cache-hit log); the library stays in
  `Host.libraries` for the host lifetime. It sets the route slot before the
  scaffold build, restores the previous route slot through a drop guard on any
  build or prepare failure, and validates and writes action slots only after
  build and prepare succeed, immediately before the generation swap. Failed
  activations leave the old generation and action slots untouched; unit tests
  cover the rollback guard and no-partial-write validation. Action and route
  slots are process-wide, so an in-flight old-generation request that has not
  reached its action yet can dispatch through the newest slots.
- **Soak stability (local, not in CI).** 15 controller reloads median 208 ms
  (min 189, max 242, including the poll), 4,258 concurrent requests through
  swaps with 0 bad responses, a failed build keeping old generation 21 and its
  edition with the compiler error reported (recovery 191 ms), route add/remove
  200/208 ms with `/about` flipping 404/200/404, rapid saves converging on the
  last edit, a duplicate-route draw failure keeping the old generation serving
  without installing the new route and recovering, and a route edit after a
  controller edit; memory grew 6.57 MiB working / 7.41 MiB private across 30
  generations.
- **Clean controller run at `58874fa`.** 2.0 / 187.1 / 4.1 / 14.0 ms, total
  210.8 ms (two-frame diagnostic 30.0 ms); all five gate rows and both safety
  checks pass. Host variation moves rebuild and paint by several milliseconds
  between runs.
- **Route benchmark fix (`3d6be46`, `b75d0ca`).** `routes.mjs` scans the stderr
  timing line from the detect line onward and checks again after the measured
  request with a 50 ms grace window, so separate stdout and stderr delivery
  cannot mark a hot rebuild as a fallback and cannot inflate `request_ms` or
  `total_ms`.
- **Not adopted.** Controller type erasure, `opt-level=1`, frontend job tuning
  and unstable rustc flags gave no stable controller-slice win; loading `iron`
  metadata (~40 ms) plus frontend, MIR, mono and codegen keep the controller
  slice near 190 ms.

The `fcfd795` pass added (with the probe change from `b2cb2bd`):

- **First-frame paint probe.** `paint_ms` is a 0 ms timer after the first
  animation-frame callback following the DOM change (after that frame's
  renderer paint; display presentation is not observable from the page); the
  old two-frame value is the diagnostic `paint_two_frames_ms`. The official
  paint wait no longer waits for the diagnostic, the diagnostic is read
  best-effort after paint, and probe stamps carry their expected edition.
  Clean run: 2.0 / 181.0 / 4.0 / 9.0 ms, total 195.7 ms (two-frame diagnostic
  24.0 ms), all gate rows and both safety checks pass.
- **Recorded-results gate.** `gate.mjs --latest` checks the newest recorded
  `results/<commit>.json`; the new `reload` job in `.github/workflows/ci.yml`
  runs `gate.test.mjs` and gates the latest recorded clean run. The live CI
  benchmark and gate landed later for card A2-08.
- **Metadata and legacy label.** Result metadata now describes the persistent
  thin host and the supervised restart fallback; the
  `examples/reference/bench/measure.mjs` script keeps the historical two-frame
  definition and is labelled as such.
- **Not adopted.** Changed-source compile probes rejected `codegen-units=1` for
  hot slices (221.1 vs 189.4 ms controller, 278.1 vs 239.8 ms routes, 7 samples
  each) and cgu 6/8/11/16 gave no controller-slice win. Incremental helped
  routes (239.8 vs 272.0 ms) and was near neutral on the controller slice
  (189.4 vs 192.6 ms), so it stays. Removed an unused `mut` warning in the
  embedded host source.

The `38125f3` pass adds:

- **Pruned hot-slice search path.** Hot compiles (controller and routes
  slices) get one flat `hot_deps` directory of hard links to every dependency
  `.rmeta`, plus the direct extern, proc-macro and native directories, so rustc
  no longer scans every dependency directory for each compile. Interleaved
  scratch probe: 142.7 vs 171.5 ms median (7 samples each).
- **Host-owned slots and the route-table hot slice.** The host owns the slot
  tables and exports `__iron_hot_slot` and `__iron_hot_routes_slot`. Setup
  also compiles `routes.rs` as a hot slice; a routes-only edit sends an
  `IRONRT01` payload with the route objects and, when action slots are not
  current, the cached hot action objects, and the host remaps both so controller
  actions stay alive after a route edit. Once action slots are current (pass
  15), route payloads omit action objects and the host keeps the active slots.
  Controller edits still send `IRONHOT1`. Routes compile/read/parse/preflight
  failures and an empty cache fall back to the full plugin.
- **Route benchmark.** `benchmarks/reload/routes.mjs` toggles `/about` in
  `routes.rs` for seven trials and runs one `models/mod.rs` edit through the
  full plugin fallback for comparison
  ([`benchmarks/reload/ROUTES.md`](benchmarks/reload/ROUTES.md),
  [`benchmarks/reload/results/routes-9998387.json`](benchmarks/reload/results/routes-9998387.json)).
- **Limits.** The hot slice handles one simple controller and `routes.rs`
  (only aliased pub modules); other edits use the full plugin and disable the
  hot path for the session. Full rebuilds still run rustc codegen and
  `rust-lld`; paint remains at the double-rAF floor and over its 20 ms budget;
  images with real TLS data use `LoadLibraryW`; later generations still reuse
  `from_services`, `routes::draw` and `migrations::all`, so setup done directly
  in `build()` beyond those services is not re-run. Official result at
  `38125f3`: 9.0 / 182.1 / 4.2 / 32.0 ms, total 228.6 ms.

The `0ed78dc` pass added:

- **Direct in-memory hot-slice mapping.** The scaffold exports `__iron_hot_slot_N`
  dispatch slots and the expanded controller compiles action wrappers
  (`__iron_hot_action_N`). A watcher thread reads the object files while rustc
  closes them, hiding the first-read scan behind rustc's exit tail; the CLI
  preflights the COFF objects against host exports and runtime symbols, packs
  the scaffold and objects, and POSTs `/__iron_dev/activate_hot` with
  `skip-prepare|`. The host maps the objects directly into executable memory
  near the host module (sections, relocations 1/3/4, import slots, jump thunks,
  sorted `.pdata` with `RtlAddFunctionTable`, section protections), patches the
  slots, and calls the scaffold build. Hot edits no longer spawn `rust-lld`.
- **Fallback and safety unchanged.** Guard failures, compile failures, COFF
  parse/preflight failures and unsupported sections/relocations fall back to
  the full plugin path; a compile failure keeps the old generation and retries
  the full plugin. If the host rejects a hot activation after CLI preflight
  (mapping, allocation or slot failure), the old generation stays serving while
  the CLI rebuilds and activates the full plugin once and disables the hot path
  for the session; non-controller edits also disable the hot path; old hot
  images stay mapped.
- **Not adopted.** Unstable `-Z` flags were rejected. Hot `cdylib`/`staticlib`/
  `bin` variants dropped controller code or changed the crate disambiguator.
  `--emit=obj=-` avoids object files but forces `codegen-units=1` and compiles
  ~40-50 ms slower. Linker flags such as `--icf`, `--strip-all`, `--gc-sections`
  and minimal system-library sets gave no reliable win.
- **Limits.** The hot slice handles one simple controller and falls back to the
  full plugin otherwise. Full rebuilds still run rustc codegen and `rust-lld`;
  paint remains at the double-rAF floor and over its 20 ms budget; images with
  real TLS data use `LoadLibraryW`; later generations still reuse
  `from_services`, `routes::draw` and `migrations::all`, so setup done directly
  in `build()` beyond those services is not re-run. Official result at
  `0ed78dc`: 8.0 / 173.7 / 3.5 / 27.0 ms, total 211.3 ms (inside the 270 ms
  total budget and inside the 200 ms rebuild budget; paint remains over 20 ms).

The previous pass (`77b751f`) added:

- **Guarded controller hot slice.** Setup discovers one simple controller,
  compiles a scaffold against the app's captured `rmeta` and warms an incremental
  compile. A controller-only edit (checked against a `src/` snapshot; same type,
  struct block and action signatures) expands `#[iron::controller]` into the
  plain `iron::Controller` impl, compiles it to objects at `opt-level=0`,
  `codegen-units=5` and links it before the scaffold rlib with
  `--allow-multiple-definition`. Any other edit or unsupported shape falls back
  to the full plugin and disables the hot path for the session. Hot activation
  sends `skip-prepare|`, so `prepare` is not re-run and the host's services stay
  alive.
- **Object-only full plugin.** The fallback plugin uses `--emit=obj` with
  `codegen-units=11` (was `metadata,link` with cgu 16), keeping
  `opt-level=1`, fast-isel, debug-assertions off and the entrypoint `.def`.
- **Named-pipe bytes and manual PE loader.** `rust-lld` writes the DLL to a
  per-generation named pipe and activation POSTs raw bytes to
  `/__iron_dev/activate_bytes`; the host maps the PE image by hand, falls back
  to `LoadLibraryW` if needed, and keeps old images mapped. Corrupt/missing
  bytes keep the old generation. Chunked request bodies still return 501.
- **Second tournament (six scratch contenders).** Adopted `hot-slice-2`
  (guarded slice, save→HTTP 244.8 ms in scratch), `rustc-tuner-2` (full plugin
  object emit, build 402.4 vs 445.3 ms), and `reflective-loader` (activation
  3.2 vs 21.7 ms, link 57.8 vs 67.0 ms). Skipped `framework-host` (real
  iron/axum server needed build-hash-specific axum/tower extern paths);
  `stability-matrix` passed 73/73 checks on HEAD `470e6d7`; `watcher-paint-2`
  found watcher near its ~4 ms floor and no paint gain from SSE-pushed HTML, so
  watcher and paint are unchanged.
- **Audit hardening (`77b751f`).** A hot compile failure now retries the full
  plugin, so valid controller edits that use crate-root items missing from the
  hot scaffold compile and serve instead of showing false errors; only real
  compiler errors fail the build. The manual PE loader routes images with
  non-boilerplate TLS data to `LoadLibraryW`, while the standard zero Rust GNU
  CRT TLS template stays on the manual fast path. The fallback temp file is
  removed when possible. Debug assertions and overflow checks stay off in the
  dev-only hot/full plugin builds.
- **Limits.** The hot slice handles one simple controller and falls back to the
  full plugin otherwise. Full rebuilds still run rustc codegen and rust-lld;
  paint remains at the double-rAF floor; images with real TLS data use
  `LoadLibraryW`; later generations still reuse `from_services`,
  `routes::draw` and `migrations::all`, so setup done directly in `build()`
  beyond those services is not re-run. Official result at `77b751f`:
  2.0 / 220.4 / 1.0 / 24.0 ms, total 245.0 ms (inside the 270 ms total budget;
  rebuild and paint remain over their individual budgets).

The previous pass (`cf6cbc4`) added:

- **Rebuild replay.** On the fast `cargo rustc --bin` path, `iron dev` sets
  itself as `RUSTC_WRAPPER` (hidden early mode in the `iron` executable) and
  records the app package's own `lib` and `bin` rustc invocations: exact
  arguments, directory and environment, excluding wrapper variables and
  `CARGO_MAKEFLAGS`. When only `src/**/*.rs` changed, the loop replays those
  invocations directly instead of starting cargo, parses rustc's JSON
  diagnostics for the terminal and overlay (ANSI stripped for overlay text),
  and deploys the linked binary from the JSON artifact message to
  `target/debug/<package>` (hard link, copy fallback). Manifest, config or
  `.env` edits, missing or unusual snapshots, a configured compiler wrapper
  (env, `.env`, or cargo config), a custom `[[bin]]` or
  `IRON_DEV_NO_FAST_LINKER=1` run cargo instead; cargo recaptures when it
  compiles the app units, otherwise the next Rust edit falls back to cargo
  until a capturing build. A replay compile error leaves the old child serving
  and reports the compiler tail in the overlay.
- **Audit hardening.** A snapshot whose binary references the package's own
  library artifact via `--extern` is rejected unless the library invocation
  was captured, so a lib-less snapshot cannot serve a stale rlib. Snapshots
  live under `target/debug/.iron-dev-replay-<package>` with owner-only
  permissions on Unix (0700 directory, 0600 files) instead of the system temp
  directory, and clear on the next capturing cargo build. Capture is skipped
  when a compiler wrapper is configured through env, `.env`, or cargo
  config/`CARGO_HOME`, and internal wrapper variables are set after `.env`
  application so `.env` cannot replace them.
- **App `debug=0` profile override.** The fast build adds
  `--config profile.dev.package.<package>.debug=0`, dropping debug info for the
  app crate's library as well as the stripped final binary without changing
  dependency profiles. The reference app crate recompiles once when switching
  between `iron dev` and a plain cargo build. Rebuild falls from 1,568.3 ms to
  915.6 ms (~42%) and total from 1,841.5 ms to 1,192.6 ms (~35%).
- **Previous pass retained:** final-unit `-C strip=symbols -C debuginfo=0`, the
  in-place body swap for script-free pages with `dom_update_ms`, and the fixed
  readiness early-exit check.

Detect (8.0 ms), rebuild (173.7 ms) and swap/warm (3.5 ms) meet their budgets,
and total (211.3 ms) meets the 270 ms bar; paint (27.0 ms) is over 20 ms. The
thin host, manual PE loader and guarded controller slice removed the executable
restart scan and fresh DLL disk load scan, and the hot slice now maps objects
directly in the host instead of spawning `rust-lld`. Rustc compiling the hot
controller (~170 ms) is now the main rebuild cost; paint is close to the 17-33 ms
double-rAF floor at 60 Hz even though the text reaches the DOM in 4.0 ms. The
in-process `cdylib` swap is a different path measured in `HOT_RELOAD.md`.

### Reload speed experiments (2026-12-16)

These were tested on this host during the speed passes; the cargo bypass was
adopted, the rest were not:

| Experiment | Result | Why not adopted |
|---|---|---|
| Cargo bypass and app debug override | Real-edit cargo rebuild median 1,620 ms baseline vs 1,509 ms with `profile.dev.package.reference.debug=0` (1,580-1,600 ms for other profile tweaks); direct exact rustc replay 1,120 ms baseline and 1,022 ms with debug=0 (cargo overhead 450-550 ms; reference lib ~599 ms, bin ~478 ms). Exact args including `--json`/error-format, cwd and env kept the incremental cache; dropping `CARGO_MAKEFLAGS` was safe | Adopted in `iron dev`: package debug override on the fast path and hidden `RUSTC_WRAPPER` capture plus direct replay for source-only edits; harness rebuild fell 1,568.3 → 915.6 ms |
| Thin-plugin host (adopted) | Host exports the statically linked framework/app symbols; plugin is compiled from app sources + generated entrypoint and linked with rust-lld against a reduced import lib. Contender A cut plugin to 168,448 B and activation to 21.7 ms; integrated thin host rebuild 409.8 ms + activation 24.6 ms | Adopted for source-only edits on Windows GNU with replay/restart fallback. Host compiled once from captured binary invocation; old DLLs stay mapped; PE export cap avoided by exporting only host symbols the plugin needs and plugin entrypoints only |
| Direct cached-link exe (contender B) | Cache binary objects + lld response file, relink only the changed library directly: build 515.8 ms vs 729.5 ms baseline; swap 238.0 ms; total 756.3 ms (5-trial median) | Not adopted: slower than the thin host, Windows-GNU-only link-plan cache with invalidation/fallback needs |
| Hot-slice controller plugin (contender C) | Prebuilt scaffold + recompile only `controllers/home.rs` + models alias: compile 173.3 ms + link 61.5 ms + activate 24.6 ms = 263.4 ms total; setup base compile 149.6 ms, import lib 620.3 ms | Superseded by the guarded hot slice in pass 5 (adopted with parser/guards and full-plugin fallback); setup import library is refreshed only on link failure |
| Thin-plugin DLL spike | Synthetic tiny DLLs fresh-load in 0.6-2.4 ms (28 KB 0.7 ms; 873 KB std 1.2 ms; 1.92 MB 0.9 ms in a long-lived host). Host-exe exports + plugin `cdylib` imports work on Windows GNU (`--export-all-symbols` → dlltool import lib; plugin called a host export and returned 105); framework Rust `dylib` + import lib also works; full reference `cdylib` is 10.1 MB and 249.5 ms fresh load | Superseded by the thin-plugin host above; full `cdylib` is not used |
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

The harness is a baseline; the CI job `reload` gates both the latest recorded clean run and a fresh live run through `bun benchmarks/reload/gate.mjs --run --playwright-dir DIR` on `windows-latest` with the Windows GNU toolchain.

## Hot reload cold DLL warm step (2027-01-02, `perf/single-identity-hash`)

The cold-open cause is the first data-access open of a freshly built DLL on
Windows. The OS filter/antivirus scan and cache fill take about 210-250 ms in
that open; reading and hashing the 20 MB fixture after the open takes about
6 ms. An attributes-only open takes 0.04 ms and does not trigger the scan.
The hot reload watcher therefore starts a best-effort background warm read
when a watched DLL changes: one bounded worker thread opens the file with
read/write/delete sharing, reads it once, and closes the handle. The reload
path never joins or locks on it.

Measured on the Windows reference host with a fresh copy of the 20 MB demo
fixture (5 runs per series): first data-access open mean 232.1 ms (212.0-253.6
ms); identity hash mean 223.3 ms; raw `LoadLibrary` mean 235.5 ms; first swap
without warm mean 239.7 ms (runs 229.8, 251.9, 232.2, 237.0, 247.8 ms) and a
second no-warm series mean 234.4 ms (240.6, 243.4, 224.9, 242.2, 220.7 ms).
With the watcher's warm step started right after the copy and given 300 ms
head start, the first swap mean was 21.6 ms (20.4, 18.6, 24.7, 24.7, 19.6 ms).

The real swap demo (`cargo run -p hotreload-cabi --example warm_demo
--all-features`) builds the example Hyper guest twice, loads the first build
cold, then performs 10 swaps between the two builds:

- without warm: 257.8, 11.7, 9.8, 8.8, 9.3, 9.2, 9.7, 9.4, 9.6, 10.1 ms
  (mean 34.6 ms);
- with warm: 20.1, 11.6, 9.4, 11.0, 9.0, 9.1, 9.8, 9.2, 9.3, 9.3 ms
  (mean 10.8 ms).

The first swap gain depends on how early the changed DLL is seen: the demo
gives the warm step a 300 ms head start after the plugin copy before starting
the reload. With less head start, the first swap gain is smaller.

## Override

A reviewed regression can be accepted for one CI run with a reason:

```bash
node scripts/perf-budget.mjs --override "temporary allocator experiment"
```

`PERF_BUDGET_OVERRIDE` does the same in CI. The reason is written to the console
and to the JSON. Do not make the override permanent; change the budget in a
reviewed commit if the new cost is deliberate.

## Not covered yet

This pass covers the request, allocation, auth, fixed-rate load, release CLI
binary size, cold-start and DB-backed fixture latency paths. The reload bar
is recorded in `benchmarks/reload/README.md` and checked by
`benchmarks/reload/gate.mjs` against the rows in this file; the `reload` CI
job gates both the latest recorded clean run and a fresh live run (see
`benchmarks/README.md`). Still not covered: jemalloc (does not link on this
Windows host), PGO/BOLT and musl artifacts (non-Windows or long runs),
cross-machine capacity claims, and the 30-day fuzz/Miri/Kani campaign.

## Limits

- The CI job runs on Linux. The local reference values above are from Windows;
  use the Linux job for the shared budget.
- The binary size check reads the file the script is pointed at. CI measures
  the Linux executable; the Windows release number (6,831,104 bytes after the
  scaffold nav link) is the recorded reference and sizes differ by target.
- The cold-start and DB fixture checks use the small `crud-auth-upload-v1`
  fixture (20 posts, one user) on the same host as the load client. They are a
  regression guard, not a capacity claim; single cold-start trials on this
  shared host can stall by 5-8x, so the five-trial median is the metric.
- The request and allocation benches run in one process. They measure the
  framework path, not a database or a network round trip.
- The load benchmark's client and server share one host, so its throughput is a
  lower bound. Its RSS and CPU numbers belong to the separate server process.
- The allocator feature names are `bench-jemalloc` and `bench-mimalloc`. They
  are benchmark-only and mutually exclusive; normal builds use the system
  allocator.
