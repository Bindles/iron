# Core Studio example

The proof app for [Iron Core Studio](../../CORE_STUDIO.md). It is a small blog
in Iron core v0: a `Post` model (`id: integer`, `title: string`,
`published: boolean`), a presence rule on `title`, the `/posts` resource, a
`PostsController` with `index`, `show`, `create`, `update` and `destroy`, and
one destroy guard: a published post cannot be deleted (`409`).

`core/app.up` is the canonical app. Three views of the same tree are checked
in:

| Path | Role |
|---|---|
| `core/app.up` | Canonical UP. The tree in this file is the source of truth. |
| `core/views/blog.rb` | Ruby view. |
| `core/views/blog.py` | Python view. |
| `core/views/blog.rs` | Rust view (a view of the tree, not compiled). |
| `src/generated_core.rs` | Generated Iron Rust: model struct, store (in memory by default, or a JSON file selected by `IRON_CORE_DATA`), `CORE_REVISION`, JSON helpers, validation and `PostsController`. Do not edit by hand. |
| `src/routes.rs` | Holds the generated block between `// iron:core begin` and `// iron:core end`. Keep both marker lines. |
| `src/lib.rs`, `src/main.rs` | The starter app: `Config::from_env("core-studio").without_csrf()`, `app.mount_health()` and `routes::draw`. |
| `tests/core_studio.rs` | Proves the checked-in views and generated file match the tree, the HTTP app behaves like the core interpreter (status, body and revision header), and the durable store survives restarts, refuses corrupt files, recovers when a bad file is fixed, serialises two processes through its lock file, paginates with `limit`/`offset` and refuses bad queries. |
| `smoke.sh` | Sync checks, view acceptance for each view, `--dry-run`, the crate tests, a live HTTP CRUD run, `iron core verify` against a second fresh instance and the revision header check. |

## Run it

From the repository root:

```sh
cargo build -p iron-cli
cd examples/core-studio

../../target/debug/iron core sync --check      # write nothing; fail when a file is out of date
../../target/debug/iron core sync --dry-run    # list the files a sync would change
../../target/debug/iron core sync             # regenerate views, src/generated_core.rs and the routes block
../../target/debug/iron core sync --from core/views/blog.py   # accept one view as the input
../../target/debug/iron core openapi          # print the OpenAPI 3.1 document
../../target/debug/iron core script           # print the behavior script as JSON steps
../../target/debug/iron dev                   # serve on 127.0.0.1:3000, MCP on 127.0.0.1:3001
../../target/debug/iron core verify --base http://127.0.0.1:3000   # replay the script (fresh store)
sh smoke.sh                                   # sync checks, crate tests, live HTTP run and verify

mkdir -p data
IRON_CORE_DATA=./data/core.json ../../target/debug/iron dev   # keep records in a JSON file
```

On Windows the binary is `target/debug/iron.exe`. `PORT` and `IRON_MCP_PORT`
change the ports. A new core app is `iron new NAME --core [DIR]`.

## Durable store (`IRON_CORE_DATA`)

The generated store is in memory by default. Set `IRON_CORE_DATA` to a JSON
file path to keep records and `next_id` across restarts (a multi-resource app
takes a folder path with one `<segment>.json` file per resource). The folder
must exist.

