# Hot reload without restarting the process

`hotreload` is the framework-neutral part of iron's generation seam, extracted
so an Axum service, iron itself, a Laravel-Rust application or another Rust
server can share one reloading host. The package is `hotreload-cabi`; its
library is imported as `hotreload`.

It is not a template watcher and not a process supervisor. A running host keeps
its listener, Tokio runtime and sockets; a worker `cdylib` is rebuilt and
loaded as a new *generation*. Requests started on the old generation finish
there, and the old library unloads only after its last request is done.

```text
          host process                              worker cdylib
  ┌──────────────────────────┐              ┌──────────────────────────┐
  │ listener / async runtime │              │ Axum Router or handler   │
  │ Reloader (Arc<Generation>)│  JSON bytes  │ protocol::Request        │
  │  ├─ current generation   │ ───────────► │      │                   │
  │  └─ old generation       │ ◄─────────── │ protocol::Response       │
  │ CargoBuilder + Watcher   │              │ own allocator + free()   │
  └──────────────────────────┘              └──────────────────────────┘
```

The boundary is four C symbols plus a versioned JSON envelope. No `Router`,
`String`, `Vec`, `AppState` or Rust trait object crosses the dynamic-library
edge. A wrong C-ABI magic or wire version is a refused load rather than
undefined behaviour; a different Rust compiler is not a mismatch, because no
Rust ABI crosses that edge.

## The crates

| Crate | Role |
|---|---|
| [`abi-fingerprint`](crates/abi-fingerprint) | compiler provenance and feature-set hashing for iron's in-process dynamic adapter |
| [`hotreload-cabi`](crates/hotreload) | protocol, guest exports, loader, atomic `Reloader`, cargo builder, content watcher (imported as `hotreload`) |
| [`hotreload-axum`](crates/hotreload-axum) | Axum fallback service and `export!` macro for a worker `Router` |
| [`hotreload-cli`](crates/hotreload-cli) | the `hotreload` server: build, watch and serve any worker without a bespoke host |

The flagship demo is [`examples/hot-reload`](examples/hot-reload): a host
package and a guest package. Run it with:

```bash
cargo run -p hotreload-demo-host
```

Then edit `examples/hot-reload/guest/src/lib.rs`; the page refreshes after the
swap. A failed build keeps the previous generation serving; the listener is
never rebound.

The generic command needs only a worker manifest and package:

```bash
cargo run -p hotreload-cli -- \
  --manifest examples/hot-reload/guest/Cargo.toml \
  --package hotreload-demo-guest
```

It watches the worker's `src/` and manifest by default, builds the first
generation before binding `127.0.0.1:3000`, and swaps later builds. `--bind`,
`--release`, `--open`, `--poll`, repeatable `--watch` paths and repeatable
`--refresh` paths cover the usual development cases. `--refresh` is for
templates and assets: it wakes the browser without rebuilding the worker. The host does not know which
framework produced the worker: Axum, iron and any handler compiled against the
protocol are the same four symbols.

For an externally built worker, including a C library, use `--library` and
watch the artifact (or the source tree an external build writes from):

```bash
cargo run -p hotreload-cli -- \
  --library target/debug/libguest.so \
  --watch target/debug/libguest.so
```

`--library` loads the first copy before binding; each content change reloads
the new bytes. It does not require Cargo, `--manifest` or `--package`. Point
`--watch` at the artifact, not only at the source: an external build may write
the source before it writes the library, and the artifact is the thing the
host can actually load.

### Browser refresh and build feedback, for every worker served by the CLI

