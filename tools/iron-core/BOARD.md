# Iron × Codefield · implementation board

[Spec](SPEC.md) · [Runbook](README.md) · [Existing framework backlog](../../PORTING.md)

Each row is a card. IDs survive reordering. Move from **Ready** to **Active** to **Verified** only with the listed evidence. **Next** cards wait for dependencies. Partial coverage stays active. The initial batch crosses all six phases.

## 1 · Universal algorithms

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| A01 | Active | Typed IR v1, Ruby Prism adapter, spans, deterministic interpreter | — | Empty, mixed sign and nested expression fixtures preserve order and type errors identify a line |
| A02 | Active | Pseudocode authoring and round trip | A01 | Edit one comparison, reparse, observe changed result, reject malformed syntax |
| A03 | Active | Rust, Python, Go and Ruby generation | A01 | Run identical vectors on real targets, check errors and source mapping |
| A04 | Next | Python, Rust and Go input parsers, consolidate Codefield JS, C++, C#, Java, Crystal | A02 | Translate each fixture both ways with no implicit JS fallback |
| A05 | Next | Strings, maps, sets, arrays, recursion, functions, multiple arguments | A01 | Test Unicode, aliasing, hashes, nil and exception order with parity fixtures |
| A06 | Next | Differential fuzzing, proof rules, compatibility matrix and performance budgets | A03 | Minimize a seeded mismatch, publish tested domains and measurements |

## 2 · Codefield intelligence

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| B01 | Active | Shared editor, source jumps, value history, forward and reverse stepping | A01 | Select a loop iteration and inspect accumulator and source without prints |
| B02 | Active | Source diagnostics and concise failure display | A01 | Invalid syntax and unsupported methods show reason and location |
| B03 | Next | Universal Method Explorer, before/after, lazy or mutating flags, costs and equivalents | A05 | Hover a cross-language operation and compare original and changed values |
| B04 | Next | Beginner, developer and raw diagnostics, ownership analysis, suggested fix previews | B02 | Follow a mismatched type to origin and preview a reversible fix |
| B05 | Next | Branch, object, allocation, recursion and alias graphs, forked replay | B01,A05 | Replay two inputs side by side and stop at external effects |
| B06 | Next | LeetCode approach detection, hints, milestones and mastery across languages | B03 | Two Sum brute force and hash paths earn distinct milestones and independent test results |

## 3 · Native Ruby

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| C01 | Active | Ahead-of-time Rust compilation and live comparison | A03 | Compare Ruby, interpreter and rustc binaries and surface divergence |
| C02 | Next | Portable, native and compatible profiles with boundary manifests | C01 | Unsupported calls cannot enter strict builds, compatible retains Ruby explicitly |
| C03 | Next | Gradual types, specialization and runtime helpers | C02 | Check big integers, blocks, encoding, dispatch, exceptions and object identity against Ruby |
| C04 | Next | Native source maps, incremental builds and benchmark reports | C01 | Generated failure jumps to Ruby, cold and warm timing kept separate |

## 4 · Iron web framework

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| D01 | Active | Compile Ruby logic behind an actual Iron route | C01 | Real HTTP GET with mixed signs returns expected JSON and malformed data returns 400 |
| D02 | Next | Ruby DSL for routes, controllers, filters and middleware | D01 | Generate nested resources and verify controller ordering and error responses |
| D03 | Next | ORM, associations, schema, validations, callbacks and migrations | D02 | Persist a relation, reject invalid data, roll back migration against Iron adapters |
| D04 | Next | Templates, auth, sessions, CSRF, background jobs, WebSockets, API docs | D02 | Exercise full signed-in CRUD, queued work and stream updates |
| D05 | Next | Development reload and native deployment | D03,D04 | Reload a changed route and smoke test standalone release without Node or Ruby |

## 5 · Rails compatibility

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| E01 | Active | Read-only Rails importer and migration report | A01 | Separate eligible service, runtime-dependent model, routes and gems. Never execute source |
| E02 | Next | Rack handoff and isolated Ruby worker lifecycle | E01,D01 | Forward an unsupported route with cookies, timeouts and bounded concurrency |
| E03 | Next | Generate native extensions and compatibility wrappers | E02 | Call a generated Rust method from Rails and preserve errors and values |
| E04 | Next | Shadow comparison, migration dashboard and rollback | E03 | Replay safe recorded requests, detect mismatch, disable new path without double writes |
| E05 | Next | Dependency, view, callback and autoload compatibility | E04 | Run selected real Rails projects and publish supported versions and blockers |

## 6 · Language-independent creation

| ID | State | Work | Needs | Acceptance test |
|---|---|---|---|---|
| F01 | Active | Simultaneous target views and mapped source without losing drafts | A03 | Switch targets while retaining input, trace and original Ruby |
| F02 | Next | Bidirectional editing and language switching mid-solution | A04 | Reconcile edits and preserve comments, breakpoints and progress |
| F03 | Next | Block, touch and deterministic voice editing | A05 | Speak filter, square and sum, change a block, undo, verify emitted code without AI |
| F04 | Next | Universal package manifest, library wrappers, binaries, gems, Python, JS, HTTP, WASM and mobile exports | C02 | Call one package through each binding and verify types and error contracts |
| F05 | Next | Profile-guided optimization and recommendation UI | C04,E04 | Benchmark candidate, verify outputs, reject slowdown and revert |
| F06 | Next | Collaborative editing across languages and optional AI suggestions | F02 | Resolve concurrent edits without losing operations and require confirmation before AI changes |
