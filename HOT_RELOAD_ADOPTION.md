# Adopting hot reload

This pack is for a Rust HTTP service that wants a fast edit loop without
restarting its process. It covers the generic `hotreload` CLI and the
framework-specific `iron dev` path.

Status: the guide, the two in-repo fixtures, `hotreload.toml` config support
and the `hotreload init` scaffold exist. No external project has adopted it
yet, so the H17 "two external repos" part is still open.

## 1. Install

From a checkout of this repository:

```bash
cargo install --path crates/hotreload-cli --bin hotreload --locked
```

From the repository URL:

```bash
cargo install --git https://github.com/Bindles/iron hotreload-cli --bin hotreload --locked
```

The binary is named `hotreload`. The library package is `hotreload-cabi`; the
library is imported as `hotreload`.

For an iron application, use the CLI you already have:

```bash
cargo install --path crates/iron-cli --bin iron --locked
iron dev --refresh
```

`iron dev` is the shortest path for an iron app. The generic `hotreload` host is
for an Axum, Hyper/Tower, C or other worker that exports the protocol.

## 2. Make a worker

A reloadable worker is a `cdylib` with one handler and the exported symbols.
For an Axum router:

```toml
# Cargo.toml
[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
axum = "0.8"
hotreload-axum = { version = "0.1", default-features = false }
```

```rust
// src/lib.rs
use axum::{routing::get, Router};

fn app() -> Router {
    Router::new().route("/", get(|| async { "hello" }))
}

hotreload_axum::export!(app());
```

A worker may also publish an optional manifest with routes, a read-only health
path, migration names and capability flags:

```rust
use hotreload_axum::hotreload::{ManifestHealth, ManifestRoute, WorkerManifest};

hotreload_axum::export!(
    app(),
    manifest = WorkerManifest {
        schema_version: 1,
        routes: vec![ManifestRoute::new("GET", "/")],
        health: Some(ManifestHealth::get("/health")),
        migrations: Vec::new(),
        capabilities: Default::default(),
    }
);
```

The same JSON can be exported under the `hot_reload_manifest` C symbol by any
language; see `crates/hotreload/include/hotreload.h`. `export_handler!` accepts
the same `manifest = ...` argument, and `hotreload::export_manifest!(json:
"...")` publishes hand-written JSON for a non-Rust worker. Without a manifest
the old behavior is unchanged. A malformed manifest refuses the load with a
named error, and the previous generation keeps serving.

The host owns the listener, the Tokio runtime and the sockets. The worker owns
its router and application state. A reload builds a new library and swaps the
handler. Requests that started on the old generation finish there. A
route-table-only change can use `hotreload_axum::routes::RouteTable` with
`guest::route_handlers` and `guest::swap_route_table` to replace the table in a
built router without rebuilding it (`591f998b`).

For an iron worker, register controllers without compiled routes
(`Application::register_controller`) and load `routes.iron` with
`Application::apply_routes_data`. A route edit swaps the live table with no
compile or plugin generation; a malformed file returns an error and the old
table keeps serving (`3073d93d`).

For a non-Axum worker, see `examples/hot-reload/hyper-guest`. It adapts a Tower
service with Hyper request and response values through
`hotreload::export_handler!`.

## 3. Run it

```bash
hotreload \
  --manifest examples/hot-reload/guest/Cargo.toml \
  --package hotreload-demo-guest
```

The first build finishes before the server binds. Later source or manifest
changes rebuild and swap. A failed build keeps the old generation serving.
Add template and asset paths when the worker serves files:

```bash
hotreload \
  --manifest examples/hot-reload/guest/Cargo.toml \
  --package hotreload-demo-guest \
  --refresh views --refresh public
```

A `--refresh` change reloads the browser without rebuilding Rust. Use
`--css public` with a host that calls the stylesheet lane, or `iron dev
--refresh` for the built-in CSS swap. The generic CLI's `--refresh` is a full
page reload.

### Config file: hotreload.toml

Put the worker settings in `hotreload.toml` and start the host with one
command:

```toml
# hotreload.toml
manifest = "worker/Cargo.toml"
package = "my-worker"
bind = "127.0.0.1:3000"
health_path = "/health"
markup = ["views"]
css = ["public/app.css"]
refresh = ["public/images"]
max_generations = 64
```

