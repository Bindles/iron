# Changelog

All notable changes to the iron authentication work are recorded here. The
format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). The
workspace version is 1.0.0 (2026-12-18). Changes after 1.0.0 go under
**Unreleased**; no date or version is claimed for them until a release is cut.

## Unreleased

### Added

- First-run text, generator hints and CLI errors (2026-12-26, `b9405609`):
  `iron new` now prints `iron dev`, `cargo run` and the URL; the generated
  README, home page and AGENTS.md match what the generators do. `generate
  model` points to `generate controller` instead of printing a route for a
  controller that does not exist; scaffold, controller, migration, admin and
  auth print their next step and loopback URL. Missing `src/routes.rs` or
  `src/main.rs`, bad field types, bad names and missing generators say what to
  do next. Tests: `tests/first_run_text.rs` (14 end-to-end CLI tests) and new
  CLI unit tests. Full `iron-cli --tests` serial run at `bdbb760b` (before this
  change): 342 unit tests in 371.50 s plus all six integration suites (14
  tests) passed, 0 failed. Release binary after this change: 6,833,152 bytes
  (`sha256 d9197e02…`, +2,048); the full perf gate passed every row
  (`benchmarks/results/2026-12-26-windows-first-run-perf-budget.json`).
- Generated README scaffold route text (2026-12-26, `12712631`): the starter
  README said a scaffold creates its files and "Add its route to
  `src/routes.rs` (the generator prints the line)", but `iron generate
  scaffold` already inserts the route and prints no line. The README now says
  the scaffold adds its `app.resources` route to `src/routes.rs` automatically
  and the printed line is only for apps without `src/routes.rs`. Test:
  `templates::tests::project_templates_are_consistent`. The release CLI binary
  stays 6,831,104 bytes (`sha256 a5528d07…`). The full `iron-cli` unit suite
  passed serially: 342 passed, 0 failed, in 412.44 s (`--test-threads=1`).
  The full perf gate also passed every row with this binary (routed 2,651.9 ns,
  overhead 1,498.9 ns, load p50 52.8 µs, cold start 34.8 ms, 0 errors;
  `benchmarks/results/2026-12-26-windows-readme-perf-budget.json`).
- Generated scaffold nav link (2026-12-26): the generated layout has an
  `<!-- iron:nav -->` marker, `iron generate scaffold` inserts the new resource
  link (`<a href="/posts">Posts</a>`) after it, and `iron destroy scaffold`
  removes that exact line and restores the layout. Older layouts without the
  marker are left alone. Tests:
  `destroy_scaffold_restores_the_generated_tree` and
  `scaffold_views_post_delete_forms`; a fresh generated app adds and restores
  the nav line through `iron generate scaffold` / `iron destroy scaffold`.
  The release CLI binary after this change is 6,831,104 bytes
  (`sha256 0a163638…`), still under the 7,815,552-byte ceiling.
- Single ORM home (`crates/iron-orm`, 2026-12-26): `crates/iron/src/orm/` is
  removed and `iron::orm` re-exports `iron-orm`, so `iron::orm::*`,
  `iron::prelude::*` and existing model paths keep working. `#[derive(Model)]`
  gains `#[model(crate = "…")]` (default `::iron`) so `iron-orm` compiles its
  own models; `iron-orm` now depends on `iron-derive`, re-exports `Model` with
  locking, bulk helpers, active-record macros, nested attributes, tracking and
  the query observer seam, and its standalone prelude exports the same Rails-
  style macros and validation/migration types. Error types are unified in
  `iron-foundation` (adds `Error::TooManyRequests`, `is_unique_violation`,
  `is_unique_violation_on`); `iron::http::Status` re-exports
  `iron_foundation::http::Status`; `iron`'s `sqlite`/`postgres`/`mysql`
  features forward to `iron-orm`. Tests and doctests moved to `iron-orm`
  (`LIMITATIONS.md`, conformance docs and `scripts/orm-score.mjs` updated).
  The release CLI binary is 6,828,032 bytes after the move (`sha256 8dcedc5a…`;
  6,827,520 at the budget gate).
- Cold start and DB-backed fixture budgets closed (2026-12-26):
  `benchmarks/frameworks/fixture/iron-budget.mjs` (Node, `node:sqlite`; same
  fixture, database seed, cold-start definition and open-loop load as the
  cross-framework harness) measures cold start (spawn to first 200 `ok` from
  `/health`, 20 ms polling, 5 trials), browse p50 and read p50 (signed in,
  400 req/s, 100 requests, 3 trials). `scripts/perf-budget.mjs` runs it and
  gates cold start at 250 ms and browse/read p50 at 3 ms each (`--fixture-file`,
  `--fixture-bin`, `--skip-fixture`; tests in `scripts/perf-budget.test.mjs`);
  `.github/workflows/bench.yml` builds the fixture server first. Five
  independent Windows runs on 2026-12-26 gave cold-start medians 62.51-124.00 ms
  (run-median 89.50 ms), browse p50 0.90-1.56 ms (1.22 ms) and read p50
  0.70-1.36 ms (0.87 ms); run 3 had two 580-890 ms host stalls that its
  five-trial median ignored. Raw runs: `benchmarks/results/2026-12-26-windows-
  fixture-budget*.json` and `.txt`; full gate:
  `benchmarks/results/2026-12-26-windows-orm-perf-budget.json`. The ceilings,
  method and limits are recorded in `PERFORMANCE_BUDGET.md`,
  `benchmarks/README.md`, `benchmarks/frameworks/README.md` and
  `RESEARCH_2027.md`.
- Generated scaffold delete controls (2026-12-26): `iron generate scaffold`
  index and show pages now include a Delete button that posts `_method=delete`
  with the CSRF token to the member path, so the generated destroy action is
  usable from the browser; the scaffold stylesheet adds `.inline-form` and
  `.link-button`. Unit test `scaffold_views_post_delete_forms` covers the
  generated views. A generated app checked over HTTP (create, edit, delete;
  `404` after delete) passes. `HOT_RELOAD.md` Phase 3 now records that the
  generated `AGENTS.md` names `iron dev [--refresh]` and that the generated-
  project browser gate runs in `.github/workflows/browser-gate.yml`.
- Release CLI binary size cut 34.3% and size budget (2026-12-26):
  `cargo build --release -p iron-cli --locked` on Windows now gives
  `target/release/iron.exe` at 6,849,536 bytes (sha256 `28a60d6c…`) against
  10,420,736 bytes (sha256 `06d9b0b0…`) at `77481805`; the −25% target
  (≤7,815,552 bytes) is met. `iron-cli` depends on `iron-framework` with
  `default-features = false`, so rusqlite/libsqlite3-sys, mysql_async,
  tokio-postgres, deadpool-postgres, argon2 and iron-auth-core leave the normal
  tree (tests keep default features through a dev-dependency). Release keeps
  `opt-level = 3` for the framework, runtime and crypto crates and sets
  `opt-level = "s"` plus `strip = "symbols"` for `iron-cli` and cold CLI
  tooling crates. `scripts/perf-budget.mjs` now gates the CLI binary at
  7,815,552 bytes and records its SHA-256 (`--binary PATH`, `--skip-binary`);
  the budget CI job builds the release CLI first. Raw file:
  `benchmarks/results/2026-12-26-windows-binary-size.txt`.
- Template and stylesheet reload target (`4b8ff859`, 2026-12-26): the
  `iron dev` save-burst settle window drops from 100 ms to 20 ms (two quiet
  10 ms rescans) while a template and stylesheet burst stays one
  `markup-style` generation. `changed_view_paths` reads GET routes from
  `routes.iron` data routes (`root`, `get`, `resources`) and ignores
  `register_controller` in `src/routes.rs`, so data-route apps keep
  route-scoped markup patches. New `benchmarks/reload/assets.mjs` measured a
  clean seven-trial run at `4b8ff859`: template median 30 ms (detect 26,
  request 5), style median 42 ms (detect 38, request 3), combined 36 ms
  (range 30-44), closing the Research 2027 "Template/CSS update" target
  (<50 ms). The "Hot-reload handler patch" row is also marked met on the hot
  lanes (5.5 ms route data, 148.0 ms route hot slice, 30.3 ms edit-to-paint;
  full-plugin fallback 313.9 ms). PR #4 (`feat/hotreload-plan`) applies
  cleanly to `origin/main` `34cf2eb3` but conflicts on this branch HEAD in 7
  files; it is not a small rebase and stays unchanged.
- Hot-reload decisions and Rattle contracts (`9a87101d`, 2026-12-26):
  `hotreload_axum::decisions` states the client's change plan, route match,
  baseline generation, response and document-patch decisions as pure total
  Rust functions with `Requires`/`Ensures`/`Panics`/`Effects`/`Termination`
  contracts, and `RELOAD_REASONS` is now the single reason list for the
  server and client. `live.js` adds `documentPatchDecision`, and
  `documentPatchReason` delegates to it. A shared fixture
  (`crates/hotreload-axum/tests/decisions_cases.json`) is checked by Rust
  (`tests/decisions.rs`) and Bun (`tests/decisions.test.mjs`), and
  `tests/decisions_mutations.rs` rejects a deliberate mutant for each rule.
  The report endpoint caps `last_reload.generation` at the server's current
  generation. Checks on Windows 2026-12-26: `cargo test -p hotreload-axum`
  93 pass, 0 fail; `bun test crates/hotreload-axum/tests/*.test.mjs` 79 pass,
  0 fail; `cargo clippy -p hotreload-axum --all-targets -- -D warnings` and
  `cargo fmt --all -- --check` pass.
- Routes as data (`3073d93d`, 2026-12-26): `routes.iron` text (`root`, verb
  routes, `resources`, `redirect`) loads into the live route table without
  compiling `routes.rs`. `Router::register_controller` registers a handler
  without routes, `Router::route_table_from_data` builds a fallible table and
  `Application::apply_routes_data` swaps it in; a bad file keeps the old table
  serving. `iron dev` watches `routes.iron` and loads it into the thin host
  with no compiler, link or plugin generation; the reference app loads its
  root route from that file. Reload benchmark on Windows 2026-12-26: total
  5.5 ms median (detect 2.0, load/swap 0.5, request 3.0) against 313.9 ms for
  the full-plugin fallback; `cargo bench` route data apply 16,878.5 ns/op.
- Full-plugin and generic-worker route-table swaps (`591f998b`, 2026-12-25):
  the thin dev host swaps every generation's route table into the current
  application, including full-plugin activations, so the built axum router and
  host state survive; the old table drops when its last request finishes.
  `hotreload-axum` adds `routes::RouteTable`, `routes::RouteTableHandle` and
  `routes::swappable`, plus `guest::route_handlers` and
  `guest::swap_route_table`: one stable router serves the live table, and a
  swap replaces the table without rebuilding the router, layers or worker
  runtime. Tests prove the old table drops and the new routes serve in
  `iron-framework`, `iron-cli` and `hotreload-axum`. Benches on Windows
  2026-12-25: iron route table swap 1,302.1 ns/op vs router rebuild 7,217.6
  ns/op; `hotreload-axum` swap 118.3 ns/op vs router rebuild 25,521.0 ns/op.
- SQLx store crate (`f4fc0724`, 2026-12-25): `iron-auth-sqlx` adds
  `SqliteStore`, `PostgresStore` and `MySqlStore` implementing `AuthStore` over
  SQLx 0.9.1 behind the `sqlite` (default), `postgres` and `mysql` features.
  Each backend has hand-written SQL and its own `sqlx::migrate!` `MIGRATOR`
  over `migrations/<backend>/{0001_auth,0002_totp_step}.sql`; constructing a
  store never migrates. `consume_token` is atomic (`DELETE ... RETURNING` on
  SQLite/PostgreSQL, `SELECT ... FOR UPDATE` plus `DELETE` on MySQL),
  `claim_totp_step` is one conditional update, and dynamic `update_user`
  patches bind every value. `mysql` enables `sqlx/mysql-rsa` for MySQL 8
  accounts without TLS. The workspace keeps `rusqlite` 0.44 /
  `libsqlite3-sys` 0.41 and patches `sqlx-sqlite` 0.9.1 locally only to widen
  its `libsqlite3-sys` range to `<0.42`; the crate needs Rust 1.94. Adds
  schema-parity tests, SQLite contract and rollback-trigger tests, PostgreSQL
  and MySQL contract suites (skipped without URLs) and an `auth-sqlx` CI job
  with PostgreSQL 16 and MySQL 8.0 services. Checks on Windows 2026-12-25:
  crate tests, `auth_http_parity`, scoped `cargo check`, scoped clippy `-D
  warnings` and `cargo fmt --all -- --check` pass. Perf re-runs at `24adda72` on
  a busy host failed the routed (7,914.5 and 6,609.7 ns against 5,000) and
  overhead (4,265 and 3,541.1 ns against 3,500) ceilings again; bare axum ran
  3,025.5-3,649.5 ns against the 1,092.5 ns baseline and allocations stayed
  19.00 / 4,869 bytes. `iron-framework` and the ceilings are unchanged.
