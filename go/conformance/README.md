# Go conformance runner and fixture

The Go host runs the shared cases in `conformance/cases/` through a runner
(`go/cmd/conformance`) and a loopback fixture (`go/cmd/conformance-fixture`).
Both read the contract in [`../../CONFORMANCE.md`](../../CONFORMANCE.md) and
fixture spec v11 in
[`../../conformance/fixture/spec.json`](../../conformance/fixture/spec.json).
The Go runner loads the same files as the iron runner and computes the same
`cases_hash`.

## Layout

| Path | What it does |
|---|---|
| `case.go` | Strict schema-1 case loader and validator, canonical JSON hash (`HashCase`, `HashCases`), `LoadCasesDir`. |
| `matcher.go` | Subset and exact value matchers, including `$any`, `$not_null` and `$contains:text`. |
| `runner.go` | CLI, fixture spawning or URL connection, HTTP/model execution, cookie jars, state capture, assertions, captures, report writing. |
| `../trace/` | Schema-1 trace document types, validation and parsing from `TRACE.md` (`go/trace`). |
| `../host/` | Reusable Go host HTTP and trace layer: `Router` with `:param`/`*` matching, `AnyMethod`, method matching and HEAD via GET (empty body, preserved Content-Length), JSON content type and 404/405 error shape, request context (`RequestID`, `Route`, `Params`), `X-Request-Id` accept/echo, and `TraceMiddleware` with generated `req-N` fallback, failed-request `error` event, conformance-path skip, status `0` handling and a bounded concurrent ring. |
| `fixture/` | In-memory fixture plus a local disk storage root built on `go/host`: tables, seed, `given`, model operations, one `featureRouteSpecs()` registry in `routes.go` owning handlers and trace metadata (checked two-way against every route in `conformance/fixture/spec.json`; `trace.go` derives labels from it and 405 traces keep the route label when the table sets one, with router fallback labels) for `/posts`, `/files`, `/webhooks/test`, `/jobs/run`, `/webhooks/*`, `/media/*`, `/storage/*`, `/jobs/queue/*`, `/scheduler/*` and the `/auth` roots, table jobs routes `POST /jobs/run` and `GET /__conformance/jobs`, test clock, `go/auth` router with users rebuilt from the `users` table, `/auth/api-tokens`, mailbox routes at `/__conformance/mail` and `/__conformance/mail/clear`, the in-memory audit, flags, tenancy, webhooks, media and jobs adapters, and a 50-entry schema-1 trace ring at `/__conformance/trace`. |
| `../cmd/conformance/` | Runner CLI. |
| `../cmd/conformance-fixture/` | Fixture CLI. |
| `conformance_test.go` | Legacy runner for the vendored `conformance/vectors.json`; remove it with that file in one cleanup card (see `../../CONFORMANCE.md`). |

## Build and run

From the repository root (Go 1.25 or newer; verified with Go 1.27.5):

```bash
cd go
go test ./...
go vet ./...
mkdir -p ../target/debug
go build -o ../target/debug/go-conformance.exe ./cmd/conformance
go build -o ../target/debug/go-conformance-fixture.exe ./cmd/conformance-fixture
cd ..
target/debug/go-conformance.exe run --host go --cases conformance/cases \
  --fixture "target/debug/go-conformance-fixture.exe --port 0" \
  --report conformance/reports/go-local.json --filter auth.
target/debug/go-conformance.exe run --host go --cases conformance/cases \
  --fixture "target/debug/go-conformance-fixture.exe --port 0" \
  --report conformance/reports/go-local.json --filter orm.
target/debug/go-conformance.exe run --host go --cases conformance/cases \
  --fixture "target/debug/go-conformance-fixture.exe --port 0" \
  --report conformance/reports/go-local.json --filter orm. --level all
target/debug/go-conformance.exe run --host go --cases conformance/cases \
  --fixture "target/debug/go-conformance-fixture.exe --port 0" \
  --report conformance/reports/go-local.json --level all
```

On Unix, use the binary names without `.exe` if you prefer; the command line is
the same. The runner accepts `--fixture` as an `http://` URL or as a command.
For a command it starts the fixture, reads the startup line, adds
`CONFORMANCE=1` when the command does not set it, and stops the fixture when
the run ends.

Runner options:

