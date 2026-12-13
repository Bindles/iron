# Host adapters

Twelve host surfaces now sit on the framework-neutral cores. Each one gives a
controller a store or a helper on the request path, and each one has an
end-to-end test through a real `Application` request.

| Host | Application access | Controller access | Store | Limit |
|---|---|---|---|---|
| Health | `mount_health` | none | dependency checks | JSON `/health` and `/ready` |
| Audit | `audit` | `record_audit`, `record_audit_with_changes` | memory | not durable |
| Flags | `flags` | `flags` | memory, write lock | no provider network |
| Tenancy | `tenancy`, `set_tenancy` | `tenant`, `require_tenant` | memory tenant store | no job or mail propagation |
| Webhooks | `webhooks` | `webhooks` | memory delivery log | no HTTP worker |
| Media | `media` | `media` | memory | no object storage or variants worker |
| Search | `search` | `search` | memory index | no Meilisearch, Typesense or Elasticsearch |
| Slug | `slug_history` | `slug_history`, `record_slug_redirect`, `resolve_slug` | memory history | no database adapter |
| Money | none | `money_param`, `money_json`, `money_column`, `money_from_column` | none | no ORM column type |
| State | `states` | `states` | memory state store | no durable adapter |
| Soft delete | none | `soft_delete_scope`, `soft_delete_timestamp` | none | no ORM query scope |
| Guard | `guard`, `set_guard` | `guard` | memory limiter and idempotency store | no automatic middleware |

## One owner for the stores

The shared host stores live in `HostServices`. Audit is a separate
`AppServices.audit` field, and health is the `Application` health registry.
`HostServices` carries flags, tenants, slug, state, guard, webhooks, media and
search. `AppServices` carries one `HostServices`, `Application` clones it, and
`AppState` hands the same handles to each request. Nothing is global. A host can build one `AppServices`, hand it to
`Application::from_services`, and keep the same flags, tenants, deliveries,
uploads, documents, slug redirects, state records and guard decisions after a
hot reload.

```rust
use iron::prelude::*;

let services = AppServices::new(Config::new("blog")).unwrap();
let mut app = Application::from_services(services);
app.get::<PostsController>("/posts", "index");
```

`Application::host()` returns the group. The named accessors are a shorter path
to one store. `UPGRADING.md` records the breaking `AppState` fields.

## Health

`Application::mount_health` adds `/health` and `/ready`. The first is liveness;
the second reads the application's dependency checks. A healthy app returns
200; a failed check returns 503. This host was the first one delivered.

## Audit

```rust
use iron::prelude::*;

async fn update(&mut self) -> Result<Response> {
    let changes = vec![iron::audit::Change::added("title", serde_json::json!("Hello")).unwrap()];
    self.ctx.record_audit_with_changes("user:7", "update", "post:3", changes)?;
    Ok(Response::text("saved"))
}
```

The request id comes from `x-request-id`, and the time is Unix milliseconds.
The adapter does not guess the actor: the caller passes it. The store is the
same one `Application::audit()` returns, so events survive a reload. The memory
store is not durable. The end-to-end test is
`application::tests::a_real_request_records_an_audit_event`.

## Flags

```rust
let beta = self.ctx.flags().read().unwrap().evaluate("beta", "user:7");
if beta.enabled() {
    // show the new page
}
```

The host can insert or replace a flag through `Application::flags()`. The store
is behind a read-write lock, so a change made after the router is built reaches
the next request. The flag test changes a flag after the first request and
checks the second response.

## Tenancy

```rust
app.set_tenancy(iron::tenancy::TenantResolver::subdomain("example.com").unwrap());
app.host().tenants.insert(
    iron::tenancy::Tenant::new(iron::tenancy::TenantId::new("acme").unwrap(), "Acme").unwrap(),
).unwrap();
```

`Context::tenant()` resolves the host or path and returns `Option<TenantId>`
without checking the store. `Context::require_tenant()` is the fail-closed
form: a missing or unknown tenant is 404, a disabled tenant is 403, and
malformed host input is 400. The test covers all three.