The generic CLI host injects one client into HTML responses. The client opens
an EventSource on `/__hotreload/events`, and the host pushes the build state.
A successful generation swap or a `--refresh` change reloads the page. A
failed build leaves the old page and old generation alone, so the browser never
refreshes into a compile error. The compiler error appears in an overlay
instead, and the old page keeps serving. JSON, worker event streams, compressed
and empty responses are untouched. A page with a Content-Security-Policy is
refreshed without disabling it: when the policy already allows both the client
and the two host connections, it is left byte-for-byte unchanged. Otherwise
the only additions are one SHA-256 hash for exactly that client and one
`connect-src` path each for the push stream and its fallback status poll, and
only where the existing policy lacks them. It never adds `'unsafe-inline'` to a
stricter policy, a host wildcard or a whole origin. A CSP that contains a comma
(a policy list, or a URL with a comma) and a sandbox without both
`allow-scripts` and `allow-same-origin` are left alone, so those pages need a
manual refresh. HTML with no `Content-Length`, such as a chunked streaming
page, is also left alone. The worker implements nothing, and the page does not
need a framework integration. If EventSource is unavailable or keeps failing,
the client falls back to the 500 ms status poll.

The four host routes are reserved:

| Path | Response |
|---|---|
| `GET /__hotreload/state` | the reload counter as plain text, `Cache-Control: no-store` |
| `GET /__hotreload/status` | JSON build state, `Cache-Control: no-store` |
| `GET /__hotreload/events` | build state as Server-Sent Events, `text/event-stream`, `Cache-Control: no-store` |
| `GET /__hotreload.js` | the refresh client, `Cache-Control: no-store` |

The status object is stable:

```json
{"generation":3,"building":false,"error":null,"last_build_ms":412,"mode":"reload"}
```

`generation` changes only after a successful swap, a refresh-path change or a
stylesheet refresh. `mode` is `reload` or `styles`; `styles` asks the client to
rewrite same-origin stylesheet links with the new generation instead of
reloading. A full reload also restores the scroll position through
`sessionStorage`. `building` is true while Cargo or the loader is working.
`error` is the
compiler or loader message, capped at 16 KiB, or `null`. `last_build_ms` is the
last successful build time. The overlay writes the error with `textContent`, so
a compiler message cannot inject HTML, and it has Copy, Dismiss and Escape
controls. A page whose Content-Security-Policy forbids scripts or a same-origin
context (a sandbox without `allow-scripts` and `allow-same-origin`) still gets
no script and no overlay; that is deliberate. A strict policy that allows the
hashed client can block the overlay's inline styling, so the error text may
appear unstyled; the page still refreshes after a successful build.

This is a one-way Server-Sent Events stream, not a WebSocket: it matches the
direction of the data, the browser reconnects by itself, and the worker still
implements nothing. The fallback poll sends one small request every 500 ms only
when EventSource is absent or failing. The generation swap itself is atomic;
the refresh is a developer convenience and never runs in a production host.

A template or asset change should not rebuild Rust. Give the host a separate
refresh path:

```bash
cargo run -p hotreload-cli -- \
  --manifest examples/hot-reload/guest/Cargo.toml \
  --package hotreload-demo-guest \
  --refresh views --refresh public
```

Any content change under those paths increments the reload counter and
refreshes the page. The worker keeps running and no generation is swapped.
The generic CLI does not yet distinguish a stylesheet; `iron dev --refresh`
does, and a custom host calls `LiveReload::styles`. The CLI CSS lane is a next
card on the roadmap board at `site/public/tasks.html`. This is the generic
equivalent of Laravel Rust's template refresh, and it is not tied to Axum or to
a particular template language.

### Swap benchmark

The repeatable benchmark measures the loader and the atomic replace, not
Cargo:

```bash
cargo bench -p hotreload-cabi --bench swap
```

It builds `examples/hot-reload/guest` once with the dev profile, warms up 10
swaps, then times 100 swaps. One swap stages a copy of the worker `cdylib`,
loads it, checks the ABI and protocol, replaces the current generation, and
unloads the old one. By default the swap is measured alone; the final request
proves the last generation serves, but its memory is not sampled. `--serve`
also serves one `GET /` after every swap, and `--serve-only` serves requests on
one generation without a swap. `--smoke` runs 3 swaps. The benchmark samples
the host's resident set after the warm-up, after every cycle and at the end.

