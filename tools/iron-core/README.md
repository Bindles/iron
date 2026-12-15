# Iron Core · from a Ruby edit to a running service

[Product vision and release targets](PRODUCT-SPEC.md) · [Twelve-month board](KANBAN.md) · [Next agent handoff](HANDOFF.md)

[UP Lang 0.2 and bounded comparison guide](UP.md) · [Working UP program](fixtures/positive.up) · [Portability audit](AUDIT.md)

[Interactive demos and Kanban](https://bindles.github.io/iron-core/) · [Specification](SPEC.md) · [Acceptance cards](BOARD.md) · [Iron framework](../../README.md)

### [Write once and see three views live](https://bindles.github.io/iron-core/#showcase)

Pick **Positive total**. Edit the Ruby comparison from `>` to `<`. The answer moves from 7 to −3. The middle panel is editable UP. The right panel projects the same operations into another language. Use **Play** to see what the filter skipped or **Find an overflow** to follow Rust E0080 to its source line.

**Preview** runs Iron immediately. The public page checks the exact generated Rust against 45 compiled variants, then runs matching WebAssembly on the input. Other edits say **Preview only**. From this directory, run `npm ci` and `node preview.mjs`, then open [the local compiler](http://127.0.0.1:8793/#showcase) to compile the supported integer subset with rustc after a 240 ms typing pause. It discards stale responses and reuses one executable per unchanged generated program.

**Open file** accepts supported source or a saved test. **Save test** records UP, the input, the result and up to 512 events. **Save Rust app** exports a command-line program with input and overflow checks.

```powershell
node cli.mjs translate fixtures/positive.py up
node cli.mjs app fixtures/positive.up score.rs
rustc --edition=2021 -O score.rs
.\score.exe 2 -3 5
node cli.mjs replay score.case.json
node cli.mjs replay score.case.json fixtures/net.rb
```

The replay examples assume a downloaded positive-total test in the current folder. The second intentionally fails with the first changed step. Replay compares observed operations and final results. Equivalent algorithms can take different paths. [UP how-to](https://bindles.github.io/iron-core/#up) · [What is implemented and what remains](VISION.md) · [Milestone notes](https://bindles.github.io/iron-core/#journal)

Rebuild Rust fixtures with `node build-showcase.mjs` after changing the Rust emitter, then run `node sync.mjs`, `node publish-site.mjs` and `node check-site.mjs`. With preview.mjs running, use `node check-showcase.mjs` to test native checks, reuse, the downloaded executable and location mapping.

## Start in five minutes

Use Node 22 or newer. From the Iron checkout, work in `tools/iron-core`. Install with `npm ci`. Node may print an experimental WASI warning while loading Ruby Prism. Rust checks require a working rustc and linker. Cargo examples also need the framework's Rust toolchain.

```sh
node --test test/*.test.mjs
node cli.mjs run fixtures/shop/app/services/positive_total.rb "[2,-3,5]"
node cli.mjs emit fixtures/shop/app/services/positive_total.rb pseudo
node cli.mjs emit fixtures/net.rb rust
node cli.mjs verify fixtures/net.rb "[2,-3,5]"
node cli.mjs scan fixtures/shop
node generate.mjs --check
cargo test --locked -p iron-ruby-endpoint
```

**Try an edit.** Copy the pseudocode into a file ending in .plan and change > to <. Run the file with the same three numbers. Expect −3 in place of 7. Emit Ruby, Python, Go or Rust using the lowercase target name. The CLI also accepts ir, split and rebuild. Save split output as UTF-8 JSON for rebuild.

**Measure agreement.** Put the Codefield checkout beside Iron, named Codefield-Current. Install its leetcode-extension dependencies with npm ci. With python, go and rustc on PATH run `node verify.mjs`. Only run this harness with trusted fixtures. It runs original and regenerated Ruby via WebAssembly and compares 36 deterministic vectors per fixture against IR, the reparsed plan and native or interpreted targets. Four examples agreed on 144 input/program combinations. This does not prove general equivalence.

## Visual development

Use the codex/iron-core branches of [Iron](https://github.com/Bindles/iron/tree/codex/iron-core) and [Codefield](https://github.com/Bindles/codefield/tree/codex/iron-core). The latter requires repository access. Run `node sync.mjs` after compiler edits to rebuild the browser module. Start `node serve.mjs` and visit [Scene Lab](http://127.0.0.1:8789/app/scene-lab.html). The normal Codefield server does not provide native verification.

Drag Energy to Satellite. The sum of squares is 135. Scrub the trace, select a generated line to return to the source and choose Verify Rust. The source menu switches between 17 editable views. Per-language drafts are checked before merging. Scene data stays in this browser. Export before changing origins.

Open Project map and select a folder. Static import hints can miss dynamic loading and aliases. Import limits are 500 supported files, 160 KB per file and 8 MB total. Select a caller, jump to a declaration and create a task. Task labels and line numbers are stored locally by folder name and file list. Use Save review before moving files. Reopen the folder and select Merge review to rebase tasks at unique lines and merge disjoint edits. Review JSON contains source. Keep it private. Save the patch and review it with `git apply --check scene-changes.patch` before applying it.

## Two ways to serve it

The normal Iron controller uses a generated module. Run `node generate.mjs` after changing the service fixture. Launch `cargo run -p iron-ruby-endpoint` and [try the controller](http://127.0.0.1:8791/total?nums=%5B2,-3,5%5D). Empty arrays return 0. Bad inputs or checked overflow return 400.

For development, start the existing reload host from the Iron repository root in PowerShell.

```powershell
$env:PORT='8792'
cargo run -p hotreload-demo-host -- --ruby
```

Open [the guest](http://127.0.0.1:8792/total?nums=%5B2,-3,5%5D). From tools/iron-core in a second shell run `node test-live.mjs` on a clean demo guest. It replaces the generated demo module, tests 7 → 4 → 4 → 7 and restores the positive-total fixture. Do not use it alongside another writer. To work on your own copy instead, run `node live.mjs path/to/method.rb --watch`. Each accepted edit stages generated Rust after comparing three vectors. The existing host builds and swaps the guest. Inspect the revision from the HTTP response to confirm what is actually serving. Rejection during translation keeps the prior guest. This demonstration does not migrate arbitrary in-memory application state.

## Limits and evidence

The portable subset supports a single array of at most 1,024 signed 32-bit integers, scalar locals, arithmetic, comparisons, one-level each loops, if, sum, length and a final integer. The interpreter limits steps and retains the first 512 events. Generated Python, Ruby and Go expect inputs and intermediates in range. The checked Rust path rejects overflow. The web verifier uses compiler-generated Rust and a single local request at a time. Use the local launcher only on a trusted development machine.

The Rails scanner checks selected UTF-8 files up to 16 KiB and skips symlinks. The fixture reconstructs four files, identifies one candidate and reports zero verified migrations. Reconstruction means byte identity. A candidate still needs behavioral tests. Discovery boots no applications. The separate Rails tests below run only bundled examples.

## Update the public record

Edit BOARD.md and SPEC.md here. From this folder run `node publish-site.mjs` to generate the static preview in the Iron site. Pass the path to a local portfolio checkout's iron-core directory as an extra argument to copy the same files there. Review the changes before publishing. The browser demo runs the interpreter and shows generated code. Native evidence comes from the local tests above.

## Hot reload measurement

With one clean guest on Windows, set `$env:CARGO=(Get-Command cargo).Source` in PowerShell. Run `node measure-host.mjs` for 100 fresh processes on 18792 with cached Cargo artifacts. Then run `node measure-live.mjs` for 100 edits on 8792 with four readers. Inspect the [cold](cold-results.json), [warm](live-results.json) and [native](native-results.json) reports. Run `node measure-native.mjs` for source mapping, fresh and incremental builds, and reuse.

## Apply a script from Scene Lab

Start the dedicated reload host as described above. In tools/iron-core run `node serve.mjs --guest` instead of the normal launcher. Choose Hot reload → Refresh → Apply in Scene Lab. Only the selected script is staged. The current input and three reference inputs must pass native verification. The dialog checks the actual serving hash before reporting success. A stale base is refused. Roll back restores the previous generated file for this server session. Closing the dialog does not cancel an in-flight build. Refresh to check the live revision.

Use one writer per guest. Do not run the file watcher or another benchmark concurrently. This opt-in mode writes only the local demo guest and is intended for trusted local development. The normal launcher disables staging. Run `node test-guest.mjs` against a clean dedicated demo to verify apply, stale-edit rejection, invalid input rejection, rollback and unchanged-source handling.

[Current handoff](HANDOFF.md)

## Reproduce a card

[Evidence by card](evidence.json) lists commands and tested scope. Run these in tools/iron-core with the sibling Codefield checkout. The browser checks use Edge by default. Set BROWSER_CHANNEL to chrome for an installed Chrome.

```sh
node matrix.mjs
node verify.mjs --extended
node cli.mjs emit fixtures/positive.py pseudo
node cli.mjs compare fixtures/positive.py fixtures/positive.up
node cli.mjs fuzz fixtures/shop/app/services/positive_total.rb fixtures/net.rb 531
node cli.mjs profile fixtures/dynamic.rb compatible
node test-rack.mjs
node publish-site.mjs
node check-site.mjs
```

The extended run needs Node with TypeScript stripping, gcc, g++, .NET 10 and a compatible SDK. On Windows put the MSYS2 UCRT64 bin directory first on PATH for GCC. The p95 budget is 10 ms for one warm parse and 36 IR runs. Use `--record` with verify, matrix or measure-native to update the reports. The reducer reaches a fixed point under deletion and magnitude simplification. It does not guarantee a globally minimal witness.

With the guest and launcher running, run `node check-studio.mjs --guest` and `node check-layout.mjs`. The first command opens a temporary folder, checks a downloaded patch with Git and stages and rolls back a real guest. Omit `--guest` to skip staging. Set IRON_SHOTS to a local directory for screenshots.

## Reversible project bundles

```sh
node cli.mjs pack fixtures/shop shop.json
node cli.mjs rename shop.json --preview positive_total net app/services/positive_total.rb
node cli.mjs rename shop.json renamed.json positive_total net app/services/positive_total.rb
node cli.mjs unpack renamed.json review-copy
node cli.mjs unpack shop.json original-copy
```

Bundles include regular files, including private files, excluding .git. Keep them local. The limits are 2,000 files and 32 MiB. Rebuild into a new directory. The manifest detects accidental changes. Rename accepts independent Ruby, UP or plan declarations. Review references separately.

## Framework and Ruby boundary

The checked [Ruby DSL](fixtures/routes.rb) generates [Iron routes](../../examples/ruby-endpoint/src/routes.rs) and [OpenAPI](../../examples/ruby-endpoint/openapi.json). It binds the registered total controller, validate_parent filter, trace middleware and GET index routes with one nested resource level. Rebuild with `node generate.mjs`.

```sh
cargo test --locked -p iron-ruby-endpoint
cargo test --locked -p iron --lib orm::
cargo test --locked -p blog --test blog --test admin
cargo test --locked -p iron-jobs --test jobs -p iron-cable --test cable
cargo build --locked --release -p iron-ruby-endpoint
```

Run `./smoke-release.ps1` with PowerShell 7.4 or newer on Windows. This checks a standalone copy of the executable on a temporary port. The other framework tests exercise the existing database adapters, CRUD, jobs and WebSockets independently of the Ruby endpoint.

`node test-rack.mjs` boots only [the trusted adapter fixture](fixtures/fallback.rb) with the Ruby WASM dependency used by verify.mjs. The worker accepts a GET path, query and cookie, returns a bounded body and forwards selected headers. Each request has a deadline and a fresh VM. The Rails inventory scanner remains read-only.

## Practice lab and portability checks

Choose **Trace shared values** in the [browser demo](https://bindles.github.io/iron-core/#demo) for a recursive UP example. The [practice lab](https://bindles.github.io/iron-core/#labs) includes the block editor, revision review, Two Sum exercise, local profiling, interleaving simulator and Rails audit. Select **Save for offline use** while online. A service worker caches the versioned app under this site path. Only lesson progress is saved automatically. Copy edits before leaving. Browser speech needs an installed on-device en-US model. Typed commands and touch work independently.

For the extended local checks, use Node 26, Ruby 3.4.13 with Fiddle, Python 3, Rust 1.97.1 x86_64-pc-windows-msvc, the wasm32-unknown-unknown target and Edge. The Windows lock also depends on the native linker and libraries. The Rails fixture uses railties, actionpack, actionview and activerecord 8.1.4.1, sqlite3 2.10.2 and tzinfo-data. Put the Ruby bin directory first on PATH.

```powershell
rustup target add wasm32-unknown-unknown
gem install railties:8.1.4.1 activerecord:8.1.4.1 sqlite3:2.10.2 tzinfo-data --no-document
$env:IRON_SPEECH_TEST='1'
node --test test/*.test.mjs
node test-semantics.mjs
node debug.mjs
node test-release.mjs
node test-rails.mjs
ruby test-specialize.rb
node bench-core.mjs
node publish-site.mjs
node check-site.mjs
```

Omit IRON_SPEECH_TEST if Windows desktop en-US recognition is unavailable. The optional speech test uses generated WAV streams. Running voice.ps1 without -SelfTest listens for one command on the default microphone.

Run `node release.mjs` to generate the checked Rust binary, native library, RubyGem sources, Python and JS wrappers, WASM, mobile web page and Node HTTP service under target/iron-package. The release test installs the gem in an isolated directory and exercises all bindings. Review the compiler and all generated inputs before using `node release.mjs --pin` for an intentional lock update. Treat that change as a new trust decision. The CLI accepts separate integer arguments. POST /solve accepts a JSON array. Fiddle and ctypes use an aligned i32 buffer and length. Wrappers validate payloads and convert the out-of-domain native sentinel to an overflow exception.

Run `node test-rails.mjs` to reproduce [Rails results](rails-results.json). The test creates in-memory databases, drives requests through Rack, verifies a deliberately bad migration cannot be promoted and compares the report. Use --record only for an intentional trace update. The migration and specialization APIs require explicitly trusted pure calculations. Keep storage and request effects outside the computation.
