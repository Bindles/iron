# One request, twelve adapters

The framework-neutral cores were the easy half. A core can say "a tenant is
missing" without knowing what a request is. The host has to turn that answer
into a status, a header, a store lifetime or a redirect. That is the half that
decides whether a product can use the core.

This pass added the Iron host for the remaining Wave 1 and Wave 2 surfaces:
flags, tenancy, webhooks, media, search, slug, money, state, soft delete and
guard. Health and audit were already there. Twelve surfaces now share one
request shape.

## The store outlives the request

The first decision was ownership. A flag store that is rebuilt on every request
cannot change at runtime. A slug history that lives in a controller cannot
survive a reload. A state record that is not shared cannot continue across two
requests.

So the shared request-path stores live in one `HostServices` value. Audit has
its own store and health its own registry, but the stores that must survive a
reload share this group. `AppServices` owns it, `Application` clones it, and
`AppState` hands the same handles to each request.
There is no global and no hidden second store. `Application::from_services`
proves the handoff: a second generation sees the same flags, tenants,
deliveries, uploads, documents, redirects and state records.

The test is small and direct: it builds a second `Application`, checks that the
same store handles are still there, and checks that a flag inserted before the
handoff still evaluates as on.

## Three bugs the tests found

**Tenancy was fail-open.** The first version resolved a tenant id and returned
`None` when the resolver found nothing. A route that needed a tenant still
answered 200. The fix adds a tenant store and `Context::require_tenant`: a
missing or unknown tenant is 404, a disabled tenant is 403, and malformed host
input is 400. A resolver alone is not a tenancy policy.

**A restored state machine restarted its sequence.** The core machine numbers
its history from 1. Loading a record, triggering one event and saving it looked
correct, but the new record reused sequence 1. The stored chain had two steps
with the same number. The host now continues from the stored sequence, and the
history is capped at the core's limit.

**`Retry-After` could be zero.** A sub-second wait formatted with
`as_secs()` became `0`. The header was present, so a surface test passed, but a
client that trusts the value would retry too early. The fix rounds up to at
least one second and tests the value, not only the header.

## What the adapters do not claim

The host surfaces are real, but they are not the whole product. The table in
[the host manual](HOSTS.md) names each limit:

- The slug history is process-local. A database adapter and a uniqueness check
  are still open.
- Money parses forms, writes JSON and maps a minor-unit column. There is no new
  ORM column type.
- State records are in memory. A durable adapter is still open.
- Soft delete reads a query scope and restores an in-memory model. An ORM query
  scope is still open.
- Guard is a controller helper. A controller can forget it; automatic
  middleware is still open.
- Webhooks have a delivery log, not an HTTP worker. Media has a memory store,
  not S3. Search has a memory index, not a service adapter.
- Tenancy resolves per request; it does not propagate to jobs or mail.
- Only Iron has these hosts. The Axum and Laravel exit tests still need their
  hosts.

## Why ship the partial hosts

A core with no host is a library. A host with a named limit is a product
decision. The tests make the decision visible: a missing tenant is refused, a
state sequence continues, a replay returns the stored status, a flag changes
after the router is built. The limits stay in `LISTX.md` so the next pass cannot
quietly call the surface finished.

The next step is not another accessor. It is the enforcement points: automatic
guard middleware and an ORM soft-delete scope. Then the slug and state database
adapters, and the Axum hosts that make the "two hosts" exit tests real.
