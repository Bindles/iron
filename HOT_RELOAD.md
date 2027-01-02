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

The boundary is four required C symbols, an optional v2 stream call, and a
versioned JSON envelope. No `Router`,
`String`, `Vec`, `AppState` or Rust trait object crosses the dynamic-library
edge. A wrong C-ABI magic or wire version is a refused load rather than
undefined behaviour; a different Rust compiler is not a mismatch, because no
Rust ABI crosses that edge.

For install, cargo-watch migration, a comparison table and the external-project
checklist, read [`HOT_RELOAD_ADOPTION.md`](HOT_RELOAD_ADOPTION.md).

## The crates

| Crate | Role |
|---|---|
| [`abi-fingerprint`](crates/abi-fingerprint) | compiler provenance and feature-set hashing for iron's in-process dynamic adapter |
| [`hotreload-cabi`](crates/hotreload) | protocol, guest exports, loader, atomic `Reloader`, cargo builder, content watcher (imported as `hotreload`) |
| [`hotreload-axum`](crates/hotreload-axum) | Axum fallback service and `export!` macro for a worker `Router` |
| [`hotreload-csp`](crates/hotreload-csp) | pure Content-Security-Policy record and edit rules for the live-refresh middleware |
| [`hotreload-cli`](crates/hotreload-cli) | the `hotreload` server: build, watch and serve any worker without a bespoke host |
| [`hotreload-testkit`](crates/hotreload-testkit) | dev-only test helpers: temp projects, worker start/ready/stop, browserless HTTP client and fake manifest |

The flagship demo is [`examples/hot-reload`](examples/hot-reload): a host
package and a guest package. A raw Tower/Hyper worker lives at
[`examples/hot-reload/hyper-guest`](examples/hot-reload/hyper-guest); its test
builds two generations, swaps them and serves the new body. Run the demo with:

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
`--release`, `--open`, `--poll`, repeatable `--watch` paths, repeatable
`--refresh` asset paths, repeatable `--markup` template paths and repeatable
`--css` stylesheet paths cover the usual development cases. `--markup` calls
`status.markup()` and sends the changed paths, so an edit patches the live DOM
and keeps page state; `--refresh` stays an asset reload (`status.bump()`) and
reloads the page; `--css` uses the stylesheet lane. A path may appear in only
one of `--watch`, `--refresh`, `--markup` and `--css`; overlapping flags are
refused. The host does not know which framework produced the worker: Axum, iron
and any handler compiled against the protocol are the same required symbols,
with the stream call when the worker opts into v2.

For an externally built worker, including a C library, use `--library` and
watch the artifact (or the source tree an external build writes from):

```bash
cargo run -p hotreload-cli -- \
  --library target/debug/libguest.so \
  --watch target/debug/libguest.so
```

`--library` loads the first generation before binding; each content change
reloads the new bytes. It does not require Cargo, `--manifest` or `--package`.
The external builder must replace the library path, as Cargo does; do not
rewrite the file in place while an old generation is loaded.
Point `--watch` at the artifact, not only at the source: an external build may
write the source before it writes the library, and the artifact is the thing
the host can actually load.

### Shared test kit (dev-only)

[`hotreload-testkit`](crates/hotreload-testkit) is the small shared test kit for
worker, cabi and Axum integration tests. It has no regular dependencies, is
`publish = false`, and is used only through `[dev-dependencies]`; it is not
linked into the shipped host or worker binaries.

Its public surface is deliberately small:

* `TempProject` creates a unique temporary folder with `new(label)`, writes
  files with `write(relative, contents)`, builds a small Rust fixture with
  `compile_cdylib(crate_name, source)` or `compile_bin(crate_name, source)`, and
  removes the folder on `Drop`.
* `Worker` starts a child program with `Worker::start(program, args)` on a free
  loopback port passed in `PORT` and `HOTRELOAD_TEST_PORT`. `port()`, `url()`, `client()`,
  `wait_ready(path, timeout)`, `log()` and `stop()` cover the process life
  cycle. `wait_ready` fails with a clear message that names the worker, port,
  path, timeout, last attempt and captured log. `stop()` kills, reaps and joins
  the log readers; calling it twice is allowed, and `Drop` calls it.
* `HttpClient` and `HttpResponse` are a tiny blocking HTTP/1.1 client for
  browserless tests: `get(path)` and `post(path, content_type, body)`, with
  `status()`, `body()`, `text()` and `header(name)`. `with_timeout` changes the
  default 5 second timeout.
* `FakeManifest` builds a small schema version 1 worker manifest JSON block with
  `route(method, path)`, `health(path)`, `migration(name)` and
  `capability(name, enabled)`; `json()` returns the JSON.
* `free_port()` picks an unused loopback port, and `wait_ready(port, path,
  timeout)` is the same ready wait for tests that run a server in-process.

The kit has its own tests in `crates/hotreload-testkit/tests/kit.rs`; run
`cargo test -p hotreload-testkit`. The cabi and Axum tests use it for temp
projects, fixture builds, port selection, ready waits and HTTP checks.

### Safeguards for reloads

The simple command above keeps its default load-and-swap behavior. The
generic host and `Reloader` also carry the framework-neutral safeguards from
the hotspike experiment. Each one is opt-in or default-safe:

* **Health-gated swap.** `--health-path /health` enables a read-only gate on
the candidate's own handler before publication; `--health-method GET|HEAD`
(default `GET`), `--health-timeout-ms` (default `2000`) and
`--health-retries` (default `0`) control it. Only 2xx passes. A timeout, a
transport error, a non-2xx response or a refused promotion is fail-closed:
the old generation keeps serving, the candidate is unloaded, and the journal
records `quarantined` with the failing path. The startup generation is not
gated. When the candidate's manifest declares a health probe, that probe is
used instead of `--health-path`; the host timeout and retry settings still
apply. In Rust, use `ReloadPolicy::with_health(HealthGate::...)` with
`Reloader::open_with_policy`.
* **Canary promote and rollback.** `--canary` loads a rebuilt artifact as a
candidate instead of swapping it. Normal traffic stays on the primary; only a
request carrying `X-HotReload-Canary: 1` (or `X-Hotspike-Canary: 1|true`)
reaches the canary. `POST /__hotreload/canary/promote` rechecks the health gate
when configured and promotes on success; a failed check keeps the candidate
  ready and leaves the primary serving. `POST /__hotreload/canary/rollback`
  discards the candidate and lets its in-flight requests finish before unload.
  Both return JSON and 409 when there is no canary or promotion fails. In Rust,
  use `Reloaded::Canary`, `promote_canary()` and `rollback_canary()`.
* **Test window and automatic rollback.** `--test-window` (or
  `TestWindowPolicy` / `ReloadPolicy::with_test_window`) keeps the previous
  generation ready after a swap while normal traffic goes to the new
  generation. `--test-window-ms` bounds the window by time,
  `--test-window-requests` bounds it by request count, and both can be used
  together; `--test-window` alone uses 5 s and 3 requests. A caught worker
  panic, another worker error or an HTTP 5xx response never rolls back before
  `--test-window-failures` is reached (default 1). The first failure at the
  threshold atomically restores the previous generation, marks the candidate
  quarantined in the journal, records the reason and increments `rollbacks`
  and `test_window_rollbacks`. On success expiry the old generation is
  released through the normal unload/drain path; in-flight requests and
  streams keep their generation pinned until they finish. A stream 5xx head
  triggers rollback without waiting for the body to end, and canary promotion
  starts the same window after the health check. The panic contract covers
  panics caught by the worker boundary; a foreign abort still needs the
  restart supervisor.
* **Worker manifest.** A worker may export the optional `hot_reload_manifest`
  symbol returning versioned UTF-8 JSON in a `hot_reload_buffer_t`. The schema
  has `schema_version: 1`, `routes` (`{"method","path"}` entries),
  `health` (`{"method","path"}`; GET or HEAD only, GET default), `migrations`
  (names in order) and `capabilities` (boolean flags with reserved `stream`,
  `styles` and `cancellation`). Rust workers can use `export_manifest!`,
  `hotreload::guest::manifest_buffer`, or the `manifest = ...` arm of
  `export_handler!` and `hotreload_axum::export!`. The host validates the
  manifest once after warm; a malformed manifest refuses the load with a named
  error (for example `worker manifest: duplicate route GET /a`), calls
  `hot_reload_shutdown` when present, and keeps the previous generation
  serving. Workers without the symbol keep the old behavior and the legacy
  `hot_reload_routes` export remains a fallback when no manifest is present.
* **Route warnings.** When a manifest is present its `METHOD /path` routes are
  the route table; otherwise the legacy `hot_reload_routes` lines are used.
  The loader sorts and deduplicates the lines and records a stable FNV-1a
  fingerprint. Status shows `route_count`, `route_fingerprint`, `route_changed`,
  `routes_added` and `routes_removed`; a changed table prints a warning, and
  removed routes are named. A worker with neither export records no fingerprint
  and is never failed for it.
* **Client route scoping.** `LiveReload::with_route_provider` fills
  `status.paths` on startup and after successful swaps with the manifest route
  paths, and uses those paths for unscoped markup refreshes. The browser's
  existing `skipForRoute` check then scopes patches for every adapter. An
  explicit `markup_paths`/`markup_styles_paths` call still wins.
* **Reload journal.** `GET /__hotreload/status` merges the non-conflicting
versioned journal fields (`schema_version: 1`) into the live-refresh status,
keeps the browser's own `generation` field, and includes the complete journal
as `journal`; `GET /__hotreload/journal` returns the journal alone.
`hotreload status [--url http://127.0.0.1:3000] [--json]` prints the same
journal. Fields cover `generation`, `state` (`serving`, `building`,
  `loading`, `testing`, `canary_ready`, `quarantined`, `failed`,
  `restart_required`), `failure_reason` (also exposed as `last_error`), health
  result and counters, route fingerprint and diff, canary state, test window
  state (`test_window_active`, `test_window_state`, `test_window_healthy`,
  configured and seen request/failure/panic/5xx counts, deadline and
  `test_window_rollbacks`), loaded/live/pinned generations and cap, in-flight
  requests, drain bounds, warnings and `drain_state` (`clear`, `draining`,
  `warning`, `restart_required`), `pinned_since_unix_ms`, manifest fields
  (`manifest_present`, `manifest_schema_version`, `capabilities`,
  `route_paths`), migration fields (`migrations_applied`, `migrations`) from the
  primary manifest, and a bounded recent event list. The CLI starts the browser
  generation counter at the reload journal's first generation so both advance
  together on a swap or promotion. The generation kept for an active test
  window shows in `live_generations` but is not counted as draining until the
  window passes.
* **Drain bound and in-flight accounting.** Requests and stream dispatches
increment `in_flight` and pin the generation they started on until they
finish. `--drain-warn-ms` (default `10000`) warns once when old generations
remain pinned; `--drain-kill-ms` (default `120000`, `0` disables) makes the
host exit with code `75` (temporary failure/restart) instead of hanging
forever. `Reloader::check_drain(now_ms)` returns `Clear`, `Continue`, `Warn`
or `Kill` for custom supervisors.
* **Generation cap.** `--max-generations N` caps loaded generations,
including startup, canary loads, quarantined candidates and failed loads
(counting conservatively). The default is `128` on Linux and macOS and `0`
(unlimited) elsewhere. Status shows `loaded_generations` and
`max_generations`. Reaching the cap refuses the next load before it maps a
new image, records `restart_required`, and exits the CLI with code `75` so a
supervisor can restart it; the last good primary still serves until exit.

The journal JSON schema is additive: consumers should ignore unknown fields.
The status extension is attached through `LiveReload::with_status_extension`
so the Axum live-refresh layer stays independent of the reloader. A request
that is already in flight during a timeout may keep its candidate mapped until
the worker call returns, so `live_generations` can briefly include that
quarantined image before it drops to the primary count.

### Browser refresh and build feedback, for every worker served by the CLI

The generic CLI host injects one client into HTML responses, including
chunked HTML with no `Content-Length` (buffered up to a configurable cap, 8
MiB by default through `LiveReload::with_max_html_bytes`). The client opens an
EventSource on `/__hotreload/events`; the host sends a heartbeat every 10
seconds, and the client treats 25 seconds of silence on an open stream as
stale, closes it and falls back to the 500 ms status poll behind a buffering
proxy. The host pushes the build state.

Every served page carries its generation and a clean-baseline stamp, and the
status carries `paths`, the changed URL route patterns, so unaffected pages
skip the HTML fetch entirely (`/about` ignores a home-view edit). A generation
change does one of five things:

* `markup`: fetch the new page and patch changed text nodes and attributes in
  place, including `<template>` content and inline `<style>` text when the
  element count and attributes match. Child lists also use a keyed diff:
  elements with `data-key` or a non-empty `id` can be inserted, removed or
    reordered without a reload, including a nested conditional block. Existing
  nodes keep their identity, focus, selection, form values and scroll
  position, and the open EventSource stays connected. Identical markup on a
  clean baseline is a no-op, so other open tabs do not reload; if the baseline
  fetch crossed an edit and is not known clean, identical markup reloads
  safely instead.
* `markup-style`: swap stylesheet links, then patch markup. Reload only if the
  style lane cannot apply.
* `style`: rewrite same-origin stylesheet links with the new generation
  instead of reloading. Cross-origin, SRI and shadow-root stylesheets fall
  back to a reload.
* `asset`: reload the page (public assets, generic CLI `--refresh`).
* `build`: fetch and patch; reload when a script, `<head>` or DOM shape changed.

Before a full reload the client stores safe form values, focus and text
selection by stable selector (a field with `id` or `name`), plus the scroll
position, and restores them after load. Password, file and hidden inputs are
skipped and never stored. A failed build leaves the old page and old
generation alone, so the browser never refreshes into a compile error. The
compiler error appears in an overlay instead, and the old page keeps serving.
JSON, worker event streams, compressed and empty responses are untouched.

A page with a Content-Security-Policy is refreshed without disabling it: when
the policy already allows both the client and the host connections, it is left
byte-for-byte unchanged. Otherwise the only additions are one SHA-256 hash for
exactly that client, one hash for the overlay stylesheet's `<style>` element
(never `'unsafe-inline'`), and one `connect-src` path each for the push
stream, the fallback status poll and the report endpoint, and only where the
existing policy lacks them. When the policy already allows inline styles, the
overlay hash is not added and the policy stays unchanged. It never adds
`'unsafe-inline'` to a stricter policy, a host wildcard or a whole origin. A
CSP that contains a comma (a policy list, or a URL with a comma) and a sandbox
without both `allow-scripts` and `allow-same-origin` are left alone, so those
pages need a manual refresh. When the policy also blocks the page's own
baseline fetch, a style-safe change cannot be diffed and falls back to a full
reload with the `no-baseline` reason. The worker implements nothing, and the
page does not need a framework integration. If EventSource is unavailable or
keeps failing, the client falls back to the 500 ms status poll.

