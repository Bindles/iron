# Reload budget harness

`measure.mjs` measures the four stages of the 270 ms reload bar on
`examples/reference` through the real `iron dev --refresh` loop. Source-only
edits on Windows GNU go through a persistent thin-plugin host; other edits
fall back to the supervised process-restart path. It is separate from the
in-process `cdylib` generation swap in `crates/hotreload`.

| Stage | Budget | Start | End |
|---|---:|---|---|
| Detect the save | 40 ms | start of the atomic save of the `EDITION` marker | `Restarting: Rust source changed` |
| Rebuild | 200 ms | watcher detects the save | `Built in <n> ms` after the rebuild succeeds (same-length string literal controller edits in a direct const, including escaped and raw `str` literals, patch cached hot objects without rustc; other source-only hot slices compile through persistent controller and route rustc workers on Windows x86_64, covering every simple controller and `routes.rs`; otherwise cargo exits) |
| Swap, warm, first request | 10 ms | build finished | `Ready in <n> ms` after the new generation answers its first `GET /` on loopback (persistent thin host, or the new child on the restart fallback) |
| Paint the change | 20 ms | new generation is ready and the proxy pushes the swap | `Date.now()` in a 0 ms timer after the first animation-frame callback that follows `#edition` showing the new text in headless Chromium (after that frame's renderer paint; display presentation is not observable from the page; in-page markup patch that keeps script state, otherwise a full reload) |

The harness also records two diagnostics with no budget and no part in the
total: `dom_update_ms`, the first time a `MutationObserver` sees `#edition`
with the new text, and `paint_two_frames_ms`, `Date.now()` two animation
frames after `#edition` changes (the paint definition used by earlier runs,
kept for comparison). The official paint wait does not depend on the
diagnostic; the diagnostic is read best-effort after paint and each probe
stamp carries its expected edition so a delayed frame cannot leak forward.

The published run uses the median of seven measured reloads, records the
machine, toolchain, commit and raw trials, and is saved under `results/`.

## Template and stylesheet reload (2026-12-26)

`assets.mjs` drives `iron dev --refresh` on `examples/reference` and toggles
`views/home/index.html.erb` (eyebrow text) and `public/app.css` (a marker
comment). It records save -> watcher line -> first `GET /` or `GET /app.css`
with the new bytes, the same way `routes.mjs` measures the route data lane.
It also checks that no `Restarting:`, `Built in` or `Ready in` line appears,
and that the status reports `change=markup` with `paths: ["/"]` for the
template and `change=style`, `mode=styles` for the stylesheet.

Clean seven-trial run at `4b8ff859` (Windows 11, i5-11400, rustc/cargo
1.100.1, tree clean): template median **30 ms** (detect 26, request 5, range
30-32), style median **42 ms** (detect 38, request 3, range 40-44), combined
median **36 ms** (range 30-44); target <50 ms met. Raw result:
[`../results/2026-12-26-windows-template-css-reload.json`](../results/2026-12-26-windows-template-css-reload.json).
Run it with:

```bash
bun benchmarks/reload/assets.mjs --out benchmarks/results/<name>.json
```

`--skip-prebuild` reuses `target/debug`; `--trials N` sets the trials per lane
(default 7). The run edits only the view and stylesheet and restores both in
a `finally` block.

## Gate status (2026-12-18)

The latest clean run at commit `109abf9` (seven trials, clean tree, branch
`auth/mail-templates`) recorded 4.0 / 2.1 / 1.6 / 10.0 ms, total 30.3 ms,
and passed both safety checks. Raw trials, machine and toolchain are in
[`results/109abf9.json`](results/109abf9.json).

Trial 1 was a length-changing controller edit on the persistent rustc worker
(`rebuild_path: hot-compile`, rebuild 180.3 ms, hot compile 178.4 ms); trials
2-7 changed only the same-length `EDITION` literal and took the guarded
literal fast path (`rebuild_path: literal-patch`, rebuild 1.7-2.6 ms, literal
patch 0.2-0.4 ms). Each trial records `rebuild_path`, `hot_compile_ms` and
`literal_patch_ms`, read from the stderr hot timing line and settled after the
measured request with a 50 ms grace window. The seven-trial median rebuild is
the literal-patch median; the general non-literal controller compile runs warm
on the worker at about 130-150 ms (trial 1 was a shared-host outlier at
180.3 ms here; soak unloaded controller rebuild median 133.0 ms). The literal
guard accepts only direct
`const NAME: &str = "...";` initializers whose constant is passed as a bare
runtime argument and rejects raw CR/LF, other const/static items, const
functions/blocks, patterns, attributes, local macros and method/index uses.
Detect raw trials were 3-10 ms plus two shared-host outliers at 53 and 67 ms;
the median is 4.0 ms. Host activation fell from the `7a2b60d` run: swap/warm
3.5 -> 1.6 ms (raw 1.5-2.2). The host's PE export lookup now binary-searches
the sorted export table, and route payloads omit cached action objects once
action slots are current (route swap 6.1 -> 1.4 ms at `0511ae3`). Rebuild
flag probes (codegen units, incremental off, mir-opt-level) did not show a
clean win on real edits and were not adopted; general hot compile time is
unchanged.

`bun benchmarks/reload/gate.mjs --latest` passes every stage:

| Stage | Budget | Median | Result |
|---|---:|---:|---|
| Detect the save | 40 ms | 4.0 ms | ok (raw trials 3-67 ms; outliers 53 and 67 ms) |
| Rebuild | 200 ms | 2.1 ms | ok (raw trials 1.7-180.3 ms; trial 1 rustc worker outlier, trials 2-7 literal patch) |
| Swap, warm, first request | 10 ms | 1.6 ms | ok (raw trials 1.5-2.2 ms) |
| Paint the change | 20 ms | 10.0 ms | ok (raw trials 6-21 ms) |
| **Total** | **270 ms** | **30.3 ms** | ok (raw trials 14.5-195.9 ms; includes shared-host detect outliers and trial 1 worker rebuild) |

The paint definition changed after a probe review: `paint_ms` records a 0 ms
timer after the first animation-frame callback following the DOM change, the
first point observable after that frame's renderer paint (display
presentation is not observable from the page). The previous two-animation-
frame timestamp stays as the diagnostic `paint_two_frames_ms` (median 25.0 ms,
raw 20-38 ms, in the same run). The budgets, the total formula and the gate
logic are unchanged. Earlier runs used the two-frame definition, so their
paint medians (23.0-51.0 ms) compare with the `paint_two_frames_ms`
diagnostic, not with the new `paint_ms`. The clean run at `38125f3`
(two-frame definition) recorded 9.0 / 182.1 / 4.2 / 32.0 ms, total 228.6 ms,
and failed paint only. The CI job `reload` (`.github/workflows/ci.yml`) runs
on `windows-latest` with the Windows GNU Rust host toolchain, MinGW, Bun and
Playwright 1.55.0 Chromium. It runs `gate.test.mjs`, checks the latest recorded
clean run, and runs the live benchmark through
`bun benchmarks/reload/gate.mjs --run --playwright-dir ...`; the raw result
(`reload-live.json`) and gate report (`reload-gate.json`) upload as the
`reload-live` artifact. The CI runner is GitHub's `windows-latest` host, so
its hardware differs from the Windows reference host; the same absolute
budgets apply. Card A2-08 closed on the first green live CI run (CI run
`50629977150`, Reload gate job `156226328109`, commit `f4d513c`, 2026-12-20:
11 gate tests; live medians detect 1.0, rebuild 1.3, swap/warm 1.5, paint
10.0, total 12.9 ms vs 270 ms; both safety checks; `reload-live` artifact).
Local live
runs use `bun benchmarks/reload/gate.mjs --run --playwright-dir DIR` (or
`bun benchmarks/reload/measure.mjs --playwright-dir DIR`); the published
numbers above remain the Windows reference-host run.

## Pass 16 status (2026-12-18)

Latest clean runs at commit `8b7d1d1` (code commits `1f57efe`, `1e2fe7a`,
`8b7d1d1`; clean tree, branch `auth/mail-templates`, Windows 11, i5-11400,
15.7 GiB, rustc/cargo 1.100.1):

