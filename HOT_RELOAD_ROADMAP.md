# Hot-reload roadmap and task board

Snapshot: 2026-12-24. Basis:

- `work/iron-verify` branch `feat/contract-spec-kani` (`94eb67e`) and the AnTT experiment under `verification/antt/`.
- Browser-client and generic-host work in `work/iron-auth-mail` (`9b4052c`), especially `crates/hotreload-axum/src/live.js`, `live.rs`, `crates/hotreload-cli`, `crates/hotreload`, and the newer `HOT_RELOAD.md` / `HOT_RELOAD_ADOPTION.md`.
- Hotspike safety work and limits: `hotspike/ASSESSMENT.md`, `hotspike/FOLLOWUPS.md`, `hotspike/PORTABILITY.md`.

Status labels are from the request: **Open** means the item is already listed or in progress. **New** means the item is not yet on the hot-reload board or docs. **Open + New** means both apply. Rank is the value order from the request; later items are kept after the first thirteen. No card in this roadmap is claimed as shipped unless its tasks show evidence.

## Board summary

| Rank | ID | Card | Label | Suggested wave | Depends on | Exit gate |
|---:|---|---|---|---|---|---|
| 1 | R01 | Finish the proof gate and check its claims | Open + New | 0 | — | All 16 harnesses pass with one recorded commit, bounds, assumptions and results |
| 2 | R02 | Prove the reload life cycle, not only helpers | New | 1 | R16, R04 | A small checked state model covers load, swap, pin, drain, cancel and unload |
| 3 | R03 | Connect the AnTT `changePlan` proof to shipped JS | New | 0 | — | One shared fixture drives real `live.js` and the AnTT table; every case passes in Bun |
| 4 | R04 | Move hotspike safeguards into the generic host | Open | 1 | R05 | `hotreload-cli` and `Reloader` cover the six framework-neutral safeguards |
| 5 | R05 | Add an optional worker manifest | New | 1 | — | A worker exports JSON; host uses it for routes, health, migrations and client paths |
| 6 | R06 | Use a short test window and automatic rollback | New | 2 | R04, R05 | A newly swapped generation can roll back automatically on panic or 5xx |
| 7 | R07 | Patch template shape changes in place | New | 2 | — | Insert, remove and reorder patch safely in place; unclear diffs reload |
| 8 | R08 | Add stream cancellation, then finish streaming | Open | 2 | R04 | Cancellation reaches the worker; request bodies and full-duplex WebSockets exist |
| 9 | R09 | Ship a shared worker test kit | New | 3 | R05, R08 | One black-box tool passes Axum, iron, Tower/Hyper, C, Ruby and Laravel |
| 10 | R10 | Bring the fast path and unload check to Linux and macOS | Open + New | 2 | R04 | Unix has a bounded generation lifecycle and measured fast-path/unload results |
| 11 | R11 | Fuzz the browser client as a state machine | New | 2 | — | Seeded random event sequences preserve four client invariants |
| 12 | R12 | Tag traces with the generation and replay the last request | New | 3 | R04, R05 | Trace and response carry generation; replay shows status, time and route diff |
| 13 | R13 | Give artifacts a stable identity and catch in-place rewrites | New | 2 | R04 | Identity is stable across versions; in-place rewrites re-stage or return a named error |
| 14 | R14 | Close the adoption loop: `hotreload.toml`, scaffold, two adopters | Open | 3 | R04, R05, R09 | Config and scaffold land; two external projects publish swap CI evidence |
| 15 | R15 | Aggregate the browser reload reasons already reported | New | 3 | R07, R12 | Status/CLI shows counts by reason and generation; top causes are visible |
| 16 | R16 | Move pure decision rules into a dependency-free crate | New | 0 | — | Pure specs live in one small crate; Kani is fast and Go can share fixtures |

## Suggested delivery order

1. **Wave 0 — make claims true.** R01, R03 and R16. Finish the red proof run, connect the AnTT table to the shipped client, and create the dependency-free decision crate that later proof cards use.
2. **Wave 1 — define the safety contract.** R02, R04 and R05. Put the life-cycle model and the generic safety safeguards in place before adding more reload behavior.
3. **Wave 2 — harden live serving and the browser.** R06, R07, R08, R10, R11 and R13. Rollback, DOM shape patching, cancellation, Unix parity, browser fuzzing and stable artifact identity.
4. **Wave 3 — make it reusable and observable.** R09, R12, R14 and R15. Shared worker kit, trace replay, external adoption and reload-reason metrics.
5. **Keep evidence with each card.** A card moves to verified only when its exit command runs and its result is recorded. Update `verification/kani/RESULTS.md`, `verification/antt/RESULTS.md` or the relevant test log when numbers change.