| Option | Meaning |
|---|---|
| `--host go` | Host adapter name. |
| `--cases <dir>` | Directory of shared case JSON files, loaded recursively. |
| `--fixture <url or command>` | Fixture endpoint or command to spawn. |
| `--report <path>` | Report output path; parent directories are created. |
| `--filter <prefix>` | Run only cases whose id or feature starts with the prefix. |
| `--level core\|all` | `core` (default) or core, extended and quarantine cases. |
| `--fail-on-skip` | Exit 3 when a non-core case is skipped; a skipped core case always exits 3. |

Exit codes: `0` all selected cases passed, `1` a case failed or timed out, `2`
setup error (bad cases, handshake or spec mismatch, fixture spawn or report
write failure), `3` a skipped case blocks the run. Reports use schema 1 with
`host`, `host_version`, `fixture_spec`, `runner`, `started`, `cases_hash`,
`summary` and per-case results. Filters and levels select cases to run, but
`cases_hash` always covers every loaded case, as in the iron runner.

## Fixture

The fixture refuses to start unless `CONFORMANCE=1` is set (exit 1), binds
`127.0.0.1` only, accepts `--port <n>` or `--port=<n>` from 0 to 65535 (default
`0`; bad or unknown arguments exit 2), and prints one line:

```text
conformance-fixture listening on http://127.0.0.1:<port> fixture_spec=11
```

It runs until terminated; startup, listen or server errors exit 1, and bad or
unknown arguments exit 2. `go test ./cmd/conformance-fixture` builds and spawns
the real binary to check the startup line, ready handshake, refusal and listen
failure exit 1 and bad-argument exit 2.

The handshake at `GET /__conformance/ready` reports `fixture_spec: 11`,
`protocol_version: 1`, `host: "go"`, `host_version: "0.1.0"`, `seed: 1` and
capabilities `["http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy", "webhooks", "media", "storage"]`.

Implemented routes and behavior:

- `POST /__conformance/reset`, `/__conformance/clock`,
  `/__conformance/given` and `/__conformance/model`. The model endpoint
  implements `find`, `all`, `count`, `association`, `save`, `update`,
  `destroy` and the extended `sql` query shape, with the seed rows, validation
  rules and error messages from fixture spec v11. Rules can carry a `scope` list
  for scoped uniqueness and an `on` context list selected by save/update
  `context`; the model endpoint also has the `transaction` op with deferred
  `after_commit`/`after_rollback` callback logs and `GET /__conformance/route-check`
  serves the shared static route checker. `given` fills defaults from the
  test clock and checks primary keys and unique indexes before changing state.
- `/posts` list, create, read, update and delete, with validation and dependent
  deletes.
- `/files` upload, `/files/:id` download (in memory, cleared by reset) and
  `/webhooks/test`.
- `/auth/*` through the in-repo `go/auth` package, including the shared auth
  cases (four core vectors, 16 Devise-sourced cases and the scoped/admin cases), plus
  `/auth/api-tokens` list, create and revoke. The fixture session cookie uses
  the shared `conformance_session` name so remember-cookie assertions match the
  iron fixture. Issued tokens
  are stored in the `api_tokens` table as SHA-256 digests; the seed bearer
  token `iron_api_conformance_seed` and issued bearer tokens authenticate
  `GET /auth/session` until they expire on the test clock. Confirmation is off
  by default; `POST /__conformance/auth/confirmable` with
  `{"confirmable": true|false}` sets `Config.Confirmable` for the user and
  admin scopes, rebuilds auth state, keeps seeded users confirmed without
  sending mail, and reset restores the default (off). Auth users are rebuilt
  from the `users` table after reset, `given` changes to `users`, and `User`
  model save, update or destroy, using the table's IDs, emails, password
  hashes and timestamps. Auth route writes stay in the auth store and do not
  change the `users` table.
- `/audit` record and list with subject filter, `/audit/:id/restore` and
  `/audit/:id/replay` with presence-sensitive before/after diffs, sorted
  changes and test-clock timestamps. `/__conformance/audit` lists stored events
  and `/__conformance/audit/clear` clears them.
- `/flags` list, `PUT /flags/:name` insert or replace, and
  `/flags/:name/evaluate` with kill switch, disabled, deny list, allow list and
  percentage order; percentage uses the 64-bit FNV-1a bucket from `iron-flags`.
  `/__conformance/flags` lists stored flags and `/__conformance/flags/clear`
  clears them.
