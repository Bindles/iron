# CONFORMANCE.md

**Tiny Iron · one contract, every host**

Status: v1.0, 2026-12-14; auth conformance addendum and implementation note 2026-12-15.
Implementation status: I-02 shared schemas, fixture spec and ORM/HTTP cases,
I-03 scaffold, I-12 runner core (`crates/iron-conformance`), I-13 fixture shell,
I-21 iron host adapter (`IronHost` over `Host` and the `--host iron` CLI),
I-22 full fixture (`examples/conformance`), P-01 audit adapter/fixture spec v2
(`/audit` routes, `then.audit` and five shared audit cases), P-02 flags
adapter/fixture spec v3 (`/flags` routes, `then.flags` and five shared flags
cases) and P-03 tenancy adapter/fixture spec v4 (`/tenants` and
`/tenancy/items` routes, the `tenancy` capability and five shared tenancy
cases), plus shared mail, jobs and trace cases under the same fixture spec v4,
are in the tree. The shared core cases pass end to end on iron: 46 passed, 0
failed, 0 skipped (20 ORM/HTTP plus 4 ported auth cases plus 5 audit cases plus
5 flags cases plus 5 tenancy cases plus 2 mail cases plus 2 jobs cases plus 3
trace cases); `--level all` adds the extended SQL case (47 passed, 0 failed, 0
skipped).
The Go runner (`go/conformance`) and Go fixture (`go/conformance/fixture`) run
the same case files under fixture spec v4 and pass all 47 shared cases (46/46
core and 47/47 with `--level all`); the shared `cases_hash` matches iron's.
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
| `conformance/vectors.json` | Four auth HTTP cases, shared by Rust and Go. The canonical `Bindles/ironauth` repo holds the canonical copy; this is the vendored copy; all four are ported to `conformance/cases/auth`. Add `auth.scopes` vectors to both copies first (§2.3) | exists |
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
| `go/conformance/` (except the legacy test), `go/conformance/fixture/`, `go/cmd/conformance/`, `go/cmd/conformance-fixture/` | Go runner and Go fixture over the shared cases (GO-00, GO-01); fixture spec v4 with all capabilities, ORM/HTTP model, `/posts`, `/files`, `/webhooks/test`, `/jobs/run`, test clock, `go/auth` router with mail stored in `mails` and `/auth/api-tokens` backed by `api_tokens` with bearer `/auth/session`, trace middleware, in-memory audit, flags and tenancy adapters, and auth users synced with the `users` table | exists |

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
added the tenancy adapter and bumped the fixture to spec v4.

| Path | What it is | Card |
|---|---|---|
| `conformance/schema/case.schema.json` | JSON Schema for one case | I-02 — exists |
| `conformance/schema/report.schema.json` | JSON Schema for one report | I-02 — exists |
| `conformance/cases/` | The shared cases, by feature (20 ORM/`/posts` cases, four ported auth vectors, five audit cases, five flags cases, five tenancy cases, two mail cases, two jobs cases and three trace cases now; storage later) | I-02, P-01, P-02, P-03 and shared mail/jobs/trace cases — exists |
| `conformance/fixture/spec.json` | The fixture contract, fixture spec v4 | I-02, P-01, P-02, P-03 — exists |
| `conformance/reports/` | The last report per host (CI writes reports later) | I-02 — exists (`.gitkeep`) |
| `crates/iron-conformance/` | The Rust runner and case loader | I-03, I-12, I-21 — exists (runner core and iron host adapter) |
| `examples/conformance/` | The fixture app, package `conformance-fixture` | I-03, I-13, I-22, P-01, P-02, P-03 — exists (full fixture spec v4) |
| `go/conformance/`, `go/cmd/conformance/` | The Go runner and Go host adapter | GO-00 — exists (shared cases; hash matches iron) |
| `go/conformance/fixture/`, `go/cmd/conformance-fixture/` | The Go fixture app | GO-01 — exists (spec v4, capabilities `http`, `model`, `clock`, `mail`, `jobs`, `trace`, `audit`, `flags`, `tenancy`; full fixture scope) |

**Migration rule.** Port each feature into the new envelope one feature at a
time. The shared kit now covers all four auth cases; `vectors.json` stays for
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
  it pass. The vectors stay red until Rust AUTH-01 and Go GSC-20 pass.
- **HTTP-only.** Auth cases are HTTP-only. Rust and Go may use different
  storage shapes and still pass the same case files.
- **Two hosts or it is a parity gap.** A feature is supported only when both
  ports pass the same case files. A case that only one port runs is a parity
  gap, not a feature. Until both pass, the feature table says
  `iron: pass, go: absent`.
