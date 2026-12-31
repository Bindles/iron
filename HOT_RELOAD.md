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
checklist, read [`HOT_RELOAD_ADOPTION.md`](HOT_RELOAD_ADOPTION.md). Run
[`HOT_RELOAD_KIT.md`](HOT_RELOAD_KIT.md) (`hotreload-kit` or `bash
scripts/hot-reload-kit.sh`) to check a worker against the shared contract.

## The crates

| Crate | Role |
|---|---|
| [`abi-fingerprint`](crates/abi-fingerprint) | compiler provenance and feature-set hashing for iron's in-process dynamic adapter |
| [`hotreload-cabi`](crates/hotreload) | protocol, guest exports, loader, atomic `Reloader`, cargo builder, content watcher (imported as `hotreload`) |
| [`hotreload-axum`](crates/hotreload-axum) | Axum fallback service and `export!` macro for a worker `Router` |
| [`hotreload-cli`](crates/hotreload-cli) | the `hotreload` server: build, watch and serve any worker without a bespoke host |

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
`--release`, `--open`, `--poll`, repeatable `--watch` paths and repeatable
`--refresh` paths cover the usual development cases. `--refresh` is for
templates and assets: it wakes the browser without rebuilding the worker. The host does not know which
framework produced the worker: Axum, iron and any handler compiled against the
protocol are the same required symbols, with the stream call when the worker
opts into v2.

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
{"generation":3,"building":false,"error":null,"runtime_error":null,"last_build_ms":412,"mode":"reload"}
```

`generation` changes only after a successful swap, a refresh-path change or a
stylesheet refresh. `mode` is `reload` or `styles`; `styles` asks the client to
rewrite same-origin stylesheet links with the new generation instead of
reloading. A full reload also restores the scroll position through
`sessionStorage`. `building` is true while Cargo or the loader is working.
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
no script and no overlay; that is deliberate. A strict policy that allows the
hashed client can block the overlay's inline styling, so the error text may
appear unstyled; the page still refreshes after a successful build.

This is a one-way Server-Sent Events stream, not a WebSocket: it matches the
direction of the data, the browser reconnects by itself, and the worker still
implements nothing. The fallback poll sends one small request every 500 ms only
when EventSource is absent or failing. The generation swap itself is atomic;
the refresh is a developer convenience and never runs in a production host.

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

On the reference app at `0ed78dc` (clean seven-trial run) the median stages
were detect 8.0 ms, rebuild 173.7 ms, swap/warm 3.5 ms and paint 27.0 ms
(total 211.3 ms, inside the 270 ms total budget; rebuild is inside its 200 ms
budget and paint remains over 20 ms); the text reached the DOM in a median
4.0 ms. Source-only edits on Windows GNU use the persistent thin-plugin host.
A controller-only edit takes the guarded hot-slice fast path: setup prebuilds
a scaffold DLL and an incremental cache, the edit is checked against a `src/`
snapshot (only the single simple controller changed; same type, struct layout
and action signatures), `#[iron::controller]` is expanded into action-wrapper
functions (`__iron_hot_action_N`) plus an inherent impl, and compiled to objects
with `opt-level=0` and `codegen-units=5`. A watcher thread reads the object
files while rustc closes them; the CLI preflights them as COFF against host
exports and runtime symbols, and the host maps them directly into executable
memory (sections, relocations, import slots, jump thunks, `.pdata` registration)
and patches the scaffold's `__iron_hot_slot_N` dispatch slots; hot edits no
longer spawn `rust-lld`. Other edits use the full plugin path (`--emit=obj`,
`codegen-units=11`, fast-isel, `opt-level=1`) with `rust-lld` writing bytes to
a named pipe and the host manual PE loader (with a `LoadLibraryW` fallback). A
hot compile failure retries the full plugin before reporting a build failure;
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
clean runs: `53309e0` 228.6 ms, `77b751f` 245.0 ms, `895e6b2` 260.7 ms,
`0a9f515` 462.7 ms,
`6d73d5a` 479.9 ms, `cf6cbc4` 1,192.6 ms, `57b302c` 1,207.4 ms, `ca6e32a`
1,841.5 ms and `a9e9a51` 2,327.1 ms. `PERFORMANCE_BUDGET.md` and
`benchmarks/reload/README.md` record the method, trials and limits. The refresh client swaps the body of a
script-free page in place (so the EventSource stays open and the page keeps its
scroll) and falls back to a full reload for pages with application scripts, a
changed `<head>`, a redirected or non-HTML response, or a failed fetch. Paint is
measured two animation frames after `#edition` changes, a 17-33 ms floor at
60 Hz even when the DOM update takes 5 ms. The swap stage is now ~1 ms because
the DLL is loaded from pipe bytes without a fresh file scan and the hot slice
skips `prepare`; supervising a child restart previously paid a ~230-250 ms
first-execution scan of each linked executable. The hot slice handles one simple
controller; a controller edit outside its guard falls back to the full plugin
and disables the hot path for that session. Later generations reuse the host's
`AppServices` and run `routes::draw` plus `migrations::all`, so setup done
directly in `build()` beyond those services is not re-run; the host's
hand-rolled HTTP parser still returns 501 for chunked request bodies.