- `/tenants` list and create, `/tenants/:id` read and remove, and
  `/tenancy/items` plus `/t/:tenant/tenancy/items` for tenant-scoped private
  items. Resolution uses one subdomain label before `example.test` or the `/t`
  path prefix, with the host winning; disabled, unknown and missing tenants fail
  closed. Reset clears tenants and items.
- `/webhooks/endpoints`, `/webhooks/events`, `/webhooks/sign`, `/webhooks/verify`,
  `/webhooks/guard`, `/webhooks/guard/check`, `/webhooks/retry`, `/webhooks/log`
  and `/webhooks/deliveries` plus `/:id`, `/:id/in-flight`, `/:id/attempts` and
  `/:id/replay` implement endpoint/event validation, HMAC-SHA256 signatures with
  the test clock, replay guard expiry/capacity, exponential retry scheduling and
  the delivery state machine. Reset clears endpoints, events, deliveries,
  policies, the replay guard and restores the default log capacity 10000.
- `/media/policy`, `/media/assets`, `/media/assets/*`, `/media/variants`,
  `/media/signed-urls` and `/media/signed-urls/verify` implement upload-policy
  validation, stable media keys and idempotent uploads, named variants with a
  16-variant cap, signed URL payload encoding/decoding, fixed-secret HMAC-SHA256
  signing and expiry checks with the test clock. Reset clears assets and variants
  and restores the default policy.
- `/storage/info`, `/storage/blobs/*`, `/storage/signed-urls` and
  `/storage/signed-urls/verify` implement the local disk adapter matching
  `iron_storage::DiskService` and `SignedUrl`: safe keys, raw PUT/GET/DELETE,
  FNV-1a checksums, fixed-secret HMAC-SHA256 get URLs, inclusive expiry at the
  test clock and typed error texts. Reset removes stored blobs and metadata and
  recreates the local disk root.
- `/jobs/queue`, `/jobs/queue/enqueue`, `/jobs/queue/run` and
  `/jobs/queue/reopen` implement the `default` queue, work payload
  normalization, bounded retries and discard, ordered outcomes and queue
  reopen. `/scheduler/next`, `/scheduler/jobs`, `/scheduler/tick`,
  `/scheduler/leader`, `/scheduler/lease/acquire` and `/scheduler/lease`
  implement five-field cron with names and macros, fixed and DST time zones,
  explicit missed-run policies, hook failure retry and leader lease fencing.
  Reset clears queue records, job definitions, cursors, leader config and lease
  state and restarts ids at 1.
- `/__conformance/mail` and `/__conformance/mail/clear` expose and clear the
  fixture mailbox. The auth mailer records reset, confirmation and unlock mail
  in the `mails` table with `from_address`, `to_address`, `subject`, `body` and
  `created_at`; reset clears mail with the other tables.
- `/__conformance/trace` and `/__conformance/trace/clear` expose and clear the
  schema-1 trace ring, bounded to 50 documents. Every non-conformance request
  records the route match, controller, query, render and response events in the
  same names and order as the iron fixture: `/posts` and `/posts/:id`, `/files`
  and `/files/:id`, `/webhooks/test`, `/audit`, `/flags`, `/tenants`,
  `/tenancy/items`, `/auth/*` and `/admin/auth/*` map to the shared names;
  other routes use `Router#dispatch` and `select`. A failed request still gets a
  trace with its status. Conformance calls are not traced; reset clears the
  ring and restarts request ids.

The fixture implements the `mail` capability.
Cases that need a missing capability are skipped with a reason and never count
as passed; a case that captures from `mail.*` also requires the capability.

## Current results

Verified on 2026-12-20 with Go 1.27.5 against fixture spec v11:

| Run | Result |
|---|---|
| `--filter auth.` | 22 passed, 0 failed, 0 skipped; exit 0 |
| `--filter trace.` | 6 passed, 0 failed, 0 skipped; exit 0 |
| `--filter http.` | 2 passed, 0 failed, 0 skipped; exit 0 |
| `--filter orm.` | 36 passed, 0 failed, 0 skipped; exit 0 |
| `--filter orm. --level all` | 37 passed, 0 failed, 0 skipped; exit 0 |
| `--filter tenancy.` | 5 passed, 0 failed, 0 skipped; exit 0 |
| `--filter webhooks.` | 5 passed, 0 failed, 0 skipped; exit 0 |
| `--filter media.` | 5 passed, 0 failed, 0 skipped; exit 0 |
| `--filter storage.` | 3 passed, 0 failed, 0 skipped; exit 0 |
| `--filter jobs.` | 5 passed, 0 failed, 0 skipped; exit 0 |
| `--level core` (no filter) | 99 passed, 0 failed, 0 skipped; exit 0 |
| `--level all` (no filter) | 100 passed, 0 failed, 0 skipped; exit 0 |