- **Ten-phase soak at `8b7d1d1`** (default above-normal worker priority,
  `worker_idle_ms: 10000`) passed all checks; raw result
  [`results/soak-8b7d1d1.json`](results/soak-8b7d1d1.json). 15 unloaded
  length-changing controller reloads: median 157 ms (rebuild 152.0 ms, compile
  median 149.8 ms, range 134.9-194.7); 15 literal patches: median 6 ms (rebuild
  1.8 ms, patch 0.2 ms; one 70 ms detect outlier); 30-generation memory soak:
  host +1.20 MiB working / +1.52 MiB private, workers +2.42 / +0.97 MiB,
  combined +3.62 / +2.49 MiB, same host and worker PIDs. The two resident
  workers measured about 84.8 MB working set / 33.8 MB private (controller)
  and 61.1 MB / 8.8 MB (routes), about 146 MB together.

- **Failed controller edit and recovery on the prestarted worker.** The broken
  `compile_error!` edit failed in 884 ms with `full_plugin_retry: false`; the
  controller worker was replaced before the error returned
  (`replacement_prestarted: true`), and the next valid edit recovered in
  241 ms on that prestarted worker (rebuild 228.1 ms). Unit
  and Windows E2E coverage now runs a real compile twice on one worker PID,
  checks the compile-error fallback and replacement recovery, and checks the
  missing/corrupt-driver-DLL fallback (including a corrupt DLL that passes
  discovery, spawns, then exits 2 on `LoadLibraryW`, with the session falling
  back to normal rustc). A failed controller compile restores its generated
  file from the last good baseline, and a source revert to that baseline is
  treated as unchanged (keeps the hot plan and worker) rather than a full
  plugin fallback.

- **Concurrent GET load and priority.** Under 16 concurrent `GET /` workers the
  soak sent 3,095 requests with 0 bad responses and 14 editions through 8 hot
  compiles and 7 literal patches; hot-compile loaded median was 201.8 ms
  against 149.8 ms unloaded (loaded/unloaded ratio 1.35). A clean comparison
  run with `--worker-priority normal`
  ([`results/soak-normal-8b7d1d1.json`](results/soak-normal-8b7d1d1.json), clean
  tree) recorded 186.8 ms loaded against 131.8 ms unloaded (ratio 1.42), 3,562
  requests, 0 bad responses. Across four paired soak runs, above-normal held
  the loaded/unloaded compile ratio at 1.35-1.41 versus 1.44-1.61 at normal
  (one clean normal run was 1.40); `high` was similar to above (1.34) and
  `below` worsened it (1.60). Absolute timings move with shared-host noise, so
  the ratio is the stable signal; absolute times were slower in the clean
  above-normal run, so this is not an absolute speedup claim. Workers now
  default to above-normal (`IRON_DEV_WORKER_PRIORITY` overrides with
  `idle|below|normal|above|high`).

- **Routes on the persistent route worker.** Soak route add/remove took
  161/147 ms (compile 155.2/141.4 ms) and route edits after a controller edit
  144/142 ms; the clean route benchmark at `8b7d1d1`
  ([`results/routes-8b7d1d1.json`](results/routes-8b7d1d1.json)) measured
  detect 3.0, rebuild 139.1 (hot compile 138.0), swap 1.4, request 4.0 ms,
  total **147.5 ms** against 545.9 ms full-plugin fallback, all 7 trials hot.

- **Idle lifetime.** With a 10 s idle timeout both workers stopped after
  8.8 s from the start of the idle phase (same host PID), `GET /` still
  served the old edition with HTTP 200, and the next controller edit took
  225 ms (compile 163.8 ms) on a new controller worker PID; the stopped route
  worker stayed absent until a route edit. Production default is 300000 ms
  (`IRON_DEV_WORKER_IDLE_MS` overrides).

- **Multi-controller and literal coverage.** Discovery now includes every
  simple controller listed in `src/controllers/mod.rs` with fixed shared slot
  ranges (up to 256 actions); controllers outside the shape remain compiled in
  the base crate and routes can still name them. A temporary two-controller app
  verified controller edits hot compile (~154 ms and ~145 ms), a same-length
  escaped/raw literal edit patch in 1.6 ms, and a route edit on the two-stub
  table in 142 ms. The guarded literal path accepts decoded same-length plain,
  escaped (`\n`, `\xNN`, `\u{...}`) and raw `str` strings;
  length changes, byte/C strings, const/static shapes and compile-time uses
  still compile.

- **Worker policy cleanup.** `WorkerSession` now owns start, warm, compile,
  prestart replacement, disable and idle expiry for both controller and route
  workers; PE export parsing moved to `rustc_worker_pe.rs`; a failed controller
  slice compile reports the real compiler error without retrying the full
  plugin, while route failures keep the full-plugin recovery path.

`bun benchmarks/reload/soak.mjs` runs this ten-phase soak. `--workers N` sets
concurrent GET workers (default 16), `--worker-priority` sets
`IRON_DEV_WORKER_PRIORITY` (default `above`), `--worker-idle-ms` sets
`IRON_DEV_WORKER_IDLE_MS` for the soak (default 10000), and `--skip-prebuild`
reuses `target/debug`. The previous nine-phase soak evidence remains at
`results/soak-1a95111.json`.

## Published result

