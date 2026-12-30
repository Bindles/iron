# Agent live view — design spec

| Field | Value |
| --- | --- |
| Status | Draft for review, 2026-12-30. No implementation in this branch. |
| Layer | Development tooling only: `iron dev` and its reload client. |
| Base | `origin/main` at `b041588e` (includes PR #5, `hotreload-csp`). |
| Open work read | PR #6 `2767c012` (`hotreload-html`), PR #9 `9a34fb41` (`iron-dev-plan`), PR #12 `90229b4e` (`hotreload-plan`), branch `feat/hotreload-bytes` `ef0b61cb`. None of these is merged into `origin/main` as of this date. |
| New code | `crates/iron-live-plan` (new pure crate, `publish = false`), marker layer in `crates/hotreload-axum`, `crates/iron-cli/src/dev/live/` (new). |
| Goal | One local timeline that shows what an AI coding agent did, what code changed, and what the running app showed at that step. |

This spec uses three priority labels: **Core** (first useful slice, cards E1–E5), **Next** (cards E6–E12), **Later** (cards E13–E18). Every proposed file or function that does not exist today is marked "new". Existing modules and symbols are named as they are on the base above, with open PRs named where they add code.

## 1. The idea in plain words

A developer runs `iron dev --live-view` on an Iron app while an AI coding agent (Freebuff, Codex, Claude Code, or an editor wrapper) edits it. The browser opens a local live view with three panes over one timeline:

| Pane | Shows |
| --- | --- |
| Agent | The prompt, each step, files read and written, commands, exit codes, and test results. |
| Code | The current file at the selected step, with added and removed lines highlighted, plus a unified diff. |
| App | The running app through the existing `iron dev --refresh` proxy, or a frozen, sanitized snapshot of the page at the selected step. |

One clock ties the panes together. Agent events, Iron's change detection, snapshots, reload generations, and app captures are placed on one ordered timeline by the Iron host. The live tail follows the newest event. Selecting an earlier step moves the code pane and app pane back together. Agent timestamps are kept as data, but they never order the timeline.

### 1.1 Definitions

- **Live session**: one `iron dev --live-view` run in one app directory. It has one live-view state, one timeline, and one opaque `live_session` ID. This is separate from the `session` field in `LiveReload` status (called `reload_session` in live-view records) and from an agent's `session.start`/`session.end` events.
- **Agent**: one producer identified by `agent_id`. Freebuff, Codex, Claude Code, or an editor wrapper each use one `agent_id`; two chats use two IDs.
- **Step**: a named unit of agent work under one `agent_id/step_id`. It holds events and links to changed files, diffs, checks, and reload generations.
- **Scan**: one comparison of two `ChangeStamp` values in `crates/iron-cli/src/dev.rs`. It tells Iron which watched lanes and files changed.
- **Snapshot**: redacted text of one file at one scan stamp. It is stored by content and indexed by `(path, stamp)`.
- **Generation**: the number in `LiveReload` status that changes when a new build, markup swap, style swap, or asset change is served. It is the existing generation, not a second counter.
- **Artifact**: a frozen, sanitized capture of one app page at one generation. It has HTML and captured CSS, and no scripts.
- **Live tail**: the newest timeline position. The UI follows it unless the developer selects an older step.

### 1.2 What "step replay" means here

Replay is visual and read-only. Iron does not re-run old binaries, old code, database writes, or browser JavaScript. For a past step the app pane shows the stored artifact if one exists; if not, it shows the most recent earlier artifact with an explicit label. The code pane uses stored snapshots and diffs. The agent pane shows stored events. Section 5.5 lists the limits in detail.

## 2. What Iron already has

### 2.1 Checked source map

| Area | Existing file and symbols | What it does today | How live view uses it |
| --- | --- | --- | --- |
| Dev command | `crates/iron-cli/src/cli.rs` `parse_dev`, `Command::Dev`; `crates/iron-cli/src/main.rs` dispatch; `crates/iron-cli/src/dev.rs` `run(refresh, trace_file)` | Parses only `--refresh` and `--trace-file <path>`; runs the watcher loop and spawns the app. | Add `--live-view`, `--live-record <path>`, and `--live-replay <path>` (new flags). `dev::run` starts the live host only when `--live-view` is set; `--live-replay` runs the read-only loader. |
| Change detection | `dev.rs` `ChangeStamp`, `Fingerprint`, `Fingerprint::mix_keyed`, `HASH_PRIME`; lanes `rust`, `manifest`, `config`, `env`, `routes_data`, `views`, `styles`, `assets`; `POLL = 40 ms`; `settle_save_burst`; `changed_view_paths` | Reads all watched files and keeps one fixed 64-bit content hash per file in `Fingerprint.hashes`, plus one overall hash per lane. Views keys are relative to `views/`; other keys come from the scanned path. | Add a read-only changed-file listing (new method) and hand settled deltas to a snapshot worker. Do not change the hash, the lanes, or the 40 ms scan. |
| Change classification | `dev.rs` `restart_reason` etc. on main; PR #9 adds pure `crates/iron-dev-plan` with `ChangeSet`, `RestartReason`, `Action::{Idle, Restart, RoutesData, Reload, Markup, MarkupStyles, Styles}`, `classify`, and the `dev.rs` adapter `changes(old, new)` | One decision table for manifest, Rust, config, `.env`, route data, assets, views, and styles. Decision order: manifest, Rust, config, env, routes data, assets, views+styles, views, styles, idle. | Record the chosen action beside each scan. Live view does not reclassify changes. If PR #9 is on main, call its `changes`/`classify`; on today's main, read the same inline branch. |
| Core watch and sync | `crates/iron-cli/src/dev.rs` core block before `ChangeStamp::scan`; `crates/iron-cli/src/core/mod.rs` `Snapshot { present, app_up, views, other, unreadable }`, `snapshot(root)`, `apply_change`, `CoreChange`, `SyncReport`; `settle_core_snapshot` | Reads every file under `core/` into a snapshot of text values, settles bursts, syncs into generated files (for example `src/generated_core.rs` and `src/routes.rs`), and records a refusal if the edit is invalid. | Add `live.on_core_scan` in this block. The old and new `Snapshot` values already hold the changed core file text, so live view captures those diffs without a second watcher or extra file reads. Resulting Rust and view edits are captured by the normal `ChangeStamp` scan. |
| Dev proxy | `crates/iron-cli/src/dev/refresh.rs` `Proxy`, `start_proxy_with_status`, `forward`, `proxy_router`; public bind from `HOST`/`PORT` default `127.0.0.1:3000`; child on a private loopback port; proxy wraps the router with `LiveReload` | Serves the app, injects the reload client into HTML, and switches to a new child only after readiness. Failed builds keep the old generation serving. | The live view UI links to or embeds this proxy origin for the live app. Artifact capture fetches one selected page path through the proxy with a fresh, cookie-free client. |
| MCP guard | `crates/iron-cli/src/dev/mcp.rs` `bind_loopback` (`127.0.0.1`, preferred `app_port + 1`, env `IRON_MCP_PORT`), `host_allowed`, `forbidden_host`, `preferred_port` | Read-only MCP bridge with one Host header, loopback names only, duplicate Host refused. | The live server reuses `host_allowed` (make it `pub(super)`, no logic change) and copies the preferred-port fallback pattern with `app_port + 2` and `IRON_LIVE_PORT`. The feed is not added to MCP. |
| Watch wakeup | `crates/iron-cli/src/dev/watch.rs` `WindowsWatch`; non-Windows returns `None` | Native change handles on Windows; a 40 ms sleeping scan loop on other systems. | Live view capture runs from the settled scan, so it has the same timing on Windows and Linux. |
| Hot reload state | `crates/hotreload-axum/src/live.rs` `LiveReload`; `with_route_provider`, `with_artifact_provider`, `with_status_extension`, `with_trace_file`; `begin`, `success`, `failure`, `runtime_error`, `canary_loaded`, `artifact_unchanged`, `bump`, `markup_paths`, `markup_styles_paths`, `styles`, `generation`; routes `/__hotreload/state`, `/status`, `/events`, `/report`, `/trace`, `/__hotreload.js` | The single source of status fields: `session`, `generation`, `building`, `error`, `runtime_error`, `last_build_ms`, `mode`, `change`, `paths`, `trace_tag`, `last_reload`. `with_status_extension` adds host keys without replacing protocol keys. | Read `status_json()` after each publish to build generation records. Add a `live` object through the existing `with_status_extension` hook. Add one method, `notify_live_state()` (new), to rebroadcast status on step selection without incrementing a generation or writing a trace event. |
| Reload client | `crates/hotreload-axum/src/live.js`; `RELOAD_REASONS` (18), `RELOAD_STAGES = ["read","transform","write","swap"]`, `hotreload:progress` events, `__hotreloadReloadState`, `__hotreloadClientState`, `__hotreloadSaveTrace`, `__hotreloadCancelReload`; `live.css` | Applies DOM patches, keyed inserts, style swaps, and full reloads; restores forms, focus, and scroll; shows badge, error overlay, and trace pill. The CSP allowlist covers the three existing connect paths. | Add a marker layer (new functions in `live.js` and classes in `live.css`) that reads the `live` status object and draws boxes over elements changed by the current patch. It must not mutate the app DOM. |
| Reload decisions | `crates/hotreload-axum/src/decisions.rs` `RELOAD_REASONS`, `ReloadReason`, `ChangePlanOptions`, `ChangePlan`, `change_plan`, `route_matches`, `baseline_generation_reason`, `response_reason`, `document_patch_decision`, `bound_report_generation`; shared `tests/decisions_cases.json`, Rust/Bun tests, mutation tests, Kani | Pure tables behind the client and server choices. | Reuse `route_matches` to decide whether a generation with scoped `paths` affects the selected page. Do not add a second copy of these rules. |
| Reload trace | `crates/hotreload-axum/src/trace.rs` `TraceRing`, `TraceEvent`, `TRACE_RING_CAP = 64`, `TRACE_FILE_CAP_BYTES = 4096`, `format_trace_tag` | Capped trace tags `r<reload_id>:g<generation>:<stage>:<counter>`; no bodies or tokens. | Display `trace_tag` beside a generation and correlate browser progress events. Never add live events to the 64-entry ring. |
| HTML handling | Open PR #6: `crates/hotreload-html` with `MAX_HTML_BYTES = 8 MiB`, `response_eligible`, `meta_policy_tags`, `insert_before_body_end`, `escape_attr`, `decode_html_entities`; used by `hotreload-axum/src/live.rs` | Pure helpers for eligible HTML, injected tags, and CSP meta tags. | No dependency needed. Artifact capture reads the same injected HTML from the proxy and strips `__hotreload` nodes. |
| Reload state machine | Open PR #12: `crates/hotreload-plan` with `Mode::{Reload, Styles}`, `Change::{Build, Asset, Markup, MarkupStyle, Style}`, `Status`, `Transition`, `step`, `truncate_error`, `MAX_ERROR_BYTES = 16 KiB` | Pure status transitions now used by `LiveReload` methods. | Live view reads the published status after a transition. It never calls `step` and never owns a parallel status. Live-view commands must not change reload state. |
| Wire protocol | `crates/hotreload/src/protocol.rs`: `PROTOCOL_VERSION = 2`, `MIN_PROTOCOL_VERSION = 1`, `Request{method,uri,headers,body}`, `Response{status,headers,body}`, `StreamEvent::{Head, Body, Error}`, `StreamFrame`, `StreamReader`; `MAX_BODY_BYTES = 32 MiB`, `MAX_STREAM_CHUNK = 64 KiB`, `MAX_STREAM_HEAD_BYTES = 1 MiB`; `encode_*`/`decode_*` | Host-to-worker request, response, and stream frames. Frame tags `0` (head) and `1` (body). Branch `feat/hotreload-bytes` changes the body fields to `bytes::Bytes` with the same wire format. | Live view adds no protocol message and no frame type. Agent events, snapshots, and artifacts stay in the `iron-cli` host process and never cross the worker boundary. |
| Reload tests and bench | `crates/hotreload-axum/tests/{live_client.test.mjs, live_fuzz.test.mjs, decisions.test.mjs}`; `benchmarks/reload/{measure.mjs, budgets.mjs}`; `crates/hotreload/benches/reload.rs`; budgets detect 40, rebuild 200, swap 10, paint 20, total 270 ms | Browser client, fuzz with 120 seeds by default, and reload timing. | Every `live.js` change must keep those tests green. Snapshot capture runs off the reload path. Card E12 adds a separate live-view overhead check. |
| Dev UI / CSP | `crates/hotreload-csp/src/lib.rs` `EVENTS_PATH`, `REPORT_PATH`, `STATUS_PATH`; policy edits add only client/style hashes and those narrow connect paths | Strict CSP for injected pages; no `unsafe-inline` and no wildcards. | App-page live markers ride the existing `/__hotreload/events` stream. Live view adds no connect path to app pages. The separate live-view UI and frozen artifact pages get their own strict CSP. |

### 2.2 Corrections to the brief

- **No htmx.** `git grep -i htmx` at the base finds no htmx code or dependency. The dev client is plain `live.js` with DOM patch and style swap logic. This spec does not add htmx.
- **Open PRs are not on main.** `iron-dev-plan`, `hotreload-html`, and `hotreload-plan` exist only in the PR refs above. `feat/hotreload-bytes` is a branch, not a merged dependency. Core cards E1–E5 run on today's main; E4 attaches at the classification point (PR #9's `changes`/`classify` if merged, otherwise the same inline branch) and needs no duplicate decision table.
- **`work/iron-auth-mail` is not an app.** It is a worktree of the iron repository. There is no checked-in app named `iron-auth-mail`. The checked-in targets used in this spec are `examples/hello-hot-reload` (browser gate app: layout, `views/home/index.html.erb`, `public/app.css`, `public/demo.js`), `examples/reference` (reload bench app: `routes.iron`, `EDITION` in `src/controllers/home.rs`), and the auth/mail examples: `examples/auth-demo`, `examples/auth-axum`, and `examples/blog` (the proof app; `examples/blog/tests/mail.rs` runs forgot/reset mail through `iron_mail::AuthMailer`). E5's gate uses `examples/hello-hot-reload`; redaction tests include fixtures shaped like auth and mail pages.
- **Existing `/__hotreload/*` routes are not behind the MCP Host guard.** `LiveReload::wrap` adds its routes to whichever router and bind the host uses, including the refresh proxy that can bind a non-loopback `HOST`. The guard in `dev/mcp.rs` exists, but it is local to MCP. Live-view data therefore gets a new loopback-only listener that calls `host_allowed`. Do not add feed, snapshot, or artifact routes to `LiveReload::wrap` or to the public proxy.
- **Old generations are not retained by `iron dev`.** `LiveReload` keeps current status and a 64-entry trace ring; the reloader unloads old generations after swap. The live view must capture page artifacts as generations publish if it wants past app states.