- Full browser-route Rocket adapter (`f3447184`, 2026-12-25): `iron-auth-rocket`
  exports `routes(auth)` (with a `route(auth)` alias) for every core auth route
  below the configured prefix, a `CurrentUser` request guard, a `current_user`
  helper, `Authenticated`/`AuthFailure` with the bearer/scope checks, and a
  `Fairing` over an adapter `SessionStore` (`MemorySessionStore` default,
  `RocketSessions`) keyed by a Rocket private cookie. The session bridge
  snapshots server-side entries, commits only changed keys, rotates on sign-in
  and destroys on sign-out, so non-auth application data survives. Statuses,
  redirects, HTML, JSON, cookies, CSRF, security headers, `HEAD` and the 64 KiB
  `413` cap go through `iron-auth-http` and match Axum in parity tests. Adds the
  runnable `examples/auth-rocket` demo, 10 browser tests and 2 Axum/Rocket
  parity tests. Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p
  iron-auth-http -p iron-auth-axum -p iron-auth-actix -p iron-auth-poem -p
  iron-auth-rocket` pass (including 18 Rocket tests and doctests); `cargo test
  -p iron-framework --test auth_http_parity` 3 pass; `cargo check -p auth-axum
  -p auth-actix -p auth-poem -p auth-rocket` pass; scoped clippy `-D warnings`
  and `cargo fmt --all --check` pass. Benches ran on a host 2.7-2.9x slower than
  the Poem pass and the perf-budget gate failed: three runs measured routed
  `GET /` 5,937.5, 5,891.9 and 7,853.2 ns against the 5,000 ns ceiling (overhead
  2,961.9, 2,965.8 and 4,706.7 ns, the last over 3,500 ns), while bare axum ran
  2,926.1-3,146.5 ns against 1,100.1 ns; allocations stayed 19.00 / 4,869 bytes.
- Full browser-route Poem adapter (`40b71f79`, 2026-12-25): `iron-auth-poem`
  now exports `route(auth)` with every core auth route below the configured
  prefix, a `CurrentUser` extractor, a `current_user` helper and a bridge over
  Poem's built-in `poem::session::ServerSession` that snapshots session entries
  and commits only changed keys so non-auth application data survives. Host
  routes are added directly to the returned `Route` (a root `.nest("/", ...)`
  would shadow `/`). Statuses, redirects, HTML, JSON, cookies, CSRF, security
  headers, `HEAD` and the 64 KiB `413` cap go through `iron-auth-http` and match
  the Axum path in parity tests; `Authenticated`, `AuthFailure` and the
  bearer/scope seam are exported. Adds the runnable `examples/auth-poem` demo,
  10 browser tests and 2 Axum/Poem parity tests. Checks on Windows 2026-12-25:
  `cargo test -p iron-auth-core -p iron-auth-http -p iron-auth-axum -p
  iron-auth-actix -p iron-auth-poem` pass (including 18 Poem tests and
  doctests); `cargo test -p iron-framework --test auth_http_parity` 3 pass;
  `cargo check -p auth-poem -p auth-axum -p auth-actix` pass; scoped clippy `-D
  warnings` and `cargo fmt --all --check` pass. Benches: routed `GET /` 2,506.8
  ns (axum 1,100.1 ns, overhead 1,406.7 ns), 19.00 allocations / 4,869 bytes;
  the perf-budget gate passed (routed 0.3% over the 2.5 µs target on this run).
- Full browser-route Actix adapter (`7cf1821c`, 2026-12-25): `iron-auth-actix`
  now exports `scope(auth)` with every core auth route below the configured
  prefix, a `CurrentUser` extractor, a `current_user` helper and a `Send + Sync`
  `actix-session` bridge that snapshots session entries and commits only changed
  keys so non-auth application data survives. Statuses, redirects, HTML, JSON,
  cookies, CSRF, security headers, `HEAD` and the 64 KiB `413` cap go through
  `iron-auth-http` and match the Axum path in parity tests; the native bearer
  extractor, `principal_middleware` and `AuthFailure` stay. Adds the runnable
  `examples/auth-actix` demo and 11 integration tests (9 browser flow, 2 Axum
  parity). Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p
  iron-auth-http -p iron-auth-axum -p iron-auth-actix` pass (including 16 Actix
  tests and doctests); `cargo test -p iron-framework --test auth_http_parity` 3
  pass; `cargo check -p auth-axum -p auth-actix` pass; scoped clippy `-D
  warnings` and `cargo fmt --all --check` pass. Benches unchanged from the
  route-table pass: routed `GET /` 2,428.3 ns (axum 1,092.7 ns, overhead
  1,335.6 ns), 19.00 allocations / 4,869 bytes; the perf-budget gate passed.
- Route-table-as-data runtime dispatch (`33aabc40`, 2026-12-25): `RouteTable`
  carries each route's handler indirection, route metadata, static path map and
  matchit matcher; `Application::build_router` dispatches iron routes through
  the fallback from a swappable table handle and the additive
  `Application::swap_route_table` changes routes, handlers, 404s and 405s on an
  already built router without rebuilding axum. Mounted routers, fallback, dev
  trace, CORS, HEAD, 405 Allow, decoded params and metrics labels keep their
  behaviour. Thin-host route/action hot slices swap the table into the previous
  generation instead of replacing the application. Checks on Windows:
  `cargo test -p iron-framework` 681 lib plus integration and doc tests pass;
  `cargo test -p iron-cli --bin iron` 335 pass; scoped clippy `-D warnings` and
  `cargo fmt --all --check` pass. Benches: routed `GET /` 2,425.8 ns (axum
  1,105.4 ns, overhead 1,320.4 ns), 19.00 allocations / 4,869 bytes; all inside
  the 2.5 µs, 1.5 µs, 20 and 5,500 targets and the perf-budget gate. Full
  plugin swaps and generic `hotreload-axum` workers still replace their router.
- Core Studio Phase 3 handoff board closed (2026-12-25): the twelve
  `agent2agent/BOARD.md` cards CS3-Q1 (query filters) through CS3-R2 (release
  workflow and deploy) were already shipped in `db7aa82b` (slices 5-11). Each
  card passed its state-check acceptance commands at `30ed374b` and moved to
  `Done` with a receipt under `agent2agent/receipts/`; no source code changed.
  Checks on Windows 2026-12-25: `cargo test -p iron-up --tests` 46 pass;
  `cargo test -p core-catalog` 5 pass; `cargo test -p iron-cli --bin iron --
  core` 43 pass and `-- core mcp` 55 pass; `dev_core_process` 3 pass;
  `dev_mcp_process` 1 pass; `core_parity` 1 pass (Ruby 4.0.6, Python 3.12.8,
  119/119 steps); `iron core sync --check` ok at revision `8e610928d3f4`;
  `bun test scripts/release-hardening.test.mjs` 4 pass; `bun
  scripts/release-crates.mjs --check` pass (45 deterministic tarballs);
  `bun agent2agent/check.mjs` ok; `bun scripts/reproducible-build.mjs
  --compare` pass (two rebuilds identical, 10,384,896 bytes, sha256
  `faca0588...`). Docker image build, external GPG signing and GitHub
  workflow runs stay unrun on this host (no Docker, no signing key).
- Hot reload adoption config and scaffold (2026-12-24): `hotreload` reads
  `hotreload.toml` from `--config`, `./hotreload.toml` or next to the worker
  manifest; flat TOML keys cover worker paths, browser lanes, bind, profile,
  health, canary, test window, drain and generation limits; paths resolve from
  the config folder; command-line flags override config values and replace the
  config list for their lane; errors name the file, line and key. `library`
  plus `build_command` runs a custom build command in the config folder and
  loads the library it writes. `hotreload init [DIR] [--hotreload-path
  <crates-dir>]` writes `hotreload.toml`, a worker `cdylib` skeleton,
  `smoke.mjs` and a README and refuses to overwrite a file.
  `examples/hot-reload/guest/hotreload.toml` is the in-repo fixture;
  `HOT_RELOAD_ADOPTION.md` has the config example and one-command start.
  Checks on Windows 2026-12-24: `cargo test -p hotreload-cli` 35 pass, clippy
  and fmt pass, scaffold smoke test boots and swaps (1439 ms; `SMOKE_EXIT=0`).
  R14 stays open for the two external adopters.
- Hot reload rounds R11–R21 (2026-12-24): seeded browser-client state-machine
  fuzzer; trace ring, generation tags, replay tool and Save trace flow;
  conditional-list gate regression fix and focus restore on Cancel; three-browser
  gate summary; `examples/hello-hot-reload` and its gate; Windows verification
  with the `windows-hot-reload-tests` CI job; reload after a server restart;
  two-tabs gate and trace reload ids; fixed artifact identity
  (`hotreload-content-hash-v1`), staging snapshot check and
  `artifact-changed-in-place`. Roadmap card R13 is done; next open card is R14.
  Docs: new `ROADMAP.md` source of truth, README docs map, tests and gates,
  `LOCAL_NOTES.md`, `scripts/README.md` (30 browser-gate steps and trace
  replay), `AGENTS.md`, site roadmap page and home page. Checks on Windows
  2026-12-24: Bun 75 pass, 0 fail across 4 files; browser gate 30/30 on
  Chromium (51.7 s), Firefox (35.3 s) and WebKit (31.9 s); hello example gate
  5/5 (22.9 s); cargo test set exit 0 (560 passed, 0 failed, 7 ignored); clippy
  `hotreload-*` crates and `iron-cli` exit 0 with `-D warnings`; fmt check
  exit 0; site docs, lint and `check:docs` pass.
- Hot reload follow-up slices (2026-12-22): a stamped baseline makes identical
  markup on a clean page a no-op and reloads safely when a slow baseline
  crosses an edit; `iron dev --refresh` scopes changed views to URL route
  patterns (`paths`) so unaffected pages skip the HTML fetch; the dev proxy
  serves HTML and public files `no-store`; `markup-style` applies a template
  and stylesheet edit in one generation; every fallback full reload names a
  reason code and reports it to the capped, `no-store`
  `POST /__hotreload/report` endpoint, shown in status `last_reload` and the
  `iron dev` `Browser reload: ...` log line; the generic CLI adds repeatable
  `--markup <path>` lanes while `--refresh` stays an asset reload, with
  overlap checks; chunked HTML is injected with bounded buffering and a
  configurable 8 MiB cap (`with_max_html_bytes`); the EventSource has a 10 s
  heartbeat and a 25 s silent-stream watchdog that falls back to polling;
  safe form values, focus, text selection and scroll are restored after full
  reloads (passwords, files and hidden fields are skipped); `<template>`
  content and inline `<style>` text patch in place when the element count and
  attributes match; overlay and badge rules live in one injected `<style>`
  element covered by a CSP style hash, never `'unsafe-inline'`. CI runs the
  browser gate on Chromium, Firefox and WebKit through Playwright 1.55.0
  installed outside the repo, uploads the report, screenshot and server log
  on failure, and runs a generic CLI gate for `--markup` and `--refresh`.
  `scripts/browser-gate.mjs` has 21 named steps and
  `scripts/hotreload-cli-gate.mjs` is new. Checks on 2026-12-22:
  `cargo test -p hotreload-axum --lib` (56 pass),
  `bun test crates/hotreload-axum/tests/live_client.test.mjs` (27 pass),
  `cargo test -p iron-cli --bin iron dev::` (127 pass),
  `cargo test -p hotreload-cli` (16 pass), `node scripts/browser-gate.mjs`
  in Chromium, Firefox and WebKit through Playwright 1.55.0 (all 21 steps
  pass in each browser) and `node scripts/hotreload-cli-gate.mjs` (2 pass).
- Hot reload state-preserving markup patch from Open Rattle (2026-12-22): the
  `hotreload-axum` refresh client (`crates/hotreload-axum/src/live.js`) now
  keeps the HTML it was served as a baseline and patches only the text nodes
  and attributes that changed into the live DOM. Pages with application scripts
  keep the text, attributes and element state those scripts created after an
  unrelated template edit; an asset change, a changed script, a changed
  `<head>`, a different DOM shape, a changed `<template>` fragment, a redirect,
  a non-HTML response, or a failed baseline or new fetch still reloads. The
  status adds `change` (`markup`, `asset`, `build`, `style`), mirroring Open
  Rattle's markup/style/reload split from `app serve`
  (`stack/app/src/watch.rs`, `stack/app/src/run.rs`, PR #825, commit
  `6ff5c40`): `iron dev` sends `markup` for a view edit and `asset` for a
  non-CSS public file, so an asset edit reloads even when the HTML is
  identical; the generic CLI's `--refresh` calls `bump` (`asset`) and reloads.
  A prior CSS link swap no longer forces a reload on the next template edit,
  and a markup generation that still renders identical HTML reloads to close
  the baseline fetch race. Unlike Rattle, a changed inline script reloads
  instead of being skipped, and Iron keeps its existing status stream, style
  lane, runtime overlay, 8 MiB HTML guard and CSP handling. The browser gate
  writes replacement files at the app root so the watcher does not see a
  temporary file in `views/` or `public/` and take the wrong refresh lane.
  `crates/hotreload-axum/tests/live_client.test.mjs` covers the pure tree patch
  (including `<template>` and template content); `scripts/browser-gate.mjs`
  adds real-Chromium steps for script setup, a text-only template patch with
  preserved clicks and marker, an asset-only edit that reloads, a structural
  edit that reloads and resets the script, and a template patch after a CSS
  swap that keeps clicks, marker and scroll. `HOT_RELOAD.md` records the
  research and behavior. Checks on 2026-12-22:
  `bun test crates/hotreload-axum/tests/live_client.test.mjs` (7 pass),
  `cargo test -p hotreload-axum --lib` (49 pass), `cargo test -p hotreload-cli`
  (14 pass), `cargo test -p iron-cli --bin iron dev::` (120 pass),
  `cargo fmt --all -- --check` and the 12-step browser gate in local Chromium
  against a generated `iron new` app.
