# Iron Core Studio

> Phase 3 extends this slice with relations, query filters and sorts, `unique`
> and `range` validation, a SQLite store, opt-in HTML views, Ruby/Python
> behavior parity, whole-app graduation (`iron core graduate`) and release
> hardening. See [`CORE_STUDIO_3.md`](CORE_STUDIO_3.md) for the current shape;
> this page keeps the original vertical-slice contract and the refusal list.

Core Studio is the Iron core vertical slice. An agent edits a small app in UP,
Ruby, Python or Rust, the translator prints Iron Rust, `iron dev` hot-reloads
it, and the agent reads the live state, the request trace and errors over the
read-only MCP bridge. Runtime truth is Rust.

Three rules hold for every part of the slice:

- **Exact or refuse.** Every refusal starts with `Rust-only: `. Nothing is
  approximated or guessed. A refusal writes no file.
- **No AI in the translation path.** Parsing, printing, emitting and checking
  are plain deterministic Rust code. No metaprogramming is accepted.
- **Read-only MCP.** The bridge has no write tool and no shell tool. The edit
  preview tool (`preview_core_edit`) validates in memory and writes nothing.

## The tree Iron core v0 holds

- **One model, resource and controller per unit, one to three units** in one
  program. Units are independent: each has its own model, resource segment,
  controller, store and `next_id`. Units link by name; duplicate model names,
  controller names or route segments are refused.
- **Fields:** `id: integer` first, then fields of type `integer`, `string` or
  `boolean`.
- **Validation:** zero, one or two rules per model, kept in declared order: at
  most one `presence` on a string field and at most one `length` on a string
  field with inclusive bounds `min >= 1` and `max >= min`, counted in Unicode
  scalar values on the untrimmed value. Messages are
  `"<Field> can't be blank"`, `"<Field> is too short (minimum is <n> characters)"`
  and `"<Field> is too long (maximum is <n> characters)"`.
- **Controller:** exactly five actions: `index`, `show`, `create`, `update` and
  `destroy`.
- **Guards:** `destroy` always carries an `if field is literal` guard (reject
  with a status 400-599 and a message, otherwise delete). `update` may carry
  the same guard; it runs after the record is found and the body is parsed,
  before validation and the write.
- **Names and comments** on the program, model, fields, resource, controller
  and actions.

UP is the readable middle text form. The tree is the single source of truth for
all four forms. Canonical UP for a guarded update is:

```text
  action update
    find
    if published is true
      reject 423 "Published articles are locked"
    else
      validate
      update
    end
  end
```

A length rule prints as `validate title length min 3 max 40`; a presence rule
prints as `validate title present`. Multiple units print as model, resource
and controller triplets with a blank line between units. The full support
matrix and refusal lists are in [`crates/up/REPORT.md`](crates/up/REPORT.md).

## The example app

`examples/core-studio/` is the slice:

| Path | Role |
|---|---|
| `core/app.up` | The canonical app. The tree in this file is the source of truth. |
| `core/views/blog.rb`, `core/views/blog.py`, `core/views/blog.rs` | Editable views of the same tree in Ruby, Python and Rust (a `.rs` view is a view, not compiled code). Any file directly under `core/views/` with a `.rb`, `.py` or `.rs` extension is a view. |
| `src/generated_core.rs` | Generated Iron Rust: model structs, per-resource stores (in memory by default, or a JSON file/folder selected by `IRON_CORE_DATA`), JSON helpers, validation, `CORE_REVISION` and one controller per unit with the five actions. Do not edit it by hand. |
| `src/routes.rs` | Holds the generated block between `// iron:core begin` and `// iron:core end`: one controller import and one `app.resources_only::<Controller>("<segment>", &["index", "show", "create", "update", "destroy"]);` per unit, in declaration order. Keep both marker lines. |
| `src/lib.rs`, `src/main.rs` | A small starter app: `Config::from_env("core-studio").without_csrf()`, `app.mount_health()` and `routes::draw`. |
| `tests/core_studio.rs` | Proves each checked-in view is a canonical printing of the tree, the checked-in generated file equals `emit_iron`, the HTTP app behaves like the core interpreter (including the revision header), and the durable store survives restarts, refuses corrupt files, recovers when a bad file is fixed, serialises two processes with the lock file and paginates with `limit`/`offset`. |
| `smoke.sh` | Runs `iron core sync --check`, accepts each view with `iron core sync --from`, checks `--dry-run`, runs the crate tests, a live HTTP CRUD run, `iron core verify` against a second fresh instance and the revision header check. |

The app in `core/app.up` is a blog: a `Post` model (`id: integer`,
`title: string`, `published: boolean`), a presence rule on `title`, the `/posts`
resource, `PostsController` with `index`, `show`, `create`, `update` and
`destroy`, and a guard in `destroy`: if `published` is `true`, reject with
`409 "Published posts cannot be deleted"`; otherwise delete.