---

## R01 — Finish the proof gate and check its claims

**Label:** Open + New. **Value rank:** 1. **Size:** L.

**Why:** The last full Kani run was red. The docs and harnesses must state the same scope, and one harness must not consume the whole run.

**Current state on `work/iron-verify`:**

- `d837cee` adds i18n unwind comments, raises the email harnesses to unwind 13 with a 12-byte input from an 8-symbol ASCII alphabet and documented ASCII stubs, and adds `verification/kani/run-all.sh` with a 300-second per-harness limit.
- `94eb67e` adds `verification/kani/RESULTS.md`, and `TESTING.md` and `verification/README.md` now point to it instead of repeating bounds.
- The recorded full run at `d837cee` has 13 passes and 3 failures: `money::allocate_matches_reference_for_small_inputs`, `money::from_decimal_round_trips_canonical_text`, and `state::trigger_matches_the_trace_contract`. All three hit CBMC out of memory in the 3584 MB guest. A 7168 MB retry of the money allocation harness also hit out of memory.
- The email harness at `HEAD` was already 12 bytes. The current harness is still 12 bytes but its input domain is the 8-symbol ASCII alphabet, not all 12-byte inputs. That scope is recorded in `RESULTS.md`.

**Tasks:**

- [x] Add loop unwind bounds and comments to the three i18n string-compare harnesses.
- [x] Make the two email harnesses use 12 bytes and unwind 13, and document the ASCII alphabet and stubs.
- [x] Add `verification/kani/run-all.sh` with a per-harness time limit (300 seconds default).
- [x] Route `scripts/deep-checks.sh`, `.github/workflows/deep-checks.yml` and the docs through the runner.
- [x] Record tested commit, bounds, assumptions and per-harness results in `verification/kani/RESULTS.md`.
- [x] Make `TESTING.md` and `verification/README.md` reference that file for the numbers.
- [ ] Decide the email approach: prove the pure normalization and validation rules in a small dependency-free module (recommended; coordinate with R16), or keep the bounded ASCII-alphabet proof and make its scope explicit in every summary. Do not claim all 12-byte inputs.
- [ ] Fix the three red harnesses without weakening them: split heavy proofs, reduce symbolic allocation/unwinding, add sound stubs with documented assumptions, or split the domain into smaller harnesses. Record every change in `RESULTS.md`.
- [ ] Rerun all 16 harnesses from one clean commit with `bash verification/kani/run-all.sh`; record every pass/fail and time.
- [ ] Add a check that `RESULTS.md` names the current harness commit, or update it in the same commit as any harness change.
- [ ] Run the weekly `deep-checks` Kani path once and record the result.

**Exit checks:** `bash verification/kani/run-all.sh` exits 0; `RESULTS.md` matches the tested commit; `TESTING.md` and `verification/README.md` contain no stale bound text; email scope is exact.

**Touch points:** `verification/kani/**`, `verification/antt/**`, `TESTING.md`, `verification/README.md`, `scripts/deep-checks.sh`, `.github/workflows/deep-checks.yml`.

---

## R02 — Prove the reload life cycle, not only its helper functions

**Label:** New. **Value rank:** 2. **Size:** L.

**Why:** The current Kani work proves helper predicates such as load and swap decisions. It does not prove that no generation unloads while a request holds it, that a failed load keeps the serving generation, or that a swap is atomic.

**Tasks:**

- [ ] Define a small explicit state model with generation states: `Loading`, `Ready`, `Current`, `Canary`, `Draining`, `Unloaded`, and `Bad`, plus request pins and a pending-load slot.
- [ ] Define transitions for `load_start`, `load_ok`, `load_fail`, `swap`, `request_begin`, `request_end`, `cancel`, `drain_start`, `drain_done`, `rollback`, and `unload`.
- [ ] State and check the invariants: a generation never moves to `Unloaded` while `pins > 0`; a failed load leaves `current` unchanged; a swap changes `current` atomically; every request keeps one generation for its whole life; rollback picks the previous good generation; an older build cannot replace a newer one.
- [ ] Prove the model with an exhaustive small-state checker or bounded proof, and record the finite domain in a results file.
- [ ] Connect the model transitions to the real `Generation`, `Reloader` and dispatch pin/guard code; list any code path the model does not cover.
- [ ] Add executable tests or Kani harnesses for the main safety properties.
- [ ] Document the model and its trust boundaries: foreign panic, TLS destructors on Unix and untrusted worker code remain outside the model.

