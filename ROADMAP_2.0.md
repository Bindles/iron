# Iron 2.0 — one executable contract, two runtimes, agent-native by default

Status: plan, 2026-12-18, written after the 1.0 freeze. Board data:
[`site/public/design/card-board/roadmap-2.0.json`](site/public/design/card-board/roadmap-2.0.json).
This file is the "why" and the next 1–4 weeks of work; the JSON board is the
same cards in the card-board schema. Research inputs are dated December 2026
and marked as inputs, not as vendor commitments.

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
   gaps (admin mounts, ORM uniqueness, validation contexts, after-commit
   callbacks) are closed by shared cases, not by prose.

**What 2.0 is not:** a rewrite of `iron::orm`, an all-in-one cloud platform, a
second ORM dialect, or a claim that hot reload is a cross-language standard.
Hot reload is already a 1.0 strength; 2.0 keeps it measured and makes the rest
of the lifecycle meet its standard.

## What 1.0 certified (the starting line)

- Rust workspace at `1.0.0`, versioning rules in `VERSIONING.md`, MSRV 1.89,
  local tag `v1.0.0`; 83 shared conformance cases (82 core) pass on iron and
  the Go host with `cases_hash`
  `3b6db8b7b37837e31140b378b9ea3cfbc29730da9fc27565a67ce6e02dd47004`.
- Auth: scoped auth on iron and the in-repo `go/` copy (legacy vector and
  shared `auth.scopes` case); 18 auth cases in the shared kit; passkey routes
  exist behind the optional feature.
- Hot reload: measured at 211.3 ms total at `0ed78dc` (8.0 / 173.7 / 3.5 /
  27.0 ms), inside the 270 ms total budget; the browser gate runs green in CI
  (run 42, id `50109386153`, commit `34cf2eb`).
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

## Waves — the next four weeks

Each wave is file-disjoint by card, contracts first, at most six cards, with
one integration and one verification pass between waves. A card is shipped
only when its named check passes on the integrated tree.

Status on 18 December 2026: A2-01 shipped (`iron describe --json` with the
schema-1 document, reference snapshot and generated-app route check); A2-02
shipped (envelope on every CLI failure: usage, runtime, delegated cargo
commands, doctor and trace); A2-06 README truth-up landed (the browser test is
open); A2-16 shipped (route-table hot slice and `benchmarks/reload/routes.mjs`
with clean result `routes-9665c00.json`: 199.5 ms total against 481.3 ms
fallback, previous `routes-0d491d0.json` 201.6 ms against 501.6 ms,
`routes-b75d0ca.json` 206.1 ms against 505.9 ms, `routes-3d6be46.json` 202.8 ms
against 500.1 ms and `routes-9998387.json` 253.7 ms against 554.2 ms);
A2-08 live CI gate landed (the `reload` job in `.github/workflows/ci.yml` runs
`gate.test.mjs`, checks the latest recorded clean run, and runs the live
benchmark through `gate.mjs --run` on GitHub's `windows-latest` host with the
Windows GNU Rust toolchain, MinGW, Bun and Playwright 1.55.0 Chromium, uploading
the raw result and gate report as `reload-live`; clean reference-host run at
`109abf9`: 4.0 / 2.1 / 1.6 / 10.0 ms, total 30.3 ms (trial 1 shared-host
outlier 180.3 ms; soak controller rebuild median 133.0 ms; detect outliers 53
and 67 ms), all five gate rows and both safety checks pass, and all earlier
clean runs (including `7a2b60d`: 8.0 / 1.6 / 3.5 / 15.0 ms, total 29.0 ms) are
recorded in `benchmarks/reload/results/`; host activation fell in pass 15
(binary-search PE export lookup and route payload action omission; swap/warm
3.5 -> 1.6 ms, route swap 6.1 -> 1.4 ms), while hot-slice compile rebuild is
unchanged after rejected flag probes; the card closes on the first green live
CI run); the local soak harness `benchmarks/reload/soak.mjs` passes at
`1a95111` (code `109abf9`) in nine phases (15 unloaded controller reloads
median 150 ms, rebuild 133.0 ms; 3,635 concurrent requests with 0 bad
responses; +1.38 MiB working / +1.48 MiB private), and the route benchmark at
`0511ae3` (code `109abf9`) measures 148.0 ms total against 531.8 ms fallback;
all other cards are open.

