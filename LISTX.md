# ListX

**Status:** active. ListX is the single long-term delivery list for iron.

It includes every open item from `SUPREMACY.md`, `LONGTERM_GOALS.md`,
`PORTING.md`, `ORM_NEXT.md`, `RESEARCH_2027.md` and `DOCTRINE_TASKS.md`, plus
the launch goal and the work delivered by the first ListX parallel wave.
Completed work stays visible as evidence. No item is removed from ListX when it
is cut from a sprint; it moves down the order.

**Rules**

1. One owner per file.
2. A card needs a named exit test. A card without one is an idea, not work.
3. Record the before and after for every performance card on the same host.
4. Add a failure-injection test to every reliability card.
5. Run the full gate at the end of a wave: format, clippy, workspace tests and
   the prover.
6. A core crate is not done until its host adapter passes the same contract.
   A host adapter is not done until its exit test passes.
7. No public API break without an entry in `UPGRADING.md`.

**Order**

- **S0** is the north-star launch goal. It has priority over every other card.
- **W2-A** was delivered before S0 only as unblocked core preparation: S0's
  deploy step needs a Fly.io account and a public host. The parallel start does
  not change the order.
- W2-B and later host adapters follow S0. A host adapter may run in parallel
  only when it does not touch S0 files.
- Data, server, batteries, adoption and the moat follow in that order.
- Work with an external blocker stays in ListX as `blocked`, not deleted.

---

## S0 - the one measurable 10x goal

**Goal:** 30 minutes or less from an empty folder to a public HTTPS app with
auth, one CRUD resource, one upload, one job and passing tests.

- **Planning baseline:** 300 minutes. Record the real baseline on the first
  run. Do not claim 10x if the measured baseline is lower.
- **Timing:** median of three clean runs. Start at `iron new`. Stop when the
  public URL answers `200` and C1-C5 pass.
- **Outside the clock:** Rust, the CLI, a Fly.io account and token, and network
  access are ready.
- **Inside the clock:** every generated file, migration, test and deploy step.
  No manual code edits.

### S0 work

| ID | Work | Exit test | Status |
|---|---|---|---|
| S0-1 | Launch template: email/password auth, one CRUD resource, one upload, one job, tests | A generated project contains all five and builds | todo |
| S0-2 | Local runtime: SQLite, disk upload folder, file job queue, worker and migrations | One command starts web and worker; a restart keeps data | todo |
| S0-3 | One Fly.io deploy: Dockerfile, `fly.toml`, one machine, one volume, HTTPS, boot migration | A clean deploy returns `200` on the public URL | todo |
| S0-4 | Proof harness: fresh folder, generate, test, deploy, smoke test | Records each phase and stops on the first error | todo |
| S0-5 | Blocker-only fixes for S0 | No feature outside S0 is added | todo |

### S0 proof checks

| ID | Check | Pass condition |
|---|---|---|
| C1 | Time | Three clean runs; median 30 minutes or less; public HTTPS URL returns `200`; raw timings kept |
| C2 | Auth | Register, sign in, protected page `200`, sign out redirects; wrong password fails |
| C3 | CRUD and persistence | Create, list, edit and delete one post; data survives a restart or redeploy |
| C4 | Upload and job | Upload one file; job reaches `done` in 10 seconds or less; size and SHA-256 stored; download matches; result survives a worker restart |
| C5 | Tests | `cargo test` passes on a clean copy; auth, CRUD, upload and job tests are included; deploy runs the same tests |

The sprint fails if any C1-C5 check fails on the same commit.

---

## W2-A - first parallel wave (core done, hosts todo)

Six neutral cores from the long-term list are delivered. Each has docs, serde
where useful and passing tests. Host adapters remain in ListX.

| ID | Crate | Contract | Core evidence | Status |
|---|---|---|---|---|
| W2-AUD | `iron-audit` | Events, actor, request id, diff, restore and replay | 14 unit and 4 doc tests; clippy clean | core done; Iron host done (`Application::audit`, `Context::record_audit`, e2e test); fixture audit adapter and five shared cases pass (P-01, fixture spec v2); other hosts todo |
| W2-FLAGS | `iron-flags` | Enabled state, kill switch, allow/deny, percentage rollout, provider | 12 unit and 11 doc tests; clippy clean | core done; Iron host done (`Application::flags`, `Context::flags`, e2e test); fixture flags adapter and five shared cases pass (P-02, fixture spec v3); other hosts todo |
| W2-TEN | `iron-tenancy` | Tenant id, record, store, resolver, fail-closed context | 12 unit and 32 doc tests; clippy clean | core done; Iron host done (`Application::tenancy`, `Context::tenant`/`require_tenant`, tenant store, e2e tests); other hosts todo |
| W2-WHOOK | `iron-webhooks` | HMAC-SHA256 signing, replay window, retry policy, delivery log | 15 unit and 23 doc tests; clippy clean | core done; Iron host done (`Application::webhooks`, `Context::webhooks`, e2e test); HTTP delivery and other hosts todo |
| W2-MEDIA | `iron-media` | Metadata, upload policy, stable keys, content checksums, bounded variants, signed payload | 9 unit and 9 doc tests; clippy clean | core done; Iron host done (`Application::media`, `Context::media`, e2e test); object storage and other hosts todo |
| W2-SEARCH | `iron-search` | Documents, filters, sort, paging, hits, adapter, memory adapter | 16 unit and 3 doc tests; clippy clean | core done; Iron host done (`Application::search`, `Context::search`, e2e test); service adapters and other hosts todo |

