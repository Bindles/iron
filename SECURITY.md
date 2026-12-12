# Security and failure model

This page is the threat model for `hotreload`: the host that keeps its
listener, the worker `cdylib` it loads, the C ABI between them, and the
development endpoints the host serves. It names the checks that exist, the
failures they contain, and the risks that stay open.

The short version: **a worker is trusted code**. The ABI check proves that the
library and the host agree on a byte layout and a wire version. It is not a
sandbox, an allowlist, or a signature check. Load only a library you built.

## Scope

Covered:

- the dynamic library boundary: `hot_reload_abi`, `hot_reload_protocol`,
  `hot_reload_dispatch`, `hot_reload_free`;
- the JSON request and response envelope, including its 32 MiB body cap;
- the loader, the staged link, and generation lifetime;
- the development endpoints under `/__hotreload/` and the refresh client;
- the build step the host runs (`CargoBuilder`).

Not in scope: TLS, authentication of application routes, the application's own
bugs, and an operating-system sandbox. The development host is a developer
tool. It has no login and no TLS.

## Assets

| Asset | Why it matters |
|---|---|
| The host process and its memory | It holds the application, session cookies, database handles and, during a build, the developer's environment. |
| The worker artifact and its staged link | A replaced file is code execution in the host; the link refers to the same bytes. |
| The developer machine | `cargo build` runs build scripts and proc macros with the developer's privileges. |
| Build diagnostics | They contain source paths and fragments of private code. |
| The served page | An injected script would run in the developer's browser with the page's origin. |

## Trust boundary

```text
  untrusted bytes                    trusted code                 trusted input
  ─────────────                      ────────────                 ─────────────
  HTTP request  ──►  host  ──►  JSON envelope  ──►  worker cdylib  ◄──  cargo
                     │                                  │
                     └── checks: body cap, ABI,         └── checks: decode,
                         protocol, buffer ownership        catch_unwind, encode
```

The boundary carries bytes, never a Rust value. A `Vec`, `String`, trait
object or `AppState` never crosses the dynamic-library edge, so a stale
generation cannot hold host-owned data when it unloads. The response buffer is
allocated by the worker and freed by the worker; the host copies the bytes and
calls `hot_reload_free` exactly once. A buffer with a null pointer and a
non-zero length is refused as `InvalidBuffer` rather than dereferenced.

The check is two numbers: a stable C-ABI magic
(`0x686f745f72656c01`) and a wire version. A mismatch is a refused load, not
undefined behaviour. A different Rust compiler is not a mismatch, because no
Rust ABI crosses the edge. A library that prints the right numbers and then
does something hostile passes the check. That is the intended limit.

## Adversaries

### R1 · A hostile HTTP request

The request is untrusted. The host reads at most
[`MAX_BODY_BYTES`](crates/hotreload/src/protocol.rs) (32 MiB) into memory
and answers `413` before the worker sees an oversized body. Header names and
values that are not valid HTTP text are skipped when the response is rebuilt,
so a worker cannot smuggle a malformed header into the host's response. The
envelope decoder rejects malformed JSON, malformed base64, a body over the cap
and a status outside `100..=599`.

What R1 cannot do: make the host read a file, reach another process, or keep a
thread after the response. What it can do: consume CPU inside the worker's
handler, which is the application's own problem.

### R2 · A hostile dependency or build script

`CargoBuilder` runs `cargo build` as the developer, with the inherited
environment and working directory. A build script or proc macro in the
dependency graph can read the environment, the filesystem and the network. No
part of this project changes that; it is Cargo's model. The controls are
process-level, not code-level:

- `Cargo.lock` is committed, so a resolve is reproducible;
- `rust-toolchain.toml` pins the compiler, so CI and a developer agree;
- the workspace MSRV is declared (`rust-version = "1.89"`);
- dependencies are reviewed before they are added, and the tree is small on
  purpose. `hotreload` itself has no build script and four dependencies
  (`base64`, `serde`, `serde_json`, and optional `libloading`);
- `.github/workflows/supply-chain.yml` runs `cargo-deny` (advisories, licences,
  banned crates, sources), `cargo-audit`, and an auditable application build;
- `deny.toml` records the licence allow list and source policy;
- `scripts/sbom.mjs` writes a CycloneDX SBOM from the Cargo lockfile graph.

A compromised crate still owns the machine during `cargo build`. These tools
are supply-chain controls, not a sandbox, and none of them can prove that a
reviewed crate is honest. They stop a known advisory, a yanked release, an
unexpected registry and a licence the project has not accepted.

### R3 · A local user who can write the staging directory

A generation is hard-linked next to the artifact in
`.hotreload/<stem>-<pid>-<counter>-<millis>.<ext>` and then loaded. When the
artifact directory is not writable, the link goes under
`<temp>/hotreload-generations/`. The link exists because Windows cannot replace
a loaded DLL. If another local user can write that directory, they can replace
the staged name between the link and the load, or pre-create the next name. On
a single-user desktop this is the same trust as the developer's own account.
On a shared machine it is a real time-of-check/time-of-use window.

Controls today: the name contains the process id, a monotonic counter and the
creation time, the link is created by the host's own account, and a name is
removed when its generation drops. A startup sweep removes links left by a
killed host. It removes a file only when the name is well formed, the pid is
not the current process, and the timestamp is older than one hour. A name
belonging to another live host is removed on Unix (the library is already
mapped, so the mapping survives) and kept on Windows (the loaded DLL is locked
and the delete fails). The sweep is a cleanup, not a security boundary.

Guidance: do not run the development host on a multi-user machine with a shared
artifact directory or `TMPDIR`, and keep both directories writable only by your
account.

### R4 · The application's own mistake