This is a per-request resolution and store. Job and mail tenant propagation is
not included.

## Webhooks

`Context::webhooks()` returns the memory delivery log. A controller creates an
`Event` and an `Endpoint`, calls `enqueue`, and the host reads the log or a
worker drains it. HTTP delivery, retries and ordering are the worker's job and
are not in this adapter. The test checks that one request creates one delivery.

## Media

`Context::media()` returns the memory media store. A controller puts a `Media`
value and its bytes, then reads them by key. Real object storage and image
variants are separate adapters. The test stores and reads an upload.

## Search

`Context::search()` returns the memory search index. `SearchAdapter::index` and
`search` are synchronous and safe to call from a request. Meilisearch, Typesense,
Elasticsearch, OpenSearch and PostgreSQL adapters are still open. The test
indexes one document and finds it through the host store.

## Slug

```rust
self.ctx.record_slug_redirect("old-post", "new-post")?;
assert_eq!(self.ctx.resolve_slug("old-post").as_deref(), Some("new-post"));
```

The history follows chains and rejects a cycle with 409. Invalid slug text is
400. The history survives a reload because it is in `HostServices`. A database
adapter for uniqueness and redirect lookup is still open; the memory store is
for one process.

## Money

```rust
let price = self.ctx.money_param("price", iron::money::Currency::USD)?;
let body = iron::host_money::money_json(price);
```

An invalid or missing form value is 422. `money_json` returns `minor`,
`currency` and `display`. `money_column` and `money_from_column` map the amount
to and from the integer minor-unit column. The host does not add a new ORM
column type; store the minor units as an `i64`.

## State

```rust
let mut record = self.ctx.states().load("order:1").unwrap_or_else(|| StateRecord::new("draft"));
let mut machine = iron::state::Machine::<String, String>::new(record.state.clone());
machine
    .add_transition("draft".into(), "publish".into(), "live".into())
    .map_err(|error| Error::conflict(error.to_string()))?;
machine
    .trigger("publish".into())
    .map_err(|error| Error::conflict(error.to_string()))?;
record.apply(&machine);
self.ctx.states().save("order:1", record);
```

The record keeps the current state and the completed history. A restored
machine starts its own counter, so the host continues the stored sequence. The
history is capped at the core's 16-record limit. The store is process-local; a
durable adapter is still open. An invalid event is 409.

## Soft delete

```rust
let posts = iron::soft_delete::filter(posts, self.ctx.soft_delete_scope());
let deleted_at = self.ctx.soft_delete_timestamp();
```

`only_deleted` wins over `with_deleted`; `1`, `true`, `yes` and `on` are true in
any case. With neither parameter, deleted rows stay hidden. The core trait
supplies idempotent delete and restore. An ORM query scope is still open; this
adapter filters an in-memory list or a query result the controller already has.

## Guard

```rust
match self.ctx.guard().check("client:42", std::time::Instant::now()) {
    Ok(iron::guard::Decision::Allow { .. }) => {}
    Ok(iron::guard::Decision::Deny { retry_after }) => {
        // return 429 with a positive Retry-After
    }
    Err(error) => return Err(Error::internal(error.to_string())),
}
```

The guard also exposes `begin`, `complete` and `fail` for idempotency. A replay
returns the stored status, headers and body. The test checks a 429 with a
positive `Retry-After`, a replayed status and header, and a missing key's 400.

This is a controller helper, not automatic middleware. A controller can forget
it. Automatic per-route guard middleware is still open.

## Evidence

The host batch adds one end-to-end test for each surface. The iron library
passes 664 tests, the host documentation passes 22 doc tests, and clippy with
`-D warnings` and `cargo fmt --check` pass. The full iron doc suite has more than
1,000 docs and was not run in one command because it exceeds the tool timeout.

The test names are listed in `LISTX.md`. The full list is not finished: the
Axum and Laravel hosts, durable stores, object storage, a search service,
webhook delivery and automatic guard middleware remain. Each row in `LISTX.md`
names the missing part.
