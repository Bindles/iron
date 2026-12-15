# UP, Iron and Codefield delivery board

[Product specification](PRODUCT-SPEC.md) · [Agent handoff](HANDOFF.md) · [Earlier implementation evidence](BOARD.md)

**15 December 2026 to 14 December 2027.** Target beta at P30. Target release and independent reproduction at P59–P60. These are planning windows. The evidence decides whether a milestone passes.

## Pick the next card

From the Iron root run `node tools/iron-core/roadmap.mjs` for the live lane counts, ready work and newly unblocked cards. Add `--json` for automation. The rows below are the only editable queue. Filter by State across months. The first three cards can start independently.

| Lane | Entry and exit rules |
| --- | --- |
| Waiting | Needs lists the direct prerequisites. Move to Ready when all are Done and the start conditions are available. |
| Ready | Pick the earliest actionable card. Record the assignee and branch in Proof before editing. |
| Active | One card per person. Split work larger than five working days into numbered checklist items in a linked plan. Keep one acceptance gate on this board. |
| Review | Link the change, test log, reproducible command and demo. A second person or fresh agent checks a failure path and the acceptance criteria. |
| Blocked | Name the missing resource or decision, who can resolve it, a revisit date and the next safe experiment. Return through Waiting or Ready. |
| Done | Link durable evidence with reviewed commit, environment, outcome, limitations and rollback. If evidence fails, reopen affected dependents before reporting success. |

Plan for three concurrent workstreams with shared review time. Reserve the last week of each window for integration, accessibility, performance and the demo in its heading. With fewer contributors, keep the dependency order and reforecast dates monthly. Never count a missed check as a pass. A missing runtime blocks its qualification. A missing pilot blocks P50 and the full release claim. Continue independent cards and publish a narrower progress report with exclusions.

**Owner** names a specialty. QA owns reproducibility, Core the compiler and runtimes, UP the language, UI the editor, Learn the curriculum, Web the Ruby integration and Lead the release decision. Paths start in `tools/iron-core` except repository-root `up/`, `examples/` and `PORTING.md` and the sibling Codefield-Current checkout. Apply the [specification](PRODUCT-SPEC.md) to each card, including the speed budgets in section 8 and publication checks in section 9.

## Month 1 · Baseline · replay a difference even when the answer matches

2026-12-15 through 2027-01-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P01 | Ready | QA | — | Separate replay outcomes | portable.mjs, cli.mjs | Compare equal totals with unequal traces, an altered expected value and a truncated prefix. Report each distinctly and preserve legacy reads. | — |
| P02 | Ready | QA | — | Freeze the starting corpus | matrix.mjs, AUDIT.md | Record seed, versions, hashes and exclusions. Reproduce 210 pairs and 30,240 checks on each path. A skipped runner is visible. | — |
| P03 | Ready | UI | — | Measure the first minute | check-showcase.mjs, web/showcase.js | Capture cold transfer, edit to paint and prepaint latency on two profiles. Save raw samples and screen-reader observations. | — |
| P04 | Waiting | UP | P01 | Specify versioned cases | portable.mjs, up/index.mjs | Round-trip a v1 case, reject malformed fields and open a future version read-only without data loss. | — |
| P05 | Waiting | Lead | P02, P03, P04 | Publish baseline and pilot brief | AUDIT.md, VISION.md | Show one correct result with a different path. Record available CI hosts, pilot criteria and decisions still pending. | — |

## Month 2 · Source identity · follow one edit through 17 views

2027-01-15 through 2027-02-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P06 | Waiting | Core | P04 | Stable symbol and operation identities | compiler.mjs, up/up.mjs | Rename, move and duplicate a loop. Keep valid pins, allocate distinct copies and flag a deleted binding. | — |
| P07 | Waiting | Core | P06 | Bidirectional expression spans | readers.mjs, emit.mjs | Round-trip CRLF, emoji, comments and generated helpers. Jump to the exact operand or label an ambiguous map. | — |
| P08 | Waiting | QA | P02 | Qualify Java and Kotlin | extra-targets.mjs, verify.mjs | Run 144 cases each on pinned toolchains plus overflow and invalid-input fixtures. Retain raw comparison logs. | — |
| P09 | Waiting | QA | P02 | Qualify Lua and Elixir | extra-targets.mjs, verify.mjs | Run 144 cases each. Test numeric limits, indexing and truthiness. Reject divergent conversions explicitly. | — |
| P10 | Waiting | UI | P07 | Expose source identity in the editor | web/showcase.js, editing.mjs | Switch 17 views mid-loop. Preserve selected operation, original comments and undo after a rename. | — |