Measured on 2026-12-11 in this worktree (no production claim):

| | |
|---|---|
| OS | Windows 11 Home 10.0.26300 |
| CPU | Intel Core i5-11400, 6 cores / 12 threads, 2.59 GHz |
| Memory | 16 GB |
| Rust | rustc 1.100.1 |
| Worker | example guest, dev `cdylib`, 31.5 MiB |
| Swaps | 100 after 10 warm-up |
| Swap p50 | 60.7 ms |
| Swap p95 | 72.3 ms |
| Swap max | 198.3 ms |
| Swap mean | 63.7 ms |
| Swap resident before / after | 6.1 MiB / 6.1 MiB |
| Swap resident delta | 0.00 MiB (0.0 KiB per swap) |
| Private commit | 1.1 MiB before and after |
| Serving generation (`--serve`) | 12.5 MiB after; +5.2 MiB over 100, about 53 KiB per generation |
| Full reload, small worker (browser check) | 2,575 ms first; 670 ms warm (Cargo + swap; `last_build_ms`) |
| Final request | HTTP 200 from the new generation |

The table is one run. Across five runs on this machine, p50 was 57.9–65.2 ms
and p95 was 62.3–72.3 ms; the max is more sensitive to scheduling. The
31.5 MiB artifact is mapped and demand-paged, so it is not 31.5 MiB resident;
the 6.1 MiB is the host's working set. Each swap copies the dev artifact to a
staging file, and that copy is part of the latency. The full-reload row is a
small temporary dev worker from a browser check, not the example guest; it
shows why the swap number is not the whole reload. Read `last_build_ms` from
`/__hotreload/status` for your own worker.

A generation that serves a request costs memory. With `--serve` (one request
after every swap), resident memory went from 7.3 MiB to 12.5 MiB over 100
generations: +5.2 MiB, or about 53 KiB per generation. Private commit went
from about 1.7 MiB to 8.1 MiB. The `--serve-only` run made 200 requests on one
generation (6.6 µs p50) and stayed at 6.8 MiB, so the growth is tied to each
new generation's first request, not to every request. The guest keeps its
handler and current-thread Tokio runtime in `OnceLock` statics; unloading the
library does not run their destructors, and that matches the measured
per-generation cost. The swap-only measurement is flat, so the loader and
replace path are not growing. Worker shutdown for that per-generation state is
still open; see the limits below.

These numbers are machine-dependent. Run the command on the machine that
matters; the p50 and the memory delta are the comparison values. Linux and
macOS have not been measured here. The benchmark has a memory reader for all
three platforms and prints `not available` if the OS exposes no value.

### Watch scan benchmark

The watcher runs a content scan before every reload. Its own benchmark uses a
temporary tree, warms the OS cache, then times 12 `Watcher::scan` calls:

```bash
cargo bench -p hotreload-cabi --bench scan
```

Two shapes show where the cost goes: 2,000 files of 2 KiB (directory and
per-file overhead) and 64 files of 512 KiB (hashing). The command prints p50,
p95, MiB/s and files/s, and removes the tree afterward.

Measured on 2026-12-11 in this worktree on the machine above (one representative
run, interleaved, warm cache; three runs spanned 7.0–7.7x and 12.7–14.6x):

| Tree | Before p50 | After p50 | Before MiB/s | After MiB/s | Gain |
|---|---:|---:|---:|---:|---:|
| 2,000 x 2 KiB (3.9 MiB) | 443.9 ms | 57.4 ms | 9.0 | 68.0 | 7.7x |
| 64 x 512 KiB (32 MiB) | 85.0 ms | 6.1 ms | 376.3 | 5,207.5 | 13.8x |

