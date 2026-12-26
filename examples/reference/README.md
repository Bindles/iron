# iron reference app

The reference app is the fixed workload for iron's four published speed numbers:
**clean build**, **cold start**, **requests per second** and **save-to-screen**.
Every release measures the same app so the numbers can move only with iron, not
with the demo.

The app is small but real: a SQLite database, one migration, an idempotent seed
of 12 notes, an ORM list query and count, an ERB layout and view, and a CSS
file. It uses iron's SQLite, auth and passkey features only
(`default-features = false, features = ["sqlite", "auth", "passkey"]`), so a
clean build does not compile Postgres or MySQL. The two auth scopes and the
passkey ceremony were added after the published numbers at `45e01ba`; the
home page workload is unchanged.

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
reload → paint. The latest clean seven-trial run at commit `109abf9` measured
detect 4.0 ms, rebuild 2.1 ms, swap/warm/first request 1.6 ms and paint 10.0 ms
(total 30.3 ms; all five gate rows and both safety checks pass), with the old
two-frame paint diagnostic at 25.0 ms; raw trials are in
`benchmarks/reload/results/109abf9.json`. Trial 1 was a length-changing
controller edit on the persistent controller worker (rebuild 180.3 ms, total
195.9 ms); trials 2-7 were same-length plain string literal edits on the guarded
literal fast path inside a direct const initializer (rebuild 1.7-2.6 ms,
literal patch 0.2-0.4 ms). General non-literal controller compiles run warm on
the worker at about 130-157 ms (soak unloaded compile median 149.8 ms at
`8b7d1d1`, 131.8 ms at normal priority; rebuild 133.0 ms at `1a95111`), down
from the roughly 180-210 ms fresh-rustc floor. Raw detect trials include
shared-host outliers at 53 and 67 ms; the median is 4.0 ms. Paint is measured
with a 0 ms timer after the first animation frame following the DOM change
(after that frame's renderer paint; display presentation is not observable from
the page). Pass 15 cut host activation with binary-search PE export lookup and
route payloads that omit unchanged action objects once action slots are
current; compile-flag probes were rejected. Pass 16 (`8b7d1d1`) extends hot
slices to every simple controller listed in `src/controllers/mod.rs` with shared slots, accepts decoded escaped
and raw string literals on the literal path, reports failed controller compiles
without a full-plugin retry, defaults workers to above-normal priority, and
stops idle workers after five minutes. The ten-phase local soak
(`benchmarks/reload/soak.mjs`) passed at `8b7d1d1` (default above-normal
priority): 15 unloaded controller reloads median 157 ms (rebuild 152.0 ms), 15
literal patches median 6 ms, failed controller edit 884 ms with no full-plugin
retry and 241 ms recovery on the prestarted worker, 3,095 concurrent requests
with 0 bad responses, 30 generations with host+worker combined +3.62 / +2.49
MiB and same worker PIDs, worker idle stop/restart at 10 s (8.8 s observed)
with `GET /` still 200; raw result
`benchmarks/reload/results/soak-8b7d1d1.json`, normal-priority comparison in
`soak-normal-8b7d1d1.json`. A route-edit benchmark at `8b7d1d1` measured detect
3.0, rebuild 139.1 (compile 138.0), swap 1.4, request 4.0 ms, total 147.5 ms
median against 545.9 ms total for a full plugin fallback edit in the same run;
raw trials are in `benchmarks/reload/results/routes-8b7d1d1.json` (pass 15 at
`0511ae3` measured 148.0 ms against 531.8 ms). These are local Windows
reference-host runs, not CI; earlier clean runs are in
`benchmarks/reload/results/`.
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
# open http://localhost:3000
```

`PORT`, `HOST`, `IRON_ENV` and `IRON_DATABASE` (`sqlite:<path>`) work as in any
iron app. Without `IRON_DATABASE`, the app uses `db/reference.sqlite3` under
this directory. The app sets its views and public paths from its own root, so
it works from any working directory. Access request logging is off: the
workload measures the framework path, not stdout.

Open `http://localhost:<port>` for passkey ceremonies: the relying party
origin defaults to `http://localhost:<port>` with rp id `localhost`. Set
`REFERENCE_ORIGIN` (for example `https://app.example.com`) and
`REFERENCE_PASSKEY_RP_ID` to use another host.

## Auth routes

Two auth scopes are installed: the default `user` scope on `/auth` and an
`admin` scope on `/admin/auth`, each with its own tables and cookies. The
`user` scope enables passkeys (`passkey` feature); the built-in pages are
self-contained and show the WebAuthn challenge JSON for the browser.

| Method | Path (user scope) | Purpose |
|---|---|---|
| `GET` | `/auth/passkeys` | Passkey list and enrollment page (JSON with `Accept: application/json`) |
| `POST` | `/auth/passkeys/register/start` | Begin enrollment for the signed-in account |
| `POST` | `/auth/passkeys/register/finish` | Finish enrollment with the WebAuthn credential JSON |
| `GET` | `/auth/passkeys/sign-in` | Passkey sign-in page |
| `POST` | `/auth/passkeys/sign-in/start` | Begin account-known passkey sign-in by email |
| `POST` | `/auth/passkeys/sign-in/finish` | Finish passkey sign-in with the credential JSON |
| `POST` | `/auth/passkeys/step-up/start` | Begin a fresh passkey verification |
| `POST` | `/auth/passkeys/step-up/finish` | Finish step-up verification |
| `POST` | `/auth/passkeys/{id}/rename` | Rename a passkey after step-up |
| `POST` | `/auth/passkeys/{id}/remove` | Remove a passkey after step-up |

## Test

```sh
cargo test -p reference
```

The tests apply migrations twice, seed twice (12 new notes, then 0), check the
row count, render `/`, check that an unknown route is 404, and check that the
`user` scope offers the passkey ceremony pages while the `admin` scope keeps its
separate login.

The real-browser ceremony test needs Playwright and Chromium:

```sh
cargo build -p reference
node scripts/passkey-ceremony.mjs \
  --reference target/debug/reference \
  --playwright-dir /path/to/dir-with-node_modules
```

The script uses a Chromium CDP virtual authenticator to register an account,
enroll a passkey, sign out, and sign in with the passkey.

## Layout

| Path | Purpose |
|---|---|
| `src/main.rs`, `src/lib.rs` | Binary entry point, config, `prepare`, seed rows |
| `src/models/mod.rs` | `Note` model (`notes` table) |
| `src/migrations.rs` | `create_notes` migration with a `position` index |
| `src/controllers/home.rs` | `HomeController::index`; the `EDITION` marker edited by save-to-screen |
| `routes.iron` | Route table loaded as data (`root HomeController index`) |
| `src/routes.rs` | Registers `HomeController` for the data route table |
| `views/layouts/application.html.erb`, `views/home/index.html.erb` | ERB page |
| `public/app.css` | Stylesheet |
| `tests/reference.rs` | Smoke tests, including the auth scopes and passkey pages |
| `scripts/passkey-ceremony.mjs` | Chromium CDP virtual-authenticator ceremony test (A2-06) |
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
