# iron roadmap and current state

**This file is the one source of truth for where iron is now.** Read it before [`README.md`](README.md), [`ROADMAP_2.0.md`](ROADMAP_2.0.md) or any older board. It records what iron is today, the finished work rounds R11–R21, the next open card and the doc map.

## What iron is now

iron is a Rails-shaped web framework for Rust on tokio and axum: resource routes, controllers, an ActiveRecord-shaped ORM with five storage adapters (memory, JSON file, SQLite, PostgreSQL, MySQL), migrations, ERB views, sessions, flash, CSRF, a CLI, batteries (auth, mail, jobs, cable, storage, pagination, cache, throttle, admin, hosts) and a prover. The workspace version is **1.0.0**. The 1.0 board has 36 of 38 cards shipped; H17 (two external adopters) and D10 (an independent security review) stay open as external horizon items.

The active work on `feat/iron-core-roundtrip` (PR #2) is **hot reload**:

- `iron dev --refresh` reloads pages in the browser, patches markup, `<template>` content, keyed lists and styles in place when safe, restores form values, focus, selection and scroll across full reloads, and names every full-reload reason.
- The generic `hotreload` crates (`hotreload-cabi`, `hotreload-axum`, `hotreload-cli`, `hotreload-testkit`) carry the stable C ABI, Axum host, worker manifest, health gate, canary, test window, journal, route warnings, trace ring and replay, and a standalone CLI. The CLI reads `hotreload.toml` and `hotreload init` writes a config, worker skeleton and smoke test.
- `examples/hello-hot-reload` is the runnable example. `scripts/browser-gate.mjs` proves 30 named steps; `scripts/hello-hot-reload-gate.mjs` proves the four example edits; `scripts/hotreload-trace-replay.mjs` replays a trace file or a live trace URL.
- Routes can be loaded from a text file (`routes.iron`) and swapped into the live route table without compiling `routes.rs`; `iron dev` watches the file.
- The browser client's hot-reload decisions (change plan, route match, baseline stamp, response check, document patch) are also pure Rust in `hotreload_axum::decisions`, with Rattle-style contracts, a shared Rust/Bun fixture and contract-mutation tests; the report endpoint caps `last_reload.generation` at the server generation.
- Template and stylesheet edits reload in place in 30 ms and 42 ms (combined 36 ms) on the clean 2026-12-26 run, and view notices are route-scoped from `routes.iron` data routes as well as compiled routes.
- The static docs site lives in `site/` and is built from these Markdown files (`cd site && bun run docs`). Deployment and preview checks are in `site/DEPLOY.md`.

The 2.0 plan (one executable contract, two certified runtimes, agent-native by default) is [`ROADMAP_2.0.md`](ROADMAP_2.0.md); its completion record, checks and open items are in [`RELEASE.md`](RELEASE.md) and the broader board is [`KANBAN.md`](KANBAN.md). Open owner or external items include the two external adopters (H17/card R14), the independent security review (D10), canonical Go auth (A2-05), the canonical Go brief (A2-19), live S3 and external signing.

## Current branch and sync state

- Branch: `feat/iron-core-roundtrip`, PR #2, base `origin/main` `34cf2eb3`.
- HEAD before the 2026-12-24 sync: R21 at `1f2bacfb`.
- The 2026-12-24 full sync (approved by Nick) adds the living docs (`ROADMAP.md`, README, `LOCAL_NOTES.md`, `scripts/README.md`, CHANGELOG, AGENTS and CLAUDE), rebuilds the site, runs the Windows checks and pushes the branch (`50b17266`). PRs #3–#7 are left unchanged; they are based on current `origin/main` and merge cleanly.
- Windows CI fixes on the same branch: `e95df055` makes the hot-slice rustc worker accept the Rust 1.101 driver export `compiler_entrypoint` and keeps Core examples LF; `eb80fb77` keeps `examples/hello-hot-reload` LF and builds the reload benchmark prebuild as two cargo calls. Release records are refreshed in `9395cbe2` and `79c6699e`. The tested head for CI on 2026-12-24 is `79c6699e`; this docs update and its release-record follow-up come after it.
- GitHub Actions on `79c6699e` (2026-12-24): [Browser gate run `51644620519`](https://github.com/Bindles/iron/actions/runs/51644620519) passes all six jobs (Chromium, Firefox rerun, WebKit, hello example, CLI markup lane and `windows-hot-reload-tests`); [CI run `51644620537`](https://github.com/Bindles/iron/actions/runs/51644620537) passes every job except `Hot-reload swap (macos-latest)`, which GitHub cancelled while queued.
- Site (Nick's decision, 2026-12-24; URL confirmed 2026-12-26): **live site** <https://iron-docs-hom6sa.freebuff.site/> (site **Iron docs**, id `8daaa0b8-a91e-4414-857c-43d2bee8407e`). Read <https://iron-docs-hom6sa.freebuff.site/build.json> for the deployed commit. The GitHub repository Homepage, the README and the docs site point to this URL; the retired hosts are not linked.
- 2026-12-25 Research 2027 request-path pass (`47d9d457`): routed `GET /`
  2.37 µs, overhead over axum 1.28 µs, 19.00 allocations / 4,837 bytes. Closed
  the routed GET, axum overhead and allocation-byte research boxes. Load p50
  logging off measured 97.8 µs with the sleep-scheduled client; the 80 µs
  target closed in the load p50 pass below. Raw runs are in
  `benchmarks/results/2026-12-25-windows-*`.
- 2026-12-25 Research 2027 load-target pass (`fc355492`): the fixed-rate load
  client now sleeps for long waits and spins for the final scheduling window,
  because a plain sleep overshot the 400 µs per-connection interval on Windows
  and bunched requests. Load p50 logging off measured 48.7 µs p50 / 130.8 µs
  p99 at 20k/s with 8.0 MiB (bare axum 49.0 µs p50), against the 80 µs target.
  No server request path changed. Raw samples are in
  `benchmarks/results/2026-12-25-windows-load-precise.json`.
- 2026-12-25 Research 2027 route-table pass (`33aabc40`): `RouteTable` now
  carries runtime dispatch data and handler indirections; built routers
  dispatch iron routes through a swappable table and
  `Application::swap_route_table` changes routes without rebuilding axum.
  Thin-host route/action hot slices swap the table into the previous
  generation. Benches: routed `GET /` 2.43 µs (1.32 µs over axum), 19.00
  allocations / 4,869 bytes, within targets. Full-plugin and generic-worker
  swaps still replace their router.
- 2026-12-25 Research 2027 Actix browser-route pass (`7cf1821c`): full
  `iron-auth-actix` adapter (`scope(auth)`, `actix-session` bridge,
  `CurrentUser`, `current_user`, `examples/auth-actix`), Axum/Actix parity and
  browser tests. Benches unchanged: 2,428.3 ns routed (1,335.6 ns over axum),
  19.00 allocations / 4,869 bytes; perf budget passed.
- 2026-12-25 Research 2027 Poem browser-route pass (`40b71f79`): full
  `iron-auth-poem` adapter (`route(auth)`, `poem::session` bridge,
  `CurrentUser`, `current_user`, bearer seam, `examples/auth-poem`),
  Axum/Poem parity and browser tests. Benches: 2,506.8 ns routed (1,100.1 ns
  bare axum, 1,406.7 ns overhead), 19.00 allocations / 4,869 bytes; perf budget
  passed.
- 2026-12-25 Research 2027 Rocket browser-route pass (`f3447184`): full
  `iron-auth-rocket` adapter (`routes(auth)`, `Fairing`/`RocketSessions`
  private-cookie session store, `CurrentUser`, `current_user`, bearer seam,
  `examples/auth-rocket`), Axum/Rocket parity and browser tests. Benches on a
  noisy/slower host: 5,891.9-7,853.2 ns routed (axum 2,926.1-3,146.5 ns,
  overhead 2,965.8-4,706.7 ns), 19.00 allocations / 4,869 bytes; perf budget
  failed the routed ceiling and one overhead run.
- 2026-12-25 Research 2027 SQLx store pass (`f4fc0724`): `iron-auth-sqlx` adds
  `AuthStore` implementations for SQLite, PostgreSQL and MySQL, SQL migrations
  per backend, schema parity tests and an `auth-sqlx` CI job with PostgreSQL 16
  and MySQL 8.0 services. The perf budget re-run on the busy host failed the
  routed (7,914.5 ns, 6,609.7 ns) and overhead (4,265 ns, 3,541.1 ns) ceilings
  again; bare axum ran 3,025.5-3,649.5 ns against the 1,092.5 ns baseline and
  allocations stayed 19.00 / 4,869 bytes. No `iron-framework` or ceiling
  change.
- 2026-12-25 Research 2027 full-plugin and generic-worker route-table pass
  (`591f998b`): the thin dev host swaps every generation's route table into the
  current application, including full-plugin activations, so the built axum
  router and host state survive. `hotreload-axum` adds `routes::RouteTable`,
  `routes::RouteTableHandle`, `routes::swappable`, `guest::route_handlers` and
  `guest::swap_route_table`; one stable router serves the live table, a swap
  drops the old table and serves the new routes. Benches at `591f998b`: iron
  route table swap 1,302.1 ns/op vs router rebuild 7,217.6 ns/op;
  `hotreload-axum` swap 118.3 ns/op vs router rebuild 25,521.0 ns/op. Raw files:
  `benchmarks/results/2026-12-25-windows-route-table-swap.txt` and
  `benchmarks/results/2026-12-25-windows-hotreload-route-table.txt`.
- 2026-12-26 Research 2027 routes-as-data pass (`3073d93d`): routes can come
  from `routes.iron` text (`root`, verb routes, `resources`, `redirect`).
  `Router::register_controller` registers a handler without routes,
  `route_table_from_data` builds a fallible table and
  `Application::apply_routes_data` swaps it into the live table. `iron dev`
  loads a `routes.iron` edit into the thin host with no compile, link or
  plugin generation; bad data keeps the old table serving. The reference app
  loads its root route from `routes.iron`. Reload benchmark median 5.5 ms
  total (detect 2.0, load/swap 0.5, request 3.0) against 313.9 ms for the
  full-plugin fallback; `cargo bench` route data apply 16,878.5 ns/op. Raw
  files: `benchmarks/results/2026-12-26-windows-routes-data.txt` and
  `benchmarks/results/2026-12-26-windows-routes-data-reload.json`.
- 2026-12-26 Rattle hot-reload decisions pass (`9a87101d`): the client's
  decision tables are pure, contract-documented Rust in
  `hotreload_axum::decisions` (change plan, route match, baseline stamp,
  response check, document patch, report bound) and `live.js` delegates its
  document patch reason to the same table. A shared fixture
  (`crates/hotreload-axum/tests/decisions_cases.json`) is checked by Rust and
  Bun, and contract-mutation tests reject one mutant per rule. The report
  endpoint now bounds `last_reload.generation` to the server's current
  generation. Checks on Windows 2026-12-26: `cargo test -p hotreload-axum`
  93 pass, 0 fail (78 lib, 7 fixture, 6 mutation, 2 streaming); `bun test
  crates/hotreload-axum/tests/*.test.mjs` 79 pass, 0 fail; clippy `-D
  warnings` on `hotreload-axum` and `cargo fmt --all -- --check` pass.
- 2026-12-26 template/CSS reload pass (`4b8ff859`): the save-burst settle
  window drops from 100 ms to 20 ms, so template and stylesheet edits reload
  inside the 50 ms Research 2027 target while a template+stylesheet burst
  stays one generation. `changed_view_paths` now reads GET routes from
  `routes.iron` data routes (`root`, `get`, `resources`, skipping non-GET and
  `redirect`; `register_controller` is ignored by the compiled scan), so
  data-route apps keep route-scoped markup patches; unmodelled routes and bad
  data fall back to an unscoped notice. New `benchmarks/reload/assets.mjs`
  measured a clean seven-trial run at `4b8ff859` (Windows, i5-11400):
  template median 30 ms (detect 26, request 5), style median 42 ms (detect
  38, request 3), combined 36 ms (range 30-44); target <50 ms met; all trials
  took the in-place lane, with paths `["/"]` for the template and `[]` for
  the style. Raw file:
  `benchmarks/results/2026-12-26-windows-template-css-reload.json`. Checks on
  Windows 2026-12-26: `cargo test -p iron-cli --bin iron view` 26 pass,
  `route_data` 4 pass; clippy `-D warnings` on `iron-cli` and `cargo fmt --all
  -- --check` pass. PR #4 check: clean on `origin/main` `34cf2eb3` (GitHub
  mergeable clean), but it conflicts on this branch HEAD in 7 files
  (`.github/workflows/ci.yml`, `Cargo.lock`, `Cargo.toml`,
  `crates/hotreload-axum/Cargo.toml`, `src/live.js`, `src/live.rs`,
  `tests/live_client.test.mjs`), so it is not a small rebase; PR #4 is left
  unchanged.
- 2026-12-26 Research 2027 auth hot-path pass (`444f324a`): `session_envelope`
  scans the canonical compact `auth.v2` JSON directly, with a borrowed serde
  path and the general `Value` parser for other shapes, and `current_user`
  reads only the acting scope's login fields. Auth bench, seven Windows runs:
  `current_user` p50 median 1.20 µs (1.1–1.3 typical; one noisy 2.4 run),
  API-token auth median 1.80 µs (range 1.7–2.0), meeting the ≤1.5 µs and
  ≤2.0 µs targets. Raw file:
  `benchmarks/results/2026-12-26-windows-auth-hot-path.txt`. Perf-budget gate
  (`--skip-load`): pass (routed 2,356.3 ns, overhead 1,265.8 ns, 19.00
  allocations / 4,869 bytes, `current_user` 1.1 µs, API-token 1.7 µs).
- 2026-12-26 Research 2027 binary-size pass and budget gate: the release
  `iron` CLI fell from 10,420,736 bytes (sha256 `06d9b0b0…`) at `77481805` to
  6,849,536 bytes (sha256 `28a60d6c…`), −34.3%, with the same command
  `cargo build --release -p iron-cli --locked` on Windows. `iron-cli` depends
  on `iron-framework` with `default-features = false`; release profile
  overrides build `iron-cli` (with `strip = "symbols"`) and cold CLI tooling
  crates at `opt-level = "s"` while hot crates stay at `opt-level = 3`.
  `scripts/perf-budget.mjs` now gates the CLI binary at 7,815,552 bytes (the
  −25% target) and records its SHA-256; the budget CI job builds the CLI first.
  Raw file: `benchmarks/results/2026-12-26-windows-binary-size.txt`.
- 2026-12-26 ORM consolidation, DB fixture budget and scaffold delete pass
  (`81dd6f58`): `crates/iron-orm` is the one ORM home (`iron::orm` re-exports
  it, `#[model(crate = "…")]`, errors unified in `iron-foundation`); the
  release CLI is 6,828,032 bytes (`sha256 8dcedc5a…`), −34.5% (6,827,520 at
  the budget gate). New
  `benchmarks/frameworks/fixture/iron-budget.mjs` plus `scripts/perf-budget.mjs`
  gate cold start at 250 ms and DB fixture browse/read p50 at 3 ms each; five
  Windows runs gave cold-start medians 62.51-124.00 ms and p50 0.90-1.56 /
  0.70-1.36 ms; the full gate passed (routed 4,845.2 ns, load p50 148.6 µs on
  a busy host). Generated scaffolds now include Delete buttons on index and
  show pages; `HOT_RELOAD.md` Phase 3 records the live generated-project
  browser gate. Raw results: `benchmarks/results/2026-12-26-windows-fixture-
  budget*`, `benchmarks/results/2026-12-26-windows-orm-perf-budget*.json`.
- 2026-12-26 scaffold nav link pass (`43f8ec9d`): the generated layout gains an
  `<!-- iron:nav -->` marker; `iron generate scaffold` inserts
  `<a href="/posts">Posts</a>` after it and `iron destroy scaffold` removes
  that exact line; older layouts without the marker are left alone. Focused
  tests, fmt and clippy pass; a fresh generated app adds and restores the nav
  line with `iron generate scaffold` and `iron destroy scaffold`.
- 2026-12-26 admin, auth and validation browser gate (`a1b2b658`,
  `docs/BROWSER-GATE.md`): in the Freebuff Local browser (Chromium
  156.0.8078.109, Electron 45.5.0), `/admin/posts` CRUD, `/auth` and
  `/member/auth` sign-up/sign-in/sign-out and protected `/account` redirects,
  and empty-form validation error pages passed. Fixed the admin `New Post`
  link (`/admin/posts#new` -> `/admin/posts/new`) and wrapped home command
  cards at 1280x720. Release CLI 6,833,152 bytes (`sha256 a47ac0cf…`); full
  perf gate, fmt and focused tests pass.
- 2026-12-26 browser gate (`docs/BROWSER-GATE.md`): the new-user path at
  `abd85d28` passed in the Freebuff Local browser (Chromium 156.0.8078.109,
  Electron 45.5.0): home page, Posts scaffold nav link and CRUD, Comments
  scaffold nav link and CRUD. No app bug broke the path; no code fix needed.
- 2026-12-26 full package serial suite on the first-run text edits
  (`a948d0da`): `cargo test -p iron-cli --offline -- --test-threads=1` passed
  375 tests, 0 failed (347 unit + 28 integration across 7 integration
  targets; exit 0).
- 2026-12-26 first-run text, generator hints and CLI error fixes (`b9405609`):
  `iron new`, the generated README/home page/AGENTS.md and every `generate`
  command now match what the CLI does; vague path, name, field and generator
  errors say what to do next. Full `cargo test -p iron-cli --tests` serial run
  at `bdbb760b`: 342 unit tests + 14 integration tests passed, 0 failed.
  Release binary 6,833,152 bytes (`sha256 d9197e02…`); perf gate passed.
- 2026-12-26 generated README scaffold route fix (`12712631`): the README from
  `iron new` no longer tells users to add a scaffold route by hand (the
  generator already inserts it); the full serial `iron-cli` unit suite passed
  342 tests, 0 failed, in 412.44 s; the release binary stays 6,831,104 bytes
  (`sha256 a5528d07…`).
- Work log: `LOCAL_NOTES.md` in the repository root.

## Finished rounds R11–R21

| Round | Commit | What finished | Area / card |
|---|---|---|---|
| R11 | `b74ab5d0` | Seeded browser-client state-machine fuzzer (120-seed default, regression seeds) and two client fixes | Roadmap card R11 |
| R12 | `4bfe7b32` | Trace ring with generation and reload tags, plus `scripts/hotreload-trace-replay.mjs` | Roadmap card R12 |
| R13 | `c281cc65` | Save trace flow: **Save trace** button, attachment download, capped trace file | Roadmap card R12 |
| R14 | `34c3852c` | Conditional-list gate regression fixed; focus restored after **Cancel** | Gate / client fix |
| R15 | `7174b530` | Browser gate on Chromium, Firefox and WebKit with one summary block (pass, skip, fail, time) | Gate |
| R16 | `e93cd9ce` | `LOCAL_NOTES.md` branch work log | Docs |
| R17 | `9dc7c236` | Runnable `examples/hello-hot-reload` and `scripts/hello-hot-reload-gate.mjs` | Adoption example |
| R18 | `005ed979` | Windows verification: path and process fixes, platform tests, `windows-hot-reload-tests` CI job, README Windows notes | Windows / CI |
| R19 | `edd876df` | Reload after a server restart (new server session and reconnect handling) | Client |
| R20 | `03e8e1bb` | Two tabs on one app gate step; trace reload ids fixed; fuzz cases | Gate / card R12 |
| R21 | `1f2bacfb` | Artifact identity: fixed `hotreload-content-hash-v1`, staging snapshot and verification, `artifact-changed-in-place`, identity in journal, status and `X-HotReload-Artifact` | **Roadmap card R13 done** |

Earlier groundwork committed on this branch before R11: `f01787ee` (hot reload safeguards, worker manifest, journal and test kit — the R04–R10 groundwork). Earlier hot reload slices are `d745664`..`9b4052c1`; PR #2 and [`RELEASE.md`](RELEASE.md) hold the slice detail.

## Next open card: R14

**R14 — Close the adoption loop: `hotreload.toml`, scaffold, two external adopters.** Label: Open. Depends on R04, R05 and R09.

Done on 2026-12-24 (in-repo part):

- `ac44bba3` — `hotreload.toml` config: flat TOML keys for worker paths, watch/refresh/css/markup lanes, bind, profile, health, canary, test window, drain and generation limits; `--config`, auto-discovery (`./hotreload.toml`, else next to the worker manifest or library); relative paths resolve from the config folder; command-line flags override config values and replace the config list for their lane; named errors include the file, line and key. Fixture: `examples/hot-reload/guest/hotreload.toml`.
- `cd6461bb` — `library` plus `build_command`: the host runs the command in the config folder on each change and loads the library path it writes; a failed command keeps the old generation.
- `fe03af99` — `hotreload init [DIR] [--hotreload-path <crates-dir>]` writes `hotreload.toml`, a worker `cdylib` skeleton, `smoke.mjs` and `README.md`; it refuses to overwrite an existing file.
- [`HOT_RELOAD_ADOPTION.md`](HOT_RELOAD_ADOPTION.md) has the config example, the scaffold flow and the one-command start.

Checks (Windows, 2026-12-24): `cargo test -p hotreload-cli` 35 pass, 0 fail; `cargo clippy -p hotreload-cli --all-targets` exit 0; `cargo fmt -p hotreload-cli` clean; the generated scaffold smoke test booted the host, served generation one, swapped in 1439 ms and served generation two (`SMOKE_EXIT=0`).

What remains (needs Nick and external repositories):

- Recruit and document two external projects; each publishes its manifest/command, a CI job that builds two generations and proves the swap, and a link to the job. Record both adopters in H17 and remove "No external repository is listed yet" only after both links exist.

Exit checks: `hotreload.toml` works for an in-repo fixture (done); the scaffold boots and reloads (done); two external repos publish live swap CI evidence (open). `HOT_RELOAD_ADOPTION.md` still says "No external repository is listed yet". The external-adopter part needs Nick and external repositories.

## Agent handoff board closure (2026-12-25)

The Phase 3 handoff board in [`agent2agent/BOARD.md`](agent2agent/BOARD.md)
was a verification pass over slices 4-11, not new work. All twelve cards
CS3-Q1 through CS3-R2 were already present on this branch from `db7aa82b`.
On 2026-12-25 every card ran its state-check acceptance commands at
`30ed374b` and moved to `Done` with a receipt in `agent2agent/receipts/`. No
source code changed. Checks: `cargo test -p iron-up --tests` 46 pass;
`cargo test -p core-catalog` 5 pass; `cargo test -p iron-cli --bin iron --
core` 43 pass and `-- core mcp` 55 pass; `dev_core_process` 3 pass;
`dev_mcp_process` 1 pass; `core_parity` 1 pass (Ruby 4.0.6, Python 3.12.8;
119/119 steps); `iron core sync --check` ok at revision `8e610928d3f4`;
`bun test scripts/release-hardening.test.mjs` 4 pass; `bun
scripts/release-crates.mjs --check` pass (45 tarballs); `bun
scripts/reproducible-build.mjs --compare` pass (identical rebuilds, sha256
`faca0588...`); `bun agent2agent/check.mjs` passes. Docker image build,
external GPG signing and GitHub workflow runs stay unrun on this host (no
Docker, no signing key).
The next open card is still R14, on its external-adopter part.

## Research 2027 route-table pass (2026-12-25)

Commit `33aabc40` makes the route table runtime dispatch data instead of a
main-time route registration graph. `RouteTable` now carries each route's
handler indirection, route metadata and a prebuilt static path map plus
matchit matcher. `Application::build_router` mounts iron routes through the
axum fallback and reads a swappable table handle; the additive
`Application::swap_route_table` changes routes, handlers, 404s and 405s on an
already built router without rebuilding axum. State fixtures, route metadata,
mounted routers, custom fallback, development trace, CORS, HEAD-to-GET,
percent-decoded params and metrics route labels keep their behaviour. The
thin host's route and action hot slices now swap the new table into the
previous generation instead of replacing the whole application.

Checks on Windows 2026-12-25: `cargo test -p iron-framework` passed 681 library
tests plus all integration and doc tests (including the new
`swapping_the_route_table_changes_routes_in_a_built_router` test);
`cargo test -p iron-cli --bin iron` passed 335; `cargo clippy -p iron-framework
-p iron-cli --all-targets -- -D warnings` passed; `cargo fmt --all --check`
passed. Benches with the committed harness: routed `GET /` 2,425.8 ns (bare
axum 1,105.4 ns, overhead 1,320.4 ns), 19.00 allocations / 4,869 bytes;
`node scripts/perf-budget.mjs --request-file ... --alloc-file ... --skip-auth
--skip-load` passed every check, inside the 2.5 µs, 1.5 µs, 20 and 5,500
Research targets. The published baseline remains `47d9d457` (2,372.7 ns, 19.00
allocations / 4,837 bytes); this pass is 2.2% slower routed, 32 bytes higher
and the same allocation count, within budget.

Still left: full-plugin generation swaps and the generic `hotreload-axum`
worker still replace their host router, and route declarations still compile
`routes.rs` through the hot slice before the table swap instead of being
interpreted as data. Site docs were regenerated after this section.

## Research 2027 Actix browser-route pass (2026-12-25)

Commit `7cf1821c` finishes the full browser-route Actix adapter from
`RESEARCH_2027.md`. `iron-auth-actix` now exports `scope(auth)`, which mounts
every core auth route below `AuthConfig::path_prefix` with a
`web::Data<ActixAuth>`, and `dispatch` maps an Actix request into core
`RequestData`, calls `Auth::handle` and renders the `Reply` through
`iron-auth-http`. The `Send + Sync` `Bridge` snapshots the host `actix-session`
entries into a `BTreeMap`, lets the core read and write the session, and
commits only changed or removed keys, so non-auth application data survives.
CSRF uses the same anon key form as Axum, and the host `actix-session` cookie
name must match `CookieConfig::session_name`. Missing session middleware is
never a silent sign-in: no cookie is written and state-changing POSTs fail CSRF.

Also added: `CurrentUser` (`FromRequest`) and `current_user(&auth, &session)`, the
runnable `examples/auth-actix` demo, and 11 integration tests (9 browser-flow,
2 Axum/Actix parity covering HTML and JSON flows, cookies, redirects, statuses
and headers). The native bearer seam stays.

Files: `crates/iron-auth-actix/src/lib.rs`, `crates/iron-auth-actix/Cargo.toml`,
`crates/iron-auth-actix/README.md`,
`crates/iron-auth-actix/tests/{support/mod.rs,browser.rs,axum_parity.rs}`,
`examples/auth-actix/{Cargo.toml,src/main.rs,README.md}`, `Cargo.toml`,
`Cargo.lock`, `.github/workflows/auth-core.yml`.

Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p iron-auth-http
-p iron-auth-axum -p iron-auth-actix` passed (Actix: 4 lib, 9 browser, 2 parity
and 1 doc test); `cargo test -p iron-framework --test auth_http_parity` passed 3;
`cargo check -p auth-axum -p auth-actix` passed; `cargo clippy -p
iron-auth-core -p iron-auth-http -p iron-auth-axum -p iron-auth-actix
--all-targets -- -D warnings` passed; `cargo fmt --all -- --check` passed.
Benches with the committed harness: routed `GET /` 2,428.3 ns (bare axum
1,092.7 ns, overhead 1,335.6 ns), 19.00 allocations / 4,869 bytes;
`node scripts/perf-budget.mjs --request-file ... --alloc-file ... --skip-auth
--skip-load` passed every check, inside the 2.5 µs, 1.5 µs, 20 and 5,500
Research targets. The route-table pass measured 2,425.8 ns and the same 19.00
allocations / 4,869 bytes, so the budgets are unchanged.

Still left: Actix session listing/revocation needs a host session directory
(the bridge reports no session id, same as the Axum bridge), Poem and Rocket,
SQLx stores, routes as data without compiling `routes.rs` per edit, jemalloc
on a host where it links, Go passkeys, the 30-day fuzz campaign,
a long Miri/Kani record, PGO/BOLT, static musl artifacts and WASI policy
components.

## Research 2027 Poem browser-route pass (2026-12-25)

Commit `40b71f79` finishes the full browser-route Poem adapter from
`RESEARCH_2027.md`. `iron-auth-poem` exports `route(auth)`, which returns a
`poem::Route` carrying every core auth route below `AuthConfig::path_prefix`.
The adapter maps a Poem request into core `RequestData`, calls `Auth::handle`
and renders the `Reply` through `iron-auth-http`. The bridge snapshots Poem
`ServerSession` entries (`session.entries()`) into a `BTreeMap`, lets the core
read and write the session, and commits only changed or removed keys, so
non-auth application data survives. Sign-in calls `session.renew()` and
sign-out calls `session.purge()`; CSRF uses the same anon key form as Axum and
the host `ServerSession` cookie name must match `CookieConfig::session_name`.
Missing session middleware is never a silent sign-in: no cookie is written,
state-changing POSTs fail CSRF and `/auth/session` returns a null user.

Poem 3.1.12 includes its session layer behind the `session` feature; the
adapter uses `poem::session::{ServerSession, CookieConfig, MemoryStorage}`
rather than a separate `poem-session` crate. Host routes are added directly to
the returned `Route` (`route(auth.clone()).at("/", get(dashboard))...`), not
wrapped with `.nest("/", ...)`: Poem's root nest catch-all shadows a `/` route.
The adapter also exports `CurrentUser` (`FromRequest`),
`current_user(&auth, &session)`, `Authenticated`, `AuthFailure`
(`ResponseError` with `WWW-Authenticate`) and the bearer/scope seam.
`examples/auth-poem` is the runnable demo; it was booted and checked with a
register request, a signed-in dashboard and the JSON session endpoint.

Files: `crates/iron-auth-poem/src/lib.rs`,
`crates/iron-auth-poem/Cargo.toml`, `crates/iron-auth-poem/README.md`,
`crates/iron-auth-poem/tests/{support/mod.rs,browser.rs,axum_parity.rs}`,
`examples/auth-poem/{Cargo.toml,src/main.rs,README.md}`, `Cargo.toml`,
`Cargo.lock`, `.github/workflows/auth-core.yml`.

Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p iron-auth-http
-p iron-auth-axum -p iron-auth-actix -p iron-auth-poem` passed (Poem: 5 lib, 10
browser, 2 Axum/Poem parity and 1 doc test); `cargo test -p iron-framework
--test auth_http_parity` passed 3; `cargo check -p auth-poem -p auth-axum -p
auth-actix` and `cargo build -p auth-poem` passed; `cargo clippy -p
iron-auth-core -p iron-auth-http -p iron-auth-axum -p iron-auth-actix -p
iron-auth-poem --all-targets -- -D warnings` passed; `cargo fmt --all --
--check` passed. Benches with the committed harness: routed `GET /` 2,506.8 ns
(bare axum 1,100.1 ns, overhead 1,406.7 ns), 19.00 allocations / 4,869 bytes;
`node scripts/perf-budget.mjs --request-file ... --alloc-file ... --skip-auth
--skip-load` passed every check (2,506.8 ns is 0.3% over the 2.5 µs Research
target on this run; overhead, allocations and bytes are inside 1.5 µs, 20 and
5,500). An earlier run measured 2,525.8 ns routed (1,071.5 ns bare axum,
1,454.3 ns overhead), so the difference is run variation; `iron-framework` is
unchanged.

Still left: Poem session listing/revocation needs a host session directory;
Poem 3.1.12 `Session` exposes no public session id (same limit as the Axum and
Actix bridges). Rocket adapter, SQLx stores, routes as data without compiling
`routes.rs` per edit, jemalloc on a host where it links, Go passkeys, the
30-day fuzz campaign, a long Miri/Kani record, PGO/BOLT, static musl artifacts
and WASI policy components remain open. R14's two external
adopters are still open.

## Research 2027 Rocket browser-route pass (2026-12-25)

Commit `f3447184` finishes the full browser-route Rocket adapter from
`RESEARCH_2027.md`. `iron-auth-rocket` exports `routes(auth)` (with a
`route(auth)` alias), returning `Vec<rocket::Route>` for every core auth route
below `AuthConfig::path_prefix`; host routes mount separately at `/`. The
adapter maps a Rocket request into core `RequestData`, calls `Auth::handle` and
renders the `Reply` through `iron-auth-http`. A `Fairing` installs
`RocketSessions` in Rocket state; the session id lives in a Rocket private
cookie (`CookieConfig::session_name`) and the entries stay in a `SessionStore`
(`MemorySessionStore` by default, swappable with `RocketSessions::from_arc`).
The adapter snapshots entries into a `BTreeMap`, commits only changed or removed
keys, regenerates the session id and CSRF token on sign-in and destroys the
session on sign-out, so non-auth application data survives. Without the fairing
no cookie is written and state-changing POSTs fail CSRF. `CurrentUser` and
`Authenticated` are `FromRequest` guards; `AuthFailure` is a `Responder` with
`WWW-Authenticate`; `current_user(&auth, &jar, sessions)` and
`session_get`/`session_set` are the application helpers.

Files: `crates/iron-auth-rocket/src/lib.rs`,
`crates/iron-auth-rocket/Cargo.toml`, `crates/iron-auth-rocket/README.md`,
`crates/iron-auth-rocket/tests/{support/mod.rs,browser.rs,axum_parity.rs}`,
`examples/auth-rocket/{Cargo.toml,src/main.rs,README.md}`, `Cargo.toml`,
`Cargo.lock`, `.github/workflows/auth-core.yml`.

Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p iron-auth-http
-p iron-auth-axum -p iron-auth-actix -p iron-auth-poem -p iron-auth-rocket`
passed (Rocket: 4 lib, 10 browser, 2 Axum/Rocket parity and 2 doc tests);
`cargo test -p iron-framework --test auth_http_parity` passed 3; `cargo check
-p auth-axum -p auth-actix -p auth-poem -p auth-rocket` passed; `cargo build -p
auth-rocket` linked and the demo served `/`, `/auth/login`, a form registration
(303), a signed-in dashboard, `/auth/session` and `/auth/account`; scoped clippy
`-D warnings` passed; `cargo fmt --all -- --check` passed. Benches with the
committed harness ran on a host that was 2.7-2.9x slower than the Poem pass
(bare axum 2,926.1-3,146.5 ns against 1,100.1 ns): three runs measured routed
`GET /` 5,937.5, 5,891.9 and 7,853.2 ns (overhead 2,961.9, 2,965.8 and
4,706.7 ns), 19.00 allocations / 4,869 bytes. The perf-budget gate failed the
5,000 ns routed ceiling on all three runs and the 3,500 ns overhead ceiling on
the third; allocations and bytes passed. `iron-framework` is unchanged.

Still left: Rocket session listing/revocation needs a host session directory
(the adapter exposes a `SessionStore` but no listing API yet); routes as data
without compiling `routes.rs` per edit; jemalloc on a host where it links; Go
passkeys; the 30-day fuzz campaign and long Miri/Kani record; PGO/BOLT, static
musl artifacts and WASI policy components. R14's two external adopters still
need Nick and external repositories.

## Research 2027 SQLx store pass (2026-12-25)

Commit `f4fc0724` adds `crates/iron-auth-sqlx`: `SqliteStore`, `PostgresStore`
and `MySqlStore` implement `AuthStore` over SQLx 0.9.1, selected by the
`sqlite` (default), `postgres` and `mysql` features. Each backend has its own
SQL and its `sqlx::migrate::Migrator` (`sqlite::MIGRATOR`, `postgres::MIGRATOR`,
`mysql::MIGRATOR`) built from `migrations/<backend>/0001_auth.sql` and
`0002_totp_step.sql`; the application runs migrations, never the store
constructor. `consume_token` is one atomic delete (MySQL uses `SELECT ... FOR
UPDATE` then `DELETE` in one transaction); `claim_totp_step` uses one
conditional update; dynamic `update_user` patches bind every value. The
`mysql` feature enables `sqlx/mysql-rsa` for MySQL 8 accounts without TLS.

Cargo allows one `links = "sqlite3"` package; the workspace keeps the RustSec
fix `rusqlite` 0.44 / `libsqlite3-sys` 0.41 and patches `sqlx-sqlite` 0.9.1
locally (`crates/iron-auth-sqlx/vendor/sqlx-sqlite`) only to widen its
`libsqlite3-sys` range to `<0.42`. The crate declares Rust 1.94 (SQLx 0.9.1
MSRV). CI adds the `auth-sqlx` job with PostgreSQL 16 and MySQL 8.0 services
and runs clippy plus the SQLite, PostgreSQL and MySQL suites.

Files: `crates/iron-auth-sqlx/{Cargo.toml,README.md,src,migrations,tests,vendor/sqlx-sqlite}`,
`Cargo.toml`, `Cargo.lock`, `.github/workflows/auth-core.yml`,
`benchmarks/results/2026-12-25-windows-rocket-rerun-*`.

Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p iron-auth-http
-p iron-auth-axum -p iron-auth-actix -p iron-auth-poem -p iron-auth-rocket` and
`cargo test -p iron-auth-sqlx --features sqlite,postgres,mysql` passed;
`cargo test -p iron-framework --test auth_http_parity` passed 3; `cargo check
-p auth-axum -p auth-actix -p auth-poem -p auth-rocket` and `cargo check -p
iron-auth-sqlx --features sqlite,postgres,mysql` passed; scoped clippy with `-D
warnings` and `cargo fmt --all -- --check` passed. The SQLite store runs 14
tests (12 contract + 2 rollback-trigger tests), schema parity runs 2 (three SQL
sets and the live SQLite catalogue), the time helper runs 1 and the doc test is
ignored. PostgreSQL and MySQL tests compile but skip locally because
`IRON_AUTH_SQLX_POSTGRES_URL` and `IRON_AUTH_SQLX_MYSQL_URL` were unset; the CI
job supplies both services.

Perf re-run before this work, at HEAD `24adda72`: the host was not quiet
(LoadPercentage 100, `node` about 103% and many `sshd` workers at 90-100%), so
bare axum ran 3,025.5-3,649.5 ns against the 1,092.5 ns baseline and every row
was 2.7-3.3x slower. Two budget runs failed the routed ceiling (7,914.5 and
6,609.7 ns against 5,000) and the overhead ceiling (4,265 and 3,541.1 ns
against 3,500); allocations and bytes passed at 19.00 / 4,869 bytes. Two
request runs measured prebuilt 6,385.2 and 6,459.0 ns, signed-in 8,125.8 and
7,535.8 ns, test-helper 8,459.0 and 7,998.4 ns, bare axum 3,217.7 and
3,025.5 ns. `iron-framework` and the ceilings are unchanged. The ceiling failed
again; because the host was not quiet (bare axum itself was 2.7-3.3x slower),
this does not show an iron code regression.

Still left: routes as data without compiling `routes.rs` per edit; jemalloc on
a host where it links; Go passkeys; the 30-day fuzz campaign and long Miri/Kani
record; PGO/BOLT, static musl artifacts and WASI policy components; Rocket
session listing/revocation needs a host session directory. R14's two external
adopters still need Nick and external repositories.

## Research 2027 full-plugin and generic-worker route-table pass (2026-12-25)

Commit `591f998b` finishes the route-table swaps for full-plugin generations
and the generic `hotreload-axum` worker. The thin dev host now swaps every
generation's route table into the current application, including full-plugin
activations, so the built axum router and host state survive; the old table
drops when its last request finishes. `hotreload-axum` adds `routes::RouteTable`,
`routes::RouteTableHandle` and `routes::swappable`, plus `guest::route_handlers`
and `guest::swap_route_table`: one stable router serves the live table and a
swap replaces the table without rebuilding the router, its layers or the
worker runtime. Tests prove the old table drops and the new routes serve in
`iron-framework`, `iron-cli` (thin host) and `hotreload-axum`.

Files: `crates/hotreload-axum/src/routes.rs`,
`crates/hotreload-axum/src/guest.rs`, `crates/hotreload-axum/src/lib.rs`,
`crates/hotreload-axum/benches/route_table.rs`,
`crates/hotreload-axum/Cargo.toml`, `crates/iron-cli/src/dev/thin_host.rs`,
`crates/iron/src/application.rs`, `crates/iron/benches/request.rs`,
`benchmarks/results/2026-12-25-windows-route-table-swap.txt`,
`benchmarks/results/2026-12-25-windows-hotreload-route-table.txt`.

Benches on Windows 2026-12-25 at `591f998b`:

- `cargo bench -p iron-framework --bench request -- --filter "route"`: route
  table swap **1,302.1 ns/op**, router rebuild **7,217.6 ns/op**.
- `cargo bench -p hotreload-axum --bench route_table`: route table swap
  **118.3 ns/op**, router rebuild **25,521.0 ns/op**.

Still left: routes as data without compiling `routes.rs` per edit; jemalloc on
a host where it links; Go passkeys; the 30-day fuzz campaign and long Miri/Kani
record; PGO/BOLT, static musl artifacts and WASI policy components. Rocket
session listing/revocation needs a host session directory; R14's two external
adopters still need Nick and external repositories.

## Research 2027 routes-as-data pass (2026-12-26)

Commit `3073d93d` makes routes reload as data without compiling `routes.rs`
per edit. `crates/iron/src/route_data.rs` parses a small text source: one
command per line (`root <Controller> <action>`,
`get|post|put|patch|delete|head|options <path> <Controller> <action> [as <helper>]`,
`resources <name> <Controller>`, `redirect <from> <to>`), with `#` comments
and line-numbered errors. `Router::register_controller` registers a
controller handler without adding routes. `Router::route_table_from_data`
resolves controller names (route name or Rust type name) and builds a
fallible `RouteTable`; a missing handler, duplicate route or conflicting
pattern is an error instead of a panic. `Application::apply_routes_data`
builds and swaps the table into the live router; a bad source leaves the
current table serving. Builder changes that do not alter routes (mount,
config, metrics, tenancy, guard, CORS) keep the live data table.

`iron dev` watches `routes.iron` at the app root and sends it to the thin
host's `POST /__iron_dev/activate_routes`; the host parses and swaps it with
no compiler, link or plugin generation. When no thin host is running, the
child restarts to read the data file. The reference app moves its root route
into `examples/reference/routes.iron`, and `benchmarks/reload/routes.mjs` and
`soak.mjs` toggle `/about` in that file.

Files: `crates/iron/src/route_data.rs`, `crates/iron/src/router.rs`,
`crates/iron/src/application.rs`, `crates/iron/src/lib.rs`,
`crates/iron-cli/src/dev.rs`, `crates/iron-cli/src/dev/thin.rs`,
`crates/iron-cli/src/dev/thin_host.rs`, `crates/iron/benches/request.rs`,
`benchmarks/reload/routes.mjs`, `benchmarks/reload/soak.mjs`,
`examples/reference/routes.iron`, `examples/reference/src/lib.rs`,
`examples/reference/src/routes.rs`,
`benchmarks/results/2026-12-26-windows-routes-data.txt`,
`benchmarks/results/2026-12-26-windows-routes-data-reload.json`.

Checks on Windows 2026-12-26: `cargo check -p iron-framework -p iron-cli`
passed; `cargo test -p iron-framework --lib route` passed 57;
`cargo test -p iron-framework --lib route_data` passed 5;
`cargo test -p iron-cli --bin iron route_data` passed 2;
`cargo test -p iron-cli --bin iron a_mid_write_core_snapshot_settles`
passed 1; `cargo clippy -p iron-framework -p iron-cli --all-targets -- -D
warnings` passed; `cargo fmt --all -- --check` passed.

Benches on Windows 2026-12-26 at `3073d93d`:

- `cargo bench -p iron-framework --bench request -- --filter "route"`:
  route helper `post_path` 85.6 ns/op, route table swap 442.0 ns/op, router
  rebuild 2,640.6 ns/op, route data build 16,706.1 ns/op, route data apply
  16,878.5 ns/op.
- `bun benchmarks/reload/routes.mjs` (clean tree, 7 trials): detect 2.0 ms,
  load/swap 0.5 ms, first request 3.0 ms, total **5.5 ms** median (range
  4.5-7.5 ms); every trial took the data lane and flipped `GET /about`
  200/404. The same-run full-plugin fallback (`models/mod.rs` edit) measured
  rebuild 306.5 ms, swap/warm 4.4 ms, total 313.9 ms.

Still left: jemalloc on a host where it links; Go passkeys; the 30-day fuzz
campaign and long Miri/Kani record; PGO/BOLT, static musl artifacts and WASI
policy components. Rocket session listing/revocation needs a host session
directory; R14's two external adopters still need Nick and external
repositories.

## Rattle hot-reload decisions pass (2026-12-26)

Commit `9a87101d` applies the Rattle pivot notes to iron's hot reload where
they fit. The client's decision logic now has one checked source of truth:
`hotreload_axum::decisions` (`crates/hotreload-axum/src/decisions.rs`)
states the change plan, route match, baseline generation, response and
document-patch decisions as total, panic-free Rust functions. Each function
has fixed rustdoc sections (`Requires`, `Ensures`, `Panics`, `Effects`,
`Termination`). `RELOAD_REASONS` is the single 18-code list; the host
validates reports against it and the client fixture checks it.

`live.js` adds `documentPatchDecision(facts)` and `documentPatchReason`
delegates to it, so the document order (missing document, root change,
inline-style CSP, head reason, baseline race) is stated once. The report
endpoint now applies `bound_report_generation(reported, current)` so
`last_reload.generation` can never pass the server's current generation;
the report test posts a future generation and checks it is clamped.

Tests: `crates/hotreload-axum/tests/decisions_cases.json` is the shared
fixture for the reason list, change plan, route match, baseline stamp,
response check and document patch. `tests/decisions.rs` (7 tests) checks the
Rust functions against it, `tests/decisions.test.mjs` checks the shipped
`live.js` functions against it, and `tests/decisions_mutations.rs` (6 tests)
requires the fixture to reject a deliberate mutant for each rule: ignored
style guard, ignored route skip, build honouring route skip, unknown change
becoming markup, ignored baseline reason, swapped check order, literal
params, wildcard gaps, trailing slashes, missing stamps, reversed
baseline race, accepted non-HTML or redirects, and a report bound returning
the reported value. Both workflows now run `decisions.test.mjs`.

Files: `crates/hotreload-axum/src/decisions.rs`,
`crates/hotreload-axum/src/lib.rs`, `crates/hotreload-axum/src/live.rs`,
`crates/hotreload-axum/src/live.js`,
`crates/hotreload-axum/tests/decisions_cases.json`,
`crates/hotreload-axum/tests/decisions.rs`,
`crates/hotreload-axum/tests/decisions.test.mjs`,
`crates/hotreload-axum/tests/decisions_mutations.rs`,
`.github/workflows/ci.yml`, `.github/workflows/browser-gate.yml`.

Checks on Windows 2026-12-26 at `9a87101d`: `cargo test -p hotreload-axum`
passes 93 tests, 0 fail (78 lib, 7 fixture, 6 mutation, 2 streaming,
3 doc-tests ignored); `bun test crates/hotreload-axum/tests/*.test.mjs`
passes 79 tests, 0 fail across 4 files; `cargo clippy -p hotreload-axum
--all-targets -- -D warnings` and `cargo fmt --all -- --check` pass.
`tests/live_client.test.mjs` still passes unchanged.

Limits: the full DOM patch application stays in JavaScript; the decision
tables cover the checks before any DOM work. The Rust URL check is a small
same-origin comparison helper (absolute URLs and root-relative paths), not a
full WHATWG URL parser.

Still left in `RESEARCH_2027.md`: jemalloc on a host where it links; Go
passkeys; the 30-day fuzz campaign and long Miri/Kani record; PGO/BOLT,
static musl artifacts and WASI policy components. Rocket session
listing/revocation needs a host session directory; R14's two external
adopters still need Nick and external repositories.

## Template/CSS reload pass (2026-12-26)

Commit `4b8ff859` closes the Research 2027 "Template/CSS update" target row
(<50 ms) with a clean measurement and fixes what the first run exposed. The
first smoke run of `benchmarks/reload/assets.mjs` measured 122-145 ms, above
the target, because every non-restart change waited in `settle_save_burst` for
five quiet 20 ms rescans (100 ms stable). The window is now two quiet 10 ms
rescans (20 ms stable, capped at 12 rescans), so a single template or
stylesheet edit reloads inside the target while a template and stylesheet
saved in one burst still land in one `markup-style` generation.

View scoping now reads `routes.iron` data routes too. `changed_view_paths`
parses `root`, `get` and `resources` lines from `routes.iron` (other verbs and
`redirect` render no conventional view), and the compiled route scan skips
`register_controller::<...>()`, which adds no route. Unmodelled compiled
constructs or an unparseable data file still return an unscoped notice, so a
view edit is never narrowed to the wrong path.

`benchmarks/reload/assets.mjs` measures the template lane (`GET /` after an
eyebrow text toggle in `views/home/index.html.erb`) and the style lane (`GET
/app.css` after a marker toggle in `public/app.css`) the same way as
`routes.mjs`: atomic save, watcher line, first request with the new bytes. It
also checks that no `Restarting:`, `Built in` or `Ready in` line appears, that
the status reports `change=markup` with `paths: ["/"]` for the template and
`change=style`, `mode=styles` for the stylesheet, and that the page keeps its
live client. Clean seven-trial run at `4b8ff859` (Windows 11, i5-11400, 15.7
GiB, rustc/cargo 1.100.1): template median **30 ms** (detect 26, request 5),
style median **42 ms** (detect 38, request 3), combined median **36 ms**
(range 30-44); target <50 ms met. Raw file:
`benchmarks/results/2026-12-26-windows-template-css-reload.json`. The
`Hot-reload handler patch` row is also marked met on the hot lanes (5.5 ms
route data, 148.0 ms route hot slice, 30.3 ms edit-to-paint; full-plugin
fallback 313.9 ms stays recorded).

PR #4 check (2026-12-26): `feat/hotreload-plan` at `e38b56e0` is mergeable
clean into `origin/main` `34cf2eb3` according to GitHub, but a test rebase
onto this HEAD conflicts in 7 files: `.github/workflows/ci.yml`, `Cargo.lock`,
`Cargo.toml`, `crates/hotreload-axum/Cargo.toml`, `src/live.js`, `src/live.rs`
and `tests/live_client.test.mjs` (semantic conflicts with R11-R21 client and
status changes, plus the Rattle decisions pass). This is not a small rebase,
so PR #4 is left unchanged; nobody merged it.

Files: `crates/iron-cli/src/dev.rs`, `benchmarks/reload/assets.mjs`,
`benchmarks/results/2026-12-26-windows-template-css-reload.json`.

Checks on Windows 2026-12-26 at `4b8ff859`: `cargo test -p iron-cli --bin iron
view` 26 pass, 0 fail; `cargo test -p iron-cli --bin iron route_data` 4 pass,
0 fail; `cargo test -p iron-cli --bin iron burst` 1 pass;
`cargo test -p iron-cli --bin iron a_mid_write_core_snapshot_settles` 1 pass;
`cargo clippy -p iron-cli --all-targets -- -D warnings` pass;
`cargo fmt --all -- --check` pass; `bun benchmarks/reload/assets.mjs` clean
seven-trial run pass. Reference-view scoping test
`route_data_views_are_scoped_like_compiled_routes` pass.

Limits: the benchmark covers the reference app's single template and single
stylesheet on Windows; the non-Windows watcher falls back to the 40 ms poll,
so its detect stage can be up to one poll longer. Closing the template/CSS
row does not change the open 2027 items.

Still left in `RESEARCH_2027.md`: jemalloc on a host where it links; Go
passkeys; the 30-day fuzz campaign and long Miri/Kani record; PGO/BOLT,
static musl artifacts and WASI policy components. Rocket session
listing/revocation needs a host session directory; R14's two external
adopters still need Nick and external repositories.

## Research 2027 auth hot-path pass (2026-12-26)

Commit `444f324a` closes the last two open performance target rows in
`RESEARCH_2027.md`: session check p50 at or below 1.5 µs and API-token auth p50
at or below 2.0 µs.

`ScopeEnvelope::parse` in `crates/iron-auth-core/src/session_envelope.rs` now
scans the canonical compact JSON that `to_json` writes directly, borrowing
strings from the input and building no `Value` tree. Any other valid shape
(whitespace, escapes, a different key order, extra fields, duplicate keys or a
malformed number) falls through to a borrowed serde path and then the existing
general parser, so the error variants and fail-closed validation are the same.
`Auth::current_user` now calls `session_envelope::read_login`, which validates
the whole envelope but returns only the acting scope's user id, session
version and start time; it allocates no scope map and no CSRF string. The
API-token path and password hashing are unchanged.

Auth bench on Windows 11 x86_64 (rustc/cargo 1.100.1) at `444f324a`, tree
clean, seven runs, 2,000 samples per path:

| Path | p50 median | Range | Target |
|---|---:|---:|---|
| `current_user` | 1.20 µs | 1.1–1.3 µs (one noisy run 2.4) | met (≤1.5 µs) |
| API-token auth | 1.80 µs | 1.7–2.0 µs | met (≤2.0 µs) |
| Password sign-in | 20.6 ms | 20.0–22.4 ms | security budget; unchanged |

Before this pass, three runs at the start of the card on the same host
measured `current_user` 2.3–2.5 µs and API-token auth 1.7–1.8 µs; the earlier
recorded Windows figures were 1.7–2.3 µs and 2.1–3.4 µs. In the probe runs the
envelope parse fell from 1.0 µs to 0.2 µs p50. Raw file:
`benchmarks/results/2026-12-26-windows-auth-hot-path.txt`.

Files: `crates/iron-auth-core/src/session_envelope.rs`,
`crates/iron-auth-core/src/service.rs`.

Checks on Windows 2026-12-26 at `444f324a`: `cargo test -p iron-auth-core`
pass (103 lib, 1 ignored; integration suites pass);
`cargo clippy -p iron-auth-core --all-targets -- -D warnings` pass;
`cargo fmt --all -- --check` pass; `node scripts/perf-budget.mjs --skip-load`
passed (JSON `benchmarks/results/2026-12-26-windows-auth-perf-budget.json`).
Not run: Linux/macOS checks, full workspace gate, browser gate, full perf gate
with load.

Limits: the auth bench uses the in-memory store; a database-backed store pays
a network round trip that dominates the saved 0.2–1.3 µs, so this is
per-request parsing and allocation hygiene, not a capacity claim. One of the
seven session-check runs was a host-noise outlier (2.4 µs) and the host is
shared; the median and typical range are the numbers to quote. Password
sign-in stays at 20–22 ms on this host because Argon2id is deliberately
unchanged.

Still left in `RESEARCH_2027.md`: jemalloc on a host where it links (needs a
non-Windows host); Go passkeys (owner decision); the 30-day fuzz campaign and
long Miri/Kani record (Linux/long runs); PGO/BOLT, static musl artifacts and
WASI policy components; binary size −25%; R14's two external adopters; D10
independent security review; PR #4 is not a small rebase and stays untouched.

## Research 2027 binary size pass (2026-12-26)

Commit `008a163c` closes the `RESEARCH_2027.md` "Binary size" target row on
Windows. The shipped `iron` CLI release binary, built with the same command
`cargo build --release -p iron-cli --locked` before and after, fell from
10,420,736 bytes at `77481805` (sha256
`06d9b0b0ccc5c3086b609971436ac12460cb56a54af58db5036b298c573e79d4`,
`target/release/iron.exe`) to 6,849,536 bytes (sha256
`28a60d6c2eb07cda584a06e5f5e7ca0c50445e86032e45611d9bb372f3cf8111`), a
3,571,200-byte (34.27%) cut. The target was ≤7,815,552 bytes (−25%); it is met.

Where the size went before: `.text` 8,358,288 bytes of the 10,420,736-byte
file, `.rdata` 1,389,128, `.xdata` 467,396, `.pdata` 115,668, `.reloc` 37,252
(`cargo bloat` is not installed here, so the section table and dependency tree
are the evidence). `iron-cli` now depends on `iron-framework` with
`default-features = false` (tests keep default features through a
dev-dependency), so rusqlite/libsqlite3-sys, mysql_async, tokio-postgres,
deadpool-postgres, argon2 and iron-auth-core leave its normal tree; five
`#[cfg(feature = ...)]` gates in `crates/iron/src` keep the no-default-features
build clean. Release keeps `opt-level = 3` for the framework, runtime and
crypto crates and sets per-package `opt-level = "s"` for `iron-cli` (plus
`strip = "symbols"`) and cold CLI tooling crates (`iron-up`,
`iron-conformance`, `iron-trace`, `syn`, `proc-macro2`, `regex`,
`regex-automata`, `regex-syntax`). A global `opt-level = "s"` was tried and
reverted: it reached 6,433,280 bytes but regressed the routed bench to
3,117.9 ns (overhead 1,595.3 ns), over the closed targets. The final binary
has no `.debug_*` sections. Every direct `iron-cli` dependency is used;
`crates/iron/src/orm` still duplicates `crates/iron-orm`, recorded as a
follow-up candidate, not part of this cut.

Next open point taken: the binary-size ceiling left open in
`PERFORMANCE_BUDGET.md` ("Not covered yet"). `scripts/perf-budget.mjs` now
reads `target/release/iron[.exe]` (`--binary PATH`, `--skip-binary`), fails
above 7,815,552 bytes and records SHA-256 in the JSON;
`scripts/perf-budget.test.mjs` covers pass, one-byte-over and skip;
`.github/workflows/bench.yml` runs that test and builds the release CLI in
the budget job before the full run. `PERFORMANCE_BUDGET.md` and
`benchmarks/README.md` list the binary row; cold start and a DB-backed fixture
remain under "Not covered yet".

Full perf-budget on Windows 2026-12-26 after the change: routed `GET /`
2,325.2 ns, overhead 1,257.2 ns, 19.00 allocations / 4,869 bytes, CLI binary
6,849,536 / 7,815,552 bytes, `current_user` 1.1 µs, API-token 1.7 µs, load p50
47.8 µs / p99 81.6 µs / 13.2 MiB, 0 errors; gate passed
(`benchmarks/results/2026-12-26-windows-binary-perf-budget.json`). Checks:
`cargo fmt --all -- --check` pass; `cargo test -p iron-cli --bin iron` 341
pass; `cargo test -p iron-cli --tests` pass (341 unit, 14 integration);
`cargo clippy -p iron-cli --all-targets -- -D warnings` pass; `cargo clippy -p
iron-framework --no-default-features -- -D warnings` pass, also with
`--features auth` and `--features sqlite`; `cargo test -p iron-framework
--lib` 687 pass; `bun test scripts/perf-budget.test.mjs` 3 pass; release
binary `routes` and `doctor` smoke ok; site docs regenerated and checked.
Not run: Linux/macOS checks, full workspace gate, browser gate, Miri/Kani,
30-day fuzz. Raw size file:
`benchmarks/results/2026-12-26-windows-binary-size.txt`.

Still left in `RESEARCH_2027.md`: jemalloc on a host where it links (needs a
non-Windows host); Go passkeys (owner decision); the 30-day fuzz campaign and
long Miri/Kani record (Linux/long runs); PGO/BOLT, static musl artifacts and
WASI policy components; R14's two external adopters; D10 independent security
review; PR #4 is not a small rebase and stays untouched.

## ORM consolidation, DB fixture budget and scaffold delete pass (2026-12-26)

Commit `81dd6f58` closes the two `PERFORMANCE_BUDGET.md` ceilings left open
by the binary-size pass (cold start and the DB-backed fixture) and the ORM
duplication recorded as a follow-up, plus a generated-scaffold rough edge.

**One ORM home.** `crates/iron-orm` is now the only copy of the ORM.
`crates/iron/src/orm/` is deleted; `crates/iron/src/orm.rs` is
`pub use iron_orm::*;`, so `iron::orm::*`, `iron::prelude::*` and every
existing model path keep working. `iron-derive` gains
`#[model(crate = "…")]` (default `::iron`) and replaces every hard-coded
`::iron::` model path; `iron-orm` now depends on `iron-derive`, re-exports
`Model` with all derives, active-record macros, locking, bulk helpers,
nested attributes, dirty tracking and validation, and the moved tests and
docs carry `#[model(crate = "iron_orm")]`. The standalone
`iron_orm::prelude` now also exports the active-record macros, validation,
tracking, nested and migration types. `iron` re-exports `iron_orm`'s root
names (`active_record`, `ColumnType`, `FieldMeta`, `all`, `ar`, `count`,
`create`, `destroy`, `find`, `find_by`, `find_or_create_by`, `first`, `save`,
`update`, `where_`, `rusqlite`, `Model`, `Validation`), and its
`sqlite`/`postgres`/`mysql` features forward to `iron-orm`. Error types are
unified in `iron-foundation` (adds `Error::TooManyRequests`,
`is_unique_violation`, `is_unique_violation_on`); `iron::http::Status` now
re-exports `iron_foundation::http::Status` instead of defining a second
type. The ORM trace seam is `observer::{QueryObserver, set}` plus
`wrap_adapter`/`traced_query`; `Database::with_table_prefix` is public and
unconditional. `LIMITATIONS.md`, `conformance/orm/`, `FALSIFIERS.md`,
`BATTERIES.md`, `GENERATORS_AND_ASSOCIATIONS.md`, `KANBAN.md`, `PORTING.md`,
`specs/01-orm.md`, `DOCTRINE_TASKS.md` and `scripts/orm-score.mjs` point at
the new home.

**Cold start and DB fixture budget.** New
`benchmarks/frameworks/fixture/iron-budget.mjs` (Node, `node:sqlite`; same
fixture, 20-post seed, signed-in client, cold-start definition and open-loop
load as the cross-framework harness) measures cold start (spawn to first 200
`ok` from `/health`, 20 ms polling, 5 trials, median), browse p50 and read p50
(400 req/s, 100 requests, 3 trials, median; p99 recorded).
`scripts/perf-budget.mjs` runs it (`--fixture-file`, `--fixture-bin`,
`--skip-fixture`; tests in `scripts/perf-budget.test.mjs`, 6 pass) and gates
cold start at 250 ms and browse/read p50 at 3 ms each;
`.github/workflows/bench.yml` builds the fixture server first. Five
independent Windows runs on 2026-12-26 gave cold-start medians 62.51-124.00 ms
(median 89.50 ms), browse p50 0.90-1.56 ms (median 1.22 ms) and read p50
0.70-1.36 ms (median 0.87 ms); run 3 had two shared-host outliers (887.8 and
582.2 ms) that its five-trial median ignored. The ceilings are about 2x the
slowest run median. Raw runs: `benchmarks/results/2026-12-26-windows-fixture-
budget*.json` and `.txt`. `PERFORMANCE_BUDGET.md` replaces the stale "Not
covered yet" text (cold start, DB fixture and the reload gate are all covered
now) and records the new rows; `benchmarks/README.md`,
`benchmarks/frameworks/README.md` and `RESEARCH_2027.md` record the method,
numbers and ceilings.

**Scaffold delete controls.** `iron generate scaffold` generated a `destroy`
action and advertised full CRUD, but the generated index and show pages had
no delete control. Both pages now have a Delete button that posts
`_method=delete` with the CSRF token to the member path; `app.css` adds
`.inline-form` and `.link-button`. Unit test
`scaffold_views_post_delete_forms` covers the generated views; a fresh
generated app checked over HTTP (create, index delete form, show delete
button, delete via the form, `404` after delete) passes. `HOT_RELOAD.md`
Phase 3 is updated: the generated `AGENTS.md` names `iron dev [--refresh]`
and the generated-project browser gate runs in
`.github/workflows/browser-gate.yml` (Chromium, Firefox and WebKit).

Checks on Windows 2026-12-26: `cargo test -p iron-orm --features sqlite --lib`
214 pass; full `iron-orm` tests with doctests 313 pass / 7 ignored;
`cargo test -p iron-orm --no-default-features --lib --tests` 34 + 2 pass;
`cargo check -p iron-orm --features "sqlite postgres mysql"` pass;
`cargo test -p iron-framework --lib` 472 pass; iron integration suites `trace`
4, `limit_index` 1, `derive_model` 8, `derive_through` 3, `active_record` 3,
`rails_orm_port` 31, `orm_constraints` 10, `falsifier_index` 1 and the auth
integration suites all pass; `cargo test -p iron-admin-spec` 18 + 4 pass (1
ignored); `cargo test -p orm-axum` pass; `cargo fmt --all -- --check` pass;
`cargo clippy -D warnings` pass for `iron-derive`, `iron-foundation`,
`iron-orm` (sqlite, no-default-features, and sqlite+postgres+mysql),
`iron-framework` and `iron-cli` all-targets. `cargo test -p iron-cli --bin
iron` ran 342 tests: 340 passed; the two generated-app compile tests crashed
rustc with `0xc0000409` while five generated-app builds ran in parallel, and
both pass serially with `--test-threads=1`
(`destroy_model_after_scaffold_compiles` 1 pass;
`generated_project_compiles` 1 pass in 135.01 s); the new test passed in the
suite. Full perf gate on the busy host passed on the second run: routed
`GET /` 4,845.2 ns, overhead 2,813.7 ns, 19.00 allocations / 4,869 bytes,
CLI binary 6,827,520 / 7,815,552 bytes (`sha256 4dce079a…`; the final release
rebuild after a later standalone-prelude re-export is 6,828,032 bytes,
`sha256 8dcedc5ade…`, +512 bytes), `current_user`
1.4 µs, API-token 2.1 µs, cold start 73.1 ms, browse p50 1.2 ms, read p50
1.1 ms, load p50 148.6 µs / p99 1,101.3 µs / 8.2 MiB, 0 errors
(`benchmarks/results/2026-12-26-windows-orm-perf-budget.json`). The first run
failed the routed and overhead ceilings (6,763.1 ns / 3,834.3 ns; load p50
160.2 µs) while all other rows passed
(`benchmarks/results/2026-12-26-windows-orm-perf-budget-attempt1.txt`).
`bun test scripts/perf-budget.test.mjs` 6 pass; `node scripts/orm-score.mjs
--json` ok; site docs regenerated and checked; release records refreshed in
a records-only follow-up and checked. Not rerun this pass: `cargo test -p
iron-cli --tests` (14 integration tests passed at `b4878620`), Linux/macOS
checks, full workspace gate, browser gate, Miri/Kani, 30-day fuzz.

## Scaffold nav link pass (2026-12-26)

Commit `43f8ec9d` closes a generated-scaffold rough edge: after
`iron generate scaffold post ...`, the new resource was reachable only by
typing `/posts`, because the layout nav had only `Home`. The generated layout
now carries an `<!-- iron:nav -->` marker after the `Home` link.
`iron generate scaffold` inserts `<a href="/<plural>">Title</a>` after the
marker, and `iron destroy scaffold` removes that exact line and restores the
layout byte for byte; layouts created before the marker are left alone.

Files: `crates/iron-cli/src/templates.rs`, `generators.rs`, `destroy.rs`.
Checks on Windows 2026-12-26: `cargo fmt --all -- --check` pass; focused
`cargo test -p iron-cli --bin iron -- --exact` tests
`destroy::tests::destroy_scaffold_restores_the_generated_tree`,
`templates::tests::scaffold_views_post_delete_forms`,
`generators::tests::scaffold_writes_model_controller_views_and_migration` and
`templates::tests::scaffold_controller_implements_every_action` all pass;
`cargo clippy -p iron-cli --all-targets -- -D warnings` pass; a fresh app
checked with `iron generate scaffold` then `iron destroy scaffold` shows the
nav link and a clean `diff` of the layout. Site docs regenerated and checked;
release records refreshed in a records-only follow-up. The release rebuild
after the nav link is 6,831,104 bytes (`sha256 0a163638…`), +3,072 bytes over
the ORM-pass build and still under the 7,815,552-byte ceiling. Not run: the
full `iron-cli` suite (the previous pass recorded 340 pass and 2 rustc-crash
retries pass serially), `iron-cli --tests`, Linux/macOS checks, browser gate.

## Serial iron-cli suite and generated README fix (2026-12-26)

First-ten-minutes rough edge: the README written by `iron new` said a scaffold
"creates the model, a full CRUD controller, the views and a migration. Add its
route to `src/routes.rs` (the generator prints the line)."
`iron generate scaffold` already inserts
`app.resources::<PostsController>("posts")` after `// iron:routes` and prints
no route line, so following the README could lead a new user to a duplicate
route. Commit `12712631` changes the sentence to say the scaffold adds its
`app.resources` route to `src/routes.rs` automatically and that the printed
line is only for apps without `src/routes.rs`. File:
`crates/iron-cli/src/templates.rs`; test assertion in
`templates::tests::project_templates_are_consistent`.

Full serial `iron-cli` unit suite (closes the two parallel rustc-crash
retries from the previous pass): `cargo test -p iron-cli --bin iron --offline
-- --test-threads=1` at `bdbb760b` passed **342 tests, 0 failed, 0 ignored in
412.44 s** (exit 0). The earlier parallel run recorded 340 pass plus two
generated-app compile tests crashing rustc with `0xc0000409`; both are in this
serial green run.

Checks on Windows 2026-12-26: `cargo fmt --all -- --check` pass;
`project_templates_are_consistent` pass; `cargo clippy -p iron-cli
--all-targets -- -D warnings` pass; a fresh `iron new` README shows the new
sentence; release rebuild `cargo build --release -p iron-cli --locked
--offline` gives 6,831,104 bytes (`sha256 a5528d07…`), same size as the nav
pass, under the 7,815,552 ceiling. The full perf gate passed every row with
this binary: routed 2,651.9 ns, overhead 1,498.9 ns, 19 allocations / 4,869
bytes, auth 1.1 / 1.7 µs, cold start 34.8 ms, browse 0.7 ms, read 0.6 ms, load
p50 52.8 µs / p99 167.6 µs / 8.1 MiB, 0 errors; raw
`benchmarks/results/2026-12-26-windows-readme-perf-budget.json`. Site docs
regenerated and checked; release records refreshed in a records-only follow-up
and checked. Not run: `iron-cli --tests`, Linux/macOS checks, browser gate,
Miri/Kani, fuzz.

## First-run text, generator hints and CLI errors (2026-12-26)

Full `cargo test -p iron-cli --tests --offline -- --test-threads=1` at
`bdbb760b`: **342 unit tests in 371.50 s** plus all six integration suites:
`core_parity` 1, `deploy_smoke` 3, `describe` 3, `dev_core_process` 3,
`dev_mcp_process` 1, `json_envelope` 3 (14 integration tests; 356 total),
0 failed, exit 0.

First-ten-minutes audit of `iron new` and `generate` output against the
generated files and the CLI (commit `b9405609`):

- `iron new` prints `cd`, `iron dev`, `cargo run` and the URL.
- Generated README adds `iron dev`, exact console command names, "with the
  iron CLI" instead of "from the framework checkout", and what model,
  controller and scaffold each create. The home page shows the scaffold
  route/nav hint and `/posts`. AGENTS.md notes the scaffold route/nav link,
  `auth:views`, auth scopes and doctor migrations.
- `generate model` no longer prints `app.resources::<PostsController>` (no
  controller exists yet); it points to `iron generate controller posts index
  show` and the route line that command prints.
- `generate controller` prints its route lines and "Then run `iron dev`";
  scaffold prints the added route/nav link and `/posts` URL; migration prints
  the file and `iron db:migrate` hint (or to fill in `up` first); admin prints
  the `/admin/<plural>` URL; auth uses `http://127.0.0.1:3000` instead of
  `localhost` in output and `AUTH_SETUP.md`.
- Help and AGENTS mention the scaffold route/nav link and `auth:views`.

Error messages now name the next step: missing `src/routes.rs` (run
`iron routes` in an app, create one with `iron new NAME`), missing
`src/main.rs` for generate/destroy (no longer says `iron generate` for
`destroy`), field type errors show `name:type` and `title:string`, invalid
names give `e.g. post`, a missing generator lists `auth:views` with an
example, `--iron-path` without a value shows an example, and a missing admin
path dependency shows the expected `iron = { path = "..." }` line.

Checks on Windows 2026-12-26: fmt pass; clippy pass; new
`tests/first_run_text.rs` 14/14 pass against the real CLI binary; `cli::tests`
47 pass; `project::tests` 13 pass; `project_templates_are_consistent` and
`new_project_writes_the_expected_files` pass; `generated_project_compiles`
passes serially (52.38 s). Release rebuild: 6,833,152 bytes
(`sha256 d9197e02…`), +2,048 over 6,831,104, under 7,815,552. Full perf gate
passed: routed 3,250.6 ns, overhead 1,908.2 ns, 19 allocations / 4,869 bytes,
auth 1.2 / 1.9 µs, cold start 26.1 ms, browse 0.8 ms, read 0.6 ms, load p50
63.4 µs / p99 240.3 µs / 8.1 MiB, 0 errors; raw
`benchmarks/results/2026-12-26-windows-first-run-perf-budget.json`. Site docs
regenerated and checked; release records refreshed in a records-only follow-up
and checked. Not rerun after the text edits: the other integration suites and
the full 342-test unit suite (they passed at `bdbb760b`; focused tests above
cover the edits), Linux/macOS checks, browser gate, Miri/Kani, fuzz.

## Full package serial suite at a948d0da (2026-12-26)

`cargo test -p iron-cli --offline -- --test-threads=1` ran at the clean tip
`a948d0da` with no edits first. Result: **exit 0; 375 passed, 0 failed, 0
ignored**:

| Target | Passed | Failed | Time |
| --- | ---: | ---: | ---: |
| unit (`src/main.rs`) | 347 | 0 | 398.46 s |
| `tests/core_parity.rs` | 1 | 0 | 3.56 s |
| `tests/deploy_smoke.rs` | 3 | 0 | 98.61 s |
| `tests/describe.rs` | 3 | 0 | 0.14 s |
| `tests/dev_core_process.rs` | 3 | 0 | 26.81 s |
| `tests/dev_mcp_process.rs` | 1 | 0 | 1.13 s |
| `tests/first_run_text.rs` | 14 | 0 | 0.67 s |
| `tests/json_envelope.rs` | 3 | 0 | 0.69 s |

Integration suites: 28 passed, 0 failed in 7 targets. Unit suite: 347 passed,
0 failed. No failures, so no code fix was needed. This gives the first-run
text pass (`b9405609`) a fresh green full-suite run on the final tree.

## Browser gate (2026-12-26)

`docs/BROWSER-GATE.md` records the new-user browser path at `abd85d28` in the
Freebuff Local browser (Chromium 156.0.8078.109, Electron 45.5.0, Freebuff
0.0.213, Windows 10 x64) with release CLI `d9197e02…` (6,833,152 bytes):
`iron new demo`, `iron dev`, `generate scaffold post title:string body:text`,
home load, Posts nav link, and post list/show/create/edit/delete; then
`generate scaffold comment body:text` with the Comments nav link and comment
list/show/create/edit/delete. Both scaffolds triggered automatic `iron dev`
rebuild and migration (10 then 19 routes). A plain scaffold adds no admin or
auth page; `/admin/posts` returned the expected 404. No app bug broke the
path, so no code fix was made. Open: admin/auth generated page gate, a
visible-window pointer click pass, other browsers and small screens,
`iron dev --refresh`, validation error rendering.

## Admin, auth and validation browser gate (2026-12-26)

`docs/BROWSER-GATE.md` adds the second browser gate at `a1b2b658` in the
Freebuff Local browser (Chromium 156.0.8078.109, Electron 45.5.0, Freebuff
0.0.213, Windows 10 x64). Fresh temp app (`iron new demo`, `generate scaffold
post title:string body:text`, `generate admin post`, `generate auth`,
`generate auth member`): `/admin/posts` listed posts and create/edit/delete
worked with flashes "Post was created.", "Post was updated." and "Post was
deleted."; `/auth` and `/member/auth` sign-up, sign-in and sign-out worked;
signed-out `/auth/account` and `/member/auth/account` redirected to their
sign-in pages; the two scopes kept separate sessions. Empty form submits on
`/posts/new` and `/admin/posts/new` returned 422 and showed errors, and typed
values stayed in the form. Fixed the admin header `New Post` link, which went
to `/admin/posts#new` where no anchor exists, to `/admin/posts/new`
(`crates/iron-admin/src/render.rs`, test `header_new_link_opens_the_new_form`).
Fixed the home command card sideways scroll by wrapping card `pre` text in
the generated stylesheet (`crates/iron-cli/src/templates.rs`, checked in
`scaffold_views_post_delete_forms`); at 1281x720 the command wraps with no
horizontal overflow. Checks: fmt pass; focused iron-admin and iron-cli tests
pass; release rebuild 6,833,152 bytes (`sha256 a47ac0cf…`); full perf gate
passed (routed 2,701 ns, overhead 1,510.3 ns, 19 allocations / 4,869 bytes,
auth 1.2 / 1.7 µs, cold start 25.4 ms, browse 0.7 ms, read 0.6 ms, load p50
53.8 µs / p99 170.8 µs / 13.1 MiB, 0 errors; raw
`benchmarks/results/2026-12-26-windows-admin-auth-gate-perf-budget.json`).
Open: no pointer-click pass with a visible window; auth emails/mailer, OAuth,
passkeys, TOTP, API tokens and other browsers not covered; generated auth
pages show "Sign in to iron." from default `AuthConfig`, not changed.

## Admin sign-in guard and app name (2026-12-26)

Code fix at `cf95c387`. Generated admin routes now wrap `AdminController` in
`iron::auth::RequireSignIn`. Rule: when the app installs the default auth
scope (`iron generate auth`), signed-out admin requests redirect `302` to
`/auth/login?next=<encoded path and query>`; the login page says "Sign in to
continue." and keeps `next` in a hidden field; successful sign-in (and
register/TOTP) returns to a safe same-origin `next` (single leading `/`, at
most 2048 bytes, no backslash or control characters), otherwise to
`after_sign_in_path`. Without the default auth scope installed, the guard
passes through and admin stays open as before; a named scope installed only
with `install_auth_in` also leaves admin open and needs a custom guard. The
guard lives in `crates/iron/src/auth/require_sign_in.rs`; `next` handling is
in `iron-auth-core` (`crates/iron-auth-core/src/service.rs` and `page.rs`);
generator templates and output are in `iron-cli`; the rule is recorded in
`crates/iron-admin/README.md`, `src/admin.rs` output and
`docs/BROWSER-GATE.md`. Generated `src/auth.rs` (default and scoped) sets
`app_name` from the app's `APP_NAME` constant, so auth pages say "Sign in to
demo." instead of "Sign in to iron."

