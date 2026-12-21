# Core Studio Phase 3 — relations, SQLite, HTML, graduation and release hardening

Phase 3 closes the gap between the Core Studio slice and a small product. All
nine follow-up slices below shipped on 2026-12-21 in the same tree. The three
rules do not change: **exact or refuse** (`Rust-only: `, file, line, hint), **no
AI in the translation path**, and **read-only MCP** (eight tools).

The earlier records are [`CORE_STUDIO.md`](CORE_STUDIO.md) (slice, runtime
contract and refusals) and [`CORE_STUDIO_2.md`](CORE_STUDIO_2.md) (durable JSON
store, update guard, validation breadth, multiple units, deploy shape, replay
and rollback).

## What Phase 3 adds

| Slice | Surface | Main effect |
|---|---|---|
| 4 Relations | `belongs_to`, `has_many`, `delete cascade` / `delete restrict` | Foreign keys, parent checks, restrict and cascade deletes, nested routes |
| 5 Queries | `filter <field>`, `sort <field>`, `?field=value`, `?sort=&order=` | AND filters, stable sorts, `400 invalid query: ...` on bad input |
| 6 Validation | `unique`, `range min N max M`, optional message | Up to four rules per model, one per kind, declared order |
| 7 SQLite | `IRON_CORE_DATA=sqlite://<path>` | Schema v1, foreign keys, indexes, `BEGIN IMMEDIATE` transactions |
| 8 HTML | `respond html` | Opt-in HTML pages and forms, JSON stays the default |
| 9 Parity | `scripts/core-parity.rb`, `scripts/core-parity.py` | Printed Ruby and Python views match the 119-step behavior script |
| 10 Graduation | `iron core graduate` | Generated files become hand-written Rust; sync stops writing them |
| 11 Release | Release scripts, workflows, Dockerfile, `RELEASE.md` | Reproducible source tarballs, build plan, external signing and container path |

## 4. Relations

A child model names its parent and foreign key:

```
model Comment
  field id: integer
  field body: string
  field post_id: integer
  belongs_to Post post_id delete cascade
end
```

The parent model declares the matching children:

```
model Post
  field id: integer
  field title: string
  has_many Comment
end
```

Rules:

- `has_many` and `belongs_to` must agree in both directions, one child
  declaration per parent, and a cycle is refused.
- The foreign key is an `integer` field other than `id`.
- Creating or updating a child whose parent id does not exist answers
  `422 {"error":"<Parent> must exist"}`.
- Deleting a parent with `delete restrict` and live children answers
  `409 {"error":"Cannot delete <Parent> while <Child> records reference it"}`.
- Deleting a parent with `delete cascade` deletes its children in the same
  transaction (SQLite) or write step (memory/JSON).
- `iron core sync` emits `app.nested::<ChildController>("<parent>", "<child>")`.
  The nested index route reads `ctx.params.str("<fk>")`, requires an integer,
  and filters the list by that parent id. A child body or query that disagrees
  with the route value is refused or overridden by the route value. Nested
  member routes (`show`, `edit`, `update`, `destroy`) require the route parent
  key to match the record's foreign key; a mismatch answers
  `404 {"error":"<Child> not found"}`, so a child of another parent is not
  readable, movable or deletable under the wrong parent. The flat resource
  route keeps the same actions.
- Both forms appear in UP, Ruby (`HAS_MANY`, `BELONGS_TO`), Python, Rust and the
  random generator; the interpreter and compiled Rust apply the same rules.

## 5. Query filters and sorts

A model declares the allowed query fields:

```
model Post
  filter published
  filter title
  sort title
  sort views
end
```

`GET /<segment>` accepts:

- `?<filter_field>=<value>` for each declared `filter`, combined with AND.
  String filters compare the raw string; integer and boolean filters require a
  valid value.
- `?sort=<field>&order=asc|desc` for each declared `sort`. Missing `order`
  defaults to ascending; ties break by `id` ascending.

An unknown parameter, a repeated parameter, an unknown filter or sort field, a
bad `order` value, a bad `limit`/`offset` value or an unparseable integer or
boolean filter answers `400 {"error":"invalid query: ..."}`. The OpenAPI
document lists the query parameters for each route.

## 6. Validation depth

A model holds at most four validation rules, one per kind, in declared order:

