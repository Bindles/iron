# CONFORMANCE.md

**Tiny Iron · one contract, every host**

Status: v1.0, 2026-12-14; auth conformance addendum and implementation note 2026-12-15.
Implementation status: I-02 shared schemas, fixture spec and ORM/HTTP cases,
I-03 scaffold, I-12 runner core (`crates/iron-conformance`), I-13 fixture shell,
I-21 iron host adapter (`IronHost` over `Host` and the `--host iron` CLI),
I-22 full fixture (`examples/conformance`), P-01 audit adapter/fixture spec v2
(`/audit` routes, `then.audit` and five shared audit cases), P-02 flags
adapter/fixture spec v3 (`/flags` routes, `then.flags` and five shared flags
cases), P-03 tenancy adapter/fixture spec v4 (`/tenants` and
`/tenancy/items` routes, the `tenancy` capability and five shared tenancy
cases), P-04 webhooks adapter/fixture spec v5 (`/webhooks/*` routes, the
`webhooks` capability and five shared webhook cases), P-05 media
adapter/fixture spec v6 (`/media/*` routes, the `media` capability and five
shared media cases), P-06 jobs adapter/fixture spec v7 (`/jobs/queue/*`
and `/scheduler/*` routes, the `jobs` capability and five shared jobs cases)
and P-07 storage adapter/fixture spec v8 (`/storage/*` routes, the `storage`
capability and three shared storage cases) are in the tree; the AUTH-14 Devise
test wave added 13 Devise-sourced shared auth cases and the Go fixture `mail`
capability; A2-04 added three shared trace cases, A2-10 added the storage cases,
A2-15 added the `devise_for :admins` admin-scope case, A2-11 added model
validation contexts, scoped uniqueness and after-commit/after-rollback shared
cases, and A2-12 added the shared route-check case under fixture spec v9; AUTH-14 positive unlock bumped the fixture to spec v10 with `auth.maximum_attempts` 2, the `auth.lockable.positive_unlock` case, and unlock clearing the account login throttle; AUTH-14 timeoutable adds a host clock seam (`Auth::with_clock`) to the Rust core and fixture and the `auth.timeoutable.session_timeout` shared case at fixture spec v10; AUTH-14 positive confirmation bumps the fixture to spec v11 with `auth.confirmable` (default `false`), the `POST /__conformance/auth/confirmable` control route (seeded users stay confirmed, reset restores off) and the `auth.confirmable.positive_confirmation` shared case;
GO-04..GO-06 added three more shared trace cases and the host HTTP semantics
case under fixture spec v9, and GO-07 added the rememberable rotation checks (with `HEAD /posts` named in the route table); all
pass on iron and Go; `http.host_semantics` now pins exact `Allow` order for
`/posts/:id`, the storage blob shared case pins `/storage/blobs/*` order and
bare-wildcard 404, and direct Go and Rust fixture tests pin the same ordering,
wildcard zero-segment 404, HEAD trace bytes, table jobs routes and Go route-table
coverage of `spec.json`. The shared rememberable case now checks session resume,
rotated remember-cookie issue, rotated-token resume and old-token refusal on
both hosts (GO-07). AUTH-14 stays partial (the real Rails/Devise suite). The O-02 first
Rails ORM wave added 14 Rails ActiveRecord 8.1.4.1-sourced or adapted ORM cases
(11 direct ports, 3 documented adaptations); the second wave added 31 direct
`iron::orm` Rails tests in `crates/iron/tests/rails_orm_port.rs` on memory and
SQLite, and `crates/iron/tests/orm_constraints.rs` adds 10 direct A2-11 tests on
both backends. O-02 stays partial (the wider Rails ORM suite and other gaps are
not ported, and the shared fixture model endpoint is still a SQLite shim
separate from `iron::orm`). The shared core cases pass end to end on iron: 99
passed, 0 failed, 0 skipped (38 ORM/HTTP plus 22 auth cases plus 5 audit cases
plus 5 flags cases plus 5 tenancy cases plus 5 webhooks cases plus 5 media cases
plus 3 storage cases plus 5 jobs cases plus 6 trace cases); `--level all` adds
the extended SQL case (100 passed, 0 failed, 0 skipped). The 22 auth cases include
the four ported vectors, two scoped auth cases (the legacy scope isolation vector
port and the Devise-style `devise_for :admins` case) and 16 Devise-sourced cases
for registerable, recoverable, confirmable, lockable, rememberable, trackable
and timeoutable (AUTH-14). The positive unlock case reaches the fixture `maximum_attempts` 2,
captures the unlock mail token, unlocks the account and signs in again; unlock
clears the account login throttle. The timeoutable case signs in, keeps the
session valid at 1,799 seconds on the fixture test clock, then advances 1
second and checks the session endpoint returns `user: null` at exactly 1,800
seconds; the Rust core and
fixture use `Auth::with_clock` for host time, and Go uses `Config.Now`. The
positive confirmation case turns confirmation on for the user and admin scopes,
registers a new account, captures the confirmation mail token, proves
unconfirmed sign-in is refused with the confirmation message, visits the
confirmation link and signs in with the new account; reset restores confirmation
off and seeded users stay confirmed. The 37 ORM cases include 14 Rails-sourced or adapted cases (O-02),
two A2-11 context/callback cases and the extended SQL case; the separate
`http.route_check` case covers static route matching and `http.host_semantics`
covers shared router, HEAD, 404/405 with exact `Allow` order for `/posts` and
`/posts/:id`, JSON content type and request-id echo on both hosts; the storage
blob shared case pins `/storage/blobs/*` `Allow` order and bare-wildcard 404. The Go runner (`go/conformance`) and Go fixture
(`go/conformance/fixture`) use the reusable `go/host` HTTP and trace layer and
run the same case files under fixture spec v11 with the `mail` and `storage`
capabilities; both hosts pass all 100 shared cases (99/99 core and 100/100 with
`--level all`); the shared `cases_hash` is
`6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`
and matches iron's.
Grounded in `origin/main` `9327bee`; auth checks reconciled against
`Bindles/iron` `579de68` and canonical `Bindles/ironauth` `00e0ee1`.

This file defines how a feature is proved. A feature is not done because it
works on one host. It is done when the shared cases pass on every host that
claims it.

The board entry is [`KANBAN.md`](KANBAN.md). The trace assertions use the
format in [`TRACE.md`](TRACE.md). The battery contract is in
[`BATTERIES.md`](BATTERIES.md). The auth envelope contract is in
[`auth-v2-session-envelope.md`](auth-v2-session-envelope.md); the Go auth parity
plan is [`GO-PARITY.md`](GO-PARITY.md).

---

## 0. The one rule

**A feature exists in the doctrine only when two hosts pass the same case
files.**

Iron is the reference host. Go is the second host. A case is written once, in
JSON. Every host runs it unchanged. If a host cannot pass it, the feature is
marked partial. The case is not weakened.

This is the same rule as the Rails ORM proof: a port is done when the shared
test passes, not when the crate compiles. It is the rule that stops
"supported" from meaning "we wrote a README".

## 1. Vocabulary

| Word | Meaning |
|---|---|
| Case | One JSON file with one or more steps and expected results. |
| Suite | A group of cases for one feature, such as `orm.associations.has_many_through`. |
| Runner | The program that loads cases, drives a host, and writes a report. |
| Host | A framework implementation, such as iron (Rust) or the Go host. |
| Fixture | The small app a host exposes to the runner. |
| Claim | A host saying "this feature passes". A claim needs a report. |
| Reference host | Iron. It must pass first. |

## 2. What exists today

The handoff said `conformance/orm/iron.json` is a host-specific case file to
convert. That is **not correct**. It is a benchmark result. The current tree
has three different things under `conformance/`, and they must not be mixed.

### 2.1 Existing files

