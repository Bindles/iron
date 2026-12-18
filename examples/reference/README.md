# iron reference app

The reference app is the fixed workload for iron's four published speed numbers:
**clean build**, **cold start**, **requests per second** and **save-to-screen**.
Every release measures the same app so the numbers can move only with iron, not
with the demo.

The app is small but real: a SQLite database, one migration, an idempotent seed
of 12 notes, an ORM list query and count, an ERB layout and view, and a CSS
file. It uses iron's SQLite feature only (`default-features = false, features =
["sqlite"]`), so a clean build does not compile auth, Postgres or MySQL.

## Published numbers

Measured on **2026-12-15** at commit
[`45e01ba183983464773a198168a3ecea8b7bebae`](https://github.com/Bindles/iron/commit/45e01ba183983464773a198168a3ecea8b7bebae)
(`45e01ba`, clean tree, branch `iron-auth/v1`). The measured tree contains this
app and `bench/measure.mjs`; the next commit adds this README, the raw result
file and the board updates and changes no app or benchmark code.

| Number | Published result | Raw trials |
|---|---|---|
| Clean build | **152.31 s** | 1 clean release build in a fresh target directory |
| Cold start | **61.3 ms** median | 7 trials: 38.5, 40.5, 59.1, 61.3, 63.3, 64.0, 203.9 ms |
| Requests per second | **9,758.1 req/s** median | 5 phases: 9,575.2, 9,755.0, 9,758.1, 9,796.4, 9,938.7 req/s (0 errors) |
| Save-to-screen | **4,083.3 ms** median | 5 trials: 3,416.6, 3,849.9, 4,083.3, 4,132.8, 4,666.2 ms |

The raw JSON with every trial and phase is
[`bench/results/45e01ba.json`](bench/results/45e01ba.json).

### Machine and tools

| | |
|---|---|
| Machine | Windows 11 Home, build 10.0.26300, x64 |
| CPU | 11th Gen Intel Core i5-11400 @ 2.60 GHz, 12 logical cores |
| Memory | 15.7 GiB |
| Rust | rustc 1.100.1 (20ddd0171 2026-11-25), cargo 1.100.1 (3acc79c0c 2026-11-05) |
| Runner | bun 1.4.2; Bun's `node:http` client for load |
| Browser | Playwright 1.55.0, headless Chromium, viewport 1280x800 |

### How each number was measured

- **Clean build** — `cargo build --locked --release -p reference` with
  `--target-dir` set to a fresh temporary directory that did not exist before.
  This includes all dependencies and the workspace release profile (thin LTO,
  codegen-units = 1, debug line-tables-only, symbols stripped). The directory
  is deleted after the run, including when the build fails.
- **Cold start** — spawn the release binary with `IRON_ENV=production`,
  `HOST=127.0.0.1`, a free port and `IRON_DATABASE=sqlite:<new temp file>`. The
  timer starts just before spawn. The trial ends when `GET /` first returns HTTP
  200 with the seeded home page in the body, so it covers process start,
  migrations, the idempotent seed, the SQLite query, ERB render and the first
  response. Each trial uses a new database. Trial 1 was 203.9 ms (first run of
  the freshly built binary); trials 2–7 were 38.5–64.0 ms, giving the 61.3 ms
  median.
- **Requests per second** — one release server process with a fresh SQLite
  database, warmed for 2 s, then five measured 5 s phases with 32 keep-alive
  clients on `127.0.0.1` requesting `GET /` through Bun's `node:http` client on
  the same machine. Every response must be HTTP 200 and contain the page (mean
  3,773 bytes). The median of the five phase rates is published. The client
  shares the CPU with the server, so this is an end-to-end same-machine
  measurement, not a server-only ceiling.
- **Save-to-screen** — run `iron dev --refresh` with the workspace debug target,
  load the page in headless Chromium, then save an edit to the `EDITION` literal
  in `src/controllers/home.rs`. The timer starts with the atomic save and ends
  two animation frames after `#edition` shows the new text (the historical
  two-frame definition; the current reload bar harness in
  `benchmarks/reload/measure.mjs` ends after the first rendered frame, see
  below). One unmeasured
  warmup cycle (3,883.1 ms) runs first; the five measured trials are listed
  above. The script restores the source file in `finally` and exits non-zero if
  the restore fails.

### Noise and the reload baseline

