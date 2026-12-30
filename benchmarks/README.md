# Benchmark baseline and A/B results

The `README.md` performance history stays as the published record. This
directory records the final measured baseline, a reproducible load test and the
Phase 0 allocator and accept-loop A/B. Do not replace a published baseline with
a single new run; this final baseline is backed by the committed harness and
raw results.

## Final measured baseline

On the Windows reference host, after the final allocation pass:

| Measurement | Value |
|---|---:|
| Routed `GET /`, prebuilt router | 2.37 µs |
| Iron overhead over bare axum | 1.28 µs |
| Routed allocations | 19.00 allocations, 4,837 bytes |
| Load, logging off, fixed 20k/s | 48.7 µs p50, 130.8 µs p99 |
| Working set after load | 8.0 MiB |

The 2026-12-25 pass at commit `47d9d457` measured 2,372.7 ns routed, 1,092.5 ns
bare axum, 1,280.2 ns overhead and 19.00 allocations / 4,837 bytes. Before the
pass at `f3552407` the same harness measured 3,407.4 ns routed, 2,295.9 ns
overhead and 23.00 allocations / 11,969 bytes. Raw request and allocation runs:
[request](results/2026-12-25-windows-request.txt),
[alloc](results/2026-12-25-windows-alloc.txt).

A later 2026-12-25 route-table pass at `33aabc40` re-ran the same harness:
2,425.8 ns routed (1,105.4 ns bare axum, 1,320.4 ns overhead), 19.00
allocations / 4,869 bytes, all within the 2.5 µs / 1.5 µs / 20 / 5,500
targets; the published baseline above stays from `47d9d457`.

The 2026-12-25 full-plugin and generic-worker route-table pass at `591f998b`
added the swap benches. `cargo bench -p iron-framework --bench request --
--filter "route"` measured route table swap **1,302.1 ns/op** against router
rebuild **7,217.6 ns/op**; `cargo bench -p hotreload-axum --bench route_table`
measured swap **118.3 ns/op** against router rebuild **25,521.0 ns/op**. Raw
runs: [route swap](results/2026-12-25-windows-route-table-swap.txt),
[hotreload route table](results/2026-12-25-windows-hotreload-route-table.txt).

The 2026-12-25 Actix browser-route pass at `7cf1821c` re-ran the same harness on
the same host and kept the numbers: 2,428.3 ns routed (1,092.7 ns bare axum,
1,335.6 ns overhead), 19.00 allocations / 4,869 bytes; the perf-budget gate
passed with `--skip-auth --skip-load`.

The 2026-12-25 Poem browser-route pass at `40b71f79` re-ran the same harness on
the same host: 2,506.8 ns routed (1,100.1 ns bare axum, 1,406.7 ns overhead),
19.00 allocations / 4,869 bytes; the perf-budget gate passed with `--skip-auth
--skip-load`. Routed was 0.3% over the 2.5 µs Research target on that run; an
earlier run measured 2,525.8 ns routed (1,071.5 ns bare axum, 1,454.3 ns
overhead) and `iron-framework` is unchanged.

The 2026-12-25 Rocket browser-route pass at `f3447184` re-ran the same harness
on the same host, which was slower and noisy on that run: routed `GET /`
5,937.5, 5,891.9 and 7,853.2 ns (bare axum 2,975.6, 2,926.1 and 3,146.5 ns;
overhead 2,961.9, 2,965.8 and 4,706.7 ns), 19.00 allocations / 4,869 bytes.
The perf-budget gate failed the routed ceiling on all three runs (5,000 ns) and
the overhead ceiling on the third (3,500 ns); allocations and bytes passed.
The bare axum baseline also ran 2.7-2.9x slower than the Poem pass, and
`iron-framework` is unchanged.

