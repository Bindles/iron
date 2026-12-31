# Hot-reload worker test kit

`hotreload-kit` is one black-box command that loads a worker `cdylib`/artifact
through the real loader and checks its contract. An adapter author runs it
locally before publishing a worker; CI runs it on the in-repo fixtures.

## Run it on one artifact

```bash
cargo build -p hotreload-cli --bin hotreload-kit
./target/debug/hotreload-kit path/to/worker.dll --label Axum
# or with a probe route and expected body:
./target/debug/hotreload-kit path/to/worker.dll --label Axum --probe /health --expect-body "guest is alive"
```

Options:

- `--label NAME` names the worker in the report.
- `--probe PATH` is the handler probe path (default `/`); `--method` changes
  the method (default `GET`), `--body TEXT` adds a request body.
- `--expect-body TEXT` fails the handler check when the response body differs.
- `--echo` calls `POST /echo` with `hotreload-kit-echo` and checks it comes
  back; the C fixture uses this.
- `--max-mib N` sets the artifact size budget (default 64 MiB).
- `--help` prints the command line.

Exit codes: `0` every check passed, `1` at least one check failed, `2` usage
error or the artifact did not load.

The readable report prints one line per check with `PASS`, `FAIL` or `SKIP`,
then `RESULT: PASS` or `RESULT: FAIL`. Checks are:

1. ABI fingerprint and protocol version (`1..=3` accepted by the host).
2. Optional manifest: schema validity, route/health/migration/capability
   counts, and the manifest health probe when present.
3. Load lifecycle, including the optional warm hook; warm refusal is a named
   load error and stops the kit.
4. Handler call: valid HTTP status, body size under the 32 MiB cap, and the
   expected body when supplied.
5. Error mapping: a missing route must return a defined HTTP response, usually
   404.
6. Stream rules when the worker exports a stream symbol: one head, bounded body
   chunks (<= 64 KiB), head cap (<= 1 MiB), early client drop, pre-cancelled
   token returning `HandleError::Cancelled`, and in-flight back to zero.
7. Optional shutdown hook presence; reload swap and post-swap handler call.
8. Artifact size against the documented budget.

## Run all six in-repo targets

```bash
bash scripts/hot-reload-kit.sh
```

The script builds the C, Axum, iron, Tower/Hyper, Ruby and Laravel fixtures,
runs the kit on each, and exits non-zero if any target fails.

| Target | Fixture | Probe | Protocol | Features | Size | Budget | Result |
|---|---|---|---|---|---|---|---|
| Axum | `examples/hot-reload/guest` | `GET /health` | v3 | stream | 35.48 MiB | 64 MiB | PASS |
| iron | `examples/hot-reload/iron-guest` | `GET /health` | v3 | stream | 111.74 MiB | 128 MiB | PASS |
| Tower/Hyper | `examples/hot-reload/hyper-guest` | `GET /health` | v3 | stream | 29.60 MiB | 64 MiB | PASS |
| C | `crates/hotreload/tests/fixtures/c_worker.c` | `GET /`, `POST /echo` | v3 | buffered | 0.05 MiB | 64 MiB | PASS |
| Ruby | `examples/hot-reload/ruby-guest` | `GET /total?nums=[1,2,3]` | v3 | stream | 36.50 MiB | 64 MiB | PASS |
| Laravel | `examples/hot-reload/laravel-guest` | `GET /health` | v3 | stream | 402.64 MiB | 512 MiB | PASS |

Sizes are Windows debug `cdylib` builds on 2026-12-31. Release builds are
smaller. Laravel and iron have larger documented debug budgets because their
framework dependency trees are large; the default budget is 64 MiB.

## What passing means and limits

A pass means the worker loaded through the real loader, answered a buffered
call, mapped a missing route, exposed a valid manifest if present, kept the
stream contract when it exports a stream, reloaded from the same artifact, and
reported in-flight back to zero. Panic handling is a loader policy: a catchable
panic returns `HandleError::Panic`; an abort (`panic = "abort"`) cannot be
caught and remains a documented worker limit, so the kit does not force a
panic in a fixture. Protocol v1 workers pass the buffered checks and report the
stream as skipped. Protocol v3 streamed request bodies and WebSocket sessions
still need raw fixture workers until the HTTP adapters export them.
