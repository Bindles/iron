# Iron in 2027: performance, lightness, stability and the framework-agnostic path

**Final research brief, 12 December 2026.** This is a proposal, not a release
promise. It records what changed in the ecosystem, what Iron already has, and
the order in which the next work is worth doing. Every number attributed to
another project is a report from that project or a third party, not a
controlled comparison on Iron's hardware. Checkboxes at the top mark what this
tree delivers; open boxes are future work and are not claims of completion.

The short answer:

- **Do not replace tokio, hyper or axum.** The stable performance frontier is
  still tokio + hyper 1.x + rustls with axum as the routing layer. The largest
  measured wins left for Iron are connection control, allocation removal and
  an allocator A/B, not a new runtime.
- **Hot reload is already Iron's strongest differentiator.** The host/worker
  C-ABI with generation draining is safer than the dylib-swapping tools and
  more portable than in-process patching. The next step is to make routes and
  policy reloadable data, keep the listener, and make asset and template
  reload a separate, near-instant tier.
- **Auth should become more standards-complete, not more framework-shaped.**
  Recovery and passkeys are the real gaps. OAuth 2.1 is still a draft; do not
  build an authorization server to chase it.
- **Framework-agnostic means a semantic core plus native adapters**, not one
  universal `Request`/`Response` middleware trait. The core returns typed
  decisions; each framework keeps its own extractor, guard or middleware.
- **Lightness and stability are mostly engineering discipline**: release
  profile, one allocator decision, connection limits, supply-chain gates,
  fuzzing, Miri, graceful shutdown and a performance budget in CI.

## Final status, 12 December 2026

This is the final status of the research pass in this tree. Every checked item
is implemented, tested in the workspace, and recorded in the linked documents;
the open items are the remaining 2027 work.

### Delivered and verified

- [x] A hyper-util accept loop with header-read timeout, bounded header buffer,
  connection cap, maximum connection age with jitter, graceful SIGINT/SIGTERM
  drain, and a 30-second connection drain deadline.
- [x] A typed `Principal`/`Decision`/`Challenge` semantic API in
  `iron-auth-core`, with `iron-auth-http` rendering challenges and native
  adapters keeping their own extractors.
- [x] `iron-auth-http`, the neutral status/header/cookie/security-header seam,
  with the Axum adapter and the full Actix, Poem and Rocket browser-route
  adapters using it.
- [x] API-token scopes and rotation with overlap, owner security notices, and
  session revocation on password reset and TOTP recovery-code use.
- [x] A 15-character default password floor and 160-bit recovery codes;
  sessions record their real sign-in methods for typed principals; Go reset and
  lockout paths fail closed and bound concurrent Argon2 work.
- [x] An `iron-auth-passkey` ceremony crate with server-side, expiring WebAuthn
  state, multiple credentials, a store trait, and last-factor/step-up guards.
- [x] Go 1.25, hashed 256-bit session ids, session rotation on reset, explicit
  `POST /auth/login` (a trailing-slash POST is not redirected), bounded Argon2
  work, and opt-in `http.CrossOriginProtection`.
- [x] A fixed-rate, separate-process load mode, a repeatable allocator and
  accept-loop harness, and a CI performance budget for routed GET, axum
  overhead, allocations, auth hot paths and load p50/p99/RSS.
- [x] A recovery path with single-use hashed links, an atomic token delete,
  session/API-token revocation, a security notice, no TOTP bypass, and an
  administrator request that sends a link but cannot choose the password.
- [x] cargo-deny, cargo-audit, cargo-auditable, a CycloneDX SBOM, a fuzz
  scaffold, split debuginfo and release stripping.
- [x] The routed allocation-count target: 20.00 allocations per prebuilt
  `GET /`, down from 26.02. The separate 5,500-byte target was 6,119 bytes
  after the header-capacity pass and closed on 2026-12-25 (see below).
- [x] The allocator decision, measured on Iron's load: system stays. System
  measured 99.0 µs p50 / 194.9 µs p99 at 7.9 MiB; mimalloc measured 97.6 / 191.4
  at 9.1 MiB; jemalloc could not link on the Windows host. The raw samples are
  in `benchmarks/results/2026-12-12-windows-allocator-pass.json`.

### Still open

- [x] Routed `GET /` at or below 2.5 µs. Measured 2.37 µs (2,372.7 ns) on
  2026-12-25 with `cargo bench -p iron-framework --bench request`, down from
  3.41 µs at `f3552407` (3.19 µs in the published baseline).
- [x] Iron overhead over bare axum at or below 1.5 µs. Measured 1.28 µs
  (1,280.2 ns: 2,372.7 ns routed minus 1,092.5 ns bare axum), down from
  2.30 µs at `f3552407` (2.04 µs published).
- [x] Load p50 at or below 80 µs. The fixed-rate run on 2026-12-25 measured
  48.7 µs p50 / 130.8 µs p99 at 20k/s logging off with the corrected precise
  client (bare axum 49.0 µs p50 / 94.6 µs p99). The earlier 97.8 µs p50 came
  from a sleep-scheduled client: on Windows `thread::sleep` overshot the
  400 µs per-connection interval by about 0.46 ms at the median, so workers
  woke late and sent overdue requests in bursts. The load bench now sleeps
  for long waits and spins for the final scheduling window (`fc355492`). No
  server request path changed in this pass.
- [x] Routed allocation bytes at or below 5,500. Measured 19.00 allocations
  and 4,837 bytes per prebuilt `GET /` with
  `cargo bench -p iron-framework --bench alloc`, down from 23.00 allocations
  and 11,969 bytes at `f3552407` (20.00 and 6,119 published). The count is
  within its 20 limit too.
- [ ] A jemalloc number on a host where it links. The Windows host is not that
  host; no jemalloc result is claimed.
- [ ] Passkey routes and pages in the main auth router, and passkeys in Go; the
  ceremony layer itself is in `iron-auth-passkey`.
- [x] The route-table-as-data refactor for iron hot reload (`33aabc40`,
  2026-12-25). `RouteTable` carries each route's handler indirection, route
  metadata and a prebuilt static map plus matchit matcher; a built axum router
  dispatches iron routes through a swappable table handle and
  `Application::swap_route_table` changes routes, handlers, 404s and 405s
  without rebuilding it. Thin-host route and action hot slices swap the new
  table into the previous generation. Public API, tests and behaviour
  (matching, HEAD, 405 Allow, decoded params, mounted routers, fallback, dev
  trace, metrics labels) are unchanged. Benches at `33aabc40`: routed GET /
  2,425.8 ns (axum 1,105.4 ns, overhead 1,320.4 ns), 19.00 allocations /
  4,869 bytes, all within the 2.5 µs, 1.5 µs, 20 and 5,500 targets; the perf
  budget gate passed.
- [x] Swap the route table on full-plugin generation changes and in the
  generic `hotreload-axum` worker (`591f998b`, 2026-12-25). The thin dev host
  now swaps every generation's route table into the current application,
  including full-plugin activations, so the built axum router and host state
  survive. `hotreload-axum` adds `routes::RouteTable`, `routes::RouteTableHandle`
  and `routes::swappable`, plus `guest::route_handlers` and
  `guest::swap_route_table`: one stable router serves the live table, a swap
  drops the old table and serves the new routes. Tests prove the old table
  drops and the new routes serve in iron, thin-host and `hotreload-axum`.
  Benches at `591f998b`: iron `route table swap` 1,302.1 ns/op vs `router
  rebuild` 7,217.6 ns/op; `hotreload-axum` swap 118.3 ns/op vs router rebuild
  25,521.0 ns/op. Raw files:
  `benchmarks/results/2026-12-25-windows-route-table-swap.txt` and
  `benchmarks/results/2026-12-25-windows-hotreload-route-table.txt`.