**Polish and performance (2026-12-13):** search paging is 3.04x faster
(16.90 ms versus 51.36 ms on 20,000 documents); the webhook retry delay is
constant time (about 1 ns per call, including attempt 4,294,967,294, where the
old loop ran 4,294,967,294 times). Tenant host resolution no longer allocates
two strings per request; flags evaluate without cloning; audit has a subject
index; media keys can include a content checksum. Raw method and results:
[`benchmarks/results/2026-12-13-listx-polish.md`](benchmarks/results/2026-12-13-listx-polish.md).
All six cores and the health and audit adapters pass tests, doctests, clippy and
formatting. The five new W2-B Iron hosts pass their focused and full library
tests, clippy and formatting.

**W2-B Iron hosts (2026-12-13):** all six cores now have an Iron host and one
end-to-end request test:
`application::tests::a_real_request_records_an_audit_event`,
`host_flags::tests::a_request_reads_the_host_flag_store`,
`host_tenancy::tests::a_request_resolves_and_requires_a_tenant`,
`host_webhooks::tests::a_request_enqueues_a_webhook_delivery`,
`host_media::tests::a_request_stores_media_in_the_host_store` and
`host_search::tests::a_request_indexes_and_searches_the_host_store`.
The stores live in `HostServices`, carried by `AppServices`, `Application` and
`AppState`, so a hot reload keeps them;
`host_services::tests::host_stores_survive_a_services_handoff` proves the
handoff. The flag test changes a flag after the router exists. The tenancy host
has a tenant store and a fail-closed `Context::require_tenant`; the test covers
a missing tenant (404), a disabled tenant (403) and a malformed host (400).
`cargo test -p iron-framework --lib` passes 656 tests; clippy `-D warnings` and
`cargo fmt --check` pass. The new `AppState`
field is recorded in `UPGRADING.md`.

**W1 Iron hosts (2026-12-13):** the five remaining Wave 1 cores have their Iron
surface and one end-to-end test each:
`host_slug::tests::a_request_records_and_resolves_a_slug_redirect`,
`host_money::tests::a_form_money_value_reaches_json_and_a_column`,
`host_state::tests::a_state_machine_continues_across_requests`,
`host_soft_delete::tests::scopes_hide_and_restore_soft_deleted_rows` and
`host_guard::tests::rate_limits_return_retry_after_and_idempotency_replays`.
The slug and state stores travel in `HostServices`, so they survive a reload;
the state tests check that the stored sequence continues (1 then 2) and that
history stays at the core's 16-record cap. The slug test also checks invalid
text (400) and a cycle (409). The guard test checks a 429 with a positive
`Retry-After`, the replay status and header, and a missing key's 400. `cargo
test -p iron-framework --lib` passes 662 tests; clippy `-D warnings` and `cargo fmt
--check` pass.

**Host work still open:** Axum adapters, database-backed stores for audit and
the other cores, HTTP delivery for webhooks, real object storage for media,
and a search service adapter. The Iron hosts for all six W2-B cores are done
(`Application::audit` with `Context::record_audit`, plus
`Application::flags`, `tenancy`, `webhooks`, `media` and `search` with their
`Context` accessors); the Axum and service hosts remain open. The host fields
are concrete memory stores for now; trait-object handles are the next step
before a database-backed host can replace one without changing
`HostServices`.

---

## 1. Supremacy board

### Wave 1 - proof and reliability (done)

| ID | Card | Exit test | Status |
|---|---|---|---|
| SUP-01 | Scoreboard v0 | Result file validates and prints one table | done (contract) |
| SUP-02 | Deterministic full gate | Staging tests pass together and alone | done |
| SUP-03 | Routed allocation audit | Before/after recorded; allocations do not rise | done |

### Wave 2 - data layer

| ID | Card | Exit test | Status |
|---|---|---|---|
| ORM-01 | Typed row path | Under 10 allocations per row and within 2x raw typed SQL | done (SQLite spike; derive open) |
| ORM-01b | Generate the typed decoder from `#[derive(Model)]` | Derived model uses the typed path on every adapter | todo |
| ORM-02 | PostgreSQL/MySQL schema cache and prepared-statement cache | One catalogue read per connection, not per query | done |
| ORM-03 | Connection pool for PostgreSQL/MySQL | Pool exhaustion is explicit; slow query does not block every request | done |
| ORM-04 | Native PostgreSQL/MySQL transactions and multi-row bulk writes | No table copy; one round trip per batch | todo |
| ORM-05 | Changed-column updates by default | `update` beats the current 0.70x Rails result | todo |
| ORM-06 | Split the ORM into a small crate | SQLite build under 40 crates and 2.5 MB | todo |
| ORM-07 | Foreign keys, `CHECK` constraints and migration safety | Schema rejects bad rows; zero-downtime recipe tested | todo |

### Wave 3 - server and operations

