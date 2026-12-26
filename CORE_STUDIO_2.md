# Core Studio Phase 2 — from a slice to a small product

Status: Phase 2 shipped, 2026-12-21; CS-01 to CS-08 shipped. Phase 1 is the vertical
slice in [`CORE_STUDIO.md`](CORE_STUDIO.md): one model, one presence rule, one
resource, five actions, a destroy guard, four printed forms, Iron Rust emission,
the `iron dev` core loop and read-only MCP observation. The story is in
[`CORE_STUDIO_BLOG.md`](CORE_STUDIO_BLOG.md).

Phase 2 grew the core from a proven loop into the smallest app that a team
could ship as a JSON service and an agent could change without guesswork. It
does not grow the framework around it. The goal was stated as tests, and all
of them pass: a Core Studio app survives a restart with its records (CS-02), a
guard in `update` is part of the tree and runs before validation (CS-03),
validation returns the first of two errors in declared order (CS-04), one tree
serves one to three independent resources (CS-05), deploy and smoke know the
core store (CS06), one behavior script replays against a running HTTP server
(CS-07), and an agent can undo a bad core edit with `iron core restore`
(CS-08).

Phase 3 (slices 4-11: relations, queries, validation depth, SQLite, HTML,
Ruby/Python parity, graduation and release hardening) is recorded in
[`CORE_STUDIO_3.md`](CORE_STUDIO_3.md). Where Phase 3 extends a Phase 2 limit,
`CORE_STUDIO_3.md` is current.

## Rules that do not change

- **Exact or refuse.** Every refusal starts with `Rust-only: `, names the file
  and the line when the parser knows it, and writes no file.
- **No AI in the translation path.** Parse, print, validate, emit and check
  stay deterministic Rust. No metaprogramming. Runtime truth is Rust.
- **Read-only MCP.** No write tool and no shell tool in the bridge.
- **One tree, four printings.** Every new construct lands with its tree shape,
  its four printers and parsers, validation, the interpreter (where behavior is
  defined), the Iron emitter, the random program generator and tests in the
  same change. A construct without all of those is refused, not approximated.
- **One owner per file.** Cards below name the files they are expected to
  edit. Cards that touch the same parser, emitter or CLI module never run at
  the same time: CS-03, CS-04 and CS-05 are strictly sequential.

## Waves

Wave A fits the runtime and the first language rule. Wave B adds breadth to the
tree. Wave C closes the delivery loop. At most three active cards per wave.

### Wave A — runtime and rules (CS-01 to CS-03 shipped)