**Exit checks:** The model checks all listed invariants over its stated finite domain; a failed-load and atomic-swap test exists; the mapping to the host code is reviewed and recorded.

**Touch points:** `crates/hotreload/src/{spec,reloader,loader}.rs`, new model/spec module (possibly R16 crate), `verification/kani/**`, `HOT_RELOAD.md`.

---

## R03 — Connect the AnTT `changePlan` proof to the shipped JS

**Label:** New. **Value rank:** 3. **Size:** M.

**Why:** The AnTT model only helps if its branch table matches the browser client actually shipped in `live.js`. The input space is small and finite.

**Current state:** `verification/antt/src/ChangePlan.antt` models `changePlan` from `work/iron-auth-mail/crates/hotreload-axum/src/live.js` at commit `f034d2c`. A Bun test file already imports `changePlan` from `live.js`, but the AnTT model and the JS do not share one exhaustive fixture.

**Tasks:**

- [ ] Define a shared JSON fixture under `crates/hotreload-axum/tests/fixtures/change-plan-cases.json` (or equivalent) with every change kind: `style`, `markup-style`, `markup`, `build`, `asset`, `other`/unknown.
- [ ] Cover every option combination that changes the branch: `styleSwappable` false/true, `routeSkipped` false/true, `hasDom` false/true, `hasBaseline` false/true, and each `baselineReason` value (`null`, `no-baseline-stamp`, `baseline-race`).
- [ ] Test the JavaScript defaulting rules that the AnTT model normalizes: missing options, `!== false`, truthy `routeSkipped`, and truthy `baselineReason`.
- [ ] Add a Bun test that imports the real `changePlan` from `live.js`, runs every fixture case, and compares the exact outcome object `{action}` or `{reload}`.
- [ ] Drive the AnTT model from the same fixture, or generate an AnTT fixture table and compare it with the JS output in the same test.
- [ ] Update the AnTT source pin when `live.js` changes; fail the test when the JS table changes without the fixture or model being updated.
- [ ] Add the Bun comparison to the normal browser-client test gate and document how to run the standalone AnTT check.
- [ ] Record the tested commit and case count in `verification/antt/RESULTS.md`.

**Exit checks:** Every fixture case passes against real `live.js`; the AnTT result matches the fixture; a deliberate change to one branch makes the test fail.

**Touch points:** `verification/antt/src/ChangePlan.antt`, `verification/antt/RESULTS.md`, `crates/hotreload-axum/src/live.js`, `crates/hotreload-axum/tests/live_client.test.mjs`, new shared fixture.

---

## R04 — Move the hotspike safeguards into the generic host

**Label:** Open. **Value rank:** 4. **Size:** XL.

**Why:** `hotreload-cli` is the adoption path. It should not be less safe than the hotspike experiment. The framework-neutral parts belong in `hotreload-cli` and `Reloader`.

**Current state:** Hotspike implements the journal, canary promote/rollback, route fingerprint, migration ledger, drain watchdog and generation cap for iron. The generic CLI has rebuild, swap, refresh lanes, report and status, but not the full set of safeguards.

**Tasks:**

- [x] Define one framework-neutral status and journal schema (JSON, versioned) covering generation, state, failure reason, health result, route fingerprint, migration names/count, loaded generations, pin count and drain state.
- [x] Port health-gated swap: configurable read-only health path/method, timeout, retry and fail-closed behavior; a failed health check keeps the old generation serving.
- [ ] Port drain exit code 75 wiring in the CLI process loop.
- [x] Port canary generations with explicit promote and rollback, including isolation of the canary from normal traffic until promotion and drain after rollback.
- [x] Port route fingerprinting: record the route listing at load, show added/removed routes in status, and warn when routes disappear or change.
- [x] Port migration telemetry and the destructive-migration fence from the framework-neutral contract, without coupling the CLI to iron's database layer.
- [ ] Port the reload journal and expose it through `hotreload status` and the status endpoint.
- [x] Port the drain bound and in-flight request accounting; stop a timed-out host with a clear exit code instead of hanging forever.
- [ ] Port the generation cap and Unix restart supervisor behavior (coordinate with R10) and show loaded generations and cap in status.
- [x] Keep all safeguards optional or default-safe so a simple `hotreload --manifest ... --package ...` keeps working.
- [x] Add integration tests for each safeguard and document the CLI flags and status fields.