The load figure uses the corrected fixed-rate client (`fc355492`): the bench
worker now sleeps for long waits and spins for the final scheduling window
(1 ms on Windows, 100 µs elsewhere). The earlier sleep-scheduled client woke
about 0.46 ms late on Windows and sent overdue requests in bursts; its 97.8 µs
p50 run stays at
[load](results/2026-12-25-windows-load.json) as the record of that method.
With the corrected client the Windows reference host measured system + iron at
48.7 µs p50 / 130.8 µs p99 and system + axum at 49.0 µs p50 / 94.6 µs p99
(three repeats each, 8.0 MiB, no errors); see
[load precise](results/2026-12-25-windows-load-precise.json). No server
request path changed.

The published brief rounded the pre-pass allocation count to 27 allocations and
7,067 bytes. The earlier raw fixed-rate baseline from this tree is
[`results/2026-12-12-windows-baseline.json`](results/2026-12-12-windows-baseline.json).
It used the `axum::serve` path because that was the benchmark server before
this work. It is one run, not a capacity claim.

## Network ORM point reads

The PostgreSQL and MySQL adapters now use a schema cache, a prepared-statement
cache and a bounded pool. The same `find` workload measured 10.60 ms to
0.135 ms p50 on PostgreSQL and 423.77 ms to 0.878 ms p50 on MariaDB. The
method, raw samples and reproduction command are in
[`results/2026-12-13-network-orm.md`](results/2026-12-13-network-orm.md).
These are local diagnostic numbers, not a production capacity claim.

## Reload bar

[`reload/measure.mjs`](reload/measure.mjs) measures the four stages of the
270 ms reload bar on `examples/reference` through `iron dev --refresh`.
At commit `109abf9` the clean seven-trial medians were 4.0 ms detect (within
the 40 ms budget; raw 3-10 ms plus shared-host outliers at 53 and 67 ms),
2.1 ms rebuild (within the 200 ms budget; trial 1 was 180.3 ms on the persistent
controller worker because the literal length changed, and trials 2-7 were
1.7-2.6 ms on the hardened guarded literal fast path with 0.2-0.4 ms literal
patch), 1.6 ms swap/warm/first request (within the 10 ms budget) and 10.0 ms
paint (within the 20 ms budget; first-frame probe after the frame's renderer
paint, with the old two-frame value as the diagnostic 25.0 ms), total 30.3 ms
(within the 270 ms total budget); all five gate rows and both safety checks
pass. Pass 15 cut host activation with binary-search PE export lookup and route
payloads that omit unchanged action objects once action slots are current (the
CLI confirms activation before setting the flag and resets it on error or
fallback); compile-flag probes were measured and rejected, so hot-slice compile
rebuild is unchanged. General non-literal controller compiles run warm on the
worker at about 130-157 ms (soak unloaded compile median 149.8 ms at `8b7d1d1`,
131.8 ms at normal priority; rebuild 133.0 ms at `1a95111`), down from the
roughly 180-210 ms fresh-rustc floor. Pass 16 at `8b7d1d1` extends hot slices to
every simple controller listed in `src/controllers/mod.rs` with shared slots, accepts decoded escaped and raw
string literals on the literal path, reports failed controller compiles
without a full-plugin retry, defaults workers to above-normal priority, and
stops idle workers after five minutes. The clean ten-phase soak
[`reload/results/soak-8b7d1d1.json`](reload/results/soak-8b7d1d1.json) passed:
15 unloaded controller reloads median 157 ms (rebuild 152.0 ms, compile
149.8 ms), 15 literal patches median 6 ms, failed controller edit 884 ms with
no full-plugin retry and 241 ms recovery on the prestarted worker, route
add/remove 161/147 ms, 30 generations with combined host+worker memory
+3.62 / +2.49 MiB and same worker PIDs, idle worker stop/restart at 10 s
(8.8 s observed) with `GET /` still at 200, 3,095 concurrent requests and 0 bad
responses through 8 hot compiles (201.8 ms loaded vs 149.8 ms unloaded, ratio
1.35) and 7 literal patches. The normal-priority comparison
([`reload/results/soak-normal-8b7d1d1.json`](reload/results/soak-normal-8b7d1d1.json))
recorded 186.8 ms loaded vs 131.8 ms unloaded (ratio 1.42), 3,562 requests and
0 bad. The route-edit benchmark [`reload/routes.mjs`](reload/routes.mjs) at
`8b7d1d1` measured total 147.5 ms median (detect 3.0, rebuild 139.1, compile
138.0, swap 1.4, request 4.0 ms) against 545.9 ms for one full plugin fallback
edit, all 7 trials hot ([`reload/results/routes-8b7d1d1.json`](reload/results/routes-8b7d1d1.json);
pass 15 at `0511ae3` measured 148.0 ms against 531.8 ms). Method and raw trials:
[`reload/README.md`](reload/README.md),
[`reload/ROUTES.md`](reload/ROUTES.md),
[`reload/results/109abf9.json`](reload/results/109abf9.json) and
[`reload/results/soak-1a95111.json`](reload/results/soak-1a95111.json). Earlier
clean runs are in `reload/results/`. These are local Windows reference-host
runs; the live CI Reload gate passed on 2026-12-20 in run `50629977150` (job
`156226328109`, commit `f4d513c`) with live medians 1.0 / 1.3 / 1.5 / 10.0 ms,
total 12.9 ms vs 270 ms, both safety checks and the `reload-live` artifact;
A2-08 is closed.