| Card | Status | Effort | Owns | What ships and how it is checked |
|---|---|---:|---|---|
| CS-01 Multi-form views in the shipped example | **Shipped 2026-12-21** | S | `examples/core-studio/core/views/blog.py`, `examples/core-studio/core/views/blog.rs`, `examples/core-studio/tests/core_studio.rs`, `examples/core-studio/smoke.sh`, `CORE_STUDIO.md` | `blog.rb`, `blog.py` and `blog.rs` are checked in as canonical printings of the same tree (`revision 13a449ecf83c`), the example test proves every view equals `iron_up::print` and parses back to an equal tree, and `smoke.sh` runs `iron core sync --from` for each view and ends with `iron core sync --check` clean. Evidence: `cargo test -p core-studio` (3 pass), `iron core sync --from core/views/blog.{rb,py,rs}` (three `ok:` lines), `iron core sync --check` (ok), `bash examples/core-studio/smoke.sh` (pass). |
| CS-02 Durable JSON store selected by `IRON_CORE_DATA` | **Shipped 2026-12-21** | M | `crates/up/src/iron.rs`, `crates/up/tests/iron.rs`, `examples/core-studio/tests/core_studio.rs`, `CORE_STUDIO.md`, `CORE_STUDIO_2.md` | With `IRON_CORE_DATA` unset the generated store stays in memory, so dev reloads and the existing tests do not change. When it is set to a path, the generated store loads `next_id` and records from that file at first use and saves after `create`, `update` and `destroy`. A missing file starts empty. A save writes a temporary file in the same folder and renames it over the target. A file that cannot be read or parsed answers `500 {"error":"core store: <detail>"}` and is left unchanged; a failed save restores the in-memory state so a response never reports success that is not on disk. Exit test: restart test keeps records and `next_id`; corrupt-file test answers 500 and leaves bytes untouched; unset-env parity script and smoke pass unchanged. Evidence: `cargo test -p iron-up` (32 pass; `emitted_store_uses_iron_core_data_for_a_durable_json_file` among 8 emitter tests), `cargo test -p core-studio` (7 pass: restart keeps records and `next_id`, corrupt, empty, wrongly typed and inconsistent files plus a directory path answer 500 and leave the path untouched, a failed save restores the in-memory state on create, update and destroy, an exhausted id space answers 500 without a change, unset-env interpreter parity unchanged), `iron core sync --check` (ok), `bash examples/core-studio/smoke.sh` (pass). |
| CS-03 Guard in `update` | **Shipped 2026-12-21** | M | `crates/up/src/{ast,up,ruby,python,rust,interp,iron,random}.rs`, `crates/up/tests/*`, `crates/iron-cli/src/core/mod.rs` concepts, `CORE_STUDIO.md` | `update` accepts the same `if field is literal` reject guard as `destroy`. The guard runs after the record is found and the body is parsed, before validation and the write; the reject answer is the declared status and `{"error": message}`. The AST becomes `ActionKind::Update(Option<Condition>)` (shared condition type), `get_core_state` adds `condition.<Controller>.update` with the same id shape as `destroy`, and the random generator covers guarded and unguarded updates. Exit test: all 16 round-trip directions carry the guard, the interpreter and the emitted Rust agree on every step of the extended behavior script, and every refusal keeps `Rust-only: ` and the line. |

### Wave B — language breadth (CS-04 starts after CS-03; CS-05 starts after CS-04)

| Card | Status | Effort | Owns | What ships and how it is checked |
|---|---|---:|---|---|
| CS-04 Validation breadth: a `length` rule | **Shipped 2026-12-21** | L | `crates/up/src/ast.rs` `Validation` list, the four parsers/printers, `interp.rs`, `iron.rs`, `random.rs`, `crates/iron-cli/src/core/mod.rs` concepts | A model may declare zero, one or two rules in declared order: `presence` on a string field and `length <field> min <n> max <n>` with inclusive bounds counted in Unicode scalar values on the untrimmed value. Parsing prints the rule in all four forms; both runtime paths return the first failing message in declared order (`"<Field> is too short (minimum is <n> characters)"`, `"<Field> is too long (maximum is <n> characters)"`). `get_core_state` lists `validation.<Model>.<field>.<rule>` in declared order. Exit test: 16-direction round trip with two rules, refusal of a third rule or a wrong bound, interpreter and emitted Rust agree, random programs cover zero to two rules. |
| CS-05 Many resources without associations | **Shipped 2026-12-21** | L | `crates/up/src/{ast,up,ruby,python,rust,interp,iron,random,demo}.rs`, `crates/iron-cli/src/core/*`, `examples/core-studio/` (after the language lands) | A program holds one to three models, resources and controllers, each with its own store and `next_id`. The routes block lists one `resources_only` line per resource in declaration order, so `list_routes` and `check_route` show every route. Duplicate model names, controller names or route segments are refused. Cross-resource references, associations and foreign keys are refused with `Rust-only: `. Exit test: round trips and random programs with two resources, a two-resource behavior script compared with the interpreter, and `get_core_state` lists every model, resource and condition. |

### Wave C — delivery and proof (after Wave B lands)

