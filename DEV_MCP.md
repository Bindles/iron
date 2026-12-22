# Read-only MCP bridge in `iron dev`

Every `iron dev` run starts a small Model Context Protocol (MCP) server on a
second **loopback-only** listener (`127.0.0.1`). It gives a coding agent
read-only access to the live development state: reload status, build and
runtime errors, the Iron core state, the latest request trace, the static route
table, a static route check, the core OpenAPI document and a no-write preview
of a core edit. It has no write tool and no shell tool.

The bridge is independent of the application's `HOST` setting. If the app is
bound to `0.0.0.0`, the MCP bridge still listens on `127.0.0.1` only.

## Startup, port and discovery

`iron dev` starts the bridge beside the watcher and prints one line when it is
ready:

```text
MCP (read-only): http://127.0.0.1:3001/mcp
```

Port selection:

- `IRON_MCP_PORT` (in the shell environment, not `.env`) is used when it is a
  valid port number.
- Otherwise the preferred port is the application's configured `PORT`
  (environment or `.env`, default `3000`) plus one, for example `3001` beside
  `3000`. Port `0` or overflow uses an ephemeral loopback port.
- If the preferred port is busy, the bridge falls back to an unused loopback
  port and updates its startup line. The app's port and `HOST` are unchanged.

The bridge stops when `iron dev` exits.

## HTTP transport

| Request | Behavior |
|---|---|
| `POST /mcp` | JSON-RPC 2.0 endpoint. |
| `POST /_iron/mcp` | Alias for the same endpoint. |
| `GET /health` | `{ok, service, readOnly, tools, protocolVersions, endpoint}`. |
| `GET` or `DELETE /mcp` | `405` with `Allow: POST`; there is no SSE stream. |

The transport is stateless JSON-RPC 2.0 over HTTP `POST` with
`Content-Type: application/json` and JSON responses only. Requests accept a
JSON-RPC batch. Notifications such as `notifications/initialized` get
`202 Accepted` with an empty body. Request bodies are limited to 256 KiB
(`413 request_too_large`).

Host headers are guarded against DNS rebinding: the `Host` header must be
present exactly once and name `127.0.0.1`, `localhost` or `[::1]` (an optional
port is allowed). A missing, duplicate or non-loopback `Host` gets `403
forbidden_host` on `/mcp`, `/_iron/mcp` and `/health`.

Supported JSON-RPC methods:

- `initialize`: returns `protocolVersion`, `capabilities.tools.listChanged =
  false`, `serverInfo {name: "iron-dev-mcp", version}` and `instructions`.
  Supported protocol revisions are `2025-06-18`, `2025-03-26` and `2024-11-05`;
  an unknown requested revision falls back to `2025-06-18`.
- `ping`: returns `{}`.
- `tools/list`: returns `{ "tools": [Tool, ...] }`.
- `tools/call`: takes `{ "name": "...", "arguments": { ... } }` and returns
  `{ "content": [{"type":"text","text":"<JSON>"}], "structuredContent":
  <JSON>, "isError": bool }`.

Every tool definition carries `annotations` with `readOnlyHint: true`,
`destructiveHint: false`, `idempotentHint: true` and `openWorldHint: false`.
Missing, unknown or wrongly typed arguments and unknown tools return JSON-RPC
error `-32602`; malformed JSON returns `-32700`; an unknown method returns
`-32601`. Domain failures return a normal tool result with `isError: true` and
`structuredContent` `{ "error": "<code>", "message": "<text>" }`.

## Tools

### `get_reload_status`

Arguments: none (`{}`).

Returns the same object as `GET /__hotreload/status`:

```json
{
  "generation": 3,
  "building": false,
  "error": null,
  "runtime_error": null,
  "last_build_ms": 182,
  "mode": "reload",
  "change": "markup",
  "paths": ["/", "/posts/:id"],
  "last_reload": { "reason": "asset", "generation": 2 }
}
```