## Month 3 · Runtime coverage · reproduce a native error at its source

2027-02-15 through 2027-03-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P11 | Waiting | QA | P02 | Qualify Swift and Crystal | extra-targets.mjs, verify.mjs | Run 144 cases each on pinned hosts. Check checked arithmetic and report build failures separately. | — |
| P12 | Waiting | Core | P08, P09, P11 | Enforce real runtime coverage | verify.mjs, matrix.mjs | Produce a 15-row execution report with 2,160 original outcomes and separate edge-case denominators. Fail on unexpected skips. | — |
| P13 | Waiting | UP | P06 | Typed multi-function checking | up/up.mjs, up/project.mjs | Check arity, visibility, return types and effects across three modules. Locate invalid calls in the original file. | — |
| P14 | Waiting | UP | P13 | Lower pure calls to Rust | up/generate.mjs | Compile nested calls, early returns and bounded recursion. Compare first error and results against UP on 100 seeded vectors. | — |
| P15 | Waiting | UI | P07 | Map genuine Rust errors | ownership.mjs, preview.mjs | Show E0080 and E0515 with provenance, secondary spans and reversible edits. Refuse a patch after an intervening edit. | — |

## Month 4 · Typed values · run an unseen edit in the browser

2027-03-15 through 2027-04-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P16 | Waiting | UP | P14 | Define text and record behavior | up/up-runtime.mjs | Test byte length versus code points, combining marks, empty records, nil and missing fields against Ruby. | — |
| P17 | Waiting | UP | P16 | Generate immutable collections | up/generate.mjs | Build string, record, array and map fixtures. Match interpreter results and bounds errors. Refuse escaping mutable aliases. | — |
| P18 | Waiting | Core | P07, P13 | Compare typed operations | portable.mjs, compiler.mjs | Allow formatting-only changes. Reject swapped effects, changed branch order and altered evaluated operands despite equal final values. | — |
| P19 | Waiting | UI | P03, P10 | Keep edits responsive | web/showcase.js, preview.mjs | Run 100 alternating edits with delayed and failed checks. No stale match can replace a newer preview. Meet edit budgets. | — |
| P20 | Waiting | Core | P14, P17, P18 | Compile supported edits for the browser | build-showcase.mjs, web/showcase.js | Run 20 previously unseen pure programs offline with independent compiled execution. Display the actual backend and block unsupported effects. | — |

## Month 5 · Projects · change one module and see what rebuilt

2027-04-15 through 2027-05-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P21 | Waiting | UP | P13, P18 | Build directory projects | up/project.mjs, up/cli.mjs | Resolve local imports from a manifest. Reject escapes, cycles and altered pins. Rebuild the same three files from a clean directory. | — |
| P22 | Waiting | Core | P21 | Invalidate changed units only | native.mjs, up/project.mjs | On a 100-file graph compare clean and incremental outputs. One leaf edit cannot rebuild siblings. Record p95. | — |
| P23 | Waiting | UI | P10, P18 | Preserve mixed-language projects | project.mjs, Codefield scene-lab | Open Ruby, Python, UP and opaque assets. Preview a cross-file rename, preserve bytes and undo the whole change. | — |
| P24 | Waiting | Web | P02, P04 | Expand Rails inventory | inventory.mjs, fixtures/rails | List routes, callbacks, views, gems, unsupported dynamic calls and artifact boundaries without booting an app. Exclude secrets. | — |
| P25 | Waiting | Web | P24 | Record safe replay cases | migration.rb, web/replay.js | Import a sanitized failing request and reject credentials, unknown fields and oversized inputs. Verify no live DB, queue or network effects. | — |

## Month 6 · Beta · build and verify a three-file invoice app