| Card | Status | Effort | Owns | What ships and how it is checked |
|---|---|---:|---|---|
| CS-06 Deploy shape for a Core Studio app | **Shipped 2026-12-21** | M | `examples/core-studio/` (Dockerfile wiring only when Docker is available), `DEPLOY.md`, `CORE_STUDIO.md`, `examples/core-studio/smoke.sh` | `iron deploy:init` and `iron smoke` work on the Core Studio example, and the generated deploy notes name `IRON_CORE_DATA` and a writable file path for the durable store. `smoke` checks `/posts` instead of only the default routes. Exit test: real `iron smoke` run against the example on loopback with no cloud credentials; a Docker build is claimed only if Docker is present on the host and the image runs. |
| CS-07 Behavior replay over HTTP | **Shipped 2026-12-21** | M | `crates/up/src/compiled.rs` (script as data), `crates/iron-cli/src/core/` (`verify`), `CORE_STUDIO.md`, `DEV_MCP.md` | The deterministic behavior script becomes printable as JSON, and `iron core verify --base URL` replays it against a running HTTP app and compares status, JSON body and empty-body steps with the tree interpreter. A mismatch names the step, the expected status or body and the actual answer; a connection failure is a setup error, not a pass. Exit test: passes against the example built by `iron dev` or the smoke binary; a seeded wrong answer fails with the step name. |

### Wave D — rollback (CS-08 shipped)

| Card | Status | Effort | Owns | What ships and how it is checked |
|---|---|---:|---|---|
| CS-08 Minimal rollback: `iron core restore <revision>` | **Shipped 2026-12-21** | S | `crates/iron-cli/src/core/{state,mod}.rs`, `crates/iron-cli/src/core/tests.rs`, `crates/iron-cli/src/dev.rs`, `crates/iron-cli/src/dev/mcp.rs`, `crates/iron-cli/src/{cli,main,templates}.rs`, `crates/iron-cli/tests/dev_core_process.rs`, `.gitignore`, `DEV_MCP.md`, `CORE_STUDIO.md`, `CORE_STUDIO_2.md` | `CoreState` keeps a short history of synced revisions and `iron core restore <revision>` puts an earlier tree back on disk, so an agent can undo a bad core edit. History holds the last 5 distinct revisions, newest first; refusals never enter it; a repeat sync of the same revision does not duplicate it. `get_core_state` adds `history` (`revision`, `sha256`, `current`) so an agent can pick a target. Restore rewrites `core/app.up`, the views, `src/generated_core.rs` and the `src/routes.rs` block through the sync write path; a running `iron dev` sees the canonical edit, syncs, rebuilds and serves the restored revision. |

**Design.** `CoreState` lives in the `iron dev` process, and `iron core restore`
is a separate CLI command that cannot read that memory. The minimal bridge is
one snapshot file per revision at `.iron/core-history/<revision>.up` beside
the app root (outside `core/`, so the core scan never sees it), written with
the canonical UP bytes that were hashed for the revision. `CoreState` takes
the app root (`CoreState::new(root)`). At `iron dev` startup, `startup_core`
loads the snapshot files newest first by file modification time, drops a file
whose recomputed revision does not match its name, keeps 5 and deletes the
rest, so history and `get_core_state.history` survive a dev restart and list
exactly what restore can use. `CoreState::record_synced` moves the recorded
revision to the front (rewriting its snapshot file) and prunes past 5; a
failed snapshot write never fails a sync and the revision is not added to
history, so every listed revision has a snapshot. `iron core restore
<revision>` reads the snapshot, recomputes its revision and refuses when the
bytes do not match the requested revision, parses and validates it, and
writes the same files as `iron core sync` from that tree. A missing snapshot
or unknown revision refuses with `Rust-only: ...` and lists the kept revisions
(or says none are kept); a corrupt or mismatched snapshot names the file and
carries a hint; neither writes a file. Restore keeps the pre-restore revision
in history, so the undo can itself be undone. `.iron/` joins the generated
`.gitignore` and the repository `.gitignore`.

**Limits:** code tree only (store records are never rolled back); CLI only
(MCP stays read-only); exact 12-hex revision only; revisions synced only with
`iron core sync` outside `iron dev` are not recorded; history holds 5
revisions.

**Build order** (one small step at a time; each step ends with its tests green):

