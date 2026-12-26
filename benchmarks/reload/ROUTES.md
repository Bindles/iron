# Route-table hot slice (A2-16)

Card A2-16 asks whether a route-table edit can reload without a full plugin
swap, with a spike note and a benchmark file. The answer is yes for
`examples/reference/src/routes.rs`: a routes-only edit now takes the guarded
hot-slice path instead of rebuilding the full plugin.

## Routes as data (2026-12-26)

Since `3073d93d`, `benchmarks/reload/routes.mjs` toggles
`get /about HomeController index` in `examples/reference/routes.iron`. The
thin host parses the text and swaps the route table as data with no compiler,
link or plugin generation. Latest clean result (clean tree, seven trials,
Windows 11, i5-11400, 15.7 GiB, rustc/cargo 1.100.1): detect 2.0 ms,
load/swap 0.5 ms, first request 3.0 ms, total **5.5 ms** median (range
4.5-7.5 ms); all 7 trials took the data lane and `GET /about` returned
404/200 as expected. The same-run full-plugin fallback (`src/models/mod.rs`
comment) measured rebuild 306.5 ms, swap/warm 4.4 ms, total 313.9 ms. Raw
result: `benchmarks/results/2026-12-26-windows-routes-data-reload.json`. The
process benchmark at `3073d93d`
(`benchmarks/results/2026-12-26-windows-routes-data.txt`) measured route data
build 16,706.1 ns/op, route data apply 16,878.5 ns/op, route table swap 442.0
ns/op and router rebuild 2,640.6 ns/op.

The route hot-slice sections below still describe `src/routes.rs` edits.

## Measured result

Latest hot-slice clean result: `results/routes-8b7d1d1.json`, recorded on
2026-12-18 at commit `8b7d1d1` (clean tree, branch `auth/mail-templates`,
Windows 11, i5-11400, 15.7 GiB, rustc/cargo 1.100.1) with seven measured
trials on `examples/reference` through `iron dev --refresh`. Route edits run
on the persistent route worker: rebuild 139.1 ms median (hot compile 138.0,
range 130.4-145.1; rebuild range 131.4-146.1), detect 3.0 ms, swap/warm/first
request 1.4 ms, request 4.0 ms, total **147.5 ms** (range 139.8-156.6) against
545.9 ms for the one full-plugin fallback edit (rebuild 532.5 ms) in the same
run. All 7 trials took the routes hot slice and passed the page/status checks.
The soak at `8b7d1d1` also measured route add/remove 161/147 ms (compile
155.2/141.4 ms) and route edits after a controller edit 144/142 ms. The
controller route slice now compiles every simple controller stub and
re-exports controllers outside the simple shape from the base app crate.

Pass 15 result: `results/routes-0511ae3.json`, recorded on
2026-12-18 at commit `0511ae3` (code at `109abf9`, clean tree, branch
`auth/mail-templates`, Windows 11, i5-11400, 15.7 GiB, rustc/cargo 1.100.1)
with seven measured trials on `examples/reference` through `iron dev
--refresh`.

The earlier runs below toggled
`app.get::<HomeController>("/about", "index");` in `src/routes.rs` on every
trial (add, remove, add, ...), so each save changed the route table. `GET /about` returns 404 before the add and 200 after it;
`GET /` keeps serving the reference page with the edition unchanged.

| Stage | Route hot slice (median) | Full plugin fallback (one edit, same run) |
|---|---:|---:|
| Detect the save | 3.0 ms | 3.0 ms |
| Rebuild (`Built in`) | 137.6 ms | 524.5 ms |
| Swap, warm, first request (`Ready in`) | 1.4 ms | 4.3 ms |
| First `GET /about` with the new status (`request`) | 4.0 ms | — |
| **Total** | **148.0 ms** | **531.8 ms** |