Routes as data have their own benchmark, [`reload/routes.mjs`](reload/routes.mjs).
It adds and removes `/about` in `examples/reference/routes.iron` through
`iron dev --refresh --skip-prebuild`. A clean seven-trial run at `3073d93d` on
2026-12-26 measured total 5.5 ms median (detect 2.0, load/swap 0.5, request
3.0) against 313.9 ms for the full-plugin fallback; `cargo bench -p
iron-framework --bench request -- --filter route` at `3073d93d` measured route
data build 16,706.1 ns/op and apply 16,878.5 ns/op. Raw runs:
[reload](results/2026-12-26-windows-routes-data-reload.json),
[request](results/2026-12-26-windows-routes-data.txt). A clean re-run at
`6408bae7` on 2026-12-29 measured total 6.7 ms median (detect 2.0, load/swap
0.7, request 4.0; range 6.6-8.7) against 550.2 ms for the full-plugin fallback
(detect 14, rebuild 531.5, swap 4.7), with route data build 16,887.1 ns/op and
apply 17,543.2 ns/op on the same host. Raw runs:
[reload](results/2026-12-29-windows-routes-data-reload.json),
[request](results/2026-12-29-windows-routes-data.txt). No perf-budget gate
runs for this lane.

## Harness

```sh
node scripts/bench-harness.mjs --allow-unavailable
```

The harness:

- builds the `load` benchmark once for each allocator;
- runs a separate server process for each trial;
- uses 8 keep-alive connections, 40,000 requests per phase and a fixed rate of
  20,000 requests per second;
- waits precisely for each due request: a sleep for long gaps, then a short
  spin for the final scheduling window so Windows timer granularity does not
  bunch requests;
- repeats every variant three times and reports the median;
- records the machine, Rust and Cargo versions, every sample and the deltas.

The default matrix keeps each factor separate:

| Variant | Purpose |
|---|---|
| `system + axum` | The pre-change benchmark path. |
| `system + iron` | The production `iron::server` hyper-util loop. |
| `jemalloc + iron` | Allocator candidate. |
| `mimalloc + iron` | Allocator candidate. |

On a platform where an allocator cannot link, add `--allow-unavailable` to keep
the other results. The harness still records the failed build.

## Phase 0 A/B result

Windows 11, Intel i5-11400, 12 logical cores. Three repeated fixed-rate runs;
the table is the median of the logging-off control phase.

| Variant | p50 | p99 | RSS | p50 vs baseline |
|---|---:|---:|---:|---:|
| system + axum | 98.5 µs | 195.6 µs | 8.0 MiB | baseline |
| system + iron | 99.5 µs | 198.1 µs | 7.9 MiB | +1.0% |
| mimalloc + iron | 98.2 µs | 196.2 µs | 9.0 MiB | -0.3% |

`jemalloc` did not link on this Windows host. `tikv-jemalloc-sys` reported
`could not find native static library jemalloc`. It is not a measured result on
this host.