#### Reload speed experiments (2026-12-16)

Several faster-sounding paths were measured on this Windows host; direct
rustc replay, the thin-plugin host and the pass 5 hot slice were adopted:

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
  inside 200 ms, paint still over 20 ms). The hot guard rejects non-controller
  edits, struct-layout changes, signature changes and unsupported controller
  shapes; those use the full plugin path. A hot compile failure retries the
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

Staging itself has a separate microbenchmark:

```bash
cargo bench -p hotreload-cabi --bench stage
```

On this machine a 100 MiB hard link took 0.35 ms p50 and a whole copy took
32.4 ms p50, so the link was about 93x faster. The benchmark reports both paths on
the machine that runs it; the absolute times depend on the filesystem and the
antivirus filter.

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
`iron dev --refresh` uses the same `LiveReload` handle in front of the supervised
child: the child gets a private loopback port, and the public address belongs to
the proxy. Without the flag there is no proxy and no injection. Worker SSE and `101`
server-push responses now cross the boundary; Axum's `WebSocketUpgrade`
extractor is not bridged. Streamed request bodies, full-duplex WebSocket
messages, and host-owned auth rate-limit state are still separate contracts;
none of those are hidden behind the current feature.

### Delivery plan

| Workstream | Scope | State |
|---|---|---|
| Host refresh | generation counter, SSE push, HTML injection, stylesheet swap, `--refresh`, CSP-scoped injection and body guards | landed |
| Build feedback | `/__hotreload/events` and `/__hotreload/status`, build timing, pushed error overlay | landed |
| Watch scan | one walk per root into a sorted vector, bounded parallel hashing, 128 KiB read blocks, four-lane mix; recent-window A/B 7.7x/18.5x; warm steady state 1.2/5.0 ms | landed |
| Browser state | scroll restore on a full reload; a style swap keeps form state and scroll | landed |
| Reusable adapter | `hotreload-axum::LiveReload` for custom Axum hosts | landed |
| iron dev | optional refresh proxy for the supervised child process; style-only refresh lane | landed |
| Framework adapters | Laravel Rust boots a real `Application` and exports its router; Tower/Hyper and C workers pass | landed |
| Transport | worker SSE, response streaming and `101` server-push WebSocket; request bodies and client messages still buffered | partial |
| Evidence | repeatable swap benchmark; CI matrix green on Ubuntu, macOS and Windows; Windows numbers transcribed here; per-generation first-request cost measured | partial |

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
  small files and 18.5x on large files. The warm steady-state scan is 1.2 ms
  at 1,000 files and a 4.95 ms median at 10,000 (4.83–5.25 ms across five
  runs; one earlier run 5.97 ms). A same-size rewrite still changes the
  fingerprint.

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

