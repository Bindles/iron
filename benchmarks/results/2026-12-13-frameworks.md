# 2026-12-13 cross-framework scoreboard

First measured run of the shared `crud-auth-upload-v1` fixture on iron, Rails
and axum. This is a descriptive result, not a ranking.

## Command

```sh
bun benchmarks/frameworks/run.mjs --run
```

The command built both Rust binaries, prepared the same SQLite seed for each
app, started one server at a time on `127.0.0.1`, and ran three trials per
workload from a separate load process. The validator then checked the summary
and printed the table.

## Environment

- Windows_NT 10.0.26300 (x64), Intel Core i5-11400, 12 logical CPUs.
- Rust 1.100.1, Ruby 4.0.6, Rails 8.1.4.1, Puma 8.2.0, Bun 1.4.2.
- SQLite 3.54.1.
- No TLS, proxy or compression.
- Puma ran as one process with its default five threads.

## Summary

| Framework | Workload | p50 ms | p99 ms | req/s | RSS MiB | Cold ms | Binary MiB |
|---|---|---:|---:|---:|---:|---:|---:|
| axum | browse | 0.57 | 1.32 | 402 | 13.3 | 44.3 | 6.54 |
| axum | read | 0.54 | 1.26 | 401 | 13.3 | 44.3 | 6.54 |
| axum | write | 1.36 | 2.44 | 101 | 13.3 | 44.3 | 6.54 |
| axum | sign-in | 0.57 | 1.40 | 20 | 13.3 | 44.3 | 6.54 |
| axum | upload | 5.75 | 30.05 | 8 | 13.3 | 44.3 | 6.54 |
| iron | browse | 0.62 | 1.52 | 402 | 12.2 | 46.7 | 7.97 |
| iron | read | 0.58 | 1.51 | 403 | 12.2 | 46.7 | 7.97 |
| iron | write | 1.44 | 3.40 | 101 | 12.2 | 46.7 | 7.97 |
| iron | sign-in | 0.69 | 1.80 | 20 | 12.2 | 46.7 | 7.97 |
| iron | upload | 7.24 | 32.56 | 8 | 12.2 | 46.7 | 7.97 |
| rails | browse | 111.35 | 194.03 | 227 | 195.5 | 9019.2 | 47.74 |
| rails | read | 48.10 | 70.76 | 317 | 195.5 | 9019.2 | 47.74 |
| rails | write | 11.12 | 35.39 | 100 | 195.5 | 9019.2 | 47.74 |
| rails | sign-in | 11.72 | 19.43 | 20 | 195.5 | 9019.2 | 47.74 |
| rails | upload | 31.55 | 65.49 | 8 | 195.5 | 9019.2 | 47.74 |

The offered rates were 400/s for browse and read, 100/s for write, 20/s for
sign-in and 8/s for upload. `req/s` is the rate each server actually completed
under that load, not a maximum-capacity measurement.

Rails `binary_kind` is `app+interpreter+gems`: the 47.74 MiB is the Ruby
executable, standard library, required gem directories and app source. The
iron and axum values are single release executables.

## Setup steps in the result

- All apps: create the fixture database with
  `bun benchmarks/frameworks/fixture/prepare.mjs`.
- iron: build the release binary, then run it with `FIXTURE_DB`, `UPLOAD_DIR`
  and `PORT`.
- axum: build the release binary, then run it with the same three variables.
- Rails: run `benchmarks/frameworks/apps/rails/setup.sh`, prepare the database,
  then start `ruby -S rackup -q -E production -s puma ... config.ru` with the
  same variables plus `SECRET_KEY_BASE` and `RAILS_ENV=production`.

## Evidence

- `2026-12-13-frameworks.json`: schema-valid summary.
- `2026-12-13-frameworks-raw.json`: per-request latency samples, all trials,
  process commands, cold starts, peak RSS, upload counts and server logs. Its
  database and upload paths are temporary and were removed after the run.

## Limits

The result is from one Windows host. The load process and server share the
CPU. Puma runs as one process with five threads, not a multi-worker cluster.
The fixture has only 20 posts, one user and one 1 MiB upload. Do not treat any
row as a general framework claim.