The benchmark includes the previous sequential scanner as a reference and
interleaves it with the current scanner on the same tree, so the ratio controls
for cache and filesystem state. Absolute times move with machine load; the
ratio is the stable result. The faster path walks each root once into a vector
and sorts it, and uses the file type that `read_dir` already returns. It hashes
files on a bounded worker set (up to 12; a scan with fewer than 16 files stays
on the calling thread), keeps the calling thread busy, reads each file in
128 KiB blocks so the hash runs on data still in cache, and mixes 32 bytes per
step in four lanes instead of one. Every byte is still read on every scan, so
the same-size rewrite guarantee does not change. `iron dev` uses the same block
mix and a reused read buffer in its own `ChangeStamp` scan; it is not part of
this benchmark. The small-file case is I/O-bound, so its gain depends on the
filesystem and antivirus; the large-file case is bounded by the copy and hash,
so it scales with cores and memory bandwidth.

### Reusable refresh for a custom Axum host

A host that does not use the CLI can add the same browser refresh and build
feedback with `hotreload-axum::LiveReload`:

```rust
use hotreload_axum::LiveReload;

let live = LiveReload::new();
let app = live.clone().wrap(app);
// After a successful reload or template refresh:
live.bump();
```

`wrap` adds `/__hotreload/state`, `/__hotreload/status`,
`/__hotreload/events`, `/__hotreload.js` and the HTML injection. It uses the
same conservative rules: no HEAD, non-HTML, compressed, empty, unknown-length
or oversized bodies. A CSP header or meta tag is parsed rather than skipped:
an already-permissive policy is unchanged, and a stricter one gains only the
client hash and narrow paths for the push stream and its fallback poll. The CLI
builds its router and wraps it with the same `LiveReload` layer, so a guard or
status fix lands once. A custom host calls `begin`, `success` and `failure`
around its own rebuild, `bump` after a template refresh, or `styles` after a
stylesheet-only change, and gets the same overlay as the CLI.

## Axum quick start

### 1. Worker crate

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
axum = "0.8"
hotreload-axum = { version = "0.1", default-features = false }
```

The worker must keep Rust's default `panic = "unwind"` (the crate refuses to
compile with `panic = "abort"`). That is what lets a failing handler return
status 2 instead of taking the host down.

```rust
use axum::{routing::get, Router};

fn app() -> Router {
    Router::new().route("/", get(|| async { "hello" }))
}

hotreload_axum::export!(app());
```

`export!` emits `hot_reload_abi`, `hot_reload_protocol`,
`hot_reload_dispatch` and `hot_reload_free`. The guest builds its own Tokio
runtime for async handlers; the host calls it from a blocking thread.

### 2. Host crate

```toml
[dependencies]
axum = "0.8"
hotreload = { package = "hotreload-cabi", version = "0.1" }
hotreload-axum = "0.1"
```

```rust
use std::sync::Arc;
use hotreload::{CargoBuilder, Reloader};
use hotreload_axum::HotReload;

let builder = CargoBuilder::new("guest/Cargo.toml", "guest");
let dylib = builder.build()?;
let reloader = Arc::new(Reloader::open(dylib)?);
let app = HotReload::new(reloader).into_router();
```

Host-owned routes can sit beside the generation:

```rust
let app = axum::Router::new()
    .route("/health", axum::routing::get(|| async { "ok" }))
    .merge(hotreload_axum::HotReload::new(reloader).into_router());
```

## iron

iron is Axum underneath, so the Axum adapter serves it without a special
iron-only dependency:

```rust
// guest/src/lib.rs
fn app() -> axum::Router {
    let mut app = iron::Application::new("blog");
    routes::draw(&mut app);
    app.build_router()
}