These are single-machine measurements on a shared Windows PC. In this run the
five throughput phases spanned 9,575–9,939 req/s (about 4%); an earlier run on
the same machine spanned about 25%. Cold start and save-to-screen also have a
slow tail (the first cold trial and the slowest save trial are visible above).
Compare medians across repeated runs on the same machine and treat small
differences as noise.

PR-01 provides the fixed app, the committed baseline and the raw trials.
**Save-to-screen here is the persistent thin-plugin `iron dev --refresh` path
(with the supervised restart fallback):** save → rebuild → swap → browser
reload → paint. The latest clean seven-trial run at commit `9665c00` measured
detect 8.0 ms, rebuild 1.6 ms, swap/warm/first request 4.0 ms and paint
15.0 ms (total 29.1 ms; all four stages and the total are inside the budgets),
with the text reaching the DOM in 3.0 ms and the old two-frame paint diagnostic
at 31.0 ms; raw trials are in `benchmarks/reload/results/9665c00.json`. Trial 1
was a length-changing controller edit on captured rustc (rebuild 176.1 ms,
total 263.0 ms); trials 2-7 were same-length plain string literal edits on the
guarded literal fast path inside a direct const initializer (rebuild 1.5-2.1 ms,
literal patch 0.2-0.3 ms). General non-literal controller compiles remain
roughly 180-210 ms depending on host noise. One raw detect trial was 68 ms; the
median is 8.0 ms. Paint is measured with a 0 ms timer after the first animation
frame following the DOM change (after that frame's renderer paint; display
presentation is not observable from the page). The previous clean run at
`0d491d0` measured 8.0 / 1.6 / 3.9 / 17.0 ms (total 30.5 ms; two-frame
diagnostic 31.0 ms; `benchmarks/reload/results/0d491d0.json`), before it
`58874fa` measured 2.0 / 187.1 / 4.1 / 14.0 ms (total 210.8 ms; two-frame
diagnostic 30.0 ms; `benchmarks/reload/results/58874fa.json`), `fcfd795`
measured 2.0 / 181.0 / 4.0 / 9.0 ms (total 195.7 ms; two-frame diagnostic
24.0 ms; `benchmarks/reload/results/fcfd795.json`), `b2cb2bd` measured 8.0 /
182.2 / 4.1 / 11.0 ms (total 211.5 ms; two-frame diagnostic 26.0 ms;
`benchmarks/reload/results/b2cb2bd.json`), and `38125f3` (two-frame paint)
measured 9.0 / 182.1 / 4.2 / 32.0 ms (total 228.6 ms;
`benchmarks/reload/results/38125f3.json`). The local soak
(`benchmarks/reload/soak.mjs`) passed at `9665c00`; raw result
`benchmarks/reload/results/soak-9665c00.json`.
A route-edit benchmark (`benchmarks/reload/routes.mjs`) at `9665c00` measured
detect 3.0, rebuild 184.1 (hot compile 183.0), swap 6.6, request 4.0 ms, total
199.5 ms median, against 481.3 ms total for a full plugin fallback edit in the
same run; raw trials are in `benchmarks/reload/results/routes-9665c00.json`.
The previous clean route run at `0d491d0` measured total 201.6 ms against
501.6 ms; at `b75d0ca` total 206.1 ms against 505.9 ms; at `3d6be46` total
202.8 ms against 500.1 ms; at `9998387` total 253.7 ms against 554.2 ms.
`benchmarks/reload/README.md`, `benchmarks/reload/ROUTES.md` and
`PERFORMANCE_BUDGET.md` record the method and history. The harness is `benchmarks/reload/measure.mjs`; the baseline at commit
`9f6ef8f` measured 22.0 / 2,528.7 / 333.9 / 51.0 ms (total 2,927.3 ms) in
`benchmarks/reload/results/9f6ef8f.json`. On 2026-12-16 at commit `a9e9a51` the
same harness measured
14.0 / 2,031.9 / 240.3 / 36.0 ms medians (total 2,327.1 ms) after the
fast-linker, short-probe and paint changes, with the runtime error overlay and
`iron doctor` added in the same pass; raw trials are in
`benchmarks/reload/results/a9e9a51.json`. Later on 2026-12-16 at commit
`ca6e32a` it measured 12.0 / 1,568.3 / 232.2 / 26.0 ms medians (total
1,841.5 ms), with the text reaching the DOM in 4.0 ms, after stripping the dev
binary and switching script-free pages to an in-place body swap; raw trials
are in `benchmarks/reload/results/ca6e32a.json`. The next 2026-12-16 pass at
commit `cf6cbc4` measured 12.0 / 915.6 / 232.8 / 29.0 ms medians (total
1,192.6 ms), with the text reaching the DOM in 4.0 ms, after direct rustc
replay for source-only edits and `profile.dev.package.reference.debug=0`; raw
trials are in `benchmarks/reload/results/cf6cbc4.json` (the pre-hardening run
at `57b302c` measured 16.0 / 937.1 / 229.3 / 23.0 ms, total 1,207.4 ms). On
2026-12-16 at commit `0a9f515` the persistent thin-plugin host and native
watcher measured 3.0 / 409.8 / 24.6 / 27.0 ms medians (total 462.7 ms), with
the text reaching the DOM in 4.0 ms; raw trials are in
`benchmarks/reload/results/0a9f515.json` (the first clean run at `6d73d5a`
measured total 479.9 ms in `benchmarks/reload/results/6d73d5a.json`). The
pass at commit `895e6b2` measured 8.0 / 223.5 / 1.0 / 29.0 ms medians (total
260.7 ms), and the audit-hardened pass at `77b751f` measured
2.0 / 220.4 / 1.0 / 24.0 ms medians (total 245.0 ms, inside the 270 ms total
budget), with the text reaching the DOM in 4.0 ms; raw trials are in
`benchmarks/reload/results/895e6b2.json` and
`benchmarks/reload/results/77b751f.json`. The next pass at `53309e0` measured
8.0 / 187.0 / 3.4 / 30.0 ms medians (total 228.6 ms, inside the 270 ms total
budget; rebuild now inside the 200 ms budget, paint still over 20 ms), with the
text reaching the DOM in 4.0 ms; raw trials are in
`benchmarks/reload/results/53309e0.json`. The clean run at `0ed78dc` measured
8.0 / 173.7 / 3.5 / 27.0 ms medians (total 211.3 ms, inside the 270 ms total
budget; rebuild inside 200 ms, paint still over 20 ms), with the text reaching
the DOM in 4.0 ms; raw trials are in `benchmarks/reload/results/0ed78dc.json`.
This app remains the fixed workload.

