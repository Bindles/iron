# Iron 2.0 — one executable contract, two runtimes, agent-native by default

Status: revised plan, 2026-12-18, written after the 1.0.0 freeze. Board data:
[`site/public/design/card-board/roadmap-2.0.json`](site/public/design/card-board/roadmap-2.0.json);
rendered board: `/roadmap-2.0`. This file is the "why" and the wave plan; the
JSON board is the same cards in the card-board schema. Research inputs are
dated December 2026 and marked as inputs, not as vendor commitments.

## What changed in this revision

The first draft had 21 cards in four weekly lanes. This revision cuts it to
**19 cards in three capped waves**, with no change to the 2.0 goal:

- **A2-14 is merged into A2-11.** Uniqueness, validation contexts and
  after-commit callbacks now have one ORM owner and one integration pass.
- **A2-18 (disk-spooled uploads) is deferred out of 2.0.** Buffered routes keep
  the 8 MiB cap and streaming bodies already exist. It is production hardening
  after 2.0, not a 2.0 gate.
- **Three waves replace four weeks:** at that revision, Now (4 cards), Next
  (5 cards), Later (5 active cards) plus Blocked (2) and Shipped (3). Blocked
  cards do not consume a wave slot; current lane counts are in the 2026-12-20
  status below.
- **Dependencies are corrected.** A2-01 and A2-02 no longer depend on later
  cards; A2-10 follows A2-04; A2-21 follows A2-13; shipped prerequisites are
  marked `(shipped)`.
- **Evidence is current to reload pass 16.** Local Windows reference-host runs
  pass at `109abf9` (controller gate), `8b7d1d1` (route edit 147.5 ms and
ten-phase soak) and `1a95111` (prior nine-phase soak). The live reload-budget CI
  job passed on 2026-12-20 (CI run `50629977150`, job `156226328109`), and again at commit `ef7e5fc` (CI run `50632354673`, job `156233818414`; 11 gate tests, total 25.4 ms vs 270 ms, both safety checks).

**Status on 2026-12-20 (updated):** 16 of 19 cards are shipped on the integrated
  tree; A2-05 is in review and A2-20 stays blocked. A2-06 and A2-08 closed on
  2026-12-20 after green live GitHub Actions runs at commit `f4d513c`: Passkey
  ceremony run `50629977190` (job `156226327986`, `ubuntu-24.04`: register,
  enroll, sign-out and passkey sign-in passed) and CI run `50629977150` (Reload
  gate job `156226328109`, `windows-latest`: 11 gate tests, live medians detect
  1.0 / rebuild 1.3 / swap+warm 1.5 / paint 10.0 ms, total 12.9 ms vs 270 ms,
  both safety checks, `reload-live` artifact uploaded). Both also passed at
  commit `ef7e5fc`: Passkey ceremony run `50632354672` (job `156233818302`) and
  CI run `50632354673` (Reload gate job `156233818414`: 11 gate tests, total
  25.4 ms vs 270 ms, both safety checks, `reload-live` artifact uploaded). All
  seven pull-request workflows passed at commit `ef7e5fc`. A2-19 is spike
  complete and its in-repo follow-up cards GO-04, GO-05 and GO-06 shipped on
  2026-12-20; the card stays open because the canonical `Bindles/gohotreload`
  brief was not available (HTTP 404, rechecked 2026-12-20). **A2-05 is in review
  on canonical `Bindles/ironauth` PR #1** ([pull
  1](https://github.com/Bindles/ironauth/pull/1), branch `feat/scopes`, head
  `63afe8a`, five commits from base `main` `d58f4f5`):
  the branch adds scoped auth, `auth.scopes` vectors and drift sync, default
  `MinPasswordLength` 15 and one-use TOTP replay, plus `f06bc1b` scoped
  benchmarks and throttle tests, `da15527` docs and `63afe8a` doc/comment fixes. Locally on Go 1.27.5
  Windows amd64, `go vet ./...`, `go test ./...`, `go test -race ./...`, the
  drift test against this workspace's vectors and `go test ./conformance` pass;
  docs/site checks pass (full Go suite at `f06bc1b`, focused scoped test at
  `63afe8a`); PR check `test` is green at `63afe8a`. The PR is open
  and mergeable, **not merged**, and `go/v1.0.0` is **not tagged**, so the card
  is not shipped. GSC-24 (Go tests plus Rust per-mount test
  `t12_scoped_throttle_budgets_are_per_mount` in `crates/iron-auth-core/tests/scopes.rs`)
  and GSC-27 (benchmarks recorded in canonical `PERFORMANCE.md`) are done on the branch. Remaining GSC items:
  GSC-25 shared session backend is an explicit non-goal (in-memory session store
  only), GSC-28 has new SQLite/Postgres migration/rollback notes but no SQL
  adapter test, GSC-29 legacy in-repo Go copy decision not made and GSC-30
  merge/tag/board closeout pending. **A2-20** stays blocked on the A2-05 merge/tag and on an owner
  decision to change `DECISIONS.md` ADR-001, which keeps passkeys out of scope
  for 1.x. The shared kit passes **100/100** cases (**99/99 core**) on iron and
  in-repo Go under fixture spec **v11**, with the same `cases_hash`
  `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`. AUTH-14
  added timeoutable as the 15th Devise-sourced auth case (Rust `Auth::with_clock`
  host clock seam and the `Config.Now`-driven Go fixture) and positive
  confirmation as the 16th (fixture control route, confirmation mail token
  capture and sign-in after confirmation).
  Evidence per card is below and in `site/public/design/card-board/roadmap-2.0.json`;
  the dated log is in `BATTERIES.md`.

