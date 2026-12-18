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
- **Three waves replace four weeks:** Now (4 cards), Next (5 cards), Later
  (5 active cards) plus Blocked (2) and Shipped (3). Blocked cards do not
  consume a wave slot.
- **Dependencies are corrected.** A2-01 and A2-02 no longer depend on later
  cards; A2-10 follows A2-04; A2-21 follows A2-13; shipped prerequisites are
  marked `(shipped)`.
- **Evidence is current to reload pass 16.** Local Windows reference-host runs
  pass at `109abf9` (controller gate), `8b7d1d1` (route edit 147.5 ms and
ten-phase soak) and `1a95111` (prior nine-phase soak). The live reload-budget CI
job has landed but has not run in CI yet.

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
    `50109386153`, commit `34cf2eb`). The new live reload-budget job (`reload`
    in `.github/workflows/ci.yml`) is in this tree and has not run in CI yet;
    A2-08 closes on its first green live run.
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

### Now — close the 1.0 seams (4 cards)

| Card | Effort | What ships | Done when |
|---|---:|---|---|
| A2-03 Agent pack | M | `iron new` writes a managed `AGENTS.md` block with commands, architecture and the conformance rule; `iron agents sync` refreshes only that block; the site publishes `/llms.txt` with the doc map. | Snapshot test of a generated app; `agents sync` is idempotent and preserves manual edits outside the block; docs check passes. |
| A2-04 Shared trace cases | M | Three shared trace cases under `conformance/cases/trace/` (request id echoed, status/bytes recorded, reset clears the ring) for iron and Go. | Both runners pass the new cases with the same `cases_hash`; fixture spec stays v7. |
| A2-06 Passkey browser ceremony | M | Add a Playwright CDP virtual-authenticator test that enrolls and signs in with a passkey on the reference app. The README truth-up already landed in the 1.0.0 closure. | Browser test passes in CI; README matches the routes. |
| A2-08 Reload budget CI gate — **local gate passes; first green CI run pending** | S | The live CI job in `.github/workflows/ci.yml` runs `gate.test.mjs`, checks the latest recorded clean run and runs `gate.mjs --run` on `windows-latest` with Playwright Chromium. Local pass 15/16 runs at `109abf9` / `8b7d1d1` (route 147.5 ms, ten-phase soak) / `1a95111` pass the gate. | A deliberately slow run fails the gate; the first live CI run passes with recorded numbers. |

### Next — lifecycle, dev loop and auth depth (5 cards)

| Card | Effort | What ships | Done when |
|---|---:|---|---|
| A2-07 Bounded shutdown and drain | M | A configurable drain budget (default 30 s) on the server; on SIGTERM `/ready` answers 503 while in-flight requests finish; `/health` stays up; forced exit when the budget expires. | Test with a slow handler shows 503 on `/ready`, completion of the in-flight request, and exit at the budget; config docs added. |
| A2-09 HTTP metrics seam | M | A stable, dependency-free metrics/tracing seam for request count, duration, status and route name; an optional feature wires OTel; no OTel dependency by default. | Unit test with an in-memory recorder; feature-off build compiles; docs say which OTel signals are stable vs beta. |
| A2-12 Dev MCP bridge (read-only) — depends on A2-01 (shipped) | L | Loopback-only MCP server in `iron dev`: `get_reload_status`, `get_errors`, `get_request_trace`, `list_routes`, `check_route`. Read-only; never binds public interfaces. | Tests against a running dev server; tool list and JSON shapes documented; one shared HTTP-conformance case covers the route check. |
| A2-13 `iron certify --json` — depends on A2-02 (shipped) | M | Run the shared suite for the current app/host and return the schema-1 report plus a one-line verdict and next actions. | CLI test on the fixture returns exit 0 on pass and non-zero on a seeded failure; report validates against `report.schema.json`. |
| A2-15 `devise_for :admins` shared case — depends on GO-AUTH-01 (shipped) | S | A shared auth case covering two Devise-style scopes on `/auth` and `/admin/auth` end to end (register, sign in, isolated sign-out, cross-scope CSRF refusal). | Passes on iron and the in-repo Go host with the same `cases_hash`; AUTH-14 notes updated. |

### Later — storage, ORM depth, production shape and Go spike (5 cards)