### Week 1 — Close the 1.0 seams and open the agent door

| Card | Effort | What ships | Done when |
|---|---|---|---|
| A2-01 `iron describe --json` — **shipped** | M | One machine-readable description of an app: version, routes with methods, models and tables, auth scopes and mounts, capabilities, generated files. Read-only and deterministic. | `iron describe --json` output passes a schema test and lists every route a generated app mounts; snapshot test on `examples/reference`. |
| A2-02 CLI error envelope — **shipped** | S | Every CLI failure prints one JSON object when `--json` is set: `{schemaVersion, ok, exitCode, error: {code, summary, where, nextActions}}`; human output stays unchanged. | Unit tests cover exit codes 1 and 2 and one unknown-route error; existing CLI tests stay green. |
| A2-03 Agent pack | M | `iron new` writes a managed `AGENTS.md` block with commands, architecture and the conformance rule; `iron agents sync` refreshes only that block; the site publishes `/llms.txt` with the doc map. | Snapshot test of a generated app; `agents sync` is idempotent and preserves manual edits outside the block; docs check passes. |
| A2-04 Shared trace cases | M | Three shared trace cases under `conformance/cases/trace/` (request id echoed, status/bytes recorded, reset clears the ring) for iron and Go. | Both runners pass the new cases with the same `cases_hash`; fixture spec stays v7. |
| A2-05 Go scopes in canonical `ironauth` | L | Port the landed in-repo Go scoped auth to `Bindles/ironauth` (GSC-00..GSC-30), run its suite and tag `go/v1.0.0` when parity holds. **Blocked on the separate repo.** | Canonical repo tests pass the same legacy vector and a drift test shows both `vectors.json` copies identical; tag only after that. |
| A2-06 Passkey truth-up and browser ceremony | M | Fix the README's stale "passkeys not mounted" paragraph; add a Playwright CDP virtual-authenticator test that enrolls and signs in with a passkey on the reference app. | Browser test passes in CI; README matches the routes. |

### Week 2 — Bounded lifecycle and measured reload

| Card | Effort | What ships | Done when |
|---|---|---|---|
| A2-07 Bounded shutdown and drain | M | A configurable drain budget (default 30 s) on the server; on SIGTERM `/ready` answers 503 while in-flight requests finish; `/health` stays up; forced exit when the budget expires. | Test with a slow handler shows 503 on `/ready`, completion of the in-flight request, and exit at the budget; config docs added. |
| A2-08 Reload budget CI gate — **live CI gate landed; first green CI run pending** | S | Turn the measured budget in `PERFORMANCE_BUDGET.md` into a CI check on the reload benchmark: paint ≤ 20 ms, total ≤ 270 ms (medians over the recorded runs). | A deliberately slow run fails the gate; the current tree passes the live CI gate; numbers recorded from the run, never estimated. |
| A2-09 HTTP metrics seam | M | A stable, dependency-free metrics/tracing seam for request count, duration, status and route name; an optional feature wires OTel; no OTel dependency by default. | Unit test with an in-memory recorder; feature-off build compiles; docs say which OTel signals are stable vs beta. |
| A2-10 Shared storage cases | M | Storage cases for put/get/delete, signed URL verify/expiry and local adapter round trip in the shared kit with a storage adapter on both fixtures. | Both hosts pass the new cases with one `cases_hash`; fixture spec bumped only if needed. |
| A2-11 ORM uniqueness and validation contexts | L | Uniqueness validation (scoped by column/tenant), validation contexts, and the matching direct `iron::orm` tests. | Shared ORM case plus direct tests on memory and SQLite; O-02 notes updated. |

