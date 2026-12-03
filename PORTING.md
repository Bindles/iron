# Porting the rest of Rails

This is the task system for the rest of the port. It exists because "port
Rails" is not one task: it is a few dozen tasks that differ in size, risk and
what they may touch. Splitting them badly is how a port stalls, so the rules
below are the important part, not the list.

## The rules

1. **One owner per file.** A task card names the files it owns. No two tasks
   running at the same time own the same file, which is what makes them safe to
   run in parallel. A task that needs a file outside its card stops and reports
   instead of editing it.
2. **Behaviour is the contract.** A public path, method or output that existed
   keeps working. A task may add; it may not rename or remove. New behaviour
   ships with tests, and existing tests keep passing unmodified unless the card
   says otherwise.
3. **Each card is one review.** A card lists the API it adds, the tests it
   adds, and how to tell it is done. If a card's work does not fit in one
   focused change, the card was cut wrong; cut it smaller.
4. **The gate is the same for every card:** `cargo fmt --check`, `cargo
   clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`,
   and `cargo run -p rust-anything -- prove .`. A card is done when the gate
   passes with its tests.
5. **No new dependency without a reason the card states.** A network driver or
   an asset pipeline may justify one; a form helper may not.
6. **Subagents do not spawn subagents here.** The orchestrator fans tasks out
   in waves of at most six and integrates between waves. That is the same
   throughput without the coordination cost of a tree of agents, and it keeps
   the file-ownership rule checkable.

## Layers

Tasks are ordered by dependency; a card may only use APIs from layers below it
or from the same wave's cards it does not share files with.

| Layer | Contents |
|---|---|
| 0 | `http`, `params`, `inflect`, `time` — primitives everything sits on |
| 1 | `orm` — models, query builder, associations, migrations, adapters |
| 2 | `controller`, `router`, `session`, `flash`, `logging`, `config` |
| 3 | `view` — engine and helpers |
| 4 | `application`, `server` — the assembled stack |
| 5 | `ironrails-cli`, and the separate crates (mail, jobs, cable, storage) |

## Task cards

Status: `todo`, `doing`, `done`. A card names its layer, its files, and its
acceptance tests.

### Wave A — the core stack (done, 418 tests green)

All six cards below are landed, tested and verified together: `cargo fmt
--check`, `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace` (290 unit tests, 418 in total) were run on the
integrated tree, and `rust-anything prove .` proved 4 of 4 stages.

- **R1 · Router DSL** (2) · `router.rs` — `namespace`, `scope`, `resources`
  `only`/`except`, `member`/`collection` routes, helper prefixes. Tests: prefix
  and helper generation, `only`/`except` counts, nesting.
- **C1 · Controller rescue and response options** (2) · `controller.rs` —
  `rescue_from` (a `Controller` hook the dispatcher consults), `head`,
  `render_template` with status, content type and location. Tests: a handled
  error becomes its response, an unhandled one still 500s, `head` has no body.
- **V1 · Form helpers** (3) · `view/helpers.rs`, `examples/blog/views/posts/_form.html.erb`,
  `examples/blog/tests/blog.rs` — `form_tag`, `text_field`, `text_area`,
  `label`, `select`, `check_box`, `hidden_field`, `submit`, `number_to_currency`.
  The blog's form is rewritten with them, so the end-to-end suite is the proof.
  Landed as `form_tag`/`form_end` rather than a `form_with` block: the view
  engine cannot pass a block parameter to a helper yet, so the fields are
  separate calls. `form_with` with `do |form|` is not supported yet — the
  engine has no helper block parameters, so it is the follow-up card V5, not
  something V2 delivered. Two divergences are recorded rather than papered
  over:
  `check_box` sends no Rails hidden `"0"` companion (a repeated scalar key
  reads as `Many` here, so the pair would not mean unchecked), and
  `form_tag` refuses a method it does not know instead of tunnelling it into
  `update`.
- **A1 · Query aggregates** (1) · `orm/query.rs` — `reorder`, `find_by`,
  `pluck`, `sum`, `average`, `minimum`, `maximum`. Tests on both adapters
  where the behaviour is shared.
