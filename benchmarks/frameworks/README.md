# Cross-framework scoreboard

One fixture application, implemented on iron, Rails and axum, measured on the
same host with the same SQLite data. The fixture and harness are here; the
measured result and its raw samples are in `benchmarks/results/`.

This is a descriptive table, not a ranking. It does not declare a winner.

## One command

```sh
bun benchmarks/frameworks/run.mjs --run
```

This command:

1. builds the two Rust fixture binaries with Cargo;
2. creates one SQLite template from `fixture/schema.sql` and copies it for each
   framework;
3. starts one server at a time on `127.0.0.1`, with its own port, database and
   upload directory;
4. warms each route, then starts `load-worker.mjs` as a separate process;
5. runs three trials of every workload at a fixed open-loop rate;
6. writes the raw samples, writes a schema-valid summary, validates it and
   prints the table.

The runner needs Bun because it uses `bun:sqlite`. It also needs Cargo/Rust,
Ruby 4.0.6 and the Rails gems described below. Add `--skip-build` to reuse the
release binaries. The run takes a few minutes; most of that is the Rails boot
and the 1 MiB upload trials.

Outputs:

- `benchmarks/results/2026-12-13-frameworks.json`: summary;
- `benchmarks/results/2026-12-13-frameworks-raw.json`: commands, cold starts,
  peak RSS, every raw latency sample, status codes and server logs. The
  database and upload paths in it are temporary and are removed after the run.

## Fixture

The fixture name is `crud-auth-upload-v1`; the full contract is in
[`fixture/README.md`](fixture/README.md). All apps implement:

| Route | Workload | What happens |
|---|---|---|
| `GET /posts` | `browse` | Session cookie and CSRF token, 20-row query, HTML |
| `GET /posts/7` | `read` | One-row query, HTML |
| `POST /posts` | `write` | Session + CSRF check, validation, insert, `303` |
| `POST /sign-in` | `sign-in` | SHA-256 password check, session rotation, `303` |
| `POST /uploads` | `upload` | Session + CSRF check, 1 MiB multipart write, `303` |

All apps start from the same 20 seeded posts and the same
`bench@example.com` / `fixture-password` user. The password is stored as a
SHA-256 digest so all three implementations use the same check. Every server
gets its own copy of the database, so writes from one app cannot change
another app's page.

## Applications

| Directory | Stack | Server |
|---|---|---|
| `apps/iron` | iron controllers, sessions, CSRF, multipart and SQLite ORM | iron release binary |
| `apps/axum` | axum 0.8, rusqlite, in-memory sessions and CSRF | axum release binary |
| `apps/rails` | Rails 8.1 ActionController, ActiveRecord, ERB | Puma through Rack |

The app READMEs contain the minimal local commands. The same steps are stored
in each framework's `setup_steps` array in the result. The Rails step includes
its setup script, database preparation and start command.

### Rails setup on this host

```sh
bash benchmarks/frameworks/apps/rails/setup.sh
bun benchmarks/frameworks/fixture/prepare.mjs /absolute/fixture.sqlite3
cd benchmarks/frameworks/apps/rails
FIXTURE_DB=/absolute/fixture.sqlite3 UPLOAD_DIR=/absolute/uploads \
  SECRET_KEY_BASE=replace-with-a-long-secret RAILS_ENV=production \
  ruby -S rackup -q -E production -s puma -o 127.0.0.1 -p 4407 config.ru
```

Puma 8.2.0 is the server. It was built on this Windows host with the WinLibs
MinGW toolchain. A host without a Ruby DevKit needs a Puma build environment
or a Linux container. Puma runs as one process with its default five threads;
it has no TLS, proxy or compression.

The runner uses Rails' real routing, controllers, ActiveRecord, sessions,
CSRF protection and multipart parser, so the fixture behavior is comparable.

## Metrics and fairness

| Metric | Definition |
|---|---|
| `p50_ms`, `p99_ms` | Successful-request latency percentiles in one trial; the summary uses the median of three trials |
| `requests_per_second` | Successful requests divided by the trial's wall time under the offered rate |
| `rss_mb` | Peak working set of the server process after all trials |
| `cold_start_ms` | Process spawn to the first `200 ok` from `/health` |
| `binary_bytes` | Release artifact; see `binary_kind` |
| `deploy_steps` | Number of entries in `setup_steps` |

`binary_kind` is `executable` for iron and axum. For Rails it is
`app+interpreter+gems`: the measured value is the Ruby executable, Ruby
standard library, required gem directories and the Rails app source. It is not
a single-file binary, and it does not include OS libraries.

Rules used for the run:

- one host, one CPU, one local loopback network path;
- release builds for Rust, production Rails environment on Puma;
- same SQLite schema, seed and 1 MiB upload on every app;
- at least three trials per workload, median values in the summary;
- open-loop offered rates of 400/s browse, 400/s read, 100/s write, 20/s
  sign-in and 8/s upload;
- no TLS, proxy or compression;
- one server process at a time, with a separate load process;
- raw samples saved next to the summary.

Throughput is the rate the server actually completed under that fixed offered
load, not a measured maximum. When a server cannot keep up, its p50/p99 include
the queue and its `requests_per_second` falls below the offered rate. This is
why the Rails browse and read rows are below 400 req/s.

## Validate existing results

The original validator mode is still available:

```sh
bun benchmarks/frameworks/run.mjs benchmarks/frameworks/example-results.json
```

It validates one or more result files and prints the table without running a
server. Example data prints a warning. A malformed file prints every error and
exits with status 1. The schema is `result.schema.json`.

## Limits

- Only this Windows host was measured. The result is not a Linux or container
  result.
- Puma is a native extension. This result uses the Puma build made with the
  WinLibs MinGW toolchain on this host; a host without that toolchain cannot
  reproduce it with the Rails setup script alone.
- The load driver is a separate process on the same machine, not a remote
  client. Client and server share the CPU.
- The fixed offered rates measure behavior under that load; they do not find
  the maximum throughput of any framework.
- Binary size for Rails is a runtime bundle, not a single executable.
- The fixture is intentionally small: 20 posts, one user, one upload. It is
  not a real application workload.