## Run the app

```sh
cargo run -p reference
# open http://127.0.0.1:3000
```

`PORT`, `HOST`, `IRON_ENV` and `IRON_DATABASE` (`sqlite:<path>`) work as in any
iron app. Without `IRON_DATABASE`, the app uses `db/reference.sqlite3` under
this directory. The app sets its views and public paths from its own root, so
it works from any working directory. Access request logging is off: the
workload measures the framework path, not stdout.

## Test

```sh
cargo test -p reference
```

The smoke test applies migrations twice, seeds twice (12 new notes, then 0),
checks the row count, renders `/`, and checks that an unknown route is 404.

## Layout

| Path | Purpose |
|---|---|
| `src/main.rs`, `src/lib.rs` | Binary entry point, config, `prepare`, seed rows |
| `src/models/mod.rs` | `Note` model (`notes` table) |
| `src/migrations.rs` | `create_notes` migration with a `position` index |
| `src/controllers/home.rs` | `HomeController::index`; the `EDITION` marker edited by save-to-screen |
| `src/routes.rs` | `GET /` |
| `views/layouts/application.html.erb`, `views/home/index.html.erb` | ERB page |
| `public/app.css` | Stylesheet |
| `tests/reference.rs` | Smoke test |
| `bench/measure.mjs` | The four-number benchmark script |
| `bench/results/<commit>.json` | Raw published result for a commit |

## Measure

From the repository root, on a clean tree (so the recorded commit is real):

```sh
bun examples/reference/bench/measure.mjs \
  --playwright-dir /path/to/dir-with-node_modules \
  --out examples/reference/bench/results/$(git rev-parse --short HEAD).json
```

`--playwright-dir` is a directory whose `node_modules/playwright` has Chromium
installed (for example, a folder where you ran `npm install playwright` and
`npx playwright install chromium`). The script also needs `cargo`, `rustc`, git
and enough free disk for one fresh release target directory, which it deletes
at the end.

The script prints progress to stderr and the raw JSON to stdout and `--out`.
Useful flags: `--skip-save-to-screen`, `--skip-runtime`,
`--skip-clean-build --binary <path>`, `--trials-cold N`, `--trials-rps N`
(default 5), `--rps-seconds N`, `--rps-concurrency N`, `--trials-save N`, and
`--help`. `save-to-screen` first runs `cargo build --locked -p iron-cli -p
reference` in the workspace target (skipped with `--skip-prebuild`) and kills
the `iron dev` process tree on exit.