**2026-12-21 Core Studio slice, Phase 2 complete:** the Iron Core Studio
vertical slice is in this working tree beside 2.0, with all Phase 2 cards
CS-01 to CS-08 shipped: `crates/up` (`iron-up`: one tree with exact UP, Ruby,
Python and Rust printings and `Rust-only: ` refusals; one to three units; zero to
two validation rules including `length`; an optional update guard and a destroy
guard per unit), `iron core sync` (with `--check`, `--dry-run`, `--from`),
`iron core restore <revision>` (last 5 synced revisions in
`.iron/core-history/`, listed in `get_core_state.history`),
`iron core verify --base URL`, `iron core openapi`, `iron core script`,
`src/generated_core.rs` and `iron:core` routes-block emission, per-unit stores
behind `IRON_CORE_DATA` that reload on every use with a lock file and a bounded
2 s lock wait on writes, the `core/` loop in `iron dev`, the eight-tool
read-only MCP bridge (adds `get_core_openapi` and `preview_core_edit`),
`iron new --core`, core detection in `iron deploy:init` and `iron smoke`
(core smoke also runs the full `iron core verify` script), and
`examples/core-studio/` (blog app, revision `13a449ecf83c`, three checked-in
views). Focused checks on 2026-12-21: `cargo test -p iron-up` (44 pass),
`cargo test -p core-studio` (10 pass), `cargo test -p iron-cli --bin iron`
(322 pass, 34 core tests, 14 MCP tests), `cargo test -p iron-cli --test
dev_core_process` (3 pass, including a real `iron core restore`),
`cargo test -p iron-cli --test dev_mcp_process` (1 pass), `cargo test -p
iron-cli --test deploy_smoke` (3 pass), `iron smoke` in `examples/core-studio`
(5 checks), `iron core verify --base URL` (22 steps match) and `sh
examples/core-studio/smoke.sh` (pass). The
slice is not one of the 19 2.0 cards; its manual is
[`CORE_STUDIO.md`](CORE_STUDIO.md), the story is
[`CORE_STUDIO_BLOG.md`](CORE_STUDIO_BLOG.md) and the Phase 2 cards are in
[`CORE_STUDIO_2.md`](CORE_STUDIO_2.md).


## The 2.0 goal

**By 2.0, iron is one executable contract with two certified runtimes and an
agent-native production lifecycle.** Not a promise that more features exist;
a promise that a feature is *certified the same way* in Rust and Go, that an
agent can discover and drive it without screenshots, and that a generated app
has the production shape a 2026 team expects on day one.

Five pillars, each with a test that fails today:

1. **One executable contract.** The shared conformance kit is the product
   contract. It grows from 83 cases (1.0) to cover HTTP routing, request
   traces, storage, the agent surface and conformance reports. A feature
   table entry may say `pass` only when both hosts pass the same case files
   with the same `cases_hash`.
2. **Two certified runtimes.** Rust/Axum is the reference; Go/`net/http` is a
   certified peer, not a second implementation with a README claim. The
   canonical `Bindles/ironauth` repo closes GSC-00..GSC-30 and tags a Go
   release; the Go host runner grows from auth/ORM/audit/flags/tenancy/
   webhooks/media/jobs to traces, storage, HTTP and scoped auth in one kit.
3. **Agent-native by default.** A generated app is readable and drivable by a
   coding agent with no hidden state: `iron describe --json`, a stable CLI
   error envelope, a managed `AGENTS.md` block, `/llms.txt`, a read-only dev
   MCP bridge, and `iron certify --json` that returns the conformance report an
   agent can trust.
4. **Production lifecycle by default.** Graceful shutdown is bounded and
   visible (`/ready` flips to 503 during drain), HTTP metrics/traces have a
   stable seam without forcing an OTel dependency, the reload budget is a CI
   gate instead of a table, and `iron deploy:init` + `iron smoke` generate and
   verify a deployable shape.
5. **Auth depth on both runtimes.** Passkeys have a real browser ceremony test,
   scoped auth is in the canonical Go module, and the remaining Devise/Rails
   gaps (admin mounts, ORM constraints and validation contexts, after-commit
   callbacks) are closed by shared cases, not by prose.

**What 2.0 is not:** a rewrite of `iron::orm`, an all-in-one cloud platform, a
second ORM dialect, or a claim that hot reload is a cross-language standard.
Hot reload is already a 1.0 strength; 2.0 keeps it measured and makes the rest
of the lifecycle meet its standard.

## What 1.0 certified (the starting line)

- Rust workspace at `1.0.0`, versioning rules in `VERSIONING.md`, MSRV 1.89,
  local annotated tag `v1.0.0` on the release commit (not pushed).
- 83 shared conformance cases (82 core) pass on iron and the Go host with
  `cases_hash` `3b6db8b7b37837e31140b378b9ea3cfbc29730da9fc27565a67ce6e02dd47004`.
