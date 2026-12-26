# Iron Core v0 round-trip report

Branch: `feat/iron-core-roundtrip` (pushed to origin; PR #2 open).
Crate: `crates/up` (`iron-up`). Workspace member added; no existing Iron behaviour was changed.

## What is proven

Iron core v0 is a small, declared part of the Iron shape. One in-memory tree
(`src/ast.rs`) is the truth. UP, Ruby, Python and Rust are exact printings of
that tree. A parser returns the exact tree or refuses the source. Every
refusal, in every form and from tree validation, starts with the plain label
`Rust-only`. No AI, no guessing step and no metaprogramming sit in the
translation path.

The core covers:

- One to three units per program. Each unit has one model with an
  `id: integer` field and more fields of type `integer`, `string` or
  `boolean`, one REST resource route (a segment such as `posts`) and one
  controller with exactly five simple actions: `index`, `show`, `create`,
  `update` and `destroy`.
- Up to four validation rules per model, one per kind in declared order:
  `presence` and `length min N max M` on a string field (`min >= 1`,
  `max >= min`, inclusive, counted on the untrimmed value), `range min N max M`
  on an integer field (inclusive) and `unique` on a string or integer field;
  each rule accepts an optional custom message.
- Relations: `belongs_to Parent <fk> delete cascade|restrict` and
  `has_many Child`, agreed in both directions with cycles refused; nested
  routes filter children by the parent key.
- Query declarations `filter <field>` and `sort <field>` with AND filters and
  stable sorts. Optional `respond html` (Ruby/Python `RESPOND_HTML = true`,
  Rust `<MODEL>_RESPOND_HTML`) adds `new` and `edit` routes and HTML forms.
- All of these constructs are printed and parsed in UP, Ruby, Python and Rust,
  interpreted, emitted to Iron Rust (including SQLite schema v1 via
  `IRON_CORE_DATA=sqlite://<path>`), generated randomly and tested.
- A `destroy` guard always (`if field is literal`, reject with a 4xx-5xx status
  and message; else delete) and an optional `update` guard with the same shape,
  checked after the record is found and the body is parsed and before
  validation.
- Names and comments on the program, model, fields, resource, controller and
  actions. Comments and names are stored in the tree.

UP is the readable middle text form. The tree is the single source of truth for
all four forms.

## Evidence gate and support matrix

Every direction below is tested with random programs and with the three sample
programs. A cell is supported only because tests pass for it; grow a construct
only by adding its printer, parser and tests in the same change.

| From \ To | UP | Ruby | Python | Rust |
|---|---|---|---|---|
| **UP** | supported | supported | supported | supported |
| **Ruby** | supported | supported | supported | supported |
| **Python** | supported | supported | supported | supported |
| **Rust** | supported | supported | supported | supported |

Tests that hold this matrix:

- `crates/up/tests/roundtrip.rs`
  - `demo_and_samples_roundtrip_in_every_direction`: blog, order and booking
    samples through all 16 ordered pairs, with canonical reprint checks.
  - `random_programs_roundtrip_in_every_direction`: 100 deterministic random
    programs (seeds 1–100) through all 16 ordered pairs. This is 1,600 directed
    program/direction checks; each printed target is parsed and compared to the
    original tree.
  - `random_programs_survive_a_four_form_cycle`: 25 random programs through
    UP → Ruby → Python → Rust → UP.
  - Edit tests: the reject message, reject status, condition literal and a
    field name can be edited by hand in every form and parse back to the
    expected tree.
  - `crlf_line_endings_normalize_to_the_same_tree`: all four parsers normalize
    CRLF input.
- `crates/up/tests/refusals.rs`: unsupported constructs in each form are
  refused, and every refusal message starts with the plain label `Rust-only`.
  Python non-canonical indentation (stripped, extra and mixed) is refused, and
  tree validation errors carry the same label.
- `crates/up/tests/behavior.rs`:
  - `interpreter_runs_crud_validation_and_the_condition` checks CRUD, 404,
    presence validation, the destroy condition and id assignment.
  - `compiled_rust_matches_the_interpreter_for_sample_programs`: the blog,
    order and booking samples are printed to Rust, compiled with `rustc`, run
    on a deterministic request script, and compared line by line with the tree
    interpreter.
  - `compiled_rust_matches_the_interpreter_for_a_random_program`: the same
    comparison for random seed 42.
- `crates/up/tests/behavior.rs` Phase 3 coverage: the studio interpreter runs
  queries, validation depth and relations; the 119-step studio script covers
  queries, unique, range and relations; compiled Rust matches the interpreter
  for every seed of the random generator (including filters, sorts, range,
  unique, custom messages, HTML and one relation), and the random coverage
  test asserts every construct appears.
- `crates/up/tests/iron.rs` Phase 3 coverage: every random program emits its
  names, fields, guards and routes (including HTML `new`/`edit` actions and
  `app.nested` lines); emitted SQLite, HTML and validation helper tests run
  through `examples/core-catalog`.
- `crates/up/tests/demo_files.rs`: the four files in `demo/` are exact canonical
  printings of the demo tree and parse back to it; coverage is 32/32 app lines
  and out-of-core source is refused by the coverage function.

## Demo app and coverage

The demo is a small blog app in `crates/up/demo/`:

- `blog.up`
- `blog.rb`
- `blog.py`
- `blog.rs`

It declares a `Post` model (`id`, `title`, `published`), a presence rule on
`title`, the `/posts` resource, a `PostsController` with `index`, `show`,
`create`, `update` and `destroy`, and this condition: if `published` is `true`,
reject deletion with `409` and `"Published posts cannot be deleted"`.

**Coverage: 32 of 32 non-blank, non-comment UP app lines are inside the core
(100.0%).** `coverage_of_up` in `src/demo.rs` parses the UP source into the core
tree, prints the canonical core lines from that tree, and counts source app
lines that match a core line. A source with an out-of-core line is refused, not
scored as partial coverage. The canonical UP demo is 48 lines including
comments and blank lines; the four printed files total 310 lines (UP 48, Ruby
76, Python 68, Rust 118). Infrastructure such as the interpreter, parsers,
printers and test harness is not counted as app code. This is coverage of the
demo app, which was authored inside v0; it is not a coverage claim for the full
`examples/blog` app, because v0 has no importer for that app and cannot express
most of it.

## Test results on this machine

Phase 3 rerun on 2026-12-21, Windows x86_64 GNU: `cargo test -p iron-up
--tests` passed 46 tests (6 unit, 11 behavior, 3 demo, 12 emitter, 6 refusals,
8 round-trip); `cargo test -p core-studio` passed 10; `cargo test -p
core-catalog` passed 5; `cargo test -p iron-cli --test core_parity` passed 1
(printed Ruby and Python views each replay all 119 steps); `cargo check -p
core-studio -p core-catalog` passed with zero warnings. The earlier baseline
record follows.

Run on 2026-12-20, Windows x86_64 GNU, rustc 1.100.1:

- `cargo test -p iron-up`: 24 tests passed, 0 failed (3 unit, 4 behavior, 3
  demo, 6 refusal, 8 round-trip).
- `cargo clippy -p iron-up --all-targets -- -D warnings`: passed.
- `cargo fmt -p iron-up -- --check`: passed.
- `iron-up check` on each of the four demo files: all four printed `ok: model
  Post, resource /posts, 5 actions; all four forms round-trip`.
- `iron-up coverage`: `32/32 non-blank, non-comment UP lines inside core
  (100.0%)`.
- `ruby -c crates/up/demo/blog.rb`: `Syntax OK` (Ruby 4.0.6).
- `rustc --edition=2021 --crate-type lib --emit=metadata ... demo/blog.rs`:
  the standalone Rust printing compiles as a library.
- Python is not installed on this machine. `demo/blog.py` was checked by its
  parser/printer round trip and canonical indentation check, not by a Python
  interpreter.
- `cargo test --workspace --locked`: stopped before running tests with a
  pre-existing compile error in an untouched crate:
  `crates/iron-auth-api-fixture/tests/api.rs:16` has an `AuthConfig` initializer
  that lacks `email_rules`, `modules` and `views_dir`. Those fields were added
  at branch base `HEAD` (`701f08c`, from commit `852be1f`), and the fixture was
  not updated there. This work changes only `Cargo.toml`, `Cargo.lock` and the
  new `crates/up/` directory, so no existing Rust source or test was modified.
- `cargo test --workspace --locked --exclude iron-auth-api-fixture
  --no-fail-fast`: 4,662 passed, 1 failed, 58 ignored. The one failure is
  pre-existing and unrelated: `iron-conformance --test shared` test
  `fixture_spec_matches_contract_and_shared_cases` reports
  `auth.scopes.sign_in_and_logout_isolation` step 4 `GET /admin/auth/login` is
  not in the fixture routes (test and fixture are untouched by this work).
  All other existing test targets and doctests passed.

## How to run

From the repository root (`work/iron-auth-mail`):

```sh
# All crate tests (includes the compiled-Rust comparisons; needs rustc)
cargo test -p iron-up

# Print the demo app in all four forms
cargo run -p iron-up -- demo

# Parse one form and verify all four round trips
cargo run -p iron-up -- check up crates/up/demo/blog.up

# Convert between forms
cargo run -p iron-up -- convert up ruby crates/up/demo/blog.up
cargo run -p iron-up -- convert ruby rust crates/up/demo/blog.rb

# Show the coverage number
cargo run -p iron-up -- coverage

# Lint
cargo clippy -p iron-up --all-targets -- -D warnings
```

The CLI language names are `up`, `ruby`, `python` and `rust` (aliases `rb`,
`py`, `rs`). The interpreter and compile harness are library code in
`src/interp.rs` and `src/compiled.rs`.

## What is missing

Core v0 is deliberately small. It does not include:

- ERB/HTML templates, layouts, helpers or forms; migrations, schema or tables;
  ORM queries, associations, adapters, transactions or callbacks.
- More than three units; relations between units; nested resources,
  namespaces, scopes, member/collection routes, custom routes, `new`/`edit`
  actions or custom action names.
- Filters, strong parameters, flash, redirects, sessions, CSRF, auth, uploads,
  mail, jobs, WebSockets, admin screens or streaming. List queries cover only
  `limit` (1..=100) and `offset` (0 or more) on `index`.
- Validation rules other than presence and length; more than two rules; two
  rules on one field; validation on non-string fields; error message
  customization for validation or not-found responses.
- Conditions other than one `field == literal` guard in `destroy` and one in
  `update`; compound conditions; conditions in other actions; other control
  flow or expressions.
- Python or Ruby as runtime engines. Both are views and edits only; runtime
  truth is Rust and fast preview is the tree interpreter.
- Arbitrary handwritten Rust, Ruby, Python or UP outside the declared canonical
  subsets; lossless formatting of arbitrary source; multiple functions/classes
  or multi-file app layout.
- Direct extraction or execution of `examples/blog` as a v0 core program.

## Refused constructs and why

The rule is exact or refuse. A construct that the tree cannot hold, or that
cannot be parsed back without guessing, is refused. It is never approximated.
Every refusal starts with `Rust-only` (for example `Rust-only: Ruby outside Iron
core v0: ...`), because these constructs stay Rust-only until a later core
version gives them a tree shape, printer, parser and tests.

Blank lines, CRLF line endings, trailing spaces on lines and comments, and
canonical whitespace are normalized. UP and Ruby normalize leading indentation;
Rust compares tokens after `syn` parses the file, so formatting whitespace is
normalized there too. Python code indentation must match the canonical
four-space block layout, because indentation is Python block structure; a
stripped, over-indented or mixed-indent file is refused as malformed Python.
UP, Ruby and Python use strict canonical line templates: a line is either an
exact supported template or it is refused.

### Core-level refusals (all four forms)

- **Zero units or more than three units; duplicate model, controller or
  resource segment names; cross-resource constructs; missing model, resource,
  controller or validation.** Every unit owns its model, resource and
  controller.
- **Missing `id: integer`; duplicate, unknown or reserved names; wrong name
  case; model/controller/resource links that do not match; model name equal to
  controller name.** These break the fixed convention or collide in at least
  one target language.
- **Any field type other than `integer`, `string` or `boolean`; validation on
  a non-string field; more than two rules, two `presence` or two `length`
  rules, two rules on one field, `min` below 1 or `max` below `min`; condition
  value type different from the field; condition on `id`; reject status outside
  400–599; empty or control reject message.** These are outside the declared
  core types and semantics.
- **Any controller action outside `index`, `show`, `create`, `update`,
  `destroy`; missing or duplicate actions.** The five simple CRUD actions are
  the whole controller contract.
- **Comments that span lines in the tree; comments inside fixed action bodies
  or with no attached node; trailing comments on code lines in Rust, Ruby and
  Python.** They cannot be preserved exactly in the tree.

### Rust

Every refusal from every form, including all lists below, starts with the plain
words `Rust-only`. Rust-specific refusals are:

- **Functions and methods:** `async`, `const`, `unsafe`, `extern`, generic,
  variadic, trait methods or extra associated items; a controller method
  outside the five actions; a missing `new` or a `new` that is not first.
- **Items:** `use`, `mod`, `enum`, `union`, `trait`, trait alias, macro
  invocation, type alias, `static`, `extern crate`, foreign modules, trait
  implementations, extra `impl` blocks, extra structs, top-level functions or
  constants. The core has one model struct, one validation function, two route
  constants, one controller struct/impl and one fixed `RuntimeError` helper.
- **Field types:** tuple/unit structs, generic or multi-segment field types, and
  any type other than `i64`, `String` or `bool` (for example `Vec`, `HashMap`,
  `Option`, `f32`, references or arrays). They cannot be stored in the core's
  field type set.
- **Comments:** doc comments (`///`, `//!`), block comments (`/* ... */`),
  comments attached to code lines and comments not attached to a supported
  node. They fall outside the canonical comment model.
- **Literals and expressions:** float, character, byte, byte-string, raw or
  suffixed literals, out-of-range integers, non-integer reject statuses,
  non-string reject messages; `match`, loops, closures, macros or any extra
  statement/expression; condition operators other than `==`; a second
  condition; destructuring or rest fields in `RuntimeError`.
- **Changed fixed shape:** any change to a signature, derive list, route
  constant, helper body, fixed 404/422 status, validation message, not-found
  message, statement order or type that the tree cannot represent. After
  extraction, the parser compares canonical tokens; any remaining difference is
  refused as `Rust-only`.
- **Why:** these constructs cannot be printed in UP, Ruby and Python and parsed
  back to the same tree. Rust remains the runtime truth for them; they stay
  out of the core.

### Ruby (canonical plain-class subset only)

- **Any line outside the generated class/constant/method template:** `eval`,
  `send`, `class_eval`, `module_eval`, `define_method`, `require` or gems,
  metaprogramming, extra statements or methods, custom method signatures,
  altered body lines, second/reopened classes or multiple models/resources.
- **Different field tables or accessors:** non-symbol field types, fields that
  do not match `FIELDS` and `attr_accessor`, or a validation message different
  from the message derived from the field.
- **Other syntax:** single-quoted or other string forms, `nil`/float/symbol or
  other condition literals, comments in method bodies, trailing comments and
  comments attached to no node.
- **Why:** Ruby is a view/edit form, not a runtime engine. The subset uses plain
  classes, constants and methods with no metaprogramming, no open classes and
  no gems. Anything else cannot round-trip exactly.

### Python (canonical plain-class subset only)

- **Any line outside the generated class/constant/method template:** imports,
  decorators (`@staticmethod`, `@classmethod`, etc.), `eval`, `exec`, `compile`,
  metaclasses, `async`/`await`, lambdas or comprehensions outside the fixed
  `next(...)` expressions, extra statements or methods, custom signatures,
  altered bodies, code after the controller or a second class.
- **Different field declarations:** annotations other than `int`, `str` or
  `bool`; defaults other than `0`, `""` or `False`; a validation message
  different from the derived message.
- **Other syntax:** single-quoted, f-string or bytes literals, `None`/float or
  other condition literals, comments in method bodies, trailing comments and
  comments attached to no node.
- **Indentation:** stripped, over-indented, mixed or otherwise non-canonical
  code indentation. The parser checks each code line against the canonical
  four-space block layout after parsing, so malformed Python indentation is
  refused instead of being silently rewritten.
- **Why:** Python is a view/edit form, not a runtime engine. The subset is plain
  classes, annotations and methods with no metaprogramming and no imports.
  Anything else cannot round-trip exactly.

### UP

- **Unknown field types, validation rules, actions or action body lines;
  missing or extra lines; multiple validations; condition operators other than
  `is`; unsupported literal forms; comments inside action bodies or at end of
  file; any syntax outside the declared grammar.**
- **Why:** UP is the declared text grammar for the core. A construct that has
  no rule in that grammar is refused rather than guessed.

## Limits of this evidence

- Round-trip tests prove exact preservation of the tree for generated random
  programs and the sample programs inside the declared domain. They do not
  prove semantic equivalence for arbitrary programs.
- The compiled-Rust comparison runs deterministic request scripts on the
  sample programs, multi-unit programs, random programs and a JSON behavior
  script. It is a behavior check for those programs and scripts, not a formal
  proof for all inputs.
- Ruby and Python are not compiled or run by this crate. Ruby syntax was
  checked for the demo file only. Python has no local runtime or interpreter
  syntax check here; its round trip and indentation layout are checked by this
  crate's parser only.
- This crate prints Iron Rust for the core tree; Iron's router, ORM,
  controllers and hot reload for non-core apps are outside this crate.

## Core Studio additions (2026-12-21)

After the round-trip proof, the same branch added what the Core Studio vertical
slice needs (see `CORE_STUDIO.md`):

- `ParseError` now carries an optional source line (`line()`, `at_line`,
  `with_line_fallback`). The UP, Ruby, Python and Rust parsers attach the line
  where they know it; `Display` and `message()` are unchanged. Refusals from
  source parsing therefore name a line; refusals from tree validation, the
  Rust token comparison and the emitter carry no line.
- `src/iron.rs` adds the Iron Rust emitter. `emit_iron(&Program) ->
  Result<String, ParseError>` validates the tree and writes one self-contained
  `generated_core.rs`: the model struct, a `OnceLock<Mutex<Store>>` store (in
  memory by default, or a JSON file selected by `IRON_CORE_DATA` with load
  checks, atomic temp-file save, `500 {"error":"core store: <detail>"}` errors,
  rollback of a failed save and refusal of an exhausted id space; see
  `CORE_STUDIO.md`), JSON helpers, the
  validation function, and a `#[iron::controller]` struct and impl with the
  five actions. `emit_routes_block(&Program)` writes
  the two lines for the `iron:core` block in `src/routes.rs`. An invalid tree is
  refused before any code is emitted.
- `crates/up/tests/iron.rs` (8 tests): emitted Rust is deterministic and wired
  for Iron, an invalid tree is refused before any code, refusals carry source
  lines, string and integer guards use Rust escapes, a view round trip keeps
  the emitted Rust equal, every one of 100 random programs emits its names,
  fields and guard, the emitter carries the durable store code for
  `IRON_CORE_DATA`, and the names the emitted support code needs (`Store`,
  `Value`, `Response`, `Status`, `Context`, `Mutex`, `MutexGuard`, `OnceLock`)
  are refused in every form and by the emitter, so an accepted tree always
  emits compilable Rust.
- `examples/core-studio` is the proof app. `iron core sync` (in `iron-cli`)
  turns `core/app.up` or a single edited view into canonical UP, the views,
  `src/generated_core.rs` and the `iron:core` block; `iron dev` applies the same
  rules on each core edit, rebuilds when the generated Rust changes, and shares
the core state with the read-only MCP bridge (`get_core_state`).
- `cargo test -p iron-up`: 32 tests passed, 0 failed (3 unit, 4 behavior, 3
  demo, 6 refusal, 8 emitter, 8 round-trip).

## Phase 2 additions (2026-12-21)

CS-03 to CS-07 completed the core v0 surface (see `CORE_STUDIO_2.md`):

- **Update guard (CS-03).** `ActionKind::Update(Option<Condition>)` shares
  `Condition` with `destroy`. UP, Ruby, Python and Rust print and parse
  `if <field> is <literal>` / `reject <status> "<message>"` / `else` / `validate` /
  `update` inside the update action. The guard runs after the record is found
  and the body is parsed and before validation; `concepts.controllers[].conditions`
  names it `condition.<Controller>.update`.
- **Length rule (CS-04).** `Model.validation` is an ordered list of zero to two
  rules (`presence`, `length min N max M`); both runtimes return the first
  failing message (`<Field> is too short (minimum is N characters)` or
  `... is too long (maximum is M characters)`) with `422`.
- **One to three units (CS-05).** A program holds one to three independent
  units, each with its own model, segment, controller and store. Duplicate
  model, controller or segment names and cross-resource constructs are refused.
  `emit_iron` writes one model, store, validation function and controller per
  unit; `emit_routes_block` writes one `resources_only` line per unit.
- **Generated store breadth.** Per-unit stores read `IRON_CORE_DATA` (a file
  for one unit, a folder of `<segment>.json` files for several). Every store
  use, reads included, reloads the file from disk (a missing file reloads as
  empty), so a read sees another process's committed save and a fixed file
  recovers without a restart. Every write takes an OS lock on `.<name>.lock`
  beside the store and reloads the file fresh under the lock; the lock wait is
  bounded (`try_lock` every 10 ms for up to 2 s) and a held lock answers 500
  with `the store lock is still held after 2000 ms; try again`.
  `index` accepts `?limit=&offset=` (1..=100, default 100; 0 or more, default
  0) and refuses bad, repeated or unknown parameters with
  `400 {"error":"invalid query: <detail>"}`. Every JSON answer and the `204`
  carries `x-iron-core-revision: <revision>`.
- **Contract output (CS-07).** `src/openapi.rs` prints the OpenAPI 3.1 document
  (per-resource paths, `limit`/`offset` parameters, schemas with
  `x-iron-presence`, `minLength`, `maxLength`, `x-iron-id-assigned`, guard
  notes, `Error` schema and rejection responses; request bodies for POST, PATCH
  and PUT use an input schema with every field except `id`); `behavior_json` (in
  `src/behavior.rs`) serializes the behavior script as JSON steps for
  `iron core script` and `iron core verify --base URL`.
- **Random generator and demos.** `random.rs` covers one to three units, zero
  to two validation rules with length bounds, and guarded or unguarded updates;
  the `article` demo has both rules and an update guard, and the `catalog` demo
  has two units (`Post`, `Comment`) with a Comment update guard.
- `cargo test -p iron-up`: 44 tests passed, 0 failed (6 unit, 9 behavior, 3
  demo, 6 refusal, 12 emitter, 8 round-trip). Two of the unit tests check the
  OpenAPI request bodies (no `id`, all other fields required) and the
  multi-unit document with its guard notes; the nine behavior tests compare
  the tree interpreter and compiled Rust on the sample programs, multi-unit
  programs, random programs (including guards, length rules and several units)
  and a JSON script.