Every fallback reload reports a reason code to `POST /__hotreload/report`:
`fetch-failed`, `no-baseline`, `redirect`, `non-html`, `head-changed`,
`script-changed`, `shape-changed`, `template-changed`, `asset`,
`inline-style-csp`, `stylesheet-unpatchable`, the baseline-race codes and
`server-restarted`. The endpoint accepts at
most 1024 bytes and answers `Cache-Control: no-store`. The last report appears
as `last_reload: {reason, generation, reload_id, tag}` in the status JSON and
as `Browser reload: <reason> (generation N) [<tag>]` in the `iron dev` log.

The six host routes are reserved:

| Path | Response |
|---|---|
| `GET /__hotreload/state` | the reload counter as plain text, `Cache-Control: no-store` |
| `GET /__hotreload/status` | JSON build state, `Cache-Control: no-store` |
| `GET /__hotreload/events` | build state as Server-Sent Events, `text/event-stream`, `Cache-Control: no-store` |
| `GET /__hotreload.js` | the refresh client, `Cache-Control: no-store` |
| `POST /__hotreload/report` | last browser reload reason, capped at 1024 bytes, `Cache-Control: no-store` |
| `GET /__hotreload/trace` | capped in-memory trace ring as JSON; also writes the configured trace file, `Cache-Control: no-store`. `?save=1` returns an attachment named `hotreload-trace-r<id>.json` and writes `<stem>-r<id><ext>` when a trace file is configured |

The status object is stable:

```json
{"session":"1234-18f2a0c3d4e-1","generation":3,"building":false,"error":null,"runtime_error":null,"last_build_ms":412,"mode":"reload","change":"markup","paths":["/"],"trace_tag":"r3:g3:markup:6","last_reload":{"reason":"head-changed","generation":2,"reload_id":2,"tag":"r2:g2:report:5"}}
```

`session` is an opaque id for one `LiveReload` host process. `generation`
restarts at zero in a new process, so it is comparable only within one
session. If an open page sees a new session in a status frame, it waits while
`building` is true and then reloads once with reason `server-restarted`, so
the page is produced by the new server even when the numeric generation is the
same as or lower than the old one. A reconnect to the same session keeps the
normal generation checks. `generation` changes only after a successful swap,
a refresh-path change or a stylesheet refresh. `mode` is `reload` or `styles`. `change` says what caused
it: `build` for a successful swap, `asset` for a generic refresh such as a
non-CSS public file, `markup` for an `iron dev` template edit, `markup-style`
for a template and stylesheet edit in one scan, and `style` for a stylesheet
refresh. `paths` holds the URL route patterns of the changed views (`/about`,
`/posts/:id`); an empty list means all pages may have changed. The client
patches markup in place for `markup` and `build`, swaps styles then patches for
`markup-style`; `asset` reloads the page, and `style` asks it to rewrite
same-origin stylesheet links with the new generation instead of reloading.
`building` is true while Cargo or the loader is working.
`error` is the
compiler or loader message, capped at 16 KiB, or `null`. `last_build_ms` is the
last successful build time. `runtime_error` is a runtime failure captured by
`iron dev --refresh`: a Rust panic from the child's stderr with its file, line
and column plus message, or an HTTP 5xx status from the child through the
proxy. It shows the overlay with the title "Runtime error — the server is
still serving." without reloading the page, and it clears when the next
successful build swaps in a new generation. The overlay writes the error with `textContent`, so
a compiler message cannot inject HTML, and it has Copy, Dismiss and Escape
controls. A page whose Content-Security-Policy forbids scripts or a same-origin
context (a sandbox without `allow-scripts` and `allow-same-origin`) still gets
no script and no overlay; that is deliberate. The overlay and badge rules live
in one injected `<style>` element whose hash the CSP gains, so a strict policy
that allows the hashed client shows a styled overlay with working Copy and
Dismiss buttons while the policy never gains `'unsafe-inline'`; when inline
styles are already allowed the policy stays unchanged.

A reload runs as a cancellable four-stage transaction and streams its stages
as they happen: `read` (fetch the served HTML), `transform` (parse, validate
the document and head plan, and dry-run the live patch on a clone), `write`
(apply the patch to the live DOM), and `swap` (commit the baseline and
generation stamp). The progress badge shows the current stage with a Cancel
button, and the client dispatches `hotreload:progress` events with
`{id, generation, stage, state, tag}` for each `start`, `done`, `cancelled` or
`failed` transition. `window.__hotreloadCancelReload()` cancels the active
reload and `window.__hotreloadReloadState()` returns its current stage or
`null`.

The Cancel button, `pagehide` and `beforeunload` abort the in-flight fetch and
resolve the transaction as `cancelled` with its stage name. A cancel during
`read` or `transform` stops before `write`, so the live DOM, baseline, form
state and scroll stay untouched. `write` and `swap` are one synchronous
commit window: a cancel that arrives after `write` starts is refused, so a
late cancel cannot leave a half-written page or run a second commit. A fresh
reload after a cancel starts from the old baseline and applies its patch
once; two cancels in a row are idempotent and the second returns `false`. When
a browser closes the EventSource stream, the host removes that subscriber as
soon as the response body is dropped instead of keeping it until the next
status publish.

### Platform support and the unload check

The per-OS pieces live in one small module, `crates/hotreload/src/platform.rs`:
the library handle, mapped-image probe, file deletion rule, staged-name path
rule, watcher change time and linker choices. The rest of `hotreload` has no
OS `cfg` forks.

A retired generation is checked before the next load. Dropping the library
handle unloads it and checks whether the staged path is still mapped. If it is,
the staged file stays and its path is recorded. The next reload refuses with
`LoadError::StillMapped` and names the path; when the image is gone the check
clears and removes the staged file. Windows uses `GetModuleHandleW`; Linux reads
`/proc/self/maps`; macOS asks dyld (`_dyld_image_count` and
`_dyld_get_image_name`).

The browser reload fast path (`read`, `transform`, `write`, `swap`, cancel rules
and progress events) is one shared `live.js` file with no OS branch. The host
routes and the `iron dev` proxy inject the same client on every OS.

| Area | Windows | Linux | macOS |
|---|---|---|---|
| `hotreload` loader, reloader, kit platform tests | tested locally; real unload, file lock and path tests pass | library and tests compile-checked with `cargo check --target x86_64-unknown-linux-gnu`; not run on a Linux host here | library and tests compile-checked with `cargo check --target x86_64-apple-darwin`; not run on a macOS host here |
| Real unload check | tested with `GetModuleHandleW` and a reloader swap | `/proc/self/maps` path; untested on a Linux host here | dyld path; untested on a macOS host here |
| File locking while mapped | loaded DLL blocks deletion; tested | unlink works while mapped; untested here | unlink works while mapped; untested here |
| Still-mapped refusal (`LoadError::StillMapped`) | simulated handle and real unload tests pass | simulated handle test compiles; not run here | simulated handle test compiles; not run here |
| Browser fast reload (stages, cancel, progress) | shared `live.js`; Bun tests pass locally | same shared file and tests; not run on a Linux host here | same shared file and tests; not run on a macOS host here |
| `iron dev` thin plugin / hot slices (PE) | Windows GNU path | not available; normal replay and process swap | not available; normal replay and process swap |

This is a one-way Server-Sent Events stream, not a WebSocket: it matches the
direction of the data, the browser reconnects by itself, and the worker still
implements nothing. The fallback poll sends one small request every 500 ms only
when EventSource is absent or failing. The generation swap itself is atomic;
the refresh is a developer convenience and never runs in a production host.

#### Browser client state machine and seeded fuzzer

`crates/hotreload-axum/src/live.js` defines the client lifecycle in one place:
`LIVE_STATES`, `LIVE_EVENTS`, `LIVE_TRANSITIONS` and `nextLiveState`. The
states are `idle`, `connecting`, `streaming`, `dropping`, `reloading`,
`cancelled` and `applied`. `idle` accepts only `connect`. The event table
covers open/status/change frames, style-only changes, stale-generation
changes, complete/cancel, stream drop, poll fallback (`poll-status`,
`poll-change`, `poll-timer`), stylesheet load cleanup, and late events from a
closed socket (`late-open`, `late-change`). Events that do not apply to a
state have an explicit self-loop; `reloading` moves to `cancelled` on `cancel`
and to `applied` on `complete`. The shipped browser code reports its actual
state through `window.__hotreloadClientState()`.

`crates/hotreload-axum/tests/live_fuzz.test.mjs` runs the real browser branch
of `live.js` in a Bun VM with a small fake DOM, EventSource, timers and fetch.
Each seed fires a random sequence of events at both the model and the shipped
client and compares the real state with the model state after every step. It
also checks these invariants after every step: one socket, no duplicate applied
patch generation, DOM node count at or below the 64-node window cap, the draft
input keeps its node and text, and `seen`, baseline, document generation and
reload sequence numbers never move backwards. The default run is seeds 1 to
120 with 48 steps each (`HOTRELOAD_FUZZ_SEEDS` and `HOTRELOAD_FUZZ_STEPS`
override that for a longer local run); it finishes in about a second.

Seeds and findings:

* **Stale generation accepted (seed 1):** `change:1, status:building,
  stale-change:0` rolled `seen` back from 1 to 0 and started an older reload;
  minimized sequence `change:1, stale-change:0`. `apply()` now ignores a
  numeric generation below `seen`, so delayed SSE frames and older poll
  responses cannot regress the baseline or document. Regression test:
  `fuzz sequence change:1, stale-change:0 ignores the older generation`.
* **Closed socket handlers kept running after fallback (seeds 2, 3, 4, 5, 7,
  8):** after `drop:error` the old EventSource could still run `onopen`
  (`late-open`) or deliver a frame (`late-change`), reviving `streaming` or
  starting a reload while the client was in `dropping`; minimized sequences
  `drop:error, late-open` and `drop:error, late-change:1`. The EventSource
  watchdog, `onopen`, `onmessage` and `onerror` now ignore events when
  `source !== eventSource`. Regression tests:
  `fuzz sequence drop:error, late-open keeps the dropped stream dropped` and
  `fuzz sequence drop:error, late-change:1 ignores the closed socket`.
* **Server restart reset the generation (R19):** after a long outage the
  client fell back to polling, but the new server started again at generation
  1 (or 0 while building). An equal generation looked already seen, and a
  lower one was dropped as stale, so an open page kept its old document. The
  status now carries a `session` id; `apply()` holds a new session while the
  server builds and then reloads once with reason `server-restarted`. Tests
  drive the same states through the VM harness without real sleeps:
  `long outage: polling sees a new server session and reloads once the new app
  is ready` and `short outage: a reconnected stream with a new server session
  reloads with the same generation`.
* **Two tabs share one broadcast (R20):** every tab opens its own EventSource
  to the same server endpoint, and the server broadcasts each change to all
  subscribers. One shared broadcast is right: an edit must reach every open
  tab. Each tab keeps its own baseline, DOM patch, form focus and selection,
  so a template or style edit lands once in each tab and an asset or Rust edit
  reloads each tab once. The trace ring is server-wide and records one report
  per reloading tab. A browser report now sends `reload_id: 0` so the server
  tags it with the generation reload id; a stale client transaction id used
  to make two tabs' reports share an old `r1` on a later generation. Gate step
  `two-tabs-same-app` covers template, style and asset edits with two tabs;
  the VM test `a full reload after a DOM patch reports reload_id 0 so the
  server tags the generation` checks the report payload.

After the R11 fixes the 120-seed default run and a wider local run of 300 seeds
by 80 steps passed with every invariant holding. The browser gate step
`fuzz-replay-drop-late-change` in `scripts/browser-gate.mjs` replays the
shortest failing socket sequence: it drops the fake EventSource with
`drop:error`, holds the fallback poll, sends `late-change` on the closed socket,
and checks that the client stays in `dropping`, keeps the page and marker
alive, and never fetches the page again.

#### Trace tags, the trace ring and replay

Every reload and stream event carries a short tag:
`r<reload_id>:g<generation>:<stage>:<counter>`. The client adds `tag` to every
`hotreload:progress` event; its counter is monotonic for the page session and
the reload id and generation come from the transaction. A new generation
starts a new server-side reload id, and all status events of that generation
(publish, initial stream snapshot, heartbeat, report) share it. A browser
report sends `reload_id: 0`; the server fills in the generation reload id, so
each tab's report lands in the trace ring under the same generation id. Every
status JSON frame carries the newest tag as `trace_tag`. The server log lines in
`iron dev` and `hotreload` carry the newest tag, for example
`[r2:g2:report:5]` or `[r3:g3:success:7]`, so the client progress tags, the
server log and the trace ring can be followed end to end.

The host keeps a bounded in-memory trace ring per `LiveReload` session. It
holds the last 64 events (`TRACE_RING_CAP`); each entry has `counter`,
`reload_id`, `generation`, `stage`, `event` and `tag`. The counter never
resets and the oldest event is dropped when the ring is full. No disk write
happens by default. `GET /__hotreload/trace` returns the ring as JSON with
schema 1; when the host was given a trace file, the same request writes the
ring there. The flag is opt-in:

* `iron dev --refresh --trace-file .iron/trace.json`
* `hotreload --manifest worker/Cargo.toml --package worker --trace-file trace.json`

Ask a running host for its trace with `GET /__hotreload/trace` or
`hotreload trace [--url http://127.0.0.1:3000] [--out saved.json]`. The
`hotreload trace` command fetches the ring and optionally saves it locally;
`--out` writes only the capped document.

The browser dev helper shows a **Save trace** button when the page has a trace
(the status carries `trace_tag`). The button is in the bottom-left trace pill
and on the error overlay, and `window.__hotreloadSaveTrace()` does the same
thing from a test or the console. One click fetches the current trace and
saves it as `hotreload-trace-r<reload_id>.json`, where the reload id is the
newest one in the trace. The request also uses `GET /__hotreload/trace?save=1`:
the response has `Content-Disposition: attachment` with that name, and if the
host has a `--trace-file` path, the ring is written beside it as
`<stem>-r<reload_id><ext>` (for example `.iron/trace.json` becomes
`.iron/trace-r3.json`). If the ring is empty, the button says `No trace`.

Privacy and size: the ring stores only the numeric ids, the static stage and
event labels, the counter and the tag. It never stores error text, message
bodies, headers, query strings, form values or tokens. A typical short trace
of 10 events is about 1 KiB (measured 1041 bytes with scalar tags); one event
is about 100 bytes. The full ring and the saved file are capped at 4 KiB
(`TRACE_FILE_CAP_BYTES`), so a long session keeps only the newest events that
fit under the cap while `next_counter` records the last counter. The two
fixtures are 318 and 344 bytes.

The replay tool takes a saved trace file or a trace URL directly, replays it
against the exported client state model, prints the state at each step, and
prints a short summary at the end: event count, stages seen, first and last
tag, final state and whether it ended in a bad state (`dropping` or
`cancelled`, or a failed replay):