- **Scope-wipe risk in Go.** Canonical `Bindles/ironauth` `SignOut` destroys
  the whole session and revokes the account's remember tokens. Under `auth.v2`
  that is a scope-wipe risk and must be fixed before the scope vectors can pass
  (GSC-08; tests T3 and T7). The legacy in-repo `go/` v0.1 copy has the same
  destructive sign-out; GSC-29 tracks that copy.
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
  TOTP and API-token parity; it is not the parity target (GSC-29). Full table:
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
    orm/                    exists (I-02: 20 core cases + 1 extended SQL case)
    auth/                   exists (4 ported vectors.json auth cases)
    audit/                  exists (5 P-01 audit host adapter cases)
    flags/                  exists (5 P-02 flags host adapter cases)
    tenancy/                exists (5 P-03 tenancy host adapter cases)
    jobs/                   exists (2 shared jobs cases)
    mail/                   exists (2 shared mail cases)
    storage/                planned
    trace/                  exists (3 shared trace cases)
  fixture/
    spec.json               exists (I-02, P-01, P-02, P-03, fixture spec v4)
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
  "fixture_spec": 4,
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

`conformance/fixture/spec.json` (exists, fixture spec v4) defines:

- the tables and columns, with types that work on SQLite and Postgres;
- the keys and indexes;
- the default seed rows, with fixed ids;
- the routes the cases may call;
- the test-only routes;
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
{"fixture_spec":4,"host":"iron","host_version":"0.1.0","protocol_version":1,"capabilities":["http","model","clock","mail","jobs","trace","audit","flags","tenancy"],"seed":1}
```

The v4 capabilities are the full set from `conformance/fixture/spec.json`:
`http`, `model`, `clock`, `mail`, `jobs`, `trace`, `audit`, `flags` and `tenancy`. The runner reads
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
- Temp directory for storage, deleted on reset.
- Mail goes to memory, never to SMTP.
- Audit events stay in memory, take `timestamp_ms` from the test clock, and clear on reset.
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
The fixture implements fixture spec v4 with capabilities `http`, `model`,
`clock`, `mail`, `jobs`, `trace`, `audit`, `flags` and `tenancy`: in-memory
tables, seed, `given` (with primary-key and unique-index checks), model
operations, `/posts`, `/files`, `/webhooks/test`, `/jobs/run`, the test clock,
the `go/auth` router with auth mail written to `mails`, `/auth/api-tokens`
backed by the `api_tokens` table with bearer authentication on
`GET /auth/session`, trace middleware and a schema-1 trace ring, in-memory
audit, flags and tenancy adapters, and auth users rebuilt from the `users`
table after reset, `given` and `User` model changes, and auth-created or
updated users mirrored into that table so ORM reads and bearer sessions see
them.

On the shared cases the Go runner passes all 47 cases (46 core and the extended
SQL case) with no filter and `--level all`, reports 47 passed, 0 failed and 0
skipped, exits 0, and its `cases_hash` equals the iron runner's. Runner tests
also pass synthetic mail, jobs and trace cases against the Go fixture, and the
seven shared mail, jobs and trace cases pass on both hosts under fixture spec
v4 without a spec version change. GO-02 (one battery in Go) passes the tenancy
battery on both hosts; GO-03 (trace events), `auth.scopes` and the other battery
hosts remain open.

### 7.2 Shared runner and fixture optimization record (2026-12-17)

The shared Rust (`crates/iron-conformance`, `examples/conformance/src/fixture.rs`)
and Go (`go/conformance`, `go/conformance/fixture`) code was reviewed for
redundancy and hot-path cost. Fixture spec stays at v4 and the 47 shared cases
keep hash `6967f6ab3893eb72dc211b1c8bb9bfb073c1e977592db63aefc959ff6c29acae`.

| Finding | Update | Effect |
|---|---|---|
| Both runners fetched all five state stores (`mail`, `jobs`, `trace`, `audit`, `flags`) after every step. | Rust `StateNeeds` and Go `stateMask` compute needs from the step's `then` blocks and capture roots. The runner asks `execute_with_state` / `execute` for only those stores; external `Host::execute` and Go `Execute` still attach all stores by default. | State fetches drop from 1,020 to 37; total fixture HTTP requests per full run drop from 1,324 to 341 (about 74% fewer: 47 reset, 47 clock, 5 given, 204 step calls, 37 state reads and 1 ready handshake). |
| Go fixture `Reset` decoded `seedRowsJSON` and built a new auth service on every reset. | Decode and cache the default seed rows once with `sync.Once`; rebuild auth state lazily from the `users` table on the next auth request via the existing generation check. | Removes seed decoding and auth rebuild from every reset. With the state and trace changes already in place, the next run's Go median fell from 1,523 ms to 602 ms (case-time sum from 1,307 ms to 432 ms). |
| Go trace middleware copied every response into a buffer and back. | Stream through `traceResponseWriter`, which counts bytes and status and passes writes through. Reuse the trace ring backing slice when full and preallocate the trace validation map. | Removes response buffering copies; trace event fields stay the same. |
| Rust `parse_case` cloned the raw case document; `hash_cases` cloned every case value into a new list, and hex formatting allocated per byte. | Move the parsed value into `raw`, hash borrowed case slices, and write hex with `write!`. | Removes per-case deep clones and per-byte string allocations. |
| Duplicate state checks and small hot-path allocations. | Go capability checks reuse `stepStateNeeds` (now also aware of `audit` and `flags` captures); capture roots avoid `strings.SplitN`; single-cookie header formatting skips sorting; Rust trace middleware skips string allocation and timer work for `/__conformance` routes. | Less repeated work on every case and request. |

Measurements use the Windows debug binaries (`target/debug`) on the full 47-case
suite with `--level all`, five runs per host:

| Host | Before | After | Change |
|---|---|---|---|
| iron | 1,494 ms median (range 1,275-1,790) | 994 ms median (range 989-1,022) | about 33% lower |
| go | 1,652 ms median (range 1,635-1,672) | 599 ms median (range 592-604) | about 64% lower |

Both hosts still pass 47/47 cases, report fixture spec 4 and the same case
hash. Rust unit, integration, clippy and format checks pass; Go tests, vet and
gofmt pass. Auth password hashing (Argon2) now dominates the remaining time on
both hosts and keeps its cost per anti-gaming rule 3. External host adapters
keep the full-state default. The unmatched-route trace and clear routes stay
outside shared coverage as recorded earlier.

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
   measured the Rust supervised path at commit `9f6ef8f`: detect 22.0 ms meets
   the budget; rebuild 2,528.7 ms, swap/warm 333.9 ms and paint 51.0 ms are over
   budget. See `PERFORMANCE_BUDGET.md` and `benchmarks/reload/README.md`.
9. **Feature table.** The row says `go: pass`, the report link and the date.
10. **Two green runs.** Two consecutive CI runs pass before the claim is
    published.

If Go cannot pass, the feature is marked `go: partial` and a gap card is
opened. The case stays. The doctrine claim waits.

**A feature is doctrine only when both `iron: pass` and `go: pass` are true.**

**Auth gate.** For auth, this gate uses the existing `conformance/vectors.json`
now, not the wider kit. Both copies stay identical through the drift test; auth
cases are HTTP-only; `auth.scopes` stays `iron: pass, go: absent` until both
ports pass the shared scope vectors. The canonical Go auth repo is
`Bindles/ironauth`; the legacy in-repo `go/` v0.1 copy is reconciled under
GSC-29.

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
| 7 | O-02 | Port the first Rails ORM cases. |
| 8 | AUTH-14 | Port the Devise cases. |

`routes.json` becomes the first route-table case file. Its 17 routes and their
allowed statuses are already a shared contract.

`conformance/orm/*.json` stays a benchmark. It is evidence for the ORM
scorecard, not a case. Do not move it.

The shared kit now covers all four auth cases on both hosts (see §7.1). The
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
| 2026-12-17 | Go fixture adds mail, jobs and trace adapters with full capabilities; runner skips cases that need missing mail, jobs or trace capabilities | GO-01 implements fixture spec v3 end to end; the next shared mail, jobs and trace capability cases can run on both hosts |
| 2026-12-17 | Fixture spec v4 adds the tenancy adapter routes (`/tenants`, `/tenancy/items`, `/t/:tenant/tenancy/items`), the `tenancy` capability and five shared tenancy cases; iron and Go fixtures both implement the registry, resolver and private item store | P-03 tenancy host adapter and GO-02 pass tenant isolation cases on both hosts; shared kit now has 40 cases (39 core, 40 with `--level all`) |
| 2026-12-17 | Shared mail, jobs and trace cases land under fixture spec v4 without changing the spec version; two mail, two jobs and three trace core cases cover mailbox delivery, test clock, queue runs and ordering, and trace documents; a Rust fixture test runs the full suite through the iron host adapter | Both hosts pass all 47 shared cases (46 core, 47 with `--level all`); storage cases remain open |
| 2026-12-17 | Shared Rust and Go runner/fixture hot paths optimized without changing fixture spec v4 or the case hash: selective per-step state fetching, lazy Go auth rebuild and cached seed rows on reset, streaming Go trace capture, and clone/allocation removal in Rust parsing, hashing and trace middleware | Full-run fixture requests drop from 1,324 to 341; median full-suite time drops from 1,494 to 994 ms on iron and from 1,652 to 599 ms on Go; both hosts still pass 47/47 (see §7.2) |

**Next action:** I-02, I-03, I-12, I-13, I-21, I-22, P-01 (audit), P-02
(flags) and P-03 (tenancy) landed; the Go fixture also has the mail, jobs and
trace adapters, and shared mail, jobs and trace cases pass on both hosts under
fixture spec v4. P-01 added the audit adapter under fixture spec v2, P-02 added
the flags adapter under fixture spec v3 and P-03 added the tenancy adapter
under fixture spec v4; five shared audit, flags and tenancy cases plus seven
mail, jobs and trace cases pass on iron and Go (46/46 core, 47/47 with `--level
all`). P-04..P-06 battery hosts remain. GO-00, GO-01 and GO-02 landed the Go
runner and fixture over the same case files for all 47 shared cases (see §7.1).
The four `vectors.json` auth cases are ported into `conformance/cases/auth`.
In parallel, add `auth.scopes` to both copies of
`conformance/vectors.json`, make it fail in both ports, then land Rust
`AUTH-01/C-01..C-06` and Go GSC-00..GSC-30 (see [`GO-PARITY.md`](GO-PARITY.md)).