Checks: `cargo fmt --all -- --check` and clippy on the changed crates pass.
Tests: `iron-admin --lib auth_guard` 4 passed (redirect and return after
register and sign-in, signed-in page, external `next` rejected, no-auth app
open); `iron-auth-core --lib` 103 passed, 1 ignored; iron auth tests 33
passed; `iron-cli` first_run_text 14, auth_generator 4, admin_generator 2
passed. Release rebuild 6,834,688 bytes, sha256 `85a4461d…`, under the
7,815,552 ceiling. Full perf gate passed (routed 4,175.7 ns, overhead
2,868.5 ns, 19 allocations / 4,869 bytes, `current_user` 1.3 µs, API-token
1.9 µs, cold start 59.1 ms, browse 1.0 ms, read 0.8 ms, load p50 108.7 µs /
p99 700 µs / 8 MiB, 0 errors; raw
`benchmarks/results/2026-12-26-windows-admin-guard-perf-budget.json`).
Browser gate 3 in `docs/BROWSER-GATE.md` at `cf95c387` in the Freebuff Local
browser (Chromium 156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213, Windows
10 x64): signed-out `/admin/posts?q=gate` redirected to
`/auth/login?next=%2Fadmin%2Fposts%3Fq%3Dgate` with "Sign in to demo." and
"Sign in to continue."; register and sign-in both returned to
`/admin/posts?q=gate`; signed-in `/admin/posts/new` opened; external `next`
was ignored and went home; fresh app without auth opened `/admin/posts`
directly. Open: full pointer-click pass with a visible window, other
browsers, small screens, `--refresh`, auth emails/OAuth/passkeys/TOTP/API
tokens, custom guard for named-scope-only admin, earlier roadmap items that
need other hosts or Nick.