| Path | What it is | Status |
|---|---|---|
| `conformance/README.md` | The current auth contract suite, its cases and how to run it | exists |
| `conformance/vectors.json` | Five auth HTTP cases, shared by Rust and Go: four core cases ported to `conformance/cases/auth`, plus `scopes-sign-in-and-logout-isolation` (`auth.scopes`). The canonical `Bindles/ironauth` repo holds the canonical copy; this is the vendored copy; both copies are identical on PR #1's `feat/scopes` branch (`63afe8a`), while canonical `main` `d58f4f5` still has only the four legacy cases. Rust passes all five; the in-repo Go port passes four (all but the token-lifecycle case, which it skips), including `auth.scopes`; canonical `ironauth` main stays `go: absent` for `auth.scopes`, while PR #1 (`feat/scopes` at `63afe8a`, open, unmerged) carries the matching vector, passes the drift test locally and in CI, and passes `go test ./conformance` (§2.3) | exists |
| `conformance/routes.json` | 17 public auth routes both ports mount, with the statuses each may answer | exists |
| `conformance/orm/iron.json` | Measured iron ORM benchmark result | exists, **not a case file** |
| `conformance/orm/rails.json` | Measured ActiveRecord benchmark result | exists, **not a case file** |
| `conformance/orm/scorecard.json` | The weighted ORM feature and speed matrix | exists, **not a case file** |
| `conformance/orm/rails_bench.rb` | The Rails benchmark harness | exists |
| `conformance/orm/README.md` | The ORM scorecard explanation | exists |
| `crates/iron-auth-core/tests/conformance.rs` | The Rust runner for `vectors.json` | exists |
| `crates/iron-auth-core/tests/routes.rs` | The Rust runner for `routes.json` | exists |
| `go/conformance/conformance_test.go` | The legacy Go v0.1 runner for the vendored `vectors.json`; the canonical runner is `Bindles/ironauth/conformance` | exists, legacy |
| `go/auth/` | Legacy Go v0.1 auth copy; the canonical Go port is `Bindles/ironauth` (see GSC-29) | exists, legacy |
| `go/conformance/` (except the legacy test), `go/conformance/fixture/`, `go/cmd/conformance/`, `go/cmd/conformance-fixture/` | Go runner and Go fixture over the shared cases (GO-00, GO-01); fixture spec v11, ORM/HTTP model with validation contexts, scoped uniqueness and transaction callbacks, `/posts`, `/files`, `/webhooks/test`, `/webhooks/*`, `/media/*`, `/storage/*`, `/jobs/queue/*` and `/scheduler/*` adapter routes, `/__conformance/route-check`, test clock, `go/auth` router and `/auth/api-tokens` backed by `api_tokens` with bearer `/auth/session`, in-memory audit, flags, tenancy, webhooks, media and jobs adapters plus the local disk storage adapter, mailbox table capture with `mail` capability and `/__conformance/mail` routes, a schema-1 trace ring with `trace` capability, and auth users synced with the `users` table | exists, scope limited |

The ORM files are a scorecard, not a test suite. They answer "how close is the
ORM to ActiveRecord on this machine", with an ops/seconds measurement. They
stay where they are. Do not convert them, do not delete them, and do not put
them under `cases/`.

### 2.2 Shared kit files

The schemas, fixture spec, cases and report directory below landed as I-02 on
2026-12-15. The two crates marked "exists" below landed as I-03/I-12/I-13;
I-21 added the iron host adapter and I-22 replaced the handshake shell with the
full fixture spec v1 app; P-01 added the audit adapter and bumped the fixture to
spec v2; P-02 added the flags adapter and bumped the fixture to spec v3; P-03
added the tenancy adapter and bumped the fixture to spec v4; P-04 added the
webhooks adapter and bumped the fixture to spec v5; P-05 added the media
adapter and bumped the fixture to spec v6; P-06 added the jobs adapter and
bumped the fixture to spec v7; P-07 added the local disk storage adapter and
bumped the fixture to spec v8; A2-11 added context-gated rules, scoped
uniqueness and the transaction callback op, and A2-12 added
`/__conformance/route-check`, bumping the fixture to spec v9.

| Path | What it is | Card |
|---|---|---|
| `conformance/schema/case.schema.json` | JSON Schema for one case | I-02 — exists |
| `conformance/schema/report.schema.json` | JSON Schema for one report | I-02 — exists |
| `conformance/cases/` | The shared cases, by feature (36 ORM core cases including 14 Rails-sourced or adapted cases and two A2-11 context/callback cases plus one extended SQL case, 22 auth cases (four ported vectors, the scoped auth case, the `devise_for :admins` admin-scope case and 16 Devise-sourced cases), six trace cases, the `http.route_check` case, five audit cases, five flags cases, five tenancy cases, five webhooks cases, five media cases, three storage cases and five jobs cases) | I-02, P-01, P-02, P-03, P-04, P-05, P-06, P-07, A2-04, A2-10, A2-11, A2-12, AUTH-14, O-02, GO-AUTH-01 — exists |
| `conformance/fixture/spec.json` | The fixture contract, fixture spec v11 | I-02, P-01, P-02, P-03, P-04, P-05, P-06, P-07, A2-11, A2-12, AUTH-14 — exists |
| `conformance/reports/` | The last report per host (CI writes reports later) | I-02 — exists (`.gitkeep`) |
| `crates/iron-conformance/` | The Rust runner and case loader | I-03, I-12, I-21 — exists (runner core and iron host adapter) |
| `examples/conformance/` | The fixture app, package `conformance-fixture` | I-03, I-13, I-22, P-01, P-02, P-03, P-04, P-05, P-06, P-07, A2-11, A2-12, AUTH-14 — exists (full fixture spec v11) |
| `go/conformance/`, `go/cmd/conformance/` | The Go runner and Go host adapter | GO-00 — exists (shared cases; hash matches iron) |
| `go/conformance/fixture/`, `go/cmd/conformance-fixture/` | The Go fixture app | GO-01 — exists (spec v11, capabilities `http`, `model`, `clock`, `mail`, `jobs`, `trace`, `audit`, `flags`, `tenancy`, `webhooks`, `media`, `storage`; auth, ORM, audit, flags, tenancy, webhooks, media, storage and jobs scope) |

**Migration rule.** Port each feature into the new envelope one feature at a
time. The shared kit now covers all 22 auth cases (four core vectors, the
scoped auth case, the `devise_for :admins` admin-scope case and 16
Devise-sourced cases); `vectors.json` stays for
its drift test until a cleanup card removes the legacy runners and the vendored
copy. Do not delete an old file before its replacement passes. `routes.json`
stays until a route-table case file replaces it.

### 2.3 Auth conformance now (chat recovery, 2026-12-15)

AUTH-01 and Go auth parity do not wait for the wider conformance kit (I-02,
I-03, I-12, I-13, I-21, I-22). Extend the existing `conformance/vectors.json`
auth kit now, alongside the migration above.

- **Two identical copies.** Add `auth.scopes` vectors to **both** copies of
  `conformance/vectors.json`: the canonical copy in `Bindles/ironauth` and the
  vendored copy in `Bindles/iron`. The drift test
  (`Bindles/ironauth/conformance/sync_test.go`) compares them. This is the same
  shared-vector edit as board card `CONFORMANCE-AUTH` and `GSC-02`; one owner
  updates both copies.
- **Vectors first, red in both ports.** Write the vectors first and make them
  fail in both Rust and Go before implementation. Do not weaken a case to make
  it pass. The `auth.scopes` case is in both copies; Rust AUTH-01 and
  the in-repo `go/` port pass it (GO-AUTH-01, 2026-12-18), and canonical PR #1
  (`feat/scopes` at `63afe8a`, open, unmerged) passes the drift test and shared
  scope case locally and in CI. Canonical `main` stays red until the PR merges
  and tags (GSC-20/GSC-30).
- **HTTP-only.** Auth cases are HTTP-only. Rust and Go may use different
  storage shapes and still pass the same case files.
- **Two hosts or it is a parity gap.** A feature is supported only when both
  ports pass the same case files. A case that only one port runs is a parity
  gap, not a feature. Until both pass, the feature table says
  `iron: pass, go: absent`.
- **Scope-wipe risk in Go.** Canonical `Bindles/ironauth` main `SignOut`
  destroys the whole session and revokes the account's remember tokens. Under
  `auth.v2` that is a scope-wipe risk (GSC-08; tests T3 and T7). The in-repo
  `go/` v0.1 copy had the same destructive sign-out; it was fixed on 2026-12-18
  under GO-AUTH-01 and `SignOut` now removes only the acting scope's entry,
  pending challenge and remember tokens. Canonical PR #1 (`feat/scopes` at
  `63afe8a`, open, unmerged) brings the same fix to the branch; GSC-29 still
  decides the legacy in-repo copy.
- **Test IDs.** Unit cases **U1–U17** and shared integration cases **T1–T10**
  are defined in [`auth-v2-session-envelope.md`](auth-v2-session-envelope.md)
  §10. T1, T3 and T7 prove two scopes survive sign-in and sign-out of the other
  scope; T4 proves a version bump or timeout clears only one scope.
- **Go card plan.** GSC-00..GSC-30 in [`GO-PARITY.md`](GO-PARITY.md), under the
  board gate `GO-AUTH-01`.
- **Defaults checked on 2026-12-15.** Against Rust
  `crates/iron-auth-core/src/config.rs` and canonical `Bindles/ironauth` main
  `00e0ee1` `auth/types.go`, every checked default aligns except canonical Go
  `MinPasswordLength` 12 vs Rust 15 (max 128 matches). Timeout (30 min),
  remember (30 days), max attempts (5), login throttle and TOTP defaults already
  align. The legacy in-repo `go/` v0.1 copy already defaults to 15, but predates
  TOTP and API-token parity; it is not the parity target (GSC-29). Canonical PR
  #1 raises the default minimum to 15 on its branch, pending merge; full table:
  [`GO-PARITY.md`](GO-PARITY.md).

## 3. Layout

