# Portability audit · 13 December 2026

The [67 cards](BOARD.md) refer to their listed acceptance tests. [Evidence by ID](evidence.json) gives reproduction commands and the limits of each test. This is a scoped compiler prototype. It does not promise lossless translation of arbitrary programs.

## Coverage

| Check | Observed coverage | Boundary |
|---|---|---|
| Source → plan → source | [210 of 210 directed pairs](matrix-results.json), 30,240 comparisons through UP and another 30,240 through pseudocode | 15 canonical language grammars × 14 destinations × 4 methods × 36 vectors. Each result was reparsed and run in Iron. |
| Target execution | 9 of 15 runtimes, 144 cases each | Ruby, Python, Go, Rust, JavaScript, TypeScript, C, C++ and C#. Java, Kotlin, Swift, Crystal, Lua and Elixir have interpreter round trips only. |
| Equivalence | 781 of 781 arrays | Length 0–4, elements −2 through 2. Final positive-total results only. |
| Runtime stepping | 64 events across 12 runs per runtime | Operation IDs and values matched in generated Ruby, Rust, Python and Iron. Browser breakpoints replay Iron events. |
| UP collections | 4 reference cases and 2 error orders | UP 0.2 interpreter and Ruby. No collection backend translations. Strings count Unicode code points. |
| Rails | [Two local applications](rails-results.json) | 14 read requests across HTML and API boots. Order app made 5 POSTs, 3 reads and 3 commits. Overflow and shadow replay added no commits. |
| Release | [Three pinned artifacts](fixtures/release.lock.json) | Windows MSVC native DLL, executable and WebAssembly. The gem package itself has no reproducible archive claim. |
| Learning | 2 approaches × 9 cases × 3 runtimes | Two Sum, choosing earliest finishing pair then earliest starting index. The generated prediction uses a deliberately incorrect insertion order. |

## First public compiler milestone

The [live compiler](https://bindles.github.io/iron-core/#showcase) checks each UP round trip against the original Rust lowering. Six readers accept selected handwritten programs. The JS, TypeScript, Go and Rust extensions handle one statement per line with an integer accumulator, a read-only loop and a comparison. See [the exact fixtures](test/portable.test.mjs). The other language readers require canonical generated syntax.

The public Rust artifact contains 45 programs in 4,433 bytes. The browser compares the generated source digest and runs the selected WebAssembly function. Local preview runs rustc for the checked subset, coalesces edits and reuses the last executable. The timing next to the preview excludes native compilation. On a Windows Edge run, 100 warm alternating predicate edits took 0.3 ms median and 0.8 ms p95 through the synchronous input handler and DOM updates. This excludes layout, paint, cold loading and the asynchronous Rust check. Run `node check-showcase.mjs` with `node preview.mjs` running for a local comparison.

The downloadable [standalone UP language](../../up/README.md) passed isolated execution, project lock, native build and overwrite protection checks. `node check-up.mjs` compares the package with an optional published URL and tests its contents in a fresh directory.

## Counterexamples and performance

The matrix had no failing cells. [Seed 531](verification-results.json) compares two intentionally different methods. The original input was [-31, 47] and the retained witness was [-1]. Positive total returns 0 and net sum returns −1. The reducer does not establish global minimality.

On Node 26.13.0, Windows x64, the repeated-sum benchmark used 1,024 elements, 10 warmups and 60 measured executions. The median went from 2.507 ms at commit 9ac871b to 0.170 ms in the first optimized run. A repeat measured 0.178 ms. Both returned 3,143,675 with 2,050 interpreter steps. Only successful scans of the immutable v1 input are cached, within one execution. The v2 runtime permits mutation and scans again. Run `node bench-core.mjs` for a local measurement.

The local Two Sum profiler counts the first changed operation without retaining a 204,480-element trace. It compares measured medians, five primary cases and four held-out cases before recommending an edit. Results depend on the machine. A local timing never certifies equivalence.

## Known limits

* The compiler accepts finite grammars. Unchecked target arithmetic and other runtime differences outside the corpus still need dedicated parity testing. Unsupported UP backends are refused.
* Rails checks use Ruby 3.4.13, Rails components 8.1.4.1 and sqlite3 2.10.2 in memory. They cover the bundled projects. Third-party projects, other versions, production traffic, external databases and distributed switches were not exercised. Migration state is local to the process.
* Offline capture replay retains only allowlisted numeric cases. It replays the pure calculation. It does not reproduce infrastructure, credentials, live requests or an entire production process.
* Collaboration uses local revision exchange, with explicit confirmation. No network collaboration service or AI provider is required. The scheduler models two explicit tasks. It cannot discover arbitrary runtime races.
* Touch testing uses a 375 px Chromium mobile profile with the network disabled. Speech tests use locally synthesized en-US audio with the Windows recognizer. Web microphone input requires supported on-device recognition and was not exercised on a physical phone.
* The release lock is the reviewed trust anchor. Rebuilding on another toolchain requires a separately reviewed lock. Hash checks do not prove authorship.
