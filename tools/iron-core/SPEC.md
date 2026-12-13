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