**Exit checks:** Each of the six requested safeguards has a test that shows its pass and fail path; a simple worker still reloads with default flags; `HOT_RELOAD_ADOPTION.md` documents the safe path.

**Touch points:** `crates/hotreload-cli/src/main.rs`, `crates/hotreload/src/**`, `crates/hotreload-axum/src/live.rs`, `HOT_RELOAD.md`, `HOT_RELOAD_ADOPTION.md`, hotspike references.

---

## R05 — Add an optional worker manifest

**Label:** New. **Value rank:** 5. **Size:** L.

**Why:** Iron-only safety features should become a contract every adapter can use. A small manifest lets the host warn on removed routes, run a safe health check and fill the browser client's `status.paths`.

**Tasks:**

- [x] Define a versioned JSON manifest schema with `routes` (method and path), `health` (read-only path and method), `migrations` (names), and `capabilities` (flags such as stream, styles, cancellation).
- [x] Add a small export macro or ABI function so a worker can publish its manifest as a JSON block from a Rust, C, Ruby or other cdylib (coordinate with R09).
- [x] Validate the manifest on load: reject malformed JSON, duplicate routes, invalid paths, non-read-only health methods and unknown schema versions with a named error.
- [x] Compare the new manifest with the serving generation: warn on removed routes and methods; keep the warning non-fatal unless a strict policy is enabled.
- [x] Use the health path for the pre-swap health gate instead of a host-configured hard-coded route when present (coordinate with R04).
- [x] Fill `status.paths` from manifest routes so the existing `skipForRoute` browser behavior works for every adapter.
- [ ] Record migration names with the journal and report them in status (coordinate with R04 and R12).
- [ ] Add fixtures for Axum, Hyper/Tower and C; document the field semantics and fallback when no manifest exists.
- [x] Keep the manifest optional so existing workers do not break.

**Exit checks:** A worker with a manifest gets route-removal warnings, a manifest health check and populated `status.paths`; a worker without one still works; malformed manifests produce named errors.

**Touch points:** `crates/hotreload/src/**`, `crates/hotreload-cli/src/main.rs`, adapter macros, `crates/hotreload-axum/src/live.rs`, examples, `HOT_RELOAD_ADOPTION.md`.

---

## R06 — Use a short test window and automatic rollback after a swap

**Label:** New. **Value rank:** 6. **Size:** L.

**Why:** A worker can load and pass one health check, then fail on a real route. Keep the old generation ready for the first few requests or seconds. If the new generation panics or returns 5xx, swap back and mark it bad.

**Tasks:**

- [x] Add a policy for a post-swap test window: number of requests, time, or both; make it opt-in with safe defaults.
- [x] Keep the old generation pinned and ready during the window instead of moving it straight to draining.
- [x] Route new requests to the candidate during the window; count responses, panics and 5xx results.
- [x] Atomically swap back to the old generation on the first panic or 5xx (or configured threshold), mark the candidate `Bad`/quarantined, and journal the rollback reason.
- [x] On window success, retire the old generation through the normal drain/unload path.
- [x] Define behavior for in-flight requests, streams and cancellation during rollback; a request keeps its generation, and rollback never unloads a pinned one.
- [x] Show the test window state, candidate health and rollback count in status and the CLI.
- [x] Test success expiry, single 5xx rollback, panic rollback, repeated rollback, rollback during a pinned request, and interaction with canary promote/rollback.
- [x] Document that a panic contract is bounded by the host's capture rules (a foreign abort still needs the supervisor).

**Exit checks:** A candidate that returns 5xx or panics on a test request is swapped out automatically; the old generation serves again; the journal explains why.

**Touch points:** `crates/hotreload/src/{reloader,loader}.rs`, `crates/hotreload-cli/src/main.rs`, `crates/iron-cli/src/dev/refresh.rs`, status/journal schema, docs.