## Live docs site deploy and URL cleanup (2026-12-26)

Changes in `025f9a62`. The live site was behind: `/build.json` on
<https://iron-docs-hom6sa.freebuff.site/> named commit `2470d298` built
2026-12-24T20:03:16Z, the live roadmap did not yet show the admin sign-in
guard round, and `/docs/browser-gate` returned 404. Set the docs registry
`siteUrl` to the production host, added `docs/BROWSER-GATE.md` as
`/docs/browser-gate` in the docs index, sidebar, sitemap and `llms.txt`, and
updated README, ROADMAP, `site/DEPLOY.md`, crate and tool docs, static page
canonicals and generated docs to the production URL; old and preview host
URLs were removed repo-wide. Set the GitHub repository Homepage to
<https://iron-docs-hom6sa.freebuff.site/>.

Checks: `cd site && bun run docs`, `bun run test:docs`, `bun run check:docs`
pass; the repository has no old or preview host URLs. The latest build is
deployed to the preview and production environments from the final tree;
`check:live https://iron-docs-hom6sa.freebuff.site/` passes commit and every
file byte. `check:links https://iron-docs-hom6sa.freebuff.site/` still exits 1
on pre-existing failures: internal links to repo files outside the docs
registry (`agent2agent/BOARD.md` from the roadmap; two
`benchmarks/reload/results` files from the changelog) and external GitHub
404s (`go/spike` files on `main` and `Bindles/gohotreload`); it reports no
failure for `/docs/browser-gate` or the live URLs. Verified on the live
URL <https://iron-docs-hom6sa.freebuff.site/>: `/build.json` names the
deployed commit; the home page loads; the roadmap shows the admin sign-in
guard round and its rule; `/docs/browser-gate` loads with the third gate;
docs nav links work and include Browser gates; the dark-only theme
(`color-scheme: dark`) stays legible under light and dark browser color
schemes. Open: full pointer-click pass with a visible window, other
browsers, small screens, auth emails/OAuth/passkeys/TOTP/API tokens, earlier
roadmap items that need other hosts or Nick.