The common case is not an attacker. A handler that panics, a router that panics
while it is built, a response that is too large, and a request that is not JSON
are all failures of the worker. They must not take the host down.

- The handler and its lazy constructor run inside `catch_unwind`.
- A panic becomes `STATUS_PANIC` (2), not an unwind across `extern "C"`.
- A valid handler that returns an unencodable response becomes
  `STATUS_BAD_RESPONSE` (3).
- The crate refuses to compile with `panic = "abort"`, because that profile
  cannot turn a worker panic into a status.
- A failed build keeps the previous generation serving.
- A refused load (missing symbol, wrong ABI, wrong protocol) keeps the previous
  generation serving.

## Failure model

| Failure | Caught at | What the client sees |
|---|---|---|
| Request body over 32 MiB | host, before the worker | `413 Payload Too Large` |
| Request bytes are not the envelope | worker decode | status 1, host answers `500` |
| Handler or constructor panics | `catch_unwind` | status 2, host answers `500` |
| Response over 32 MiB | worker encode | status 3, host answers `500` |
| Response status outside `100..=599` | worker encode | status 3, host answers `500` |
| Response has a null pointer with a length | host loader | `500`, buffer not dereferenced |
| Worker library is missing a symbol | loader | load refused, old generation serves |
| Worker exports another ABI magic | loader | load refused, old generation serves |
| Worker exports another wire version | loader | load refused, old generation serves |
| `cargo build` fails | host build loop | old generation serves, error in the overlay |
| Handler is not `Send + Sync` | compiler | the worker does not build |
| Worker built with `panic = "abort"` | compiler | the worker does not build |
| Worker segfaults or calls `abort` | nothing | **the host process dies** |
| Handler never returns | nothing | one blocking thread is held; the request hangs |

A malformed envelope is a `500` rather than a `400` on purpose: only the host
builds an envelope, so a decode failure means the host or the ABI is wrong, not
the client.

## Denial of service

- **Huge request:** capped at 32 MiB, then rejected before dispatch.
- **Huge response:** capped at 32 MiB at encode time; the worker still had to
  allocate it. There is no memory limit inside the worker.
- **Slow handler:** dispatch runs on the host's blocking pool. A generation
  that blocks forever holds one blocking thread per request. The pool is
  bounded, and the host has **no per-request timeout and no cancellation**.
  In development this is acceptable; do not expose the host to the network.
- **Many concurrent requests:** each one clones an `Arc<Generation>` and one
  task. The clone is cheap; the handler's own cost is the application's.
- **Rapid saves:** a rebuild loop can spend all the machine's CPU. The reload
  loop coalesces a burst into at most two builds, and a failed build does not
  retry by itself.

## The development endpoints

| Path | What it exposes | Control |
|---|---|---|
| `/__hotreload/state` | a generation counter | none; loopback default |
| `/__hotreload/status` | build timing and the last compiler error | none; error truncated to 16 KiB |
| `/__hotreload/events` | the same status as server-sent events | none; loopback default |
| `/__hotreload.js` | the refresh client | exact `sha256` in the CSP, no `unsafe-inline` |

The client and the overlay are written with `textContent`, so compiler output
is displayed as text and is not parsed as HTML. The injected script is one
fixed file; a page with a Content-Security-Policy gets one hash for exactly
that file and narrow `connect-src` paths for the stream and its fallback poll.
No wildcard and no whole origin is added.

`--bind 0.0.0.0` publishes all of this, plus the unauthenticated application,
to the network. The default is `127.0.0.1`. Keep it.

## What is not covered

- **No sandbox.** A worker runs in the host process with the host's privileges.
  `seccomp`, job objects, containers or a second process are the fix; this
  project does not use them.
- **No signature or allowlist.** A library is trusted because it is at a path
  the host was told to load.
- **No verification of the artifact contents.** A generation is identified by
  its load, not by a content hash. Identical bytes still count as a new
  generation.
- **No per-request timeout.** A hung handler hangs one request, and on Windows
  its generation cannot unload until the call returns.
- **No protection from a segfault, stack overflow or `abort`.** `catch_unwind`
  catches unwinding panics only. Containment needs a supervising process; the
  `iron dev` supervisor restarts a crashed child, but the C-ABI host and the
  generic CLI do not.
- **No fuzzing of `libloading` or of the OS loader.** The fuzz test targets the
  codec and the dispatch boundary, which are the code this project owns. The
  `fuzz/` targets run under nightly libFuzzer and are not part of the normal
  test gate.
- **No memory accounting per generation.** The swap benchmark samples resident
  memory; it is evidence, not an enforcement point.
- **No Windows ACL hardening of the staging directory.**
- **No continuous 30-day fuzz campaign.** The scaffold and the decoder tests
  exist, but the long-running campaign described in the 2027 brief is a release
  gate, not something a single CI job can claim.

## Operator checklist

1. Load only an artifact you built or reviewed.
2. Keep the dev host on loopback. Do not pass `--bind 0.0.0.0` on an untrusted
   network.
3. Run as a normal user, never as an administrator.
4. Keep `TMPDIR` (or `%TEMP%`) private to your account.
5. Treat a compiler error shown in the overlay as private source. It is served
   by the dev host without authentication.
6. Use a supervising process if a worker crash must not kill the host.

## How to check the claims

```sh
# Codec and dispatch: 20,000 mutated inputs, 2,000 corrupt dispatches.
cargo test -p hotreload-cabi --test protocol_fuzz -- --nocapture

# The published C header and a C worker through the real loader.
cargo test -p hotreload-cabi --test c_abi

# Refused loads keep the old generation.
cargo test -p hotreload-cabi --test load_generation

# Panics, bad bytes and buffer ownership at the guest boundary.
cargo test -p hotreload-cabi guest::
```

These are the checks this page relies on. If one is removed, the claim it
supports is unsupported.