1. History in `CoreState` (`core/state.rs`, `core/mod.rs`, `dev.rs`):
   `SyncReport` gains `app_up: String` (the canonical UP bytes already hashed
   for `revision`); `HISTORY_LIMIT = 5`; `CoreState::new(root)` loads
   `.iron/core-history/*.up` newest first, verifies each file's revision from
   its bytes, keeps 5 and deletes the rest; `record_synced` keeps newest-first
   distinct entries `{ revision, sha256, app_up }`, rewrites the snapshot and
   prunes, and ignores a snapshot write error without listing that revision;
   `record_refused` leaves history alone; `to_json` adds `history`
   (`revision`, `sha256`, `current`, newest first). Update the 12 `CoreState`
   call sites (`dev.rs` and the tests in `core/tests.rs` and `dev/mcp.rs`).
   Tests: cap at 5, no duplicate revision, restore moves the restored revision
   to the front, loaded history survives a new `CoreState::new(root)`, a file
   whose bytes do not match its name is dropped, refusals not recorded, a
   failed snapshot write leaves history empty and the sync successful,
   `get_core_state` history shape.
2. Restore core (`core/mod.rs`): `restore(root, revision) -> Result<SyncReport, Refusal>`
   reads the snapshot, verifies its revision, and reuses the sync plan and
   write path. Success prints
   `ok: restored <revision>; models ...; resources ...; five actions each`;
   an up-to-date tree prints `ok: already at revision <revision>` and writes
   nothing. Tests: restore to an earlier revision writes canonical UP, views,
   generated Rust and routes byte for byte; an unknown revision (with and
   without kept revisions) and a missing `core/` folder refuse with a hint and
   write nothing; an unparseable snapshot and a snapshot whose bytes hash to a
   different revision are refused with the file and a hint, with no write;
   restore repairs a broken `core/app.up` on disk.
3. CLI and dev loop (`cli.rs`, `main.rs`, `templates.rs`, `.gitignore`,
   `tests/dev_core_process.rs`): parse `iron core restore <revision>` (exactly
   one argument; missing or extra arguments refused), add it to `HELP`, update
   the `core` subcommand error strings (`expected sync, verify, restore,
   openapi or script`) and the tests that pin them, add `.iron/` to the generated
   `.gitignore` and the repository `.gitignore`. Process test: a view edit
   changes the destroy guard (`409` to `423`); `iron core restore <old revision>`
   makes `iron dev` sync, rebuild and serve the old guard again with
   `serving.in_sync` true at the restored revision.
4. Docs and site: `CORE_STUDIO.md` (command and history, `history` in
   `get_core_state`), `DEV_MCP.md` (state shape), this card's evidence row,
   README, CHANGELOG, KANBAN, ROADMAP_2.0, RELEASE, BATTERIES and the docs
   registry; `cd site && bun run docs && bun run check:docs`.

**After the steps pass:** `cargo test -p core-studio`, `dev_mcp_process`,
`iron core sync --check` and `sh examples/core-studio/smoke.sh` on the example
stay green. A restore run in `smoke.sh` is optional and stays out of the first
cut.

**Evidence (2026-12-21):** `CoreState::new(root)` loads `.iron/core-history/`;
`record_synced` writes the snapshot, moves the revision to the front, caps at 5
and prunes (a failed snapshot write leaves the sync successful and an unkept
revision unlisted); `get_core_state.history` lists `{revision, sha256, current}`
newest first; `iron core restore <revision>` prints
`ok: restored <revision>; models ...; resources ...; five actions each` or
`ok: already at revision <revision>`, and refuses unknown, malformed,
unparseable or mismatched revisions without writing. The real-app process test
runs `iron core restore <first revision>` while `iron dev` is up: the dev loop
rebuilds and serves the `409` guard again on a new generation. `cargo test -p
iron-cli --bin iron`: 322 pass (34 core tests, including 8 new history and
restore tests; 14 MCP tests, including the `DEV_MCP.md` tool-list guard);
`cargo test -p core-studio`: 11 pass (fresh cross-process reads for create,
update and delete, concurrent writers without lost records, and a bounded
create/update/destroy lock timeout with a clear 500); `cargo test -p iron-up`:
44 pass (emitter checks for the fresh-read
store and `try_lock` wait); `dev_core_process`: 3 pass; `deploy_smoke`: 3 pass;
`iron smoke` in `examples/core-studio`: 5 checks pass; `sh
examples/core-studio/smoke.sh` pass.