### Week 3 — Agent-native dev loop and ORM depth

| Card | Effort | What ships | Done when |
|---|---|---|---|
| A2-12 Dev MCP bridge (read-only) | L | Loopback-only MCP server in `iron dev`: `get_reload_status`, `get_errors`, `get_request_trace`, `list_routes`, `check_route`. Read-only; never binds public interfaces. | Tests against a running dev server; tool list and JSON shapes documented; one shared HTTP-conformance case covers the route check. |
| A2-13 `iron certify --json` | M | Run the shared suite for the current app/host and return the schema-1 report plus a one-line verdict and next actions. | CLI test on the fixture returns exit 0 on pass and non-zero on a seeded failure; report validates against `report.schema.json`. |
| A2-14 ORM after-commit callbacks | M | `after_commit` / `after_rollback` callbacks that run only after the transaction commits, with direct tests on memory and SQLite. | O-02 doc lists the closed gap; tests fail if callback runs before commit. |
| A2-15 `devise_for :admins` shared case | S | A shared auth case covering two Devise-style scopes on `/auth` and `/admin/auth` end to end (register, sign in, isolated sign-out, cross-scope CSRF refusal). | Passes on iron and the in-repo Go host with the same `cases_hash`; AUTH-14 notes updated. |
| A2-16 Route table as data — **shipped** | L | Investigate and prototype reloading route tables without a full swap; record the measurement and either ship or write a no-go with numbers. | A spike doc with measured numbers; no claim without a benchmark file. |

### Week 4 — Production shape and Go breadth

| Card | Effort | What ships | Done when |
|---|---|---|---|
| A2-17 `iron deploy:init` and `iron smoke` | L | Generate a container + deploy manifest with a health check; `iron smoke` boots the built app and checks `/`, `/health`, `/ready` and one route. | Generated app smoke test passes locally; no cloud credentials needed. |
| A2-18 Disk-spooled uploads | L | Stream large uploads to a temporary disk spool with size caps instead of buffering in memory. | Test uploads a file above the memory cap and observes spooling and cleanup on error. |
| A2-19 Go request/trace core + reload spike | XL | Define the Go host HTTP/trace parity cards and run a measured `gohotreload` spike (restart vs readiness-gated handoff). **Spike only; no implementation claim.** | Spike doc with numbers and a go/no-go; canonical `gohotreload` brief reviewed. |
| A2-20 Go passkeys parity | L | Bring passkey enroll/sign-in ceremony parity to the canonical Go module behind the same case files as Rust. **Blocked on A2-05.** | Shared passkey cases pass on both hosts; no partial claim. |
| A2-21 Release provenance and 2.0 docs | M | Checksums and provenance for release artifacts in-repo (no external signing claim without keys); README/AUTH/Go truth-up; `roadmap-2.0.json` refreshed with measured evidence. | Docs check passes; every claim links to a command or report; unverified items stay marked open. |

## Known blockers (do not fake these)

- **Canonical `Bindles/ironauth` (A2-05, A2-20):** lives in another repository;
  this workspace can only prepare the port and run the in-repo copy.
- **External adopters (H17):** needs two real external repos; none exists
  here. The adoption pack is ready.
- **Live S3 (I-25):** needs bucket credentials; offline SigV4 tests pass.
- **External security review (D10):** needs an independent reviewer. The
  internal second pass is recorded in `SECURITY_REVIEW.md`; the external
  criterion stays open.
- **`gohotreload` (A2-19):** ecosystem constraints are real; do not promise
  in-process hot slices without a measurement.

## How progress is reported

- One board: `roadmap-2.0.json` for the horizon, `KANBAN.md` for the working
  cards, `CONFORMANCE.md` for what a "pass" means, and `BATTERIES.md` for the
  dated evidence log.
- Every number has a file or command behind it. Every "pass" has both hosts on
  the same cases. Anything else is written as open.
