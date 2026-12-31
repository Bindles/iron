# Adopting hot reload

This pack is for a Rust HTTP service that wants a fast edit loop without
restarting its process. It covers the generic `hotreload` CLI and the
framework-specific `iron dev` path.

Status: the guide and the two in-repo fixtures exist. No external project has
adopted it yet, so the H17 "two external repos" part is still open.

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

The host owns the listener, the Tokio runtime and the sockets. The worker owns
its router and application state. A reload builds a new library and swaps the
handler. Requests that started on the old generation finish there.

For a non-Axum worker, see `examples/hot-reload/hyper-guest`. It adapts a Tower
service with Hyper request and response values through
`hotreload::export_handler!`.

## 3. Run it

A project can keep its settings in `hotreload.toml` and start with one command:

```toml
# hotreload.toml — paths are relative to this file
manifest = "examples/hot-reload/guest/Cargo.toml"
package = "hotreload-demo-guest"
watch = ["Cargo.toml", "src"]
refresh = ["views", "public"]
bind = "127.0.0.1:3100"
health_path = "/health"
max_generations = 8
poll_ms = 16
settle_ms = 50
```

```bash
hotreload --config hotreload.toml
```

When `--manifest` and `--library` are absent, `hotreload` also discovers
`hotreload.toml` in the current directory. CLI flags override config values; a
CLI `--watch`, `--refresh` or `--css` list replaces the config list. Config
errors start with a named `config-<name>:` code, such as `config-unknown-key`
or `config-missing-package`.

The config also accepts `library`, `build_command` (runs a shell command in the
config directory and expects the `library` path as its output), `host`/`port`,
`profile = "dev" | "release"`, `worker_manifest`, `health_method`,
`health_timeout_ms`, `health_retries`, `canary`, `restart_on_cap`,
`drain_warn_ms`, `drain_kill_ms` and `open`.

Without a config file the equivalent explicit command is:

```bash
hotreload \
  --manifest examples/hot-reload/guest/Cargo.toml \
  --package hotreload-demo-guest
```

Create a new worker project with:

```bash
hotreload init my-worker
cd my-worker
./smoke.sh
hotreload --config hotreload.toml
```

`hotreload init` writes `hotreload.toml`, a dependency-free `cdylib` worker
with the C ABI exports, `worker.json`, and `smoke.sh`. Edit `BODY` in
`src/lib.rs` and save to see the swap. The generated project does not copy
build output into the host or open a browser window.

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

## 4b. Run the shared worker test kit

Before publishing a worker, run the black-box kit on the built `cdylib`:

```bash
cargo build -p hotreload-cli --bin hotreload-kit
./target/debug/hotreload-kit path/to/worker.dll --label MyWorker --probe /health
```

The kit checks the ABI, protocol, optional manifest, handler call, error
mapping, stream rules, reload lifecycle, optional warm/shutdown hooks and the
artifact size budget. Exit 0 means every check passed. `bash
scripts/hot-reload-kit.sh` runs all six in-repo fixtures. See
[`HOT_RELOAD_KIT.md`](HOT_RELOAD_KIT.md) for the contract, size budgets,
limits and the current compatibility table.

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
- [ ] Status JSON and `x-iron-artifact-identity` show the fixed
      `fnv1a-64:<hash>:<length>` identity; an in-place artifact rewrite returns
      `artifact-changed-in-place` instead of serving unknown bytes.
- [ ] The first request after a swap returns the new body.
- [ ] A compile error leaves the old body serving and shows the overlay.
- [ ] A template or asset edit reaches the browser with `--refresh`.
- [ ] The CI job builds two worker generations and proves the second one
      serves after a swap; the in-repo `tower_hyper_guest` test is the model.
- [ ] The project config lists every watched path and no build output.
- [ ] The project does not use hot reload in production.

Inline-safe replay: keep GET/HEAD handlers idempotent; replay omits query
strings, headers and bodies, and only the local host CLI replays.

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
`hotreload` test job has not run yet. The browser gate was also run locally on
Windows only.