- Core Studio Phase 3 (2026-12-21): nine follow-up slices in one tree.
  - **Relations (slice 4):** `belongs_to Parent <fk> delete cascade|restrict`
    and `has_many Child`, agreed in both directions with cycles refused; missing
    parents answer 422 `"<Parent> must exist"`, restrict deletes answer 409
    `"Cannot delete <Parent> while <Child> records reference it"`, cascade
    deletes remove children; `app.nested::<ChildController>("<parent>",
    "<child>")` routes filter by the parent key and enforce agreement with the
    body/query; nested `show`, `edit`, `update` and `destroy` answer 404 when
    the record belongs to a different parent. Printed in all four forms,
    interpreted, emitted, generated randomly and tested in memory, JSON and
    SQLite.
  - **Queries (slice 5):** `filter <field>` and `sort <field>` model lines;
    `GET /<segment>` accepts AND filters `?field=value` and
    `?sort=<field>&order=asc|desc` (ties by id ascending); unknown, repeated or
    invalid parameters answer `400 {"error":"invalid query: ..."}`; OpenAPI
    lists the parameters.
  - **Validation depth (slice 6):** up to four rules per model, one per kind
    (`presence`, `length`, `range min N max M`, `unique`), declared order,
    optional custom message, uniqueness excluding the record's own id on
    update; `422` carries the first failure.
  - **SQLite (slice 7):** `IRON_CORE_DATA=sqlite://<path>` selects SQLite via
    `iron::rusqlite` (new `sqlite` feature on `crates/iron`): schema version 1
    in `PRAGMA user_version`, `iron_core_state` ids, one table per segment with
    `NOT NULL`, `PRIMARY KEY`, `UNIQUE` and `FOREIGN KEY ... ON DELETE
    RESTRICT|CASCADE`, indexes for filter/sort/foreign-key fields, bounded
    `BEGIN IMMEDIATE` transactions and bound parameters; newer schema versions
    are refused with 500. JSON and in-memory stores stay.
  - **HTML views (slice 8):** `respond html` (Ruby/Python `RESPOND_HTML = true`,
    Rust `<MODEL>_RESPOND_HTML`) adds `new` and `edit` routes/actions and
    opt-in HTML pages and forms (only when `Accept` contains `text/html` and
    not `application/json`; JSON stays default), escaped output, `_method`
    forms, 303 redirects and HTML or JSON errors by negotiation.
  - **Ruby and Python parity (slice 9):** printed Ruby and Python controllers
    carry `MODEL = <Model>`; `scripts/core-parity.rb` and
    `scripts/core-parity.py` load a printed view, serve its JSON API on a
    loopback port and are checked by `crates/iron-cli/tests/core_parity.rs`
    with `iron core verify` against all 119 steps of the studio script (also
    run in CI with `ruby` and `python3` installed).
  - **Graduation (slice 10):** new `iron core graduate` requires a synced
    tree, replaces the generated header with
    `// Hand-written Iron controllers, graduated from Iron core.` plus
    ownership lines, rewrites the routes markers as
    `// iron:core graduated begin/end (hand-written)` and writes
    `.iron/core-graduated.json`. Afterwards `sync`, `sync --from`, `--check`,
    `--dry-run`, `restore` and MCP `preview_core_edit` refuse; `iron dev` does
    no startup sync and no-ops core changes; `get_core_state` adds `ownership`
    (    `generated` or `hand-written`) and `graduated`, and loads the archived
    `core/app.up` read-only so revision, concepts and `get_core_openapi` stay
    available; concepts add `filters`,
    `sorts`, `has_many`, `belongs_to`, `respond_html`, HTML `new`/`edit`
    actions and validation `message`.
  - **Release and deploy hardening (slice 11):** `scripts/release-crates.mjs`
    (deterministic `.crate` source tarballs), `scripts/reproducible-build.mjs`
    (Linux build plan, two-build compare), `scripts/release-sign.mjs` (external
    GPG sign/verify), `scripts/release-hardening.test.mjs`,
    `.github/workflows/release.yml`, a `release-scripts` CI job,
    `.dockerignore`, `docker/core-studio.Dockerfile` and `RELEASE.md`.
  - **Example and generated code:** new `examples/core-catalog/` (revision
    `8e610928d3f4`, three related units, SQLite, HTML, views and 5 tests) and
    zero-warning generated Rust (no stray `mut conn`, no unused `stored`,
    filters/sort or HTML/SQL helpers). Tests: `cargo test -p iron-up --tests`
    46 pass, `cargo test -p core-studio` 10 pass, `cargo test -p core-catalog`
    5 pass, `cargo test -p iron-cli --test core_parity` 1 pass; Docker build,
    real external GPG signing and GitHub workflow runs were not run on this
    host. Docs: `CORE_STUDIO_3.md`, `CORE_STUDIO.md`, `CORE_STUDIO_2.md`,
    `DEV_MCP.md`, README, KANBAN, ROADMAP_2.0, RELEASE, BATTERIES,
    `crates/up/REPORT.md`, site registry and generated site docs.
- Core Studio CS-08 rollback and follow-up guards (2026-12-21): `CoreState`
  keeps the canonical UP bytes of the last 5 distinct synced revisions in
  `.iron/core-history/<revision>.up` and `get_core_state` adds `history`
  (`revision`, `sha256`, `current`, newest first). New
  `iron core restore <revision>` verifies the snapshot hash, parses and
  validates it, rewrites `core/app.up`, views, `src/generated_core.rs` and the
  `src/routes.rs` block through the sync path (or prints
  `ok: already at revision <rev>` when nothing differs), and refuses unknown,
  malformed, corrupt or mismatched revisions without writing; a running
  `iron dev` rebuilds and serves the restored revision. `.iron/` joins
  `.gitignore`. The emitted store reloads its JSON file on every use (fresh
  cross-process reads) and waits at most 2 s for its write lock, answering
  500 with `the store lock is still held after 2000 ms; try again` when the
  lock stays held. `iron smoke` runs the full `iron core verify` script for
  core apps (5 checks on the example). Sync's `--check`, `--dry-run` and the
  MCP preview share one plan comparison; the docs renderer lints Markdown
  sources (unclosed code fences and literal escapes in prose); a test pins
  the `DEV_MCP.md` tool headings to `tools/list` order. Docs: `CORE_STUDIO.md`,
  `CORE_STUDIO_2.md` (CS-08 shipped), `DEV_MCP.md`, README, KANBAN,
  ROADMAP_2.0, RELEASE, BATTERIES, `crates/up/REPORT.md` and the site pages.
- Core Studio Phase 2 CS-03 to CS-07 (2026-12-21): one tree now holds one to
  three independent units (model, resource, controller, store each), zero to
  two validation rules per model (`presence` and `length min N max M` on string
  fields in declared order with `too short` / `too long` messages), an optional
  `update` guard (checked after the record is found and the body is parsed,
  before validation) and a required `destroy` guard. All four forms print and
  parse the new constructs; the random generator covers one to three units,
  rule counts zero to two, guarded updates and length bounds. The emitted Iron
  Rust adds per-unit stores with `IRON_CORE_DATA` (file for one resource, folder
  of `<segment>.json` files for several), an OS lock file `.<name>.lock` and a
  fresh reload under the lock on every write (now every read reloads too, with
  a bounded 2 s lock wait; see the CS-08 entry), retry of a failed load on every
  store use so a fixed file recovers without a restart, `limit`/`offset` list
  queries (1..=100, default 100 / 0, 400 `invalid query: ...`), and
  `x-iron-core-revision` on every JSON answer and the `204`. `iron core sync`
  gains `--dry-run`; new `iron core verify --base URL` replays the JSON
  behavior script over HTTP and checks status, JSON body and the revision
  header, `iron core openapi` prints an OpenAPI 3.1 document and `iron core
  script` prints the script as JSON steps. `iron new NAME --core` writes a
  synced core starter. `iron deploy:init` detects `core/app.up` and sets
  `IRON_CORE_DATA` (`/app/db/core.json` or `/app/db/core`) in `deploy.json` and
  the Dockerfile; `iron smoke` sets a temporary store and checks
  `GET /<segment>` (200, JSON array, revision header) per resource. The MCP
  bridge now has eight tools (`get_core_openapi`, `preview_core_edit`);
  `get_core_state` returns list-shaped concepts, `last_sync.superseded_views`
  and `error.hint` for sync and layout refusals. Docs: `CORE_STUDIO.md`,
  `CORE_STUDIO_2.md` (CS-01 to CS-07 shipped), `DEV_MCP.md`,
  `examples/core-studio/README.md`, README, KANBAN, ROADMAP_2.0, RELEASE,
  BATTERIES, `crates/up/REPORT.md` and the site pages.
- Core Studio dev smoke test on the real example app (2026-12-21):
  `crates/iron-cli/tests/dev_core_process.rs` adds a third real-process test
  that copies the `examples/core-studio` sources and `core/` folder into a
  temporary app and builds it with `iron dev`. Over HTTP the running app
  first answers `201` on `POST /posts` with `published: true` and `409`
  (`Published posts cannot be deleted`) on `DELETE /posts/1`. After a
  `core/views/blog.rb` edit changes the destroy guard to `423` (`Published
  posts are locked`), `iron dev` syncs the view, rebuilds and restarts on a
  new serving generation; the rebuilt app answers `DELETE /posts/1` with
  `423` and the new message, keeps the record, and serves `PATCH` `200`,
  delete after unpublish `204` and `404` after delete. The test builds into
  the shared workspace target folder on the plain `cargo build` path
  (`IRON_DEV_NO_FAST_LINKER=1`) so it reuses the cached framework artifacts;
  the two probe-crate tests are unchanged. `CORE_STUDIO.md`, `DEV_MCP.md`,
  `examples/core-studio/README.md`, README, KANBAN, ROADMAP_2.0, RELEASE and
  BATTERIES record the third test. Checks on 2026-12-21:
  `cargo test -p iron-cli --test dev_core_process` (3 pass),
  `cargo test -p iron-cli --test dev_mcp_process` (1 pass),
  `cargo test -p iron-up` (32 pass), `cargo test -p core-studio` (7 pass),
  `cargo test -p iron-cli --bin iron -- core mcp parses_core_sync` (30 pass)
  and `bash examples/core-studio/smoke.sh` (pass).
- Core Studio Phase 2 CS-02 — durable JSON store (2026-12-21): `emit_iron`
  now generates a store that reads `IRON_CORE_DATA` at first use. Unset or
  empty keeps the in-memory store, so reloads, the interpreter parity test and
  `smoke.sh` do not change. Set to a path, the store loads `next_id` and the
  records from that JSON file (a missing file starts empty), validates the
  whole file on load (exact keys, integer `next_id` >= 1, complete typed
  records, unique ids, `next_id` above every id), saves after `create`,
  `update` and `destroy` by writing `.<name>.<pid>.tmp` in the same folder and
  renaming it over the target, and answers
  `500 {"error":"core store: <detail>"}` for a load error (file unchanged) or
  a failed save (temporary file removed, previous records and `next_id`
  restored in memory). A `next_id` already at `i64::MAX` answers
  `500 {"error":"core store: record id space is exhausted"}` on `create`
  without changing memory or disk. `examples/core-studio/tests/core_studio.rs`
  adds four real-binary process tests: a restart keeps records and `next_id`;
  corrupt, empty, wrongly typed and inconsistent files and a directory path
  answer 500 on every store action and keep the path untouched; a failed save
  restores in-memory state on create, update and destroy; and an exhausted id
  space is refused cleanly and stays refused after a restart. `CORE_STUDIO.md`
  documents file shape, load/save rules and limits (one process, no
  cross-process lock, folder must exist). Checks on 2026-12-21:
  `cargo test -p iron-up` (32 pass: 3 unit, 4 behavior, 3 demo, 6 refusals, 8
  emitter, 8 round-trip), `cargo test -p core-studio` (7 pass),
  `iron core sync --check` (ok), `bash examples/core-studio/smoke.sh` (pass).
- Iron 2.0 shared conformance cases: six trace cases, the host HTTP semantics
  case under `conformance/cases/http/`, the `devise_for :admins` admin-scope
  case under `conformance/cases/auth/devise_for_admins_scopes.json`, three
  storage cases under `conformance/cases/storage/`, the shared route-check
  case, the ORM depth shared case, the AUTH-14 positive unlock case under
  `conformance/cases/auth/devise_lockable_positive_unlock.json`, the AUTH-14
  timeoutable case under `conformance/cases/auth/devise_timeoutable_session_timeout.json`
  and the AUTH-14 positive confirmation case under
  `conformance/cases/auth/devise_confirmable_positive_confirmation.json`
  all pass on iron and in-repo Go at fixture spec v11 with `cases_hash`
  `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb` (100/100,
  99 core, 0 failed, 0 skipped). Fixture spec v11 adds `auth.confirmable`
  (default `false`) and the `POST /__conformance/auth/confirmable` control route;
  seeded users stay confirmed, the user and admin auth scopes rebuild with the
  selected mode, and reset restores the default (off). The positive confirmation
  case turns confirmation on, registers a new account, captures the confirmation
  mail token, proves unconfirmed sign-in is refused, confirms the account and
  signs in. Fixture spec v10 adds `auth.maximum_attempts` 2
  and both hosts clear the account login throttle on unlock; the positive
  unlock case sends two bad passwords to reach lockout, captures the unlock mail
  token, unlocks and signs in again. The timeoutable case signs in, keeps the
  session valid at 1,799 seconds on the fixture test clock, then advances 1
  second and checks the session endpoint returns `user: null` at exactly 1,800
  seconds; the Rust core
  adds `Auth::with_clock`, the `iron::auth::Auth::with_clock` facade exposes it,
  and the Rust fixture reads the live test clock (Go uses `Config.Now`). The
  fixture spec route table names the
  already-mounted `/admin/auth/*` router; both fixtures have a local disk
  storage adapter and the contract additions. AUTH-14 stays partial for the
  real Rails/Devise suite. Shared
  ORM cases `orm.validation_contexts_scoped_uniqueness` and
  `orm.transaction_callbacks` pass on iron and in-repo Go; the shared
  route-check case `http.route_check` passes on both hosts.