```
node scripts/hotreload-trace-replay.mjs crates/hotreload-axum/tests/fixtures/trace-r11-stale-generation.json
trace: r11-stale-generation
initial: connecting
1. change gen 1 [r1:g1:change:1]: connecting -> reloading
2. stale-change gen 0 [r1:g0:change:2]: reloading -> reloading
final: reloading
summary: events=2 stages=change,stale-change firstTag=r1:g1:change:1 lastTag=r1:g0:change:2 final=reloading bad=no
```

The two small R11 regression traces are
`crates/hotreload-axum/tests/fixtures/trace-r11-stale-generation.json` and
`trace-r11-late-socket.json`. Replaying the second one prints:

```
trace: r11-late-socket
initial: connecting
1. drop [r1:g0:drop:1]: connecting -> dropping
2. late-open [r1:g0:open:2]: dropping -> dropping
3. late-change gen 1 [r1:g0:change:3]: dropping -> dropping
final: dropping
summary: events=3 stages=drop,late-open,late-change firstTag=r1:g0:drop:1 lastTag=r1:g0:change:3 final=dropping bad=yes
```

A real server trace from a full asset reload starts in `connecting`, maps the
initial stream event to `streaming`, treats the asset change as a completed
reload, ends the reported reload and reopens the new page stream. It can be
passed as a URL or a saved file:

```
node scripts/hotreload-trace-replay.mjs http://127.0.0.1:3000/__hotreload/trace
trace: ring-reload
initial: connecting
1. open gen 0 [r0:g0:initial:1]: connecting -> streaming
2. status gen 0 [r0:g0:sync:2]: streaming -> streaming
3. change+complete gen 1 [r1:g1:asset:3]: streaming -> applied
4. complete+open gen 1 [r1:g1:report:4]: applied -> streaming
5. open gen 1 [r1:g1:initial:5]: streaming -> streaming
final: streaming
summary: events=5 stages=initial,sync,asset,report firstTag=r0:g0:initial:1 lastTag=r1:g1:initial:5 final=streaming bad=no
```

If an event has a missing or broken tag, replay still runs and prints a
`bad tag:` line that names the event, for example
`bad tag: event 2 (stale-change): missing tag`; the summary still prints at
the end. The browser gate step `trace-save-replay` opens a page, forces one
asset reload, clicks **Save trace**, replays the saved file and fails if the
replay final state is not the same as the live client state.

The first trace shows the fixed stale-generation state (`reloading`, not a
regression to the older generation) and the second shows the fixed closed
socket state (`dropping` for both late handlers). The tool also reads a trace file as a JSON string and exports
`replayTrace()`, `loadTrace()`, `formatReplay()`, `formatSummary()`,
`eventTypeOf()` and `parseTraceTag()` from
`scripts/hotreload-trace-replay.mjs`, so tests can call it directly without a
shell. It exits non-zero when the model forbids a transition, the URL cannot
be read, or the final state does not match `expected_final`. Tests:
`bun test crates/hotreload-axum/tests/trace_replay.test.mjs`; the server ring
and tag order tests live in `crates/hotreload-axum/src/trace.rs` and
`trace_ring_orders_tags_and_writes_the_capped_file_on_request` in `live.rs`;
the URL, summary and bad-tag tests are in `trace_replay.test.mjs`.

#### State-preserving markup patch from Open Rattle