`mode` is `"reload"` or `"styles"`. `change` is `"build"`, `"asset"`,
`"markup"`, `"markup-style"` or `"style"`. `paths` lists the URL route
patterns (with `:param` and `*wildcard` segments) whose view changed; an empty
list means every page may have changed. `last_reload` records the last full
browser reload reported through `POST /__hotreload/report`, or `null` before
the first one. A status handle is tracked even when
`iron dev` runs without `--refresh`; build starts, successes, failures,
template/style refreshes and runtime panics update it in both modes. With
`--refresh`, the browser refresh proxy and the bridge share the same handle.

### `get_errors`

Arguments: none (`{}`).

```json
{
  "generation": 3,
  "building": false,
  "errors": [
    { "kind": "build", "message": "error[E0425]: ..." },
    { "kind": "runtime", "message": "Panic in thread 'main' at ..." }
  ]
}
```

`errors` is `[]` when the serving generation is healthy. `kind: "build"` is
the current build error, when present. `kind: "runtime"` is a panic read from
the child's stderr or an upstream 5xx reported by the `--refresh` proxy. A
successful build clears both. `kind: "core"` is a refused Iron core edit from
`iron dev` (see `CORE_STUDIO.md`): the message is the `Rust-only: ...` refusal
with ` (file:line)` appended. A core refusal stays listed after a later build
clears the build error, and it is listed once when the build error text is
already the same. Any of the three kinds can be present at once.

### `get_core_state`

Arguments: none (`{}`).

Returns the Iron core state kept by `iron dev`:

```json
{
  "revision": "13a449ecf83c",
  "serving": { "generation": 3, "revision": "13a449ecf83c", "in_sync": true },
  "canonical": { "path": "core/app.up", "sha256": "<64 hex>" },
  "views": [ { "path": "core/views/blog.rb", "language": "ruby" } ],
  "generated": [ "src/generated_core.rs", "src/routes.rs#iron:core" ],
  "ownership": "generated",
  "graduated": null,
  "history": [ { "revision": "13a449ecf83c", "sha256": "<64 hex>", "current": true } ],
  "concepts": {
    "models": [ { "model": "Post", "fields": [], "validation": [], "filters": [], "sorts": [], "has_many": [], "belongs_to": null } ],
    "resources": [ { "id": "route.posts", "segment": "posts", "path": "/posts", "controller": "PostsController", "model": "Post", "actions": [] } ],
    "controllers": [ { "controller": "PostsController", "model": "Post", "actions": [], "conditions": [], "respond_html": false } ]
  },
  "last_sync": { "ok": true, "source": "core/views/blog.rb", "runtime_changed": true, "superseded_views": [] },
  "error": null
}
```

`revision` is the last good canonical tree (first 12 hex digits of its
SHA-256); `serving.revision` is the tree in the process that is serving (a
process built from it, or adopted after a sync that left the runtime alone and
had no rebuild pending); `serving.in_sync` is true only when the last core
attempt succeeded and `serving.revision == revision`. A refused edit adds
`error: { "kind": "core", "message": "Rust-only: ...", "file": "...", "line": <number or null>, "hint": <string or null> }`
and keeps the last good revision, concepts and serving state. `concepts` covers
every unit (one to three models, resources and controllers) and `last_sync`
carries `superseded_views`, the changed views that lost to a `core/app.up` edit
in the same scan. `history` lists the kept revisions newest first (`revision`,
full `sha256`, and `current: true` on the last good revision), at most 5,
loaded from `.iron/core-history/` at startup and accepted by
`iron core restore <revision>`; after `iron core graduate` the list is empty
because restore refuses. Each model concept also carries `filters`,
`sorts`, `has_many` and `belongs_to` (`model`, `field`, `on_delete`); each
controller carries `respond_html` and HTML controllers add `new` and `edit`
actions; each validation rule carries its kind fields and optional `message`.
`ownership` is `generated` before graduation and `hand-written` after
`iron core graduate`; `graduated` is then the manifest object (`owner`,
`revision`, `sha256`, `resources`, `controller_file`, `routes_file`,
`manifest`). After graduation `iron dev` does not rewrite the generated files,
sync/restore refuse, and `preview_core_edit` returns the graduated refusal. The
full field list and the concept ids are in `CORE_STUDIO.md` and
`CORE_STUDIO_3.md`.