```bash
hotreload
```

The host reads `./hotreload.toml` when it exists, else a `hotreload.toml` next
to the worker manifest or library. `hotreload --config <path>` selects one
file explicitly; a missing file is an error. The file is a flat TOML subset
with one `key = value` line per key: a string, a non-negative integer, `true`
or `false`, or a single-line array of strings. Keys are the long flag names
with underscores:

| Keys | Meaning |
|---|---|
| `manifest`, `package`, `library` | worker build input |
| `watch`, `refresh`, `css`, `markup` | rebuild and browser-lane paths |
| `bind`, `profile`, `open`, `poll_ms` | listener and loop |
| `health_path`, `health_method`, `health_timeout_ms`, `health_retries` | health gate |
| `canary`, `test_window`, `test_window_ms`, `test_window_requests`, `test_window_failures` | rollout safeguards |
| `max_generations`, `drain_warn_ms`, `drain_kill_ms`, `trace_file` | limits and trace |
| `build_command` | custom build command with `library` |

Paths in the file resolve from the folder that holds `hotreload.toml`.
Command-line flags override config values, and a command-line list replaces
the config list for the same lane. Errors name the file, the line and the
key, such as `hotreload.toml: line 4: unknown key "wotch"`; table headers are
refused. The in-repo fixture is
`examples/hot-reload/guest/hotreload.toml`.

For a non-Cargo worker, set `library` and `build_command`. The host runs the
command in the config folder on every change and loads the library path the
command writes:

```toml
library = "target/debug/libmy_worker.so"   # .dll on Windows
build_command = "cargo build --manifest-path worker/Cargo.toml --lib"
watch = ["worker/Cargo.toml", "worker/src"]
```

A command that fails keeps the old generation and shows its output in the
overlay. A successful command that writes no library is a named error.

### Start from a scaffold

```bash
hotreload init my-app --hotreload-path /path/to/iron/crates
cd my-app
hotreload
```

`hotreload init [DIR]` writes `hotreload.toml`, `worker/Cargo.toml`,
`worker/src/lib.rs` (an Axum `cdylib` serving `/` and `/health` with a worker
manifest), `smoke.mjs` and `README.md`. It refuses to overwrite an existing
file. Without `--hotreload-path`, the worker depends on the published
`hotreload-axum = "1.0.0"`; with it, the dependency points at the
`hotreload-axum` crate in that checkout. `node smoke.mjs` starts the host,
checks generation one, edits `worker/src/lib.rs`, waits for generation two,
restores the file and stops the host. Pass `--hotreload <path>` when the
binary is not on `PATH`.

### Optional safeguards

The simple command above needs no extra flags. For projects that want the
safer development loop, the generic host exposes the framework-neutral
hotspike safeguards without tying the worker to iron:

```bash
hotreload \
  --manifest examples/hot-reload/guest/Cargo.toml \
  --package hotreload-demo-guest \
  --health-path /health \
  --health-timeout-ms 2000 \
  --canary \
  --test-window-ms 2000 \
  --test-window-requests 5 \
  --max-generations 64 \
  --drain-warn-ms 10000 \
  --drain-kill-ms 120000
```

* **Health gate:** `--health-path <absolute-path>` probes the candidate's own
  handler with `GET` (or `HEAD` with `--health-method HEAD`) before it is
  published. Non-2xx, errors and timeouts fail closed: the old generation
  keeps serving and the journal says `quarantined`. Tune one attempt with
  `--health-timeout-ms` and add `--health-retries` for transient failures. A
  manifest `health` probe wins over `--health-path`; when the manifest has no
  health block the host path is the fallback. The timeout and retries still
  come from the host flags.
* **Canary:** `--canary` loads a rebuild as a canary. Normal traffic stays on
  the old generation; test the candidate with `X-HotReload-Canary: 1`. Run
  `curl -X POST http://127.0.0.1:3000/__hotreload/canary/promote` to make it
  primary, or `.../rollback` to discard it. A failed promotion health check
  keeps the canary in place and leaves the primary serving.