---

## R07 — Patch template shape changes in place

**Label:** New. **Value rank:** 7. **Size:** L.

**Why:** The live client patches text and attributes when the DOM shape matches. Today it reloads on `shape-changed` and `template-changed`. Small template edits such as a new conditional block still reload the page and lose page state.

**Tasks:**

- [x] Inventory the current patch algorithm in `live.js`: matching path, text/attribute rules, head handling, template fallback and the exact reload reasons.
- [x] Add a keyed DOM diff for node insertion, removal and reordering on matched body elements while preserving existing text and attribute patches.
- [x] Define a safe key/identity rule for repeated elements; reload when node identity is ambiguous.
- [x] Keep the reload fallback for unclear diffs, scripts, inline-style CSP cases, `template-changed` and `shape-changed` cases that cannot be matched safely.
- [x] Preserve focus, selection, form values, scroll position and the open EventSource when patching in place.
- [x] Keep one stylesheet link per source and do not disturb the existing stylesheet load/removal sequence.
- [x] Add tests in `live_client.test.mjs` for insert, remove, reorder, nested conditional, template change, ambiguous keys and fallback reload.
- [ ] Add a browser-gate fixture for a conditional block and a reordered list; assert page state survives and no duplicate nodes remain.
- [x] Document the new patch capability and remaining reload reasons in `HOT_RELOAD.md`.

**Exit checks:** Insert/remove/reorder templates patch in place with preserved page state; ambiguous changes reload; every existing patch/style test still passes.

**Touch points:** `crates/hotreload-axum/src/live.js`, `crates/hotreload-axum/tests/live_client.test.mjs`, browser-gate fixtures, `HOT_RELOAD.md`.

---

## R08 — Add stream cancellation, then finish streaming

**Label:** Open. **Value rank:** 8. **Size:** XL.

**Why:** A silent stream can keep its generation and memory alive. Cancellation makes reload drain predictable. After cancellation, streaming still needs request bodies and full-duplex WebSockets.

**Tasks:**

- [x] Add a cancel handle/token to the dispatch call so the host can cancel a worker call when the client drops or a reload drain deadline approaches.
- [ ] Propagate cancellation through the host call guard, worker adapter and request future; count the request as unpinned only after the worker stops.
- [x] Expose a worker-visible cancellation signal for adapters that can cooperate; document the best-effort fallback for workers that cannot.
- [ ] Test dropped client, client disconnect during a slow handler, blocked reload drain, timeout and cancellation of a streamed response.
- [ ] Add a status/journal field for canceled in-flight calls and assert that a canceled call cannot unload a generation early.
- [x] Add streamed request bodies to the protocol with size limits, backpressure and error mapping.
- [x] Add full-duplex WebSocket support with frame/control messages, close handshake, backpressure and generation pinning for the socket lifetime.
- [x] Update protocol compatibility/version rules for v1/v2/v3 and document which versions support cancellation, request bodies and WebSockets.
- [ ] Extend tests/fixtures for Axum, iron, Tower/Hyper and C; coordinate with R09 test kit.

**Exit checks:** A dropped client or drain deadline cancels the worker call and releases its pin; streamed request bodies and a bidirectional WebSocket exchange pass on the fixture workers.

**Touch points:** `crates/hotreload/src/protocol.rs`, host/CLI dispatch, adapter crates, `crates/hotreload-axum/src/**`, examples/C worker, `HOT_RELOAD.md`, docs.

---

## R09 — Ship a shared worker test kit

**Label:** New. **Value rank:** 9. **Size:** XL.

**Why:** "Any language" is a product claim. A shared black-box kit turns it into a checked contract for every adapter.

**Tasks:**

- [x] Define the kit contract and command line: load one worker cdylib/artifact, run protocol checks, print a readable report, return clear exit codes.
- [x] Check ABI export/version and manifest compatibility (coordinate with R05).
- [x] Check protocol v1 and v2 behavior: handler call, load/warm/unload lifecycle, error mapping, stream start/chunk/end/error and status reporting.
- [x] Check stream rules: bounded frames, backpressure, cancel, early drop, panic/error path and no use-after-unload.
- [x] Check warm and shutdown hooks, panic handling policy and documented limits; distinguish catchable panic from abort.
- [x] Check artifact/worker size limits and report sizes against documented budgets.
- [x] Run the kit for the six named targets: Axum, iron, Tower/Hyper, C, Ruby and Laravel; add Go later when the Go host is ready.
- [x] Add the kit to CI for the in-repo fixtures and publish a compatibility table for external languages.
- [x] Document how an adapter author runs the kit locally and what counts as passing.

