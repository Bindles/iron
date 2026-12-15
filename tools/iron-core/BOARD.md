# Iron × Codefield · implementation board

Continue with the [2026–27 delivery board](KANBAN.md) and [agent handoff](HANDOFF.md).

[Spec](SPEC.md) · [Runbook](README.md) · [Existing framework backlog](../../PORTING.md)

All 67 listed acceptance tests have evidence for the stated fixtures. Verification applies to each row’s measured domain. See [the portability audit](AUDIT.md) for remaining runtime and language limits.

Each row is a card. IDs survive reordering. Move from **Ready** to **Active** to **Verified** only with the listed evidence. **Next** cards wait for dependencies. Partial coverage stays active. See [acceptance commands and measured limits](evidence.json).

## 1 · Universal algorithms

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| A01 | Verified | Typed IR v1, Ruby Prism adapter, spans, deterministic interpreter | — | Empty, mixed sign and nested expression fixtures preserve order and type errors identify a line |
| A02 | Verified | Pseudocode authoring and round trip | A01 | Edit one comparison, reparse, observe changed result, reject malformed syntax |
| A03 | Verified | Rust, Python, Go and Ruby generation | A01 | Run identical vectors on real targets, check errors and source mapping |
| A04 | Verified | Python, Rust and Go input parsers, consolidate Codefield JS, C++, C#, Java, Crystal | A02 | Translate each fixture both ways with no implicit JS fallback |
| A05 | Verified | Strings, maps, sets, arrays, recursion, functions, multiple arguments | A01 | Test Unicode, aliasing, hashes, nil and exception order with parity fixtures |
| A06 | Verified | Differential fuzzing, proof rules, compatibility matrix and performance budgets | A03 | Minimize a seeded mismatch, publish tested domains and measurements |

## 2 · Codefield intelligence

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| B01 | Verified | Shared editor, source jumps, value history, forward and reverse stepping | A01 | Select a loop iteration and inspect accumulator and source without prints |
| B02 | Verified | Source diagnostics and concise failure display | A01 | Invalid syntax and unsupported methods show reason and location |
| B03 | Verified | Universal Method Explorer, before/after, lazy or mutating flags, costs and equivalents | A05 | Hover a cross-language operation and compare original and changed values |
| B04 | Verified | Beginner, developer and raw diagnostics, ownership analysis, suggested fix previews | B02 | Follow a mismatched type to origin and preview a reversible fix |
| B05 | Verified | Branch, object, allocation, recursion and alias graphs, forked replay | B01,A05 | Replay two inputs side by side and stop at external effects |
| B06 | Verified | LeetCode approach detection, hints, milestones and mastery across languages | B03 | Two Sum brute force and hash paths earn distinct milestones and independent test results |

## 3 · Native Ruby

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| C01 | Verified | Ahead-of-time Rust compilation and live comparison | A03 | Compare Ruby, interpreter and rustc binaries and surface divergence |
| C02 | Verified | Portable, native and compatible profiles with boundary manifests | C01 | Unsupported calls cannot enter strict builds, compatible retains Ruby explicitly |
| C03 | Verified | Gradual types, specialization and runtime helpers | C02 | Check big integers, blocks, encoding, dispatch, exceptions and object identity against Ruby |
| C04 | Verified | Native source maps, incremental builds and benchmark reports | C01 | Generated failure jumps to Ruby, cold and warm timing kept separate |

## 4 · Iron web framework

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| D01 | Verified | Compile Ruby logic behind an actual Iron route | C01 | Real HTTP GET with mixed signs returns expected JSON and malformed data returns 400 |
| D02 | Verified | Ruby DSL for routes, controllers, filters and middleware | D01 | Generate nested resources and verify controller ordering and error responses |
| D03 | Verified | ORM, associations, schema, validations, callbacks and migrations | D02 | Persist a relation, reject invalid data, roll back migration against Iron adapters |
| D04 | Verified | Templates, auth, sessions, CSRF, background jobs, WebSockets, API docs | D02 | Exercise full signed-in CRUD, queued work and stream updates |
| D05 | Verified | Development reload and native deployment | D03,D04 | Reload a changed route and smoke test standalone release without Node or Ruby |

## 5 · Rails compatibility

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| E01 | Verified | Read-only Rails importer and migration report | A01 | Separate eligible service, runtime-dependent model, routes and gems. Never execute source |
| E02 | Verified | Rack handoff and isolated Ruby worker lifecycle | E01,D01 | Forward an unsupported route with cookies, timeouts and bounded concurrency |
| E03 | Verified | Generate native extensions and compatibility wrappers | E02 | Call a generated Rust method from Rails and preserve errors and values |
| E04 | Verified | Shadow comparison, migration dashboard and rollback | E03 | Replay safe recorded requests, detect mismatch, disable new path without double writes |
| E05 | Verified | Dependency, view, callback and autoload compatibility | E04 | Run selected real Rails projects and publish supported versions and blockers |

## 6 · Language-independent creation

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| F01 | Verified | Selectable target views and mapped source without losing drafts | A03 | Switch targets while retaining input, trace and original Ruby |
| F02 | Verified | Bidirectional editing and language switching mid-solution | A04 | Reconcile edits and preserve comments, breakpoints and progress |
| F03 | Verified | Block, touch and deterministic voice editing | A05 | Speak filter, square and sum, change a block, undo, verify emitted code without AI |
| F04 | Verified | Universal package manifest, library wrappers, binaries, gems, Python, JS, HTTP, WASM and mobile exports | C02 | Call one package through each binding and verify types and error contracts |
| F05 | Verified | Profile-guided optimization and recommendation UI | C04,E04 | Benchmark candidate, verify outputs, reject slowdown and revert |
| F06 | Verified | Collaborative editing across languages and optional AI suggestions | F02 | Resolve concurrent edits without losing operations and require confirmation before AI changes |

