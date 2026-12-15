# UP, Iron and Codefield · product and engineering specification

15 December 2026 · proposed release scope through 14 December 2027

[Delivery board](KANBAN.md) · [Agent start](HANDOFF.md) · [Current evidence](AUDIT.md) · [Language](../../up/README.md) · [Framework backlog](../../PORTING.md)

## 1. What success looks like

A developer opens a small Ruby project. They change a discount rule, see the result immediately and follow its execution in UP, Python and Rust. A native check arrives for the exact edit. When a calculation fails, the editor points at the original expression and offers a reversible fix. A teammate can replay the case without installing Rails. The developer can ship a Rust executable or replace one well-tested calculation behind a Rails route. All of these actions use the same versioned program and cases.

A learner can begin with plain pseudocode, switch to a real language halfway through a problem, and keep the input, selected step, explanation and test history. A teacher can turn the first wrong step into a prediction exercise. A maintainer can take the same saved failure into CI. These three uses should work locally without an account, a model or a network connection after setup.

The long-term aim is to bring any project into this workflow. Each release names the language versions, constructs, runtimes and libraries that it can handle. A successful result on one input establishes agreement for that input. A claim about every input requires a bounded exhaustive check or a separately reviewed proof with explicit assumptions. Unknown behavior stays visible and blocks the affected export.

### The first minute