- Auth: scoped auth on iron and the in-repo `go/` copy (legacy vector and
  shared `auth.scopes` case); 18 auth cases in the shared kit; passkey routes
  exist behind the optional feature.
- Hot reload, local Windows reference-host runs (not CI):
  - controller gate at `109abf9`: detect 4.0, rebuild 2.1, swap/warm 1.6,
    paint 10.0 ms, total **30.3 ms** (trial 1 shared-host outlier 180.3 ms;
    trials 2-7 literal patches 1.7-2.6 ms; detect outliers 53 and 67 ms); all
    five gate rows and both safety checks pass;
  - route hot slice at `8b7d1d1`: rebuild 139.1 (compile 138.0), swap 1.4,
    request 4.0 ms, total **147.5 ms** against 545.9 ms full-plugin fallback;
    pass 15 at `0511ae3` measured 148.0 ms against 531.8 ms;
  - ten-phase soak at `8b7d1d1` (default above-normal worker priority): 15
    unloaded controller reloads median 157 ms (rebuild 152.0 ms, compile
    149.8 ms), 15 literal patches median 6 ms, failed controller edit 884 ms
    with no full-plugin retry and 241 ms recovery on the prestarted worker,
    route add/remove 161/147 ms, 3,095 concurrent requests through 15 mixed
    reloads with 0 bad responses, host+worker combined memory delta +3.62 /
    +2.49 MiB with both workers sampled, idle workers stopped and restarted at
    10 s while the page stayed up; normal-priority clean comparison in
    `soak-normal-8b7d1d1.json`; prior nine-phase soak at `1a95111` (code
    `109abf9`) recorded 15 unloaded reloads median 150 ms (rebuild 133.0 ms),
    3,635 concurrent requests and +1.38 / +1.48 MiB host memory.
  - The earlier generated-project browser gate is green in CI (run 42, id
    `50109386153`, commit `34cf2eb`). The live reload-budget job (`reload` in
    `.github/workflows/ci.yml`) passed on 2026-12-20 at commit `f4d513c` (CI
    run `50629977150`, job `156226328109`: 11 gate tests, live medians detect
    1.0 / rebuild 1.3 / swap+warm 1.5 / paint 10.0 ms, total 12.9 ms vs
    270 ms; both safety checks; `reload-live` artifact uploaded), closing
    A2-08.
- Honest opens carried into 2.0: external adopters (H17), external security
  review (D10), live S3 (I-25), canonical `Bindles/ironauth` GSC cards,
  `devise_for :admins`, ORM breadth and shared storage/trace cases.

## Research inputs (December 2026)

Used to frame the waves; re-check before committing to a card.

- **Auth:** WebAuthn Level 3 became a W3C Recommendation on 25 August 2026;
  OAuth 2.1 was still a draft (draft-17, 31 October 2026); OWASP ASVS 5.0
  (May 2025) is the current application-security baseline. Passkeys are
  mainstream, so "routes exist" is no longer enough: the browser ceremony
  needs a reproducible test.
- **The 2026 generated-app bar:** Rails 8 ships Kamal/Solid/Turbo defaults;
  Laravel 13 has an AI SDK; Django 6 has Tasks; Phoenix 1.8 has `AGENTS.md` and
  magic-link auth; Loco 1.0 (July 2026) is the Rust comparison point. A
  generator that stops at CRUD is behind the bar.
- **Agent-native patterns:** Next.js exposes `/_next/mcp` and a managed
  `AGENTS.md`; Laravel Boost ships MCP tooling; Nx is JSON-first for agents.
  The differentiator is a *certified* contract an agent can query, not only an
  MCP server.
- **Production shape:** Kubernetes sends SIGTERM and waits 30 s by default;
  OpenTelemetry Rust has stable metrics and logs with traces in beta
  (late 2025–2026); PostgreSQL 19 shipped 19 November 2026; S3 supports
  conditional writes; SLSA 1.2 and Sigstore-style provenance are the supply
  chain baseline.
- **Go runtime (1.25–1.27):** `http.CrossOriginProtection` (1.25), `json/v2`
  GA (1.27), `ServeMux` redirect 301→307 (1.26), `testing/synctest` and
  `crypto/mldsa`. Go hot reload in the ecosystem is restart-based (air,
  reflex) or readiness-gated proxy handoff (go-dev); `yaegi` is experimental
  and `plugin` is Linux/macOS only. `gohotreload` cannot copy iron's
  in-process hot slice without solving that; treat it as a measured spike.
- **Hot reload leaders:** Dioxus 0.7 Subsecond is the closest Rust peer; no
  cross-language hot-reload standard exists. The versioned protocol is still
  an adoption opportunity.

## Efficiency rules

1. **At most five active cards per wave.** Blocked cards do not take a slot;
   a card that fails its check is fixed or split, not duplicated.
2. **Disjoint files, contract first.** One owner per file. If both runtimes are
   affected, the shared conformance case lands before either host adapter.
3. **One integration and verification pass between waves.** A card is shipped
   only when its named check passes on the integrated tree.
4. **No new library or feature outside the named test.** OTel stays optional;
   no database-level constraint engine is smuggled into the ORM cards.
5. **No claim without a command, commit and result file.** CI-only claims wait
   for a green CI run.

## Waves