Decisions:

- **Keep the system allocator.** Mimalloc was 1.3% faster at p50 and 1.0%
  faster at p99 at the median, which is within run variation. Its RSS was 9.0
  MiB at the median against 7.9 MiB for system, and one mimalloc sample used
  13.7 MiB. The memory cost is unstable and the latency change is not a win.
- **Keep the production hyper-util accept loop.** It cost 1.0% at p50 and 1.3%
  at p99 at the median against `axum::serve`. Individual p99 samples overlapped
  heavily, so three repeats on one host do not prove a difference. The
  production loop stays because it supplies the header timeout, buffer cap,
  connection cap and connection-age policy. This is a serving-edge comparison,
  not a single-variable accept-loop comparison: `axum::serve` uses its defaults,
  while the iron branch also applies those production limits.
- **No auth algorithm change.** This work does not touch password, token or
  recovery behavior. The lazy-session change only skips an untouched new
  session at the framework commit point; direct session commits, including the
  auth adapter's, are unchanged.

Raw samples:
[`results/2026-12-12-windows-load.json`](results/2026-12-12-windows-load.json).

## Allocation pass result

After the lazy-session change, a prebuilt target on each route, and shared
controller/action names, the same Windows host measured:

| Measurement | Before | After |
|---|---:|---:|
| Routed `GET /`, prebuilt router | 3.34 µs | 3.19 µs |
| Iron overhead over bare axum | 2.23 µs | 2.04 µs |
| Routed allocations | 26.02 | **20.00** |
| Routed allocation bytes | 6,890 | 6,559 |

The published brief rounds the pre-change count to 27; this tree's pre-change
run measured 26.02.

This meets the 20-allocation target. The 2.5 µs latency target is still open:
the measured 3.19 µs is a 4.4% improvement, not a 25% one. Do not present it as
the 2.5 µs result.

A later header-capacity pass reserved room for the content type and length in
an HTML response. On the same host it measured:

| Measurement | Before | After |
|---|---:|---:|
| Routed `GET /` allocation bytes | 6,559 | **6,119** |
| Routed `GET /` allocations | 20.00 | 20.00 |
| `response html` bytes | 667 | **227** |

The allocation count did not rise. The 5,500-byte target is still open. The
change is in `crates/iron/src/http.rs`; the bench is
`cargo bench -p iron-framework --bench alloc`.

A fresh A/B on this tree kept the allocator decision: system + iron measured
99.0 µs p50 / 194.9 µs p99 at 7.9 MiB, and mimalloc + iron measured 97.6 µs p50
/ 191.4 µs p99 at 9.1 MiB. Mimalloc was 1.4–1.8% faster at the median and used
15% more RSS. That is still within run variation and not worth the memory cost.
jemalloc remains unmeasurable on this Windows host because it does not link.
The raw repeats are in
[`results/2026-12-12-windows-allocator-pass.json`](results/2026-12-12-windows-allocator-pass.json).

The allocation bench is `cargo bench -p iron-framework --bench alloc`; the request bench
is `cargo bench -p iron-framework --bench request`. A new session that no action reads or
changes now skips its cookie, store insert and id. An explicit
`SessionStore::commit` still writes the session, so direct callers keep the old
behavior.

## Budget baseline

The budget uses absolute ceilings in CI, because the GitHub runner class is not
this Windows host. The allocation ceilings are 24 allocations and 7,200 bytes
per routed request; the earlier 32 and 8,000 ceilings only guarded the old
baseline and did not enforce the allocation target. The full run also gates
the release CLI executable at 7,815,552 bytes (75% of the 10,420,736-byte
Windows baseline at `77481805`, the Research 2027 −25% target) and records
its SHA-256; the 2026-12-26 Windows build after the first-run text fix is
6,833,152 bytes (−34.4%; 6,831,104 after the scaffold nav link and
generated-README fix, 6,828,032 after the ORM move, 6,827,520 at the budget
gate, 6,849,536 at the binary-size pass). The script reads
`target/release/iron` (`iron.exe` on Windows) by default; pass `--binary PATH`
or `--skip-binary`, and the CI budget job builds the release CLI first.

