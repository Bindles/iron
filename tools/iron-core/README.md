# Iron Core · from a Ruby edit to a running service

[UP Lang 0.1 and bounded comparison guide](UP.md) · [Working UP program](fixtures/positive.up)

[Interactive demos and Kanban](https://bindles.github.io/iron-core/) · [Specification](SPEC.md) · [Acceptance cards](BOARD.md) · [Iron framework](../../README.md)

This experiment takes one Ruby method, turns it into typed operations, and uses those operations for editable pseudocode, replay, translated source, native verification and a reloadable HTTP handler. The original Ruby and its source locations remain available during translation.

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

Drag Energy to Satellite. The sum of squares is 135. Change the property to radius and the multiplier to 1. Scrub the trace, select a generated line to return to the source and choose Verify Rust. Edit plan preserves the original Ruby as a disabled component if you change the plan before switching back. Scene data stays in this browser. Export before changing origins.

Open Project map. Click a caller, jump to a declaration and create a task. You can select the Ruby service task and try the method in the scene. Directory selection reads up to 500 supported files, 160 KB each and 8 MB total. Static links cover common relative JS/TS, Python, Ruby, Rust, Java and C family import forms. Dynamic loading, aliases and package resolution can be missing. Task labels and line numbers live in local storage keyed by folder name and file list. Reopen the same file list to recover them. Line numbers can drift. Edited files stay in memory until downloaded. Save patch before leaving and review with `git apply --check scene-changes.patch` in your own checkout.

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

The Rails scanner checks selected UTF-8 files up to 16 KiB and skips symlinks. The fixture reconstructs four files, identifies one candidate and reports zero verified migrations. Reconstruction means byte identity. A candidate still needs behavioral tests. No Rails application is booted.

## Update the public record

Edit BOARD.md and SPEC.md here. From this folder run `node publish-site.mjs` to generate the static preview in the Iron site. Pass the path to a local portfolio checkout's iron-core directory as an extra argument to copy the same files there. Review the changes before publishing. The browser demo runs the interpreter and shows generated code. Native evidence comes from the local tests above.

## Hot reload measurement

Run `node measure-live.mjs` only against the dedicated clean Ruby guest with no concurrent writers. It stages 100 distinct edits, each in a fresh Node process, checks three vectors through rustc, polls the warm host and restores the original handler. [Raw results](live-results.json) on Windows recorded 205/247 ms staging p50/p95 and 933/1412 ms end-to-end p50/p95. All 2,190 background probes returned the correct result for their revision. The memory figure describes the monitor only. Cold host initialization, server memory and higher concurrency still need measurement.

## Apply a script from Scene Lab

Start the dedicated reload host as described above. In tools/iron-core run `node serve.mjs --guest` instead of the normal launcher. Choose Hot reload → Refresh → Apply in Scene Lab. Only the selected script is staged. The current input and three reference inputs must pass native verification. The dialog checks the actual serving hash before reporting success. A stale base is refused. Roll back restores the previous generated file for this server session. Closing the dialog does not cancel an in-flight build. Refresh to check the live revision.

Use one writer per guest. Do not run the file watcher or another benchmark concurrently. This opt-in mode writes only the local demo guest and is intended for trusted local development. The normal launcher disables staging. Run `node test-guest.mjs` against a clean dedicated demo to verify apply, stale-edit rejection, invalid input rejection, rollback and unchanged-source handling.

[Current handoff](HANDOFF.md)