| ID | Card | Exit test | Status |
|---|---|---|---|
| SRV-01 | Request budget | 2.5 us routed, 1.5 us over axum, 5,500 bytes, p99 published | todo |
| SRV-02 | Disk-spooled uploads and streaming large files | A 1 GiB upload uses bounded memory | todo |
| SRV-03 | HTTP/2, TLS and full-duplex WebSockets | Each has a real socket test | todo |
| SRV-04 | OpenTelemetry, metrics, trace ids and slow-query logs | One feature flag; no default dependency | todo |
| SRV-05 | One-command deploy and signed static binary | Empty folder to a running HTTPS app on a clean host | todo (S0-3 is the first slice) |
| SRV-06 | Backup, restore and rollback | Database and uploads restore in one command | todo |

### Wave 4 - batteries and ecosystem

| ID | Card | Exit test | Status |
|---|---|---|---|
| BAT-01 | Passkeys, social login, MFA and auth admin UI | ASVS Level 2 evidence; passkey recovery tested | todo |
| BAT-02 | Durable jobs and broker adapters | A killed worker does not lose a job | todo |
| BAT-03 | Mail, cable and cache broker adapters | Cross-process test for each | todo |
| BAT-04 | S3 storage and image processing | One real upload, resize and delete | todo |
| BAT-05 | OpenAPI and typed API clients | Schema generated from routes and tested | todo |
| BAT-06 | Turbo/Stimulus-shaped frontend and assets | A page updates without a full reload in a browser test | todo |
| BAT-07 | Full CLDR i18n and a real console | New locale needs data, not code; console evaluates app commands | todo |
| BAT-08 | Multi-tenancy and read replicas | Tenant isolation test; replica lag is explicit | todo |

### Wave 5 - adoption

| ID | Card | Exit test | Status |
|---|---|---|---|
| ADO-01 | 1.0 API freeze, MSRV and LTS policy | Semver check runs in CI | todo |
| ADO-02 | Rails migration guide and codemods | One sample Rails app moves and its tests pass | todo |
| ADO-03 | Learning path, ten apps and video | A new user ships the tutorial app unaided | todo |
| ADO-04 | RFC process, plugin registry and good first issues | Two external contributors land a change | todo |
| ADO-05 | Distribution: crates.io, Docker, installer, hosts | Each channel has a smoke test | todo |

### Wave 6 - the moat

| ID | Card | Exit test | Status |
|---|---|---|---|
| M-01 | Route-table reload and state epochs | Add a route without a host restart; 1,000 reloads leak nothing | partial: route table swaps in place (`591f998b`) and `routes.iron` data loads without a compile (`3073d93d`); 1,000-reload leak soak still open |
| M-02 | Prover in CI on every card | A skipped stage is never reported as proved | todo |
| M-03 | Framework-neutral auth, cache and reload | Same contract passes through two frameworks | todo |

### Supremacy scoreboard gaps

| View | Needed evidence | Status |
|---|---|---|
| Speed | Same app on every framework; raw data published | partial |
| Delivery | Scripted empty-folder-to-deployed-app task | todo (S0) |
| Reliability | 24-hour soak and fault matrix | todo |
| Security | ASVS 2.0 Level 2, threat model, fuzzing, audit | partial |

---

## 2. Long-term goals

### Wave 1 host adapters

| ID | Goal | Target | Exit test | Status |
|---|---|---|---|---|
| W1-SLUG-HOST | Slug DB adapter, uniqueness and redirect lookup | I, A, L | Same slug history through two hosts | core done; Iron in-memory host done (record/resolve, reload e2e); DB adapter and other hosts todo |
| W1-MONEY-HOST | Money in forms, columns and JSON | I, A, L | Same parse/format through two hosts | core done; Iron form/JSON/column helpers done (e2e); other hosts todo |
| W1-STATE-HOST | State machine persistence and guarded transitions | I, A, L | Same transition history through two hosts | core done; Iron process-local store done (history/sequence, reload e2e); durable adapter and other hosts todo |
| W1-HEALTH-HOST | `/health` and `/ready` endpoints | I, A | Healthy 200; degraded 503 | host done: `Application::mount_health`, JSON, tested |
| W1-SOFT-HOST | Soft-delete query scopes and restore | I, A, L | Deleted rows hidden; restore visible | core done; Iron scope helper done (e2e); ORM column scopes and other hosts todo |
| W1-GUARD-HOST | Rate-limit and idempotency middleware | I, A, L | Denied request has retry-after; replay is stable | core done; Iron limit/idempotency helpers done (429 retry-after, replay e2e); automatic middleware and other hosts todo |

### Months 0-3 - small, high-value batteries

| Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|
| FriendlyId-shaped slugs, history and redirects | R, I, L, All | S | P0 | core done; Iron in-memory host done; DB adapter and other hosts todo |
| PaperTrail/Audited-shaped audit events, actor, request id, diff, restore | R, I, L, All | M | P0 | core + Iron host done; audit adapter and five shared cases pass in fixture (P-01); other hosts todo |
| Discard/Paranoia-shaped soft delete | R, I, L, All | S | P0 | core done; Iron scope helper done; ORM column scopes and other hosts todo |
| OpenFeature-shaped flags with percentage and kill switch | R, A, I, L | M | P0 | core done; Iron host done; flags adapter and five shared cases pass in fixture (P-02); other hosts todo |
| Row or schema tenancy with job and mail propagation | R, A, I, L | M | P0 | core done; Iron resolver, store and fail-closed host done; job/mail propagation and other hosts todo |
| Health, readiness and dependency checks | R, A, I, L | S | P1 | host done: `/health` and `/ready`; other targets todo |
| Maintenance mode, allowlist and `Retry-After` | R, A, I | S | P1 | todo |
| Rate limits, idempotency keys and abuse controls | R, A, I, L | S-M | P0 | core done; Iron helpers done; automatic middleware and other hosts todo |
| N+1 query detector with SQL and call site | R, I, A | S | P1 | todo |
| Conformance kit: one suite for every host | All | M | P0 | todo |
| Structured request log | R, I | S | P2 | todo |
| Money, integer minor units and allocation | R, I, L, All | S | P1 | core done; Iron form/JSON/column helpers done; other hosts todo |
| State machines for orders, tickets and onboarding | R, I, L | S | P1 | core done; Iron process-local store done; durable adapter and other hosts todo |
| Tags, reactions, follows and ordered trees | R, I | S each | P1 | todo |
| Counter cache with atomic updates and backfill | R, I | S | P1 | todo |
| Safe migration checks | R, I, L | M | P1 | todo |