- [x] Routes as data without compiling `routes.rs` per edit (`3073d93d`,
  2026-12-26). `crates/iron/src/route_data.rs` parses a text source
  (`routes.iron`: `root`, verb routes, `resources`, `redirect`);
  `Router::register_controller` registers handlers without routes,
  `Router::route_table_from_data` builds a fallible table and
  `Application::apply_routes_data` swaps it into the live router. `iron dev`
  loads a `routes.iron` edit into the thin host with no compile, link or
  plugin generation; a bad file keeps the old table serving. The reference
  app loads its root route from `routes.iron`. Reload benchmark at
  `3073d93d`: total 5.5 ms median (detect 2.0, load/swap 0.5, request 3.0)
  against 313.9 ms for the full-plugin fallback; `cargo bench` route data
  apply 16,878.5 ns/op. Raw files:
  `benchmarks/results/2026-12-26-windows-routes-data.txt` and
  `benchmarks/results/2026-12-26-windows-routes-data-reload.json`.
- [x] Template/CSS update target under 50 ms (`4b8ff859`, 2026-12-26). The
  save-burst settle window is cut from 100 ms (five 20 ms quiet rescans) to
  20 ms (two 10 ms rescans), and view notices are scoped from `routes.iron`
  data routes so data-route apps keep route-scoped markup patches.
  `benchmarks/reload/assets.mjs` measures the template and stylesheet lanes
  the same way as the route data benchmark (atomic save, watcher line, first
  GET with the new bytes; no `Restarting:`, `Built in` or `Ready in` line).
  Clean seven-trial run at `4b8ff859` on Windows: template median **30 ms**
  (detect 26, request 5), style median **42 ms** (detect 38, request 3),
  combined median **36 ms** (range 30-44), all under the 50 ms target; every
  trial took the in-place lane (`change=markup`, paths `["/"]`;
  `change=style`, mode `styles`). Raw file:
  `benchmarks/results/2026-12-26-windows-template-css-reload.json`.
- [x] Session check and API-token auth latency targets (`444f324a`,
  2026-12-26). `session_envelope` scans the canonical compact `auth.v2` JSON
  directly, with a borrowed serde path and the existing general parser for
  every other shape, so the error rules and fail-closed validation are
  unchanged; `current_user` reads only the acting scope's login fields through
  `read_login` instead of building the whole envelope. Auth bench, seven runs
  on Windows at `444f324a` (2,000 samples each): `current_user` p50 median
  **1.20 µs** (1.1-1.3 in six runs, one noisy 2.4 run) and API-token auth p50
  median **1.80 µs** (1.7-2.0 every run), against the recorded 1.7-2.3 µs and
  2.1-3.4 µs before; both targets met. Password sign-in is unchanged
  (Argon2id; 20-22 ms on this host). Raw file:
  `benchmarks/results/2026-12-26-windows-auth-hot-path.txt`. The perf-budget
  gate (`node scripts/perf-budget.mjs --skip-load`) passed: routed GET 2,356.3
  ns, overhead 1,265.8 ns, 19.00 allocations / 4,869 bytes, `current_user`
  1.1 µs and API-token auth 1.7 µs
  (`benchmarks/results/2026-12-26-windows-auth-perf-budget.json`).
- [x] A full browser-route adapter for Actix (`7cf1821c`, 2026-12-25).
  `iron-auth-actix` exports `scope(auth)` with every core auth route, a
  `CurrentUser` extractor, a `current_user` helper and a `Send + Sync`
  `actix-session` bridge; the native bearer/Principal seam stays. Statuses,
  redirects, HTML, JSON, cookies, CSRF, security headers, `HEAD` and the 64 KiB
  cap match the Axum path in parity tests; `examples/auth-actix` is runnable.
  Benches at `7cf1821c`: routed `GET /` 2,428.3 ns (axum 1,092.7 ns, overhead
  1,335.6 ns), 19.00 allocations / 4,869 bytes, within the 2.5 µs, 1.5 µs, 20
  and 5,500 targets; the perf budget gate passed.
- [x] A full browser-route adapter for Poem (`40b71f79`, 2026-12-25).
  `iron-auth-poem` exports `route(auth)` with every core auth route below
  `AuthConfig::path_prefix`, a `poem::session::ServerSession` bridge, a
  `CurrentUser` extractor, a `current_user` helper and a native bearer/Principal
  seam (`Authenticated`, `AuthFailure`). Host routes are added directly to the
  returned `Route`; statuses, redirects, HTML, JSON, cookies, CSRF, security
  headers, `HEAD` and the 64 KiB cap match the Axum path in parity tests;
  `examples/auth-poem` is runnable. Benches at `40b71f79`: routed `GET /`
  2,506.8 ns (axum 1,100.1 ns, overhead 1,406.7 ns), 19.00 allocations / 4,869
  bytes; the perf budget gate passed (routed is 0.3% over the 2.5 µs Research
  target on this run, the other targets hold).
- [x] A full browser-route adapter for Rocket (`f3447184`, 2026-12-25).
  `iron-auth-rocket` exports `routes(auth)` (alias `route(auth)`) with every
  core auth route below `AuthConfig::path_prefix`, a `Fairing` and
  `SessionStore` bridge (`MemorySessionStore`, managed `RocketSessions`) keyed
  by a Rocket private cookie, a `CurrentUser` request guard, a `current_user`
  helper and a native bearer/Principal seam (`Authenticated`, `AuthFailure`).
  Host routes mount at `/` with `rocket::routes![...]`; statuses, redirects,
  HTML, JSON, cookies, CSRF, security headers, `HEAD` and the 64 KiB cap match
  the Axum path in parity tests; `examples/auth-rocket` is runnable. Benches at
  `f3447184` on a host that ran 2.7-2.9x slower than the Poem pass: routed
  `GET /` 5,891.9-7,853.2 ns (bare axum 2,926.1-3,146.5 ns, overhead
  2,965.8-4,706.7 ns), 19.00 allocations / 4,869 bytes. Allocations and bytes
  pass; the perf-budget routed ceiling (5,000 ns) failed on all three runs and
  the overhead ceiling (3,500 ns) on one.
- [x] SQLx stores for SQLite, PostgreSQL and MySQL (`f4fc0724`, 2026-12-25).
  `iron-auth-sqlx` implements `AuthStore` over SQLx 0.9.1 with per-backend SQL
  and `sqlx::migrate!` migrators over `migrations/<backend>/0001_auth.sql` and
  `0002_totp_step.sql`, matching `iron_auth_core::SCHEMA`. SQLite runs the full
  store contract plus rollback-trigger tests; schema parity checks all three
  SQL sets and the live SQLite catalogue; PostgreSQL and MySQL contract tests
  skip locally without URLs and run in the `auth-sqlx` CI job with PostgreSQL
  16 and MySQL 8.0 services. The workspace keeps `rusqlite` 0.44 /
  `libsqlite3-sys` 0.41 with a local `sqlx-sqlite` patch that widens only its
  dependency range; the crate needs Rust 1.94. The perf re-run at `24adda72`
  on a busy host failed the routed and overhead ceilings again (routed
  6,609.7-7,914.5 ns, overhead 3,541.1-4,265 ns; bare axum 3,025.5-3,649.5 ns
  against the 1,092.5 ns baseline); `iron-framework` and the ceilings are
  unchanged.