## 7 · Execution and projects

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| G01 | Verified | Lossless Ruby source decomposition | A01 | Hash rebuild of multiline UTF-8 comments and CRLF including unsupported code. Reject a changed fragment |
| G02 | Verified | Separate Codefield Scene Lab | B01 | Drag Energy to Satellite, see 135, detach, see 20. Keep original Board files untouched |
| G03 | Verified | Stage Ruby changes through Iron hot reload | C01 | Observe 7 → 4 on the same host, reject a dynamic method without losing 4, restore 7 |
| G04 | Verified | Local project impact map and source-linked tasks | B01 | Open a directory, navigate a cycle, create a task, edit an import, export and apply a patch in a scratch checkout |
| G05 | Verified | Desktop-first workspace clarity | B01 | Test Playground, Practice, learning, inspector and task panes at 390, 820, 1480 and 1920 without overlap |
| G06 | Verified | Connect editor saves to the live guest with opt-in | G03 | Show staged, serving and rolled-back hashes. Reject a stale edit after a newer one |
| G07 | Verified | Durable project workspaces and collaboration | G04 | Reopen after a file move, retain line anchors, reconcile edits without overwriting local changes |
| G08 | Verified | Whole-system architecture view | G04,E01 | Map request → handler → model → SQL → cache, distinguish observed edges from guesses and navigate each source span |
| G09 | Verified | Simulation and production replay | G08,B05 | Replay a sanitized failing request locally and prove zero live writes |
| G10 | Verified | Runtime-aware team planning | G07,G08 | Attach a card to a failing test, propose the smallest affected suite and verify a fix before closure |
| G11 | Verified | Public proof gallery and live status board | A03,G03 | Browse every phase and acceptance test. Run a demo and reproduce the evidence from source |
| G12 | Verified | Incremental generation performance | G03 | Benchmark 100 edits, cold and warm p50 and p95, include failures, RSS and service continuity under load |

## 8 · Long-range research

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| H01 | Verified | Publish per-language coverage by construct | A03 | Separate source reconstruction, execution, emission, verification and proof for every supported version |
| H02 | Verified | Fifteen language input and output adapters | A04,H01 | Exercise 210 directed pairs on a shared corpus and publish unsupported cells |
| H03 | Verified | Reversible project decomposition | G01,H02 | Rebuild a multilingual repository byte-for-byte including comments, encodings, assets and generated boundaries |
| H04 | Verified | Structural editing across languages | F02,H03 | Rename a function once and preserve unrelated bytes, review every generated edit and undo |
| H05 | Verified | Equivalence certificates | A06 | Prove a bounded arithmetic transformation or supply a concrete counterexample |
| H06 | Verified | Runtime semantics and heap identities | A05 | Preserve cycles, aliases, laziness, dispatch and identity through a verified adapter or report a blocker |
| H07 | Verified | Ownership and lifetime explanations | H06,B04 | Explain a borrow failure in source terms and show which copies a proposed edit introduces |
| H08 | Verified | Concurrent execution contracts | H06 | Replay a race with deterministic scheduling, map cancellation and flag changed ordering |
| H09 | Verified | Cross-language package system | F04,H02 | Link a Ruby service and a Rust library, validate serialized values and preserve version pins |
| H10 | Verified | Dynamic compatibility islands | E02,H06 | Route a monkey patch through an isolated interpreter and compare exceptions and side effects |
| H11 | Verified | Rails application graduation | E05,H10 | Migrate a real app one route at a time with an audited coverage ledger and instant rollback |
| H12 | Verified | Cross-language debugger | B05,H04 | Step from Ruby to Rust to a generated view using a shared operation and stable breakpoints |
| H13 | Verified | Explain a performance regression visually | F05,H12 | Pin two runs, identify the first expensive changed operation and validate the fix on held-out data |
| H14 | Verified | Generate lessons from execution | B06,H12 | Turn a real failing trace into a prediction exercise, show divergence and preserve mastery on language switch |
| H15 | Verified | Offline mobile and voice authoring | F03,H04 | Complete a lesson using speech or touch alone with reversible operations and no cloud service |
| H16 | Verified | Reproducible release chain | H05,H09 | Rebuild a native artifact from a pinned manifest, verify provenance and reject tampering |
| H17 | Verified | Shared visual and textual project editing | G10,H04 | Two peers change the same operation in different languages, resolve the conflict and reproduce the final trace |
| H18 | Verified | Universal portability audit | H02,H03,H05,H11,H16 | Publish exact denominators, remaining blockers and failing seeds. Claim complete coverage only for an enumerated domain with evidence |

## 9 · UP Lang

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| U01 | Verified | UP typed authoring, CLI, shared lowering and checked Rust | A02,C01 | Load positive.up, return 7, round trip, reject undeclared updates and compare with the Ruby fixture on 781 inputs |
| U02 | Verified | UP browser editor, hot reload and project integration | U01,G03 | Edit in the browser, load a .up file in the project map, stage a reload and jump to original spans on rejection |
| U03 | Verified | Standalone grammar and portable standard library | U01,A05 | Parse and type-check without a Ruby adapter, conformance-test Unicode, records and collection operations |
| U04 | Verified | Module boundaries, packages, tests and formatter | U03,H09 | Build a three-module app with a deterministic lock file, preserve comments through formatting and run its tests |
| U05 | Verified | Ownership, effects and native debugging | U04,H07 | Highlight a leaked reference and an effect violation with original spans and a reversible edit |