Measured on **2026-12-18** at commit
[`109abf980e220ee0d439946a023de6310c2cc521`](https://github.com/Bindles/iron/commit/109abf980e220ee0d439946a023de6310c2cc521)
(`109abf9`, clean tree, branch `auth/mail-templates`):

| Stage | Budget | Median | Within budget | Raw trials (ms) |
|---|---:|---:|---|---|
| Detect the save | 40 ms | **4.0 ms** | yes | 4, 67, 10, 3, 3, 53, 4 |
| Rebuild | 200 ms | **2.1 ms** | yes | 180.3, 2.6, 2.1, 1.9, 2.1, 1.8, 1.7 |
| Swap, warm, first request | 10 ms | **1.6 ms** | yes | 1.6, 1.5, 2.2, 1.6, 1.5, 1.7, 1.8 |
| DOM update (diagnostic) | — | **4.0 ms** | — | 4, 4, 5, 5, 5, 4, 4 |
| Paint the change (first frame) | 20 ms | **10.0 ms** | yes | 10, 9, 16, 21, 21, 6, 7 |
| Two-frame paint (diagnostic) | — | **25.0 ms** | — | 24, 25, 32, 38, 35, 20, 23 |
| **Total** | **270 ms** | **30.3 ms** | yes | 195.9, 80.1, 30.3, 27.5, 27.6, 62.5, 14.5 |

Rebuild paths: trial 1 was `hot-compile` (compile 178.4 ms, rebuild 180.3 ms);
trials 2-7 were `literal-patch` (compile 0 ms, literal patch 0.2-0.4 ms each,
rebuild 1.7-2.6 ms). Trial 1 changes the literal length from the warmup
value, so it exercises the persistent rustc worker; trials 2-7 keep the
length and exercise the literal fast path. The median is therefore the
literal-patch median, while the general non-literal controller compile runs on
the warm worker at about 130-150 ms. The shared host was noisy during this
run: trial 1 compile was 180.3 ms (soak controller rebuild median 133.0 ms)
and detect had outliers at 53 and 67 ms.

Machine: Windows 11 Home 10.0.26300, Intel Core i5-11400 @ 2.60 GHz (12
logical cores), 15.7 GiB; rustc/cargo 1.100.1, Bun 1.4.2, Playwright 1.55.0
(headless Chromium). Raw JSON with all trials and toolchain fields:
[`results/109abf9.json`](results/109abf9.json).

The safety checks passed in the same run: 27 old-generation HTTP 200 responses
during the build (35 requests during the check), 0 failures; the failed build
kept the old generation at HTTP 200 with the compiler error in
`/__hotreload/status` and an unchanged generation counter (generation 2).

Host activation changed in pass 15: the thin host binary-searches sorted PE
export tables when resolving hot-object symbols, and a routes-only payload
omits cached action objects when the host action slots already hold the
current actions. Swap/warm median fell from 3.5 ms at `7a2b60d` to 1.6 ms;
route swap fell from 6.1 ms at `7a2b60d` to 1.4 ms at `0511ae3`. The measured
win is host activation, not hot-slice compile rebuild or total:

- Hot-slice compile rebuild is unchanged: codegen-unit, incremental-off and
  `mir-opt-level` probes are recorded below and were not adopted.
- The median total rose from 29.0 ms at `7a2b60d` to 30.3 ms because trial 1
  compile (180.3 vs 120.6 ms) and detect/paint vary with shared-host load; the
  soak controller rebuild median (133.0 ms) is unchanged within noise.

The previous clean run at `7a2b60d` measured 8.0 / 1.6 / 3.5 / 15.0 ms,
total 29.0 ms in [`results/7a2b60d.json`](results/7a2b60d.json); before it
`8584291` measured 8.0 / 1.7 / 3.9 / 15.0 ms,
total 29.4 ms in [`results/8584291.json`](results/8584291.json); before it
`9665c00` measured 8.0 / 1.6 / 4.0 / 15.0 ms,
total 29.1 ms (two-frame diagnostic 31.0 ms), in
[`results/9665c00.json`](results/9665c00.json); before it `0d491d0` measured 8.0 / 1.6 / 3.9 / 17.0 ms,
total 30.5 ms (two-frame diagnostic 31.0 ms), in
[`results/0d491d0.json`](results/0d491d0.json); before it `58874fa` measured
2.0 / 187.1 / 4.1 / 14.0 ms, total 210.8 ms (two-frame diagnostic 30.0 ms), in
[`results/58874fa.json`](results/58874fa.json); `fcfd795` measured 2.0 / 181.0 /
4.0 / 9.0 ms, total 195.7 ms (two-frame diagnostic 24.0 ms), in
[`results/fcfd795.json`](results/fcfd795.json); host noise across runs moves
the rebuild and paint stages by several milliseconds.

The earlier clean run at `b2cb2bd` (first-frame probe, earlier metadata text)
measured 8.0 / 182.2 / 4.1 / 11.0 ms, total 211.5 ms (two-frame diagnostic
26.0 ms) in [`results/b2cb2bd.json`](results/b2cb2bd.json); the clean run at
`38125f3` (two-frame paint definition) measured 9.0 / 182.1 / 4.2 / 32.0 ms,
total 228.6 ms, in [`results/38125f3.json`](results/38125f3.json).

The clean run before them at `d967367` measured 3.0 / 203.9 / 4.4 / 26.0 ms
(total 244.6 ms) in [`results/d967367.json`](results/d967367.json); the clean
run at `0ed78dc` measured 8.0 / 173.7 / 3.5 / 27.0 ms
(total 211.3 ms) in [`results/0ed78dc.json`](results/0ed78dc.json); the clean
run at `53309e0` measured 8.0 / 187.0 / 3.4 / 30.0 ms
(total 228.6 ms) in [`results/53309e0.json`](results/53309e0.json); the clean
run at `77b751f` measured 2.0 / 220.4 / 1.0 / 24.0 ms
(total 245.0 ms) in [`results/77b751f.json`](results/77b751f.json); the clean
run at `895e6b2` measured 8.0 / 223.5 / 1.0 / 29.0 ms
(total 260.7 ms) in [`results/895e6b2.json`](results/895e6b2.json); the previous
published run at `0a9f515` measured 3.0 / 409.8 / 24.6 / 27.0 ms
(total 462.7 ms) in [`results/0a9f515.json`](results/0a9f515.json); the first
thin-host run at `6d73d5a` measured 8.0 / 422.4 / 24.6 / 29.0 ms (total 479.9 ms)
in [`results/6d73d5a.json`](results/6d73d5a.json), and `cf6cbc4` measured
12.0 / 915.6 / 232.8 / 29.0 ms (total 1,192.6 ms) in
[`results/cf6cbc4.json`](results/cf6cbc4.json). Earlier runs: `57b302c`
16.0 / 937.1 / 229.3 / 23.0 ms (total 1,207.4 ms) in
[`results/57b302c.json`](results/57b302c.json); `ca6e32a` 12.0 / 1,568.3 /
232.2 / 26.0 ms (total 1,841.5 ms) in
[`results/ca6e32a.json`](results/ca6e32a.json); `a9e9a51` 14.0 / 2,031.9 /
240.3 / 36.0 ms (total 2,327.1 ms) in
[`results/a9e9a51.json`](results/a9e9a51.json); the baseline at `9f6ef8f`
measured 22.0 / 2,528.7 / 333.9 / 51.0 ms (total 2,927.3 ms); and a
same-session control at `d6871ab` measured 14.0 / 3,495.0 / 383.3 / 30.0 ms
(total 3,957.4 ms) in [`results/d6871ab.json`](results/d6871ab.json).
Shared-host run variation is visible in the raw trials; compare medians and the
control together.

What changed in pass 15 (host activation and hot-slice probes):

- **Binary-search PE export lookup (adopted, `109abf9`).** The host's manual
  PE loader resolved each imported hot-object symbol with a linear scan over
  every export name in each loaded image. `pe_loader::manual_symbol` now
  binary-searches the sorted export name table; a sorted multi-export unit
  test covers it. An interleaved scratch probe dropped the symbol phase from
  2.4-3.8 ms to 0.2-0.3 ms per image and controller host load+build from
  2.7-3.9 ms to 0.6-0.9 ms (the temporary scratch probe logs were not
  committed; the clean gate, route and soak JSON results below are the
  archived evidence); the clean controller run's swap/warm median fell
  from 3.5 ms at `7a2b60d` to 1.6 ms, and route swap fell from 6.1 ms at
  `7a2b60d` to 1.4 ms at `0511ae3`.
- **Route payload omits unchanged action objects (adopted, `109abf9`).** Once
  a controller hot activation (or first route activation) has installed the
  current action slots, a routes-only payload sends zero action objects and
  the host keeps its active action slots; the first route activation before
  any controller activation still carries the cached action objects. Fallback
  and preflight failures reset the flag. The host route load+build probe fell
  from 1.2-1.4 ms to 0.6-0.8 ms; the route clean run at `0511ae3` verified
  routes after a controller hot edit still dispatch the new action
  (`about_served_edition: true` in the soak).
- **Hot-slice compile flag probes (not adopted).** `codegen-units=3` looked
  faster only on comment-only route edits; on real `/about` add/remove edits
  it measured 135.1 ms median against 133.8 ms for `codegen-units=5`, and
  controller edits 132.2 ms against 131.0 ms, so it was reverted. `cgu2`,
  `cgu11` (controller 181.0 ms, route 199.4 ms), `cgu1` (failed hot path),
  `-C mir-opt-level=0` (failed hot path) and incremental off (controller
  142.6 ms, route 198.9 ms against 137.8 / 103.4 ms) showed no clean win and
  were rejected. The tree keeps five codegen units; general controller and
  route hot compile rebuild is unchanged. The gate still passes because the
  literal patch trials 2-7 are 1.7-2.6 ms; trial 1 was 180.3 ms in this
  shared-host run.
- **Clean gate result at `109abf9`.** 4.0 / 2.1 / 1.6 / 10.0 ms, total
  30.3 ms; raw detect 4, 67, 10, 3, 3, 53, 4 ms (outliers 53 and 67), raw
  total 195.9, 80.1, 30.3, 27.5, 27.6, 62.5, 14.5 ms; both safety checks
  pass. Raw result: [`results/109abf9.json`](results/109abf9.json).
- **Clean route run at `0511ae3` (code `109abf9`).** detect 3.0, rebuild
  137.6 (raw 132.5-139.9; hot compile 136.4, raw 131.5-138.9), swap 1.4
  (1.3-1.6), request
  4.0, total 148.0 ms (raw 141.9-149.3) against 531.8 ms full-plugin fallback
  (rebuild 524.5 ms); all 7 trials used the hot path and all page/route
  checks passed. Raw result:
  [`results/routes-0511ae3.json`](results/routes-0511ae3.json); details in
  [`ROUTES.md`](ROUTES.md).
- **Clean nine-phase soak at `1a95111` (code `109abf9`).** Passed: 15 unloaded
  controller reloads median 150 ms (reload raw 132-209; rebuild 133.0 ms, raw
  127.2-150.7), 15 literal reloads median 6 ms (reload raw 5-63; rebuild
  1.7 ms, patch 0.2 ms), 15 mixed reloads
  under 16 concurrent `GET /` workers (8 hot compiles, 7 literal patches)
  with 3,635 requests, 0 bad responses and 14 editions, failed build kept
  generation 1 and recovered in 240 ms (rebuild 223.5 ms), rapid saves
  converged in 245 ms, route add/remove 153/161 ms (rebuild 149.2/156.3),
  controller edit then route add/remove 130/144/144 ms (`about_served_edition`
  true), 30 generations on one host pid with +1.38 MiB working / +1.48 MiB
  private host memory (excludes workers), and duplicate-route failure kept
  generation 84 serving with `/about` 404 and recovered through the full
  plugin in 533 ms (post-recovery route add 530 ms). Raw result:
  [`results/soak-1a95111.json`](results/soak-1a95111.json). The soak and
  route runs were local runs on the Windows reference host, not CI.
- **Post-run hardening (not re-benchmarked).** An audit follow-up sets the
  current-slot flag only after a confirmed activation reply, resets it on any
  activation error, and makes the host reject a zero-action route payload
  until it has written an action image, with unit tests for the flag and
  zero-action round-trip. The recorded results above remain the `109abf9` /
  `0511ae3` / `1a95111` runs; they were not re-run after this hardening.

What changed in pass 14 (live CI gate):

- **Live reload gate in CI.** The `reload` job in `.github/workflows/ci.yml`
  now runs on `windows-latest` with the Windows GNU Rust host toolchain, MinGW,
  Bun and Playwright 1.55.0 Chromium. It runs `gate.test.mjs`, checks the latest
  recorded clean run, and runs the live benchmark through
  `bun benchmarks/reload/gate.mjs --run --playwright-dir ...`, uploading the raw
  result and gate report as the `reload-live` artifact. A failed live gate now
  fails CI. The job runs on GitHub's `windows-latest` host with the same
  absolute budgets; card A2-08 closed on its first green live CI run
  (2026-12-20, CI run `50629977150`, job `156226328109`, commit `f4d513c`).

What changed in pass 13 (`7a2b60d`):

- **Persistent worker for route hot slices.** A route edit still paid a fresh
  rustc startup: profiling real `/about` add/remove edits on the route slice
  showed rustc compile was almost the whole rebuild, and the committed clean
  seven-trial baseline at `8584291` measured route rebuild median 176.9 ms
  (hot compile 175.8 ms). The hot runtime now keeps a second isolated
  worker warmed for the route slice during setup; controller and route workers
  share the warm/start/fallback helpers. It uses the same fixed
  args/cwd/environment check and normal rustc fallback as the controller
  worker; a route compile error aborts the worker, falls back to normal rustc,
  keeps the old generation serving (manual check: `GET /` stayed 200), and the
  existing route failure path retires the hot plan and uses the full plugin
  (no replacement worker is spawned for route failures). Controller handling is unchanged.
- **Clean route run at `7a2b60d`.** Detect 3.0, rebuild 130.2 ms (hot compile
  129.1, raw 127.0-133.1), swap 6.1, request 3.0 ms, total 142.9 ms over seven
  hot-path trials (raw 140.6-144.9 ms), against rebuild 493.0 ms / total
  500.1 ms for the same-run full-plugin fallback. At `8584291` route rebuild
  was 176.9 ms and total 191.2 ms (175.8 hot compile, 496.5 fallback), so the
  route rebuild fell about 26% and total about 25%. All seven trials used the
  hot path and all page/route checks passed
  ([`results/routes-7a2b60d.json`](results/routes-7a2b60d.json),
  [`ROUTES.md`](ROUTES.md)).
- **Clean controller run at `7a2b60d`.** 8.0 / 1.6 / 3.5 / 15.0 ms, total
  29.0 ms (two-frame diagnostic 32.0 ms); trial 1 was 120.6 ms rebuild on the
  controller worker (compile 118.9 ms) and trials 2-7 were 1.5-1.7 ms on
  literal patch (patch 0.2-0.3 ms). Detect raw 7-9 ms plus one 65 ms outlier;
  all five gate rows and both safety checks pass; raw result
  [`results/7a2b60d.json`](results/7a2b60d.json).
- **Clean nine-phase soak at `7a2b60d`.** 15 unloaded controller reloads median
  137 ms (rebuild 125.5 ms, raw 119.1-139.8 ms), 15 literal reloads median
  8 ms (rebuild 1.6 ms, patch 0.2 ms), 15 mixed reloads under 16 concurrent
  GET / workers (8 hot compiles, 7 literal patches) with 3,926 requests, 0 bad
  responses and 14 editions seen; failed build kept generation 1 serving and
  recovered in 206 ms (rebuild 194.0 ms), route add/remove 144/142 ms (rebuild
  131.0/132.6 ms, compile 129.8/131.5 ms), a controller edit followed by route
  add/remove 146/140/141 ms (route compiles 129.7/130.7 ms), rapid saves
  converged in 232 ms, 30 generations on one host pid with same-host/all-hot-
  slot indirect evidence and +1.58 MiB working / +2.10 MiB private host
  memory, and duplicate-route failure kept generation 84 serving with `/about`
  404 and recovered through the full plugin in 481 ms (post-recovery route add
  486 ms). The host memory sample excludes both worker child processes. Raw
  result [`results/soak-7a2b60d.json`](results/soak-7a2b60d.json). Local, not
  CI.
- **Limits.** Both workers are Windows x86_64 only and rely on rustc driver
  internals, so use is best effort with normal rustc fallback. Keeping a
  controller worker and a route worker resident costs two compiler DLL child
  processes (the controller-worker prototype measured near 90-100 MB working
  set over 80 compiles; route-worker memory and the two-worker total were not
  separately measured, and the soak memory metric covers only the thin host). The first compile after a
  worker restart is about the old rustc cost (194.0 ms recovery rebuild), route
  compile errors still retire the hot plan for the session and recover via the
  full plugin (481 ms), and concurrency slows hot compiles (mix rebuild median
  179.3 ms under 16 GET workers). Routes still have no literal fast path.

What changed in pass 12 (`8584291`):

- **Persistent rustc worker for controller hot slices.** On Windows x86_64 the
  controller hot slice now keeps one isolated `iron` child in worker mode.
  The child loads the toolchain's `rustc_driver-<hash>.dll` once, finds the
  exported `rustc_driver_impl::run_compiler` symbol in the PE export table,
  and calls it again for each controller edit through a handcrafted no-op
  `Callbacks` vtable. The warm args, cwd and environment are fixed for the
  session and checked before each compile; worker control variables are removed
  before rustc sees the environment. This removes repeated rustc process
  startup and first-call driver page-in from the hot compile: trial 1 dropped
  from 176.1 ms rebuild (174.4 ms compile) at `9665c00` to 125.7 ms rebuild
  (124.1 ms compile), and soak unloaded controller rebuild median dropped from
  181.4 ms to 126.1 ms (reload median 195 ms to 138 ms). The rest of the
  hot-slice pipeline is unchanged. Routes still use normal captured rustc
execution.
- **Worker isolation and fallback.** A compile error aborts the worker process
  (rustc unwinds across the driver DLL), so that edit is compiled by normal
  captured rustc replay; a replacement worker starts while the fallback runs
  and is kept after a failed build so the next edit is warm again. A worker
  that cannot start (unsupported platform, no or multiple driver DLLs,
  non-Unicode arguments, missing export), crashes, or exceeds 30 s is discarded
  and the edit falls back to normal rustc; a spurious worker failure whose
  normal compile succeeds disables the worker for the session. The driver
  `Callbacks` vtable and symbol shape are compiler internals, so the worker is
  best effort and the warm self-test compile must produce objects before the
  worker is trusted.
- **Clean controller run at `8584291`.** 8.0 / 1.7 / 3.9 / 15.0 ms, total
  29.4 ms (two-frame diagnostic 30.0 ms); trial 1 was 125.7 ms rebuild on the
  worker (compile 124.1 ms) and trials 2-7 were 1.5-1.8 ms on literal patch
  (patch 0.2-0.3 ms). Detect raw trials 3-9 ms; all five gate rows and both
  safety checks pass; raw result
  [`results/8584291.json`](results/8584291.json).
- **Clean nine-phase soak at `8584291`.** `benchmarks/reload/soak.mjs` passed:
  15 unloaded length-changing controller reloads median 138 ms (rebuild
  126.1 ms median, raw 122.1-152.9 ms), 15 literal-patch reloads median 8 ms
  (rebuild 1.5 ms, patch 0.2 ms), 15 mixed reloads under 16 concurrent GET /
  workers (8 hot compiles, 7 literal patches) with 3,962 requests, 0 bad
  responses and 14 editions seen; failed build kept generation 1 serving and
  recovered in 208 ms (rebuild 194.6 ms), route add/remove 194/187 ms with
  `/about` flipping 404/200/404, a controller edit followed by route
  add/remove 140/204/210 ms serving the new action, rapid saves converging on
  the last edit in 221 ms, 30 generations (15 hot compiles, 15 literal patches)
  on one host pid with same-host/all-hot-slot indirect evidence and +1.05 MiB
  working / +1.09 MiB private host memory, and duplicate-route failure keeping
  generation 84 serving with `/about` 404 and recovering through the full
  plugin in 487 ms (post-recovery route add 492 ms). The host memory sample
  does not include the worker child process. Raw result:
  [`results/soak-8584291.json`](results/soak-8584291.json). Local, not CI.
- **Clean route run at `8584291`.** Detect 3.0, rebuild 176.9 (hot compile
  175.8), swap 6.2, request 4.0 ms, total 191.2 ms over seven hot-path trials
  (raw 188.4-193.2 ms); the same-run full-plugin fallback measured rebuild
  484.1 ms, total 496.5 ms. All route checks passed; routes are unchanged and
  still compile on normal captured rustc
  ([`results/routes-8584291.json`](results/routes-8584291.json),
  [`ROUTES.md`](ROUTES.md)).
- **Limits.** The worker is Windows x86_64 only and relies on rustc driver
  internals, so use is best effort with normal rustc fallback. Its separate
  child keeps the compiler DLL resident (prototype working set near 90-100 MB
  over 80 compiles); the soak memory metric covers only the thin host. The
  first compile after a worker restart (for example the recovery edit after a
  compiler error) is about the old rustc cost (194.6 ms rebuild in the soak),
  and concurrency still slows hot compiles (mixed soak hot rebuilds median
  177.1 ms under 16 GET workers).

What changed in pass 11 (`9665c00`):

- **Literal guard and COFF checks hardened.** The guard now accepts only direct
  `const NAME: &str = "...";` initializers whose constant is passed only as a
  bare runtime argument. It rejects raw CR/LF, escapes, non-plain strings,
  length changes, other const/static items, const functions/blocks,
  `match`/`if let`/`while let`, attributes, local macros and method/index uses
  so a compile-time use cannot freeze an old value. The CLI object patch (not
  host-side) requires each old literal once in allocatable `.rdata`, exactly one
  matching `ADDR64` descriptor whose symbol is the zero-offset section base
  (`value == 0`), addend at the hit and equal descriptor length, and rejects
  overlap between payload and descriptor spans. Any failed check falls back to
  captured rustc. Unit tests cover the guard cases and malformed-object
  descriptors; 95 dev tests pass.
- **Clean controller run at `9665c00`.** 8.0 / 1.6 / 4.0 / 15.0 ms, total
  29.1 ms (two-frame diagnostic 31.0 ms); trial 1 was 176.1 ms rebuild on
  rustc (compile 174.4 ms) and trials 2-7 were 1.5-2.1 ms on literal patch
  (patch 0.2-0.3 ms). Detect raw trials 2-68 ms with one 68 ms outlier; all five
  gate rows and both safety checks pass; raw result
  [`results/9665c00.json`](results/9665c00.json).
- **Clean nine-phase soak at `9665c00`.** `benchmarks/reload/soak.mjs` passed:
  15 unloaded length-changing controller reloads median 195 ms (rebuild
  181.4 ms median, raw 184-247 ms reload), 15 literal-patch reloads median 9 ms
  (rebuild 1.7 ms, patch 0.3 ms), 15 mixed reloads under 16 concurrent GET /
  workers (8 hot compiles, 7 literal patches) with 5,189 requests, 0 bad
  responses and 14 editions seen; failed build kept generation 1 serving and
  recovered in 182 ms, route add/remove 208/214 ms with `/about` flipping
  404/200/404, a controller edit followed by route add/remove 221/217/212 ms
  serving the new action, rapid saves converging on the last edit in 351 ms,
  30 generations (15 hot compiles, 15 literal patches) on one host pid with
  same-host/all-hot-slot indirect evidence and +1.66 MiB working / +2.21 MiB
  private memory, and duplicate-route failure keeping generation 84 serving
  with `/about` 404 and recovering through the full plugin in 485 ms
  (post-recovery route add 496 ms). Raw result:
  [`results/soak-9665c00.json`](results/soak-9665c00.json). Local, not CI.
- **Clean route run at `9665c00`.** Detect 3.0, rebuild 184.1 (hot compile
  183.0), swap 6.6, request 4.0 ms, total 199.5 ms over seven hot-path trials
  (raw 194.2-203.7 ms); the same-run full-plugin fallback measured rebuild
  472.9 ms, total 481.3 ms
  ([`results/routes-9665c00.json`](results/routes-9665c00.json),
  [`ROUTES.md`](ROUTES.md)). The route slice is unchanged.

What changed in pass 10 (`0d491d0`; guard hardened in `9665c00`):

- **Guarded literal fast path (hardened in pass 11).** Before running captured
  rustc on a controller edit, the hot slice compares the old baseline source
  and the new snapshot token by token. Only plain string-literal contents in
  direct const initializers (not raw, byte or C strings, escapes or raw CR/LF)
  may differ; every byte outside string literals (code, comments, whitespace)
  must be identical, and each changed literal must keep the same UTF-8 byte
  length. The old literal must occur once in the old source literals and must
  not be a substring of another literal. The CLI object patch then requires
  each old literal to occur exactly once across allocatable COFF section raw
  data, in `.rdata`, with exactly one matching `ADDR64` descriptor (zero-offset
  section-base symbol, addend equal to the hit offset, descriptor length equal
  to the old length) and rejects payload/descriptor overlap. Any failed guard
  or object check falls back to the normal rustc hot slice. The patch reuses
  the cached action objects and keeps the same `IRONHOT1` activation payload.
  Same-length literal edits rebuild in 1.5-2.1 ms (literal patch 0.2-0.3 ms)
  instead of rustc; code, type, signature, escape, raw-string, compile-time-
  sensitive, different-length literal and comment/whitespace edits still use
  rustc, so the ordinary controller compile floor is roughly 180-210 ms
  depending on host noise. Unit tests cover the tokenizer guard and synthetic
  COFF descriptors.
- **Harness evidence and clean run.** `measure.mjs` enables
  `IRON_DEV_TIMING=1`, records `rebuild_path`, `hot_compile_ms` and
  `literal_patch_ms` per trial, and waits for the settled `/__hotreload/status`
  error in the failed-build check, because the hot-slice retry timing line can
  also contain "build failed" before the full-plugin error is published. Clean
  run at `0d491d0`: 8.0 / 1.6 / 3.9 / 17.0 ms, total 30.5 ms (two-frame
  diagnostic 31.0 ms); trial 1 was 181.1 ms rebuild on rustc and trials 2-7
  were 1.5-2.0 ms on literal patch; all five gate rows and both safety checks
  pass. One detect outlier at 54 ms is in the raw trials; median is 8.0 ms.
- **Local soak harness (`benchmarks/reload/soak.mjs`).** Clean nine-phase run
  at `0d491d0` passed: 15 unloaded length-changing controller reloads median
  221 ms (rebuild 207.6 ms median; min/max 186/263 ms including the poll),
  15 literal-patch reloads median 9 ms reload (rebuild 1.7 ms, patch 0.2 ms),
  15 controller reloads under 16 concurrent GET / workers with 8,627 requests,
  0 bad responses and 16 editions seen, failed build kept generation 1 serving
  and recovered in 179 ms, route add/remove 244/229 ms with `/about` flipping
  404/200/404, a controller edit followed by route add/remove 219/226/226 ms
  serving the new action through the route slice, rapid saves (3 saves 25 ms
  apart) converging on the last edit in 409 ms, 30 generations (15 hot compiles,
  15 literal patches) on one host pid with memory +1.84 MiB working / +2.34 MiB
  private, and a duplicate-route draw failure keeping generation 84 serving
  with `/about` 404 and no route installed, recovering through the full plugin
  in 592 ms (post-recovery route add 577 ms). Raw result:
  [`results/soak-0d491d0.json`](results/soak-0d491d0.json). Local, not CI.
- **Clean route run at `0d491d0`.** Detect 3.0, rebuild 187.3 (hot compile
  186.2), swap 6.7, request 3.0 ms, total 201.6 ms over seven hot-path trials;
  the same-run full-plugin fallback measured rebuild 488.9 ms, total 501.6 ms
  ([`results/routes-0d491d0.json`](results/routes-0d491d0.json),
  [`ROUTES.md`](ROUTES.md)). The route slice is unchanged.

What changed in pass 9 (`58874fa`, with follow-up fixes in `3d6be46` and `b75d0ca`):

- **Router registration split.** `Router::register_with<C>` is now a small
  generic wrapper that builds the erased handler and calls the non-generic
  `register_handler` core. The route-slice scratch probe dropped from 236.2
  to 194.3 ms median; the clean route benchmark rebuild dropped from 238.3 ms
  at `9998387` to 188.8 ms (hot compile 187.5 ms) and total from 253.7 to
  206.1 ms against 505.9 ms for one full plugin fallback edit
  ([`results/routes-b75d0ca.json`](results/routes-b75d0ca.json),
  [`ROUTES.md`](ROUTES.md)); the previous clean run at `3d6be46` measured
  202.8 ms against 500.1 ms (`results/routes-3d6be46.json`). Controller
  compile time is unchanged.
- **Thin-host scaffold cache and slot ordering.** The host caches the mapped
  scaffold image after the first hot activation and reuses it for later hot
  reloads; the library stays in `Host.libraries` for the host lifetime, so
  cached function pointers stay valid even if scaffold bytes change. The host
  sets the route slot before the scaffold build, restores the previous route
  slot through a drop guard on any build or prepare failure, and validates and
  writes action slots only after build and prepare succeed, immediately before
  the generation swap. Failed activations leave the old generation and action
  slots untouched; unit tests cover the rollback guard and no-partial-write
  validation. Action and route slots are process-wide: an in-flight
  old-generation request that has not reached its action yet can dispatch
  through the newest slots. Clean controller run at `58874fa`: 2.0 / 187.1 /
  4.1 / 14.0 ms, total 210.8 ms (two-frame diagnostic 30.0 ms); all five gate
  rows and both safety checks pass. A local soak (not in CI) passed 15
  controller reloads (median 208 ms), 4,258 concurrent requests through swaps
  with 0 bad responses, failed-build and duplicate-route recovery with the old
  generation serving, rapid saves converging on the last edit, route edits
  after controller edits, and 30 generations on one host pid on the hot-slot
  path (indirect scaffold-reuse evidence; no direct cache-hit log).
- **Route benchmark timing-line race.** `routes.mjs` scans the stderr timing
  line from the detect line onward and checks again after the measured request
  with a short grace window (`3d6be46`, `b75d0ca`), so separate stdout/stderr
  pipe delivery cannot mark a hot rebuild as a fallback and cannot inflate
  `request_ms` or `total_ms`. Clean route run at `b75d0ca`: detect 3.0, rebuild
  188.8 (hot compile 187.5), swap 6.3, request 4.0, total 206.1 ms against
  505.9 ms fallback.
- **Not adopted.** Controller type erasure (`ErasedController`), `opt-level=1`,
  frontend job tuning and unstable rustc flags gave no stable controller-slice
  win; loading `iron` metadata (~40 ms) plus frontend, MIR, mono and codegen
  keep the controller slice near 190 ms.

What changed in the `fcfd795` pass (with the probe change from `b2cb2bd`):

- **First-frame paint probe.** `paint_ms` is a 0 ms timer after the first
  `requestAnimationFrame` callback following the DOM change (after that frame's
  renderer paint; display presentation is not observable from the page). The
  old two-animation-frame timestamp stays as the diagnostic
  `paint_two_frames_ms`; the official paint wait no longer waits for the
  diagnostic, the diagnostic is read best-effort after paint, and probe stamps
  carry their expected edition so a delayed frame cannot leak into the next
  trial. Budgets, the total formula and gate logic are unchanged. Clean run at
  `fcfd795`: 2.0 / 181.0 / 4.0 / 9.0 ms, total 195.7 ms (two-frame diagnostic
  24.0 ms); all five gate rows and both safety checks pass.
- **Recorded-results gate.** `gate.mjs --latest` checks the newest recorded
  `results/<commit>.json`; the new `reload` job in `.github/workflows/ci.yml`
  runs `gate.test.mjs` and gates the latest recorded clean run. The live CI
  benchmark and gate landed later (pass 14 above) for card A2-08.
- **Result metadata and legacy label.** `workload.reload_model` and
  `methodology.swap_warm_first_request_end` now describe the persistent thin
  host (with the supervised child restart fallback);
  `examples/reference/bench/measure.mjs` keeps the historical two-frame
  definition and is labelled as such.
- **Not adopted.** A changed-source compile probe showed `codegen-units=1` is
  slower for real edits (controller slice 221.1 vs 189.4 ms median with cgu 5;
  routes slice 278.1 vs 239.8 ms; 7 samples each) because the single unit
  invalidates everything; cgu 6/8/11/16 gave no controller-slice win
  (187.2-280.9 ms vs 190.3 ms). Incremental helped routes (239.8 vs 272.0 ms)
  and was near neutral on the controller slice (189.4 vs 192.6 ms), so it
  stays. Removed an unused `mut` warning in the embedded host source.

What changed in this pass (`38125f3`):

- **Pruned hot-slice search path.** Hot compiles (controller and routes
  slices) now get a pruned `-L` search path: one flat `hot_deps` directory of
  hard links to every dependency `.rmeta`, plus the direct extern directories,
  proc-macro directories and native directories. Rustc no longer scans every
  dependency directory for each compile. Interleaved scratch probe (7 samples
  each): 142.7 ms vs 171.5 ms median, about 29 ms faster.
- **Host-owned dispatch slots and the route-table hot slice.** The host now
  owns the slot tables and exports `__iron_hot_slot` and
  `__iron_hot_routes_slot`; the scaffold stub and mapped objects share them.
  Setup also compiles `routes.rs` as a hot slice (`__iron_hot_routes`). A
  routes-only edit sends an `IRONRT01` payload with the route objects and, when
  the host action slots are not yet current, the cached hot action objects; the
  host maps the route image into the routes slot and remaps the action objects
  into the action slots, so controller actions stay alive after a route edit.
  Once an action activation has filled the slots, route payloads send zero
  action objects and the host keeps the active slots. Controller edits still
  send `IRONHOT1`.
- **Route edit benchmark (`benchmarks/reload/routes.mjs`).** Seven clean
  trials at commit `9998387` toggled `/about` in `src/routes.rs`: detect 3.0,
  rebuild 238.3, swap 9.0, request 4.0 ms, total 253.7 ms; the same-run full
  plugin fallback (`models/mod.rs` edit) measured rebuild 547.3 ms, total
  554.2 ms. All trials used the hot path, `GET /about` flipped 404/200 as
  expected and `GET /` kept serving the reference page. Raw result:
  [`results/routes-9998387.json`](results/routes-9998387.json); details in
  [`ROUTES.md`](ROUTES.md). The latest clean route run at `0511ae3` is 148.0 ms
  total (rebuild 137.6, hot compile 136.4, swap 1.4) against 531.8 ms
  fallback; at `7a2b60d` it was 142.9 ms against 500.1 ms; at
  `8584291` it was 191.2 ms against 496.5 ms; at
  `9665c00` it was 199.5 ms against 481.3 ms; at
  `0d491d0` it was 201.6 ms against 501.6 ms; at `b75d0ca` it was 206.1 ms against
  505.9 ms, and at `3d6be46` 202.8 ms against 500.1 ms.
- **Fallback and limits.** Controller and routes slices share the same guards
  and fallbacks; routes compile/read/parse/preflight failures and an empty
  action cache fall back to the full plugin, and other edits still disable the
  hot path for the session. `routes.rs` must use the aliased pub modules;
  crate-root items fail the slice compile and take the full plugin fallback.
  Paint, the refresh client and the full plugin path are unchanged. Official
  result at `38125f3`: 9.0 / 182.1 / 4.2 / 32.0 ms, total 228.6 ms (rebuild,
  swap/warm and total within budget; paint remains over 20 ms).

What changed in the previous pass (`0ed78dc`):

- **Direct in-memory hot-slice mapping.** The guarded controller hot slice keeps
  the same scope and guards. The scaffold now exports `__iron_hot_slot_N`
  dispatch slots and the expanded controller compiles action wrappers
  (`__iron_hot_action_N`) instead of a second `iron::Controller` impl. Setup
  links the scaffold DLL once and keeps its bytes. On a controller edit, rustc
  still compiles `--emit=obj` at `opt-level=0`, `codegen-units=5`; a watcher
  thread reads the object files as rustc closes them (hiding the ~10 ms
  first-read scan behind rustc's exit tail), the CLI preflights the COFF objects
  (`hot_object.rs`) against host exports and runtime symbols, packs the scaffold
  and objects, and POSTs `/__iron_dev/activate_hot` with `skip-prepare|`. The
  host maps the objects directly into executable memory near the host module
  (sections, relocations 1/3/4, import slots, jump thunks, sorted `.pdata` with
  `RtlAddFunctionTable`, section protections), patches the slots, and calls the
  scaffold build. Hot edits no longer spawn `rust-lld`; the measured rebuild
  breakdown is guard ~1 ms, rustc compile ~165-190 ms, object read ~0.1 ms,
  preflight ~0.3 ms, and host activation ~2.6-4.9 ms.
- **Fallback and safety unchanged.** Guard failures, compile failures, COFF
  parse/preflight failures and unsupported sections/relocations fall back to
  the full plugin path; a compile failure keeps the old generation and retries
  the full plugin. If the host rejects a hot activation after CLI preflight
  (mapping, allocation or slot failure), the old generation stays serving while
  the CLI rebuilds and activates the full plugin once and disables the hot path
  for the session; non-controller edits also disable the hot path. Old hot
  images stay mapped. The full plugin path still uses `--emit=obj` at
  `opt-level=0` with `codegen-units=11`, `rust-lld` pipe bytes, the manual PE
  loader and `LoadLibraryW` fallback.
- **Faster fallback link setup.** The scaffold link keeps its own
  `scaffold-import.dll.a`, so it no longer replaces `host-import.dll.a` and
  forces the first full rebuild to refresh it. Import libraries use bundled
  `rust-lld -flavor link /implib:...` instead of `dlltool` (about 0.1 s vs
  1.6 s for the plugin imports), and `nm` resolves all plugin objects in two
  batched calls. The fallback plugin builds at `opt-level=0` with debug info
  off (the link strips symbols); in probes the first full rebuild after a
  non-controller `lib.rs` edit fell from ~2.14 s to ~0.46 s, a new host import
  refreshed in ~0.12 s instead of ~1.61 s, and fallback GET latency stayed
  ~1.04-1.05 ms average at both `opt-level=1` and `opt-level=0`.
- **Not adopted.** Unstable `-Z` flags were rejected. Hot `cdylib`/`staticlib`/
  `bin` variants either dropped controller code or changed the crate
  disambiguator. `--emit=obj=-` with `-C codegen-units=1` avoids object files
  but compiles ~40-50 ms slower (~220 ms vs ~170 ms), so the cgu 5 file path
  with the pre-reader stays. `--icf`, `--strip-all`, `--gc-sections`, `--threads`
  and minimal system-library sets gave no reliable link win.
- **Limits.** The hot slice still handles one simple controller and falls back
  to the full plugin otherwise. Full rebuilds still run rustc codegen and
  `rust-lld`; paint remains at the double-rAF floor and over its 20 ms budget;
  images with real TLS data still route to `LoadLibraryW`; later generations
  still reuse `from_services`, `routes::draw` and `migrations::all`, so setup
  done directly in `build()` beyond those services is not re-run.

The official clean run for that pass was **211.3 ms total** (13.8% below
`77b751f`'s 245.0 ms, 54.3% below `0a9f515`'s 462.7 ms) and is inside the
270 ms total budget. Detect (8.0 ms), rebuild (173.7 ms) and swap/warm (3.5 ms)
are inside their budgets; paint (27.0 ms) remains over its 20 ms budget. Rebuild
fell from 220.4 ms to 173.7 ms because hot-slice linking no longer starts
`rust-lld`; rustc codegen is now the main rebuild cost. In that pass the hot
slice was scoped to one simple controller and fell back to the full plugin for
other edits (and on any hot compile, preflight or mapping failure; a host
rejection retries the full plugin once).
Images with real TLS data route to `LoadLibraryW`; the standard zero CRT TLS
template stays on the manual loader. The host still reuses services from the
previous generation, so setup done only in `build()` beyond `from_services`,
`routes::draw` and `migrations::all` is not re-run.

What changed in the previous pass (`77b751f`):

- **Guarded controller hot slice (adopted from contender `hot-slice-2`).**
  When setup finds one simple controller file, it compiles a scaffold once
  against the app's captured `rmeta` and warms an incremental hot compile. A
  controller-only edit is checked against a `src/` snapshot (only
  `controllers/home.rs` changed; same type, struct block and action signatures),
  expanded from `#[iron::controller]` into the plain `iron::Controller` impl,
  compiled with `--emit=obj`, `opt-level=0`, `codegen-units=5` and linked
  before the scaffold rlib with `--allow-multiple-definition`. Anything else
  falls back to the full plugin path; the hot path stays disabled for that
  session after a non-controller edit. Controller action bodies, templates data
  and editions reload through this path; the scaffold keeps the existing routes
  and migrations.
- **Full plugin goes object-only (`rustc-tuner-2`).** The fallback plugin uses
  `--emit=obj` with `codegen-units=11` instead of rlib linking with whole-archive;
  `opt-level=1`, fast-isel, debug-assertions off and the entrypoint `.def`
  remain. A full plugin rebuild is the fallback for first setup, non-controller
  edits and hot-link failures.
- **Named-pipe bytes and manual PE loader (`reflective-loader`).** `rust-lld`
  writes the DLL to a per-generation named pipe, so activation POSTs raw PE
  bytes to `/__iron_dev/activate_bytes` instead of loading a fresh file from disk.
  The host maps the PE image by hand and calls the entrypoints; it falls back to
  `LoadLibraryW` when needed. Hot-slice activation sends `skip-prepare|` and
  skips `prepare` (services stay alive); initial/full activations still run
  `prepare`. Old images stay mapped. Corrupt or missing bytes keep the old
  generation; chunked HTTP request bodies still return 501.
- **Not adopted.** A real iron/axum `server::serve` host needing extra
  `--extern axum/tower` paths was skipped because those paths are build-hash
  specific. The second `watcher-paint-2` study found the watcher already near
  its ~4 ms floor and no paint gain from SSE-pushed HTML; watcher and paint are
  unchanged.
- **Stability evidence.** A separate `stability-matrix` agent ran 73/73 checks
  on the previous host: HTTP parity (GET/HEAD/POST/405, chunked 501), 2,979
  concurrent GETs over 8 reloads, 20 saves, bursts, compile/link-failure fallback
  and a 60-generation soak (handles/threads stable, private bytes +1.45 MiB,
  working set +22.4 MiB, ~0.37 MiB/generation retained DLL working set).
- **Audit hardening (`77b751f`).** A hot-slice rustc failure now retries the
  full plugin, so a valid controller edit that uses a crate-root item the hot
  scaffold does not alias compiles and serves instead of showing a false
  compiler error; only a real compile error fails the build. The hot plan and
  its updated snapshot stay available for the next ordinary controller edit.
  The manual PE mapper routes images with non-boilerplate TLS raw data,
  zero-fill or calls to `LoadLibraryW` (which installs a TLS index and thread
  blocks), while the standard 8-byte zero Rust GNU CRT TLS template stays on
  the fast manual path; the fallback temp file is removed when possible.
  Debug assertions and overflow checks remain off in the dev-only hot/full
  plugin builds. A probe edit using `crate::SEED_ROWS` passed through the
  full-plugin fallback, then the next ordinary controller edit returned to the
  hot path.

**Second tournament (six parallel contenders).** Each contender worked in
scratch; the merged result was measured by the official harness:

| Contender | Scratch measurement | Result |
|---|---:|---|
| `hot-slice-2` guarded controller slice | save→HTTP 244.8 ms median (guard 2.0, compile 168.8, link 52.0, skip-prepare activation 16.9, GET 1.2); DLL 89,088 B; 1.5 s setup | Adopted: generic parser/guards and hot compile path. |
| `rustc-tuner-2` full plugin objects | build 402.4 ms vs 445.3 ms baseline with `--emit=obj` + cgu 11 | Adopted: full plugin fallback path. |
| `reflective-loader` | activation 3.2 ms vs 21.7 ms, link 57.8 vs 67.0 ms; 40-gen soak passed | Adopted: host manual PE loader, pipe bytes, byte activation. |
| `framework-host` | real iron/axum server, activation 26.7–28.6 ms, full HTTP fidelity | Skipped: needs extra axum/tower extern paths outside `deps`; build() limitation remains. |
| `stability-matrix` | 73/73 checks on HEAD `470e6d7`; soak and concurrency clean | Evidence only; limitations documented (chunked 501, services reuse, retained DLL growth). |
| `watcher-paint-2` | watcher ~4 ms floor; no paint gain from HTML-in-SSE | No change; keep current watcher and in-place swap. |

What changed in the previous pass (`cf6cbc4`):

- **Rebuild** now bypasses cargo for source-only edits. On the fast
  `cargo rustc --bin` path, `iron dev` sets itself as `RUSTC_WRAPPER` and
  records the exact `rustc` invocations for the app's library and binary
  (arguments, directory and environment) on the last successful cargo build.
  When only `src/**/*.rs` changed, it replays those invocations directly and
  deploys the linked binary to `target/debug/<package>` (hard link, copy
  fallback). The same build adds
  `--config profile.dev.package.<package>.debug=0`, which drops debug info for
  the app crate's library as well as the stripped final binary; dependency
  fingerprints stay shared with plain builds. Rebuild falls from 1,568.3 ms to
  915.6 ms (~42%), saving the ~450-550 ms cargo startup plus ~110 ms of app
  debug info. Manifest, config or `.env` changes, a missing snapshot, a custom
  `[[bin]]`, a configured compiler wrapper (env, `.env`, or cargo config), or
  `IRON_DEV_NO_FAST_LINKER=1` run cargo again instead of replay; cargo
  recaptures when it compiles the app units, otherwise the next Rust edit falls
  back to cargo until a capturing build. Audit hardening rejects a lib-less
  snapshot when the binary links the package's own library, stores snapshots
  under `target/debug/.iron-dev-replay-<package>` with owner-only permissions
  on Unix, and sets internal wrapper variables after `.env` application.
  Replay compile errors keep the old generation serving and render the JSON
  diagnostics for the terminal and overlay; the failed-build check matches
  `build failed` for both cargo and replay. A failed replay never deploys a
  binary.
- **Paint** keeps the in-place body swap for script-free pages and the
  diagnostic `dom_update_ms` probe; this run measured 29.0 ms paint and 4.0 ms
  DOM update.
- **Swap** keeps the supervised child restart: about 230 ms is the Windows
  first-execution scan of each freshly linked executable, so the swap median
  is flat at 232.8 ms.
- **Tested and not adopted:** direct cached-link exe (contender B: 756.3 ms
  total, build 515.8 + swap 238.0) and hot-slice controller plugin (contender C:
  263.4 ms total in its sandbox, scoped to controller/route edits with a
  matching struct layout and stable API). Earlier rejected routes (full
  `cdylib`, nightly Cranelift ~5-10%, parallel frontend, paint uncapping,
  published hot patchers) are in `HOT_RELOAD.md` and
  `PERFORMANCE_BUDGET.md`.

At `77b751f`, detect (2.0 ms) and swap/warm (1.0 ms) met their budgets, and
total (245.0 ms) met the 270 ms bar, while rebuild (220.4 ms) and paint
(24.0 ms) were over their individual budgets. This pass cuts rebuild to
173.7 ms (inside 200 ms); paint remains over 20 ms. The thin host, manual PE
loader and guarded controller slice removed the old ~230 ms executable restart
scan and the fresh DLL disk scan; hot-slice rustc codegen still costs ~170 ms
and is now the main rebuild cost, while `rust-lld` no longer runs on hot edits.
Paint is near the double-rAF floor (17-33 ms at 60 Hz) even though the text
reaches the DOM in 4 ms. The in-process `cdylib` swap is a different path
measured in `HOT_RELOAD.md`.

## What it checks

Before the measured trials, the harness proves the H-01 safety properties on
the reference app:

- **Old generation serves.** It polls `GET /` every few milliseconds through a
  full build and swap. Every response must be HTTP 200 from the old generation
  while the build runs, followed by HTTP 200 from the new generation after the
  swap. A waiting page, refused connection or wrong edition fails the check.
- **A failed build keeps the old generation.** It saves a source file with a
  compile error. `GET /` must still return the previous edition with HTTP 200,
  `/__hotreload/status` must report the compiler error, and the generation
  counter must not change.

`iron dev --refresh` builds the new child while the old child serves. On
Windows the running image locks its file, so each child runs from a hard link
to the build output (a copy is the fallback if the filesystem refuses a link).
The new child starts on a fresh loopback port and the proxy switches to it only
after its first HTTP response. The zero-gap old-generation promise belongs to
this `--refresh` path: plain `iron dev` has no proxy, so it still builds before
stopping the old child and keeps the old child on a failed build, but a
successful swap must stop the old child before the new one binds the same port.

## Run it

From the repository root on a clean tree:

```sh
bun benchmarks/reload/measure.mjs \
  --playwright-dir /path/to/dir-with-node_modules \
  --out benchmarks/reload/results/$(git rev-parse --short HEAD).json
```

`--playwright-dir` is a directory whose `node_modules/playwright` has Chromium
installed. The harness first runs `cargo build --locked -p iron-cli` and then
`cargo build --locked -p reference`, unless `--skip-prebuild` is given. The two
separate builds keep the reference app's `iron-framework` features (and its
dependency artifacts) the same as the `iron dev` build; one combined build
would unify them with the CLI's defaults and rebuild on a cold cache. `iron
dev` still shares those artifacts, because it passes its fast linker only to
the final app compilation.

Useful flags: `--skip-checks` skips the two old-generation checks,
`--skip-paint` skips Chromium and leaves `paint_ms` null, `--no-warmup` skips
the unmeasured warmup reload, `--trials N` changes the measured trial count
(default 7), and `--timeout-ms N` changes the per-step timeout.

The local stability soak is separate from the budget harness:

```sh
bun benchmarks/reload/soak.mjs --out target/soak.json
```

It runs failed-build recovery without a full-plugin retry, unloaded controller
and literal reloads, concurrent `GET /` traffic through mixed rustc and
literal reloads, rapid saves, route add/remove, route edits after controller
edits, a 30-generation memory run covering the host and both worker child
processes, an idle-timeout stop/restart check, and the duplicate-route failure
and recovery. It checks that all hot timing paths are seen, records raw timings
and host/worker memory, uses a fresh temporary SQLite file, and restores
`examples/reference/src/controllers/home.rs` and `routes.iron` in `finally`.
`--workers N` changes the concurrent workers (default 16), `--worker-priority`
sets worker priority (default `above`), `--worker-idle-ms` sets the soak idle
timeout (default 10000 ms), and `--skip-prebuild` reuses `target/debug`. It is
a local soak, not a CI gate.

`iron dev` emits `Built in <n> ms` and `Ready in <n> ms` as stage markers;
`benchmarks/reload/measure.mjs` parses them as a benchmark contract, so keep
those lines stable.

Progress goes to stderr. The raw JSON goes to stdout and to `--out`. The
harness restores `examples/reference/src/controllers/home.rs` in `finally` and
exits non-zero if the restore fails.

## Reading the result

`budgets_ms` lists the four stage budgets and the 270 ms total. Each
`measurements` entry has `median_ms`, `min_ms`, `max_ms`, `within_budget` and
`trials_ms`, and `trials` holds the raw rows. `within_budget` compares the
median with the stage budget. `dom_update_ms` is diagnostic: its `budget_ms`
and `within_budget` are `null`, and it is not added to the total. Each trial
also records `rebuild_path` (`literal-patch`, `hot-compile` or `fallback`),
`hot_compile_ms` and `literal_patch_ms` from the stderr timing line; these are
evidence fields and do not change a stage total. `checks` records the
old-generation and failed-build results.

The harness measures `iron dev --refresh` on Windows GNU through the persistent
thin-plugin host: same-length plain string literal controller edits patch
cached objects, other controller edits run captured rustc replay on the hot
slice, `routes.iron` edits load as data with no compile (the route slice
still covers `src/routes.rs` edits), and other edits use the full plugin or
supervised child restart fallback. It does not measure the in-process
`cdylib` generation swap in `crates/hotreload`; `save-to-screen` in
`examples/reference/bench/results/` records the full rebuild/restart path for
the PR-01 number. The docs state which stages meet the 270 ms budget and which
do not.

## Budget gate

`gate.mjs` enforces the reload rows of `PERFORMANCE_BUDGET.md` on a recorded
result: detect ≤ 40 ms, rebuild ≤ 200 ms, swap/warm ≤ 10 ms, paint ≤ 20 ms and
total ≤ 270 ms (medians). The table in `budgets.mjs` is shared with the harness
and checked against the document, so the gate fails when the two drift.

```sh
bun benchmarks/reload/gate.mjs --result benchmarks/reload/results/<commit>.json
bun benchmarks/reload/gate.mjs --run --playwright-dir /path/to/dir-with-node_modules \
  --out benchmarks/reload/results/$(git rev-parse --short HEAD).json
```

A result passes only when it comes from a clean `examples/reference` tree, the
recorded `budgets_ms` match the document, every reported `median_ms`, `min_ms`
and `max_ms` equals the value computed from the raw `trials` rows and
`trials_ms`, each trial `total_ms` equals the sum of its stage values, both
safety checks passed, and each median is within budget.
`--run` executes `measure.mjs` (forwarding `--trials`, `--playwright-dir`,
`--out`, `--skip-prebuild`, `--skip-checks`, `--skip-paint`, `--no-warmup` and
`--timeout-ms`) and gates the fresh result; a skipped paint or safety check
fails the gate. `--json PATH` writes the gate report. Exit status is 0 on a
pass, 1 for a budget failure or an invalid result, and 2 for usage or I/O
errors.

`bun test benchmarks/reload/gate.test.mjs` covers a within-budget result, a
deliberately slow run (over budget), a slow paint run, an edited median, a
`trials_ms` mismatch, budget drift, dirty trees, skipped paint, missing
safety checks and the CI reload job setup that runs the live gate.