## Outside Phase 2 (explicitly deferred)

- **ERB/HTML templates, layouts, forms and redirects.** JSON stays the only
  response shape until the durable store and multiple resources are proven.
- **SQLite, migrations and the Iron ORM in generated code.** CS-02 is a file
  store with an explicit path; a database adapter is a later plan, not a flag.
- **Associations, nested resources, namespaces, scopes, member/collection
  routes, `new`/`edit`, custom actions and filters.**
- **Auth, sessions, CSRF, flash, mail, jobs, uploads and streaming.** The
  example turns CSRF off with `.without_csrf()` and says so.
- **Python or Ruby as runtime engines.** They stay views and edits; runtime
  truth is Rust and the tree interpreter is the comparison model.
- **Arbitrary handwritten source outside the canonical subsets, direct import
  of `examples/blog`, and publishing `iron-up`.**
- **Rollback of store data, an undo history longer than the last 5 revisions,
  and any write tool on the MCP bridge.** CS-08 ships code-tree rollback from
  the CLI only; the bridge stays read-only.

## Order and evidence

1. CS-01 shipped in the Phase 1 pass (2026-12-21): three views, example test,
   smoke loop and docs. Evidence is listed in the card.
2. CS-02 shipped in the Phase 2 start pass (2026-12-21): durable JSON store
   behind `IRON_CORE_DATA`, atomic save, corrupt-file and failed-save answers,
   process tests and docs. Evidence is listed in the card.
3. CS-03 (guard in `update`), CS-04 (`length` rule), CS-05 (one to three
   units) and CS-06/CS-07 (deploy shape, `iron core verify --base URL`, OpenAPI
   and behavior script) shipped in one follow-up pass on 2026-12-21. The Phase
   2 closure section below lists the evidence for each card.
4. CS-08 (minimal rollback) shipped in the follow-up pass on 2026-12-21:
   revision history in `.iron/core-history/`, `history` in `get_core_state`,
   `iron core restore <revision>`, the real-app restore process test, plus the
   follow-up guards: a docs source lint, MCP tool doc test, `iron smoke`
   running `iron core verify`, one shared plan comparison for sync, `--check`,
   `--dry-run` and preview, fresh store reads and a bounded lock wait. Evidence
   is in the Wave D card and the closure section below.

A card ships only when its named check passes on the integrated tree and the
evidence is recorded in `CORE_STUDIO.md`, `RELEASE.md`, `KANBAN.md`,
`ROADMAP_2.0.md` and `BATTERIES.md`. Anything not run is written as open.
Every number in this plan has a command behind it; no card claims a check that
was not run on the host.

## Phase 2 closure (2026-12-21)

CS-03 to CS-07 shipped in one pass on the integrated tree; every card below
has its named checks passing.

- **CS-03 Guard in `update`.** `ActionKind::Update(Option<Condition>)` shares
  the `Condition` type with `destroy`; the guard prints and parses in UP, Ruby,
  Python and Rust (`find`, `if <field> is <lit>`, `reject <status> "<msg>"`,
  `else`, `validate`, `update`), runs in the interpreter and the emitted Rust
  after the record is found and the body is parsed and before validation, and
  appears in `concepts.controllers[].conditions` as
  `condition.<Controller>.update`. The random generator emits guarded and
  unguarded updates; the `article` and `catalog` demos carry update guards
  (`423`).
- **CS-04 `length` rule.** `Model.validation` is a list of zero to two rules in
  declared order: at most one `presence` and one `length min <n> max <n>` on
  string fields (`min >= 1`, `max >= min`, inclusive, Unicode scalar values on
  the untrimmed value). Messages are `"<Field> is too short (minimum is <n>
  characters)"` and `"<Field> is too long (maximum is <n> characters)"`; the
  first failing rule in declared order answers `422`. Concepts list
  `validation.<Model>.<field>.<presence|length>` in declared order. A third
  rule, two rules on one field and wrong bounds are refused in every form.