**Exit checks:** One command runs the kit for all six in-repo workers; each reports pass/fail with protocol and size evidence; the results table is linked from the docs.

**Touch points:** new tool/crate (or existing conformance tooling), `examples/hot-reload/**`, C/Ruby/Laravel fixtures, CI workflow, `HOT_RELOAD_ADOPTION.md`, `HOSTS.md`.

---

## R10 — Bring the fast path and unload check to Linux and macOS

**Label:** Open + New. **Value rank:** 10. **Size:** XL.

**Why:** The thin-plugin and guarded hot-slice fast path is built for Windows GNU. Hotspike notes show old images can stay mapped on Unix. The doctrine says one contract for every host, and the headline latency is a Windows number only.

**Tasks:**

- [x] Audit the persistent thin-plugin and guarded hot-slice code paths for Windows-only APIs, PE loading, COFF parsing and GNU assumptions.
- [x] Choose the Unix fast-path design: port the thin plugin, port the guarded hot slice, or declare a supported fallback with a measured gap; record the decision.
- [x] Add the generation cap and restart path for Unix in the generic host (port the hotspike behavior, coordinate with R04).
- [ ] Add a real unload check on Linux and macOS: show whether old images are unmapped, or show mapped image count/RSS growth and the restart bound behind the documented limit.
- [ ] Measure fast-path latency on Linux x86_64 and macOS arm64 with the same harness and budgets used for Windows; record commit, machine and raw trials.
- [x] Expand CI from the short hotspike profile to a bounded soak with the cap and unload assertions; state the exact reload count.
- [x] Update `HOT_RELOAD.md`, `PERFORMANCE_BUDGET.md` and the doctrine so Windows is not presented as the only number.

**Exit checks:** Linux and macOS have recorded fast-path latency, generation-cap behavior and unload evidence; docs name the remaining gap and no longer imply Windows-only parity.

**Touch points:** `crates/hotreload/**`, `crates/iron-cli/src/dev/**`, `crates/hotreload-cli/**`, `benchmarks/reload/**`, `PERFORMANCE_BUDGET.md`, `HOT_RELOAD.md`, CI workflows.

---

## R11 — Fuzz the browser client as a state machine

**Label:** New. **Value rank:** 11. **Size:** L.

**Why:** Recent fixes are races. Example tests cover paths, not arbitrary interleavings.

**Tasks:**

- [x] Separate the browser client's decision/state logic from DOM side effects, or build a fake DOM/fetch/EventSource/timer harness around the shipped client code.
- [x] Write a seeded generator for random event sequences: status events, generation changes, timer ticks, fetch successes/failures/delays, stylesheet load/error, DOM shape and template changes.
- [x] Check the invariants: one source has at most one stylesheet link; one generation causes at most one full reload; a successful update clears the error overlay; a stale fetch response is dropped; no old stylesheet is removed before its replacement is ready.
- [x] Assert that every reload reports one valid reason and that overlay/clear transitions do not lose a fresh error.
- [x] Minimize and save failing seeds as regression cases; make the seed replayable by one command.
- [x] Add the fuzz/randomized test to the Bun test gate and the browser gate; measure a bounded runtime.
- [x] Record the explored event domain and known limits (real browser layout and CSP not modeled by the fake DOM).

**Exit checks:** A bounded randomized Bun run passes in CI; seeded failures reproduce deterministically; the recent stylesheet/burst fixes have regression seeds.

**Touch points:** `crates/hotreload-axum/src/live.js`, `crates/hotreload-axum/tests/live_client.test.mjs`, new fuzz/state test file, browser-gate scripts, `HOT_RELOAD.md`.

---

## R12 — Tag traces with the generation and replay the last request

**Label:** New. **Value rank:** 12. **Size:** L.

**Why:** The doctrine says "replay the last request and compare the time". This closes the loop between hot reload and trace.

**Tasks:**