The same run now gates the DB-backed fixture server (`crud-auth-upload-v1`,
`benchmarks/frameworks/fixture/iron-budget.mjs`; pass `--fixture-file PATH` to
reuse a JSON run, `--fixture-bin PATH` to pick the server binary, or
`--skip-fixture` to skip and print a notice). The ceilings are 250 ms cold
start, 3 ms browse p50 and 3 ms read p50. Five Windows runs on 2026-12-26 gave
cold-start medians 62.51-124.00 ms (median 89.50 ms), browse p50 0.90-1.56 ms
(median 1.22 ms) and read p50 0.70-1.36 ms (median 0.87 ms); see
[`results/2026-12-26-windows-fixture-budget.txt`](results/2026-12-26-windows-fixture-budget.txt),
[`results/2026-12-26-windows-orm-perf-budget.json`](results/2026-12-26-windows-orm-perf-budget.json)
and the method in [`frameworks/README.md`](frameworks/README.md).

The full gate on this busy host passed on its second run: routed `GET /`
4,845.2 ns, overhead 2,813.7 ns, 19.00 allocations / 4,869 bytes, CLI binary
6,827,520 / 7,815,552 bytes (6,828,032 at the final release rebuild),
`current_user` 1.4 µs, API-token 2.1 µs, cold
start 73.1 ms, browse p50 1.2 ms, read p50 1.1 ms, load p50 148.6 µs / p99
1,101.3 µs / 8.2 MiB, 0 errors. The first run failed only the routed and
overhead ceilings (6,763.1 ns and 3,834.3 ns; load p50 160.2 µs) while every
other row passed; its table is saved at
[`results/2026-12-26-windows-orm-perf-budget-attempt1.txt`](results/2026-12-26-windows-orm-perf-budget-attempt1.txt).

A later full gate on 2026-12-26, after the scaffold nav link and generated
README fix, passed every row with the 6,831,104-byte release binary: routed
`GET /` 2,651.9 ns, overhead 1,498.9 ns, 19 allocations / 4,869 bytes,
`current_user` 1.1 µs, API-token 1.7 µs, cold start 34.8 ms, browse p50 0.7 ms,
read p50 0.6 ms, load p50 52.8 µs / p99 167.6 µs / 8.1 MiB, 0 errors; raw
[`results/2026-12-26-windows-readme-perf-budget.json`](results/2026-12-26-windows-readme-perf-budget.json).

The full gate after the first-run text fix passed every row with the
6,833,152-byte release binary: routed `GET /` 3,250.6 ns, overhead 1,908.2 ns,
19 allocations / 4,869 bytes, `current_user` 1.2 µs, API-token 1.9 µs, cold
start 26.1 ms, browse p50 0.8 ms, read p50 0.6 ms, load p50 63.4 µs / p99
240.3 µs / 8.1 MiB, 0 errors; raw
[`results/2026-12-26-windows-first-run-perf-budget.json`](results/2026-12-26-windows-first-run-perf-budget.json).
A recorded run can be used for the research brief's >5% regression rule on the
same host:


```sh
node scripts/perf-budget.mjs \
  --baseline benchmarks/baseline/2026-12-12-windows.json
```

The reference file is
[`baseline/2026-12-12-windows.json`](baseline/2026-12-12-windows.json). The
script warns when the baseline host does not match the current host. Use a
fresh baseline only after a deliberate, reviewed change.

## Limits

- The client and server share one host. Throughput is a lower bound.
- The fixed rate is a set point, not a capacity test. The p50 and p99 compare
  variants at the same offered load.
- The harness records the runtime that launched it. The saved Windows result was
  produced with Bun 1.4.2, not Node.
- The numbers are not a cross-machine or cross-framework ranking.
- Linux and macOS results come from the CI bench matrix. The green run
  `48988469685` uploaded one artifact per system; this report keeps the Windows
  numbers it measured here.
