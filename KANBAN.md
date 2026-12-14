# The iron board

**Snapshot:** 2026-12-14. `origin/main` is `9327bee` ("Check the full UP archive
against its source", 2026-12-13). The clone used for this board is
`work/batteries-doctrine`, cut from that commit. GitHub reports no newer commit
on `main`.

**What this file is.** The one board for the Tiny Iron program: the batteries
map in [`BATTERIES.md`](BATTERIES.md), the product doctrine in
[`SUBDOCTRINE.md`](SUBDOCTRINE.md), the shared proof contract in
[`CONFORMANCE.md`](CONFORMANCE.md), the generator design in
[`GENERATORS_AND_ASSOCIATIONS.md`](GENERATORS_AND_ASSOCIATIONS.md), the trace
contract in [`TRACE.md`](TRACE.md), and the scoped-auth design in
[`AUTH_SCOPES.md`](AUTH_SCOPES.md). It replaces the scattered card lists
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
| Hot reload | Generation swap, cdylib worker, SSE, style swap, scroll restore, 270 ms budget defined | `crates/hotreload*`; [`HOT_RELOAD.md`](HOT_RELOAD.md) |
| Generators | `new`, `generate model/controller/scaffold/admin/migration`, `dev`, `console`, `routes`, `db:*` | `crates/iron-cli/src/cli.rs` |
| Associations | `has_many`, `has_one`, `belongs_to`; call-site `has_many_through`, HABTM, preload variants | `crates/iron/src/orm/associations.rs` |
| Auth | Devise-shaped core: register, sign in, reset, confirm, lock, remember, TOTP, magic links, API tokens, passkey crate | `crates/iron-auth-*`; [`AUTH.md`](AUTH.md) |
| Batteries | audit, cache, cable, flags, guard, health, jobs, mail, media, money, pagination, policy, search, slug, soft-delete, state, storage, tenancy, throttle, webhooks, admin | `crates/iron-*` |
| Neutral cores | slug, money, state, health, soft-delete, guard — Wave 1 done | `LONGTERM_GOALS.md` |
| Evidence | 3,020 tests and doc examples, 45 ignored, last full gate 2026-12-13 | README; not re-run for this board |

**Two corrections to the handoff, checked in source:**

1. The derive understands **nine** callbacks, not eight. `after_find` is in the
   list (`crates/iron-derive/src/lib.rs`).
2. `iron::auth` is a module of `iron` behind the default `auth` feature, not a
   separate facade crate. The worker crates are `iron-auth-*`
   (`crates/iron/Cargo.toml`).

---

## Now — this pass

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

---

## Ready — after Now integrates

| ID | Card | Depends | Owns | Done when |
|---|---|---|---|---|
| I-10R | Split destroy into its own module | I-10 | `crates/iron-cli/src/destroy.rs`, `generators.rs` | No behavior change; the CLI tests pass |
| A11R | Make the through invariant a type | I-11 | `crates/iron-derive/src/lib.rs` | A `has_many_through` cannot be built without a join type |
| V-02 | Iron emits the trace | V-01 | `crates/iron/src/middleware/trace.rs`, `crates/iron/src/lib.rs` | Route, middleware, controller, queries, render, total in one trace |
| V-03 | Dev trace endpoint | V-02 | `crates/iron/src/dev/trace_endpoint.rs` | `GET /_iron/trace` returns the ring buffer; 404 outside dev |
| V-04 | Static viewer | V-01 | `crates/iron-trace/viewer/index.html` | One HTML file draws the timeline from JSON; no build step |
| V-05 | `iron trace` CLI | V-02 | `crates/iron-cli/src/trace.rs` | Prints the same trace as text; JSON with `--json` |
| H-01 | Reload poll 250 → 40 ms | — | `crates/iron-cli/src/dev.rs` | Save-to-detect p50 ≤ 40 ms on the reference app; old generation serves |
| B-01 | i18n contract and crate | — | `I18N.md`, `crates/iron-i18n/**` | Catalogs, interpolation, plural rules, fallback; `t()` uses it |
| I-03 | Scaffold conformance crate and fixture | C-04 | root `Cargo.toml` members, `crates/iron-conformance/**`, `examples/conformance/**` | Both packages are workspace members |
| I-12 | Conformance core | I-03 | `crates/iron-conformance/**` | A fake host passes; a wrong host fails exactly one case |
| I-13 | Fixture shell | I-03 | `examples/conformance/**` | Fixture builds, handshake works, one smoke test |
| I-21 | Iron host conformance | I-12, I-13 | `crates/iron-conformance` runner | Iron passes the shared core cases |
| I-22 | Fixture end to end | I-13, I-21 | `examples/conformance/**` | Create and read a row through the real pipeline |
| B-04 | Seeds | I-10 | `crates/iron-cli/src/{cli,generators,templates}.rs`, `src/db/seeds.rs` | `iron db:seed` loads idempotent seed data in a generated app |
| H-02 | Reload budget measurement | H-01 | `benchmarks/reload/**`, `PERFORMANCE_BUDGET.md` | 40 / 200 / 10 / 20 measured on `examples/reference` |
| PR-01 | Reference app | — | `examples/reference/**` | Four published numbers on one app |
| PR-02 | Blog proof app | B-01, B-04 | `examples/blog/**` | ORM, auth, mail, storage, i18n in one app |
| PR-03 | SaaS proof app | B-02, B-03 | `examples/saas/**` | Tenancy, policy, jobs, schedule and webhooks in one app |
| PR-04 | API proof app | B-03, V-05 | `examples/api/**` | Tokens, throttle, search, notifications and trace |

**Why this order.** I-20 reuses I-10's generator files, so it cannot share a
wave with it. V-02 needs V-01's format. B-01 is the first battery because auth
mail (AUTH-11) needs it. Seeds come before the blog proof app because a new app
must have data on day one.

---

## Next — the 1.0 batteries

| ID | Card | Depends | Owns | Done when |
|---|---|---|---|---|
| AUTH-10 | Auth view templates and `auth:views` | B-01 | `iron-auth-core/src/page.rs`, `iron-cli/src/auth_views.rs` | A generated view overrides the built-in page |
| AUTH-11 | Auth mail templates and i18n | B-01 | `iron-auth-core/src/mailer.rs`, `templates/auth/*`, locales | HTML and text parts, translated strings |
| AUTH-12 | Provider-neutral OAuth | AUTH-10 | `iron-auth-core/src/oauth.rs`, new `provider.rs` | Google, GitHub, Microsoft behind one seam |
| AUTH-13 | Passkey flows | AUTH-10 | passkey crate, new route module | Enroll, sign in, step up |
| AUTH-17 | Queued auth mail | AUTH-11, I-24 | `iron-auth-core` mail bridge, new job | Mail runs through `iron::jobs`, inline fallback |
| AUTH-01 | Multiple auth models and mounts | AUTH-10 | auth core, adapters, schema, CLI | User and Admin sign in and out independently |
| AUTH-02 | Per-model modules | AUTH-01 | auth config | Each scope selects its modules |
| AUTH-15 | Email rules | AUTH-01 | auth config | Format and presence rules are configurable |
| AUTH-18 | Account deletion | AUTH-01 | auth routes and pages | Password check and full revocation |
| AUTH-14 | Devise test port | AUTH-01..18 | conformance cases | Auth parity is counted, not claimed |
| B-02 | Scheduler | I-24 | `crates/iron-schedule/**` | Cron syntax, time zones, one leader, missed-run policy |
| B-03 | Notifications | B-01, I-24 | `crates/iron-notifications/**` | In-app, mail and realtime delivery |
| ST-01 | S3 storage adapter | I-13 | `iron-storage` S3 module | Upload, read, delete against one bucket |
| I-23 | Seeds in the fixture | B-04 | `examples/conformance/**` | The fixture seeds on reset |
| I-24 | Job adapters and scheduler hook | — | `iron-jobs` adapters | A job survives restart; a missed cron run is explicit |
| I-25 | S3 object storage | ST-01 | `iron-storage` | One real upload, read and delete |
| O-01 | ORM first slice | — | `iron/src/orm/**` | Associations, validations and callbacks are proven together |
| O-02 | Rails ORM test port | I-12 | `conformance/orm/**` | The ported cases pass on memory and SQLite |
| ORM-01 | Typed row path | O-02 | ORM | Under 10 allocations per row; within 2× typed SQL |
| ORM-03 | Connection pool | — | ORM | Exhaustion is explicit; one slow query does not block all |
| ORM-05 | Changed-column updates | O-01 | ORM | `update` beats the current 0.70× Rails result |
| H-03 | Error overlay beyond build errors | V-02 | dev overlay | Runtime error shows file and line; old generation serves |
| H-04 | `iron doctor` | — | CLI | Reports database, port, migration, reload and battery state |
| V-04T | Viewer tests | V-04 | viewer | One trace file renders; no network |

**Not in 1.0:** deploy, GraphQL, CMS, MySQL, read replicas, provider-neutral
OAuth beyond GitHub and Microsoft, passkey UI beyond sign-in and enrollment.

---

## Gated — the port program

These cards wait on the conformance kit (I-12), the fixture (I-13), the iron
host (I-21) and one real end-to-end fixture (I-22). The plan says so in
[`LONGTERM_GOALS.md`](LONGTERM_GOALS.md); without the kit a port is only a crate
that compiles.

### Ports

The six core crates exist with source and inline tests. Do **not** rebuild
them. The open work is the host adapter and the shared cases.

| ID | Card | Crate exists | Depends | Done when |
|---|---|---|---|---|
| P-01 | Audit host adapter | `iron-audit` ● | I-21, I-22 | Audit cases pass in the fixture |
| P-02 | Flags host adapter | `iron-flags` ● | I-21, I-22 | Flags cases pass; kill switch works |
| P-03 | Tenancy host adapter | `iron-tenancy` ● | I-21, I-22 | Tenant isolation cases pass |
| P-04 | Webhooks host adapter | `iron-webhooks` ● | I-21, I-22 | Signed delivery, retry and replay pass |
| P-05 | Media host adapter | `iron-media` ● | I-21, I-22 | Upload, variant and signed URL pass |
| P-06 | Jobs conformance | `iron-jobs` ● | I-21, I-22 | Job and scheduler cases pass |

### Go host

| ID | Card | Depends | Done when |
|---|---|---|---|
| GO-00 | Go conformance runner | I-12 | Loads the same case files; hash equals iron's |
| GO-01 | Go core | GO-00 | Router, controller, ORM basics pass core cases |
| GO-02 | One battery in Go | GO-01 | One battery passes the same cases |
| GO-03 | Trace events in Go | GO-01, V-01 | Event names and order match |
| GO-AUTH-01 | Scoped auth in Go | GO-02, AUTH-01 | User and Admin scopes pass |

**The Go rule.** One `Worker` interface, two backends: process and shared
library. The process backend wins a tie because unload is real. Home:
`Bindles/gohotreload`. A feature is doctrine only when iron and Go both pass.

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
media and job adapters. They are **gated**, not ready. The order is deliberate:
first the kit, then the fixture, then the ports.

---

## The wave plan

| Wave | Cards | Rule |
|---|---|---|
| W0 | C-00..C-07 | One actor. Contracts and docs only |
| W1 | I-10, I-11, V-01, D-01, D-02 | Five cards, no shared files. Integrate before W2 |
| W2 | I-20, G2-T, V-02, V-03, H-01 | I-20 reuses I-10's files, so it waits. Integrate |
| W2b | I-10R, A11R, I-03 | Cleanup and the conformance scaffold; no shared files |
| W3 | V-04, V-05, B-01, I-12, I-13, H-02 | Six cards. Integrate |
| W4 | I-21, I-22, B-04, PR-01, PR-02 | Six at most. Integrate |
| W5 | AUTH-10..17, B-02, B-03 | Only after B-01 and I-24 |
| W6 | P-01..P-06 | Only after I-21 and I-22 both pass |
| GO | GO-00..03, GO-AUTH-01 | After the iron host passes |
| AX | AX-01..05 | Separate repo and working tree |
| LV | LV-01..11 | Only after LV-00 proves a gap |

**One tree per repo.** Do not mix iron, Axum and Laravel in one wave. Two repos
means two sessions with two checkouts.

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