### Months 3-6 - integration and operations

| Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|
| Outbound webhooks: HMAC, retries, ordering, delivery log, replay | R, A, I, L | M | P0 | core done; Iron host done; HTTP delivery and other hosts todo |
| Inbound email: provider webhook to one message model | R, A, I, L | M | P1 | todo |
| Media variants, crop, resize, signed URLs and direct upload | R, A, I, L | M | P1 | core done; Iron host done; object storage and other hosts todo |
| HTML-to-PDF with headers, footers, page numbers and fonts | R, A, I, L | M | P1 | todo |
| Database/Redis job adapters, retries, locks and cron | R, I, L | M | P0 | todo |
| Scheduler with time zones, unique jobs and missed-run policy | R, I, L | S | P1 | todo |
| Jobs dashboard for queues, failures, latency and pause | I, L | M | P1 | todo |
| Search contract and adapters for Meilisearch, Typesense, Elasticsearch, OpenSearch and PostgreSQL | R, I, L | M-L | P1 | core done; Iron host done; service adapters todo |
| Rich text, safe HTML, attachments and preview | I | M | P1 | todo |
| Turbo-shaped forms, streams and frames | R, I | M | P1 | todo |
| Axum layers: request id, security headers, CSRF, sessions and signed URLs | A | S-M | P0 | todo |
| Axum layers: API keys, OAuth/OIDC client, passkeys and TOTP | A | M | P1 | todo |
| Laravel queue worker and Pusher-compatible WebSocket server | L | M | P1 | todo |
| Laravel PDF/media sidecar and search driver | L | M | P1 | todo |

### Months 6-9 - identity, collaboration and content

| Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|
| OIDC provider: clients, scopes, refresh tokens and logout | R, A, I, L | L-XL | P1 | todo |
| SCIM user provisioning for Okta, Entra and Google | R, A, I, L | L | P1 | todo |
| Relationship-based access: "editor of this workspace" | R, A, I, L | L | P1 | todo |
| Passkey and TOTP policy with recovery | R, A, I, L | L | P1 | todo |
| Audit viewer with retention and export | I, L | M | P2 | todo |
| Privacy-first analytics: page views, events, funnels and retention | R, A, I, L | L | P2 | todo |
| Error tracking: Sentry-compatible ingest, grouping, releases | R, A, I, L | L | P2 | todo |
| Status page and incident components | I, L | M | P2 | todo |
| CMS, wiki and community reference apps | I, L | M-L | P2 | todo |
| Durable jobs and workflow steps | R, I, L | XL | P2 | todo |

### Months 9-12 - only with demand

| Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|
| Durable workflows with sleeps, compensation and approvals | R, I, L | XL | P2 | todo |
| AI/RAG: loaders, chunks, embeddings, retrieval, tools, evals | R, A, I, L | L | P2 | todo |
| Billing, plans, seats, usage, invoices and tax | R, I, L | XL | P2 | todo |
| Payments and tax adapters; do not rebuild the services | R, I, L | M | P2 | todo |
| Commerce, helpdesk, CRM, LMS and BaaS reference apps | I, L | XL | P2 | todo |
| Document conversion, OCR and video thumbnails | R, A, I, L | L | P2 | todo |
| Data import/export: CSV, JSON, NDJSON, signed links | R, I, L | M | P2 | todo |
| Virus scanning for every upload host | R, A, I, L | S | P2 | todo |

### Named ports not in the monthly rows

| Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|
| Comments with threads, edits and moderation | R, I | M | P1 | todo |
| Per-locale fields and fallback rules | R, I | M | P2 | todo |
| Typed global and per-tenant settings | R, I | S | P2 | todo |
| Slow-query log, missing indexes and table sizes | R, I | M | P2 | todo |
| Request profiler and development toolbar | R, I | M | P2 | todo |
| Schema comments written on migration | R, I | S | P3 | todo |
| Activity feed built on audit | R, I | M | P2 | todo |
| Typed view components and previews | R, I | M | P2 | todo |
| Signed and encrypted tokens with rotation | R, I, L | M | P1 | todo |
| Encrypted configuration and rotation | R, I | M | P2 | todo |
| Request-scoped current user, tenant and request id | R, I | S | P2 | todo |
| Static scan for dangerous SQL, redirects and secrets | R, I | L | P3 | todo |
| Model factories, sequences, traits and fake data | R, I | M | P1 | todo |
| HTTP record and replay for tests | R, I | S | P2 | todo |
| Browser test helpers on Playwright | R, I | M | P3 | todo |
| Keyset pagination extension for deep lists | R, I | M | P1 | todo |
| Image proxy with signed transforms and cache headers | R, A, I, L | M | P2 | todo |
| OCR with page images and text extraction | R, A, I | L | P2 | todo |
| PDF, DOCX and scan parsing into structured blocks | R, A, I | L | P2 | todo |