Tool error: `core_unavailable` when the app has no `core/` folder.

### `get_request_trace`

Arguments: optional `{ "request_id": "<id>" }`. Without it, the latest trace is
returned.

The bridge makes a loopback request to the current child's
`GET /_iron/trace` (or `GET /_iron/trace?request_id=<id>`), validates the
response with the schema-1 trace decoder, and returns the trace document from
`TRACE.md`:

```json
{
  "schema": 1,
  "request_id": "01J8Z3K4Q7",
  "method": "GET",
  "path": "/posts/10",
  "route": "/posts/:id",
  "started_at": "2026-12-14T10:00:00.000Z",
  "status": 200,
  "total_ms": 12.4,
  "events": [
    { "id": 1, "parent": null, "phase": "route", "name": "match", "start_ms": 0.0, "duration_ms": 0.3, "data": {} }
  ]
}
```

The child port is the private loopback port when `--refresh` is active (or
the thin host is serving), and the configured application port in plain `iron
dev`. Before the first child is ready, and after the child exits, no port is
known and the tool returns `trace_unavailable`.

Tool error codes: `trace_not_found` (the app is up but no trace matches),
`trace_unavailable` (no known child port, connection failure, or non-200/404
response), `trace_malformed` (invalid JSON or schema-1 trace). A `404` from the
trace endpoint becomes `trace_not_found`.

### `list_routes`

Arguments: none (`{}`).

Scans `src/routes.rs` with the same static route reader as `iron routes` and
`iron describe`:

```json
{
  "source": "src/routes.rs",
  "scan": "static",
  "count": 1,
  "routes": [
    { "controller": "PostsController", "helper": "posts", "method": "GET", "path": "/posts" }
  ]
}
```

Route calls must use the static typed form with a controller generic (for
example `app.resources::<PostsController>("posts")` or
`app.get_named::<PostsController>("/health", "health", "health")`), matching
`iron routes` and `iron describe`. Dynamically built routes and route calls
without a controller generic are not visible to this scan.

Tool error: `routes_unavailable` when the app root cannot be described.

### `check_route`

Arguments: `{ "method": "GET", "path": "/posts/42" }` (both required).

Checks the method and path against the static route table. `method` is
trimmed and upper-cased. `path` must start with `/`; a query string or fragment
is ignored and trailing slashes are removed. `:param` matches one non-empty
path segment; `*` or `*name` matches the remaining non-empty segments. The
first matching route in source order wins:

```json
{
  "matched": true,
  "method": "GET",
  "path": "/posts/42",
  "route": {
    "controller": "PostsController",
    "helper": "post",
    "method": "GET",
    "path": "/posts/:id"
  },
  "params": { "id": "42" },
  "reason": null
}
```

With no match, `matched` is `false`, `route` is `null`, `params` is `{}` and
`reason` is `"no route matches <METHOD> <path> in src/routes.rs"`. This is a
static source scan, not a compiled-router probe; a real request to the app is
still the proof that the route serves. Tool error: `routes_unavailable`.

### `get_core_openapi`

Arguments: none (`{}`).

Returns the OpenAPI 3.1 document for the last good `core/app.up` tree, byte for
byte what `iron core openapi` prints: one path item per resource
(`/<segment>` with GET and POST, `/<segment>/{id}` with GET, PATCH, PUT and
DELETE), `limit` and `offset` query parameters on the list route, a schema per
model with `x-iron-presence`, `minLength`, `maxLength` and `x-iron-id-assigned`,
an `Error` schema, guard notes and rejection responses. It writes nothing.

Tool error: `core_unavailable` when the app has no `core/` folder or no good
core tree has been recorded yet.

### `preview_core_edit`

Arguments: `{ "language": "up" | "ruby" | "python" | "rust", "source": "..." }`
(both required; `rb`, `py` and `rs` are accepted aliases). The bridge parses and
validates the candidate source in memory against the app under the dev root. It
writes no file and never touches the store, the generated files or the recorded
core state.

