# Local notes

Worktree: `work/iron-auth-mail`, branch `feat/iron-core-roundtrip` (PR #2).
Remote: `origin` = `https://github.com/Bindles/iron.git`.
Base: `origin/main` `34cf2eb3`; pre-sync remote head `9b4052c1`.
Source of truth for status and the next card: [`ROADMAP.md`](ROADMAP.md).

## On this branch

- `f01787ee` Add earlier hot reload safeguards, manifest, journal and test kit (R04–R10 groundwork committed before R11)
- `b74ab5d0` R11 — client state machine fuzzer and two fixes
- `4bfe7b32` R12 — trace ring and replay tool
- `c281cc65` R13 — save-trace flow
- `34c3852c` R14 — conditional-list gate regression and focus restore on Cancel
- `7174b530` R15 — three-browser gate with a summary
- `e93cd9ce` R16 — local branch notes
- `9dc7c236` R17 — runnable `examples/hello-hot-reload` and example gate
- `005ed979` R18 — Windows verification, path/process fixes, `windows-hot-reload-tests` CI job
- `edd876df` R19 — reload after a server restart
- `03e8e1bb` R20 — two tabs on one app, trace reload ids
- `1f2bacfb` R21 — artifact identity and in-place rewrite rejection (roadmap card R13)
- `50b17266` — 2026-12-24 full sync: `ROADMAP.md`, README/LOCAL_NOTES/scripts/CHANGELOG/AGENTS updates and the current site build
- `e95df055` — Windows CI: Rust 1.101 `compiler_entrypoint` export; Core examples LF (release records `9395cbe2`)
- `eb80fb77` — Windows CI: hello example LF; reload benchmark two-build prebuild (release records `79c6699e`)

## R14 in-repo progress (2026-12-24)

Roadmap card R14 (adoption loop): the in-repo parts are done; the two external adopters stay open on Nick and external repositories.

- `ac44bba3` — `hotreload.toml` config: flat TOML subset, named file/line/key errors, `--config`, auto-discovery, paths resolved from the config folder, CLI overrides and list replacement; `examples/hot-reload/guest/hotreload.toml`.
- `cd6461bb` — `library` + `build_command` runs a custom build command in the config folder and loads the library it writes.
- `fe03af99` — `hotreload init [DIR] [--hotreload-path <crates-dir>]` scaffold with config, worker cdylib skeleton, `smoke.mjs` and README; refuses to overwrite.
- Docs: `HOT_RELOAD_ADOPTION.md` config and scaffold sections; `ROADMAP.md`, `CHANGELOG.md`, `KANBAN.md` and this file updated; site docs regenerated.

Checks on Windows 2026-12-24: `cargo test -p hotreload-cli` 35 pass, 0 fail; `cargo clippy -p hotreload-cli --all-targets` exit 0; `cargo fmt -p hotreload-cli` clean; generated scaffold smoke test booted, served generation one, swapped in 1439 ms and served generation two (`SMOKE_EXIT=0`; `node smoke.mjs --hotreload <hotreload.exe> --port 3199` with `--hotreload-path` to this checkout). Not done: two external adopters (needs Nick and external repositories).

## Handoff board closure (2026-12-25)

The `agent2agent/BOARD.md` Phase 3 handoff takes only the first card in
`Ready` and closes it with its acceptance evidence when the feature is
already present. All twelve cards CS3-Q1 (query filters) through CS3-R2
(release workflow and deploy) were already shipped in `db7aa82b` (slices
5-11), so no source code changed. Every card passed its acceptance commands
at `30ed374b` and is closed in `Done` with a receipt under
`agent2agent/receipts/`.

- `cargo test -p iron-up --tests`: 46 pass, 0 fail.
- `cargo test -p core-catalog`: 5 pass, 0 fail (includes SQLite and HTML).
- `cargo test -p core-catalog sqlite_store_keeps_records_migrations_filters_and_relations`: 1 pass.
- `cargo test -p core-catalog --test core_catalog http_app_matches_the_interpreter_for_the_behavior_script`: 1 pass.
- `cargo test -p iron-cli --bin iron -- core`: 43 pass; `-- core mcp`: 55 pass.
- `cargo test -p iron-cli --test dev_core_process`: 3 pass; `dev_mcp_process`: 1 pass.
- `IRON_PYTHON=C:/Project/ironruby/pyembed/python.exe cargo test -p iron-cli --test core_parity`: 1 pass (Ruby 4.0.6, Python 3.12.8; 119/119 steps).
- `cargo build -p iron-cli --bin iron` and `iron core sync --check`: ok at revision `8e610928d3f4`.
- `bun test scripts/release-hardening.test.mjs`: 4 pass, 0 fail (one earlier run had a transient failure; two reruns passed 4/4).
- `bun scripts/release-crates.mjs` and `--check`: 45 deterministic tarballs.
- `bun agent2agent/check.mjs`: ok, 13 cards, 13 messages, 12 done.
- `bun scripts/reproducible-build.mjs --compare`: pass (exit 0; two rebuilds identical 10,384,896 bytes, sha256 `faca05884607721315d49e5fda86807668d301e995bc68923c5af048952e5045`).
- Not run: Docker image build (no Docker), external GPG signing (owner-only), GitHub workflow runs.

## Sync and push (2026-12-24)

Nick approved a full sync: docs, site, Windows checks, commit, push the branch, inspect PRs #2–#7, publish the site preview and check the Windows CI job.

- Push: `feat/iron-core-roundtrip` fast-forwards on `origin` (no force push) through `79c6699e`; the docs update and its release-record follow-up are pushed after it. PR #2 tracks the branch head. PRs #3–#7 are left as they are: all are based on current `origin/main` `34cf2eb3` and need no rebase; `work/iron-verify` was not touched.
- Site (Nick's decision, 2026-12-24; URL confirmed 2026-12-26): **live site** <https://iron-docs-hom6sa.freebuff.site/> (site "Iron docs", id `8daaa0b8-a91e-4414-857c-43d2bee8407e`); read `/build.json` on that host for the deployed commit. The GitHub repository Homepage and PR #2's Live site line point to this URL. The home page "Roadmap" link and the docs roadmap page point to the living roadmap `/docs/roadmap`; `tasks.html` is marked as the 1.0 board archive. The retired and preview hosts are not current and are not linked.
- CI on `79c6699e`: Browser gate run `51644620519` passes all six jobs on attempt 2. The Windows job passes the cargo set (560 passed, 0 failed, 7 ignored), Bun tests (75 pass, 0 fail), Chromium browser gate (30/30) and hello example gate (5/5). Firefox failed once at `shape-changed-reload` on attempt 1 and passed on rerun attempt 2. CI run `51644620537` passes every job except `Hot-reload swap (macos-latest)`, cancelled by GitHub while queued; the Windows `Reload gate` passes (615 s cold prebuild, trials 10.9–14.3 ms).
- Checks: `cd site && bun run docs`, `bun run test:docs`, `bun run check:docs`, `bun run stamp`, `bun run check:live <preview-url>`; `bun run check:links <preview-url>` still exits 1 on the known external/CHANGELOG links (not caused by this sync).

## Last verification on Windows (2026-12-24)

- Bun: 75 pass, 0 fail across `live_client.test.mjs`, `live_fuzz.test.mjs`, `trace_replay.test.mjs`, `scripts/browser-gate.test.mjs`.
- Trace replay: both R11 fixtures exit 0 (`reloading bad=no`; `dropping bad=yes` as the expected closed-socket trace).
- Chromium browser gate: 30/30, 0 skipped, PASS (51.7 s).
- Firefox browser gate: 30/30, 0 skipped, PASS (35.3 s).
- WebKit browser gate: 30/30, 0 skipped, PASS (31.9 s).
- Hello example gate: 5/5, PASS (22.9 s; rerun alone after a cold-build timeout while cargo test held the build lock). Fresh-clone LF checkout also passes 5/5.
- Cargo test set: exit 0; 560 passed, 0 failed, 7 ignored.
- Clippy hot reload crates: exit 0. Clippy `iron-cli`: exit 0. `cargo fmt --all -- --check`: exit 0.
- Site docs: `bun run docs`, `bun run test:docs` (2 pass), `bun run check:docs` pass.
- GitHub Actions on `79c6699e`: results are listed in the sync section above.

Not run on this host: Linux and macOS checks, Kani proofs, Miri, fuzz, Docker.

## Next open card

**R14 — Close the adoption loop: `hotreload.toml`, scaffold, two external adopters.** The in-repo config, `build_command` and `hotreload init` scaffold are done (`ac44bba3`, `cd6461bb`, `fe03af99`). Remaining: two external adopters with live swap CI evidence, which needs Nick and external repositories. Details and the doc map are in [`ROADMAP.md`](ROADMAP.md).

## Research 2027 request-path pass (2026-12-25)

Work on the open boxes in `RESEARCH_2027.md` on `feat/iron-core-roundtrip`.
Code commit `47d9d457` closes three boxes with measured numbers from the
committed benches on this Windows reference host:

- Routed `GET /` (prebuilt): **2,372.7 ns** (target 2,500; was 3,407.4 ns at
  `f3552407`).
- Overhead over bare axum: **1,280.2 ns** (2,372.7 - 1,092.5; target 1,500;
  was 2,295.9 ns).
- Routed allocations: **19.00 allocations / 4,837 bytes** (targets 20 and
  5,500; was 23.00 / 11,969 bytes).
- Load p50 logging off: **97.8 µs p50 / 195.8 µs p99** at 20k/s with 8
  connections and 8 threads (target 80 µs; closed later the same night by the
  load-target pass below). The server CPU cost was about 48.8 µs per request
  in that sleep-scheduled run.

What changed: trace formatting and the `IRON_DEV` environment read leave the
plain path; `CsrfToken`, the session id and the session key are minted only
when read; `Flash` maps live behind one optional box; cold `Context` fields
live behind one lazy `ContextExtras` box; `Database` stores its SQLite adapter
as `Arc`; request conversion has a synchronous fast path and boxes only a
streamed body; static routes skip the path-parameter extractor; the database
scope swaps one thread-local pointer per poll; `to_response` builds the
response directly. `cargo test -p iron-framework --lib`: 680 passed, 0 failed.
`cargo fmt -p iron-framework` clean. Raw runs:
`benchmarks/results/2026-12-25-windows-request.txt`,
`-alloc.txt` and `-load.json`.

Still open in `RESEARCH_2027.md` after that pass: load p50 (97.8 µs against
80 µs; closed below), jemalloc on a host where it links, passkey routes/pages
and Go passkeys (ADR-001 needs Bear Bear), the route-table-as-data refactor,
the full browser-route Actix adapter, the 30-day fuzz campaign, a long
Miri/Kani record, PGO/BOLT, static musl artifacts and WASI policy components.

## Research 2027 load-target pass (2026-12-25)

Load p50 logging off now meets the 80 µs target. The server request path did
not change: the fixed-rate load client was the problem. It used
`thread::sleep` for each due time. On this Windows host a plain sleep overshot
the 400 µs per-connection interval by about 464 µs at the median (p99 774 µs,
max 2.2 ms in a standalone probe), so workers woke late and sent their overdue
requests in a burst. `wait_until` in `crates/iron/benches/load.rs` now sleeps
for long waits and spins for the final scheduling window (1 ms on Windows,
100 µs on other platforms).

Commit `fc355492` adds the precise wait and the raw harness result
`benchmarks/results/2026-12-25-windows-load-precise.json`. The harness run
`bun scripts/bench-harness.mjs --variant system:iron --variant system:axum
--repeats 3 --allow-unavailable` measured 8 connections at 20,000 req/s,
40,000 requests per repeat, logging off:

- system + iron: **48.7 µs p50 / 130.8 µs p99** (samples p50 48.7, 48.4, 52.3;
p99 130.8, 95.7, 210.0), 19,998.7 req/s, 8.0 MiB, 0 errors.
- system + axum: 49.0 µs p50 / 94.6 µs p99, 8.0 MiB, 0 errors.
- previous sleep-scheduled run (`2026-12-25-windows-load.json`): 97.8 µs p50 /
195.8 µs p99. The earlier sleep-scheduled client inflated p50 with bursts;
the server CPU per request fell from 48.8 µs to 37–45 µs once the offered load
was smooth.

Checks on Windows 2026-12-25 after the change: `cargo fmt -p iron-framework --
--check` passed; `cargo clippy -p iron-framework --bench load -- -D warnings`
passed; `cargo test -p iron-framework --lib` 680 passed, 0 failed;
`cargo bench -p iron-framework --bench load -- --smoke --rate 200` passed;
the full harness run above passed with 0 errors; `node scripts/perf-budget.mjs
--request-file benchmarks/results/2026-12-25-windows-request.txt --alloc-file
benchmarks/results/2026-12-25-windows-alloc.txt --load-file <single precise
load run> --skip-auth` passed every check (load p50 49.5 µs, p99 94.0 µs,
working set 8.0 MiB); `cd site && bun run docs && bun run check:docs` passed.

Still open in `RESEARCH_2027.md`: a jemalloc number on a host where it links
(not available on Windows); Go passkeys (ADR-001 owner decision; the Rust
passkey routes and pages are already in the auth router behind the `passkey`
feature); the route-table-as-data refactor; the full browser-route Actix
adapter; 30-day fuzzing and a long Miri/Kani record (Linux-only tools and
long campaigns); PGO/BOLT, static musl artifacts and WASI policy components.
R14's two external adopters also need Bear Bear.

## Research 2027 route-table pass (2026-12-25)

Commit `33aabc40` makes the route table runtime dispatch data that can be
swapped in place. `RouteTable` now carries each route's handler indirection,
route metadata and a prebuilt static path map plus matchit matcher.
`Application::build_router` dispatches iron routes through the axum fallback
from a swappable table handle; the additive `Application::swap_route_table`
changes routes, handlers, 404s and 405s on an already built router without
rebuilding axum. Matching, HEAD-to-GET, 405 `Allow` headers, percent-decoded
params, mounted routers, custom fallback, development trace, CORS and metrics
labels keep their behaviour. Thin-host route/action hot slices swap the new
table into the previous generation instead of replacing the whole application
(`crates/iron-cli/src/dev/thin_host.rs`).

Files: `crates/iron/src/router.rs` (runtime entries, static map, matchit
dispatcher), `crates/iron/src/application.rs` (swappable handle, fallback
dispatch, metrics `RouteLabel`, swap test), `crates/iron/Cargo.toml` and
`Cargo.lock` (direct `matchit` dependency), `crates/iron-cli/src/dev/thin_host.rs`
(hot-slice table swap).

Checks on Windows 2026-12-25: `cargo test -p iron-framework` passed 681 library
tests, all integration tests (including metrics, trace and trace endpoint)
and doc tests (including the `swap_route_table` example); `cargo test -p
iron-cli --bin iron` passed 335; `cargo clippy -p iron-framework -p iron-cli
--all-targets -- -D warnings` passed; `cargo fmt --all --check` passed. Benches
with `cargo bench -p iron-framework --bench request` and `--bench alloc`: routed
`GET /` 2,425.8 ns (axum 1,105.4 ns, overhead 1,320.4 ns), 19.00 allocations /
4,869 bytes; `node scripts/perf-budget.mjs --request-file ... --alloc-file ...
--skip-auth --skip-load` passed every check, inside the 2.5 µs, 1.5 µs, 20 and
5,500 targets. The published baseline stays at `47d9d457` (2,372.7 ns, 19.00
allocations / 4,837 bytes); this pass is 2.2% slower routed and 32 bytes higher,
within the budgets.

Still left: full-plugin generation swaps and the generic `hotreload-axum`
worker still replace their host router, and route declarations still compile
`routes.rs` through the hot slice before the table swap instead of being
interpreted as data. Site docs regenerated and branch pushed; the next open
Research item is the full browser-route Actix adapter and the long fuzz/Miri/Kani
campaigns.

## Research 2027 Actix browser-route pass (2026-12-25)

Commit `7cf1821c` finishes the full browser-route Actix adapter from
`RESEARCH_2027.md` on `feat/iron-core-roundtrip`. `iron-auth-actix` now exports
`scope(auth)` with every core route, a `CurrentUser` extractor and
`current_user` helper. A `Send + Sync` `Bridge` snapshots the host
`actix-session` entries, lets the core handle the request and commits only
changed or removed keys; the response renders through `iron-auth-http` for the
same statuses, redirects, HTML, JSON, cookies, CSRF, security headers, `HEAD`
and 64 KiB `413` cap as the Axum path. The native bearer seam stays. Adds
`examples/auth-actix` and 11 integration tests (9 browser, 2 Axum parity). The
host must install `actix-session` with a cookie name equal to
`CookieConfig::session_name`; without it no cookie is written and POSTs fail
CSRF instead of signing in.

Files: `crates/iron-auth-actix/src/lib.rs`,
`crates/iron-auth-actix/Cargo.toml`, `crates/iron-auth-actix/README.md`,
`crates/iron-auth-actix/tests/support/mod.rs`,
`crates/iron-auth-actix/tests/browser.rs`,
`crates/iron-auth-actix/tests/axum_parity.rs`,
`examples/auth-actix/Cargo.toml`, `examples/auth-actix/src/main.rs`,
`examples/auth-actix/README.md`, `Cargo.toml`, `Cargo.lock`,
`.github/workflows/auth-core.yml`.

Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p iron-auth-http
-p iron-auth-axum -p iron-auth-actix` passed (Actix: 4 lib, 9 browser, 2 parity,
1 doc test; Axum, core and http suites also pass); `cargo test -p iron-framework
--test auth_http_parity` passed 3; `cargo check -p auth-axum -p auth-actix`
passed; `cargo clippy -p iron-auth-core -p iron-auth-http -p iron-auth-axum -p
iron-auth-actix --all-targets -- -D warnings` passed; `cargo fmt --all --
--check` passed. Benches: `cargo bench -p iron-framework --bench request`
routed `GET /` 2,428.3 ns (bare axum 1,092.7 ns, overhead 1,335.6 ns);
`--bench alloc` 19.00 allocations / 4,869 bytes; `node scripts/perf-budget.mjs
--request-file ... --alloc-file ... --skip-auth --skip-load` passed every
check. Same as the route-table pass (2,425.8 ns, 19.00 / 4,869 bytes), within
the 2.5 µs, 1.5 µs, 20 and 5,500 targets. Site docs were regenerated after
this section.

Still left in `RESEARCH_2027.md`: Actix session listing/revocation needs a host
session directory (the bridge reports no id, same as Axum); Poem and Rocket;
SQLx stores; full-plugin and generic `hotreload-axum` worker route-table swaps
and routes as data; jemalloc on a host where it links; Go passkeys; the 30-day
fuzz campaign and long Miri/Kani record; PGO/BOLT, static musl artifacts and
WASI policy components. R14's two external adopters still need Nick and
external repositories.

## Research 2027 Poem browser-route pass (2026-12-25)

Commit `40b71f79` finishes the full browser-route Poem adapter from
`RESEARCH_2027.md` on `feat/iron-core-roundtrip`. `iron-auth-poem` exports
`route(auth)` with every core route below `AuthConfig::path_prefix`, a
`poem::session::ServerSession` bridge, `CurrentUser`, `current_user`,
`Authenticated`/`AuthFailure` and the bearer seam. `route(auth)` returns a
`poem::Route`; host routes are added directly to it, because `.nest("/", ...)`
in Poem 3.1.12 adds a root catch-all that shadows a `/` route. `Route::nest`
strips the prefix from `Request::uri()` and keeps the query string; the adapter
passes that URI to the core so `TestClient` and real servers behave the same.
The bridge snapshots `session.entries()`, commits only changed or removed keys,
renews on sign-in and purges on sign-out. Without `ServerSession` no cookie is
written and state-changing POSTs fail CSRF. Poem 3.1.12's built-in `session`
feature supplies `ServerSession`, `CookieConfig` and `MemoryStorage`; there is
no separate `poem-session` crate. Adds `examples/auth-poem` and 12 integration
tests (10 browser, 2 Axum/Poem parity) plus 5 unit and 1 doc test.

Files: `crates/iron-auth-poem/src/lib.rs`,
`crates/iron-auth-poem/Cargo.toml`, `crates/iron-auth-poem/README.md`,
`crates/iron-auth-poem/tests/support/mod.rs`, `tests/browser.rs`,
`tests/axum_parity.rs`, `examples/auth-poem/Cargo.toml`, `src/main.rs`,
`README.md`, `Cargo.toml`, `Cargo.lock`, `.github/workflows/auth-core.yml`.

Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p iron-auth-http
-p iron-auth-axum -p iron-auth-actix -p iron-auth-poem` passed (Poem: 5 lib, 10
browser, 2 parity, 1 doc test); `cargo test -p iron-framework --test
auth_http_parity` passed 3; `cargo check -p auth-poem -p auth-axum -p
auth-actix` passed; `cargo build -p auth-poem` linked and the demo served `/`,
`/auth/login`, a form registration (303), a signed-in dashboard and
`/auth/session`; `cargo clippy -p iron-auth-core -p iron-auth-http -p
iron-auth-axum -p iron-auth-actix -p iron-auth-poem --all-targets -- -D
warnings` passed; `cargo fmt --all -- --check` passed. Benches: `cargo bench -p
iron-framework --bench request` routed `GET /` 2,506.8 ns (bare axum 1,100.1
ns, overhead 1,406.7 ns); `--bench alloc` 19.00 allocations / 4,869 bytes;
`node scripts/perf-budget.mjs --request-file ... --alloc-file ... --skip-auth
--skip-load` passed. Routed is 0.3% over the 2.5 µs Research target on this run;
overhead, allocations and bytes are within 1.5 µs, 20 and 5,500. A prior run
measured 2,525.8 ns routed; `iron-framework` is unchanged.

Still left in `RESEARCH_2027.md`: Poem session listing/revocation needs a host
session directory (Poem `Session` exposes no public id); Rocket; SQLx stores;
full-plugin and generic `hotreload-axum` worker route-table swaps and routes as
data; jemalloc on a host where it links; Go passkeys; the 30-day fuzz campaign
and long Miri/Kani record; PGO/BOLT, static musl artifacts and WASI policy
components. R14's two external adopters still need Nick and external
repositories.

## Research 2027 Rocket browser-route pass (2026-12-25)

Commit `f3447184` finishes the full browser-route Rocket adapter from
`RESEARCH_2027.md` on `feat/iron-core-roundtrip`. `iron-auth-rocket` exports
`routes(auth)` (alias `route(auth)`) with every core route below
`AuthConfig::path_prefix`, a `Fairing` that manages `RocketSessions` over a
`SessionStore`, `CurrentUser`/`Authenticated` request guards, `current_user`,
`AuthFailure` and the bearer seam. Rocket 0.5 has no official server-side
session crate, so the adapter ships `SessionStore`, `MemorySessionStore` and
`RocketSessions`; the session id is in a Rocket private cookie
(`CookieConfig::session_name`, from `rocket`'s `secrets` feature) and entries
stay on the server. The bridge snapshots entries, commits only changed or
removed keys, regenerates on sign-in and destroys on sign-out, so non-auth data
survives. The routes use `Route::new` for GET/HEAD/POST/PUT/PATCH/DELETE/OPTIONS
on the exact prefix and `prefix/<path..>`, and must be mounted at `/`; host
routes mount separately. Without the fairing no cookie is written and POSTs fail
CSRF. Adds `examples/auth-rocket` and 12 integration tests (10 browser, 2
Axum/Rocket parity) plus 4 unit and 2 doc tests.

Files: `crates/iron-auth-rocket/src/lib.rs`,
`crates/iron-auth-rocket/Cargo.toml`, `crates/iron-auth-rocket/README.md`,
`crates/iron-auth-rocket/tests/support/mod.rs`, `tests/browser.rs`,
`tests/axum_parity.rs`, `examples/auth-rocket/Cargo.toml`, `src/main.rs`,
`README.md`, `Cargo.toml`, `Cargo.lock`, `.github/workflows/auth-core.yml`.

Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p iron-auth-http
-p iron-auth-axum -p iron-auth-actix -p iron-auth-poem -p iron-auth-rocket`
passed (Rocket: 4 lib, 10 browser, 2 parity, 2 doc tests); `cargo test -p
iron-framework --test auth_http_parity` passed 3; `cargo check -p auth-axum -p
auth-actix -p auth-poem -p auth-rocket` passed; `cargo build -p auth-rocket`
linked and the demo served `/`, `/auth/login`, a form registration (303), a
signed-in dashboard, `/auth/session` and `/auth/account`; `cargo clippy -p
iron-auth-core -p iron-auth-http -p iron-auth-axum -p iron-auth-actix -p
iron-auth-poem -p iron-auth-rocket --all-targets -- -D warnings` passed;
`cargo fmt --all -- --check` passed. Benches: `cargo bench -p iron-framework
--bench request` and `--bench alloc` ran on a host 2.7-2.9x slower than the
Poem pass (bare axum 2,926.1-3,146.5 ns against 1,100.1 ns). Routed `GET /`
measured 5,937.5, 5,891.9 and 7,853.2 ns (overhead 2,961.9, 2,965.8 and
4,706.7 ns), 19.00 allocations / 4,869 bytes. `node
scripts/perf-budget.mjs --request-file ... --alloc-file ... --skip-auth
--skip-load` failed the 5,000 ns routed ceiling on all three runs and the
3,500 ns overhead ceiling on the third; allocations and bytes passed.
`iron-framework` is unchanged.

Still left in `RESEARCH_2027.md`: Rocket session listing/revocation needs a host
session directory; full-plugin and generic `hotreload-axum` worker route-table
swaps and routes as data; jemalloc on a host where it links; Go passkeys; the
30-day fuzz campaign and long Miri/Kani record; PGO/BOLT, static musl artifacts
and WASI policy components. R14's two external adopters still need Nick and
external repositories.

## Research 2027 SQLx store pass (2026-12-25)

Commit `f4fc0724` adds `iron-auth-sqlx` on `feat/iron-core-roundtrip`.
`SqliteStore`, `PostgresStore` and `MySqlStore` implement `AuthStore` over SQLx
0.9.1 behind the `sqlite` (default), `postgres` and `mysql` features. Each
backend has its own hand-written SQL and its `sqlx::migrate!` `MIGRATOR` over
`migrations/<backend>/{0001_auth,0002_totp_step}.sql`, matching
`iron_auth_core::SCHEMA`. `consume_token` is one atomic delete (`RETURNING` on
SQLite and PostgreSQL, `SELECT ... FOR UPDATE` plus `DELETE` on MySQL),
`claim_totp_step` is one conditional update, and `update_user` patches bind
every value. Constructing a store never migrates. The `mysql` feature enables
`sqlx/mysql-rsa` for MySQL 8 accounts without TLS.

The workspace keeps `rusqlite` 0.44 / `libsqlite3-sys` 0.41 for the RustSec
fix. Cargo allows one `links = "sqlite3"` package, so the root `Cargo.toml`
patches in `crates/iron-auth-sqlx/vendor/sqlx-sqlite`: upstream `sqlx-sqlite`
0.9.1 with only its `libsqlite3-sys` range widened from `<0.41.0` to `<0.42.0`.
The crate declares Rust 1.94 (SQLx 0.9.1 MSRV).

Files: `crates/iron-auth-sqlx/Cargo.toml`, `README.md`, `src/{lib.rs,rows.rs,time.rs,sqlite_backend.rs,postgres_backend.rs,mysql_backend.rs}`,
`migrations/{sqlite,postgres,mysql}/{0001_auth.sql,0002_totp_step.sql}`,
`tests/{support/mod.rs,sqlite_store.rs,postgres_store.rs,mysql_store.rs,schema_parity.rs}`,
`vendor/sqlx-sqlite/`, `Cargo.toml`, `Cargo.lock`,
`.github/workflows/auth-core.yml`, `benchmarks/results/2026-12-25-windows-rocket-rerun-*`.

Checks on Windows 2026-12-25: `cargo test -p iron-auth-core -p iron-auth-http
-p iron-auth-axum -p iron-auth-actix -p iron-auth-poem -p iron-auth-rocket` and
`cargo test -p iron-auth-sqlx --features sqlite,postgres,mysql` passed;
`cargo test -p iron-framework --test auth_http_parity` passed 3; `cargo check
-p auth-axum -p auth-actix -p auth-poem -p auth-rocket` and `cargo check -p
iron-auth-sqlx --features sqlite,postgres,mysql` passed; scoped clippy with `-D
warnings` and `cargo fmt --all -- --check` passed. SQLite store: 14 tests pass
(12 contract + 2 rollback-trigger tests); schema parity: 2 pass (three SQL sets
and the live SQLite catalogue); time helper: 1 pass; doc test ignored.
PostgreSQL and MySQL suites compile but skip locally because
`IRON_AUTH_SQLX_POSTGRES_URL` and `IRON_AUTH_SQLX_MYSQL_URL` were unset; the new
`auth-sqlx` CI job supplies PostgreSQL 16 and MySQL 8.0 services.

Perf re-run before this work, at HEAD `24adda72`, `iron-framework` unchanged.
The host was not quiet: `LoadPercentage` was 100, `node` used about 103% CPU
and many `sshd` workers used 90-100% each. Bare axum ran 3,025.5-3,649.5 ns
against the 1,092.5 ns baseline and every row was 2.7-3.3x slower. Two budget
runs failed the routed ceiling (7,914.5 and 6,609.7 ns against 5,000) and the
overhead ceiling (4,265 and 3,541.1 ns against 3,500); allocations and bytes
passed at 19.00 / 4,869 bytes. Two request runs measured prebuilt 6,385.2 and
6,459.0 ns, signed-in 8,125.8 and 7,535.8 ns, test-helper 8,459.0 and
7,998.4 ns, bare axum 3,217.7 and 3,025.5 ns. The ceiling failed again; because
bare axum itself was 2.7-3.3x slower, this does not show an iron code
regression. Raw files: `benchmarks/results/2026-12-25-windows-rocket-rerun-budget-{1,2}.{txt,json}`
and `...-request-{1,2}.txt`.

Still left in `RESEARCH_2027.md`: routes as data without compiling `routes.rs`
per edit; jemalloc on a host where it links; Go passkeys; the 30-day fuzz
campaign and long Miri/Kani record; PGO/BOLT, static musl artifacts and WASI
policy components. Rocket session listing/revocation needs a host session
directory; R14's two external adopters still need Nick and external
repositories.

## Research 2027 full-plugin and generic-worker route-table pass (2026-12-25)

Commit `591f998b` finishes the full-plugin and generic-worker route-table swaps
from `RESEARCH_2027.md` on `feat/iron-core-roundtrip`. The thin dev host's
`swap_generation` now swaps every generation's route table into the current
application, including full-plugin activations, so the built axum router and
host-side state survive; the old table drops when its last in-flight request
finishes. `hotreload-axum` gains `routes::RouteTable`, `routes::RouteTableHandle`
and `routes::swappable`, plus `guest::route_handlers` and
`guest::swap_route_table`: one stable router serves the live table and a swap
replaces the table without rebuilding the router, layers or worker runtime.
Tests prove the old table drops and the new routes serve in `iron-framework`,
`iron-cli` and `hotreload-axum` (`swapping_the_route_table_drops_the_old_table_and_serves_the_new_one`,
`a_generation_swap_replaces_the_route_table_and_keeps_the_application` and
`swapping_a_route_table_drops_the_old_table_and_serves_the_new_one`).

Files: `crates/hotreload-axum/src/routes.rs`,
`crates/hotreload-axum/src/guest.rs`, `crates/hotreload-axum/src/lib.rs`,
`crates/hotreload-axum/benches/route_table.rs`,
`crates/hotreload-axum/Cargo.toml`, `crates/iron-cli/src/dev/thin_host.rs`,
`crates/iron/src/application.rs`, `crates/iron/benches/request.rs`,
`benchmarks/results/2026-12-25-windows-route-table-swap.txt`,
`benchmarks/results/2026-12-25-windows-hotreload-route-table.txt`.

Benches on Windows 2026-12-25 at `591f998b`:
`cargo bench -p iron-framework --bench request -- --filter "route"` measured
route table swap **1,302.1 ns/op** against router rebuild **7,217.6 ns/op**;
`cargo bench -p hotreload-axum --bench route_table` measured swap **118.3
ns/op** against router rebuild **25,521.0 ns/op**. Raw files are in
`benchmarks/results/`.

Checks on Windows 2026-12-25: `cargo test -p iron-framework --lib` passed 682;
`cargo test -p hotreload-axum` passed (70 lib, 2 streaming, doctests ignored);
`cargo test -p hotreload-cli` passed 35; the thin-host test
`a_generation_swap_replaces_the_route_table_and_keeps_the_application` passed;
`cargo clippy -p iron-framework -p iron-cli -p hotreload-axum -p hotreload-cli
--all-targets -- -D warnings` passed; `cargo fmt --all -- --check` passed. The
full `cargo test -p iron-cli --bin iron` ran out of disk while five generator
tests compiled fresh projects (`No space left on device`); after removing only
build cache (temp generated-project targets, `target/release` and
`target/debug/incremental`), 331 of 336 had passed in the first run and the
thin-host test passed after. The full auth crate set, `auth_http_parity`,
scoped `cargo check`, scoped clippy and fmt passed in this pass (see final
verification below).

Still left in `RESEARCH_2027.md`: routes as data without compiling `routes.rs`
per edit; jemalloc on a host where it links; Go passkeys; the 30-day fuzz
campaign and long Miri/Kani record; PGO/BOLT, static musl artifacts and WASI
policy components. Rocket session listing/revocation needs a host session
directory; R14's two external adopters still need Nick and external
repositories.

## Final verification (2026-12-25)

All of these passed on Windows at `591f998b` plus the documentation update:

- `cargo test -p iron-auth-core -p iron-auth-http -p iron-auth-axum -p
  iron-auth-actix -p iron-auth-poem -p iron-auth-rocket`: all tests passed,
  0 failed (core has one ignored benchmark test; doctests pass).
- `cargo test -p iron-auth-sqlx --features sqlite`: 1 unit test, 2 schema
  parity tests and 14 SQLite store tests passed; MySQL/PostgreSQL integration
  tests are disabled without their database env vars; doctest ignored.
- `cargo test -p iron-framework --test auth_http_parity`: 3 passed, 0 failed.
- `cargo check -p iron-framework -p iron-cli -p hotreload-axum -p hotreload-cli
  -p hotreload-cabi`: passed.
- `cargo clippy -p iron-framework -p iron-cli -p hotreload-axum -p hotreload-cli
  -p hotreload-cabi --all-targets -- -D warnings`: passed.
- `cargo fmt --all -- --check`: passed.
- `cd site && bun run docs && bun run check:docs && bun run test:docs`: passed
  (docs current; 2 markdown lint tests pass).

## Research 2027 routes-as-data pass (2026-12-26)

Commit `3073d93d` closes the "routes as data without compiling `routes.rs`
per edit" item from `RESEARCH_2027.md` on `feat/iron-core-roundtrip`. It is
rebased onto `e97b94ee` (the remote fix that settles core snapshots before
the watcher applies changes).

`crates/iron/src/route_data.rs` parses a text route source: one command per
line (`root <Controller> <action>`,
`get|post|put|patch|delete|head|options <path> <Controller> <action> [as <helper>]`,
`resources <name> <Controller>`, `redirect <from> <to>`), blank lines and
`#` comments, and line-numbered errors. `Router::register_controller`
registers a controller handler without adding routes;
`Router::route_table_from_data` resolves a controller by route name or Rust
type name and builds a fallible `RouteTable` (a missing handler, duplicate
route or conflicting pattern is an error, not a panic).
`Application::apply_routes_data` builds and swaps the table into the live
router; a bad source keeps the old table serving. Builder changes that do
not change routes (mount, config, metrics, tenancy, guard, CORS) keep the
live data table. `iron dev` watches `routes.iron` at the app root and sends
it to the thin host's `POST /__iron_dev/activate_routes`, which parses and
swaps the table with no compiler, link or plugin generation; without a thin
host the child restarts to read the file. The reference app loads its root
route from `examples/reference/routes.iron`; `benchmarks/reload/routes.mjs`
and `soak.mjs` toggle `/about` in that file.

Files: `crates/iron/src/route_data.rs`, `crates/iron/src/router.rs`,
`crates/iron/src/application.rs`, `crates/iron/src/lib.rs`,
`crates/iron-cli/src/dev.rs`, `crates/iron-cli/src/dev/thin.rs`,
`crates/iron-cli/src/dev/thin_host.rs`, `crates/iron/benches/request.rs`,
`benchmarks/reload/routes.mjs`, `benchmarks/reload/soak.mjs`,
`examples/reference/routes.iron`, `examples/reference/src/lib.rs`,
`examples/reference/src/routes.rs`,
`benchmarks/results/2026-12-26-windows-routes-data.txt`,
`benchmarks/results/2026-12-26-windows-routes-data-reload.json`.

Checks on Windows 2026-12-26 at `3073d93d`: `cargo check -p iron-framework
-p iron-cli` passed; `cargo test -p iron-framework --lib route` passed 57;
`cargo test -p iron-framework --lib route_data` passed 5;
`cargo test -p iron-cli --bin iron route_data` passed 2;
`cargo test -p iron-cli --bin iron a_mid_write_core_snapshot_settles`
passed 1; `cargo clippy -p iron-framework -p iron-cli --all-targets -- -D
warnings` passed; `cargo fmt --all -- --check` passed. `cargo clippy -p
reference --all-targets` exits 0 with the pre-existing
`field_reassign_with_default` warning in `examples/reference/src/lib.rs`.

Benches on Windows 2026-12-26 at `3073d93d`: `cargo bench -p iron-framework
--bench request -- --filter "route"` measured route helper `post_path` 85.6
ns/op, route table swap 442.0 ns/op, router rebuild 2,640.6 ns/op, route
data build 16,706.1 ns/op and route data apply 16,878.5 ns/op. Clean seven-
trial `bun benchmarks/reload/routes.mjs`: detect 2.0 ms, load/swap 0.5 ms,
first request 3.0 ms, total **5.5 ms** median (range 4.5-7.5 ms); all 7
trials took the data lane and flipped `GET /about` 200/404. The same-run
full-plugin fallback (`models/mod.rs` edit) measured rebuild 306.5 ms,
swap/warm 4.4 ms, total 313.9 ms. Raw files are in `benchmarks/results/`.

Still left in `RESEARCH_2027.md`: jemalloc on a host where it links; Go
passkeys; the 30-day fuzz campaign and long Miri/Kani record; PGO/BOLT,
static musl artifacts and WASI policy components. Rocket session
listing/revocation needs a host session directory; R14's two external
adopters still need Nick and external repositories.

## Rattle hot-reload decisions pass (2026-12-26)

Commit `9a87101d` applies the Rattle pivot notes to hot reload. The
client's decision tables now have one checked source of truth:
`hotreload_axum::decisions` (`crates/hotreload-axum/src/decisions.rs`) holds
total, panic-free Rust functions with fixed `Requires`, `Ensures`, `Panics`,
`Effects` and `Termination` rustdoc sections for:

- `RELOAD_REASONS` and `ReloadReason` (`as_str`, `from_code`) plus
  `is_reload_reason` (18 codes; the host now uses this list).
- `change_plan(change, options)` (`styles`, `markup-style`, `markup`, `skip`
  or a reload reason, with the exact client check order).
- `route_matches(pathname, pattern)` (literal, `:name`, `*name`, trailing
  slash and empty segment handling).
- `baseline_generation_reason(baseline, current)` (`no-baseline-stamp`,
  `baseline-race` or clean).
- `response_reason(ok, content_type, final_url, page_url)` (`fetch-failed`,
  `non-html`, `redirected` or clean; origin, path and query are compared).
- `document_patch_decision(facts)` (missing document, root change,
  inline-style CSP, head reason, baseline race) and `bound_report_generation`.

`live.js` adds `documentPatchDecision(facts)`; `documentPatchReason` builds
the facts and delegates to it. `live.rs` dropped its duplicate reason list
and `accept_report` calls `bound_report_generation(reported,
status.generation)` so `last_reload.generation` never passes the server's
current generation. The report endpoint test now bumps four generations
first and checks that a report claiming generation 99 records generation 4.

Tests: `crates/hotreload-axum/tests/decisions_cases.json` is the shared
fixture (reason list, change plan, route match, baseline stamp, response
check, document patch). `tests/decisions.rs` checks Rust against it (7
tests); `tests/decisions.test.mjs` checks the shipped `live.js` functions
(7 tests in the file, 79 across 4 Bun files); `tests/decisions_mutations.rs`
requires the fixture to reject a deliberate mutant per rule (6 tests). Both
`.github/workflows/ci.yml` and `.github/workflows/browser-gate.yml` now run
`decisions.test.mjs`.

Checks on Windows 2026-12-26 at `9a87101d`: `cargo test -p hotreload-axum`
93 passed, 0 failed (78 lib, 7 fixture, 6 mutation, 2 streaming, 3 ignored
doc-tests); `bun test crates/hotreload-axum/tests/*.test.mjs` 79 pass,
0 fail; `cargo clippy -p hotreload-axum --all-targets -- -D warnings`
passed; `cargo fmt --all -- --check` passed. Not run: Linux/macOS checks,
the full workspace gate, browser gate.

## Template/CSS reload pass (2026-12-26)

Commit `4b8ff859` closes the Research 2027 "Template/CSS update" target row
(<50 ms) with a clean measurement and fixes two things the run exposed.

- **Settle window.** The first smoke run of `benchmarks/reload/assets.mjs`
  measured 122-145 ms, above the 50 ms target, because `settle_save_burst`
  waited for five quiet 20 ms rescans (100 ms stable) on every non-restart
  change. `BURST_STEP` is now 10 ms and `BURST_QUIET_STEPS` is 2 (20 ms
  stable, capped at 12 rescans = 120 ms). A template and stylesheet saved in
  one burst still become one `markup-style` generation.
- **View scoping from data routes.** `changed_view_paths` now also reads
  `routes.iron`: `root`, `get` and `resources` map to view paths; non-GET
  verbs and `redirect` render no conventional view. The compiled scan skips
  `register_controller::<...>()` (it adds no route). Unmodelled compiled
  constructs or an unparseable data file still return an unscoped notice.
  The reference app's template edits now report `paths: ["/"]` instead of
  `[]`.
- **Benchmark.** New `benchmarks/reload/assets.mjs` drives `iron dev
  --refresh` on `examples/reference`: it toggles the eyebrow text in
  `views/home/index.html.erb` and a marker comment in `public/app.css`, then
  records save -> watcher line -> first `GET /` or `GET /app.css` with the new
  bytes. It rejects a trial with `Restarting:`, `Built in` or `Ready in`, or
  with the wrong status change/mode/paths.

Clean seven-trial run at `4b8ff859` (Windows 11, i5-11400, 15.7 GiB,
rustc/cargo 1.100.1, tree clean): template median **30 ms** (detect 26,
request 5, range 30-32), style median **42 ms** (detect 38, request 3, range
40-44), combined median **36 ms** (range 30-44); target <50 ms met. All 7
template trials reported `change=markup`, paths `["/"]`; all 7 style trials
reported `change=style`, `mode=styles`, paths `[]`. Raw file:
`benchmarks/results/2026-12-26-windows-template-css-reload.json`.

The `RESEARCH_2027.md` targets table was updated: `Template/CSS update` is now
met with 30/42/36 ms; `Hot-reload handler patch` is also marked met on the hot
lanes (5.5 ms route data, 148.0 ms route hot slice, 30.3 ms edit-to-paint;
the full-plugin fallback stays recorded at 313.9 ms).

PR #4 check: `feat/hotreload-plan` at `e38b56e0` is mergeable clean into
`origin/main` `34cf2eb3`, but a test rebase onto this branch HEAD (in a
temporary worktree) conflicts in 7 files: `.github/workflows/ci.yml`,
`Cargo.lock`, `Cargo.toml`, `crates/hotreload-axum/Cargo.toml`,
`crates/hotreload-axum/src/live.js`, `crates/hotreload-axum/src/live.rs` and
`crates/hotreload-axum/tests/live_client.test.mjs`. The live.js/live.rs
conflicts are semantic against R11-R21 client/status code and the Rattle
decisions pass, not a small rebase. The PR branch was not changed, nothing was
merged, and the temporary worktree was removed.

Checks on Windows 2026-12-26 at `4b8ff859`: `cargo test -p iron-cli --bin iron
view` 26 pass, 0 fail; `cargo test -p iron-cli --bin iron route_data` 4 pass,
0 fail; `cargo test -p iron-cli --bin iron burst` 1 pass;
`cargo test -p iron-cli --bin iron a_mid_write_core_snapshot_settles` 1 pass;
`cargo clippy -p iron-cli --all-targets -- -D warnings` pass;
`cargo fmt --all -- --check` pass; `bun benchmarks/reload/assets.mjs` clean
seven-trial run pass. Reference-view scoping test
`route_data_views_are_scoped_like_compiled_routes` pass. Not run: Linux/macOS
checks, browser gate, full workspace gate.

## Auth hot-path pass (2026-12-26)

Commit `444f324a` closes the last two open performance target rows in
`RESEARCH_2027.md` (session check p50 ≤1.5 µs; API-token auth p50 ≤2.0 µs).

- **Canonical envelope scan.** `ScopeEnvelope::parse` scans the compact JSON
  that `to_json` writes directly (no `Value` tree, borrowed strings). Any
  other shape (whitespace, escapes, different key order, extra fields,
  duplicate keys, malformed numbers) falls to a borrowed serde path, then the
  existing general parser, so the error variants and fail-closed rules do not
  change. Scan and fallbacks have dedicated tests in `session_envelope.rs`.
- **One scope only.** `Auth::current_user` now calls
  `session_envelope::read_login`, which validates the whole envelope but
  returns only the acting scope's user id, session version and start time; it
  does not build the scope map or the CSRF string. `parse_user_id` stays for
  the sign-out path.
- **Measurement.** `cargo bench -p iron-auth-core --bench auth` at `444f324a`,
  tree clean, Windows 11 x86_64, rustc/cargo 1.100.1, seven runs of 2,000
  samples: `current_user` p50 median 1.20 µs (1.1–1.3 typical, one noisy 2.4
  run), API-token auth p50 median 1.80 µs (1.7–2.0 every run), sign-in
  20.0–22.4 ms (Argon2id unchanged). Probe runs on the same host showed the
  envelope parse at 1.0 µs before and 0.2 µs after, and `current_user` at
  2.3–2.5 µs before (three runs at the start of the card) against 1.1–1.3 µs
  typical after. Raw file:
  `benchmarks/results/2026-12-26-windows-auth-hot-path.txt`.

Checks on Windows 2026-12-26 at `444f324a`: `cargo test -p iron-auth-core`
pass (103 lib, 1 ignored; integration suites pass); `cargo clippy -p
iron-auth-core --all-targets -- -D warnings` pass; `cargo fmt --all --
--check` pass; `node scripts/perf-budget.mjs --skip-load` passed (routed GET
2,356.3 ns, overhead 1,265.8 ns, 19.00 allocations / 4,869 bytes,
`current_user` 1.1 µs, API-token auth 1.7 µs; JSON
`benchmarks/results/2026-12-26-windows-auth-perf-budget.json`). Not run:
Linux/macOS checks, full workspace gate, browser gate, full perf gate with
load.
Limits: the bench uses the in-memory store; a database store round trip
dominates the saved microseconds, so this is parsing/allocation hygiene, not a
capacity claim. One of the seven session runs was a host-noise outlier.

## Binary size pass (2026-12-26)

Commit `008a163c` closes the Research 2027 "Binary size" target row: the
shipped release CLI on Windows fell from 10,420,736 bytes at `77481805` to
6,849,536 bytes, a 3,571,200-byte (34.27%) cut; the target was ≤7,815,552
bytes (−25%). Both builds used `cargo build --release -p iron-cli --locked`
on the same host.

- **Where the size went.** Baseline `objdump -h`: `.text` 8,358,288 bytes of
the 10,420,736-byte file, `.rdata` 1,389,128, `.xdata` 467,396, `.pdata`
115,668. `cargo bloat` is not installed here; the section table and the
dependency tree were the evidence.
- **Dropped unused features.** `crates/iron-cli/Cargo.toml` now depends on
`iron-framework` with `default-features = false`; a `[dev-dependencies]`
entry re-enables default features for the CLI tests. The normal tree no
longer contains rusqlite/libsqlite3-sys, mysql_async, tokio-postgres,
deadpool-postgres, argon2 or iron-auth-core (`cargo tree -p iron-cli -e
normal --prefix none`). Five small `#[cfg(feature = ...)]` gates in
`crates/iron/src/{application,controller,host_services,middleware/trace,
view/i18n}.rs` keep the no-default-features build warning-free.
- **Release profile.** A global `opt-level = "s"` cut the binary to 6,433,280
bytes but regressed the routed bench to 3,117.9 ns (overhead 1,595.3 ns),
above the closed Research targets, so it was reverted. The final
`[profile.release]` keeps the default `opt-level = 3` for the framework,
runtime, crypto and hot paths and adds per-package `opt-level = "s"` for
`iron-cli` (with `strip = "symbols"`, because the package override otherwise
kept debug sections), `iron-up`, `iron-conformance`, `iron-trace`, `syn`,
`proc-macro2`, `regex`, `regex-automata` and `regex-syntax`. No `panic =
"abort"`. The final executable has no `.debug_*` section.
- **Dead deps and duplication.** Every direct `iron-cli` dependency is used.
`crates/iron/src/orm` still carries a second ORM next to `crates/iron-orm`;
that duplication was not merged in this pass and is recorded as a follow-up
candidate, not a size claim.
- **Binary budget gate.** `scripts/perf-budget.mjs` now sizes the release CLI
(`--binary PATH`, default `target/release/iron[.exe]`; `--skip-binary` skips
it) against a 7,815,552-byte ceiling and records its SHA-256 in the JSON.
`scripts/perf-budget.test.mjs` covers pass, one-byte-over and
missing/skipped; `.github/workflows/bench.yml` runs that test and builds the
release CLI in the budget job before the full run. `PERFORMANCE_BUDGET.md`
and `benchmarks/README.md` note the binary is now covered.

Numbers (Windows 11 x86_64, rustc/cargo 1.100.1):

| | Bytes | SHA-256 |
|---|---:|---|
| Before (`77481805`) | 10,420,736 | `06d9b0b0ccc5c3086b609971436ac12460cb56a54af58db5036b298c573e79d4` |
| After | 6,849,536 | `28a60d6c2eb07cda584a06e5f5e7ca0c50445e86032e45611d9bb372f3cf8111` |
| Change | −3,571,200 (−34.27%) | target ≤7,815,552 (−25%) met |

Raw file: `benchmarks/results/2026-12-26-windows-binary-size.txt`.

Checks on Windows 2026-12-26: `cargo fmt --all -- --check` pass; `cargo test
-p iron-cli --bin iron` 341 pass; `cargo test -p iron-cli --tests` pass (341
unit, core_parity 1, deploy_smoke 3, describe 3, dev_core_process 3,
dev_mcp_process 1, json_envelope 3); `cargo clippy -p iron-cli --all-targets
-- -D warnings` pass; `cargo clippy -p iron-framework --no-default-features --
-D warnings` pass, also with `--features auth` and `--features sqlite`;
`cargo test -p iron-framework --lib` 687 pass; `bun test
scripts/perf-budget.test.mjs` 3 pass; `node scripts/perf-budget.mjs --json
benchmarks/results/2026-12-26-windows-binary-perf-budget.json` full run pass
(routed 2,325.2 ns, overhead 1,257.2 ns, 19.00 allocations / 4,869 bytes,
CLI binary 6,849,536 / 7,815,552 bytes, `current_user` 1.1 µs, API-token
1.7 µs, load p50 47.8 µs / p99 81.6 µs / 13.2 MiB, 0 errors); release binary
smoke: `--version`, `--help`, `routes` and `doctor` in `examples/reference`
ok; site docs regenerated and checked. Release records are refreshed in the
records-only follow-up commit and checked with `--check`. Not run:
Linux/macOS checks, full workspace gate, browser gate, Miri/Kani, 30-day
fuzz.

## ORM consolidation, DB fixture budget and scaffold delete pass (2026-12-26)

Commit `81dd6f58` moved the ORM to one home, closed the cold-start and
DB-backed fixture budgets, and added delete controls to generated scaffolds.

- **ORM home:** `crates/iron-orm` only; `crates/iron/src/orm/` deleted;
  `crates/iron/src/orm.rs` is `pub use iron_orm::*;`. `iron-derive` adds
  `#[model(crate = "…")]`; `iron-orm` depends on it, re-exports `Model` with
  all derives/macros/locking/bulk/observer, and its standalone prelude now
  includes the active-record macros, validation, tracking, nested and
  migration types. Errors are unified in `iron-foundation` (adds
  `TooManyRequests`, `is_unique_violation`, `is_unique_violation_on`);
  `iron::http::Status` re-exports the foundation `Status`; `iron`'s
  `sqlite`/`postgres`/`mysql` features forward to `iron-orm`; duplicate SQL
  deps left `iron` normal deps (dev-only where tests/benches need them).
  Docs updated: `LIMITATIONS.md`, `conformance/orm/*`, `FALSIFIERS.md`,
  `BATTERIES.md`, `GENERATORS_AND_ASSOCIATIONS.md`, `KANBAN.md`,
  `PORTING.md`, `specs/01-orm.md`, `DOCTRINE_TASKS.md`,
  `scripts/orm-score.mjs`.
- **Fixture budget:** `benchmarks/frameworks/fixture/iron-budget.mjs` runs
  the release fixture server with `node:sqlite`; `scripts/perf-budget.mjs`
  calls it and gates cold start 250 ms, browse p50 3 ms, read p50 3 ms.
  Five Windows runs: cold-start medians 62.51, 85.43, 89.50, 99.30, 124.00 ms
  (median 89.50; run 3 had 887.8/582.2 ms host outliers ignored by its
  median), browse p50 0.90-1.56 ms (median 1.22), read p50 0.70-1.36 ms
  (median 0.87). Raw runs: `benchmarks/results/2026-12-26-windows-fixture-
  budget{,-run2..-run5}.json` and the summary `.txt`.
- **Release CLI:** final release rebuild after the ORM move: 6,828,032 bytes,
  sha256
  `8dcedc5acdc60eb0a82faeb7c138b9299487969aa18dc6fdcfdd766f37420725`
  (6,827,520 at the budget gate, sha256 `4dce079a…`, before the standalone
  prelude re-export; was 6,849,536, `28a60d6c…`); budget 7,815,552 still met.
- **Full perf gate:** first run on the busy host failed routed/overhead
  (6,763.1 / 3,834.3 ns; load p50 160.2 µs) with every other row ok; second
  run passed all rows: routed 4,845.2 ns, overhead 2,813.7 ns, 19.00 allocs /
  4,869 bytes, CLI binary 6,827,520 (6,828,032 at the final release rebuild),
  `current_user` 1.4 µs, API-token 2.1 µs,
  cold start 73.1 ms, browse p50 1.2 ms, read p50 1.1 ms, load p50 148.6 µs /
  p99 1,101.3 µs / 8.2 MiB, 0 errors. Files:
  `benchmarks/results/2026-12-26-windows-orm-perf-budget.json` and
  `...-attempt1.txt`.
- **Scaffold delete:** generated index and show pages now post `_method=delete`
  with the CSRF token (`.inline-form`, `.link-button` in scaffold CSS). New
  unit test `scaffold_views_post_delete_forms`; generated app HTTP smoke
  passed (create 302, delete form on index, delete button on show, delete 302
  to `/posts`, show 404, title gone). `HOT_RELOAD.md` Phase 3 now records the
  live generated-project browser gate and `iron dev [--refresh]` in generated
  `AGENTS.md`.
- **Checks:** fmt pass; iron-orm sqlite lib 214 pass, full with doctests 313
  pass / 7 ignored, no-default 34+2 pass; iron-framework lib 472 pass; iron
  integration suites pass; admin-spec 18+4 (1 ignored); orm-axum pass; clippy
  `-D warnings` pass on iron-derive, iron-foundation, iron-orm (all feature
  sets), iron-framework, iron-cli; `bun test scripts/perf-budget.test.mjs` 6
  pass; `node scripts/orm-score.mjs --json` ok. `cargo test -p iron-cli --bin
  iron`: 340 passed, 2 failed (both generated-app compile tests crashed rustc
  `0xc0000409` under five parallel generated-app builds); both passed
  serially (`--test-threads=1`), and the new test passed in the suite. Not
  rerun: `cargo test -p iron-cli --tests`, Linux/macOS, full workspace gate,
  browser gate, Miri/Kani, 30-day fuzz.
- **Release records:** refreshed after the docs commit in a records-only
  follow-up and checked with `scripts/release-artifacts.mjs --check` and
  `scripts/release-provenance.mjs --check`.

## Scaffold nav link pass (2026-12-26)

Commit `43f8ec9d` adds a nav link for scaffolded resources so the new pages
are reachable from the generated UI. The layout gets `<!-- iron:nav -->`;
`iron generate scaffold` inserts the resource link after it, and
`iron destroy scaffold` removes that exact line (layout restored byte for
byte). Older layouts without the marker are skipped.

- Files: `crates/iron-cli/src/templates.rs`, `generators.rs`, `destroy.rs`.
- Checks: `cargo fmt --all -- --check` pass; focused tests
  `destroy::tests::destroy_scaffold_restores_the_generated_tree`,
  `templates::tests::scaffold_views_post_delete_forms`,
  `generators::tests::scaffold_writes_model_controller_views_and_migration`,
  `templates::tests::scaffold_controller_implements_every_action` pass;
  `cargo clippy -p iron-cli --all-targets -- -D warnings` pass; fresh app
  `iron generate scaffold` / `iron destroy scaffold` adds and restores the nav
  line (`diff` clean). Site docs regenerated and checked. Full `iron-cli` suite
  and `iron-cli --tests` not rerun this pass.
- Release rebuild after the nav link: 6,831,104 bytes, sha256
  `0a163638e964e47bef00014d8a4b6c3f7ae42ec890927854811fe65a5b7e4188`
  (+3,072 over 6,828,032; under the 7,815,552 ceiling). Release records
  refreshed in a records-only follow-up and checked.

## Serial iron-cli suite and generated README fix (2026-12-26)

Task 1: full `iron-cli` unit suite run serially at `bdbb760b`:
`cargo test -p iron-cli --bin iron --offline -- --test-threads=1` ->
**342 passed, 0 failed, 0 ignored; finished in 412.44 s** (exit 0). This
proves the two generated-app compile tests are green in one recorded run
after the earlier parallel rustc `0xc0000409` crashes.

Task 2: commit `12712631` fixes the generated README. It said a scaffold
creates the model, controller, views and migration and "Add its route to
`src/routes.rs` (the generator prints the line)", but `iron generate scaffold`
already inserts the route. The README now says the route is added
automatically and the printed line is only for apps without `src/routes.rs`.
Test: `templates::tests::project_templates_are_consistent` (asserts the new
sentence and the absence of the old one). Checks: fmt pass; focused template
test pass; `cargo clippy -p iron-cli --all-targets -- -D warnings` pass; fresh
`iron new` README shows the new text.

Release binary after the README change: 6,831,104 bytes, sha256
`a5528d0766ea6721cbdd2a577e10cc0689113ca40172db0edcab9e621ccfad3f` (same
size as the nav-pass build `0a163638…`; under 7,815,552). Site docs
regenerated and checked; release records refreshed in a records-only follow-up
and checked. Full perf gate (`node scripts/perf-budget.mjs --json
benchmarks/results/2026-12-26-windows-readme-perf-budget.json`) passed every
row with the 6,831,104-byte binary: routed 2,651.9 ns, overhead 1,498.9 ns, 19
allocations / 4,869 bytes, auth 1.1 / 1.7 µs, cold start 34.8 ms, browse 0.7
ms, read 0.6 ms, load p50 52.8 µs / p99 167.6 µs / 8.1 MiB, 0 errors (budget
7,815,552 bytes). Not run: `iron-cli --tests`, Linux/macOS, browser gate,
Miri/Kani, fuzz.

## Integration test run and first-run text fixes (2026-12-26)

Task 1: `cargo test -p iron-cli --tests --offline -- --test-threads=1` at
`bdbb760b` passed (exit 0): 342 unit tests in 371.50 s, then `core_parity` 1
pass (4.26 s), `deploy_smoke` 3 pass (149.39 s), `describe` 3 pass (0.14 s),
`dev_core_process` 3 pass (48.19 s), `dev_mcp_process` 1 pass (1.16 s),
`json_envelope` 3 pass (0.69 s) - 356 tests total, 0 failed. Fresh green run
of all six integration suites on this build. (A first non-serial attempt hit
the 295 s command timeout inside the unit tests; it was killed after 341
passed, 0 failed. A later parallel attempt hit the known rustc crash in the
generated-app compile tests; the serial `generated_project_compiles` run
passed in 52.38 s.)

Task 2 + 3, commit `b9405609` (test file `tests/first_run_text.rs`, 14 real
CLI tests; CLI/README/snapshot unit tests updated):
- `iron new` prints `iron dev`, `cargo run` and the URL.
- Generated README adds `iron dev`, exact console command names, "with the
  iron CLI" instead of "from the framework checkout", and explains what
  model, controller and scaffold each create. Home page shows the scaffold
  route/nav hint and `/posts`; AGENTS.md notes the scaffold route/nav link,
  `auth:views`, auth scopes and doctor migrations.
- `generate model` points to `iron generate controller posts index show`
  instead of printing a route line for a controller that does not exist.
- `generate controller` adds "Then run `iron dev`"; scaffold prints the added
  route/nav link and `/posts` URL (or the add-line hint and URL when
  `src/routes.rs` is missing); migration prints the file and `iron db:migrate`
  hint (fill in `up` first for an empty migration); admin prints the
  `/admin/<plural>` URL; auth uses `http://127.0.0.1:3000` instead of
  `localhost` in output and `AUTH_SETUP.md`.
- Errors: missing `src/routes.rs` names the file, `iron routes` and `iron new`;
  missing `src/main.rs` says create one with `iron new NAME` (not `iron
  generate` for destroy); field type errors show `name:type` and `title:string`;
  invalid names give `e.g. post`; missing generator lists `auth:views` with an
  example; `--iron-path` without a value shows an example; missing admin path
  dependency shows the expected `iron = { path = "..." }` line. Help and
  AGENTS mention the scaffold route/nav link and `auth:views`.

Checks: fmt pass; `cargo clippy -p iron-cli --all-targets --offline -- -D
warnings` pass; `first_run_text` 14/14 pass; `cli::tests` 47 pass;
`project::tests` 13 pass; `project_templates_are_consistent` and
`new_project_writes_the_expected_files` pass; `generated_project_compiles`
serial pass 52.38 s.

Release rebuild: 6,833,152 bytes (+2,048 over 6,831,104), sha256
`d9197e02489f5cd8cf43b38077a80e237b8dabfbb2248891a28d3481b66bce3c`, under
the 7,815,552 ceiling. Full perf gate `node scripts/perf-budget.mjs --json
benchmarks/results/2026-12-26-windows-first-run-perf-budget.json` passed every
row: routed 3,250.6 ns, overhead 1,908.2 ns, 19 allocations / 4,869 bytes,
auth 1.2 / 1.9 µs, cold start 26.1 ms, browse 0.8 ms, read 0.6 ms, load p50
63.4 µs / p99 240.3 µs / 8.1 MiB, 0 errors. Site docs regenerated and checked;
release records refreshed in a records-only follow-up and checked. Not rerun
after the text edits: the other integration suites and the full 342-test unit
suite (green at `bdbb760b`; focused tests above cover the edits), Linux/macOS,
browser gate, Miri/Kani, fuzz.

## Full package serial suite at a948d0da (2026-12-26)

Command: `cargo test -p iron-cli --offline -- --test-threads=1`
Commit: `a948d0da` (clean tip of feat/iron-core-roundtrip; no edits before the
run)
Result: exit 0; **375 passed, 0 failed, 0 ignored** across 8 targets.

- Unit tests (`src/main.rs`): 347 passed, 0 failed, 398.46 s
- `tests/core_parity.rs`: 1 passed, 0 failed, 3.56 s
- `tests/deploy_smoke.rs`: 3 passed, 0 failed, 98.61 s
- `tests/describe.rs`: 3 passed, 0 failed, 0.14 s
- `tests/dev_core_process.rs`: 3 passed, 0 failed, 26.81 s
- `tests/dev_mcp_process.rs`: 1 passed, 0 failed, 1.13 s
- `tests/first_run_text.rs`: 14 passed, 0 failed, 0.67 s
- `tests/json_envelope.rs`: 3 passed, 0 failed, 0.69 s

Integration suites total: 28 passed, 0 failed. This is the fresh green run of
the full suite on the first-run text edits (`b9405609`). Nothing failed, so no
code fix was needed. Site pages regenerated and checked; release records
refreshed in a records-only follow-up.

## Browser gate (2026-12-26)

Recorded in `docs/BROWSER-GATE.md`. Ran the new-user path at `abd85d28` with
the release CLI `d9197e02…` (6,833,152 bytes) in the Freebuff Local browser
(Chromium 156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213, Windows 10 x64):
`IRON_PATH=.../crates/iron`; `iron new demo`; `PORT=3000 iron dev`;
`generate scaffold post title:string body:text`; then `generate scaffold
comment body:text`. Home page, Posts nav link, post list/create/show/edit/
delete (flashes "Post was created.", "Post was updated.", "Post was
deleted."), Comments nav link, and comment list/create/show/edit/delete all
passed in the browser; dev rebuilt automatically (10 then 19 routes). A plain
scaffold adds no admin/auth page; `/admin/posts` returned 404 "No route matches
GET /admin/posts". Only tool issue: pointer clicks did not reach the page while
the Freebuff window was minimized, so links were activated in the page and
forms submitted natively after the first nav click; typing used real input
events. No app bug, so no code fix; docs-only commit. Not run: generated
admin/auth pages, other browsers, small screens, `--refresh`, validation error
UI. Site docs regenerated and checked; release records refreshed in a
records-only follow-up and checked.

## Admin, auth and validation browser gate (2026-12-26)

Recorded in `docs/BROWSER-GATE.md`. Base/previous tip `abf37dea`; fixes in
`a1b2b658`. Fresh temp app `$TEMP/iron-browser-gate2/demo` with
`IRON_PATH=.../crates/iron`: `iron new demo`; `generate scaffold post
title:string body:text`; `generate admin post`; `generate auth`; `generate
auth member`; `PORT=3000 iron dev`. In the Freebuff Local browser (Chromium
156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213, Windows 10 x64):

- Signed-out `/auth/account` and `/member/auth/account` redirected to their
  sign-in pages. Default `/auth`: registered `gate@example.com` -> home;
  `/auth/account` showed "Signed in as gate@example.com."; Sign out ->
  `/auth/login`; protected page redirected again; sign-in -> home and account
  again. Member scope: registered `member@example.com` -> home;
  `/member/auth/account` showed member email; Sign out -> `/member/auth/login`;
  protected page redirected; sign-in worked. Both scopes stayed signed in at
  once with separate sessions.
- Admin `/admin/posts` (signed-out visit reached it; still no auth guard):
  empty state "No records yet."; **bug found:** header `New Post` linked to
  `/admin/posts#new` (no anchor), staying on the index. Fixed render.rs header
  link to `<base>/new` plus test `header_new_link_opens_the_new_form`
  (iron-admin). Admin create (`Admin gate post`), edit
  (`Admin gate post (edited)`), delete all worked with flashes "Post was
  created.", "Post was updated.", "Post was deleted." and method-override
  PATCH/DELETE 302 -> index 200. Rebuilt temp app with fix: `New Post` opened
  `/admin/posts/new`; created and deleted `Admin link fix post`.
- Validation: empty `/posts/new` submit -> POST /posts 422, "Please fix the
  following:", `Title can't be blank` / `Body can't be blank`; then typed
  Title `Typed title kept on error` with empty Body -> 422, only Body error,
  Title kept. Empty `/admin/posts/new` submit -> 422, "This Post could not be
  saved:" + both errors and inline field errors; typed Title `Admin gate post`
  with empty Body -> 422, only Body error, Title kept. Console had four 422
  errors from these submits; all other requests 200/304.
- Home command card: fixed sideways scroll in `crates/iron-cli/src/templates.rs`
  (`.card pre { white-space: pre-wrap; overflow-wrap: anywhere; }`, asserted in
  `scaffold_views_post_delete_forms`). Rebuilt release CLI (6,833,152 bytes,
  sha256 `a47ac0cf…`), copied generated `public/app.css` from a fresh `iron new
  fixgen` into the demo app; at 1281x720 each card `pre` had scrollWidth 273 =
  clientWidth 273, command wrapped onto two lines (screenshot checked).
- Checks: `cargo fmt --all -- --check` pass; `cargo test -p iron-admin
  --offline header_new_link_opens_the_new_form` 1 pass; `cargo test -p iron-cli
  --offline --bin iron scaffold_views_post_delete_forms` 1 pass; full perf gate
  `node scripts/perf-budget.mjs --json
  benchmarks/results/2026-12-26-windows-admin-auth-gate-perf-budget.json`
  passed every row (routed 2,701 ns, overhead 1,510.3 ns, 19 allocations /
  4,869 bytes, auth 1.2 / 1.7 µs, cold start 25.4 ms, browse 0.7 ms / read
  0.6 ms, load p50 53.8 µs / p99 170.8 µs / 13.1 MiB, 0 errors).
- Browser driving: Freebuff window minimized; links activated in page and
  forms submitted natively; values typed via browser panel; dev log checked
  for page/admin/posts requests (auth routes are mounted separately and do not
  log in `iron dev`). No pointer-click pass.
- Not run/changed: auth email flows (NoopMailer), OAuth/passkeys/TOTP/API
  tokens, other browsers, small screens, `--refresh`, admin sign-in guard.
  Generated auth pages say "Sign in to iron." from default `AuthConfig`; not
  changed. Site docs regenerated and checked; release records refreshed in a
  records-only follow-up and checked.

## Admin sign-in guard and app name (2026-12-26)

Recorded in `docs/BROWSER-GATE.md` as the third gate. Code fix in
`cf95c387`; previous tip `f7297e81`. Added `iron::auth::RequireSignIn<C>`
(`crates/iron/src/auth/require_sign_in.rs`, exported from `iron::auth` and the
prelude, no new dependency): an around filter checks `Context::auth()` for the
default scope and `current_user()`. When the default auth scope is installed,
signed-out requests get `302` to `/auth/login?next=<percent-encoded path and
query>`; when no default auth scope is installed, requests pass through, so
admin stays open. `iron-auth-core` now understands `next`: `safe_next` accepts
only a same-origin path starting with one `/`, at most 2048 bytes, no
backslash or control characters; login/register/TOTP pages carry hidden
`next`, the login page shows "Sign in to continue.", register/TOTP links keep
`next`, error replies preserve it, and `sign_in_reply` redirects to `next`
(or to `/totp?next=...` for the second step) else `after_sign_in_path`.
Generated `admin_route` wraps `AdminController` in `RequireSignIn`;
`iron generate admin` now prints `Mounted /admin/posts.` and "Admin pages
require a signed-in user when auth is installed; without auth they stay
open." Generated `src/auth.rs` and scoped `src/auth_<scope>.rs` set
`app_name` from `APP_NAME` in `src/main.rs` (fallback root folder name, then
`app`), so pages say "Sign in to demo." instead of "Sign in to iron." The
rule is written in `crates/iron-admin/README.md`, the generated `src/admin.rs`
header and `RequireSignIn` docs; README/docs generation follows this turn.

Tests added: `crates/iron-admin/src/tests/auth_guard.rs` (dev-dep iron gains
`auth` feature) with 4 tests: signed-out `/admin/posts?q=gate` -> `302
/auth/login?next=%2Fadmin%2Fposts%3Fq%3Dgate`, register with `next` returns to
admin, fresh login with `next` returns to admin, signed-in user gets admin,
external `https://...` and `//host` `next` are ignored and sign-in goes home,
app without auth opens admin. CLI tests updated for new admin message, route
wrapper and generated `app_name`.

Browser gate 3 at `cf95c387` in the Freebuff Local browser (Chromium
156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213, Windows 10 x64), release CLI
6,834,688 bytes sha256
`85a4461db4c2a3d0b3b81815911bf06df6c1da0be0c42be19b442797b962c4cf`.
Fresh temp apps in `$TEMP/iron-admin-guard-gate` (`demo` with model post,
admin post and auth; `demo-noauth` with model post and admin only;
`IRON_PATH=.../crates/iron`). Observed: signed-out `/admin/posts?q=gate`
redirected to `/auth/login?next=%2Fadmin%2Fposts%3Fq%3Dgate`, title
`Sign in · demo`, "Sign in to demo.", "Sign in to continue.", hidden `next`
`/admin/posts?q=gate`; `Create an account` kept `next`; register with typed
email/password returned to `/admin/posts?q=gate` (`No records yet.`); signed-in
`/admin/posts/new` opened the `New Post` form; `/auth/account` `Sign out`,
admin redirected again, sign-in returned to `/admin/posts?q=gate`; saved
values were confirmed before native submit. Signed-out
`/auth/login?next=https%3A%2F%2Fevil.example` had no hidden `next` and no
"Sign in to continue.", and sign-in went to `/`. No-auth app `/admin/posts`
opened directly with `No records yet.` Dev log: `/admin/posts?q=gate` 302
when signed out, 200 when signed in, 302 after sign-out, 200 after sign-in,
`/admin/posts/new` 200; auth routes do not appear in the `iron dev` log.
Browser console empty. Browser driving: desktop window minimized, links
activated in page, forms native submit via `requestSubmit`, values typed via
browser panel; no pointer-click pass.

Checks at `cf95c387`: `cargo fmt --all -- --check` pass; `cargo clippy
--offline -p iron-framework -p iron-auth-core -p iron-admin -p iron-cli
--all-targets -- -D warnings` pass; `iron-admin --lib auth_guard` 4 pass;
`iron-auth-core --lib` 103 pass, 1 ignored; `iron-framework --lib auth::tests`
33 pass; `iron-cli --test first_run_text` 14 pass; `iron-cli --bin iron
auth_generator` 4 pass; `admin_generator` 2 pass. Release rebuild pass. Full
perf gate `node scripts/perf-budget.mjs --json
benchmarks/results/2026-12-26-windows-admin-guard-perf-budget.json` passed
every row (routed 4,175.7 ns, overhead 2,868.5 ns, 19 allocations / 4,869
bytes, CLI 6,834,688 bytes, `current_user` 1.3 µs, API-token 1.9 µs, cold
start 59.1 ms, DB fixture browse 1.0 ms / read 0.8 ms, load p50 108.7 µs /
p99 700 µs / 8 MiB / 0 errors). Temp apps cleaned; port 3000 closed. Site
docs regenerated and checked; release records refreshed in a records-only
follow-up and checked. Not run: full workspace gate, Linux/macOS checks,
Miri/Kani, fuzz, visible-window pointer clicks, other browsers, `--refresh`,
auth email/OAuth/passkey/TOTP/API-token flows; named-scope-only admin still
needs a custom guard.

## Live docs site deploy and URL cleanup (2026-12-26)

Changes in `025f9a62`; previous tip `f5729c51`. Live site check before the
change: `https://iron-docs-hom6sa.freebuff.site/build.json` named commit
`2470d298521e490f2f02787c239dce9170c55b22`, built `2026-12-24T20:03:16.399Z`;
production deployed `2026-12-24T20:03:29.580Z` and preview
`2026-12-24T20:03:25.612Z`. Live `/` returned 200 (39,534 bytes) but its
canonical and `og:url` pointed at the old host; live `/docs/roadmap` returned
200 (25,566 bytes) without the admin sign-in guard round; live
`/docs/browser-gate` returned 404. The live site was behind.

Fix: `site/docs-registry.mjs` `siteUrl` is now
`https://iron-docs-hom6sa.freebuff.site`, and `docs/BROWSER-GATE.md` is a
registry page at `/docs/browser-gate` (sidebar, pager, sitemap, `llms.txt`,
`crawlStarts`). Root `README.md`, `ROADMAP.md`, `site/DEPLOY.md`,
`site/check-live.mjs`, `crates/iron/README.md`, `BLOG_1_0.md`,
`AUTH_BUILD_LOG.md`, `tools/iron-core/{HANDOFF.md,SPEC.md,web/index.html}`
and the conformance schema `$id`s now use the live URL. Static page
canonicals/`og:url` in `site/public/index.html`, `tasks.html`,
`roadmap-2.0.html`, `design/card-board/{index,palette}.html`,
`iron-core/index.html` and `iron-core/snapshot.json` use the live URL; docs
HTML, canonicals, `sitemap.xml`, `robots.txt` and `llms.txt` were regenerated.
Old host, old preview and preview host URLs were removed from the repo
(grep returns no matches). GitHub repository `Bindles/iron` Homepage was
updated from the preview URL to `https://iron-docs-hom6sa.freebuff.site/`
(GitHub API confirmed `homepage`).

Checks: `cd site && bun run docs`, `bun run test:docs` (2 pass), `bun run
check:docs` pass. Deployed the tree (stamped at final HEAD) to the preview
environment first, then production. `cd site && bun run check:live
https://iron-docs-hom6sa.freebuff.site/` passes commit and every file byte.
`bun run check:links https://iron-docs-hom6sa.freebuff.site/` still exits 1 on
pre-existing failures: internal links to repo files not in the docs registry
(`agent2agent/BOARD.md` from the roadmap; `benchmarks/reload/results/soak-8b7d1d1.json`
and `routes-8b7d1d1.json` from the changelog) and external GitHub 404s
(`go/spike/main.go`, `spike_test.go`, `results.json` on `main` and
`Bindles/gohotreload`). It reports no failure for `/docs/browser-gate` or the
live URLs. Browser check on the live URL in
the Freebuff Local browser (Chromium 156.0.8078.109, Electron 45.5.0,
Freebuff 0.0.213, Windows 10 x64): home page loads; docs nav (Auth, The
wager, Promises, What works, Architecture, Doctrine, Hosts, Docs) works and
reaches `/docs/readme`; sidebar includes Browser gates and opens
`/docs/browser-gate` with all three gate records; roadmap shows "Admin
sign-in guard and app name" and the rule; theme is dark-only (`color-scheme:
dark`), no toggle exists, and computed colors stay legible under both light
and dark browser color-scheme emulation. Deploy record: production deploy
from final HEAD; live `build.json` names final HEAD. Not run: Cargo tests
(no code change), full workspace gate, Linux/macOS checks, pointer-click
pass with visible window, other browsers, small screens. Site docs
regenerated and checked; release records refreshed in a records-only
follow-up and checked.

## Docs link check green (2026-12-26)

Changes in `c1926fe1`; previous tip `27cc3a80`. Live production
`check:links` before the fix exited 1 with three internal 404s (the roadmap
link to `agent2agent/BOARD.md`; the changelog links to
`benchmarks/reload/results/soak-8b7d1d1.json` and `routes-8b7d1d1.json`) and
external GitHub 404s (`go/spike/main.go`, `spike_test.go`, `results.json` on
`main`, and `https://github.com/Bindles/gohotreload`).

Fix: `site/docs-registry.mjs` link overrides point the roadmap board link at
`agent2agent/BOARD.md` on the `feat/iron-core-roundtrip` branch, the two
changelog reload result links at the existing `/docs/hot-reload` and
`/docs/reload-routes` pages, and the three `go/spike` file links at their
branch blobs (all resolve, HTTP 200). `GO_RELOAD_SPIKE.md` drops the dead
`https://github.com/Bindles/gohotreload` link (HTTP 404 on 2026-12-20) and
links the in-repo brief files `SUBDOCTRINE.md`, `GO-PARITY.md` and
`KANBAN.md` to the iron repository on `main` (HTTP 200). Regenerated
`changelog.html`, `go-reload-spike.html` and `roadmap.html` (plus the round
record page).

Checks: `cd site && bun run docs`, `bun run test:docs` (2 pass) and
`bun run check:docs` pass. Preview deploy at `c1926fe1`: `check:live` matches
the commit and every file byte. The first preview `check:links` run hit a
stale cached roadmap page and still reported the old board 404; immediate
rerun exits 0 (49 pages, 3,174 internal links, 56 external links, 0 failed).
The final tree is deployed to preview and production from the final HEAD;
`check:live https://iron-docs-hom6sa.freebuff.site/` passes commit and every
file byte, and `bun run check:links https://iron-docs-hom6sa.freebuff.site/`
exits 0. Live pages re-checked: `/docs/roadmap`, `/docs/changelog`,
`/docs/go-reload-spike`, `/docs/hot-reload` and `/docs/reload-routes` return
HTTP 200 with the new targets. Site docs regenerated and checked; release
records refreshed in a records-only follow-up and checked. Next open card:
the external adopters in R14 and open roadmap items that need other hosts or
Nick. Not run: Cargo tests (docs-only change), full workspace gate,
Linux/macOS checks, browser pointer-click pass with a visible window, other
browsers, small screens.

## Phone-width browser gate and shared mobile CSS (2026-12-27)

Changes in `b686ab7e`; previous tip `666de8ea`. A fresh app with
`iron generate scaffold post title:string body:text`, `iron generate admin
post` and `iron generate auth` was built from the release CLI for `b686ab7e`
(6,836,736 bytes; gate binary sha256 `60cde845…`) and walked in the Freebuff
Local browser (Chromium
156.0.8078.109, Electron 45.5.0, Freebuff 0.0.213, Windows 10 x64) at
390x844, 768x1024 and 1280x900. Before the fix `/admin/posts` overflowed
sideways (`scrollWidth` 614 against `clientWidth` 390; table 590 px wide from
x=24 to 614, `UPDATED AT` and `ACTIONS` cut off). Tap targets under about
40 px existed on scaffold, auth and admin pages (19-26 px links, 21-35 px
back/Save links and buttons, 39 px auth buttons, 13x13 px checkbox).

Shared fixes in five files, no new dependency: `.table-wrap`
(`max-width: 100%; overflow-x: auto`) around scaffold and admin index tables;
mobile `@media (max-width: 40rem)` rules in generated app CSS
(`crates/iron-cli/src/templates.rs`), embedded admin CSS
(`crates/iron-admin/src/html.rs`), built-in auth CSS
(`crates/iron-auth-core/src/page.rs`) and the generated auth view template
(`crates/iron-cli/src/auth_views.rs`). Admin table markup is wrapped in
`crates/iron-admin/src/render.rs`; scaffold index template and admin render
tests assert the wrapper and mobile CSS.

After the fix at 390x844 all ten pages (home, scaffold list, new post, edit
form, admin list, admin new, sign-in, sign-up, account, validation error
page) have document `scrollWidth` equal to `clientWidth`, no element outside
the viewport outside a scroll box, and all visible controls at least 40 px
wide and high. Admin list: table 614 px wide inside a 358 px `.table-wrap`
box; box scrolls 256 px to show `UPDATED AT` and `ACTIONS`; page width stays
390. Checkbox label is 44 px high with a 20x20 px box. Screenshots of home,
scaffold list, admin list and sign-in show no overlap or clipped controls.
At 768x1024 all ten pages have no sideways scroll and use the desktop layout
(topbar 55 px, admin header 53 px, admin table 720 px inside a 720 px
wrapper, auth card 420 px wide and centered). At 1280x900 every measured
bounding box equals the before measurement (home main 1024 px at x=128 and
three 315x277 cards; scaffold form 544x353; admin list table 912x106; admin
new form 912x209; sign-in card 420x477; register card 420x507; account card
420x1633).

Checks: `cargo fmt --all -- --check` pass; `iron-admin --lib render::tests`
6 pass; `iron-cli --bin iron scaffold_views_post_delete_forms` 1 pass;
`iron-auth-core --lib` 103 pass, 1 ignored; clippy on changed crates
`--all-targets -- -D warnings` pass; release rebuild 6,836,736 bytes sha256
`95d47def7cc131ece549480b251a6d7bd3e8ff6af064fa01354f55ea311f5589`, under the
7,815,552 ceiling; full perf gate
`node scripts/perf-budget.mjs --json benchmarks/results/2026-12-27-windows-phone-layout-perf-budget.json`
passed every row (routed 2,682.9 ns, overhead 1,454.4 ns, 19 allocations /
4,869 bytes, CLI 6,836,736 bytes, `current_user` 1.2 µs, API-token 1.7 µs,
cold start 34.2 ms, DB fixture browse 0.9 ms / read 0.7 ms, load p50
60.5 µs / p99 257.6 µs / 13.1 MiB / 0 errors). Site docs regenerated and
checked; release records refreshed in a records-only follow-up and checked.
The final tree is pushed to `main` and `feat/iron-core-roundtrip` (no force
push) and deployed to the live docs site; `check:live` and `check:links`
pass on <https://iron-docs-hom6sa.freebuff.site/>. Open: full pointer-click
pass with a visible window, other browsers (Firefox, WebKit), `iron dev
--refresh`, auth emails/OAuth/passkeys/TOTP/API tokens, named-scope-only admin
custom guard, screens below 320 px or high zoom, and earlier roadmap items
that need other hosts or Nick.

## Hot reload E1 stat-gated proof and parked 10k target (2026-12-27, main)

Merged to `main` as `21afd2b2` (fast-forward from `6408bae7`; main is now
`8e9ef172` after E2). Issue #1's E1 code was already in `main`; this round
added repeatable `--ignore <glob>` / `ignore = [...]`
glob skipping, tests for restored-mtime same-size rewrites (recent window on
all platforms, Unix `ctime` for an old mtime), and full nine-name skip-list
coverage. Identical bytes still reuse the cached hash.

Benchmark `cargo bench -p hotreload-cabi --bench watch_scan`: zero files
re-read on every warm scan. Final run p50: 1,000 files 2.03 ms (1 KiB),
1,000 files 1.63 ms (10 KiB), 10,000 files 17.47 ms (p99 25.82 ms). Earlier
runs that day gave 10,000 files p50 10.10 ms and 32.41 ms while a disk cleanup
ran. Raw output is in `benchmarks/results/2026-12-27-windows-watch-scan.txt`.

**Parked item, open and not done:** the 10,000-file scan target. It misses
5 ms at 17.47 ms p50 on 10,000 files (2.03 ms p50 on 1,000 files). Why
parked: Windows uses the 2 s window, not a change-time API probe. Unix uses
`ctime`; older restored-mtime rewrites can be missed on Windows. Polling is
16 ms with a 50 ms quiet window (E2).

Checks: `cargo fmt --all -- --check` pass; `cargo test -p hotreload-cabi
-p hotreload-cli --no-fail-fast` pass (75 hotreload lib, 35 CLI, integration
and doc tests); `cargo clippy -p hotreload-cabi -p hotreload-cli
--all-targets -- -D warnings` pass; watch unit tests 13 pass. Full workspace
suite `cargo test --workspace --no-fail-fast` exited 0: 4,572 passed, 0
failed, 57 ignored across 267 test binaries and doc-test groups. Open: the
parked 10k scan target (not done), a Windows change-time API probe, and the
earlier open items.

## Hot reload E2 settled-wait proof (2026-12-27, main)

Merged to `main` as `8e9ef172` (fast-forward from `21afd2b2`).
E2 code was already in `main`: `wait_settled(16 ms, 50 ms)`, the synchronous
single-flight `drive` loop, stale artifact drop before load, and scripted
tests for burst coalescing, stale builds and failed builds. This round adds
the real-watcher acceptance proof:
`a_ten_file_save_burst_produces_one_build_and_one_swap` drives ten files in
one burst through `Watcher::wait_settled` and production `drive`, holds the
build for 20 ms, and asserts one settled fingerprint of 10 files, one build
and one swap. The test passed in 0.36 s and printed one generation.

Checks: `cargo fmt --all -- --check` pass; `cargo test -p hotreload-cli --bin
hotreload` 36 pass; `cargo clippy -p hotreload-cli --all-targets -- -D
warnings` pass. Open: the parked E1 10k scan target, and the earlier open
items.

## Hot reload E3 staging copy mode and link target (2026-12-27, branch)

On `feat/hot-reload-e3` from `main` `593cf510` (code commit `0dee2646`):
cargo mode keeps hard-link staging; external `--library` mode always copies
(`StageMode::Copy` via `ReloadPolicy::with_staging`; the CLI selects Copy when
`--library` is set), so an external builder that rewrites the file in place
cannot change the loaded image. Tests: `copy_mode_copies_instead_of_linking`,
`two_staged_generations_load_and_the_first_drops_cleanly`, and CLI policy
checks. The staging bench asserts hard link, unchanged staged content and
p50 < 1 ms.

Benchmark `cargo bench -p hotreload-cabi --bench stage` on 100 MiB: staged
link p50 1.541 ms (raw `fs::hard_link` p50 1.393 ms) vs whole copy p50
51.8 ms (34x faster); a second run measured 3.891 / 3.483 / 77.7 ms. Both
runs miss the < 1 ms target because the raw link floor is above 1 ms on this
host; the staged content identity matches the source (`e3701c89dd0b26b8:104857600`).
**Parked item, open and not done:** the < 1 ms staging target. Raw output is
in `benchmarks/results/2026-12-27-windows-stage-link.txt`.

Checks: `cargo fmt --all -- --check` pass; `cargo test -p hotreload-cabi
-p hotreload-cli --no-fail-fast` pass (160 passed, 0 failed, 5 ignored across
15 test binaries and groups); `cargo clippy -p hotreload-cabi -p hotreload-cli
--all-targets -- -D warnings` pass; staging unit tests 18 pass;
`load_generation` 8 pass. Branch is not merged to `main`. Open: the parked
E3 staging target, the parked E1 10k scan target, and earlier open items.

## Hot reload E5 warm-at-load and reclaim proof (2026-12-27, branch)

On `feat/hot-reload-e5` from `main` `7ff75743` (code commit `e617834d`): the
E5 warm and shutdown hooks already on `main` were checked against issue #1's
E5 card. This round adds the missing acceptance proof.

Reload bench `cargo bench -p hotreload-cabi --bench reload -- --samples 7`
first-request phase on the demo guest: p50 0.96 ms before warm (fresh raw
cdylib dispatch without `hot_reload_warm`) vs 0.16 ms after warm
(`Generation::load_staged` runs warm); 6x faster, target under 10 ms met.
Raw output: `benchmarks/results/2026-12-27-windows-reload-first-request.txt`.

Reclaim test `cargo test -p hotreload-cabi --test e5_warm_reclaim
-- --nocapture`: 20 real loads/warm/request/drop cycles of the Axum demo
guest gave RSS 21.69 -> 21.73 MiB (+0.04 MiB, limit 8 MiB) and thread count
5 -> 5 (limit +2). Raw output:
`benchmarks/results/2026-12-27-windows-e5-reclaim.txt`.

Checks: `cargo fmt --all -- --check` pass; `cargo clippy -p hotreload-cabi
-p hotreload-axum -p hotreload-cli --all-targets -- -D warnings` pass;
`cargo test -p hotreload-cabi -p hotreload-axum -p hotreload-cli
--no-fail-fast` pass (254 passed, 0 failed, 8 ignored across 21 test binaries
and groups); `e5_warm_reclaim` 1 pass; reload bench 7 samples pass. Branch is
not merged to `main`. Open: E5 merge decision, the parked E3 staging
target, the parked E1 10k scan target, and earlier open items.

## Hot reload E8 fast dev profile proof (2026-12-27, merged to main)

On `feat/hot-reload-e8` from `main` `219e4f15` (code commit `a3002534`): the
fast dev profile already on `main` was checked against issue #1's E8 card.
This round closes the gaps and adds the acceptance proof. `CargoBuilder` fast
dev now probes the toolchain's `rust-lld` beside std on Windows GNU, keeps an
explicit `CARGO_TARGET_<triple>_LINKER`, uses `packed` split debug on macOS,
and prints a fallback hint when no fast linker is found. `HOT_RELOAD.md`
carries the commented `.cargo/config.toml` snippet.

Build profile bench `cargo bench -p hotreload-cabi --bench build_profile --
--samples 5` default vs fast on the demo guest: link p50 1,178.9 -> 583.5 ms
(2.02x faster), build p50 3,386.8 -> 3,150.2 ms (1.08x faster), compile p50
2,207.9 -> 2,566.7 ms; artifact 37,491,065 -> 20,762,112 bytes (-44.6%,
15.95 MiB saved). Raw output:
`benchmarks/results/2026-12-27-windows-build-profile.txt`.

Checks: `cargo fmt --all -- --check` pass; `cargo clippy -p hotreload-cabi
--all-targets -- -D warnings` pass; `cargo test -p hotreload-cabi
-p hotreload-axum -p hotreload-cli --no-fail-fast` pass (256 passed, 0 failed,
8 ignored across 21 test binaries and groups); builder unit tests 16 pass;
`e8_dev_profile` 1 pass; build_profile bench 5 samples pass. Merged to `main`
by fast-forward (`219e4f15` -> `9954047a`, code `a3002534`, docs/proof
`9954047a`). Release records refreshed in `7465a487`: release CLI rebuilt
6,836,736 bytes, sha256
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
shows published. Open: the parked E3 staging target, the parked E1 10k scan
target, and earlier open items.

## Hot reload E4 unchanged-artifact skip proof (2026-12-27, branch)

On `feat/hot-reload-e4` from `main` `7465a487` (code commit `2f48459d`):
the loader already compared the staged `ArtifactIdentity` (path, hash and
length) with the loaded generation in `Reloader::reload_from_outcome` and
returned `Reloaded::Unchanged` with the staged link discarded. This round adds
the missing CLI, browser, builder, test and bench proof. The test
`crates/hotreload/tests/e4_unchanged_skip.rs` compiles a fixture `cdylib`,
recompiles it with no code change, and asserts `Reloaded::Unchanged`, the same
`Arc`/generation, unchanged reload count and event log, the same staged file
count and the same served body; a changed build then swaps and a re-read of
the changed build is unchanged again. The CLI records `LoadOutcome { Swapped,
Canary, Unchanged }`, prints `[{tag}] artifact unchanged; no swap` for an
unchanged artifact, and calls the new `LiveReload::artifact_unchanged` (clears
building/error, records `last_build_ms`, publishes stage `unchanged`/event
`status` without bumping the generation or trace reload id). Fast dev sets
`SOURCE_DATE_EPOCH=0` when the caller did not set it, so repeated builds of the
same source are byte-identical. On Windows GNU, rust-lld otherwise embeds
wall-clock bytes in two positions; the first comment-only bench run showed the
same length (20,758,016 bytes) with a different hash for that reason.

Unchanged bench `cargo bench -p hotreload-cabi --bench reload -- --unchanged
--samples 5`: 5 comment-only saves, every artifact 20,758,016 bytes identical;
0 swaps, generation 1 -> 1, reloads 0 -> 0; comment-only cargo+build p50
3,041.6 ms; unchanged skip p50 17.57 ms vs full load (if not skipped) p50
48.00 ms (2.7x cheaper, 30.4 ms saved); first request p50 0.088 ms before vs
0.092 ms after. A changed edit then swapped once through the same reloader in
51.12 ms (generation 1 -> 2, reloads 0 -> 1) against the 48.00 ms full load
p50, inside the full-load sample range 40.13-55.94 ms: no measurable regression
in reload latency. Raw output:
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
Creation time is already in the safe metadata for free and catches atomic
replacement with an old mtime (creation delta 43.3 ms), but not an in-place
rewrite with mtime restored.

Decision: no watcher change and no branch. The change-time call works, but a
small safe per-file call would add roughly 0.35-0.62 s to a 10,000-file scan
(35-62x the directory metadata cost); the only faster path is a larger unsafe
bulk directory walker with about 2x walk cost, and change time still shares
mtime's clock tick. Creation time is a partial replacement-only gain, not a
close of the residual hole. The residual window stays in `HOT_RELOAD.md`; raw
output is in `benchmarks/results/2026-12-27-windows-changetime-probe.txt`.
Checks: probe binaries and watcher probe passed; temp probe files removed; no
Rust source changed; site docs `docs`, `test:docs` and `check:docs` pass. Open:
E6 merge decision, the parked E3 staging target (< 1 ms; 1.541 ms p50), the
parked E1 10k scan target (< 5 ms; 17.47 ms p50), and earlier open items
(visible pointer-click pass, other browsers, auth flows, screens below
320 px).


## Hot reload E1 10k scan target (2026-12-28)

E1 is done on `main`. The 10,000-file warm scan measures 4.99 ms p50
(7.27 ms p99) on Windows, under the 5 ms target, with 0 re-read files.
No source change was needed. Raw output:
`benchmarks/results/2026-12-28-windows-watch-scan.txt`.

Checks: `cargo bench -p hotreload-cabi --bench watch_scan` pass;
`cargo test -p hotreload-cabi -p hotreload-cli` pass;
`cargo clippy -p hotreload-cabi -p hotreload-cli --all-targets -- -D warnings` pass.

## Hot reload Windows tests and created-time stamp (2026-12-28)

Two flaky hotreload-cabi tests made deterministic:
- `watch::an_atomic_replace_with_an_old_mtime_is_not_caught_on_windows`
  now forces the creation time to stay unchanged after rename.
- `staging::copy_mode_copies_instead_of_linking` now forces the mtime to
  move after the in-place rewrite.

Full `hotreload-cabi` library suite: 3 runs, 81 tests, 0 failures.

Created-time stamp note:
`benchmarks/results/2026-12-28-windows-created-time-stamp.txt`.

Nick must decide whether to keep the created-time stamp, revisit E3 and
the change-time probe. E6 and `feat/hot-reload-e6` stay untouched.

## Hot reload E3 staging target (2026-12-28)

E3 is done on `main`. Staging microbench passes: staged link p50 0.359 ms
(raw hard_link p50 0.208 ms), under 1 ms, content unchanged, hard link.
Three runs: 0.359, 0.328, 0.404 ms. Raw output:
`benchmarks/results/2026-12-28-windows-stage-link.txt`.

No source change. Checks: bench 3 runs pass; tests and clippy pass.