Route hot raw ranges: rebuild trials 132.5-139.9 ms (hot compile 136.4 ms
median), swap 1.3-1.6 ms, request 2-5 ms, total 141.9-149.3 ms. The full
plugin fallback is one `src/models/mod.rs` comment edit at the end of the same
run (it runs last because it retires the hot plan for the session). It is
about 3.6x slower than the route hot slice on this host. Host activation was
cut in pass 15 (`109abf9`): the host binary-searches sorted PE export tables
when resolving symbols, and after a controller activation the route payload
omits unchanged action objects. Swap fell from 6.1 ms at `7a2b60d` to 1.4 ms;
route rebuild is still rustc compile on the warm route worker and stayed in
the same range (137.6 ms here against 130.2 ms at `7a2b60d`). The previous clean
run at `7a2b60d` measured rebuild 130.2 ms (hot compile 129.1), swap 6.1 ms and
total 142.9 ms against 500.1 ms for the fallback
(`results/routes-7a2b60d.json`); before it, the clean run at `8584291` measured
rebuild 176.9 ms (hot compile 175.8) and total
191.2 ms against 496.5 ms for the fallback
(`results/routes-8584291.json`); at `9665c00` rebuild was 184.1 ms (hot
compile 183.0) and total 199.5 ms against 481.3 ms
(`results/routes-9665c00.json`); the run at `0d491d0` measured rebuild
187.3 ms (hot compile 186.2) and total 201.6 ms against 501.6 ms for the
fallback (`results/routes-0d491d0.json`); the run at `b75d0ca` measured
rebuild 188.8 ms (hot compile 187.5) and total 206.1 ms against 505.9 ms
(`results/routes-b75d0ca.json`); the run at `3d6be46` measured rebuild
189.9 ms (hot compile 188.5) and total 202.8 ms against 500.1 ms
(`results/routes-3d6be46.json`); the run at `9998387` measured rebuild
238.3 ms and total 253.7 ms against 554.2 ms (`results/routes-9998387.json`).
The router registration split, cached scaffold image, host-owned slots and
the route slice's persistent rustc worker keep route rebuild near 130-138 ms;
the route slice still compiles `routes.rs` on every route edit, but on the
warm worker instead of a fresh rustc startup.

All seven trials used the hot path (`[iron dev timing] routes hot rebuild:`
seen from the detect line onward) and passed the page and status checks.
The benchmark reads that stderr timing line through the first request with a
short grace window after the request timing is recorded, so separate stdout
and stderr pipe delivery cannot mark a hot rebuild as a fallback and cannot
inflate `request_ms` or `total_ms`. The controller benchmark at `109abf9`
passes its own two safety checks (`results/109abf9.json`): detect 4.0, rebuild
2.1, swap/warm 1.6, paint 10.0 ms, total 30.3 ms; trials 2-7 are same-length
literal patches inside a direct const initializer (hardened guard), while
trial 1 is a 180.3 ms compile outlier on the persistent rustc worker (soak
controller rebuild median 133.0 ms). The reload bar gate passes all five rows.

Run it from the repository root:

```bash
bun benchmarks/reload/routes.mjs --out benchmarks/reload/results/routes-<commit>.json
```

The route benchmark has no budget of its own; the reload bar gate covers the
controller `EDITION` path through `measure.mjs`.

## How it works

- **Host-owned slots.** The thin host exports `__iron_hot_slot(index)` and
  `__iron_hot_routes_slot()` reading atomic slot tables (256 action slots plus
  one routes slot) and holds setters for activation. The scaffold stub calls
  `__iron_hot_slot`; the scaffold's `iron_thin_build` calls the routes slot when
  it is non-zero and otherwise calls `routes::draw`. The host caches the mapped
  scaffold image after the first hot activation and reuses it for later hot
  reloads; the library stays in `Host.libraries` for the host lifetime. Hot-object
  import resolution binary-searches the sorted PE export name table. It sets
  the route slot before the scaffold build, restores the previous route slot
  through a drop guard on any build or prepare failure, and validates and writes
  action slots only after build and prepare succeed, immediately before the
  generation swap. For a hot route or action payload and for a full-plugin
  activation the host swaps the new route table into the previous generation
  (`Application::swap_route_table`), keeping its built axum router and host
  state instead of replacing the application; the old table drops when its last
  request ends (`591f998b`). Bench at `591f998b`: route table swap 1,302.1 ns/op
  vs router rebuild 7,217.6 ns/op
  (`benchmarks/results/2026-12-25-windows-route-table-swap.txt`). The generic
  `hotreload-axum` worker has the same table swap (`routes::RouteTable`,
  `guest::swap_route_table`): swap 118.3 ns/op vs router rebuild 25,521.0 ns/op
  (`benchmarks/results/2026-12-25-windows-hotreload-route-table.txt`).