- **CS-05 Many resources.** One to three units per program, each with its own
  model, segment, controller, store, `next_id` and route line (`resources_only`
  in declaration order); duplicate model names, controller names or segments
  and cross-resource constructs are refused. The `catalog` demo (Post + Comment)
  is checked in and the random generator covers one, two and three units.
- **CS-06 Deploy shape.** `iron deploy:init` detects `core/app.up` and sets
  `IRON_CORE_DATA=/app/db/core.json` (single) or `/app/db/core` (multi) in
  `deploy.json` and the Dockerfile; `iron new NAME --core` writes a synced core
  starter; `iron smoke` sets a temporary store and checks `GET /<segment>`
  (`200`, JSON array, `x-iron-core-revision`) for every resource. A Docker
  build is not claimed: Docker was not exercised on this host.
- **CS-07 Behavior replay.** `iron core script` prints the script as JSON,
  `iron core verify --base URL` replays it over HTTP and compares status, JSON
  body and the revision header (mismatch names the step and both answers; a
  connection failure is a setup error). `iron core openapi` and the MCP tool
  `get_core_openapi` print the OpenAPI 3.1 document; `preview_core_edit`
  validates a candidate in memory and writes nothing (and refuses an unknown
  file under `core/` like sync does); `iron core sync
  --dry-run` lists the files a sync would change. `iron core verify` fails a
  step on a wrong status or body and on a wrong or missing
  `x-iron-core-revision` header; OpenAPI request bodies use an input schema
  without `id`. Refusals carry a `hint`, and a view edit that loses to a
  `core/app.up` edit in the same scan is named in `superseded_views`.

- **CS-08 Minimal rollback.** `CoreState` keeps the canonical UP bytes of the
  last 5 distinct synced revisions in `.iron/core-history/<revision>.up`,
  newest first by snapshot time; a snapshot whose bytes do not hash to its
  file name is removed on load, refusals never enter history, and a failed
  snapshot write never fails a sync. `get_core_state.history` lists
  `{revision, sha256, current}` and survives a dev restart. `iron core restore
  <revision>` verifies the 12-hex id and the snapshot hash, parses, validates
  and prints the snapshot, then writes through the sync plan path (store
  records are never touched); an up-to-date tree prints `ok: already at
  revision <rev>` and writes nothing, and refused restores list the kept
  revisions or say none are kept. A running `iron dev` rebuilds and serves the
  restored revision. `.iron/` is in the generated and repository `.gitignore`.
  Follow-up contract guards shipped together: the docs renderer lints Markdown
  sources for unbalanced or unclosed backtick and tilde fences and literal
  escapes in prose (`site/markdown-lint.mjs`; `bun test
  site/markdown-lint.test.mjs`); a test pins the `DEV_MCP.md` tool headings to
  the runtime `tools/list` names and order; `iron smoke` replays the full
  `iron core verify` script for core apps (5 checks on the example); sync,
  `--check`, `--dry-run` and the MCP preview share one change-plan function
  and ordering, with `sync_check_dry_run_and_preview_share_one_change_plan`;
  the emitted store reloads from disk on every use (fresh cross-process reads)
  and waits at most 2 s for its write lock, answering 500 with
  `the store lock is still held after 2000 ms; try again`.

Evidence on 2026-12-21: `cargo test -p iron-up` 44 pass (6 unit, 9 behavior, 3
demo files, 12 emitter, 6 refusals, 8 round-trip); `cargo test -p core-studio`
10 pass; `cargo test -p iron-cli --bin iron` 322 pass (34 core, 14 MCP tests);
`cargo test -p iron-cli --test dev_core_process` 3 pass; `cargo test -p
iron-cli --test dev_mcp_process` 1 pass; `cargo test -p iron-cli --test
deploy_smoke` 3 pass; `iron core verify --base URL` against the example prints
`ok: 22 steps match core/app.up (revision 13a449ecf83c)`; `iron smoke` in
`examples/core-studio` passes 5 checks; `bash examples/core-studio/smoke.sh`
passes; `cd site && bun run docs && bun run check:docs` passes.
