# Long-term goals

This is the long-running port program for iron. It follows the user's
2026-12-13 list. The near-term proof board is [SUPREMACY.md](SUPREMACY.md); the
Rails-shape port cards are in [PORTING.md](PORTING.md).

**Status:** Wave 1 is done: six neutral crates pass their tests. The large
ports below are `todo`. No app clone and no hosted service is planned.

## The rule

Do not port a whole application. Port a contract, a data model and a test
suite. Then expose the contract in each host.

| Letter | Host |
|---|---|
| R | Framework-neutral Rust crate |
| A | Axum/Tower adapter |
| I | Iron battery |
| L | Laravel package or driver |
| All | Shared contract plus adapters |

`P0` starts now. `P1` is next. `P2` is later. `P3` is not worth building.
Effort: `S` is 1-2 weeks, `M` is 1-2 months, `L` is 3-6 months, `XL` is 6+
months.

A goal is done only when its public contract is fixed, its conformance test
passes, its host adapter passes the same test, and the result is recorded. A
crate that only compiles is not done.

## Wave 1 — neutral cores (done)

| Card | Crate | Contract | Acceptance | Status |
|---|---|---|---|---|
| W1-SLUG | `iron-slug` | Slug creation, unique suffixes, old-slug history and redirect lookup | `cargo test -p iron-slug` | done (core) |
| W1-MONEY | `iron-money` | Minor units, currency, exact parse/format, checked arithmetic, allocation | `cargo test -p iron-money` | done (core) |
| W1-STATE | `iron-state` | States, events, guarded transitions and audit-friendly history | `cargo test -p iron-state` | done (core) |
| W1-HEALTH | `iron-health` | Liveness, readiness, named checks and a JSON report | `cargo test -p iron-health` | done (core) |
| W1-SOFT | `iron-soft-delete` | Deleted-at contract, active/deleted scopes and restore | `cargo test -p iron-soft-delete` | done (core) |
| W1-GUARD | `iron-guard` | Token-bucket rate limits and idempotency records | `cargo test -p iron-guard` | done (core) |

These are neutral cores. The Iron, Axum and Laravel adapters are later cards.
The six cards own separate crate directories and do not share files.

### Wave 1 evidence

- 77 unit tests and 83 doc tests passed across the six crates; one doc example
  is ignored by design (it shows a host-shaped call).
- The full workspace gate passed **2,768 tests, 45 ignored, exit 0**.

### What Wave 1 does not do

- `iron-slug` keeps history in memory; a database adapter and uniqueness
  constraint are still needed.
- `iron-money` has no exchange rates, locale rules or tax policy.
- `iron-state` has no persistence, clock or remote guards.
- `iron-health` checks are synchronous; a host must add timeouts.
- `iron-soft-delete` has no cascade rules and no query-builder integration.
- `iron-guard` has no request-size, login-abuse or distributed-store layer.

These are deliberate limits, not hidden promises.
- `iron-slug` integration found and fixed a redundant-alias cycle bug; the new
  test covers `a -> b -> c` shortened to `a -> c`.
- No host adapter exists yet. These cards do not satisfy the `I`, `A` or `L`
  target by themselves; they are the `R` contract the adapters will call.

## Months 0-3 — small, high-value batteries

| Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|
| FriendlyId-shaped slugs, history and redirects | R, I, L, All | S | P0 | core done, hosts todo |
| PaperTrail/Audited-shaped audit events, actor, request id, diff, restore | R, I, L, All | M | P0 | todo |
| Discard/Paranoia-shaped soft delete | R, I, L, All | S | P0 | core done, hosts todo |
| OpenFeature-shaped flags with percentage and kill switch | R, A, I, L | M | P0 | todo |
| Row or schema tenancy with job and mail propagation | R, A, I, L | M | P0 | todo |
| Health, readiness and dependency checks | R, A, I, L | S | P1 | core done, hosts todo |
| Maintenance mode, allowlist and `Retry-After` | R, A, I | S | P1 | todo |
| Rate limits, idempotency keys and abuse controls | R, A, I, L | S-M | P0 | core done, adapter todo |
| N+1 query detector with SQL and call site | R, I, A | S | P1 | todo |
| Conformance kit: one suite for every host | All | M | P0 | todo |
| Structured request log | R, I | S | P2 | todo |
| Money, integer minor units and allocation | R, I, L, All | S | P1 | core done, hosts todo |
| State machines for orders, tickets and onboarding | R, I, L | S | P1 | core done, hosts todo |
| Tags, reactions, follows and ordered trees | R, I | S each | P1 | todo |
| Counter cache with atomic updates and backfill | R, I | S | P1 | todo |
| Safe migration checks | R, I, L | M | P1 | todo |

## Months 3-6 — integration and operations

| Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|
| Outbound webhooks: HMAC, retries, ordering, delivery log, replay | R, A, I, L | M | P0 | todo |
| Inbound email: provider webhook to one message model | R, A, I, L | M | P1 | todo |
| Media variants, crop, resize, signed URLs and direct upload | R, A, I, L | M | P1 | todo |
| HTML-to-PDF with headers, footers, page numbers and fonts | R, A, I, L | M | P1 | todo |
| Database/Redis job adapters, retries, locks and cron | R, I, L | M | P0 | todo |
| Scheduler with time zones, unique jobs and missed-run policy | R, I, L | S | P1 | todo |
| Jobs dashboard for queues, failures, latency and pause | I, L | M | P1 | todo |
| Search contract and adapters for Meilisearch, Typesense, Elasticsearch, OpenSearch and PostgreSQL | R, I, L | M-L | P1 | todo |
| Rich text, safe HTML, attachments and preview | I | M | P1 | todo |
| Turbo-shaped forms, streams and frames | R, I | M | P1 | todo |
| Axum layers: request id, security headers, CSRF, sessions and signed URLs | A | S-M | P0 | todo |
| Axum layers: API keys, OAuth/OIDC client, passkeys and TOTP | A | M | P1 | todo |
| Laravel queue worker and Pusher-compatible WebSocket server | L | M | P1 | todo |
| Laravel PDF/media sidecar and search driver | L | M | P1 | todo |

## Months 6-9 — identity, collaboration and content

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

## Months 9-12 — only with demand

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

## Named ports not in the monthly rows

These are still goals. Some are small and some are dangerous to rush.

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

A monthly row is a goal, not a dispatchable card. Before fan-out, cut it into
a card with `Owns`, `Reads`, a dependency, a narrow acceptance command and a
`Do not touch` list. A row with only a name is not ready.

## First 20 ports

| # | Goal | Targets | Effort | Priority | Status |
|---|---|---|---|---|---|
| 1 | Slug | R, I, L, All | S | P0 | core done |
| 2 | Audit | R, I, L, All | M | P0 | todo |
| 3 | Flags | R, A, I, L | M | P0 | todo |
| 4 | Webhooks | R, A, I, L | M | P0 | todo |
| 5 | Jobs adapters and scheduler | R, I, L | M | P0 | todo |
| 6 | Inbound email | R, A, I | M | P1 | todo |
| 7 | Media | R, A, I, L | M | P1 | todo |
| 8 | Tenant | R, A, I, L | M | P0 | todo |
| 9 | Soft delete | R, I, L | S | P0 | core done |
| 10 | N+1 detector | R, I, A | S | P1 | todo |
| 11 | Safe migrations | R, I, L | M | P1 | todo |
| 12 | Money | R, I, L, All | S | P1 | core done |
| 13 | State | R, I, L | S | P1 | core done |
| 14 | Query and sort | R, I, A | M | P1 | todo |
| 15 | Guard: limits and idempotency | R, A, I, L | S-M | P0 | core done |
| 16 | Turbo | R, I | M | P1 | todo |
| 17 | Identity | R, A, I, L | L-XL | P1 | todo |
| 18 | Analytics | R, A, I, L | L | P2 | todo |
| 19 | PDF | R, A, I, L | M | P1 | todo |
| 20 | AI | R, A, I, L | L | P2 | todo |