A good candidate returns:

```json
{
  "ok": true,
  "revision": "13a449ecf83c",
  "sha256": "<64 hex>",
  "runtime_changed": true,
  "files_changed": [ "core/app.up", "core/views/blog.rb", "src/generated_core.rs" ],
  "concepts": { "models": [], "resources": [], "controllers": [] }
}
```

`files_changed` lists the files a sync would change, in sync write order
(`core/app.up`, views, `src/generated_core.rs`, `src/routes.rs`), and
`runtime_changed` is true when the generated Rust or the routes block would
change. `concepts` has the `get_core_state` shape.

A refused candidate is a normal tool result (not a tool error):

```json
{
  "ok": false,
  "error": {
    "message": "Rust-only: ...",
    "file": "candidate.rb",
    "line": 3,
    "hint": null
  }
}
```

`file` is `candidate.up`, `candidate.rb`, `candidate.py` or `candidate.rs`; a
parse error carries the line and `hint: null`, and a layout refusal carries a
hint. Wrongly typed or missing arguments and an unknown language are JSON-RPC
error `-32602`.

Tool error: `core_unavailable` when the app has no `core/` folder.

## Client example

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"check_route","arguments":{"method":"GET","path":"/posts/42"}}}
```

Send it to `POST http://127.0.0.1:3001/mcp` with
`Content-Type: application/json`. The result is in
`result.structuredContent` and as JSON text in `result.content[0].text`.

## Conformance coverage

The shared HTTP case `conformance/cases/http/route_check.json` is the single
route-check contract. It calls
`GET /__conformance/route-check?method=<METHOD>&path=<PATH>` on iron and Go and
asserts `matched`, normalized `method` and `path`, matched pattern `route`,
`params` and `reason` for: a `:id` parameter match, query/fragment stripping
with trailing-slash and method-case normalization, wildcard capture,
method-wildcard `*` routes, a missing route, a wrong method, an empty wildcard
and the missing-query 400 error. The fixture endpoint returns a pattern string
in `route`; the dev tool returns its route object, and both use the same
first-match, `:param`, wildcard and normalization rules.

The Rust implementation is one source:
`crates/iron-conformance/src/route_check.rs` owns the route table (checked
against `route_check.routes` in fixture spec v11) and the normalization and
matching functions. The Rust conformance fixture and the dev MCP bridge both
call it, and the bridge test
`check_routes_matches_the_shared_route_check_contract_case` runs the same case
file's seven successful expectations against `check_routes`. The Go fixture
keeps a Go matcher and passes the same HTTP case. The conformance fixture does
not expose the dev MCP bridge itself.

Two test layers cover the bridge:

- `cargo test -p iron-cli --bin iron mcp` runs 14 tests: tool discovery, all
  eight tools, loopback binding, the Host guard, the route contract, the core
  state and error merge, the OpenAPI and preview tools, the dev lifecycle
  helper, and a doc guard that `DEV_MCP.md` has one `###` tool heading per
  name in `tools/list` order.
- `cargo test -p iron-cli --test dev_mcp_process` runs 1 test that starts a
  real `iron dev` process in a temporary std-only probe app and reads the
  printed loopback MCP URL. The probe app serves a schema-1 trace on its
  loopback `/_iron/trace` endpoint, so the test calls `initialize`, `tools/list`,
  `get_reload_status`, `get_errors`, `list_routes`, `check_route`, the success
  path of `get_request_trace` and `get_core_state`, `get_core_openapi` and
  `preview_core_edit` (`core_unavailable`, because the probe has no `core/`) over
  the real process, then stops the process tree
  and the recorded child PID. `cargo test -p iron-cli --test dev_core_process`
  does the same for an app with `core/`, and also builds the real
  `examples/core-studio` app to check changed HTTP behavior after a core view
  edit: see `CORE_STUDIO.md`. Both hosts pass the shared suite at 100/100
  (99 core) with the same `cases_hash`
  `6d07ad78f78f5d4839f611cd9ec49e55a81f0ea6247becaea95486328f911deb`.