* `iron dev` is the supervised restart: it rebuilds the child process on Rust,
  manifest, config and `.env` changes, loads `.env` into the child (an existing
  process variable wins), and reloads templates in place. With `--refresh` it
  also puts a loopback proxy in front of the child, so a template edit or a
  successful restart reloads the page, and a stylesheet edit swaps styles
  without reloading. Under `--refresh` the old child keeps serving while the new
  child builds and starts on a fresh loopback port; the proxy switches only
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

No publish date. No green generated-project browser gate until its CI run
passes. No
zero-growth claim for a generation that serves a request until the worker
shutdown path drops its handler and runtime. No streamed request bodies and no
full-duplex WebSocket messages yet. Those are gates, not footnotes.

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
  2 seconds. A warm scan of 1,000 files takes 1.2 ms; 10,000 files take a median
  4.95 ms (4.83–5.25 ms across five runs; one earlier run 5.97 ms), around the
  5 ms handoff target and far under the 50 ms criterion, with zero files re-read
  and without OS events. The walk recycles its path buffers between scans, so a
  steady tree stops allocating one `PathBuf` per file; the remaining cost is
  directory enumeration. The spare buffer set is capped, so a tree that shrinks
  does not keep the old tree's allocations.
- **Settled wait.** The loop polls at 16 ms and reports a change only after
  50 ms of quiet, so a save burst is one wake-up. One build is in flight; a
  change that lands during a build discards that artifact instead of loading a
  stale generation.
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
  staged link. The `hotreload` job in `ci.yml` runs the staging tests and this
  replacement test on Ubuntu and macOS, where the Unix rule applies.
- **Warm and reclaim.** A worker may export `hot_reload_warm` and
  `hot_reload_shutdown`. The Axum `export!` macro emits both; the loader warms
  after the ABI and protocol checks and calls shutdown on a dedicated thread
  before unload. The first request after a load takes 0.64 ms (target: under
  10 ms). 200 handler-shutdown cycles each release one worker; 20 warm/shutdown
  cycles leave nothing to shut down; 200 served swaps add 0.02 MiB of resident
  memory.
- **Fast dev profile.** A dev build adds `debuginfo=1` and
  `split-debuginfo="unpacked"` through `--config` for that invocation only. It
  uses a probed fast linker even when the worker manifest already has a
  `[profile.dev]` section. An explicit manifest choice for `debug` or
  `split-debuginfo` wins, and an explicit `debug = 0` skips split info because
  Cargo rejects that pair. It never edits the application manifest. The demo
  worker shrank from 32.2 MiB to 18.5 MiB, and a whole reload cycle measures
  cargo+build 280 ms, stage+load+warm 3.1 ms, first request 0.64 ms.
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
| `Rollback` | Modeled for a future host API; the current `Reloader` has no rollback method |

The model does not cover dynamic-loader and staging I/O, hashing, worker panics
and unwinding, TLS destructors or thread-local state on Unix, untrusted or
malicious worker code, OS file locks, the shutdown-hook timeout/leak path, a
stream future that outlives the synchronous dispatch call, or process teardown.
The host also has no canary routing, so the model has no `Canary` state.

## Optional worker manifest

A worker may publish a versioned JSON manifest as the optional
`hot_reload_manifest` export. `hotreload::export_manifest!` emits the symbol;
the host reads it when loading the generation and rejects an invalid manifest
with a named error before the swap. Workers that do not export the symbol keep
working without a manifest.

The schema is version 1:

```json
{
  "schema_version": 1,
  "routes": [{ "method": "GET", "path": "/" }],
  "health": { "method": "GET", "path": "/health" },
  "migrations": ["0001_init"],
  "capabilities": ["stream", "styles"]
}
```

`routes` are unique uppercase-method/path pairs; paths must start with `/`.
`health` is optional and must use `GET` or `HEAD`. `migrations` and
`capabilities` are optional string lists. Unknown capabilities are accepted and
warned about; unknown schema versions, malformed JSON, duplicate routes, invalid
paths and non-read-only health methods are rejected with named errors.