2027-05-15 through 2027-06-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P26 | Waiting | Core | P17, P20, P21 | Ship the example app | up/examples, cli.mjs | Build an invoice with quantities, discounts and checked overflow from three modules. Compare CLI and browser outputs for ten held-out inputs. | — |
| P27 | Waiting | UI | P15, P19, P23, P26 | Complete the guided workflow | web/showcase.js, check-showcase.mjs | Import, edit, play, fix, save, reopen and export the invoice by keyboard at four widths. Capture one-minute instructions. | — |
| P28 | Waiting | QA | P22, P26 | Reproduce a package on clean hosts | release.mjs, check-up.mjs | Verify Windows and Linux builds against separate manifests, run offline, refuse modified artifacts and demonstrate a previous-version restore. | — |
| P29 | Waiting | Web | P25, P26 | Assess a migration candidate | test-rails.mjs, rails-results.json | Classify each invoice operation. Replay a safe candidate and intentional mismatch. Report eligible and blocked routes. | — |
| P30 | Waiting | Lead | P05, P12, P27, P28, P29 | Six-month beta decision | README.md, AUDIT.md, web/up.html | Reproduce milestones 1–6 on a fresh checkout. Publish the exact supported profiles, timings, limitations and a rollback record. | — |

## Month 7 · Shared values · explain a mutation through two references

2027-06-15 through 2027-07-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P31 | Waiting | UP | P17 | Define shared heap semantics | up/up-runtime.mjs | Observe two aliases, a cycle, mutation in a loop and one explicit copy. Bound allocation and preserve exception order. | — |
| P32 | Waiting | UP | P31 | Lower supported mutable values | up/generate.mjs | Match native and interpreter identity observations on the same graph fixtures. Produce a source refusal for unrepresentable cycles. | — |
| P33 | Waiting | Core | P18, P31 | Add explicit effect boundaries | profiles.mjs, specialize.rb | Classify clocks, files, storage, randomness and unknown dispatch. A blocked branch must produce no effect during preview. | — |
| P34 | Waiting | Core | P07, P12 | Expand six handwritten readers | braced.mjs, python.mjs, compiler.mjs | For Ruby, Python, JS, TS, Go and Rust add ten independently authored examples and five rejection cases each. Compare actual source runtime behavior. | — |
| P35 | Waiting | QA | P32, P33, P34 | Test semantic failure paths | differential.mjs, test-semantics.mjs | Inject one alias bug and one reordered error. Minimize both to replayable fixtures and demonstrate corrected results. | — |

## Month 8 · Language coverage · import a handwritten example and explain a refusal

2027-07-15 through 2027-08-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P36 | Waiting | Core | P12, P18 | Read C, C++ and C# idioms | readers.mjs, dialects.mjs | Each reader accepts ten handwritten loop examples and rejects five unsafe or unsupported constructs. Differentially run all positives. | — |
| P37 | Waiting | Core | P12, P18 | Read Java, Kotlin and Swift idioms | readers.mjs, dialects.mjs | Each reader accepts ten independent examples, rejects five near misses and maps errors after a Unicode comment. | — |
| P38 | Waiting | Core | P12, P18 | Read Crystal, Lua and Elixir idioms | readers.mjs, dialects.mjs | Each reader passes ten source-runtime comparisons and five rejections. Test language-specific indexing and empty collections. | — |
| P39 | Waiting | QA | P34, P36, P37, P38 | Publish reader qualification suite | matrix.mjs, verify.mjs | Count 150 independent positive examples and 75 expected refusals. Separate inputs authored by hand from emitter-derived cases. | — |
| P40 | Waiting | UI | P19, P39 | Explain portability before export | web/showcase.js, web/site.js | Show feature, version, target and fallback reason. Attempt one unsupported example per family and verify the original file stays intact. | — |

## Month 9 · Learning · turn a failure into an offline exercise

2027-08-15 through 2027-09-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P41 | Waiting | UI | P01, P06, P31 | Replay large traces | web/site.js, up/up-runtime.mjs | Seek forward and backward through a 10,000-event recording using checkpoints. Verify sampled states against full replay and label truncated tails. | — |
| P42 | Waiting | UI | P41 | Show heap and concurrency | web/operations.js, web/site.js | Navigate aliases, call frames and schedule changes by keyboard. Reproduce a lost update and cancellation from a saved seed. | — |
| P43 | Waiting | Learn | P04, P41 | Generate exercises from failed cases | web/approaches.js, web/labs.js | Build skipped-branch, Two Sum and ownership lessons. Require prediction, reveal divergence and pass a held-out case before mastery. | — |
| P44 | Waiting | Learn | P23, P43 | Connect scenes and project tasks | Codefield scene-lab, web/replay.js | Bind an operation to a scene, detach it and preserve the result after a file move. Attach a failing case and verify the affected suite. | — |
| P45 | Waiting | UI | P42, P44 | Offline learning release | web/offline.js, check-site.mjs | Upgrade cached assets, reload offline, complete three lessons at 375 px and retain progress across views. Include text alternatives. | — |