1. Open [the live editor](https://bindles.github.io/iron-core/#showcase). Explain the answer in one sentence. With [2, −3, 5], the positive numbers add to 7.
2. Change the filter to keep negative values. Show −3 immediately. Highlight the comparison in the other two panes and explain why the two positive values disappear.
3. Choose Python as the input, play the same branch and save a test. Reopen it offline. The active step, result and original input must be recoverable.
4. Compile the app. Show which source was compiled, where it ran and which input matched. On the public site show the availability of compiled evidence before offering a download.
5. Break the calculation. Show the original line, the affected value and one repair with a preview and undo. Keep technical details expandable.

The first screen answers what happened and why. The second level shows source maps, compiler output, costs and runtime versions. A keyboard user can complete every step. On a phone, keep result and verification state visible while switching panels.

## 2. Starting point and release boundaries

The [December audit](AUDIT.md) records the starting point at Iron e43fcfc. The 67 original cards cover specific experiments. The new board tracks the work needed to make them reliable across projects.

| Area | Existing evidence | Six months · 14 June 2027 | Twelve months · 14 December 2027 |
|---|---|---|---|
| Translation | 15 canonical grammars, 210 directed pairs, four methods, 36 inputs per method and two exchange paths | Every current target runs the legacy corpus on a real runtime, with negative cases and published versions | Independent handwritten suites for all 15 readers and a published feature matrix for project workloads |
| UP | Standalone 0.2 CLI and interpreter. Native builds cover one integer array to one integer | Typed multi-function modules, strings and immutable collections in checked Rust and browser execution | Identity, mutation, recursion and failure paths across declared native profiles with versioned packages |
| Authoring | 17 editable views and a preview with 45 compiled web variants | Persistent source maps, arbitrary supported browser builds and a verified small multi-file application | Cross-file refactors, peer review, debugger and offline lessons using the same program model |
| Iron and Rails | Two local Rails apps, three selectively migrated routes, one checked service | Reproducible app exports and a read-only migration assessment with replayable cases | A staged external pilot on an explicitly authorized project with measured rollback and a public compatibility ledger |
| Performance | Local synchronous edit measurements and separate build benchmarks | Continuous budgets on fixed desktop and mobile profiles | Regression gates for project scale, sustained use, deployment and recovery |

These are proposed targets. If a runtime or pilot cannot be exercised, show the missing evidence, keep its card open and label the build a preview. A narrow supported release may ship with an explicit scope change. Preserve the original denominator in the report.

## 3. Responsibilities and interfaces

- **UP** owns grammar, type checking, the interpreter, standard library contracts, modules, formatter, package metadata and portable generation. Its CLI must work from an extracted package with Node and zero installed npm dependencies. Rust is needed for native builds. Keep a stable library interface for embedders.
- **Iron Core** owns language readers and writers, capability checks, fidelity of round trips, native checks, source maps and the conformance harness. Its internal representation is a typed operation graph. UP is the human-readable exchange form. Preserve the original files alongside it.
- **Codefield** owns the editor, learning experience, diagrams, breakpoints, project navigation and review. Consume the shared engine. Keep the original Board separate from Scene Lab. Do not rebuild unrelated application bundles for a compiler change.
- **Iron** owns the Rust service, HTTP routing, adapters, runtime limits and deployment. Compilers run outside request workers. Rails keeps control of each unconverted boundary.
- **Public site** owns runnable demonstrations, truthful coverage, downloadable artifacts and versioned how-to notes. Build the shared assets once and compare hashes across the three destinations.

A framework rename is pending an explicit decision. Keep repository, crate, CLI and URL names stable. In particular, the UP language already owns the local up command. A future naming proposal must address that collision, redirects, import aliases, migration instructions and rollback. Speech recognition belongs to the user's external engine. Keep deterministic editing commands available to other input devices.

### Compilation pipeline

```mermaid
flowchart LR
  A[Original files] --> B[Reader and symbol table]
  B --> C[Typed operations and source spans]
  C --> D[UP text]
  D --> E[Reparse and compare]
  E --> F[Target source and maps]
  C --> G[Bounded preview]
  F --> H[Independent runtime]
  H --> I[Compare same revision and input]
  G --> I
  I --> J[Result, test or diagnostic]
  J --> A
```

A reader returns a unit or a structured rejection. It must consume the entire unit, including imports and trailing statements. Unknown extensions prompt explicit selection. Never silently choose a language. Parse and analyze imports as data. Opening a project cannot run hooks, install dependencies, resolve remote packages or start a server.

One transaction records original bytes, reader version, source digest, text encoding, line endings, semantic revision, input and active symbol. Parse once per source change. Reuse a checked tree for input changes. Generate only requested views. On successful reparse, compare canonical operations, types, control flow, effects and evaluation order. The current Rust-text equality check is a useful regression guard. Move correctness decisions to typed comparisons so harmless formatting changes cannot conceal or invent a semantic change.

### Proposed persisted contracts

| Record | Required fields | Invariant |
|---|---|---|
| Project | schema, entry, logical paths, file hashes, reader versions, dependency lock, profile | Relative paths stay inside the chosen root. Preserve opaque files byte for byte. |
| Unit | stable unit and symbol IDs, parameters, types, effects, body, source revision | References resolve once. A missing or ambiguous binding gets a diagnostic. |
| Operation | persistent ID, kind, typed operands, evaluation order, edges, source spans, origin ID | Renames and whitespace retain identity. Duplicates get new IDs. Deleted IDs become unresolved. |
| Span | file ID, revision, UTF-8 byte start and end, display line, generated range, role | Half-open ranges. Convert UTF-16 editor offsets explicitly. A synthetic helper may have several origins. |
| Run | revision, normalized input digest, profile, target, toolchain, artifact digest, outcome, timings | Publish a result only when all active request fields match. |
| Case | schema, UP, expected outcome, comparison mode, inputs, event count, trace completeness, environment pins | Treat imported files as untrusted data. Distinguish missing events and equal outcomes. |
| Diagnostic | producer, code, severity, primary and secondary spans, explanation, raw message, optional edits | Every edit carries the old digest and expected bytes. Reject a stale patch atomically. |
| Evidence | commit, fixture ID, seed, versions, command, expected and observed outcomes, raw report link, exclusions | Reproduction must work from the recorded commit. Keep a failed attempt when a fix changes the result. |

Use deterministic UTF-8 serialization with sorted object keys and explicit numeric types. Hash only after validation. Preserve original source separately from normalized values. Version records independently of the language release. Read the previous stable format through a tested migration. A newer unknown major opens read-only with export of the original bytes. Migrations operate on a copy and retain an undo path.

## 4. Language semantics and portability

### Profiles

**Portable** admits operations whose specified behavior can be preserved at both ends. **Native** emits a self-contained artifact and refuses unresolved runtime dependencies. **Compatible** identifies an explicit source-runtime boundary with an input contract and named deployment dependency. **Interpreter only** permits local exploration with exports disabled. **Unsupported** reports the smallest blocking construct and the affected target. Display these decisions by function and target before a build.

### Semantic requirements

| Construct | Required behavior | Counterexample to keep |
|---|---|---|
| Numbers | Check signed width at each intermediate operation. Define division, remainder, zero and negative rounding before adding operators. Wider values require an explicit profile. | MAX + 1 − 1 fails on the first addition even if the final value fits. |
| Booleans and nil | Preserve short-circuit order. Distinguish absent keys, explicit nil, false and zero. Ruby truthiness needs an explicit conversion. | A skipped operand containing an error never runs. |
| Strings | Specify encoding, code points, bytes, normalization policy and index units. Preserve original bytes in source maps. | An emoji, a composed accent and a combining sequence yield different lengths under some APIs. |
| Collections | Specify iteration order, duplicate keys, hash equality, bounds, aliasing and mutation during traversal. Preserve object IDs within a run. | Mutating one alias changes another. Copying once must break that relationship. |
| Functions | Record receiver, argument order, defaults, arity, call frames and return type. Bound recursion. Preserve block evaluation count. | A side-effecting default executes only when the argument is omitted. |
| Failure and cleanup | Distinguish parser, type, runtime, timeout and compiler failures. Compare first failure and cleanup order. | An exception prevents a later write but runs the applicable cleanup exactly once. |
| Ownership | Represent owned, shared and borrowed values. Explain each introduced copy, its site and observable cost. | A returned view cannot outlive its owner. Reject it or preview one explicit copy. |
| Effects | Classify mutation, clock, randomness, network, storage and external calls. Unknown effects block speculative execution. | A read followed by a write cannot be replayed against the live store. |
| Concurrency | Capture task ID, happens-before edges, cancellation and scheduler seed. Explain which schedule was observed. | Two increments can lose a write under one interleaving. A single successful schedule proves little. |

Start with pure functions on immutable inputs. Add records and option values before shared mutable graphs. Model cyclic graphs with an object table and back-references. Keep unsupported host objects in their source runtime. Never serialize arbitrary handles. Reject an unsupported conversion before the first observable effect.

### Reader and writer qualification

Every language gets separate rows for handwritten import, generated syntax, execution, diagnostics and edit round trips. For each construct supply an accepted example, a nearby rejection, independent source-runtime output and a generated target run. Use common cases and language-specific edge cases. Keep canonical fixtures separate from examples authored without looking at the emitter. Track syntax versions and library calls independently.

For the legacy domain, retain 15 × 14 directed pairs × 4 methods × 36 vectors per exchange path. Add a direct runtime comparison for every target. For new constructs report the eligible pair count and exclusions separately. A skipped toolchain cannot be counted as passing. A future adapter should require one reader, one writer and a conformance declaration. Avoid pair-specific translators unless a documented semantic mismatch demands one.

### Modules and distribution

Move from embedded modules to a directory manifest with entry point, exported symbols, explicit imports, relative resource paths, version ranges and a deterministic resolved lock. Start with local dependencies. Reject cycles with a path, duplicate exports, missing private symbols, path escapes and changed dependency hashes. Incremental builds invalidate transitive consumers of a changed public signature. A private body edit should rebuild only affected artifacts. Export a source archive, runnable app, language bindings and a machine-readable inventory of runtime dependencies. Demonstrate a clean offline rebuild with pinned tools and no global project state.

## 5. Editing, verification and diagnostics

### Revision lifecycle

1. An edit increments the revision and clears any older match immediately. Retain the last good draft as an explicit recovery option. An invalid draft remains editable and cannot be exported as the prior revision.
2. A successful parse starts a bounded preview. Above the UI budget, move work to a cancellable worker. Switching only the output language must preserve the input, revision and current event.
3. After the current 240 ms local pause, queue one native build. Collapse queued revisions to the newest. Cache by generated bytes, flags, target, compiler version and dependency lock. A new input reuses code but gets a new run ID.
4. The static site may run a precompiled variant only when both the generated source and artifact digests match. A prospective browser compiler must label its backend accurately. Reserve a Rust match for a real Rust execution.
5. A result returns with its full run identity. Ignore stale completions, including errors. Report compilation time separately from queue and run time. Keep the preview available during compiler outages. Never convert an unavailable or timed out check into a successful result.
6. A mismatch freezes the two outcomes, identifies the earliest comparable divergence and offers a private test export. Reduce a pure case against the same discrepancy predicate with a time budget. Retain original input and seed.

| Display | Evidence required | User action |
|---|---|---|
| Preview | Bounded interpreter completed | Step, edit or save a case |
| Checking | Current request accepted | Continue editing or cancel |
| Matched on this input | Independent target executed and agreed on declared observations | Inspect artifact and expand tests |
| Different result | Comparable values or failure categories disagree | Open divergence and export case |
| Same result, different path | Outcome agrees and complete comparable traces diverge | Compare algorithms or select strict replay |
| Incomplete | Truncation, unsupported observation or missing evidence | Reduce input or rerun with an explicit budget |
| Blocked | Parse, capability, effect or build boundary | Jump to source and inspect alternatives |

### Diagnostic contract

Preserve original reader errors, UP type errors, runtime checks and real compiler messages as distinct producers. A recorded constant-expression E0080 is labeled with its operands and provenance. A compiler diagnostic on a generated helper must point to the helper when no unique source span exists. A mapped borrow error includes declaration, first use, invalidating operation and failing use when available. Offer beginner explanation, developer detail and raw compiler output. Provide keyboard navigation between spans. Fixes preview a minimal diff, re-check affected cases and require confirmation before changing source.

For changes across languages, retain a three-way base plus both drafts. Apply disjoint changes to stable operations. If both peers change a condition, show both values and the resulting trace before accepting one. Preserve independent edits and offer undo. Treat optional AI suggestions as untrusted proposed patches. No source upload or remote provider is required.

## 6. Visualization and learning

A trace event identifies operation, frame, iteration, value or reference, branch outcome, changed locals, allocation or mutation and effect boundary. Repeated loop events share a source operation and have distinct event IDs. Keep a compact event stream with periodic checkpoints. Restore an earlier step by replaying pure deltas from the closest checkpoint. Stop at unrecorded effects. When the trace budget is exhausted, report the missing tail and disable claims about that tail.

- The timeline highlights the same operation in original source, UP, target and scene. A text inspector gives equivalent information without animation or color. Respect reduced motion.
- The method explorer explains evaluation order, eager or lazy behavior, mutation, copies, cost assumptions and language equivalents. Flag cases where there is no faithful equivalent.
- The object view shows references, cycles and alias changes. Collapse deep graphs by default. Clicking a mutation reveals which other bindings observe it.
- A comparison can align by stable operation, call frame and iteration, or by observable outcome for different algorithms. Never align unrelated statements by line number alone.
- The architecture view connects request, callback, model, query, cache, job and response. Distinguish recorded events from inferred dependencies. Link each event to a revision and source span.
- A scene binding maps one result to a visual property with a stated unit and range. Disconnecting restores the original value. Invalid data must not continue an old animation as if it were current.

### Curriculum and team workflow

Use three initial lessons. The skipped-negative lesson teaches branch prediction. Two Sum compares the pair loop with complement lookup and catches reuse of the same index. The ownership lesson asks who can still observe a mutation after a copy. Each lesson contains a reproducible case, a prediction before reveal, a first divergent event, a hint ladder, an independent held-out test and a mastery criterion. Store progress by concept and exercise version across language changes. Never award mastery for opening a view.

A saved regression can become a lesson or issue attachment after local review. Redact source literals and private data before sharing. A repair task records failing case, observed files, selected suite and why each test is relevant. When coverage is incomplete, recommend the broader suite. Close only after the original failure is fixed and related checks pass. Preserve the failed evidence with the fix.

## 7. Ruby, Rails and deployment

### Migration sequence

1. **Inventory.** Read only permitted source paths, preserve bytes and skip secrets, symlinks and oversized inputs. Extract routes, callbacks, autoload paths, dependencies, views, service boundaries and unknown dynamic dispatch. Discovery never boots an imported project.
2. **Classify.** Assign each unit a profile and blocking reason. Keep reflection, monkey patches, dynamically loaded code, wide numeric behavior and unresolved libraries in Ruby until independently qualified.
3. **Capture.** In an authorized test environment, collect allowlisted values, status, callback order, write count and relevant semantics. Omit tokens, headers, credentials, raw SQL parameters and personal data. Reject malformed imports and fail closed on unknown fields.
4. **Replay.** Feed a pure function to the reference and native candidate using isolated data. Substitute deterministic clocks and queues. Assert zero live writes. Compare error types, response shape, ordering, transaction outcome and effect intent. Keep expected differences explicitly approved and versioned.
5. **Promote.** The request handler retains ownership of the transaction. Exactly one implementation performs writes. A candidate may shadow only pure calculations. Route selection changes atomically at a request boundary. Record revision, evidence, exposure, owner and previous artifact.
6. **Recover.** Stop promotion on any semantic mismatch, duplicate effect, unexpected failure or exceeded performance budget. Switch new requests back to the previous compatible artifact. Drain in-flight work. Do not retry a write whose commit state is unknown. A schema change needs its own tested forward and backward compatibility window.

Start with the two bundled apps, then use one explicitly authorized staging project. Exercise a read route with HTML and JSON, a transaction with validation failure, a callback and a queued effect. Test SQLite plus a server-backed database. Preserve a version ledger by Ruby, Rails, database, gem set and operating system. Treat application migration and framework feature parity as separate reports.

### Service and package boundaries

A generated Rust executable must state input limits, exit behavior, error codes and runtime dependencies. An HTTP package adds bounded request parsing, status mapping and cancellation. Ruby, Python and JS bindings validate types and length before crossing the ABI. Use versioned payloads with explicit ownership of returned buffers. Reject incompatible versions. Rebuild in separate clean directories and compare hashes on the same pinned platform. Publish platform-specific digests and identify any nondeterministic files. A digest validates content relative to a trusted manifest. Track release provenance and rollback separately.

## 8. Speed, footprint and evidence

The following are proposed release budgets. Measure the existing app before changing the implementation. Report the hardware, toolchain, build mode, browser, corpus, sample counts and raw distributions alongside every comparison. The [audit](AUDIT.md) holds the original measurements.

| Metric | Proposed gate | Measurement |
|---|---|---|
| Warm synchronous edit | p95 ≤ 4 ms on the recorded desktop | 10 warmups and 100 alternating edits, assert every intermediate result |
| Input to visible preview | p95 ≤ 50 ms desktop and ≤ 100 ms mobile | Browser frames, 100 edits, include layout and paint approximation and document method |
| Parse plus 36 runs | p95 ≤ 10 ms per legacy method | 100 batches per method with current verification harness |
| Cold editor | Interactive within 2 s on the declared network profile | 20 fresh contexts at 10 Mbps and 80 ms RTT, report median and p95 |
| Initial transfer | ≤ 750 KiB compressed for the compiler route | Count each response once, separate offline downloads and optional lessons |
| Native verification | Cached run p95 ≤ 100 ms, cold small app p95 ≤ 2 s | 30 independent builds and 100 reuses, exclude and report debounce separately |
| Live service | Zero mixed revisions and duplicate writes, p95 swap ≤ 1.5 s | 100 changes under four readers, count errors, rejected edits and failed swaps |
| Sustained use | ≤ 10% retained heap growth after warmup | Five identical 200-edit cycles, compare settled snapshots, isolate compiler RSS |
| Project editing | p95 ≤ 150 ms for a leaf edit in a 100-file fixture | Record invalidated units and compare against clean output |

Gate improvements on matching outcomes and error order. Optimize the largest measured contributor first. Start with lazy asset loading, avoiding repeated parse on input changes, bounded caching of immutable values and worker cancellation. Never reuse a mutable collection result without a valid mutation version. For regressions, compare the first operation whose count or cost changed. Re-run held-out inputs and reverse the change if it loses correctness or misses the budget.

## 9. Release evidence and remaining decisions

Use a clean checkout to run standalone language tests, integration tests, real toolchains, browser workflows and the selected migration suite. Record any missing environment as unavailable. A release candidate needs a reproducible package, working upgrade and rollback, validated links, current compatibility table and a public demo that matches the release. Test a fresh offline install and a previous-version upgrade. Reopen cards when evidence fails.

At each monthly review, show a one-minute demonstration, one failure and recovery, measured speed and one limitation. Link the video or interactive route, the example, a three-step guide and the exact commit in the changelog. The Iron README speaks to deployment, the UP guide to language users and Codefield to learners. Publish throughput only with its workload. Keep old links working.

The user still owns the naming choice, migration policy for existing consumers, any registry publication and choice of external pilot. These decisions do not block work on the language, conformance, UI or local fixtures. If decisions remain open at a release gate, ship only the approved surfaces and list the unresolved items.

The year closes with a fresh-machine demonstration from source import through a checked artifact, a reusable lesson and a rollback drill. It also produces a list of unsupported constructs with minimized examples and owners. Universal coverage continues as a measurable expansion of that list. No finite suite establishes equivalence for arbitrary programs.