```text
conformance/
  README.md                 existing auth suite notes
  vectors.json              existing auth cases (legacy)
  routes.json               existing auth route table (legacy)
  orm/                      existing benchmark scorecard; do not touch
  schema/
    case.schema.json        exists (I-02)
    report.schema.json      exists (I-02)
  cases/
    orm/                    exists (I-02: 20 core cases + 1 extended SQL case; O-02 adds 14 Rails-sourced cases and A2-11 adds 2 context/callback cases, making 36 core + 1 extended)
    auth/                   exists (19 shared auth cases including A2-15)
    http/                   exists (1 A2-12 route-check case)
    audit/                  exists (5 P-01 audit host adapter cases)
    flags/                  exists (5 P-02 flags host adapter cases)
    tenancy/                exists (5 P-03 tenancy host adapter cases)
    webhooks/               exists (5 P-04 webhooks host adapter cases)
    media/                  exists (5 P-05 media host adapter cases)
    jobs/                   exists (5 P-06 jobs host adapter cases)
    mail/                   planned
    storage/                exists (3 A2-10 storage adapter cases)
    trace/                  exists (3 A2-04 trace cases)
  fixture/
    spec.json               exists (I-02, P-01, P-02, P-03, P-04, P-05, P-06, P-07, A2-11, A2-12, AUTH-14, fixture spec v11)
  reports/
    .gitkeep                exists (I-02)
    iron.json               planned (CI)
    go.json                 planned (CI)
```

`cases/` holds only shared cases. A host-specific case goes in
`cases/<host>/` and never counts for a claim.

`fixture/spec.json` is the fixture contract: tables, columns, seed rows, routes
and determinism rules. It is one file, owned by the integrator, not by a host.

`reports/` holds the last report per host. CI writes them. Do not edit them by
hand.

## 4. The case format

### 4.1 Envelope

| Field | Type | Required | Meaning |
|---|---|---|---|
| `schema` | integer | yes | Case format version. Start at `1`. |
| `id` | string | yes | Stable and unique. `feature.case_name`. |
| `feature` | string | yes | The claim this case belongs to. |
| `level` | string | yes | `core`, `extended` or `quarantine`. |
| `source` | string | no | The Rails, Devise or other test this case came from. |
| `notes` | string | no | Why the case exists, or a known limit. |
| `tags` | array | no | `slow`, `postgres`, `clock`, and so on. |
| `fixture` | string | no | Named setup. Default `default`. |
| `clock` | object | no | Test clock start, ISO 8601 UTC. |
| `given` | object | no | Rows applied before the steps. |
| `steps` | array | yes | One or more steps. |

A case fails validation if it has an unknown top-level field. Extensions use
the `x-` prefix. A reader ignores `x-` fields it does not know.

### 4.2 A step

Each step has `when`, `then`, and optional `capture` and `advance`.

```json
{
  "schema": 1,
  "id": "orm.associations.has_many_through.returns_children",
  "feature": "orm.associations.has_many_through",
  "level": "core",
  "source": "rails:activerecord/test/cases/associations/has_many_through_associations_test.rb",
  "steps": [
    {
      "when": {
        "kind": "model",
        "op": "association",
        "model": "Author",
        "id": 1,
        "name": "genres"
      },
      "then": { "rows": [{ "id": 100, "name": "Tech" }] }
    }
  ]
}
```

### 4.3 `when`: two kinds

The two kinds are deliberately small. A case that needs a third kind is
usually testing one implementation, not a contract.

#### `http`

Drives a route in the fixture.

| Field | Meaning |
|---|---|
| `method` | `GET`, `POST`, and so on. |
| `path` | Path with placeholders allowed, such as `/posts/${post_id}`. |
| `headers` | Object. Header names are case-insensitive. |
| `form` | Form fields, encoded by the runner. |
| `json` | JSON body. |
| `body` | Raw body, base64 when binary. |
| `cookies` | Cookie jar name. The default jar is shared across steps. |

#### `model`

Drives the ORM through the fixture's model endpoint. The vocabulary is small on
purpose.

| `op` | Fields | Returns |
|---|---|---|
| `find` | `model`, `id` | One row or null. |
| `all` | `model`, `where`, `order`, `limit`, `offset` | Rows. |
| `count` | `model`, `where` | A number. |
| `association` | `model`, `id`, `name`, `where`, `order` | Rows. |
| `save` | `model`, `attributes` | Row and errors. |
| `update` | `model`, `id`, `attributes` | Row and errors. |
| `destroy` | `model`, `id` | A count. |
| `sql` | `statement`, `binds` | Rows. Only for extended cases. |

Fixture spec v11 adds `auth.confirmable` (default `false`) and the
`POST /__conformance/auth/confirmable` control route, which switches
confirmation on or off for the user and admin auth scopes, keeps seeded users
confirmed and restores off on reset. Fixture spec v10 added `auth.maximum_attempts` 2, which makes lockout reachable
under the fixture throttle of 2 attempts. Fixture spec v9 added optional
`context` to `save`/`update` and a `transaction` op at
`POST /__conformance/model` (see the fixture spec `model_endpoint`). The
schema-1 `model` step vocabulary stays unchanged; the shared A2-11 cases drive
these fields through `kind: "http"` steps to `/__conformance/model`.

`where` is a small tree:

```json
{ "field": "value" }
{ "and": [ ... ] }
{ "or": [ ... ] }
{ "not": { ... } }
```

Values compare with equality. No SQL in shared cases. A `sql` step is allowed
only at `extended` level and carries a note saying why the contract cannot
express the operation.

### 4.4 `given`

Setup uses records, keyed by table. Every row has a fixed id. The fixture
applies the rows in key order, then resets any auto-increment.

```json
"given": {
  "records": {
    "authors": [{ "id": 1, "name": "Ada" }],
    "books": [{ "id": 10, "title": "Notes", "author_id": 1 }],
    "genres": [{ "id": 100, "name": "Tech" }],
    "book_genres": [{ "book_id": 10, "genre_id": 100 }]
  }
}
```

The default fixture seed is always applied first. `given.records` adds to it.
`given.replace` clears a table first; it is an array of table names, or an
object keyed by table name whose rows are inserted after the table is cleared.

### 4.5 `then`

| Field | Meaning |
|---|---|
| `status` | Exact HTTP status. |
| `headers` | Subset match. Values are exact strings. |
| `body.json` | Subset match. Missing keys in the actual value are allowed. |
| `body.text` | Exact text. |
| `body.contains` | Substring match. |
| `body.html` | Substring match, after normalising whitespace. |
| `body.not_contains` | Array of substrings that must be absent from the body text. |
| `rows` | Expected rows. |
| `row` | Expected single row or null. |
| `count` | Exact number. |
| `errors` | Expected validation errors by field. |
| `mail` | Expected mailbox state. |
| `jobs` | Expected enqueued and performed jobs. |
| `trace` | Expected trace events. |
| `audit` | Expected audit store events. |
| `flags` | Expected flag store definitions. |
| `cookies` | Expected cookie names and attributes. |

`rows` compares in order when the step has `order`. Otherwise it compares as a
set. State which one in the case notes if it is not obvious.

### 4.6 Capture and placeholders

A step can capture a value for a later step.

```json
"capture": {
  "token": { "from": "mail.0.body", "match": "token=([A-Za-z0-9_-]+)" }
}
```

Then `${token}` is replaced in later paths, bodies, headers and form fields.
Capture is limited to one match. No capture across cases. A `from` path that
starts with `body.json` reads the parsed JSON body for every allowed host
result shape: raw string, `body.text` or `body.json`.

The `match` is a regular expression used only by the runner, not by `then`. It
must have exactly one group and must match once. A capture that matches zero or
more than one value fails the step.

### 4.7 Clock

The fixture uses a test clock. Every case starts at `2026-01-01T00:00:00Z`
unless it sets `clock.at`. A step can add `"advance": 900` seconds. Expiry
cases use this. No case depends on the real clock.

### 4.8 Matchers

Use only these three. Anything else is an exact value.

| Matcher | Meaning |
|---|---|
| `"$any"` | Any non-null value. |
| `"$not_null"` | Any non-null value, stated for clarity. |
| `"$contains:text"` | A string that contains `text`. |

Do not add a regex matcher to shared cases. If a value is hard to state, the
case is too coupled to one implementation.

### 4.9 Levels

| Level | Meaning |
|---|---|
| `core` | Required for a claim. 100% must pass. |
| `extended` | Nice to have. A failure does not block a claim, but it is reported. |
| `quarantine` | A known failure. Needs an issue link and an expiry date. Blocks the claim while it exists. |

A skip is not a pass. A core case that is skipped blocks the claim.

## 5. The runner contract

### 5.1 Command

```text
conformance run \
  --host <name> \
  --cases <directory> \
  --fixture <url or command> \
  --report <path> \
  [--filter <prefix>] \
  [--level core|all] \
  [--fail-on-skip]
```

One runner per implementation, one shared case format. The Rust runner is
`iron-conformance` (exists; runner core I-12, iron host adapter I-21). The Go
runner lives in `go/conformance` in this repository (GO-00). Both
produce the same report shape.

### 5.2 Lifecycle