- [x] Add the serving generation identity to trace events and response metadata/headers (define the field names and schema version in `TRACE.md`).
- [x] Thread generation through the host dispatch path, iron middleware, Axum/Hyper adapter and trace emitter; keep it present for failures and canceled requests.
- [x] Record a bounded last-request entry per generation: method, path, status, time, body/fixture reference and generation.
- [x] Add a replay command/operation that sends the last safe request again after a swap and compares status, elapsed time and route identity.
- [ ] Show status, time and route diff in `iron status`/`hotreload status`, the status JSON and the dev MCP tools; use the manifest/route fingerprint from R05/R04 for route names.
- [x] Redact or omit sensitive request data in the recorded entry; document replay safety and loopback guards.
- [x] Add tests for generation tagging, replay before/after swap, route diff, failed replay and stale-generation rejection.
- [ ] Update `TRACE.md`, `HOT_RELOAD.md` and `DEV_MCP.md` with the fields and command examples.

**Exit checks:** A swapped generation has tagged traces; replaying the last request shows status/time/route differences in at least the CLI and status JSON.

**Touch points:** `crates/iron-trace/**`, `crates/iron/src/middleware/trace.rs`, `crates/iron/src/server.rs`, host dispatch/status, CLI/MCP, `TRACE.md`, `HOT_RELOAD.md`, `DEV_MCP.md`.

---

## R13 — Give artifacts a stable identity and catch in-place rewrites

**Label:** New. **Value rank:** 13. **Size:** M.

**Why:** `DefaultHasher` is not promised across Rust versions. An in-place rewrite can change loaded bytes without a warning.

**Current state:** `crates/hotreload/src/staging.rs` uses `DefaultHasher` for the artifact signature. The watcher already has a fixed hash. Staging hard-links first and falls back to copy; it does not compare size, mtime and inode around staging.

**Tasks:**

- [x] Define one fixed, documented artifact hash (the same primitive the watcher uses) and replace `DefaultHasher` in staging.
- [x] Include artifact identity in status and in a response header/field; record it in the reload journal.
- [x] Snapshot size, modification time and inode/device before staging and read them again after staging and on load; define what each comparison means on Windows and Unix.
- [x] On Unix, detect an in-place rewrite of the source artifact (same path, changed bytes or metadata) and either re-stage a copied snapshot or return a named error such as `artifact-changed-in-place`.
- [x] Keep the hard-link fast path when the artifact is stable; copy fallback must not share mutable bytes with an external builder.
- [ ] Add cross-platform tests for stable stage, changed size, changed mtime, same-size rewrite and inode change; run on Linux, macOS and Windows.
- [x] Update status/docs and the adoption checklist with the identity field and rewrite policy.

**Exit checks:** Artifact identity is the same across Rust versions and appears in status; an in-place rewrite is detected and never serves unknown bytes.

**Touch points:** `crates/hotreload/src/staging.rs`, `crates/hotreload/src/watch.rs`, `crates/hotreload/src/builder.rs`, loader/reloader/status, `HOT_RELOAD.md`, tests.

---

## R14 — Close the adoption loop: `hotreload.toml`, scaffold, two external adopters

**Label:** Open. **Value rank:** later. **Size:** XL.

**Why:** `HOT_RELOAD_ADOPTION.md` says the guide and two in-repo fixtures exist, but no external project has adopted the generic host. H17 still needs two external repos.

**Tasks:**

- [x] Design and implement `hotreload.toml`: manifest/package, watch paths, refresh/CSS paths, health path, build command, port/host defaults, timeouts and generation limits; define precedence with CLI flags.
- [x] Add config validation with named errors and a `--config`/auto-discovery rule.
- [x] Add a generated-project scaffold or `hotreload init` flow that creates the config, worker cdylib skeleton and a smoke test.
- [x] Update `HOT_RELOAD_ADOPTION.md` with a minimal config example and a one-command start.
- [ ] Recruit and document two external projects; each must publish its worker manifest/command, CI job that builds two generations and proves the swap, and a link to the job.
- [ ] Record both adopters and the exact evidence in the H17/board entry; remove "No external repository is listed yet" only after both links exist.
- [x] Keep in-repo Axum and Hyper/Tower fixtures as adapter templates, not as external-adoption evidence.

**Exit checks:** `hotreload.toml` works for an in-repo fixture; the scaffold boots and reloads; two external repos publish live swap CI evidence.

**Touch points:** `crates/hotreload-cli/**`, new scaffold/generator, `examples/hot-reload/**`, `HOT_RELOAD_ADOPTION.md`, board/KANBAN entry.