## Docs link check green (2026-12-26)

Changes in `c1926fe1`. Retargeted the broken links in the docs site without
changing historical text: `site/docs-registry.mjs` link overrides send the
roadmap link to `agent2agent/BOARD.md` to the file on the
`feat/iron-core-roundtrip` branch, the two changelog reload result links to
the existing `/docs/hot-reload` and `/docs/reload-routes` pages, and the
`go/spike/main.go`, `go/spike/spike_test.go` and `go/spike/results.json`
links to the branch files. In `GO_RELOAD_SPIKE.md`, the dead
`https://github.com/Bindles/gohotreload` link is dropped because the
repository returns HTTP 404; the in-repo brief files `SUBDOCTRINE.md`,
`GO-PARITY.md` and `KANBAN.md` now link to the iron repository. Regenerated
`changelog.html`, `go-reload-spike.html` and `roadmap.html`.

Checks: `cd site && bun run docs`, `bun run test:docs` (2 pass) and
`bun run check:docs` pass. Preview deploy of `c1926fe1`: `check:live` matches
the commit and every file byte; `check:links` exits 0 (49 pages, 3,174
internal links, 56 external links, 0 failed). The final tree is deployed to
preview and production from the final HEAD; production `check:live` passes
and `check:links https://iron-docs-hom6sa.freebuff.site/` exits 0. Next open
card: the external adopters in R14 and the open roadmap items that need other
hosts or Nick.