When a reload swaps generations, routes present in the serving manifest but
missing from the candidate produce non-fatal warnings on stderr. A manifest's
`status.paths` are published in `/__hotreload/status` so route-scoped browser
refresh can skip those paths; without a manifest `paths` is an empty list. The `hotreload` CLI also accepts `--worker-manifest <path>` for workers that
publish the JSON out of band. When a candidate manifest declares `health`, the
`Reloader` runs that probe as its pre-swap health gate even without
`--health-path`; a failed probe returns `LoadError::Unhealthy` and the candidate
never takes traffic. The manifest probe wins over a host-configured health
path, while the host timeout and retry settings still apply. Without a manifest
probe the configured gate is used as before. Canary load and promotion run the
same manifest probe.

## Generic host safeguards (R04)

`hotreload::safeguards` holds the framework-neutral safety contract shared by
hosts: `HealthGate` (read-only `GET`/`HEAD`, timeout, retry, fail closed),
`CanaryState` (isolated candidate, explicit promote/rollback, drain on rollback),
`RouteState` (stable route fingerprint, added/removed routes, warnings),
`MigrationLedger` (applied names and destructive-name fence), `DrainTracker`
(warn once, kill/restart bound), `GenerationLimiter` (load cap) and
`HostJournal` (versioned JSON status/journal schema).

`Reloader` uses the health gate before a swap or canary promotion. A failed
gate returns `LoadError::Unhealthy` and keeps the primary serving. A canary is
loaded with `load_canary_from`, serves normal traffic only after
`promote_canary`, and is dropped with `rollback_canary`. A manifest health probe
is used automatically when present. `Reloader::handle` counts in-flight requests
and exposes the count with `in_flight()`.

`/__hotreload/status` merges a host journal through `LiveReload::set_journal`;
the browser's `generation` field stays authoritative and the full journal is
also present under `journal`. The `hotreload` CLI parses `--health-path`,
`--health-method`, `--health-timeout-ms`, `--health-retries`, `--canary`,
`--max-generations`, `--drain-warn-ms` and `--drain-kill-ms`; default flags keep
a simple worker reload unchanged. The CLI still starts a simple development
loop, so canary promotion, drain exit code 75 and the load cap are exposed as
library/status primitives rather than the CLI's default flow.

The journal schema is version 1 and additive: consumers should ignore unknown
fields. A worker without a manifest still runs with these fields empty.

## Post-swap test window and automatic rollback (R06)

The opt-in `TestWindowPolicy` keeps the previous generation ready after a swap
for a short window: a time limit in milliseconds, a request limit, or both.
`Reloader::set_test_window(Some(policy))` enables it; without a policy the old
simple swap behavior is unchanged. New requests go to the candidate while the
previous generation stays pinned. 5xx responses and worker panics count as
failures; on the configured threshold the reloader atomically swaps back to
the previous generation, marks the window `rolled_back`, records the reason in
`TestWindowStatus`, and drops the candidate when no request still pins it.
A request keeps its generation, so an in-flight request that started on the
candidate finishes before that candidate unloads.

On success the window becomes `passed` and the old generation retires through
the normal Arc drain/unload path. Canary promotion uses the same window when
a policy is set. `Reloader::test_window_status()` exposes the state, candidate
and previous generation, request/failure/panic/5xx counts, rollback count,
last reason and recent events for status and journals. The CLI accepts
`--test-window-ms`, `--test-window-requests` and `--test-window-failures`.
The panic contract follows the host capture rules: a worker panic that becomes
a handle error rolls back, but a foreign abort or process crash still needs an
external supervisor.

## Shape-preserving browser patch (R07)

The refresh client patches template shape changes in place when a safe key is
present. Elements with `data-key` or a non-empty `id` can be inserted, removed
or reordered inside a matched parent; unkeyed elements match by tag and ordinal
and must keep their tag counts. Text and comments are anchored to the preceding
element, so whitespace around a keyed insert does not shift script text inside
other elements. Unchanged nodes keep their identity, form values, focus,
selection and scroll position, and `<template>` content uses the same diff.
Ambiguous duplicate keys, unkeyed element additions or removals, a key that
changes its tag, and script-added DOM shape changes still return
`shape-changed` and reload the page. A changed or newly inserted script returns
`script-changed`. Stylesheet swapping is unchanged, and the open EventSource is
not disturbed by an in-place patch.

