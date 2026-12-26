# API proof app

`examples/api` is the proof application for **tokens, throttle, search,
notifications and trace** in one iron app. It is a real runnable server and its
integration tests drive the same pipeline in-process with no mocks for the five
batteries.

## Proof matrix

| Battery | Code | Proof in `tests/api.rs` |
|---|---|---|
| Tokens | `iron::auth` / `iron-auth-core` (`install_auth`, `issue_api_token_with_scopes`, `authenticate_api_token*`, `revoke_api_token`); `services::authenticate` and `services::auth_error` | `tokens_authenticate_scope_and_revocation`: missing/malformed/invalid token `401`, missing scope `403`, valid read/write tokens, digest-only storage, revocation `401` |
| Throttle | `iron-throttle::Throttle` over `iron-cache::MemoryStore`; `services::check_write_limit`, `RateLimit`, `WRITE_LIMIT_PER_MINUTE` | `throttle_is_per_token_and_per_route`: two creates succeed, third is `429` with `Retry-After` and JSON error, another token is independent, reads are not in the write bucket |
| Search | `iron-search::MemorySearch` (`ctx.search()`), `Document`, `Filter`, `SearchQuery`; `services::{index_document,reindex_document,remove_search_document}` and `SearchController` | `documents_search_inbox_mail_and_realtime_flow`: highlights, visibility filter, owner isolation, update reindex, delete removal |
| Notifications | `iron-notifications::Notifier` with `MemoryStore`, `MailChannel` over `iron-mail::MemoryTransport`, and `CableRealtime` over a real `iron-cable::Server` with a recording `Bus`; `services::deliver_document_created`, `Runtime`, `InboxController` | `documents_search_inbox_mail_and_realtime_flow`: one fan-out reports in-app + mail + realtime delivered; mail captured with the right recipient/subject; cable bus receives the notification on `notifications:<email>`; inbox list, unread count, idempotent read receipt and cross-account `404` |
| Trace | iron development request middleware + `iron-trace` (`Trace`, `Phase`, `SCHEMA_VERSION`); `Application::last_trace` / `trace_buffer` | `trace_middleware_captures_requests_without_secrets`: route, controller, ORM query and response phases; schema validation; JSON round-trip; raw bearer token absent |

The request path is covered end to end: a scoped bearer token authorises a
throttled document creation, the document is stored and indexed, a notification
is fanned out to three real channels, and iron's trace middleware records the
request.

## Endpoints

| Method | Path | Auth | Notes |
|---|---|---|---|
| `GET` | `/`, `/health` | none | liveness JSON |
| `GET` | `/me` | `documents:read` | account id and email |
| `GET` | `/documents` | `documents:read` | caller's documents, newest first |
| `POST` | `/documents` | `documents:write` | 2 requests per minute per token; creates, indexes, notifies |
| `GET` | `/documents/:id` | `documents:read` | owner only; another owner gets `404` |
| `PUT`, `PATCH` | `/documents/:id` | `documents:write` | update supplied `title`, `body`, `visibility`; reindexes |
| `DELETE` | `/documents/:id` | `documents:write` | deletes row and search entry; `204` |
| `GET` | `/search` | `documents:read` | `?q=`, `?visibility=public\|private`, `?limit=1..50`; caller's documents only |
| `GET` | `/inbox` | `documents:read` | caller's in-app notifications and unread count |
| `POST` | `/inbox/:id/read` | `documents:write` | idempotent read receipt owned by the caller |
| `GET` | `/_iron/trace` | development only | iron's loopback-only trace endpoint (`?request_id=`) |

Scopes are exact: `documents:read` and `documents:write` are separate; a token
with neither required scope is forbidden (`403`), while a missing, malformed,
expired or revoked token is `401`.

Requests and responses are JSON. Send `Accept: application/json` and, for
mutations, `Content-Type: application/json`. Validation failures (`422`) happen
before any row, search entry, notification, mail or cable record is written.
The throttle is checked before body validation, so invalid create attempts
consume the token's budget; malformed JSON is rejected by iron's parser before
the controller and does not.

## Run

```bash
cargo run -p api
```

The app listens on `127.0.0.1:3000` (`HOST`/`PORT` work as usual) with an
in-memory database. To create a demo account and print one scoped token once:

```bash
API_BOOTSTRAP_EMAIL=demo@example.com \
API_BOOTSTRAP_PASSWORD='correct horse battery staple' \
cargo run -p api
```

Then:

```bash
curl -s http://127.0.0.1:3000/health
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:3000/me
curl -s -X POST http://127.0.0.1:3000/documents \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -H "Accept: application/json" \
  -d '{"title":"Rust ownership guide","body":"Borrow checker rules for safe memory."}'
curl -s -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:3000/search?q=borrow"
```

The auth routes are also installed at `/auth/*`, so a browser or JSON client
can register and manage API tokens through `iron::auth` without the bootstrap
environment variables.

## Test

```bash
cargo test -p api --all-targets
```

Tests run against real iron controllers in `Environment::Development`, so the
request trace middleware is active. They create unique accounts per test.
Auth, database documents, the search index, trace buffers and the runtime
services (inbox, memory mail transport, recording cable bus and rate limiter)
are per `Application`; `services::runtime_for(&app)` returns the app's runtime
for inspection. Two apps in one process do not share inboxes, mail, broadcasts
or throttle budgets.

## Limits (honest boundaries)

* The database, inbox, mail transport, cable bus and rate-limit cache are
  in-memory; a restart loses them. Auth tokens and documents live in the app's
  ORM database, which can be SQLite/Postgres through normal iron configuration.
* Mail is plain text through `MemoryTransport`; no SMTP or real inbox is used.
  Realtime uses `CableRealtime` and a real `iron_cable::Server`, but broadcasts
  are fire-and-forget and the recording `Bus` is a local stand-in for `FileBus`
  or a broker; WebSocket stream authorization belongs to an application.
* Notification channel failures are reported in the `POST /documents` response
  (`notification.delivered` and `notification.failures`) without rolling back
  the document. If notification validation fails before any channel runs, the
  new row and search entry are rolled back and the request fails.
* Search is `iron-search`'s in-memory adapter: ASCII whole-token matching,
  exact JSON filters and no stemming. Queries are always filtered to the
  caller's `owner_id`, so `visibility=public` only filters within the caller's
  own documents. A non-empty `q` drops zero-score hits (the adapter ranks
  non-matching filter matches at score 0); an empty `q` matches all of the
  caller's documents. `total` counts matching documents before `limit`.
* Trace collection is development-only (iron's middleware; set `IRON_ENV` to
  leave development). Traces contain route, controller, ORM query and response
  events (middleware events appear when a middleware such as CORS is enabled);
  the test asserts the raw bearer token is not present.
  The app disables CSRF because it authenticates with bearer tokens, not
  browser cookies.
