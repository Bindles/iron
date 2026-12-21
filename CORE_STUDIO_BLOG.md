# Edit in Ruby. Run in Rust. Ask the bridge.

A framework can be pleasant for a person and still be closed to a coding agent.
The agent can read the files, but it cannot see what the running process
believes: which revision is serving, which edit was refused and why, or what
the last request did. The Iron Core Studio slice closes that gap for one small
part of Iron.

The slice is narrow on purpose. An application in `core/app.up` declares one
model, one validation, one resource and one controller with the five REST
actions. The same tree can be read and edited as UP, Ruby, Python or Rust.
`iron core sync` prints the canonical UP, every view, one self-contained
`src/generated_core.rs` and the `iron:core` block in `src/routes.rs`. `iron dev`
watches `core/`, applies an edit, rebuilds when the generated Rust changed and
keeps serving the last good build when an edit is refused. The read-only MCP
bridge adds `get_core_state` beside the five existing tools, so an agent can
ask which tree is live, which process is serving it and what went wrong.

The manual is in [`CORE_STUDIO.md`](CORE_STUDIO.md), the runnable example is in
[`examples/core-studio/`](examples/core-studio/README.md), and the next phase
is [`CORE_STUDIO_2.md`](CORE_STUDIO_2.md).

## One tree, four printings, one runtime truth

The first decision was where truth lives. A translator that has a Ruby parser
and a separate Python parser will eventually disagree with itself. So the crate
`iron-up` holds one tree in `src/ast.rs`. UP, Ruby, Python and Rust are
printings of that tree, and every parser returns the exact tree or refuses the
source. The round-trip suite proves all 16 ordered pairs over three sample
programs and 100 deterministic random programs, and the behavior suite compiles
the printed Rust with `rustc` and compares it line by line with the tree
interpreter.

Two rules follow from that decision and hold for every part of the slice:

- **Exact or refuse.** A construct the tree cannot hold is refused; it is never
  approximated. Every refusal starts with `Rust-only: `, names the file and,
  when the parser knows it, the line. Since a later core version may give the
  construct a tree shape, printer, parser and tests, the message says which
  side owns it today: Rust. A refusal before the write step writes no file.
- **No AI in the translation path.** Parsing, printing, emitting and checking
  are plain deterministic Rust. There is no model call and no guessing step.
  Metaprogramming in the source is refused, not emulated. Comments and names
  live in the tree, so parsing a printed form gives an equal tree, and the
  revision is the first 12 hex digits of the SHA-256 of the canonical UP bytes.

The emitter needs names for its support code. If a model field or controller
were called `Store`, `Value`, `Context` or `OnceLock`, the generated Rust would
not compile. Those names, and the other fixed names in the generated support
code, are refused in every form like keywords, so an accepted tree always
emits compilable Rust. The emitter test refuses an invalid tree before it
writes any code, and the example test checks that the checked-in
`src/generated_core.rs` equals `emit_iron` byte for byte.

## The loop in five moves

1. **Edit.** Change `core/app.up`, or exactly one view under `core/views/`.
   The example checks in the same tree as `blog.rb`, `blog.py` and `blog.rs`.
2. **Sync.** `iron core sync` parses the input, validates the tree, prints
   canonical UP and the views, and writes `src/generated_core.rs` and the
   `iron:core` block only when their bytes differ. `--from VIEW` accepts a view
   as the input; `--check` writes nothing and fails when any file is out of
   date. While `iron dev` runs, `core/app.up` wins over a view edit in the same
   scan, one changed view becomes the input, and two changed views, a removed
   view, an unknown file or out-of-core source are refused.
3. **Rebuild.** A sync that changed the generated Rust or the routes block sets
   `runtime_changed: true`; the normal Rust watcher rebuilds and restarts the
   child. A comment-only edit changes the revision without a restart.
4. **Serve.** `iron dev` records which revision the serving process was built
   from. The generated controller is plain Iron Rust: a `#[iron::controller]`
   with the five actions over an in-memory store, JSON body checks and the
   declared presence rule and destroy guard.
5. **Observe.** The loopback-only MCP bridge answers `get_core_state` with the
   revision, the serving generation and revision, `in_sync`, the canonical file
   SHA-256, the views, the generated outputs, the concept tree, the last sync
   and any standing refusal. `get_errors` adds a `kind: "core"` entry while a
   refusal stands. `list_routes` and `check_route` see the six routes from the
   generated `resources_only` line. There is no write tool and no shell tool.

## The bug the audit caught

The first version adopted the running child as serving a new revision after any
sync whose generated Rust did not change. That looked harmless for a
comment-only edit. It was wrong in two cases: when the first build had failed
and no child was serving, and when a rebuild was pending and the child was
still serving an older revision. In both cases `serving.in_sync` could become
`true` for a revision the process had never run.

The fix put the rule in one function, `CoreState::record_synced(report,
adopt_runtime)`. The dev loop passes `!rebuild_pending`; the state adopts the
child only when the child was already serving the previous good revision and no
rebuild is pending. A failed first build or a failed rebuild is never adopted,
and `serving.in_sync` stays `false` until a build actually serves the current
revision. A real-process test starts `iron dev`, edits a Ruby view and checks
that the serving revision follows the rebuild on a new generation, breaks
`core/app.up` and checks the refusal through `get_core_state` and `get_errors`,
then restores the canonical bytes and checks that the error clears and
`in_sync` becomes true again. The rule is a state-machine test, not a comment
in a handler.

## What the slice does not claim

Core v0 is one model, one presence rule, one resource, one controller, five
actions and one destroy guard. Everything else is refused, including a second
model, another validation rule, a guard in another action, ERB templates, a
database, filters, sessions and auth. The generated store is in memory, so a
reload starts empty. A view is an exact printing of the tree, not a place for
custom code. `iron-up` is unpublished. The rest of Iron, including the
standalone Iron Core experiment in `tools/iron-core/`, is not changed by this
slice; the two share a name and little else.

The honest evidence at the slice pass on 2026-12-21 is command-shaped:
`cargo test -p iron-up` passed 31 tests (3 unit, 4 behavior, 3 demo, 6
refusals, 7 Iron emitter, 8 round-trip); `cargo test -p core-studio` passed 3
tests, including the checked-in views, the generated-file equality and an
HTTP-versus-interpreter comparison over the full behavior script; after CS-02
the two counts are 32 and 7. `cargo test -p iron-cli --bin iron -- core mcp
parses_core_sync` passes 30 tests; the real-process tests
`dev_core_process` (3; the third builds a copy of `examples/core-studio`
with `iron dev` and checks that an edited destroy guard is served over HTTP)
and `dev_mcp_process` (1) pass; and
`bash examples/core-studio/smoke.sh` runs the sync check, the crate tests and a
live HTTP CRUD run. None of these numbers is a full workspace claim.

## What comes next

[`CORE_STUDIO_2.md`](CORE_STUDIO_2.md) is the Phase 2 plan: lift the smallest
limits first. The durable JSON store selected by `IRON_CORE_DATA` shipped as
CS-02 on 2026-12-21 (when the variable is unset, dev and tests keep the
in-memory store). Next come a guard in `update`, validation breadth, and
multiple resources without associations. Later cards add a deploy shape and a
behavior replay command so the tree interpreter becomes a portable check
against a running HTTP app. The three rules do not change: exact or refuse, no
AI in the translation path, read-only MCP.