- `presence` on a string field (at most one).
- `length min N max M` on a string field (at most one; counts characters on the
  untrimmed value).
- `range min N max M` on an integer field (at most one; inclusive).
- `unique` on a string or integer field (at most one).

Each rule accepts an optional custom message, for example
`validate title unique "A post with that title already exists"`. Without a
custom message the deterministic default text is used. Uniqueness excludes the
record's own `id` on update (`exclude_id` in memory/JSON, `id != ?2` in SQLite).
The first failing rule in declared order produces `422 {"error":"<message>"}`.

## 7. SQLite store

`IRON_CORE_DATA` selects the store:

- unset or empty: in-memory store;
- `sqlite://<path>`: SQLite database file through `iron::rusqlite`
  (`crates/iron` re-exports `rusqlite` under its `sqlite` feature);
- any other value: the Phase 2 JSON file or folder store.

The SQLite schema is version 1 (`PRAGMA user_version`). A new database creates
`iron_core_state(segment, next_id)`, one table per resource segment with
`NOT NULL`, `PRIMARY KEY`, `UNIQUE` columns and `FOREIGN KEY ... ON DELETE
RESTRICT|CASCADE`, plus indexes for filter, sort and foreign-key fields.
Writes run inside `BEGIN IMMEDIATE`; failures roll back. A database with a
newer `user_version` answers `500` instead of guessing. Every query uses bound
parameters. SQLite and the memory/JSON stores pass the same CRUD, query,
validation, relation and migration behaviors in `examples/core-catalog/tests/`.

## 8. HTML views

A controller opts in with `respond html` in UP, `RESPOND_HTML = true` in Ruby,
`RESPOND_HTML = True` in Python and `pub const <MODEL>_RESPOND_HTML: bool = true;`
in Rust.

- JSON remains the default. HTML is returned only when the request `Accept`
  header contains `text/html` and does not contain `application/json`.
- HTML controllers add the `new` and `edit` actions and routes:
  `GET /<segment>/new` and `GET /<segment>/<id>/edit`.
- Forms post to the collection or member URL with a hidden `_method` field
  (`patch`/`delete` where needed) and `application/x-www-form-urlencoded`
  bodies. Successful creates and updates answer `303 See Other` to the record
  page; deletes answer `303` to the collection.
- Every dynamic value is HTML-escaped (`&`, `<`, `>`, `"`, `'`). Errors use an
  HTML error page when HTML was negotiated and the JSON error otherwise;
  this covers invalid query parameters, store and SQLite failures, missing
  records, guards and validation.
- JSON controllers keep exactly the five JSON actions and the five original
  routes.

## 9. Ruby and Python behavior parity

Printed Ruby and Python controllers carry `MODEL = <ModelName>` plus the shared
view constants (`FIELDS`, `FILTERS`, `SORTS`, `HAS_MANY`, `BELONGS_TO`,
`RESPOND_HTML`). Two external harnesses load a printed view in the real
interpreter and serve its JSON API on a loopback port:

```sh
ruby scripts/core-parity.rb examples/core-catalog/core/views/studio.rb <port> 8e610928d3f4
python scripts/core-parity.py examples/core-catalog/core/views/studio.py <port> 8e610928d3f4
iron core verify --base http://127.0.0.1:<port>
```

The harnesses use the printed model's `validate`, controller action methods and
view constants, and layer query parsing, parent checks with rollback,
restrict/cascade deletes and nested route filtering around them. The integration
test `crates/iron-cli/tests/core_parity.rs` runs `iron core sync --check`, starts
both harnesses, and replays the 119-step studio behavior script against each.
It looks for Ruby at `IRON_RUBY`, `ruby`, `ruby.exe` or
`C:/Ruby40-x64/bin/ruby.exe`, and Python at `IRON_PYTHON`,
`../../pyembed/python.exe`, `python3/python/python.exe`; CI installs `ruby` and
`python3`.

## 10. Graduation

`iron core graduate` turns the generated core files into hand-written Rust in
one step. It requires a present `core/app.up`, a matching
`src/generated_core.rs` and the original `iron:core begin/end` routes block;
all checks run before the first write.

What it writes:

- `src/generated_core.rs`: replaces the generated header with
  `// Hand-written Iron controllers, graduated from Iron core.` (the
  `GRADUATED_HEADER` text), adds `// Owned by the application: edit this file
  directly; iron core sync no longer writes it.` and
  `// Graduated from revision <rev> (<sha256>).`, then keeps the generated
  body.