hotreload_axum::export!(app());
```

The host is the same `HotReload` service. This replaces the *router and
controllers* between generations. A caller that needs the database, view
engine and session store to survive should use iron's in-process
`AppServices`/`Application::from_services` seam instead; a dynamic library
cannot borrow those Rust values across the C boundary. The two seams are
complementary:

* `AppServices` keeps infrastructure alive **inside one process**.
* `hotreload` keeps a **listener and worker boundary** alive across a
  rebuilt library, with no Rust ABI crossing it.

## Other frameworks, including Laravel-Rust

The protocol is deliberately not Rust-specific: JSON with base64 bodies and a
`repr(C)` four-word buffer. A framework integration only has to:

1. Export `hot_reload_abi() -> u64` with the magic in
   `crates/hotreload/include/hotreload.h` (`hotreload::ABI_FINGERPRINT` in
   Rust).
2. Export `hot_reload_protocol() -> u32` with the protocol version.
3. Export `hot_reload_dispatch(ptr, len) -> Buffer`.
4. Export `hot_reload_free(Buffer)` that releases memory allocated by that
   worker.

For a synchronous framework, `hotreload::export_handler!` writes all four.
For an async framework, wrap its runtime in the handler as `hotreload-axum`
does. The C header gives the exact struct layout and status values; the test
suite compiles and loads a C worker when a C compiler is available, and fails
if a present compiler cannot build the fixture. Any language
that can produce a shared library and allocate a byte buffer can do the same;
the host only calls C symbols.

The buffer is `{ ptr, len, cap, status }`, four fields in that order; `status`
is 0 for a response, 1 for a bad request, 2 for a panic and 3 for an invalid
response. The worker owns the allocation and exports `hot_reload_free`.
The C worker conformance test is conditional on a C compiler being present; it
reports a skip rather than pretending the fixture ran when no compiler exists.

Laravel-Rust is therefore a candidate for an adapter, not a rewrite: if its
HTTP stack can build an Axum `Router`, use `hotreload-axum`; otherwise map its
request/response into `hotreload::protocol` and export the four functions.

## One host, every worker

The generic CLI host gives every worker four things without
framework-specific code: atomic generation swaps, in-flight request safety,
browser refresh for HTML, and a browser error overlay. The integration surface
stays small:

| Stack | Integration | Browser refresh |
|---|---|---|
| Axum | `hotreload-axum::export!(router)` | automatic through the CLI; `LiveReload` for a custom host |
| iron | Axum router export; keep `AppServices` in the host for database, sessions and views | `iron dev --refresh` proxies the child and injects; no injection without the flag |
| Laravel Rust | its Axum router, or a request/response bridge to `hotreload::protocol` | automatic through the CLI when the response is HTML |
| Tower/Hyper | map the request and response to the four-symbol protocol | automatic through the CLI when the response is HTML |
| C or another language | export the four functions from `include/hotreload.h` | automatic through the CLI when the response is HTML |

Automatic means eligible HTML, including a page with a Content-Security-Policy:
the policy is edited only where it does not already allow the client and both
host connections, and then only by one hash for that exact client and narrow
paths for the push stream and its fallback poll. The
refresh client is host-side, so a new adapter gets it when served by the CLI.
`iron dev --refresh` uses the same `LiveReload` handle in front of the supervised
child: the child gets a private loopback port, and the public address belongs to
the proxy. Without the flag there is no proxy and no injection. The next non-implemented steps are
deliberate: worker streaming and WebSocket upgrades need an ABI extension, and
host-owned auth rate-limit state needs a store contract before it can survive a
generation swap. None of those are hidden behind the current feature.

### Delivery plan

| Workstream | Scope | State |
|---|---|---|
| Host refresh | generation counter, SSE push, HTML injection, stylesheet swap, `--refresh`, CSP-scoped injection and body guards | landed |
| Build feedback | `/__hotreload/events` and `/__hotreload/status`, build timing, pushed error overlay | landed |
| Watch scan | one walk per root into a sorted vector, bounded parallel hashing, 128 KiB read blocks, four-lane mix; 7.0–7.7x/12.7–14.6x scan benchmark | landed |
| Browser state | scroll restore on a full reload; a style swap keeps form state and scroll | landed |
| Reusable adapter | `hotreload-axum::LiveReload` for custom Axum hosts | landed |
| iron dev | optional refresh proxy for the supervised child process; style-only refresh lane | landed |
| Framework adapters | tested Laravel Rust path and a Tower/Hyper example | next |
| Transport | worker streaming request bodies, worker SSE and WebSocket upgrades | later |
| Evidence | repeatable swap benchmark; Windows latency and memory published; per-generation first-request cost measured; Linux/macOS pending | partial |

Each workstream has a separate acceptance test. The host refresh and build
feedback lanes share only the status object; the reusable adapter has its own
router tests; the framework lanes do not change the ABI. That is what lets the
work land in parallel without a flag day.

Acceptance criteria for the landed lanes:

* A successful swap or `--refresh` change increments the generation exactly
  once and reloads an open HTML page.
* A stylesheet-only change increments the generation once with `mode: styles`;
  same-origin stylesheet links swap, the page does not reload, and form state
  and scroll survive. A page with no usable stylesheet falls back to a reload.
* A failed build keeps the old generation and shows the compiler error in the
  overlay; the page does not reload.
* A CSP page that already allows the client and both host connections is
  byte-for-byte unchanged; another policy gains only the client hash and the
  two host paths it actually lacks.
* A sandbox without `allow-scripts` and `allow-same-origin`, a comma-joined
  policy, a `HEAD` request, a compressed body, a `204` and a non-HTML body are
  byte-for-byte untouched.
* A custom Axum host can call `LiveReload::wrap`, `begin`, `success`,
  `failure`, `bump` and `styles` without the CLI.
* The status JSON is valid, escaped, capped at 16 KiB of error text and carries
  `mode`.
* `iron dev --refresh` forwards the path to the child and injects the client;
  without the flag the child response has no script. A `.css` change reaches
  the style lane; a `.css` plus `.js` change in one scan reloads the page.
* A template or non-CSS `public/` change bumps the generation without a restart;
  the page reloads and the child keeps serving. A stylesheet change swaps
  styles instead.
* A repeatable `cargo bench` reports swap p50, p95 and resident memory; the
  command, machine and numbers are in this file. The swap-only path is flat in
  memory; a generation that serves a request costs about 53 KiB until a worker
  shutdown path exists.
* The watcher scan benchmark reports p50, throughput and an interleaved
  reference ratio for small and large trees; this machine measured 7.0–7.7x
  and 12.7–14.6x across three runs. A same-size rewrite still changes the
  fingerprint.

The next lanes need their own tests before they are called landed: a Laravel
Rust adapter fixture and a streaming ABI conformance test. The benchmark lane
needs a repeatable machine and a published method, not a single warm run.

## Laravel Rust's development loop, compared

Laravel Rust's `laravel dev` starts the application, a queue worker and Vite
Plus together. A Rust or `.env` change rebuilds and restarts the application,
and the page in the browser refreshes when the server is back; Vite handles
frontend modules, and a template edit also refreshes the page. That is a
supervised full restart, not a library swap. See the
[installation guide](https://laravel.com/rust/docs/installation).

iron has two models, and they answer different problems:

* `iron dev` is the supervised restart: it rebuilds the child process on Rust,
  manifest, config and `.env` changes, loads `.env` into the child (an existing
  process variable wins), and reloads templates in place. With `--refresh` it
  also puts a loopback proxy in front of the child, so a template edit or a
  successful restart reloads the page, and a stylesheet edit swaps styles
  without reloading.
* `hotreload` is the in-process generation swap: the listener, Tokio runtime
  and infrastructure survive, in-flight requests finish on their generation,
  and a failed build keeps the old generation serving. It is stronger for
  backend state, but it covers request/response workers and has no Vite or
  asset pipeline.

What we copied is small and concrete: `iron dev` watches `.env` and passes
its values to the rebuilt child, so a changed `IRON_DATABASE` reaches
`Config::from_env` without a manual restart. `iron dev --refresh` adds the page
reload and build-error overlay through a loopback proxy. We did not copy the
Vite asset pipeline. The queue worker in Laravel's command is an application
supervisor concern, not the reload seam. The in-process host remains the better
base for iron, and a Laravel-Rust adapter can still use it without changing
Laravel's development command.

## Ecosystem extraction plan

This is a plan, not a claim that every phase is shipped. The goal is one
development host that an Axum service, iron, Laravel Rust or a C worker can use
without a bespoke reload loop.

### Published surface

| Crate | Audience | Compatibility promise |
|---|---|---|
| [`hotreload-cabi`](crates/hotreload) | worker and host authors | protocol v1 and the C symbols; a new protocol is a new version, not a silent change |
| [`hotreload-axum`](crates/hotreload-axum) | Axum hosts and workers | `export!` for workers, `HotReload` for the service, `LiveReload` for browser feedback |
| [`hotreload-cli`](crates/hotreload-cli) | framework users | `--manifest`, `--package`, `--library`, `--watch`, `--refresh`, `--bind`, `--open`, `--poll` |
| `hotreload-tower` (planned) | Tower/Hyper hosts | maps one request/response to the four-symbol protocol |

The generic crates must not depend on iron. iron is one adapter and one proof
that the seam works, not the owner of the protocol.

### Phase 1: prove the package

* Run the loader and C ABI tests on Linux, macOS and Windows.
* Run `cargo package --dry-run` and `cargo doc` for all three crates.
* Keep the Axum example installable with `cargo install hotreload-cli`.
* Gate: a clean checkout can build the example, serve it, edit Rust and edit a
template without a bespoke host.

### Phase 2: adapters

* Add a Laravel Rust fixture that builds its Axum router and serves it through
  `hotreload-axum`; test the route and one template refresh.
* Add a small Tower/Hyper adapter example, or document the four-symbol bridge
  with a conformance test.
* Keep the adapter contract at four C symbols; do not require a Rust trait
  object to cross the library edge.
* Gate: each adapter has a worker that builds, loads, swaps and returns a
  response after a reload.

### Phase 3: iron integration

* `iron dev --refresh` is the proxy over the child process, wrapped with
  `LiveReload`; the child gets a private loopback port and no separate refresh
  path. (Landed.)
* Put `hotreload` in the generated project and document one command for the
  browser, Rust and template loop. (Next.)
* Gate: a generated application shows the overlay on a compile error, refreshes
  after a template edit, swaps styles after a CSS edit and swaps code after a
  Rust edit, with no manual browser step. The proxy, style lane and
  path-forwarding tests landed; the generated-project gate is still open.

### Phase 4: ecosystem proof

* Publish a migration note for `cargo-watch` and process-supervisor users:
  what an in-process swap preserves and what it does not.
* Publish reload-latency and memory numbers with a repeatable method, not a
  single warm run.
* Keep the examples matrix explicit: Axum, iron, Laravel Rust, Tower/Hyper and
  C. A framework with no fixture is described as untested.
* Gate: an external project can adopt the CLI without reading iron's source.

### Compatibility rules

* A host refuses a worker with a different ABI magic or protocol version. A
  compatible Rust compiler is not required.
* The C ABI and protocol are the stable seam. `LiveReload` routes and status
  fields are a host API; a breaking change gets a new major version.
* The four reserved paths stay `/__hotreload/state`, `/__hotreload/status`,
  `/__hotreload/events` and `/__hotreload.js`.
* Development only: the loader trusts the worker and is not a sandbox.
* MSRV is 1.89, matching the workspace.

### What this plan does not promise

No publish date. No Laravel Rust adapter until its fixture passes. No
generated-project browser gate until that fixture runs in a real browser. No
zero-growth claim for a generation that serves a request until the worker
shutdown path drops its handler and runtime. No streaming reload until the ABI
carries streaming bodies. Those are gates, not footnotes.

## Limits that are not hidden

* **Development only.** The loader trusts the worker. The ABI guard prevents
  mistakes between compatible builds; it is not a sandbox and does not stop a
  malicious library.
* **State is per generation.** A new library constructs fresh state. Host-owned
  infrastructure belongs in the host or an external service. Do not put a
  connection pool or session cache in the reloadable library and expect it to
  survive.
* **Per-generation first-request state is not reclaimed.** The Axum bridge
  creates its handler and current-thread runtime on the first request and keeps
  them in `OnceLock` statics. Unloading the `cdylib` does not drop them, so a
  generation that serves a request leaves about 53 KiB in the host. The
  swap-only benchmark is flat. A worker shutdown hook is not implemented yet.
* **A killed host can leave staged copies.** A generation deletes its staged
  `cdylib` when it drops. A process killed before the drop does not sweep
  `%TEMP%/hotreload-generations` at the next start, so copies can stay behind.
  The benchmark drops each generation normally.
* **In-flight requests are safe, futures are not transferable.** The host holds
  an `Arc` for the duration of a synchronous dispatch. A worker future that
  outlives that call would still point into the old library; the Axum bridge
  completes its `oneshot` before returning, so this cannot happen through the
  adapter.
* **Request/response only.** The envelope carries a method, URI, headers and a
  complete body. WebSocket upgrades, worker server-sent events, streaming
  request bodies and streaming responses need an ABI extension; the Axum
  adapter is not a replacement for a streaming proxy. The host's own
  `/__hotreload/events` stream is outside that boundary and already works.
  This is also why ActionCable-style channels are not reloadable through it
  yet.
* **Stylesheet swap is intentionally narrow.** Only same-origin `<link
  rel="stylesheet">` elements without an `integrity` attribute are rewritten.
  Inline `<style>`, shadow roots, cross-origin CDN styles and SRI-protected
  links fall back to a full page reload. A stylesheet route that sends a long
  immutable `Cache-Control` should key on the query or relax it in development.
  A style-only refresh does not clear a previous build error: the old child is
  still serving, so the overlay stays until the next successful build.
* **A buffering proxy can delay events.** The host sends
  `X-Accel-Buffering: no`, but a proxy that buffers `text/event-stream`
  regardless will delay the refresh. The client falls back to polling only when
  EventSource fails, not when events are merely late.
* **Axum request extensions are host-only.** `ConnectInfo`, axum's
  `Extension` state and other values stored in request extensions do not cross
  the envelope. Put peer/authentication facts in headers, or serve those routes
  from the host outside the reloadable fallback.
* **Polling watcher.** `Watcher` hashes content; it does not use OS events, so
  it has no extra dependency and no platform event semantics. It reads every
  byte on every scan and may use up to 12 threads on a large tree. It is
  intended for source trees, not huge repositories or network filesystems.
* **Platform coverage.** The loader is tested on Windows in this tree, and the
  ABI test compiles and loads a real `cdylib` there. Linux and macOS runtime
  loading is not executed by the current workspace gate.

## What was extracted, and what was not

Extracted from iron's work:

* the compiler/feature ABI rule (`abi-fingerprint`), used by iron's dynamic
  adapter and left available to other Rust-only dynamic hosts;
* the stable C ABI, header and C conformance worker (`hotreload`), which do
  not depend on a Rust compiler matching the host;
* the generation lifetime and `Arc` swap discipline (`hotreload`);
* the ownership rule that a worker's function pointers must not escape into
  host-owned state, made explicit in the stable byte boundary;
* the development loop pieces (`CargoBuilder`, content `Watcher`).
* a generic `hotreload` server that builds, watches and serves a worker, so a
  framework integration does not have to ship its own host binary.

Not extracted:

* iron's `AppServices`, database, ORM, view engine and controllers. Those are
  framework behavior, not a generic reload mechanism; the dynamic adapter keeps
  them on the worker side or in the host by a deliberate design decision.
* a language-specific SDK for every ecosystem. The CLI and the byte protocol
  are generic; a framework adapter still maps that framework's request and
  response types to `hotreload::protocol`.
* live migration of arbitrary state. That needs a serialization contract per
  application, not a generic ABI.