### First 20 ports

| # | Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|---|
| 1 | Slug | R, I, L, All | S | P0 | core done; Iron in-memory host done; DB adapter and other hosts todo |
| 2 | Audit | R, I, L, All | M | P0 | core done; Iron host done; other hosts todo |
| 3 | Flags | R, A, I, L | M | P0 | core done; Iron host done; other hosts todo |
| 4 | Webhooks | R, A, I, L | M | P0 | core done; Iron host done; HTTP delivery and other hosts todo |
| 5 | Jobs adapters and scheduler | R, I, L | M | P0 | todo |
| 6 | Inbound email | R, A, I | M | P1 | todo |
| 7 | Media | R, A, I, L | M | P1 | core done; Iron host done; object storage and other hosts todo |
| 8 | Tenant | R, A, I, L | M | P0 | core done; Iron store/resolver/fail-closed host done; propagation todo |
| 9 | Soft delete | R, I, L | S | P0 | core done; Iron scope helper done; ORM scopes and other hosts todo |
| 10 | N+1 detector | R, I, A | S | P1 | todo |
| 11 | Safe migrations | R, I, L | M | P1 | todo |
| 12 | Money | R, I, L, All | S | P1 | core done; Iron form/JSON/column helpers done; other hosts todo |
| 13 | State | R, I, L | S | P1 | core done; Iron process-local store done; durable adapter and other hosts todo |
| 14 | Query and sort | R, I, A | M | P1 | todo |
| 15 | Guard: limits and idempotency | R, A, I, L | S-M | P0 | core done; Iron helpers done; automatic middleware and other hosts todo |
| 16 | Turbo | R, I | M | P1 | todo |
| 17 | Identity | R, A, I, L | L-XL | P1 | todo |
| 18 | Analytics | R, A, I, L | L | P2 | todo |
| 19 | PDF | R, A, I, L | M | P1 | todo |
| 20 | AI | R, A, I, L | L | P2 | todo |

### Axum gaps

| Priority | Work | Status |
|---|---|---|
| P0 | Rate limit, idempotency, request id, security headers, CSRF, tenant extractor | todo (cores exist) |
| P1 | Sessions, signed URLs, maintenance, API keys, OAuth/OIDC, passkeys, TOTP, audit, flags, webhook receiver, OpenAPI, WebSocket, SSE, uploads, image proxy, PDF render, errors, metrics, N+1 | todo (some cores exist; health host done) |
| P2 | JSON Schema, GraphQL (`async-graphql`), gRPC (`tonic`), mail preview | todo |
| Never | Apollo, Socket.IO or a browser inside the API process | excluded |

### Laravel bridges

| Priority | Work | Status |
|---|---|---|
| P0 | Outbound webhooks | core done, bridge todo |
| P1 | Durable workflows, Rust queue worker, Pusher-compatible WebSocket server, identity adapter, PDF/media sidecar | todo |
| P2 | Search driver, Pennant/OpenFeature driver, audit service, analytics pipeline, AI/RAG SDK, usage billing, inbound parser, virus scan | todo |
| P3 | Status page | todo |
| Never | Pundit, Kaminari, PaperTrail, FriendlyId, AASM, Ransack, ActiveAdmin, ActionText, Turbo or ViewComponent for Laravel | excluded |

### Shared services

| Service | Contents | Status |
|---|---|---|
| Identity | OIDC, SCIM, relationship access, API keys, audit schema, passkey/TOTP policy | partial (audit core) |
| Jobs | Queue protocol, cron, webhooks, inbound email, durable workflows, event bus | partial (webhooks core) |
| Data | Search, cache, media, document conversion, analytics, flags | partial (search/media/flags cores) |
| Commerce | Billing, payments, tax, error tracking, status, import/export | todo |

### Reference apps, not clones

| App | Target | Effort | Priority | Status |
|---|---|---|---|---|
| CMS | I, L | M | P2 | todo |
| Community | I, L | L | P2 | todo |
| Helpdesk | I, L | L | P2 | todo |
| CRM | I, L | L | P2 | todo |
| Project management | I, L | L | P2 | todo |
| Shop | I, L | XL | P2 | todo |
| Invoice and ledger | I, L | L | P2 | todo |
| Status page | I, L | M | P2 | todo |
| Forms | I, L | M | P2 | todo |
| Booking | I, L | L | P2 | todo |
| LMS and wiki | I, L | L-XL | P2 | todo |
| Chat and drive | I, L | XL | P2 | todo |
| Flow and BaaS | I, L | XL | P2 | todo |
| AI app builder | I, L | XL | P2 | todo |

### Explicitly not ported