### 2.3 Where the new code plugs in

| Hook | Exact location | New call |
| --- | --- | --- |
| CLI and startup | `cli.rs::parse_dev`, `Command::Dev`, `main.rs` dispatch, `dev::run` | Add `live_view: bool`, `live_record: Option<String>`, and `live_replay: Option<String>`. `--live-view` sets `refresh = true`; `--live-replay` runs the loader and exits before app startup. Start `dev::live::LiveHost` before the first scan. |
| After core settles | `dev.rs` core block after `settle_core_snapshot` and `apply_change`, before `core_snapshot = core::snapshot(root)` overwrites the old value | `live.on_core_scan(&previous_core, &settled_core, &change)`. It clones changed `core/**` texts and the `CoreChange` summary and returns at once. |
| After a settled scan | `dev.rs` loop after `settle_save_burst` and after classification, before running the action | `live.on_scan(scan_info, action, changed_files)`. It clones the changed file list and returns at once. |
| After reload state changes | `dev.rs` immediately after each `status.success`, `status.failure`, `status.bump`, `status.markup_paths`, `status.markup_styles_paths`, and `status.styles` call | `live.on_status(status.status_json())`; parse the same JSON that `/__hotreload/status` serves. Record a generation only when `generation` advanced, a failure when `error` is set without a new generation, and nothing when nothing changed. |
| Status extension | `dev.rs` when it builds `LiveReload` | Attach a closure with `with_status_extension` that returns `json!({ "live": live_state.for_app_page() })`. The key `live` does not exist in the existing protocol, so no collision. |
| App-page marker data | `LiveReload::notify_live_state()` (new) called by `POST /__live/select` and when a new generation publishes | Rebroadcasts current status to SSE subscribers only. It does not touch `generation`, `trace_reload_id`, or the trace ring. |
| Marker rendering | `live.js` after a DOM patch commits and on each status frame; `live.css` for overlay classes | Draw or clear the overlay from the `live` object. Keep all client state in memory only. |
| Frozen artifact | `dev/live` worker fetches `<proxy URL><page_path>` after a generation | Store a sanitized bundle. No change to `LiveReload::wrap`. |

### 2.4 What must not change

- No production app build or runtime includes live view. The pure crate is a dev workspace member with `publish = false`; the runtime code is in the `iron-cli` binary behind the `live-view` Cargo feature. `iron`, `hotreload`, `hotreload-csp`, and generated apps get no dependency on `iron-live-plan`.
- `hotreload-axum` changes are limited to the dev client assets (`live.js`, `live.css`), one status rebroadcast method, and their tests. If an app does not use `LiveReload::wrap`, none of this runs. The production `iron` framework path is untouched.
- The hot reload budgets are detect 40, rebuild 200, swap 10, paint 20, total 270 ms. Live view must not add disk reads, diff work, or HTTP calls to the watcher-to-swap path. It adds one channel send per scan and one JSON clone after status changes.
- Existing trace caps, wire protocol, reload decisions, CSP hash computation, and the MCP tool list stay as they are.

## 3. Agent feed

### 3.1 Decision: Iron hosts a loopback feed

Iron hosts the feed on a separate loopback HTTP listener owned by `iron dev`. It does not read a watched NDJSON file or a named pipe.

Reasons:

- One validator and one ordering point. The host assigns `order` and `t_ms`, validates paths and ranges, applies redaction, and rejects oversized events before anything is stored. A watched file would need a second reader, partial-line recovery, and a way to report errors back to a wrapper.
- The listener already needs to exist for the live UI and its SSE stream. Adding `POST /__live/events` to that listener is small. No database, daemon, account, or cloud service is added.
- HTTP works the same from Freebuff, Codex, Claude Code, an editor plugin, `curl`, or a test on Windows and Linux. Named pipes differ across systems, and a shared file has locking and truncation problems on Windows.
- The token and Host checks give one clear admission boundary. A file feed would trust whoever can write to the file.

The feed is write-only for agents: one event per request. The UI reads state through the same listener. The feed never accepts commands for Iron, edits files, or controls the agent.

### 3.2 Listener and endpoints

Bind rules:

- Address: IPv4 `127.0.0.1` only. Never `0.0.0.0`, never a LAN address, never IPv6 wildcard.
- Preferred port: `app_port + 2`, where `app_port` is the `PORT` value the proxy uses (default 3000, so 3002). Environment override: `IRON_LIVE_PORT` (0 asks for an ephemeral port). If the preferred port is busy, bind `127.0.0.1:0` and print the chosen URL. This follows `mcp.rs::bind_loopback`.
- Startup prints:
  - `Live view: http://127.0.0.1:<port>/`
  - `Agent feed: http://127.0.0.1:<port>/__live/events` (header `X-Iron-Live-Token: <token>`)
  - `Live token is also in IRON_LIVE_TOKEN.`
- Token: 128 random bits, hex encoded, generated once per run with the OS random source. `iron dev` exports `IRON_LIVE_URL` and `IRON_LIVE_TOKEN` into the child environment. The child app is the app under test, not the agent; the token is not a secret against the child process. The UI gets the token from `GET /__live/bootstrap` over the guarded loopback origin.
- Guards on every route: `dev::mcp::host_allowed(&headers)` must pass. Missing, duplicate, or non-loopback `Host` returns `403 {"error":"forbidden_host"}`. If an `Origin` header is present it must equal `http://127.0.0.1:<port>` or `http://localhost:<port>`; otherwise `403 {"error":"forbidden_origin"}`. No `Access-Control-Allow-Origin` header is ever sent. No CORS preflight is answered.
- `POST` routes also require `X-Iron-Live-Token` equal to the run token; missing or wrong returns `403 {"error":"forbidden_token"}`. All responses are `Cache-Control: no-store`.
- The listener is read-only for the app and code. It writes only its own selection state and, when opted in, the recording file.

| Method and path | Since | Purpose | Request and response |
| --- | --- | --- | --- |
| `GET /` | E5 | Live view UI shell | HTML, strict CSP, no external resources. |
| `GET /__live/app.js`, `GET /__live/app.css` | E5 | UI assets | Static files embedded with `include_str!`, served with `no-store`. |
| `GET /__live/bootstrap` | E5 | UI bootstrap | `{ "schema": 1, "live_session": "...", "token": "...", "app_url": "http://127.0.0.1:3000", "limits": {...} }`. Guarded by Host and Origin; same-origin reads only. |
| `POST /__live/events` | E3 | Agent event ingest | Body is one JSON event, `Content-Type: application/json`, max 512 KiB. See section 3.6 for status codes. |
| `GET /__live/stream` | E3 | UI updates | Server-Sent Events. Each event is `data: <StateFrame JSON>`. Heartbeat comment every 10 s. First frame is a full state frame; later frames carry `revision`, `reset: false`, and the changed records. Slow subscribers are dropped; the feed never blocks on a subscriber. |
| `GET /__live/state?after=<order>` | E3 | Full state or delta for tests and polling fallback | `{ "schema": 1, "revision": n, "t_ms": n, "live_session": "<id>", "agents": [...], "steps": [...], "events": [...], "files": [...], "generations": [...], "artifacts": [...] }`. `after` is optional; default full state. Arrays owned by later cards are empty until those cards land. The UI polls every 500 ms only if EventSource fails twice. |
| `GET /__live/snapshot/<id>` | E4 | Redacted snapshot text | `text/plain; charset=utf-8`, max 512 KiB. `404` after eviction. `id` is `sha256:<64 hex>`. |
| `POST /__live/select` | E8 | Select a step or return to live tail | `{ "step_key": "agent/step" or null, "mode": "live" or "step" }`. Updates `revision` and calls `LiveReload::notify_live_state()`. Returns the new `LiveStatus`. |
| `POST /__live/page` | E6 | Choose the app page to capture | `{ "path": "/posts" }`. Path only: starts with `/`, no `?`, no `#`, max 512 bytes, validated as a capture path. A query string or denied token path returns `422 {"error":"path_not_capturable"}`. |
| `GET /__live/artifact/<id>` | E6 | Frozen page bundle | Complete sanitized HTML document with its own CSP header. `404` after eviction. |
| `POST /__live/record/start`, `POST /__live/record/stop` | E10 | Opt-in UI recording control | Start creates `.iron/live/live-<live_session>.ironlive.ndjson` inside the app; Stop writes the footer. Off by default; not present in core. See 6.5. |

All bodies are read with a hard byte limit before JSON parsing: 512 KiB for `/__live/events`, 4 KiB for other POST routes. The live server runs on its own Tokio runtime thread so a slow event stream or fetch never blocks `dev.rs`'s synchronous watcher loop. Calls from the watcher loop into the live host use a bounded channel and return without waiting.

### 3.3 Event envelope

Every agent event is one JSON object. Unknown fields anywhere return `422`; forward changes bump `schema`. Limits are in UTF-8 bytes after JSON decoding.

| Field | Type | Required | Rule |
| --- | --- | --- | --- |
| `schema` | integer | yes | Must be `1`. Other values: `422 unsupported_schema`. |
| `event_id` | string | yes | 1–128 bytes; `[A-Za-z0-9._:-]`; unique per `agent_id` within the live session. |
| `agent_id` | string | yes | `[a-z0-9][a-z0-9_-]{0,31}`. `iron` is reserved for host events and is rejected. |
| `seq` | integer | yes | 1–9007199254740991, strictly increasing per `agent_id`. Gaps are accepted and counted as `gap_count`; a duplicate `seq` with a new `event_id`, or any lower `seq`, returns `409 stale_sequence`. |
| `ts_ms` | integer | yes | Producer wall time in Unix milliseconds, `0..=9007199254740991`. Stored as `source_ts_ms`; never used for ordering. |
| `step_id` | string or null | scoped kinds | 1–128 bytes, `[A-Za-z0-9._:-]`. Required key for `message`, `file.read`, `file.edit`, `command.start`, `command.end`, `test.result`; null uses or opens the agent's auto step (rule 3 in 3.5). Required non-null for `step.start`. Optional for the other kinds. |
| `kind` | string | yes | One of the eleven kinds in section 3.4. Any `iron.*` kind: `422 host_kind`. |
| `data` | object | yes | Exact fields for the kind; unknown or missing fields return `422`. |

Shared value types:

- **Path**: workspace-relative, 1–512 bytes, UTF-8, forward slashes only. No leading `/`, no `\`, no NUL, no empty segment, no `.` or `..` segment, no trailing `/`. The host rejects invalid paths; it does not try to repair them.
- **Range**: `{ "start_line": u32, "start_col": u32, "end_line": u32, "end_col": u32 }`. Lines and columns are 1-based. End is exclusive. Columns count Unicode scalar values, not bytes. Order is line-major: `(start_line, start_col) <= (end_line, end_col)`. All values are `>= 1` and `<= 1_000_000`.
- **CaseCounts**: `{ "passed": u32, "failed": u32, "skipped": u32 }`, each `<= 1_000_000`.
- **Failure**: `{ "name": string (1–200 B), "message": string (0–2048 B), "file": Path (optional), "line": u32 >= 1 (optional) }`. At most 20 per `test.result`.
- **AgentInfo**: `{ "name": string (1–64 B), "version": string (0–64 B, optional) }`.
- **Text caps**: every string field states its cap. A producer may send longer text only with `"truncated": true` where the kind has that flag; the host still cuts it at the cap and sets `truncated = true`. Cuts happen at a UTF-8 boundary and append `… (truncated)` inside the cap. The host never cuts JSON structure.

### 3.4 Event kinds

`session.start` and `session.end` describe one agent's run. They are not the live session and do not change `live_session`.

`session.start` — data fields:

| Field | Type | Rule |
| --- | --- | --- |
| `agent` | AgentInfo | Required. |
| `title` | string, optional | 1–200 bytes; shown as the lane title. |
| `cwd` | Path, optional | Display only; omit for the app root. |
| `mode` | string, optional | `"interactive"` or `"batch"`. |

`prompt` — data fields: `text` (string, 1–16,384 bytes, required), `source` (`"user"` or `"system"`, optional, default `"user"`), `truncated` (bool, required). A prompt is shown at the top of the timeline and copied into the next step's card context.

`step.start` — data fields: `title` (string, 1–200 bytes, optional), `index` (u32, optional, producer hint only; the UI shows the host index). The envelope `step_id` is required for this kind. If the agent has an open step, the host closes it as `superseded` at this order before opening the new one.

`message` — scoped. Data: `role` (`"assistant"` or `"user"`, required), `text` (1–8192 bytes, required), `truncated` (bool, required).

`file.read` — scoped. Data: `path` (Path, required), `range` (Range or null, required; null means whole file).

`file.edit` — scoped. Data:

| Field | Type | Rule |
| --- | --- | --- |
| `path` | Path | Required. |
| `op` | string | `"create"`, `"modify"`, `"delete"`, or `"rename"`. |
| `from_path` | Path | Required when `op = "rename"`; forbidden otherwise. For `rename`, `old_text` and `new_text` must be null; send a separate `modify` event if content also changes. |
| `range` | Range or null | Required key. Allowed only for `modify`; must be null for `create`, `delete`, and `rename`. |
| `old_text` | string or null | Required key; 0–32,768 bytes when non-null. The replaced slice when `range` is set, the whole previous file when null. `create` uses `""`. |
| `new_text` | string or null | Required key; 0–32,768 bytes when non-null. `delete` uses `""`. |
| `truncated` | bool | Required. True when either text was cut by the producer or the host cap. |

`file.edit` has no `redacted` input field. The host sets `redacted: true` in its stored record when it blanks text for a sensitive path. A producer that sends `redacted` gets `422 unknown_field`.

`command.start` — scoped. Data: `command_id` (string, 1–128 bytes, required), `argv` (array of 1–64 strings, each 1–2048 bytes, total array JSON text <= 8,192 bytes, required), `cwd` (Path, optional; omit for the app root), `purpose` (string, 0–200 bytes, optional). The feed records commands; it never runs them.

`command.end` — scoped. Data: `command_id` (required, must match an earlier `command.start` for the same agent; otherwise `422 unknown_command`), `exit_code` (integer or null, `-2147483648..=2147483647`), `signal` (string 1–32 bytes, optional), `duration_ms` (u32, required, `<= 86_400_000`), `output_tail` (string, 0–4096 bytes, optional), `truncated` (bool, required). Either `exit_code` or `signal` must be present. The host links the pair by `command_id`.

`test.result` — scoped, may arrive late. Data: `run_id` (string, 1–128 bytes, required), `lane` (`"test"`, `"check"`, `"build"`, or `"lint"`, required), `suite` (string, 1–200 bytes, required), `status` (`"pass"`, `"fail"`, or `"skip"`, required), `duration_ms` (u32, `<= 86_400_000`, required), `cases` (CaseCounts, required), `failures` (array of 0–20 Failure, required, empty unless `status = "fail"`), `command_id` (string, optional, if known). Iron does not run tests for the feed. A wrapper reports real command results.

`step.end` — data: `step_id` (string or null, optional; when null the agent's open step is used), `status` (`"done"`, `"failed"`, or `"cancelled"`, required), `note` (string, 0–500 bytes, optional). If both the envelope and data carry a non-null `step_id` and they differ, return `422 step_mismatch`. When the resolved `step_id` names a closed step, the event is stored on it with `late: true` and does not change its end time.

`session.end` — data: `reason` (`"done"`, `"interrupted"`, or `"error"`, required). Closes the agent's open step unless it already ended: `done` → `done`, `error` → `failed`, `interrupted` → `cancelled`. The live host keeps serving stored state; only new events for that `agent_id` return `409 agent_ended`.

### 3.5 Host timeline and step rules

Host records share this shape in `/__live/state` and in recordings:

| Field | Type | Rule |
| --- | --- | --- |
| `order` | integer | Global 1-based sequence assigned at host receipt. Total order for the timeline. |
| `t_ms` | integer | Host monotonic elapsed time since live-view start, in ms. Non-decreasing with `order`. |
| `kind` | string | Agent kinds, or host kinds: `iron.scan`, `iron.snapshot`, `iron.diff`, `iron.reload`, `iron.generation`, `iron.build_failed`, `iron.artifact`, `iron.warning`, `iron.record`. |
| `agent_id` | string | Agent ID, or `"iron"` for host kinds. |
| `step_key` | string or null | `"<agent_id>/<step_id>"` or null for global host records. |
| `late` | bool | True for an event stored after its step ended. |
| `data` | object | Validated, redacted data. |
| `source_ts_ms` | integer or null | Producer `ts_ms` for agent events; null for host events. |
| `gap_count` | integer | Number of missing `seq` values seen before this event for the agent; 0 normally. |

Step rules, all implemented as pure functions in `iron-live-plan`:

1. The UI index is the host's open order, starting at 1. A producer's `step.start.index` is stored but not displayed as the step number.
2. `step_key` is `agent_id + "/" + step_id`. Each agent has at most one open step. A new explicit step, a scoped event that opens a different step, or `session.end` closes an open step as `superseded` (for `session.end`, as stated in 3.4) before the new record is applied.
3. A scoped event with `step_id: null` uses the agent's open auto step, or opens `auto-<n>` for that agent. An auto step closes on a new explicit step, on a different step ID, on `step.end`, on `session.end`, or after 2000 ms with no scoped event for that agent. The sweep runs on each ingest and on each UI state request; it does not need a timer thread.
4. A scoped event naming an existing closed step is appended to that step with `late: true`; the step's end time and status do not change, and any other step the agent has open stays open. A scoped event naming an unknown step opens that step at its receipt time (rule 2 then applies to any open step).
5. `t_start_ms` and `t_end_ms` use host `t_ms`. `source_ts_ms` is kept for debugging only.
6. Duplicate `(agent_id, event_id)` returns `200 { "accepted": false, "duplicate": true, "order": <original order> }` and changes nothing. `seq <= last_seq` for a new `event_id` returns `409 {"error":"stale_sequence"}`.
7. The first event from an unknown `agent_id` creates the agent record with `name = agent_id`. A later `session.start` updates `name`, `version`, `title`, `cwd`, and `mode`; it never rewinds `seq`.

`Attribution`: when a scan produces changed paths, the contributing step keys are the steps whose `[t_start_ms, t_end_ms]` overlaps the scan window `[previous_settled_t_ms, current_settled_t_ms]`, plus steps with a `file.edit` event for one of the changed paths received within 2000 ms before the scan. Empty means no agent step contributed. The host then creates or reuses an editor step `editor/scan-<n>` with `agent_id = "editor"` so the code and app changes still appear on the timeline. Attributing a generation records only the intersection with snapshots actually captured for changed paths; no event text is used as content truth.

### 3.6 Admission, errors, and redaction at ingest

- Order of checks: Host/Origin guard, token, `Content-Type`, body size, JSON parse, schema validation, sequence/duplicate check, redaction, store, broadcast.
- Responses: `200` accepted or duplicate; `400 invalid_json`; `403 forbidden_host|forbidden_origin|forbidden_token`; `409 stale_sequence|agent_ended`; `413 event_too_large`; `415 unsupported_media_type`; `422` with `{ "error": "<code>", "field": "<json pointer>" }` for schema errors.
- Redaction happens before storage, broadcast, diff, card, or recording. Section 8.2 defines the rules. The original unredacted string is never kept in memory.
- A slow or disconnected UI never affects ingest. If the bounded event queue is full, the server returns `503 {"error":"busy"}`; it does not drop accepted events silently.
- The host timeline is capped at 200 steps and 5000 events. When a cap is reached, the oldest closed step and its events are evicted first, with an `iron.warning` record. Open steps are never evicted. The UI shows "earlier steps dropped".

### 3.7 Example feed

Eleven NDJSON lines (each request body is one line; line breaks added here only for reading):

```json
{"schema":1,"event_id":"e1","agent_id":"claude-code","seq":1,"ts_ms":1798620000000,"step_id":null,"kind":"session.start","data":{"agent":{"name":"Claude Code","version":"1.x"},"title":"Home page tweak"}}
{"schema":1,"event_id":"e2","agent_id":"claude-code","seq":2,"ts_ms":1798620000100,"step_id":null,"kind":"prompt","data":{"text":"Make the demo title clearer and add a third item.","source":"user","truncated":false}}
{"schema":1,"event_id":"e3","agent_id":"claude-code","seq":3,"ts_ms":1798620000200,"step_id":"s1","kind":"step.start","data":{"title":"Update home template"}}
{"schema":1,"event_id":"e4","agent_id":"claude-code","seq":4,"ts_ms":1798620000300,"step_id":"s1","kind":"file.read","data":{"path":"views/home/index.html.erb","range":null}}
{"schema":1,"event_id":"e5","agent_id":"claude-code","seq":5,"ts_ms":1798620000400,"step_id":"s1","kind":"file.edit","data":{"path":"views/home/index.html.erb","op":"modify","range":{"start_line":7,"start_col":1,"end_line":7,"end_col":41},"old_text":"<h1 id=\"demo-title\">Hello from iron</h1>","new_text":"<h1 id=\"demo-title\">Hello from hot reload</h1>","truncated":false}}
{"schema":1,"event_id":"e6","agent_id":"claude-code","seq":6,"ts_ms":1798620000500,"step_id":"s1","kind":"command.start","data":{"command_id":"c1","argv":["cargo","test","--quiet"],"purpose":"Run checks"}}
{"schema":1,"event_id":"e7","agent_id":"claude-code","seq":7,"ts_ms":1798620001900,"step_id":"s1","kind":"command.end","data":{"command_id":"c1","exit_code":0,"duration_ms":1400,"output_tail":"test result: ok. 3 passed; 0 failed","truncated":false}}
{"schema":1,"event_id":"e8","agent_id":"claude-code","seq":8,"ts_ms":1798620001910,"step_id":"s1","kind":"test.result","data":{"run_id":"r1","lane":"test","suite":"app","status":"pass","duration_ms":1400,"cases":{"passed":3,"failed":0,"skipped":0},"failures":[],"command_id":"c1"}}
{"schema":1,"event_id":"e9","agent_id":"claude-code","seq":9,"ts_ms":1798620001950,"step_id":"s1","kind":"message","data":{"role":"assistant","text":"Updated the heading text; no other files changed.","truncated":false}}
{"schema":1,"event_id":"e10","agent_id":"claude-code","seq":10,"ts_ms":1798620002000,"step_id":"s1","kind":"step.end","data":{"step_id":"s1","status":"done"}}
{"schema":1,"event_id":"e11","agent_id":"claude-code","seq":11,"ts_ms":1798620002100,"step_id":null,"kind":"session.end","data":{"reason":"done"}}
```

The matching host records are `iron.scan` with the views lane changed, `iron.snapshot` for `views/home/index.html.erb`, `iron.diff`, `iron.reload` (`Action::Markup` scoped to the home route), and `iron.generation` with the real `generation`, `paths`, `trace_tag`, and `last_build_ms`.

### 3.8 Producers and editor fallback

- The feed contract is agent-neutral. Any wrapper can post events; no vendor API is assumed. The reference wrapper recipes are card E18 and depend on Bear Bear's choice of first agent.
- An editor with no wrapper still gets watcher steps (`editor/scan-<n>`) and full code diffs. It has no prompt, command, read, or test events until a wrapper posts them.
- A wrapper should post `file.edit` before or immediately after writing the file, and `command.start`/`command.end` around real commands. If a wrapper cannot report file ranges, it sends `range: null` with whole-file text or `truncated: true`. The snapshot diff is still exact.

## 4. Code snapshots and diffs

### 4.1 Snapshot model

The snapshot store lives in `iron-cli` memory. It is not a database and it writes nothing to disk unless recording is enabled.

- **Index key**: `(path, stamp)` where `path` is normalized workspace-relative and `stamp` is the per-file 64-bit hash from the settled `ChangeStamp` scan for that lane (`Fingerprint.hashes`, fixed mix in `Fingerprint::mix_keyed`), or for `core` the same fixed hash of the settled `core::Snapshot` text. Views keys already come relative to `views/`; the accessor adds the `views/` prefix so every path is workspace-relative. Leading `./` is removed on the other lanes; core paths already start with `core/`.
- **Snapshot ID**: `sha256:<64 lowercase hex>` over the stored, redacted UTF-8 bytes. The same content at two paths shares bytes by ID but keeps two path index entries.
- **Record**: `{ "id", "path", "stamp", "lane", "raw_len", "raw_sha256", "stored_len", "redacted": bool, "created_order": n }`. `raw_sha256` and `raw_len` describe the bytes before redaction; they are hashes and lengths, never content.
- **Collision rule**: if `(path, stamp)` already exists with a different `raw_sha256`, keep the old record and record `iron.warning: snapshot_stamp_collision` for the new capture. Never overwrite by stamp alone.
- **Lanes**: the eight `ChangeStamp` lanes `rust`, `manifest`, `config`, `env`, `routes_data`, `views`, `styles`, `assets`, plus `core` from `core::Snapshot`. `core/**` is not a `ChangeStamp` lane; it is a separate watched source in `dev.rs` (see 2.1). Only `rust`, `manifest`, `routes_data`, `views`, `styles`, `assets`, and `core` can produce text snapshots. `env` and `config` are indexed as skipped-sensitive; their bytes are never opened by the capture worker. Generated Rust from core sync appears as a `src/` snapshot on the same scan.

### 4.2 Capture path

1. `dev.rs` settles a change burst with `settle_save_burst` and has `previous` and `settled` stamps. After the action is classified, `live.on_scan` gets a list of changed files: for each lane whose overall hash changed, every key in `new.hashes` that is new or has a different hash from `old.hashes`; deleted keys are included with no new stamp. Keys are normalized as in 4.1. Core files take a parallel entry: `live.on_core_scan` receives the settled before/after `core::Snapshot`; changed `app_up`, `views`, `other`, and `unreadable` entries become `core` files, with text already in memory and no worker file read. The fixed 64-bit hash is computed from that text and keyed the same way.
2. The watcher loop sends this list to a single capture worker thread and continues to build or swap immediately. The worker is never on the swap path.
3. The worker processes changed files in sorted path order. For each `ChangeStamp` file it reads at most `MAX_SNAPSHOT_BYTES + 1` bytes, computes the same fixed 64-bit file hash as `Fingerprint::mix_keyed` (reuse the existing `feed` helper; do not write a second hash), and compares it with the scan stamp. Core files already carry both text and hash from the host, so no file read or second hash check applies. If the hash differs, the file moved again; drop this capture with `stale_stamp` and let the next scan capture the new content. No diff is produced against mixed stamps.
4. It classifies the bytes as deleted, sensitive, large, binary, unreadable, or text. For text it computes `raw_sha256`, applies `redact_text`, computes `stored_len` and the snapshot ID, and stores the text.
5. It computes one diff per changed text file against the previous snapshot for that path. It appends `iron.snapshot` (captured, skipped, or deleted with reason) and `iron.diff` records to the timeline under the scan's `order` window and broadcasts a state frame.
6. At live start, the worker begins a baseline capture for every text file in the capturable lanes (`core` text comes from the startup `core::Snapshot`). Event ingest is available while this runs. Baseline priority is sorted: `core/app.up`, `core/**`, `Cargo.toml`, `routes.iron`, `views/**`, `public/**/*.css`, `public/**`, `src/**`. It stops at the baseline share of the snapshot cap (16 MiB) and records `baseline_truncated` for the rest. A file whose baseline is missing when its first edit is diffed shows "before content unavailable"; the new content is still captured.

Why the second read: `ChangeStamp` already reads every watched file on every scan. Capturing inline would add allocation and redaction work to the 40 ms detection budget on every save. The worker verifies the stamp so a racing save cannot produce a wrong diff.

### 4.3 Admission rules

| Condition | Result | Stored content |
| --- | --- | --- |
| Path is `.env`, `.env.*`, under `config/`, under `.git/`, `.cargo/`, or matches a sensitive key pattern in 8.2 | `skip_sensitive`; `iron.snapshot` has the path and reason only | None. The worker does not open `.env` or `config/**`. |
| File is gone at capture time or existed in `old` and not in `new` | `deleted`; diff is old snapshot to empty | No new snapshot. |
| `lane = env` or `config` | `skip_sensitive` | None. |
| Size > 512 KiB (`CRITICAL_BYTES = 524_288`) | `skip_large`; `diff` is `{ "status": "skipped", "reason": "large", "bytes": n }` | None. |
| First 8192 bytes contain a NUL byte, or bytes are not valid UTF-8 | `skip_binary`; diff says `binary changed` with size when known | None. Known binary extensions (`.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.ico`, `.pdf`, `.zip`, `.gz`, `.wasm`, `.woff`, `.woff2`, `.ttf`, `.otf`, `.mp3`, `.mp4`, `.mov`) use `skip_binary` without a UTF-8 decode attempt. |
| Read fails | `skip_unreadable` | None. |
| Stamp mismatch | `skip_stale`; no timeline event except `iron.warning` | None; next scan retries. |

Deleting a sensitive or skipped file records only the deletion marker. Renaming appears as a deletion plus an addition; Iron does not infer renames.

### 4.4 Diff format

Diff is line text, never an image. One pure function computes it:

```
diff_text(old: Option<&str>, new: Option<&str>, limits: &DiffLimits) -> TextDiff
```

- Normalize `\r\n` and lone `\r` to `\n` for diffing only; keep a `line_endings_changed` flag when CRLF usage changed. Split lines without inventing a trailing empty line; the final newline is compared separately and flagged.
- Use a shortest-edit-script line diff (Myers). Deterministic tie-break: prefer deletions before additions at the same anchor. Context is 3 unchanged lines around each change.
- `TextDiff` shape:

```json
{
  "status": "modified",
  "old_snapshot": "sha256:...",
  "new_snapshot": "sha256:...",
  "additions": 1,
  "deletions": 1,
  "line_endings_changed": false,
  "hunks": [
    {
      "old_start": 5,
      "old_lines": 5,
      "new_start": 5,
      "new_lines": 5,
      "lines": [
        {"op": " ", "text": "  <body>"},
        {"op": "-", "text": "    <h1>Hello from iron</h1>"},
        {"op": "+", "text": "    <h1>Hello from hot reload</h1>"}
      ]
    }
  ],
  "truncated": false
}
```

- `status`: `modified`, `added`, `deleted`, `unchanged`, or `skipped`.
- Limits per file: each side <= 512 KiB (already enforced); at most 4000 input lines per side; at most 2000 output diff lines and 64 KiB of serialized `TextDiff`; at most 200 hunks. If a limit is hit, keep whole hunks until the limit, set `truncated: true`, and append a synthetic context line `… (diff truncated)` that is not part of either file. Inputs over the line limit are treated as binary-like: `skipped`, reason `too_many_lines`, with line counts.
- Limits per step: at most 64 changed files get full diff bodies; at most 64 KiB of diff JSON per step and 8 MiB across the session. Files past the step limit appear with `{ "status": "omitted", "reason": "step_limit", "additions": n, "deletions": n }` if stats are known, else only path and status.
- Highlighting uses `op` and is rendered with DOM text nodes, never `innerHTML`.

### 4.5 Retention and memory caps

All caps are per live-view session and enforced by `iron-live-plan` limit functions before allocation where possible.

| Store | Cap | Eviction |
| --- | --- | --- |
| Snapshot text | 32 MiB total, 2000 snapshot IDs, 512 KiB per file | Least recently used; baseline is ordinary entries. The selected step, compare slots, and open step are pinned. Evicted snapshot IDs stay referenced by diffs, which are already computed. |
| Per-file index entries | 20,000 `(path, stamp)` entries | Oldest stamp entries; only the latest state per path is needed for future diffs. |
| Diff cache | 8 MiB, 64 KiB per step | Oldest step diffs; a step keeps its file list and additions/deletions. |
| Timeline records | 5000 events, 200 steps, 8 MiB of agent text | Oldest closed steps first; open steps pinned. |
| Artifacts (E6) | 8 MiB total, 1 MiB each, 32 artifacts | Oldest artifact; a step keeps the artifact ID and sees "snapshot evicted". |
| Recording (E10) | 64 MiB file cap | Recording stops at the cap and writes a truncated footer. |

When content is evicted, the UI says "snapshot evicted (cap)". It never substitutes a nearby snapshot and labels it as the exact step.

### 4.6 What the code pane shows

- Default selection for a step: the first file in the step's diff list in timeline order; the developer can pick another changed file. A file picker lists all files changed at or before the step, newest first.
- For a changed file: an added/removed line diff, plus a full-file view from the stored snapshot at that step with added lines marked. Deleted files show the removal diff only.
- For a file not changed at the selected step: "Last changed at step N" linking to that step's snapshot, if still stored. The pane does not reconstruct a full tree view; it shows one file at a time.
- The snapshot is content truth. A `file.edit` event with different text is still shown in the agent pane, marked "does not match captured file" when both texts are present and differ. No attempt is made to reconcile them.

## 5. Tying the live app state to a step

### 5.1 Generations and steps

`live.on_status` records host events from the exact JSON of `LiveReload::status_json()`:

- `iron.reload` at the scan/action boundary: `{ "action": "Restart|RoutesData|Reload|Markup|MarkupStyles|Styles", "reason": "...", "paths": [...] }`. Use the action from `iron-dev-plan` or the same inline branch on main.
- `iron.generation` when `generation` advanced: `{ "generation", "reload_session", "change", "mode", "paths", "trace_tag", "build_ms", "step_keys": [...], "file_paths": [...] }`. `reload_session` is copied from the status `session` field. `build_ms` is the status `last_build_ms` value. `step_keys` come from attribution (3.5) and the snapshot files for that scan. For `iron dev` with the proxy, a generation becomes current only when the new child is ready and the proxy switches; `status.success` is the existing point after that.
- `iron.build_failed` when `error` becomes non-null without a new generation: `{ "step_keys", "file_paths", "error" }` with the same capped error text the status carries. `generation` is not advanced.
- `iron.artifact` after E6 capture: `{ "artifact_id", "generation", "page_path", "reason": "captured|skipped|evicted", "detail" }`.

Generation numbers come from `LiveReload`; live view never increments or edits them. Comparisons of generations are valid only inside the same `reload_session` value (the status `session` field), because a new child or host can start a new reload session. A live session can span several reload sessions, so the UI labels reload-session resets.

If the same edit triggers multiple status events (for example `begin` then `success`), only the advance or failure becomes a generation record. `begin`/`building` is shown as the in-progress state on the UI's live tail, not as a step marker.

### 5.2 Marker in the live app

Priority: **Next** (E7). Core E5 has no in-app marker.

The marker uses the existing injected client. No browser extension, separate inspector protocol, or new app-page endpoint is used.

1. `LiveReload` gets `live` through `with_status_extension`. The extension value is:

```json
{
  "schema": 1,
  "revision": 7,
  "mode": "live",
  "selected_step": "claude-code/s1",
  "selected_generation": 4,
  "label": "Step 3 · Edit views/home/index.html.erb"
}
```

`label` is plain text set with `textContent`. `mode` is `"live"` or `"frozen"`. `selected_generation` is null when no step with a generation is selected.

2. During a DOM-patched generation, `live.js` already knows which nodes it replaced or inserted. After the patch commits, it collects up to 8 top-level changed elements for the current generation and computes a selector for each: `#id` when the ID is unique and does not start with `__hotreload`, else a `[data-key="…"]` anchor, else an `nth-of-type` path from `body`. It stores selectors and element references for the last 20 generations in memory.
3. When a status frame selects a generation equal to the current generation and `mode = "live"`, the client draws boxes over the stored elements. If the generation came from a full reload, the prior patch record is gone; the client shows a badge line "Step 3 · generation 4 (page reloaded; element highlight unavailable)" and draws no boxes.
4. The overlay is a fixed-position layer `#__hotreload_live_layer` (`position: fixed; inset: 0; pointer-events: none; z-index` below the error overlay), with one bordered `div.__hotreload_live_box` and a small label per element. It is `aria-hidden="true"`; the UI side panel carries the accessible step text. Boxes reposition on scroll and resize with `requestAnimationFrame`; no target element gets a class, attribute, or child. The layer and its styles use only the existing injected style block, so the style hash changes through the existing hash calculation.
5. Clearing selection, switching to `mode = "frozen"`, or selecting an older generation removes the layer and shows no boxes on the live page. While the developer scrubs, the live view UI hides the live app iframe and shows the frozen artifact; a separately opened app tab clears its overlay and shows a status badge with the selected step label.
6. Status frames arrive on the existing `/__hotreload/events` stream (already CSP-allowed). Selection changes use the new `LiveReload::notify_live_state()`, which calls the existing private `broadcast(&status)` without `publish`, so the 64-entry trace ring is not touched. A browser reconnect gets the current status first, including the current `live` object.
7. Timing in the badge uses measured values only: E7 adds `reload_ms` measured from the client's existing `hotreload:progress` read start to swap end, and reads `last_build_ms` from status. The badge reads "Reload 6.7 ms · rebuild 400 ms" only when both values exist for that generation. No hardcoded sample numbers appear in UI code.
8. If the app page is opened before the live view or without it, the badge shows generation only. The marker feature does not inject anything into JSON, non-HTML, CSP-excluded, or over-limit responses; it shares the existing eligibility rules.

If the live status frame and a full reload race, the new page requests the current status and shows the badge fallback. This is expected, not an error.

### 5.3 Frozen artifacts and scrubbed steps

Priority: **Next** (E6). Core E5 can show a link or iframe of the live app but has no past app state.

- **Page selection**: the UI defaults to `/`. `POST /__live/page` sets one path for the session. Changing it captures the current generation for the new path immediately and captures later generations. One page path per session is enough for v1; multiple tabs are a later change.
- **Capture trigger**: after `iron.generation` is recorded and the live host is idle, the artifact worker fetches the selected path through the URL the proxy prints (default `http://127.0.0.1:3000`; if `HOST` changes the bind, that host and port). Requests are serialized, queued to 32, and each has a 1500 ms timeout. A newer generation does not cancel an in-flight capture; captures are taken in generation order.
- **Eligibility**: fetch only for GET on a path that passes `capture_path_allowed` (8.2). Skip when the generation's `paths` is non-empty and `hotreload_axum::decisions::route_matches(page_path, pattern)` is false for every pattern. Skip `build_failed` and `artifact_unchanged` events. A generation that did not refresh the selected page leaves the page's last artifact in place; a step that did not change the page says "page unchanged at this step".
- **Request**: a fresh HTTP client with no browser cookies, no `Authorization`, no `Referer`, no query string, redirects disabled, `Accept: text/html`, response body capped at 1 MiB. The capture must be 200 and `Content-Type: text/html`.
- **Generation check**: `LiveReload` injects its client script tag with `data-hr-generation="<N>"`. The worker parses that stamp. If it differs from the target generation, discard with reason `stale_capture`; this catches the race where the next generation already published. There is no second generation protocol.
- **Sanitized bundle** (new pure `iron-live-plan::sanitize`): input is the fetched HTML; output is `{ "id", "generation", "page_path", "title", "html", "css", "styles_omitted", "captured_ms" }` under 1 MiB.
  - Remove all `__hotreload` script/style/badge/overlay nodes and comments.
  - Keep an allowlist of structural and text tags: `html`, `head`, `body`, `main`, `header`, `footer`, `nav`, `section`, `article`, `aside`, `div`, `span`, `p`, `h1`–`h6`, `ul`, `ol`, `li`, `dl`, `dt`, `dd`, `table`, `thead`, `tbody`, `tfoot`, `tr`, `th`, `td`, `caption`, `blockquote`, `pre`, `code`, `strong`, `em`, `b`, `i`, `u`, `s`, `small`, `hr`, `br`, `figure`, `figcaption`, and inert forms (`form`, `label`, `fieldset`, `legend`, `input`, `button`, `select`, `option`, `textarea`).
  - Drop with their contents: `script`, `style`, `link`, `meta`, `base`, `iframe`, `object`, `embed`, `svg`, `math`, `template`, `noscript`, `audio`, `video`, `source`, `track`, `canvas`.
  - Allowed attributes: `class`, `id` (rewritten with prefix `f-` when it collides with a live-view ID), `title`, `role`, `aria-*`, `data-key`, `colspan`, `rowspan`, `alt`, `type` on `ol`, `disabled`, `checked` never kept. Drop all `on*` attributes, `style`, `href`, `src`, `srcset`, `action`, `method`, `formaction`, `poster`, `target`, `name`, and any `value` on inputs. Form controls are forced `disabled`; textarea text and select options are cleared. This removes CSRF tokens, typed values, and saved password fields.
  - Collect same-origin `<link rel="stylesheet">` URLs from the original page (at most 4, path-only, no query, no external origin) and fetch each through the proxy with the same fresh client and a 256 KiB cap. Run CSS through `sanitize_css`: remove every `@import` rule and replace every `url(...)` token with `none`. Drop `<style>` blocks from the app HTML and put all surviving CSS into one `<style>` in the bundle. Do not capture images, fonts, or scripts; `<img>` is replaced by a plain `div` with its `alt` text as a placeholder, and CSS background URLs are already removed.
  - No raw fetched HTML, headers, cookies, form values, or meta tags are stored. The bundle is built once; artifacts are served only from the stored bundle.
- **Serving**: `GET /__live/artifact/<id>` returns the bundle as one HTML document with `Content-Security-Policy: default-src 'none'; style-src 'sha256-<hash of the single style>'; img-src data:; base-uri 'none'; form-action 'none'; frame-src 'none'; object-src 'none'` and `Cache-Control: no-store`. The UI embeds it in `<iframe sandbox="" referrerpolicy="no-referrer" src="/__live/artifact/<id>">`. No allow-scripts, allow-same-origin, allow-forms, or allow-popups.
- **UI behavior**: selecting step S shows S's artifact if present. If S has no artifact but an earlier step has one, show that earlier artifact with a banner outside the iframe, drawn by the live view UI: "Frozen snapshot from step 7 (generation 3). Step 8 has no app capture: build failed." If none exists, show an empty state and the link to the live app. The UI side panel always names the selected step, changed files, and route when known. Returning to the live tail hides the artifact iframe and restores the live app iframe.
- **Auth/mail pages**: no cookies are sent, so a login-protected page returns a redirect or 401 and is not captured (`reason: "not_html"` or `"status"`). This is deliberate. The live app iframe, using the developer's browser session, still works normally. Paths with query strings and token-like auth paths are never fetched for capture (8.2).

### 5.4 Step marker summary

| Selected step state | App pane | Marker |
| --- | --- | --- |
| Live tail, latest generation | Live app iframe or separate window | Boxes on elements changed by the current DOM patch; badge fallback after a full reload. |
| Live tail, build in progress | Last live app generation | No new boxes; "building" badge from existing client. |
| Past step, artifact exists | Frozen artifact iframe | No script; banner names step, generation, and page. Side-panel line names changed route/file. |
| Past step, no artifact, earlier artifact exists | Last earlier frozen artifact | Banner says which step/generation is shown and why the selected step has none. |
| Past step, no artifact at all | Empty state | Link to live app; text reason. |
| Live app in a separate tab while scrubbed | Live page at current generation | Overlay cleared; status badge shows the selected step label. |

### 5.5 What hot reload can and cannot reconstruct

Can do:

- Show the current live app and mark elements changed by the latest DOM patch.
- Show the sanitized HTML and CSS of the selected page captured at a generation, with form values removed.
- Tie each generation and artifact to steps using the real host timeline, status fields, and trace tags.
- Keep the old generation serving when a build fails; the failed step still has its code diff and has no new artifact.

Cannot do, and must not claim:

- Re-run an old Rust binary, old WASM, old handler, or old database transaction. `iron dev` drops the old generation after swap; `LiveReload` holds only current status and 64 trace events.
- Recreate in-page JavaScript state, form input, scroll position, focus, open dialogs, or client-side route history from a past step. Frozen artifacts have no scripts.
- Recreate a DOM-patch history for a step after a full reload; only the badge fallback is available.
- Capture pages behind login without the developer's cookies, or replay POST results, downloads, streamed responses, SSE UI, WebSockets, or canvas/WebGL pixels.
- Guarantee that the captured artifact is pixel-identical to the browser. Images, fonts, and scripts are omitted; CSS URLs are removed; form controls are disabled.
- Correlate using producer wall clocks. Only host receipt order and host time are shared.

## 6. Advanced features

### 6.1 Timeline scrubbing and step replay — Next (E8)

- A horizontal timeline spans the session with markers for steps, file changes, generations, failed builds, tests, and artifacts. The agent list, code pane, and app pane all read the selected `step_key`.
- Controls: click a marker or step row; previous/next step buttons; Left/Right arrow keys when focus is not in a text field; a "Live" button; a "Follow" toggle. Scrolling the timeline only changes the visible window; it does not select a step.
- While scrubbed, new events do not move the selection. A pill shows "N new steps" and "Return to live". Selecting Live jumps to the newest step and resumes following.
- Auto-play ("Replay steps") advances one step every 1500 ms with pause and speed 0.5x/1x/2x. It is visual replay only: it switches stored code, cards, and artifacts; it never touches the running app or agent.
- App behavior follows 5.3 and 5.4; the live iframe is hidden when an artifact is shown. The timeline selection stores `{mode: "live"|"step", step_key}` and is pure logic in `iron-live-plan::select`.
- Done proof: reducer tests for selection, clamping, and new-event behavior; gate script selects step 1, sees frozen banner and diff, then selects Live and sees the live pane.

### 6.2 Change heat map and node graph — Later (E15)

- **Heat map**: a project tree in the code pane colors files by how many steps touched them in the session, with a step-range filter. Counts come from captured snapshots and recorded `file.edit` events; skipped files are shown in a separate "not captured" style. Clicking a file selects its newest step. No color without observed data.
- **Impact graph**: nodes are files, static routes, views, and the app crate; edges are only observed or statically derived facts:
  - view file → route, using the existing static scan behind `dev.rs::changed_view_paths` (`src/routes.rs` plus `routes.iron`), which already produces GET route patterns for `views/<controller>/<action>` files;
  - route → controller/handler file when the same static scan or an explicit route table entry gives it;
  - file → app crate by the single-package app root; workspace crate membership comes later only if a manifest reader exists;
  - step → files from snapshots; generation → routes from `status.paths`.
- Iron has no component registry. Views are nodes only when a file maps to a conventional view; partials, layouts, and unmodelled constructs get file nodes with "route unknown". The graph marks derived edges as dashed and observed edges as solid.
- Clicking a node filters the timeline to steps touching it. No force layout is required; a layered list/table is acceptable for v1 of this feature.
- Done proof: pure mapping tests for route/view/file links with fixtures covering layouts, partials, and unmodelled routes; UI reducer test shows filter selects only matching steps.

### 6.3 Live test and check results next to the diff — Next (E9)

- `test.result` events appear as badges on their step, on the timeline, and in a checks panel beside the diff: lane, suite, pass/fail/skip, counts, duration, and up to 20 failures with file/line links to the code pane.
- Results are only what a wrapper reports. Iron does not run tests, watch test files, or infer a pass from a build. `build_ms` and build success are separate from test status.
- A failing result after a step adds a red marker on that step's diff. A `command.end` with non-zero exit and no matching `test.result` appears as "command failed" in the agent pane, not as a test result.
- Done proof: schema and UI tests with pass, fail, skip, late result, and command failure; gate fixture posts a failing test and the checks panel shows its name and line.

### 6.4 Time-travel compare of two steps — Later (E16)

- Two pins A and B selected from the timeline. Compare view shows:
  - code: a unified diff between the snapshot of each file at A (state just before A's changes is not reconstructed; compare uses the changed file at or before A vs at or before B, or A's after-state vs B's after-state, with the exact rule printed in the header). To avoid ambiguity the first version compares **post-step snapshots**: for each file, the snapshot captured at A if present, otherwise the last snapshot at or before A; same for B.
  - app: A's artifact and B's artifact side by side in sandboxed iframes, or a banner for a missing/evicted artifact;
  - checks: test totals and statuses at A and B, new failures, fixed failures;
  - generations: generation numbers, `build_ms`, `paths`, and change type for each side.
- Compare never shows a screenshot diff. Pure `compare(a, b)` returns empty result for identical steps.
- Done proof: spec tests for added, deleted, modified, skipped, evicted, and identical inputs; UI test renders A=A with "no differences"; gate compares two fixture steps.

### 6.5 Opt-in shareable session recording — Next (E10)

- Recording is off by default. It starts only with `iron dev --live-view --live-record <path>` at launch, or when the developer clicks Record in the live UI. A UI recording writes `.iron/live/live-<live_session>.ironlive.ndjson` inside the app; the directory is created on demand and an existing file is never overwritten. There is no background recording and no upload.
- File: UTF-8 NDJSON, one JSON record per line, extension `.ironlive.ndjson`. `--live-record <path>` uses `create_new`, so it fails if the file exists. The CLI and UI print the absolute path and "Recording is on. This file contains source diffs and agent messages."
- Record types, in append order:

| `record` | Fields |
| --- | --- |
| `header` | `schema: 1`, `created_unix_ms`, `iron_version`, `app_name`, `live_session`, `redaction: "v1"`, caps. No token, no paths outside the app, no environment values. |
| `event` | The host timeline record exactly as served (`order`, `t_ms`, `kind`, `agent_id`, `step_key`, `late`, `data`, `source_ts_ms`, `gap_count`). |
| `snapshot` | `order`, `id`, `path`, `stamp`, `lane`, `redacted`, `text` (the stored redacted text; only for captured text snapshots). |
| `diff` | `order`, `step_key`, `path`, `diff` (the capped `TextDiff`). |
| `artifact` | `order`, and the sanitized artifact bundle (which includes its `id`, `generation`, and `page_path`). |
| `footer` | `complete: true`, counts, `truncated: bool`, `sha256` hex of all bytes before the footer line. |

- Every line is flushed after write. If the process stops without a footer (crash or Ctrl+C), the loader accepts complete lines, discards a partial last line, verifies ordering, and marks the recording `incomplete`. A footer, when present, validates the checksum; a mismatch rejects the file.
- Size cap 64 MiB; 2 KiB is reserved for the footer. When the next record would exceed the cap, recording writes `footer` with `truncated: true` and stops; the UI shows "recording stopped at cap".
- Snapshots, events, and artifacts are already redacted and sanitized at ingest. The recorder writes no new raw content. Sensitive files have no snapshot record, only their event marker.
- Replay: `iron dev --live-replay <file>` (or opening the file in the UI, E10) loads the file into the same in-memory timeline model without a running app, proxy, or Cargo manifest check. It supports the same scrubbing, code, cards, and frozen artifacts. Replay mode is read-only.
- Sharing is manual file copy. No share link, account, server upload, or telemetry exists.
- Done proof: writer→loader round trip of a fixture session with two agents, a skipped file, an artifact, and a failed build; corruption, checksum mismatch, wrong schema, and truncated last line cases; a secret-corpus session produces no secret bytes anywhere in the file; cap test.

### 6.6 Multi-agent or multi-chat view — Later (E17)

- The feed schema supports several `agent_id` values from day one. Each agent has its own lane, title, steps, and open step; `order` and `t_ms` stay global. A generation lists all contributing step keys, so one edit burst with two agents appears on both relevant steps.
- UI later: lanes per agent, a filter "All agents" or one agent, and step rows tagged with the agent name and color. Clicking a lane filters the step list; the timeline still shows global generation and test markers.
- Iron does not lock files, assign work, reconcile conflicting edits, or decide which agent is correct. If two agents write the same file, each scan captures the real resulting bytes from disk; the diff belongs to the steps attributed by 3.5, and a warning shows when two agents edited the same path within 2 s.
- Done proof: fixture with two interleaved agents and one shared file; reducer tests for filtering and stable selection; generation attribution test lists both steps when the scan window overlaps both.

## 7. Learning features

All learning text is built locally from recorded facts: diffs, captured messages, and reported checks. Iron does not call an AI model, embed a model, or send session data anywhere. "Why" comes from the agent's own message; if there is none, the card says so.

### 7.1 "What changed and why" cards and session lesson log — Next (E11)

Each step gets one card, generated by a pure function `what_changed_card(step, diffs, events, checks, caps) -> Card`.

Card fields:

| Field | Source |
| --- | --- |
| `title` | Step title, or the first changed file's verb: "Edit `views/home/index.html.erb`". |
| `what` | Facts from diffs: number of files, `+additions/-deletions`, and one line per file with path, status, and up to 3 changed symbol-free descriptors: line ranges from hunks. Example: "2 files, +14 / -3 lines. `views/home/index.html.erb`: lines 5–9 changed; `public/app.css`: line 12 changed." |
| `why` | First assistant `message` in the step, redacted, capped at 240 characters. If none: "No agent message in this step." Never infer intent from code. |
| `result` | Generation data if present ("build passed, generation 4, rebuild 412 ms"), checks ("1 test passed, 0 failed"), or failure text from `iron.build_failed`. Missing data is omitted, not guessed. |
| `links` | `step_key`, file paths, generation, run IDs. |

Rules: cards contain only fields with evidence; no adjectives such as "cleanly" or "correctly"; redaction already applied; caps enforced by `iron-live-plan`; HTML rendered with text nodes.

Session lesson log: the ordered list of cards for the session, with generation/test markers. The developer can expand each card and jump to its step. Exporting the log (button) writes a Markdown file through the browser download or a chosen path; no automatic writes. Export format follows `specs/*.md` header style: `# Session lesson log — <date>`, metadata lines (`Status`, `Session`, `Steps`, `App`), then one `## Step N — title` section per card plus code fences for diffs when "include diff" is checked.

Done proof: spec tests with message, no message, redacted message, failed build, passing test, and huge diff; mutation tests for "no claim without evidence"; UI reducer test; gate fixture shows a card matching the fixture facts.

### 7.2 Lesson store built from real sessions — Later (E13)

There is no lesson store in the repo today. The nearest existing formats are the spec headers in `specs/*.md` and the compact cards in `CORE_STUDIO_2.md`; `tools/iron-core/BOARD.md` lists the related idea "Generate lessons from execution" (H14) but has no store or schema. This feature creates a small file store; it does not invent a database or reuse a nonexistent lesson format.

Store:

- Default location `.iron/lessons/<slug>.md`, one Markdown file per lesson, slug `[a-z0-9][a-z0-9-]{2,63}`. No index file; listing reads the directory. A project decides whether `.iron/lessons/` is committed; the default local store is safe to keep untracked.
- A lesson can be saved only from a recorded or live session step range with explicit user action ("Save lesson"). Auto-saving every session is forbidden.
- A lesson requires proof: a `test.result` with `status = "pass"` (lane `test` or `check`) whose `order` is after the fix or pattern step, or an explicit `build` pass for a compile-error lesson. If no passing result exists, Save is disabled with "Needs a passing test or check in a later step". The `proof` section is mandatory; unproven lessons are not stored.
- Lesson record fields: `id` (slug), `created` date, `kind` (`mistake` or `pattern`), `title`, `rule` (one sentence the user writes or edits), `symptom`, `cause`, `before` (snapshot excerpt/diff at the start step), `after` (snapshot excerpt/diff at the end step), `proof` (lane, suite, status, command, duration, step), `files`, `tags`, `source` (`live_session`, start/end steps, commit if available), `verified_at` date.
- The store never contains raw `.env`/`config` content, tokens, or unredacted text; it reuses stored redacted snapshots. Saving a lesson copies only the selected excerpts, not whole files beyond the cap.

Next-agent access: a new CLI subcommand, `iron live lessons [--for <tag>] [--limit N]` (new, E13), prints the stored lesson cards as Markdown in a stable order (newest first, cap 20) for a wrapper to put into the next agent's prompt. Lessons are also plain files any agent can read. The command reads `.iron/lessons/` only, has no network access, and does not call an agent.

Done proof: save refused without proof; saved fixture has all mandatory sections and matches the golden Markdown; CLI prints only the selected tag and respects the limit; a secret-corpus session produces no lesson with secret text; changing the lesson file to remove a required section makes the loader reject it with a clear error.

### 7.3 Insight hints in the UI — Next (E9)

Insights are deterministic rules over observed timeline records. Each hint carries `{ "code", "step_key", "text", "evidence_orders": [...] }`. A hint with no evidence record is not emitted. Thresholds are constants in `iron-live-plan`; tests pin them.

| Code | Rule | Example text |
| --- | --- | --- |
| `build_broken` | A step has `iron.build_failed`, and a previous generation in the session existed. | "This edit broke the build at step 12. The previous generation is still serving." |
| `tests_broken` | A step has a failing `test.result`, and the most recent earlier `test.result` for the same suite and lane passed. | "Step 12 broke tests in `app`: 2 failed, previously passing." |
| `slow_rebuild` | A step's `build_ms` is at least 200 ms and at least 2x the median `build_ms` of earlier passing generations in the session (minimum 3 samples). | "Rebuild at step 12 took 400 ms, 2.5x this session's median." |
| `reload_vs_rebuild` | The browser badge has `reload_ms` for a generation and status has `last_build_ms`. Shown in the app badge and mirrored in the step card. | "Reload took 6.7 ms; the rebuild took 400 ms." |
| `unseen_edit` | A snapshot or `file.edit` exists for a path that is not ignored, and no generation or failure has arrived 5000 ms later while the dev loop is idle. | "This edit has not reached the app after 5 s." |
| `no_check` | A step with code edits ended and has no `test.result` or `check` result with that `command_id` or in the step. | "No test or check was reported for this step." |
| `same_file_repeat_failure` | Two consecutive `build_failed` records cite overlapping files or the same snapshot path. | "The same file broke the build twice; inspect before the next edit." |

The sample values 6.7 ms and 400 ms are illustrative strings; UI code substitutes measured values and omits the hint if a value is missing. `unseen_edit` is the only time-based rule and takes `now_ms` as an explicit argument so it stays pure.

Done proof: one positive and one negative fixture per rule; the 6.7/400 example produces exact text only from evidence; no hint is emitted after snapshot eviction; UI test shows evidence links.

### 7.4 Newcomer replay with the agent hidden — Later (E14)

A presentation mode over a recording or a finished live session. It is separate from scrubbing:

- The agent pane is hidden, including prompts, tool calls, and raw messages. Only the code pane, the plain "what changed and why" card, checks, and the app artifact are shown.
- Navigation: Back, Next, Play/Pause, and a step counter. Auto-play uses the card's `t_ms` gaps clamped to 800–4000 ms. The mode starts at step 1 and does not auto-select the live tail.
- The teacher can mark a step as a checkpoint (in memory or exported with the recording); no code execution, no agent, no editing.
- A finished recording is the natural input; a live session can enter the mode only when the developer pauses following and chooses "Present". The running app is never controlled.
- Done proof: reducer tests for start/next/back/end/clamp; UI test confirms no agent-pane node or agent text in the DOM; gate opens a three-step fixture recording and walks it with Next.

### 7.5 "Prompt and teach" Markdown export — Later (E13)

Flow from a live session or recording:

1. The developer opens "Prompt and teach" from the session or a selected step range, or from a saved lesson.
2. A form opens prefilled by `build_lesson_card`: title, kind (`mistake`/`pattern`), one-line rule, start and end step, and the proof selector listing passing checks after the end step. The user must pick a proof; Save is disabled otherwise.
3. Preview shows the exact Markdown. The user can edit text fields. Code excerpts come from stored snapshots and are read-only except for choosing context lines (3, 10, or 30).
4. "Copy Markdown" copies the card as a prompt for the next agent run. "Export to docs" writes `docs/lessons/<slug>.md` only after an explicit Save path choice; it refuses to overwrite an existing file. It does not commit.
5. The exported card uses the repo's plain Markdown style (no YAML front matter), matching the metadata lines of `specs/*.md` and the short sections of `CORE_STUDIO_2.md`:

````markdown
# Lesson — Keep the home title in the template

Status: verified 2026-12-30
Kind: pattern
Files: views/home/index.html.erb
Source: live session <live_session>, steps 2–3

## What happened

One or two factual sentences from the card: what changed and why.

## Pattern

The one-sentence rule to reuse.

## Before

```erb
<h1 id="demo-title">Hello from iron</h1>
```

## After

```erb
<h1 id="demo-title">Hello from hot reload</h1>
```

## Proof

- Check: `cargo test --quiet` (suite `app`), pass, 3 passed, 0 failed, step 3.
- Generation 4 built in 412 ms.

## Use it next time

The rule again, or the prompt line to paste into the next agent run.
````

Snapshot excerpts in the card obey the same 512 KiB file cap and 64 KiB excerpt cap, and are already redacted. If the selected proof is later removed from the store, the card keeps the recorded proof line and a `Source steps evicted` note; it does not silently drop the claim.

Done proof: Markdown golden tests for `mistake` and `pattern`; proof mandatory; export refuses overwrite; exported file renders as plain Markdown; no agent/model call happens; lesson save and next-agent listing read it back.

## 8. Constraints, security, and risks

### 8.1 Loopback, HTTP guard, and CSP

- All new HTTP routes bind `127.0.0.1` only and call `dev::mcp::host_allowed` on every request. This is the existing HTTP guard; do not write a second Host parser. `Origin` must be absent or the exact live origin. No CORS headers. POSTs need the per-run token. This blocks DNS-rebinding pages and stops other local processes from posting events unless they know the token. Read routes rely on loopback Host, no CORS, and same-origin browser rules; a local process that can connect to loopback can still read them, as with the MCP bridge.
- New routes are not added to `LiveReload::wrap`, the refresh proxy, or the MCP bridge. The feed is writable and must stay off any listener that can bind a non-loopback address. If a future change adds a token to `LiveReload`, it still does not belong on the proxy.
- Live view UI CSP: `default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-src <app origin> 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; object-src 'none'; frame-ancestors 'none'`. `app.js` and `app.css` are external files; no inline script or style, no `unsafe-inline`, no wildcards. `frame-src` lists only the configured app origin for the live iframe and `'self'` for frozen artifacts.
- App-page CSP: the marker layer rides the already allowed `/__hotreload/events` connection and adds no allowlist entry. It changes only hashed `live.js` and `live.css`, so the existing `hotreload-csp` hash update applies. A design that needs a new connect path for app pages is rejected. This keeps the strict policy tests (`no unsafe-inline`, no wildcard) meaningful.
- Frozen artifacts get their own CSP with one style hash and no script source, as in 5.3, inside a fully sandboxed iframe.
- Do not use the existing `trace` or `report` endpoints for live view data. `TraceRing` is capped at 64 and must stay small; `last_reload` is browser report state.

### 8.2 Secrets, `.env`, and redaction

Live view never stores, displays, or records content from:

- `.env`, `.env.*`, anything under `config/`, `.git/`, `.cargo/`, `.iron/live/`;
- basenames `id_rsa*`, `id_ed25519*`, `id_ecdsa*`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.jks`, `*.keystore`, `*.kdbx`, `.npmrc`, `.netrc`, `.git-credentials`, `credentials*`, `secrets*`, `*.secret`.

`ChangeStamp::scan` still reads `.env` and `config/**` to compute restart fingerprints, as it does today. That existing watcher path is unchanged. The live-view handoff receives only changed paths and 64-bit hashes; the snapshot worker, artifact worker, redactor, and recorder never receive those bytes.

For those paths, `file.edit` events may keep the path, operation, and line range, but `old_text` and `new_text` become `null` with `redacted: true`. `command.end.output_tail`, `test.result` failure messages, messages, and prompts pass through `redact_text` before schema truncation. `file.read` has no content field.

`redact_text` is a pure function in `iron-live-plan::redact` and applies, in order, to each line:

1. Quoted or bare key forms for keys (case-insensitive): `password`, `passwd`, `pwd`, `secret`, `client_secret`, `token`, `access_token`, `refresh_token`, `id_token`, `api_key`, `apikey`, `private_key`, `authorization`, `cookie`, `set-cookie`, `session_id`, `csrf`, `authenticity_token`, `otp`, `totp`, `recovery_code`. When the key is followed by `:` or `=` (optional spaces and optional opening quote), replace the value through the closing quote or the end of the line with `[REDACTED]`.
2. `Bearer <token>` and `Basic <token>` become `Bearer [REDACTED]` and `Basic [REDACTED]`.
3. URL userinfo `scheme://user:pass@host` becomes `scheme://[REDACTED]@host`; any `?query` in a URL becomes `?[REDACTED]`.
4. For source snapshots, run the same function on the decoded text before storing. Keep the flag `redacted`; `raw_sha256` is computed before redaction and `id` after. A source line that matches is changed in the displayed code and diff too. This may redact harmless code that uses a variable named `token`; that is accepted in exchange for not guessing.

Additional rules:

- Snapshot capture checks the sensitive path list before opening a file. It never reads `.env` or `config/**` for content, even though `ChangeStamp` fingerprints them for restart detection.
- Artifacts: see 5.3. No cookies, no `Authorization`, no query strings, no redirect following, no input values, no meta tags, no scripts, no external images/fonts. The page path must pass `capture_path_allowed(path)`: reject any `?` or `#`; reject path segments `reset`, `confirm`, `confirmation`, `unlock`, `magic`, `invite`, `verify`, `token`, `recovery` when followed by any further segment (the following segment is treated as a capability token); reject percent-encoded `?`, `#`, `//`, and `..`. `/auth/password/forgot` remains capturable; `/auth/password/reset/<token>` and `/auth/confirm/<token>` are rejected. Login-protected captures simply fail without cookies.
- Token/CSRF values embedded in server-rendered forms are removed by stripping input values and meta tags, and by the artifact CSP forbidding network loads.
- Redaction is best-effort pattern matching, not a formal secret scanner. Tests include a secret corpus built from the key list, URL forms, bearer strings, auth/mail form HTML, and `.env`/`config` paths. A miss must still hit the path and form defenses for known locations.
- The UI shows a redaction notice on any changed line: "redacted". No "show original" option exists because the original is never kept.

### 8.3 Dev-only build boundary

- New pure crate `crates/iron-live-plan` is `publish = false`, workspace-internal, no I/O, no clock, no environment access. It depends on `serde`/`serde_json` only if needed; no HTTP stack.
- `iron-cli` gets a Cargo feature `live-view`, enabled in `default` for the CLI package only. `dev::live` and the `iron-live-plan` dependency are behind `#[cfg(feature = "live-view")]`. `iron dev` without the feature keeps today's flags; `--live-view` reports "this iron binary was built without live view". A release build of a generated app does not depend on `iron-cli` or `iron-live-plan`.
- `hotreload-axum` marker code is client-side text in `live.js`/`live.css` and one no-op method used only by `LiveReload`. No production framework crate, protocol crate, or generated app changes. If a project does not inject the client, the bytes are never sent.
- `crates/hotreload-csp` allowlist constants do not change.
- No new database, service, account, or dependency from the network. The live server uses `axum`, `tokio`, `serde_json`, and `sha2`, all already dependencies of `iron-cli` on the base. HTML and CSS sanitization are written as pure functions in `iron-live-plan` with tests; no parser dependency is added unless a later card explicitly justifies it.

### 8.4 Contracts, spec tests, and Kani

Pure logic goes in `crates/iron-live-plan`, following the pattern of `hotreload-axum/src/decisions.rs` and the open pure crates:

- Every public function has a doc comment with `Contract` (`Requires`, `Ensures`, `Panics: never`, `Effects: none`, `Termination`) and is exported from `src/lib.rs`.
- `tests/spec.rs` covers every contract clause with table-driven cases. `tests/contract_mutations.rs` mutates one rule at a time (caps, path rules, order, thresholds) and asserts that at least one spec case fails, so a missing test is visible. Shared JSON case files are used where JS and Rust must agree on display rules.
- Kani harnesses live in `verification/kani/src/live_view_proofs.rs` (new, included from `verification/kani/src/lib.rs` under `#[cfg(kani)]`), matching the existing `dev_plan_proofs.rs`, `live_plan.rs`, and `html_proofs.rs` pattern. Harnesses use bounded symbolic inputs and cover:
  - event caps and truncation: stored text length never exceeds its cap and truncation is flagged;
  - path and range validation: accepted paths are relative, contain no traversal or NUL, and rejected kinds never reach storage;
  - capture-path policy: query strings and token-like auth paths are never capturable; sensitive paths never produce content decisions;
  - snapshot admission: binary, large, and sensitive inputs always yield a skip and never a stored size above 512 KiB;
  - diff bounds: for bounded line inputs, every op is one of space/plus/minus, output lines and hunks stay within limits, and a truncated flag is set when the limit is reached;
  - selection and attribution: selected step is always in range or the live tail, incrementing host order never selects a past step while following, and attribution never includes a step with no matching path or time overlap;
  - compare and insights: `compare(a, a)` is empty, and every emitted insight has at least one evidence order;
  - sanitizer allowlist: for bounded tag and attribute names, emitted tags and attributes are in the allowlist and no `on*`, `href`, `src`, or `value` attribute survives.
- Sanitizer and redactor also get property/fuzz tests with XSS and secret corpora; Kani covers the allowlist predicates, not full HTML parsing. The JS marker and UI reducer tests run under Bun; DOM code is covered by the browser gate.
- `TESTING.md` gets a short "Agent live view" section with commands, Kani harness names, and the browser gate command.

### 8.5 Windows and Linux

- Bind IPv4 `127.0.0.1` on both systems using the same `StdTcpListener` then Tokio listener pattern as `mcp.rs`. Do not bind `[::1]` or a dual-stack wildcard. The Host guard still accepts `localhost` and `[::1]` names because it is the shared MCP predicate; traffic arrives only over IPv4 loopback.
- The live server, capture worker, and recording writer are OS-neutral Rust and Tokio. Feed producers use plain HTTP, so no named pipes or platform IPC.
- Normalize paths with `/` in host records and snapshots. Compare paths case-sensitively in snapshots, matching the existing watcher, even on Windows; a case-only rename appears as delete plus add.
- Watcher timing differs: `WindowsWatch` wakes on native changes; Linux uses the 40 ms scan loop. Attribution and snapshot capture depend only on the settled scan and host time, so both are correct; Linux markers can lag by up to one poll. Say so in `HOT_RELOAD.md`'s sibling docs rather than claiming equal latency.
- File reading uses shared read access. No file locks are held. `ChangeStamp` and the capture worker must treat a Windows sharing violation as `skip_unreadable` or `skip_stale`, never a crash.
- CI runs pure tests, CLI integration tests, Bun client/UI tests, and Kani on Linux. Windows runs the same Rust and Bun tests plus the browser gate; Kani is Linux-only, with the normal Windows workspace build compiling the stubbed `verification/kani` crate. The spec does not assume `cargo kani` works on Windows.
- Browser standards used by the marker and UI (`EventSource`, `iframe sandbox`, `ResizeObserver`, `requestAnimationFrame`) exist in current Chromium, Firefox, and WebKit. The gate runs Chromium by default and the existing browser gate's multi-browser mode before release. Feature-detect `ResizeObserver`/`requestAnimationFrame` in `live.js` so the fake DOM tests still pass.

### 8.6 Risks and mitigations

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Capture work slows reloads | Hot reload misses its 270 ms budget | Worker thread, changed-path list only, stamp-verified reads, no diff or HTTP on the watcher path. E12 measures on/off. If capture cannot keep up, the live view drops old captures, not reload work. |
| Secret slips into event text or source | Leak in UI or recording | Sensitive paths never opened; key/URL/bearer redactor; artifacts strip forms/meta/queries/cookies; recordings store only post-redaction data; corpus tests. Document that pattern redaction is not perfect. |
| Frozen artifact sanitizer misses active content | XSS or data leak in replay | Allowlist rather than blocklist, scripts/styles/links dropped, CSS URLs removed, separate CSP with no script allowance, `sandbox=""`, no network sources, XSS corpus, no raw HTML kept. |
| Race between build and artifact fetch | Artifact shows wrong generation | Validate injected `data-hr-generation`; discard mismatch. Serial queue in generation order. |
| Full reload loses changed-element selectors | Marker missing after asset or restart edits | Show badge fallback and side-panel line; never fake a selector. |
| Old snapshot or artifact evicted | Scrub shows incomplete history | Pinned selection; explicit "evicted" labels; never show a nearby snapshot as exact; recording is the opt-in way to keep a bounded full copy. |
| Live server exposed through DNS rebinding or CORS | Local data read or feed written by a web page | Loopback-only bind, shared `host_allowed`, Origin check, per-run token on POST, no CORS, strict CSP, sandboxed artifacts. |
| App page is behind login or uses tokens in URLs | Capture captures login form or token page | No cookies for capture, no redirects, query refused, token-like auth path segments refused. The live iframe still uses the browser session. |
| App refuses to render in an iframe (`X-Frame-Options` or `frame-ancestors`) | App pane is blank | The live view always shows an "Open app" link and a short hint beside the frame; page capture and code panes still work. |
| Marker layer disturbs app DOM or breaks client tests | UI regression in hot reload | Marker layer is separate, pointer-events none, no target mutation, goal only; Bun client/fuzz tests and browser gate required for E7. |
| Two agents write the same file | Wrong attribution | Timeline attributes by paths and scan window; same-path warning; Iron makes no conflict-resolution claim. |
| Producer clock skew or lost events | Gaps or confusion | Host order and host time are authoritative; `seq` gaps counted; duplicates idempotent; stale sequence rejected. |
| `iron dev` exits without graceful shutdown | Recording has no footer | Append-only lines flush each record; loader accepts complete lines as incomplete; checksum validates only when footer exists. |
| Scope growth | Feature becomes a debugger or cloud product | Priorities and v1 non-goals in section 9 are binding; no code execution, no model calls, no upload, no DB. |

## 9. Delivery plan

Cards are single chat-sized pieces. "Done" means the listed proof passes and no existing gate regresses. Sizes are rough: S one small chat, M one chat, L one long chat or two halves if noted.

### 9.1 Wave 0 — Core v1 (E1–E5)

The first useful slice is E1, E2, E4, and E5 with E3 as the host. At the end, `iron dev --live-view` shows a loopback page that lists the newest agent step, the captured diff for its files, and a link or iframe of the live app. No scrubber, marker, frozen artifact, or recording yet.

| Card | Size | Owns (new paths marked new) | What ships | Done proof |
| --- | --- | --- | --- | --- |
| **E1 Event schema and pure validation** | M | new `crates/iron-live-plan/{Cargo.toml,src/lib.rs,src/event.rs,src/redact.rs,src/time.rs}`, `tests/spec.rs`, `tests/contract_mutations.rs`, `tests/fixtures/agent-feed.ndjson`; workspace `Cargo.toml`; new `verification/kani/src/live_view_proofs.rs` (event harnesses) and `verification/kani/src/lib.rs`; `TESTING.md` | Envelope and all eleven kinds, shared Path/Range/limits types, step grouping and auto-close rules, host order model, `redact_text`. No I/O. | `cargo test -p iron-live-plan`; mutation tests fail when a cap or path rule is loosened; named Kani harnesses pass on Linux; normal workspace `cargo check` passes without Kani. |
| **E2 Snapshot admission and line diff** | M | `iron-live-plan/src/{snapshot.rs,diff.rs,sanitize.rs}` (new modules), fixtures, Kani harness additions | Pure admission decisions, capture result types, `diff_text` with limits and CRLF handling, `capture_path_allowed`, sanitizer predicates used by E6. No file reads. | Spec cases for add/delete/modify/CRLF/no-final-newline/too-many-lines/binary/large/sensitive/stamp-collision; mutation tests; Kani diff-bound and admission harnesses. |
| **E3 Loopback live host and event feed** | L | new `crates/iron-cli/src/dev/live/{mod.rs,server.rs,state.rs}`; `dev.rs` module wiring and startup; `cli.rs`, `main.rs` (`--live-view`); `dev/mcp.rs` `host_allowed` visibility; `iron-cli/Cargo.toml` (`live-view` feature, optional `iron-live-plan`); `crates/iron-cli/tests/dev_live_feed.rs` | Loopback listener, token, Host/Origin/content checks, `POST /__live/events`, `GET /__live/state`, `GET /__live/stream` SSE, in-memory agents/steps/events with caps and redaction. No watcher hook yet. | Integration test binds `127.0.0.1:0`, posts the fixture, sees state and SSE events, gets `403` for bad Host/token/Origin, `413` for oversize, `409` for stale seq, `200 duplicate` for replay, and cannot bind non-loopback. `cargo test -p iron-cli --test dev_live_feed`. |
| **E4 Snapshot store and watcher hook** | L | new `crates/iron-cli/src/dev/live/{store.rs,capture.rs}`; `dev.rs` changed-file accessor on `ChangeStamp`, `live.on_scan` after `settle_save_burst`, and `live.on_core_scan` in the core block; `iron-cli/tests/dev_live_snapshot.rs`; small Kani/store cap tests if needed | Baseline capture, changed-file list from settled scans, core diffs from before/after `core::Snapshot`, stamp-verified worker, redacted content-addressed snapshots, diffs, skip rules, retention, `iron.snapshot`/`iron.diff` records; `.env` and `config` never read by the capture worker. | Temp-dir test: capture baseline, edit a view and CSS, see exact diffs; edit `core/app.up` or a core view and see both the `core/**` snapshot and the resulting `src/**`/`views/**` snapshot; edit `.env` and `config/app.toml` and see paths only; binary/large skipped; stamp race drops; memory caps evict; `cargo test -p iron-cli --test dev_live_snapshot`. Existing core sync and hot reload tests still pass. |
| **E5 Single pane following the latest step** | M | new `crates/iron-cli/src/dev/live/ui/{index.html,app.js,app.css}`, `GET /`, `/__live/bootstrap`, `/__live/snapshot/<id>`, UI reducer in `app.js`; `crates/iron-cli/tests/live_view_ui.test.mjs`; `crates/iron-cli/tests/dev_live_ui.rs`; new `scripts/live-view-gate.mjs` | One browser pane with agent step list, current file diff/full view, and app link plus iframe of the live proxy. Follows the newest step; no selection of past steps. | Bun VM test of reducer and rendering helpers; Rust test serves UI and snapshot; gate starts `examples/hello-hot-reload`, runs `iron dev --live-view`, posts fixture events and edits the template, and sees step, diff, and app frame. This completes v1. |

### 9.2 Wave 1 — Next (E6–E12)

| Card | Size | Owns | What ships | Done proof |
| --- | --- | --- | --- | --- |
| **E6 Generation records and frozen artifacts** | L | `dev/live/{artifact.rs,worker.rs}`; `iron-live-plan/src/sanitize.rs` full sanitizer + CSS sanitizer; `POST /__live/page`, `GET /__live/artifact/<id>`; UI artifact iframe and banners; `dev.rs` `live.on_status` after status calls and `with_status_extension`; tests | Generation/build-failure events from real status JSON, step attribution, page capture through proxy with fresh client, generation stamp check, sanitized 1 MiB artifacts, eviction, missing-artifact banners. | Sanitizer XSS/token corpus and mutation tests; pure attribution tests; fixture HTTP test proves redirect no capture, token path denied, generation mismatch discarded, `.env` absent, artifacts have CSP and no scripts; `cargo test -p iron-live-plan -p iron-cli`. |
| **E7 Marker layer and live status frame** | M | `crates/hotreload-axum/src/{live.js,live.css,live.rs}` (`notify_live_state`, marker layer), `crates/hotreload-axum/tests/{live_client.test.mjs,live_fuzz.test.mjs,decisions.test.mjs}` as needed, `iron-cli` selection wiring; gate step | `live` status object, boxes over patched elements, badge fallback on full reload, clear on frozen/older selection, measured reload-vs-rebuild badge text; no new connect-src. | `bun test crates/hotreload-axum/tests/live_client.test.mjs crates/hotreload-axum/tests/live_fuzz.test.mjs` (120 seeds); `cargo test -p hotreload-axum` CSP/hash and method test; browser gate asserts a box on `#demo-title` after a template edit and no box after an asset full reload, with badge text. |
| **E8 Scrubbing and step replay controls** | M | `iron-live-plan/src/select.rs`; UI timeline controls; `POST /__live/select`; app-side status selection; tests | Timeline markers, step selection, previous/next, arrow keys, Live/Follow, new-step pill, auto-play, frozen app switching. | Reducer tests for select/clamp/follow/new events/replay timing; Kani selection harness; gate selects step 1 (frozen banner + diff), then Live. |
| **E9 Test/check panel and insight hints** | M | `iron-live-plan/src/insights.rs`; UI checks and hints; tests; fixture events | Checks panel from `test.result`, failure lines linking to code, seven hint rules with evidence links and measured timing text. | Positive/negative fixture per rule; exact 6.7 ms/400 ms example from evidence only; reducer/UI test; Kani evidence harness. |
| **E10 Opt-in session recording and replay loader** | L | `iron-live-plan/src/record.rs`; `dev/live/record.rs`; `--live-record` and `--live-replay` in CLI; UI Open recording; tests | `.ironlive.ndjson` writer (create_new, append/flush, footer/checksum, 64 MiB cap), UI Record/Stop button with default `.iron/live/` path, replay loader without app/proxy, incomplete-file handling. | Round-trip equality test; corruption/checksum/schema/partial-line tests; secret corpus absent from raw file bytes; cap/truncate test; `cargo test -p iron-live-plan -p iron-cli`. |
| **E11 "What changed and why" cards and lesson log** | S/M | `iron-live-plan/src/card.rs`; UI cards and session log export; tests | Deterministic per-step cards from diff facts, agent message, generation and checks; session log view and Markdown export. | Spec/mutation tests for no-evidence no-claim, no-message line, redaction, failed build, passing test; UI test; gate shows the card text built from fixture facts. |
| **E12 Overhead check and live-view browser gate** | S/M | new `benchmarks/live-view/measure.mjs` and recorded result JSON/MD (or a documented repeatable command if no result file format exists); `scripts/live-view-gate.mjs` expanded; `benchmarks/reload` comparison note | Measurements: reload timing with live view off and on, snapshot worker lag, memory peak against caps, capture artifact size, and gate across Chromium/Firefox/WebKit. | Run the existing reload bench unchanged; record live-view on/off results with the same command and app; assert caps in a long session test; attach the gate report paths in the PR. No budget claim without numbers. |

### 9.3 Wave 2 — Later (E13–E18)

| Card | Size | Owns | What ships | Done proof |
| --- | --- | --- | --- | --- |
| **E13 Prompt and teach, lesson store, lessons CLI** | L | `iron-live-plan/src/lesson.rs`; `dev/live/lessons.rs`; new CLI `iron live lessons`; `.iron/lessons/` store; UI Prompt and teach form/export; golden Markdown | Lesson schema and validation, save from a session step range with mandatory passing proof, local Markdown store, next-agent listing, Prompt and teach preview/copy/export to `docs/lessons/<slug>.md` without overwrite. | Refuse without proof; golden Markdown for mistake and pattern; export overwrite refusal; CLI tag/limit tests; secret corpus test; round trip through loader. |
| **E14 Newcomer replay with agent hidden** | S/M | UI replay mode, reducer; recording input | Presentation mode: agent pane absent, cards + code + artifacts, Back/Next/Play, timing clamp, checkpoints in memory. | Reducer tests; DOM test proves no agent text/nodes; gate walks a three-step fixture recording. |
| **E15 Heat map and impact graph** | L | `iron-live-plan/src/impact.rs`; UI tree heat map and node list/graph; static route scan reuse | Heat map from steps/files with range filter; nodes for files, views, routes, app crate; observed vs derived edges; click filters timeline. | Pure mapping tests including layouts/partials/unmodelled routes; UI filter tests; no edge without a source. |
| **E16 Time-travel compare** | M | `iron-live-plan/src/compare.rs`; UI compare view | Pins A/B, post-step snapshot diff, artifact side-by-side, checks and generation delta, missing/evicted banners. | A=A empty; fixtures for add/delete/modify/skipped/evicted; UI test; Kani basic invariants. |
| **E17 Multi-agent lanes** | M | `iron-live-plan/src/lanes.rs`; UI lanes/filter; same-path warning | Per-agent lanes and labels, agent filter, shared generation attribution, same-path overlap warning. No locking. | Two-agent interleaved fixture; filter/selection reducer tests; shared-file attribution test. |
| **E18 Adapter recipes and one reference wrapper** | M | Depends on Bear Bear's choice of first agent. New `scripts/live-view-adapter/` recipe and `docs/AGENT_LIVE_VIEW_ADAPTERS.md` (or a section appended to this file) | One verified wrapper that emits prompt, steps, reads, edits, commands, and test results for a real agent run, plus recipes for the other two agents without claiming unverified hooks. | A recorded real session file from the chosen agent replays; event order, file diffs, and test proof match the run; recipes list only hooks that were run. |

### 9.4 What is NOT in v1

- No file-watched NDJSON feed, named pipe, database, daemon, cloud service, account, telemetry, or upload.
- No AI/model calls for summaries, lessons, or hints. Cards are deterministic facts.
- No re-execution of old generations, old binaries, database state, or browser JS. No debugger, breakpoint, or memory snapshot.
- No screenshots, video, pixel diff, browser extension, or CDP dependency.
- No in-app markers in E1–E5; markers, frozen artifacts, scrubber, recording, and learning views come in later cards.
- No terminal UI in v1; the first UI is the loopback browser page (unless Bear Bear chooses terminal in section 10).
- No automatic test runner, linter, or build trigger from the live view.
- No editing files, sending prompts, or controlling the agent from the live view.
- No multi-agent coordination, file locking, or merge resolution.
- No graph/compare/newcomer replay/multi-agent lanes (E14–E17), and no agent-specific wrappers before E18.
- No production-build changes, no new CSP wildcard or `unsafe-inline`, and no route on the public proxy or MCP bridge.
- No raw artifact HTML, cookies, form values, query strings, `.env` or `config/**` content, or raw pre-redaction text anywhere.

### 9.5 Check before every card merges

- `cargo test -p iron-live-plan` when the pure crate changes; `cargo test -p iron-cli` (or the named integration test) when host wiring changes; `cargo test -p hotreload-axum` and Bun client tests when `live.js`/`live.css`/`live.rs` change.
- Kani harnesses for the pure functions changed by the card, on Linux.
- No change to reload budgets without an E12 measurement. No new CSP source without updating `hotreload-csp` tests deliberately; live view should never need one for app pages.
- Update this spec or add a short status note when an open PR lands with a different symbol name; do not silently duplicate a decision table.

## 10. Open questions for Bear Bear

| # | Question | Recommendation | Why it is Bear Bear's choice |
| --- | --- | --- | --- |
| 1 | Where does the live view render: a loopback browser page beside the app, terminal panes, or both? | Browser page at `http://127.0.0.1:<port>/` with the app iframe; terminal later if needed. | It sets the E5 UI and the layout for every later card. A terminal UI would replace E5 rather than extend it. |
| 2 | Should `iron dev --live-view` turn on `--refresh` automatically, or require both flags? | Turn on refresh automatically and print that it did. | Live app markers and artifacts depend on the proxy; requiring a second flag makes the feature fail silently for a newcomer. |
| 3 | Should the default lesson store be `.iron/lessons/` in the app (local, explicit export to `docs/lessons/`) or `docs/lessons/` committed directly? | Default to `.iron/lessons/`; export to `docs/lessons/<slug>.md` only on an explicit Save. | It decides whether sessions write into tracked docs by default and how the next agent finds them. |
| 4 | Is a passing `test`/`check` result always required to save a lesson? | Yes; disable Save without a later passing proof. | It is a teaching-policy choice: strict proof keeps the store trustworthy, but it blocks saving lessons when no test exists. |
| 5 | Which agent gets the first verified adapter recipe in E18: Freebuff, Codex, or Claude Code? | Pick the agent used most on this repo; keep the feed neutral. | The wrapper depends on that agent's real hook or launch interface, which this spec does not assume. |