1. Load every case. Validate it against the schema. Reject unknown fields.
2. Connect to the fixture. Read the handshake: fixture spec version, host name,
   host version, protocol version, capabilities. `GET /__conformance/ready`
   returns these JSON keys: `fixture_spec` (integer), `host` (string),
   `host_version` (string), `protocol_version` (integer), `capabilities`
   (array of strings) and `seed` (the fixed seed). Extra keys are allowed.
3. Refuse to run if the spec version differs. This is a setup error, not a test
   failure.
4. For each case: reset the fixture, set the clock, apply the seed, run the
   steps.
5. Stop at the first failed step. Record the step number.
6. Write the report. Exit.

### 5.3 Isolation

- Reset before every case. No case sees another case's rows.
- One fixture process per run, unless the fixture supports named spaces.
- Parallel cases are off by default. They need a fixture that namespaces state.
- No network. The fixture binds loopback only.
- No real mail, no real storage, no real payments.

### 5.4 Time and retries

- 10 s per step, 60 s per case. Both can be raised by a flag.
- No retries. A flaky case is a failed case.
- A timeout is a failure with its own status.

### 5.5 Report

```json
{
  "schema": 1,
  "host": "iron",
  "host_version": "0.1.0",
  "fixture_spec": 11,
  "runner": "iron-conformance 0.1.0",
  "started": "2026-12-14T10:00:00Z",
  "cases_hash": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "summary": { "total": 120, "pass": 119, "fail": 0, "skip": 1 },
  "cases": [
    {
      "id": "orm.associations.has_many_through.returns_children",
      "status": "pass",
      "duration_ms": 12,
      "step": 1
    }
  ]
}
```

Fields are stable. Add new fields, never rename one. A failure entry carries
`expected`, `actual` and `message`.

`conformance/schema/report.schema.json` defines the report shape. The runner
adds `cases_hash` (the SHA-256 of the canonical JSON of all loaded cases,
sorted by case id); the schema requires it and allows additive fields.

### 5.6 Exit codes

| Code | Meaning |
|---|---|
| 0 | Every core case passed. |
| 1 | At least one core case failed. |
| 2 | Setup error: bad case, bad fixture, version mismatch. |
| 3 | A skip without approval. |

CI treats `2` and `3` as failures.

## 6. The fixture app

One small app, `examples/conformance` (full fixture, I-22), package
`conformance-fixture`. It is hand-written once. It is not generated, and it is
not a template.

### 6.1 The spec

`conformance/fixture/spec.json` (exists, fixture spec v11) defines:

- the tables and columns, with types that work on SQLite and Postgres;
- the keys and indexes;
- the default seed rows, with fixed ids;
- the routes the cases may call;
- the test-only routes, including `/__conformance/model` and `/__conformance/route-check`;
- the validation rules (optional `scope` for scoped uniqueness and `on` for context selection);
- the deterministic rules.

Every host implements this spec. The spec version is an integer. A change to a
table, a route or a default seed is a version bump.

### 6.2 Tables

Start small. These tables cover the first three suites.

| Table | Purpose |
|---|---|
| `users` | auth, associations |
| `posts` | ORM, tenancy |
| `comments` | nested associations |
| `tags` | through association |
| `post_tags` | join table |
| `api_tokens` | bearer auth |
| `jobs` | queue assertions |
| `mails` | mailbox assertions |

Add a table only when a case needs it.

### 6.3 Seed

Three users, three posts, two comments, two tags, two join rows, one API token.

Fixed ids: users `1–3`, posts `10–12`, comments `100–101`, tags `200–201`.

Fixed timestamps, from the test clock.

Passwords use the same hash cost as production. Do not lower it. Auth cases
must exercise the real path.

### 6.4 Routes

Feature routes:

- `/auth/*` — the full auth router.
- `/posts`, `/posts/:id` — ORM reads and writes.
- `/files` — storage upload and download.
- `/webhooks/test` — a local sink.
- `/webhooks/endpoints`, `/webhooks/events` — list/create signing endpoints and events; `/webhooks/endpoints/:id`, `/webhooks/events/:id` read one.
- `/webhooks/sign`, `/webhooks/verify` — sign an event header and verify a header at the test clock.
- `/webhooks/guard`, `/webhooks/guard/check` — read/replace the replay guard and check a key.
- `/webhooks/retry` — compute retry delays and next attempt times.
- `/webhooks/log` — read/replace the delivery log capacity.
- `/webhooks/deliveries`, `/webhooks/deliveries/:id` — enqueue, list and read deliveries; `/webhooks/deliveries/:id/in-flight`, `/webhooks/deliveries/:id/attempts` and `/webhooks/deliveries/:id/replay` drive the delivery state machine.
- `/media/policy` — read or replace the media upload policy (`GET`, `PUT`).
- `/media/assets`, `/media/assets/*` — upload, list, read and delete media assets (`GET`, `POST`, `DELETE`).
- `/media/variants` — add a named variant to an asset (`POST`).
- `/media/signed-urls`, `/media/signed-urls/verify` — build and sign a media URL payload, and verify it at the test clock (`POST`).
- `/storage/info` — report the local storage adapter (`GET`).
- `/storage/blobs/*` — store, read or delete a blob on the local disk adapter (`PUT`, `GET`, `DELETE`).
- `/storage/signed-urls`, `/storage/signed-urls/verify` — build and sign a storage GET URL and verify its method, inclusive expiry and HMAC signature at the test clock (`POST`).
- `/jobs/run` — run the queue once.
- `/audit` — record and list audit events (`GET` and `POST`).
- `/audit/:id/restore`, `/audit/:id/replay` — apply a stored audit event to a JSON object.
- `/flags` — list flag definitions (`GET`).
- `/flags/:name` — insert or replace one flag definition (`PUT`).
- `/flags/:name/evaluate` — evaluate one flag for a subject (`GET ?subject=`).
- `/tenants` — list or create tenants (`GET`, `POST`).
- `/tenants/:id` — read or remove one tenant (`GET`, `DELETE`).
- `/tenancy/items`, `/tenancy/items/:key` — list, read or upsert the resolved tenant's private items (`GET`, `PUT`), resolving the tenant from the `Host` subdomain.
- `/t/:tenant/tenancy/items`, `/t/:tenant/tenancy/items/:key` — the same item routes using the `/t` path prefix; the `Host` subdomain wins when both resolve.

Test-only routes, all under `__conformance`:

| Route | Purpose |
|---|---|
| `GET /__conformance/ready` | Handshake: spec, host, version, capabilities. |
| `POST /__conformance/reset` | Clear state and reapply the seed. |
| `POST /__conformance/clock` | Set or advance the test clock. |
| `POST /__conformance/given` | Apply case setup rows after the clock is set (`Host::apply_given`). |
| `POST /__conformance/model` | Model operation endpoint for `when.kind = "model"`. |
| `GET /__conformance/mail` | Read the mailbox. |
| `POST /__conformance/mail/clear` | Clear the mailbox. |
| `GET /__conformance/jobs` | Read enqueued and performed jobs. |
| `GET /__conformance/trace` | Read the trace buffer. |
| `POST /__conformance/trace/clear` | Clear the trace buffer. |
| `GET /__conformance/audit` | Read the audit store. |
| `POST /__conformance/audit/clear` | Clear the audit store. |
| `GET /__conformance/flags` | Read the flag store. |
| `POST /__conformance/flags/clear` | Clear the flag store. |

`GET /__conformance/ready` returns the handshake as JSON. The fixture in
`examples/conformance` returns:

```json
{"fixture_spec":11,"host":"iron","host_version":"0.1.0","protocol_version":1,"capabilities":["http","model","clock","mail","jobs","trace","audit","flags","tenancy","webhooks","media","storage"],"seed":1}
```

The v10 capabilities are the full set from `conformance/fixture/spec.json`:
`http`, `model`, `clock`, `mail`, `jobs`, `trace`, `audit`, `flags`, `tenancy`, `webhooks`, `media` and `storage`. The runner reads
`fixture_spec`, `host`, `host_version`,
`protocol_version`, `capabilities` and `seed`; extra keys are allowed. The field
name is `protocol_version`, matching the runner's `Handshake` type (I-12).

The fixture exposes the model endpoint at `POST /__conformance/model`. Its
request and response shapes, the `POST /__conformance/given` route, table
columns, seed rows and validation messages are defined in
`conformance/fixture/spec.json`, not in the case format.

### 6.5 Determinism

- Fixed clock. No `SystemTime::now` in a case path.
- Fixed ids. No random ids in the default seed.
- Fixed random seed, reported in the handshake.
- Blobs and metadata use a temporary directory deleted on reset; signed URLs use the fixed conformance HMAC secret and test clock.
- Mail goes to memory, never to SMTP.
- Audit events stay in memory, take `timestamp_ms` from the test clock, and clear on reset.
- Webhook endpoints, events, replay guard and delivery log stay in memory, use the test clock in milliseconds, and clear on reset; no network delivery is made.
- The fixture prints one line on start: the URL and the spec version.

### 6.6 Safety

- The fixture refuses to start unless `CONFORMANCE=1`.
- It binds `127.0.0.1` only.
- It never reads production credentials.
- Test-only routes return `404` when `CONFORMANCE` is not set.