### Run it

From the repository root:

```sh
cargo build -p iron-cli
cd examples/core-studio

../../target/debug/iron core sync           # regenerate views, generated Rust and the routes block
../../target/debug/iron core sync --check   # write nothing; fail when a file is out of date
../../target/debug/iron core sync --dry-run # list the files a sync would change; write nothing
../../target/debug/iron core sync --from core/views/blog.rb   # accept the Ruby view as the input
../../target/debug/iron core openapi        # print the OpenAPI 3.1 document
../../target/debug/iron core script         # print the behavior script as JSON steps
../../target/debug/iron core verify --base http://127.0.0.1:3000   # replay the script over HTTP
../../target/debug/iron dev                 # build and serve; the MCP URL is printed on startup
sh smoke.sh                                 # sync checks, crate tests, live HTTP run and verify
```

On Windows the binary is `target/debug/iron.exe`. `iron dev` serves the app on
`127.0.0.1:3000` and the read-only MCP bridge on `127.0.0.1:3001` by default
(`PORT` and `IRON_MCP_PORT` change the ports).

A new core app is one command: `iron new NAME --core [DIR]` writes a standalone
starter (Cargo.toml, `src/main.rs`, `src/lib.rs`, `src/routes.rs` with the
markers, `core/app.up`, `core/views/blog.rb`, README, `.gitignore`) and runs the
first sync, so `src/generated_core.rs` and the routes block are ready and
`iron core sync --check` passes at once.

