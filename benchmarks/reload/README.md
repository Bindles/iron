# Reload budget harness

`measure.mjs` measures the four stages of the 270 ms reload bar on
`examples/reference` through the real `iron dev --refresh` loop. Source-only
edits on Windows GNU go through a persistent thin-plugin host; other edits
fall back to the supervised process-restart path. It is separate from the
in-process `cdylib` generation swap in `crates/hotreload`.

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
[`0a9f515758c08eeebebfdf1d52e84dcf839a05dc`](https://github.com/Bindles/iron/commit/0a9f515758c08eeebebfdf1d52e84dcf839a05dc)
(`0a9f515`, clean tree, branch `hot-reload/behold`):

| Stage | Budget | Median | Within budget | Raw trials (ms) |
|---|---:|---:|---|---|
| Detect the save | 40 ms | **3.0 ms** | yes | 3, 2, 3, 3, 2, 8, 3 |
| Rebuild | 200 ms | **409.8 ms** | no | 420, 408.9, 408.1, 409.8, 406.6, 412.8, 421.3 |
| Swap, warm, first request | 10 ms | **24.6 ms** | no | 24, 25.7, 24.6, 24.4, 24.7, 24.9, 24.1 |
| DOM update (diagnostic) | — | **4.0 ms** | — | 3, 3, 4, 4, 4, 3, 4 |
| Paint the change | 20 ms | **27.0 ms** | no | 28, 25, 27, 22, 27, 29, 29 |
| **Total** | **270 ms** | **462.7 ms** | no | 475, 461.6, 462.7, 459.2, 460.3, 474.7, 477.4 |

Machine: Windows 11 Home 10.0.26300, Intel Core i5-11400 @ 2.60 GHz (12
logical cores), 15.7 GiB; rustc/cargo 1.100.1, Bun 1.4.2, Playwright 1.55.0
(headless Chromium). Raw JSON with all trials and toolchain fields:
[`results/0a9f515.json`](results/0a9f515.json).

The safety checks passed in the same run: 73 old-generation HTTP 200 responses
during the build (87 requests during the check), 0 failures, and 6 new-generation
200 responses after ready; the failed build kept the old generation at HTTP 200
with the compiler error in `/__hotreload/status` and an unchanged generation
counter (generation 2).

The previous clean run at `6d73d5a` measured 8.0 / 422.4 / 24.6 / 29.0 ms
(total 479.9 ms) in [`results/6d73d5a.json`](results/6d73d5a.json). The earlier
published pass at `cf6cbc4` measured 12.0 / 915.6 / 232.8 / 29.0
ms (total 1,192.6 ms) in [`results/cf6cbc4.json`](results/cf6cbc4.json).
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

- **Persistent thin-plugin host.** On Windows GNU, the first build sets up a
  host process from the captured binary invocation and exports its symbols.
  A source-only edit compiles the app as a plugin from copied sources plus a
  generated entrypoint, links it with the captured library arguments against a
  reduced host import library (`nm` + `dlltool`), and activates it with one
  loopback POST. The host loads the DLL, runs app `prepare` (migrations and
  seed) on a fresh Tokio runtime and swaps the router; old DLLs stay mapped so
  in-flight requests never run unloaded code. Setup/link failures and
  non-Windows hosts fall back to replay/process restart; plugin compile errors
  keep the old generation. Later generations reuse the host's `AppServices` and
  run `routes::draw` plus `migrations::all`, so setup done directly in the app's
  `build()` beyond those services is not re-run (documented limitation).
  Rebuild is 409.8 ms
  and swap/warm 24.6 ms (fresh DLL Windows load scan ~19 ms + prepare ~2 ms).
- **Tournament flags (contender A).** The plugin keeps `opt-level=1` with
  `lto=off`, `embed-bitcode=no`, adds `debug-assertions=off`,
  `codegen-units=16` and `llvm-args=-fast-isel`, emits `metadata,link` (no
  dep-info), exports only `iron_thin_build`/`iron_thin_prepare` via a `.def`,
  and links with `--gc-sections --strip-all --icf=all --file-alignment=512
  --section-alignment=4096`. The live plugin disables debug assertions as a
  documented dev-only tradeoff.
- **Native watcher (contender D).** Windows change handles wake the loop for
  the root (non-recursive, for `Cargo.toml`/`.env`) and `src`, `config`,
  `views`, `public` (recursive); the 40 ms content scan remains as the
  fallback. Detect median is 3.0 ms (was 12.0 ms; build writes under `target/`
  do not wake it).
- **Render and paint.** Keep the in-place body swap; paint is still the
  double-rAF floor at 29.0 ms with 4.0 ms DOM update.

**Tournament (four parallel contenders, serial judge round).** Each contender
worked in scratch only and returned a reproducible benchmark. The judge ran all
four serially on the idle host; the A, C and D medians below are from that
round, and B's median is its 5-trial contender report:

| Contender | Serial median save→new HTTP 200 | Result |
|---|---:|---|
| C hot-slice controller plugin | 263.4 ms (compile 173.3 + link 61.5 + activate 24.6) | Fastest in its sandbox, not adopted: only controller/route edits with matching struct layout and stable app API; needs a generated base scaffold and new imports regenerate the import library (~0.6–1.1 s setup). Listed as a future scoped fast path. |
| A thin-plugin runtime flags | 478.8 ms (compile 387.8 + link 64.2 + activate 21.7, plugin 168,448 B) | Adopted: merged into the persistent thin host. |
| B direct cached-link exe | 756.3 ms (build 515.8 + swap 238.0; contender 5-trial report) | Not adopted: slower than the thin host and Windows-GNU-only link-plan caching. |
| D native watcher + paint/control study | detect 9.2 ms vs 30.5 ms with 40 ms poll; paint already at two-rAF floor | Watcher adopted; HTTP transport and paint rewrites dropped (noise-level gain). |

The combined result is 462.7 ms total, 61.2% below the 1,192.6 ms published at
`cf6cbc4` (2.6× faster). The remaining rebuild floor is rustc compiling the
whole app plugin (~385–400 ms); hot-slice shows a controller-only edit can
reach ~263 ms, but it is not general enough to ship without more guards.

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

Detect still meets its budget; rebuild (409.8 ms), swap/warm (24.6 ms) and
paint (27.0 ms) are over budget. The thin host removed the ~230 ms executable
restart scan, but rustc compiling the app plugin (~0.39 s) and the ~19 ms fresh
DLL load scan remain; paint is near the double-rAF floor (17-33 ms at 60 Hz)
even though the text reaches the DOM in 4 ms. The in-process `cdylib` swap is a
different path measured in `HOT_RELOAD.md`.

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
