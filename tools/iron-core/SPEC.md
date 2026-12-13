# Iron Core · one program, many views

[Work board](BOARD.md) · [Iron doctrine](../../DOCTRINE.md) · [Rails porting ledger](../../PORTING.md) · [Framework manual](https://ironrails-vision-rhkd1q.freebuff.site/docs/readme)

## Why

A learner should be able to change languages midway through an algorithm and keep the reasoning, test cases and source intact. A Rails team should be able to move one expensive service into Iron while retaining a working deployment. Both need precise program semantics, readable diagnostics and a safe way back.

## Boundaries

* Iron Core owns source adapters, semantic analysis, versioned IR, interpretation, tracing, diagnostics, native generation and equivalence checks. Keep the authoring tool outside the web request path.
* Codefield owns editing, previews, accessible controls, learning, progression and collaboration. Each view consumes the same revision. Cancel or discard stale observations. Work offline without AI. Preserve original text and comments even when regenerating a view.
* Iron already owns application configuration, controllers, models, views, authentication, routing and the Tokio server. Generate small adapters against these APIs. Keep compiler dependencies out of deployed services. Track compatibility against the porting ledger and conformance fixtures.
* Rails inventory is read-only. Never boot a project for discovery. Dynamic constructs stay with the source runtime unless a supported translation is established. No silent approximation, guessed fallback, or unrequested execution.

## Contract

A compilation unit has a language and version, original source, source spans, symbol identities, input/output contracts, typed expressions, structured control flow, effects and stable operation IDs. Each generated view maps target spans to source operations. Replay records operation, iteration, state and outcome. Preserve order, mutation, aliasing, exception paths and evaluation count when adding new constructs. Pin source and target runtime versions in release evidence.

Portable admits only the intersection of specified operations. Native emits standalone code and rejects unsupported behavior. Compatible may keep a unit in Ruby with an explicit explanation and boundary contract. Outcomes are native, compatible, restricted or unsupported. Unsupported syntax and invalid inputs fail closed. A test match applies only to tested inputs. A proof claim requires a proof or exhaustive bounded domain. Never interpret a speedup as correctness evidence.

## First release experiment

One Ruby method, one integer array argument, scalar arithmetic, sequential iteration, comparisons, conditional updates and a final integer result. Inputs and intermediate values are checked. Use Prism for parsing, a small interpreter for replay, deterministic pseudocode for editing, and separate target emitters. Use the same method as a Rails service fixture, a compiled Iron endpoint and an editable Codefield example. Compare original Ruby, IR and compiled results. When a source feature has ambiguous semantics, reject it at its source span. No Ruby eval or arbitrary Rust input on the web route.

## Quality gates

1. Each operation needs a positive example, rejection cases and an independent reference outcome. Cover empty inputs, boundaries, negative division, non-ASCII spans, mutation, errors and effects as applicable. Retain minimized counterexamples.
2. Maintain provenance when moving between views. A generated-code error is a compiler issue unless reliably mapped back. Present short, developer and raw views with confidence and previewable fixes.
3. Keep interactive previews bounded and local. Measure cold start, edit-to-preview latency, memory and execution separately. Compile on request, outside Tokio workers. Limit source, time, output and concurrent builds. Do not run untrusted projects.
4. Require opt-in before side effects or code execution outside the portable language. Redact secrets in inventories, use explicit data contracts at runtime boundaries, test rollback before deployment, and isolate dynamic workers.
5. Ship each phase independently with docs, fixtures and a reproducible acceptance command. The long-term matrix includes Linux, macOS, Windows, browser, mobile and WebAssembly. A feature is available only for tested combinations.

## Platform target

For 15 languages, separate pairwise translators would require 210 directed paths. A common IR needs 15 readers and 15 writers, plus runtime policies, library mappings, source preservation and evidence for every supported pair. The tested matrix includes Ruby, pseudocode as a separate authoring surface, and 14 additional languages including Python, Rust, Go, JavaScript, TypeScript, C, C++, C#, Java, Elixir, Crystal, Kotlin, Swift and Lua. Version 1 accepts a closed grammar for each emitted language. Handwritten Ruby, Python, UP and pseudocode have additional source support. A recognized file extension alone provides no coverage guarantee.

## What complete means

Track independent denominators for source bytes round-tripped, syntax nodes understood, effects modeled, operations emitted, observed paths tested and domains proven. Record unknowns and skipped files. A stored fragment has no implied semantics. For arbitrary programs no general procedure can decide equivalence in every case. Pursue 100% inside versioned, explicitly bounded domains and retain the original runtime elsewhere.

## User journeys

1. A learner edits an algorithm, predicts the next branch, replays state, compares source and target, then practices the same concept in another language. Progress belongs to operations and evidence.
2. A developer imports a local project. The editor distinguishes static relationships from observed calls. A file edit surfaces dependent tests, a review task, a reversible patch and a replay. Dynamic dispatch stays unresolved until observed.
3. A Rails maintainer inventories a service, extracts one candidate, compares recorded inputs on both paths and stages a verified guest. The running host keeps the previous generation on rejection. Production cutover requires isolated effects, measured latency and rollback.
4. A team shares one program across source, graph, voice and scene views. Every edit identifies affected operations and a base revision. Conflicts require explicit resolution. A change is complete when the relevant tests and documentation match the shipped artifact.

## Release gates

The Markdown board is canonical. Each verified card needs a reproducible command or demonstration. The public board is a generated snapshot. Promote only observed behavior and label examples, simulated results, static guesses, local-only features and production support separately. Keep the original Board independent. A public site must never receive private project source or compile arbitrary native programs.

## Verified scope · 13 December 2026

The shared test corpus covers integer array iteration, integer addition and multiplication, a skipped branch, comparison, length, sum, scalar reads and writes, and a final scalar return. Inputs include empty arrays, negatives, repeated values and seeded mixed cases. Four methods × 36 vectors each. Unsupported constructs and invalid inputs are checked separately. Subtraction and the remaining comparison operators are implemented but do not have the same cross-target corpus coverage.

Ruby 4.0 WebAssembly with Prism 2.3.0 · Source input, fragment reconstruction for the Rails fixture, execution and emitted Ruby checked against 144 cases. The 781-case finite check compares IR results against UP on one pair of programs.

UP 0.2 · Standalone parsing, typed authoring, lowering, interpretation and regeneration on the four methods. One finite-domain comparison with Ruby IR. Original comments are not reconstructed from regenerated source.

Pseudocode 1 · Input and output. Reparsed and interpreted on 144 cases. No lossless reconstruction or proof.

## Translation matrix

The 15 adapters share Iron’s single-array integer contract. For every directed pair, each of four fixtures was emitted in the source language, parsed, emitted as pseudocode, parsed again, translated to target text and parsed for execution by Iron. All 210 pairs passed on 36 vectors per method, giving 30,240 comparisons. The build notes show the denominators. Blank cells are never counted as successes.

Ruby 4.0 WASM, Rust 1.97.1, Python 3.14.7, Go 1.27.4, JavaScript and TypeScript on Node 26.13.0, GCC and G++ 16.2.0, and C# on .NET 10 with SDK 11.0.101 each ran 144 cases. TypeScript execution strips types. This does not check its static type system. Integer inputs and intermediates must stay in range. Rust and the IR check integer arithmetic.

Java, Crystal, Kotlin, Swift, Elixir and Lua passed the source and IR checks. Execution on those six runtimes is unverified. The C function takes an explicit count. All callers must satisfy the input contract. The generated entry point is solve or Solve, independent of the authoring name.

JavaScript, TypeScript, Go and Rust also support a narrow handwritten loop grammar with one statement per line. The adapters accept the exact generated structure, including helpers, identifiers, two-space indentation and declaration forms. An additional Python reader accepts a single function with consistent space indentation, integer assignments, a for loop, comparisons, sum, len and a final return. Its positive-total fixture agreed with UP on 781 bounded inputs. Iron refuses unsupported syntax and ambiguous draft merges.

## Project and runtime boundaries

Source review files are local and opt-in. They contain task and edited file contents. A merge refuses ambiguous moves, ambiguous line anchors and overlapping edits. Project bundles preserve regular files, including binary assets and generated source, within explicit size limits. File permissions, empty directories, links, and Git history are outside this byte comparison.

Compatible mode identifies the Ruby boundary without launching it. An explicit trusted fixture test exercises a GET-only Rack-style interface in isolated Ruby WebAssembly workers. Cookies, exceptions, timeouts, concurrency, cyclic references, dispatch and lazy evaluation were tested there. The importer never executes a Rails application. The dedicated integration harness boots two bundled Rails apps. It checks the native calculation, per-route rollback, real SQL and cache events, callbacks, views and rejected overflows. Other Rails projects and database adapters remain unverified.

The Ruby route fixture binds the existing TotalController and its registered filters. Its generated read-only routes and API description are distinct from the framework’s existing blog, database, queue and WebSocket tests. A standalone Windows release served the compiled endpoint in a fresh directory.

## Performance evidence

Across 100 fresh debug host processes using cached Cargo artifacts, first matching HTTP response took 188 ms at p50 and 204 ms at p95. Across 100 distinct warm edits, staging took 251 and 266 ms and end-to-end took 1,135 and 1,200 ms. Four readers saw zero incorrect replies in 9,411 probes. The host’s sampled peak working set was 12,693,504 bytes. One writer only.

The native test mapped rustc E0599 to Ruby line 5. Fresh native sessions with incremental compilation enabled took 179.53 ms at the median for the first build and 255.08 ms for subsequent changed builds. Reusing the executable on a comment-only edit took 12.92 ms including input and process costs. These results describe this Windows machine and the small test fixture.