## Month 10 · Rails · switch a route and restore Ruby under load

2027-09-15 through 2027-10-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P46 | Waiting | Web | P25, P33 | Enforce the runtime boundary | rack.mjs, migration.rb | Timeout a trusted dynamic call, compare effects and exception order, and verify the next request recovers with no duplicate commit. | — |
| P47 | Waiting | Web | P29, P46 | Exercise real persistence | fixtures/orders, test-rails.mjs | Run SQLite and one server DB in isolation. Cover commit, validation failure, rollback, after-commit job and replay with exact write counts. | — |
| P48 | Waiting | Web | P47 | Implement reversible route selection | migration.rb, examples/ruby-endpoint | Switch under concurrent reads and writes. Confirm each request sees one version, no duplicate writes and a successful drain. | — |
| P49 | Waiting | QA | P48 | Test failure recovery under load | measure-live.mjs, test-guest.mjs | Inject crash, build failure and stale revision. Log 100 swaps under four readers and retain the last good route. | — |
| P50 | Waiting | Web | P49 | Authorize and run the staging pilot | inventory.mjs, test-rails.mjs | Record project owner approval before boot. Compare one read and one write boundary, roll back and publish sanitized coverage only. | — |

## Month 11 · Release rehearsal · review a peer edit and roll back an upgrade

2027-10-15 through 2027-11-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P51 | Waiting | Core | P22, P35 | Build versioned library exports | bindings, release.mjs | Expose a multi-module package through Ruby, Python, JS, HTTP and WASM. Test version mismatch, error mapping and buffer bounds. | — |
| P52 | Waiting | UI | P23, P41 | Review edits across languages | editing.mjs, web/operations.js | Merge disjoint edits and surface a same-operation conflict. Preserve both drafts, require explicit acceptance and replay after undo. | — |
| P53 | Waiting | QA | P19, P22, P45 | Profile sustained usage | bench-core.mjs, check-showcase.mjs | Measure five 200-edit cycles. Attribute a deliberate slowdown to its first changed operation. Reject a faster but incorrect candidate. | — |
| P54 | Waiting | QA | P28, P51 | Rehearse release and rollback | release.mjs, check-up.mjs | Rebuild all claimed platforms from reviewed pins. Verify package contents and prior-version restoration after a tamper failure. | — |
| P55 | Waiting | Lead | P30, P40, P45, P52, P53, P54 | Release candidate walkthrough | web/index.html, README.md | An independent reviewer follows only public instructions to write, debug, teach and ship an example. Record and resolve every blocking step. | — |

## Month 12 · Release · reproduce the full journey on a fresh machine

2027-11-15 through 2027-12-14

| ID | State | Owner | Needs | Deliverable | Start here | Acceptance evidence | Proof |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P56 | Waiting | QA | P35, P39, P55 | Audit portability claims | AUDIT.md, evidence.json | Recompute all denominators and seed lists from raw reports. Fail on missing versions, silent skips or a false equivalence label. | — |
| P57 | Waiting | Web | P50, P54 | Close the migration pilot | rails-results.json, PORTING.md | Publish approved aggregate outcomes and remaining runtime islands. Demonstrate rollback on a new checkout with no private inputs. | — |
| P58 | Waiting | UI | P55 | Polish the first minute | web/showcase.html, web/up.html | Observe three first-time users complete the filter edit and explain the two results. Fix failures and rerun with keyboard and reduced motion. | — |
| P59 | Waiting | Lead | P56, P57, P58 | Publish and verify the release | publish-site.mjs, HANDOFF.md | Match local and remote commit IDs, compare mirrored assets and test the public archive, deep links, offline path and rollback package. | — |
| P60 | Waiting | Lead | P59 | Transfer ownership and next scope | KANBAN.md, VISION.md | A fresh agent reproduces the release, identifies one unsupported input and opens its next evidence-backed card. Archive the final matrix and decisions. | — |
