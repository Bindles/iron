# Go conformance runner and fixture

The Go host runs the shared cases in `conformance/cases/` through a runner
(`go/cmd/conformance`) and a loopback fixture (`go/cmd/conformance-fixture`).
Both read the contract in [`../../CONFORMANCE.md`](../../CONFORMANCE.md) and
fixture spec v4 in
[`../../conformance/fixture/spec.json`](../../conformance/fixture/spec.json).
The Go runner loads the same files as the iron runner and computes the same
`cases_hash`.

## Layout

| Path | What it does |
|---|---|
| `case.go` | Strict schema-1 case loader and validator, canonical JSON hash (`HashCase`, `HashCases`), `LoadCasesDir`. |
| `matcher.go` | Subset and exact value matchers, including `$any`, `$not_null` and `$contains:text`. |
| `runner.go` | CLI, fixture spawning or URL connection, HTTP/model execution, cookie jars, state capture, assertions, captures, report writing. |
| `fixture/` | In-memory fixture: tables, seed, `given`, model operations, `/posts`, `/files`, `/webhooks/test`, `/jobs/run`, test clock, `go/auth` router with users synced with the `users` table and mail stored in the `mails` table, `/auth/api-tokens`, trace middleware with a ring buffer, and the in-memory audit, flags and tenancy adapters. |
| `../cmd/conformance/` | Runner CLI. |
| `../cmd/conformance-fixture/` | Fixture CLI. |
| `conformance_test.go` | Legacy runner for the vendored `conformance/vectors.json`; remove it with that file in one cleanup card (see `../../CONFORMANCE.md`). |

## Build and run

From the repository root (Go 1.25 or newer; verified with Go 1.25.0):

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
conformance-fixture listening on http://127.0.0.1:<port> fixture_spec=4
```

It runs until terminated; startup, listen or server errors exit 1, and bad or
unknown arguments exit 2. `go test ./cmd/conformance-fixture` builds and spawns
the real binary to check the startup line, ready handshake, refusal and listen
failure exit 1 and bad-argument exit 2.

The handshake at `GET /__conformance/ready` reports `fixture_spec: 4`,
`protocol_version: 1`, `host: "go"`, `host_version: "0.1.0"`, `seed: 1` and
capabilities `["http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy"]`.

Implemented routes and behavior:

- `POST /__conformance/reset`, `/__conformance/clock`,
  `/__conformance/given` and `/__conformance/model`. The model endpoint
  implements `find`, `all`, `count`, `association`, `save`, `update`,
  `destroy` and the extended `sql` query shape, with the seed rows, validation
  rules and error messages from fixture spec v4. `given` fills defaults from the
  test clock and checks primary keys and unique indexes before changing state.
- `/posts` list, create, read, update and delete, with validation and dependent
  deletes.
- `/files` upload, `/files/:id` download (in memory, cleared by reset),
  `/webhooks/test` and `POST /jobs/run`. `/jobs/run` processes queued jobs in
  id order and `/__conformance/jobs` returns the queued and performed lists.
- Mail from the auth flows goes to the `mails` table with sender
  `noreply@example.com`, the test-clock timestamp and links rooted at the
  fixture listener URL. `GET /__conformance/mail` lists the mailbox by id and
  `POST /__conformance/mail/clear` clears it.
- Non-`/__conformance` requests record a schema-1 TRACE.md document in a
  50-entry ring. `GET /__conformance/trace` lists the ring and
  `POST /__conformance/trace/clear` clears it without resetting the request
  sequence. Reset clears the ring and the sequence.
- `/auth/*` through the in-repo `go/auth` package, including the four shared
  auth vectors, plus `/auth/api-tokens` list, create and revoke. Issued tokens
  are stored in the `api_tokens` table as SHA-256 digests; the seed bearer
  token `iron_api_conformance_seed` and issued bearer tokens authenticate
  `GET /auth/session` until they expire on the test clock. Auth users are
  rebuilt from the `users` table after reset, `given` changes to `users`, and
  `User` model save, update or destroy, using the table's IDs, emails, password
  hashes and timestamps. Auth user creation inserts a row with an available
  table ID, the email as name, `admin` false, the password hash and test-clock
  timestamps, so ORM reads and bearer sessions see the new user. Auth user
  updates mirror `email`, `encrypted_password` and `updated_at`; fixture-owned
  `name`, `admin` and `created_at` stay unchanged.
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

All fixture spec v4 capabilities are implemented. Cases that need a capability
the fixture does not report are still skipped with a reason and never count as
passed.

## Current results

Verified on 2026-12-17 with Go 1.25.0 against fixture spec v4:

| Run | Result |
|---|---|
| `--filter auth.` | 4 passed, 0 failed, 0 skipped; exit 0 |
| `--filter orm.` | 20 passed, 0 failed, 0 skipped; exit 0 |
| `--filter orm. --level all` | 21 passed, 0 failed, 0 skipped; exit 0 |
| `--filter tenancy.` | 5 passed, 0 failed, 0 skipped; exit 0 |
| `--filter mail.` | 2 passed, 0 failed, 0 skipped; exit 0 |
| `--filter jobs.` | 2 passed, 0 failed, 0 skipped; exit 0 |
| `--filter trace.` | 3 passed, 0 failed, 0 skipped; exit 0 |
| `--level all` (no filter) | 47 passed, 0 failed, 0 skipped; exit 0 |

The shared `cases_hash` is
`6967f6ab3893eb72dc211b1c8bb9bfb073c1e977592db63aefc959ff6c29acae`, equal to
the iron runner's report for the same files. The unfiltered `--level all` run
covers all 47 shared cases, including the five audit, five flags, five tenancy,
two mail, two jobs and three trace cases.

On 2026-12-17 the shared runner and fixture hot paths were optimized for
redundancy and speed: per-step state fetching, lazy auth rebuild with cached
seed rows on reset, streaming trace capture and fewer allocations. Both hosts
still pass 47/47 with the same hash; see
[`../../CONFORMANCE.md`](../../CONFORMANCE.md) section 7.2 for the measured
request count and timings.

`go test ./...` runs the legacy auth vectors, the PostgreSQL-seam tests, the
runner unit tests (case parsing, canonical hash, matchers, cookies, state
captures, reports, full 47-case fixture pass, synthetic mail/jobs/trace cases and
missing-capability skips) and the fixture tests (handshake, seed login, bearer
session, API-token table sync, auth sync with the `users` table for register,
reset and bearer, validation, `given` constraints, `/posts`, SQL, `/files`,
mail delivery, jobs, trace, audit, flags and tenancy). The spawned fixture CLI
tests in
`go/cmd/conformance-fixture/main_test.go` cover the startup line, ready
handshake, refusal and listen failure exit 1 and bad-argument exit 2. `go vet
./...` passes.

## Limits and next cards

`GO-00` (Go runner), `GO-01` (Go fixture) and `GO-02` (one battery in Go) are
complete for all 47 shared cases (auth, ORM, audit, flags, tenancy, mail, jobs
and trace). The fixture implements every fixture spec v4 capability, including
mail, jobs, trace and the tenancy battery, and the shared mail, jobs and trace
cases are in `conformance/cases/`. Storage shared cases are not yet present;
`GO-03` (trace events in Go), `GO-AUTH-01` (scoped auth) and the other battery
hosts remain open. See [`../../KANBAN.md`](../../KANBAN.md) and
[`../../GO-PARITY.md`](../../GO-PARITY.md).