- **A2 · Associations** (1) · `orm/associations.rs`, `orm/tests/associations.rs`
  — `has_one`, `has_many_dependent` (Rails' `dependent: :destroy`),
  `has_and_belongs_to_many`, `has_many_count`. Tests for cascade deletes and
  deduplicated joins.
- **A4 · Migration schema operations** (1) · `orm/migrations.rs` —
  `remove_column`, `rename_column`, and a `Migrator::rollback` that undoes the
  last *n* migrations using those operations. Tests: a column removed and a
  column renamed on both adapters, rollback then re-migrate.

### Wave B — the rest of the stack (done, 418 tests green)

- **A3 · ActiveRecord callbacks** (1) · `orm/model.rs`, `orm/callbacks.rs`,
  `orm/mod.rs`, `ironrails-derive/src/lib.rs` — the eight Rails hooks,
  defaulted on `Model` so every existing model compiles unchanged. A
  hand-written impl overrides one; a derived model names it in
  `#[model(before_save = "method")]`, added to the derive by the
  orchestrator because the card could only reach hand-written impls. Hooks
  are synchronous and get no database handle, so `after_create` that saves
  another record is done after `save` returns. Tests: order around insert
  and update, a `before_*` error stopping the write, `before_destroy`
  keeping the row, an `after_*` error rolled back by a transaction.
- **V2 · `content_for`** (3) · `view/engine.rs` — `<% content_for :head do %>`
  collected and yielded by `yield :head` in the layout. Tests: layout sees the
  block, a missing `content_for` yields nothing, escaping.
- **S1 · Conditional GET** (4) · `server.rs` — `ETag` and `Last-Modified` for
  static files, `If-None-Match`/`If-Modified-Since` answered with `304`,
  `Cache-Control`, and `HEAD` answered without a body. Tests: a not-modified
  request, a stale date and a stale tag, a 304 without a body.
- **S2 · Session cookies and `flash.now`** (2) · `session.rs`, `flash.rs` —
  `SameSite=Lax`, `HttpOnly`, `Secure` on the session cookie, an idle expiry,
  and a `flash` message that lives for this request only. Tests: header
  attributes, an expired session, a message that does not survive a redirect.
- **A5 · More validations** (1) · `orm/validation.rs` — `format`, `length_in`,
  `confirmation`, `exclusion`, `numericality`. Tests for each, including the
  message text Rails uses.
- **T1 · `db:rollback` and `db:status`** (5) · `ironrails-cli/src/cli.rs`,
  `ironrails-cli/src/project.rs`, `ironrails-cli/src/main.rs`,
  `ironrails-cli/src/templates.rs` — the two commands, on top of
  `Migrator::rollback` and `Application::migration_status`, plus the generated
  `main.rs` arms and reversible scaffold migrations. Tests: argument parsing
  (the commands themselves need a generated app; the template is covered by
  the generated-project compile test, and the rollback by the library's own
  `Migrator::rollback` tests).

### Backlog — the remaining cards

Not started, in rough order of how much their absence is felt:

- **A6 · Adapters: Postgres, MySQL** (1) — needs a live server to verify; the
  `Adapter` seam and its two-adapter contract test are the shape to copy. Until
  then the README states the omission.
- **A7 · Dirty tracking** (1) — `changed?`, `changed`, `saved_changes`,
  `update_columns`, `reload` keeping or dropping local changes explicitly.
- **A8 · Nested attributes** (1) — `accepts_nested_attributes_for` for
  `has_many`, with rejection of blank rows.
- **A9 · Association conditions** (1) — `where` on `has_many` and eager loading
  of a `through` association for many parents.
- **C2 · More formats and streaming** (2) — `respond_to` beyond HTML/JSON, and
  a body that is streamed rather than buffered.
- **C3 · `around_action`, `skip_before_action`** (2) — the remaining filter
  shapes.
- **R2 · Router extras** (2) — `shallow` nesting, constraints, defaults,
  wildcard segments.
- **V3 · Asset pipeline** (3) — `asset_path`, fingerprinting, include tags.
- **V4 · i18n** (3) — `t()` with per-locale plural rules.
- **V5 · Helper blocks and `form_with`** (3) · `view/engine.rs` — split the
  engine into a parser, a renderer and one owner of the capture state (two
  thread-locals whose correctness depends on render nesting order are the
  reason helper blocks were not added), then pass a block to a helper and
  give the form builder a `do |form|` shape (`form.text_field(...)`).
  Migrate the blog's form and keep the current blockless helpers working.
- **S3 · Compression and ranges** (4) — gzip/br, `Range` for static files.
- **S4 · Request limits and timeouts** (4) — body size caps, slow-client
  timeouts.
- **T2 · A console** (5) — `rails console` equivalent: a REPL with the app's
  environment loaded.
- **M1 · ActionMailer** (5, new crate `ironrails-mail`) — mailers, templates,
  delivery through an SMTP or captured transport, and a test delivery mode.
- **J1 · ActiveJob** (5, new crate `ironrails-jobs`) — jobs, queues, adapters,
  retries, and an inline test adapter.
- **K1 · ActionCable** (5, new crate `ironrails-cable`) — channels over
  WebSockets, subscriptions, broadcasting.
- **G1 · ActiveStorage** (5, new crate `ironrails-storage`) — uploads, disk and
  memory services, variants.
- **D1 · Database-level constraints and MVCC** — documented as a limit of the
  snapshot transaction model rather than a task until a real database at that
  level is an adapter.

One integration gap the cards could not close within their ownership was
closed by the orchestrator: the router's fallback in `application.rs` now
passes the request's headers to `server::fallback_with`, so a conditional
GET reaches the static handler through the real router (a test drives it
through `Application::call`). `#[model(before_save = "method")]` in the
derive is that same integration: the callbacks card could only offer
hand-written `Model` impls, so the derive was extended to forward a hook to
a named inherent method.

## What "done" means for a wave

The wave's cards are integrated by the orchestrator, not by the cards: module
declarations, re-exports, `prelude`, the README's tables and its "Not
implemented" list are edited once, after the wave, so no two cards race for
them. Then the gate runs, and the next wave starts only on a green tree.