### Now — close the 1.0 seams and Go scopes in review (4 shipped, 1 in review)

| Card | Status | Effort | What ships | Done when / evidence |
|---|---|---:|---|---|
| A2-03 Agent pack | **Shipped 2026-12-20** | M | `iron new` writes a managed `AGENTS.md` block with commands, architecture and the conformance rule; `iron agents sync` refreshes only that block; the site publishes `/llms.txt` with the doc map. | `crates/iron-cli/src/agents.rs` + CLI wiring; 6 agent tests pass, generated-app snapshot passes, real CLI smoke passed, idempotent sync preserves outside edits and refuses broken markers, site docs check passes. |
| A2-04 Shared trace cases | **Shipped 2026-12-20** | M | Three shared trace cases under `conformance/cases/trace/` (request id echoed, status/bytes recorded, reset clears the ring) for iron and Go. | Landed under spec v7 and carried to v11 (six trace cases today after GO-05/GO-06); both runners pass 100/100 all (99/99 core) with one `cases_hash`. |
| A2-06 Passkey browser ceremony | **Shipped 2026-12-20** | M | Playwright CDP virtual-authenticator test that enrolls and signs in with a passkey on the reference app; README truth-up. | `scripts/passkey-ceremony.mjs` + `.github/workflows/passkey-ceremony.yml` + reference wiring; local Chromium 1187 / Playwright 1.55.0 run passed enroll, sign-out and passkey sign-in; `cargo test -p reference` (3) and passkey routes (8) pass. Live CI: Passkey ceremony run `50629977190` (job `156226327986`) passed on `ubuntu-24.04` at commit `f4d513c` on 2026-12-20 (register password account, enroll passkey, sign out and sign in with passkey all passed; run completed in 4m44s). |
| A2-08 Reload budget CI gate | **Shipped 2026-12-20** | S | Live CI job in `.github/workflows/ci.yml` runs `gate.test.mjs`, checks the latest recorded clean run and runs `gate.mjs --run` on `windows-latest`. | Local 2026-12-20: 11 gate tests pass and `gate.mjs --latest` passes at 30.3 ms vs 270 ms; prior pass 15/16 local runs pass. Live CI: CI run `50629977150` (Reload gate job `156226328109`) passed on `windows-latest` at commit `f4d513c` on 2026-12-20 with 11 gate tests, `gate.mjs --latest` at 30.3 ms, live 7-trial medians detect 1.0 / rebuild 1.3 / swap+warm 1.5 / paint 10.0 / total 12.9 ms vs 270 ms, both safety checks (24 old-generation 200 responses during build with 0 failures; failed build kept generation 2), and the `reload-live` artifact uploaded. |
| A2-05 Go scopes in canonical `ironauth` | **In review: PR #1 open; not merged or tagged** | L | Port the in-repo Go scoped auth to `Bindles/ironauth` (GSC-00..GSC-30), sync `auth.scopes` vectors, run its suite and tag `go/v1.0.0` when parity holds. PR [#1](https://github.com/Bindles/ironauth/pull/1) on branch `feat/scopes` (head `63afe8a`, five commits from base `d58f4f5`: `3fed8a0`, `04e59f5`, `f06bc1b`, `da15527`, `63afe8a`) adds the scoped `auth.v2` envelope, registry/collision checks, per-scope CSRF/cookies/sign-out/links/OAuth/TOTP challenge keys, legacy migration, `MinPasswordLength` 15 and one-use TOTP replay (`Store.ConsumeTOTPStep`, `User.TOTPLastUsedStep`, atomic memory compare-and-set). `f06bc1b` adds two-scope benchmarks and throttle-isolation tests; `da15527` records benchmark medians in canonical `PERFORMANCE.md`, states per-scope/per-mount throttle parity in `PARITY.md`, and adds SQLite/Postgres rollback and upgrade notes in `GUIDES.md`. | Canonical Go 1.27.5 local checks pass: `go vet ./...`, `go test ./...`, `go test -race ./...`, `go test ./conformance` (includes `scopes-sign-in-and-logout-isolation`) and `TestFixtureMatchesRustCheckout` against this workspace's vectors; canonical docs/site checks pass; PR check `test` is green at `63afe8a` (PR open, mergeable clean). Benchmark medians at `f06bc1b`: `CurrentUser` 2,741 ns/op (3,184 B/op, 44 allocs/op), two-scope `ScopedCurrentUser` 3,880 ns/op (3,888 B/op, 63 allocs/op), envelope read 3,652, parse 3,701, encode 1,707 ns/op; no speedup is claimed. GSC-24 and GSC-27 are done on the branch. Still open: PR not merged, `go/v1.0.0` not tagged; GSC-25 explicit non-goal (in-memory sessions only), GSC-28 has new SQL notes but no SQL adapter test, GSC-29 legacy in-repo Go copy decision and GSC-30 closeout. |

### Next — lifecycle, dev loop and auth depth (5 shipped)