The refresh client takes its markup patch design from Open Rattle
([`openrattleorg/rattle`](https://github.com/openrattleorg/rattle)), the open
community fork of Rattle. Its `app serve` hot reload is in
[`stack/app/src/watch.rs`](https://github.com/openrattleorg/rattle/blob/main/stack/app/src/watch.rs)
and
[`stack/app/src/run.rs`](https://github.com/openrattleorg/rattle/blob/main/stack/app/src/run.rs),
with a headless browser proof in [`stack/app/test.py`](https://github.com/openrattleorg/rattle/blob/main/stack/app/test.py)
merged in [PR #825](https://github.com/openrattleorg/rattle/pull/825) (commit
`6ff5c40`, 2026-12-20). Rattle polls its app folder, sends `style`, `markup`
or `reload` Server-Sent Events, and patches a changed page only where the old
and new markup differ, so a counter's clicks and script-set window values
survive a text edit. A structural edit reloads the page.

Iron's client uses the same baseline-diff idea with its existing status
stream: it keeps the HTML it was served, patches only changed text nodes and
attributes, and leaves script-created text and attributes in place. Its keyed
child diff also patches safe shape changes in place: an element with `data-key`
or a non-empty `id` can be inserted, removed or reordered, and the children of
matched elements are reconciled recursively so nested conditional blocks work.
Text and comment nodes are anchored to the preceding element, so whitespace
around one inserted keyed element does not move the text inside other
elements. Unkeyed elements match by tag and ordinal and keep their tag counts:
adding, removing or renaming an unkeyed element, a duplicate key inside one
parent, a key that changes element name, or a script-added live DOM shape is
ambiguous and returns `shape-changed`, which reloads the page. A changed or
newly inserted script returns `script-changed`; a template without a content
fragment still returns `template-changed` when its markup differs. Style-only
swaps and the stylesheet load/removal order are unchanged. The
status adds `change` kinds (`markup`, `markup-style`, `style`, `asset`,
`build`), mirroring Rattle's split between markup, style and reload events:
`iron dev` sends `markup` for a view edit, `markup-style` when a view and
stylesheet changed in one scan, and `asset` for a non-CSS public file, so an
asset edit reloads even when the HTML is identical. Markup patches now also
cover `<template>` content, inline `<style>` text (when element count and
attributes match), form/focus/selection restoration across full reloads, and
route-scoped `paths` so unaffected pages skip the HTML fetch. A script change
(Rattle leaves an inline script untouched), a `<head>` change, a DOM shape
mismatch, a redirect, a non-HTML response or a failed baseline/new fetch still
reloads with a named reason. Comparing only the baseline and new `<head>` means
a prior stylesheet swap does not force a reload on the next template edit.
Iron keeps its own content watcher, one JSON status stream, configurable HTML
cap (8 MiB default) with chunked HTML injection, compiler and runtime overlays
and CSP handling rather than Rattle's 250 ms polling watcher, per-kind SSE
events and 4 MiB response cap. `scripts/browser-gate.mjs` checks every lane in
Chromium, Firefox and WebKit, including cancelling a streamed reload mid-read
and a fresh reload after the cancel, `scripts/hotreload-cli-gate.mjs` checks
the generic CLI `--markup` and `--refresh` lanes, and the pure tree patch and
reload transaction have `bun test crates/hotreload-axum/tests/live_client.test.mjs`.

#### Pure decision tables and Rattle contracts (2026-12-26)

The Rattle pivot notes ask for decisions to be stated as contracts that can
be checked, not only tested on examples. `hotreload_axum::decisions`
(`crates/hotreload-axum/src/decisions.rs`) carries the client's decision
tables as total, panic-free Rust functions, each with fixed `Requires`,
`Ensures`, `Panics`, `Effects` and `Termination` rustdoc sections:

- `RELOAD_REASONS` and `ReloadReason` are the single 18-code list; the host
  validates reported reasons against the same list the client fixture checks.
- `change_plan(change, options)` returns `styles`, `markup-style`, `markup`,
  `skip` or a reload reason. Order: style-unavailable, route skip (for
  `markup-style` it yields `styles`, for `markup` it yields `skip`, for
  `build` it is ignored), `no-dom`, `no-baseline`, the baseline reason, then
  the in-place action. Unknown changes reload with `unknown-change`; `asset`
  reloads with `asset`.
- `route_matches(pathname, pattern)` ignores trailing slashes and empty
  segments, matches literals and `:name` segments, and treats `*name` as the
  rest of the path. A pattern without a leading `/` matches nothing.
- `baseline_generation_reason(baseline, current)` returns
  `no-baseline-stamp` when either stamp is missing, `baseline-race` when both
  are present and unequal, and `None` when they agree.
- `response_reason(ok, content_type, final_url, page_url)` returns
  `fetch-failed`, `non-html`, `redirected` or `None`. It checks the
  lowercased content type for `text/html`, treats an empty final URL as the
  page URL, resolves root-relative final URLs against the page, and compares
  origin, path and query string.
- `document_patch_decision(facts)` checks missing document, root node change,
  inline-style CSP, the head plan reason, then `after_generation < seen`
  (`baseline-race`), in that fixed order.
- `bound_report_generation(reported, current)` returns the smaller value, so
  a report can never record a generation ahead of the server. `accept_report`
  now uses it for `last_reload.generation`.

The shipped client uses the same document order: `documentPatchDecision(facts)`
is exported, and `documentPatchReason` builds the facts and delegates to it.
`live.rs` uses `decisions::RELOAD_REASONS` instead of its own copy.

`crates/hotreload-axum/tests/decisions_cases.json` is the shared fixture for
the reason list, change plan, route match, baseline stamp, response check and
document patch. `tests/decisions.rs` checks the Rust functions against it,
`tests/decisions.test.mjs` checks the shipped `live.js` functions, and
`tests/decisions_mutations.rs` requires the fixture to reject a deliberate
mutant for each rule (ignored style guard, ignored route skip, build
honouring route skip, unknown change becoming markup, ignored baseline
reason, swapped check order, literal params, wildcard gaps, trailing
slashes, missing stamps, reversed baseline race, accepted non-HTML or
redirects, style guard without a style change, and a report bound returning
the reported value). The `Refresh client patch` CI job and the Windows
hot-reload job run `decisions.test.mjs`.

Limits: the DOM patch application stays in JavaScript; these tables cover
the checks before any DOM work. The Rust URL check is a small same-origin
comparison helper for absolute URLs and root-relative paths, not a full
WHATWG URL parser.

#### Template and stylesheet reload target (2026-12-26)

`benchmarks/reload/assets.mjs` measures the template and stylesheet lanes on
`examples/reference` the same way as the route data benchmark: atomic save,
the watcher line, then the first `GET /` or `GET /app.css` with the new bytes,
with no `Restarting:`, `Built in` or `Ready in` line. The watcher's
save-burst settle window is now two quiet 10 ms rescans (20 ms stable, capped
at 12 rescans), down from five 20 ms rescans (100 ms), so one template or
stylesheet edit lands inside the 50 ms target while a template and stylesheet
saved in one burst stay in one `markup-style` generation. Clean run at
`4b8ff859` (Windows, i5-11400, seven trials per lane): template median
**30 ms** (detect 26, request 5, range 30-32), style median **42 ms** (detect
38, request 3, range 40-44), combined median **36 ms** (range 30-44). Template
edits report `change=markup` with `paths: ["/"]`; style edits report
`change=style` and `mode=styles`. Raw file:
`benchmarks/results/2026-12-26-windows-template-css-reload.json`.

Route-scoped view notices now also read `routes.iron` data routes: `root`,
`get` and `resources` map to view paths; non-GET routes and `redirect` render
no conventional view; `register_controller::<...>()` calls in `src/routes.rs`
add no route. If the compiled route file uses unmodelled constructs or the
data file cannot be parsed, the notice stays unscoped instead of naming a
wrong path.

#### `iron dev` reload loop

`iron dev` runs the application as a child process and rebuilds it through
Cargo. Its development build asks for a fast linker on the app binary only:
`cargo rustc --bin <package> -- -C linker=<rust-lld>` on Windows GNU (the
toolchain's `rust-lld.exe` found through `rustc --print sysroot`, with PATH
fallbacks), `-C link-arg=-fuse-ld=<mold|lld>` on Unix when the developer did
not set `RUSTFLAGS`, and `--config target.<triple>.linker=…` on Windows MSVC.
On Windows GNU and Unix the same invocation also gets `-C strip=symbols
-C debuginfo=0` plus `--config profile.dev.package.<package>.debug=0`: the
reference binary shrinks from 137 MB to 10 MB and the app crate's library is
built without debug info too, cutting the incremental rebuild by about a
quarter before replay. Those arguments change only the application package's
fingerprint; dependency fingerprints stay shared with plain `cargo build` and
`cargo test`, and switching between `iron dev` and a plain cargo build can
recompile the app crate once. On Windows MSVC Cargo fingerprints the linker
config as usual, so switching between `iron dev` and plain builds can rebuild
dependencies once. A missing linker, a custom `[[bin]]` target, or
`IRON_DEV_NO_FAST_LINKER=1` falls back to plain `cargo build`. Nothing is
written to the application manifest or `.cargo/config.toml`.

On the Windows GNU and Unix fast path, `iron dev` also sets itself as
`RUSTC_WRAPPER` for the cargo build (when no compiler wrapper is configured
through env, `.env`, or cargo config/`CARGO_HOME`). A hidden early mode in the
`iron` executable forwards every compiler call and records the application
package's own `lib` and `bin` `rustc` invocations (exact arguments, current
directory and environment, excluding wrapper variables and
`CARGO_MAKEFLAGS`). The snapshot lives under
`target/debug/.iron-dev-replay-<package>` (owner-only permissions on Unix,
cleared by the next capturing cargo build). When only `src/**/*.rs` changed,
the dev loop skips cargo and replays those invocations directly; rustc's JSON
messages are parsed so warnings and errors still reach the terminal and the
overlay (ANSI stripped for the overlay), and the linked binary named by the
JSON artifact message is hard-linked to `target/debug/<package>` (copied if a
link is refused). A snapshot whose binary links the package's own library
must include the captured library call, so a partial snapshot cannot serve a
stale rlib. Internal wrapper variables are set after `.env` application. A
replay compile error leaves the old child serving and reports the compiler
tail on the same `build failed` path as cargo. A missing or unusual snapshot
(custom `[[bin]]`, non-lib/bin crate type, configured wrapper, opt-out) falls
back to cargo; manifest, config or `.env` changes run cargo again (recapturing
when cargo compiles the app units; otherwise the next Rust edit falls back to
cargo until a capturing build). Direct replay bypasses ~450-550 ms of cargo
startup and keeps the incremental cache warm because the arguments and
environment match cargo's.

With `--refresh`, the new child starts on a fresh loopback port and is probed
with a short (5 ms) connect timeout until it answers one HTTP request; the
proxy switches only after that, so the old child serves through builds and
failed builds. The old child stops after the new generation is published.
`IRON_DEV_TIMING=1` prints reserve, spawn, probe, ready and stop-old
milliseconds to stderr. The proxy sets `TCP_NODELAY` on accepted and upstream
connections and injects the refresh client; the client uses the status's
`runtime_error` field for the runtime overlay described above. `iron doctor`
prints a checklist of the project, port, database, migrations, reload inputs
and declared batteries for the current directory.

On the reference app at `109abf9` (clean seven-trial run) the median stages
were detect 4.0 ms, rebuild 2.1 ms, swap/warm 1.6 ms and paint 10.0 ms
(total 30.3 ms; all four stages and the total are inside budget, and the gate
passes). Trial 1 was a length-changing controller edit on the persistent rustc
worker (rebuild 180.3 ms, compile 178.4 ms; shared-host outlier); trials 2-7
were same-length literal edits on the guarded literal fast path (rebuild
1.7-2.6 ms, literal patch 0.2-0.4 ms each). Detect raw trials were 3-10 ms
plus two shared-host outliers at 53 and 67 ms; the median is 4.0 ms. Host
activation fell in pass 15: binary-search PE export lookup cut controller
swap/warm from 3.5 ms at `7a2b60d` to 1.6 ms, and route payload action
omission cut route swap from 6.1 ms to 1.4 ms at `0511ae3`. Hot-slice compile
rebuild is unchanged after rejected codegen-unit, incremental-off and
`mir-opt-level` probes. The previous clean run at `7a2b60d` measured
8.0 / 1.6 / 3.5 / 15.0 ms (total 29.0 ms); before it `8584291` measured
8.0 / 1.7 / 3.9 / 15.0 ms (total 29.4 ms); before it `9665c00` measured
8.0 / 1.6 / 4.0 / 15.0 ms (total 29.1 ms; trial 1 176.1 ms rustc rebuild);
before it `0d491d0` measured 8.0 / 1.6 / 3.9 / 17.0 ms (total 30.5 ms);
`58874fa` measured 2.0 / 187.1 / 4.1 / 14.0 ms (total 210.8 ms); `fcfd795`
measured 195.7 ms. The median rebuild is the literal-patch median; non-literal
controller edits run warm on the worker at about 130-150 ms (soak unloaded
controller rebuild median 133.0 ms at `1a95111`), down from the roughly
180-210 ms fresh-rustc floor (soak 181.4 ms at `9665c00`). Paint is measured with a 0 ms timer after the first animation-frame
callback following the `#edition` change (after that frame's renderer paint;
display presentation is not observable from the page); the previous
two-animation-frame definition stays as a diagnostic (25.0 ms, raw 20-38 ms;
32.0 ms at `7a2b60d`; 30.0 ms at `8584291`; 31.0 ms at `9665c00`; 31.0 ms at `0d491d0`; 30.0 ms at `58874fa`; 24.0 ms at `fcfd795`). The text reached the DOM in a median 4.0 ms (raw 4-5). Source-only edits on
Windows GNU use the persistent thin-plugin host.
A controller-only edit takes the guarded hot-slice fast path: setup prebuilds
a scaffold DLL and an incremental cache, the edit is checked against a `src/`
snapshot (only simple controller files under `src/controllers` changed; each
keeps its type, struct layout and action signatures and shares fixed action
slots up to 256 across controllers; controllers outside the simple shape stay
compiled in the base crate and are re-exported), `#[iron::controller]` is
expanded into action-wrapper functions (`__iron_hot_action_N`) plus an
inherent impl, and compiled to objects with `opt-level=0` and
`codegen-units=5`; a routes-only edit (`src/routes.rs`) compiles the route table
as a second hot slice (`__iron_hot_routes`) on the persistent route worker. A
`routes.iron` data edit skips rustc entirely: the host parses the file and
swaps the route table (see the route data paragraph below). The host
owns the dispatch slot tables and exports `__iron_hot_slot` and
`__iron_hot_routes_slot`; a routes activation carries the route objects and,
only when action slots are not current, the cached action objects, so
controller actions survive the route swap. Once action slots are current, a
routes payload omits action objects and the host keeps the active slots. Hot
compiles use a pruned `-L` search path (one flat hard-link directory of
dependency metadata plus the direct, proc-macro and native directories;
scratch probe 142.7 vs 171.5 ms median). On Windows x86_64 controller and
route hot compiles each reuse a persistent rustc worker: each isolated `iron`
child loads the toolchain's `rustc_driver-<hash>.dll` once, walks the PE export
table for `rustc_driver_impl::run_compiler`, and calls that export again for
each edit through a handcrafted no-op `Callbacks` vtable. The warm args, cwd
and environment are fixed per worker and checked before each compile, and
worker control variables are removed before rustc sees the environment. A
compile error aborts that worker (rustc unwinds across the driver DLL), so
that edit uses normal captured rustc replay. For a controller edit a
replacement worker starts during the fallback and is kept if the build failed
so the next controller edit is warm; a route compile failure retires the hot
plan and recovers via the full plugin, and skips spawning a replacement.
Missing DLL/export, unsupported platforms, non-Unicode
arguments, worker crashes or a 30 s timeout fall back to normal rustc, and a
spurious worker failure whose normal compile succeeds disables that worker for
the session. The driver vtable and symbol shape are compiler internals, so the
workers are best effort and each warm self-test compile must produce objects
before it is trusted. This removes repeated rustc startup and driver page-in:
steady controller compiles drop from ~180-200 ms to ~120-130 ms (soak rebuild
median 125.5 ms, reload median 137 ms; clean run trial 1 rebuild 120.6 ms), and
the route slice uses its own worker (clean baseline at `8584291`: rebuild
176.9 ms, hot compile 175.8 ms) to reach rebuild 130.2 ms / reload 142.9 ms
median at `7a2b60d`; the clean route run at `0511ae3` (code `109abf9`)
measured rebuild 137.6 ms / reload 148.0 ms with swap 1.4 ms (soak route
rebuild 149.2/156.3 ms at `1a95111`).
The host resolves imported hot-object symbols by binary-searching the sorted
PE export name table, which cut the symbol phase from 2.4-3.8 ms to
0.2-0.3 ms per image in the interleaved scratch probe. Keeping both workers
resident means two compiler DLL child processes; the soak at `8b7d1d1`
sampled host and both workers (controller +2.42 / +0.97 MiB, routes and host
in the combined +3.62 / +2.49 MiB over 30 generations) and idle workers stop
after 300 s by default (`IRON_DEV_WORKER_IDLE_MS`). A watcher thread reads the object
files while rustc closes them; the CLI preflights them as COFF against host
exports and runtime symbols, and the host maps them directly into executable
memory (sections, relocations, import slots, jump thunks, `.pdata` registration)
and patches the slots; hot edits no longer spawn `rust-lld`. Before invoking
rustc on a controller edit, the literal guard accepts same-length decoded
string literals inside a direct `const NAME: &str = "...";` initializer whose
constant is passed only as a bare runtime argument; every other source byte,
including comments and whitespace, must be identical. It rejects byte/C
strings, raw source CR/LF, length changes, other const/static items, const
functions/blocks, `match`/`if let`/`while let`, attributes, local macros and
method/index uses so compile-time uses cannot freeze an old value.
The CLI object patch then requires each old literal to occur exactly once
across allocatable COFF section raw data, in `.rdata`, with exactly one
matching `ADDR64` descriptor (zero-offset section-base symbol, addend equal to
the hit offset and equal descriptor length), rejects overlap between payload
and descriptor spans, and patches the cached action objects before packing the
same `IRONHOT1` payload. Any guard or object-check failure falls back to the
normal rustc hot slice. The host caches
the mapped scaffold image after the first hot activation and reuses it for
later hot reloads; the library stays in `Host.libraries` for the host
lifetime. It sets the route slot before the scaffold build, restores the
previous route slot through a drop guard on any build or prepare failure, and
validates and writes action slots only after build and prepare succeed,
immediately before the generation swap.
`Router::register_with<C>` is a small generic wrapper around the non-generic
`register_handler` core, so route-slice compiles are not duplicated per
controller type. Every simple controller listed in `src/controllers/mod.rs`
gets a fixed slot range (up to 256 actions total) and hot compiles with the
others;
controllers outside the simple shape stay compiled in the base crate and are
re-exported so routes still name them. Other edits use the full plugin path
(`--emit=obj`, `codegen-units=11`, fast-isel, `opt-level=1`) with `rust-lld`
writing bytes to a named pipe and the host manual PE loader (with a
`LoadLibraryW` fallback). A route hot compile failure retries the full plugin;
a failed controller hot compile reports the real compiler error without a
full-plugin retry while keeping the hot plan and prestarted replacement worker,
restores the generated controller file from the last good baseline, and treats
a source revert to that baseline as unchanged;
parse or preflight failures fall back to the full plugin as well. If the host
rejects a hot activation after preflight (mapping, allocation or slot failure),
the old generation stays serving while the CLI rebuilds and activates the full
plugin once and disables the hot path for the session.
Images with non-boilerplate TLS data route to `LoadLibraryW` so they get a real
TLS index; the standard 8-byte zero Rust GNU CRT TLS template stays on the
manual fast path. Debug assertions and overflow checks are off in the dev-only
hot/full plugin builds. Hot-slice activation sends `skip-prepare|` and skips
`prepare` (services stay alive); full/initial activations run `prepare` on a
fresh Tokio runtime. Invalid, missing or corrupt inputs keep the old generation;
link or setup failures fall back to the full plugin or replay/restart. Previous
clean runs: `109abf9` 30.3 ms (literal-patch median; trial 1 worker total 195.9 ms, max 195.9 ms), `7a2b60d` 29.0 ms (literal-patch median; trial 1 worker total 199.0 ms, max 199.0 ms), `8584291` 29.4 ms (literal-patch median; trial 1 worker total 145.1 ms, max 145.1 ms), `9665c00` 29.1 ms (literal-patch median; trial 1 rustc total 263.0 ms, max 263.0 ms), `0d491d0` 30.5 ms (trial 1 rustc total 198.1 ms), `58874fa` 210.8 ms, `fcfd795` 195.7 ms, `b2cb2bd` 211.5 ms, `38125f3` 228.6 ms (two-frame paint), `d967367` 244.6 ms, `53309e0` 228.6 ms,
`77b751f` 245.0 ms, `895e6b2` 260.7 ms,
`0a9f515` 462.7 ms,
`6d73d5a` 479.9 ms, `cf6cbc4` 1,192.6 ms, `57b302c` 1,207.4 ms, `ca6e32a`
1,841.5 ms and `a9e9a51` 2,327.1 ms. `PERFORMANCE_BUDGET.md` and
`benchmarks/reload/README.md` record the method, trials and limits. The refresh client patches changed text and attributes into the live page in place (so the EventSource stays open, the page keeps its scroll and page scripts keep their state) and falls back to a full reload for a changed script, a changed `<head>`, a different DOM shape, a redirected or non-HTML response, or a failed fetch. Paint is
measured with a 0 ms timer after the first animation frame following the
`#edition` change (after that frame's renderer paint; 10.0 ms median at
`109abf9`, 15.0 ms at `7a2b60d`, 15.0 ms at `8584291`, 15.0 ms at `9665c00`, 17.0 ms at `0d491d0`, 14.0 ms at `58874fa`, 9.0 ms at `fcfd795`); the earlier two-animation-frame definition, a 17-33 ms floor at
60 Hz even when the DOM update takes 5 ms, stays as the diagnostic
`paint_two_frames_ms` (25.0 ms at `109abf9`, 32.0 ms at `7a2b60d`, 30.0 ms at `8584291`, 31.0 ms at `9665c00`, 31.0 ms at `0d491d0`, 30.0 ms at `58874fa`, 24.0 ms at `fcfd795`). The swap stage is a few milliseconds
(1.6 ms median at `109abf9`; 3.5 ms at `7a2b60d`; 3.9 ms at `8584291`; 4.0 ms at `9665c00`; 3.9 ms at `0d491d0`; 4.1 ms at `58874fa`; 4.0 ms at `fcfd795`; 4.1 ms at `b2cb2bd`; 4.2 ms at `38125f3`; 3.5 ms at `0ed78dc`) because the DLL is loaded from
pipe bytes without a fresh file scan and the hot slice skips `prepare`; supervising a child restart previously paid a ~230-250 ms
first-execution scan of each linked executable. The hot slice handles every
simple controller under `src/controllers` and `src/routes.rs`; an edit outside
those guards (models, lib.rs, unsupported controllers, manifest or templates)
falls back to the full plugin and disables the hot path for that session.
Action and route slots are process-wide: a request already in flight on an old
generation that has not reached its action yet can dispatch through the newest
slots, while requests already inside an action finish on the mapped old code.
Controller and route workers are persistent child processes; both stop after
`IRON_DEV_WORKER_IDLE_MS` idle (default 300000 ms) and the next edit starts a
new worker. The soak samples both workers and the host: at `8b7d1d1` workers
held about 146 MB working set together, the 30-generation combined delta was
+3.62 MiB working / +2.49 MiB private, and with a 10 s idle timeout both
workers stopped with `GET /` still at 200 and the next controller edit started
a new worker in 225 ms. A routes-only edit at `8b7d1d1` measured total 147.5 ms
median (detect 3.0, rebuild 139.1 with hot compile 138.0, swap 1.4, request
4.0 ms) against 545.9 ms for the full plugin fallback
(`benchmarks/reload/results/routes-8b7d1d1.json`,
[`benchmarks/reload/ROUTES.md`](benchmarks/reload/ROUTES.md)); the pass 15 run
at `0511ae3` (code `109abf9`) measured 148.0 ms against 531.8 ms; at `7a2b60d`
it measured 142.9 ms total (rebuild 130.2, swap 6.1) against 500.1 ms, so
swap fell 6.1 -> 1.4 ms while rebuild stayed in the rustc range. The prior
clean run at `8584291` measured 191.2 ms (rebuild 176.9) against 496.5 ms, at
`9665c00` it measured 199.5 ms against 481.3 ms, the run at
`0d491d0` measured 201.6 ms against 501.6 ms, the run at
`b75d0ca` measured 206.1 ms against 505.9 ms, the run at
`3d6be46` measured 202.8 ms against 500.1 ms and the run at `9998387`
measured 253.7 ms against 554.2 ms. The route benchmark tolerates
separate stdout/stderr pipe delivery order when it reads the stderr hot timing
line without inflating request timing. Later generations reuse the host's
`AppServices` and run `routes::draw` plus `migrations::all`, so setup done
directly in `build()` beyond those services is not re-run; the host's
hand-rolled HTTP parser still returns 501 for chunked request bodies.

#### Reload speed experiments (2026-12-16, updated 2026-12-18)

Several faster-sounding paths were measured on this Windows host; direct
rustc replay, the thin-plugin host and the pass 5 hot slice were adopted:

- **Host activation export search and route payload trim (adopted in pass
  15).** The PE loader's manual symbol lookup scanned every export name of
  each loaded image. `pe_loader::manual_symbol` now binary-searches the
  sorted export name table; an interleaved scratch probe dropped the symbol
  phase from 2.4-3.8 ms to 0.2-0.3 ms per image and controller host load+build
  from 2.7-3.9 ms to 0.6-0.9 ms. Route payloads also omit cached action
  objects when the host action slots already hold the current actions, so a
  routes edit maps only the route image; the route host load+build probe fell
  from 1.2-1.4 ms to 0.6-0.8 ms. Clean controller run at `109abf9`:
  4.0 / 2.1 / 1.6 / 10.0 ms, total 30.3 ms (trial 1 180.3 ms worker rebuild
  was a shared-host outlier; soak controller rebuild median 133.0 ms; detect
  outliers 53 and 67 ms); swap/warm fell from 3.5 ms at `7a2b60d` to 1.6 ms.
  Clean route run at `0511ae3` (code `109abf9`): detect 3.0, rebuild 137.6,
  swap 1.4, request 4.0, total 148.0 ms against 531.8 ms fallback; swap fell
  from 6.1 ms at `7a2b60d`. Clean soak at `1a95111` passed all nine phases:
  15 unloaded controller reloads median 150 ms (reload raw 132-209; rebuild
  133.0 ms, raw 127.2-150.7), 15 literal reloads median 6 ms (reload raw
  5-63; rebuild 1.7 ms, patch 0.2 ms), 3,635 concurrent
  requests through 15 mixed reloads with 0 bad responses and 14 editions,
  failed-build recovery 240 ms, rapid saves converged in 245 ms, route
  add/remove 153/161 ms, controller then route add/remove 130/144/144 ms with
  `about_served_edition` true, 30 generations on one host pid with +1.38 MiB
  working / +1.48 MiB private, and duplicate-route recovery 533 ms.
- **Hot-slice compile flag probes (not adopted in pass 15).**
  `codegen-units=3` beat `cgu5` only on comment-only route edits (79-89 vs
  103-107 ms); on real `/about` add/remove edits it measured 135.1 ms median
  against 133.8 ms for `cgu5`, and controller edits 132.2 ms against 131.0 ms,
  so the tree keeps five units. `cgu2` was mixed; `cgu11` measured controller
  181.0 vs 137.8 ms and route 199.4 vs 103.4 ms; `cgu1` and
  `-C mir-opt-level=0` failed the hot path and fell back; incremental off
  measured controller 142.6 vs 137.8 ms and route 198.9 vs 103.4 ms. General
  hot-slice compile rebuild is unchanged; the gate passes via literal patch
  trials 2-7 (1.7-2.6 ms).

- **Persistent rustc workers (adopted in pass 12 for controllers, pass 13
  for routes).** The controller hot slice and route hot slice each reuse an
  isolated `iron` child that loads `rustc_driver-<hash>.dll` once and calls its
  exported `run_compiler` again for each edit through a handcrafted no-op
  `Callbacks` vtable. Compile errors abort that worker, so that edit falls back
  to normal captured rustc while a controller replacement worker starts;
  missing or unsupported worker setups fall back to normal rustc. Profiling
  real route edits on the route slice showed rustc compile was almost the whole
  rebuild (committed clean baseline at `8584291`: seven-trial route rebuild
  median 176.9 ms, hot compile 175.8 ms), so a second worker now serves
  routes. Route compile errors retire the hot plan for the session and recover
  via the full plugin (481 ms in the `7a2b60d` soak) and skip spawning a
  replacement worker. Clean controller run at `7a2b60d` measured
  8.0 / 1.6 / 3.5 / 15.0 ms medians, total 29.0 ms (trial 1 120.6 ms rebuild
  on the worker, compile 118.9 ms; trials 2-7 1.5-1.7 ms literal patches); the
  7a2b60d soak recorded 15 unloaded controller reloads at 137 ms median
  (rebuild 125.5 ms). Clean route run at `7a2b60d` measured 142.9 ms total
  (rebuild 130.2, hot compile 129.1) against 500.1 ms fallback, down from
  191.2 ms (rebuild 176.9) at `8584291` and 199.5 ms at `9665c00`. The workers
  are Windows x86_64 only, each keeps the driver resident in its own child,
  and both stop after 300 s idle by default (`IRON_DEV_WORKER_IDLE_MS`). At
  `8b7d1d1` the soak measured the controller worker at about 85 MB working /
  34 MB private and the route worker at about 61 MB working / 9 MB private
  (combined delta +3.62 / +2.49 MiB over 30 generations, same PIDs), with a
  10 s idle timeout both stopped while `GET /` stayed 200, and the next edit
  restarted a worker in 225 ms (compile 163.8 ms; 194.0 ms recovery rebuild at
  `7a2b60d`).
- **Same-length literal fast path (adopted in pass 10, hardened in pass 11).** A guarded
  literal-only source diff and cached-object `.rdata` patch avoid rustc for
  same-length plain string-literal controller edits in direct const declarations
  passed only as bare runtime arguments (no compile-time-sensitive uses). Clean
  controller run at `9665c00` measured 8.0 / 1.6 / 4.0 / 15.0 ms medians, total
  29.1 ms (trial 1 176.1 ms rustc rebuild; trials 2-7 1.5-2.1 ms literal patches);
  the nine-phase local soak passed (5,189 concurrent requests over 8 hot
  compiles and 7 literal patches, 0 bad, failed-build and duplicate-route
  recovery, 30 generations +1.66 MiB working / +2.21 MiB private).
  At `9665c00` non-literal controller compiles still paid the fresh-rustc floor
  (roughly 180-210 ms); the persistent worker added in pass 12 now brings warm
  controller compiles to about 120-130 ms on Windows x86_64, while routes and
  worker fallbacks still use rustc.
- **Guarded controller slice, object plugins, pipe bytes and manual PE loading
  (adopted in pass 5).** A six-contender tournament in scratch produced:
  `hot-slice-2` (guarded controller-only slice, save→HTTP 244.8 ms median:
  guard 2.0, compile 168.8, link 52.0, skip-prepare activation 16.9, GET
  1.2 ms; 89,088 B DLL; 1.5 s setup incl. dlltool); `rustc-tuner-2` (full
  plugin `--emit=obj` + cgu 11: build 402.4 vs 445.3 ms baseline);
  `reflective-loader` (manual PE mapping + named-pipe lld bytes: activation
  3.2 vs 21.7 ms, link 57.8 vs 67.0 ms, 40-generation soak passed, TLS-index
  caveat with `LoadLibraryW` fallback); `stability-matrix` (73/73 checks on
  HEAD `470e6d7`: HTTP parity, 2,979 concurrent GETs over 8 reloads, 20 saves,
  bursts, compile/link-failure fallback, 60-generation soak with stable
  handles/threads, private bytes +1.45 MiB and working set +22.4 MiB);
  `framework-host` (real iron/axum server, activation 26.7–28.6 ms, skipped
  because axum/tower extern paths are build-hash specific outside `deps`);
  `watcher-paint-2` (watcher ~4 ms floor; HTML-in-SSE gave no paint gain; no
  change). The merge produced the official clean run at `895e6b2` (260.7 ms);
  audit hardening at `77b751f` added hot-compile full-plugin retry and TLS
  routing, with the final clean run: detect 2.0, rebuild 220.4, swap/warm 1.0,
  paint 24.0 ms (total 245.0 ms, inside the 270 ms total budget; rebuild and
  paint still over individual budgets). The next pass at `53309e0` mapped
  hot-slice objects directly in the host (rebuild 187.0 ms); after the
  host-rejection fallback fix at `0ed78dc` the final clean run measured detect
  8.0, rebuild 173.7, swap/warm 3.5, paint 27.0 ms (total 211.3 ms; rebuild now
  inside 200 ms, paint still over 20 ms). Pass 7 at `38125f3` added the pruned
  `-L` search path and host-owned slots for controller and route-table hot
  slices: clean run detect 9.0, rebuild 182.1, swap/warm 4.2, paint 32.0 ms
  (total 228.6 ms; rebuild, swap/warm and total inside budget, paint over).
  Pass 8 at `fcfd795` (probe change from `b2cb2bd`) measures paint with a
  0 ms timer after the first animation frame following the DOM change (renderer
  paint; display presentation is not observable from the page; the two-frame
  value stays as a diagnostic), decouples the official paint wait from the
  diagnostic with edition-tagged probe stamps, describes the thin host in
  result metadata, and adds the CI recorded-results job (`gate.mjs --latest`
  plus `gate.test.mjs`; the live CI benchmark and gate landed later on
  `windows-latest` GNU for card A2-08): clean run detect 2.0, rebuild
  181.0, swap/warm 4.0, paint
  9.0 ms (two-frame diagnostic 24.0 ms), total 195.7 ms; all budgets met and
  the gate passes. A changed-source compile probe rejected `codegen-units=1`
  for hot slices (221.1 vs 189.4 ms controller, 278.1 vs 239.8 ms routes, 7
  samples each) and cgu 6/8/11/16 gave no controller-slice win; incremental
  helped routes (239.8 vs 272.0 ms) and was near neutral on the controller
  slice (189.4 vs 192.6 ms), so it stays.
  The hot guard rejects other files, struct-layout changes, signature changes
  and unsupported controller shapes; those use the full plugin path. A hot compile failure retries the
  full plugin (only real compiler errors fail the build); a hot link failure
  falls back to the full plugin.
- **Direct rustc replay and app debug override (adopted).** A real-edit cargo
  rebuild had a 1,620 ms median; `profile.dev.package.reference.debug=0` alone
  measured 1,509 ms, and replaying the captured exact lib+bin invocations
  measured 1,120 ms baseline and 1,022 ms with debug=0. Per-unit baseline:
  reference lib ~599 ms, bin ~478 ms, cargo overhead ~450-550 ms. Exact
  `--json`/error-format arguments plus cwd and env kept the incremental cache;
  dropping `CARGO_MAKEFLAGS` was safe. Shipped in `iron dev` with cargo
  fallback; harness rebuild fell from 1,568.3 ms at `ca6e32a` to 915.6 ms at
  `cf6cbc4` (937.1 ms pre-hardening at `57b302c`).
- **Thin-plugin host (adopted in pass 4).** A persistent host is compiled once
  from the captured binary invocation and exports the statically linked
  framework and app symbols. Each source edit copies app sources plus a
  generated entrypoint, compiles with the captured library arguments (contender
  A: fast-isel at `opt-level=1`, cgu 16, debug-assertions off in the live
  plugin, metadata+link emit), links with `rust-lld` against a cached reduced
  import library (`nm` + `dlltool`), and activates with a loopback POST. The
  plugin exports only its entrypoints (`.def`) with gc/strip/icf and 512/4096
  alignment. A first spike of tiny DLLs loaded in 0.6-2.4 ms, while a full
  `cdylib` was 10.1 MB/249.5 ms; contender A's plugin measured 168,448 B and the
  integrated plugin (with `prepare`) is 283,648 B; activation
  is 24.6 ms (fresh DLL load scan ~19 ms + prepare ~2 ms), with rebuild 409.8 ms.
  Old DLLs stay mapped; setup/link failures and non-Windows hosts fall back to
  replay/restart, while compile errors keep the old generation. Later
  generations reuse the host's `AppServices` and run `routes::draw` plus
  `migrations::all`; setup done directly in the app's `build()` beyond those
  services is not re-run, a documented limitation.
- **Tournament (four scratch contenders, serial judge).** A thin runtime flags
  478.8 ms total (adopted); B direct cached-link exe 756.3 ms (build 515.8 +
  swap 238.0, not adopted); C hot-slice controller plugin 263.4 ms (compile
  173.3 + link 61.5 + activate 24.6, not adopted: requires a base scaffold,
  only controller/route edits with matching struct layout and stable app API,
  and new imports regenerate the import library ~0.6–1.1 s); D native watcher
  9.2 ms vs 30.5 ms poll and paint/control study (watcher adopted: 3.0 ms harness
  detect; HTTP transport and paint rewrites dropped as noise-level).
- **Nightly Cranelift and parallel frontend.** Nightly 1.102.0 with
  `-Zcodegen-backend=cranelift` measured a steady reference rebuild of about
  1.40-1.41 s against about 1.62 s for the stable stripped binary; `cargo
  check` alone is about 0.62 s, so codegen is only part of the rebuild.
  `-Zthreads=8` and `-C prefer-dynamic` gave no incremental gain, and
  Cranelift's Windows unwinding/dylib support is incomplete. Not worth a
  nightly toolchain requirement.
- **In-process `cdylib` swap.** A prototype worker built the reference app as
  a 10.1 MB cdylib (`cargo rustc --lib -- -C linker=rust-lld -C
  strip=symbols`): incremental build 1.8 s median, fresh-content first
  `dlopen` 249.5 ms median (1.0 ms cached), start to first HTTP 200 11.9 ms,
  stop 0.9 ms. A freshly built DLL pays the same ~250 ms Windows first-load
  scan as a fresh exe, so the swap is no faster and the build is slower.
- **Fresh image scan probes.** A fresh 5 MB hello exe took ~89 ms to start
  (15 ms cached); a stripped 10 MB copy of the reference app still took
  ~250-300 ms on first run; a fresh 5 MB DLL took ~55 ms (1 ms cached). The
  scan follows code content/complexity, not debug info or path. Without an
  administrator-created Dev Drive or a Defender exclusion, the ~230 ms swap
  floor stays.
- **Paint prototypes.** On a synthetic page, headless Chromium measured a
  double-rAF of ~38 ms for a full reload, ~22 ms for fetch + DOM swap and
  ~23 ms for SSE-pushed HTML; FCP was ~9 ms. Chromium flags that uncap rAF
  shrink the probe to single-digit ms but do not change the real frame
  cadence, so the harness keeps default headless pacing. The real harness
  picked fetch + in-place body swap (paint 36.0 → 26.0 ms in that pass, 29.0 ms
  now; DOM update 4.0 ms).
- **Published function-level hot patchers.** Dioxus `subsecond`
  (jump-table patch libraries), `rustd`, `blaze` and `Relax` report much
  faster edits on Linux/macOS, but their Windows support is MSVC-only or
  untested, and workspace-crate patching is limited or experimental. None is
  verified on Windows GNU, so `iron dev` stays on the guarded thin-plugin path
  with full-plugin and replay/restart fallbacks.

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
For stylesheets, add `--css public`: a CSS change swaps the link in place and
keeps form state and scroll, while `--refresh` alone stays a full reload. A
custom host calls `LiveReload::styles`. This is the generic equivalent of
Laravel Rust's template refresh, and it is not tied to Axum or to a particular
template language.

### Swap benchmark

The repeatable benchmark measures the loader and the atomic replace, not
Cargo:

```bash
cargo bench -p hotreload-cabi --bench swap
```

It builds `examples/hot-reload/guest` once with the dev profile, warms up 10
swaps, then times 100 swaps. One swap hard-links the worker `cdylib`, loads it,
checks the ABI and protocol, replaces the current generation, and unloads the
old one. By default the swap is measured alone; the final request
proves the last generation serves, but its memory is not sampled. `--serve`
also serves one `GET /` after every swap, and `--serve-only` serves requests on
one generation without a swap. `--smoke` runs 3 swaps. The benchmark samples
the host's resident set after the warm-up, after every cycle and at the end.

Measured on 2026-12-12 in this worktree with the default hard-link staging
(no production claim):

| | |
|---|---|
| OS | Windows 11 Home 10.0.26300 |
| CPU | Intel Core i5-11400, 6 cores / 12 threads, 2.59 GHz |
| Memory | 16 GB |
| Rust | rustc 1.100.1 |
| Worker | example guest, dev `cdylib`, 19.4 MiB |
| Swaps | 100 after 10 warm-up |
| Swap p50 | 8.66 ms |
| Swap p95 | 9.53 ms |
| Swap max | 10.79 ms |
| Swap mean | 8.70 ms |
| Swap resident before / after | 6.7 MiB / 6.8 MiB |
| Swap resident delta | +0.12 MiB (+1.3 KiB per swap) |
| Private commit | 1.1 MiB / 1.1 MiB |
| Serving generation (`--serve`) | +0.01 MiB over 100 served swaps, about 0.1 KiB per generation |
| Final request | HTTP 200 from the new generation |

The 19.4 MiB artifact is not copied. The link adds one directory entry and no
data; the remaining swap time is the content hash, image load, ABI check and
atomic replace. The artifact is mapped and demand-paged, so it is not 19.4 MiB
resident; the 6.8 MiB is the host's working set. The served path stays nearly
flat because the shutdown hook reclaims a generation before unload. Read `last_build_ms` from `/__hotreload/status` for your own worker; the swap number
is not the whole reload.

A route-table generation change can avoid rebuilding the router.
`hotreload_axum::routes::{RouteTable, swappable}` builds one stable router
around a live table; `guest::route_handlers` registers it and
`guest::swap_route_table` replaces the table, dropping the old one when its last
request finishes. On the iron side, `Application::swap_route_table` swaps the
table into a built router, and the thin dev host uses it for full-plugin as well
as hot-slice activations. Benches at `591f998b`: iron route table swap 1,302.1
ns/op vs router rebuild 7,217.6 ns/op; `hotreload-axum` swap 118.3 ns/op vs
router rebuild 25,521.0 ns/op.

Routes can also be loaded from a text file instead of compiled Rust.
`Router::register_controller` registers a controller handler without adding
routes, `Router::route_table_from_data` builds a fallible table from
`routes.iron` text (`root`, verb routes, `resources`, `redirect`) and
`Application::apply_routes_data` swaps it into the live router; a bad file
leaves the old table serving. `iron dev` watches `routes.iron` at the app
root and loads it into the thin host with no compiler, link or plugin
generation. Benches at `3073d93d`: route data apply 16,878.5 ns/op in
process; reload benchmark total 5.5 ms median (detect 2.0, load/swap 0.5,
request 3.0) against 313.9 ms for the full-plugin fallback
(`benchmarks/results/2026-12-26-windows-routes-data-reload.json`).

Staging itself has a separate microbenchmark:

```bash
cargo bench -p hotreload-cabi --bench stage
```

On this machine a 100 MiB hard link took 0.35 ms p50 and a whole copy took
32.4 ms p50, so the link was about 93x faster. The benchmark reports both paths on
the machine that runs it; the absolute times depend on the filesystem and the
antivirus filter. The 2026-12-27 rerun with content and target assertions
measured raw `fs::hard_link` p50 1.393 ms, staged link p50 1.541 ms and
whole copy p50 51.8 ms (34x); a second run measured 3.483 / 3.891 / 77.7 ms.
The < 1 ms target missed on both runs because the raw link floor was above
1 ms; the target is parked open (not done). Raw output is in
`benchmarks/results/2026-12-27-windows-stage-link.txt`.

A generation that serves a request costs memory while it is live. With
`--serve` (one request after every swap), the current run stayed at 6.4 MiB
over 100 generations: +0.01 MiB, about 0.1 KiB per generation. Before the
shutdown hook existed, the same shape grew by 5.2 MiB over 100. The hook now
runs before unload and reclaims the guest's handler and runtime. A
`--serve-only` run made 100 requests on one generation (4.1 µs p50) and stayed
at 6.4 MiB, so request count alone does not grow memory. The loader and replace
path stay flat.

These numbers are machine-dependent. Run the command on the machine that
matters; the p50 and the memory delta are the comparison values. Linux and
macOS are measured by the CI bench matrix; those artifact numbers are not
transcribed here. The benchmark has a memory reader for all
three platforms and prints `not available` if the OS exposes no value.

### Sustained request acceptance

The swap table measures one request at a time. The acceptance proof keeps a
request running every 10 ms across 20 swaps:

```bash
cargo bench -p hotreload-cabi --bench sustained
```

One thread calls `Reloader::handle("GET", "/")` every 10 ms. The main thread
performs 20 swaps. Every request must return HTTP 200 and the largest
start-to-start gap must stay within four intervals (40 ms). The report counts
swaps with a request start inside; a 9 ms swap can fall between two 10 ms
requests without starving the stream. The command fails on any error, a
missing swap, a late gap, an unexpected swap count, or staging growth after the
request thread joins. It records request latency, the actual cadence, resident
memory, and the files and bytes in both the local `.hotreload` staging
directory and the system temp staging directory.

Measured on 2026-12-12 on the Windows machine above, four runs, 19.4 MiB dev
worker:

| | Runs 1–4 |
|---|---|
| Requests | 20 each |
| Errors | 0 |
| Request latency p50 / p95 / max | 41.9–55.3 / 62.3–81.0 / 85.8–298.1 µs |
| Request cadence p50 / p95 / max | 10.0 / 10.3–10.4 / 10.3–10.4 ms |
| Swaps with a request | 17/20 each; 3 shorter than 10 ms, 0 at or over it |
| Mean / max swap | 8.6–8.7 / 9.5–10.0 ms |
| Resident before / after | 6.4 / 6.4–6.5 MiB |
| Resident delta / peak | +0.02 to +0.07 / 6.4–6.6 MiB |
| Local staging growth | 0 files / 0 bytes |
| Temp staging growth | 0 files / 0 bytes |

The request thread keeps serving during the hash, load and swap. The run makes
20 requests; a 10 ms cadence can miss a 9 ms swap without starving the stream.
The cadence stayed at 10.4 ms p95 and 10.4 ms at worst. Staging is sampled after the request thread joins, so
no request is in flight and an old generation cannot hide as growth.

### Watch scan benchmark

The watcher runs a content scan before every reload. Its own benchmark uses a
temporary tree, warms the OS cache, then times 12 `Watcher::scan` calls:

```bash
cargo bench -p hotreload-cabi --bench scan
```

Two shapes show where the cost goes: 2,000 files of 2 KiB (directory and
per-file overhead) and 64 files of 512 KiB (hashing). The command prints p50,
p95, MiB/s and files/s, and removes the tree afterward.

Measured on 2026-12-13 in this worktree on the machine above (one full run,
interleaved; the tree is new, so every file is inside the two-second recent
window and this bench measures the full-read path):

| Tree | Reference p50 | Current p50 | Reference MiB/s | Current MiB/s | Gain |
|---|---:|---:|---:|---:|---:|
| 2,000 x 2 KiB (3.9 MiB) | 151.2 ms | 19.6 ms | 25.8 | 199.8 | 7.7x |
| 64 x 512 KiB (32 MiB) | 41.1 ms | 2.2 ms | 778.9 | 14,379.4 | 18.5x |

The current p95 is 27.6 ms on the small tree and 2.4 ms on the large tree.
The benchmark includes the previous sequential scanner as a reference and
interleaves it with the current scanner on the same tree, so the ratio controls
for cache and filesystem state. Absolute times move with machine load; the
ratio is the stable result. The faster path walks each root once into a vector
and sorts it, and uses the file type that `read_dir` already returns. It hashes
files on a bounded worker set (up to 12; a scan with fewer than 16 files stays
on the calling thread), keeps the calling thread busy, reads each file in
128 KiB blocks so the hash runs on data still in cache, and mixes 32 bytes per
step in four lanes instead of one. The stamp cache cannot skip a file inside
the recent window, so this table pays the full read and hash; the warm
steady-state scan is in the stat-gated bullet below. The cache still re-reads
a changed file and any file modified in the last two seconds, so the same-size
rewrite guarantee does not change. `iron dev` uses the same block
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
live.markup();
```

`wrap` adds `/__hotreload/state`, `/__hotreload/status`,
`/__hotreload/events`, `/__hotreload.js`, `POST /__hotreload/report`,
`GET /__hotreload/trace` and the HTML injection. It uses the same conservative rules: no HEAD, non-HTML,
compressed or empty bodies; chunked HTML is buffered up to the configurable
cap (8 MiB by default, `LiveReload::with_max_html_bytes`). A CSP header or
meta tag is parsed rather than skipped: an already-permissive policy is
unchanged, and a stricter one gains only a client hash, an overlay style hash
(only when inline styles are not already allowed) and narrow paths for the
push stream, status poll and report endpoint, never `'unsafe-inline'` or a
wildcard. The CLI builds its router and wraps it with the same `LiveReload`
layer, so a guard or status fix lands once. A custom host calls `begin`,
`success` and `failure` around its own rebuild, `markup` or `markup_paths`
after a template refresh, `markup_styles` for a template plus stylesheet edit,
`bump` after an asset refresh, or `styles` after a stylesheet-only change, and
gets the same overlay as the CLI.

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

For a synchronous framework, `hotreload::export_handler!` writes the required
symbols and the v2 stream symbol. For an async framework, wrap its runtime in
the handler as `hotreload-axum` does. The C header gives the exact struct
layout, frame order and status values; the test suite compiles and loads a C
worker when a C compiler is available, and fails if a present compiler cannot
build the fixture. Any language that can produce a shared library and allocate
a byte buffer can do the same; the host only calls C symbols.

The buffer is `{ ptr, len, cap, status }`, four fields in that order; `status`
is 0 for a response, 1 for a bad request, 2 for a panic, 3 for an invalid
response and 4 for a stream the host closed. The worker owns the allocation and
exports `hot_reload_free`.
The C worker conformance test is conditional on a C compiler being present; it
reports a skip rather than pretending the fixture ran when no compiler exists.

Laravel-Rust is therefore a candidate for an adapter, not a rewrite: if its
HTTP stack can build an Axum `Router`, use `hotreload-axum`; otherwise map its
request/response into `hotreload::protocol` and export the required functions,
plus `hot_reload_dispatch_stream` for a streaming response.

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
| Tower/Hyper | map the request and response to the byte protocol | automatic through the CLI when the response is HTML |
| C or another language | export the required functions from `include/hotreload.h`; the stream call is optional | automatic through the CLI when the response is HTML |

Automatic means eligible HTML, including a page with a Content-Security-Policy:
the policy is edited only where it does not already allow the client and both
host connections, and then only by one hash for that exact client and narrow
paths for the push stream and its fallback poll. The
refresh client is host-side, so a new adapter gets it when served by the CLI.
`iron dev --refresh` uses the same `LiveReload` handle in front of the child:
source-only edits on Windows GNU use the persistent thin-plugin host (hot
objects mapped in-process), while other edits use the supervised child restart
and the child gets a private loopback port; the public address belongs to the
proxy. Without the flag there is no proxy and no injection. Worker SSE and `101`
server-push responses now cross the boundary; Axum's `WebSocketUpgrade`
extractor is not bridged. Streamed request bodies, full-duplex WebSocket
messages, and host-owned auth rate-limit state are still separate contracts;
none of those are hidden behind the current feature.

### Delivery plan

| Workstream | Scope | State |
|---|---|---|
| Host refresh | generation counter, SSE push, HTML injection, stylesheet swap, `--refresh`, CSP-scoped injection and body guards | landed |
| Build feedback | `/__hotreload/events` and `/__hotreload/status`, build timing, pushed error overlay | landed |
| Watch scan | one walk per root into a sorted vector, bounded parallel hashing, 128 KiB read blocks, four-lane mix; recent-window A/B 7.7x/18.5x; warm p50 2.03 ms at 1,000 files and 17.47 ms at 10,000 files; 10k <5 ms target parked open | partial: 10k target parked, not done |
| Browser state | scroll restore on a full reload; a style swap keeps form state and scroll; a markup patch keeps text, attributes, keyed inserted/removed/reordered nodes, focus, selection, form values, scroll and page script state | landed |
| Reusable adapter | `hotreload-axum::LiveReload` for custom Axum hosts | landed |
| iron dev | optional refresh proxy in front of the thin-plugin host (source-only edits) or supervised child restart fallback; style-only refresh lane | landed |
| Framework adapters | Laravel Rust boots a real `Application` and exports its router; Tower/Hyper and C workers pass | landed |
| Transport | worker SSE, response streaming and `101` server-push WebSocket; request bodies and client messages still buffered | partial |
| Evidence | repeatable swap benchmark; CI matrix green on Ubuntu, macOS and Windows; Windows numbers transcribed here; per-generation first-request cost measured | partial |

Each workstream has a separate acceptance test. The host refresh and build
feedback lanes share only the status object; the reusable adapter has its own
router tests; the framework lanes do not change the ABI. That is what lets the
work land in parallel without a flag day.

Acceptance criteria for the landed lanes:

* A successful swap or refresh change increments the generation exactly once
  and updates or reloads an open HTML page. A template edit patches changed
  markup in place and keeps page script state; keyed insert, remove, reorder
  and nested conditional edits also patch in place without duplicate nodes;
  a public asset or generic `--refresh` change reloads.
* A stylesheet-only change increments the generation once with `mode: styles`
  and `change: style`; same-origin stylesheet links swap, the page does not
  reload, and form state and scroll survive. A page with no usable stylesheet
  falls back to a reload.
* A failed build keeps the old generation and shows the compiler error in the
  overlay; the page does not reload.
* A CSP page that already allows the client and both host connections is
  byte-for-byte unchanged; another policy gains only the client hash and the
  two host paths it actually lacks.
* A sandbox without `allow-scripts` and `allow-same-origin`, a comma-joined
  policy, a `HEAD` request, a compressed body, a `204` and a non-HTML body are
  byte-for-byte untouched.
* A custom Axum host can call `LiveReload::wrap`, `begin`, `success`,
  `failure`, `bump`, `markup` and `styles` without the CLI.
* The status JSON is valid, escaped, capped at 16 KiB of error text and carries
  `mode` and `change`.
* `iron dev --refresh` forwards the path to the child and injects the client;
  without the flag the child response has no script. A `.css` change reaches
  the style lane; a `.css` plus `.js` change in one scan reloads the page.
* A template change bumps the generation without a restart and patches markup
  in place; a non-CSS `public/` change reloads the page and the child keeps
  serving. A stylesheet change swaps styles instead.
* A repeatable `cargo bench` reports swap p50, p95 and resident memory; the
  command, machine and numbers are in this file. The swap-only path is flat in
  memory; a generation that serves a request costs about 0.1 KiB while it is
  live, and the shutdown hook reclaims it before unload.
* The sustained bench serves a request every 10 ms across 20 swaps. Four runs
  made 20 requests each with zero errors, kept the worst request gap at 10.4 ms,
  added 0.02–0.07 MiB of resident memory, and left zero new files or bytes in
  either staging directory. Three swaps per run were shorter than the 10 ms
  request interval, so they had no request start inside them and did not starve
  the stream.
* The watcher scan benchmark reports p50, throughput and an interleaved
  reference ratio for small and large trees; one full run measured 7.7x on
  small files and 18.5x on large files. An earlier round recorded a warm
  steady-state scan of 1.2 ms at 1,000 files and a 4.95 ms median at 10,000
  (4.83–5.25 ms across five runs; one earlier run 5.97 ms). The 2026-12-27
  E1 proof measured 1,000 files at 2.03 ms (1 KiB) and 1.63 ms (10 KiB), and
  10,000 files at 17.47 ms p50 (p99 25.82 ms; earlier runs that day 10.10 ms
  and 32.41 ms while a disk cleanup ran), with zero files re-read. **Parked
  open, not done:** the 10,000-file < 5 ms target misses at 17.47 ms p50 on
  10,000 files (2.03 ms p50 on 1,000 files). Why: Windows keeps the 2 s recent
  window. The 2026-12-27 change-time probe found `GetFileInformationByHandleEx`
  change time works, but costs 61.56 us per file through a handle (35-40 us
  through `NtQueryAttributesFile`) versus about 1.0 us for directory-listing
  metadata, so it is not used in the scan. The watcher now adds creation time
  to the Windows stamp for free, which catches atomic replacement with a
  restored mtime; a same-size in-place rewrite that restores both mtime and
  creation time still changes only inside the window. A same-size rewrite in
  the window still changes the fingerprint.

The Laravel Rust fixture now builds, renders and swaps:
`crates/hotreload/tests/laravel_guest.rs` boots a real `Application`, exports
`Application::into_router()` through `hotreload-axum`, checks a route, changes a
template without a rebuild and swaps to a second build. It is ignored by
default because its first build downloads Laravel's dependency tree. The
streaming ABI has a conformance test against a real `cdylib`, and the adapter
has real SSE and raw-`101` WebSocket tests. The benchmark lane has a repeatable
CI matrix; its artifact numbers need a GitHub login to download.

## Laravel Rust's development loop, compared

Laravel Rust's `laravel dev` starts the application, a queue worker and Vite
Plus together. A Rust or `.env` change rebuilds and restarts the application,
and the page in the browser refreshes when the server is back; Vite handles
frontend modules, and a template edit also refreshes the page. That is a
supervised full restart, not a library swap. See the
[installation guide](https://laravel.com/rust/docs/installation).

iron has two models, and they answer different problems:

* `iron dev` rebuilds and restarts the child process on manifest, config,
  `.env` and other Rust changes, loads `.env` into the child (an existing
  process variable wins), and reloads templates in place. On Windows GNU,
  source-only edits to simple controllers under `src/controllers` or `routes.rs`
  instead use the persistent thin-plugin host: the guarded hot slice maps objects in the
  host, so those edits swap in-process without a child restart. A `routes.iron`
  edit loads through the host's route data lane with no compile. With `--refresh`
  it also puts a loopback proxy in front, so a template edit or a successful
  reload refreshes the page, and a stylesheet edit swaps styles without
  reloading. Under the restart fallback the old child keeps serving while the
  new child builds and starts on a fresh loopback port; the proxy switches only
  after the new child answers, and a failed build keeps the old child with the
  error in the overlay. Plain `iron dev` still builds before stopping the old
  child and keeps it on a failed build, but a successful swap stops it before
  the new one binds the same port.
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
| [`hotreload-cabi`](crates/hotreload) | worker and host authors | protocol v1 and v2, the required C symbols and the optional stream call; a new protocol is a new version, not a silent change |
| [`hotreload-axum`](crates/hotreload-axum) | Axum hosts and workers | `export!` for workers, `HotReload` for the service, `LiveReload` for browser feedback |
| [`hotreload-cli`](crates/hotreload-cli) | framework users | `--manifest`, `--package`, `--library`, `--watch`, `--refresh`, `--markup`, `--css`, `--bind`, `--open`, `--poll`, `--health-*`, `--canary`, `--max-generations`, `--drain-*-ms`, and `status`; default simple reload unchanged |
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

* Added the Laravel Rust fixture: it builds its Axum router with
  `Application::into_router`, serves it through `hotreload-axum`, and tests the
  route, one template refresh and a second-generation swap
  (`crates/hotreload/tests/laravel_guest.rs`, ignored by default).
* Add a small Tower/Hyper adapter example, or document the four-symbol bridge
  with a conformance test.
* Keep the adapter contract at the required C symbols plus the optional v2
  stream call; do not require a Rust trait object to cross the library edge.
* Gate: each adapter has a worker that builds, loads, swaps and returns a
  response after a reload.

### Phase 3: iron integration

* `iron dev --refresh` is the proxy over the child process, wrapped with
  `LiveReload`; the child gets a private loopback port and no separate refresh
  path. `iron new` documents it as the one command for the browser, Rust and
  template loop: the generated `AGENTS.md` block lists `iron dev [--refresh]`.
  (Landed.)
* Gate: a generated application shows the overlay on a compile error, refreshes
  after a template edit, swaps styles after a CSS edit and swaps code after a
  Rust edit, with no manual browser step. `scripts/browser-gate.mjs` runs this
  gate against a fresh `iron new` app; `.github/workflows/browser-gate.yml` runs
  it as `Generated project reloads` on Chromium, Firefox and WebKit. Browser
  gate run `51644620519` passed all six jobs at `79c6699e` (Firefox passed on
  rerun after one `shape-changed-reload` failure on attempt 1; see
  `ROADMAP.md`).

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
* The six reserved paths stay `/__hotreload/state`, `/__hotreload/status`,
  `/__hotreload/events`, `/__hotreload/report`, `/__hotreload/trace` and
  `/__hotreload.js`.
* Development only: the loader trusts the worker and is not a sandbox.
* MSRV is 1.89, matching the workspace.

### What this plan does not promise

No publish date. No zero-growth claim for a generation that serves a request
until the worker shutdown path drops its handler and runtime. No streamed
request bodies and no full-duplex WebSocket messages yet. Those are gates, not
footnotes.

## The development loop, measured

Four things happen around a swap:

- **Coalescing.** The host builds in one synchronous loop. After each build
  it scans once; a save during the build causes one follow-up build, and the
  older artifact is never loaded. Twenty saves in one second cost two builds.
- **Sweeping.** A staged link is named
  `{stem}-{pid}-{counter}-{unix_millis}`. The first `Reloader::open` in a
  process removes names from other processes that are older than one hour. A
  young link, a link from this process, a name that does not parse and a locked
  DLL are all kept.
- **Styles without a rebuild.** `hotreload --css <path>` watches a stylesheet
  path and calls the style lane; a CSS edit in a 10,000-file tree was detected
  in 1.2 ms. `--refresh` still does a full page reload.
- **Stat-gated scan.** The watcher keeps `(len, mtime, ctime, hash)` per path and
  re-reads only a file whose stamp moved, plus any file modified in the last
  2 seconds. Repeatable `--ignore <glob>` (or `ignore = [...]` in
  `hotreload.toml`) skips extra files and folders by name or relative path, in
  addition to the built-in `target`, `.git`, `node_modules`, `.hotreload`,
  `dist`, `tmp`, `coverage`, `.next` and `.cache` list. The walk recycles its
  path buffers between scans, so a steady tree stops allocating one `PathBuf`
  per file; the remaining cost is directory enumeration. The spare buffer set
  is capped, so a tree that shrinks does not keep the old tree's allocations.
  The earlier host recorded 1.2 ms at 1,000 files and a 4.95 ms median at
  10,000. The 2026-12-27 E1 proof recorded 2.03 ms p50 at 1,000 files and
  17.47 ms p50 at 10,000 (p99 25.82 ms; earlier runs that day 10.10 ms and
  32.41 ms), with zero files re-read. **Parked open, not done:** the
  10,000-file < 5 ms target misses; it stays open with this negative result.
  Why: Windows keeps the 2 s recent window. The 2026-12-27 probe measured the
  Windows change-time API (`GetFileInformationByHandleEx` `FileBasicInfo` and
  `NtQueryAttributesFile`): it catches a same-size write with an old mtime
  restored (change time moved 22.3 ms while mtime stayed 0), rename (47.5 ms),
  cross-directory move (41.8 ms) and read-only attribute change (20.8 ms). It
  moves on the same clock tick as mtime (375 of 500 rapid writes left both
  unchanged), so the 2 s window is still needed. Per-file change time cost
  61.56 us through a handle or 35-40 us through `NtQueryAttributesFile`, versus
  about 1.0 us for directory-listing metadata; the bulk directory query
  (`FileFullDirectoryInfo`) cost 1.62-2.23 us per entry and needs a custom
  unsafe Windows directory walker.   It is not used. Rename and move are already
  caught by the path set; an attribute-only edit does not change the
  path+bytes fingerprint even if a re-read is forced. Creation time is now part
  of the Windows stamp (free in the existing metadata) and catches atomic
  replacement (creation time moved 43.3 ms) even when the old mtime is
  restored. An in-place rewrite that restores both mtime and creation time is
  still missed. The residual window stays: on Windows the 2 s recent window is
  the guard for a same-size rewrite that restores mtime and creation time; a
  deliberate rewrite of an older file can be missed there. Unix `ctime` changes
  and catches it. Raw output:
  `benchmarks/results/2026-12-27-windows-changetime-probe.txt`.
- **Settled wait.** The loop polls at 16 ms and reports a change only after
  50 ms of quiet, so a save burst is one wake-up. One build is in flight; a
  change that lands during a build discards that artifact instead of loading a
  stale generation. The proof
  `a_ten_file_save_burst_produces_one_build_and_one_swap` drives the real
  watcher and the production `drive` loop with a ten-file burst and asserts
  one build and one swap. Scripted tests also cover one save burst, a change
  during a build, and a failed build that keeps the old generation.
- **Hard-link staging.** A build is hard-linked next to its artifact before
  the load starts. A 100 MiB link takes 0.35 ms on this machine; a whole copy
  takes 32.4 ms, so the link is about 93x faster. It adds no disk bytes. A build
  replaces its output path atomically, so the loaded link keeps the old image;
  on Windows an in-place write through the other name is also denied while the
  DLL is loaded. On Unix an in-place rewrite is not safe: the builder must
  replace the path, not truncate the file. A filesystem without hard links
  falls back to a copy. The test
  `a_loaded_staged_generation_survives_a_source_replacement` loads a real
  `cdylib`, replaces the source path, and then serves the old request from the
  staged link. Cargo mode links. `--library` mode always copies instead
  (`StageMode::Copy` via `ReloadPolicy::with_staging`), because an external
  builder can rewrite the artifact in place; `copy_mode_copies_instead_of_linking`
  checks that a copy keeps its own bytes through an in-place rewrite, and
  `two_staged_generations_load_and_the_first_drops_cleanly` loads two real
  generations and drops the first. The staging bench asserts hard link,
  unchanged staged content and a < 1 ms link p50; the 2026-12-27 rerun
  measured raw `fs::hard_link` p50 1.393 ms, staged link p50 1.541 ms and
  copy p50 51.8 ms (34x; a second run 3.483 / 3.891 / 77.7 ms). **Parked open,
  not done:** the < 1 ms staging target misses on this host because the raw
  link floor is above 1 ms; raw output is in
  `benchmarks/results/2026-12-27-windows-stage-link.txt`. The `hotreload` job
  in `ci.yml` runs the staging tests and this replacement test on Ubuntu and
  macOS, where the Unix rule applies.
- **Artifact identity and in-place rewrite detection.** Each artifact has a
  fixed content identity: `hotreload-content-hash-v1`, the same fixed
  `feed`/seed/prime/mix primitive and 128 KiB block boundary the watcher uses.
  The streaming hasher keeps input chunk boundaries out of the result and does
  not use `std::hash::DefaultHasher`, so the same bytes get the same value
  across Rust versions and platforms. The identity text is `<hash>:<length>`
  (sixteen lowercase hex digits, a colon, decimal bytes). Staging snapshots
  size, mtime, ctime, device and inode before and after staging on Unix; on
  Windows, where `std` has no stable inode or change time, it snapshots size,
  mtime and creation time. The source snapshot is checked again on load. A
  same-size in-place rewrite changes `ctime` on Unix (and a replacement changes
  the inode); Windows also denies an in-place write to a loaded DLL. On Windows
  the loader also compares the staged bytes with the recorded hash before and
  after opening, which covers a same-size rewrite inside one filesystem clock
  tick that the size, mtime and creation time cannot show. A mismatch removes
  the staged name and returns the named `artifact-changed-in-place` error
  instead of loading unknown bytes. The hard link remains the fast path;
  the copy fallback verifies the source snapshot after copying and owns its
  bytes, so a later builder rewrite cannot change the staged copy. The status
  and journal expose `artifact_hash_algorithm`, `artifact_identity` and
  `canary_artifact_identity`; the host also sends `X-HotReload-Artifact` on
  responses when it provides the identity. The tests cover a stable stage,
  changed size,   changed mtime, same-size rewrite, inode/file replacement and a
  copy fallback that shares no mutable bytes.
- **Unchanged artifacts skip the load (E4, proven on `feat/hot-reload-e4`).**
  After a build, the loader stages the artifact and computes its identity
  (`<hash>:<length>`, above). When the identity matches the loaded generation's
  identity, staging discards the staged link and `Reloader::reload_from_outcome`
  returns `Reloaded::Unchanged` without calling `load_from`. Nothing is swapped,
  the generation and reload counters do not move, and open pages get no reload
  event. The CLI prints `artifact unchanged; no swap` and clears the building
  status without advancing the browser generation. Fast dev builds set
  `SOURCE_DATE_EPOCH=0` when it is unset so repeated builds of the same source
  are byte-identical (without it, a comment-only rebuild on Windows GNU differs
  only in linker timestamp bytes). The real-loader test
  `crates/hotreload/tests/e4_unchanged_skip.rs` proves the same Arc,
  generation, reload count, event log and staged file count after an unchanged
  rebuild, then swaps a changed build. The `--unchanged` reload bench (5
  samples): 5 comment-only saves all kept 20,758,016 identical bytes, with 0
  swaps, generation 1 -> 1 and reloads 0 -> 0; comment-only cargo+build p50
  3,041.6 ms; unchanged skip p50 17.57 ms vs full load (if not skipped) p50
  48.00 ms (2.7x cheaper, 30.4 ms saved); first request p50 0.088 ms before vs
  0.092 ms after. A changed edit swapped once at 51.12 ms (generation 1 -> 2,
  reloads 0 -> 1) against the 48.00 ms full load p50, within the full-load
  sample range (40.13-55.94 ms): no measurable regression. Raw output:
  `benchmarks/results/2026-12-27-windows-e4-unchanged.txt`.
- **Warm and reclaim.** A worker may export `hot_reload_warm` and
  `hot_reload_shutdown`. The Axum `export!` macro emits both; the loader warms
  after the ABI and protocol checks and calls shutdown on a dedicated thread
  before unload. The reload bench's first-request phase now measures both
  lanes on the same demo guest: p50 0.96 ms before warm (fresh copy dispatched
  without `hot_reload_warm`, lazy runtime and router) vs 0.16 ms after warm
  (7 samples; 6x faster; target under 10 ms met; earlier run 0.64 ms). Raw
  output: `benchmarks/results/2026-12-27-windows-reload-first-request.txt`.
  The 20-reload test `twenty_reloads_reclaim_runtime_threads_and_memory`
  measured resident memory 21.69 -> 21.73 MiB (+0.04 MiB) and threads 5 -> 5
  (`benchmarks/results/2026-12-27-windows-e5-reclaim.txt`). Earlier runs:
  200 handler-shutdown cycles each release one worker; 20 warm/shutdown
  cycles leave nothing to shut down; 200 served swaps add 0.02 MiB of resident
  memory.
- **Fast dev profile.** A dev build adds `debuginfo=1` and
  `split-debuginfo="unpacked"` (`"packed"` on macOS) through `--config` for
  that invocation only. It uses a probed fast linker even when the worker
  manifest already has a `[profile.dev]` section: `mold` or `lld` on Unix,
  `lld-link` on Windows MSVC, and the toolchain's `rust-lld` beside std on
  Windows GNU. An explicit `CARGO_TARGET_<triple>_LINKER` is kept. An explicit
  manifest choice for `debug` or `split-debuginfo` wins, and an explicit
  `debug = 0` skips split info because Cargo rejects that pair. When no fast
  linker is found the build falls back to the system default and prints a
  hint. It never edits the application manifest. The demo worker shrank from
  32.2 MiB to 18.5 MiB, and a whole reload cycle measures cargo+build 280 ms,
  stage+load+warm 3.1 ms, first request 0.64 ms.

  To opt in without the builder, copy these lines into `.cargo/config.toml`
  (the flags match what the builder passes per invocation):

  ```toml
  # .cargo/config.toml — optional fast development profile
  # [profile.dev]
  # debug = 1
  # split-debuginfo = "unpacked"   # "packed" (dSYM) on macOS
  #
  # Linux: use mold or lld when installed; keep the system linker otherwise.
  # [target.x86_64-unknown-linux-gnu]
  # rustflags = ["-C", "link-arg=-fuse-ld=lld"]
  #
  # Windows MSVC: lld-link when installed, or /DEBUG:FASTLINK for the default linker.
  # [target.x86_64-pc-windows-msvc]
  # linker = "lld-link"
  ```

  **Proven (E8, merged to `main` in `9954047a`):** on an incremental rebuild
  of the example worker, the fast profile links 2.02x faster (p50 583.5 ms vs
  1,178.9 ms), builds 1.08x faster (p50 3,150.2 ms vs 3,386.8 ms), and leaves
  20,762,112 bytes instead of 37,491,065 (-44.6%, 15.95 MiB saved). Raw
  output: `benchmarks/results/2026-12-27-windows-build-profile.txt`.
- **Host-owned routes.** Health checks, assets, the favicon and source maps
  belong on the host router, merged around `HotReload`. They then never cross
  the dynamic boundary. The test `a_host_route_never_reaches_a_generation`
  proves a matched host route leaves the generation untouched:

  ```rust
  let app = Router::new()
      .route("/health", get(health))
      .route("/assets/{*path}", get(asset))
      .fallback_service(HotReload::new(reloader).into_router());
  ```

  A request for `/assets/app.css` is answered by the host and never encoded.

## Protocol v1, proved by a C worker

`crates/hotreload/tests/fixtures/protocol_cases.json` is a small set of
requests. A hand-written C worker loads through the real host and returns the
expected status and byte-identical body. Two more C builds export protocol 99
and a foreign ABI; the loader refuses both with a named error. `CC=cc` in CI
makes the C test fail instead of skip when no compiler is present.

## Protocol v2, streaming by bounded callback

Protocol 2 keeps the v1 buffered call and adds one optional export:

```c
typedef int32_t (*hot_reload_emit_fn)(void *context, const uint8_t *bytes, size_t len);
int32_t hot_reload_dispatch_stream(const uint8_t *request, size_t len,
                                   hot_reload_emit_fn emit, void *context);
```

A host accepts protocol 1 or 2. A v1 worker has no stream symbol, so the host
adapts its one response into a head and one body chunk. A v2 worker uses the
stream call and keeps `hot_reload_dispatch` for a v1 host. The C header and
`hotreload::protocol` define both versions. `PROTOCOL_VERSION` is 2 and
`MIN_PROTOCOL_VERSION` is 1.

The stream is a sequence of frames. Each frame is one tag byte and a payload:

| Tag | Payload | Rule |
|---|---|---|
| `0` | JSON response head with an empty body | exactly one, first |
| `1` | one raw body chunk | zero or more, at most 64 KiB each |

A handler that returns success without a head is a bad response. The return
value is the dispatch status: `0` complete, `1` bad request, `2` panic, `3` bad
response, `4` host closed. A `4` is normal when the client disconnects.

`emit` returns zero when the host accepted the frame. A non-zero value means the
receiver is gone; the worker must stop. Each host stage holds eight chunks: a
bounded standard channel for the worker callback (safe inside the worker's
runtime), then a forwarding thread to a bounded async channel for the body. At
most 17 body chunks are outstanding (8 + 8 + one in flight), and then the worker
blocks at its next emit. There is no unbounded body buffer. A dropped response
drops the receiver; the next `emit` fails and the worker stops.

In the Axum guest:

* A `text/event-stream` response is read frame by frame and each frame is sent
  as it arrives. An SSE route is now live, not buffered.
* A `101 Switching Protocols` response whose body is a data stream is read the
  same way. The host upgrades the connection and sends each body chunk as one
  binary WebSocket message. This is a route-level contract: the guest must
  return `101` plus the body stream. Axum's `WebSocketUpgrade` extractor is not
  bridged, because its upgrade future belongs to the guest connection.
* Every other response is read into one chunk. A small response pays one frame.

The host waits up to 30 seconds for the head, then returns `504`. The call is
synchronous and not cancellable; dropping the receiver makes the worker's next
`emit` fail, but a worker stuck before that still holds its generation. A
WebSocket test uses a real `tokio-tungstenite` client against a real Axum
server. The client sends a close frame; the pump reads it and closes the socket.
Client messages are read only to detect close, not delivered to the worker.

Evidence:

* `crates/hotreload/tests/load_generation.rs::a_v2_cdylib_streams_through_the_loader`
  builds a real v2 `cdylib`, loads it, and checks the head and two chunks.
* `crates/hotreload/tests/load_generation.rs::a_raw_cdylib_can_be_loaded_and_called`
  loads a v1 worker and checks the fallback.
* `crates/hotreload/tests/export_macro.rs` checks the exported stream symbol
  and refuses a null `emit`.
* `crates/hotreload/tests/load_generation.rs::a_v2_stream_stops_when_the_host_closes`
  checks that a refused frame stops the worker.
* `crates/hotreload-axum/tests/streaming.rs` runs a real SSE route and a real
  `tokio-tungstenite` client against a real `101` route through the adapter.
* `crates/hotreload-axum/src/host.rs::the_stream_channel_applies_backpressure`
  checks that 100 fast chunks do not all queue.

This is response streaming. A request body is still read completely before the
call, and WebSocket client messages are not carried to the worker. Those need a
second, bidirectional call; they are not claimed here.

## Reload life-cycle model and proof

`hotreload::lifecycle` is a small finite state machine for the generation life
cycle. It has `Loading`, `Ready`, `Current`, `Draining`, `Unloaded` and `Bad`
generation states; three generation slots; a pending-load slot; two request
pins; and a monotonic version `0..=4`. Its events are `LoadStart`, `LoadOk`,
`LoadFail`, `Swap`, `RequestBegin`, `RequestEnd`, `Cancel`, `Rollback` and
`Unload`.

The Kani harnesses in `verification/kani/src/lifecycle.rs` prove the inductive
invariant over that finite domain. The safety properties are:

* A generation with a request pin never moves to `Unloaded`, and an unload
  event for a pinned generation is rejected.
* `LoadFail` clears the pending candidate and leaves the current generation,
  its slot and the active requests unchanged.
* `Swap` is one transition: the ready pending generation becomes `Current`, the
  old current becomes `Draining`, and the pins stay attached to their
  generation. A candidate with an older or equal version cannot replace the
  current generation.
* Every request keeps the generation named by its pin for its whole life.

The unit tests in `hotreload::lifecycle` also exhaust the reachable state graph
and assert the same properties for every reachable transition.

The model connects to the host code as follows:

| Model | Host code |
|---|---|
| `LoadStart`, `LoadOk` | `Reloader::reload_from_outcome` stages and calls `Generation::adopt_staged` |
| `LoadFail` | A `LoadError` returns before the state lock; `current`, `path` and `signature` stay unchanged |
| `Swap` | The single mutex replacement of `state.current`; the old `Arc<Generation>` is dropped after the lock |
| `RequestBegin`, `RequestEnd` | `Reloader::current()` clones the `Arc<Generation>` before dispatch and drops it after dispatch |
| `Draining`, `Unload` | Old `Arc` clones keep the library loaded; the last drop runs `Generation::drop`, the shutdown hook and the library unload |
| `Cancel` | An uncommitted staged candidate is discarded |
| `Rollback` | `Reloader::rollback_canary` discards a ready canary; the model also covers a candidate rollback before a swap |

The model does not cover dynamic-loader and staging I/O, hashing, worker panics
and unwinding, TLS destructors or thread-local state on Unix, untrusted or
malicious worker code, OS file locks, the shutdown-hook timeout/leak path, a
stream future that outlives the synchronous dispatch call, or process teardown.
The current host also has canary routing and a post-swap test window; those safeguards are outside this model, so it has no `Canary` or test-window state.

## Limits that are not hidden

* **Literal fast path is narrow.** It applies only to same-length plain string
  literals without escapes or raw CR/LF in direct `const NAME: &str = "...";`
  initializers whose constant is passed only as a bare runtime argument, with
  byte-identical source outside them and no other const/static items, const
  functions/blocks, patterns, attributes, local macros or method/index uses. Code,
  signature, type, length, escape, raw/byte/C string, compile-time-sensitive,
  comment and whitespace edits still run rustc; general controller compiles
  use the persistent worker at roughly 120-130 ms on Windows x86_64 and fall
  back to fresh rustc at roughly 180-210 ms if the worker cannot run. Routes
  use a second persistent worker at roughly 130 ms rebuild and fall back to
  fresh rustc when that worker cannot run; route compile errors abort the
  worker and still retire the hot plan for the session (full-plugin recovery).
  Two resident workers keep two compiler DLL child processes alive (soak at
  `8b7d1d1`: controller about 85 MB working / 34 MB private, routes about
  61 MB working / 9 MB private; combined 30-generation delta +3.62 / +2.49 MiB)
  and stop after 300 s idle by default (`IRON_DEV_WORKER_IDLE_MS`), restarting
  on the next edit; the soak at `8b7d1d1` recorded a 10 s idle stop/restart
  with the page still served.
* **Development only.** The loader trusts the worker. The ABI guard prevents
  mistakes between compatible builds; it is not a sandbox and does not stop a
  malicious library.
* **State is per generation.** A new library constructs fresh state. Host-owned
  infrastructure belongs in the host or an external service. Do not put a
  connection pool or session cache in the reloadable library and expect it to
  survive.
* **First-request state depends on the shutdown hook.** The Axum bridge
  creates its handler and current-thread runtime on first use. `export!` emits
  `hot_reload_shutdown`; the loader calls it before unload, which drops the
  worker and stops the runtime. A hand-written worker that exports no hook
  keeps whatever its own statics hold until the library is unloaded.
* **An in-place artifact rewrite is refused.** The staged name and the build
  output are one file. Cargo and the other supported builders replace the path;
  an external `--library` builder must do the same. Staging snapshots the source
  before and after linking and checks it again before and after the load; a
  changed size, mtime, `ctime`, inode/device or Windows creation time removes
  the staged name and returns `artifact-changed-in-place`. A loader can still
  run a builder that replaces the source path normally: the staged link keeps
  the old image. The copy fallback has separate bytes, so it is immune to later
  builder writes.
* **A killed host can leave staged links.** A generation removes its staged
  name when it drops. A process killed before the drop does not sweep
  `%TEMP%/hotreload-generations` at the next start, so names can stay behind.
  The benchmark drops each generation normally.
* **In-flight requests are safe, futures are not transferable.** The host holds
  an `Arc` for the duration of a synchronous dispatch. A worker future that
  outlives that call would still point into the old library; the Axum bridge
  completes its response body before returning, so this cannot happen through
  the adapter.
* **Streaming responses, buffered requests.** A v2 worker can send a response
  head and body chunks. It still receives a complete request body. Worker SSE
  and a route-level `101` body stream work; streamed request bodies do not.
* **WebSocket is a 101 body stream, server-push only.** The host upgrades the
  connection and sends each body chunk as one binary message. It reads client
  frames to detect a close, but does not deliver them to the worker. A standard
  Axum `WebSocketUpgrade` handler is not bridged: its upgrade belongs to the
  guest connection. Full-duplex WebSocket messages need a second call;
  ActionCable-style channels are not reloadable through this boundary yet.
* **A silent stream can delay shutdown.** A worker that is waiting for its own
  next event does not notice a dropped client until it tries to emit. The host
  channel closes at once, but an in-flight worker body can hold its generation
  until the source yields or the runtime is stopped. A production proxy would
  add a cancellation token; the development host does not claim one yet.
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
  byte on the first scan and then only a changed file or one modified in the
  last two seconds; a large tree may use up to 12 hashing threads and eight
  walking threads. It is intended for source trees, not huge repositories or
  network filesystems.
* **Platform coverage.** The loader is tested on Windows in this tree, and the
  ABI test compiles and loads a real `cdylib` there. The CI bench matrix at
  commit `a4c4245` passed the worker-swap and auth benchmarks on Ubuntu, macOS
  and Windows and uploaded one artifact per system
  ([run 48988469685](https://github.com/Bindles/iron/actions/runs/48988469685));
  the artifact contents need a GitHub login, so the latency and memory numbers
  transcribed here are the Windows run. The `hotreload` job in
  `.github/workflows/ci.yml` runs the staging, staged-load, source-replacement
  and swap tests on Ubuntu and macOS; no run of that job is recorded here yet.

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
