# TRACE.md

**Tiny Iron · one trace, two views**

Status: v2.0, 2026-12-31. Contract only. The crate is V-01; the emitter is
V-02; the endpoint is V-03; the viewer is V-04; the CLI is V-05. Schema 2 adds
the optional serving `generation` field and the `x-iron-generation` metadata
header.

The trace is how a person and an agent see what a request did. It is one
versioned JSON document per request. The picture and the text view are
renderers of that document. Neither is a second source of truth.

---

## 0. The rules

1. **One format.** Every producer writes the same JSON. A viewer never needs a
   host-specific field.
2. **Versioned.** `schema` is an integer. A reader refuses a schema it does
   not know. A writer never adds a field without a version bump.
3. **Offsets, not clocks.** Event times are milliseconds from the trace start.
   A trace does not need synchronized clocks across processes.
4. **Bounded.** The dev endpoint keeps a ring buffer. Data fields are small and
   bounded. No request bodies, no headers with secrets, no SQL bind values.
5. **Cheap when off.** Production does not collect traces by default. A trace
   is a development and diagnostic feature, not an always-on profiler.
6. **Stable names.** Phase names and field names are part of the contract. A
   rename is a schema bump.
7. **A trace is a forest.** Route matching, dispatch and response are siblings
   in time, so a trace may have more than one root. A parent contains its
   children; a root is contained by the trace.

## 1. The document

```json
{
  "schema": 2,
  "request_id": "01J8Z3K4Q7",
  "generation": 7,
  "method": "GET",
  "path": "/posts/10",
  "route": "/posts/:id",
  "status": 200,
  "started_at": "2026-12-14T10:00:00.000Z",
  "total_ms": 12.4,
  "events": [
    {
      "id": 1,
      "parent": null,
      "phase": "route",
      "name": "match",
      "start_ms": 0.0,
      "duration_ms": 0.3,
      "data": { "route": "/posts/:id" }
    },
    {
      "id": 2,
      "parent": null,
      "phase": "controller",
      "name": "PostsController#show",
      "start_ms": 0.6,
      "duration_ms": 10.1,
      "data": {}
    },
    {
      "id": 3,
      "parent": 2,
      "phase": "query",
      "name": "select posts",
      "start_ms": 4.2,
      "duration_ms": 1.8,
      "data": { "rows": 1 }
    },
    {
      "id": 4,
      "parent": 2,
      "phase": "render",
      "name": "views/posts/show.html.erb",
      "start_ms": 6.5,
      "duration_ms": 3.4,
      "data": {}
    }
  ]
}
```

### 1.1 Trace fields

| Field | Type | Required | Meaning |
|---|---|---|---|
| `schema` | integer | yes | Format version. Schema `2` is current. |
| `request_id` | string | yes | The request id from the request layer. |
| `generation` | integer or null | no | Serving generation identity from the hot-reload host (`x-iron-generation`). Positive when present. |
| `method` | string | yes | HTTP method, uppercase. |
| `path` | string | yes | Request path, no query string. |
| `route` | string or null | no | Matched route pattern, `null` when no route matched. |
| `status` | integer | yes | Response status. `0` when the request did not produce one. |
| `started_at` | string | yes | RFC 3339 UTC, millisecond precision, `Z`. |
| `total_ms` | number | yes | Wall time from entry to response, milliseconds. |
| `events` | array | yes | Events, ordered by `start_ms`, then `id`. |

### 1.2 Event fields

| Field | Type | Required | Meaning |
|---|---|---|---|
| `id` | integer | yes | Unique within the trace. Stable for one trace. |
| `parent` | integer or null | no | The event that contains this one. `null` for a root. |
| `phase` | string | yes | One of the phase names below. |
| `name` | string | yes | A short, stable label. Not a user message. |
| `start_ms` | number | yes | Offset from the trace start. |
| `duration_ms` | number | yes | Duration. `0` for an instant event. |
| `data` | object | no | Small, phase-specific values. Default `{}`. |

### 1.3 Phases

| Phase | Produced by | Typical `name` | Allowed `data` keys |
|---|---|---|---|
| `route` | Router | `match` | `route` |
| `middleware` | Middleware | the layer name | `layer`, optional `result` |
| `controller` | Dispatch | `PostsController#show` | none |
| `query` | ORM | `select posts`, `insert comments` | `rows`, `cached` |
| `render` | View | template path | `format` |
| `response` | Server | `send` | `bytes` |
| `job` | Jobs | job type | `queue`, `attempt` |
| `mail` | Mail | mailer name | `transport` |
| `cache` | Cache | `get`, `set` | `hit`, `store` |

A new phase is a schema bump. Do not put a host-specific phase in a shared
trace.

### 1.4 What never goes in `data`

- Request or response bodies.
- Cookies, authorization headers, API tokens, passwords.
- SQL bind values or full SQL with literals.
- File contents.
- User identifiers beyond what the app already logs.

The trace is diagnostic metadata, not a copy of the request.

## 2. Validation

A reader accepts a trace when:

1. `schema` equals a version it knows.
2. Every event `id` is unique.
3. Every `parent` names an earlier event, or is `null`.
4. Events are ordered by `start_ms`, then `id`.
5. Every `phase` is known.
6. No `start_ms` or `duration_ms` is negative or `NaN`.
7. An event's `start_ms + duration_ms` does not exceed `total_ms` by more than
   the allowed clock slack (1 ms). A nested event stays inside its parent's
   range within the same slack.

Schema 2 also defines the response metadata header `x-iron-generation`: the
host sends the serving generation on worker requests, and the iron trace
middleware copies it to the response, including error and failure responses.
The trace `generation` field carries the same value. The query-string, request
body and headers are never copied into the trace.

A trace that fails validation is a bug in the producer, not a viewer problem.
The viewer may draw a partial trace, but it must show a warning.

## 3. Producers

### 3.1 V-02: the iron request trace

One middleware creates the trace, assigns the request id, and records:

- `route`: the matched pattern.
- `middleware`: one event per layer that opts in.
- `controller`: the dispatch, once.
- `query`: one event per query, with its source line when available.
- `render`: one event per render, with the template path.
- `response`: one event with the body size and status.

The trace is attached to the request context and to the server's ring buffer.
A request that fails still gets a trace, with the error phase recorded as a
`controller` event named `error` and the status set.

### 3.2 Jobs, mail and cache

A job gets a trace with `method = "JOB"` and `path = <job type>`. Mail and
cache events nest under the request or job that caused them. This is how one
trace explains a background write.

### 3.3 Sampling

Development: every request. Production: off by default. If an app turns it on,
the config names a sample rate and a buffer size. The default rate is `0`.

## 4. The dev endpoint (V-03)

```
GET /_iron/trace
GET /_iron/trace?request_id=<id>
DELETE /_iron/trace
```

- Mounted only when `Config::dev()` is true.
- Returns `404` outside development, even if the route is registered.
- No query: the most recent trace, as JSON.
- With `request_id`: that trace, or `404`.
- `DELETE`: clears the buffer.
- Ring buffer: 50 traces by default, configurable.
- No auth bypass: the endpoint is local-only and dev-only. It must not be
  reachable on a public interface.

The endpoint is for the viewer and the CLI. It is not a production metrics
API.

## 5. The text view (V-05)

`iron trace` prints the most recent trace. `iron trace --json` prints the
document. `iron trace --request-id <id>` selects one.

```text
GET /posts/10  200  12.4 ms  01J8Z3K4Q7
route       match                     0.0   0.3 ms
controller  PostsController#show      0.6  10.1 ms
  query     select posts              4.2   1.8 ms  rows=1
  render    views/posts/show.html.erb 6.5   3.4 ms
response    send                     11.9   0.5 ms  bytes=4821
```

Rules:

- Indentation is the parent chain: two spaces per level.
- The first line is method, path, status, total, request id.
- One line per event: phase, name, start, duration, then `key=value` data.
- Numbers are fixed to one decimal place for milliseconds.
- No color when stdout is not a terminal. Color is never the only signal.
- The command exits `0` when a trace is printed, `1` when none exists, `2` on a
  malformed trace.

The text view is what an agent reads. It must be stable and diffable.

## 6. The viewer (V-04)

One static HTML file, no build step, no network. It reads a trace document from
a file or the dev endpoint and draws a timeline.

- Horizontal axis: `0..total_ms`.
- One row per event, nested by `parent`.
- Phase colors, with a text label; color is not the only signal.
- Hover shows `name`, `start_ms`, `duration_ms` and `data`.
- A summary line: method, path, status, total, query count, render count.
- A warning banner when validation fails.
- Works from `file://` with a pasted JSON document when the endpoint is not
  available.
- No framework, no bundler, no external font or script.

The viewer is for the human. The JSON and the text view are for the agent and
CI. All three read the same document.

## 7. Go parity

The Go host emits the same phases and field names. The case files in
[`CONFORMANCE.md`](CONFORMANCE.md) assert:

- Event names and order for one fixture route.
- The query count for one route.
- The total is present and positive.
- A failed request still has a trace and a status.

A Go trace that uses different names is a different format. The schema bump
rule applies.

## 8. Non-goals for 1.0

- OpenTelemetry export. The format is ours; an exporter is a later adapter.
- Persistent trace storage. The ring buffer is memory.
- A production trace UI. Dev only.
- Full SQL text with literals. Source line and statement kind are enough.
- Per-event wall-clock timestamps. Offsets are enough.

## 9. Acceptance

| Card | Test |
|---|---|
| V-01 | Round-trip a document; reject an unknown schema and an unknown phase; validate ids, parents and order |
| V-02 | One blog request produces route, controller, query, render and response events |
| V-03 | Dev endpoint returns the last trace; `404` outside dev; `DELETE` clears |
| V-04 | The viewer draws a fixture trace from `file://` and shows a validation warning |
| V-05 | Text output matches the fixture, `--json` round-trips, exit codes are `0/1/2` |

A trace feature is done when the same document passes all five.

Evidence (2026-12-15): `cargo test -p iron-framework --test trace` (4 passed),
`cargo test -p iron-framework --test trace_endpoint` (4 passed),
`cargo test -p iron-cli trace` (17 passed), and
`bun test crates/iron-trace/viewer/viewer.test.mjs` (6 passed); all exit 0.