- `src/routes.rs`: replaces the markers with
  `// iron:core graduated begin (hand-written)` and
  `// iron:core graduated end (hand-written)`.
- `.iron/core-graduated.json`: the manifest with `owner: "hand-written"`,
  `revision`, `sha256`, `resources`, `controller_file`, `routes_file` and
  `manifest`.

Afterward the app owns those files:

- `iron core sync`, `sync --from`, `sync --check`, `sync --dry-run`,
  `iron core restore` and the MCP `preview_core_edit` refuse with a `Rust-only: `
  message that names the graduation manifest.
- `iron dev` performs no startup sync and `apply_change` is a no-op, so edits
  to the hand-written Rust files are never overwritten.
- `get_core_state` reports `ownership: "hand-written"` and the `graduated`
  object; `present` stays true. `history` is empty because restore refuses
  after graduation. It loads the archived `core/app.up` read-only, so
  `revision`, `sha256` and `concepts` stay available, and `get_core_openapi`
  keeps working.
- `core/app.up` and `core/views/` stay on disk as the archived source of the
  graduation, and `iron core verify`, `openapi` and `script` still read the
  canonical tree.

## 11. Release and deploy hardening

- `scripts/release-crates.mjs` builds deterministic `.crate` source tarballs
  for every publishable workspace crate in `target/crates` (sorted entries,
  fixed mode, uid/gid, mtime and gzip header) with `manifest.json` and
  `CRATES.sha256`; `--check` rebuilds in memory and compares every byte.
- `scripts/reproducible-build.mjs` records the Linux build plan
  (`RUSTFLAGS --remap-path-prefix`, `SOURCE_DATE_EPOCH`, `CARGO_INCREMENTAL=0`,
  `LC_ALL=C`, `TZ=UTC`), writes a single-build manifest (`--build`), and
  compares two builds of `iron-cli` in one target folder (`--compare`,
  `--check`, `--require-proof`).
- `scripts/release-sign.mjs` signs and verifies detached armored GPG signatures
  for `release/SHA256SUMS` and `release/BUILT_ARTIFACTS.sha256` with an
  external key (`IRON_RELEASE_GPG_KEY`, optional `IRON_RELEASE_GNUPGHOME`).
  Committed records stay unsigned; real signing stays owner-only.
- `.github/workflows/release.yml` runs provenance, the two-build compare,
  Linux built-artifact record, crate tarballs, hardening tests, optional signing
  and artifact upload, plus a Docker build and container smoke of
  `docker/core-studio.Dockerfile`; `.dockerignore` trims the build context and
  `ci.yml` adds a `release-scripts` job.
- `RELEASE.md` holds the exact commands and checked/unchecked status. Docker is
  not installed on this host, so the image build and container smoke were not
  run locally, and the new release workflow was not run on GitHub in this pass.
  The local hardening tests, crate tarball build/check and throwaway-key GPG
  test pass.

## Example and tests

`examples/core-catalog/` is the Phase 3 example app (revision
`8e610928d3f4`): Post has comments (cascade) and notes (restrict), four
validation rules, filters and sorts, HTML responses, and three checked-in views
(`core/views/studio.rb`, `.py`, `.rs`). Its tests cover generated layout,
interpreter parity over the full behavior script, SQLite persistence across
restarts and migrations, and HTML forms, escaping, redirects, opt-in
negotiation and nested routes. Build and run:

```sh
cargo test -p iron-up --tests
cargo test -p core-studio
cargo test -p core-catalog
cargo test -p iron-cli --test core_parity
cargo test -p iron-cli --bin iron
cd site && bun run docs && bun run check:docs
```

## Limits named

- Graduation is one-way: there is no `un graduate` command; delete the
  manifest and markers by hand to return the app to generated ownership.
- SQLite schema version 1 has no migrations beyond refusing a newer
  `user_version`; columns mirror the model fields at first creation.
- HTML views are escaped CRUD pages and forms, not a template language or
  styling system; JSON stays the default.
- Ruby and Python hosts are parity harnesses for the printed API, not
  production runtimes; Rust remains the runtime truth.
- Docker image build, real external GPG signing and GitHub workflow execution
  were not run on this host; `RELEASE.md` names each open item.
