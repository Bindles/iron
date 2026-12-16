# Go conformance runner and fixture

The Go host runs the shared cases in `conformance/cases/` through a runner
(`go/cmd/conformance`) and a loopback fixture (`go/cmd/conformance-fixture`).
Both read the contract in [`../../CONFORMANCE.md`](../../CONFORMANCE.md) and
fixture spec v3 in
[`../../conformance/fixture/spec.json`](../../conformance/fixture/spec.json).
The Go runner loads the same files as the iron runner and computes the same
`cases_hash`.

## Layout

| Path | What it does |
|---|---|
| `case.go` | Strict schema-1 case loader and validator, canonical JSON hash (`HashCase`, `HashCases`), `LoadCasesDir`. |
| `matcher.go` | Subset and exact value matchers, including `$any`, `$not_null` and `$contains:text`. |
| `runner.go` | CLI, fixture spawning or URL connection, HTTP/model execution, cookie jars, state capture, assertions, captures, report writing. |
| `fixture/` | In-memory fixture: tables, seed, `given`, model operations, `/posts`, `/files`, `/webhooks/test`, test clock, `go/auth` router and `/auth/api-tokens`. |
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

The fixture refuses to start unless `CONFORMANCE=1` is set, binds
`127.0.0.1` only, accepts `--port <n>` (default `0`), and prints one line:

```text
conformance-fixture listening on http://127.0.0.1:<port> fixture_spec=3
```

The handshake at `GET /__conformance/ready` reports `fixture_spec: 3`,
`protocol_version: 1`, `host: "go"`, `host_version: "0.1.0"`, `seed: 1` and
capabilities `["http", "model", "clock"]`.

Implemented routes and behavior:

- `POST /__conformance/reset`, `/__conformance/clock`,
  `/__conformance/given` and `/__conformance/model`. The model endpoint
  implements `find`, `all`, `count`, `association`, `save`, `update`,
  `destroy` and the extended `sql` query shape, with the seed rows, validation
  rules and error messages from fixture spec v3. `given` fills defaults from the
  test clock and checks primary keys and unique indexes before changing state.
- `/posts` list, create, read, update and delete, with validation and dependent
  deletes.
- `/files` upload, `/files/:id` download (in memory, cleared by reset) and
  `/webhooks/test`.
- `/auth/*` through the in-repo `go/auth` package, including the four shared
  auth vectors, plus `/auth/api-tokens` list, create and revoke. Issued tokens
  are stored in the `api_tokens` table as SHA-256 digests; the seed bearer
  token `iron_api_conformance_seed` and issued bearer tokens authenticate
  `GET /auth/session` until they expire on the test clock.

The fixture does not implement the `audit`, `flags`, `mail`, `jobs` or `trace`
capabilities. Cases that need a missing capability are skipped with a reason
and never count as passed.

## Current results

Verified on 2026-12-16 with Go 1.27.5 against fixture spec v3:

| Run | Result |
|---|---|
| `--filter auth.` | 4 passed, 0 failed, 0 skipped; exit 0 |
| `--filter orm.` | 20 passed, 0 failed, 0 skipped; exit 0 |
| `--filter orm. --level all` | 21 passed, 0 failed, 0 skipped; exit 0 |
| `--level all` (no filter) | 25 passed, 0 failed, 10 skipped; exit 3 |

The shared `cases_hash` is
`24b52e5cea3901b55ff844090fea95ca78339a85678b0b26bdda3e0c041d3c6a`, equal to
the iron runner's report for the same files. The skipped cases are the audit
and flags cases.

`go test ./...` runs the legacy auth vectors, the PostgreSQL-seam tests, the
runner unit tests (case parsing, canonical hash, matchers, cookies, state
captures, reports) and the fixture tests (handshake, seed login, bearer
session, API-token table sync, validation, `given` constraints, `/posts`,
SQL and `/files`). `go vet ./...` passes.

## Limits and next cards

`GO-00` (Go runner) and `GO-01` (Go fixture) are complete for the shared auth
and ORM cases. `GO-02` (one battery in Go), `GO-03` (trace events in Go),
`GO-AUTH-01` (scoped auth) and the audit/flags/mail/jobs/trace adapters remain
open. See [`../../KANBAN.md`](../../KANBAN.md) and
[`../../GO-PARITY.md`](../../GO-PARITY.md).