| Card | Status | Effort | Evidence |
|---|---|---:|---|
| A2-07 Bounded shutdown and drain | **Shipped 2026-12-20** | M | `Config::drain_timeout` default 30 s + builder + `IRON_DRAIN_TIMEOUT_SECONDS`; `DrainState` + `serve_with_shutdown_and_drain`; `/ready` 503 adds draining check, `/health` stays 200, forced abort at budget. `crates/iron/tests/drain.rs` (2 real-socket tests) and `server::` 40 tests pass; documented in `METRICS.md`. |
| A2-09 HTTP metrics seam | **Shipped 2026-12-20** | M | Dependency-free `iron::metrics` seam with `MemoryRecorder`, optional `metrics-otel` feature with no OTel crate; request method, route, status and duration recorded once at router edge. Real-router test + unit tests pass; default and feature-on checks pass; OTel stability table in `METRICS.md`. |
| A2-12 Dev MCP bridge (read-only) | **Shipped 2026-12-20** | L | Loopback-only bridge in `iron dev` with six read-only tools (`get_core_state` and the `get_errors` core entry were added by the Core Studio slice), Host guard, `IRON_MCP_PORT` / app-port+1 fallback; `DEV_MCP.md` and `CORE_STUDIO.md` document shapes and errors. One shared route contract: `crates/iron-conformance/src/route_check.rs` owns the route table and matcher for the Rust fixture and bridge, checked against fixture spec v11 and the shared `http.route_check` case. `cargo test -p iron-cli --bin iron mcp` (12 pass), `cargo test -p iron-conformance route_check` (2 pass), `cargo test -p iron-cli --test dev_mcp_process` (1 pass; six-tool list and `core_unavailable` for an app without `core/`) and `cargo test -p iron-cli --test dev_core_process` (3 pass; real `iron dev` core startup sync, view edit, refusal and recovery in a probe app, and a real `examples/core-studio` app copy serving changed HTTP behavior after a view edit) pass. |
| A2-13 `iron certify --json` | **Shipped 2026-12-20** | M | `crates/iron-cli/src/certify.rs` returns schema-1 report, verdict and next actions; `--report` writes the same JSON; exit 0 on pass, 1 on seeded failure, setup errors use the stable envelope. 6 certify tests pass including schema check; real fixture run passed under spec 9. |
| A2-15 `devise_for :admins` shared case | **Shipped 2026-12-20** | S | `conformance/cases/auth/devise_for_admins_scopes.json` covers `/auth` + `/admin/auth` register, sign-in, isolated sign-out and cross-scope CSRF refusal; passes on iron and in-repo Go with the same `cases_hash`; `AUTH_SCOPES.md` / AUTH-14 notes updated. |

### Later — storage, ORM depth, production shape, Go spike and docs (4 shipped, 1 open)