The shared `cases_hash` is
`e50c85b1d99b928fbd92ef16f3667b7a8fe865e6f2fc1c02df62e3cc75c1ce4a`, equal to
the iron runner's report for the same files. The unfiltered `--level all` run
covers all 100 shared cases, including 22 auth cases (the four ported vectors,
the scoped auth case, the `devise_for :admins` admin-scope case, 16
Devise-sourced cases including positive unlock, timeoutable and positive
confirmation), six trace cases, 37 ORM cases (14 Rails-sourced or
adapted, two A2-11 context/callback cases and the extended SQL case), two HTTP
cases (`http.route_check` and `http.host_semantics` with exact `/posts/:id` `Allow` order; the storage blob case also pins `/storage/blobs/*` order and bare-wildcard 404), five audit, five flags,
five tenancy, five webhooks, five media, three storage and five jobs cases.

`go test ./host ./conformance ./conformance/fixture ./cmd/conformance-fixture -skip TestSharedVectors`
runs the runner unit tests (case parsing, canonical hash, matchers, cookies, state
captures, reports, full 100-case fixture pass and missing-capability skips), the
host tests (router methods/params/wildcards/HEAD/404/405, request context echo,
trace failure/skip/status-zero, bounded concurrent ring and reset), the
fixture tests (handshake, seed login, bearer session, API-token table sync,
auth sync with the `users` table, the `/admin/auth` admin scope, mailbox
capture and clear, validation, `given`
constraints, `/posts`, SQL, `/files`, audit, flags, tenancy, webhooks, media,
storage, jobs, negative host HTTP semantics and trace) and the spawned
fixture CLI tests in `go/cmd/conformance-fixture/main_test.go` (startup line,
ready handshake, refusal and listen failure exit 1 and bad-argument exit 2).
`go test ./conformance` and `go test ./...` also run the legacy auth vectors:
the four runnable legacy cases pass, including
`TestSharedVectors/scopes-sign-in-and-logout-isolation`; the token-lifecycle
legacy case stays skipped in the in-repo v0.1 copy, which predates API tokens.
`go test ./...` and `go vet ./...` pass.

## Limits and next cards

`GO-00` (Go runner), `GO-01` (Go fixture), `GO-02` (one battery in Go),
`GO-03` (trace events in Go, event names and order matching the iron fixture),
`GO-04` (Go HTTP request core parity), `GO-05` (Go trace middleware parity),
`GO-06` (shared HTTP/trace negative cases) and `GO-07` (Go remember-token
rotation; shared rememberable case checks rotated resume and old-token
refusal) are complete for all 100 shared cases
(auth, ORM, audit, flags, tenancy, webhooks, media, storage, jobs, six trace
cases, HTTP route check and host semantics, and ORM depth) and the schema-1
trace contract. GO-RELOAD-01 stays open pending the canonical
`Bindles/gohotreload` repo. The `mail`
adapter landed with the AUTH-14 Devise test wave. The fixture auth uses
`Config.Now`, so the shared timeoutable case advances time without sleeping;
the Rust fixture reads the same test clock through `Auth::with_clock`. Scoped
auth landed in the
in-repo `go/` port on 2026-12-18 under `GO-AUTH-01` (`Scope`, `Registry`, the
`auth.v2` envelope, per-scope cookies and CSRF, `/admin/auth` in the fixture,
the legacy vector and the shared `auth.scopes` case); the shared
`devise_for :admins` admin-scope case passes on both hosts. The canonical
`Bindles/ironauth` repo was not edited or tagged in this pass, so its
GSC-00..GSC-30 cards stay open; the open AUTH-14 parts (the positive
confirmation flow and the real Rails/Devise suite) also remain open.
See [`../../KANBAN.md`](../../KANBAN.md) and
[`../../GO-PARITY.md`](../../GO-PARITY.md).
