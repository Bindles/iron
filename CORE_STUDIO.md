# Iron Core Studio

Core Studio is the Iron core vertical slice. An agent edits a small app in UP
or Ruby, the translator prints Iron Rust, `iron dev` hot-reloads it, and the
agent reads the live state, the request trace and errors over the read-only
MCP bridge. Runtime truth is Rust.

Three rules hold for every part of the slice:

- **Exact or refuse.** Every refusal starts with `Rust-only: `. Nothing is
  approximated or guessed. A refusal writes no file.
- **No AI in the translation path.** Parsing, printing, emitting and checking
  are plain deterministic Rust code. No metaprogramming is accepted.
- **Read-only MCP.** The bridge has no write tool and no shell tool.

## The example app

`examples/core-studio/` is the slice:

| Path | Role |
|---|---|
| `core/app.up` | The canonical app. The tree in this file is the source of truth. |
| `core/views/blog.rb`, `core/views/blog.py`, `core/views/blog.rs` | Editable views of the same tree in Ruby, Python and Rust (a `.rs` view is a view, not compiled code). Any file directly under `core/views/` with a `.rb`, `.py` or `.rs` extension is a view. |
| `src/generated_core.rs` | Generated Iron Rust: model struct, store (in memory by default, or a JSON file selected by `IRON_CORE_DATA`), JSON helpers, validation and `PostsController` with the five actions. Do not edit it by hand. |
| `src/routes.rs` | Holds the generated block between `// iron:core begin` and `// iron:core end`: the controller import and `app.resources_only::<PostsController>("posts", &["index", "show", "create", "update", "destroy"]);`. Keep both marker lines. |
| `src/lib.rs`, `src/main.rs` | A small starter app: `Config::from_env("core-studio").without_csrf()` and `routes::draw`. |
| `tests/core_studio.rs` | Proves each checked-in view is a canonical printing of the tree, the checked-in generated file equals `emit_iron`, the HTTP app behaves like the core interpreter, and the durable store survives restarts, refuses corrupt files and rolls back a failed save. |
| `smoke.sh` | Runs `iron core sync --check`, accepts each view with `iron core sync --from`, checks again, runs the crate tests and a live HTTP CRUD run. |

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
../../target/debug/iron core sync --from core/views/blog.rb   # accept the Ruby view as the input
../../target/debug/iron dev                 # build and serve; the MCP URL is printed on startup
sh smoke.sh                                 # sync check, crate tests, live HTTP run
```

On Windows the binary is `target/debug/iron.exe`. `iron dev` serves the app on
`127.0.0.1:3000` and the read-only MCP bridge on `127.0.0.1:3001` by default
(`PORT` and `IRON_MCP_PORT` change the ports).

The store is in memory by default. To keep records in a JSON file, set
`IRON_CORE_DATA` to the file path when you start the app or `iron dev`
(`IRON_CORE_DATA=./data/core.json ../../target/debug/iron dev`); the folder
must exist. `iron dev` starts the app with its own environment plus unset
`.env` values, so the variable reaches the child app and survives its
rebuilds. See [Durable JSON store](#durable-json-store).

The `iron:core` block is written verbatim. `src/routes.rs` puts
`#[rustfmt::skip]` on `draw` so `cargo fmt` cannot split the long
`resources_only` line. Without that attribute, run `iron core sync` after
`cargo fmt`; `iron core sync --check` reports the block as out of date until
then.

## `iron core sync`

```text
iron core sync [--from VIEW] [--check]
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
  date. It cannot be combined with `--from`.
- A success prints one line:
  `ok: model Post, resource /posts, 5 actions; revision <12 hex>`.
- A refusal prints `Rust-only: ...` with the file and, when the parser knows
  it, the line: `Rust-only: ... (core/app.up:23)`.

The revision is the first 12 hex digits of the SHA-256 of the canonical UP
bytes. `get_core_state` also returns the full 64-digit `sha256`. The revision is
stable for a given canonical tree and changes with any canonical edit,
including a comment-only edit.

### What is refused

- A file under `core/` that is not `core/app.up` and not a view directly under
  `core/views/` with a `.rb`, `.py` or `.rs` extension (unknown extension,
  subfolder, notes or other files).
- A file under `core/` that is not UTF-8 text.
- A missing `core/` folder, a missing `core/app.up` for canonical sync, or a
  missing `VIEW` for `--from`.
- Any source outside Iron core v0 in any form (see `crates/up/REPORT.md`).
- A `src/routes.rs` without exactly one `// iron:core begin` line followed by
  exactly one `// iron:core end` line, or a missing `src/routes.rs`.

