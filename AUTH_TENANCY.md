# Tenancy in iron:auth

*Decision record · 2026-12-14 · status: decided for 1.x*

## Decision

`iron-auth-core` and the `iron::auth` adapter serve **one tenant per
deployment**. The five auth tables have no tenant key, and no query takes a
tenant argument. A host that must serve several tenants from one database adds
tenancy itself, above this crate.

This closes card F3 as a design decision, not as shipped isolation.

## Why

- Every table is keyed by `users.id` or by a token digest. A tenant column
  would have to reach every query in `AuthStore`, both implementations
  (`MemoryStore`, iron's `IronStore`), the five migrations and every index.
- A nullable `tenant_id` with unscoped reads is worse than no key: it looks
  isolated and is not. A partial key invites a cross-tenant read in the first
  new query that forgets the filter.
- The threat model already accepts the risk for single-tenant deployments
  (`AUTH_THREAT_MODEL.md`, "Tenant escape"). A deployed host that shares one
  database between customers needs an independent review, not a column.

## What a host with several tenants does

1. **One database (or schema) per tenant.** Give each tenant its own `Auth`
   instance and its own migration set. The session and remember cookies must
   not cross hosts; use a distinct `base_url` and cookie name per tenant.
2. **Or add the key.** Add `tenant_id` to the five tables, make it `NOT NULL`,
   put it in every unique index, and pass it through every `AuthStore` method.
   Add a cross-tenant test for each method before the first deploy. Keep the
   key out of the public `Auth` API only if the store can derive it from the
   request; otherwise the API changes.

Option 1 needs no crate change today. Option 2 is a new card and a breaking
store change, not a patch.

## What would change this

A hosted product with a shared database, a per-tenant admin role, or a
requirement that one account belong to several tenants. Any of those starts a
new design with its own threat model.

## Evidence

- `AUTH_THREAT_MODEL.md`: deployment assumption 5 and the "Tenant escape" row.
- `SECURITY_REVIEW.md`: the accepted-risk table.
- `crates/iron-auth-core/src/store.rs`: every method takes a user id or a token,
  never a tenant.
