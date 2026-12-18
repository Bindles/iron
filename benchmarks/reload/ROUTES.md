# Route-table hot slice (A2-16)

Card A2-16 asks whether a route-table edit can reload without a full plugin
swap, with a spike note and a benchmark file. The answer is yes for
`examples/reference/src/routes.rs`: a routes-only edit now takes the guarded
hot-slice path instead of rebuilding the full plugin.

## Measured result

Raw result:
[`results/routes-0511ae3.json`](results/routes-0511ae3.json), recorded on
2026-12-18 at commit `0511ae3` (code at `109abf9`, clean tree, branch
`auth/mail-templates`, Windows 11, i5-11400, 15.7 GiB, rustc/cargo 1.100.1)
with seven measured trials on `examples/reference` through `iron dev
--refresh`.

The script toggles `app.get::<HomeController>("/about", "index");` in
`src/routes.rs` on every trial (add, remove, add, ...), so each save changes
the route table. `GET /about` returns 404 before the add and 200 after it;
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
  generation swap.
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
- `routes.rs` must use only the aliased pub modules and `iron` items, like the
  controller slice. A crate-root item such as `crate::APP_NAME` fails the
  routes hot compile; the dev loop then falls back to the full plugin (valid
  edit still serves) and the hot plan is retired for the session.
- Other files (`models`, `lib.rs`, controllers other than the one simple
  controller, manifest, templates) still use the full plugin fallback, and
  that fallback also retires the hot plan for the session.
- The route slice compiles the route table with rustc on every routes edit, on
  its persistent worker when available; it does not store the route table as
  runtime data. That alternative would not cover
  `app.get::<C>("/about", "index")` calls without a second parser. A route
  compile error aborts the worker, keeps the old generation serving while the
  fallback runs, and still retires the hot plan for the session (full-plugin
  recovery, 533 ms in the `1a95111` soak at code `109abf9`; 481 ms in the
  `7a2b60d` soak). Route failures skip spawning a
  replacement worker because the route plan retires. The
  controller and route workers are two resident child processes (the controller
  worker prototype measured near 90-100 MB working set; route-worker memory
  and the two-worker total were not separately measured); the soak host memory
  sample excludes both. Both workers are Windows x86_64 only and best effort.