- Agent pack (A2-03): `iron new` writes a managed `AGENTS.md` block with the
  commands, architecture and conformance rule; `iron agents sync` refreshes
  only that block, is idempotent, preserves manual edits outside the markers
  and refuses broken or duplicate markers. The site publishes `/llms.txt` from
  the docs registry. `cargo test -p iron-cli --bin iron agents` passes 6 tests;
  the generated-project snapshot and site docs check pass.
- Passkey browser ceremony (A2-06): the reference app enables the `passkey`
  feature on the `user` scope with loopback defaults (`http://localhost:<port>`,
  rp id `localhost`) and `REFERENCE_ORIGIN` / `REFERENCE_PASSKEY_RP_ID`
  overrides; `admin` stays password-only. `scripts/passkey-ceremony.mjs` drives
  Playwright 1.55.0 Chromium through a CDP virtual authenticator to enroll,
  sign out and sign in; it passed locally on 2026-12-20 and in live GitHub
  Actions run `50629977190` (job `156226327986`, commit `f4d513c`,
  `ubuntu-24.04`) on 2026-12-20; it passed again in run `50632354672` (job
  `156233818302`, commit `ef7e5fc`) on 2026-12-20.
- Bounded shutdown and HTTP metrics seam (A2-07, A2-09):
  `Config::drain_timeout` defaults to 30 s (`IRON_DRAIN_TIMEOUT_SECONDS`); on
  shutdown `/ready` answers 503 while `/health` stays up, in-flight requests
  finish and the server exits at the budget. The dependency-free metrics seam
  records method, route name, status and duration, with an optional
  `metrics-otel` feature and no OTel dependency by default. Tests cover the
  real drain socket, router metrics and config; `METRICS.md` documents the
  stable/beta OTel signal boundary.
- Reload budget CI gate (A2-08): local checks pass (`gate.test.mjs` 11 tests;
  latest clean run 30.3 ms total against the 270 ms budget). The live GitHub
  Actions `reload` job passed on 2026-12-20 in CI run `50629977150` (job
  `156226328109`, commit `f4d513c`, `windows-latest`): 11 gate tests, live
  medians detect 1.0 / rebuild 1.3 / swap+warm 1.5 / paint 10.0 / total
  12.9 ms against 40/200/10/20/270 ms budgets, both safety checks, and the
  `reload-live` artifact uploaded. It passed again in CI run `50632354673`
  (job `156233818414`, commit `ef7e5fc`): 11 gate tests, live medians detect
  1.0 / rebuild 2.5 / swap+warm 1.9 / paint 9.0 / total 25.4 ms against
  40/200/10/20/270 ms budgets, both safety checks, and the `reload-live`
  artifact uploaded.
- ORM constraints and callbacks (A2-11, merges A2-14): validation contexts
  (`create`, `update`, named contexts), scoped uniqueness validation and
  `after_commit` / `after_rollback` hooks deferred to the outermost
  transaction outcome, including savepoints and decoded row snapshots. Direct
  tests pass on memory and SQLite (`crates/iron/tests/orm_constraints.rs`, 10
  tests), `iron-derive` supports the two callback attributes, and
  `conformance/orm`, `ORM_NEXT.md` and `ORM_SCORECARD.md` update O-02.
- Iron Core Studio vertical slice (2026-12-21): `crates/up` (`iron-up`)
  holds Iron core v0 as one tree in `src/ast.rs` with exact UP, Ruby, Python
  and Rust printings; every refusal starts with `Rust-only: `, names the file
  and, when the parser knows it, the line, and writes no file. No AI and no
  metaprogramming sit in the translation path. `src/iron.rs` adds
  `emit_iron` (one self-contained `src/generated_core.rs`: model struct,
  in-memory store, JSON body checks, presence rule, destroy guard and an Iron
  controller with the five actions) and `emit_routes_block` (the `iron:core`
  block for `src/routes.rs`); names needed by the generated support code
  (`Store`, `Value`, `Response`, `Status`, `Context`, `Mutex`, `MutexGuard`,
  `OnceLock`) are refused like keywords. `iron core sync [--from VIEW]
  [--check]` prints canonical UP, every view, the generated Rust and the
  routes block, and `--check` writes nothing. `iron dev` watches `core/`, runs
  a startup core sync, applies a single-view or `core/app.up` edit on each
  scan, refuses two changed views, a removed view, unknown files and
  out-of-core source while keeping the last good tree and serving app,
  rebuilds only when generated Rust or routes change, and adopts the serving
  revision only when the build actually served it. The read-only MCP bridge
  adds `get_core_state` (revision, serving generation and revision, `in_sync`,
  canonical path and SHA-256, views, generated outputs, concepts, last sync
  and standing refusal), `get_errors` adds a `kind: "core"` entry, and an app
  without `core/` answers `core_unavailable`. `examples/core-studio/` is the
  proof app: a blog at revision `13a449ecf83c` with `core/app.up`, three
  checked-in views (`blog.rb`, `blog.py`, `blog.rs`), generated Rust, the
  routes block, 3 crate tests and `smoke.sh`. Docs: `CORE_STUDIO.md`,
  `CORE_STUDIO_BLOG.md`, `CORE_STUDIO_2.md` (Phase 2 cards CS-01..CS-07,
  CS-01 shipped), `examples/core-studio/README.md`, updated `DEV_MCP.md` and
  `crates/up/REPORT.md`. Checks on 2026-12-21: `cargo test -p iron-up` (31
  pass: 3 unit, 4 behavior, 3 demo, 6 refusals, 7 emitter, 8 round-trip),
  `cargo test -p core-studio` (3 pass), `cargo test -p iron-cli --bin iron --
  core mcp parses_core_sync` (30 pass), `cargo test -p iron-cli --test
  dev_core_process` (2 pass), `cargo test -p iron-cli --test dev_mcp_process`
  (1 pass) and `bash examples/core-studio/smoke.sh` (pass). `iron-up` stays
  unpublished.
- Read-only dev MCP bridge (A2-12): `iron dev` starts a loopback-only MCP
  server with `get_reload_status`, `get_errors`, `get_core_state`,
  `get_request_trace`, `list_routes` and `check_route`; it has no write or
  shell tool and guards Host headers. `DEV_MCP.md` documents port selection, transport and JSON
  shapes. `crates/iron-conformance/src/route_check.rs` is the shared Rust route
  table and matcher for the Rust fixture and the bridge, checked against fixture
  spec v11 and the shared `http.route_check` case; 12 MCP tests, 2 route-check
  contract tests, and real `iron dev` process integration tests pass
  (`crates/iron-cli/tests/dev_mcp_process.rs`, 1 pass: six-tool list,
  `get_request_trace` success path through a probe app and `core_unavailable`;
  `crates/iron-cli/tests/dev_core_process.rs`, 2 pass: startup sync, view edit
  and rebuild, refusal and recovery, failed build not adopted).
- `iron certify --json` (A2-13): runs the workspace shared suite through the
  iron host adapter (default core level; limits in README), returns the
  schema-1 report with a one-line verdict and next actions, exits 0 on a
  passing fixture and 1 on a seeded failure, and validates the report against
  the report schema in tests.
- `iron deploy:init` and `iron smoke` (A2-17): `deploy:init` writes
  `Dockerfile`, `.dockerignore` and health-checked `deploy.json`; `smoke`
  builds and boots the app on a loopback port and checks `/`, `/health`,
  `/ready` and one route with no cloud credentials. Generated apps mount
  health routes and honor `IRON_DATABASE`. The generated-app smoke test passed
  locally (74.65 s, including a scaffolded distinct `GET /posts` route);
  Docker is not installed on this host, so the image build is not claimed.
- Go host HTTP/trace parity (GO-04, GO-05, GO-06; in-repo, A2-19 cards):
  `go/host` adds a reusable router (`:param`, `*` wildcard for one or more
  non-empty segments, `AnyMethod`, HEAD through GET with body suppressed and
  Content-Length preserved, JSON 404/405 with `Allow` in route registration
  order and HEAD after GET), JSON `application/json; charset=utf-8` responses,
  request context (`RequestID`, `Route`, `Params`), `X-Request-Id` accept/echo
  and a trace middleware with generated `req-N` fallback, failed-request root
  controller `error` event, status `0` before a handler writes, skipped
  conformance paths, HEAD trace bytes measured from the GET body, a usable
  zero-value recorder and a bounded default-50 concurrent ring with reset. The
  Go fixture also serves the table jobs routes `POST /jobs/run` and
  `GET /__conformance/jobs`. The
  Go fixture uses `go/host`; the Rust fixture adds JSON fallback and
  method-not-allowed handlers, X-Request-Id echo, failed-request `error` events,
  HEAD GET-normalized controller/query, and `Application::mount_with_fallback`
  so the mounted router owns unmatched-route responses. Four shared cases
  (`http.host_semantics`, `trace.failed_requests_and_unmatched_routes`,
  `trace.request_id.generated`, `trace.conformance_paths_not_traced`) pass on
  iron and Go; `http.host_semantics` also pins exact `Allow` order for
  `/posts/:id`, and the storage blob shared case pins `/storage/blobs/*` order
  plus bare-wildcard 404: `go test ./...`, `go vet ./...`, `cargo test -p iron-conformance`,
  `cargo test -p conformance-fixture` and the new `iron-framework` fallback test
  pass. Direct Go and Rust fixture tests cover negative routes, exact `Allow`
  ordering, wildcard zero-segment 404, HEAD trace bytes, table jobs routes,
  trace failure, skip, status `0`, explicit auth roots, `Recorder.AddBytes`,
  zero-value ring bound and concurrent ring bound/reset. The Go fixture uses
  one `featureRouteSpecs()` registry in `routes.go` owning handlers and trace
  metadata, checked two-way against every route in `conformance/fixture/spec.json`
  (only `/auth` and `/admin/auth` are approved root aliases); `trace.go` derives
  labels from it (405 traces keep the route label when the table sets one, with
  router fallback controller/query), direct Go and Rust fixture tests pin
  `/auth` and `/admin/auth` root redirects and the JSON 404 response on
  trailing-slash paths, and dead method checks and the `/files/:id` shape guard
  are removed. Fixture spec stays v9 with `HEAD /posts`
  added to its route table. A2-19 stays open for the canonical
  `Bindles/gohotreload` review; GO-RELOAD-01 stays open, GO-RELOAD-02 parked.
- Go remember-token rotation (GO-07): `go/auth.Resume` now consumes the
  presented remember token, rotates it to one replacement token and returns
  `*Resumed` with the user and new raw cookie value. Missing, expired and
  blocked accounts get no replacement; a failed session start deletes the
  replacement. The HTTP handler validates CSRF before resuming, sends the
  rotated remember cookie on the resuming response and suppresses stale
  duplicate cookies; sign-in, register, reset, magic and Google actions revoke
  the rotated replacement before replacing or clearing the cookie, and a failed
  resume leaves the presented cookie untouched so it cannot clear a concurrent
  winner's fresh cookie. The shared
  `auth.rememberable.remember_flag` case now checks the remember cookie on
  resume, captures the rotated token, proves the rotated token resumes in a
  fresh jar and proves the old token returns no user. Both real conformance
  CLIs pass 100/100 (99/99 core, 0 failed, 0 skipped) at fixture spec v11 with
  `cases_hash`
  `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`; `go test ./...`,
  `go vet ./...`, `cargo test -p iron-conformance -p conformance-fixture` pass.
- Go request/trace reload spike (A2-19): the spike measured restart versus
  readiness-gated handoff for a prebuilt Go fixture (7 trials: restart median
  failed window 70.430 ms and 3,109 failed requests; handoff first
  new-generation request 65.508 ms and 0 failed requests across 5,143 load
  requests, with 7/7 held in-flight requests completing). Verdict: go for
  process handoff, no-go for shared-library/in-process Go hot slicing for 2.0.
  Spike only for hot reload; no implementation claim. `GO_RELOAD_SPIKE.md`
  records the limits, including that the canonical `gohotreload` repo was
  unavailable (HTTP 404).
- Release provenance and 2.0 docs (A2-21): docs truth-up, site pages and
  `/llms.txt` link the new docs. `scripts/release-provenance.mjs` writes
  `release/provenance.json` and `release/SHA256SUMS` with SHA-256 checksums of
  the full tracked+untracked non-ignored source snapshot plus commit, dirty
  state, timestamp and toolchain versions; `--check` verifies hashes and HEAD.
  `scripts/release-artifacts.mjs` builds or checks the release CLI, regenerates
  the CycloneDX SBOM with `scripts/sbom.mjs`, and records the sizes and SHA-256
  checksums of `target/release/iron.exe` and `target/sbom.cdx.json` (474
  components) in `release/built-artifacts.json` and
  `release/BUILT_ARTIFACTS.sha256`. `--check` validates required fields,
  artifact names/kinds, HEAD, rustc host and checksums, and rejects
  `--check --build`. Generated release records are excluded from the source
  snapshot and do not count as dirty source files, so the two records do not
  invalidate each other. Both records are generated on a clean source commit
  (`dirty: false`) and committed as a records-only follow-up; both `--check`
  commands pass on the branch HEAD, accept a recorded commit equal to `HEAD` or
  one records-only follow-up commit, and reject `dirty: true` records and
  uncommitted source changes outside generated records.
  Both records are unsigned in-repo evidence with no Sigstore/GPG/external
  signing claim; crate tarballs are not covered, and a reproducible-build proof
  and external signing stay open.
