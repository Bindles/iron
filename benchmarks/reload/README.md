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
| Paint the change | 20 ms | new generation is ready and the proxy pushes the swap | `Date.now()` two animation frames after `#edition` shows the new text in headless Chromium |

The published run uses the median of seven measured reloads, records the
machine, toolchain, commit and raw trials, and is saved under `results/`.

## Published result

Measured on **2026-12-16** at commit
[`a9e9a519a0ae8e843d8372b07dc9e385314fcccc`](https://github.com/Bindles/iron/commit/a9e9a519a0ae8e843d8372b07dc9e385314fcccc)
(`a9e9a51`, clean tree, branch `hot-reload/behold`):

| Stage | Budget | Median | Within budget | Raw trials (ms) |
|---|---:|---:|---|---|
| Detect the save | 40 ms | **14.0 ms** | yes | 42, 8, 18, 14, 24, 14, 11 |
| Rebuild | 200 ms | **2,031.9 ms** | no | 1,687.1, 1,701.8, 2,031.9, 2,399.2, 2,279.1, 1,726.2, 2,789.1 |
| Swap, warm, first request | 10 ms | **240.3 ms** | no | 240.8, 255.7, 241.2, 238.9, 240.3, 234.3, 234.9 |
| Paint the change | 20 ms | **36.0 ms** | no | 38, 28, 36, 24, 34, 39, 43 |
| **Total** | **270 ms** | **2,327.1 ms** | no | 2,007.9, 1,993.5, 2,327.1, 2,676.1, 2,577.4, 2,013.5, 3,078.0 |

Machine: Windows 11 Home 10.0.26300, Intel Core i5-11400 @ 2.60 GHz (12
logical cores), 15.7 GiB; rustc/cargo 1.100.1, Bun 1.4.2, Playwright 1.55.0
(headless Chromium). Raw JSON with all trials and toolchain fields:
[`results/a9e9a51.json`](results/a9e9a51.json).

The safety checks passed in the same run: 493 old-generation HTTP 200 responses
during the build, 0 failures, and the new generation served after the switch;
the failed build kept the old generation at HTTP 200 with the compiler error in
`/__hotreload/status` and an unchanged generation counter.

The previous baseline at `9f6ef8f` measured 22.0 / 2,528.7 / 333.9 / 51.0 ms
(total 2,927.3 ms). A same-session control at the branch point `d6871ab`
before these changes measured 14.0 / 3,495.0 / 383.3 / 30.0 ms (total
3,957.4 ms), clean tree, in [`results/d6871ab.json`](results/d6871ab.json).
Shared-host run variation is visible in the raw trials; compare medians and
the control together.

What changed in this pass:

- **Rebuild** calls `cargo rustc --bin <package> -- -C linker=<rust-lld path>`
  for the app binary only. Dependency fingerprints stay shared with plain
  `cargo build` and `cargo test`, so there is no full dependency rebuild when
  switching between them. `IRON_DEV_NO_FAST_LINKER=1` keeps the system linker.
- **Swap** probes the new child with a 5 ms connect timeout instead of 100 ms
  (Windows makes a failed connect wait for the full timeout), removing up to
  ~100 ms of detection lag. About 230-250 ms remains as the Windows
  first-execution scan of each freshly linked exe (measured independent of
  path and size); the child itself answers in 25-55 ms once its content is
  cached. `IRON_DEV_TIMING=1` prints reserve/spawn/probe/ready/stop-old ms.
- **Paint** sets `TCP_NODELAY` on the proxy's accepted and upstream
  connections and reloads before overlay cleanup. The probe still waits two
  animation frames, a 17-33 ms floor at 60 Hz.

Only the detect stage meets its budget. Rebuild, swap/warm and paint are over
budget on this supervised `iron dev --refresh` process-restart path; the
in-process `cdylib` swap is a different path measured in `HOT_RELOAD.md`.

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
median with the stage budget. `checks` records the old-generation and failed
build results.

The harness measures the supervised `iron dev --refresh` path: a cargo rebuild
and a fresh child process. It does not measure the in-process `cdylib`
generation swap in `crates/hotreload`; `save-to-screen` in
`examples/reference/bench/results/` records the full rebuild/restart path for
the PR-01 number. The docs state which stages meet the 270 ms budget and which
do not.