- Full GitLab, GitHub, WordPress, Drupal, Magento, Odoo, ERPNext, Moodle or Canvas.
- Slack, Discord, Notion, Google Docs, Figma or Photoshop.
- Kubernetes, Kafka, Redis, PostgreSQL, Nginx or Envoy. Use them.
- Stripe, Twilio, SendGrid, Algolia, Auth0 or Vercel. Write an adapter.
- Laravel equivalents: Cashier, Scout, Horizon, Pennant, Sanctum, Passport, Fortify, Socialite, Nova/Filament, Livewire, Inertia, Pest, Pint, Sail, Octane.
- Rust equivalents: Meilisearch, Qdrant, Tantivy, Temporal SDKs, tower, async-graphql, tonic. Integrate them.
- AGPL/GPL/BSL code copied without a license review.
- Anything without a shared conformance test suite.

---

## 3. Porting gaps

PORTING waves A-F and stages 0-7 are implemented and tested on the
single-host surface, with the named gaps below still open. Do not read the rows
as an all-green statement.

| ID | Gap | Why it remains | Status |
|---|---|---|---|
| PORT-D1 | Database-level constraints and MVCC | A different storage engine, not a feature on this one | not planned |
| PORT-BROKER | Redis/NATS cable broker | The file bus is single-host; a broker needs a service | blocked on a broker |
| PORT-CONFORMANCE | One conformance kit for every host | Host adapters must share one suite | todo (P0) |
| PORT-DOCS | Every public item has a doc example | Landed at 1,073 doc tests | done |

---

## 4. ORM_NEXT

### The seven taxes

| Tax | Work | Status |
|---|---|---|
| 1 | Typed row boundary | partial: SQLite spike measured; derive still open |
| 2 | Catalogue query cache | done |
| 3 | Prepared-statement cache | done |
| 4 | Connection pool | done |
| 5 | Native network transactions | todo |
| 6 | Multi-row PostgreSQL/MySQL bulk writes | todo |
| 7 | Changed-column updates and ORM crate split | todo |

### ORM roadmap

| Phase | Work | Status |
|---|---|---|
| 0 | ORM cost in CI, query counter, p50/p95/p99, tree and size gates, live contract CI, live baseline | partial |
| 1 | Schema and statement caches, native transactions, bulk writes, pools, TLS, live contract | partial (caches and pools done) |
| 2 | Typed `Value`/`Row`/`FromRow`/`Param`, generated decoders, typed find/all/first/pluck, allocation gate | partial (SQLite spike) |
| 3 | Axum `Db`/`Tx`, pool metrics, server timeouts, cancellation tests, retry classification, SQLite writer/readers, crate split | todo |
| 4 | `COPY`, pipelining, cursors, replicas, RLS, compile-time checked queries, Turso/PGlite, public comparison | todo |

### ORM experiments

| Experiment | Status |
|---|---|
| 1 row boundary | measured |
| 2 catalogue query count | done through the cache |
| 3 statement cache A/B | done |
| 4 native transaction | todo |
| 5 pool sizing | partial (pool exists; soak absent) |
| 6 bulk paths | todo |
| 7 SQLite pragmas | todo |
| 8 footprint | todo for the ORM-only split |
| 9 cancellation chaos | todo |
| 10 public comparison | todo |

### Experiment acceptance gates

| # | Gate |
|---|---|
| 1 | Typed path at least 3x the JSON path; at most 20 allocations per point read; owned text model or documented fallback tested |
| 2 | One data statement per `find`, `all`, `count` and `update`; zero catalogue statements after warm-up |
| 3 | At least 10% more throughput and lower p99 with the cache; no first-execution regression |
| 4 | Native transaction is O(change) time and O(transaction) memory; survives cancellation at `BEGIN`, query and `COMMIT` without a leaked session |
| 5 | Smallest pool with p99 wait under 10% of hold time and utilisation under 85% |
| 6 | Multi-row at least 10x per-row; `COPY` at least 2x multi-row; bounded memory |
| 7 | WAL/FULL at least 3x DELETE/FULL; WAL/NORMAL is explicit opt-in; zero `SQLITE_BUSY` with the chosen busy timeout |
| 8 | SQLite ORM at most 40 crates, PostgreSQL at most 70; ORM binary at most 2.5 MB; idle RSS at most 10 MB |
| 9 | Zero leaked connections and open transactions after Toxiproxy blackhole, RST and stall; health check still passes |
| 10 | Reproducible command and raw JSON against iron, Diesel, sqlx, SeaORM and Toasty on the same schema, SQL and machine |

### Phase 0 work and gate (instrument the truth)

- Add `orm_row_cost` as a non-gating CI diagnostic: ops/s, allocations, bytes.
- Add a PostgreSQL/MySQL query counter; assert zero catalogue queries per operation after warm-up.
- Add p50/p95/p99 to the ORM benchmark and keep the geometric mean.
- Add `cargo tree`, binary-size and `cargo bloat` gates.
- Add a `pg_stat_statements` check to the live contract tests.
- Run the ignored PostgreSQL/MySQL contract tests in CI with service containers.
- Record and publish the live baseline for `find`, `insert`, `update`, `insert_all` and a failed transaction in `conformance/orm`.
- **Gate:** baseline checked in; a reviewer reproduces every number with one command per line.

### Phase 1 work and gate (remove the network taxes)

