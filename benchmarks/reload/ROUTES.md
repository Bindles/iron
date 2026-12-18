# Route-table hot slice (A2-16)

Card A2-16 asks whether a route-table edit can reload without a full plugin
swap, with a spike note and a benchmark file. The answer is yes for
`examples/reference/src/routes.rs`: a routes-only edit now takes the guarded
hot-slice path instead of rebuilding the full plugin.

## Measured result

Raw result:
[`results/routes-9665c00.json`](results/routes-9665c00.json), recorded on
2026-12-18 at commit `9665c00` (clean tree, branch `auth/mail-templates`,
Windows 11, i5-11400, 15.7 GiB, rustc/cargo 1.100.1) with seven measured
trials on `examples/reference` through `iron dev --refresh`.

The script toggles `app.get::<HomeController>("/about", "index");` in
`src/routes.rs` on every trial (add, remove, add, ...), so each save changes
the route table. `GET /about` returns 404 before the add and 200 after it;
`GET /` keeps serving the reference page with the edition unchanged.

| Stage | Route hot slice (median) | Full plugin fallback (one edit, same run) |
|---|---:|---:|
| Detect the save | 3.0 ms | 4.0 ms |
| Rebuild (`Built in`) | 184.1 ms | 472.9 ms |
| Swap, warm, first request (`Ready in`) | 6.6 ms | 4.4 ms |
| First `GET /about` with the new status (`request`) | 4.0 ms | — |
| **Total** | **199.5 ms** | **481.3 ms** |

Route hot raw medians: rebuild trials 181.2-190.1 ms (hot compile 183.0 ms
median), swap 5.4-7.0 ms, request 3-5 ms, total 194.2-203.7 ms. The full
plugin fallback is one `src/models/mod.rs` comment edit at the end of the same
run (it runs last because it retires the hot plan for the session). It is
about 2.4x slower than the route hot slice on this host. The previous clean
run at `0d491d0` measured rebuild 187.3 ms (hot compile 186.2) and total
201.6 ms against 501.6 ms for the fallback (`results/routes-0d491d0.json`);
the run at `b75d0ca` measured rebuild 188.8 ms (hot compile 187.5) and total
206.1 ms against 505.9 ms (`results/routes-b75d0ca.json`); the run at
`3d6be46` measured rebuild 189.9 ms (hot compile 188.5) and total
202.8 ms against 500.1 ms (`results/routes-3d6be46.json`); the run at
`9998387` measured rebuild 238.3 ms and total 253.7 ms against 554.2 ms
(`results/routes-9998387.json`). The router registration split, cached
scaffold image and host-owned slots keep the route slice near 184 ms; it
compiles through rustc on every route edit.

All seven trials used the hot path (`[iron dev timing] routes hot rebuild:`
seen from the detect line onward) and passed the page and status checks.
The benchmark reads that stderr timing line through the first request with a
short grace window after the request timing is recorded, so separate stdout
and stderr pipe delivery cannot mark a hot rebuild as a fallback and cannot
inflate `request_ms` or `total_ms`. The controller benchmark at `9665c00`
passes its own two safety checks (`results/9665c00.json`); its median rebuild
is 1.6 ms because trials 2-7 are same-length literal patches inside a direct
const initializer (hardened guard), while trial 1 is a 176.1 ms rustc compile.
The reload bar gate passes all five rows.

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
  reloads; the library stays in `Host.libraries` for the host lifetime. It sets
  the route slot before the scaffold build, restores the previous route slot
  through a drop guard on any build or prepare failure, and validates and writes
  action slots only after build and prepare succeed, immediately before the
  generation swap.
- **Routes slice.** Setup writes `routes_lib.rs`: the action stub, aliases for
  the same pub modules as the controller slice, `#[path] pub mod routes;` and
  `__iron_hot_routes(&mut Application)` which calls `routes::draw`. The routes
  slice compiles `routes.rs` to objects with the same hot compile flags and
  pruned search path as the controller slice. `Router::register_with<C>` is a
  small generic wrapper that builds the erased handler and calls the
  non-generic `register_handler` core, so route setup is not monomorphized per
  controller type; the route-slice scratch probe dropped from 236.2 to
  194.3 ms median.
- **Payloads.** Controller edits send `IRONHOT1` (action count, scaffold,
  action objects). Routes edits send `IRONRT01` (action count, scaffold,
  cached action objects, route objects). The host maps the route image into
  the routes slot and remaps the cached action objects into the action slots,
  so a route edit keeps the last hot controller action alive. Setup caches the
  action objects from the warm controller compile; each successful controller
  hot edit updates the cache. An empty cache, or a routes compile/read/parse/
  preflight failure, falls back to the full plugin and retires the hot plan.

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
- The route slice compiles the route table through rustc on every routes edit;
  it does not store the route table as runtime data. That alternative would
  not cover `app.get::<C>("/about", "index")` calls without a second parser.
