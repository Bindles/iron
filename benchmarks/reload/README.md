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
[`77b751f210998d213d257808378a3782f5f67f29`](https://github.com/Bindles/iron/commit/77b751f210998d213d257808378a3782f5f67f29)
(`77b751f`, clean tree, branch `hot-reload/behold`):

| Stage | Budget | Median | Within budget | Raw trials (ms) |
|---|---:|---:|---|---|
| Detect the save | 40 ms | **2.0 ms** | yes | 3, 3, 2, 2, 2, 7, 2 |
| Rebuild | 200 ms | **220.4 ms** | no | 220.4, 214.2, 208.1, 222.5, 219, 227.6, 224.1 |
| Swap, warm, first request | 10 ms | **1.0 ms** | yes | 1, 1.1, 1, 1, 1, 1, 1.1 |
| DOM update (diagnostic) | — | **4.0 ms** | — | 4, 3, 3, 4, 4, 4, 4 |
| Paint the change | 20 ms | **24.0 ms** | no | 20, 24, 33, 34, 23, 23, 34 |
| **Total** | **270 ms** | **245.0 ms** | yes | 244.4, 242.3, 244.1, 259.5, 245, 258.6, 261.2 |

Machine: Windows 11 Home 10.0.26300, Intel Core i5-11400 @ 2.60 GHz (12
logical cores), 15.7 GiB; rustc/cargo 1.100.1, Bun 1.4.2, Playwright 1.55.0
(headless Chromium). Raw JSON with all trials and toolchain fields:
[`results/77b751f.json`](results/77b751f.json).

The safety checks passed in the same run: 240 old-generation HTTP 200 responses
during the build (2,488 requests during the check), 0 failures, and 8 new-generation
200 responses after ready; the failed build kept the old generation at HTTP 200
with the compiler error in `/__hotreload/status` and an unchanged generation
counter (generation 2).

The previous clean run at `895e6b2` measured 8.0 / 223.5 / 1.0 / 29.0 ms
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

What changed in this pass:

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

The official clean run is **245.0 ms total** (47.1% below `0a9f515`'s 462.7 ms,
4.9× faster than `cf6cbc4`'s 1,192.6 ms) and is inside the 270 ms total budget.
Detect (2.0 ms) and swap/warm (1.0 ms) are inside budget; rebuild (220.4 ms) and
paint (24.0 ms) remain over their individual budgets. The hot slice is scoped to
one simple controller and falls back to the full plugin for other edits (and on
any hot compile failure); full rebuilds still need rustc codegen. Images with
real TLS data route to `LoadLibraryW`; the standard zero CRT TLS template stays
on the manual loader. The host still reuses services from the previous
generation, so setup done only in `build()` beyond `from_services`,
`routes::draw` and `migrations::all` is not re-run.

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

Detect (2.0 ms) and swap/warm (1.0 ms) meet their budgets, and total (245.0 ms)
meets the 270 ms bar. Rebuild (220.4 ms) is still over 200 ms and paint (24.0 ms)
is over 20 ms. The thin host, manual PE loader and guarded controller slice
removed the old ~230 ms executable restart scan and the fresh DLL disk scan, but
hot-slice rustc codegen and rust-lld linking still cost ~220 ms; paint is near
the double-rAF floor (17-33 ms at 60 Hz) even though the text reaches the DOM in
4 ms. The in-process `cdylib` swap is a different path measured in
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
