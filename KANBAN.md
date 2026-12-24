# The iron board

**Agent handoff board (2026-12-21):** the follow-up slices after Core Studio
relations are split into a separate Kanban for another agent in
[`agent2agent/BOARD.md`](agent2agent/BOARD.md). It uses the
`github.com/bindles/agent2agent` mailbox format; read
[`agent2agent/AGENTS.md`](agent2agent/AGENTS.md) first and check it with
`bun agent2agent/check.mjs`.

**Snapshot:** 2026-12-14. `origin/main` was `9327bee` ("Check the full UP archive
against its source", 2026-12-13). The clone used for this board is
`work/batteries-doctrine`, cut from that commit. Reconciled 2026-12-15 with the
chat-recovered docs and checked against `Bindles/iron` main `579de68` and
canonical `Bindles/ironauth` main `00e0ee1`; re-check `origin/main` before
starting a card. The 2026-12-15 integration merged `origin/main` `9f83b89`; the lanes below record the verified state after that pass.

**2026-12-18 closure:** on `work/iron-auth-mail` the 1.0 board is at 36 of 38
cards shipped (H17 blocked on external adopters, D10 open on an external
review), the workspace is version 1.0.0 with a local tag `v1.0.0`, and the
next horizon is [`ROADMAP_2.0.md`](ROADMAP_2.0.md) with its 19-card board in
[`site/public/design/card-board/roadmap-2.0.json`](site/public/design/card-board/roadmap-2.0.json)
(3 shipped — A2-01, A2-02, A2-16 — in three capped waves: Now 4, Next 5, Later
5 active, plus 2 blocked; A2-14 merged into A2-11 and A2-18 deferred out of
2.0). Pass 15/16 local Windows reference-host runs pass at `109abf9`
(controller gate 4.0 / 2.1 / 1.6 / 10.0 ms, total 30.3 ms), `8b7d1d1` (route
147.5 ms vs 545.9 ms fallback; ten-phase soak: 15 unloaded controller reloads
median 157 ms, 3,095 requests, 0 bad, host+worker memory +3.62 / +2.49 MiB,
idle stop/restart passed) and `1a95111` (pass 15 soak 148.0 ms route run and
nine-phase soak). The `reload` CI job in `.github/workflows/ci.yml` landed and
passed live on 2026-12-20 (CI run `50629977150`, job `156226328109`, commit
`f4d513c`) and again at `ef7e5fc` (CI run `50632354673`, Reload gate job `156233818414`; Passkey ceremony run `50632354672`, job `156233818302`), closing A2-08.

**2026-12-20 Iron 2.0 pass (updated):** on `work/iron-auth-mail`, 16 of the 19 roadmap cards are shipped. A2-06 closed with live Passkey ceremony run `50629977190` (job `156226327986`, `ubuntu-24.04`) at commit `f4d513c` (register, enroll, sign-out and passkey sign-in passed); A2-08 closed with live `Reload gate` job `156226328109` in CI run `50629977150` at commit `f4d513c` (11 gate tests; live medians detect 1.0, rebuild 1.3, swap/warm 1.5, paint 10.0, total 12.9 ms vs 270 ms; both safety checks; `reload-live` artifact uploaded). Both also passed at commit `ef7e5fc` (Passkey ceremony run `50632354672`, job `156233818302`, 1m56s; `Reload gate` job `156233818414` in CI run `50632354673`: 25.4 ms total vs 270 ms, both safety checks; `reload-live` artifact uploaded). A2-19 is spike complete and its in-repo cards GO-04, GO-05 and GO-06 shipped on 2026-12-20; the card stays open because the canonical `gohotreload` brief returned 404. A2-05 is in review on canonical `Bindles/ironauth` PR #1 ([pull 1](https://github.com/Bindles/ironauth/pull/1), branch `feat/scopes` at `63afe8a`, five commits from base `main` `d58f4f5`): scoped auth, `auth.scopes` vectors/drift sync, default `MinPasswordLength` 15, one-use TOTP replay, scoped throttle tests (Go plus Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount`) and scoped benchmarks (`f06bc1b`), docs (`da15527`) and follow-up `63afe8a` (benchmark comment, historical note, Rust test reference). Local canonical `go vet ./...`, `go test ./...`, `go test -race ./...`, drift test and conformance pass (full suite at `f06bc1b`, focused scoped tests at `63afe8a`), and PR check `test` is green at `63afe8a` (also at `da15527`). PR #1 is open and mergeable, not merged, and `go/v1.0.0` is not tagged, so A2-05 is in review (16 shipped, 1 Now, 1 Later, 1 Blocked), not shipped; GSC-24 and GSC-27 are done on the branch, GSC-25 is an explicit non-goal (in-memory sessions only), GSC-28 has new SQL notes but no SQL adapter test, and GSC-29/30 stay open. A2-20 stays blocked on A2-05 and an owner decision to change `DECISIONS.md` ADR-001, which keeps passkeys out of scope for 1.x. The shared kit passes 100/100 cases on iron and in-repo Go (99/99 core) under fixture spec v11 with the same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`; AUTH-14 positive unlock, timeoutable and positive confirmation added the 14th, 15th and 16th Devise-sourced auth cases. Evidence is in `ROADMAP_2.0.md`, `roadmap-2.0.json`, `BATTERIES.md`, `CONFORMANCE.md`, `METRICS.md`, `DEV_MCP.md`, `DEPLOY.md`, `GO_RELOAD_SPIKE.md` and `release/README.md`. The branch `feat/iron-core-roundtrip` is committed and pushed; PR #2 is open. All seven pull-request workflows passed at commit `ef7e5fc`: Passkey ceremony `50632354672`, CI `50632354673` (Test 20m05s), auth-core `50632354683`, Bench `50632354686`, Browser gate `50632354738`, Supply chain `50632354719` and Astra `50632354695`.

**2026-12-21 Core Studio slice:** verified on `work/iron-auth-mail` at the Core Studio pass. `crates/up` (`iron-up`) holds Iron core v0 as one tree with exact UP, Ruby, Python and Rust printings and `Rust-only: ` refusals; `src/iron.rs` emits `src/generated_core.rs` and the `iron:core` block in `src/routes.rs`; `iron core sync` (17 unit tests plus 1 CLI parse test), the `core/` loop in `iron dev` (startup sync, edit rules, adopt rule owned by `CoreState::record_synced`), and `get_core_state` plus the `get_errors` core entry over the read-only MCP bridge (12 MCP tests) all pass. `examples/core-studio/` is the proof app at revision `13a449ecf83c` with `core/app.up` and three checked-in views (`blog.rb`, `blog.py`, `blog.rs`), 7 crate tests (including durable-store restart, corrupt-file, failed-save and exhausted-id process tests) and `smoke.sh` (pass). Real-process tests: `dev_core_process` 3 pass (the third builds a copy of `examples/core-studio` with `iron dev` and checks over HTTP that the destroy guard answers `409` before a `core/views/blog.rb` edit and `423` with full CRUD after the rebuild), `dev_mcp_process` 1 pass. `cargo test -p iron-up` 32 pass. CS-02 adds a durable JSON store behind `IRON_CORE_DATA` (atomic temp-file rename, `500` on a bad file or failed save, in-memory rollback on a failed save). Phase 2 cards CS-01..CS-07 are in `CORE_STUDIO_2.md` (CS-01 and CS-02 shipped, the rest planned). Core v0 limits stay named in `CORE_STUDIO.md`.

**2026-12-21 Core Studio Phase 2 (CS-03 to CS-07 shipped):** one tree holds one to three units, zero to two validation rules per model (`presence`, `length`), an optional update guard and a destroy guard; all four forms print and parse the new constructs. The emitted Rust adds per-unit stores with `IRON_CORE_DATA` (file or folder), a lock file with fresh reload under the lock on every write, reload retry after a corrupt file is fixed, `limit`/`offset` list queries and the `x-iron-core-revision` header. New CLI surface: `iron core sync --dry-run`, `iron core verify --base URL` (22 steps match on the example), `iron core openapi`, `iron core script`, `iron new --core`; `iron deploy:init` and `iron smoke` handle core apps; the MCP bridge has eight tools (`get_core_openapi`, `preview_core_edit`), list-shaped concepts, `superseded_views` and `hint`. Checks: `cargo test -p iron-up` 44 pass, `cargo test -p core-studio` 9 pass, `cargo test -p iron-cli --bin iron` 313 pass, `dev_core_process` 3 pass, `dev_mcp_process` 1 pass, `deploy_smoke` 3 pass, `iron smoke` 4 checks pass, `sh examples/core-studio/smoke.sh` pass. Docker image build was not run (Docker is not installed). Limits stay named in `CORE_STUDIO.md` and the closure record is in `CORE_STUDIO_2.md`.

**2026-12-21 Core Studio CS-08 rollback and follow-up guards:** `CoreState` keeps the last 5 distinct synced revisions as `.iron/core-history/<revision>.up` and `get_core_state.history` lists `{revision, sha256, current}` newest first (loaded at dev startup, corrupt snapshots dropped, refusals never recorded, failed snapshot write never fails a sync); `iron core restore <revision>` verifies the snapshot hash, parses, validates and prints it, writes through the sync path (or prints `ok: already at revision <rev>` when nothing differs), and refuses unknown, malformed, corrupt or mismatched revisions without writing. The real-app process test runs `iron core restore` while `iron dev` is up and the dev loop rebuilds and serves the restored `409` guard on a new generation. The emitted store reloads its JSON file on every use (fresh cross-process reads) and waits at most 2 s for its write lock (500 `the store lock is still held after 2000 ms; try again`). `iron smoke` runs the full `iron core verify` script for core apps (5 checks on the example). Sync's `--check`, `--dry-run` and MCP preview share one plan comparison; the docs renderer lints Markdown sources; a test pins the `DEV_MCP.md` tool headings to `tools/list` order. Checks: `cargo test -p iron-up` 44 pass, `cargo test -p core-studio` 10 pass, `cargo test -p iron-cli --bin iron` 322 pass (34 core, 14 MCP), `dev_core_process` 3 pass, `dev_mcp_process` 1 pass, `deploy_smoke` 3 pass, `iron smoke` 5 checks pass, `sh examples/core-studio/smoke.sh` pass, `cd site && bun run docs && bun run check:docs` pass.

**2026-12-21 Core Studio Phase 3 (slices 4-11 shipped):** relations (`belongs_to`/`has_many`, cascade/restrict, nested routes), query `filter`/`sort` with 400 on bad input, validation depth (`unique`, `range`, optional message, up to four rules per model), SQLite (`IRON_CORE_DATA=sqlite://<path>`, schema v1, foreign keys, indexes, `BEGIN IMMEDIATE` via `iron::rusqlite`), opt-in HTML views (`respond html`, `new`/`edit`, escaped forms, 303 redirects), Ruby/Python behavior parity (`scripts/core-parity.{rb,py}`, 119 steps each), whole-app graduation (`iron core graduate`, `.iron/core-graduated.json`, ownership in `get_core_state`) and release hardening (`scripts/release-crates.mjs`, `scripts/reproducible-build.mjs`, `scripts/release-sign.mjs`, `scripts/release-hardening.test.mjs`, `.github/workflows/release.yml`, `docker/core-studio.Dockerfile`, `RELEASE.md`). New `examples/core-catalog/` at revision `8e610928d3f4`. Checks: `cargo test -p iron-up --tests` 46 pass, `cargo test -p core-studio` 10 pass, `cargo test -p core-catalog` 5 pass, `cargo test -p iron-cli --test core_parity` 1 pass, generated examples compile with zero warnings. Docker build, real external GPG signing and release workflow execution stay unrun on this host. Docs: `CORE_STUDIO_3.md`, `DEV_MCP.md`, README, CHANGELOG, ROADMAP_2.0, BATTERIES, `crates/up/REPORT.md`, site registry and generated docs.

## Next task list (2026-12-20, updated 2026-12-21)

Built from the open cards and blockers after the A2-05 review and the 2.0 pass:

1. `[x]` **Clean-commit release provenance records (A2-21):** generated release
   records do not count as dirty source files; both `--check` scripts reject
   `dirty: true` records and uncommitted source changes, accept a recorded
   commit equal to `HEAD` or one records-only follow-up commit, and share one
   helper with tests; records regenerated on a clean commit and verified.
2. `[x]` **AUTH-14 positive unlock shared case:** fixture spec v10 adds
   `auth.maximum_attempts: 2` in `conformance/fixture/spec.json` and both
   hosts; Rust and Go unlock clear the account login throttle; shared case
   `auth.lockable.positive_unlock` captures the unlock mail token, unlocks
   the account and signs in again; current suite totals are in item 3.
3. `[x]` **AUTH-14 timeoutable shared case:** the Rust core adds
   `Auth::with_clock` and threads host time through auth expiry, throttle,
   decision and page checks; `iron::auth::Auth::with_clock` exposes the same
   seam, the Rust fixture reads the live test clock, and Go uses `Config.Now`;
   shared case `auth.timeoutable.session_timeout` keeps a session valid at
   1,799 seconds and proves it expires exactly at 1,800 seconds without sleeping; iron
   and Go pass 99/99 at `--level all` (98/98 core, 21/21 auth) with 15
   Devise-sourced cases and `cases_hash`
   `99c7f1d6778ec21e5b86c927536cfd583e85dfeea2aa35ffcd9e6866ca4b6bda`.
4. `[x]` **AUTH-14 positive confirmation shared case:** fixture spec v11 adds
   `auth.confirmable: false` in `conformance/fixture/spec.json` and both
   fixtures, with seeded users staying confirmed and reset restoring off; the
   `POST /__conformance/auth/confirmable` control route switches confirmation
   for the user and admin auth scopes and rebuilds auth state; shared case
   `auth.confirmable.positive_confirmation` turns confirmation on, registers a
   new account, captures the confirmation mail token, proves unconfirmed
   sign-in is refused, confirms the account and signs in; iron and Go pass
   100/100 at `--level all` (99/99 core, 22/22 auth) with 16 Devise-sourced
   cases and `cases_hash`
   `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`.
5. `[ ]` **O-02 remaining Rails ORM suite and direct-runner gaps;** the real
   Rails/Devise suite was not run in this workspace.
6. `[x]` **Iron Core Studio vertical slice (2026-12-21):** `iron-up` round trip and emitter, `iron core sync`, the `core/` loop in `iron dev`, MCP `get_core_state`, `examples/core-studio` with three views, docs, site pages and blog. Checks at the slice pass: `cargo test -p iron-up` 31 pass, `cargo test -p core-studio` 3 pass, `cargo test -p iron-cli --bin iron -- core mcp parses_core_sync` 30 pass, `dev_core_process` 2 pass, `dev_mcp_process` 1 pass, `smoke.sh` pass.
7. `[ ]` **Core Studio Phase 2 (`CORE_STUDIO_2.md`):** CS-01 (three checked-in views) and CS-02 (durable JSON store via `IRON_CORE_DATA`: load/save, atomic temp-file rename, `500` on a bad file with bytes untouched, in-memory rollback on a failed save, exhausted-id refusal, restart/corrupt/rollback/id-space process tests) shipped 2026-12-21. Checks: `cargo test -p iron-up` 32 pass, `cargo test -p core-studio` 7 pass, `iron core sync --check` ok, `smoke.sh` pass. Remaining: CS-03 guard in `update`, CS-04 `length` validation rule, CS-05 many resources without associations, CS-06 deploy shape, CS-07 HTTP behavior replay.
8. `[ ]` **Blocked or owner-gated:** A2-05 merge and `go/v1.0.0` tag; A2-20
   ADR-001 passkey decision; A2-19 canonical `Bindles/gohotreload` brief (404)
   and GO-RELOAD-01; GSC-28 SQL adapter test and GSC-29 legacy Go copy
   decision; I-25 live S3; D10 external security review; H17 external
   adopters; Docker image build; A2-21 crate tarball coverage,
   reproducible-build proof and external signing.
9. `[ ]` **R14 adoption loop:** in-repo config (`hotreload.toml`, named
   errors, auto-discovery, CLI precedence), `build_command` and the
   `hotreload init` scaffold with smoke test shipped on
   `feat/iron-core-roundtrip` (`ac44bba3`, `cd6461bb`, `fe03af99`); two
   external adopters with live swap CI evidence stay open (H17) and need Nick
   and external repositories.

**What this file is.** The one board for the Tiny Iron program: the batteries
map in [`BATTERIES.md`](BATTERIES.md), the product doctrine in
[`SUBDOCTRINE.md`](SUBDOCTRINE.md), the shared proof contract in
[`CONFORMANCE.md`](CONFORMANCE.md), the generator design in
[`GENERATORS_AND_ASSOCIATIONS.md`](GENERATORS_AND_ASSOCIATIONS.md), the trace
contract in [`TRACE.md`](TRACE.md), the scoped-auth design in
[`AUTH_SCOPES.md`](AUTH_SCOPES.md) with its session envelope spec in
[`auth-v2-session-envelope.md`](auth-v2-session-envelope.md), and the Go auth
parity plan in [`GO-PARITY.md`](GO-PARITY.md). It replaces the scattered card lists
in the handoff. Existing boards keep their own detail:
[`PORTING.md`](PORTING.md) for the Rails shape, [`SUPREMACY.md`](SUPREMACY.md)
for proof and production, [`LONGTERM_GOALS.md`](LONGTERM_GOALS.md) for the port
program, [`DOCTRINE_TASKS.md`](DOCTRINE_TASKS.md) for doctrine evidence.

**What this file is not.** A promise that every card lands this week. A card
with no `Owns`, no dependency and no exit test is an idea, not a card.

---

## The rules

These are the rules from [`PORTING.md`](PORTING.md) and the
`parallel-delivery` skill, restated because they decide the wave plan.

1. **One owner per file.** A card names the files it may write. No two cards in
   one wave own the same file or overlapping glob. A card that needs another
   owner's file stops and reports.
2. **Contracts first.** A seam that two cards touch (a type, a route, a JSON
   shape, a crate name) is written before the fan-out, by the integrator.
3. **Narrow checks per card.** A card runs the smallest command that proves
   its own work. The full gate runs once, after integration.
4. **Waves of at most six.** Cards in a wave start together. The integrator
   reviews the delta, fixes seams, and re-runs the combined check before the
   next wave.
5. **A claim is not a result.** `compiles` → `runs` → `observed working` are
   three different levels. A report names the command and the exit code.
6. **No new dependency without a stated reason.** The reason goes in the card
   and in the battery's doc page.
7. **Port the shape, not the archaeology.** If Rails does it by hidden
   convention, iron names the file or refuses the feature.

## The lanes

| Lane | Meaning |
|---|---|
| **Done** | Verified by a command run, or shipped and documented in the repo. Not re-opened without a failing test. |
| **Now** | This pass. Contracts and the first code wave. |
| **Ready** | Can start as soon as Now integrates. No open decision. |
| **Next** | Needs one named dependency, usually a contract or a battery. |
| **Gated** | Waits on the conformance kit, the Go host, or a measured result. |
| **No** | A non-goal, with the reason. |

## Status legend

`●` shipped · `◐` partial · `○` planned · `—` infrastructure, not a battery.

---

## Done — do not rebuild

The handoff asked for the batteries map. Much of it already exists. These
items are closed work; a card that re-adds them is a duplicate.

| Area | What exists | Evidence |
|---|---|---|
| Core stack | Router, controllers, filters, ORM, migrations, ERB, sessions, CSRF, flash, assets, i18n in views | `crates/iron/src/`; README |
| Hot reload | Generation swap, cdylib worker, thin-plugin dev host, SSE, style swap, scroll restore, 270 ms budget defined | `crates/hotreload*`, `crates/iron-cli/src/dev`; [`HOT_RELOAD.md`](HOT_RELOAD.md) |
| Generators | `new`, `generate model/controller/scaffold/admin/migration`, `dev`, `console`, `routes`, `db:*` | `crates/iron-cli/src/cli.rs` |
| Associations | `has_many`, `has_one`, `belongs_to`; call-site `has_many_through`, HABTM, preload variants | `crates/iron/src/orm/associations.rs` |
| Auth | Devise-shaped core: register, sign in, reset, confirm, lock, remember, TOTP, magic links, API tokens, passkey crate | `crates/iron-auth-*`; [`AUTH.md`](AUTH.md) |
| Batteries | audit, cache, cable, flags, guard, health, jobs, mail, media, money, notifications, pagination, policy, schedule, search, slug, soft-delete, state, storage, tenancy, throttle, webhooks, admin | `crates/iron-*` |
| Neutral cores | slug, money, state, health, soft-delete, guard — Wave 1 done | `LONGTERM_GOALS.md` |
| Evidence | 3,020 tests and doc examples, 45 ignored, last full gate 2026-12-13 | README; not re-run for this board |

**Two corrections to the handoff, checked in source:**

1. The derive understands **nine** callbacks, not eight. `after_find` is in the
   list (`crates/iron-derive/src/lib.rs`).
2. `iron::auth` is a module of `iron` behind the default `auth` feature, not a
   separate facade crate. The worker crates are `iron-auth-*`
   (`crates/iron/Cargo.toml`).

---

## Done — this pass (verified 2026-12-15)

All cards in this section are complete. Cards from `Ready` that also landed are listed under "Wave results" below.

| ID | Card | Depends | Owns | Done when |
|---|---|---|---|---|
| C-00 | Baseline | — | nothing | `git rev-parse HEAD` = `9327bee`; branch `work/batteries-doctrine`; toolchain recorded |
| C-01 | Product doctrine | C-00 | `SUBDOCTRINE.md` | The loop, the stack, the guarantees, the reload bar, the Go rule, the non-goals |
| C-02 | Batteries map | C-00 | `BATTERIES.md` | Every battery has a path, a state, a contract and a done test |
| C-03 | This board | C-00 | `KANBAN.md` | Every card has a lane, a dependency and an exit test |
| C-04 | Conformance contract | C-00 | `CONFORMANCE.md` | Case schema, runner contract, fixture, Go gate |
| C-05 | Generator design | C-00 | `GENERATORS_AND_ASSOCIATIONS.md` | G1, G2, A11, out-of-scope list, order |
| C-06 | Trace contract | C-00 | `TRACE.md` | Versioned JSON, phases, text view, viewer rules |
| C-07 | Auth scopes design | C-00 | `AUTH_SCOPES.md` | Scope model, real table names, session envelope, cost and risks |
| I-10 | Undo generator and marker | C-00 | `crates/iron-cli/src/{cli,main,generators,templates}.rs` | `iron destroy`, `--pretend`, marker-only deletes; CLI tests pass |
| I-11 | Derived through association | C-00 | `crates/iron-derive/src/lib.rs`, `crates/iron/tests/derive_through.rs` | `#[model(has_many_through = "...")]` works on memory; error cases tested |
| V-01 | Trace format crate | C-06 | `crates/iron-trace/**` | Round-trip JSON, stable fields, schema version, tests pass |
| D-01 | Conformance doc card | C-04 | `CONFORMANCE.md` | Agent writes the contract from the handoff; integrator reviews |
| D-02 | Generator doc card | C-05 | `GENERATORS_AND_ASSOCIATIONS.md` | Agent writes the design; integrator reviews |
| C-07 | Auth scopes design | C-00 | `AUTH_SCOPES.md` | Integrator writes the contract; no code |
| I-20 | G2 references wiring | I-10 | `crates/iron-cli/src/{generators,templates}.rs` | Generated scaffold has `belongs_to` and a select; builds and renders |
| G2-T | G2 end-to-end test | I-20 | `crates/iron-cli/src/generators.rs` tests | Create a post, then a comment through the form, read `comment.post()` |
| I-10R | Split destroy into its own module | I-10 | `crates/iron-cli/src/destroy.rs`, `generators.rs` | No behavior change; the CLI tests pass |

### Wave 1 file ownership

| Card | May write | Must not touch |
|---|---|---|
| I-10 | `crates/iron-cli/src/cli.rs`, `main.rs`, `generators.rs`, `templates.rs` | `crates/iron/**`, root `Cargo.toml`, docs |
| I-11 | `crates/iron-derive/src/lib.rs`, `crates/iron/tests/derive_through.rs` | `crates/iron/src/orm/associations.rs`, CLI, docs |
| V-01 | `crates/iron-trace/**` | root `Cargo.toml`, every existing crate |
| D-01 | `CONFORMANCE.md` | source, other docs |
| D-02 | `GENERATORS_AND_ASSOCIATIONS.md` | source, other docs |
| C-07 | `AUTH_SCOPES.md` | source, other docs |

No path appears twice. `V-01` adds a standalone crate with its own
`[workspace]` table; the integrator removes that table and adds the workspace
member. Root `Cargo.toml` stays with the integrator.

### Wave 1 checks

| Card | Narrow check |
|---|---|
| I-10 | `cargo test -p iron-cli` |
| I-11 | `cargo test -p iron-derive` and `cargo test -p iron --test derive_through` |
| V-01 | `cargo test --manifest-path crates/iron-trace/Cargo.toml` |
| D-01, D-02 | read the file; no code check |

Integration then runs `cargo fmt --check`, the three checks above on the
combined tree, and records the exit codes. The full workspace gate is a later
card, not a per-card check.

### Wave results (verified 2026-12-15)

All checks below exited 0 on the combined tree.

| Card | Result | Evidence |
|---|---|---|
| A11R | `has_many_through` needs a join type (`AssociationShape::HasManyThrough`); no `.expect` | `cargo test -p iron-derive` (6 unit passed); `cargo test -p iron-framework --test derive_through` (3 passed) |
| V-02 | Request trace emitter and ring buffer; route, middleware, controller, query, render, response events | `cargo test -p iron-framework --test trace` (4 passed) |
| V-03 | Dev-only `GET`/`DELETE /_iron/trace`, request-id filter, loopback peer guard; 404 outside dev | `cargo test -p iron-framework --test trace_endpoint` (4 passed); `--lib dev::` (3 passed) |
| V-04 | Self-contained static viewer with file load, timeline, warning banner | `bun test crates/iron-trace/viewer/viewer.test.mjs` (6 passed) |
| V-04T | Viewer test suite and fixture; renders one file with no network | same 6 passed |
| V-05 | `iron trace [--json] [--request-id ID] [--url URL]`; text matches TRACE.md fixture; exit codes 0/1/2 | `cargo test -p iron-cli trace` (17 passed); `cargo test -p iron-cli cli` (34 passed) |
| B-01 | Shared `iron-i18n` engine, catalogs, interpolation, 9 plural rules, fallback; view wrappers use it; `I18N.md` | `cargo test -p iron-i18n` (15 unit + 10 doctests); `cargo test -p iron-view` (74 passed); `--lib view::` (141 passed) |
| I-03 | `iron-i18n`, `iron-conformance` and `examples/conformance` are workspace members | `cargo metadata --format-version 1`; `cargo check --locked -p iron-framework -p iron-cli -p iron-conformance -p conformance-fixture --all-targets` |
| I-12 | Conformance core: schema-1 loader/validator, canonical hash, matchers, captures, generic host runner, report and exit codes | `cargo test -p iron-conformance` (15 unit + 12 integration); `cargo clippy -p iron-conformance --all-targets -- -D warnings` |
| I-13 | Fixture shell: refuses start without `CONFORMANCE=1`, loopback bind, startup line, `GET /__conformance/ready` handshake | `cargo test -p conformance-fixture` (7 unit + 2 integration); `cargo check -p conformance-fixture --all-targets` |
| B-04 | `iron db:seed` / `iron db seed` runs the app's `seed`; new apps ship a starter Reminder model, migration and idempotent `src/db/seeds.rs` | `cargo test -p iron-cli generators::` (22 passed); `cli::` (33 passed); `templates::` (12 passed); `a_generated_app_seeds_idempotently_through_db_seed` (1 passed) |
| PR-01 | Reference app in `examples/reference`: SQLite notes app, migration, idempotent seed, controller/ERB page, smoke test, and Bun/Playwright benchmark script; four numbers published with machine and commit `45e01ba` | `cargo test -p reference` (1 passed); `cargo clippy -p reference --all-targets -- -D warnings`; full measurement exit 0; numbers and trials in `examples/reference/README.md` and `examples/reference/bench/results/45e01ba.json` |
| I-02 | Shared conformance kit: `case` and `report` JSON schemas (2020-12), fixture spec v1 (8 tables, fixed seed, routes, model endpoint and validation rules) and 21 shared ORM/`/posts` HTTP cases (20 core + 1 extended SQL) | `cargo test -p iron-conformance` (15 unit + 13 runner + 4 shared passed); `cargo clippy -p iron-conformance --all-targets -- -D warnings`; `cargo fmt -p iron-conformance --check` |
| I-21 | Iron host adapter over `Host`: HTTP/1.1 client with cookie jars, form/JSON requests, model requests, capture/state merge (`mail`, `jobs`, `trace`, `cookies`), fixture spawn/startup/shutdown, and `--host iron` CLI wiring | `cargo test -p iron-conformance` (21 unit + 13 runner + 4 shared passed); real CLI: 20 core cases passed, 0 failed, 0 skipped; `--level all`: 21 passed; `cargo clippy -p iron-conformance --all-targets -- -D warnings` |
| I-22 | Full fixture from `conformance/fixture/spec.json`: SQLite schema/seed/reset, model endpoint, `/posts` through real `iron::Application` routes, files, webhooks, jobs, mail, trace, test clock and auth router (all 17 shared auth routes, seed/given sign-in, seed bearer token, test-clock mail links) | `cargo test -p conformance-fixture` (10 unit + 6 fixture + 2 handshake passed); real CLI core 20/20 and `--level all` 21/21; `cargo clippy -p conformance-fixture --all-targets -- -D warnings` |
| P-01 | Audit host adapter under fixture spec v2: `/audit` record/list/restore/replay routes over the host audit store, `/__conformance/audit` test routes, `then.audit` assertion, `audit` capability and five shared audit cases | `cargo test -p iron-conformance` (21 unit + 14 runner + 4 shared passed); `cargo test -p conformance-fixture` (10 unit + 7 fixture + 2 handshake passed); real CLI: 29/29 core and 30/30 `--level all`; clippy clean |
| H-01 | Reference-app reload watcher: 40 ms poll; old generation serves through builds and failed builds under `iron dev --refresh` via staged executable and loopback proxy port switch; save-to-detect p50 22.0 ms ≤ 40 ms | `cargo test -p iron-cli dev::` (19 passed); clean seven-trial run at `9f6ef8f`: detect p50 22.0 ms, 531 old-generation HTTP 200 responses during build with 0 failures, failed build keeps old generation; raw trials in `benchmarks/reload/results/9f6ef8f.json` |
| H-02 | Reload budget harness on `examples/reference`: measures detect / rebuild / swap+warm / paint under `iron dev --refresh` and publishes machine, commit and raw trials at `9f6ef8f` | Clean seven-trial run exit 0: 22.0 / 2,528.7 / 333.9 / 51.0 ms medians; only detect meets the 40/200/10/20 budget on this supervised process-restart path; method and numbers in `PERFORMANCE_BUDGET.md` and `benchmarks/reload/README.md` |
| P-02 | Flags host adapter under fixture spec v3: `/flags` list/upsert/evaluate routes over the host flag store, `/__conformance/flags` test routes, `then.flags` assertion, `flags` capability and five shared flags cases (define/list, precedence and reasons, kill switch, stable buckets, validation) | `cargo test -p iron-conformance` (21 unit + 15 runner + 4 shared passed); `cargo test -p conformance-fixture` (10 unit + 8 fixture + 2 handshake passed); real CLI: 34/34 core, 35/35 `--level all`, 5/5 `--filter flags.`; clippy clean |
| P-03 | Tenancy host adapter under fixture spec v4: `/tenants` CRUD, `/tenancy/items` and `/t/:tenant/tenancy/items` routes over `iron_tenancy`, host-over-path resolution, `tenancy` capability and five shared tenancy cases (registry CRUD/validation, resolution and errors, host/path precedence, item isolation, payload validation) — commit `ccf705b` | `cargo test -p iron-conformance` (21 unit + 15 runner + 4 shared passed); `cargo test -p conformance-fixture` (10 unit + 8 fixture + 2 handshake + 1 tenancy passed); real CLI: 5/5 `--filter tenancy.`, 40/40 `--level all` at landing (45/45 after P-04); Go `go test -count=1 ./...` and `go vet ./...` passed; clippy targeted clean |
| P-04 | Webhooks host adapter under fixture spec v5: `/webhooks` endpoint/event/sign/verify/guard/log/delivery routes over `iron_webhooks`, `webhooks` capability and five shared webhook cases (signing, verification and replay guard, retry schedule, terminal state and replay, validation/capacity/reset) — commit `7cdb23e` | `cargo test -p iron-conformance` (21 unit + 15 runner + 4 shared passed); `cargo test -p conformance-fixture` (10 unit + 8 fixture + 2 handshake + 1 tenancy + 1 webhooks passed); real CLI: 5/5 `--filter webhooks.`, 45/45 `--level all` (0 failed, 0 skipped); Go `go test -count=1 ./...` and `go vet ./...` passed, shared hash `3c0d0252508a4af2cf04397330b09537d84a333c42ee576b82797b621e8c8422` equals iron's; clippy targeted clean |
| P-05 | Media host adapter under fixture spec v6: `/media/policy`, `/media/assets`, `/media/assets/*`, `/media/variants`, `/media/signed-urls` and `/media/signed-urls/verify` routes over `iron_media`, `media` capability and five shared media cases (upload metadata, variant generate/dedupe, signed URL create/verify/expiry, asset delete/validation/errors, policy/capacity/reset) — commit `9090193` | `cargo test -p iron-conformance` (21 unit + 15 runner + 4 shared passed); `cargo test -p conformance-fixture` (10 unit + 8 fixture + 2 handshake + 1 tenancy + 1 webhooks + 1 media passed); real CLI: 5/5 `--filter media.`, 49/49 core, 50/50 `--level all` (0 failed, 0 skipped); Go `go test -count=1 ./...` and `go vet ./...` passed, `--filter media.` 5/5, `--level all` 50/50, shared hash `2209624b31d165bde5d51f3ee3b7261cc79f7cb53b09b2b69531be8fd7a07ee0` equals iron's; clippy targeted clean |
| P-06 | Jobs host adapter under fixture spec v7: `/jobs/queue`, `/jobs/queue/enqueue`, `/jobs/queue/run`, `/jobs/queue/reopen`, `/scheduler/next`, `/scheduler/jobs`, `/scheduler/tick`, `/scheduler/leader`, `/scheduler/lease/acquire` and `/scheduler/lease` routes over `iron_jobs::FileAdapter` and `iron_schedule::Scheduler`, `jobs` capability and five shared jobs cases (queue enqueue/run/reopen, retries/discard/unknown, cron/DST occurrences, missed-run tick/restart, hook failure/leader fencing) — commit `093a93d` | `cargo test -p iron-conformance --test shared --test runner` (4 shared + 15 runner passed); `cargo test -p conformance-fixture --test jobs --test handshake --lib` (1 jobs + 2 handshake + 10 unit passed); real CLI: 5/5 `--filter jobs.`, 54/54 core, 55/55 `--level all` (0 failed, 0 skipped); Go `go test ./conformance` passes all 55 shared cases, `go test ./conformance/fixture ./cmd/conformance-fixture` and `go vet` passed, shared hash `8fcb8af4fadb761e0dc79a7698d4d1f96c7938698762ae74a9166afa9fb5b567` equals iron's; full `go test ./...` keeps the legacy `TestSharedVectors/scopes-sign-in-and-logout-isolation` 404 failure under GO-AUTH-01; clippy not run for P-06 |
| I-23 | Seeds in the fixture: `default_seed.rows` (3 users, 3 posts, 2 comments, 2 tags, 2 post_tags, 1 api_token) load on every reset in Rust `reset_inner` and Go `Reset`, with next-id restoration; fixture tests assert seeded rows and reset behavior | `cargo test -p conformance-fixture` (`seed_http_posts_files_trace_and_reset_work_end_to_end`, auth seed tests passed); Go fixture tests (`go/conformance/fixture`) assert seed rows and seed login restored after reset; Go keeps a hardcoded copy of seed rows |
| ORM-05 | Changed-column updates implemented in `Tracked`/`save_changes` (`crates/iron/src/orm/dirty.rs`, `callbacks.rs`); `update` benchmark on `Tracked` writes only changed columns | `cargo test -p iron-framework --lib orm::tests::dirty` tests `a_tracked_save_sends_only_changed_columns`; checked-in benchmark raw 1,000 updates 0.4853 s (2,060.5 ops/s) vs Rails 0.4114 s (2,430.6 ops/s), ratio 0.8477x (display 0.80x), above the 0.70x target; caveat: plain `Model::save` still writes the whole row |
| O-01 | ORM first slice: associations (`has_many`, `has_one`, join table), validations and callbacks are implemented and exercised together (`Article` validation, `before_save` slug callback and `has_many` notes) and in `examples/blog` (`Post` has `before_save = ensure_preview_token`, `Validate`, nested `Comment` validation and `has_many` comments) | `cargo test -p iron-framework --lib orm::tests::slice::validations_callbacks_and_associations_work_together` (memory and SQLite); `cargo test -p blog` tests `create_edit_and_destroy_change_the_database_and_redirect`, `an_invalid_nested_comment_rolls_the_post_back` and `comments_are_created_through_the_nested_route`; per-module tests in `iron` ORM callbacks/selection/validation cover each seam |
| `AUTH-01/C-01` | Scope config and registry landed in `iron-auth-core` (commit `6a541d2`): `scope`/`table_prefix` on `AuthConfig`, default `user` and empty prefix keep existing names, named scope derives `/<scope>/auth` and `<scope>_`, per-scope cookie helpers, `AuthRegistry` duplicate checks; facade `AuthConfig` exposes both fields and maps them to core | `cargo test -p iron-auth-core --lib --tests` (100 unit passed, 1 ignored; all integration tests passed); `cargo test -p iron-framework --lib auth::` (36 passed); `cargo check --workspace --all-targets` passed; clippy targeted `-D warnings` passed |
| `AUTH-01/C-02` | `auth.v2` envelope core landed in `iron-auth-core` (commit `6a541d2`): one-key versioned JSON envelope with strict parse/serialize, 16 KiB limit, fail-closed reads, legacy flat-key mapping and next-write migration cleanup, per-scope set/remove and CSRF, rotation preserving other scopes; U1–U17 tests in `session_envelope.rs` | `cargo test -p iron-auth-core --lib --tests` (100 unit passed, 1 ignored; all integration tests passed); `cargo check --workspace --all-targets` passed; clippy targeted `-D warnings` passed |

Dependency reasons: `regex` (capture/match patterns) and `sha2` (canonical case
hash) for I-12; `axum` (test-only fixture router) for I-13; `iron-trace` and
`serde_json` for V-05; `iron-i18n` for B-01; `iron-trace` in `iron-framework`
for V-02.

### Iron 2.0 roadmap pass (verified 2026-12-20)

| Card | Result | Evidence |
|---|---|---|
| A2-03 | Shipped | Managed `AGENTS.md` block in `iron new`, `iron agents sync`; 6 agent tests + generated snapshot pass; idempotent sync preserves manual edits; docs check passes; `/llms.txt` published |
| A2-04 | Shipped | Three trace cases under `conformance/cases/trace/` (six trace cases today after GO-05/GO-06); both hosts pass under spec v11 (100/100 all, 99/99 core, same hash) |
| A2-06 | Shipped: local and live CI pass | `scripts/passkey-ceremony.mjs` + `.github/workflows/passkey-ceremony.yml` + reference wiring; local Playwright 1.55.0 / Chromium 1187 ceremony passed; live Passkey ceremony run `50629977190` (job `156226327986`) passed on `ubuntu-24.04` at commit `f4d513c`: register, enroll, sign-out and passkey sign-in all PASS (4m44s); again run `50632354672` (job `156233818302`) passed at commit `ef7e5fc` (1m56s) |
| A2-08 | Shipped: local and live CI pass | `bun test benchmarks/reload/gate.test.mjs` 11 pass; `bun benchmarks/reload/gate.mjs --latest` passes at 30.3 ms vs 270 ms; live CI `Reload gate` job `156226328109` in run `50629977150` passed on `windows-latest` at commit `f4d513c`: 11 gate tests, live medians detect 1.0 / rebuild 1.3 / swap+warm 1.5 / paint 10.0 / total 12.9 ms vs 270 ms, both safety checks pass (24 old-generation 200 responses during build with 0 failures; failed build kept generation 2), `reload-live` artifact uploaded; again CI run `50632354673`, job `156233818414` passed at commit `ef7e5fc`: 11 gate tests, live medians detect 1.0 / rebuild 2.5 / swap+warm 1.9 / paint 9.0 / total 25.4 ms vs 270 ms, both safety checks pass (37 old-generation 200 responses during build with 0 failures; failed build kept generation 2), `reload-live` artifact uploaded |
| A2-07 | Shipped | `Config::drain_timeout` default 30 s + env, `DrainState`, `/ready` 503, `/health` 200, forced abort; `crates/iron/tests/drain.rs` 2 pass; docs in `METRICS.md` |
| A2-09 | Shipped | Dependency-free `iron::metrics` with `MemoryRecorder`; optional `metrics-otel` no-dep feature; real-router metrics test passes; default and feature-on checks pass; OTel stability docs |
| A2-10 | Shipped | Three storage cases under `conformance/cases/storage/` with Rust and Go disk adapters; fixture spec v8/v9; both hosts pass with one hash; live S3 open |
| A2-11 | Shipped | Validation contexts, scoped uniqueness, after-commit/rollback hooks + derive attributes; `orm_constraints` 10 direct memory/SQLite tests and shared `orm.validation_contexts_scoped_uniqueness` + `orm.transaction_callbacks` pass |
| A2-12 | Shipped; extended by the Core Studio slice | Loopback-only read-only MCP bridge in `iron dev`, now six tools (`get_core_state` added, `get_errors` merges `kind: "core"`), Host guard; `DEV_MCP.md`, `CORE_STUDIO.md`; shared route contract in `iron-conformance/src/route_check.rs` used by the Rust fixture and bridge; 12 MCP tests + 2 route-check contract tests + real `iron dev` process tests pass (`dev_mcp_process` 1 pass with the six-tool list and `core_unavailable`; `dev_core_process` 3 pass: startup sync, view edit, refusal and recovery in a probe app, plus a copy of the real `examples/core-studio` app serving a changed destroy guard `409` to `423` and full CRUD after a core view edit) |
| A2-13 | Shipped | `iron certify --json` schema-1 report + verdict/next actions; 6 certify tests pass including seeded failure; live fixture run passed under spec 9 |
| A2-15 | Shipped | `devise_for_admins_scopes.json` two-scope case passes on iron and Go under spec v11; `AUTH_SCOPES.md` / AUTH-14 notes updated |
| A2-17 | Shipped | `deploy:init` writes Dockerfile, `.dockerignore`, health-checked `deploy.json`; `smoke` checks `/`, `/health`, `/ready` and a distinct scaffolded `GET /posts`; real generated-app smoke passed (74.65 s); Docker build unverified |
| A2-19 | Open (GO-04..GO-06 shipped in-repo; spike complete) | `GO_RELOAD_SPIKE.md` + `go/spike/` 7 trials: restart 70.430 ms failed window / 3,109 failed requests; handoff 65.508 ms first new request / 0 failures across 5,143 load requests; go for process handoff, no-go for shared-library/in-process; GO-04/GO-05/GO-06 shipped in `go/host` with four shared cases; canonical repo URL returned 404, so the card stays open on canonical review and GO-RELOAD-01 |
| A2-21 | Shipped: clean-commit records verified | Docs truth-up, 43 pages, check:docs pass; `scripts/release-provenance.mjs` hashes the full source snapshot excluding generated release records (unsigned); `scripts/release-artifacts.mjs` regenerates the SBOM and records checksums for `target/release/iron.exe` and `target/sbom.cdx.json` (474 components) in `release/built-artifacts.json` + `BUILT_ARTIFACTS.sha256`. Generated release records do not count as dirty source files; both records are generated on a clean source commit (`dirty: false`) and committed as a records-only follow-up. `--check` accepts `HEAD` when it equals the recorded commit or one records-only follow-up commit whose parent is the recorded commit and that changes only the four generated release records, requires `dirty: false` and a clean working tree outside generated records, and rejects `--check --build`; both `--check` commands pass on the branch HEAD. Both unsigned; crate tarballs not covered; reproducible-build proof and external signing stay open |
| A2-05 | In review: PR #1 open; not merged or tagged | Canonical `Bindles/ironauth` PR #1 ([pull 1](https://github.com/Bindles/ironauth/pull/1), branch `feat/scopes` at `63afe8a`, five commits from base `main` `d58f4f5`: `3fed8a0`, `04e59f5`, `f06bc1b`, `da15527`, `63afe8a`) is open and mergeable clean. It adds scoped auth, `auth.scopes` vectors/drift sync, `MinPasswordLength` 15, one-use TOTP replay, scoped throttle-isolation tests (Go tests plus Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount` in `crates/iron-auth-core/tests/scopes.rs`) and two-scope benchmarks (`f06bc1b`), docs (`da15527`), and follow-up `63afe8a` (benchmark comment, historical note, Rust test reference). Local Go 1.27.5 checks pass (full suite at `f06bc1b`, focused scoped tests at `63afe8a`): `go vet ./...`, `go test ./...`, `go test -race ./...`, `go test ./conformance` (`scopes-sign-in-and-logout-isolation`) and `TestFixtureMatchesRustCheckout` against workspace vectors; docs/site checks pass; PR check `test` is green at `63afe8a` (also at `da15527`). Benchmark medians at `f06bc1b`: `CurrentUser` 2,741 ns/op (3,184 B/op, 44 allocs/op), two-scope `ScopedCurrentUser` 3,880 ns/op (3,888 B/op, 63 allocs/op), envelope read 3,652, parse 3,701, encode 1,707 ns/op; no speedup is claimed. Not shipped: PR not merged, `go/v1.0.0` not tagged; GSC-24/27 done on branch, GSC-25 non-goal, GSC-28 SQL notes only (no SQL adapter test), GSC-29/30 open |
| A2-20 | Blocked | Canonical `Bindles/ironauth` main `d58f4f5` has no passkey code, and `DECISIONS.md` ADR-001 keeps WebAuthn/passkeys out of scope for 1.x. A2-05 PR #1 (`feat/scopes` at `63afe8a`) is open, not merged or tagged; passkey parity needs that merge/tag plus an ADR-001 owner decision |

### Core Studio pass (verified 2026-12-21)

| Card | Result | Evidence |
|---|---|---|
| Core Studio vertical slice | Shipped | `iron-up` one tree with UP/Ruby/Python/Rust exact printings and `Rust-only: ` refusals with source lines; `src/iron.rs` emits the Iron controller and routes block; `iron core sync [--from VIEW] [--check]`; `iron dev` watches `core/`, runs startup sync, rebuilds only on runtime changes and adopts the serving revision only when the build served it; MCP `get_core_state` and `get_errors` core entry; `examples/core-studio` blog app (revision `13a449ecf83c`). Docs: `CORE_STUDIO.md`, `CORE_STUDIO_BLOG.md`, `CORE_STUDIO_2.md`, `examples/core-studio/README.md`, `DEV_MCP.md`, README, CHANGELOG, ROADMAP_2.0, RELEASE, BATTERIES, `crates/up/REPORT.md`, site registry, home page and the 2.0 board card. |
| CS-01 Multi-form views in the example | Shipped | `core/views/blog.py` and `blog.rs` checked in beside `blog.rb`; `checked_in_views_are_canonical_printings_of_the_tree` proves each equals `iron_up::print` and parses back; `smoke.sh` runs `iron core sync --from` for each view and ends with `--check` clean. `cargo test -p iron-up` 31 pass; `cargo test -p core-studio` 3 pass; `cargo test -p iron-cli --bin iron -- core mcp parses_core_sync` 30 pass; `dev_core_process` 2 pass; `dev_mcp_process` 1 pass; `bash examples/core-studio/smoke.sh` pass. |
| CS-02 Durable JSON store via `IRON_CORE_DATA` | Shipped | `emit_iron` reads `IRON_CORE_DATA` at first use (unset or empty keeps the in-memory store), loads and validates `next_id` and records from the JSON file (a missing file starts empty), saves after create, update and destroy with a temp file in the same folder renamed over the target, answers `500 {"error":"core store: <detail>"}` on a load error with the file untouched, refuses `create` with `500 {"error":"core store: record id space is exhausted"}` when `next_id` is already `i64::MAX`, and restores the in-memory state when a save fails. `cargo test -p iron-up` 32 pass (new `emitted_store_uses_iron_core_data_for_a_durable_json_file`); `cargo test -p core-studio` 7 pass (restart keeps records and `next_id`; corrupt, empty, wrongly typed and inconsistent files plus a directory path answer 500 and keep their bytes; a failed save rolls back create, update and destroy; an exhausted id space answers 500 without a change); `iron core sync --check` ok; `bash examples/core-studio/smoke.sh` pass. Docs: `CORE_STUDIO.md`, `CORE_STUDIO_2.md`, `examples/core-studio/README.md`, README, CHANGELOG, ROADMAP_2.0, RELEASE, BATTERIES. |
| Dev smoke test on the real example | Shipped | Third `dev_core_process` test copies `examples/core-studio` into a temporary app, builds it with `iron dev` in the shared workspace target folder and checks HTTP: `DELETE /posts/1` answers `409` before a `core/views/blog.rb` guard edit and `423` with `Published posts are locked` after the rebuild, then `PATCH` `200`, delete after unpublish `204` and `404`. `cargo test -p iron-cli --test dev_core_process` 3 pass; `cargo test -p iron-cli --test dev_mcp_process` 1 pass; `cargo test -p iron-up` 32 pass; `cargo test -p core-studio` 7 pass; `cargo test -p iron-cli --bin iron -- core mcp parses_core_sync` 30 pass; `bash examples/core-studio/smoke.sh` pass. |
| CS-03..CS-07 Phase 2 | Shipped | Wave A: guard in `update` (CS-03). Wave B: `length` validation rule (CS-04), many resources without associations (CS-05). Wave C: deploy shape (CS-06), HTTP behavior replay (CS-07). Closure record in `CORE_STUDIO_2.md`. |
| CS-08 Rollback and follow-up guards | Shipped | Last 5 synced revisions in `.iron/core-history/`, `history` in `get_core_state`, `iron core restore <revision>` (hash-checked, sync write path, no-write refusals), real-app restore rebuild, fresh store reads and bounded 2 s store lock, `iron smoke` runs `iron core verify` (5 checks), shared sync/preview plan comparison, docs source lint, `DEV_MCP.md` tool-list doc guard. `cargo test -p iron-cli --bin iron` 322 pass; `cargo test -p core-studio` 10 pass; `dev_core_process` 3 pass; `deploy_smoke` 3 pass. Details in `CORE_STUDIO_2.md` and `CORE_STUDIO.md`. |

### Go conformance pass (verified 2026-12-17)

| Card | Result | Evidence |
|---|---|---|
| GO-00 | Go conformance runner in `go/conformance` and `go/cmd/conformance`: schema-1 loader/validator, canonical hash, matchers, captures, HTTP/model host, fixture spawn and report/exit codes. Shared `cases_hash` equals iron's | `go test ./...` (runner/case tests plus legacy tests passed); `go vet ./...`; real CLI `--filter auth.` 4/4, `--filter orm.` 20/20 core and 21/21 `--level all`, unfiltered `--level all` 50 passed, 0 failed, 0 skipped (exit 0), and `--level core` 49 passed; spawned fixture CLI tests cover refusal and listen failure exit 1 and bad-argument exit 2 |
| GO-01 | Go fixture in `go/conformance/fixture` and `go/cmd/conformance-fixture`: fixture spec v6 handshake with `http`, `model`, `clock`, `audit`, `flags`, `tenancy`, `webhooks` and `media`, in-memory tables/models/seed/`given`/`/posts`, test clock, the `go/auth` router plus API-token routes, auth users synced with the `users` table, and adapters for all five battery hosts; passes all 50 shared cases | `go test ./...` (fixture auth/ORM/HTTP/auth-sync/audit/flags/tenancy/webhooks/media tests and spawned fixture CLI tests passed), real CLI reports 50 passed, 0 failed, 0 skipped (exit 0) with `cases_hash` `2209624b31d165bde5d51f3ee3b7261cc79f7cb53b09b2b69531be8fd7a07ee0` matching the iron report |

### Hot-reload pass (verified 2026-12-16)

All checks below exited 0 on the combined tree at commit `a9e9a51`.

| Card | Result | Evidence |
|---|---|---|
| H-01 | Reference-app reload watcher: 40 ms poll; old generation serves through builds and failed builds under `iron dev --refresh` via staged executable and loopback proxy port switch; save-to-detect median 14.0 ms ≤ 40 ms | `cargo test -p iron-cli dev::` (34 passed); clean seven-trial run at `a9e9a51`: detect 14.0 ms, 493 old-generation HTTP 200 responses during build with 0 failures, failed build keeps old generation; raw trials in `benchmarks/reload/results/a9e9a51.json` |
| H-02 | Reload budget harness on `examples/reference`: measures detect / rebuild / swap+warm / paint under `iron dev --refresh` and publishes machine, commit and raw trials at `a9e9a51` (control at `d6871ab`) | Clean seven-trial run exit 0: 14.0 / 2,031.9 / 240.3 / 36.0 ms medians (total 2,327.1 ms), down from 22.0 / 2,528.7 / 333.9 / 51.0 ms at `9f6ef8f`; only detect meets the 40/200/10/20 budget on this supervised process-restart path; method and limits in `PERFORMANCE_BUDGET.md` and `benchmarks/reload/README.md` |
| H-03 | Runtime error overlay: child stderr panic parser reports thread, file:line:col and message; proxy 5xx responses record HTTP status and path; `runtime_error` in the live status and SSE; overlay keeps the page loaded and the generation serving; cleared on the next successful generation | `cargo test -p hotreload-axum` (46 + 2 passed); `cargo test -p iron-cli dev::` (34 passed); headless Chromium smoke test at `a9e9a51`: handler panic showed "Runtime error — the server is still serving." with `examples\reference\src\controllers\home.rs:22:13: overlay probe boom`, `/` still returned 200 and the overlay cleared after restoring the source |
| H-04 | `iron doctor`: checklist for project, port, database, migrations, reload inputs and declared batteries with `[ok]`/`[warn]`/`[fail]` and a non-zero exit on hard failure | `cargo test -p iron-cli doctor::` (11 passed); `cargo test -p iron-cli cli::tests` (34 passed); `cargo build -p iron-cli`; sample run in `examples/reference` printed 6 checks (4 ok, 2 warn, 0 fail) |

A follow-up commit after the audit makes a child that exits before answering
fail the readiness wait at once (a startup panic no longer holds the loop for
the 30 s timeout), forwards non-UTF-8 stderr bytes unchanged, and keeps
`iron doctor` strictly read-only (it no longer opens SQLite, so it cannot
switch `journal_mode`); `cargo test -p iron-cli dev::` (35 passed),
`doctor::` (11 passed), `cargo test -p hotreload-axum` (46 + 2 passed),
`cargo fmt --check`.

### Reload speed pass (verified 2026-12-16)

The second 2026-12-16 pass at commit `ca6e32a` cut the total reload median
from 2,327.1 ms to 1,841.5 ms and tested the experimental routes below.

| Card | Result | Evidence |
|---|---|---|
| S-01 | Dev build strips the final binary (`-C strip=symbols -C debuginfo=0` on the final-unit `cargo rustc --bin` invocation) while keeping dependency fingerprints shared | Clean seven-trial run at `ca6e32a`: rebuild median 1,568.3 ms (was 2,031.9 ms), exe 137 MB → 10 MB; `cargo test -p iron-cli dev::` (36 passed); raw trials in `benchmarks/reload/results/ca6e32a.json` |
| S-02 | Refresh client swaps a script-free page's body in place instead of navigating (EventSource stays open, scroll kept; script pages, changed `<head>`, redirects and fetch failures fall back to reload; a pending fetch keeps a fresh error overlay); harness probe re-arms for in-page updates and records diagnostic `dom_update_ms` | Clean run at `ca6e32a`: paint median 26.0 ms (was 36.0 ms), `dom_update_ms` 4.0 ms; `cargo test -p hotreload-axum --lib` (46 passed); safety checks passed: 310 old-generation HTTP 200 responses during build, 0 failures, failed build kept old generation; `cargo fmt --check` |
| S-03 | Fix the inverted early-exit closure in `activate`: the previous audit fix returned true while the child was alive, so every refresh swap reported "exited before it was ready" | Reproduced with a real `iron dev --refresh` run, fixed to `status.is_some()` and extracted into a tested `child_exited` helper; re-ran the clean harness exit 0 and `cargo test -p iron-cli dev::` (36 passed) |
| S-04 | Experimental routes measured and rejected: nightly Cranelift (~5-10% gain), parallel frontend (no incremental gain), in-process `cdylib` prototype (249.5 ms fresh `dlopen`, no swap win), paint prototypes (reload 38 ms double-rAF vs DOM swap 22 ms; uncapping flags rejected), published hot patchers (`subsecond`/`rustd`/`blaze`/`Relax`; MSVC-only or untested on Windows GNU) | Numbers and links in `PERFORMANCE_BUDGET.md` (Reload speed experiments) and `HOT_RELOAD.md`; prototypes were kept out of the tree |

### Reload speed pass 15 (verified 2026-12-18)

Pass 15 at `109abf9` cut host activation without changing hot-slice compile
rebuild. `pe_loader::manual_symbol` binary-searches the sorted PE export name
table (a sorted multi-export unit test covers it); an interleaved scratch probe
dropped the symbol phase from 2.4-3.8 ms to 0.2-0.3 ms per image and controller
host load+build from 2.7-3.9 ms to 0.6-0.9 ms. Routes payloads now omit cached
action objects once host action slots are current (route host load+build probe
1.2-1.4 ms -> 0.6-0.8 ms); the flag becomes true only after the activation
reply confirms success, resets on any activation error, controller fallback or
preflight failure, and the host rejects a zero-action route payload until an
action image was written into its slots. Tests cover zero-action `IRONRT01`
round-trip, host plan rejection without installed slots and the flag
transitions. A route edit after a controller hot edit keeps the active slots.
Clean
controller gate run at `109abf9` (`benchmarks/reload/results/109abf9.json`):
detect 4.0 (raw 3-10 plus shared-host outliers 53 and 67 ms), rebuild 2.1 (trial
1 shared-host outlier 180.3 ms, compile 178.4 ms; trials 2-7 1.7-2.6 ms literal
patch, patch 0.2-0.4 ms), swap/warm 1.6 (raw 1.5-2.2; down from 3.5 ms at
`7a2b60d`), paint 10.0 ms (two-frame diagnostic 25.0), total 30.3 ms; all five
gate rows and both safety checks pass (27 old-generation 200 responses over 35
requests with 0 failures; failed build kept generation 2). Clean route run at
`0511ae3` (code `109abf9`, `benchmarks/reload/results/routes-0511ae3.json`):
detect 3.0, rebuild 137.6 (hot compile 136.4, raw 132.5-139.9), swap 1.4 (down
from 6.1 ms at `7a2b60d`), request 4.0 ms, total 148.0 ms (raw 141.9-149.3)
against 531.8 ms full-plugin fallback; all 7 trials hot and all checks pass.
Clean nine-phase soak at `1a95111` (code `109abf9`,
`benchmarks/reload/results/soak-1a95111.json`): 15 unloaded controller reloads
median 150 ms (reload raw 132-209; rebuild 133.0 ms, raw 127.2-150.7), 15
literal reloads median 6 ms (reload raw 5-63; rebuild 1.7 ms, patch 0.2 ms),
3,635 concurrent requests through 15 mixed
reloads (8 hot compiles, 7 literal patches) with 0 bad responses and 14
editions, failed-build recovery 240 ms (rebuild 223.5 ms), rapid saves
converged in 245 ms, route add/remove 153/161 ms, controller then route
add/remove 130/144/144 ms (`about_served_edition` true), 30 generations on one
host pid with +1.38 MiB working / +1.48 MiB private, duplicate-route failure
kept generation 84 serving with `/about` 404 and recovered through the full
plugin in 533 ms (post-recovery route add 530 ms). Not adopted: `codegen-units=3`
beat `cgu5` only on comment-only route edits (79-89 vs 103-107 ms) and lost on
real route edits (135.1 vs 133.8 ms) and controller edits (132.2 vs 131.0 ms),
so cgu5 stays; `cgu2` was mixed; `cgu11` measured 181.0 vs 137.8 ms controller
and 199.4 vs 103.4 ms route; `cgu1` and `-C mir-opt-level=0` failed the hot
path; incremental off measured 142.6 vs 137.8 ms controller and 198.9 vs
103.4 ms route. Hot-slice compile rebuild is unchanged. `cargo fmt --all --
--check`, `cargo test --locked -p iron-cli --bin iron dev::` (101 passed),
`cargo build --locked -p iron-cli -p reference`, `bun test
benchmarks/reload/gate.test.mjs` and `bun benchmarks/reload/gate.mjs --latest`
passed; after the audit fixes, `cargo test --locked -p iron-cli --bin iron
dev::` passed (101 tests) and `cargo fmt --all -- --check` passed. Runs were
local on the Windows reference host; live CI at commit `f4d513c` later passed `cargo test --workspace` and `cargo fmt --all --check` (CI run `50629977150`).

### Reload speed passes 10-11 (verified 2026-12-18)

The tenth pass added a guarded same-length plain string-literal fast path to
the controller hot slice, per-trial `rebuild_path`/`hot_compile_ms`/
`literal_patch_ms` evidence to `benchmarks/reload/measure.mjs`, the settled
failed-build status check, and the reproducible local soak
`benchmarks/reload/soak.mjs`. The eleventh pass hardened the guard to accept
only direct `const NAME: &str = "...";` initializers whose constant is passed
only as a bare runtime argument (rejecting raw CR/LF, escapes, other
const/static items, const functions/blocks, patterns, attributes, local macros
and method/index uses), required exactly one matching `.rdata` descriptor with
a zero-offset section-base symbol and rejected payload/descriptor overlap in
the CLI object patch; any failure falls back to rustc. It also alternated 8
rustc hot compiles and 7 literal patches under concurrent GET traffic in the
soak. Clean controller run at `9665c00`: detect 8.0 ms (raw 2-68, one 68 ms
outlier), rebuild 1.6 ms, swap/warm 4.0 ms, paint 15.0 ms (two-frame
diagnostic 31.0 ms), total 29.1 ms; all five gate rows and both safety checks
pass (`benchmarks/reload/results/9665c00.json`). Trial 1 was a length-changing
controller edit on captured rustc (176.1 ms rebuild; 263.0 ms total); trials
2-7 were same-length literal patches (1.5-2.1 ms rebuild, 0.2-0.3 ms patch).
General non-literal controller compiles still use rustc at roughly 180-210 ms
depending on host noise. Clean route run at `9665c00`: detect 3.0, rebuild
184.1 (hot compile 183.0), swap 6.6, request 4.0 ms, total 199.5 ms against
481.3 ms full-plugin fallback (`benchmarks/reload/results/routes-9665c00.json`,
`benchmarks/reload/ROUTES.md`; previous clean `0d491d0`: 201.6 ms against
501.6 ms). Clean nine-phase local soak (`benchmarks/reload/results/soak-9665c00.json`):
15 unloaded controller reloads median 195 ms (rebuild 181.4 ms), 15 literal
reloads median 9 ms (rebuild 1.7 ms, patch 0.3 ms), 15 mixed reloads (8 hot
compiles, 7 literal patches) under 16 concurrent `GET /` workers with 5,189
requests, 0 bad responses and 14 editions seen, failed build kept generation 1
and recovered in 182 ms, route add/remove 208/214 ms, route add/remove after a
controller edit 221/217/212 ms serving the new action, rapid saves converging
in 351 ms, 30 generations (15 hot compiles, 15 literal patches) on one host pid
with same-host/all-hot-slot indirect evidence and +1.66 MiB working / +2.21 MiB
private, and duplicate-route failure keeping generation 84 serving with
`/about` 404 and recovering through the full plugin in 485 ms (post-recovery
route add 496 ms). `cargo test -p iron-cli --bin iron dev::` passed (95 tests,
including guard cases and malformed-object descriptor tests); `bun test
benchmarks/reload/gate.test.mjs` passed (10 tests); `cargo fmt --check` on the
changed Rust files passed. Not adopted: the general rustc compile floor was
not lowered; the literal fast path only covers same-length plain string
literals in direct const initializers passed as bare runtime arguments.

### Reload speed pass 9 (verified 2026-12-18)

The ninth pass split `Router::register_with<C>` into a small generic wrapper
and a non-generic `register_handler` core (route-slice scratch probe 236.2 to
194.3 ms), cached the mapped scaffold image in the thin host across hot reloads,
set the route slot before the scaffold build with rollback of the previous
route slot on build or prepare failure, and moved action-slot writes after
build and prepare success just before the generation swap. Clean controller
run at `58874fa`: detect 2.0 ms, rebuild 187.1 ms, swap/warm 4.1 ms, paint
14.0 ms (two-frame diagnostic 30.0 ms), total 210.8 ms; all five gate rows and
both safety checks pass (`benchmarks/reload/results/58874fa.json`). Clean route
run at `b75d0ca`: detect 3.0, rebuild 188.8 (hot compile 187.5), swap 6.3,
request 4.0 ms, total 206.1 ms over seven hot-path trials against 505.9 ms for
one full plugin fallback edit (`benchmarks/reload/results/routes-b75d0ca.json`,
`benchmarks/reload/ROUTES.md`; previous clean run at `3d6be46`: 202.8 ms
against 500.1 ms; at `9998387`: 253.7 ms against 554.2 ms). The route
benchmark tolerates stdout/stderr pipe order without inflating request timing
(`3d6be46`, `b75d0ca`); `cargo test -p iron-cli --bin iron dev::` passed (89
tests, two new slot rollback/no-partial-write tests) after the follow-up moved
the cached scaffold library into `Host.libraries`, replaced repeated route
restores with a drop guard, validated action slots before writing, and
documented that slots are process-wide for in-flight old-generation requests.
Local soak (not CI): 15 controller
reloads median 208 ms, 4,258 concurrent requests through swaps with 0 bad
responses, failed build keeps generation 21 and its edition with the error
reported and recovers in 191 ms, route add/remove 200/208 ms with `/about`
flipping 404/200/404, rapid saves converge on the last edit, a duplicate-route
draw failure keeps the old generation serving without installing the new route
and recovers, a route edit after a controller edit serves the new action, 24
cached scaffold reloads across 30 generations, and memory grew 6.57 MiB working
/ 7.41 MiB private. Not adopted: controller type erasure, `opt-level=1`,
frontend job tuning and unstable rustc flags gave no stable controller-slice
win.

### Reload speed pass 8 (verified 2026-12-18)

The eighth pass measures paint with a 0 ms timer after the first
`requestAnimationFrame` callback following the DOM change (after that frame's
renderer paint; display presentation is not observable from the page); the
two-animation-frame timestamp stays as the diagnostic `paint_two_frames_ms`.
The official paint wait no longer waits for the diagnostic, the diagnostic is
read best-effort after paint, and probe stamps carry their expected edition.
Budgets, the total formula and the gate logic are unchanged. `gate.mjs
--latest` checks the newest recorded result; the new CI job `reload` ran
`gate.test.mjs` and gated the latest recorded clean run. The live CI benchmark
and gate landed later: the `reload` job now runs `gate.mjs --run` on
`windows-latest` with the Windows GNU toolchain and Playwright Chromium,
uploading `reload-live` artifacts; A2-08 closed on its first green live CI run (2026-12-20). Result metadata now describes the persistent thin
host and the supervised restart fallback; the `examples/reference/bench`
script keeps the historical two-frame definition and is labelled as such. A
changed-source compile probe rejected `codegen-units=1` for hot slices (221.1
vs 189.4 ms controller, 278.1 vs 239.8 ms routes, 7 samples each; cgu
6/8/11/16 gave no controller-slice win); incremental helped routes (239.8 vs
272.0 ms) and was near neutral on the controller slice (189.4 vs 192.6 ms), so
cgu 5 and incremental stay; the embedded host source lost an unused `mut`
warning. Clean run at `fcfd795`: detect 2.0 ms, rebuild 181.0 ms, swap/warm
4.0 ms, paint 9.0 ms (two-frame diagnostic 24.0 ms), total 195.7 ms; all five
gate rows and both safety checks pass. Raw trials:
`benchmarks/reload/results/fcfd795.json`.

### Reload speed pass 7 (verified 2026-12-18)

The seventh pass pruned the hot-slice `-L` search path (one flat hard-link
metadata directory plus direct, proc-macro and native directories; scratch
probe 142.7 vs 171.5 ms median), moved the dispatch slot tables into the host
(`__iron_hot_slot`, `__iron_hot_routes_slot`) and added a guarded route-table
hot slice (`src/routes.rs`, `__iron_hot_routes`, `IRONRT01` payload with cached
action objects). Clean controller run at `38125f3`: detect 9.0 ms, rebuild
182.1 ms (within the 200 ms budget), swap/warm 4.2 ms, paint 32.0 ms (over
20 ms), total 228.6 ms; both safety checks passed and the gate now fails paint
only. Route benchmark at `9998387` (`benchmarks/reload/routes.mjs`, spike note
`benchmarks/reload/ROUTES.md`): detect 3.0, rebuild 238.3, swap 9.0, request
4.0 ms, total 253.7 ms median over seven hot-path trials (`GET /about` flipped
404/200 as expected, `GET /` kept serving), against 554.2 ms total for one full
plugin fallback edit in the same run. Raw trials:
`benchmarks/reload/results/38125f3.json` and
`benchmarks/reload/results/routes-9998387.json`.

### Reload speed pass 6 (verified 2026-12-16)

The sixth 2026-12-16 pass mapped the guarded controller hot slice's object
files directly in the host and removed the per-edit `rust-lld` spawn. The
final clean run at `0ed78dc` brought the seven-trial rebuild median under its
200 ms budget: detect 8.0 ms, rebuild 173.7 ms, swap/warm 3.5 ms, paint
27.0 ms, DOM update 4.0 ms, total 211.3 ms (inside the 270 ms total budget;
paint still over 20 ms). Safety checks passed: 31 old-generation HTTP 200
responses during build (41 requests during the check, 0 failures), 6
new-generation 200 responses after ready, and a failed build kept generation
2 at HTTP 200 with the error reported.

| Card | Result | Evidence |
|---|---|---|
| S-14 | Direct in-memory hot-slice mapping: scaffold exports `__iron_hot_slot_N` dispatch slots and the expanded controller compiles `__iron_hot_action_N` wrappers; a watcher thread reads object files while rustc closes them; CLI preflights COFF objects against host exports/runtime symbols; host maps objects near the host module (sections, relocations 1/3/4, import slots, jump thunks, sorted `.pdata` + `RtlAddFunctionTable`, protections), patches slots, calls scaffold build; no `rust-lld` spawn per hot edit; guard scope unchanged; host activation rejection retries the full plugin once and disables the hot path; failures fall back to full plugin | Official clean run at `0ed78dc`: rebuild median 173.7 ms (raw 172.3-190.3), swap/warm 3.5 ms, total 211.3 ms; initial clean run at `53309e0` measured rebuild 187.0 ms / total 228.6 ms in `benchmarks/reload/results/53309e0.json`; 60 `dev::` tests passed (adds 6 COFF parse/preflight tests); raw trials in `benchmarks/reload/results/0ed78dc.json` |
| S-15 | Safety and fallback verification for the direct mapper: local probes confirmed a broken controller edit keeps the old generation with the error and unchanged generation counter, a panic in a hot action unwinds and leaves the host alive (restore hot edit succeeds), a forced host hot-activation rejection retries the full plugin and serves the new edition with the old generation serving until swap, a non-controller edit falls back to the full plugin and disables the hot path, and old hot images stay mapped | Local probe results: hot 172.3 ms / generation 2; failed build old served, generation 2 unchanged; recovery hot 164.5 ms / generation 3; panic probe host alive, restore Ready in 3.4 ms; forced rejection logs `hot activation failed; rebuilding the full plugin`, full plugin generation 2 serves new edition, later edits use full plugin; routes fallback logs `changed files [routes.rs] are not controller-only` (historical: pass 7 moved `routes.rs` to its own hot slice); official harness checks at `0ed78dc` passed (31 old-generation 200s, 0 failures, failed build kept generation 2) |

### Reload speed pass 5 (verified 2026-12-16)

The fifth 2026-12-16 pass at `895e6b2` cut the clean seven-trial total from
462.7 ms to 260.7 ms; audit hardening at `77b751f` brought the final clean
run to 245.0 ms (inside the 270 ms total budget): detect 2.0 ms, rebuild
220.4 ms, swap/warm 1.0 ms, paint 24.0 ms, DOM update 4.0 ms. Safety checks
passed: 240 old-generation HTTP 200 responses during build (2,488 requests
during the check, 0 failures), 8 new-generation 200 responses after ready, and
a failed build kept generation 2 at HTTP 200 with the error reported.

| Card | Result | Evidence |
|---|---|---|
| S-11 | Guarded controller hot slice: setup discovers one simple controller, prebuilds a scaffold against the captured app `rmeta` and warms an incremental hot compile; controller-only edits (same type, struct block, action signatures) expand `#[iron::controller]` to the plain `iron::Controller` impl, compile `--emit=obj` at opt 0/cgu 5, and link before the scaffold rlib with `--allow-multiple-definition`; anything else falls back to the full plugin and disables the hot path for the session; hot activation sends `skip-prepare|` | Official clean run at `77b751f`: rebuild 220.4 ms, swap/warm 1.0 ms, total 245.0 ms; scratch contender `hot-slice-2` save→HTTP 244.8 ms, 89,088 B DLL; 54 `dev::` tests passed (includes parser/guard/generator tests); hot compile failures retry the full plugin (crate-root probe passed) |
| S-12 | Full plugin uses `--emit=obj` + cgu 11 (opt 1, fast-isel, debug-assertions off); `rust-lld` writes DLL bytes to a per-generation named pipe; host manual PE loader maps images and activates raw bytes via POST `/__iron_dev/activate_bytes` (fallback `LoadLibraryW`, 501 for chunked bodies); old images stay mapped; invalid/corrupt bytes keep the old generation | Official run at `77b751f`: 240 old-generation HTTP 200 responses during build (2,488 requests checked), 8 new-generation 200 after ready, 0 failures; failed build kept generation 2; manual PE loader routes non-boilerplate TLS images to `LoadLibraryW`; raw trials in `benchmarks/reload/results/77b751f.json` |
| S-13 | Second speed tournament (six scratch contenders): adopted `hot-slice-2`, `rustc-tuner-2` (full plugin build 402.4 vs 445.3 ms) and `reflective-loader` (activation 3.2 vs 21.7 ms, link 57.8 vs 67.0 ms); skipped `framework-host` (axum/tower extern paths build-hash specific), used `stability-matrix` evidence (73/73 checks on HEAD `470e6d7`, 60-gen soak), kept watcher/paint after `watcher-paint-2` found no gain | `benchmarks/reload/README.md`, `PERFORMANCE_BUDGET.md`, `HOT_RELOAD.md`; 245.0 ms is 47.1% below `0a9f515`'s 462.7 ms and 4.9× faster than `cf6cbc4`'s 1,192.6 ms; rebuild/paint remain over individual budgets; hot slice is single-controller, services reuse, dev overflow-checks off and TLS routing limits documented |

### Reload speed pass 4 (verified 2026-12-16)

The fourth 2026-12-16 pass at `6d73d5a` cut the clean seven-trial total from
1,192.6 ms to 479.9 ms with the persistent thin-plugin host, tournament-tuned
plugin flags and native Windows watcher; audit hardening at `0a9f515` re-ran
clean and measured 3.0 / 409.8 / 24.6 / 27.0 ms (total 462.7 ms; DOM update
4.0 ms). Safety checks passed: 73 old-generation HTTP 200 responses during
build (87 requests, 0 failures) and a failed build kept generation 2 at HTTP
200.

| Card | Result | Evidence |
|---|---|---|
| S-08 | Persistent thin-plugin host on Windows GNU: host compiled from captured bin args; source edits compile a tuned plugin from copied app sources + generated entrypoint, link with rust-lld against a cached reduced host import lib, activate via POST `/__iron_dev/activate`; host runs prepare on a fresh Tokio runtime and swaps router, keeping old DLLs mapped; non-Windows/setup/link failures fall back to replay/restart (compile errors keep old generation; later generations reuse host `AppServices` and do not re-run setup done directly in `build()` beyond services, documented limitation); plugin uses fast-isel, cgu 16, debug-assertions off, metadata+link emit, entrypoint-only `.def`, gc/strip/icf and compact alignment | Clean run at `0a9f515`: rebuild 409.8 ms, swap/warm 24.6 ms, total 462.7 ms; 51 `dev::` tests passed; raw trials in `benchmarks/reload/results/0a9f515.json` |
| S-09 | Native Windows watcher using `FindFirstChangeNotificationW` on root (non-recursive) + `src`/`config`/`views`/`public` (recursive) with `WaitForMultipleObjects`; 40 ms poll remains fallback | Detect median 3.0 ms (was 12.0 ms); contender D measured 9.2 ms vs 30.5 ms poll; no target/ wakeups |
| S-10 | Four-contender speed tournament in scratch with serial judge round: A thin runtime flags 478.8 ms (adopted), B direct cached-link exe 756.3 ms (not adopted), C hot-slice controller plugin 263.4 ms (scoped prototype, not adopted), D native watcher/paint study (watcher adopted); combined official result 462.7 ms at `0a9f515` (2.6× faster than 1,192.6 ms) | `benchmarks/reload/README.md`, `PERFORMANCE_BUDGET.md`; scratch benchmarks under temp `iron-arena` |

### Reload speed pass 3 (verified 2026-12-16)

The third 2026-12-16 pass, published after audit hardening at commit
`cf6cbc4`, cut the total reload median from 1,841.5 ms to 1,192.6 ms and the
rebuild median from 1,568.3 ms to 915.6 ms (the pre-hardening clean run at
`57b302c` measured total 1,207.4 ms and rebuild 937.1 ms).

| Card | Result | Evidence |
|---|---|---|
| S-05 | `iron dev` sets itself as `RUSTC_WRAPPER` (hidden early mode) on fast `cargo rustc --bin` builds, records the app package's exact lib+bin rustc invocations (args, cwd, env minus wrapper vars and `CARGO_MAKEFLAGS`), and replays them directly for `src/**/*.rs`-only edits; adds `--config profile.dev.package.<package>.debug=0`; parses JSON diagnostics for terminal/overlay (ANSI stripped for overlay); manifest/config/`.env` edits or unusable snapshots run cargo; failed replay keeps the old generation and test harness matches `build failed` for cargo and replay | Clean seven-trial run at `cf6cbc4`: rebuild 915.6 ms (was 1,568.3 ms), total 1,192.6 ms (was 1,841.5 ms), detect 12.0 ms, swap/warm 232.8 ms, paint 29.0 ms, DOM update 4.0 ms; safety checks passed: 163 old-generation HTTP 200 responses during build (221 requests checked), 0 failures, failed build kept old generation at HTTP 200/generation 2 with compiler error in status; `cargo test -p iron-cli dev::` (50 passed); `cargo fmt -p iron-cli -- --check`; raw trials in `benchmarks/reload/results/cf6cbc4.json` |
| S-06 | Thin-plugin DLL spike (not adopted): synthetic tiny DLLs fresh-load in 0.6-2.4 ms; host-exe exports + plugin cdylib imports and framework Rust dylib + import lib work on Windows GNU; full reference cdylib still 10.1 MB / 249.5 ms fresh load; PE 65,535 export cap and Rust ABI/state caveats | Numbers in `PERFORMANCE_BUDGET.md` and `HOT_RELOAD.md`; next route to attack the ~230 ms swap floor needs a real thin-plugin reference prototype with the framework in a stable host |
| S-07 | Audit hardening: reject a lib-less snapshot when the binary links the package's own library via `--extern`; store snapshots under `target/debug/.iron-dev-replay-<package>` with owner-only Unix permissions (0700 dir, 0600 files) instead of system temp; skip capture when a compiler wrapper is configured via env, `.env`, or cargo config/`CARGO_HOME`; set internal wrapper env after `.env`; deploy with hard link and copy fallback | Added regression tests for own-library snapshots, bin-only snapshots, snapshot path, and wrapper config detection (50 `dev::` tests passed); clean harness at `cf6cbc4` passed both safety checks and produced `benchmarks/reload/results/cf6cbc4.json` |

### Auth mail pass (verified 2026-12-17)

| Card | Result | Evidence |
|---|---|---|
| AUTH-11 | Auth mail templates and i18n: `iron-auth-core` composes reset, confirmation, unlock, magic-link and security notices from `templates/auth/layout.html`, `action.{txt,html}` and `notice.{txt,html}` with `iron-i18n` catalogs `locales/auth/en.json` and `pl.json`. `AuthConfig::locale` selects English or Polish; an unsupported locale falls back to English. `Auth::with_mail_translations` reads only `auth.mail.*`, normalizes app locale keys by language subtag, and merges them over the built-ins (tested with French, a partial Polish override, a UI-only locale that adds no mail language, and missing-key fallback). Every auth `Email` carries a plain-text `body` and an HTML `html` body, and `iron_mail::AuthMailer` forwards both parts into a `multipart/alternative` message. Links use `path_prefix`; scope-aware links wait for AUTH-01 | `cargo test -p iron-auth-core --lib --test mail_templates` (66 unit + 4 integration passed); `cargo test -p iron-auth-core --doc with_mail_translations` (1 passed); `cargo test -p iron-mail auth_mailer` (2 passed); `cargo test -p iron-framework --lib auth::` (36 passed); `cargo test -p iron-framework --doc with_mail_translations` (1 passed); `cargo check --workspace --all-targets` (exit 0); `cargo clippy -p iron-auth-core --all-targets -- -D warnings` (exit 0); `cargo fmt --all -- --check` (exit 0) |

### Auth 1.0 wave (verified 2026-12-17)

| Card | Result | Evidence |
|---|---|---|
| AUTH-10 | View overrides and `auth:views`: `AuthConfig::views_dir` (derived from `Config::views_path` by the facade) renders `<page>.html` before built-in pages for 15 pages with escaped `{{name}}` placeholders and raw `{{content}}`; `iron generate auth:views [Scope] [--force] [--pretend]` writes starter templates | `cargo test -p iron-auth-core --test page_overrides` (1 passed); `cargo test -p iron-auth-core --lib page_templates` (2 passed); `cargo test -p iron-framework --test auth_templates` (1 passed); `cargo test -p iron-cli --bin iron auth_views` (4 passed) |
| AUTH-12 | Provider-neutral OAuth: Google, GitHub and Microsoft share one `OAuthProvider`/`OAuthApi`/`OAuthProfile` seam, per-provider state and PKCE flow, config/client normalization, routes `/oauth/<provider>/start|callback`, account linking/disconnect, page buttons, legacy Google API aliases and audit events; cross-provider subject collisions return 409 instead of adopting an account | `cargo test -p iron-auth-core --lib --tests` passed, including `oauth_providers` (5 passed); `cargo test -p iron-framework --features oauth --lib auth` (57 passed) and auth integration tests passed |
| AUTH-17 | Queued auth mail: `iron-mail` adds `AuthMailJob` and `QueuedAuthMailer` on the `mail` queue with one attempt and inline fallback when no queue exists or the adapter refuses the job; `AuthMailer::queued` builds it | `cargo test -p iron-mail --lib --tests` passed (23 unit, 6 auth_mail_job, 7 mail, 12 smtp) |
| AUTH-02 | Per-scope `AuthModules` selection: all 13 module flags default on, disabled modules return 404, hide page links/forms, and are refused by service calls; `confirmable=false` disables confirmation during normalization; disabling `two_factor_authenticatable` fails closed (403) for existing TOTP accounts instead of bypassing them | `cargo test -p iron-auth-core --test modules_email_delete` (8 passed); `cargo test -p iron-framework --test auth_modules` (2 passed, 3 with oauth); auth core and facade auth suites passed |
| AUTH-15 | Configurable email rules: `EmailRules` with `require_presence` and `EmailFormat::{Standard, Pattern, Any}` apply to registration, email changes and OAuth profiles; defaults keep the original shape check and `validatable=false` skips format only | included in `modules_email_delete` and `oauth_providers` tests; core lib and auth suites passed |
| AUTH-18 | Account deletion: password check, `POST /auth/account/delete` / `POST /auth/account` / `DELETE /auth/account`, store cascade for user, tokens, API tokens and TOTP, session/remember revocation, account-page form and `auth.account_deleted` audit event | included in `modules_email_delete` and facade `auth_modules` tests; `cargo test -p iron-framework --test auth_iron_store --test auth_sessions` passed |
| GO-03 | Go trace events: `go/trace` schema-1 ring, five events in order `route/match`, `controller/<name>`, `query/<name>`, `render/json`, `response/send`; fixture routes `GET /__conformance/trace`, `POST /__conformance/trace/clear` and `trace` capability while spec stays v7 | `go test ./trace ./conformance/fixture ./cmd/conformance-fixture` passed |

### Blog proof app pass (verified 2026-12-17)

| Card | Result | Evidence |
|---|---|---|
| PR-02 | Blog proof app now exercises all five batteries: ORM, auth, mail, storage and i18n. `examples/blog` exposes `build_with_mailer` and `build_in_memory_with_mailer`; `tests/mail.rs` drives the forgot and reset pages through `Application::call`, checks the reset link in text and HTML, the `multipart/alternative` message, the security notice and sign-in with the new password | `cargo test -p blog --test mail` (1 passed); `cargo check --workspace --all-targets` (exit 0); `cargo fmt --all -- --check` (exit 0) |

### Next wave after this pass

B-04, PR-01, PR-02, I-02, I-21, I-22, P-01 and P-02 landed (see the results table). PR-01 publishes the reference app's clean build (152.31 s), cold start
(61.3 ms median), requests per second (9,758.1 req/s median) and save-to-screen
(4,083.3 ms median) at commit `45e01ba`, with machine and raw trials in
`examples/reference/README.md` and `examples/reference/bench/results/45e01ba.json`.
H-01 and H-02 landed the reload-bar baseline at commit `9f6ef8f`: the watcher's
reference-app save-to-detect median is 22.0 ms (budget 40 ms), the old generation
serves through builds and failed builds under `iron dev --refresh`, and the
seven-trial rebuild / swap+warm / paint medians are 2,528.7 / 333.9 / 51.0 ms
(budget 200 / 10 / 20 ms), with machine and raw trials in
`benchmarks/reload/results/9f6ef8f.json` and `PERFORMANCE_BUDGET.md`. Those
three stages remain over budget on the supervised process-restart path; the
in-process `cdylib` generation swap is measured in `HOT_RELOAD.md`. I-02 landed
the shared schemas, fixture spec and core ORM/`/posts` HTTP cases; I-21 and I-22
run them end to end on the iron host, including the four ported `vectors.json`
auth cases under `conformance/cases/auth`. P-01 added the audit host adapter
under fixture spec v2, P-02 added the flags host adapter under fixture spec
v3, P-03 added the tenancy host adapter under fixture spec v4, P-04 added
the webhooks host adapter under fixture spec v5, P-05 added the media host
adapter under fixture spec v6 and P-06 added the jobs host adapter under
fixture spec v7, with five shared cases each; the AUTH-14 Devise test wave
added 13 Devise-sourced auth cases and the Go fixture `mail` capability on
2026-12-18, and the O-02 Rails ORM first wave added 14 Rails ActiveRecord
8.1.4.1-sourced ORM cases on 2026-12-18; the second wave added 31 direct
`iron::orm` Rails tests in `crates/iron/tests/rails_orm_port.rs` on memory and
SQLite. On 2026-12-20 the 2.0 pass added three trace cases (A2-04), the
`devise_for :admins` admin-scope case (A2-15), three storage cases with disk
adapters (A2-10), the shared route-check case (A2-12), and two ORM depth cases
for scoped uniqueness/contexts and transaction callbacks (A2-11), all under
fixture spec v9; GO-04..GO-06 added three more trace cases and the host HTTP semantics case under the same spec, and AUTH-14 positive unlock bumped the fixture to spec v10. AUTH-14 timeoutable added `Auth::with_clock` and the `Config.Now`-driven session timeout case at the same spec v10, and AUTH-14 positive confirmation bumped the fixture to spec v11 with `auth.confirmable` (default false), the `POST /__conformance/auth/confirmable` control route and the confirmation mail token case. The iron host now passes 100/100 with `--level all` (99/99 core).
The rememberable case also checks remember-cookie rotation, rotated-token resume and old-token refusal. AUTH-14 stays partial for the real Rails/Devise suite, which was not run here. The positive unlock case sends two bad passwords to reach lockout, uses the unlock mail token and signs in again. The timeoutable case keeps a session valid at 1,799 seconds on the fixture test clock and proves it expires exactly at 1,800 seconds; the Rust core and fixture use `Auth::with_clock` and Go uses `Config.Now`. O-02 stays partial: the first 14 Rails ORM cases (11 direct
ports, 3 documented adaptations) pass on iron and Go, and 31 direct `iron::orm`
Rails tests pass on memory and SQLite, while the wider model, association,
query and persistence suite and other gaps remain; validation contexts, scoped
uniqueness and transaction callbacks now have both shared cases and 10 direct
memory/SQLite tests, while the shared fixture model endpoint is still a
SQLite shim separate from `iron::orm`. PR-02 landed: the blog proof app now sends
auth mail through `iron_mail::AuthMailer` (see the blog proof app pass below).
B-02, B-03 and I-24 landed at `902fc48` (2026-12-17): `iron-schedule`
serves cron syntax, time zones with caller-supplied DST rules, a file leader
lease with fencing and explicit `Skip`/`RunOnce`/`RunAll` policies;
`iron-notifications` fans out to in-app, `iron-mail` and `iron-cable` channels
with `iron-jobs` delayed delivery and `iron-i18n` text; `ScheduledJobHook`
bridges scheduler runs to persistent jobs. PR-03 (`examples/saas`) and PR-04
(`examples/api`) landed in the same commit, closing all four proof apps. Audit
hardening landed at `05c5c0c` (2026-12-17): `next_n` continues past the
400-year cycle, leader leases renew and validate before each hook and before
saving (`with_lease_clock` for slow hooks), failed hooks keep the occurrence
due for retry (`RunAll` stops at the first failure), timezone rule changes
reseed cursors, duplicate notification channels are rejected, the SaaS
internal token is generated per process, and each API app owns its runtime
services. GO-00, GO-01, GO-02, GO-03, GO-04..GO-06 and GO-07 landed
the Go runner, fixture, trace events, host HTTP/trace middleware, the `mail`
capability and all 100 shared cases (all pass on Go, including the audit, flags,
tenancy, webhooks, media, jobs and trace adapters, 22 auth cases, 14
Rails-sourced or adapted ORM cases and the extended SQL case).
`AUTH-01/C-01..C-06` landed on iron: scoped core, Axum bridge, facade
mounts/tables/migrations, generator, isolation tests, shared `auth.scopes`
vector passing in Rust, and the reference app/fixture `admin` scope. Scoped
auth landed in the in-repo `go/` port on 2026-12-18 under `GO-AUTH-01`
(both scopes pass the legacy `auth.scopes` vector and the new shared
`auth.scopes` case; `go test ./...` and `go vet ./...` pass); canonical
`Bindles/ironauth` GSC port is in review on PR #1 (open, not merged or tagged). The
2026-12-16 hot-reload pass landed H-03 and H-04 at `a9e9a51`: the runtime panic/5xx overlay, `iron doctor`, final-unit fast-linker builds, the 5 ms readiness probe and `TCP_NODELAY`; the reload budget run at `a9e9a51` measures 14.0 / 2,031.9 / 240.3 / 36.0 ms medians (total 2,327.1 ms) in `benchmarks/reload/results/a9e9a51.json`, with the `d6871ab` control in `benchmarks/reload/results/d6871ab.json`. The third 2026-12-16 hot-reload pass landed S-05, S-06 and S-07 at `cf6cbc4`: rebuild 915.6 ms, swap/warm 232.8 ms, paint 29.0 ms, total 1,192.6 ms in `benchmarks/reload/results/cf6cbc4.json`, with the cargo-bypass replay adopted, its audit hardening applied, and the thin-plugin DLL spike recorded as the next swap route (the pre-hardening clean run at `57b302c` measured rebuild 937.1 ms and total 1,207.4 ms in `benchmarks/reload/results/57b302c.json`). The fourth 2026-12-16 hot-reload pass at `6d73d5a` landed S-08, S-09 and S-10: persistent thin-plugin host, native watcher and the four-contender tournament measured 479.9 ms total; audit fixes at `0a9f515` measured 3.0 / 409.8 / 24.6 / 27.0 ms medians (total 462.7 ms) in `benchmarks/reload/results/0a9f515.json`. The fifth 2026-12-16 hot-reload pass landed S-11, S-12 and S-13 at `895e6b2` (260.7 ms total) and was hardened at `77b751f`: guarded controller hot slice, object-only full plugin, named-pipe bytes, manual PE loader and full-plugin retry/TLS routing measured 2.0 / 220.4 / 1.0 / 24.0 ms medians (total 245.0 ms, inside the 270 ms total budget) in `benchmarks/reload/results/77b751f.json`, with both safety checks passing. The sixth 2026-12-16 hot-reload pass landed S-14 and S-15 at `0ed78dc`: direct in-memory hot-slice mapping measured 8.0 / 173.7 / 3.5 / 27.0 ms medians (total 211.3 ms, inside the 270 ms total budget and inside the 200 ms rebuild budget) in `benchmarks/reload/results/0ed78dc.json`, with both safety checks passing.

---

## Ready — after Now integrates

No Ready cards remain: PR-03 and PR-04 landed at `902fc48` (2026-12-17).

### Proof app pass (verified 2026-12-17)

| Card | Result | Evidence |
|---|---|---|
| PR-03 | `examples/saas` proves tenancy, policy, jobs, schedule and webhooks together: subdomain tenants fail closed and isolate data, `ProjectPolicy` checks member/admin actions, project creation enqueues a persisted provisioning job that survives a restart, cron cleanup/audit jobs use a leader lease with explicit `RunOnce`/`Skip` reports, and webhook events are signed, verified, replay-protected and retried per tenant; the internal worker token is generated per process unless `SAAS_INTERNAL_TOKEN` is set | `cargo test -p saas --all-targets` (3 lib + 6 integration passed); `cargo test -p saas --doc -- --test-threads=1` (2 passed); clippy and fmt clean |
| PR-04 | `examples/api` proves token, throttle, search, notification and trace together: scoped hashed bearer tokens from `iron::auth`/`iron-auth-core` authenticate requests (`401`/`403`), per-token/route `iron-throttle` returns `429` with headers, `iron-search` indexes and filters owner-scoped documents, `iron-notifications` fans out to in-app, `MemoryTransport` mail and a real `iron-cable::Server` over a recording bus, and development trace middleware captures a valid schema-1 trace with no raw bearer token; each app owns its runtime services | `cargo test -p api --all-targets` (6 integration passed); clippy and fmt clean |

**Why this order.** I-20 reuses I-10's generator files, so it cannot share a
wave with it. V-02 needs V-01's format. B-01 is the first battery because auth
mail (AUTH-11) needs it. Seeds come before the blog proof app because a new app
must have data on day one. The 2026-12-15 pass landed A11R, V-02..V-05, V-04T,
B-01, I-03, I-12, I-13, B-04, PR-01, H-01 and H-02.

---

## Next — the 1.0 batteries

| ID | Card | Depends | Owns | Done when |
|---|---|---|---|---|
| CONFORMANCE-AUTH | Shared `auth.scopes` vectors | — | `conformance/vectors.json` in both `Bindles/ironauth` and `Bindles/iron` | Vectors added to both copies (identical); the Rust runner and the in-repo Go port pass the fifth case (2026-12-18); canonical PR #1 (branch `feat/scopes` at `63afe8a`, vector commit `3fed8a0`) carries the matching vector and drift test, which pass locally and in PR CI; PR is open, not merged, so canonical `main` stays `go: absent` until merge/tag; HTTP-only; same edit as GSC-02 |
| AUTH-10 | Auth view templates and `auth:views` | B-01 | `iron-auth-core/src/page.rs`, `iron-cli/src/auth_views.rs` | ● done 2026-12-17: view overrides and `iron generate auth:views` |
| AUTH-12 | Provider-neutral OAuth | AUTH-10 | `iron-auth-core/src/oauth.rs`, new `provider.rs` | ● done 2026-12-17: Google, GitHub and Microsoft behind one `OAuthApi` seam |
| AUTH-13 | Passkey flows | AUTH-10 | passkey crate, new route module | ● done 2026-12-17: optional `passkey` feature wires enrollment, account-known sign-in, step-up, list/rename/remove, TOTP continuation and pages; passkey records are scope-filtered in shared stores, starts are throttled, and cleanup failures are audited; scripted core routes plus facade start/reject/store tests and the shared-store scope test pass; the built-in HTML has no WebAuthn client script and a real browser ceremony is unverified; discoverable sign-in is out of scope |
| AUTH-17 | Queued auth mail | AUTH-11, I-24 | `iron-auth-core` mail bridge, new job | ● done 2026-12-17: `AuthMailJob`/`QueuedAuthMailer` on `mail` with inline fallback |
| AUTH-01 | Multiple auth models and mounts | AUTH-10; `AUTH-01/C-01..C-06` (envelope core `C-02` before adapters) | auth core, adapters, schema, CLI | ● done 2026-12-18: User and Admin scopes, `U1–U17`, `T1–T10`, the shared `auth.scopes` vector and the shared scoped case pass on iron; the in-repo `go/` port passes both scopes vectors under `GO-AUTH-01`; canonical `Bindles/ironauth` GSC cards stay open |
| AUTH-02 | Per-model modules | AUTH-01 | auth config | ● done 2026-12-17: per-scope `AuthModules` selection enforces routes, pages and service calls |
| AUTH-15 | Email rules | AUTH-01 | auth config | ● done 2026-12-17: `EmailRules` presence and `EmailFormat` apply to register, email change and OAuth |
| AUTH-18 | Account deletion | AUTH-01 | auth routes and pages | ● done 2026-12-17: password check, store cascade and session/cookie revocation |
| AUTH-14 | Devise test port | AUTH-01..18 | conformance cases | ◐ partial 2026-12-20: 16 Devise-sourced shared auth cases (registerable, recoverable, confirmable, lockable, rememberable, trackable, timeoutable) plus the `devise_for :admins` admin-scope case (`auth.devise.admin_scopes`: two scopes on `/auth` and `/admin/auth`, register, sign in, isolated sign-out and cross-scope CSRF refusal) pass on iron and Go; the lockable positive unlock case (`auth.lockable.positive_unlock`) reaches fixture `auth.maximum_attempts` 2, captures the unlock mail token, unlocks and signs in again (unlock clears the account login throttle); the timeoutable case (`auth.timeoutable.session_timeout`) keeps a session valid at 1,799 seconds on the fixture test clock and proves it expires exactly at 1,800 seconds, with Rust `Auth::with_clock` and Go `Config.Now`; the positive confirmation case (`auth.confirmable.positive_confirmation`) turns confirmation on through the fixture control route, captures the confirmation mail token, proves unconfirmed sign-in is refused and signs in after confirmation; the rememberable case checks the remember cookie, rotated cookie issue on resume, rotated-token resume and old-token refusal, and the trackable case checks a second sign-in and `last_sign_in_ip`; Go fixture adds the `mail` capability and mailbox routes and matches the shared `conformance_session` cookie name; open part: the real Rails/Devise suite was not run in this workspace; shared kit is 100/100 `--level all` (99/99 core), hash `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb` |
| B-02 | Scheduler | I-24 | `crates/iron-schedule/**` | ● done 2026-12-17: cron syntax, fixed/DST zones, file leader lease with fencing, explicit missed-run policies, atomic state; audit hardening at `05c5c0c` adds long `next_n`, lease renewal before hooks/save, retry of failed occurrences and timezone-rule fingerprints; 89 tests + 49 doctests at `05c5c0c` |
| B-03 | Notifications | B-01, I-24 | `crates/iron-notifications/**` | ● done 2026-12-17: in-app store, mail and realtime fan-out, per-channel reports, delayed jobs and i18n; duplicate channels rejected at `05c5c0c`; 22 tests + 52 doctests at `05c5c0c` |
| ST-01 | S3 storage adapter | I-13 | `iron-storage` S3 module | ● done 2026-12-17: `S3Service`/`S3Config` with SigV4 (AWS test vector), path/virtual addressing, PUT/GET/HEAD/DELETE and encoded keys; 6 unit + 2 offline bucket tests pass; live bucket is I-25 |
| I-23 | Seeds in the fixture | B-04 | `examples/conformance/**` | ● done 2026-12-17: fixture seeds default rows on reset (Rust and Go tests) |
| I-24 | Job adapters and scheduler hook | — | `iron-jobs` adapters | ● done 2026-12-17: `FileAdapter` restart test plus `ScheduledJobHook`/`ScheduledJob` bridge; missed runs reported by the scheduler (`RunOnce`/`Skip`); failed hooks keep the occurrence due for retry at `05c5c0c`; 27 tests + 52 doctests at `05c5c0c` |
| I-25 | S3 object storage | ST-01 | `iron-storage` | ○ open: ignored `s3_live_bucket_upload_read_and_delete` test is ready for `IRON_S3_*`; no real bucket credentials in this workspace |
| O-01 | ORM first slice | — | `iron/src/orm/**` | ● done 2026-12-17: associations, validations and callbacks proven together in `examples/blog`; per-module tests pass |
| O-02 | Rails ORM test port | I-12 | `conformance/orm/**`, `crates/iron/tests/rails_orm_port.rs` | ◐ partial 2026-12-18: first wave of 14 Rails ActiveRecord 8.1.4.1-sourced or adapted shared ORM cases (11 direct ports, 3 documented adaptations) pass on iron and Go; second wave adds 31 direct `iron::orm` Rails 8.1.4.1 tests in `crates/iron/tests/rails_orm_port.rs` (persistence 4, timestamps 2, relations 5, associations 4, validations 2, callbacks 8, dirty tracking 4, nested attributes 1, optimistic locking 1) passing on memory and SQLite; sources, adaptations and gaps are listed in [`conformance/orm/README.md`](conformance/orm/README.md); shared kit is 82/82 `--level all` (81/81 core), hash `9197b90aa7e481f71169396c85a6880d7606a1522698ce38d4a3db8ed463f454`; open: the wider model, association, query and persistence Rails suite, validation contexts, uniqueness validation (iron `Validation` has no uniqueness rule), callback variants and `after_commit`, association-scope declarations, cached association proxies and locking on destroy are not ported; the shared fixture model endpoint is still a SQLite shim separate from `iron::orm` |
| ORM-01 | Typed row path | O-02 | ORM | ● done 2026-12-13: SQLite typed `find`/`where` measured 5/954 allocs/op (1.7–1.8x raw `find`, 1.05x raw `where` allocations) in `benchmarks/results/2026-12-13-orm-typed-row.md`; meets <10/row and <2x exit test; the derive-generated decoder is ORM-01b and the depended-on Rails port O-02 stays open |
| ORM-03 | Connection pool | — | ORM | ● done 2026-12-13: PostgreSQL/MySQL use bounded 8-connection pools with a 5 s checkout timeout; exhaustion is an error and one slow query does not hold a global lock; network diagnostic in `benchmarks/results/2026-12-13-network-orm.md`; no live DB round trip ran in this wave |
| ORM-05 | Changed-column updates | O-01 | ORM | ● done 2026-12-17: `Tracked` writes changed columns only; `update` 0.80x Rails (0.8477 raw) beats 0.70x target; plain `Model::save` unchanged |

**Not in 1.0:** deploy, GraphQL, CMS, MySQL, read replicas, provider-neutral
OAuth beyond GitHub and Microsoft, passkey UI beyond sign-in and enrollment.

### AUTH-01 split — session envelope and scopes (chat recovery)

The chat plan splits `AUTH-01` into six subcards. Their IDs are
**`AUTH-01/C-01`..`AUTH-01/C-06`**; they are not the standalone document cards
`C-00..C-07` in Now. Keep the two numbering schemes separate. The envelope
contract is [`auth-v2-session-envelope.md`](auth-v2-session-envelope.md) and the
Go plan is [`GO-PARITY.md`](GO-PARITY.md).

| ID | Card | Depends | Owns | Done when |
|---|---|---|---|---|
| `AUTH-01/C-01` | Scope config and registry | — | auth config, `AuthRegistry` | `scope`, `table_prefix`, per-scope cookie names and `AuthRegistry` exist; default `user` keeps current behavior; duplicate names/prefixes fail at startup. |
| `AUTH-01/C-02` | `auth.v2` envelope core | `AUTH-01/C-01` | auth core session envelope helper | One-key versioned JSON envelope with `scopes`; parse/write helpers; legacy flat keys read as `user`; malformed/unsupported fails closed; tests U1–U17 pass. Must land before any adapter work. |
| `AUTH-01/C-03` | Adapter bridge | `AUTH-01/C-02` | Axum/Actix bridge | Sign-in, rotation, sign-out and CSRF touch one scope only; other scopes survive; cookies are per scope; tests T1–T10 pass. |
| `AUTH-01/C-04` | Schema, migration and generator | `AUTH-01/C-01` | auth schema/store, CLI | Per-scope four-table schema with prefixed indexes on SQLite and Postgres; one idempotent migration per scope; `iron g auth <Scope>` wires mount, mailer and view path. |
| `AUTH-01/C-05` | Isolation tests and shared vectors | `AUTH-01/C-02`, `AUTH-01/C-03`, `AUTH-01/C-04` | tests, both `conformance/vectors.json` copies | Isolation cases pass, including T4; `auth.scopes` vectors added to both copies first and pass in Rust and the in-repo Go port; canonical Go stays tracked by GSC cards until it passes. |
| `AUTH-01/C-06` | Docs and reference app | `AUTH-01/C-03`, `AUTH-01/C-04`, `AUTH-01/C-05` | auth docs, `examples/reference` | Auth manual and examples updated; `examples/reference` has a second scope; the canonical feature table says `iron: pass, go: absent` until GSC-20; the in-repo port passes both scopes vectors. |

**Landed 2026-12-17:** `AUTH-01/C-01` (scope config and `AuthRegistry`) and
`AUTH-01/C-02` (`auth.v2` envelope core) are in `iron-auth-core` at commit
`6a541d2`, with the facade fields mapped in `crates/iron/src/auth/`.
`AUTH-01/C-03..C-06` landed on 2026-12-17: core `ScopedSession` per-request
envelope dispatch, scoped metadata/TOTP keys and `Principal.scope`; Axum bridge
per-scope anonymous CSRF and rotation that keeps other scopes; iron facade
`install_auth_in`/`auth_in`/`auth_scopes`, prefixed four-table schema and
idempotent migration with rollback, `iron generate auth <Scope>`; T1–T10 and
facade isolation/schema tests; the fifth shared `auth.scopes` vector passes in
Rust; `examples/reference` and the fixture mount `admin` at `/admin/auth`. The
2026-12-17 state said `auth.scopes: iron: pass, go: absent`; the in-repo Go port
landed scoped auth on 2026-12-18 under `GO-AUTH-01` and passes the same
vectors. Canonical `Bindles/ironauth` PR #1 (branch `feat/scopes` at `63afe8a`) passes the same scoped vectors and drift test locally and in PR CI, but is open, not merged or tagged. AUTH-01 as doctrine is done for the in-repo pair; the canonical Go claim waits on PR #1 merge/tag. Both follow-up checks are closed: the generation-swap
sign-in test passes in `crates/iron/tests/auth_scopes.rs` (named-scope stores
are host-owned) and the ignored Postgres migration test
`crates/iron/tests/auth_scopes_postgres.rs` passed against PostgreSQL 19.

`CONFORMANCE-AUTH` is the shared-vector card for both copies of
`conformance/vectors.json`; it is the same edit as `GSC-02`. Write the
`auth.scopes` vectors first and make them fail in both ports before
implementation. Auth cases are HTTP-only.

**Next move from the chats:** B-01, AUTH-11, P-01..P-06, AUTH-01 C-01..C-06,
I-23, ORM-05, O-01, B-02, B-03, I-24, PR-02, PR-03, PR-04, AUTH-10, AUTH-12,
AUTH-17, AUTH-02, AUTH-15, AUTH-18, GO-03, AUTH-13 and ST-01 landed, the
AUTH-14 Devise test wave and the O-02 Rails ORM waves landed partially,
and the ORM-01/ORM-03 evidence closed those cards. I-25 (one live S3 bucket
round trip), O-02 (remaining Rails ORM test port/runner) and the open AUTH-14
part (the real Rails/Devise suite) remains open, and the Go GSC cards are in review on canonical PR #1 (GSC-24/27 done on branch; GSC-25 explicit non-goal; GSC-28 SQL notes only, no SQL adapter test; GSC-29/30 open). The `auth.scopes` vector is in both copies of `conformance/vectors.json` and passes in Rust, the in-repo `go/` port and canonical PR #1's `feat/scopes` branch; canonical `main` stays `go: absent` until PR #1 merges and tags.
H-01/H-02 reload measurements landed at `9f6ef8f`; the latest local pass 15 runs
are `109abf9` (gate), `0511ae3` (route) and `1a95111` (soak). The next horizon is
[`ROADMAP_2.0.md`](ROADMAP_2.0.md) and
[`site/public/design/card-board/roadmap-2.0.json`](site/public/design/card-board/roadmap-2.0.json)
(19 cards in three capped waves; A2-14 merged into A2-11, A2-18 deferred).

---

## Gated — the port program

These cards wait on the conformance kit (I-12), the fixture (I-13), the iron
host (I-21) and one real end-to-end fixture (I-22). The plan says so in
[`LONGTERM_GOALS.md`](LONGTERM_GOALS.md); without the kit a port is only a crate
that compiles.

**Auth exception (chat recovery, 2026-12-15).** AUTH-01 and Go auth parity do
not wait for the new conformance kit. They extend the existing
`conformance/vectors.json` auth kit now: add `auth.scopes` vectors to both
copies first and make them fail in both ports (see
[`CONFORMANCE.md`](CONFORMANCE.md) §2.3 and `GSC-02` in
[`GO-PARITY.md`](GO-PARITY.md)). `GO-AUTH-01` remains the board gate once
`GO-02`/`AUTH-01` are ready; GSC-00..GSC-30 execute in `Bindles/ironauth`. PR #1 (`feat/scopes` at `63afe8a`) is open, not merged or tagged; GSC-24/27 are done on the branch, GSC-25 is an explicit non-goal, GSC-28 has SQL notes only (no SQL adapter test), and GSC-29/30 stay open.

### Ports

The six core crates exist with source and inline tests. Do **not** rebuild
them. The open work is the host adapter and the full fixture.

| ID | Card | Crate exists | Depends | Done when |
|---|---|---|---|---|
| P-01 | Audit host adapter | `iron-audit` ● | I-21, I-22 | Audit cases pass in the fixture |
| P-02 | Flags host adapter | `iron-flags` ● | I-21, I-22 | Flags cases pass; kill switch works |
| P-03 | Tenancy host adapter | `iron-tenancy` ● | I-21, I-22 | ● done 2026-12-17 (`ccf705b`): tenant isolation cases pass |
| P-04 | Webhooks host adapter | `iron-webhooks` ● | I-21, I-22 | ● done 2026-12-17 (`7cdb23e`): signed delivery, retry and replay pass |
| P-05 | Media host adapter | `iron-media` ● | I-21, I-22 | ● done 2026-12-17 (`9090193`): upload, variant and signed URL pass |
| P-06 | Jobs conformance | `iron-jobs` ● | I-21, I-22 | ● done 2026-12-17 (`093a93d`): five shared jobs and scheduler cases pass on iron and Go |

### Go host

| ID | Card | Depends | Done when |
|---|---|---|---|
| GO-00 | Go conformance runner | I-12 | ● done 2026-12-16: loads the same case files; hash equals iron's (see Go conformance pass above) |
| GO-01 | Go core | GO-00 | ● done 2026-12-20: Go fixture passes all 100 shared cases under fixture spec v11 (22 auth, 37 ORM including 14 Rails-sourced or adapted, the extended SQL case and 2 ORM depth cases, 6 trace, 2 http route-check/host semantics, 3 storage, 5 each audit/flags/tenancy/webhooks/media/jobs), adds the `mail` capability, mailbox capture, `/admin/auth` admin scope, disk storage, route-check and `go/host` HTTP/trace layers, and keeps auth users synced with the `users` table; its `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb` equals iron's; `go test ./...` and `go vet ./...` pass including the legacy `TestSharedVectors/scopes-sign-in-and-logout-isolation` vector |
| GO-02 | One battery in Go | GO-01 | ● done 2026-12-20: Go runner and fixture pass the shared cases for auth, ORM, audit, flags, tenancy, webhooks, media, jobs, storage and trace (100/100 with `--level all`, 99/99 core, 0 failed, 0 skipped; hash equals iron's) |
| GO-03 | Trace events in Go | GO-01, V-01 | ● done 2026-12-17: `go/trace` schema-1 ring and fixture `trace` capability produce the five events in order `route/match`, `controller/<name>`, `query/<name>`, `render/json`, `response/send`; `GET /__conformance/trace` and `POST /__conformance/trace/clear`; spec stays v7 |
| GO-04 | Go HTTP request core parity | GO-01, A2-04 | ● done 2026-12-20 in-repo: `go/host` router (`:param`, `*` wildcard for one or more non-empty segments, `AnyMethod`, method matching, HEAD via GET with empty body and Content-Length, JSON 404/405 with Allow in route registration order and HEAD after GET), `application/json; charset=utf-8`, request context (`RequestID`, `Route`, `Params`), `X-Request-Id` accept/echo; shared `http.host_semantics` passes on iron and Go | `go test ./...`, `go vet ./...`, real conformance CLIs pass 100/100 (99/99 core) with one hash; direct `go/host` and fixture tests plus Rust fixture tests cover `Allow` ordering, wildcard zero-segment 404, HEAD trace bytes, table jobs routes and negative routes; the single `featureRouteSpecs()` registry in `routes.go` owns handlers and trace metadata and is checked two-way against every route in `spec.json` (only `/auth` and `/admin/auth` are approved root aliases); `trace.go` derives labels from it and 405 traces keep the route label when the table sets one, with router fallback labels; dead method checks removed from `/webhooks/test` and `/files` and the dead `/files/:id` guard removed; direct Go and Rust fixture tests pin `/auth` roots and the JSON 404 response on trailing-slash paths; 405 route fallback uses `Allow: GET,HEAD,POST` |
| GO-05 | Go trace middleware parity | GO-03, A2-04 | ● done 2026-12-20 in-repo: `host.TraceMiddleware` owns generated `req-N` fallback (TRACE.md requires a non-empty string), X-Request-Id echo, request context, failed-request root controller `error` event, status `0` before a handler writes -> 200, conformance-path skip with no sequence use/echo/trace, HEAD trace bytes measured from the GET body, usable zero-value recorder, bounded default-50 concurrent ring and reset; Rust fixture adds matching echo/error/fallback behavior and `Application::mount_with_fallback` | direct `go/host` tests cover status `0`, failure trace, skip, sequence, HEAD bytes, explicit auth roots, `Recorder.AddBytes`, zero-value 50-entry ring bound and concurrent ring bound/reset; fixture direct tests pass on Go and Rust; shared trace cases pass with one hash |
| GO-06 | Shared HTTP/trace negative cases | GO-04, GO-05, A2-04 | ● done 2026-12-20 in-repo: four shared cases land: `http.host_semantics` (extended with exact `Allow` order for `/posts/:id`), `storage.blob.put_get_delete_and_round_trip` (pins `/storage/blobs/*` `Allow` order and bare-wildcard 404), `trace.failed_requests_and_unmatched_routes`, `trace.request_id.generated`, `trace.conformance_paths_not_traced`; fixture spec stays v9 with `HEAD /posts` named in its route table; absent X-Request-Id generates and echoes `req-1` per TRACE.md section 1.1 (not null) | both real conformance CLIs pass 100/100 (99/99 core) with the same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`; concurrent ring bound/reset is covered by direct Go host and fixture tests because shared case steps are sequential; direct Go and Rust fixture tests also cover `Allow` order, bare-wildcard 404, HEAD trace bytes and table jobs routes; `go test ./...`, `go vet ./...`, `cargo test -p iron-conformance`, `cargo test -p conformance-fixture` pass |
| GO-07 | Go remember-token rotation | GO-AUTH-01, AUTH-14 | ● done 2026-12-20 in-repo: `Resume` returns `*Resumed` with the user and one replacement remember token, atomically consumes the presented token, rejects missing, expired or blocked accounts without issuing a replacement, and deletes the replacement if session start fails; the HTTP handler validates CSRF before resuming, sends the rotated remember cookie on the resuming response and suppresses duplicate cookies; sign-in, register, reset, magic and Google actions revoke the rotated replacement before replacing or clearing the cookie, and a failed resume leaves the presented cookie untouched so it cannot clear a concurrent winner's fresh cookie | shared `auth.rememberable.remember_flag` asserts the remember cookie on resume, rotated-token resume in a new jar and old-token refusal; `go test ./...` and `go vet ./...` pass; both real conformance CLIs pass 100/100 (99/99 core) with one hash; old token replay cannot resume |
| GO-AUTH-01 | Scoped auth in Go | GO-02, AUTH-01; GSC-02 vectors first | ◐ partial 2026-12-20: the in-repo `go/` port passes User and Admin scopes on the legacy `auth.scopes` vectors, the shared `auth.scopes` case and the shared `devise_for :admins` case (`go test ./...`, `go vet ./...` pass; shared kit 100/100, 99 core, hash `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`); canonical `Bindles/ironauth` PR #1 (`feat/scopes` at `63afe8a`) implements scopes, vectors/drift, `MinPasswordLength` 15, one-use TOTP replay, scoped throttle tests and scoped benchmarks (`f06bc1b`, `da15527`), passing local `go vet/test/race`, conformance, drift and docs checks and PR CI `test`; PR open, mergeable, not merged, `go/v1.0.0` not tagged; GSC-24/27 done on branch, GSC-25 non-goal, GSC-28 SQL notes only (no SQL adapter test), GSC-29/30 open |

**The Go rule.** One `Worker` interface, two backends: process and shared
library. The process backend wins a tie because unload is real. Home:
`Bindles/gohotreload`. A feature is doctrine only when iron and Go both pass.

**Go auth parity plan.** `GO-AUTH-01` is planned as GSC-00..GSC-30 in
[`GO-PARITY.md`](GO-PARITY.md): scope config, versioned `auth.v2` envelope,
scope isolation, shared vectors, defaults alignment, TOTP replay and legacy-copy
cleanup. The parity target is canonical `Bindles/ironauth`; the in-repo `go/`
v0.1 copy is legacy and reconciled under GSC-25/GSC-29. Status 2026-12-20: canonical PR #1 (branch `feat/scopes`, head `63afe8a`, five commits from `d58f4f5`) is open and passes local `go vet/test/race`, conformance, drift and docs checks and PR CI `test`; `f06bc1b` adds scoped throttle tests and two-scope benchmarks recorded in canonical `PERFORMANCE.md` (`da15527`); not merged or tagged.

### Rails compatibility count

| ID | Card | Depends | Done when |
|---|---|---|---|
| RC-01 | Lobsters count | I-21 | Boot unchanged, list routes, hit each GET, record the table in `RAILS_COMPAT.md` |
| RC-02 | Discourse count | RC-01 | The stress test; same table, honest failures |

### Axum track

The Axum layers are thin and optional. Do not add conventions. Repo decision:
`Bindles/axum-kit` unless the user names another.

| ID | Card | Depends | Done when |
|---|---|---|---|
| AX-00 | Repo and contract | — | Repo named; Axum version, error shape and feature list fixed |
| AX-01 | Form and query decoder | AX-00 | Bad input returns a typed error; good input returns typed values |
| AX-02 | HTTP error type | AX-00 | One error maps to status and JSON body |
| AX-03 | Session and CSRF | AX-00 | A request without a token is refused; a valid token passes |
| AX-04 | Request id and tracing | AX-00 | Every response has an id; tracing is optional |
| AX-05 | Request test helpers | AX-00 | A route test sends a real request and reads the response |

### Laravel Rust track

Target: `Bindles/rust`, branch `0.x`. It is a fork. Recon first; do not
rebuild batteries Laravel already has.

| ID | Card | Depends | Done when |
|---|---|---|---|
| LV-00 | Verify the real gaps | — | A table shows what exists; only missing items become cards |
| LV-01 | Console / REPL | LV-00 | Query models by hand |
| LV-02 | Generators and migrations | LV-00 | One flow creates a model and its migration |
| LV-03 | Factories and seeds | LV-00 | Test data without hand-written rows |
| LV-04 | File storage | LV-00 | Upload, read, delete |
| LV-05 | i18n | LV-00 | A message and a validation error use a second locale |
| LV-06 | Scheduler | LV-00 | A scheduled task runs without an external queue |
| LV-10 | Outbound webhooks | LV-00 | Signed delivery and retry |
| LV-11 | Split after recon | LV-00 | Worker, WebSocket, identity and PDF each get a narrow card |

---

## The long board

The following tracks already have their own files. The linked file is the
board of record for that track; this board carries only the gate. For cards on
this board, this file is the source of truth for status. The other documents
describe contracts, not status.

| Track | File | What it owns | Gate |
|---|---|---|---|
| Rails shape | [`PORTING.md`](PORTING.md) | Waves A–…, layer 5, remaining display gaps | The porting gate |
| Proof and production | [`SUPREMACY.md`](SUPREMACY.md) | ORM-01..07, SRV-01..06, BAT-01..08, ADO-01..05, M-01..03 | A public scoreboard row |
| Batteries and hosts | [`LONGTERM_GOALS.md`](LONGTERM_GOALS.md) | 12-month port program, Axum gaps, Laravel bridges | The conformance kit |
| Doctrine evidence | [`DOCTRINE_TASKS.md`](DOCTRINE_TASKS.md) | E1–E6, promise evidence | `FALSIFIERS.md` |
| Design cards | `site/public/design/card-board/` | The published board | `bun run check:docs` |

The next six ports on the long-term plan are audit, flags, tenant, webhooks,
media and job adapters. They were **gated** on the kit and fixture; P-01 (audit)
landed under fixture spec v2, P-02 (flags) under fixture spec v3, P-03
(tenancy) under fixture spec v4, P-04 (webhooks) under fixture spec v5 and
P-05 (media) under fixture spec v6, and P-06 (jobs) under fixture spec v7. All
six battery host cards are landed, and the order stays first the kit, then the
fixture, then the ports.

---

## Known gaps

Every open gap has a card or a named row. Do not call a feature supported while
its gap is open.

| ID | Gap | Card / owner |
|---|---|---|
| S3-LIVE | The S3 adapter passes offline tests; no live bucket round trip has been recorded. | I-25 |
| AUTH-SCOPE | Canonical Go main has no scopes; `auth.scopes` stays reference until canonical passes. PR #1 (`feat/scopes` at `63afe8a`) passes vectors and drift locally and in CI, but is open, not merged or tagged. | GSC-00..GSC-30 / GO-AUTH-01 |
| SIGN-OUT | Go `SignOut` scope-wipe risk under `auth.v2`: fixed in the in-repo `go/` port on 2026-12-18 (removes only the acting scope entry and its remember tokens); canonical PR #1 (`feat/scopes` at `63afe8a`) fixes it on the branch, pending merge. | GSC-08 |
| PASS-LEN | Canonical Go main default `MinPasswordLength` is 12; Rust is 15 (max 128 matches). PR #1 raises the default to 15 on the branch, pending merge; legacy in-repo v0.1 defaults 15. | GSC-03 |
| TOTP-REPLAY | Canonical Go main accepts a TOTP code more than once within its window (`Bindles/ironauth/PARITY.md`); PR #1 adds atomic one-use replay and tests on the branch, pending merge. | GSC-26 |
| SESSION-STORE | Canonical Go has an in-memory `SessionStore` only; PR #1 records the shared session backend as an explicit non-goal for this release (in-memory only). Legacy in-repo `go/` v0.1 has an unpublished `SessionBackend` + Postgres adapter to reconcile. | GSC-25, GSC-29 |

Defaults checked on 2026-12-15: all auth defaults align except canonical Go
`MinPasswordLength` 12 vs Rust 15. Full defaults and gap table:
[`GO-PARITY.md`](GO-PARITY.md). `TOTP-REPLAY`, `SESSION-STORE` and the legacy
`go/auth/postgres` seam come from the repo check on 2026-12-15, not the chat
summary.

---

## The wave plan

| Wave | Cards | Rule |
|---|---|---|
| W0 | C-00..C-07 | One actor. Contracts and docs only |
| W1 | I-10, I-11, V-01, D-01, D-02 | Five cards, no shared files. Integrate before W2 |
| W2 | I-20, G2-T, V-02, V-03, H-01 | I-20 reuses I-10's files, so it waits. Integrate |
| W2b | A11R, I-03 | Cleanup and the conformance scaffold; no shared files |
| W3 | V-04, V-05, B-01, I-12, I-13, H-02 | Six cards. Integrate |
| W4 | I-21, I-22, B-04, PR-01, PR-02 | Six at most. Integrate |
| W5 | AUTH-10..17, B-02, B-03 | Only after B-01 and I-24 |
| W6 | P-01..P-06 | Only after I-21 and I-22 both pass |
| GO | GO-00..07, GO-AUTH-01 (GSC-00..GSC-30) | GO-04..GO-06 shipped in-repo in `go/host`; GO-07 shipped Go remember-token rotation and shared rememberable rotation checks; GO-RELOAD-01 waits on the canonical `Bindles/gohotreload` brief; canonical PR #1 (`feat/scopes` at `63afe8a`) is open for A2-05, passing local/conformance/drift checks and PR CI `test`, not merged or tagged |
| AX | AX-01..05 | Separate repo and working tree |
| LV | LV-01..11 | Only after LV-00 proves a gap |

**One tree per repo.** Do not mix iron, Axum and Laravel in one wave. Two repos
means two sessions with two checkouts.

**AUTH-01 order.** `AUTH-01/C-01` config/registry and `AUTH-01/C-02` envelope
core can start after the scope contract review and B-01; `AUTH-01/C-03`
adapters wait for `AUTH-01/C-02`. `CONFORMANCE-AUTH`/`GSC-02` vectors land
first and stay red in both ports until Rust and Go pass. The Go auth work runs
in `Bindles/ironauth`; the legacy in-repo `go/` copy is not the parity target
(GSC-29).

---

## Dispatch-ready briefs

These are the five cards for W1. They follow the
`parallel-delivery` contract: `Owns`, `Reads`, `Deliverable`, `Acceptance`,
`Do not touch`, `Report`.

### I-10 · Undo generator and marker

- **Owns:** `crates/iron-cli/src/cli.rs`, `main.rs`, `generators.rs`,
  `templates.rs`.
- **Reads:** `AGENTS.md`, the CLI help, `crates/iron-cli/src/project.rs`, the
  generated-project compile test.
- **Deliverable:** `iron destroy` for `model`, `controller`, `scaffold`,
  `admin` and `migration`, with the same arguments as `generate`;
  `--pretend` on `generate` and `destroy`; one marker line at the top of every
  generated file. `destroy` removes a file only when the marker is present and
  names every skipped file. It never edits `src/routes.rs`; it prints the route
  lines to remove, as `generate` prints the lines to add.
- **Marker:** Rust files start with
  `// generated by iron, \`iron generate <verb> <name>\``. ERB files start with
  `<%# generated by iron, \`iron generate <verb> <name>\` %>`. Keep the existing
  module doc comment below the marker. The marker is the only thing `destroy`
  trusts; edits below it do not block the delete.
- **Acceptance:** `cargo test -p iron-cli` passes, including a
  generate-then-destroy test in a temp dir; a hand-written model is skipped and
  named; `--pretend` leaves mtimes unchanged; a generated app still compiles.
- **Do not touch:** any other crate, root `Cargo.toml`, docs.

### I-11 · Derived through association

- **Owns:** `crates/iron-derive/src/lib.rs`,
  `crates/iron/tests/derive_through.rs`.
- **Reads:** `crates/iron/src/orm/associations.rs` (`has_many_through`, line
  753), `crates/iron/tests/derive_model.rs`,
  `crates/iron/tests/associations.rs`.
- **Deliverable:** `#[model(has_many_through = "tags:Tag:Tagging:post_id:tag_id")]`
  expands to a `tags()` method that calls
  `db.has_many_through::<Tagging, Tag>("post_id", id, "tag_id")`. Unsaved
  parent is an error. Error text names the five-part shape.
- **Parser rule:** split on single `:` only. A `::` belongs to the Rust type.
  Name, target type, join type, join key, target key. The join type may be
  `crate::models::Tagging`.
- **Acceptance:** `cargo test -p iron-derive` passes; `cargo test -p iron
  --test derive_through` passes on memory (SQLite when the harness allows);
  four error cases have tests: too few parts, bad Rust type, non-identifier
  key, duplicate method. One doc example.
- **Do not touch:** `orm/associations.rs`, CLI, top-level docs.

### V-01 · Trace format crate

- **Owns:** `crates/iron-trace/**`.
- **Reads:** [`TRACE.md`](TRACE.md), `Cargo.toml`, `deny.toml`.
- **Deliverable:** a standalone `iron-trace` crate with the versioned JSON
  format in `TRACE.md`, `Trace` and `Event` types, `to_json`, `from_json`,
  a builder, and tests. No dependency on `iron`.
- **Contract:** `schema = 1`; fields `request_id`, `method`, `path`, `route`,
  `status`, `started_at`, `total_ms`, `events`; event fields `id`, `parent`,
  `phase`, `name`, `start_ms`, `duration_ms`, `data`; phases `route`,
  `middleware`, `controller`, `query`, `render`, `response`, `job`, `mail`,
  `cache`. Durations are milliseconds as `f64`. Times are offsets from the
  trace start. JSON is snake_case.
- **Standalone rule:** add `[workspace]` to the new `Cargo.toml` so the crate
  builds before it is a workspace member. The integrator removes that table
  and adds the member.
- **Acceptance:** `cargo test --manifest-path crates/iron-trace/Cargo.toml`
  passes; round-trip, unknown-phase rejection, stable field names, one
  published example.
- **Do not touch:** root `Cargo.toml`, every existing crate.

### D-01 · Conformance contract

- **Owns:** `CONFORMANCE.md`.
- **Reads:** `conformance/README.md`, `conformance/orm/iron.json`,
  `conformance/orm/rails.json`, `conformance/routes.json`,
  `LONGTERM_GOALS.md`.
- **Deliverable:** the contract from the handoff, corrected for the current
  tree: case envelope, two `when` kinds (`http`, `model`), `given`, `then`,
  capture, clock, matchers, levels; runner lifecycle, isolation, timeouts,
  report, exit codes; fixture spec, tables, seed, routes, determinism, safety;
  claim states; CI; anti-gaming; migration cards.
- **Acceptance:** every path the file names either exists or is labelled
  planned. No source edit.
- **Do not touch:** source, other docs.

### D-02 · Generator design

- **Owns:** `GENERATORS_AND_ASSOCIATIONS.md`.
- **Reads:** `crates/iron-cli/src/{cli,generators,templates}.rs`,
  `crates/iron-derive/src/lib.rs`, `crates/iron/src/orm/associations.rs`,
  `crates/iron/tests/derive_model.rs`, `README.md`.
- **Deliverable:** G1 (destroy, `--pretend`, marker), G2 (references wiring:
  `belongs_to` and a select), A11 (derived through), the out-of-scope table,
  the order, and the gate. Correct the baseline: nine callbacks; 3,020 tests;
  G2 is confirmed, not a guess.
- **Acceptance:** every path and command exists; no code change.
- **Do not touch:** source, other docs.

---

## Decisions locked

| Decision | Choice | Date |
|---|---|---|
| Hot reload budget | 40 detect + 200 build + 10 swap + 20 paint = 270 ms | 2026-12-14 |
| Go worker | One interface, process and shared-library backends; default by measurement | 2026-12-14 |
| Go repo | New `Bindles/gohotreload` | 2026-12-14 |
| Reference app | `examples/reference` | 2026-12-14 |
| ORM first slice | Associations, validations, callbacks | 2026-12-14 |
| Databases at 1.0 | SQLite and Postgres | 2026-12-14 |
| Missing batteries at 1.0 | Scheduler, notifications, seeds, i18n | 2026-12-14 |
| Proof apps | Reference, blog, SaaS, API | 2026-12-14 |
| Doctrine size | 11 principles, 4 non-goals | 2026-12-14 |
| Rails targets | RC-01 Lobsters, RC-02 Discourse | 2026-12-14 |
| Auth scopes | Per-scope tables, scoped session envelope, `/auth` stays | 2026-12-14 |
| Auth envelope (AUTH-01) | Versioned `auth.v2` JSON envelope (16 KiB, fail closed, per-scope entries); legacy flat keys map to `user` and migrate on next write | 2026-12-15 |
| Auth-01 cards | Split into `AUTH-01/C-01..C-06`; separate from document cards `C-00..C-07`; envelope core `C-02` before adapters | 2026-12-15 |
| Auth conformance | Extend existing `conformance/vectors.json` auth kit now; add `auth.scopes` to both copies first; HTTP-only; fail in both ports before implementation | 2026-12-15 |
| Go auth parity | GSC-00..GSC-30 under GO-AUTH-01; canonical target `Bindles/ironauth`; legacy in-repo `go/` v0.1 reconciled in GSC-29; PR #1 open (`feat/scopes` at `63afe8a`), not merged or tagged | 2026-12-15 |
| Axum repo | `Bindles/axum-kit` unless named otherwise | 2026-12-14 |

## Non-goals

| Not doing | Why |
|---|---|
| Chainable association proxy (`post.comments.published`) | A field cannot hook an async read; it would be a second association API |
| Polymorphic associations | Needs a `*_type` column and a dispatch rule the type system cannot check |
| Conditions inside the derive | A mini query language in an attribute; use `db.has_many_where` |
| Identity map or association caching | Changes memory and invalidation rules for every adapter |
| Nested scaffold routes | One card, one change; routing is a separate card |
| A model diff generator | Explicit migrations are the doctrine |
| A required container, cloud account or external service | The app must start with one command |
| A feature only one host can have | The Go rule: if Go cannot meet the bar, it is not doctrine |
| A breaking release without a migration command | Upgrade promise |
| Rails `method_missing` or `change` inference | Port the shape, not the mechanism |

---

## Verification

A card is done only when its check ran on the combined tree and the exit code
is recorded. The full gate is:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p rust-anything -- prove .
```

The last full gate in the repo is 2026-12-13: 3,020 tests, 45 ignored. This
board does not claim a new run. The W1 integration records its own commands
and exit codes in the final report, not in this file.