- Hot-reload pass 16 (`8b7d1d1`, code `1f57efe`..`8b7d1d1`): `WorkerSession`
  now owns worker start, warm compile, compile, failure fallback, prestarted
  replacement, disablement and idle expiry; PE export parsing moved to
  `rustc_worker_pe.rs`; a failed controller hot compile reports the real
  compiler error without retrying the full plugin while keeping the hot plan
  and prestarted replacement worker, and restores the generated controller
  from the baseline on failure so a source revert is treated as unchanged
  (keeps the hot plan and worker). Hot slices cover every simple controller
  listed in `src/controllers/mod.rs` with fixed shared action slots (up to 256), keep
  controllers outside the simple shape compiled in the base crate, and
  re-export app controllers so routes still name them; `pub use {app_crate}::*`
  makes crate-root items available in hot slices. The guarded literal path
  accepts decoded same-length plain, escaped and raw `str` literals and rejects
  byte/C strings, raw CR/LF, length changes and compile-time uses. Workers
  default to above-normal priority (`IRON_DEV_WORKER_PRIORITY` overrides) and
  stop after `IRON_DEV_WORKER_IDLE_MS` idle (default 300000 ms). A Windows E2E
  test runs two real compiles on one worker PID, checks the compile-error
  fallback and prestarted replacement recovery, and checks the missing-DLL
  exit. The soak now samples host and both workers, checks no full-plugin retry
  on failed controller edits, records worker idle stop/restart and priority,
  and passes all ten phases in [`benchmarks/reload/results/soak-8b7d1d1.json`](benchmarks/reload/results/soak-8b7d1d1.json):
  15 unloaded controller reloads median 157 ms (rebuild 152.0 ms, compile
  149.8 ms), 15 literal patches median 6 ms, failed edit 884 ms with no full
  plugin retry and 241 ms recovery on the prestarted worker, route add/remove
  161/147 ms, 30 generations with combined host+worker memory +3.62 / +2.49 MiB
  and same worker PIDs, idle stop/restart at 10 s (8.8 s observed) with `GET /`
  still 200, and 3,095 concurrent requests (0 bad) through 8 hot compiles
  (201.8 ms loaded vs 149.8 ms unloaded, ratio 1.35) and 7 literal patches.
  Normal-priority clean comparison: 186.8 vs 131.8 ms (ratio 1.42), 3,562
  requests, 0 bad. Clean route run at `8b7d1d1`:
  [`benchmarks/reload/results/routes-8b7d1d1.json`](benchmarks/reload/results/routes-8b7d1d1.json)
  measured detect 3.0, rebuild 139.1 (compile 138.0), swap 1.4, request 4.0 ms,
  total 147.5 ms against 545.9 ms fallback, all 7 trials hot.
- Faster host activation and hot-reload pass 15 (`109abf9`): `pe_loader::manual_symbol`
  now binary-searches the sorted PE export name table instead of scanning
  every export for each hot-object import (interleaved probe: symbol phase
  2.4-3.8 -> 0.2-0.3 ms per image; controller host load+build 2.7-3.9 ->
  0.6-0.9 ms), and routes-only `IRONRT01` payloads omit cached action objects
  once host action slots are current, leaving the active action slots in place
  and mapping only the route image (route host load+build probe 1.2-1.4 ->
  0.6-0.8 ms). The CLI marks action slots current only after the activation
  reply confirms success and resets the flag on any activation error,
  controller fallback or preflight failure; the host rejects a zero-action
  route payload until it has written an action image, and tests cover the
  zero-action `IRONRT01` round-trip, host rejection and flag transitions.
  Hot-slice
  compile flag probes were measured and rejected: `codegen-units=3` lost to
  `cgu5` on real route edits (135.1 vs 133.8 ms) and controller edits (132.2
  vs 131.0 ms); `cgu11`, `cgu1`, `-C mir-opt-level=0` and incremental off
  showed no clean win (details in `PERFORMANCE_BUDGET.md`), so the tree keeps
  five codegen units and compile rebuild is unchanged. Clean controller gate
  run at `109abf9` (`benchmarks/reload/results/109abf9.json`): detect 4.0
  (raw 3-10 plus outliers 53 and 67), rebuild 2.1 (trial 1 shared-host outlier
  180.3 ms; trials 2-7 1.7-2.6 ms literal patch), swap/warm 1.6 (raw 1.5-2.2),
  paint 10.0 ms (two-frame diagnostic 25.0), total 30.3 ms; all five gate rows
  and both safety checks pass. Swap/warm fell from 3.5 ms at `7a2b60d`. Clean
  route run at `0511ae3` (code `109abf9`, `results/routes-0511ae3.json`):
  detect 3.0, rebuild 137.6 (hot compile 136.4), swap 1.4 (down from 6.1 ms at
  `7a2b60d`), request 4.0 ms, total 148.0 ms against 531.8 ms full-plugin
  fallback; all 7 trials hot and checks pass. Clean nine-phase soak at
  `1a95111` (code `109abf9`, `results/soak-1a95111.json`) passes: 15 unloaded
  controller reloads median 150 ms (reload raw 132-209; rebuild 133.0 ms, raw
  127.2-150.7), 15 literal patches median 6 ms (reload raw 5-63; rebuild
  1.7 ms, patch 0.2 ms), 3,635 concurrent requests
  through 15 mixed reloads with 0 bad responses and 14 editions, failed-build
  recovery 240 ms, rapid saves converged in 245 ms, route add/remove 153/161
  ms, controller then route add/remove 130/144/144 ms with
  `about_served_edition` true, 30 generations on one host pid with +1.38 MiB
  working / +1.48 MiB private, and duplicate-route recovery 533 ms. These are
  local Windows reference-host runs, not CI.
- Live reload benchmark in CI (2.0 card A2-08): the `reload` job in
  `.github/workflows/ci.yml` runs on `windows-latest` with the Windows GNU Rust
  host toolchain, MinGW, Bun and Playwright 1.55.0 Chromium. It runs
  `benchmarks/reload/gate.test.mjs`, checks the latest recorded clean result,
  and runs the live benchmark through
  `bun benchmarks/reload/gate.mjs --run --playwright-dir ...`, uploading the raw
  result (`reload-live.json`) and gate report (`reload-gate.json`) as the
  `reload-live` artifact. The live gate checks the fresh result against the
  documented 40/200/10/20/270 ms medians and both safety checks. The CI runner
  is GitHub's `windows-latest` host, so hardware differs from the Windows
  reference host; the same absolute budgets apply. Card A2-08 closed on its
  first green live CI run (2026-12-20, CI run `50629977150`, Reload gate job
  `156226328109`, commit `f4d513c`: 11 gate tests; live medians 1.0 / 1.3 /
  1.5 / 10.0 ms, total 12.9 ms vs 270 ms; both safety checks; `reload-live`
  artifact); clean reference-host results at `109abf9`
  (controller gate), `0511ae3` (routes) and `1a95111` (soak) are in
  `benchmarks/reload/results/`, and `7a2b60d` remains in
  `benchmarks/reload/results/7a2b60d.json`.
- Persistent rustc worker for route hot slices (`7a2b60d`): the route slice
  now keeps a second isolated `iron` child in rustc worker mode, warmed during
  setup alongside the controller worker. Profiling real `/about` add/remove
  route edits showed rustc compile was almost the whole rebuild; the committed
  clean seven-trial baseline at `8584291` measured route rebuild median
  176.9 ms (hot compile 175.8 ms). Both workers share the warm/start/fallback
  helpers, fixed args/cwd/environment check, normal rustc fallback and warm
  self-test object validation; a route compile error aborts the route worker,
  falls back to normal rustc, keeps the old generation serving (manual check:
  `GET /` stayed 200), and the existing route failure path still retires the
  hot plan and rebuilds the full plugin (route failures skip spawning a
  replacement worker). Clean route run at `7a2b60d`
  (`benchmarks/reload/results/routes-7a2b60d.json`): detect 3.0, rebuild
  130.2 (hot compile 129.1), swap 6.1, request 3.0 ms, total 142.9 ms against
  500.1 ms full-plugin fallback (rebuild 493.0 ms); all 7 trials hot and all
  checks pass. Route rebuild fell about 26% and total about 25% from
  `8584291` (rebuild 176.9, total 191.2 ms against 496.5 ms fallback). Clean
  controller run at `7a2b60d` (`benchmarks/reload/results/7a2b60d.json`):
  detect 8.0 (raw 7-9 plus one 65 ms outlier), rebuild 1.6, swap/warm 3.5,
  paint 15.0 ms (two-frame diagnostic 32.0), total 29.0 ms; trial 1 was
  120.6 ms rebuild on the controller worker (compile 118.9 ms) and trials 2-7
  were 1.5-1.7 ms literal patches (patch 0.2-0.3 ms); all five gate rows and
  both safety checks pass. Clean nine-phase soak at `7a2b60d`
  (`benchmarks/reload/results/soak-7a2b60d.json`): 15 unloaded controller
  reloads median 137 ms (rebuild 125.5 ms), 15 literal patches median 8 ms
  (rebuild 1.6 ms, patch 0.2 ms), 3,926 concurrent requests through 15 mixed
  reloads (8 hot compiles, 7 literal patches) with 0 bad responses and 14
  editions seen; failed build kept generation 1 and recovered in 206 ms
  (rebuild 194.0 ms), route add/remove 144/142 ms (rebuild 131.0/132.6 ms),
  controller edit then route add/remove 146/140/141 ms, rapid saves converged
  in 232 ms, 30 generations on one host pid with same-host/all-hot-slot
  indirect evidence and +1.58 MiB working / +2.10 MiB private host memory,
  and duplicate-route failure kept generation 84 serving with `/about` 404 and
  recovered through the full plugin in 481 ms (post-recovery route add
  486 ms). Keeping both workers resident costs two compiler DLL child
  processes (the controller-worker prototype measured near 90-100 MB working
  set over 80 compiles; route-worker memory and the two-worker total were not
  separately measured, and the soak host memory sample excludes both). Both
  workers are Windows x86_64 only, best effort, and a worker's first compile
  after a restart is about the old rustc cost (194.0 ms recovery rebuild).
  Routes still have no literal fast path.
- Persistent rustc worker for hot controller slices (`8584291`): on Windows
  x86_64 the controller slice keeps one isolated `iron` child in worker mode.
  The child loads the toolchain's `rustc_driver-<hash>.dll` once, walks the PE
  export table for `rustc_driver_impl::run_compiler`, and calls that export
  again for each controller edit through a handcrafted no-op `Callbacks`
  vtable. Warm args, cwd and environment are fixed and checked before each
  compile; worker control variables are removed before rustc sees the
  environment. This removes repeated rustc startup and driver page-in from
  the hot compile. A compile error aborts the worker process (rustc unwinds
  across the driver DLL), so that edit uses normal captured rustc replay; a
  replacement worker starts during the fallback and is kept after a failed
  build so the next edit is warm. Missing DLL/export, unsupported platforms,
  non-Unicode args, worker crashes and a 30 s timeout fall back to normal
  rustc, and a spurious worker failure whose normal compile succeeds disables
  the worker for the session. The driver vtable and symbol shape are compiler
  internals, so the worker is best effort and the warm self-test compile must
  produce objects before it is trusted. Clean controller run at `8584291`
  (`benchmarks/reload/results/8584291.json`): detect 8.0, rebuild 1.7,
  swap/warm 3.9, paint 15.0 ms (two-frame diagnostic 30.0), total 29.4 ms;
  trial 1 was 125.7 ms rebuild on the worker (compile 124.1 ms) and trials 2-7
  were 1.5-1.8 ms literal patches (patch 0.2-0.3 ms); all five gate rows and
  both safety checks pass. Clean nine-phase soak at `8584291`
  (`benchmarks/reload/results/soak-8584291.json`): 15 unloaded length-changing
  controller reloads median 138 ms (rebuild 126.1 ms, raw rebuild
  122.1-152.9 ms) against 195 ms (rebuild 181.4 ms) at `9665c00`, 15 literal
  patches median 8 ms (rebuild 1.5 ms, patch 0.2 ms), 3,962 concurrent
  requests through 15 mixed reloads (8 hot compiles, 7 literal patches) with 0
  bad responses and 14 editions seen; failed build kept generation 1 and
  recovered in 208 ms (rebuild 194.6 ms), route add/remove 194/187 ms,
  controller edit then route add/remove 140/204/210 ms, rapid saves converged
  in 221 ms, 30 generations on one host pid with same-host/all-hot-slot
  indirect evidence and +1.05 MiB working / +1.09 MiB private host memory,
  and duplicate-route failure kept generation 84 serving with `/about` 404 and
  recovered through the full plugin in 487 ms (post-recovery route add
  492 ms). Clean route run at `8584291`
  (`benchmarks/reload/results/routes-8584291.json`): detect 3.0, rebuild 176.9
  (hot compile 175.8), swap 6.2, request 4.0 ms, total 191.2 ms against
  496.5 ms full-plugin fallback; all 7 trials hot and all checks pass. Routes
  were unchanged then and compiled on normal captured rustc (the route worker
  is added at `7a2b60d` above). The worker is
  Windows x86_64 only, keeps the driver resident in its own child (prototype
  working set near 90-100 MB over 80 compiles; not included in the soak host
  memory sample), and its first compile after a restart is about the old cost
  (194.6 ms recovery rebuild).