| Card | Effort | What ships | Done when |
|---|---:|---|---|
| A2-10 Shared storage cases — depends on A2-04 | M | Storage cases for put/get/delete, signed URL verify/expiry and local adapter round trip in the shared kit with a storage adapter on both fixtures. | Both hosts pass the new cases with one `cases_hash`; fixture spec bumped only if needed. |
| A2-11 ORM constraints and callbacks (merges A2-14) | L | Uniqueness validation (scoped by column/tenant), validation contexts, and `after_commit` / `after_rollback` callbacks that run only after the transaction commits, with direct tests on memory and SQLite. | Shared ORM case plus direct tests on memory and SQLite; O-02 notes updated; callbacks fail tests if they run before commit. |
| A2-17 `iron deploy:init` and `iron smoke` — depends on A2-07 | L | Generate a container + deploy manifest with a health check; `iron smoke` boots the built app and checks `/`, `/health`, `/ready` and one route. | Generated app smoke test passes locally; no cloud credentials needed. |
| A2-19 Go request/trace core + reload spike — depends on A2-04 | XL | Define the Go host HTTP/trace parity cards and run a measured `gohotreload` spike (restart vs readiness-gated handoff). **Spike only; no implementation claim.** | Spike doc with numbers and a go/no-go; canonical `gohotreload` brief reviewed. |
| A2-21 Release provenance and 2.0 docs — depends on A2-13 | M | Checksums and in-repo provenance for release artifacts (no external signing claim without keys); README/AUTH/Go truth-up; 2.0 closure evidence. | Docs check passes; every claim links to a command or report; unverified items stay marked open. |

### Blocked — waiting outside this workspace (2 cards)

| Card | Effort | What ships | Done when |
|---|---:|---|---|
| A2-05 Go scopes in canonical `ironauth` | L | Port the landed in-repo Go scoped auth to `Bindles/ironauth` (GSC-00..GSC-30), run its suite and tag `go/v1.0.0` when parity holds. **Blocked on the separate repo.** | Canonical repo tests pass the same legacy vector and a drift test shows both `vectors.json` copies identical; tag only after that. |
| A2-20 Go passkeys parity — depends on A2-05, A2-06 | L | Bring passkey enroll/sign-in ceremony parity to the canonical Go module behind the same case files as Rust. **Blocked on A2-05.** | Shared passkey cases pass on both hosts; no partial claim. |

### Shipped (3 cards)

| Card | Effort | Evidence |
|---|---:|---|
| A2-01 `iron describe --json` | M | `iron describe --json` validates against the schema, matches the reference snapshot and lists all 9 routes of a generated app; landed in commit `d41b6ce`. |
| A2-02 Stable CLI error envelope | S | Schema-1 envelope for usage, runtime, delegated cargo, doctor and trace failures; unit and integration tests pass in `crates/iron-cli`. |
| A2-16 Route table as data | L | Route hot slice and `benchmarks/reload/routes.mjs`; clean pass 16 route run at `8b7d1d1` measured 147.5 ms total (rebuild 139.1, compile 138.0) against 545.9 ms fallback, all 7 trials hot; pass 15 at `0511ae3` (code `109abf9`) measured 148.0 ms against 531.8 ms; local Windows run, not CI. Details in `benchmarks/reload/ROUTES.md`. |

### Outside 2.0 (explicitly deferred)

- **A2-18 Disk-spooled uploads (L):** stream large uploads to a temporary disk
  spool with size caps instead of buffering in memory. Streaming request bodies
  and the 8 MiB buffered cap already ship; disk spooling stays post-2.0.
- **A2-14 ORM after-commit callbacks:** merged into A2-11; no separate card.

## Known blockers (do not fake these)

- **Canonical `Bindles/ironauth` (A2-05, A2-20):** lives in another repository;
  this workspace can only prepare the port and run the in-repo copy.
- **Live CI for the reload gate (A2-08):** the workflow file is in this tree,
  but the local branch is not pushed as the remote default branch; the card
  stays open until the first green live run.
- **External adopters (H17):** needs two real external repos; none exists
  here. The adoption pack is ready.
- **Live S3 (I-25):** needs bucket credentials; offline SigV4 tests pass.
- **External security review (D10):** needs an independent reviewer. The
  internal second pass is recorded in `SECURITY_REVIEW.md`; the external
  criterion stays open.
- **`gohotreload` (A2-19):** ecosystem constraints are real; do not promise
  in-process hot slices without a measurement.

## How progress is reported

- One board: `roadmap-2.0.json` rendered at `/roadmap-2.0`, `KANBAN.md` for
  the working cards, `CONFORMANCE.md` for what a "pass" means, and
  `BATTERIES.md` for the dated evidence log.
- Every number has a file or command behind it. Every "pass" has both hosts on
  the same cases. Anything else is written as open.