* **Test window and automatic rollback:** `--test-window` keeps the previous
  generation ready for 5 s and 3 requests by default. Use `--test-window-ms`
  and/or `--test-window-requests` for an explicit window, and
  `--test-window-failures` to allow more than one failure before rollback
  (default 1). A caught panic, worker error or HTTP 5xx on normal traffic
  atomically restores the old generation, marks the candidate `quarantined`,
  and journals the reason with `rollbacks` and `test_window_rollbacks`
  incremented. Clean expiry releases the old generation through the normal
  drain path; in-flight requests and streams keep their generation pinned.
  Canary promotion starts the same window after its health check. The panic
  contract covers panics caught by the worker boundary; a foreign abort still
  needs the restart supervisor (exit code `75`).
* **Worker manifest:** export the optional C ABI symbol `hot_reload_manifest`
  returning UTF-8 JSON (`schema_version: 1`, `routes`, `health`, `migrations`,
  `capabilities`). Rust workers can use `hotreload::export_manifest!` or the
  `manifest = ...` arm of `export_handler!` and `hotreload_axum::export!`.
  Status records `manifest_present`, `manifest_schema_version`, `capabilities`,
  `route_paths` and the manifest route paths in browser status. A malformed
  manifest refuses the load with a named error and calls
  `hot_reload_shutdown` when present; the previous generation keeps serving.
  Workers without the symbol still reload.
* **Route warnings:** manifest routes use `METHOD /path` lines (for example
  `GET /users/:id`). Otherwise the legacy `hot_reload_routes` export is used as
  a fallback. Status records the sorted listing and fingerprint, and names
  added or removed routes when a generation changes them.
* **Client route scoping:** the CLI passes the primary generation's route paths
  to `LiveReload::with_route_provider`, so `status.paths` carries the manifest
  routes and the browser `skipForRoute` check works for every adapter. Explicit
  `markup_paths` calls still override the scope.
* **Journal and status:** `GET /__hotreload/status` merges the versioned
  journal fields (and keeps the full copy under `journal`), while
  `GET /__hotreload/journal` returns it alone. `hotreload status [--url
  http://127.0.0.1:3000] [--json]` prints it from a terminal. The schema
  (`schema_version: 1`) covers generation, state, failure reason
  (`failure_reason`, with `last_error` as an alias), health result, route
  diff, canary state, loaded/live/pinned generation counts, cap, in-flight
  requests, drain state (`clear`, `draining`, `warning`, `restart_required`),
  test window state and counts (`test_window_*`), manifest capabilities and
  route paths, migration names declared by the manifest, artifact identity
  (`artifact_hash_algorithm`, `artifact_identity` and
  `canary_artifact_identity`), and recent events.
* **Artifact identity and rewrite policy:** the fixed
  `hotreload-content-hash-v1` identity is `<hash>:<length>` and is stable for
  the same bytes across Rust versions. The generic host sets
  `LiveReload::with_artifact_provider`, which adds `X-HotReload-Artifact` to
  responses. A builder must replace its output path (rename), not rewrite it in
  place. On Unix a same-size in-place rewrite or metadata change is detected by
  the source snapshot; the staged name is removed and the load fails with the
  named `artifact-changed-in-place` error. On Windows an in-place write to a
  loaded DLL is denied, size, mtime and creation time are checked around
  staging and on load, and the staged bytes are compared with the recorded
  hash to cover a same-size rewrite inside one clock tick. The hard-link fast path is unchanged; a copy fallback
  contains its own bytes.
* **Drain bound:** in-flight requests pin their generation. The host warns
  once after `--drain-warn-ms` and exits with code `75` after
  `--drain-kill-ms` so a supervisor can restart it instead of hanging. Use
  `0` to disable a bound.
* **Generation cap:** `--max-generations` stops loading at the cap (startup,
  canaries and quarantined attempts count), records `restart_required`, and
  exits with code `75`; the default is 128 on Linux/macOS and unlimited
  elsewhere.

A supervisor that sees exit code `75` should restart the host with the same
command. In Rust, the same controls are `ReloadPolicy`, `HealthGate`,
`Reloader::open_with_policy`, `reload_from_outcome`, `promote_canary`,
`rollback_canary`, `journal`, `journal_json` and `check_drain`.

## 4. Migrate from cargo-watch