## Edit rules while `iron dev` runs

`iron dev` watches `core/` beside `src/`, `views/`, `public/`, `config/` and
`.env`. On each scan it reads a snapshot of `core/` and applies the change with
these rules:

| Change under `core/` in one scan | Result |
|---|---|
| `core/app.up` changed (with or without a view edit or view removal) | `core/app.up` wins. Views and generated files are regenerated from it; a view removed in the same scan is not recreated. |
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
app, and the new generation becomes the serving revision when it starts. A sync
whose generated Rust and routes block are unchanged (for example a comment-only
edit, or adding a view with the same tree) sets `runtime_changed: false`; no
restart happens. The running child is adopted as serving the new revision only
when it was already serving the previous good revision and no rebuild is
pending. A failed first build (no child serving) or a failed rebuild (the child
serves an older revision) is never adopted, so `serving.in_sync` stays `false`
until a build serves the current revision.

### Startup

When `iron dev` starts in an app with a `core/` folder, it runs a startup sync
from `core/app.up` before the first build:

- Generated files that are stale are rewritten from `core/app.up`.
- A view whose bytes differ from the tree in `core/app.up` is refused with the
  two ways to resolve it:
  `iron core sync --from <view>` accepts the view, `iron core sync` restores it
  from `core/app.up`. Nothing is overwritten and the refusal is visible in
  `get_core_state` and `get_errors`.
- An app without `core/` is unaffected; `get_core_state` returns the tool error
  `core_unavailable`.

## Runtime contract

`src/generated_core.rs` is plain Iron Rust built only on the framework prelude
(`iron::prelude::*`) and `serde_json`. It holds:

- `pub struct <Model>` with one public field per model field (`id: i64`, plus
  `String` or `bool` fields).