- Local hot-reload soak harness (`benchmarks/reload/soak.mjs`): drives the real
  `iron dev --refresh` loop through failed-build recovery, 15 unloaded
  length-changing controller reloads, 15 same-length literal reloads,
  15 mixed rustc hot-compile and literal reloads under concurrent `GET /`
  traffic, three rapid saves, route add/remove, a route edit after a controller
  edit, a 30-generation memory run, and duplicate-route failure/recovery. It
  records raw timings, rebuild paths, concurrency results, generation counters,
  host memory and route checks, and restores `controllers/home.rs` and
  `routes.rs` in `finally`. Clean run at `9665c00` passed all nine phases
  (`benchmarks/reload/results/soak-9665c00.json`): 15 unloaded controller
  reloads median 195 ms (rebuild 181.4 ms), 15 literal patches median 9 ms
  (rebuild 1.7 ms, patch 0.3 ms), 5,189 concurrent requests through 15 mixed
  reloads (8 hot compiles, 7 literal patches) with 0 bad responses and 14
  editions seen, failed build kept generation 1 and recovered in 182 ms, route
  add/remove 208/214 ms, route add/remove after a controller edit 221/217/212 ms,
  rapid saves converged in 351 ms, 30 generations (15 hot compiles, 15 literal
  patches) on one host pid with same-host/all-hot-slot indirect evidence and
  +1.66 MiB working / +2.21 MiB private memory, and duplicate-route failure
  kept generation 84 serving with `/about` 404 and recovered through the full
  plugin in 485 ms (post-recovery route add 496 ms). This is a local soak, not
  a CI gate.
- Reload budget gate (`benchmarks/reload/gate.mjs`, 2.0 card A2-08): checks a
  recorded `measure.mjs` result against the reload bar in
  `PERFORMANCE_BUDGET.md` (detect ≤ 40 ms, rebuild ≤ 200 ms, swap/warm ≤ 10 ms,
  paint ≤ 20 ms, total ≤ 270 ms, medians). Estimated numbers are rejected:
  every median, min and max must match the raw trials, `trials_ms` must match
  the trial rows, each trial total must equal the sum of its stages, the
  recorded budgets and the document must agree with `budgets.mjs`, the tree
  must be clean and both safety checks must pass. `--run` measures first and
  gates the fresh result; `--json PATH` writes the report. Ten tests in
  `benchmarks/reload/gate.test.mjs` cover a passing result, deliberately slow,
  edited, dirty, incomplete and tampered-total results, and the CI reload job
  setup that runs the live gate. On the
  first recorded run at `d967367` (3.0 / 203.9 / 4.4 / 26.0 ms, total
  244.6 ms) the gate fails rebuild (203.9 > 200 ms) and paint (26.0 > 20 ms);
  detect, swap/warm and total pass. A second clean run at `38125f3` (9.0 /
  182.1 / 4.2 / 32.0 ms, total 228.6 ms) passes rebuild, swap/warm and total
  and fails paint only (32.0 > 20 ms). After the first-frame paint probe
  change and the probe decoupling, the clean run at `fcfd795` (2.0 / 181.0 /
  4.0 / 9.0 ms, total 195.7 ms; two-frame diagnostic 24.0 ms) passes every row
  and both safety checks; the new CI job `reload` runs the gate tests and gates
  the latest recorded clean run via `--latest`. The live CI benchmark and gate
  landed later (see the live reload gate entry above) for card A2-08.
- 2.0 card A2-02 (CLI error envelope): `iron` accepts `--json` on every
  command. A failure prints one JSON object to stdout with the keys
  `schemaVersion` (1), `ok` (`false`), `exitCode` and `error` (`code`,
  `summary`, `where`, `nextActions`); human output stays unchanged, except
  that usage errors and unknown commands now exit 2 instead of 1. Runtime
  failures exit 1. A delegated `cargo run` command (`db:migrate`,
  `db:rollback`, `db:status`, `db:seed`, `console`) that exits non-zero
  keeps its exit code, suppresses the progress line in JSON mode, forwards
  child output to stderr and reports code `command_failed`; `iron doctor
  --json` reports a failing report as code `failed` with exit 1; `iron
  trace --json` failures use `not_found`, `unavailable`, `usage` (invalid
  `--url`, exit 2) and `malformed_trace`. `trace --json` still prints the
  trace document on success.
- 2.0 card A2-01 (`iron describe --json`): `iron describe` prints a static,
  read-only description of the current application. `--json` prints the
  schema-1 JSON document defined in
  `conformance/schema/describe.schema.json`: `version`, `app` (`name`,
  `version`), `routes` (method, path, helper, controller from
  `src/routes.rs`), `models` (name, table, file from `src/models/`), `tables`
  (name, migration from `src/migrations/` or `src/migrations.rs`), `auth`
  scopes with prefix and cookie (default-derived from `install_auth*` calls;
  custom `path_prefix` is not parsed), `capabilities` (auth, models,
  migrations, sorted iron crate features) and sorted `files` (source files
  under `src/`, not only generated ones). Comments are ignored. Keys and list
  entries are sorted, so the output is deterministic. Outside an application
  it fails with the `--json` error envelope. Tests: six unit tests in
  `describe.rs`; integration tests in
  `crates/iron-cli/tests/describe.rs` validate the reference app against the
  schema and a snapshot (`tests/snapshots/describe-reference.json`), list all
  nine routes of a generated scaffold app, and check the failure envelope.

### Fixed

- Iron review batch (2026-12-29, `feat/iron-batch-1`): the workspace passes `clippy` with warnings as errors. `iron up` writes clippy-clean `generated_core.rs`, and the `core-catalog` `CoreQuery` alias is emitted only when filter or sort uses it. `.up` demo files are pinned to LF and the demo test rejects a carriage return. The mail TLS config uses the process crypto provider, or ring when none is set.
- Windows CI fixes (2026-12-24, `e95df055`, `eb80fb77`): the hot-slice rustc
  worker resolves the Rust 1.101 renamed driver export
  `rustc_driver_impl::compiler_entrypoint` as well as `run_compiler`;
  `examples/core-studio`, `examples/core-catalog` and
  `examples/hello-hot-reload` keep LF line endings on fresh Windows checkouts
  through `.gitattributes`; `benchmarks/reload/measure.mjs` builds `iron-cli`
  and `reference` in separate prebuild cargo calls so the reference app keeps
  its own `iron-framework` features and `iron dev` does not rebuild
  dependencies on a cold cache. Verified on `79c6699e`: Browser gate run
  `51644620519` passes all six jobs (Windows cargo set 560 passed, 0 failed,
  7 ignored; Bun 75 pass, 0 fail; Chromium browser gate 30/30; hello example
  gate 5/5; Firefox passed on rerun attempt 2 after one `shape-changed-reload`
  failure) and CI run `51644620537` passes every job except the queued macOS
  `Hot-reload swap` job, which GitHub cancelled; the Windows `Reload gate`
  passes with a 615 s cold prebuild and live trials 10.9–14.3 ms.
- `benchmarks/reload/measure.mjs`: the failed-build safety check now polls
  `/__hotreload/status` for the settled build error instead of matching a
  `build failed` log substring. With `IRON_DEV_TIMING=1`, a failed hot slice
  prints a retry timing line that can contain that phrase before the
  full-plugin retry publishes its final error, which raced the old 50 ms
  wait. The harness also records per-trial `rebuild_path`, `hot_compile_ms`
  and `literal_patch_ms` from the stderr hot timing line, settled after the
  measured request with the same 50 ms grace window as the route benchmark.
- `benchmarks/reload/routes.mjs`: hot-path evidence scans the stderr timing
  line from the detect line onward and is rechecked after the measured request
  with a 50 ms grace window (`3d6be46`, `b75d0ca`), so separate stdout/stderr
  delivery order cannot mark a real hot route rebuild as a fallback and cannot
  inflate `request_ms` or `total_ms`.
- Thin-host hot activation hardening (`b75d0ca`): the cached scaffold library
  is owned by `Host.libraries` for the host lifetime, route-slot rollback uses
  a drop guard that restores on any error or panic before commit, action slots
  are validated before the first write, and unit tests cover rollback and
  no-partial-write behavior. Docs state that action and route slots are
  process-wide for in-flight old-generation requests.
- Go scoped auth defaults: `New` and `NewRegistry` now share one resolver
  matching Rust `resolve_scope_fields`. Setting `Scope` on `DefaultConfig()`
  for a named scope derives `/<scope>/auth` and the scoped session cookie
  instead of reusing the user `/auth` prefix; an explicit non-default prefix
  is kept. Covered by `TestDefaultConfigWithNamedScopeDerivesPrefixAndCookie`.
- `iron-cli` `dev/watch.rs`: remove a redundant `result >= WAIT_OBJECT_0`
  comparison (`WAIT_OBJECT_0` is 0) that failed the
  `absurd_extreme_comparisons` clippy lint; behavior is unchanged.

### Changed

- Iron review batch (2026-12-29, `feat/iron-batch-1`):
  - View helpers gain `password_field`, `email_field`, `number_field`, `url_field` and `tel_field` in `iron-view` and the `iron` mirror.
  - i18n: `translate_in` takes a list of defaults (`default:` chain of keys or one literal) and a list of scopes (`scope:` as one key or several); notifications pass their literal default through the new signature.
  - Mail: `Mail::with_reply_to` sets a reply-to address, and `Mailer` has a `reply_to()` method.
  - Cable: `FileBus` detects a same-length file rotation by file identity and restarts at the start of the file.
  - Hot reload: request, response and stream bodies use `bytes::Bytes`; the reloader prepares a staged build fully before the swap and discards the stage if adoption fails; the Windows watcher drops the file creation time stamp.
- Session check fast path (2026-12-26, `444f324a`): the `auth.v2` session
  envelope parser scans the canonical compact JSON that `to_json` writes
  without building a `Value` tree, and falls back to a borrowed serde path
  and the existing general parser for any other shape, so error rules and
  fail-closed validation are unchanged. `current_user` reads only the acting
  scope's login fields through `session_envelope::read_login`. The Windows
  auth bench (seven runs at `444f324a`, 2,000 samples each) measured
  `current_user` p50 median 1.20 µs (1.1–1.3 typical; one noisy 2.4 run) and
  API-token auth p50 median 1.80 µs (1.7–2.0 range), meeting the Research 2027
  targets of ≤1.5 µs and ≤2.0 µs; the earlier recorded figures were 1.7–2.3 µs
  and 2.1–3.4 µs. Password sign-in is unchanged (Argon2id). Raw file:
  `benchmarks/results/2026-12-26-windows-auth-hot-path.txt`; the perf-budget
  gate (`--skip-load`) passed (routed 2,356.3 ns, overhead 1,265.8 ns, 19.00
  allocations / 4,869 bytes, `current_user` 1.1 µs, API-token 1.7 µs;
  `benchmarks/results/2026-12-26-windows-auth-perf-budget.json`).
- Research 2027 load p50 pass (2026-12-25, `fc355492`): the fixed-rate load
  bench now sleeps for long waits and spins for the final scheduling window
  instead of calling `thread::sleep` for every due time. On Windows a plain
  sleep overshot the 400 µs per-connection interval by about 464 µs at the
  median and bunched requests, which inflated client-measured p50. With the
  corrected client the Windows reference host measured 48.7 µs p50 / 130.8 µs
  p99 at 20k/s logging off with 8.0 MiB (bare axum 49.0 µs p50), against the
  80 µs target; the earlier sleep-scheduled run measured 97.8 µs. No server
  request path changed. Raw samples are in
  `benchmarks/results/2026-12-25-windows-load-precise.json`.
- Research 2027 request-path pass (2026-12-25, `47d9d457`): routed `GET /`
  dropped to 2.37 µs with 1.28 µs overhead over bare axum and 19.00
  allocations / 4,837 bytes in the committed benches (from 3.41 µs, 2.30 µs
  and 23.00 / 11,969 bytes at `f3552407`). Trace formatting, the per-request
  environment lookup, eager CSRF/session ids and cold context state left the
  plain request path; static routes skip the path-parameter extractor. Load
  p50 logging off measured 97.8 µs with the sleep-scheduled client; the 80 µs
  target closed in the load p50 pass below.
- Site, docs and roadmap refresh (2026-12-18): the homepage, generated docs,
  release blog (`BLOG_1_0.md`) and generated docs footer now state v1.0.0 and
  the 1.0 board at 36 of 38 shipped (95%); `tasks.html` reads
  `roadmap-1.0.json` directly instead of carrying a stale copy; `/roadmap-2.0`
  renders the revised 19-card board; `ROADMAP_2.0.md` and `roadmap-2.0.json`
  merge A2-14 into A2-11, defer A2-18 out of 2.0, cap three waves at five
  active cards (Now 4, Next 5, Later 5 active, 2 blocked, 3 shipped) and refresh
  evidence to reload pass 15 (`109abf9` / `0511ae3` / `1a95111`). README,
  BATTERIES, CONFORMANCE, SUBDOCTRINE and DOCTRINE reload text updated to the
  same local runs; at that point the live CI `reload` job was unrun and A2-08 was open (closed 2026-12-20; CI runs `50629977150` and `50632354673`).