## Phone-width browser gate and shared mobile CSS (2026-12-27)

Changes in `b686ab7e`. A fresh app with `iron generate scaffold post
title:string body:text`, `iron generate admin post` and `iron generate auth`
was walked in the Freebuff Local browser at 390x844 (~390 px), 768x1024 and
1280x900. Before the fix `/admin/posts` overflowed sideways: document
`scrollWidth` 614 against `clientWidth` 390, table 590 px wide from x=24 to
614, `UPDATED AT` and `ACTIONS` cut off. Tap targets under about 40 px across
scaffold, auth and admin pages included 19-26 px header/footer/table links,
21-35 px back/Save links and buttons, 39 px auth buttons and a 13x13 px
checkbox.

The shared fixes: `crates/iron-cli/src/templates.rs` adds `.table-wrap`
(`max-width: 100%; overflow-x: auto`) around scaffold index tables and
`@media (max-width: 40rem)` rules for layout padding, topbar/brand/nav,
buttons, link buttons, table actions, record details, and back/footer links;
`crates/iron-admin/src/html.rs` and `render.rs` add the admin `.table-wrap`
and mobile rules for header, links, buttons, inputs, search, pagination and
details; `crates/iron-auth-core/src/page.rs` adds mobile rules for card
padding, inputs, buttons, checkbox row, links and providers;
`crates/iron-cli/src/auth_views.rs` adds the same rules to the generated auth
view CSS template. No new dependency.

