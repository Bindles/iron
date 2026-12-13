# The supremacy board

This is the card list for the goal: make iron the best way to put a safe web
application into production, by a wide margin. It is a plan, not a promise.
A card is done only when its exit test passes and its result is recorded.

The existing [PORTING.md](PORTING.md) cards are the Rails-shape backlog; the
research and measurements behind this board are in
[RESEARCH_2027.md](RESEARCH_2027.md) and [ORM_NEXT.md](ORM_NEXT.md). This board
is the next layer: proof, production depth, ecosystem and adoption. The
long-term port program for the batteries and host bridges is in
[LONGTERM_GOALS.md](LONGTERM_GOALS.md); it tracks what is a core, an adapter or
still only a goal.

**Status:** Wave 1 is done. Waves 2-6 are the remaining board. The list is not
finished.

## The scoreboard

A ranking needs one public scoreboard. Four views, one command each:

| View | What it measures | Exit test |
|---|---|---|
| Speed | p50, p99, throughput, memory, cold start, binary size | Same app on every framework, raw data published |
| Delivery | Time and steps from empty folder to a deployed app | Scripted task, recorded minutes and errors |
| Reliability | Soak, failover, cancellation, pool exhaustion, reloads | 24-hour run and fault matrix, zero lost requests |
| Security | ASVS 2.0 Level 2, threat model, fuzzing, audit | Evidence table, no open high finding |

No card may claim "number one" without a row in this scoreboard.

## Wave 1 — proof and reliability (this pass)

| ID | Card | Files | Exit test | Status |
|---|---|---|---|---|
| SUP-01 | Scoreboard v0: define the workload, result schema and a local runner | `benchmarks/frameworks/` | A command validates a result file and prints one table; fixtures are named | done (contract) |
| SUP-02 | Make the full gate deterministic: isolate the stale-staging test | `crates/hotreload/src/staging.rs` | The staging tests pass together and alone; no shared temp directory | done |
| SUP-03 | Audit the routed allocation path and keep only a measured win | `crates/iron/src/`, `crates/iron/benches/alloc.rs` | Before/after alloc bench recorded; allocations do not rise; all iron tests pass | done |

### Wave 1 evidence

- **SUP-01:** `benchmarks/frameworks/run.mjs` validates the example and rejects
  an invalid result without printing a table. The fixture implementation is
  still a separate card; no framework result is claimed.
- **SUP-02:** the stale-staging test uses its own temp root and
  `sweep_stale_in`; 9 staging tests passed five runs in a row, then 60 library
  tests passed.
- **SUP-03:** `dispatch GET / (prebuilt)` stayed at 20.00 allocations and fell
  from 6,559 to **6,119 bytes**; `response html` fell from 667 to 227 bytes.
  The 5,500-byte target is still open.

## Wave 2 — the data layer (largest technical gap)

| ID | Card | Exit test |
|---|---|---|
| ORM-01 | Typed row path; remove the per-row JSON value | Under 10 allocations per row and within 2x raw typed SQL |
| ORM-02 | PostgreSQL/MySQL schema cache and prepared-statement cache | One catalogue read per connection, not per query |
| ORM-03 | Connection pool for PostgreSQL/MySQL | Pool exhaustion is explicit; a slow query does not block every request |
| ORM-04 | Native PostgreSQL/MySQL transactions and multi-row bulk writes | No table copy; one round trip per batch |
| ORM-05 | Changed-column updates by default | `update` beats the current 0.70x Rails result |
| ORM-06 | Split the ORM into a small crate | SQLite build under 40 crates and 2.5 MB |
| ORM-07 | Foreign keys, `CHECK` constraints and migration safety | Schema rejects bad rows; zero-downtime migration recipe tested |

## Wave 3 — server and operations

| ID | Card | Exit test |
|---|---|---|
| SRV-01 | Reach the request budget | 2.5 us routed, 1.5 us over axum, 5,500 bytes, p99 published |
| SRV-02 | Disk-spooled uploads and streaming large files | A 1 GiB upload uses bounded memory |
| SRV-03 | HTTP/2, TLS and full-duplex WebSockets | Each has a real socket test |
| SRV-04 | OpenTelemetry, metrics, trace ids and slow-query logs | One feature flag; no default dependency |
| SRV-05 | One-command deploy and signed static binary | Empty folder to a running HTTPS app on a clean host |
| SRV-06 | Backup, restore and rollback | A database and its uploads restore in one command |

## Wave 4 — batteries and ecosystem

| ID | Card | Exit test |
|---|---|---|
| BAT-01 | Passkeys, social login, MFA and auth admin UI | ASVS Level 2 evidence; passkey recovery tested |
| BAT-02 | Durable jobs and broker adapters | A killed worker does not lose a job |
| BAT-03 | Mail, cable and cache broker adapters | Cross-process test for each |
| BAT-04 | S3 storage and image processing | One real upload, resize and delete |
| BAT-05 | OpenAPI and typed API clients | The schema is generated from routes and tested |
| BAT-06 | Turbo/Stimulus-shaped frontend and assets | A page updates without a full reload in a browser test |
| BAT-07 | Full CLDR i18n and a real console | A new locale needs data, not code; console evaluates app commands |
| BAT-08 | Multi-tenancy and read replicas | Tenant isolation test; replica lag is explicit |

## Wave 5 — adoption

| ID | Card | Exit test |
|---|---|---|
| ADO-01 | 1.0 API freeze, MSRV and LTS policy | Semver check runs in CI |
| ADO-02 | Rails migration guide and codemods | One sample Rails app moves and its tests pass |
| ADO-03 | Learning path, ten apps and video | A new user ships the tutorial app unaided |
| ADO-04 | RFC process, plugin registry and good first issues | Two external contributors land a change |
| ADO-05 | Distribution: crates.io, Docker, installer, hosts | Each channel has a smoke test |

## Wave 6 — the moat

| ID | Card | Exit test |
|---|---|---|
| M-01 | Route-table reload and state epochs | Add a route without a host restart; 1,000 reloads leak nothing |
| M-02 | Prover in CI on every card | A skipped stage is never reported as proved |
| M-03 | Framework-neutral auth, cache and reload | The same contract passes through two frameworks |

## Rules

1. One owner per file. A card that needs another owner's file waits.
2. No public API break without an entry in `UPGRADING.md`.
3. Every performance card records before and after on the same host.
4. Every reliability card has a failure-injection test.
5. A card with no exit test is not a card; it is an idea.
6. The full gate is the last step, not the first: format, clippy, tests, prover.
7. A card enters a wave only when it names an owner, its files and its
   dependency. The one-line goal above is the destination, not the work order.

## Not on this board

Raw HTTP throughput alone. Axum and hyper are already fast; a small win there
does not change who ships. Do not add a feature that moves no scoreboard row.