- A private `Store { records: Vec<Model>, next_id: i64, path: Option<PathBuf>,
  load_error: Option<String> }` in `static STORE: OnceLock<Mutex<Store>>`.
  With `IRON_CORE_DATA` unset the store is in memory and starts empty in each
  process, so it resets on every reload. With `IRON_CORE_DATA` set to a path,
  see [Durable JSON store](#durable-json-store).
- Free helpers: `<model>_to_json`, `<model>_from_json`,
  `<model>_from_store_json`, `<model>_validate`, `core_json(status, &Value)`,
  `core_error(status, message)`, `core_store_error(message)`, `core_load`,
  `core_save` and `core_save_or_restore`.
- `pub struct <Controller> { pub ctx: Context }` with `#[iron::controller]` and
  the five `async fn` actions `index`, `show`, `create`, `update`, `destroy`.

The routes block registers the five actions with `resources_only`, which maps
`GET /<segment>`, `GET /<segment>/:id`, `POST /<segment>`, `PATCH|PUT
/<segment>/:id` and `DELETE /<segment>/:id`. CSRF is off in the example app
(`Config::from_env("core-studio").without_csrf()`).

For the blog app (`/posts`):

| Request | Success | Errors |
|---|---|---|
| `GET /posts` | `200` JSON array of posts | |
| `GET /posts/:id` | `200` post JSON | `400 {"error":"invalid id"}`, `404 {"error":"Post not found"}` |
| `POST /posts` | `201` created post JSON | `400`, `422` |
| `PATCH` or `PUT /posts/:id` | `200` updated post JSON | `400`, `404`, `422` |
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
- Validation runs after the body is parsed and, for `update`, after the record
  is found: a blank title is `422 {"error":"Title can't be blank"}`.
- A non-integer `:id` is `400 {"error":"invalid id"}` and is checked before the
  store is read. A missing record is `404 {"error":"Post not found"}`. For
  `update`, the body is checked before the record lookup; validation runs after.
- In `destroy`, the guard condition is checked after the record is found and
  before deletion.

### Durable JSON store

The generated store reads `IRON_CORE_DATA` once, at first use:

- **Unset or empty:** the store stays in memory. It starts empty (`next_id: 1`)
  in each process and resets on every reload. This is the default, so the
  interpreter parity test and `smoke.sh` keep their behavior.
- **Set to a path:** the store is that JSON file, resolved from the app's
  working directory. It loads at first use and saves after `create`, `update`
  and `destroy`. Reads (`index`, `show`) never write the file.

The file holds `next_id` and the records in one JSON object:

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
  (the detail names the file and the reason) and the file is never changed.
  The load error stays for the life of the process; fix the file and restart to
  load it. The action order does not change: the `:id` check and the body
  checks still run before the store read on every action that does them, so a
  bad id, a malformed body or a wrong-typed body keeps its `400` answer on
  `show`, `create`, `update` and `destroy` even when the file is bad, and
  `create` still answers `422` for a blank title before the store is read. On
  `update` the store load and the record lookup come before validation, so a
  blank title on a bad file answers `500` (or `404` when the file loads and the
  record is missing).

Save rules:

- A save happens after a successful in-memory `create`, `update` or `destroy`
  while the store lock is held. It serializes the whole store, writes a
  temporary file in the same folder (`.<name>.<pid>.tmp`), then renames it over
  the target. The target is never half written, and a successful rename
  replaces the previous file.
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

Limits: one process owns the file. There is no cross-process lock or merge, so
two processes that point at the same file overwrite each other. Each save
rewrites the whole file and each write clones the record list for the rollback
snapshot, so a write costs O(n) time and memory. `IRON_CORE_DATA` is read once
per process; changing it needs a restart.

## MCP: `get_core_state` and `get_errors`

`iron dev` keeps one `CoreState` and shares it with the read-only MCP bridge
(see `DEV_MCP.md` for the transport and every tool).

`get_core_state` takes `{}` and returns:

```json
{
  "revision": "13a449ecf83c",
  "serving": { "generation": 3, "revision": "13a449ecf83c", "in_sync": true },
  "canonical": { "path": "core/app.up", "sha256": "<64 hex>" },
  "views": [ { "path": "core/views/blog.rb", "language": "ruby" } ],
  "generated": [ "src/generated_core.rs", "src/routes.rs#iron:core" ],
  "concepts": {
    "model": "Post",
    "fields": [ { "id": "field.Post.id", "name": "id", "type": "integer" } ],
    "validation": { "id": "validation.Post.title.presence", "field": "title", "rule": "presence" },
    "resource": { "id": "route.posts", "segment": "posts", "path": "/posts" },
    "controller": "PostsController",
    "actions": ["index", "show", "create", "update", "destroy"],
    "condition": {
      "id": "condition.PostsController.destroy",
      "field": "published",
      "op": "==",
      "value": true,
      "reject": { "status": 409, "message": "Published posts cannot be deleted" }
    }
  },
  "last_sync": { "ok": true, "source": "core/app.up", "runtime_changed": false },
  "error": null
}
```

- `revision`, `sha256`, `views` and `concepts` are the last good tree. A refusal
  does not change them.
- `serving.generation` is the `iron dev` build generation of the process that
  is actually serving; `serving.revision` is the tree that process was built
  from, or adopted after a sync that left the runtime alone (`null` before the
  first successful build). `serving.in_sync` is `true` only when the last core
  attempt succeeded and `serving.revision == revision`.
- `last_sync` describes the last attempt: `ok`; `source` is the input file on
  success (`core/app.up` or the view path) and the refused file on a refusal
  (`core/app.up`, a view, `src/routes.rs`, or another file named in the
  refusal); `runtime_changed` is always `false` on a refusal.
- `error` is `null`, or
  `{ "kind": "core", "message": "Rust-only: ...", "file": "core/app.up", "line": 23 }`
  (`line` is `null` when the parser does not know it).
- Before any state is recorded, `revision`, `sha256`, `concepts`, `last_sync`,
  `error` and `serving.generation` are `null`, `views` is `[]`.
- An app without a `core/` folder returns the tool error `core_unavailable`.

`get_errors` keeps its `kind: "build"` and `kind: "runtime"` entries and adds a
`kind: "core"` entry with the refusal text (`message (file:line)`) while a core
refusal stands. The core entry stays after a later build clears the dev build
error, and it is not repeated when the build error text is already the same.

`list_routes` and `check_route` scan `src/routes.rs` statically, so the generated
`resources_only` line makes the core routes visible: `GET /posts`,
`POST /posts`, `GET /posts/:id`, `PATCH /posts/:id`, `PUT /posts/:id` and
`DELETE /posts/:id`.

## Tests

- `cargo test -p iron-up`: 32 tests: core round trips, refusals with line
  numbers, the Iron Rust emitter and routes block (`tests/iron.rs`, 8 tests,
  including the durable store code for `IRON_CORE_DATA`).
- `cargo test -p core-studio`: 7 tests. Every checked-in view
  (`blog.rb`, `blog.py`, `blog.rs`) equals `iron_up::print` for its language
  and parses back to an equal tree. The checked-in
  `src/generated_core.rs` equals `emit_iron` byte for byte and `src/routes.rs`
  contains the emitted block; the real HTTP app, called through
  `Application::call` with `IRON_CORE_DATA` unset, matches the core interpreter
  on every step of `behavior_script` (status and JSON body), and refuses bad
  bodies, blank titles, bad ids and missing records with the documented status
  and JSON. Four tests start a real `core-studio` binary on loopback with
  `IRON_CORE_DATA`: a restart keeps the records and `next_id`; corrupt, empty,
  wrongly typed or inconsistent store files and a directory path answer
  `500 {"error":"core store: ..."}` on every store action and leave the path
  untouched with no temp file; a failed save on create, update and destroy
  restores the in-memory records and `next_id`; and a store at the end of the
  id space (`next_id: i64::MAX`) answers 500 on `create` without changing
  memory, file or the state loaded after a restart.
- `cargo test -p iron-cli --bin iron core`: core sync unit tests: sync writes
  all files, view edit, `core/app.up` wins, refusal writes nothing and names the
  line, two views refused, removed view refused, unknown and non-UTF-8 files
  refused, comment-only edit changes the revision but not the runtime, rename
  rewrites controller/segment/routes/views, startup mismatch refusal and
  `--from` accept, startup repairs stale generated files, `--check` writes
  nothing, missing or duplicated markers, bad `--from` inputs, no `core/`
  folder, and the `CoreState` JSON shape.
- `cargo test -p iron-cli --bin iron mcp`: the MCP unit tests, including
  `get_core_state`, `core_unavailable`, and the `get_errors` merge.
- `cargo test -p iron-cli --test dev_core_process`: 3 tests. Two start a real
  `iron dev` in a temporary probe app with `core/`: startup repairs the
  missing generated file, a Ruby view edit syncs, regenerates and restarts on
  a new serving generation, a broken `core/app.up` is refused with file and
  line in `get_core_state` and `get_errors`, restoring the canonical bytes
  clears the error, and a failed build does not adopt the runtime on a
  comment-only edit. The third copies the real `examples/core-studio` app
  (sources and `core/`) into a temporary folder, lets `iron dev` build it in
  the workspace target folder, and drives the running app over HTTP: `GET
  /posts` is `[]`, `POST /posts` with `published: true` answers `201`, and
  `DELETE /posts/1` answers `409` with `Published posts cannot be deleted`.
  After a `core/views/blog.rb` edit changes the guard to `423` / `Published
  posts are locked`, `iron dev` syncs the view, rebuilds and restarts on a new
  serving generation; the rebuilt app answers `DELETE /posts/1` with `423` and
  the new message, keeps the record (`GET /posts/1` `200`), then serves update
  (`PATCH` `200`), delete after unpublish (`204`) and `404` for the deleted
  record.
- `cargo test -p iron-cli --test dev_mcp_process`: a real `iron dev` with the
  six-tool list, and `core_unavailable` for an app without `core/`.

## Limits

- Core v0 covers one model, one validation rule, one resource, one controller
  and the five actions (see `crates/up/REPORT.md` for the full list). Anything
  else is refused with `Rust-only: `. Model names that the generated Rust needs
  for its support code (`Store`, `Value`, `Response`, `Status`, `Context`,
  `Mutex`, `MutexGuard`, `OnceLock`) are refused in every form, like keywords.
- Views are exact printings of the one tree. A view is not an independent
  source of custom code.
- By default the store is in memory: a restart or reload starts with no
  records. With `IRON_CORE_DATA` set, the store is one JSON file owned by one
  process: no cross-process lock, whole-file saves, the folder must exist and
  be writable, and a load error answers 500 until the file is fixed and the
  process restarts (see [Durable JSON store](#durable-json-store)).
- `iron dev` does not accept a removed view as a change; restore the file or
  edit `core/app.up`. `iron core sync` in a folder with no views succeeds and
  keeps `core/app.up` as the only input.
- Phase 2 cards for the next set of limits are in
  [`CORE_STUDIO_2.md`](CORE_STUDIO_2.md). CS-01 (three checked-in views,
  example test and smoke loop) and CS-02 (durable JSON store selected by
  `IRON_CORE_DATA`) shipped on 2026-12-21; the remaining cards are planned.