- Reload speed passes 10-11 (2.0 cards A2-16 and A2-08): the guarded controller
  hot slice has a same-length plain string-literal fast path hardened in pass
  11. Before invoking rustc, it requires every byte outside plain, non-escaped
  string literals (including comments and whitespace) to be identical, each
  changed literal to keep its UTF-8 byte length, the old literal to occur once
  in old source literals and not as a substring of another literal, the literal
  to be a direct `const NAME: &str = "...";` initializer whose constant is
  passed only as a bare runtime argument (no raw CR/LF, other const/static
  items, const functions/blocks, patterns, attributes, local macros or
  method/index uses). The CLI object patch then requires one unique occurrence
  in allocatable COFF `.rdata`, exactly one matching section-relative `ADDR64`
  descriptor whose symbol is the zero-offset section base with addend at the
  hit and equal length, and rejects payload/descriptor overlap; any failure
  falls back to captured rustc. Same-length literal edits reuse cached action
  objects and rebuild in 1.5-2.1 ms (0.2-0.3 ms literal patch). Clean
  controller run at `9665c00` (`benchmarks/reload/results/9665c00.json`): detect
  8.0, rebuild 1.6, swap/warm 4.0, paint 15.0 ms (two-frame diagnostic 31.0),
  total 29.1 ms; one raw detect outlier at 68 ms. Trial 1 was a length-changing
  edit on rustc (rebuild 176.1 ms, total 263.0 ms); trials 2-7 were same-length
  literal patches (rebuild 1.5-2.1 ms). All five gate rows and both safety
  checks pass. General non-literal controller compiles remain roughly 180-210 ms
  depending on host noise; the floor and the earlier rejected type-erasure/
  `opt-level=1`/unstable-flag probes are unchanged. Clean route run at
  `9665c00` (`benchmarks/reload/results/routes-9665c00.json`): detect 3.0,
  rebuild 184.1 (hot compile 183.0), swap 6.6, request 4.0 ms, total 199.5 ms
  against 481.3 ms full-plugin fallback; all 7 trials hot. Unit tests cover
  guard cases and malformed-object descriptors; 95 dev tests pass.
- Reload speed and stability (2.0 cards A2-16 and A2-08): `Router::register_with<C>`
  is now a small generic wrapper around a non-generic `register_handler` core,
  cutting the route-slice compile median from 236.2 to 194.3 ms in the scratch
  probe and the clean route benchmark rebuild from 238.3 to 188.8 ms (total
  206.1 ms against 505.9 ms full-plugin fallback at `b75d0ca`; all 7 trials
  hot; `benchmarks/reload/results/routes-b75d0ca.json`; previous clean run at
  `3d6be46`: 202.8 ms against 500.1 ms,
  `benchmarks/reload/results/routes-3d6be46.json`). The thin host caches the
  mapped scaffold image across hot reloads, sets the route slot before the
  scaffold build and restores the previous route slot if build or prepare fails,
  and writes action slots only after build and prepare succeed, immediately
  before the generation swap. Clean controller run at `58874fa`
  (`benchmarks/reload/results/58874fa.json`): detect 2.0, rebuild 187.1,
  swap/warm 4.1, paint 14.0 (two-frame diagnostic 30.0), total 210.8 ms; all
  five gate rows and both safety checks pass. Local soak (not CI): 15
  controller reloads median 208 ms, 4,258 concurrent requests through swaps
  with 0 bad responses, failed build keeps old generation, rapid saves converge,
  duplicate route draw fails activation without switching routes and recovers,
  30 generations on one host pid on the hot-slot path (indirect scaffold-reuse
  evidence; no direct cache-hit log). Not adopted: controller
  type erasure, `opt-level=1`, frontend job tuning and unstable rustc flags
  gave no stable controller-slice win.
- Reload paint probe and gate (2.0 card A2-08): `benchmarks/reload/measure.mjs`
  records `paint_ms` in a 0 ms timer after the first animation-frame callback
  following the DOM change (after that frame's renderer paint; display
  presentation is not observable from the page); the previous two-animation-
  frame timestamp stays as the diagnostic `paint_two_frames_ms`. The official
  paint wait no longer waits for the diagnostic, the diagnostic is read
  best-effort after paint, and probe stamps carry their expected edition so a
  delayed frame cannot leak into the next trial. Result metadata now describes
  the persistent thin host and the supervised restart fallback; the
  `examples/reference/bench/measure.mjs` script keeps the historical two-frame
  definition and is labelled as such. Budgets, the total formula and the gate
  logic are unchanged. Clean run at `fcfd795`
  (`benchmarks/reload/results/fcfd795.json`): detect 2.0, rebuild 181.0,
  swap/warm 4.0, paint 9.0 ms (two-frame diagnostic 24.0), total 195.7 ms; gate
  passes every row and both safety checks. `gate.mjs --latest` checks the
  newest recorded result; the new `reload` job in `.github/workflows/ci.yml`
  runs `gate.test.mjs` and gates the latest recorded clean run. The live CI
  benchmark and gate landed later (see the live reload gate entry above). A
  changed-source compile probe
  rejected `codegen-units=1` for hot slices (221.1 vs 189.4 ms controller,
  278.1 vs 239.8 ms routes, 7 samples each) and cgu 6/8/11/16 gave no
  controller-slice win; incremental helped routes (239.8 vs 272.0 ms) and was
  near neutral on the controller slice (189.4 vs 192.6 ms), so cgu 5 and
  incremental stay. The embedded host source no longer has an unused `mut`
  warning.
- Hot reload hot-slice speed and scope (2.0 card A2-16): hot compiles now use
  a pruned `-L` search path (one flat hard-link directory of dependency
  metadata plus the direct extern, proc-macro and native directories; scratch
  probe 142.7 vs 171.5 ms median), the thin host owns the dispatch slot tables
  (`__iron_hot_slot`, `__iron_hot_routes_slot`), and `src/routes.rs` edits
  take a guarded route-table hot slice (`__iron_hot_routes`, `IRONRT01`
  payload carrying the cached hot action objects) instead of a full plugin
  rebuild. New benchmark `benchmarks/reload/routes.mjs`: clean seven-trial
  route-edit run at `9998387`
  (`benchmarks/reload/results/routes-9998387.json`, spike note
  `benchmarks/reload/ROUTES.md`) measured detect 3.0, rebuild 238.3, swap
  9.0, request 4.0 ms, total 253.7 ms median, against 554.2 ms total for one
  full plugin fallback edit in the same run; all trials used the hot path and
  `GET /about` flipped 404/200 as expected. Clean controller run at `38125f3`
  (`benchmarks/reload/results/38125f3.json`): detect 9.0, rebuild 182.1
  (within the 200 ms budget), swap/warm 4.2, paint 32.0 (over the 20 ms
  budget), total 228.6 ms; both safety checks passed.
- Docs polish: README documents the `--json` error envelope; KANBAN, the
  card-board README and `ROADMAP_2.0.md` record the 18 December 2026 closure
  and that A2-02 is shipped.

### Docs

- Iron review batch (2026-12-29, `feat/iron-batch-1`): README "Not implemented" list updated for i18n `scope:`/`default:` and cable same-length rotation; `HOT_RELOAD.md` updates the watcher notes and the `watch.rt` link; `docs/HANDOFF.md` records the branch list and merge order; rendered `site/public/docs/readme.html` and `hot-reload.html` pages updated.

## 1.0.0 — 2026-12-18

### Added

- 1.0 freeze (D8): the workspace version is `1.0.0` and every workspace crate
  and path dependency requirement is `1.0.0`; [`VERSIONING.md`](VERSIONING.md)
  records the SemVer 2.0 rules, the public API surface, the 1.89 MSRV policy and
  the deprecation window; [`UPGRADING.md`](UPGRADING.md) covers 0.1 to 1.0;
  [`RELEASE.md`](RELEASE.md) records this pass; README, DOCTRINE and the docs
  site show 1.0.0. A local annotated tag `v1.0.0` marks the release commit;
  push and publish stay owner-only.
- Go scoped auth (GO-AUTH-01) in the in-repo Go port: `go/auth` now has
  `Scope`, `DefaultConfigForScope`, `Registry`/`NewRegistry`, the `auth.v2`
  session envelope (one JSON string keyed by scope, fail-closed on malformed
  input, legacy flat keys read as `user` and migrated on the next write,
  16 KiB limit, no fallback from a bad envelope to legacy keys), per-scope
  CSRF tokens, per-scope default route prefixes and cookies (`/auth` and
  `_iron_session` for `user`, `/<scope>/auth` and `_iron_auth_<scope>_session`
  for named scopes), startup checks for duplicate scopes, prefixes and cookie
  names, and sign-in, rotation and sign-out that touch only the acting scope.
  The legacy `auth.scopes` vector `scopes-sign-in-and-logout-isolation` now
  passes in Go, and the shared kit gains
  `conformance/cases/auth/scopes_sign_in_and_logout_isolation.json` (ported
  from that vector). The Go fixture mounts an `admin` scope at `/admin/auth`
  with its own store and session cookie. The shared kit has 83 cases (82
  core), all passing on iron and Go with `cases_hash`
  `3b6db8b7b37837e31140b378b9ea3cfbc29730da9fc27565a67ce6e02dd47004`;
  `go test ./...` and `go vet ./...` pass. Open: the canonical
  `Bindles/ironauth` repo was not edited or tagged in this pass, so its GSC
  cards remained open; `devise_for :admins` in the shared fixture landed later
  (see A2-15 above).
- O-02 Rails ORM test port first wave (partial): 14 shared ORM cases under
  `conformance/cases/orm/rails_*.json` port or adapt Rails ActiveRecord 8.1.4.1
  tests for persistence create/update/destroy, timestamp update, query
  order/limit/offset and hash where, has_many default order and hash where,
  has_many_through descending order, belongs_to after a foreign-key change,
  and presence, uniqueness and belongs_to validations. Eleven are direct ports
  and three are documented adaptations (association scope order, through order
  and stateless belongs_to lookup). Each case names its Rails source; the
  inventory and adaptations are in `conformance/orm/README.md`. This wave
  brought the shared kit to 82 cases (81 core, 82 with `--level all`), all
  passing on iron and Go with `cases_hash`
  `9197b90aa7e481f71169396c85a6880d7606a1522698ce38d4a3db8ed463f454`. O-02
  stays partial: the wider Rails ORM model, association, query and persistence
  suite, callbacks and validation contexts are not ported, and the shared
  fixture model endpoint is a SQLite shim separate from `iron::orm`; the second
  wave below adds a direct `iron::orm` runner.
- O-02 Rails ORM direct runner (partial): added
  `crates/iron/tests/rails_orm_port.rs`, 31 Rails ActiveRecord 8.1.4.1 tests
  against the real `iron::orm` API on both memory and SQLite: persistence 4,
  timestamps 2, relations 5, associations 4, validations 2, callbacks 8, dirty
  tracking 4, nested attributes 1 and optimistic locking 1. Each test names its
  Rails source and records adaptations. Shared cases and `cases_hash` are
  unchanged. O-02 stays partial: the wider Rails ORM suite, validation
  contexts, uniqueness validation, callback variants, association scopes and
  proxies, and locking on destroy remain open; the shared fixture model
  endpoint is still a SQLite shim separate from `iron::orm`.
- AUTH-14 Devise test wave (partial): 13 shared auth cases under
  `conformance/cases/auth/` port the Devise integration tests for registerable,
  recoverable, confirmable, lockable, rememberable and trackable. The
  rememberable case checks the remember cookie and resume with only that
  cookie; the trackable case checks a second sign-in and `last_sign_in_ip`.
  The Go conformance fixture adds the `mail` capability and records auth mail
  in the `mails` table behind `/__conformance/mail` and
  `/__conformance/mail/clear`, and its session cookie matches the shared
  `conformance_session` name. This wave brought the shared kit to 68 cases (67
  core, 68 with `--level all`), all passing on iron and Go with `cases_hash`
  `4b427781b08961b5b34754d5d2c422c93419d3d90a61295381755f58dbc63b5c`. AUTH-14
  stays partial: `devise_for :admins` cases are not yet ported, timeoutable is
  not ported because the Rust auth core uses the system clock, positive
  confirm/unlock token flows are not reachable in the shared fixture, and Go
  remember resume does not rotate the token like Rust.
- Auth 1.0 wave: auth view overrides and `iron generate auth:views`
  (AUTH-10), per-scope module selection (AUTH-02), configurable email presence
  and format rules (AUTH-15), account deletion with password check and full
  credential revocation (AUTH-18), provider-neutral Google/GitHub/Microsoft
  OAuth behind one `OAuthApi` seam (AUTH-12), fail-closed TOTP module handling,
  queued auth mail through
  `iron-jobs` with inline fallback (AUTH-17), and Go trace events plus the
  `/__conformance/trace` fixture ring and `trace` capability (GO-03).
- Scheduler battery (B-02, commit `902fc48`): new `iron-schedule` crate with a
  5-field cron parser (lists, ranges, steps, names, macros, Vixie DOM/DOW
  union), pure-Rust civil/DST time zones with documented gap/fold rules, a
  file-backed leader lease with expiry, renewal and fencing tokens, atomic
  versioned schedule state, and explicit `Skip`/`RunOnce`/`RunAll` missed-run
  policies. 89 tests and 49 doctests pass. The scheduler is synchronous and
  uses caller-supplied zone rules; it does not bundle the IANA tzdb.
- Notifications battery (B-03, commit `902fc48`): new `iron-notifications`
  crate with a serializable `Notification`, thread-safe `MemoryStore` inbox,
  `MailChannel` over `iron-mail`, `CableRealtime` over `iron-cable`,
  failure-isolated fan-out reports, `Notifier::notify_later` through
  `iron-jobs`, and optional `iron-i18n` rendering with literal fallback. 22
  tests and 52 doctests pass; the inbox is in-process behind the `Store` trait.
  Duplicate delivery channels from deserialized JSON are rejected.
