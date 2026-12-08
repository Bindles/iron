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

Then edit `examples/hot-reload/guest/src/lib.rs` and refresh. A failed build
keeps the previous generation serving; the listener is never rebound.

The generic command needs only a worker manifest and package:

```bash
cargo run -p hotreload-cli -- \
  --manifest examples/hot-reload/guest/Cargo.toml \
  --package hotreload-demo-guest
```

It watches the worker's `src/` and manifest by default, builds the first
generation before binding `127.0.0.1:3000`, and swaps later builds. `--bind`,
`--release` and repeatable `--watch` paths cover the usual development cases.
It does not know which framework produced the worker: Axum, iron and any
handler compiled against the protocol are the same four symbols.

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

## Limits that are not hidden

* **Development only.** The loader trusts the worker. The ABI guard prevents
  mistakes between compatible builds; it is not a sandbox and does not stop a
  malicious library.
* **State is per generation.** A new library constructs fresh state. Host-owned
  infrastructure belongs in the host or an external service. Do not put a
  connection pool or session cache in the reloadable library and expect it to
  survive.
* **In-flight requests are safe, futures are not transferable.** The host holds
  an `Arc` for the duration of a synchronous dispatch. A worker future that
  outlives that call would still point into the old library; the Axum bridge
  completes its `oneshot` before returning, so this cannot happen through the
  adapter.
* **Request/response only.** The envelope carries a method, URI, headers and a
  complete body. WebSocket upgrades, server-sent events, streaming request
  bodies and streaming responses need an ABI extension; the Axum adapter is
  not a replacement for a streaming proxy. This is also why ActionCable-style
  channels are not reloadable through it yet.
* **Axum request extensions are host-only.** `ConnectInfo`, axum's
  `Extension` state and other values stored in request extensions do not cross
  the envelope. Put peer/authentication facts in headers, or serve those routes
  from the host outside the reloadable fallback.
* **Polling watcher.** `Watcher` hashes content; it does not use OS events, so
  it has no extra dependency and no platform event semantics. It is intended
  for source trees, not huge repositories.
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