## Pure decision rules crate (R16)

`crates/iron-rules` is a `no_std` crate with no dependencies, no allocator and
no I/O. It owns the pure rules that contracts and hosts share:

- `money`: checked minor-unit arithmetic, canonical decimal writing into a
  fixed 24-byte buffer and largest-remainder allocation into a caller slice;
- `state`: history bound, sequence increase and next sequence;
- `guard`: limit validation, token-bucket math, idempotency begin table,
  expiry by nanoseconds and insert capacity;
- `i18n`: the `PluralRule` type, locale lookup without allocation and the CLDR
  integer plural forms;
- `hotreload`: ABI, protocol, warm, reload, stream, staged-name parse and sweep
  decisions;
- `change_plan`: the browser reload-vs-patch decision table (`live.js` order).

The existing public `spec` views stay in place: `hotreload`, `iron-money`,
`iron-guard` and `iron-i18n` re-export the pure items, and keep thin wrappers
where a `String`, `Vec` or `Duration` is part of the public API. `iron-state`
calls the pure rules from its generic `MachineView` helpers. `iron-policy::spec`
stays in `iron-policy` because `Action::Custom(String)` and `Denied` depend on
framework-owned types. Ownership and the rule "a pure rule lives in one place"
are in `crates/iron-rules/README.md`.

Shared fixtures: `crates/iron-rules/fixtures/change-plan.tsv` holds the 288
normalized `changePlan` matrix rows. The Rust crate test, the Bun `live.js` test
and `go/rules` test read that table; the JSON fixture still holds the defaulting
cases and source pins. `scripts/check-pure-rules.sh` fails if the pure crate
gains a dependency or uses `std`, `alloc` or I/O in non-test source; CI runs it
in the `agents` job. The Kani crate points the pure harnesses at `iron_rules`
and adds a `change_plan` harness. Kani is not installed on the Windows host
used for this card, so the proof run and before/after wall-time measurement
remain open; run `bash verification/kani/run-all.sh` on Linux/WSL and update
`verification/kani/RESULTS.md`. The Go package test was not run locally because
Go is not installed here.

## Reload reason aggregate (R15)

`POST /__hotreload/report` accepts a JSON body `{ "reason": string,
"generation": number }` up to 1 KiB. The reason must be one of the 17
allowlisted causes that `live.js` reports:

- `asset` — an asset version changed the page;
- `unknown-change` — a generation changed without a matching rule;
- `style-unavailable` — a stylesheet target could not be replaced;
- `no-dom` — no DOM parser or document was available;
- `no-baseline` — no baseline document was stored;
- `no-baseline-stamp` — the baseline had no generation stamp;
- `baseline-race` — the baseline changed while it was being read;
- `fetch-failed` — the baseline fetch failed;
- `non-html` — the baseline was not HTML;
- `redirected` — the baseline request redirected;
- `missing-document` — the response had no document element;
- `document-changed` — the document root differed from the baseline;
- `head-changed` — the head differed from the baseline;
- `inline-style-csp` — an inline style could not be restored under CSP;
- `script-changed` — a script differed from the baseline;
- `shape-changed` — the DOM shape differed from a safe patch;
- `template-changed` — template content differed from a safe patch.

An unknown reason returns HTTP 400 `invalid-reload-reason`; malformed JSON or a
negative generation returns 400 `invalid-report`; an oversized body returns 413
`report-too-large`. Only the reason, generation and host timestamp are stored:
no URL, header, cookie or other browser data is kept, and nothing is persisted.

`GET /__hotreload/status` includes `reload_reports`: `total`, `by_reason`
(count, first/last seen in milliseconds, first/last generation), bounded
`by_generation` buckets (last 16 generations with per-reason counts), a bounded
`recent` ring (last 32 reports), `last`, and `limits`. The top-level
`last_reload_report` keeps the last report for compatibility. The build
`generation`, error and mode are separate and are not changed by reporting.