The store reloads the file from disk on every use when a path is set, so a read
sees another process's committed save (and a missing file reloads as empty),
and saves after create, update and destroy. Every write takes an exclusive
lock on `.<name>.lock` beside the store and reloads the file fresh under that
lock, so two processes sharing one file never reuse an id or overwrite
committed records; the lock wait is bounded at 2 s and a held lock answers
`500 {"error":"core store: <file>: the store lock is still held after 2000 ms; try again"}`.
A save writes a temporary file in the same folder and renames it over the
target; a failed save restores the in-memory state and answers
`500 {"error":"core store: <detail>"}`. A missing file starts empty. A
file that cannot be read or parsed answers `500 {"error":"core store: <detail>"}`
on every store action and is left unchanged; once the file is fixed, the
running process loads it on its next request. When `next_id` is already
`i64::MAX`, `create` answers
`500 {"error":"core store: record id space is exhausted"}` without changing
memory or disk. File shape and all load rules are in
[`CORE_STUDIO.md`](../../CORE_STUDIO.md#durable-json-store).

## Requests

- `GET /posts?limit=<n>&offset=<n>` lists records ordered by `id`; `limit` is
  1..=100 (default 100), `offset` is 0 or more (default 0). A bad, repeated or
  unknown parameter answers `400 {"error":"invalid query: <detail>"}`.
- Every JSON answer, and the `204` of `DELETE`, carries
  `x-iron-core-revision: <revision>`.
- `iron smoke` sets a temporary `IRON_CORE_DATA` store, checks `GET /posts`
  (`200`, JSON array, revision header) beside `/health`, `/ready` and one route,
  then runs the full `iron core verify` script against the running app (5
  checks pass). `iron deploy:init` detects `core/app.up` and sets
  `IRON_CORE_DATA=/app/db/core.json` in `deploy.json` and the Dockerfile.
- Undo a bad core edit with `iron core restore <revision>` (kept revisions are
  in `get_core_state.history`; the running dev loop rebuilds the restored
  tree).

## Files you can edit

- `core/app.up`: the canonical input. Its tree wins over a view edit in the
  same `iron dev` scan (the losing views are named in
  `last_sync.superseded_views`), and its revision is the first 12 hex digits of
  the SHA-256 of the canonical UP bytes.
- Exactly one view under `core/views/`: a `blog.rb`, `blog.py` or `blog.rs`
  edit becomes the input when `core/app.up` is unchanged in that scan.
- `src/generated_core.rs` and the block in `src/routes.rs` are outputs; a
  hand edit is overwritten by the next sync.

Two changed views in one scan, a removed view, an unknown file under `core/`,
non-UTF-8 text or any source outside Iron core v0 is refused. The refusal
starts with `Rust-only: `, names the file and, when the parser knows it, the
line, and leaves the last good tree and the serving app in place. The generated
`resources_only` line makes `iron routes`, `list_routes` and `check_route` show
the six routes.

## Run loop with `iron dev`

1. Start `../../target/debug/iron dev` here. The startup sync repairs stale
   generated files and refuses a view that differs from `core/app.up`.
2. Edit `core/app.up` or one view. Any canonical edit changes the revision,
   which is embedded in `src/generated_core.rs` as `CORE_REVISION`, so the
   normal rebuild and restart runs and the new generation serves it. `iron dev`
   prints a note when a `core/app.up` edit supersedes a view edit.
3. Ask the MCP bridge (`get_core_state`, `get_errors`, `list_routes`,
   `check_route`, `get_core_openapi`, `preview_core_edit`) for the revision,
   serving generation, `in_sync`, concepts, the OpenAPI document or a no-write
   preview of a candidate edit.

`cargo test -p iron-cli --test dev_core_process` builds a temporary copy of
this app with `iron dev`, checks over HTTP that a `core/views/blog.rb` edit to
the destroy guard (`409` to `423`) is served by the rebuilt app, then runs
`iron core restore <first revision>` and checks that `iron dev` rebuilds and
serves the `409` guard again.

## Limits

Core v0 covers one to three models/resources/controllers, zero to two
validation rules per model (one `presence` and one `length` on string fields),
the five actions, one optional update guard and one destroy guard per unit. By
default the stores are in memory, so a reload starts empty; set
`IRON_CORE_DATA` for durable JSON files (folder must exist; every use reloads
the file; writes serialised by a lock file with a 2 s wait). CSRF is off for
the example. [`CORE_STUDIO_2.md`](../../CORE_STUDIO_2.md) lists the Phase 2
cards (CS-01 to CS-08 all shipped); [`DEV_MCP.md`](../../DEV_MCP.md)
documents the eight-tool bridge.