### 6.7 Start

One command, no arguments needed:

```text
conformance-fixture --port 0
```

It prints the bound port. The runner can also spawn it and read the port from
stdout.

## 7. What a host must pass

A host has a feature claim when:

1. The shared case files are unchanged. The runner records their hash.
2. The fixture spec version matches.
3. Every core case for the feature passes.
4. Every trace assertion for the feature passes.
5. The report is written and linked from the feature table.
6. No core case is skipped or quarantined.

Iron is the reference. A case must pass on iron before Go is asked to pass it.
If iron fails, the case is wrong or the feature is not done. Fix one of those,
not the runner.

### 7.1 Go host today (GO-00, GO-01)

The Go runner lives in `go/conformance` with CLI `go/cmd/conformance`; the Go
fixture lives in `go/conformance/fixture` with CLI `go/cmd/conformance-fixture`.
Build and run commands are in [`go/conformance/README.md`](go/conformance/README.md).
The fixture implements fixture spec v11 with capabilities `http`, `model`,
`clock`, `mail`, `jobs`, `trace`, `audit`, `flags`, `tenancy`, `webhooks`,
`media` and `storage`: in-memory tables, seed, `given` (with primary-key and
unique-index checks), model operations with context-gated validation rules,
scoped uniqueness and transaction callback outcomes,
`GET /__conformance/route-check`, `/posts`, `/files`,
`/webhooks/test`, the webhook, media, storage, queue and scheduler adapter
routes, the test clock, mailbox capture in the `mails` table behind
`/__conformance/mail` and `/__conformance/mail/clear`, the
`POST /__conformance/auth/confirmable` control route for the user and admin auth
scopes (off by default, seeded users stay confirmed, reset restores off), the `go/auth` router
(with an `admin` scope at `/admin/auth` on its own store and
`_iron_auth_admin_session` cookie), `/auth/api-tokens` backed by the
`api_tokens` table with bearer authentication on `GET /auth/session`, in-memory
audit, flags, tenancy, webhooks, media and jobs adapters, a local disk storage
adapter cleared by reset (mirroring iron_storage disk, checksum and signed-URL
semantics), and auth users rebuilt from the `users` table after reset, `given`
and `User` model changes.

