# Route-table hot slice (A2-16)

Card A2-16 asks whether a route-table edit can reload without a full plugin
swap, with a spike note and a benchmark file. The answer is yes for
`examples/reference/src/routes.rs`: a routes-only edit now takes the guarded
hot-slice path instead of rebuilding the full plugin.

## Measured result

Raw result:
[`results/routes-9998387.json`](results/routes-9998387.json), recorded on
2026-12-18 at commit `9998387` (clean tree, branch `auth/mail-templates`,
Windows 11, i5-11400, 15.7 GiB, rustc/cargo 1.100.1) with seven measured
trials on `examples/reference` through `iron dev --refresh`.

The script toggles `app.get::<HomeController>("/about", "index");` in
`src/routes.rs` on every trial (add, remove, add, ...), so each save changes
the route table. `GET /about` returns 404 before the add and 200 after it;
`GET /` keeps serving the reference page with the edition unchanged.

| Stage | Route hot slice (median) | Full plugin fallback (one edit, same run) |
|---|---:|---:|
| Detect the save | 3.0 ms | 2.0 ms |
| Rebuild (`Built in`) | 238.3 ms | 547.3 ms |
| Swap, warm, first request (`Ready in`) | 9.0 ms | 4.9 ms |
| First `GET /about` with the new status (`request`) | 4.0 ms | — |
| **Total** | **253.7 ms** | **554.2 ms** |

Route hot raw medians: rebuild trials 227.9-244.3 ms (hot compile 236.2 ms
median), swap 7.9-9.5 ms, request 2-5 ms, total 244.2-259.1 ms. The full
plugin fallback is one `src/models/mod.rs` comment edit at the end of the same
run (it runs last because it retires the hot plan for the session). It is
about 2.2x slower than the route hot slice on this host.

All seven trials used the hot path (`[iron dev timing] routes hot rebuild:`
between the detect and `Built in` lines) and passed the page and status checks.
The controller benchmark at `b2cb2bd` passes its own two safety checks
(`results/b2cb2bd.json`); the reload bar gate passes all five rows.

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
  it is non-zero and otherwise calls `routes::draw`.
- **Routes slice.** Setup writes `routes_lib.rs`: the action stub, aliases for
  the same pub modules as the controller slice, `#[path] pub mod routes;` and
  `__iron_hot_routes(&mut Application)` which calls `routes::draw`. The routes
  slice compiles `routes.rs` to objects with the same hot compile flags and
  pruned search path as the controller slice.
- **Payloads.** Controller edits send `IRONHOT1` (action count, scaffold,
  action objects). Routes edits send `IRONRT01` (action count, scaffold,
  cached action objects, route objects). The host maps the route image into
  the routes slot and remaps the cached action objects into the action slots,
  so a route edit keeps the last hot controller action alive. Setup caches the
  action objects from the warm controller compile; each successful controller
  hot edit updates the cache. An empty cache, or a routes compile/read/parse/
  preflight failure, falls back to the full plugin and retires the hot plan.

## Limits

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