---

## R15 — Aggregate the browser reload reasons already reported

**Label:** New. **Value rank:** later. **Size:** S/M.

**Why:** `/__hotreload/report` already collects a validated reason and generation, but the server keeps only the last report. The team cannot see which full-reload causes to remove.

**Tasks:**

- [x] Aggregate reports by reason and generation in `live.rs` (counts, first/last seen, bounded window or ring), using the existing reason allowlist.
- [x] Expose the aggregate in the status JSON and `hotreload-reports` CLI; keep the last report as `last_reload_report`. There is no `iron status` command or dev MCP server in this tree, so those surfaces remain open.
- [x] Add a reset/clear operation with a documented scope and no persistence of URLs or user data.
- [x] Test aggregation, invalid reason rejection, cap/size limits, reset and concurrent reports.
- [x] Document the reason list and a small loop for reviewing top full-reload causes (coordinate with R07).

**Exit checks:** Status shows counts per reason; an unknown reason is rejected; tests cover reset and bounds; docs list the current reload causes.

**Touch points:** `crates/hotreload-axum/src/live.rs`, status JSON/CLI, `crates/iron-cli/src/dev/refresh.rs`, `HOT_RELOAD.md`, tests.

---

## R16 — Move pure decision rules into a dependency-free crate

**Label:** New. **Value rank:** later. **Size:** L.

**Why:** Small pure rules should be cheap to prove and shared with a Go host. The current Kani harnesses pull in allocators and large standard-library code for simple decision tables.

**Tasks:**

- [x] Inventory the pure decision rules used by contracts: money arithmetic/allocation, state transitions, guard limits/rate math, i18n plural rules, hotreload load/swap/stream/sweep decisions, and the `changePlan` table.
- [x] Create a small dependency-free crate (no allocator or I/O; fixed-size values and slices) for those rules, or a core submodule per family with one facade.
- [x] Move or wrap the existing public `spec` views behind re-exports so current tests and callers keep working.
- [ ] Point Kani harnesses and AnTT/shared fixtures at the new crate; measure proof wall time and memory before/after. Harnesses and shared fixtures now point at `iron-rules`; proof run and measurements remain open because Kani is not installed on the Windows host.
- [x] Export deterministic fixtures or a small table for the Go host and the JS comparison, without coupling the crate to Go.
- [x] Keep contract-mutation checks on the production wrappers and add a check that the pure crate has no forbidden dependencies.
- [x] Document ownership and the rule that a pure rule lives in one place, not copied into every host.

**Exit checks:** Kani proofs run on the dependency-free crate with measured faster bounds; existing public behavior and mutation tests stay green; the Go host can consume the same fixtures.

**Touch points:** new crate/module, `crates/iron-{money,state,guard,i18n}` spec modules, `crates/hotreload/src/spec.rs`, `verification/kani/**`, `verification/antt/**`, Go host fixtures.

---

## Cross-card dependency notes

- **R16 first or alongside R01/R02/R03.** The proof work is much cheaper once pure rules live without allocation and std heaviness.
- **R05 before R06, R12 and R14.** The manifest supplies routes, health path and migrations; rollback, route diffs and adoption reuse it.
- **R04 before R02, R06, R08, R10, R12 and R13.** The generic host needs the journal, pin accounting, status schema and generation cap.
- **R07 and R11 together.** New patch cases add reload reasons and state-machine branches; the fuzzer should exercise the new shape diff and stylesheet rules.
- **R08 cancellation before streamed request bodies and WebSockets.** Cancellation defines the lifetime and drain contract the new stream shapes must obey.
- **R10 and R04 share the Unix generation cap and restart supervisor.** Do not implement two different caps.
- **R03 and R07 share `live.js`.** Update the shared `changePlan` fixture and AnTT model whenever the table changes.
- **R15 follows R07.** Aggregate the new reload reasons once the shape-patch reasons are stable.

## Definition of done for the whole roadmap

A card is done only when:

1. The implementation is in the named owner files and the smallest focused check passes.
2. The acceptance command and its exit code are recorded in the right results file.
3. The docs name the real scope and limits; a passing bounded test is not described as a whole-system proof.
4. Any new dependency has a stated reason.
5. No claim says "all hosts" or "any language" until the worker test kit and platform evidence support it.