- PostgreSQL/MySQL schema cache invalidated on DDL; no catalogue query on the hot path after warm-up.
- PostgreSQL statement cache and MySQL prepared statements with `stmt_cache_size`.
- Native `BEGIN`/`COMMIT`/`SAVEPOINT` for PostgreSQL/MySQL; snapshot only for memory/file.
- Multi-row `insert_all`/`upsert_all` with parameter-limit chunking.
- MySQL `mysql_async::Pool`; PostgreSQL `deadpool-postgres`.
- rustls with certificate verification and negative TLS tests.
- Keep SQLite's native path without regression.
- **Gate:** live contract suites pass; TLS valid/invalid certificate tests pass; a warm `find` issues one data query; a 10,000-row `insert_all` uses at most 10 chunks; a failed transaction rolls back without copying a table.

### Phase 2 work and gate (typed fast path)

- Add `Value`/`Row`/`FromRow`/`Param`; derive `FromRow` with index-based decoders in `COLUMNS` order.
- Move `find`, `first`, `all`, `pluck_many` and association loads to the typed path.
- Add typed `query_as`/`query_one` raw SQL.
- Keep JSON for JSON columns, memory/file and dynamic escape hatches; make `serde_json` optional in SQL.
- Add allocation gate: at most 20 allocations per point read and 5 per scalar.
- **Gate:** `orm_row_cost` at least 3x; all adapters return the same values; conformance and doctests pass; owned text fallback tested.

### Phase 3 work and gate (pool, Axum, stability)

- Add `iron-orm-axum` with `Db`, `Tx`, deadline and graceful shutdown.
- Add pool metrics and OpenTelemetry spans.
- Add `statement_timeout`, `lock_timeout` and `idle_in_transaction_session_timeout` at connection setup.
- Add cancellation tests at every await in acquire, begin, query and commit.
- Add retry classification for `40001`/`40P01` and connection errors; whole-transaction retry, jitter, budget, idempotency key.
- Add SQLite writer/readers and `BEGIN IMMEDIATE`.
- Split the crate and features; measure footprint.
- **Gate:** 24-hour soak at 80% pool use has zero leaks and flat RSS; 10,000 cancellation iterations per await return no open transaction; p99 acquire wait at most 10 ms at target load; Axum example runs with `Db`, `Tx`, timeout and shutdown.

### Phase 4 work and gate (advanced and ecosystem)

- PostgreSQL `COPY` binary/CSV and `COPY FROM STDIN`.
- Opt-in pipelining, not behind PgBouncer.
- Streaming rows/cursors inside a transaction.
- Read replicas with lag-aware routing.
- Multi-tenant RLS with `SET LOCAL`; dedicated pools for schema-per-tenant.
- Optional compile-time checked queries with an offline `.sqlx`-style cache.
- Turso/libSQL and PGlite/WASM as separate features.
- Public comparison against Diesel, sqlx, SeaORM and Toasty.
- **Gate:** the public comparison has a reproducible command and raw JSON, not only a chart.

### Stability program

| Failure | Design response |
|---|---|
| Permit leak on drop | Bounded release; detach suspect sockets; permit accounting independent of I/O |
| Open transaction returned to pool | Claim depth before the round trip; validate transaction status; discard on doubt |
| Connection held across application awaits | Acquire late, release early; a transaction scope cannot wrap arbitrary futures |
| Retry amplification | Classify SQLSTATE, jittered backoff, retry budget, idempotency key |
| Isolation/deadlock misclassification | Explicit isolation; whole-transaction retry; bounded lock wait |
| Migration/schema drift | Immutable migrations, checksum check, expand/contract, drift detection |
| Dual-write inconsistency | Transactional outbox, saga/compensation, idempotent consumer |

| Iron-specific stability gap | Status |
|---|---|
| Native PostgreSQL/MySQL transaction; no snapshot OOM | todo (Phase 1) |
| Pool stops one slow query blocking all requests | done |
| Server-side statement, lock and idle-in-transaction timeouts | todo (Phase 3) |
| Cancellation tests on network adapters | todo (Phase 3) |
| `save` plus callbacks atomic by default, not only documented | todo |
| Migrations applied as one transaction, not a sequence | todo |
| Schema cache on every SQL adapter | done for PostgreSQL/MySQL/SQLite |

Test stack: `loom` for permit accounting and lock-free structures; `turmoil`
for partitions, stalls, resets and latency; `proptest` for placeholder order,
bind order and round-trip SQL AST; differential SQL across SQLite, PostgreSQL
and MySQL; `dhat` allocation regressions; `iai-callgrind` instruction counts;
Toxiproxy blackhole/RST; 24-hour soak at 80% pool; `pg_stat_activity` check for
idle-in-transaction sessions after every chaos run.

### Lightweight program

Current measured weight: 66 crates without a driver, 75 SQLite, 103
PostgreSQL, 132 MySQL, 168 default; 4.2 MB benchmark binary. `async-trait`
boxes every adapter future, `Arc<dyn Adapter>` dispatches every operation, and
`serde_json` is a hard dependency of the hot row path.

| Build | Crates | Binary |
|---|---:|---:|
| ORM core + JSON/memory | at most 20 | at most 1.5 MB |
| ORM + SQLite | at most 40 | at most 2.5 MB |
| ORM + PostgreSQL | at most 70 | at most 3.0 MB |
| ORM + Axum + SQLite | at most 50 | at most 3.5 MB |