- Job scheduler bridge (I-24, commit `902fc48`): `iron-jobs` gains
  `ScheduledJob` and `ScheduledJobHook`, which implement `iron_schedule::JobHook`
  and enqueue serializable jobs on a persistent queue; `FileAdapter` restart
  continuity is covered by tests, and non-persistent adapters fail visibly in
  the tick report; the failed occurrence stays due for retry.
- SaaS proof app (PR-03, commit `902fc48`): `examples/saas` exercises
  `iron-tenancy`, `iron-policy`, `iron-jobs`, `iron-schedule` and
  `iron-webhooks` in one runnable app, with 6 end-to-end tests covering
  fail-closed tenants, member/admin policy, durable provisioning jobs, leader
  scheduled cleanup/audit reports and signed/replay-protected webhooks. The
  internal worker token is generated per process unless `SAAS_INTERNAL_TOKEN`
  is set, and is compared in constant time.
- API proof app (PR-04, commit `902fc48`): `examples/api` exercises hashed
  scoped API tokens, `iron-throttle`, `iron-search`, `iron-notifications`
  (in-app, mail and realtime) and `iron-trace` in one runnable app, with 6
  end-to-end tests covering `401`/`403`/`429`, owner-scoped search, notification
  fan-out, secret-free development traces and per-app runtime isolation.
- Conformance tenancy host adapter (P-03, commit `ccf705b`): fixture spec v4
  adds the `tenancy` capability with `/tenants` CRUD, `/tenancy/items` and
  `/t/:tenant/tenancy/items` routes over `iron_tenancy`, host-over-path
  resolution, and five shared cases under `conformance/cases/tenancy/` for
  both the iron and Go fixtures.
- Scoped auth core (AUTH-01/C-01, C-02, commit `6a541d2`): `iron-auth-core`
  gains `AuthConfig::scope` and `table_prefix`, `AuthConfig::for_scope`,
  per-scope cookie helpers, and `AuthRegistry` duplicate validation. New
  `session_envelope` helpers implement the versioned `auth.v2` envelope with a
  16 KiB limit, strict fail-closed parsing, legacy flat-key migration, scoped
  CSRF and rotation that keeps other scopes. The `iron` facade exposes `scope`
  and `table_prefix` and maps them to the core config.
- Scoped auth runtime (AUTH-01/C-03..C-06): core requests use `ScopedSession`
  over one `auth.v2` envelope, with scoped metadata/TOTP keys and
  `Principal.scope`; the Axum bridge uses per-scope anonymous CSRF and rotation
  that keeps other scopes. The iron facade adds `install_auth_in`,
  `auth_in`, `auth_scopes`, `AuthConfig::for_scope`, a prefixed ORM adapter and
  `scoped_migrations` for four prefixed tables with prefixed indexes per scope;
  rollback drops only that scope's tables. `iron generate auth <Scope>` writes
  `src/auth_<scope>.rs`, `views/auth/<scope>/.keep` and `AUTH_SETUP_<scope>.md`.
  T1–T10, facade isolation/schema tests and the fifth shared `auth.scopes`
  vector pass in Rust; the fixture and reference app mount `admin` at
  `/admin/auth`. At that point Go parity remained `go: absent` under
  `GO-AUTH-01`; the in-repo port landed it on 2026-12-18 (see above).
- Conformance webhooks host adapter (P-04, commit `7cdb23e`): fixture spec v5
  adds the `webhooks` capability with endpoint, event, signing, verification,
  replay-guard, retry and delivery routes over `iron_webhooks`, and five shared
  cases under `conformance/cases/webhooks/` for both the iron and Go fixtures.
- Conformance media host adapter (P-05, commit `9090193`): fixture spec v6
  adds the `media` capability with policy, asset, variant and signed-URL routes
  over `iron_media`, and five shared cases under `conformance/cases/media/` for
  both the iron and Go fixtures. The shared kit now has 50 cases (49 core, 50
  with `--level all`).
- Conformance jobs host adapter (P-06, commit `093a93d`): fixture spec v7 adds
  the `jobs` capability with queue (`iron_jobs::FileAdapter`) and scheduler
  (`iron_schedule::Scheduler`) routes for enqueue, run, reopen, cron/DST next
  occurrences, missed-run tick, hooks and leader lease fencing, plus five
  shared cases under `conformance/cases/jobs/` for both the iron and Go
  fixtures. The shared kit now has 55 cases (54 core, 55 with `--level all`).
- Blog proof app mail (PR-02): `examples/blog` exposes `build_with_mailer` and
  `build_in_memory_with_mailer`, and `tests/mail.rs` drives the forgot and reset
  pages through `iron_mail::AuthMailer`. It checks the reset link in text and
  HTML, the security notice and sign-in with the new password.
- Auth mail templates and i18n (AUTH-11): reset, confirmation, unlock, magic
  link and security notices now come from `iron-auth-core/templates/auth/*`
  with built-in `iron-i18n` catalogs for English and Polish. Every auth mail
  carries a plain-text `body` and an HTML `html` body; `AuthConfig::locale`
  selects the language and an unsupported locale falls back to English.
  `Auth::with_mail_translations` reads only `auth.mail.*`, merges it over the
  built-ins by language subtag (`fr-CA` under `fr`), and ignores other app
  messages. It can add a locale or replace built-in keys; a locale without auth
  mail messages adds no language, and missing keys fall back to the built-in
  catalog, then English. `iron_mail::AuthMailer` sends both bodies as a
  `multipart/alternative` message.
- `iron generate auth`: writes `src/auth.rs` and `AUTH_SETUP.md`, calls the
  generated module from `src/main.rs`, and refuses to overwrite existing files
  without `--force`. The module calls `install_auth`, so routes and migrations
  are not copied.
- `iron-auth-core` `testing` feature: `TestApp` and helpers for a confirmed
  user, a signed-in session, the password and TOTP steps, the last mail and the
  last one-time link token. The helpers use the public service and skip no
  check.
- Audit queries and metrics: `AuditFilter`, `AuditCounters` and the
  `AuditQuery` trait, implemented by `MemoryAuditSink` and iron's
  `IronAuditSink`. Filters cover account, action, result and a time range;
  counters cover success, failure, lockout and reset.
- Google link and unlink audit events: `auth.google_link` and
  `auth.google_unlink`, with a safe `reason` label on a refusal and no address,
  subject, token or password in the metadata.
- `AUTH_THREAT_MODEL.md`: assets, actors, deployment assumptions, the main
  threats with a mitigation and evidence, and the accepted risks for 1.x.
- Session inventory: `GET /auth/sessions` lists each active session with its
  last-seen time and client address, `POST /auth/sessions/{id}/revoke` ends one
  session owned by the account, and `POST /auth/sessions/revoke-others` ends
  the rest. The core trait is `SessionDirectory`; `SessionStore` implements it.
- `AUTH_LAYERS.md`: the extend/replace/leave decision for storage, hashing,
  sessions, tokens, mail, HTTP and authorization, with a rollback plan for
  every `replace`.
- `AUTH_TENANCY.md`: the tenancy decision record for 1.x.
- `AUTH_OIDC.md`: the Google-only decision record for 1.x, with the checks a
  generic OpenID Connect provider must add in 2.x.
- Passkey flows (AUTH-13): the non-default `passkey` feature adds `/passkeys`
  enrollment, account-known sign-in, step-up, list/rename/remove and pages on
  the core routes. Enrollment and removal require fresh authentication; TOTP
  still follows a passkey sign-in; the last sign-in factor cannot be removed;
  account deletion attempts passkey cleanup (a failure is audited as
  `auth.passkey_cleanup`). Records carry their auth scope so a shared store
  keeps two scopes apart even with the same numeric user id, and passkey starts
  are throttled. Tests cover scripted core routes, the HTML challenge form,
  facade start/reject/store swaps and a two-scope shared-store isolation test;
  the built-in pages have no WebAuthn client script, the default store is in
  memory, and no real browser WebAuthn ceremony or discoverable sign-in is
  included.
- S3 storage adapter (ST-01): `iron_storage::{S3Config, S3Service}` stores
  blobs in one S3-compatible bucket with AWS Signature Version 4, path-style or
  virtual-hosted URLs, session tokens, and PUT/GET/HEAD/DELETE object calls.
  Unit tests include the AWS GET-object SigV4 vector, and an offline HTTP stub
  covers upload/read/delete/exists. `s3_live_bucket_upload_read_and_delete` is
  an ignored test for `IRON_S3_*`; no live bucket round trip (I-25) has run.

### Changed

- `AuthConfig` has new `scope` (default `user`) and `table_prefix` (default
  empty for `user`) fields. Named scopes derive `/<scope>/auth` and `<scope>_`
  when unset; constructors using `..AuthConfig::default()` need no change.
- `AuthModules` has a new `passkeys` field (default `true`), core `AuthConfig`
  has `passkey_enabled` and `passkey_step_up_within`, and facade `AuthConfig`
  has `passkey: Option<PasskeySettings>` under the `passkey` feature. Struct
  literals without `..AuthConfig::default()` or `..AuthModules::default()` must
  add the new fields.
- The ORM scorecard marks `connection_pool` as supported (PostgreSQL and MySQL
  bounded pools), raising capability to 84.3 and total to 168.9; the unchanged
  295.7 performance result still comes from the checked-in benchmark reports.
- The conformance fixture spec is now v6. The iron and Go fixtures each pass
  50/50 shared cases with `--level all` (49/49 core), including five audit,
  flags, tenancy, webhooks and media cases.
- `AuthConfig` has a new `locale` field (default `en`), and `Email` has a new
  `html` field (default `None` when built by hand). Constructors that use
  `..AuthConfig::default()` and mailers that read `Email` need no change.
- Password hashes are rehashed on a successful sign-in when the stored Argon2id
  parameters are older than the current ones. The write is a compare-and-set on
  the verified hash, so a concurrent password reset is not overwritten; it does
  not change the session version and revokes no token.
- The auth set is now **five** migrations. `install_auth` adds
  `20261214000001 add_auth_totp_last_used_step` after the four existing ones.
- Two-factor management requires the current password on all four account
  routes; a password-less account needs a sign-in in the last five minutes.
  This stops a stolen session from enrolling its own authenticator.
- A remember sign-in or resume leaves exactly one live remember token. A resume
  deletes the cookie it was given, stores a replacement and writes the new
  value; a reused old cookie does not resume. Covered by
  `a_resume_rotates_the_remember_cookie_and_a_reused_token_fails` in
  `crates/iron-auth-core/tests/phase1_flows.rs` and
  `a_resume_rotates_the_remember_token_and_reuse_fails` in
  `crates/iron/src/auth/tests.rs`.
- `iron generate auth` and the test helpers are documented in `AUTH.md`; the
  migration count is corrected in `AUTH.md`, `AUTH_BLOG.md`, `AUTH_DEMO.md`,
  `AUTH_PORTS.md`, `AUTH_MULTI_FRAMEWORK.md`, `AUTH_CRATES.md` and `README.md`.

### Security

- A valid TOTP code can no longer sign in twice inside its clock window. The
  matched step is recorded on the `auth_totp` row before the session starts; a
  replay is answered like a wrong code and spends a challenge attempt. Two
  concurrent replays have one winner. The migration is forward-only; an
  existing row starts with `last_used_step` NULL and the first accepted code
  sets it.
- One-time token properties are now tested for reset, confirmation and magic
  links: accepted exactly once, refused after expiry, refused across purposes,
  and two concurrent consumes have one winner.
- A random mutation harness for the auth parsers ran for 300 seconds against
  the same invariants as the libFuzzer target: 96,904,185 iterations, no crash.
  The libFuzzer target itself does not build on the Windows GNU host in this
  workspace (no sanitizer runtime and no MSVC/Clang); `fuzz/README.md` records
  the blocker and the command a Linux or MSVC host should run.

### Fixed

- AUTH-01 follow-up checks: named-scope auth session stores now live in
  `HostServices`, so a generation swap keeps every named scope signed in;
  `both_scopes_stay_signed_in_across_a_generation_swap` in
  `crates/iron/tests/auth_scopes.rs` passes. The ignored Postgres test
  `scoped_auth_migrations_work_on_postgres` in
  `crates/iron/tests/auth_scopes_postgres.rs` passed against PostgreSQL 19.
- Audit hardening (commit `05c5c0c`): `Schedule::next_n` continues past the
  400-year cycle when more occurrences are requested; leader leases renew and
  validate before every hook and before saving state, with
  `Scheduler::with_lease_clock` for slow hooks; failed hooks keep the
  occurrence due for retry and `RunAll` stops at the first failure; timezone
  rule changes reseed cursors via a stored fingerprint; duplicate notification
  channels are rejected; the SaaS proof app no longer ships a fixed internal
  token; and each API proof app owns its inbox, mail, cable bus and throttle.
- Removed redundant `.into_iter()` calls flagged by clippy in `iron` SQLite
  `select_raw` and the conformance fixture SQL query path.
- `crates/iron-auth-api-fixture/tests/api.rs` expected four migrations; it now
  expects five.
- The site documentation pages were regenerated after the doc changes.

### Not in this release

- Generic OAuth/OIDC providers beyond Google are not part of 1.x;
  `AUTH_OIDC.md` records the decision and the 2.x requirements. Multi-tenant
  isolation is decided for 1.x in `AUTH_TENANCY.md`.