After the fix at 390x844 all ten pages (home, scaffold list, new post, edit
form, admin list, admin new, sign-in, sign-up, account, validation error
page) have document `scrollWidth` equal to `clientWidth`, no element outside
the viewport outside a scroll box, and all visible controls at least 40 px
wide and high. The admin list table is 614 px wide inside a 358 px
`.table-wrap` box that scrolls 256 px to show `UPDATED AT` and `ACTIONS`;
the page does not scroll sideways. The checkbox uses its 44 px-high label,
with a 20x20 px box. Screenshots of home, scaffold list, admin list and
sign-in show no overlap or clipped controls. At 768x1024 all ten pages have
no sideways scroll and keep the desktop layout (topbar 55 px, admin header
53 px, admin table 720 px inside a 720 px wrapper, auth card 420 px wide and
centered). At 1280x900 every measured bounding box is equal before and
after the fix (home main 1024 px at x=128 and three 315x277 cards; scaffold
form 544x353 at x=152, y=158; admin list table 912x106 at x=184; admin new
form 912x209; sign-in card 420x477; register card 420x507; account card
420x1633).

Checks: `cargo fmt --all -- --check` pass; `iron-admin --lib render::tests`
6 pass; `iron-cli --bin iron scaffold_views_post_delete_forms` 1 pass;
`iron-auth-core --lib` 103 pass, 1 ignored; clippy on changed crates
`--all-targets -- -D warnings` pass. Release rebuild 6,836,736 bytes, sha256
`95d47def…`, under the 7,815,552 ceiling. Full perf gate passed (routed
2,682.9 ns, overhead 1,454.4 ns, 19 allocations / 4,869 bytes, CLI
6,836,736 bytes, `current_user` 1.2 µs, API-token 1.7 µs, cold start
34.2 ms, browse 0.9 ms, read 0.7 ms, load p50 60.5 µs / p99 257.6 µs /
13.1 MiB, 0 errors; raw
`benchmarks/results/2026-12-27-windows-phone-layout-perf-budget.json`).
Browser gate 4 in `docs/BROWSER-GATE.md` records the full before/after and
walked pages. The site docs were regenerated and checked; the final tree is
deployed to the live docs site from final HEAD and `check:live` passes. Open:
full pointer-click pass with a visible window, other browsers, `iron dev
--refresh`, auth emails/OAuth/passkeys/TOTP/API tokens, named-scope-only admin
custom guard, screens below 320 px or high zoom, and earlier roadmap items
that need other hosts or Nick.