| Card | Status | Effort | Evidence |
|---|---|---:|---|
| A2-10 Shared storage cases | **Shipped 2026-12-20** | M | Three cases under `conformance/cases/storage/` (put/get/delete + round trip, signed URL verify/expiry, local adapter round trip/reset) with Rust and Go disk adapters; fixture spec bumped v8 and carried to v11; both hosts pass 100/100 all (99/99 core) with the same hash. Live S3 stays open. |
| A2-11 ORM constraints and callbacks | **Shipped 2026-12-20** | L | `ValidationContext`, scoped `Database::validate_uniqueness` builder, `Model::after_commit`/`after_rollback` + derive attributes; hooks defer to outermost commit, merge savepoints and use decoded snapshots. `crates/iron/tests/orm_constraints.rs` 10 tests pass on memory and SQLite; shared cases `orm.validation_contexts_scoped_uniqueness` and `orm.transaction_callbacks` pass on both hosts; O-02 notes and scorecard updated. Wider Rails suite stays partial. |
| A2-17 `iron deploy:init` and `iron smoke` | **Shipped 2026-12-20** | L | `deploy:init` writes `Dockerfile`, `.dockerignore`, health-checked `deploy.json`; `smoke` builds, boots on loopback with temp database and checks `/`, `/health`, `/ready` and one route. `deploy_smoke` 2 tests pass (74.65 s), including a real generated app with a scaffolded distinct `GET /posts` route; no cloud credentials. Docker is unavailable here, so the image build is unverified. |
| A2-19 Go request/trace core + reload spike | **Open: GO-04..GO-06 shipped in-repo; spike complete, canonical brief unavailable** | XL | GO-04 (Go HTTP request core), GO-05 (Go trace middleware) and GO-06 (shared HTTP/trace negative cases) shipped in `go/host` on 2026-12-20 with four shared cases; both real conformance CLIs pass 100/100 (99/99 core, same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`); `go test ./...`, `go vet ./...`, `cargo test -p iron-conformance`, `cargo test -p conformance-fixture` and the `mount_with_fallback_router` test pass; shared `http.host_semantics` pins exact `Allow` order for `/posts/:id`, and the storage blob shared case pins `/storage/blobs/*` order plus bare-wildcard 404; direct Go and Rust fixture tests pin `Allow` ordering, bare-wildcard 404, HEAD trace bytes and the table jobs routes; the Go fixture's single route registry owns handlers and trace metadata and is checked against every route in `spec.json` (`trace.go` derives labels from it; 405 traces keep the route label when the table sets one, with router fallback labels; direct Go and Rust fixture tests pin `/auth` roots and the JSON 404 response on trailing-slash paths), and `go/host` tests cover explicit auth roots, `Recorder.AddBytes` and the zero-value 50-entry ring bound. `GO_RELOAD_SPIKE.md` + `go/spike/` measure 7 trials: restart median failed window 70.430 ms and 3,109 failed requests; readiness-gated handoff 65.508 ms first new-generation request and 0 failed requests across 5,143 load requests; 7/7 held in-flight POST completed, drain 7/7 clean. Verdict: go for process handoff; no-go for shared-library/in-process Go hot slicing for 2.0. Canonical `Bindles/gohotreload` returned HTTP 404, so only the in-repo brief was reviewed; the card stays open until the canonical brief is reviewed and the external library benchmarked. GO-RELOAD-01 stays open; GO-RELOAD-02 parked. |
| A2-21 Release provenance and 2.0 docs | **Shipped 2026-12-20** | M | Docs truth-up and new docs pages/`/llms.txt` are done; `bun run check:docs` passes (43 pages). Source provenance: `scripts/release-provenance.mjs` hashes the full tracked+untracked non-ignored source snapshot with commit/dirty/toolchain metadata and verifies hashes plus HEAD. Built artifacts: `scripts/release-artifacts.mjs` regenerates the CycloneDX SBOM with `scripts/sbom.mjs` and records checksums for `target/release/iron.exe` and `target/sbom.cdx.json` (474 components) in `release/built-artifacts.json` and `release/BUILT_ARTIFACTS.sha256`; `--check` verifies required fields, artifact names/kinds, size, SHA-256, the recorded commit or one records-only follow-up commit, `dirty: false` and a clean working tree outside generated records, and rustc host, and rejects `--check --build`. Generated release records are excluded from the source snapshot and do not count as dirty source files; both records are generated on a clean source commit (`dirty: false`) and committed as a records-only follow-up, and both `--check` commands pass on the branch HEAD. Both records are unsigned (`signed: false`) with no Sigstore/GPG/external claim. Crate tarballs are not covered, and reproducible-build proof and external signing stay open and are marked so in `release/README.md` and `RELEASE.md`. |

### Blocked — waiting outside this workspace (1 card)

| Card | Effort | What ships | Done when |
|---|---:|---|---|
| A2-20 Go passkeys parity — depends on A2-05, A2-06 | L | Bring passkey enroll/sign-in ceremony parity to the canonical Go module behind the same case files as Rust. **Blocked on A2-05 merge/tag and an owner decision.** | Shared passkey cases pass on both hosts; no partial claim. Canonical `DECISIONS.md` ADR-001 keeps WebAuthn/passkeys out of scope for 1.x, so this card needs that decision changed first; A2-05 is open PR [#1](https://github.com/Bindles/ironauth/pull/1), not merged or tagged. |

### Shipped (16 cards)

| Card | Effort | Evidence |
|---|---:|---|
| A2-01 `iron describe --json` | M | Validates against the schema, matches the reference snapshot and lists all 9 routes of a generated app; landed in `d41b6ce`. |
| A2-02 Stable CLI error envelope | S | Schema-1 envelope for usage, runtime, delegated cargo, doctor and trace failures; unit and integration tests pass in `crates/iron-cli`. |
| A2-03 Agent pack | M | Managed `AGENTS.md` block, `iron agents sync`, `/llms.txt`; snapshot and idempotency tests pass; docs check passes. |
| A2-04 Shared trace cases | M | Three trace cases under `conformance/cases/trace/` (six trace cases today after GO-05/GO-06) pass on iron and Go under spec v11 (100/100 all, 99/99 core, same hash). |
| A2-07 Bounded shutdown and drain | M | 30 s default drain, `/ready` 503, `/health` 200, forced exit at budget; real-socket tests pass; config docs added. |
| A2-09 HTTP metrics seam | M | Dependency-free metrics seam, optional OTel bridge with no OTel dependency; real-router test passes; stability docs added. |
| A2-10 Shared storage cases | M | Three storage cases and disk adapters on both fixtures under spec v8/v11; both hosts pass 100/100 all (99/99 core) with one hash. Live S3 stays open. |
| A2-11 ORM constraints and callbacks | L | Scoped uniqueness, validation contexts, after-commit/rollback hooks; 10 direct memory/SQLite tests and two shared cases pass; O-02 notes updated. |
| A2-13 `iron certify --json` | M | Schema-1 report plus verdict/next actions for the workspace fixture through the iron host adapter; pass exit 0, seeded failure exit 1; schema assertion tests pass. |
| A2-15 `devise_for :admins` shared case | S | Two-scope admin case passes on iron and Go under spec v11; AUTH-14 notes updated, and the positive confirmation shared case now passes as the 16th Devise-sourced auth case. |
| A2-16 Route table as data | L | Route hot slice and `benchmarks/reload/routes.mjs`; pass 16 route run at `8b7d1d1` measured 147.5 ms vs 545.9 ms fallback, 7/7 hot; pass 15 at `0511ae3` measured 148.0 ms vs 531.8 ms; local Windows run, not CI. Details in `benchmarks/reload/ROUTES.md`. |
| A2-17 `iron deploy:init` and `iron smoke` | L | Deploy files with health check; generated-app smoke passed locally (74.65 s, scaffolded `GET /posts`), no cloud credentials. Docker image build unverified. |
| A2-06 Passkey browser ceremony | M | Live CI Passkey ceremony run `50629977190` (job `156226327986`) passed at commit `f4d513c` on 2026-12-20: register, enroll, sign-out and passkey sign-in passed on `ubuntu-24.04` with Playwright 1.55.0 Chromium; local Chromium 1187 run also passed. |
| A2-08 Reload budget CI gate | S | Live CI Reload gate job `156226328109` in run `50629977150` passed at commit `f4d513c` on 2026-12-20: 11 gate tests, `gate.mjs --latest` 30.3 ms, live medians detect 1.0 / rebuild 1.3 / swap+warm 1.5 / paint 10.0 / total 12.9 ms vs 270 ms, both safety checks, `reload-live` artifact; local gate tests 11 pass. |
| A2-12 Read-only dev MCP bridge | L | Loopback-only bridge with eight read-only tools (`get_core_openapi`, `preview_core_edit` added 2026-12-21), Host guard, shared route contract, Core Studio slice and real `iron dev` process tests; `DEV_MCP.md`, `CORE_STUDIO.md`. |
| A2-21 Release provenance and 2.0 docs | M | 43 docs pages and `llms.txt`; unsigned full-source provenance and built-artifact checksum record on a clean source commit with a records-only follow-up; both `--check` commands pass; crate tarballs, reproducible build and external signing stay open. |

### Core Studio vertical slice (shipped 2026-12-21)

The slice is outside the 19 cards and lives beside 2.0. It is the first core
vertical slice: edit in UP or Ruby, translate to Iron Rust, hot reload with
`iron dev`, and observe the live state over the read-only MCP bridge.

| Piece | Status | Evidence |
|---|---|---|
| `iron-up` crate (`crates/up`) | Shipped | One tree in `src/ast.rs`; UP, Ruby, Python and Rust are exact printings; `src/iron.rs` emits `src/generated_core.rs` and the `iron:core` routes block; `ParseError` carries source lines; reserved support names refused. One to three units, zero to two validation rules (`presence`, `length`), an optional update guard and a destroy guard. `cargo test -p iron-up`: 44 pass (6 unit including OpenAPI schema tests, 9 behavior, 3 demo, 12 Iron emitter, 6 refusals, 8 round-trip). `iron-up` stays unpublished. |
| `iron core sync`, restore, verify, openapi, script | Shipped | `crates/iron-cli/src/core/`: sync from `core/app.up` or one view (`--from`), `--check` writes nothing, `--dry-run` lists changed files with no write, refusals start with `Rust-only: `, carry a `hint`, name the file and line, and write no file; superseded view edits are reported. `iron core restore <revision>` restores a kept revision from `.iron/core-history/<revision>.up` after a hash check and reuses the sync write path (or prints `ok: already at revision <rev>`). `iron core verify --base URL` replays the JSON behavior script over HTTP and checks status, body and revision header; `iron core openapi` and `iron core script` print the contract. `cargo test -p iron-cli --bin iron`: 322 pass (34 core unit including history, restore and verify negative tests, 14 MCP). |
| `iron dev` core loop | Shipped | Startup core sync, watch of `core/`, `core/app.up` wins over a view edit in one scan (named in `superseded_views`), two changed views or a removed view refused, any canonical edit rebuilds because `CORE_REVISION` is embedded in the generated Rust, adopt rule owned by `CoreState::record_synced(report, adopt_runtime)`. Revision history keeps the last 5 synced snapshots in `.iron/core-history/` (loaded at startup, moved to front on sync, pruned, corrupt files dropped). `cargo test -p iron-cli --test dev_core_process`: 3 pass, including no adoption after a failed build and a real `examples/core-studio` app copy that serves a changed destroy guard (`409` to `423`), full CRUD after a core view edit, then `iron core restore <first revision>` makes the dev loop rebuild and serve the `409` guard again. |
| MCP core tools | Shipped | Eight read-only tools; `get_core_state` returns revision, serving generation/revision/`in_sync`, canonical SHA-256, views, generated outputs, list-shaped concepts for every unit, last sync with `superseded_views`, `history` (`revision`, `sha256`, `current`, newest first), and error with `hint`; `get_errors` merges `kind: "core"`; `get_core_openapi` returns the OpenAPI 3.1 document; `preview_core_edit` validates a candidate in memory and writes nothing; `core_unavailable` for an app without `core/`. `cargo test -p iron-cli --bin iron mcp`: 14 pass (including a doc guard that `DEV_MCP.md` documents every tool in `tools/list` order); `dev_mcp_process`: 1 pass. |
| `examples/core-studio/` | Shipped | Blog app at revision `13a449ecf83c`: `core/app.up`, three checked-in views (`blog.rb`, `blog.py`, `blog.rs`), generated Rust, routes block, per-unit JSON store behind `IRON_CORE_DATA` (in-memory by default; every store use reloads the file, OS lock file with a bounded 2 s wait and fresh reload under the lock on every write; atomic temp-file save; `500` on a bad file, failed save or held lock; load error retried after the file is fixed; `create` refuses an exhausted id space), `limit`/`offset` queries, `x-iron-core-revision` header, 10 crate tests and `smoke.sh` (sync checks, `--dry-run`, crate tests, live CRUD, `iron core verify`, revision header). |
| Deploy and starter | Shipped; Docker build not run | `iron new NAME --core [DIR]` writes a synced core starter with `core/app.up` and `core/views/blog.rb`; `iron deploy:init` detects `core/app.up` and sets `IRON_CORE_DATA` (`/app/db/core.json` or `/app/db/core`) in `deploy.json` and the Dockerfile; `iron smoke` sets a temporary store and checks `/health`, `/ready`, one route and `GET /<segment>` (200, JSON array, revision header) per resource, then replays the full `iron core verify` behavior script against the running app. `deploy_smoke`: 3 pass; `iron smoke` in the example: 5 checks pass. Docker is not installed on this host. |
| Docs and site | Shipped | `CORE_STUDIO.md`, `CORE_STUDIO_BLOG.md`, `CORE_STUDIO_2.md`, `examples/core-studio/README.md`, `DEV_MCP.md`, `README.md`, `CHANGELOG.md`, `KANBAN.md`, `RELEASE.md`, `BATTERIES.md`, `crates/up/REPORT.md`, docs registry, home page and the 2.0 board card. |

Open limits (named, not hidden): core v0 covers one to three units (model,
resource, controller), zero to two validation rules per model (`presence`,
`length`), five actions, one optional update guard and one destroy guard per
unit, and one segment per unit with no relations; the generated stores are in
memory by default, and with `IRON_CORE_DATA` they are JSON files (folder for
several resources; every use reloads the file, writes lock with a bounded 2 s
wait and reload under the lock, folder must exist); a view is an exact
printing, not custom code; `--check` cannot be combined with `--from` or
`--dry-run`; rollback restores the code tree only (not store records), from the
CLI only, and history keeps 5 revisions; the Docker image is not built on this
host. Phase 2 cards CS-01 to CS-08 all shipped on 2026-12-21; the closure
record is in [`CORE_STUDIO_2.md`](CORE_STUDIO_2.md).

**Phase 3 shipped 2026-12-21 (slices 4-11):** relations with cascade/restrict
and nested routes, query filters and sorts, `unique` and `range` validation
with optional messages, a SQLite store behind `IRON_CORE_DATA=sqlite://<path>`,
opt-in HTML views, Ruby/Python behavior parity over the 119-step studio script,
whole-app graduation with `iron core graduate` (ownership in `get_core_state`)
and release hardening scripts, workflows and container path. The Phase 3
example is `examples/core-catalog/` (revision `8e610928d3f4`). Details, tests
and open limits are in [`CORE_STUDIO_3.md`](CORE_STUDIO_3.md); Docker build,
real external GPG signing and GitHub workflow runs stay open on this host.

### Outside 2.0 (explicitly deferred)

- **A2-18 Disk-spooled uploads (L):** stream large uploads to a temporary disk
  spool with size caps instead of buffering in memory. Streaming request bodies
  and the 8 MiB buffered cap already ship; disk spooling stays post-2.0.
- **A2-14 ORM after-commit callbacks:** merged into A2-11; no separate card.

## Known blockers (do not fake these)

- **Canonical `Bindles/ironauth` (A2-05 in review, A2-20 blocked):** public main
  is `d58f4f5`; PR [#1](https://github.com/Bindles/ironauth/pull/1) on branch
  `feat/scopes` (head `63afe8a`, five commits) carries the scoped-auth port,
  `auth.scopes` vector and drift sync, default `MinPasswordLength` 15, one-use
  TOTP replay, scoped throttle tests and scoped benchmarks (`f06bc1b`) with docs
  (`da15527`, follow-up `63afe8a`). The local Go suite passed at `f06bc1b` and the
  focused scoped tests passed at `63afe8a`; PR check `test` passes at `63afe8a`, but the PR
  is **not merged** and `go/v1.0.0` is **not tagged**. GSC-24 and GSC-27 are
  done on the branch (GSC-24 has Go tests and the Rust test
  `t12_scoped_throttle_budgets_are_per_mount`); GSC-25 is an explicit non-goal (in-memory sessions only),
  GSC-28 has new SQLite/Postgres notes but no SQL adapter test, GSC-29 (legacy
  in-repo Go copy) and GSC-30 (merge/tag/closeout) stay open. A2-20 also needs ADR-001 changed, because it
  keeps passkeys/WebAuthn out of scope for 1.x.
- **External adopters (H17):** needs two real external repos; none exists
  here. The adoption pack is ready.
- **Live S3 (I-25):** needs bucket credentials; offline SigV4 tests pass.
- **External security review (D10):** needs an independent reviewer. The
  internal second pass is recorded in `SECURITY_REVIEW.md`; the external
  criterion stays open.
- **`gohotreload` (A2-19):** the canonical `Bindles/gohotreload` URL returned
  HTTP 404 on 2026-12-20; only the in-repo brief was reviewed. GO-04, GO-05 and
  GO-06 shipped in-repo in `go/host`; the spike is complete as a measured
  process-handoff report, while the external library benchmark and
  GO-RELOAD-01 stay open, and in-process hot slices are not promised.

## How progress is reported

- One board: `roadmap-2.0.json` rendered at `/roadmap-2.0`, `KANBAN.md` for
  the working cards, `CONFORMANCE.md` for what a "pass" means, and
  `BATTERIES.md` for the dated evidence log.
- Every number has a file or command behind it. Every "pass" has both hosts on
  the same cases. Anything else is written as open.