On the shared cases the Go runner passes all 100 cases (99 core and the extended
SQL case) with no filter and `--level all`, reports 100 passed, 0 failed and 0
skipped, exits 0, and its `cases_hash` equals the iron runner's. GO-02 (one
battery in Go), GO-03 (trace events and fixture `trace` capability), GO-04
(Go HTTP request core parity), GO-05 (Go trace middleware parity) and GO-06
(shared HTTP/trace negative cases) are complete in-repo; `go/host` owns the
router, request context, JSON error/content type, X-Request-Id echo and trace
middleware, and both fixtures share the new host semantics and trace negative
cases. The AUTH-14 Devise test wave added the `mail` capability and 13
Devise-sourced auth cases, the positive unlock wave added a 14th Devise-sourced
case and `auth.maximum_attempts` 2 under fixture spec v10, the timeoutable wave
added a 15th Devise-sourced case (`auth.timeoutable.session_timeout`) with the
`Auth::with_clock` host clock seam in the Rust core and fixture while Go uses
`Config.Now`, the positive confirmation wave added a 16th Devise-sourced case
(`auth.confirmable.positive_confirmation`) and `auth.confirmable` (default
`false`) with the `POST /__conformance/auth/confirmable` control route under
fixture spec v11, A2-04 added three shared trace cases, A2-10 added
the storage capability and three shared storage cases under fixture spec v8,
A2-15 added the Devise-style admin-scope case (AUTH-14 stays partial), A2-11
added the shared validation-context/scoped-uniqueness and transaction-callback
cases with scoped rules and the `transaction` model op, A2-12 added the shared
`http.route_check` case and `/__conformance/route-check`, GO-07 added the
rememberable rotation checks, GO-04..GO-06 added
`http.host_semantics`, `trace.failed_requests_and_unmatched_routes`,
`trace.request_id.generated` and `trace.conformance_paths_not_traced` under
fixture spec v9 (adding `HEAD /posts` to the spec route table without bumping
the spec; `http.host_semantics` pins exact `Allow` order for `/posts/:id`, the
storage blob shared case pins `/storage/blobs/*` order and bare-wildcard 404,
direct Go and Rust fixture tests pin `Allow` ordering, bare wildcard 404, HEAD
trace bytes and the table jobs routes
`POST /jobs/run` and `GET /__conformance/jobs`, and the Go fixture's single `featureRouteSpecs()` registry in `routes.go` owns handlers and trace metadata, is compared two-way with every route in `conformance/fixture/spec.json` (only `/auth` and `/admin/auth` are approved root aliases), drives `trace.go` labels (405 traces keep the route label when the table sets one, with router fallback labels), has a handler/metadata test, and direct Go and Rust fixture tests pin `/auth` roots and the JSON 404 response on trailing-slash paths), and the
O-02 Rails ORM first wave added 14 Rails ActiveRecord
8.1.4.1-sourced or adapted ORM cases (O-02 stays partial). The O-02 second wave is a Rust-only direct `iron::orm`
runner (`crates/iron/tests/rails_orm_port.rs`, 31 Rails tests on memory and
SQLite) and does not change the shared cases or the Go count; A2-11 also adds
`crates/iron/tests/orm_constraints.rs` (10 tests on memory and SQLite).
GO-AUTH-01 added scoped auth to the in-repo `go/` copy and the shared
`auth.scopes` case; the legacy
`TestSharedVectors/scopes-sign-in-and-logout-isolation` vector passes in Go.
The wider O-02 Rails ORM suite and direct-runner gaps remain open. Canonical
`Bindles/ironauth` scope parity is in review on PR #1 (`feat/scopes` at
`63afe8a`, open, unmerged): local Go vet/test/race, conformance, drift and docs
checks pass and PR CI `test` is green; `f06bc1b` adds Go scoped throttle tests and
two-scope benchmarks recorded in canonical `PERFORMANCE.md` (`da15527`), and the
workspace adds the Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount`
in `crates/iron-auth-core/tests/scopes.rs`. GSC-24 and GSC-27 are done on the branch; GSC-25 is an explicit non-goal, GSC-28 has
SQL notes but no SQL adapter test, and GSC-29/30 remain open, so the canonical
claim waits on merge/tag.

## 8. The Go gate

Go may claim a feature only when all ten rules hold.

1. **Same files.** The Go runner loads the shared cases with no edits. The case
   hash equals the iron hash.
2. **Same spec.** The Go fixture reports the same fixture spec version.
3. **100% core.** Every core case passes. Not 90%.
4. **Trace parity.** Event names and order match. Field values match where the
   case states them.
5. **Published report.** `conformance/reports/go.json` (planned) is written by
   CI and linked from `FEATURES.md` (planned).
6. **No skips.** A skipped core case blocks the claim.
7. **No retries.** A flake is a failure. Fix the flake.
8. **Reload budget.** For the reload feature, Go meets the 270 ms split: 40
   detect, 200 build, 10 swap, 20 paint, on `examples/reference`. H-01/H-02
   measured the Rust supervised path at commit `9f6ef8f`: detect 22.0 ms met
   the budget; rebuild 2,528.7 ms, swap/warm 333.9 ms and paint 51.0 ms were
   over budget. The latest local Windows reference-host run at `109abf9`
   measured 4.0 / 2.1 / 1.6 / 10.0 ms (total 30.3 ms): every stage and the total
   meet the budget and all five gate rows and both safety checks pass. Trials
   2-7 changed only a same-length plain string literal in a direct const
   initializer (1.7-2.6 ms rebuild, 0.2-0.4 ms patch); trial 1 was a
   length-changing controller edit on the controller worker (180.3 ms rebuild),
   and general non-literal controller compiles run warm at about 130-150 ms
   (soak rebuild median 133.0 ms at `1a95111`). Paint is a first-frame probe
   after the frame's renderer paint; the old two-frame value is the diagnostic
   25.0 ms; raw detect includes shared-host outliers at 53 and 67 ms. The route
   run at `0511ae3` (code `109abf9`) measured 148.0 ms total against 531.8 ms
   fallback, and the soak at `1a95111` passed nine phases with 3,635 concurrent
   requests and 0 bad responses. These are local runs; the live CI job passed
   on 2026-12-20 in run `50629977150` (job `156226328109`, commit `f4d513c`)
   and closed A2-08 (11 gate tests; live medians 1.0 / 1.3 / 1.5 / 10.0 ms,
   total 12.9 ms vs 270 ms; both safety checks; `reload-live` artifact
   uploaded).
   See `PERFORMANCE_BUDGET.md` and `benchmarks/reload/README.md`.
9. **Feature table.** The row says `go: pass`, the report link and the date.
10. **Two green runs.** Two consecutive CI runs pass before the claim is
    published.

If Go cannot pass, the feature is marked `go: partial` and a gap card is
opened. The case stays. The doctrine claim waits.

**A feature is doctrine only when both `iron: pass` and `go: pass` are true.**

**Auth gate.** For auth, this gate uses the existing `conformance/vectors.json`
now, not the wider kit. Both copies stay identical through the drift test; auth
cases are HTTP-only. Rust and the in-repo `go/` v0.1 copy pass the fifth
`auth.scopes` case and the shared `auth.scopes` case (`GO-AUTH-01` partial,
2026-12-18). Canonical `Bindles/ironauth` main still has no scope support, so
its feature table stays `iron: pass, go: absent`; PR #1 (`feat/scopes` at
`63afe8a`, open, unmerged) carries the matching vectors, scope implementation,
`MinPasswordLength` 15, one-use TOTP replay, Go and Rust scoped throttle tests and scoped
benchmarks (`f06bc1b`), docs (`da15527`, follow-up `63afe8a`), passes the drift test and `go test
./conformance` locally and PR CI `test`, but waits on merge and the `go/v1.0.0`
tag. GSC-24 and GSC-27 are done on the branch; GSC-25 is an explicit non-goal
(in-memory sessions only), GSC-28 has SQL notes but no SQL adapter test, and
GSC-29/30 remain open (see [`GO-PARITY.md`](GO-PARITY.md)).

## 9. Claim states

| State | Meaning |
|---|---|
| `absent` | No implementation. |
| `partial` | Some cases pass. Not claimable. |
| `pass` | All core cases pass. |
| `reference` | Iron passes; no second host yet. This is not a doctrine feature. |
| `doctrine` | Iron and Go both pass. |

`FEATURES.md` (planned) has one row per feature: name, owner, cases, iron, go,
report links, date.

## 10. CI

- **Job 1: iron conformance.** Uploads `reports/iron.json` (planned).
- **Job 2: Go conformance.** Uploads `reports/go.json` (planned).
- **Job 3: compare case hashes.** Fail on a difference.
- Fail on any core failure, setup error, or unapproved skip.
- A quarantine with an expired date fails the build.

## 11. Anti-gaming rules

1. Do not edit a case to make a host pass. A case change needs a version bump
   and a review.
2. Do not special-case a host in the runner.
3. Do not lower a hash cost, a timeout, or a retry rule to get green.
4. Do not add a host-specific case to the shared directory.
5. Do not call a feature done on a README claim. A report or a measurement
   decides.
6. Do not convert a failing core case to `extended` to ship.
7. Do not delete the old `vectors.json` before the new kit covers its cases.
8. Do not add `auth.scopes` to only one copy of `vectors.json` or to only one
   port; a case that only one port runs is a parity gap.

## 12. Migration from the current suite

The current auth suite is real and green on both hosts. It is the first thing
to port, not the first thing to throw away.

| Step | Card | What happens |
|---|---|---|
| 1 | I-02 | Write `case.schema.json` and `report.schema.json` from this file (landed 2026-12-15 with the fixture spec v1 and shared ORM/HTTP cases). |
| 2 | I-03 | Scaffold `crates/iron-conformance` and `examples/conformance`; add both to the workspace. |
| 3 | I-12 | Build the case loader and a fake host. The fake host passes; a wrong host fails one case. |
| 4 | I-13 | Build the fixture shell and the test-only routes. One smoke test. |
| 5 | I-21 | Implement the iron host adapter over `Host` and the `--host iron` CLI; the shared core cases pass end to end (landed 2026-12-15: 24 core, 25 with `--level all`). The four `vectors.json` auth cases are ported to `conformance/cases/auth`. |
| 6 | I-22 | Run the fixture end to end: create and read a row through the real pipeline (landed 2026-12-15: full fixture spec v1). |
| 7 | O-02 | Port the first Rails ORM cases (partial 2026-12-18: 14 Rails ActiveRecord 8.1.4.1-sourced or adapted shared cases, 11 direct ports and 3 documented adaptations, pass on iron and Go; a second wave adds 31 direct `iron::orm` Rails tests in `crates/iron/tests/rails_orm_port.rs` on memory and SQLite; the wider Rails ORM suite and other direct gaps are still open). |
| 8 | AUTH-14 | Port the Devise cases. |

`routes.json` becomes the first route-table case file. Its 17 routes and their
allowed statuses are already a shared contract.

`conformance/orm/*.json` stays a benchmark. It is evidence for the ORM
scorecard, not a case. Do not move it.

The shared kit now covers all 22 auth cases on both hosts (see §7.1). The
old auth runner (`crates/iron-auth-core/tests/conformance.rs`) and the old Go
runner (`go/conformance/conformance_test.go`) still cover the vendored
`vectors.json`; remove them with that file in one cleanup card that updates both
READMEs.

**Auth exception (2026-12-15).** AUTH-01 and Go auth parity do not wait for
I-02/I-03 or the new fixture. Extend the existing auth kit now: add
`auth.scopes` vectors to both copies of `conformance/vectors.json` first, make
them fail in both ports, then pass Rust AUTH-01 (`AUTH-01/C-01..C-06`) and Go
GSC-00..GSC-30. The wider migration above continues in parallel.

## 13. Decisions log

| Date | Decision | Reason |
|---|---|---|
| 2026-12-14 | One JSON format, one runner per host | Cases must not fork per language |
| 2026-12-14 | Two case kinds: `http` and `model` | Covers auth flows and ORM behaviour without a full DSL |
| 2026-12-14 | `core`, `extended`, `quarantine` | A claim needs a clean core |
| 2026-12-14 | Test clock and fixed seed | Expiry and id cases must be repeatable |
| 2026-12-14 | Fixture spec is versioned | A schema change must be visible |
| 2026-12-14 | Go must pass the same files at 100% | A doctrine feature needs two hosts |
| 2026-12-14 | No retries | A flake is a failure |
| 2026-12-14 | The ORM scorecard is not a case file | Benchmark evidence and behaviour proof are different things |
| 2026-12-14 | Keep `vectors.json` until the new kit covers it | A suite with no replacement is a lost proof |
| 2026-12-15 | Extend the existing `vectors.json` auth kit now; add `auth.scopes` to both copies first and make them fail in both ports | AUTH-01 needs the shared proof before implementation |
| 2026-12-15 | Auth conformance cases are HTTP-only | Rust and Go may use different storage shapes |
| 2026-12-15 | Go auth scope parity is tracked by GSC-00..GSC-30 under GO-AUTH-01 | One plan for envelope, scopes, defaults and TOTP replay |
| 2026-12-15 | Fixture spec v2 adds the audit adapter routes, `then.audit` and the `audit` capability; five shared audit cases are core | P-01 audit host adapter needs an HTTP contract and a deterministic store assertion |
| 2026-12-16 | Fixture spec v3 adds the flags adapter routes, `then.flags` and the `flags` capability; five shared flags cases are core | P-02 flags host adapter needs an HTTP contract and a deterministic store assertion |
| 2026-12-16 | Go runner and fixture land for fixture spec v3 with `http`, `model`, `clock`; cases that need a missing capability are skipped, never passed | GO-00/GO-01 prove the shared auth and ORM cases on the second host; audit, flags and battery hosts stay open |
| 2026-12-16 | Go fixture adds audit and flags adapters and syncs auth users with the `users` table; spawned fixture CLI tests cover startup and exit codes 1 and 2 | GO-00/GO-01 pass all 35 shared cases (34 core, 35 with `--level all`); only the mail, jobs and trace capability adapters stay open on the shared kit |
| 2026-12-17 | Fixture spec v4 adds the tenancy adapter routes (`/tenants`, `/tenancy/items`, `/t/:tenant/tenancy/items`), the `tenancy` capability and five shared tenancy cases; iron and Go fixtures both implement the registry, resolver and private item store | P-03 tenancy host adapter passes tenant isolation cases on both hosts; shared kit now has 40 cases (39 core, 40 with `--level all`) |
| 2026-12-17 | Fixture spec v5 adds the webhooks adapter routes (`/webhooks/endpoints`, `/webhooks/events`, `/webhooks/sign`, `/webhooks/verify`, `/webhooks/guard`, `/webhooks/retry`, `/webhooks/log`, `/webhooks/deliveries`), the `webhooks` capability and five shared webhook cases; iron and Go fixtures both implement endpoint/event validation, signatures, replay guard, retry policy and delivery log state | P-04 webhooks host adapter passes signed delivery, retry and replay cases on both hosts; shared kit now has 45 cases (44 core, 45 with `--level all`) |
| 2026-12-17 | Fixture spec v6 adds the media adapter routes (`/media/policy`, `/media/assets`, `/media/assets/*`, `/media/variants`, `/media/signed-urls`, `/media/signed-urls/verify`), the `media` capability and five shared media cases; iron and Go fixtures both implement policy validation, asset metadata and idempotent uploads, named variants, variant capacity, signed URL payloads and fixed-secret HMAC verification with the test clock, and reset | P-05 media host adapter passes upload, variant and signed URL cases on both hosts; shared kit now has 50 cases (49 core, 50 with `--level all`) |
| 2026-12-17 | Fixture spec v7 adds the jobs and scheduler adapter routes (`/jobs/queue`, `/jobs/queue/enqueue`, `/jobs/queue/run`, `/jobs/queue/reopen`, `/scheduler/next`, `/scheduler/jobs`, `/scheduler/tick`, `/scheduler/leader`, `/scheduler/lease/acquire`, `/scheduler/lease`), the `jobs` capability and five shared jobs cases; iron and Go fixtures both implement queue records, work retries and discard, cron and DST next-occurrence search, missed-run policies, hook failure retry and leader lease fencing | P-06 jobs host adapter passes queue, retry, scheduler, tick and leader cases on both hosts; shared kit now has 55 cases (54 core, 55 with `--level all`) |
| 2026-12-18 | AUTH-14 Devise test wave ports 13 integration tests to shared auth cases for registerable, recoverable, confirmable, lockable, rememberable and trackable; rememberable checks the remember cookie and resume, trackable checks a second sign-in and `last_sign_in_ip`; the Go fixture adds the `mail` capability with `mails` table capture in `mail.go`, `/__conformance/mail` plus `/__conformance/mail/clear`, and the shared `conformance_session` cookie name | iron and Go pass 68 shared cases (67 core, 68 with `--level all`); same `cases_hash` `4b427781b08961b5b34754d5d2c422c93419d3d90a61295381755f58dbc63b5c`; AUTH-14 stays partial (`devise_for :admins` waits on Go scopes, timeoutable is excluded because the Rust auth core uses the system clock, positive confirm/unlock flows are not reachable in the shared fixture, and Go remember resume does not rotate the token) |

| 2026-12-18 | O-02 first Rails ORM test wave ports or adapts 14 Rails ActiveRecord 8.1.4.1 test cases to shared ORM cases under `conformance/cases/orm/rails_*.json` (11 direct ports, 3 documented adaptations for association scope order, through order and stateless belongs_to lookup): persistence create/update/destroy, timestamp update, query order/limit/offset, descending order, hash where, has_many default order and hash where, has_many_through descending order, belongs_to after foreign-key change, and presence, uniqueness and belongs_to validations; fixture spec stays v7 and no host code changes | iron and Go pass 82 shared cases (81 core, 82 with `--level all`); same `cases_hash` `9197b90aa7e481f71169396c85a6880d7606a1522698ce38d4a3db8ed463f454`; O-02 stays partial because the wider Rails ORM suite, validation contexts and other gaps are not ported and the fixture model endpoint is a SQLite shim separate from `iron_orm` |

| 2026-12-18 | O-02 second Rails ORM wave adds direct `iron::orm` runner `crates/iron/tests/rails_orm_port.rs`: 31 Rails ActiveRecord 8.1.4.1 tests for persistence (4), timestamps (2), relations (5), associations (4), validations (2), callbacks (8), dirty tracking (4), nested attributes (1) and optimistic locking (1), run on memory and SQLite; each test names its Rails source and documents adaptations | `cargo test -p iron-framework --test rails_orm_port` passes 31/31; O-02 stays partial: the wider Rails suite, validation contexts, uniqueness validation, callback variants, association scopes/proxies and locking on destroy remain open; the shared fixture remains a SQLite shim |

| 2026-12-18 | GO-AUTH-01 in-repo Go scoped auth lands: `go/auth` adds `Scope`/`DefaultConfigForScope`, `Registry`/`NewRegistry` collision checks, the `auth.v2` envelope with fail-closed parse and legacy `user` migration, per-scope CSRF and cookies, and scope-isolated sign-in/rotation/sign-out; `conformance/cases/auth/scopes_sign_in_and_logout_isolation.json` is ported from the legacy vector; the Go fixture mounts an `admin` scope at `/admin/auth` | iron and Go pass 83 shared cases (82 core, 83 with `--level all`), same `cases_hash` `3b6db8b7b37837e31140b378b9ea3cfbc29730da9fc27565a67ce6e02dd47004`; Go `go test ./...`, `go vet ./...` and the legacy `auth.scopes` vector pass; canonical `Bindles/ironauth` GSC cards stay open; fixture spec stays v7 |

| 2026-12-20 | A2-04 adds three shared trace cases (`trace.request_id.echoed`, `trace.response.status_and_bytes_recorded`, `trace.reset.clears_ring`) and A2-15 adds the `devise_for :admins` case (`auth.devise.admin_scopes`); the fixture spec stays v7 and the spec route table now names the already-mounted `/admin/auth/*` router, which fixes the shared route check | iron and Go pass 87 shared cases (86 core, 87 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `9ca20ec9e3d460776d63ad1f6358142aebce526cbf95df5a4f0cdf3c8f40970a`; `cargo test -p iron-conformance`, `cargo test -p conformance-fixture`, `go test ./...` and `go vet ./...` pass; AUTH-14 stays partial only for timeoutable, positive confirm/unlock, the real Rails/Devise suite and Go remember-token rotation |

| 2026-12-20 | A2-10 adds the local disk storage adapter and the `storage` capability under fixture spec v8 (`/storage/info`, `/storage/blobs/*`, `/storage/signed-urls`, `/storage/signed-urls/verify`) and three shared storage cases (`storage.blob.put_get_delete_and_round_trip`, `storage.signed_url.verify_and_expiry`, `storage.local_adapter.round_trip_and_reset`); spec routes, reset text and version tests are aligned | iron and Go pass 90 shared cases (89 core, 90 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `177d8f5222904f6e9e904fa5c00b05fc83150fea07719cd88586b89a024e4139`; `cargo test -p conformance-fixture`, `cargo test -p iron-conformance`, `go test ./...` and `go vet ./...` pass; live S3 stays open |

| 2026-12-20 | A2-11 and A2-12 bump the fixture to spec v9: model rules gain optional `scope` and `on` context selectors, save/update accept `context`, the model endpoint adds the `transaction` op with deferred after-commit/after-rollback callback logs, and `GET /__conformance/route-check` mirrors the dev route matcher; shared cases `orm.validation_contexts_scoped_uniqueness`, `orm.transaction_callbacks` and `http.route_check` land | iron and Go pass 93 shared cases (92 core, 93 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `92e9cbac0199de7736ad85e82895f94c2970ea6b7383bb3b5873dc1887741c5f`; `cargo test -p conformance-fixture`, `cargo test -p iron-conformance`, `go test ./...` and `go vet ./...` pass; O-02 stays partial only for the wider Rails suite |

| 2026-12-20 | GO-04, GO-05 and GO-06 ship in-repo: `go/host` adds a reusable router (params, wildcard, method routing, HEAD via GET with Content-Length, JSON 404/405 with Allow), JSON error/content type, request context and trace middleware (generated `req-N` fallback, failed-request root controller `error` event, status `0` before a handler writes, conformance-path skip, bounded default-50 concurrent ring with reset); the Rust fixture adds JSON fallback/method-not-allowed responses, X-Request-Id echo, failed-request `error` events, HEAD GET-normalized controller/query and `Application::mount_with_fallback`; shared cases `http.host_semantics`, `trace.failed_requests_and_unmatched_routes`, `trace.request_id.generated` and `trace.conformance_paths_not_traced` land | iron and Go pass 97 shared cases (96 core, 97 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `735785142c60eb39bad9041b8d3c18d7cb828395d558191b509e32234324afda`; `go test ./...`, `go vet ./...`, `cargo test -p iron-conformance`, `cargo test -p conformance-fixture` and `cargo test -p iron-framework mount_with_fallback_router` pass; direct Go tests cover negative routes, trace failure, skip, status `0` and concurrent ring bound/reset; A2-19 stays open on the canonical `Bindles/gohotreload` brief (404), GO-RELOAD-01 open, GO-RELOAD-02 parked |

| 2026-12-20 | GO-07 lands Go remember-token rotation: `go/auth.Resume` consumes the presented remember token, issues one replacement token and returns `*Resumed` (user plus new raw token); missing, expired and blocked accounts get no replacement and a failed session start deletes the replacement; the Go HTTP handler validates CSRF before resuming, sends the rotated cookie on the resuming response and suppresses stale duplicates; sign-in, register, reset, magic and Google actions revoke the rotated replacement before replacing or clearing the cookie, and a failed resume leaves the presented cookie untouched. The shared `auth.rememberable.remember_flag` case asserts the remember cookie on resume, rotated-token resume in a new jar and old-token refusal | iron and Go pass 97 shared cases (96 core, 97 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `735785142c60eb39bad9041b8d3c18d7cb828395d558191b509e32234324afda`; `go test ./...`, `go vet ./...`, `cargo test -p iron-conformance -p conformance-fixture` pass; AUTH-14 stays partial only for timeoutable, positive confirm/unlock flows and the real Rails/Devise suite |

| 2026-12-20 | AUTH-14 positive unlock bumps the fixture to spec v10: `auth.maximum_attempts` 2 makes lockout reachable under throttle 2; Rust and Go unlock clear the account login throttle so sign-in succeeds immediately; shared case `auth.lockable.positive_unlock` captures the unlock mail token, unlocks and signs in again | iron and Go pass 98 shared cases (97 core, 98 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `96147949b1264bd458520aaff5b0ad1eac5d10298e29027bffe0d30116285bd6`; `cargo test -p iron-auth-core --test iron_parity lockout_issues_one_unlock_link_and_unlock_restores_sign_in --locked`, Go auth/fixture/conformance tests and both conformance CLIs pass; AUTH-14 stays partial only for timeoutable, positive confirmation and the real Rails/Devise suite |

| 2026-12-20 | AUTH-14 timeoutable shared case lands at fixture spec v10: the Rust core adds `Auth::with_clock` and threads the host clock through session timeout, lockout expiry, throttle windows, reset/confirmation/unlock/magic/remember/TOTP/API-token expiry and page/decision grace checks; `iron::auth::Auth::with_clock` exposes the same seam and the Rust fixture reads the live test clock (Go already uses `Config.Now`); shared case `auth.timeoutable.session_timeout` keeps a session valid at 1,799 seconds and proves it expires exactly at 1,800 seconds without sleeping | iron and Go pass 99 shared cases (98 core, 99 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `99c7f1d6778ec21e5b86c927536cfd583e85dfeea2aa35ffcd9e6866ca4b6bda`; both conformance CLIs pass 21/21 auth, `cargo test -p iron-auth-core -p conformance-fixture -p iron-conformance --locked` passes (including `host_clock_drives_session_timeout_without_sleeping`), and `go test ./...` / `go vet ./...` pass; AUTH-14 stays partial for positive confirmation and the real Rails/Devise suite |

| 2026-12-20 | Canonical `Bindles/ironauth` PR #1 (branch `feat/scopes` at `63afe8a`, five commits from base `main` `d58f4f5`) carries the scoped `auth.v2` port, matching `auth.scopes` vectors and drift sync, `MinPasswordLength` 15, one-use TOTP replay, and updated docs/site; it is open and mergeable, not merged, and `go/v1.0.0` is not tagged | Local Go 1.27.5 windows/amd64: `go vet ./...`, `go test ./...`, `go test -race ./...`, `go test ./conformance` (includes `scopes-sign-in-and-logout-isolation`) and `TestFixtureMatchesRustCheckout` against this workspace's vectors pass; canonical docs/site checks pass; PR check `test` is success at `63afe8a`; GSC-24/27 are done on the branch; GSC-25 is an explicit non-goal (in-memory sessions only), GSC-28 has SQL notes but no SQL adapter test, GSC-29/30 stay open |

| 2026-12-20 | Canonical `Bindles/ironauth` PR #1 adds `f06bc1b` two-scope benchmarks (`BenchmarkScopedCurrentUser`, `BenchmarkScopeEnvelopeRead/Parse/Encode`) and scoped throttle tests (`TestScopedThrottleAccountBudgetsAreSeparate`, `TestScopedThrottleIPBudgetIsPerMount`); `da15527` records benchmark medians in `PERFORMANCE.md`, per-scope/per-mount throttle parity in `PARITY.md`, and SQLite/Postgres rollback and upgrade notes in `GUIDES.md` | Local Go 1.27.5: `go vet ./...`, `go test ./...`, `go test -race ./...`, `go test ./conformance` and drift test pass at `f06bc1b`; docs/site checks pass at `63afe8a`; `63afe8a` fixes the benchmark comment, marks the old performance commands as historical, and references the Rust test; PR check `test` is success at `63afe8a` (also green at `da15527`). Medians at `f06bc1b`: `CurrentUser` 2,741 ns/op (3,184 B/op, 44 allocs/op), `ScopedCurrentUser` 3,880 ns/op (3,888 B/op, 63 allocs/op), envelope read 3,652, parse 3,701, encode 1,707 ns/op; no speedup is claimed. Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount` added in `crates/iron-auth-core/tests/scopes.rs` and passes (`cargo test -p iron-auth-core --test scopes t12_scoped_throttle_budgets_are_per_mount`: 1 passed). GSC-24/27 done on branch; PR open, unmerged, `go/v1.0.0` not tagged; GSC-25 non-goal, GSC-28 SQL notes only (no SQL adapter test), GSC-29/30 open |

| 2026-12-20 | AUTH-14 positive confirmation shared case lands at fixture spec v11: `conformance/fixture/spec.json` and both fixtures add `auth.confirmable` (default `false`) and the `POST /__conformance/auth/confirmable` control route (exact boolean body, seeded users stay confirmed with no mail, reset restores off); Rust seeds users through a temporary confirmable-off facade and sets `confirmed_at`, Go sets `Config.Confirmable` for the user and admin scopes and rebuilds auth state; shared case `auth.confirmable.positive_confirmation` enables confirmation, registers a new account, captures the confirmation mail token, proves unconfirmed sign-in returns 401, confirms the account and signs in | iron and Go pass 100 shared cases (99 core, 100 with `--level all`), 0 failed, 0 skipped, same `cases_hash` `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`; both conformance CLIs pass 22/22 auth, `cargo test -p conformance-fixture -p iron-conformance --locked` passes (including `auth_confirmable_toggle_validates_and_resets`), and `go test ./...` / `go vet ./...` pass; AUTH-14 stays partial for the real Rails/Devise suite |

**Next action:** I-02, I-03, I-12, I-13, I-21, I-22, P-01 (audit), P-02
(flags), P-03 (tenancy), P-04 (webhooks), P-05 (media), P-06 (jobs), P-07
(storage) landed and the AUTH-14 Devise test wave and the O-02 Rails ORM waves
landed partially. P-01 added the audit adapter under fixture spec v2,
P-02 added the flags adapter under fixture spec v3, P-03 added the tenancy
adapter under fixture spec v4, P-04 added the webhooks adapter under fixture
spec v5, P-05 added the media adapter under fixture spec v6, P-06 added the
jobs adapter under fixture spec v7 and P-07 added the local disk storage
adapter under fixture spec v8; A2-11 and A2-12 add the spec v9 route check,
validation-context/scoped-uniqueness and transaction-callback contract.
AUTH-14 positive unlock adds fixture spec v10 with `auth.maximum_attempts` 2,
unlock clearing the account login throttle and the `auth.lockable.positive_unlock`
case; AUTH-14 timeoutable adds the `Auth::with_clock` host clock seam to the
Rust core and fixture (Go uses `Config.Now`) and the
`auth.timeoutable.session_timeout` case; AUTH-14 positive confirmation bumps
the fixture to spec v11 with `auth.confirmable` (default `false`), the
`POST /__conformance/auth/confirmable` control route (seeded users stay
confirmed, reset restores off) and the `auth.confirmable.positive_confirmation`
case. Shared
audit, flags, tenancy, webhook, media, storage and jobs cases, six trace cases,
the route-check and host HTTP semantics cases, the `devise_for :admins` case,
14 Rails-sourced or adapted ORM cases and the two A2-11 ORM cases pass on iron
and Go (99/99 core, 100/100 with `--level all`).
GO-00, GO-01 and GO-02 landed the Go runner and fixture over the same case
files for all 100 shared cases (see §7.1), GO-04..GO-06 added the reusable
`go/host` layer and host/trace negative cases, and GO-07 added Go
remember-token rotation with shared rememberable rotation checks. The four `vectors.json` auth
cases, the two scoped auth cases, 16 Devise-sourced auth cases, six trace
cases, three storage cases, the route-check and host semantics cases and 14
Rails-sourced or adapted ORM cases plus the two A2-11 ORM cases are ported
into `conformance/cases/auth`, `conformance/cases/trace`,
`conformance/cases/storage`, `conformance/cases/http` and
`conformance/cases/orm`. The O-02 second wave adds
31 direct `iron::orm` Rails tests in `crates/iron/tests/rails_orm_port.rs`
(memory and SQLite), and A2-11 adds 10 direct tests in
`crates/iron/tests/orm_constraints.rs`.
Rust `AUTH-01/C-01..C-06` landed, and the fifth `auth.scopes` case is in both
copies of `conformance/vectors.json`; it passes in Rust and in the in-repo Go
copy (`GO-AUTH-01` partial: scope config, registry, `auth.v2` envelope,
per-scope CSRF/cookies, `/admin/auth` fixture scope and the shared scoped
case). Canonical `Bindles/ironauth` scope parity is in review on PR #1
(`feat/scopes` at `63afe8a`; open, not merged, `go/v1.0.0` not tagged): local Go
vet/test/race, conformance, drift and docs checks pass and PR CI `test` is
green; `f06bc1b` adds Go scoped throttle tests and two-scope benchmarks (`da15527` records the medians in canonical `PERFORMANCE.md`), and the Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount` passes in the workspace, so GSC-24 and GSC-27 are done on the branch; GSC-25 is an explicit non-goal, GSC-28 has SQL notes but no SQL adapter test, and GSC-29/30 remain open (see
[`GO-PARITY.md`](GO-PARITY.md)). Go 1.27.5 and Rust ran the full 100-case
shared suite on 2026-12-20 (99 core, 100 with `--level all`).