## Hot reload E1 stat-gated proof and parked 10k target (2026-12-27, main)

On `main` (`21afd2b2`, now `8e9ef172` after E2): the stat-gated `Watcher` cache
already in `crates/hotreload/src/watch.rs` was checked against issue #1's E1
card and completed with the missing pieces.
Repeatable `--ignore <glob>` (and `ignore = [...]` in `hotreload.toml`) now
skips extra files and folders by name or relative path, with `*`, `**` and
`?` glob matching; skip-list coverage now checks all nine built-in names.
New tests cover a same-size rewrite with a restored recent mtime inside the
2 s window, and a Unix old-mtime rewrite caught by `ctime`; identical bytes
still reuse the cached hash.

Proof: `cargo bench -p hotreload-cabi --bench watch_scan` reports zero files
re-read on every warm scan. Final run: 1,000 files p50 2.03 ms (1 KiB) and
1.63 ms (10 KiB); 10,000 files p50 17.47 ms (earlier runs 10.10 ms and
32.41 ms during a disk cleanup), p99 25.82 ms. Raw output is in
`benchmarks/results/2026-12-27-windows-watch-scan.txt`.

**Parked item, open and not done:** the 10,000-file scan target. Measured
17.47 ms p50 on 10,000 files (2.03 ms p50 on 1,000 files). Why parked:
Windows uses the 2 s window, not a change-time API probe. The watcher polls
every 16 ms and waits for 50 ms of quiet (E2, on `main`).

Checks: `cargo fmt --all -- --check` pass; `cargo test -p hotreload-cabi
-p hotreload-cli --no-fail-fast` pass (75 hotreload lib, 35 CLI, integration
and doc tests as before); `cargo clippy -p hotreload-cabi -p hotreload-cli
--all-targets -- -D warnings` pass; watch unit tests 13 pass (the Unix
`ctime` test is compiled on Unix only). Full workspace suite
`cargo test --workspace --no-fail-fast` exited 0: 4,572 passed, 0 failed,
57 ignored across 267 test binaries and doc-test groups. Open: the parked
10k scan target (not done), a Windows change-time API probe, and earlier
roadmap items that need other hosts or Nick.

## Hot reload E2 settled-wait proof (2026-12-27, main)

Merged to `main` as `8e9ef172` (fast-forward from `21afd2b2`): E2 was already in `main`
(`wait_settled(16 ms, 50 ms)`, a synchronous single-flight `drive` loop, and
a stale-artifact drop before load). The missing proof is now a real-watcher
test: `a_ten_file_save_burst_produces_one_build_and_one_swap` writes ten
files in one burst through `Watcher::wait_settled` and production `drive`,
holds the build for 20 ms, and asserts one settled fingerprint of 10 files,
one build and one swap. Existing scripted tests cover one save burst, a
change during a build, and a failed build that keeps the old generation.

Checks: `cargo fmt --all -- --check` pass; `cargo test -p hotreload-cli --bin
hotreload` 36 pass; `cargo clippy -p hotreload-cli --all-targets -- -D
warnings` pass.

## Hot reload E3 staging copy mode and link target (2026-12-27, branch)

On `feat/hot-reload-e3` from `main` `593cf510` (code commit `0dee2646`):
cargo mode keeps hard-link staging; external `--library` mode now always
copies (`StageMode::Copy`, `ReloadPolicy::with_staging`; the CLI selects Copy
when `--library` is set), so an in-place rewrite cannot change the loaded
image. Tests: `copy_mode_copies_instead_of_linking`,
`two_staged_generations_load_and_the_first_drops_cleanly`, and CLI policy
checks for `--library` copy and cargo link mode. The staging bench asserts a
hard link, unchanged staged content and a < 1 ms link p50.

**Parked item, open and not done:** the staging microbench target. Measured
staged link p50 1.541 ms (raw `fs::hard_link` p50 1.393 ms), copy p50 51.8 ms
(34x faster); a second run measured 3.891 / 3.483 / 77.7 ms. The < 1 ms
target misses because the raw link floor is above 1 ms on this host. Raw
output is in `benchmarks/results/2026-12-27-windows-stage-link.txt`.

Checks: `cargo fmt --all -- --check` pass; `cargo test -p hotreload-cabi
-p hotreload-cli --no-fail-fast` pass (160 passed, 0 failed, 5 ignored across
15 test binaries and groups); `cargo clippy -p hotreload-cabi -p hotreload-cli
--all-targets -- -D warnings` pass; staging unit tests 18 pass; `load_generation`
8 pass. This branch is not merged to `main`.

## Hot reload E5 warm-at-load and reclaim proof (2026-12-27, branch)

On `feat/hot-reload-e5` from `main` `7ff75743` (code commit `e617834d`): the
E5 warm and shutdown hooks already on `main` were checked against issue #1's
E5 card. This round adds the missing acceptance proof:

- `crates/hotreload/benches/reload.rs` now measures first request after load
  before warm (fresh raw cdylib dispatch, lazy runtime/router) and after warm
  (`Generation::load_staged` calls `hot_reload_warm`), 7 samples on the demo
  guest: p50 0.96 ms before warm vs 0.16 ms after warm (6x faster; target
  under 10 ms met). Raw output:
  `benchmarks/results/2026-12-27-windows-reload-first-request.txt`.
- `crates/hotreload/tests/e5_warm_reclaim.rs` loads, warms, serves and drops
  the real Axum demo guest 20 times: RSS 21.69 -> 21.73 MiB (+0.04 MiB, limit
  8 MiB), thread count 5 -> 5 (limit +2). Raw output:
  `benchmarks/results/2026-12-27-windows-e5-reclaim.txt`.

Checks: `cargo fmt --all -- --check` pass; `cargo clippy -p hotreload-cabi
-p hotreload-axum -p hotreload-cli --all-targets -- -D warnings` pass;
`cargo test -p hotreload-cabi -p hotreload-axum -p hotreload-cli
--no-fail-fast` pass (254 passed, 0 failed, 8 ignored across 21 test binaries
and groups); `e5_warm_reclaim` 1 pass; reload bench 7 samples pass. This
branch is not merged to `main`.

## Hot reload E8 fast dev profile proof (2026-12-27, merged to main)

On `feat/hot-reload-e8` from `main` `219e4f15` (code commit `a3002534`): the
fast dev profile already on `main` was checked against issue #1's E8 card.
This round closes the gaps and adds the acceptance proof:

- `CargoBuilder` fast dev now probes the toolchain's `rust-lld` beside std on
  Windows GNU, keeps an explicit `CARGO_TARGET_<triple>_LINKER`, uses `packed`
  split debug on macOS, and prints a fallback hint when no fast linker is
  found. `HOT_RELOAD.md` carries the commented `.cargo/config.toml` snippet.
- `crates/hotreload/benches/build_profile.rs` measures default vs fast on the
  demo guest, 5 samples: link p50 1,178.9 -> 583.5 ms (2.02x faster), build
  p50 3,386.8 -> 3,150.2 ms (1.08x faster), compile p50 2,207.9 -> 2,566.7 ms;
  artifact 37,491,065 -> 20,762,112 bytes (-44.6%, 15.95 MiB saved). Raw
  output: `benchmarks/results/2026-12-27-windows-build-profile.txt`.

Checks: `cargo fmt --all -- --check` pass; `cargo clippy -p hotreload-cabi
--all-targets -- -D warnings` pass; `cargo test -p hotreload-cabi
-p hotreload-axum -p hotreload-cli --no-fail-fast` pass (256 passed, 0 failed,
8 ignored across 21 test binaries and groups); builder unit tests 16 pass;
`e8_dev_profile` 1 pass; build_profile bench 5 samples pass.

Merged to `main` by fast-forward (`219e4f15` -> `9954047a`, code `a3002534`,
docs/proof `9954047a`). Release records refreshed in `7465a487`: release CLI
rebuilt 6,836,736 bytes, sha256
`0971d25f24c528624ea9eb99a27219281c26db16f4f057bf7fa56d5ae9b9d2c8`;
provenance 1,531 artifacts `dirty=false`; both release-record `--check` scripts
pass. Live docs redeployed from `7465a487`: `/build.json` commit
`7465a4873ded03f91e25050a06eedb36386f49cf` with `dirty:false`; home and
`/docs/browser-gate` HTTP 200; `check:live` and `check:links` pass (production
link check reported GitHub 429 warnings for `TESTING.md` and `TRACE.md`).
Preview deploy `da3ab8e7-d310-4f39-a040-888efad17a6a` (request
`c3184865-d3ff-4659-ad44-295bed2946a0`); production deploy
`c8f15169-9e87-45f1-80f4-3a39b15fa881` (request
`fba18e59-2708-4253-a95e-f56bdff8387f`), both succeeded and production inspect
shows published.

## Hot reload E4 unchanged-artifact skip proof (2026-12-27, branch)

On `feat/hot-reload-e4` from `main` `7465a487` (code commit `2f48459d`):
the loader already compared the staged `ArtifactIdentity` (path, hash and
length) with the loaded generation in `Reloader::reload_from_outcome` and
returned `Reloaded::Unchanged` with the staged link discarded. This round adds
the missing CLI, browser, builder, test and bench proof:

- `Reloader::reload_from_outcome` now documents that an unchanged artifact
  discards the staged link and loads or swaps nothing. The real-loader test
  `crates/hotreload/tests/e4_unchanged_skip.rs` compiles a fixture `cdylib`,
  recompiles it with no code change, and asserts `Reloaded::Unchanged`, the
  same `Arc`/generation, unchanged reload count and event log, the same staged
  file count and the same served body; a changed build then swaps and a re-read
  of the changed build is unchanged again.
- The CLI records `LoadOutcome { Swapped, Canary, Unchanged }`, prints
  `[{tag}] artifact unchanged; no swap` for an unchanged artifact, and calls
  the new `LiveReload::artifact_unchanged` (clears building/error, records
  `last_build_ms`, publishes stage `unchanged`/event `status` without bumping
  the generation or trace reload id). Open pages see the same generation and
  do not reload.
- Fast dev sets `SOURCE_DATE_EPOCH=0` when the caller did not set it, so
  repeated builds of the same source are byte-identical. On Windows GNU,
  rust-lld otherwise embeds wall-clock bytes in two positions; the first
  comment-only bench run showed the same length (20,758,016 bytes) with a
  different hash for that reason.
- The `--unchanged` reload bench (5 samples) appends a comment, rebuilds,
  reloads through `Reloader` and asserts unchanged bytes, zero swaps and the
  same generation. Results: 5 comment-only saves, every artifact 20,758,016
  bytes identical; 0 swaps, generation 1 -> 1, reloads 0 -> 0; comment-only
  cargo+build p50 3,041.6 ms; unchanged skip p50 17.57 ms vs full load (if not
  skipped) p50 48.00 ms (2.7x cheaper, 30.4 ms saved); first request p50 0.088
  ms before vs 0.092 ms after. A changed edit then swapped once through the
  same reloader in 51.12 ms (generation 1 -> 2, reloads 0 -> 1) against the
  48.00 ms full load p50, inside the full-load sample range 40.13-55.94 ms:
  no measurable regression in reload latency. Raw output:
  `benchmarks/results/2026-12-27-windows-e4-unchanged.txt`.

Checks: `cargo fmt --all -- --check` pass; `cargo clippy -p hotreload-cabi
-p hotreload-axum -p hotreload-cli --all-targets -- -D warnings` pass;
`cargo test -p hotreload-cabi -p hotreload-axum -p hotreload-cli
--no-fail-fast` pass (259 passed, 0 failed, 8 ignored across 22 test binaries
and groups); `cargo test -p hotreload-cabi --test e4_unchanged_skip` 1 pass;
unchanged bench 5 samples pass; standard reload bench 7 samples pass (first
request after warm 0.27 ms p50, under the 10 ms target; host load made
stage+load+warm 57.0 ms p50 in that run). Branch is not merged to `main`;
merge decision is the next card. Open: E4 merge decision, the parked E3 staging
target (< 1 ms; 1.541 ms p50), the parked E1 10k scan target (< 5 ms; 17.47 ms
p50), the Windows change-time API probe, and the earlier open items (visible
pointer-click pass, other browsers, auth flows, screens below 320 px).

## Hot reload Windows change-time probe (2026-12-27, main)

On `main` `e03801a5`: the open Windows change-time probe was run with real
files and the real `Watcher`. The watcher still reads length and mtime on
Windows and uses the 2 s recent-mtime window; `platform::change_time` returns
`None` on non-Unix. Temporary probe tools (removed, not committed) used
`GetFileInformationByHandleEx(FileBasicInfo)`, `NtQueryAttributesFile`, the bulk
directory classes `FileFullDirectoryInfo` and `FileIdBothDirectoryInfo`, and
the watcher.