`POST /__hotreload/reports/reset` clears the in-memory report aggregate only,
returns `{ "reset": true, "cleared": n }`, keeps the serving generation, and
publishes the empty status to open event streams. `hotreload-reports [--url
http://127.0.0.1:3000] [--json]` reads the aggregate over HTTP, and
`hotreload-reports --reset` clears it. There is no `iron status` command or dev
MCP server in this tree, so those surfaces are not added here.

Review loop: start `iron dev --refresh` (or `hotreload --refresh`), use the app
normally, then run `hotreload-reports` or read `/__hotreload/status`. Look at the
highest `by_reason` counts for unexpected full reloads, use `last_generation`
and `by_generation` to find the change that caused them, then reset before the
next review so old counts do not mix with new ones. The reason list stays in
step with `RELOAD_REASONS` in `crates/hotreload-axum/src/live.js` and
`RELOAD_REASONS` in `live.rs` (R07 may add reasons; update both and this list).

Tests in `live.rs` cover aggregation by reason and generation, first/last seen,
unknown reason rejection, malformed and oversized bodies, the 32-entry recent
ring and 16-generation bucket limits, reset scope, and concurrent reports.

## Project config and scaffold (R14)

`hotreload.toml` is a flat TOML config with an optional `[hotreload]` header.
It supports manifest/package, library, build_command, watch, refresh, css,
host/port or bind, profile, poll/settle milliseconds, worker manifest, health
path/method/timeouts/retries, canary, generation limit/restart, drain bounds and
open. Paths are relative to the config file. CLI flags override config scalars;
a CLI watch/refresh/css list replaces the config list. Validation errors have
named codes like `config-unknown-key`, `config-missing-package` and
`config-invalid-bind`.

`hotreload --config <path>` loads the file. Without `--config`, `--manifest` or
`--library`, the host discovers `hotreload.toml` in the current directory.
`hotreload init [dir]` creates a config, a dependency-free worker cdylib with
the C ABI exports, a worker manifest and `smoke.sh`; it refuses to overwrite
an existing file. `build_command` runs in the config directory and expects the
configured `library` path as output.

The in-repo fixture config is `examples/hot-reload/guest/hotreload.toml`. The
scaffold was built, started with `hotreload --config hotreload.toml`, served
`hi`, then reloaded to `new` after one `BODY` edit (836 ms swap on Windows).
No external project has adopted the host yet; the two-adopter part of R14 is
still open.

## Fixed artifact identity and in-place rewrite detection (R13)

Artifact identity uses the fixed FNV-1a 64-bit hash (`fnv1a-64`), the same
seed and prime the watcher uses. It replaces the standard-library
`DefaultHasher`, so the same bytes give the same identity across Rust versions,
platforms and read chunk sizes. The identity string is
`fnv1a-64:<16 hex hash>:<byte length>`.

`stage_checked` records a metadata snapshot (size, modification time, change
time, and on Unix device/inode) and the fixed hash before staging, then reads
both again from the staged path after staging. A hard link is the fast path. A
copy fallback is verified against the source snapshot so it cannot keep mutable
bytes from an external builder. If the source changes in place during staging,
the staged file is removed and staging returns the named error
`artifact-changed-in-place`. An atomic path replacement (new inode on Unix)
keeps the old staged bytes and is safe. `verify_staged` repeats the snapshot
check on load; a changed staged file is never loaded as a generation.

On Unix, in-place rewrite detection uses the same inode plus size/mtime/ctime
and the staged hash. On Windows, the loaded image blocks in-place writes; the
snapshot size and modification time are still checked, and a copy fallback is
compared against the source metadata and hash.

The identity is exposed as:

- status field `artifact_identity` (with `artifact_hash: "fnv1a-64"`) in
  `Reloader::status_json()`;
- response header `x-iron-artifact-identity` on buffered worker responses;
- `HostJournal::artifact_identity`, recorded by the CLI at startup.