1. Split the crate: no Axum, Tower, Brotli, Flate2 or auth in `iron-orm-core`; one feature per driver.
2. Remove `async-trait` from the hot path: internal `enum Backend`, `dyn` only at the adapter edge.
3. Typed decode: no intermediate `Value` tree or per-column `String` key.
4. Make `serde_json` optional; keep it for JSON columns, memory and file.
5. Keep compile-time checked queries opt-in, with an offline cache.
6. App-level profiles: `strip`, thin LTO, `codegen-units = 1`; fat LTO and `panic = "abort"` only when the app does not unwind.
7. Allocator as an app feature: `mimalloc`/`jemalloc`, measured not assumed.
8. CI gates: `cargo tree`, `cargo bloat --crates`, `cargo llvm-lines`, `cargo machete`, binary size, clean build time.

### Axum integration

A plain Axum app must use the ORM through `State` or an extractor, not only
inside iron. Rules:

- No hidden global pool; tests create one per test.
- Transactions are explicit and the happy path calls `commit()`; no commit on status code alone.
- The request deadline clamps query and transaction timeouts; a client timeout cannot leave a server query running.
- Writes that must survive a disconnect run in a tracked task with `TaskTracker`; close the tracker before the pool.
- Graceful shutdown has a deadline; readiness goes false, drain, then force-close.
- Read replicas are a repository decision; pin the primary after a write or wait for replay.
- Multi-tenant isolation uses `SET LOCAL`; session-level `SET` leaks across pooled requests.
- Pool metrics are first-class: wait time, in-use, idle, timeouts, discarded; alert on p99 wait.
- No N+1 by default; lazy per-row relations need preload/join.
- **Exit test:** an Axum example runs with `Db`, `Tx`, deadline and graceful shutdown, and a disconnect cannot leave an open transaction.

---

## 5. RESEARCH_2027 open items

| Item | Status |
|---|---|
| Routed `GET /` at or below 2.5 us | done (2.37 us, `47d9d457`) |
| Iron overhead over bare axum at or below 1.5 us | done (1.28 us, `47d9d457`) |
| Load p50 at or below 80 us | done (48.7 us, `fc355492`) |
| Routed allocation bytes at or below 5,500 | done (4,837 bytes, `47d9d457`) |
| Jemalloc number on a host where it links | blocked on host |
| Passkey routes and pages in the main auth router, and passkeys in Go | partial: Rust routes/pages behind `passkey` feature (AUTH-13); Go passkeys open |
| Route-table-as-data refactor | done (`33aabc40`) |
| Full-plugin and generic-worker route-table swaps | done (`591f998b`) |
| Full browser-route adapter for Actix | done (`7cf1821c`) |
| Full browser-route adapter for Poem | done (`40b71f79`) |
| Full browser-route adapter for Rocket | done (`f3447184`) |
| SQLx stores for SQLite, PostgreSQL and MySQL | done (`f4fc0724`; SQLite contract and schema parity pass; PostgreSQL/MySQL tests run in the CI service job) |
| 30-day fuzz; long Miri/Kani record | open |
| PGO/BOLT, static musl artifacts and WASI policy components | open |

---

## 6. Explicit cut-list restoration

These rows make sure the items cut from the 30-minute sprint remain in the
long-term list.

| ID | Item | ListX home | Status |
|---|---|---|---|
| X-AUTH | Passkeys, social login, MFA, recovery mail, API tokens, auth admin UI | BAT-01, LONGTERM identity rows | todo |
| X-STORAGE | S3, image variants, virus scan, signed URLs | BAT-04, media/virus rows | partial cores |
| X-JOBS | Redis/PostgreSQL queues, scheduler, retries, durable workflows, dashboard | BAT-02, jobs/scheduler rows | todo |
| X-DATA | PostgreSQL/MySQL, multi-tenancy, read replicas | ORM-04..07, BAT-08 | partial (drivers, no native transactions) |
| X-SERVER | Performance, HTTP/2, TLS, telemetry, backup, search, WebSockets, Turbo, i18n, OpenAPI | SRV, BAT, research rows | todo |
| X-ADO | 1.0 freeze, migration guide, tutorials, benchmarks, site, community | ADO-01..05 | todo |
| X-DEPLOY | Every deploy target except the one chosen for S0 | ADO-05, SRV-05 | todo |

---

## 7. Delivery order

1. **S0 launch goal.** This is the only card allowed to preempt the order.
2. **W2-B host adapters** for audit, flags, tenancy, webhooks, media, search and
   the remaining five Wave 1 cores. The `iron-health` and all six W2-B Iron
   host adapters are done (`Application::mount_health`, and `Application::audit`,
   `flags`, `tenancy`, `webhooks`, `media` and `search` with their `Context`
   accessors and end-to-end tests), and the five W1 Iron surfaces are done
   (`slug_history`, `states`, `guard`, plus the money and soft-delete helpers);
   the Axum and service hosts are still open. The W1 rows say which integration
   is still missing: a slug DB adapter, a durable state adapter, ORM soft-delete
   scopes and automatic guard middleware.
3. **Data layer:** ORM-01b, ORM-04 to ORM-07, native transactions and bulk
   writes.
4. **Server:** SRV-01 to SRV-06, starting with disk-spooled uploads.
5. **Batteries:** BAT-01 to BAT-08.
6. **Conformance and ecosystem:** PORT-CONFORMANCE, ADO-01 to ADO-05.
7. **Moat:** M-01 to M-03.
8. **Long-term months 6-12 and reference apps**, only after the earlier rows
   pass.

The list is finished only when every row has a recorded exit test. A row with
`core done, hosts todo` is not finished.