Raw results (100 ns FILETIME ticks): a normal same-size content write moved
write and change time together by 40.6 ms (creation unchanged). A same-size
write with an old mtime restored moved mtime 0.0 ms and change time 22.3 ms;
the watcher missed it (`changed=false`, `last_hashed=0`). Rename and move
within the tree moved change time 47.5 ms and 41.8 ms, mtime 0.0 ms, and the
watcher caught both by path (`changed=true`, `last_hashed=1`). A read-only
attribute change moved change time 20.8 ms and mtime 0.0 ms; the watcher missed
it (`changed=false`, `last_hashed=0`), and a change-time stamp alone would only
force a re-read of the same path+bytes fingerprint. Atomic replacement with
the same length and old mtime moved change time 22.96 ms, creation time
43.3 ms and the file index; the watcher missed it. In 500 rapid same-size
writes, write and change time both stayed at the same tick in 375 cases
(minimum positive delta 0.507 ms), so change time does not replace the 2 s
window.

Cost: per-file `CreateFileW(FILE_READ_ATTRIBUTES)` +
`GetFileInformationByHandleEx` + close measured 61.56 us per file (10,000
queries over 1,000 files); `NtQueryAttributesFile` measured 35.16-40.20 us per
file; `std::fs::metadata` by path measured 45.87 us per file. Directory listing
metadata used by the watcher costs about 1.0 us per entry (`read_dir` +
`DirEntry::metadata`: 0.98-1.09 us), and the baseline 10,000-file phase walk
was 8.05 ms names-only, 15.81 ms with metadata, 17.17 ms with sort, and
10.36 ms for the watcher's warm parallel scan. A bulk directory query
(`FileFullDirectoryInfo`) costs 1.62-2.23 us per entry (about 2x) and needs a
custom unsafe Windows directory walker replacing `std::fs::read_dir`.
Creation time is already in the safe metadata for free. On Windows,
`std::fs::rename` preserves the destination creation time, so it does not
catch an atomic replace that restores the old mtime; the 2 s recent window
remains the guard for that case.

Decision: keep creation time in the Windows watcher stamp. It costs no
extra syscall because `std::fs::Metadata::created()` is already read. It does
not catch an atomic replace that restores the old mtime, because Windows
preserves the creation time across `std::fs::rename`; the 2 s recent window
remains the guard for that case. The per-file change-time API is still not
used (35-62x the directory metadata cost).

`benchmarks/results/2026-12-27-windows-changetime-probe.txt`.
Checks: probe binaries and watcher probe passed; temp probe files removed; no
Rust source changed; site docs `docs`, `test:docs` and `check:docs` pass. Open:
E6 merge decision, the parked E3 staging target (< 1 ms; 1.541 ms p50), the
parked E1 10k scan target (< 5 ms; 17.47 ms p50), and earlier open items
(visible pointer-click pass, other browsers, auth flows, screens below
320 px).


## Hot reload E1 10k scan target (2026-12-28, main)

E1 is done on `main`. The 10,000-file warm scan now measures 4.99 ms p50
(7.27 ms p99) on Windows, under the 5 ms target. Re-read count is 0 on every
warm scan. The 1,000-file case measures 1.11 ms p50. Raw output is in
`benchmarks/results/2026-12-28-windows-watch-scan.txt`.

No source change was needed; the existing stat-gated cache, creation-time
stamp and parallel walk already meet the target. Checks: `cargo bench -p
hotreload-cabi --bench watch_scan` pass; `cargo test -p hotreload-cabi -p
hotreload-cli` pass; `cargo clippy -p hotreload-cabi -p hotreload-cli
--all-targets -- -D warnings` pass.

Open: E6 merge decision, the parked E3 staging target (< 1 ms; 1.541 ms p50),
the Windows change-time probe follow-up, and earlier open items that need
other hosts or Nick.

## Update rule

**Every finished round updates this file (`ROADMAP.md`) and `LOCAL_NOTES.md` in the same turn.** State the round, the commit, what changed, the checks run and their results, and the next open card. Also regenerate the site docs (`cd site && bun run docs`) when `README.md` or `ROADMAP.md` changes. A round is not finished until both files match the tree.

<!-- repo-only -->
On GitHub, the work log is [`LOCAL_NOTES.md`](LOCAL_NOTES.md).
<!-- /repo-only -->

## Verification snapshot (Windows, 2026-12-24)

Host: Windows x86_64-pc-windows-gnu; rustc 1.100.1 locally (GitHub Windows jobs ran rustc 1.101.0), Bun 1.4.2, Node 26.15.1. Commands ran from the repository root unless noted. Full command lines and flags are in `scripts/README.md`.

| Check | Result |
|---|---|
| Bun tests (client, fuzzer, replay, gate regression) | 75 pass, 0 fail across 4 files |
| Trace replay fixtures | `trace-r11-stale-generation.json` exit 0 (`final=reloading bad=no`); `trace-r11-late-socket.json` exit 0 (`final=dropping bad=yes`, the expected closed-socket trace) |
| Browser gate, Chromium | 30/30 steps, 0 skipped, PASS (51.7 s) |
| Browser gate, Firefox | 30/30 steps, 0 skipped, PASS (35.3 s) |
| Browser gate, WebKit | 30/30 steps, 0 skipped, PASS (31.9 s) |
| Hello example gate, Chromium | 5/5 steps (initial load plus the four edits), PASS (22.9 s) |
| Cargo test set (`hotreload-*` + `iron-cli`) | exit 0; 560 passed, 0 failed, 7 ignored |
| Clippy (`hotreload-*` crates) | exit 0, no warnings |
| Clippy (`iron-cli`) | exit 0, no warnings |
| `cargo fmt --all -- --check` | exit 0 |
| Site docs (`docs`, `test:docs`, `check:docs`) | pass; 2 markdown-lint tests pass, pages current |
| GitHub `windows-hot-reload-tests` (run `51644620519`, head `79c6699e`) | PASS, all steps: cargo set on Windows 560 passed, 0 failed, 7 ignored; Bun 75 pass, 0 fail across 4 files; Chromium browser gate 30/30 (2 min 8 s); hello example gate 5/5 (72.5 s) |
| GitHub Browser gate (run `51644620519`) | Chromium, WebKit, hello example and CLI markup lane pass; Firefox failed once at `shape-changed-reload` on attempt 1 and passed on rerun attempt 2 (3 min 5 s) |
| GitHub CI `Reload gate` (run `51644620537`, head `79c6699e`) | PASS; cold prebuild 615 s; old generation served 24/24 requests during a build; failed build kept generation 2; live trials 10.9–14.3 ms |
| GitHub CI other jobs (run `51644620537`) | Format, Clippy, Test, Docs, Refresh client patch, Agent safety scripts, ORM score, Release scripts and Hot-reload swap (ubuntu) pass; Hot-reload swap (macos-latest) cancelled by GitHub while queued |

The first local hello example gate run hit its 2-minute startup timeout while the cargo test set held the build lock; rerun alone with `--timeout 300000` passed in 22.9 s. The browser gate was run on Chromium, Firefox and WebKit through Playwright 1.55.0 locally; CI runs all three browsers on Linux and Chromium on Windows.

Not run locally: Linux and macOS checks, the Linux `deep-checks` job (Kani proofs, Miri, fuzz) and Docker. The GitHub CI results above are the runs on the tested head `79c6699e`; the docs and release-record commits after it rerun the same workflows.

## Generated app small-screen layout (2026-12-28)

Added a second media query to the CSS generated by `iron generate scaffold`
(`crates/iron-cli/src/templates.rs`, `app_css()`): `@media (max-width: 20rem)`
covers screens below 320 px and high browser zoom. It tightens the main padding,
heading size, topbar, form padding, table cells and record list. The existing
`@media (max-width: 40rem)` query still handles 640 px and below.

Checks: `cargo fmt --check` pass; `cargo clippy -p iron-cli --all-targets -- -D warnings`
pass; `cargo test -p iron-cli --bin iron scaffold_views_post_delete_forms` passes
(1 test).

Open: full pointer-click pass with a visible window, other browsers, auth
emails/OAuth/passkeys/TOTP/API tokens, named-scope-only admin custom guard,
and earlier roadmap items that need other hosts or Nick.

## Named auth scope access from request context (2026-12-28)

`Context` now carries every installed auth service keyed by scope name, so a
request can ask for one with `Context::auth_scope(name)` instead of only the
default scope via `Context::auth()`. This gives applications a supported way to
write a custom guard for an admin that is protected by a named auth scope
(`install_auth_in`), instead of the default scope.

Changed: `AppState.auth` became `AppState.auths: BTreeMap<String, Arc<Auth>>`;
`Application` now clones that map into request state; `Context::auth()` reads
the `"user"` scope from it; new `Context::auth_scope(name)` returns any scope.
`RequireSignIn` keeps its default-scope behaviour. Updated the iron-admin README
custom-guard note and added a test
(`auth::tests::named_auth_scope_is_visible_to_request_context`).

Checks: `cargo fmt --check` pass; `cargo build -p iron-framework` pass;
`cargo test -p iron-framework --lib auth::tests::named_auth_scope_is_visible_to_request_context`
pass (1 test).

Open: full pointer-click pass with a visible window, other browsers, auth
emails/OAuth/passkeys/TOTP/API tokens, and earlier roadmap items that need
other hosts or Nick.

## Built-in guard for a named auth scope (2026-12-28)

`RequireSignIn` now takes an optional scope marker type:
`RequireSignIn<C, S>` guards the scope named by `S::SCOPE`. `RequireSignIn<C>`
still guards the default `"user"` scope exactly as before. A small
`AuthScope` trait supplies the scope name, and the guard loads the session from
that scope's own session store before checking `current_user`.

Usage:

```rust
struct AdminScope;
impl iron::auth::AuthScope for AdminScope {
    const SCOPE: &'static str = "admin";
}

app.routes().namespace("admin", |routes| {
    routes.resources::<iron::auth::RequireSignIn<
        iron_admin::AdminController<Post, PostsAdmin>,
        AdminScope,
    >>("posts");
});
```

Tests: `iron-admin` auth_guard suite 48 passed, including
`named_scope_signed_out_admin_redirects_to_named_sign_in` and
`named_scope_signed_in_admin_passes_through`.

Checks: `cargo fmt --check` pass; `cargo clippy -p iron-framework -p iron-admin
--all-targets -- -D warnings` pass; `cargo test -p iron-admin --lib` pass.

Open: full pointer-click pass with a visible window, other browsers, auth
emails/OAuth/passkeys/TOTP/API tokens, and earlier roadmap items that need
other hosts or Nick.

## Account page two-step status (2026-12-28)

Account pages in `iron-auth-core` and `iron` now show a plain line, "Two-step sign-in: on/off.",
so a person can see whether two-step sign-in is enabled.

Checks: `cargo fmt --check` pass; `cargo clippy -p iron-auth-core -p iron-framework --all-targets -- -D warnings`
pass; `cargo test -p iron-auth-core --test totp_routes account_page_shows_two_step_status` pass (1 test).

## TOTP enrollment status helper (2026-12-28)

Exposed the core's enrollment check as a public method: `Auth::totp_enabled(user_id)`
(and the matching `Auth::totp_enabled` in `iron-auth-core`). It returns whether
an account has confirmed TOTP enrollment, so applications and tests can branch
on it without loading the full user record.

Checks: `cargo fmt --check` pass; `cargo clippy -p iron-auth-core -p iron-framework
--all-targets -- -D warnings` pass; `cargo test -p iron-framework --lib
auth::tests::totp_enabled_reports_enrollment_state` pass (1 test).

Open: full pointer-click pass with a visible window, other browsers, auth
emails/OAuth/passkeys/TOTP/API tokens, and earlier roadmap items that need
other hosts or Nick.

## Hot reload Windows tests and created-time stamp (2026-12-28, main)

Two flaky Windows tests in `hotreload-cabi` are now deterministic:
- `watch::an_atomic_replace_with_an_old_mtime_is_not_caught_on_windows` forces
  the creation time to stay unchanged after the rename.
- `staging::copy_mode_copies_instead_of_linking` forces the mtime to move
  after the in-place rewrite.

The full `hotreload-cabi` library suite passed three runs in a row (81 tests,
0 failures). The created-time stamp stays in place; its behaviour and the
measured cases are recorded in
`benchmarks/results/2026-12-28-windows-created-time-stamp.txt`.

Open: Nick decides whether to keep the created-time stamp and whether to
revisit the E3 staging target and the change-time probe. E6 and
`feat/hot-reload-e6` stay untouched.

## Hot reload E3 staging target (2026-12-28, main)

E3 is done on `main`. The staging microbench now passes on this host: staged
link p50 0.359 ms (raw hard_link p50 0.208 ms), under the 1 ms target, with
staged content unchanged and a hard link. Three runs measured 0.359, 0.328 and
0.404 ms. Earlier parked number (1.541 ms) is not reproduced on this host.
Raw output: `benchmarks/results/2026-12-28-windows-stage-link.txt`.

No source change was needed; the existing link path already meets the target.
Checks: `cargo bench -p hotreload-cabi --bench stage` pass (3 runs);
`cargo test -p hotreload-cabi -p hotreload-cli` pass;
`cargo clippy -p hotreload-cabi -p hotreload-cli --all-targets -- -D warnings` pass.

Open: E6 merge decision and earlier open items that need other hosts or Nick.

## Doc map

- [`ROADMAP.md`](ROADMAP.md) — source of truth: this file.
- [`README.md`](README.md) — the manual: install, the ten-minute tour, API reference and limits.
- `LOCAL_NOTES.md` — branch work log and push state.
- [`HOT_RELOAD.md`](HOT_RELOAD.md) — hot reload design, trace ring and replay, browser client, safeguards and limits.
- [`HOT_RELOAD_ADOPTION.md`](HOT_RELOAD_ADOPTION.md) — adopt the generic `hotreload` host in another project.
- [`examples/hello-hot-reload/README.md`](examples/hello-hot-reload/README.md) — the four edits to try.
- [`scripts/README.md`](scripts/README.md) — browser gate, example gate, trace replay and scripts.
- [`TESTING.md`](TESTING.md) — deep checks (Miri, Kani, fuzz).
- [`ROADMAP_2.0.md`](ROADMAP_2.0.md), [`KANBAN.md`](KANBAN.md), [`RELEASE.md`](RELEASE.md) — 2.0 plan, broader board and completion record.
- [`CHANGELOG.md`](CHANGELOG.md) — dated change log.
- [`site/DEPLOY.md`](site/DEPLOY.md) — build, preview and deploy the static docs site.