Tests in `crates/hotreload/src/staging.rs` cover the fixed hash vectors, a
stable hard link, changed size, changed mtime, same-size rewrite, inode
replacement and load-time snapshot verification. They run on Windows here; the
Unix/Linux and macOS matrix is not run in this workspace.

## Generation-tagged traces and last-request replay (R12)

Trace schema 2 adds the optional `generation` field (positive integer) and the
response metadata header `x-iron-generation`. The host stamps every worker
request with `x-iron-generation: <serving generation>`; the iron trace
middleware records it in the trace and copies it to the response header,
including error responses. The field is documented in `TRACE.md`.

`Reloader` keeps a bounded history of the newest request per serving generation
(`MAX_LAST_REQUESTS = 16`): method, path only, status, elapsed milliseconds,
matched manifest route pattern (path fallback), and a replayable flag. It never
records query strings, headers, bodies or cookies. Status JSON from
`Reloader::status_json()` exposes `generation`, `last_request` and
`last_replay`.

`Reloader::replay_last_request()` replays only GET or HEAD, using only the
recorded path. It compares status, elapsed time and route identity against the
previous request, and refuses POST or other unsafe methods. Replay is
loopback/local-host only: the CLI command opens the artifact locally and does
not bind a network port. If the serving generation changes while a replay is in
flight, replay returns `stale-generation` (`ReplayError::StaleGeneration`) and
never reports a mixed-generation diff.

```bash
cargo run -p hotreload-cli --bin hotreload-replay -- \
  --library target/debug/libworker.so --method GET --path /items/1 \
  --swap-path target/debug/ext/libworker.so
```

The command loads the first artifact, records one request, swaps to
`--swap-path` when given, replays the recorded request, and prints the status
JSON with the `last_request` and `last_replay` diff. Tests in
`crates/hotreload/src/reloader.rs` cover generation headers, replay before and
after a swap, route and status diffs, unsafe/failed replay, stale-generation
rejection and the bounded history. The repository has no `DEV_MCP.md`; MCP
tools are not changed by this card.

## Browser client state-machine fuzz (R11)

`crates/hotreload-axum/tests/live_fuzz.test.mjs` runs the shipped
`src/live.js` inside a fake browser: fake DOM and DOMParser, controllable and
delayed fetch responses, fake EventSource, virtual timers, animation frames and
`location.reload`. A seeded generator mixes status events (generations, change
kinds, build/runtime errors, building state, route paths), stylesheet load and
error events, page-fetch success/failure/delay/redirect resolutions, out-of-
order stale responses and timer ticks. Each step checks these invariants:

- after a settled stylesheet update, one source has one stylesheet link; an old
  sheet is never removed before a replacement for the same source has loaded;
- one generation causes at most one full reload while the page stays alive;
- a stale page-fetch response never changes the page or causes a reload;
- an error shows the overlay with its text, a fresh error replaces an older
  one, and a successful update clears it;
- every reload reports exactly one valid reason from `RELOAD_REASONS`.

The default bounded run uses seeds `1, 7, 42, 101, 314, 1337, 20261231` and 36
events each; it runs in about 0.1 seconds in Bun (the test fails above 5 seconds).
Saved regression scenarios cover overlapping stylesheet generations, stale
fetch, overlay transitions and a repeated `markup-style` burst. Replay one seed
deterministically with:

```bash
HOTRELOAD_FUZZ_SEED=7 bun test crates/hotreload-axum/tests/live_fuzz.test.mjs
```

The fuzz test runs in the CI `live-client` Bun job and the browser-gate workflow.
Limits: the fake DOM does not model real browser layout, paint, CSP enforcement
or network buffering. The HTML snapshot parser understands the fixture's
tags/attributes, not arbitrary malformed HTML; real layout and CSP stay covered
by the browser gate and server tests.

## Unix fast path, generation cap and unload check (R10)

