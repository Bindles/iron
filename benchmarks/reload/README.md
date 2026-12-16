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
first unless `--skip-prebuild` is given.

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
