# Write once, follow every operation

[Live example](https://bindles.github.io/iron-core/#showcase) · [UP](../../up/README.md) · [Measured limits](AUDIT.md)

## What the first milestone delivers

| Goal | Try it | Current scope |
|---|---|---|
| Start in one language and deliver another | Write Ruby, choose Edit UP and switch the output to Rust or Python | 15 generated grammars plus UP and pseudocode. Selected handwritten Ruby, Python, JavaScript, TypeScript, Go and Rust forms. |
| Reuse one program across views | Save UP. Reopen it and follow a mapped line back to the input. | A checked UP round trip guards the original lowering. Preserve the original source separately for comments and formatting. |
| Write Rust apps using Ruby | Choose Save Rust app. Compile score.rs with rustc. | A standalone checked command-line app, a sample HTTP service and pinned native bindings. |
| Get a result while Rust builds | Change the predicate and then change just the input. | Immediate interpreter result. Native verification after a typing pause on loopback. Public WebAssembly runs exact matches from 45 compiled variants. |
| Follow Rust errors in your own code | Choose Find an overflow. Switch the source language. | E0080 from a concrete operation follows all 17 views. The UP borrow example also maps E0515. Original syntax errors still belong to their reader. |
| Learn from execution | Step through the skipped branch, compare two inputs or predict a Two Sum failure. | Linked operation IDs, an object graph, a local lesson and a deterministic schedule. |
| Reuse a failing run | Save test, then replay it against another source file. | A portable regression case doubles as a worked example. It detects the first different observed event and final result. |
| Keep it fast and light | Run check-showcase.mjs, bench-core.mjs and verify.mjs. | Timings are separate for DOM updates, native builds and execution. The initial compiler view defers the board, lesson module and reports. |

## Work beyond the fixed acceptance corpus

These goals remain open beyond the [67 acceptance cards](BOARD.md). Expand one tested construct at a time. A new adapter must preserve source locations, pass UP re-parsing and show independent runtime evidence before broadening coverage claims.

1. Expand handwritten grammars, module imports, standard libraries and project builds. Target the six unexecuted language runtimes from the audit. Keep lossless source alongside each UP unit.
2. Extend checked lowering for UP functions, strings and collections. Cover encoding, exceptions, aliasing and lifetimes before adding them to the native and web targets.
3. Attach further genuine rustc diagnostics to original expression spans and typed fix previews. Keep runtime evidence, static checks and predictions visually separate.
4. Turn saved traces into reusable lessons and regression suites. Compare language-independent behavior while reporting equivalent programs that take different paths.
5. Extend standalone app export to multi-file applications and additional framework services. Require a reproducible binary, deployment test and reversible route migration for each supported configuration.
6. Track typing latency, startup bytes, allocations and cold versus warm verification separately. Avoid speculative background compiles on untrusted imported projects.

Speech integration belongs to an external engine. Core translation, learning, replay and native verification remain independent of it.
