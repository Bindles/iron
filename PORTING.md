# Porting the rest of Rails

This is the task system for the rest of the port. It exists because "port
Rails" is not one task: it is a few dozen tasks that differ in size, risk and
what they may touch. Splitting them badly is how a port stalls, so the rules
below are the important part, not the list. The later production and adoption
cards are in [`SUPREMACY.md`](https://github.com/Bindles/iron/blob/main/SUPREMACY.md).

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
   and `cargo run -p rust-anything -- prove . --timeout 2400`. A card is done
   when the gate passes with its tests.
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
| 5 | `iron-cli`, and the separate crates (mail, jobs, cable, storage) |

## Task cards

Status: `todo`, `doing`, `done`. A card names its layer, its files, and its
acceptance tests.

Counts in a landed card are the gate at the moment that card landed; they are
historical, not current totals. The current counts are the README's test line
and the stage 7 status below, which the gate measures on the tree as it stands.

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
  Landed first as `form_tag`/`form_end`; `form_with do |form|` arrived with
  wave D's V5 once the engine had one owner of the capture state. Two
  divergences are recorded rather than papered over:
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
  `orm/mod.rs`, `iron-derive/src/lib.rs` — the eight write hooks and the two
  load hooks,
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
- **T1 · `db:rollback` and `db:status`** (5) · `iron-cli/src/cli.rs`,
  `iron-cli/src/project.rs`, `iron-cli/src/main.rs`,
  `iron-cli/src/templates.rs` — the two commands, on top of
  `Migrator::rollback` and `Application::migration_status`, plus the generated
  `main.rs` arms and reversible scaffold migrations. Tests: argument parsing
  (the commands themselves need a generated app; the template is covered by
  the generated-project compile test, and the rollback by the library's own
  `Migrator::rollback` tests).

### Wave C — changes and direct writes (done, 427 tests green)

- **A7 · Dirty tracking** (1) · `orm/dirty.rs`, `orm/tests/dirty.rs` —
  `Tracked<M>` keeps the row a model was loaded from and diffs against it:
  `changed()`, `is_changed()` (`changed?`), `changes()`, `saved_changes()`,
  direct `update_columns` without callbacks or timestamps (a named divergence:
  the written columns are recorded in `saved_changes`, where Rails leaves it
  untouched), and `reload` with `Reload::DiscardChanges` /
  `Reload::KeepChanges`. Tests: load then mutate, save and saved changes, both
  reload policies on both adapters, direct updates skipping a callback and a
  timestamp, an adapter-assigned id, and a rejected local id change.
  Landed as a wrapper rather than model methods: Rust fields are written
  directly, so a bare struct has no setter to hook; the baseline is explicit
  at the call site, and the change names map `changed?` → `is_changed()`.
  An insert's `saved_changes` reports only the timestamps the write added,
  not the initial fields or the adapter-assigned id; Rails reports those too,
  and that second difference is deliberate as well.

### Wave D — layer 5 and the remaining display gaps (done, 594 tests green)

The fifteen cards below landed in three fan-out waves and one orchestrator
turn, then were integrated here (module declarations, re-exports, prelude,
README and PORTING counts) before the gate ran: 594 tests pass, the prover
still proves 4 of 4 stages, and `fmt`/`clippy` are clean. The count is wave
D's own; later waves raised it, and wave E's heading records the current one.

- **A8 · Nested attributes** (1) · `orm/nested.rs`, `orm/tests/nested.rs` —
  `accepts_nested_attributes_for` for `has_many`, with blank-row rejection,
  id-based merging and a transactional rollback. Eight tests, on memory and
  SQLite.
- **A9 · Association conditions** (1) · `orm/associations.rs` —
  `has_many_where`/`has_many_where_eq` and `preload_through`, two queries
  for any number of parents. Seven tests.
- **C2 · More formats and streaming** (2) · `controller.rs`, `http.rs` —
  XML and text formats, `respond_to`, `render_xml`/`render_text`, and a body
  that is streamed through a `Response` seam rather than buffered.
- **C3 · `around_action`, `skip_before_action`** (2) · `controller.rs` —
  around and skip filter shapes, with the action running exactly once.
- **R2 · Router extras** (2) · `router.rs`, `application.rs` — `shallow`
  nesting, `constrain` (`Integer`, `Uuid`, `Slug`), `get_with_defaults`,
  `resources_with_defaults` and wildcard segments.
- **V3 · Asset pipeline** (3) · `view/assets.rs`, `view/helpers.rs` —
  `asset_path`, fingerprinting, a manifest and include tags.
- **V4 · i18n** (3) · `view/i18n.rs`, `view/engine.rs` — `t()` with plural
  rules for five locales, a render-context locale and thread-local context.
- **V5 · Helper blocks and `form_with`** (3) · `view/engine.rs`,
  `view/form.rs`, `examples/blog` — one owner of the capture state, generic
  helper blocks, and `form_with do |form|`; the blog form is migrated and
  keeps the blockless helpers working.
- **S3 · Compression and ranges** (4) · `server.rs` — gzip/br negotiation,
  single ranges, `206`/`416` and `vary`.
- **S4 · Request limits and timeouts** (4) · `config.rs`, `server.rs`,
  `error.rs` — body cap (`413`) and whole-request deadline (`408`), with
  environment variables and tests.
- **T2 · A console** (5) · `iron-cli/src/{cli,main,project,templates,generators}.rs`
  — `iron console`, a typed command set (`routes`, `migrate`, `db`, `help`),
  not a Rust REPL; 59 CLI tests.
- **M1 · ActionMailer** (5, new crate `iron-mail`) — mailers, templates,
  SMTP and captured test delivery; 15 tests, one against a fake SMTP server.
- **J1 · ActiveJob** (5, new crate `iron-jobs`) — jobs, queues, adapters,
  retries and an inline test adapter; 12 tests.
- **K1 · ActionCable** (5, new crate `iron-cable`) — channels over
  WebSockets, subscriptions and broadcasts; 14 tests, including a real
  WebSocket client.
- **G1 · ActiveStorage** (5, new crate `iron-storage`) — uploads, disk and
  memory services, variants; 9 tests.

### Wave E — stage 1 (done, 625 tests green)

Nine cards, all in-process and all proven on memory, JSON file and SQLite.
The four groups of work are described here; the plan's stage 1 list is the
card-by-card record.

- **A10 · `belongs_to` preloading** (1) · `orm/associations.rs`,
  `orm/tests/associations.rs` — `Database::preload_belongs_to`, one query
  for every parent of any number of children, keyed by parent id. A stale
  foreign key is left out, which is Rails' `nil`. Tests: a counting adapter
  proves one query for three children, one query for duplicates and a stale
  id, and no query for no ids; the same answers are proven on SQLite and the
  JSON-file adapter.
- **The query builder's missing clauses** (1) · `orm/query.rs`,
  `orm/adapter.rs`, `orm/memory.rs`, `orm/sqlite/{sql,rows}.rs` — `or`
  (OR-ed groups, with an unrestricted side matching everything),
  `joins::<Other>(left, right)` as an EXISTS-style presence filter that does
  not duplicate parents, `find_or_create_by` with the miss-and-insert race
  named, and `group_by`/`having`/`counts`, which is the one execution point
  that reads a grouping. SQLite answers `or` and `joins` in SQL with
  `DISTINCT`; memory and file filter in Rust. `delete_all` refuses a joined
  query rather than guessing which table it meant.
- **Schema changes** (1) · `orm/migrations.rs`, `orm/sqlite/schema.rs` —
  `change_column`/`change_column_with_limit` through the same rebuild as
  `remove_column`, keeping the other columns, values and nullability, and
  `add_index`/`add_unique_index`/`add_named_index` with Rails' generated
  names. Every adapter records the index and enforces `unique` (nulls stay
  distinct, as in SQL); SQLite creates a real index. A rebuild puts declared
  indexes back afterwards instead of dropping them.
- **Eager loading's last two shapes** (1) · `orm/associations.rs` —
  `preload_through_where` (Rails' `has_many :tags, -> { where(...) },
  through:`) ANDs conditions onto the target query; `preload_nested` is
  `includes(comments: :replies)` for a plain `has_many`, two queries and each
  child paired with its own grandchildren.

The stage's exit test, `stage_one_operations_agree_on_every_adapter`, drives
all nine operations on memory, JSON file and SQLite and compares the answers;
the adapter contract script in `sqlite/tests.rs` also covers `or`, `joins`,
unique-index enforcement and index round-tripping at the `Adapter` seam.

### Card — the request edge's multipart gap (done, 754 tests green)

- **S5 · `multipart/form-data` request bodies** (4) · `multipart.rs`,
  `params.rs`, `http.rs`, `controller.rs`, `prelude.rs` — `MultipartForm` and
  `Part`, `Request::is_multipart`, `Context::multipart`, and a
  `Params::from_request` branch that reads a multipart body's text parts.
  Before this card `is_form()` claimed `multipart/form-data` and the body went
  through the url-encoded parser, so every field arrived as garbage and an
  upload was invisible. No new dependency; 16 tests, of which
  `params_from_a_multipart_request_read_the_text_fields` is the regression,
  driven through the same `Params::from_request` the dispatcher calls. The
  limits are stated rather than papered over: a part's data ends at the first
  `\r\n--boundary` (the client must pick a boundary absent from its payload),
  `filename*=` is not decoded, a form may hold at most 1024 parts, and the body
  is still buffered whole. `filename=""` reads as no file, which is what a
  browser sends for a file input left alone. The gate passed with 754 tests and
  4 of 4 prover stages; the README carries the API and the limit list.

Real attachment adoption in the demo was **not** part of this card, and is the
next one: it needs a storage root in the configuration, the attachments
migration and a controller path, which is exactly `S6` below. The parser is
the piece that had to land first, and it gives that card the end-to-end name
for the file (`post[cover]`).

### Card — the demo's cover upload (done, 760 tests green)

- **S6 · Attachment adoption in the blog** (4, 5) · `config.rs`, the blog's
  `Cargo.toml`, `migrations.rs`, `lib.rs`, `controllers/posts.rs`, `routes.rs`,
  both post views, `public/app.css` and the end-to-end suite — a post cover
  uploaded as `multipart/form-data` now reaches `iron-storage` and is served
  back.

  The wiring decision is the card's point: `Config` gained `storage_path`
  (default `storage`, `Config::with_storage_path`) and **nothing else**. A
  storage service in `SharedState` would have forced either a cyclic
  dependency (`iron-storage` already depends on `iron`) or a type-erased
  handle; naming the directory instead lets the application construct
  `DiskService` per request — cheap, and the directory is the shared state, so
  two requests cannot disagree about where a blob is. The blog therefore keeps
  its `iron-storage` dependency rather than the framework gaining one. The
  cost is named rather than hidden: `DiskService::new` runs
  `create_dir_all` + `canonicalize` per call, because `SharedState` has no
  slot for an application's service. Giving it one is its own card (it is the
  same seam a memory service in tests or an S3 service in production would
  need), not a change to fold into this one.

  The body is parsed once: `Params::from_request_parts` returns the form it
  built, the dispatcher attaches it with `Context::attach_multipart`, and
  `ctx.multipart()` reads that value, so an upload is not scanned for params
  and then scanned again for its bytes. `Params::from_request` is the same
  parse with the form dropped, so existing callers are unchanged.

  The path: `form.file_field("cover", "image/*")` makes the form multipart;
  the controller reads `post[cover]` through `ctx.multipart()` and calls
  `Blob::new` + `attachments::attach_one` after the post row is written, so a
  failed upload leaves a post without a cover rather than the reverse. The
  `cover` member route (`member_route::<PostsController>("posts", "cover",
  "cover")`, helper `cover_post`) downloads the blob and answers with the
  stored content type instead of linking the file out of `public/`. `destroy`
  detaches the cover, and `attachments::migration()` is in the blog's list, so
  the row schema and its indexes come from the crate.

  Tests, all through `Application::call` with a real multipart body: the
  upload writes the row and byte-identical bytes under the configured root,
  the page links the cover, and `GET /posts/:id/cover` serves the same bytes
  with `image/png`; a replacement writes a new object and deletes the old one
  while keeping one row; an untouched file input (`filename=""`) writes
  nothing and the route is a 404; deleting the post removes the row and the
  object. The form-builder test now pins the multipart encoding.

  One hole was closed before the gate: the stored type is served back as a
  `content-type`, so a client-chosen type would let an upload be a document
  that scripts the origin. `COVER_TYPES` allows PNG, JPEG, GIF and WebP (not
  SVG, which is a document), the check runs before the post row is written so
  a refused upload leaves nothing behind, and the route also sends
  `x-content-type-options: nosniff`. That refusal is its own test.

  The picker offers exactly those four types, and a refusal re-renders the
  form with the message and the typed title: `accept="image/*"` would invite
  SVG and AVIF, which the controller refuses, and a bare 422 page would then
  throw the post away — the demo's own bug, not the user's. Gate: 760 tests,
  4 of 4 stages.

### Card — layer-5 evidence in other processes, and implicit TLS (done, 766 tests green)

Stage 5 had one environment-independent gap and criterion 3 had one simulated
claim; this card closes both without a network.

Mail gained `SmtpTransport::implicit_tls()`: TLS from the first byte, usually
port 465, handshaking before any SMTP byte and failing rather than falling back
to plaintext when the handshake fails. `starttls()` and `implicit_tls()` clear
each other, so a transport cannot be both. Both modes verify the certificate
against the public roots unless `with_tls_config` supplies another, and both
are tested against a self-signed local server.

The "out-of-process" claim stopped being simulated inside the test process. The
mail suite re-runs its own binary as a child that serves one SMTP delivery and
records the conversation; the parent delivers over a socket and reads what the
other process received. The jobs suite enqueues through `FileAdapter`, then a
child opens the same queue file, performs the job and appends its line; the
parent checks the empty queue and the file. The storage suite stores a blob, a
child downloads those exact bytes and stores one of its own, and the parent
downloads the child's key. Cable already had the file-bus equivalent, so every
layer-5 crate now has an OS-process test, which is criterion 3.

Gate: fmt, clippy, 766 tests (491 unit in `iron`, 113 in the four layer-5
crates) and 4 of 4 prover stages. Mail: 36 → 40 tests; jobs 20 → 21; storage 25 → 26.

### Card — A6, the PostgreSQL adapter (done, 766 tests green)

The network-database half of stage 2 is a real server, not a mock: a portable
PostgreSQL 16.9 runs on `127.0.0.1:55432` from an unpacked binary distribution
(no service, no container, no administrator), and the adapter is proven against
it. The installation is outside version control; the card records the command,
not the machine.

`PostgresAdapter` implements the whole `Adapter` surface. It binds every value
as a `$n` parameter and quotes identifiers; `information_schema` and
`pg_index` are the schema, so two processes that open the same database agree
about its shape; `ensure_table` creates a `BIGSERIAL` primary key and adds a
missing nullable column with `ALTER TABLE`; `restore_rows` puts the explicit
ids back and moves the sequence with `setval`, so the next insert cannot
collide. JSON is `JSONB`; a timestamp is RFC 3339 `TEXT`, which round-trips
byte-for-byte like the other adapters. The divergences are in the module docs:
`LIKE` folds through the server's collation (a `C` cluster folds ASCII only),
an `integer` column is 32-bit, boolean comparisons use `0`/`1`, only the
`public` schema is visible, one connection is shared, and `NoTls` is used —
transport security is the deployment's proxy.

The exit test runs the *same* operation script against memory, the JSON file,
SQLite and PostgreSQL and asserts the line vectors are equal, then checks what
the script cannot see: schema and limit round-trips, `restore_rows` id and
sequence behaviour, and a failed `Database::transaction` leaving no row. It is
ignored by default because it needs a server:

```text
IRON_POSTGRES_URL=postgresql://postgres@127.0.0.1:55432/iron_test \
    cargo test -p iron-framework --test postgres -- --ignored
```

`tokio-postgres` is the one new dependency; the card's dependency rule allows
a network driver and the module states why. `Database::postgres(url).await` is
additive. Gate at the card: fmt and clippy clean, 491 `iron` unit tests, and
the integration test passed against the live server.

### Card — A6, the MySQL adapter (done, live contract green)

The second network adapter is real, not a mock: MariaDB 11.4.4 runs on
`127.0.0.1:53306` from an unpacked binary distribution (no service, no
container, no administrator), and the adapter is proven against it. The
installation is outside version control; the card records the command, not
the machine.

`MysqlAdapter` implements the whole `Adapter` surface. It binds every value as
a `?` parameter and quotes identifiers with backticks; `information_schema` is
the schema, so two processes that open the same database agree about its shape;
`ensure_table` creates an `AUTO_INCREMENT` primary key and adds a missing
nullable column with `ALTER TABLE`; `restore_rows` puts the explicit ids back
and moves `AUTO_INCREMENT` past the largest, so the next insert cannot collide.
MariaDB stores `JSON` as checked `LONGTEXT`; the adapter detects that pair and
parses it back. MySQL 8's native `json` type takes the same read path, but the
live server here is MariaDB, so that path is documented and not exercised. A
timestamp is RFC 3339 `TEXT`, and ordering uses MySQL's default null placement
(first ascending, last descending), which agrees with the local adapters. The
divergences are in the module docs: `LIKE` folds through the collation, an
`int` column is 32-bit, a comparison uses the column's type, one connection is
shared behind a mutex, and the driver is compiled without TLS.

The exit test runs the *same* operation script against memory, the JSON file,
SQLite and MySQL and asserts the line vectors are equal, then checks what the
script cannot see: schema and limit round-trips, `ALTER TABLE` preserving a
pre-existing row with a NULL, a real `Migrator` run and rollback, a unique index
surviving a failed `Database::transaction`, paging, and `restore_rows` id and
sequence behaviour. It is ignored by default because it needs a server:

```text
IRON_MYSQL_URL=mysql://root:root@127.0.0.1:53306/iron_test \
    cargo test -p iron-framework --test mysql -- --ignored
```

The test also caught a real divergence outside its own adapter: SQLite's plain
`IN` let three-valued logic make `NOT IN ('Rails', NULL)` return no rows, while
memory, PostgreSQL and MySQL exclude the listed values and ignore the NULL.
SQLite's builder now separates nulls the same way, with a unit regression, and
the case is back in both four-way scripts.

`mysql_async` is the one new dependency; the card's dependency rule allows a
network driver and the module states why. `Database::mysql(url).await` is
additive.

### Card — criterion 1, an example on every public item (done, 1,073 doc tests in the five crates)

The last 1.0 criterion was the mechanical one: every public item in a library
crate gets a doc example that compiles or is `ignore`d for a stated reason.
When the card closed, across `iron`, `iron-mail`, `iron-jobs`, `iron-cable` and
`iron-storage` there were 926 public declarations and 110 trait methods, and
1,073 doc tests: 874 passed in `iron` (16 ignored), the four layer-5 crates
contributed 49/6, 47/2, 34/1 and 69/0, and `iron-derive` contributed two
`ignore`d examples. The 27 ignored examples state the missing state (a live
socket, a database, a request body) rather than pretending to run. The
workspace now passes 1,100 doc examples, 36 `ignore`d, because later cards
added examples.

Three kinds of declaration are covered without a fence directly above the
declaration: the 26 `Status` constants are generated by the `statuses!` macro,
which now emits their example into each generated doc; the `pub mod`
re-exports in `iron-storage` are documented by the module file's own example;
and the `#[doc(hidden)]` test helpers are not public API. `iron-cli` has no
library target — it is a binary, like the prover — so its `pub` items are not a
public API and are outside the criterion, exactly as the status already said
about `rust-anything`.

The check is the gate itself: `cargo test --workspace` compiles and runs every
non-ignored example. A source walk over the five crates' `src` directories
counts declarations and trait methods and finds the exceptions above, which
is how the 926 declarations, 110 trait methods and 1,100 passing doc examples
(36 `ignore`d) are reported rather than estimated. Examples that need a server
or an open file are `no_run` where they only need to compile, and `ignore`
where they cannot.

The extracted `hotreload` crates are outside this five-crate criterion. Their
public API is documented in `HOT_RELOAD.md`; their one runnable example and
seven `ignore`d examples are part of the workspace's current 1,257 doc
examples, not retroactively part of the original 926-declaration count.
public API is documented in `HOT_RELOAD.md`; their one runnable example is part
of the workspace's current 1,100 passing doc examples, and seven more are
`ignore`d. They are not retroactively part of the original 926-declaration
count.

### Card — embedding across generations and optional SQL drivers (done)

A host that reloads application code needs its infrastructure to outlive a
generation, and a build that does not use a SQL driver should not link one.
`AppServices` owns the configuration, database, views, sessions and host-owned
migrations; `Application::from_services` builds a generation over them; and
`Application::services` returns only the host-owned migrations, so a
generation's migration function pointers cannot escape into the host. The
`sqlite`, `postgres` and `mysql` features are default-on. A no-default build
keeps `Database::memory`, `Database::file` and the JSON-file adapter; the SQL
constructors and modules are absent, and configuring a disabled driver is an
error that names the feature rather than a silent fallback.

`ABI_FINGERPRINT` hashes the crate version, the compiler provenance recorded by
`build.rs`, and the sorted set of enabled Cargo features. A dynamic host
compares it before calling a worker, because two copies of iron with different
layouts must never meet. The host also fingerprints iron's source and manifest
and restarts itself when those change; the ABI value is the last check before
a load, not a substitute for rebuilding the host.

Files: `crates/iron/Cargo.toml`, `crates/iron/build.rs`,
`crates/iron/src/app_services.rs`, `crates/iron/src/application.rs`, `crates/iron/src/lib.rs`,
`crates/iron-orm/src/{database,mod}.rs`, `crates/iron/src/prelude.rs`, and the
network adapter tests' feature gates.

Exit tests: the default workspace gate; `cargo test -p iron-framework
--no-default-features` (the no-driver test asserts the startup refusal); and
`cargo test -p iron-framework --no-default-features --features sqlite`. The ABI constant
is exercised by the external host rather than by iron itself; this tree does
not ship that host.

### Card — extract the generation boundary for other frameworks (done)

The reload boundary is now usable outside iron. `abi-fingerprint` owns the
compiler and feature rule for iron's in-process dynamic adapter; `hotreload-cabi`
owns a stable C-ABI magic, a published C header, a versioned JSON HTTP
envelope, a `repr(C)` buffer, the loader, an atomic `Reloader`, cargo builds
and a deterministic content watcher; `hotreload-axum` supplies the Axum
fallback service and the worker `export!` macro; `hotreload-cli` serves a
worker without a bespoke host. The worker and host exchange bytes and four C
symbols, not `Router`, `String`, `Vec` or application state, so a wrong magic
or wire version is a refused load rather than undefined behaviour. The test
suite compiles and loads a C worker whenever a C compiler is available, which
keeps the cross-language claim honest.

The in-process `AppServices` seam is unchanged and remains the way to keep
iron's database, views and sessions across a generation **inside** the host.
The dynamic seam is deliberately request-level: a new library constructs new
state, and host-owned infrastructure stays in the host. `HOT_RELOAD.md`
documents both and the Laravel-Rust path.

Files: `crates/abi-fingerprint/`, `crates/hotreload/`, `crates/hotreload-axum/`,
`crates/hotreload-cli/`, `examples/hot-reload/`, `HOT_RELOAD.md`, and the site
page/seed entry.

Exit tests: `cargo test -p abi-fingerprint -p hotreload-cabi -p hotreload-axum`
(including a real `rustc` cdylib load, a C worker built from the public header,
a wrong-ABI refusal, staged loading and an old-generation/in-flight swap);
`cargo test -p hotreload-cli` (argument parsing and prebuilt-library mode);
`cargo test -p hotreload-cabi --no-default-features` (worker-side tests);
`cargo test -p hotreload-axum --no-default-features` (guest bridge); and the
end-to-end demo: serve, edit, observe the new generation, break the build and
observe the old generation still serving, then recover.

### Card — the next batteries: ranking and two ports (done, 853 tests green)

With authentication, mail, jobs, cable and storage landed, the next useful
battery is not another framework primitive. It is the convention an ordinary
CRUD application reaches for on every index page and every write. The
candidates were ranked on four things: how often a real application needs it,
how cleanly a Rust API can keep the Rails shape, whether it needs a new
service or dependency, and whether it can be owned as one crate without
teaching the framework a second data model.

| Candidate | Ruby source | Daily value | Port fit | New deps | Verdict |
|---|---|---:|---:|---:|---|
| Pagination | Kaminari, will_paginate | 5 | 5 | 0 | **Port now** — every index, pure query metadata |
| Policy authorization | Pundit | 5 | 5 | 0 | **Port now** — natural successor to Devise auth |
| Slugs | FriendlyId | 4 | 4 | 0 | Next — needs model write hooks and a unique index |
| Caching | ActiveSupport::Cache | 4 | 3 | 0 | **Landed post-1.0** — memory/file/null stores, TTL, fetch, counters and JSON; a broker and tags remain limits |
| Turbo/Hotwire | turbo-rails | 5 | 2 | 0 | Later — a browser protocol and client runtime, not a controller helper |
| Auditing/versioning | PaperTrail | 4 | 2 | 0 | Later — every write path and schema change must cooperate |
| State machines | AASM | 3 | 4 | 0 | Domain-shaped; a small crate, but not a default battery |
| Settings | rails-settings-cached | 3 | 4 | 0 | Application-shaped; a table is already enough |
| Decorators | Draper | 2 | 4 | 0 | Presentation is a type, not a framework concern |
| Search/filter DSL | Ransack | 3 | 2 | 0 | A query language would duplicate the typed query builder |

Scores are an argument, not a benchmark. Pagination and policies win because
they are used constantly, need nothing beyond iron, and can be adopted one
call at a time. Slugs are the strongest next candidate; they were not smuggled
into this card because they need a write hook and a uniqueness rule that the
ORM does not currently expose as a convention.

**P1 · Pagination** (5, new crate `iron-pagination`) — `Page` parses and
bounds request `page`/`per_page`/`per`, with a trusted constructor for
application code; `Paginator::load` counts, then fetches the page; metadata
covers totals, page count, first/last/previous/next and an out-of-range page;
`page_items` builds the first/current/last window; `render` emits an accessible
`<nav>` with escaped URLs and labels. Ten tests and a doc-tested API, including
a real memory-adapter query and the escaping path.

**AU1 · Policy authorization** (5, new crate `iron-policy`) — a `Policy` trait
with an associated resource, typed `Action` variants for the seven RESTful
actions plus `Custom`, `authorize` returning a `Denied` that converts to iron's
`403`, and a `scope` filter whose empty default fails closed. Eight tests and a
doc-tested API, including owner/admin decisions and the default-deny custom
action.

Files: `crates/iron-pagination/`, `crates/iron-policy/`, the workspace
manifest, README's crate list and not-implemented list, and this card.

Exit test: both crates' unit tests and doc tests pass, and the workspace gate
proves the new crates without changing the existing API.

### Card — caching (post-1.0, done, 49 tests green)

The ranking put `ActiveSupport::Cache` in "Later" because a store seam,
serialisation and invalidation policy were not free. The first slice is the
seam, not the tags: a new `iron-cache` crate with one object-safe `Cache` trait
and three stores.

- **`MemoryCache`** is a `Mutex<HashMap>` with TTL, atomic in-process counters
  and an explicit `prune`.
- **`FileCache`** writes one hashed file per key, with the full key, optional
  Unix-millisecond expiry and an FNV-1a value checksum in the header. A corrupt,
expired or wrong-key file is a miss; `clear` removes only the store's own
  extension. Writes use a same-directory temporary file and a rename, with a
  remove-and-retry on Windows.
- **`NullCache`** misses every read and accepts writes, so `fetch` always runs
  the closure.

`CacheExt` adds `fetch` (write errors are advisory), `get_json` and `set_json`.
`increment` starts at zero, keeps the remaining TTL and returns typed
`NotAnInteger` or `Overflow` errors. The crate depends only on serde and
serde_json; it has no iron, axum, tokio or database dependency.

Files: `crates/iron-cache/`, `Cargo.toml`, `CACHE.md`, `README.md`,
`LIMITATIONS.md`, and this card.

Exit test: `cargo test -p iron-cache` (20 unit, 7 integration and 22 doc tests),
`cargo fmt --check`, clippy with `-D warnings`, and the workspace gate. The
limits are L12: no tag-based or cross-host invalidation, no broker, no size
bound and no cross-process counter lock.

### Card — the 2027 HTTP edge (done, 873 tests green)

Three opt-in additions cover the modern browser and API edge without a new
dependency. They are in the core HTTP layer because each needs the request or
response type that is already there.

- **Server-sent events** — `SseEvent`, `Response::sse` and `Context::sse`
  stream `text/event-stream` events. `event` and `id` cannot inject protocol
  fields; multi-line `data`, JSON payloads, retry hints and comment heartbeats
  are supported. The response disables caching and proxy buffering.
- **RFC 9457 problem details** — `Problem` writes
  `application/problem+json` with the standard `type`, `title`, `status`,
  `detail` and `instance` members. Extensions carry field errors or retry
  metadata, and cannot replace a standard member. `Context::render_problem`
  is the action helper.
- **CORS** — `Application::cors` installs an explicit policy before the server
  starts. Exact origins are allowed by default; preflight is answered at the
  router edge; every response gets the origin header and `vary: origin`.
  A wildcard cannot be combined with credentials, and an incomplete policy is
  a startup error. Controller routes, mounted routers and the fallback are all
  covered.

Files: `crates/iron/src/{sse,problem,cors}.rs`, `http`, `controller`,
`application`, `lib`, `prelude`, `README.md`, and this card.

Exit tests: the module tests for formatting, policy validation, preflight,
allowed and refused origins; the application tests for an SSE action and for
CORS on a framework route; the new doc examples; the workspace gate.

### Card — the next batteries: caching and throttling (done, 70 tests green)

The ranking table above put caching at "later: a store seam, serialization and
an invalidation policy". This card takes that step, and the follow-on every
application writes by hand: a request limit over the same counter.

**C1 · Caching** (new crate `iron-cache`) — `Store` with read, write, delete,
clear and an atomic increment; `MemoryStore` for one process and `FileStore`
for a host that restarts; `Cache` with a prefix, a default TTL, `fetch`, typed
`get`/`put` over JSON and explicit-TTL variants. 13 unit tests and 28 doc
tests. A key is hex-encoded before it becomes a file name, a write renames into
place, and a counter that holds a non-integer is an error, not zero.

**R1 · Rate limiting** (new crate `iron-throttle`) — `Limit`, `Throttle` and
`Verdict` over any `Store`: a fixed window per key, `attempt` and `peek`,
`Retry-After` and `X-RateLimit-Remaining` headers, and a `429` through the new
`Error::too_many_requests`. 6 unit tests and 23 doc tests. The fixed window's
boundary burst is documented rather than hidden.

Files: `crates/iron-cache/`, `crates/iron-throttle/`, the workspace manifest,
`crates/iron/src/error.rs`, and the README's crate list.

Exit test: both crates' unit and doc tests pass, and the iron test suite still
passes with the new error variant.

### Still open

- **D1 · Database-level constraints and MVCC** — documented as a limit of the
  snapshot fallback and the lack of MVCC rather than a card: lifting it is a
  different storage engine, not another feature on this one.

No adapter card is open: A6's PostgreSQL and MySQL halves are both landed and
proven against live servers.

A10, `belongs_to` preloading, was the first card taken from the plan below;
it is landed and counted in wave E.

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

## A plan to a finished port

The waves above were the work that already had a card and an owner. What is
left is not one more wave: it is seven stages, ordered by what unblocks what,
and each stage ends in a test that does not exist yet. A stage is done when
its exit test passes and the gate is still green. The order is the plan's
only promise; a stage may be cut into cards the way the waves were.

| Stage | State | Blocked by |
|---|---|---|
| 0 · hold the line | green | — |
| 1 · ORM and schema gaps | green (9 of 9 cards) | — |
| 2 · adapter parity | green (PostgreSQL and MySQL) | — |
| 3 · view, form and i18n parity | green (2 of 2 cards) | — |
| 4 · the request edge | green | — |
| 5 · layer-5 production parity | green (one named gap) | a real broker |
| 6 · the developer's loop | green | — |
| 7 · the 1.0 criteria | green (seven of seven) | — |

### Stage 0 — hold the line

The gate is the exit test: `fmt`, `clippy`, the workspace suite and the
prover's four stages. Every landed card has a test that fails without it, and
a regression demotes the plan back to this stage.

### Stage 1 — the ORM and schema gaps that need no new environment

Everything here is in-process, uses the `Adapter` contract as it stands, and
runs on every adapter, so no live server is needed. Each bullet is its own
card, because they can land independently.

- **A10 · `belongs_to` preloading** — landed: `Database::preload_belongs_to`,
  one query for every parent, keyed by parent id, with a stale foreign key
  left out as Rails' `nil`.
- **`find_or_create_by`** — landed: find, then insert on a miss, with the
  race named rather than hidden; a unique index is the documented answer.
- **`or` in the query builder** — landed: OR-ed groups, and an unrestricted
  side matches everything.
- **`group`/`having` in the query builder** — landed: `group_by(column)`,
  `having(op, count)` and `counts()`; the row terminators ignore grouping.
- **`joins`** — landed as a query-builder clause, an EXISTS-style presence
  filter that does not duplicate parents.
- **`change_column` in the migration schema** — landed, rebuilt through the
  same schema-and-rows path `remove_column` uses and keeping values.
- **`add_index` in the migration schema** — landed with unique and named
  variants; recorded and enforced on every adapter, a real index on SQLite.
- **Conditions on a `through` association** — landed as
  `preload_through_where`, conditions on the target in two queries.
- **Nested `includes`** — landed as `preload_nested`, two levels in two
  queries, pairing each child with its own grandchildren.

**Exit test:** `stage_one_operations_agree_on_every_adapter` runs each
operation against memory, JSON file and SQLite and requires the same answers;
`both_adapters_agree_on_the_query_script` now also covers `or`, `joins`,
unique-index enforcement and index round-tripping at the `Adapter` seam.

### Stage 2 — adapter parity

- **A6, Postgres** — landed: `PostgresAdapter` and `Database::postgres` behind
  the existing `Adapter` seam, with `tokio-postgres` as the driver the card's
  dependency rule allows.
- The adapter contract extended to column types, nulls, `LIKE`, transactions
  and migrations on every adapter, so a new adapter is proven before it is
  documented. The contract test now runs memory, JSON file, SQLite and
  PostgreSQL and compares their answers.
- **A6, MySQL** — landed after PostgreSQL: `MysqlAdapter` and
  `Database::mysql`, with `mysql_async` as the driver. It reuses the same
  operation script, so MySQL is compared with memory, the JSON file and
  SQLite. The same card fixed SQLite's handling of a NULL inside an
  `IN`/`NOT IN` list, which had disagreed with every other adapter.

**Exit test:** the contract suites run against both live servers and against
the local adapters with the same answers. They are
`crates/iron/tests/postgres.rs` and `crates/iron/tests/mysql.rs`, ignored by
default because each needs a server, and run with `IRON_POSTGRES_URL=…` or
`IRON_MYSQL_URL=… cargo test -p iron-framework --test <name> -- --ignored`. D1 stays out
of this stage, because lifting it is a different storage engine.

### Stage 3 — view, form and i18n parity (landed)

Two cards, both additive to the APIs wave D left behind.

- **The form builder's missing pieces** · `view/form.rs`, `view/helpers.rs` —
  `fields_for` (the nested builder the engine's block syntax can reach:
  `fields_for(form, "comments_attributes", 0) do |comment|`, writing
  `post[comments_attributes][0][body]` and nesting again), `form.select`,
  `form.file_field` (which adds the form's `multipart/form-data`), a
  `rich_text_area` that is a real textarea marked `data-rich-text` because no
  editor ships, a `remote` form option that writes `data-remote` for a client
  library, and `form_with_resource("posts", @post)`, which infers the
  collection or member URL and POST/PATCH from the named class and the id.
  Divergences are stated where they are: `fields_for` is not `form.fields_for`
  (the block head has no receiver), remote submission is a marker rather than a
  script, and rich text posts as plain text.
- **i18n** · `view/i18n.rs`, `view/helpers.rs` — Polish, Czech, Ukrainian and
  Chinese plural rules beside the original five, `Translations::translate_in`
  for a per-call locale and default, and the helper's fourth and fifth
  arguments for the same. Locale files stay JSON: the YAML answer is a stated
  conversion, not a partial parser.

**Exit test:** `view/stage_three.rs` renders a `form_with_resource` form with a
file field, a select, a rich-text area and a nested `fields_for`, reads the
names a browser would submit, parses them with `Params`, and checks that the
child comes back under `post[comments_attributes][0]`; the blog's post and
comment forms are migrated to the builder, and its integration suite creates a
post with a nested comment through the real pipeline. The demo also closes the
nested boundary: `Params::nested_rows` filters each row and returns numeric
index order, and `NestedAttributes::validate_child` applies the comment's own
rules to the nested path, with the parent rolled back on a failure. The new
locale passes the same table-driven `form`/`translate` table as the five
original locales.

### Stage 4 — the request edge

- Multiple byte ranges, and `If-Range`.
- Streaming uploads for routes registered with `stream_bodies`, so a large body is bounded without being buffered.
- A per-route deadline and body cap, not only the application-wide ones.
- `HEAD` derived from every route, not only from the static handler.

**Exit test:** a request through `Application::call` and one over a real
socket answer the same status, headers and bytes for each case.

**Status:** landed. `serve_public_with` answers multi-range requests as
`multipart/byteranges` and honours `If-Range` on both validators;
`Router::limits` sets a per-route deadline and cap that override the
application's; `HEAD` is derived from every GET route and the static handler;
`to_response` sets `content-length` for a buffered body. The body read is
chunked and bounded, not spooled, and the static/404 fallback keeps the
application cap — both documented. The exit test is
`the_in_process_and_socket_paths_agree`.

### Stage 5 — layer-5 production parity

- Mail: STARTTLS, AUTH, attachments, encoded-word headers, `deliver_later`.
  Implicit TLS remains a separate, documented gap.
- Jobs: a persistent adapter and job serialisation, so a restart does not
  lose the queue; `discard_on` and jitter.
- Cable: a multi-process adapter, a connection authentication hook and a
  server-side `ping` timer.
- Storage: direct uploads, signed URLs, `has_one_attached`/`has_many_attached`
  over a database row, an image-processing seam beside `Transformer`, and a
  stated checksum choice: FNV-1a stays the cache fingerprint, or a
  cryptographic digest is added with its dependency justified.
- Assets: a directive processor, boot-time compile and `assets:clobber`.
  Minification was tried, then removed: a hand-rolled lexer changed JavaScript
  semantics, and a real build tool owns that job.

**Exit test:** each crate keeps its in-process adapter and gains one
out-of-process test that runs both and asserts the observable behaviour
matches.

**Status:** green with one named gap, a broker. Mail gained attachments,
encoded-word headers, SMTP AUTH, `deliver_later`, STARTTLS and implicit TLS;
each TLS mode is checked against a self-signed local server, and a delivery is
proven to cross an OS-process boundary. Jobs gained `FileAdapter` + `JobCodec`
persistence, `discard_on` and jitter; a queue file written by one process is
performed by another. Cable gained a connection authentication hook, a
per-connection ping timer and the single-host `FileBus` (no Redis/NATS broker);
a record is proven to cross a real OS-process boundary. Storage gained signed
URLs, direct uploads and attachments over a real row, states that FNV-1a is a
cache fingerprint rather than a URL signature, and a blob written by one
process is read by another (and the reverse). Assets gained a directive
processor, boot-time compile and `assets:clobber`; the minifier was removed
rather than kept as a lexer with semantic bugs. The broker is the only gap:
`FileBus` broadcasts on one host through a shared file, and there is no
Redis/NATS adapter.

### Stage 6 — the developer's loop

- An explicit, typed migration generator instead of a model diff.
- Template hot reloading extended to Rust in development.
- `iron console` evaluating a typed subset, or the limit written down again.

**Exit test:** a generated project receives a typed `add_…_to_…` or
`remove_…_from_…` migration, the existing model is left untouched, and the
CLI's generated-project compile test builds the result.

**Status:** landed. `generate model` refuses an existing model and points at
`generate migration`; a typed migration name writes a reversible
`up`/`down`, and a name with fields that does not match the shape is refused.
`a_generated_project_compiles_a_typed_migration` runs `cargo check` on the
result. The model-diff generator was removed: removing or retyping a field left
the struct stale, and the generated migration then broke the running app.
`iron dev` rebuilds and restarts on manifest, config, `.env` and other Rust
changes, loads `.env` into the child, and reloads templates and assets in
place. On Windows GNU, supported source-only controller and `routes.rs` edits
use the persistent thin-plugin host and swap without a child restart; other
edits keep the supervised restart fallback. The console bullet stays at the
written limit: a typed command language, not a Rust REPL.

### Stage 7 — the 1.0 criteria

1. Every public item has docs, and a doc example that compiles or is
   `ignore`d for a stated reason.
2. The adapter contract runs on at least three adapters, one of them a
   network database.
3. The layer-5 crates each have an out-of-process test.
4. The promise ledger's ten promises each have a falsifier, and the
   not-promised list is still accurate.
5. An external code review has read the tree and its findings are answered.
6. A benchmark suite publishes numbers, or the no-claim section stays.
7. An upgrade guide names every API break since 0.1.

**Exit test:** the list itself; each criterion is checked by a named test or
document, not by a date.

**Status:** seven of seven criteria are met. Criterion 1 closed with 1,073 doc
tests in the five crates; the workspace now passes 1,100 (36 `ignore`d). Every
public declaration and trait method in the library crates has an example. Macro-generated `Status` constants get theirs from the `statuses!` macro's
generated doc, module re-exports are documented by their module files,
`#[doc(hidden)]` test helpers are outside the public API, and `iron-derive`'s
one macro is `ignore`d with a stated reason (a doctest there would need
`iron`, which depends on it). The CLI and prover are binaries with no public
library API. Criterion 2 is the PostgreSQL and MySQL adapters' four-way
contract tests against live servers; each is `#[ignore]`d by default because it
needs `IRON_POSTGRES_URL` or `IRON_MYSQL_URL`. Criterion 3 is met: each of the four
layer-5 crates has a test that re-runs its own binary as a child process and
asserts what that other process saw — a `FileBus` record, an SMTP delivery, a
performed job, and a downloaded and stored blob. Criterion 4 is met by
[`FALSIFIERS.md`](FALSIFIERS.md), criterion 5 by [`AUDIT.md`](AUDIT.md),
criterion 6 by the benchmark, and criterion 7 by [`UPGRADING.md`](UPGRADING.md).

### Card — the Rails-style call surface (landed)

- `ar!(Post.find_by(id: 1))` accepts the literal Rails-looking token stream
  inside a Rust macro.
- `find_by!`, `where_!`, `find!`, `find_or_create_by!`, `create!`, `update!`,
  `save!`, `destroy!`, `all!`, `first!` and `count!` are the Rust spellings.
- A controller action gets the application database from the dispatch scope;
  a console or job can use `active_record::connect` or `with_database`.
- The named columns are checked against `Model::COLUMNS` before the query
  runs, so a typo is an error instead of a silently ignored condition.

**Exit test:** the integration test creates, finds, updates and destroys through
both `ar!` and the plain macros, and a controller action finds a row without
calling `ctx.db()`.

**Status:** landed for finders, equality queries, create, update, save and
destroy. `has_many`, `has_one` and `belongs_to` are declared on the model and
generate ambient-database methods (`ar!(post.comments)`), so a field access
becomes a method call without passing a handle. Through, polymorphic and
conditional associations still use the explicit call-site helpers; validations
still stay explicit.

### Wave F — doctrine evidence (done)

Six cards cut from [`DOCTRINE.md`](DOCTRINE.md) and [`FALSIFIERS.md`](FALSIFIERS.md),
not from the Rails feature list. The wave adds no new framework API; it makes
existing promises falsifiable and gives the edge list a mechanical guard. The
live board is [`DOCTRINE_TASKS.md`](DOCTRINE_TASKS.md).

- **E1 · P2/P3 runtime falsifiers** (1) · `orm/tests/falsifiers.rs`, `orm/tests.rs`
  — a test-only `Validate` impl records whether `save` validates, and a
  counting adapter observes construction, drop and the awaited execution
  point. Tests: a row that validation would reject is written without the
  recorder firing; a built and dropped builder selects nothing, and `all`
  selects once.
- **E2 · SQL-binding route proof** (4) · `examples/blog/tests/blog.rs` — a
  hostile title (`'); DROP TABLE posts; --`) is submitted through the real
  SQLite route with CSRF and a session, read back by exact title, and the
  seeded rows remain. This closes the route-level gap P5 named.
- **E3 · Falsifier index** (6) · `crates/iron/tests/falsifier_index.rs` — every
  test named in the `FALSIFIERS.md` Evidence paragraphs is extracted and
  checked against a `#[test]`/`#[tokio::test]` function in the workspace. A
  renamed or deleted citation now fails a test. The mutation half of P8 stays
  named as a gap.
- **E4 · Limitation index** (6) · [`LIMITATIONS.md`](LIMITATIONS.md),
  `crates/iron/tests/limit_index.rs` — eleven limits point at the code that
  causes them and the prose that names them. The test checks unique ids, at
  least ten rows, every path, and every needle; moving a module or deleting a
  sentence fails. Completeness of the prose is still review.
- **E5 · Ledger integration** (6) · `FALSIFIERS.md`, `DOCTRINE.md`, `README.md`,
  this file — P2, P3 and P5 cite the new tests; P7 links the index and states
  its limit; P8 cites the index check and keeps the mutation limit.
- **E6 · Board refresh** (6) · `site/public/tasks.html`,
  `site/public/design/card-board/roadmap-1.0.json` — a third **Doctrine**
  stream, six shipped cards, and a board total of 23 of 38 (61%). The snapshot
  README and prompt carry the same counts.

**Verification:** `cargo test -p iron-framework orm::tests::falsifiers` (2 passed),
`cargo test -p blog sql_values_are_bound_on_the_sqlite_route` (1 passed),
`cargo test -p iron-framework --test falsifier_index` (1 passed; 37 citations: 34 tests and 3 API names),
`cargo test -p iron-framework --test limit_index` (1 passed, 11 rows), `cargo fmt --check`,
and the site's `bun run check` (docs current, 1,080 internal and 13 external
links). The full gate is green: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` (2,557 passed, 43
ignored), and `cargo run -p rust-anything -- prove . --timeout 2400` (4 of 4
stages proved; 2,557 passed, 0 failed). The 2,400-second limit is needed
because the iron doc examples alone take about 16 minutes on this machine. The
workspace suite re-ran on 2026-12-13 with 3,020 passed and 45 ignored; the
prover was not re-run.
Both generated-project tests run a fresh resolve; the generated manifest pins
`socket2 = "=0.6.5"` because 0.6.6 fails to build on Windows.

### What is not in the plan

These are decisions, not deferred cards; the doctrine already records why.

- **Ruby syntax outside a macro** — Rust has no keyword arguments; `ar!` is the
  literal-token escape hatch, not a parser for arbitrary Ruby.
- **A drop-in Rails replacement** — the shape is the contract, not the API.
- **An association proxy that chains** (`post.comments.published`). A
  generated `comments()` method can be followed by a query, but a field cannot
  hook an async read; a chainable proxy would be a second association API.
- **Callbacks that write another record.** Hooks are synchronous and get no
  database handle, so `after_create :create_profile` is an application job
  after `save` returns.
- **Jobs that receive a database handle.** `perform` is a synchronous
  function of the job's own data, as ActiveJob's is; a job that writes loads
  the database by configuration itself.
- **A different storage engine to lift D1.** That is a new backend, not a
  feature on this one.
- **A performance claim without a benchmark**; the no-claim section stays
  until stage 7's benchmark exists.
