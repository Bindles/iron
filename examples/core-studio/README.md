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
| `src/generated_core.rs` | Generated Iron Rust: model struct, store (in memory by default, or a JSON file selected by `IRON_CORE_DATA`), JSON helpers, validation and `PostsController`. Do not edit by hand. |
| `src/routes.rs` | Holds the generated block between `// iron:core begin` and `// iron:core end`. Keep both marker lines. |
| `src/lib.rs`, `src/main.rs` | The starter app: `Config::from_env("core-studio").without_csrf()` and `routes::draw`. |
| `tests/core_studio.rs` | Proves the checked-in views and generated file match the tree, the HTTP app behaves like the core interpreter, and the durable store survives restarts, refuses corrupt files and rolls back failed saves. |
| `smoke.sh` | Sync check, view acceptance for each view, the crate tests and a live HTTP CRUD run. |

## Run it

From the repository root:

```sh
cargo build -p iron-cli
cd examples/core-studio

../../target/debug/iron core sync --check      # write nothing; fail when a file is out of date
../../target/debug/iron core sync             # regenerate views, src/generated_core.rs and the routes block
../../target/debug/iron core sync --from core/views/blog.py   # accept one view as the input
../../target/debug/iron dev                   # serve on 127.0.0.1:3000, MCP on 127.0.0.1:3001
sh smoke.sh                                   # sync checks, crate tests and a live HTTP run

mkdir -p data
IRON_CORE_DATA=./data/core.json ../../target/debug/iron dev   # keep records in a JSON file
```

On Windows the binary is `target/debug/iron.exe`. `PORT` and `IRON_MCP_PORT`
change the ports.

## Durable store (`IRON_CORE_DATA`)

The generated store is in memory by default. Set `IRON_CORE_DATA` to a JSON
file path to keep records and `next_id` across restarts. The folder must
exist.

The store loads the file at first use and saves after create, update and
destroy. A save writes a temporary file in the same folder and renames it over
the target; a failed save restores the in-memory state and answers
`500 {"error":"core store: <detail>"}`. A missing file starts empty. A file
that cannot be read or parsed answers `500 {"error":"core store: <detail>"}`
on every store action and is left unchanged; fix it and restart. One process
owns the file; there is no cross-process lock. When `next_id` is already
`i64::MAX`, `create` answers
`500 {"error":"core store: record id space is exhausted"}` without changing
memory or disk. File shape and all load rules are in
[`CORE_STUDIO.md`](../../CORE_STUDIO.md#durable-json-store).

## Files you can edit

- `core/app.up`: the canonical input. Its tree wins over a view edit in the
  same `iron dev` scan, and its revision is the first 12 hex digits of the
  SHA-256 of the canonical UP bytes.
- Exactly one view under `core/views/`: a `blog.rb`, `blog.py` or `blog.rs`
  edit becomes the input when `core/app.up` is unchanged in that scan.
- `src/generated_core.rs` and the block in `src/routes.rs` are outputs; a
  hand edit is overwritten by the next sync.

Two changed views in one scan, a removed view, an unknown file under `core/`,
non-UTF-8 text or any source outside Iron core v0 is refused. The refusal
starts with `Rust-only: `, names the file and, when the parser knows it, the
line, and leaves the last good
tree and the serving app in place. The generated `resources_only` line makes
`iron routes`, `list_routes` and `check_route` show the six routes.

## Run loop with `iron dev`

1. Start `../../target/debug/iron dev` here. The startup sync repairs stale
   generated files and refuses a view that differs from `core/app.up`.
2. Edit `core/app.up` or one view. A change to the generated Rust or routes
   block triggers the normal rebuild and restart; a comment-only edit changes
   the revision without a restart.
3. Ask the MCP bridge (`get_core_state`, `get_errors`, `list_routes`,
   `check_route`) for the revision, serving generation, `in_sync`, concepts
   and any standing refusal.

`cargo test -p iron-cli --test dev_core_process` builds a temporary copy of
this app with `iron dev` and checks over HTTP that a `core/views/blog.rb` edit
to the destroy guard (`409` to `423`) is served by the rebuilt app.

## Limits

Core v0 is one model, one presence rule, one resource, one controller, five
actions and one destroy guard. By default the store is in memory, so a reload
starts empty; set `IRON_CORE_DATA` for a durable JSON file (one process, folder
must exist). CSRF is off for the example. [`CORE_STUDIO_2.md`](../../CORE_STUDIO_2.md)
lists the Phase 2 cards (CS-01 and CS-02 shipped, CS-03 to CS-07 planned);
[`DEV_MCP.md`](../../DEV_MCP.md) documents the bridge.
