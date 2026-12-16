# Reload budget harness

`measure.mjs` measures the four stages of the 270 ms reload bar on
`examples/reference` through the real `iron dev --refresh` loop. This is the
supervised process-restart path; it is separate from the in-process `cdylib`
generation swap in `crates/hotreload`.

| Stage | Budget | Start | End |
|---|---:|---|---|
| Detect the save | 40 ms | start of the atomic save of the `EDITION` marker | `Restarting: Rust source changed` |
| Rebuild | 200 ms | watcher detects the save | `Built in <n> ms` after cargo exits |
| Swap, warm, first request | 10 ms | build finished | `Ready in <n> ms` after the new child answers its first `GET /` on loopback |
| Paint the change | 20 ms | new generation is ready and the proxy pushes the swap | `Date.now()` two animation frames after `#edition` shows the new text in headless Chromium (in-page body swap for script-free pages, otherwise a full reload) |

The harness also records a diagnostic `dom_update_ms`: the first time a
`MutationObserver` sees `#edition` with the new text. It has no budget and is
not part of the total.

The published run uses the median of seven measured reloads, records the
machine, toolchain, commit and raw trials, and is saved under `results/`.

## Published result

Measured on **2026-12-16** at commit
[`ca6e32a141ad92a07247e12841e10eeab71ef6ff`](https://github.com/Bindles/iron/commit/ca6e32a141ad92a07247e12841e10eeab71ef6ff)
(`ca6e32a`, clean tree, branch `hot-reload/behold`):

| Stage | Budget | Median | Within budget | Raw trials (ms) |
|---|---:|---:|---|---|
| Detect the save | 40 ms | **12.0 ms** | yes | 10, 12, 15, 12, 21, 12, 7 |
| Rebuild | 200 ms | **1,568.3 ms** | no | 1,568.3, 1,559.8, 1,551.5, 1,642.8, 1,586.7, 1,609.6, 1,557.5 |
| Swap, warm, first request | 10 ms | **232.2 ms** | no | 232.2, 231.9, 228.8, 221.9, 242.9, 233.8, 238.7 |
| DOM update (diagnostic) | — | **4.0 ms** | — | 4, 15, 4, 4, 21, 14, 4 |
| Paint the change | 20 ms | **26.0 ms** | no | 31, 25, 31, 19, 26, 35, 25 |
| **Total** | **270 ms** | **1,841.5 ms** | no | 1,841.5, 1,828.7, 1,826.3, 1,895.7, 1,876.6, 1,890.4, 1,828.2 |

Machine: Windows 11 Home 10.0.26300, Intel Core i5-11400 @ 2.60 GHz (12
logical cores), 15.7 GiB; rustc/cargo 1.100.1, Bun 1.4.2, Playwright 1.55.0
(headless Chromium). Raw JSON with all trials and toolchain fields:
[`results/ca6e32a.json`](results/ca6e32a.json).

The safety checks passed in the same run: 310 old-generation HTTP 200 responses
during the build, 0 failures, and the new generation served after the switch;
the failed build kept the old generation at HTTP 200 with the compiler error in
`/__hotreload/status` and an unchanged generation counter.

The previous published run at `a9e9a51` measured 14.0 / 2,031.9 / 240.3 /
36.0 ms (total 2,327.1 ms), clean tree, in
[`results/a9e9a51.json`](results/a9e9a51.json). The baseline at `9f6ef8f`
measured 22.0 / 2,528.7 / 333.9 / 51.0 ms (total 2,927.3 ms), and a
same-session control at the branch point `d6871ab` measured 14.0 / 3,495.0 /
383.3 / 30.0 ms (total 3,957.4 ms) in
[`results/d6871ab.json`](results/d6871ab.json). Shared-host run variation is
visible in the raw trials; compare medians and the control together.

What changed in this pass:

- **Rebuild** now strips the final app binary (`-C strip=symbols` and
  `-C debuginfo=0` on the `cargo rustc --bin` invocation). The reference exe
  drops from 137 MB to 10 MB and the rebuild median falls from 2,031.9 ms to
  1,568.3 ms; dependency fingerprints stay shared with plain builds and
  `IRON_DEV_NO_FAST_LINKER=1` still keeps the system linker.
- **Paint** swaps the body of a script-free page in place instead of
  reloading: the EventSource stays open, scroll is kept, and only the HTML
  changes. A page with application scripts, a changed `<head>`, a redirected
  or non-HTML response, a failed fetch or a page without `DOMParser`/`fetch`
  falls back to the old full reload. The probe re-arms for
  the new expected edition on each in-page update and also records when the
  text reaches the DOM (`dom_update_ms`, 4.0 ms median).
- **Swap** keeps the supervised child restart: a fresh child process still
  pays the Windows first-execution scan of each freshly linked image. The
  early-exit check for a new child that dies at startup was inverted in the
  previous audit-fix commit; this pass fixes it so swaps work again.
- **Tested and not adopted:** nightly Cranelift (~5-10% rebuild gain, not worth
  the toolchain switch), nightly parallel frontend (no incremental gain), and
  an in-process `cdylib` prototype (fresh DLL load still paid ~250 ms Windows
  scan; build was slower). Details are in `HOT_RELOAD.md`.

Only the detect stage meets its budget. Rebuild, swap/warm and paint are still
over budget on this supervised `iron dev --refresh` process-restart path. The
paint median is near the double-rAF floor (17-33 ms at 60 Hz) even though the
text reaches the DOM in ~5 ms; the in-process `cdylib` swap is a different
path measured in `HOT_RELOAD.md`.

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