## Axum gaps

Add first-party layers over existing crates. Do not port primitives.

- P0: rate limit, idempotency, request id, security headers, CSRF and tenant
  extractor.
- P1: sessions, signed URLs, maintenance, health, API keys, OAuth/OIDC,
  passkeys, TOTP, audit, flags, webhook receiver, OpenAPI, WebSocket, SSE,
  uploads, image proxy, PDF render, errors, metrics and N+1.
- P2: JSON Schema, GraphQL (`async-graphql`), gRPC (`tonic`), mail preview.
- Do not port Apollo, Socket.IO or a browser into the API process.

## Laravel bridges

Laravel already has auth, policies, queues, Horizon, Scout, Pennant, Nova,
Filament, Reverb, Socialite and Cashier. Build only the gaps:

- P0: outbound webhooks.
- P1: durable workflows, Rust queue worker, Pusher-compatible WebSocket
  server, identity adapter, PDF/media sidecar.
- P2: search driver, Pennant/OpenFeature driver, audit service, analytics
  pipeline, AI/RAG SDK, usage billing, inbound parser, virus scan.
- P3: status page.
- Do not rebuild Pundit, Kaminari, PaperTrail, FriendlyId, AASM, Ransack,
  ActiveAdmin, ActionText, Turbo or ViewComponent for Laravel.

## Shared services

Build once, expose in every host:

- Identity: OIDC, SCIM, relationship access, API keys, audit schema and
  passkey/TOTP policy.
- Jobs: queue protocol, cron, webhooks, inbound email, durable workflows and
  event bus.
- Data: search, cache, media, document conversion, analytics and flags.
- Commerce: billing, payments, tax, error tracking, status, import and export.

Each service needs one data model, one test suite and adapters. A service with
no conformance test is not shared; it is a second product.

## Reference apps, not clones

Build a narrow app that proves the batteries. Do not clone a mature product.

| App | Target | Effort | Priority |
|---|---|---|---|
| CMS | I, L | M | P2 |
| Community | I, L | L | P2 |
| Helpdesk | I, L | L | P2 |
| CRM | I, L | L | P2 |
| Project management | I, L | L | P2 |
| Shop | I, L | XL | P2 |
| Invoice and ledger | I, L | L | P2 |
| Status page | I, L | M | P2 |
| Forms | I, L | M | P2 |
| Booking | I, L | L | P2 |
| LMS and wiki | I, L | L-XL | P2 |
| Chat and drive | I, L | XL | P2 |
| Flow and BaaS | I, L | XL | P2 |
| AI app builder | I, L | XL | P2 |

## Do not port

- Full GitLab, GitHub, WordPress, Drupal, Magento, Odoo, ERPNext, Moodle or
  Canvas.
- Slack, Discord, Notion, Google Docs, Figma or Photoshop.
- Kubernetes, Kafka, Redis, PostgreSQL, Nginx or Envoy. Use them.
- Stripe, Twilio, SendGrid, Algolia, Auth0 or Vercel. Write an adapter.
- Laravel equivalents: Cashier, Scout, Horizon, Pennant, Sanctum, Passport,
  Fortify, Socialite, Nova/Filament, Livewire, Inertia, Pest, Pint, Sail,
  Octane.
- Rust equivalents: Meilisearch, Qdrant, Tantivy, Temporal SDKs, tower,
  async-graphql, tonic. Integrate them.
- AGPL/GPL/BSL code copied without a license review. Write a clean-room spec
  or integrate the service.
- Anything without a shared test suite. If the same behavior cannot pass on
  Rust, Axum, Iron and Laravel, do not call it `All`.

## Next wave

The next six cards are audit, flags, tenant, webhooks, media and job adapters.
They need a database, an object store or a network service. Start them only
when the conformance kit and one real fixture exist. Do not mark them done
because a crate compiles.
