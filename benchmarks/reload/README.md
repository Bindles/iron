# Reload budget harness

`measure.mjs` measures the four stages of the 270 ms reload bar on
`examples/reference` through the real `iron dev --refresh` loop. This is the
supervised process-restart path; it is separate from the in-process `cdylib`
generation swap in `crates/hotreload`.

| Stage | Budget | Start | End |
|---|---:|---|---|
| Detect the save | 40 ms | start of the atomic save of the `EDITION` marker | `Restarting: Rust source changed` |
| Rebuild | 200 ms | watcher detects the save | `Built in <n> ms` after the rebuild succeeds (captured rustc replay for source-only edits, otherwise cargo exits) |
| Swap, warm, first request | 10 ms | build finished | `Ready in <n> ms` after the new child answers its first `GET /` on loopback |
| Paint the change | 20 ms | new generation is ready and the proxy pushes the swap | `Date.now()` two animation frames after `#edition` shows the new text in headless Chromium (in-page body swap for script-free pages, otherwise a full reload) |

The harness also records a diagnostic `dom_update_ms`: the first time a
`MutationObserver` sees `#edition` with the new text. It has no budget and is
not part of the total.

The published run uses the median of seven measured reloads, records the
machine, toolchain, commit and raw trials, and is saved under `results/`.

## Published result

Measured on **2026-12-16** at commit
[`cf6cbc443225d7f752e3bc54dc5a17df264735ea`](https://github.com/Bindles/iron/commit/cf6cbc443225d7f752e3bc54dc5a17df264735ea)
(`cf6cbc4`, clean tree, branch `hot-reload/behold`):

| Stage | Budget | Median | Within budget | Raw trials (ms) |
|---|---:|---:|---|---|
| Detect the save | 40 ms | **12.0 ms** | yes | 11, 14, 12, 12, 12, 18, 23 |
| Rebuild | 200 ms | **915.6 ms** | no | 919.8, 938.3, 920.7, 914.4, 906.9, 905.5, 915.6 |
| Swap, warm, first request | 10 ms | **232.8 ms** | no | 232.8, 227.7, 232.8, 221.3, 234.3, 233.4, 265 |
| DOM update (diagnostic) | — | **4.0 ms** | — | 5, 4, 4, 16, 5, 4, 4 |
| Paint the change | 20 ms | **29.0 ms** | no | 29, 31, 30, 29, 25, 19, 24 |
| **Total** | **270 ms** | **1,192.6 ms** | no | 1,192.6, 1,211, 1,195.5, 1,176.7, 1,178.2, 1,175.9, 1,227.6 |

Machine: Windows 11 Home 10.0.26300, Intel Core i5-11400 @ 2.60 GHz (12
logical cores), 15.7 GiB; rustc/cargo 1.100.1, Bun 1.4.2, Playwright 1.55.0
(headless Chromium). Raw JSON with all trials and toolchain fields:
[`results/cf6cbc4.json`](results/cf6cbc4.json).

The safety checks passed in the same run: 163 old-generation HTTP 200 responses
during the build (221 requests during the check), 0 failures, and the new
generation served after the switch; the failed build kept the old generation at
HTTP 200 with the compiler error in `/__hotreload/status` and an unchanged
generation counter (generation 2).

The pre-hardening run at `57b302c` measured 16.0 / 937.1 / 229.3 / 23.0 ms
(total 1,207.4 ms) in [`results/57b302c.json`](results/57b302c.json). The
previous published pass at `ca6e32a` measured 12.0 / 1,568.3 / 232.2 / 26.0 ms
(total 1,841.5 ms) in [`results/ca6e32a.json`](results/ca6e32a.json). Earlier
runs: `a9e9a51` 14.0 / 2,031.9 / 240.3 / 36.0 ms (total 2,327.1 ms) in
[`results/a9e9a51.json`](results/a9e9a51.json); the baseline at `9f6ef8f`
measured 22.0 / 2,528.7 / 333.9 / 51.0 ms (total 2,927.3 ms); and a
same-session control at the branch point `d6871ab` measured 14.0 / 3,495.0 /
383.3 / 30.0 ms (total 3,957.4 ms) in
[`results/d6871ab.json`](results/d6871ab.json). Shared-host run variation is
visible in the raw trials; compare medians and the control together.

What changed in this pass:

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
- **Tested and not adopted:** a thin-plugin DLL spike showed synthetic tiny
  DLLs fresh-load in 0.6-2.4 ms, and host-exe exports/imports or a framework
  `dylib` work on Windows GNU, but a full reference `cdylib` is still 10.1 MB
  and 249.5 ms fresh load. A real thin-plugin reference prototype (framework in
  a stable host, shared `serde`/`serde_json`/`tokio` type identity) is the next
  route to attack the swap floor; PE's 65,535 export cap and Rust ABI/state
  sharing are open constraints. Earlier rejected routes (nightly Cranelift
  ~5-10%, parallel frontend, in-process `cdylib`, paint uncapping, published
  hot patchers) are in `HOT_RELOAD.md` and `PERFORMANCE_BUDGET.md`.

Only the detect stage meets its budget. Rebuild, swap/warm and paint are still
over budget on this supervised `iron dev --refresh` process-restart path. The
remaining ~0.92 s rebuild is the warm incremental compile of the app's own
library and binary (about 0.46 s each in the lab); the paint median is near the
double-rAF floor (17-33 ms at 60 Hz) even though the text reaches the DOM in
~4 ms. The in-process `cdylib` swap is a different path measured in
`HOT_RELOAD.md`.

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
installed. The harness runs `cargo build --locked -p iron-cli -p reference`
first unless `--skip-prebuild` is given. That plain build shares dependency
artifacts with `iron dev`, which passes its fast linker only to the final app
compilation.

Useful flags: `--skip-checks` skips the two old-generation checks,
`--skip-paint` skips Chromium and leaves `paint_ms` null, `--no-warmup` skips
the unmeasured warmup reload, `--trials N` changes the measured trial count
(default 7), and `--timeout-ms N` changes the per-step timeout.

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
and `within_budget` are `null`, and it is not added to the total. `checks`
records the old-generation and failed-build results.

The harness measures the supervised `iron dev --refresh` path: a cargo rebuild
and a fresh child process. It does not measure the in-process `cdylib`
generation swap in `crates/hotreload`; `save-to-screen` in
`examples/reference/bench/results/` records the full rebuild/restart path for
the PR-01 number. The docs state which stages meet the 270 ms budget and which
do not.