- [x] Binary size at least 25% below the `77481805` baseline (2026-12-26).
  `cargo build --release -p iron-cli --locked` on Windows: 10,420,736 bytes
  (sha256 `06d9b0b0…`, target/release/iron.exe before) to 6,849,536 bytes
  (sha256 `28a60d6c…`, after), a 3,571,200-byte cut (34.3%); target
  ≤7,815,552 bytes met. `iron-cli` now depends on `iron-framework` with
  `default-features = false`, so rusqlite/libsqlite3-sys, mysql_async,
  tokio-postgres, deadpool-postgres, argon2 and iron-auth-core are gone from
  its normal dependency tree (tests keep default features through a
  dev-dependency). Release keeps `opt-level = 3` for the framework, runtime
  and crypto crates and adds per-package `opt-level = "s"` for `iron-cli`
  (with `strip = "symbols"`) and cold CLI tooling crates (`iron-up`,
  `iron-conformance`, `iron-trace`, `syn`, `proc-macro2`, `regex`,
  `regex-automata`, `regex-syntax`). `scripts/perf-budget.mjs` now gates the
  CLI binary at 7,815,552 bytes and records its SHA-256. Raw file:
  `benchmarks/results/2026-12-26-windows-binary-size.txt`.
- [ ] A 30-day continuous fuzz campaign and a clean long-running Miri/Kani
  record.
- [ ] PGO/BOLT, static musl release artifacts and WASI policy components.

---

## 1. Iron's starting point

These are the current published numbers from this repository. They come from
an in-process bench and one Windows reference host, so they describe Iron
against itself and against bare axum on the same runtime, not against Actix or
a database-backed service.

| Path | Current evidence | Notes |
|---|---:|---|
| Routed `GET /`, prebuilt router | 2.37 µs | Measured 2026-12-25 (2,372.7 ns); 3.41 µs at `f3552407`; 3.19 µs before that |
| Same route, existing session | 2.91 µs | Measured 2026-12-25 (2,907.4 ns); 3.69 µs at `f3552407` |
| Bare axum route, same runtime | 1.09 µs | 1,092.5 ns; the iron/axum gap is 1.28 µs, down from 2.30 µs at `f3552407` (2.04 µs published) |
| Load phase, logging off | 48.7 µs p50, 130.8 µs p99 at 20k/s | 40,000 requests on 2026-12-25 with the precise fixed-rate client (bare axum 49.0 µs p50; 97.8 µs with the earlier sleep-scheduled client); client and server shared one host; 80 µs target met |
| Working set after load | 8.0 MiB | Fixed-rate run; one run, not a capacity guarantee |
| Routed request allocations | 19.00 allocations, 4,837 bytes | Measured 2026-12-25; 23.00 allocations and 11,969 bytes at `f3552407`; 20.00 and 6,119 published |
| `current_user` | 0.61 µs p50 | Seven-round interleaved median; 0.73 before the 13 Dec request-path change |
| API-token auth | 1.35 µs p50 | Seven-round interleaved median; 1.53 before |
| Password sign-in | 17 ms | Argon2id is deliberate; do not "optimise" this |
| Hot-reload watch scan | 7.7x small trees, 18.5x large trees (recent-window A/B) | Scan throughput, not patch latency |
| Default gate | 2,557 tests and doc examples | 43 ignored; refreshed by the final workspace gate on 12 December 2026 |

The default gate re-ran on 13 December 2026 with 2,768 passed and 45 ignored.

The hot-reload architecture is a host process that keeps the listener, Tokio
runtime and sockets, and a worker `cdylib` loaded as a generation. The boundary
is four C symbols and a versioned JSON envelope. In-flight requests finish on
the old generation; a failed build keeps the previous generation serving. That
is a better foundation than either `hot-lib-reloader` (Rust ABI, layout risk)
or Subsecond (in-process patching, debug-only, layout risk).

The auth core is already extracted as `iron-auth-core`, with `iron-auth-axum`,
`iron-auth-actix`, `iron-auth-poem` and `iron-auth-rocket` as native HTTP
adapters. That split is the right direction for the broader ecosystem, but it
is not yet a complete portability story: the core still depends on tokio's
`rt`/`sync` features. The Axum HTML adapter and the full Actix, Poem and Rocket
browser-route adapters exist.

---

## 2. What changed in the ecosystem

### 2.1 Framework performance: the stable frontier did not move

