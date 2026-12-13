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

For 15 languages, separate pairwise translators would require 210 directed paths. A common IR needs 15 readers and 15 writers, plus runtime policies, library mappings, source preservation and evidence for every supported pair. The proposed matrix includes Ruby, pseudocode as a separate authoring surface, and 14 additional languages including Python, Rust, Go, JavaScript, TypeScript, C, C++, C#, Java, Elixir, Crystal, Kotlin, Swift and Lua. This is a target. Input support today covers the documented Ruby and pseudocode subset.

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

UP 0.1 · Typed authoring, lowering, interpretation and regeneration on the four methods. One finite-domain comparison with Ruby IR. Original comments are not reconstructed from regenerated source.

Pseudocode 1 · Input and output. Reparsed and interpreted on 144 cases. No lossless reconstruction or proof.

Rust 1.97.1 · Output and compiled execution on 144 cases. Checked arithmetic. No Rust input, lossless reconstruction or proof.

Go 1.27.4 and Python 3.14.7 · Output and execution on 144 cases per target. Require in-range intermediates. No input, lossless reconstruction or proof.

JavaScript, TypeScript, C, C++, C#, Java, Elixir, Crystal, Kotlin, Swift and Lua · Future Iron adapters. Existing Codefield editor features do not count as Iron verification.

## Performance evidence

100 distinct edits to the local demo guest with a warm host. Median 933 ms from writing the file to observing the matching response, p95 1,412 ms. A separate reader saw zero invalid responses in 2,190 probes. These results include process startup, native checks and polling. Cold host cost, server RSS and concurrent writers remain open.