| cargo-watch | hotreload | Notes |
|---|---|---|
| `cargo watch -x run` | `hotreload --manifest Cargo.toml --package app` | The listener stays open; no process restart. |
| `-w src -w Cargo.toml` | `--watch src --watch Cargo.toml` | The default watches the package's `src/` and manifest. |
| `-i target -i .git` | no flag | Only listed paths are watched, so leave build output out of the list. |
| `-c` clear screen | no equivalent | Host output is a stream; use your terminal's clear. |
| `--why` | no equivalent | A change prints the path count and the build result. |
| `-s 'cargo test'` | no equivalent | Use a separate test runner. |
| template edit restarts | `--refresh views` | No rebuild and no lost process state. |
| stylesheet edit reloads | `--css public` / `iron dev` | The client rewrites the link and keeps the page object. |

`cargo-watch` supervises a process. `hotreload` keeps one long-lived host and
replaces a library inside it. That difference is the feature: in-flight
requests finish, the port does not change, and a compile error does not take
the page down.

## 5. Compare the options

| Tool | What it reloads | Keeps the listener | Browser refresh | Compile error keeps serving |
|---|---|---:|---:|---:|
| `hotreload` | a worker `cdylib` generation | yes | yes | yes |
| `iron dev` | iron app, templates and CSS | yes | yes | yes |
| `cargo-watch` | the whole process | no | no | no |
| `bacon` | test and check runs, not a server | no | no | n/a |
| `hot-lib-reloader` | a library for desktop development | n/a | no | varies |
| a framework dev server | that framework only | yes | varies | varies |

This table is about shape, not a speed claim. Measure on your machine with the
commands in `HOT_RELOAD.md`; the swap number excludes Cargo, and the full edit
latency includes it.

## 6. Acceptance for an external project

Use this checklist before you call an adoption done:

- [ ] `cargo install --git https://github.com/Bindles/iron hotreload-cli --bin hotreload --locked`
      succeeds, or a path install succeeds inside a checkout of this repository.
- [ ] The worker declares `crate-type = ["cdylib"]`.
- [ ] The first request after a swap returns the new body.
- [ ] `hotreload status` shows `artifact_identity` (and
      `artifact_hash_algorithm: hotreload-content-hash-v1`), and a response
      carries `X-HotReload-Artifact` when the host uses `LiveReload`.
- [ ] The builder replaces the artifact path rather than rewriting it in place;
      an in-place rewrite must fail with `artifact-changed-in-place`, never
      serve changed bytes.
- [ ] A compile error leaves the old body serving and shows the overlay.
- [ ] Optional: add `--health-path` and/or `--canary` if the app has a cheap
      read-only health route; check `hotreload status` for the journal and
      `state: serving` after a reload.
- [ ] A template or asset edit reaches the browser with `--refresh`.
- [ ] The CI job builds two worker generations and proves the second one
      serves after a swap; the in-repo `tower_hyper_guest` test is the model.
- [ ] The project reads its settings from `hotreload.toml` (or was created by
      `hotreload init`) and lists every watched path and no build output.
- [ ] The project does not use hot reload in production.

Add a small `hotreload.toml`-style command to the project README rather than a
long shell script. Keep the manifest and package names explicit.

## 7. External projects

No external repository is listed yet. The card is not complete until two
projects publish:

1. Their worker manifest and `hotreload` command.
2. A CI job that builds and serves the worker after one swap.
3. A link to the job result.

The in-repo fixtures are evidence for the adapter, not external adoption:
`examples/hot-reload/guest` (Axum) and `examples/hot-reload/hyper-guest`
(Hyper/Tower). Use them as templates, then replace the package name and routes.

## Limits

Hot reload is a development tool. It is not a production deployment model. A
new generation starts with fresh application state; a database pool or a
telemetry client must be owned outside the worker if it must survive. The v2
stream covers server push, not full-duplex WebSocket messages or streamed
request bodies. The CI bench matrix passed on Linux, macOS and Windows at
commit `a4c4245`
([run 48988469685](https://github.com/Bindles/iron/actions/runs/48988469685)),
but this pack transcribes the Windows numbers it measured. The dedicated
`hotreload` test job runs on `ubuntu-latest` and `macos-latest` in CI, and the
Browser gate workflow runs the browser gate; both passed in live CI at commit
`f4d513c` (CI run `50629977150`; Browser gate run `50629977142`).