- **Routes slice.** Setup writes `routes_lib.rs`: the action stub, aliases for
  the same pub modules as the controller slice, `#[path] pub mod routes;` and
  `__iron_hot_routes(&mut Application)` which calls `routes::draw`. The routes
  slice compiles `routes.rs` to objects with the same hot compile flags and
  pruned search path as the controller slice, and reuses its own persistent
  rustc worker warmed during setup (same fixed arguments/cwd/environment check,
  normal rustc fallback and warm self-test validation as the controller
  worker). `Router::register_with<C>` is a
  small generic wrapper that builds the erased handler and calls the
  non-generic `register_handler` core, so route setup is not monomorphized per
  controller type; the route-slice scratch probe dropped from 236.2 to
  194.3 ms median.
- **Payloads.** Controller edits send `IRONHOT1` (action count, scaffold,
  action objects). Routes edits send `IRONRT01` (action count, scaffold,
  action objects or none, route objects). When the host action slots are not
  current (before any controller hot activation or first route activation),
  the route payload carries the cached action objects and the host remaps them
  into the action slots, so a route edit keeps the last hot controller action
  alive. Once action slots are current, a route payload sends zero action
  objects and the host keeps the active slots. Setup caches the action objects
  from the warm controller compile; each successful controller hot edit
  updates the cache. The CLI marks action slots current only after the
  activation reply succeeds and resets the flag on any activation error,
  controller fallback or routes compile/read/parse/preflight failure; the
  host rejects a zero-action route payload until it has written an action
  image. An empty cache or those failures fall back to the full plugin; route
  failures retire the hot plan.

## Limits

- Action and route slots are process-wide: a request already in flight on an
  old generation that has not reached its action yet can dispatch through the
  newest slots, while requests already inside an action finish on the mapped
  old code.
- Every simple controller under `src/controllers` gets a fixed action-slot
  range (up to 256 total actions) and all of them are compiled into the hot
  controller slice, so an edit to any one controller or to `routes.rs` stays
  hot while the other controllers stay live. Controllers outside the simple
  `ctx` shape stay compiled in the base app crate and are re-exported; an edit
  to one of those files, or to `models`, `lib.rs`, the manifest or templates,
  uses the full plugin fallback and retires the hot plan for the session.
  `routes.rs` can use the aliased pub modules, crate-root items through
  `pub use {app_crate}::*` and `iron` items.
- The route slice still compiles `routes.rs` with rustc on every routes edit,
  on its persistent worker when available. Iron's `RouteTable` is now runtime
  dispatch data (commit `33aabc40`), so host activation swaps the new table into
  the previous generation instead of rebuilding its axum router. Route
  declaration itself is still Rust DSL compiled by rustc; interpreting
  `app.get::<C>("/about", "index")` as runtime data would need a second parser.
  A route
  compile error aborts the worker, keeps the old generation serving while the
  fallback runs, and still retires the hot plan for the session (full-plugin
  recovery, 505 ms in the `8b7d1d1` soak; 533 ms in the `1a95111` soak at code
  `109abf9`). Route failures skip spawning a replacement worker because the
  route plan retires. Controller and route workers are two resident child
  processes: in the `8b7d1d1` soak they measured about 85 MB working set
  (34 MB private) for the controller and 61 MB working set (9-10 MB private)
  for routes, about 146-148 MB together; the soak now samples both workers by
  PID and includes them in memory deltas (+2.42 MiB working / +0.97 MiB private
  across 30 generations; combined host+workers +3.62 / +2.49 MiB). Workers stop
  after `IRON_DEV_WORKER_IDLE_MS` idle (default 300000 ms; soak uses 10000 ms)
  and a later edit starts a new worker. Both workers are Windows x86_64 only
  and best effort.