TechEmpower Round 23, published 17 March 2025, is the last round. The
FrameworkBenchmarks repository was archived on 24 March 2026. Any "2026
TechEmpower result" is a re-report of Round 22 or 23, not new data
([Round 23](https://www.techempower.com/blog/2025/03/17/framework-benchmarks-round-23/),
[archive issue](https://github.com/TechEmpower/FrameworkBenchmarks/issues/9589)).

The continuous Web Frameworks Benchmark still puts hyper ahead of axum by
roughly 13% on plaintext — about 217k versus 188k requests/s in the current
index ([index](https://web-frameworks-benchmark.netlify.app/result?l=rust)).
That is the cost of tower, routing and extractors, not a reason to remove them.
An independent small-box test found axum's tail much worse than Actix's at high
connection counts (p99 156 ms versus 19 ms in one run), which is a connection
and scheduling problem, not a handler problem
([report](https://www.zubairiz.com/blog/axum-vs-actix-vs-rocket-on-one-cpu)).
Database-bound tests put axum and Actix within a few percent, which is the
more realistic production case
([July 2026 benchmark](https://npgsqlrest.github.io/blog/benchmarks-2026-07/axum.html)).

What this means for Iron:

1. **Do not chase raw requests/s.** Iron's 2.2 µs overhead over bare axum is
   visible in a microbenchmark and small next to a database round trip. Reduce
   it where it is allocation-driven, then measure a real application.
2. **Tail latency is the credible target.** Connection limits, header-read
   timeouts, bounded buffers, keep-alive policy and concurrency limits matter
   more than another 5% of routing throughput.
3. **A same-host, fixed-rate harness is mandatory.** `axum::serve` and
   loopback load generators produce misleading tails. The benchmark should use
   a separate client process, a fixed request rate, and report p50/p99/RSS.

Runtime and transport choices:

- **tokio + hyper 1.x is the stable choice.** axum explicitly does not target
  runtime or transport independence
  ([axum docs](https://docs.rs/axum/latest/axum/)). Hyper 1.x has a runtime
  abstraction, but Iron's router and middleware are tower/tokio-shaped.
- **Thread-per-core and io_uring are not drop-in.** monoio, glommio and compio
  require Linux, `!Send` tasks and a different sharing model. Their wins come
  mostly from sharding and `SO_REUSEPORT`, not io_uring itself
  ([thread-per-core study](http://www.include.gr/writing/rust-thread-per-core-async.html)).
  Default container seccomp profiles commonly block `io_uring_setup`, and
  Google disabled io_uring in ChromeOS and Android because of its exploit
  history ([Google Security](https://security.googleblog.com/2023/06/learnings-from-kctf-vrps-42-linux.html)).
  A framework that wants to run in ordinary containers cannot make this the
  default.
- **HTTP/3 remains an edge concern.** hyper's `h3` is still described as
  experimental and its API may change
  ([h3](https://github.com/hyperium/h3)). Salvo has first-party HTTP/3, but
  Iron should terminate HTTP/3 at a proxy or CDN and keep h1/h2 in-process.
- **TLS: rustls + aws-lc-rs.** The `ring` provider is deprecated as a rustls
  provider because it has no post-quantum support
  ([Rust Foundation, 4 December 2026](https://rustfoundation.org/media/rust-post-quantum-cryptography-and-you)).
  Iron's optional OAuth client already uses rustls; a server TLS feature should
  use aws-lc-rs, not ring.

### 2.2 The measured wins that are actually left

The evidence is consistent across independent reports:

**Allocator.** A real tokio service cut p50 from 20 ms to 9 ms and p99 from
49 ms to 28 ms by switching glibc malloc to jemalloc
([dial9, 3 December 2026](https://dial9-rs.github.io/blog/allocator-contention-in-a-tokio-service/)).
Another service measured 7,189 to 11,862 req/s and 217.7 to 137.5 µs with
jemalloc; mimalloc landed in between
([a2a-rust](https://a2a-rust.com/deployment/production/performance.html)).
The effect is workload-dependent: one benchmark found glibc best for
single-thread churn while mimalloc won cross-thread frees
([allocator comparison](https://mucahitkurtlar.com/posts/rust-memory-allocators)).
Iron's working set is already small; the case for an allocator must be proven
on Iron's load, not assumed from another service.

**Connection tuning.** `axum::serve` in 0.8 configures no header-read timeout,
which is a slow-loris gap; 0.9 adds one, but is not released
([timeouts](https://www.irurueta.com/backend/axum/request-limits-and-timeouts.html)).
Iron should own its accept loop with `hyper-util`'s `auto::Builder` and set:
`http1().nodelay(true)`, a header-read timeout, bounded `max_buf_size`,
keep-alive policy, per-connection concurrency, and a maximum connection age
with jitter. These are stability features as much as performance features.

**Release profile.** Iron already uses thin LTO and one codegen unit. The
remaining build-level levers are `strip`, split debuginfo, and a measured
choice between `opt-level = 3` and `s`/`z` for the application binary.
`codegen-units = 1` is the dominant size lever; fat LTO can even increase size
([mold size thread](https://github.com/rui314/mold/issues/1706)).
PGO/BOLT are optional: PGO is typically 5–15% on dispatch-heavy code but can
regress, BOLT is usually 2–5% and version-coupled
([PGO study](https://blogs.lamplitlabs.com/posts/rust-pgo-vs-go-pgo-profile-guided-optimization-measured),
[cargo-pgo](https://github.com/Kobzol/cargo-pgo)). Do not put PGO in the
critical path until a profile trained on realistic traffic beats the
non-PGO binary in CI.

**What not to do:** do not add `target-cpu=native` to release artifacts. It
has caused double-digit regressions on specific rustc nightlies
([rust#139370](https://github.com/rust-lang/rust/issues/139370)) and makes
binaries non-portable. Use a conservative `x86-64-v3` target only if the
deployment fleet is known.

### 2.3 Hot reload: Iron is ahead on safety, behind on granularity

The four families, with December 2026 maturity:

| Approach | Latency | Safety | State | Fit for Iron |
|---|---|---|---|---|
| Host/worker C-ABI generation (Iron) | Build-bound, process stays up | Strong: no Rust ABI, versioned envelope, old generation drains | In-flight requests finish; worker state re-created | **Keep as the production mechanism** |
| Dylib swap (`hot-lib-reloader`) | ~0.3–1 s plus build | Weak: same compiler, layout/signature changes are UB | Serialize across swap or lose it | Development only |
| In-process jump table (Subsecond) | ~0.1–0.9 s | Medium: no memory writes, but layout/TLS/global limits; dev-only | Signals/RSX survive; layout changes lose state | Useful idea, not a production ABI |
| Process restart (`watchexec`, `bacon`) | 1–5 s | Strong | Lost unless externalized | Universal fallback |

Subsecond became the default for `dx serve` in May 2026, with tens of
milliseconds for RSX template patches and hundreds of milliseconds for Rust
logic changes ([Dioxus 0.7](https://dioxuslabs.com/blog/release-070),
[PR #5506](https://github.com/DioxusLabs/dioxus/pull/5506)). It is impressive
engineering, but its own documentation lists unsupported struct-layout
changes, ignored workspace crates, reset thread-locals, new globals whose
destructors never run, and a devtools WebSocket that is not authenticated
([subsecond docs](https://docs.rs/subsecond/latest/subsecond)). It is a
development tool, not a stable plugin ABI.

Rust's build system is improving, but not enough to make rebuilds disappear:

- Parallel rustc frontend is on by default on nightly as of November 2026.
- Relink-Don't-Rebuild, which could give 5–10x on body-only edits, has an
  implementation but was blocked on funding in November 2026
  ([goal](https://goals.rust-lang.org/2026/relink-dont-rebuild.html)).
- Cranelift is 10–15% faster than LLVM for single-crate incremental builds in
  some measurements ([cg_clif goal](https://goals.rust-lang.org/2026/improve-cg_clif-performance.html)).
- MiniJinja now has per-template auto-reload built in, replacing the separate
  `minijinja-autoreload` crate
  ([changelog](https://github.com/mitsuhiko/minijinja/blob/main/CHANGELOG.md)).
- CSS hot-swap and SSE reload are solved; Vite's HMR event vocabulary is the
  best shape to copy because it gives tools hooks for update, error and full
  reload ([Vite HMR](https://vite.dev/guide/api-hmr.html)).

Iron's advantage is that the listener and runtime never restart, so a reload
does not drop connections. Its limitation is granularity: the whole worker is
rebuilt and swapped. The next step is to split the reload into tiers.

### 2.4 Auth: standards are settled; recovery is the weak link

The normative documents to build against are now stable:

- **OWASP ASVS 5.0.0**, published 30 May 2025. Authentication is V6, sessions
  V7. It requires breached-password checks, no knowledge-based recovery,
  reset that does not bypass MFA, single-use OTPs, revocable factors, and
  session tokens that are dynamically generated rather than static API secrets
  ([ASVS](https://asvs.owasp.org/), [V6](https://asvs.dev/v5.0.0/V6-Authentication)).
- **NIST SP 800-63B-4**, July 2025. Passwords are 15 characters minimum when
  single-factor (8 with MFA), 64+ allowed, no composition rules, no periodic
  rotation. Sessions need idle and absolute timeouts; session secrets should
  not be in local storage. Recovery codes must contain at least 64 bits from
  an approved random generator ([NIST](https://csrc.nist.gov/pubs/sp/800/63/B/4/final)).
- **OAuth 2.1 is still a draft** (`draft-ietf-oauth-v2-1-17`, 31 October 2026).
  The citable normative baseline is **RFC 9700 (BCP 240)**, January 2025:
  PKCE S256, no implicit or ROPC, exact redirect matching, no bearer tokens in
  query strings ([RFC 9700](https://www.rfc-editor.org/rfc/rfc9700)).
- **DPoP is RFC 9449** (September 2023): proof-of-possession for tokens,
  `cnf.jkt` binding, and bound tokens must not be accepted as bearer tokens
  ([RFC 9449](https://www.rfc-editor.org/rfc/rfc9449)).
- **SD-JWT is RFC 9901** (November 2025), but **SD-JWT VC is still a draft**
  at `-28` (30 November 2026). Do not build a product on the VC profile yet
  ([SD-JWT VC](https://datatracker.ietf.org/doc/draft-ietf-oauth-sd-jwt-vc/)).

Passkeys are now mainstream but not sufficient:

- FIDO's October 2026 index reports 36% of successful sign-ins using a
  passkey, up from 26% in 2025, with 42% of eligible accounts enrolled
  ([FIDO Passkey Index](https://fidoalliance.org/wp-content/uploads/2026/10/Passkey-Index-October-2026.pdf)).
- OWASP's passkey guidance is explicit that passkeys do not prevent an
  insecure recovery process from bypassing passkey authentication, and a
  compromised session can add an attacker passkey
  ([cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Passkey_Security_Cheat_Sheet.html)).
- USENIX Security 2026 found users could not reliably find or remove
  adversarial passkeys ([paper](https://www.usenix.org/system/files/usenixsecurity26-daffalla.pdf)).

So the priority is not "add a passkey button". It is:

1. **Rebuild recovery first.** Single-use codes, atomic consume-or-fail,
   revoke all sessions on use, notify the account owner, no knowledge-based
   questions, no MFA bypass, admin reset cannot choose the password. If a
   recovery code is stored as a plain SHA-256 digest, give it at least 112
   bits of entropy; 64 bits is NIST's floor and ASVS 6.5.2 then requires a
   salted password KDF.
2. **Add passkeys with step-up for credential changes.** Use `webauthn-rs`
   0.6.x, require user verification, store `PasskeyRegistration` server-side,
   allow multiple credentials, list/rename/delete, refuse to delete the last
   factor, and require fresh re-authentication to add or remove a credential.
   Attestation only with a real trust policy and an AAL3 requirement.
3. **Keep API tokens separate from sessions.** Prefix, hash at rest, scope,
   expiry, last-used metadata, rotation with overlap. Do not make JWT the
   default. If JWT is offered, follow RFC 9068 (`typ: at+jwt`, `iss`, `aud`,
   `exp`) and reject `none`.
4. **Harden the password path without weakening it.** Argon2id at OWASP's
   minimum or higher, PHC-string storage with rehash-on-login, a 64+ character
   ceiling, no truncation or case folding, breached-password checking with a
   documented fail-open policy, and no forced rotation. Sign-in staying at
   35–41 ms is a feature.
5. **Do not build an OAuth authorization server yet.** Google one-click is a
   client integration. OAuth 2.1 is a draft, and a conformant AS is a product
   of its own. If Iron later needs one, implement RFC 9700 first, then DPoP.

### 2.5 Go: keep `net/http`, gain the runtime wins for free

Go 1.27 shipped on 19 August 2026; Go 1.27.5, with security fixes in
`net/http` and `encoding/json`, shipped on 8 December 2026
([release history](https://go.dev/doc/devel/release)).

The runtime changes that matter for an auth library:

- **Green Tea GC** is on by default since Go 1.26, with 10–40% less GC CPU in
  GC-heavy programs ([Green Tea](https://go.dev/blog/greenteagc)).
- **Swiss-table maps** arrived in Go 1.24 and cut runtime CPU overhead by 2–3%
  ([Go 1.24](https://go.dev/doc/go1.24)).
- **Allocation improvements** in 1.25–1.27 stack-allocate more slice backing
  stores, optimize `append` sites, and add size-specialized allocation for
  small objects ([allocation blog](https://go.dev/blog/allocation-optimizations),
  [Go 1.27](https://go.dev/doc/go1.27)).
- **`http.CrossOriginProtection`** (Go 1.25) gives a fetch-metadata CSRF
  defense with no per-request token allocation
  ([Go 1.25](https://go.dev/doc/go1.25)).
- **Trailing-slash redirects changed from 301 to 307 in Go 1.26.** Register
  explicit `POST /login` patterns; do not let a login POST become a redirect.
- **`net/http` is the stable API.** Echo moved to v5, Fiber to v3; routers
  differ by only a few percent on real workloads, and fasthttp/Fiber's lead on
  a trivial localhost route does not survive a database
  ([router comparison](https://www.glukhov.org/app-architecture/api-architecture/go-web-frameworks-stdlib-chi-gin-echo-fiber)).
  A library that exports `http.Handler` and `http.HandlerFunc` works with
  stdlib, chi, Echo and Fiber's adaptor. That is the Go version of
  framework-agnostic.

For the canonical Go module, the practical order is: keep `net/http`-only
signatures, set `go 1.25` as the minimum, use `pgx` + `sqlc` for the reference
store, bound Argon2 concurrency with a semaphore sized to `GOMAXPROCS`, store
session tokens as SHA-256 digests of 256-bit random values, and target at most
one allocation per authenticated request. The local `go/` tree is the legacy
v0.1 core; the canonical `github.com/Bindles/ironauth` is the product. Do not
pretend they are the same scope.

### 2.6 Framework-agnostic architecture: semantic core, native adapters

The tempting design is one universal `Request`/`Response`/`Middleware` trait
that every framework converts into. It fails for concrete reasons:

- axum's middleware is tower; tower has `&mut self` and `poll_ready`, while
  Actix's `Transform`/`Service` has an async constructor and `&self`.
- Rocket fairings cannot terminate a request; authentication belongs in a
  request guard.
- Warp uses filters, Poem uses `Endpoint`/`Middleware`, and each has a
  different body type and rejection model.
- A universal body type erases streaming and forces boxing at the edge.

The design that preserves both reuse and framework fidelity is three planes:

```text
auth-core          pure policy: principals, credentials, decisions, ports
   ↑
auth-http          http::request::Parts + cookies + headers + challenges
   ↑
auth-axum  auth-actix  auth-rocket  auth-warp  auth-poem
   ↑
auth-sqlx  auth-seaorm  auth-diesel  auth-redis
```

Dependencies point inward only. The core must not depend on axum, tokio,
sqlx or tower. The HTTP plane operates on `http::request::Parts` and
`HeaderMap`, not on a body, so it never becomes generic over
`hyper::body::Incoming`, `axum::body::Body` or `actix_web::web::Bytes`.
Each adapter does four things: extract credentials, call the core, insert a
typed `Principal` into request extensions, and render a `Challenge` in the
framework's native rejection style.

The core API should be richer than HTTP, not poorer:

```rust
pub enum Decision {
    Allow(Principal),
    Deny(Challenge),
    StepUp(Challenge),
}
```

`Principal` carries subject, tenant, authentication methods, authentication
time, expiry, scopes and assurance level. Effect ports are narrow traits:
`Authenticator`, `Authorizer`, `SessionStore`, `TokenStore`, `Clock`,
`AuditSink`. A high-level `AuthLayer`/`Auth` facade covers the common case;
the traits cover custom flows. Error taxonomy is protocol-aware
(`Missing`, `Malformed`, `Expired`, `Invalid`, `InsufficientScope`,
`StepUpRequired`, `BackendUnavailable`), but the core does not know HTTP
status codes.

For hot reload, the same principle applies: reload **policy and data** by
default, and reload **code** through the C-ABI worker boundary. Do not turn
native dylibs into a production plugin ABI. If third-party or untrusted policy
must be hot-swappable, WASI 0.3's `wasi:http/middleware` component is now a
credible sandboxed ABI (WASI 0.3 released 11 June 2026; Wasmtime 46 runs it by
default) ([WASI 0.3](https://bytecodealliance.org/articles/WASI-0.3),
[Wasmtime](https://docs.wasmtime.dev/api/wasmtime/component/struct.InstancePre.html)).
It is a strategic option, not a 1.0 dependency: the tooling and host-call
overhead are real, and native database access must be provided by the host.

### 2.7 Lightness and stability: the unglamorous list

The highest-return actions from the deployment research are not novel:

1. **Release profile.** Keep thin LTO and one codegen unit; add
   `strip = "symbols"` with split debuginfo, and measure `panic = "abort"` for
   application binaries (not for the framework's library crates). Verify
   `opt-level = 3` versus `s`/`z` on the demo and admin binaries.
2. **Static builds.** Musl static builds are portable single binaries, and
   Rust 1.93 moved musl targets to musl 1.2.5, which fixes the static DNS
   resolver's historical fragility ([musl 1.2.5](https://blog.rust-lang.org/2025/12/05/Updating-musl-1.2.5)).
   `build-std` is still nightly-only; do not make it a release requirement.
3. **Supply chain.** Add `cargo-deny check` (licenses, bans, advisories,
   sources), `cargo-audit`, `cargo auditable` so the shipped binary carries
   its dependency graph, a CycloneDX SBOM, and release-artifact signing.
   Rust 1.100 stabilised Cargo's minimum publish age; a three-day cooldown
   blocks fast-moving malicious publishes
   ([Rust 1.100](https://blog.rust-lang.org/releases/1.100.0/)).
4. **Graceful shutdown.** SIGINT and SIGTERM → stop accepting → drain with a
   deadline → join background tasks → shut down the OpenTelemetry provider
   last. Otherwise deploys produce 5xxs and drop spans.
5. **Fuzzing and verification.** Fuzz the request/header/cookie parsers, the
   auth token and recovery-code parsers, and the hot-reload JSON envelope with
   `cargo-fuzz` + `arbitrary`. Run Miri on `unsafe` and codec code, loom on
   hand-written synchronization, and Kani on small pure kernels such as range
   and expiry math. Miri cannot test networking and Kani cannot test
   concurrency; use each where it is sound.
6. **Observability, carefully.** OpenTelemetry Rust traces are still Beta;
   keep tracing behind a feature and do not make it a hard dependency of the
   request path.

---

## 3. The plan

### Phase 0 — Measure, bound, and stop regressions (0–4 weeks)

The goal is not a speedup yet. It is a trustworthy baseline and a gate that
stops the next change from making things worse.

- Add a benchmark harness that runs a separate client process at a fixed RPS
  against a release server, with p50/p99/RSS and allocation counts. Run it on
  Linux and Windows; record the host.
- Add a CI budget for: in-process routed GET, `current_user`, API-token auth,
  routed allocations/bytes, binary size, cold start, and hot-reload swap time.
  Fail on a >5% regression with a documented override.
- Add a minimal app and a DB-backed app to the matrix. A framework
  microbenchmark alone can hide query and rendering costs.
- Replace `axum::serve` in the demo and docs with a `hyper-util` accept loop
  that sets header-read timeout, `max_buf_size`, keep-alive, concurrency and
  body limits. Add `MaxConnectionAge` with jitter.
- A/B jemalloc and mimalloc on the load test. Pick one only if it wins on
  Iron's workload; document the result either way. On Windows, system stayed
  the choice: mimalloc's latency edge was within noise and its RSS was higher;
  jemalloc was unavailable. See [`benchmarks/README.md`](benchmarks/README.md).
- Add `cargo-deny`, `cargo-audit`, `cargo auditable`, SBOM generation and a
  release profile with split debuginfo. Add fuzz targets for the parsers.

**Exit criteria:** a repeatable baseline, a CI performance gate, explicit
connection limits, an allocator decision, and no known high-severity
dependency advisory.

### Phase 1 — Auth depth and the portable seam (1–3 months)

- Rebuild recovery: single-use codes, atomic consume, session revocation,
  notification, no MFA bypass, admin reset rules.
- Add passkeys with `webauthn-rs` 0.6.x: server-side registration state,
  multiple credentials, user verification, credential management UI,
  step-up re-auth for add/remove, last-factor guard.
- Add API-token scopes, expiry and rotation with overlap; keep the sampled
  `last_used_at` write.
- Extract `iron-auth-http` from the axum adapter. The core returns decisions;
  the HTTP crate owns cookies, headers and challenge rendering. Add an adapter
  conformance suite that runs the same vectors against axum and one second
  framework (Actix is the best test of the seam; Rocket is the best test of
  native guards).
- Add a second adapter only when a real user asks for it, not to collect
  frameworks.
- Bring the canonical Go module to the same P0 auth checklist: recovery,
  session rotation, token hashing, Argon2 concurrency bound, `net/http`-only
  signatures. Keep the local `go/` tree as legacy v0.1.

**Exit criteria:** an ASVS 5.0 L2 checklist with evidence, passkey end-to-end
tests including recovery, and the same auth vectors passing through two
framework adapters.

### Phase 2 — Reload granularity and route-table reload (3–6 months)

- Make the route table data, not a `main`-time monomorphized graph. Each route
  points to a reloadable handler indirection. A worker swap then rebuilds the
  table and swaps it atomically; adding a route does not require a new host
  binary.
- Add a `#[reloadable]` boundary around controller entry points. Request
  locals are lost by design; pools, sessions, caches, jobs and audit state
  live outside the boundary behind a versioned `AppState` and a "state epoch".
- Add the asset tier: templates and CSS served from disk in dev and embedded
  in release, with per-template mtime/size checks and a `beforeUpdate` /
  `afterUpdate` / `beforeFullReload` / `error` event vocabulary over SSE.
- Keep the existing generation drain and failed-build fallback. Add a health
  check and a reload counter. Add a checksum/signature check for any remote
  reload path; default to loopback only and `cfg!(debug_assertions)`.
- Benchmark against Subsecond and `hot-lib-reloader` on the same machine and
  publish the table, including failures. Target: handler patch p50 under
  300 ms, template/CSS update under 50 ms, zero dropped in-flight requests,
  and no memory growth over 1,000 reloads.
- Do not add in-process Subsecond-style patching to the production path. If
  it is added, make it a dev-only experiment behind a feature and a typed
  layout manifest that refuses unsafe patches.

**Exit criteria:** route addition and handler edits reload without a host
restart; template and CSS edits never rebuild; a failed build keeps the
previous generation; in-flight requests complete; 1,000 reloads leak nothing.

### Phase 3 — 1.0 hardening and the ecosystem seam (6–12 months)

- Run the fuzz targets continuously for at least 30 days; fix every finding.
- Run Miri, loom and Kani in the jobs where they are sound; publish the
  coverage and the limits.
- Freeze the public API and the adapter conformance suite. Publish an MSRV
  policy and a migration guide for every break.
- Publish reproducible builds, SBOMs and signed artifacts. Add a security
  policy and a disclosure process.
- Revisit PGO and `SO_REUSEPORT` multi-process only after the connection work
  and the allocation work have settled. Measure both; keep a non-PGO fallback.
- Evaluate a WASI 0.3 policy component as an opt-in plugin, not as the core.
  The use case is untrusted or multi-language policy; if there is no such use
  case, do not ship it.
- Publish the benchmark methodology and the raw data. A framework that claims
  performance without a reproducible harness is asking to be disbelieved.

**1.0 criteria:** no open high-severity advisories, 30 days of clean fuzzing,
a documented API freeze, adapter conformance for at least axum and one other
framework, a stable auth checklist, and performance within the budget for two
consecutive releases.

---

## 4. Prioritised bets

| # | Bet | Impact | Effort | Risk | When |
|---|---|---|---|---|---|
| 1 | Connection limits and header timeouts | High (tail + DoS) | Medium | Low | Phase 0 |
| 2 | Allocator A/B, chosen by measurement | High if contention-bound | Low | Medium | Phase 0 |
| 3 | Recovery rebuild | High (real attacks) | Low | Low | Phase 1 |
| 4 | Passkeys with step-up and recovery | High (parity) | Medium | Medium | Phase 1 |
| 5 | `iron-auth-http` + adapter conformance | High (ecosystem) | Medium | Low | Phase 1 |
| 6 | Route-table hot reload | High (developer speed) | High | Medium | Phase 2 |
| 7 | Asset SSE/template tier | Medium | Low | Low | Phase 2 |
| 8 | Supply chain, fuzzing, Miri | High (stability) | Low–medium | Low | Phase 0–3 |
| 9 | PGO/BOLT | Low–medium, conditional | Medium | Medium | Phase 3 |
| 10 | WASI policy component | Strategic | High | Medium | After 1.0 |
| 11 | io_uring / HTTP/3 core | Negative for portability | High | High | Do not |

---

## 5. Targets to validate, not promises

| Metric | Final measured | 2027 target | Status | How |
|---|---:|---:|---|---|
| Routed GET p50, in-process | 2.37 µs | ≤2.5 µs | met | Same host, same profile, 5 runs |
| Iron overhead over bare axum | 1.28 µs | ≤1.5 µs | met | Same-runtime baseline |
| Load p50, logging off | 48.7 µs | ≤80 µs | met | Fixed-rate separate client, precise wake (97.8 µs with the earlier sleep-scheduled client) |
| Routed allocations | 19.00 / 4,837 B | ≤20 / ≤5,500 B | met | Allocation bench |
| Working set after load | 8.0 MiB | ≤10 MiB | met on the fixed-rate run | RSS, one run minimum |
| Session check p50 | 1.20 µs (median of 7 Windows runs; 1.1–1.3 typical) | ≤1.5 µs | met | Auth bench at `444f324a` |
| API-token auth p50 | 1.80 µs (median of 7 Windows runs; 1.7–2.0 range) | ≤2.0 µs | met | Auth bench at `444f324a` |
| Sign-in p50 | 35–41 ms | 35–41 ms | security budget | Security budget, not a speed target |
| Hot-reload handler patch | 5.5 ms route data; 148.0 ms route hot slice; 30.3 ms edit-to-paint | <300 ms p50 | met on the hot lanes | Instrumented swap and gate; full-plugin fallback 313.9 ms stays over 300 ms |
| Template/CSS update | 30 ms template; 42 ms style; 36 ms combined | <50 ms | met | Save -> watcher line -> first GET (`benchmarks/reload/assets.mjs`) |
| Binary size (release CLI, Windows) | 6,828,032 B (−34.5% from 10,420,736 B; 6,827,520 at the budget gate, 6,849,536 at the binary-size pass) | −25% | met | `cargo build --release -p iron-cli --locked` + `ls` + `sha256sum`; budget in `scripts/perf-budget.mjs` |
| Cold start, DB fixture (`iron-fixture-server`) | 46.7 ms clean (2026-12-13); five Windows runs on 2026-12-26: 62.5-124.0 ms, median 89.5 ms | budget ceiling 250 ms (no 2027 speed target) | closed with budget | Spawn to first 200 `ok` from `/health`, 20 ms polling, 5 trials; `benchmarks/frameworks/fixture/iron-budget.mjs`; raw `benchmarks/results/2026-12-26-windows-fixture-budget*` |
| DB fixture browse p50 | 0.90-1.56 ms across five runs (median 1.22 ms); 0.62 ms clean (2026-12-13) | budget ceiling 3 ms | closed with budget | Signed-in `GET /posts` (20 rows, HTML), 400 req/s open loop, 100 requests, 3 trials |
| DB fixture read p50 | 0.70-1.36 ms across five runs (median 0.87 ms); 0.59 ms clean (2026-12-13) | budget ceiling 3 ms | closed with budget | Signed-in `GET /posts/7` (one row, HTML), same load |
| Fuzzing | Scaffold only | 30 days clean | open | `cargo-fuzz` |

The targets are deliberately modest. A 25% cut in routed latency and a 25%
cut in binary size are credible with the work above; a 10x claim would require
a different architecture and a different workload. The final pass met the
routed latency, overhead, allocation-count, allocation-byte, working-set and
load p50 targets. The 2026-12-26 clean run met the template/CSS update target
(30 ms template, 42 ms style, 36 ms combined) and the handler-patch target on
the hot lanes (5.5 ms route data, 148.0 ms route hot slice, 30.3 ms
edit-to-paint); the full-plugin fallback stays at 313.9 ms. On 2026-12-26 the
auth hot-path targets also closed: seven Windows runs at `444f324a` gave median
p50 1.20 µs for the session check `current_user` (target ≤1.5 µs) and 1.80 µs
for API-token auth (target ≤2.0 µs). On 2026-12-26 the binary size target also
closed: the release `iron` CLI fell from 10,420,736 bytes at `77481805` to
6,849,536 bytes (−34.3%, −3,571,200 bytes), both built with the same command
`cargo build --release -p iron-cli --locked` on the same Windows host, and a
binary-size ceiling (7,815,552 bytes) is now checked by
`scripts/perf-budget.mjs`; after the ORM move the same build gives 6,828,032
bytes (−34.5%; 6,827,520 at the budget gate before a final prelude re-export). On 2026-12-26 the cold-start and DB-backed fixture rows also
closed: `benchmarks/frameworks/fixture/iron-budget.mjs` runs the iron fixture
server with the same cold-start definition and fixed-rate browse/read load as
the cross-framework harness, and `scripts/perf-budget.mjs` gates cold start at
250 ms and browse/read p50 at 3 ms each. Five independent Windows runs gave
cold-start medians 62.51-124.00 ms (median 89.50 ms) and p50 0.90-1.56 ms
(browse, median 1.22 ms) / 0.70-1.36 ms (read, median 0.87 ms); the ceilings
are about 2x the slowest run median, to absorb shared-host stalls.

---

## 6. What not to do

- **Do not replace tokio/hyper/axum.** The stable ecosystem, tower middleware,
  rustls and the existing tests are worth more than a benchmark delta.
- **Do not make io_uring or HTTP/3 a default.** They break ordinary container
  deployment and the HTTP/3 stack is still experimental.
- **Do not build a universal `Request`/`Response` middleware trait.** It
  loses streaming, typed extractors and native rejection semantics.
- **Do not hot-reload native Rust code in production.** The C-ABI worker
  boundary is the safe unit; dylib patching is a development aid.
- **Do not turn hot reload into a plugin system.** An open reload port is
  remote code execution.
- **Do not make JWT the default API token.** Opaque, hashed, scoped tokens
  are easier to revoke and harder to misuse.
- **Do not build an OAuth authorization server to chase a draft.** Implement
  RFC 9700 if an AS is needed; wait for OAuth 2.1 and SD-JWT VC to settle.
- **Do not reduce Argon2 parameters to win a benchmark.** Sign-in cost is the
  security property.
- **Do not chase TechEmpower.** The dataset stopped in 2025 and is archived.
- **Do not claim "fastest".** Claim measured, reproducible numbers on named
  hardware with a named workload.

---

## 7. The framework-agnostic end state

By the end of this plan, the repository should have four layers with one
direction of dependency:

```text
iron (Rails-shaped framework, axum adapter)
  ├── iron-auth-http        cookies, headers, challenges
  │     └── iron-auth-core  principals, decisions, ports, policy
  ├── iron-auth-axum        native axum extractor + tower layer
  ├── iron-auth-actix       native Transform + extractor (only if demanded)
  └── iron-auth-go          canonical Go module, net/http only
```

The shared contract is not a Rust trait or an HTTP body type. It is:

- a typed `Principal` and `Decision` model;
- a versioned set of auth vectors and conformance tests;
- a documented error taxonomy;
- a store port with transactional semantics;
- a security checklist (ASVS L2 + NIST + RFC 9700 where applicable).

The hot-reload contract is similarly narrow: four C symbols, a versioned JSON
envelope, a generation lifecycle, and a state epoch. A Go host, a Rust host or
a C host can implement it. That is the broader ecosystem goal: one behaviour
contract, many native surfaces.

---

## 8. Sources

Primary standards and release notes:

- [OWASP ASVS 5.0](https://asvs.owasp.org/)
- [NIST SP 800-63B-4](https://csrc.nist.gov/pubs/sp/800/63/B/4/final)
- [RFC 9700, OAuth 2.0 Security BCP](https://www.rfc-editor.org/rfc/rfc9700)
- [RFC 9449, DPoP](https://www.rfc-editor.org/rfc/rfc9449)
- [RFC 9901, SD-JWT](https://www.rfc-editor.org/rfc/rfc9901)
- [OAuth 2.1 draft](https://datatracker.ietf.org/doc/draft-ietf-oauth-v2-1/)
- [FIDO Passkey Index, October 2026](https://fidoalliance.org/wp-content/uploads/2026/10/Passkey-Index-October-2026.pdf)
- [OWASP Passkey Cheat Sheet](https://cheatsheetseries.owasp.org/cheatsheets/Passkey_Security_Cheat_Sheet.html)
- [OWASP Password Storage Cheat Sheet](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html)
- [Go release history](https://go.dev/doc/devel/release)
- [Go 1.27 release notes](https://go.dev/doc/go1.27)
- [Rust 1.100 release](https://blog.rust-lang.org/releases/1.100.0/)
- [TechEmpower Round 23](https://www.techempower.com/blog/2025/03/17/framework-benchmarks-round-23/)

Performance and runtime:

- [Web Frameworks Benchmark](https://web-frameworks-benchmark.netlify.app/result?l=rust)
- [axum documentation](https://docs.rs/axum/latest/axum/)
- [hyper h3 status](https://github.com/hyperium/h3)
- [monoio benchmark notes](https://github.com/monoio-rs/monoio/blob/master/docs/en/benchmark.md)
- [thread-per-core study](http://www.include.gr/writing/rust-thread-per-core-async.html)
- [io_uring security](https://security.googleblog.com/2023/06/learnings-from-kctf-vrps-42-linux.html)
- [rustls performance](https://rustls.dev/perf/2026-03-07-report)
- [jemalloc contention study](https://dial9-rs.github.io/blog/allocator-contention-in-a-tokio-service/)
- [PGO vs BOLT measurement](https://blogs.lamplitlabs.com/posts/rust-pgo-vs-go-pgo-profile-guided-optimization-measured)
- [cargo-pgo](https://github.com/Kobzol/cargo-pgo)

Hot reload:

- [Subsecond documentation](https://docs.rs/subsecond/latest/subsecond)
- [Dioxus 0.7 release](https://dioxuslabs.com/blog/release-070)
- [Dioxus hot-reload architecture](https://github.com/DioxusLabs/dioxus/blob/main/notes/architecture/07-HOTRELOAD.md)
- [hot-lib-reloader](https://github.com/rksm/hot-lib-reloader-rs)
- [Relink-Don't-Rebuild goal](https://goals.rust-lang.org/2026/relink-dont-rebuild.html)
- [MiniJinja changelog](https://github.com/mitsuhiko/minijinja/blob/main/CHANGELOG.md)
- [Vite HMR API](https://vite.dev/guide/api-hmr.html)

Architecture and deployment:

- [tower::Service](https://docs.rs/tower/latest/tower/trait.Service.html)
- [Actix middleware](https://actix.rs/docs/middleware)
- [Rocket fairings](https://rocket.rs/guide/master/fairings)
- [WASI 0.3](https://bytecodealliance.org/articles/WASI-0.3)
- [Wasmtime components](https://docs.wasmtime.dev/api/wasmtime/component/struct.InstancePre.html)
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny)
- [cargo-auditable](https://crates.io/crates/cargo-auditable)
- [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz)
- [Miri](https://github.com/rust-lang/miri)
- [Kani](https://github.com/model-checking/kani)
- [musl 1.2.5 update](https://blog.rust-lang.org/2025/12/05/Updating-musl-1.2.5)

---

## 9. Open questions

1. Which second framework adapter has a real user: Actix, Rocket or Poem?
   Building all three is a maintenance tax with no evidence of demand.
2. What is the recovery UX for a user who has lost both a passkey and the
   recovery codes? The answer must be identity proofing, not a knowledge
   question.
3. Should the canonical Go module get passkeys in 2027, or stay email/password
   plus TOTP while the Rust side leads? The answer depends on Go users, not on
   symmetry.
4. Is a WASI policy component a product need or an architecture experiment?
   If no untrusted policy is expected, the C-ABI worker already covers the
   reload need.
5. What hardware and operating system is the reference for published numbers?
   One Windows host is useful for regression tracking; it is not a capacity
   claim.

---

## 10. Final recommendation

Keep tokio, hyper, axum, the C-ABI hot-reload boundary and the system allocator.
Ship the measured connection limits, lazy sessions, shared route targets and the
CI budget. Use the final numbers in this brief: **2.37 µs routed GET, 1.28 µs
overhead over bare axum, 19.00 allocations / 4,837 bytes and 48.7 µs p50 /
130.8 µs p99 after a fixed-rate load at 8.0 MiB**. The routed latency,
overhead, allocation-count, allocation-byte, working-set and load p50 targets
are met. The template/CSS update target is met too: template 30 ms, style
42 ms and combined 36 ms median on 2026-12-26.

The next pieces of work are the items still open above: jemalloc on a host
where it links, passkey parity in Go (owner decision), 30-day fuzzing,
Miri/Kani and the build-level levers. Do not call the project production
ready, and do not claim a cross-framework win from this brief.