The persistent thin-plugin host and the guarded hot-slice fast path stay
Windows GNU only. They use PE loading, COFF object preflight and a Windows
GNU import library; porting them needs a Mach-O/ELF mapper and loader and is
not part of R10. The selected Unix design is the supported replay and
child-process restart fallback already used outside Windows GNU. On Linux and
macOS a Rust edit keeps the replay build and swaps a fresh child on a new
loopback port; the old child serves until the new one answers. The measured
gap between that fallback and the Windows thin-plugin fast path on Linux and
macOS is not recorded yet: the reload harness must be run on those machines
before any Unix latency claim is made.

The generic host now enforces a loaded-generation cap. `--max-generations N`
reaches `Reloader::set_max_generations`; a changed artifact past the cap
returns `LoadError::GenerationCapReached { limit }` without staging or loading
a new library, and the serving generation keeps answering. An unchanged
artifact does not spend cap budget. The limiter recorded in the journal (when
a worker manifest is supplied) reports loaded count and cap. `--restart-on-cap`
makes the Unix host re-exec itself with the same arguments after the refusal
so old mappings and cap state reset; on other platforms the flag returns a
named error and needs an external supervisor.

The `hotreload::unload` module probes mapped images: Linux reads unique
file-backed paths in `/proc/self/maps`, macOS asks dyld for loaded image
names, and other platforms return `None`. `Generation::staged_path` plus
`is_image_mapped` let a test hold an old generation and see its image stay
mapped while pinned, then unmap after its last `Arc` drops. The
`unix_unload` test runs an eight-generation soak with those assertions and CI
runs it on Linux and macOS. On Windows only the synthetic maps-parser unit
test runs; the Unix unload evidence still needs a CI run on those runners.

## Stream cancellation (R08, first slice)

Protocol v3 adds an optional `hot_reload_dispatch_stream_cancel` export. The
export receives a cancel-poll callback in addition to the emit callback. A
worker calls the cancel callback at safe points and returns when it reports
cancelled. A v1 or v2 worker has no such export; the host falls back to the v2
stream and its emit callback returns false as soon as the cancellation token is
cancelled, so the worker sees a closed stream at its next frame.

`CancellationToken` is a thread-safe flag. `Reloader::dispatch_stream_cancel`
and `Generation::dispatch_stream_cancel` pin the current generation, count the
call as in flight, and release the pin only after the worker call returns. A
cancelled call returns `HandleError::Cancelled`; `Reloader::cancelled_calls()`
reports the count and `HostJournal` carries a `cancelled_calls` status field.
The buffered `hot_reload_dispatch` path is unchanged. Version rules: v1 is the
buffered call, v2 adds response streaming, and v3 adds the cancellation
callback; the host accepts every version from 1 through 3.

R08 also adds streamed request bodies and full-duplex WebSocket sessions in
protocol v3. `hot_reload_dispatch_v3` receives a read callback; the host returns
at most 64 KiB per call and the request head carries an empty body. A worker
that lacks the export gets the v2 buffered request body instead.
`Generation::dispatch_stream_body` and `Reloader::dispatch_stream_body` enforce
the body cap and host cancellation; the reloader pins the generation for the
whole call.

`hot_reload_websocket` receives JSON-encoded `WebSocketFrame` callbacks for
text, binary, close, ping and pong. `WebSocketBus` queues host-to-worker frames
while a session runs; the worker send callback decodes frames, validates
opcodes and control-frame limits, and stops the session when the host callback
returns false. `Reloader::run_websocket` pins the generation and counts the
session in flight until the close handshake returns.

The Axum, C, Ruby and iron adapter fixture coverage for these paths is still
open; the new tests use raw protocol-v3 fixture workers.

## Limits that are not hidden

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
* **In-place artifact rewrite is refused.** The staged name and the build
  output are one file. On Unix a builder that truncates or overwrites that path
  changes the shared inode; staging and load snapshot/hash checks return
  `artifact-changed-in-place` instead of serving unknown bytes. Cargo and the
  other supported builders replace the path atomically; an external
  `--library` builder should do the same. On Windows the loaded image blocks an
  in-place write. A same-inode rewrite that finishes before staging starts is
  simply the next generation.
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