The store is in memory by default. To keep records in a JSON file, set
`IRON_CORE_DATA` to the file path when you start the app or `iron dev`
(`IRON_CORE_DATA=./data/core.json ../../target/debug/iron dev`); the folder
must exist. A multi-resource app takes a folder path instead and keeps one
`<segment>.json` file per resource inside it. `iron dev` starts the app with
its own environment plus unset `.env` values, so the variable reaches the
child app and survives its rebuilds. See
[Durable JSON store](#durable-json-store).

The `iron:core` block is written verbatim. `src/routes.rs` puts
`#[rustfmt::skip]` on `draw` so `cargo fmt` cannot split the long
`resources_only` lines. Without that attribute, run `iron core sync` after
`cargo fmt`; `iron core sync --check` reports the block as out of date until
then.

## `iron core sync`

```text
iron core sync [--from VIEW] [--check] [--dry-run]
```

- `iron core sync` uses `core/app.up` as the input. It prints every view from
  the tree, writes a view only when its bytes differ, then writes
  `src/generated_core.rs` and the `iron:core` block in `src/routes.rs` when they
  differ. `core/app.up` is rewritten in canonical form when needed.
- `iron core sync --from VIEW` uses the view (`.rb`, `.py` or `.rs` directly
  under `core/views/`) as the input. It reprints `core/app.up`, every view and
  the generated files. `./` and backslash spellings are accepted.
- `iron core sync --check` compares `core/app.up`, every view,
  `src/generated_core.rs` and the `iron:core` block with the tree in
  `core/app.up`. It writes nothing and exits non-zero when any of them is out of
  date. It cannot be combined with `--from` or `--dry-run`.
- `iron core sync --dry-run` reports what a sync would write without writing:
  `ok: dry run, up to date; revision <rev>` or
  `ok: dry run, N file(s) would change: a, b; revision <rev>`. It accepts
  `--from VIEW`.
- A success prints one line:
  `ok: models X, Y; resources /a, /b; five actions each; revision <12 hex>`
  (for the blog: `ok: models Post; resources /posts; five actions each; revision 13a449ecf83c`).
- A refusal prints `Rust-only: ...` with the file and, when the parser knows
  it, the line: `Rust-only: ... (core/app.up:23)`.

The revision is the first 12 hex digits of the SHA-256 of the canonical UP
bytes. `get_core_state` also returns the full 64-digit `sha256`. The revision is
stable for a given canonical tree and changes with any canonical edit,
including a comment-only edit.

`iron core sync` never prints a hint. `get_core_state` (and `preview_core_edit`)
carry a `hint` field with the next step for sync and layout refusals (missing
`core/`, missing `core/app.up`, out-of-date or mismatched files, missing or
broken route markers, unknown files); a parse error carries `hint: null`.

### What is refused

- A file under `core/` that is not `core/app.up` and not a view directly under
  `core/views/` with a `.rb`, `.py` or `.rs` extension (unknown extension,
  subfolder, notes or other files).
- A file under `core/` that is not UTF-8 text.
- A missing `core/` folder, a missing `core/app.up` for canonical sync, or a
  missing `VIEW` for `--from`.
- Any source outside Iron core v0 in any form (see `crates/up/REPORT.md`):
  more than three units, duplicate names or segments, a third validation rule,
  two rules on the same field, a wrong length bound, unknown fields or
  actions, or cross-resource references.
- A `src/routes.rs` without exactly one `// iron:core begin` line followed by
  exactly one `// iron:core end` line, or a missing `src/routes.rs`.

## `iron core restore <revision>`

```text
iron core restore <revision>
```

`iron dev` keeps the canonical UP bytes of the last 5 distinct synced revisions
in `.iron/core-history/<revision>.up` (outside `core/`, so the core scan never
sees it; `.iron/` is in `.gitignore`). History is newest first by snapshot
time and survives a dev restart; a snapshot whose bytes do not match its file
name is removed, extra snapshots past 5 are pruned, and refusals never enter
history. Revisions synced only with `iron core sync` outside `iron dev` are not
recorded. A failed snapshot write never fails a sync; that revision is then not
listed.

`iron core restore <revision>` puts a kept tree back on disk:

- The argument must be exactly 12 lowercase hex digits.
- The snapshot bytes must hash to the requested revision and be canonical UP;
  the snapshot is parsed, validated and printed, then written through the same
  plan and write path as `iron core sync`. `core/app.up`, views whose bytes
  differ, `src/generated_core.rs` and the `iron:core` block in `src/routes.rs`
  are rewritten when they differ. Store records are never touched. Like sync,
  restore refuses any file under `core/` that is not a core file or is not
  UTF-8 before it writes anything.
- Success prints
  `ok: restored <revision>; models ...; resources ...; five actions each`, or
  `ok: already at revision <revision>` when every file already matches (nothing
  is written).
- An unknown revision refuses with
  `Rust-only: unknown core revision <rev>; kept revisions: ...` (or
  `no core revisions are kept yet`), names `.iron/core-history/<rev>.up` and
  carries a hint; a corrupt or mismatched snapshot names that file with a hint;
  a folder without `core/` refuses like sync. No refusal writes a file.
- Restoring keeps the pre-restore revision in history, so the undo can itself
  be undone. In a running `iron dev`, the restored `src/generated_core.rs`
  makes the watcher rebuild and serve the restored revision on a new
  generation.

## `iron core verify`, `openapi` and `script`

```text
iron core verify --base URL
iron core openapi
iron core script
```

- `iron core script` prints the deterministic behavior script as pretty JSON
  steps `{ "step": 0, "method": "GET", "path": "/posts?limit=100&offset=0", "body": null }`.
  The script is generated from the tree: list with `limit`/`offset`, invalid
  first rule, too-long value, create/show/update/destroy/missing, update guard
  (stored match and an invalid body proving the guard runs before validation)
  and destroy guard, for every unit.
- `iron core verify --base URL` replays that script against a running app over
  HTTP, compares the status and the JSON body of every step (an empty body for
  `204`) and requires `x-iron-core-revision` to equal the canonical revision; a
  missing or different header fails the step. Each step prints
  `ok step N METHOD path STATUS`; the run ends with
  `ok: N steps match core/app.up (revision <rev>)`. A mismatch prints
  `step N METHOD path: expected <status> <body>, got <status> <body>` and exits
  non-zero. A connection failure is a setup error, not a pass. Run it against a
  fresh store: the script creates records with fixed ids.
- `iron core openapi` prints an OpenAPI 3.1 JSON document for `core/app.up`:
  one path item per resource (`/<segment>` with GET and POST, `/<segment>/{id}`
  with GET, PATCH, PUT and DELETE), `limit` and `offset` query parameters on
  the list route, a schema per model with `x-iron-presence`, `minLength`,
  `maxLength` and `x-iron-id-assigned`, an `Error` schema, guard notes and
  rejection responses. Request bodies for POST, PATCH and PUT use an input
  schema with every field except `id` (all required, unknown fields refused);
  responses use the stored-record schema.

## Edit rules while `iron dev` runs

`iron dev` watches `core/` beside `src/`, `views/`, `public/`, `config/` and
`.env`. On each scan it reads a snapshot of `core/` and applies the change with
these rules:

| Change under `core/` in one scan | Result |
|---|---|
| `core/app.up` changed (with or without a view edit or view removal) | `core/app.up` wins. Views and generated files are regenerated from it; a view removed in the same scan is not recreated. Changed views that lost to `core/app.up` are listed in `last_sync.superseded_views`, and `iron dev` prints `Core: core/app.up won over view edits (...); views rebuilt from core/app.up`. |
| Exactly one view changed and `core/app.up` is unchanged | The view is the input. `core/app.up` and all views are reprinted, generated files are updated. |
| More than one view changed in one scan | Refused: `more than one core view changed in one scan (...)`. Edit one file at a time. |
| A view was removed and `core/app.up` is unchanged | Refused: the missing view is named. Restore the view, or edit `core/app.up` to carry on without it. |
| A file added under `core/` that is not a core file, or a file that is not UTF-8 | Refused with the file named. |
| Nothing changed | No-op. |

After a refused edit the dev loop keeps the last good tree, the last good
concepts and the serving app. The refusal is recorded in `get_core_state` and
`get_errors` until a later edit is accepted. A refusal from parsing, validation
or the route markers writes nothing. If the disk itself fails part-way through
the write step (for example a read-only file), files written earlier in that
sync stay changed and the refusal names the file that failed.

A sync that changes `src/generated_core.rs` or the `iron:core` block sets
`runtime_changed: true`; the normal Rust watcher then rebuilds and restarts the
app, and the new generation becomes the serving revision when it starts. The
revision is embedded in `src/generated_core.rs` as
`const CORE_REVISION: &str = "<12 hex>";`, so any canonical edit (including a
comment-only edit) changes the generated Rust and triggers a rebuild. A sync
whose generated Rust and routes block already match (a no-op sync, for example
restoring the same bytes after a refusal) sets `runtime_changed: false`; no
restart happens, and the running child is adopted as serving the new revision
only when it already served the previous good revision and no rebuild is
pending. A failed first build (no child serving) or a failed rebuild is never
adopted, so `serving.in_sync` stays `false` until a build serves the current
revision.

### Startup

When `iron dev` starts in an app with a `core/` folder, it runs a startup sync
from `core/app.up` before the first build:

- Generated files that are stale are rewritten from `core/app.up`.
- A view whose bytes differ from the tree in `core/app.up` is refused with the
  two ways to resolve it:
  `iron core sync --from <view>` accepts the view, `iron core sync` restores it
  from `core/app.up`. Nothing is overwritten and the refusal is visible in
  `get_core_state` and `get_errors`.
- An app without `core/` is unaffected; `get_core_state`, `get_core_openapi`
  and `preview_core_edit` return the tool error `core_unavailable`.

## Runtime contract

`src/generated_core.rs` is plain Iron Rust built only on the framework prelude
(`iron::prelude::*`) and `serde_json`. It holds:

- `const CORE_REVISION: &str = "<12 hex>";` and
  `pub struct <Model>` for each unit with one public field per model field
  (`id: i64`, plus `String` or `bool` fields).
- One generic `Store<T> { records: Vec<T>, next_id: i64, path: Option<PathBuf>,
  load_error: Option<String> }` and one
  `static STORE_<SEGMENT>: OnceLock<Mutex<Store<Model>>>` per unit. With
  `IRON_CORE_DATA` unset the store is in memory and starts empty in each
  process, so it resets on every reload. With `IRON_CORE_DATA` set, see
  [Durable JSON store](#durable-json-store).
- Free helpers per unit (`<model>_to_json`, `<model>_from_json`,
  `<model>_from_store_json`, `<model>_validate`, `core_load_<helper>`,
  `core_path_<helper>`, `store_<helper>`, `core_begin_<helper>`,
  `core_save_<helper>`, `core_save_or_restore_<helper>`) and shared helpers
  `core_json(status, &Value)`, `core_error(status, message)`,
  `core_store_error(message)`, `core_query_error(message)`,
  `core_query_params(query)` and `core_lock(path)`.
- `pub struct <Controller> { pub ctx: Context }` per unit with
  `#[iron::controller]` and the five `async fn` actions `index`, `show`,
  `create`, `update`, `destroy`.

The routes block registers the five actions per unit with `resources_only`,
which maps `GET /<segment>`, `GET /<segment>/:id`, `POST /<segment>`,
`PATCH|PUT /<segment>/:id` and `DELETE /<segment>/:id`. CSRF is off in the
example app (`Config::from_env("core-studio").without_csrf()`).

Every JSON response, and the empty `204` of `destroy`, carries
`x-iron-core-revision: <CORE_REVISION>`.

### Query parameters

`GET /<segment>` accepts `?limit=<n>&offset=<n>`:

- `limit` is an integer from 1 to 100 (default 100); `offset` is an integer of
  at least 0 (default 0). Records are ordered by `id`, then skipped by `offset`
  and cut to `limit`.
- A repeated, unknown, missing-value or out-of-range parameter, or one that is
  not an integer, answers `400 {"error":"invalid query: <detail>"}` and never
  reads or writes the store. `?limit` with no `=` is invalid.

### Validation and guard order

- Validation rules run in declared order and the first failing message is
  `422 {"error":"<message>"}`. A `length` rule counts characters
  (Unicode scalar values) of the untrimmed string: fewer than `min` gives
  `"<Field> is too short (minimum is <n> characters)"`, more than `max` gives
  `"<Field> is too long (maximum is <n> characters)"`.
- On `update` the order is: parse body, load store, find record, check the
  update guard on the stored record, validate, write. A rejected guard on the
  stored record answers the declared status and message even when the new body
  would fail validation. `PUT` and `PATCH` take the same JSON body.
- On `destroy` the order is: find record, check the guard, delete.

For the blog app (`/posts`):

| Request | Success | Errors |
|---|---|---|
| `GET /posts` | `200` JSON array of posts | `400 {"error":"invalid query: ..."}` |
| `GET /posts/:id` | `200` post JSON | `400 {"error":"invalid id"}`, `404 {"error":"Post not found"}` |
| `POST /posts` | `201` created post JSON | `400`, `422` |
| `PATCH` or `PUT /posts/:id` | `200` updated post JSON | `400`, `404`, `422`, guard status |
| `DELETE /posts/:id` | `204` empty body | `400`, `404`, `409 {"error":"Published posts cannot be deleted"}` |

Every response body is JSON except the `204`. Error bodies are
`{"error": "<message>"}`. A store read or save failure answers
`500 {"error":"core store: <detail>"}` as described under
[Durable JSON store](#durable-json-store).

Body rules for `create` and `update`:

- The body must be a JSON object with exactly the non-`id` fields of the model.
  A missing field, an unknown field, an `id` field or a wrong value type is
  `400 {"error":"invalid body: <detail>"}`. `[]` and other non-object JSON
  values are `400 {"error":"invalid body: body must be a JSON object"}`.
- With a JSON content type (`application/json`), a body that is not valid JSON
  never reaches the controller: Iron's JSON parameter parser answers `400` with
  `{"error":"bad_request", "message": ..., "status": 400}` before dispatch.
  With any other content type the body reaches the controller and fails the
  JSON parse there: `400 {"error":"invalid body: ..."}`. The record is not
  touched in either case.
- A non-integer `:id` is `400 {"error":"invalid id"}` and is checked before the
  store is read. A missing record is `404 {"error":"<Model> not found"}`. On
  `update` the body is checked before the record lookup; validation runs after
  the lookup and the guard.

### Durable JSON store

The generated store reads `IRON_CORE_DATA` once, at first use:

- **Unset or empty:** every store stays in memory. It starts empty
  (`next_id: 1`) in each process and resets on every reload. This is the
  default, so the interpreter parity test and `smoke.sh` keep their behavior.
- **Set to a path:** a single-resource app uses that path as its JSON file. A
  multi-resource app uses that path as a folder and keeps one
  `<segment>.json` file per resource (for example `posts.json`, `comments.json`)
  with its own `next_id` and records; the folder must exist. `iron deploy:init`
  and `iron smoke` set `/app/db/core.json` (single) or `/app/db/core` (multi).
- When a path is set, every store use reloads the file from disk before it
  answers: a read (`index`, `show`) sees another process's last committed save
  without a restart, and a missing file reloads as an empty store
  (`next_id: 1`). A save happens after `create`, `update` and `destroy` while
  the store lock is held. Reads never write the file.

Each file holds `next_id` and the records in one JSON object:

```json
{
  "next_id": 3,
  "records": [
    { "id": 1, "title": "Hello", "published": true }
  ]
}
```

Load rules:

- A missing file starts empty with `next_id: 1`; the next save creates the
  file. A missing parent folder counts as missing: the store starts empty and
  the first save fails until the folder exists. The generated code does not
  create folders.
- The file must be UTF-8 JSON with exactly `next_id` and `records`: `next_id`
  is an integer of at least 1, `records` is an array of complete records (all
  model fields, including `id`, with the declared types and no extra fields),
  ids are positive and unique, and `next_id` is greater than every record id.
- A file that cannot be read or fails any load rule is a **load error**. Every
  action that uses the store answers `500 {"error":"core store: <detail>"}`
  (the detail names the file and the reason) and the file is never changed. A
  load error is retried on every store use: once the file is fixed, the running
  process loads it on its next request without a restart. The action order does
  not change: the `:id` check and the body checks still run before the store
  read on every action that does them, so a bad id, a malformed body or a
  wrong-typed body keeps its `400` answer on `show`, `create`, `update` and
  `destroy` even when the file is bad, and `create` still answers `422` for a
  blank title before the store is read. On `update` the store load and the
  record lookup come before validation, so a blank title on a bad file answers
  `500` (or `404` when the file loads and the record is missing).

Save rules and locking:

- A save happens after a successful in-memory `create`, `update` or `destroy`
  while the store lock is held. It serializes the whole store, writes a
  temporary file in the same folder (`.<name>.<pid>.tmp`), then renames it over
  the target. The target is never half written, and a successful rename
  replaces the previous file.
- Every write first takes an exclusive OS lock on `.<name>.lock` beside the
  store file (created if needed, left in place) and reloads the store file fresh
  under that lock, so a write never overwrites another process's committed
  records and never reuses an id. The lock wait is bounded: the write retries
  `try_lock` every 10 ms for up to 2 seconds, then answers
  `500 {"error":"core store: <file>: the store lock is still held after 2000 ms; try again"}`
  and changes nothing. Reads reload the file under the in-process mutex only
  and never wait for another process's lock; a read can show the last complete
  save while a write is in flight.
- A failed save removes the temporary file (best effort), restores the
  previous records and `next_id` in memory and answers
  `500 {"error":"core store: <detail>"}`. A response never reports a write
  that is not on disk. Earlier successful saves stay on disk.
- If the process stops between the temporary write and the rename, a `.tmp`
  file stays beside the target and the target still holds the last complete
  save. Saves do not call `fsync`, so the rename is atomic for readers of the
  file but is not a power-loss durability guarantee.
- `next_id` never advances past `i64::MAX`. When `next_id` is already
  `i64::MAX`, `create` answers
  `500 {"error":"core store: record id space is exhausted"}` before changing
  memory or disk. A file with `next_id: i64::MAX` still loads when every
  record id is smaller.
- The lock covers writes from several processes sharing one file; it is not a
  multi-file transaction. Each save rewrites the
  whole file and each write clones the record list for the rollback snapshot,
  so a write costs O(n) time and memory. `IRON_CORE_DATA` is read once per
  process; changing it needs a restart.

## Deploy and smoke

`iron deploy:init` reads `core/app.up` when it exists (a broken core file is an
error, not a silent fallback) and adds
`"IRON_CORE_DATA": "/app/db/core.json"` (single resource) or `"/app/db/core"`
(multi-resource folder) to `deploy.json`'s `environment` and the Dockerfile's
`ENV` block. `/app/db` is the declared volume. A plain app's manifest and image
stay unchanged. `iron smoke` starts a core app with a temporary
`IRON_CORE_DATA` store, checks `/health`, `/ready` and one route, skips the `/`
page check (a core app has no root page) and checks `GET /<segment>` for every
resource: status `200`, a JSON array body and
`x-iron-core-revision: <canonical revision>`. It then replays the full
`iron core verify` behavior script against the running app (using the same
temporary store) and adds a
`core verify  N steps match core/app.up, revision <rev>` line: a core smoke
run passes 5 checks for one resource (22 steps, revision `13a449ecf83c` on the
example) and 6 for several resources. A script mismatch fails `iron smoke`.

## MCP: `get_core_state`, `get_errors`, `get_core_openapi`, `preview_core_edit`

`iron dev` keeps one `CoreState` and shares it with the read-only MCP bridge
(eight tools; see `DEV_MCP.md` for the transport and every tool).

`get_core_state` takes `{}` and returns:

```json
{
  "revision": "13a449ecf83c",
  "serving": { "generation": 3, "revision": "13a449ecf83c", "in_sync": true },
  "canonical": { "path": "core/app.up", "sha256": "<64 hex>" },
  "views": [ { "path": "core/views/blog.rb", "language": "ruby" } ],
  "generated": [ "src/generated_core.rs", "src/routes.rs#iron:core" ],
  "history": [ { "revision": "13a449ecf83c", "sha256": "<64 hex>", "current": true } ],
  "concepts": {
    "models": [
      { "model": "Post",
        "fields": [ { "id": "field.Post.id", "name": "id", "type": "integer" } ],
        "validation": [ { "id": "validation.Post.title.presence", "field": "title", "rule": "presence" } ] }
    ],
    "resources": [
      { "id": "route.posts", "segment": "posts", "path": "/posts",
        "controller": "PostsController", "model": "Post",
        "actions": ["index", "show", "create", "update", "destroy"] }
    ],
    "controllers": [
      { "controller": "PostsController", "model": "Post",
        "actions": ["index", "show", "create", "update", "destroy"],
        "conditions": [
          { "id": "condition.PostsController.destroy", "field": "published", "op": "==", "value": true,
            "reject": { "status": 409, "message": "Published posts cannot be deleted" } }
        ] }
    ]
  },
  "last_sync": { "ok": true, "source": "core/app.up", "runtime_changed": false, "superseded_views": [] },
  "error": null
}
```

- `revision`, `sha256`, `views` and `concepts` are the last good tree. A refusal
  does not change them.
- `concepts` lists every model with `id: field.<Model>.<field>`,
  `validation.<Model>.<field>.<presence|length>` (in declared order; length
  entries carry `min` and `max`), every resource with `id: route.<segment>` and
  every controller with `conditions` entries (`condition.<Controller>.destroy`
  and `condition.<Controller>.update`), for every unit.
- `history` lists the kept revisions newest first by snapshot time
  (`revision`, full `sha256`, and `current: true` on the last good revision).
  It holds at most 5 distinct synced revisions, loaded from
  `.iron/core-history/<revision>.up` at `iron dev` startup, so it survives a
  dev restart and lists exactly the revisions `iron core restore <revision>`
  accepts. Refusals never enter it, and a snapshot whose bytes do not match
  its file name is removed on load.
- `serving.generation` is the `iron dev` build generation of the process that
  is actually serving; `serving.revision` is the tree that process was built
  from, or adopted after a sync that left the runtime alone (`null` before the
  first successful build). `serving.in_sync` is `true` only when the last core
  attempt succeeded and `serving.revision == revision`.
- `last_sync` describes the last attempt: `ok`; `source` is the input file on
  success (`core/app.up` or the view path) and the refused file on a refusal
  (`core/app.up`, a view, `src/routes.rs`, or another file named in the
  refusal); `runtime_changed` is always `false` on a refusal;
  `superseded_views` names changed views that lost to a `core/app.up` edit in
  the same scan (`[]` otherwise).
- `error` is `null`, or
  `{ "kind": "core", "message": "Rust-only: ...", "file": "core/app.up", "line": 23, "hint": <string or null> }`
  (`line` is `null` when the parser does not know it; `hint` is `null` for a
  parse error and names the next step for sync and layout refusals).
- Before any state is recorded, `revision`, `sha256`, `concepts`, `last_sync`,
  `error` and `serving.generation` are `null`, `views` is `[]`; `history`
  lists any snapshots loaded from `.iron/core-history/` (`[]` on a fresh app).
- An app without a `core/` folder returns the tool error `core_unavailable`.

`get_errors` keeps its `kind: "build"` and `kind: "runtime"` entries and adds a
`kind: "core"` entry with the refusal text (`message (file:line)`) while a core
refusal stands. The core entry stays after a later build clears the dev build
error, and it is not repeated when the build error text is already the same.

`get_core_openapi` returns the OpenAPI 3.1 document for the last good tree (the
same document as `iron core openapi`) and writes nothing.

`preview_core_edit` takes `{ "language": "up" | "ruby" | "python" | "rust", "source": "..." }`
and validates the candidate in memory without writing any file. A good
candidate returns
`{ "ok": true, "revision", "sha256", "runtime_changed", "files_changed", "concepts" }`;
`files_changed` lists the files a sync would change, in sync order. A refused
candidate returns `{ "ok": false, "error": { "message", "file", "line", "hint" } }`
as a normal tool result, with `file` named `candidate.<up|rb|py|rs>`.

`list_routes` and `check_route` scan `src/routes.rs` statically, so the generated
`resources_only` lines make every unit's routes visible: for the blog,
`GET /posts`, `POST /posts`, `GET /posts/:id`, `PATCH /posts/:id`,
`PUT /posts/:id` and `DELETE /posts/:id`.

## Tests

- `cargo test -p iron-up`: 44 tests: 6 unit (including the OpenAPI request
  schema), 9 behavior (compiled Rust against the interpreter for every sample,
  multi-unit and random programs, including the JSON behavior script), 3 demo
  files, 12 Iron emitter, 6 refusal and 8 round-trip tests.
- `cargo test -p core-studio`: 10 tests. Every checked-in view (`blog.rb`,
  `blog.py`, `blog.rs`) equals `iron_up::print` for its language and parses
  back to an equal tree; the checked-in `src/generated_core.rs` equals
  `emit_iron` byte for byte and `src/routes.rs` contains the emitted block; the
  real HTTP app matches the interpreter on every step of `behavior_script`
  (status, JSON body and `x-iron-core-revision` header) and refuses bad bodies,
  bad queries, bad ids and missing records with the documented status and JSON.
  Process tests start a real `core-studio` binary on loopback with
  `IRON_CORE_DATA`: a restart keeps records and `next_id`; corrupt, empty,
  wrongly typed or inconsistent files and a directory path answer 500 and leave
  the path untouched, and a repaired file recovers without a restart; a failed
  write (lock blocked by a folder, missing folder) answers 500 and leaves the
  file and later reads unchanged; two processes share one file with fresh
  reads (B reads A's record without a write) and locked writes that never
  reuse ids; a held store lock times out after 2 s with 500 and the next write
  succeeds; a store
  at the end of the id space answers 500 on `create` without changing memory,
  file or the state loaded after a restart; and `limit`/`offset` pagination and
  every invalid query answer 400.
- `cargo test -p iron-cli --bin iron core`: 34 tests. Core sync, restore and
  verify tests: sync writes
  all files, view edit, `core/app.up` wins with `superseded_views`, refusal
  writes nothing and names the line, hints, two views refused, removed view
  refused, unknown and non-UTF-8 files refused, comment-only edit changes the
  revision and the generated revision header, rename rewrites
  controller/segment/routes/views, startup mismatch refusal and `--from`
  accept, startup repairs stale generated files, `--check` and `--dry-run`
  write nothing, `preview_source` validates in memory, missing or duplicated
  markers, bad `--from` inputs, no `core/` folder, preview refusing an unknown
  file under `core/` like sync does, and the `CoreState` JSON shape. History
  tests cover the 5-revision cap, no duplicates, move-to-front, loading from
  disk, corrupt snapshot removal, refusals not recorded, a failed snapshot
  write and a kept revision whose rewrite fails; restore tests cover
  byte-for-byte restore with repair of a broken `core/app.up`, the
  already-at-revision no-op, CLI output, and refusals for unknown, malformed,
  unparseable and mismatched revisions that write nothing. The
  verify tests run `verify_against` against a loopback stub server: an honest
  server passes every step, a wrong status or body fails with the step and
  both answers, a wrong or missing `x-iron-core-revision` header fails the
  step, and a refused connection or non-http URL is a setup error.
- `cargo test -p iron-cli --bin iron`: 322 tests (34 core, 14 MCP and the rest
  of the CLI suite).
- `cargo test -p iron-cli --bin iron mcp`: 14 MCP unit tests, including
  `get_core_state`, `get_core_openapi`, `preview_core_edit`, `core_unavailable`,
  the `get_errors` merge, and a doc guard that `DEV_MCP.md` documents every
  tool in `tools/list` order.
- `cargo test -p iron-cli --test dev_core_process`: 3 tests. Two start a real
  `iron dev` in a temporary probe app with `core/`: startup repairs the
  missing generated file, a Ruby view edit syncs, regenerates and restarts on
  a new serving generation, a broken `core/app.up` is refused with file and
  line in `get_core_state` and `get_errors`, restoring the canonical bytes
  clears the error, and a failed build never adopts an unserved revision. The
  third copies the real `examples/core-studio` app (sources and `core/`) into a
  temporary folder, lets `iron dev` build it in the workspace target folder,
  and drives the running app over HTTP: `GET /posts` is `[]`, `POST /posts`
  with `published: true` answers `201`, and `DELETE /posts/1` answers `409`
  with `Published posts cannot be deleted`. After a `core/views/blog.rb` edit
  changes the guard to `423` / `Published posts are locked`, `iron dev` syncs
  the view, rebuilds and restarts on a new serving generation; the rebuilt app
  answers `DELETE /posts/1` with `423` and the new message, keeps the record
  (`GET /posts/1` `200`), then serves update (`PATCH` `200`), delete after
  unpublish (`204`) and `404` for the deleted record. Then
  `iron core restore <first revision>` runs from the shell: `iron dev` syncs
  the restored files, rebuilds and serves the `409` guard again on a new
  generation, `history` lists the restored revision as current beside the
  edited one, and a second restore of the same revision prints
  `ok: already at revision <rev>`.
- `cargo test -p iron-cli --test dev_mcp_process`: a real `iron dev` with the
  eight-tool list, and `core_unavailable` for `get_core_state`,
  `get_core_openapi` and `preview_core_edit` on an app without `core/`.
- `cargo test -p iron-cli --test deploy_smoke`: generated apps pass
  `deploy:init` and `smoke`; a core starter from `iron new --core` syncs,
  deploys with `IRON_CORE_DATA`, checks `openapi` and `script`, and passes
  `smoke` with the resource route, revision header and `core verify` check
  (5 checks).

## Limits

- Core v0 covers one to three units, zero to two validation rules per model,
  one `length` rule on a string field, one optional update guard and one
  destroy guard per unit (see `crates/up/REPORT.md` for the full list). Anything
  else is refused with `Rust-only: `. Model names that the generated Rust needs
  for its support code (`Store`, `Value`, `Response`, `Status`, `Context`,
  `Mutex`, `MutexGuard`, `OnceLock`) are refused in every form, like keywords.
- Views are exact printings of the one tree. A view is not an independent
  source of custom code.
- By default the stores are in memory: a restart or reload starts with no
  records. With `IRON_CORE_DATA` set, each store is one JSON file (or one file
  per resource in a folder), every read reloads the file, whole-file saves are
  serialised by a lock file with a 2 s wait, the folder must exist, and a load
  error answers 500 until the file is fixed.
- `iron dev` does not accept a removed view as a change; restore the file or
  edit `core/app.up`. `iron core sync` in a folder with no views succeeds and
  keeps `core/app.up` as the only input.
- Phase 2 cards CS-01 to CS-08 are shipped; the closure record is in
  [`CORE_STUDIO_2.md`](CORE_STUDIO_2.md).
- Rollback is the code tree only (store records are never rolled back), CLI
  only (the MCP bridge stays read-only), and history keeps 5 revisions.
"
