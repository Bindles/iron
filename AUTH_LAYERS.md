# Auth layers: extend or replace

*As of 2026-12-14 · iron:auth*

Devise is a set of modules on top of Rails. This project is not Rails, so each
layer needs one answer: **extend** the host layer, **replace** it with an auth
owned one, or **leave** it to another crate. A replace needs a rollback plan;
an extend needs a named seam. No layer calls for a full rewrite.

## Decisions

| Layer | Decision | Reason | Risk | Change size | Rollback |
|---|---|---|---|---|---|
| Storage | **Extend** | The host already owns a database, backups and migrations. `AuthStore` is the one seam; `iron` implements it over `Database`, Axum over the host's store. | A store that cannot transact weakens one-use tokens: `consume_token` must be atomic, and the default `consume_totp_step` is read-then-write unless the store overrides it. | A trait and one implementation per host. | Keep the host database; drop the auth tables or restore the backup. No data migration. |
| Password hashing | **Replace** | Parameters and the minimum length are security policy; they cannot be left to each host. Argon2id, m=19456, t=2, p=1, 15-character minimum and a dummy verify for unknown addresses. | A parameter change costs CPU, and every old hash must still verify. | One module in `crates/iron-auth-core/src/service.rs`. | Hashes are PHC strings. An older binary still verifies them, and `rehash_password_if_needed` rewrites an old parameter set on the next sign-in (`an_old_password_hash_is_rehashed_on_sign_in`). |
| Sessions | **Extend** | The application shares one cookie between auth and its own controllers. iron's `SessionStore` and Axum's `tower-sessions` already do that. | Flags and lifetimes live in two places: `AuthConfig::timeout` is absolute, the store's `max_age` is idle. | The core stores keys only; the adapter owns the cookie. | Keep the store, change the config. No data migration. |
| Tokens | **Replace** | Devise uses one column per purpose. One table with `purpose`, `digest` and `expires_at` makes single use one atomic delete. | A schema that must move forward only; there is no `down`. | One table, six token purposes, one store contract. | Restore the database backup and run the matching binary. An older binary does not read the new table shape. |
| Mail | **Extend** | The host already sends application mail. `Mailer` is one method; `iron-mail` supplies SMTP and a job bridge. | The default mailer discards messages, and a delivery failure is not an account signal, so the host must log it. | A trait and one adapter. | Swap the mailer. No data migration. |
| HTTP | **Extend** | Routing and extractors belong to the framework. The core has a neutral dispatch; `iron`, Axum and Actix keep native handlers. | Header differences at the host boundary (CSP, referrer policy) are visible to clients. | One adapter per framework; routes stay in the core. | Unmount the router; the service API is unchanged. |
| Authorization | **Leave** | Auth answers who the caller is. What they may do is policy, and `iron-policy` already owns it. | A host that expects roles from auth must add them. | None in auth. | Not applicable. |

## The seam each choice relies on

| Choice | Seam | The host supplies | Auth supplies |
|---|---|---|---|
| Extend storage | `AuthStore` | Rows, transactions, backups | The rules and the one-use contract |
| Replace hashing | none | Nothing | Argon2id, the minimum length and the dummy verify |
| Extend sessions | `Session` / `SessionStore` | The cookie, its flags and its lifetime | The keys, rotation and the absolute timeout |
| Replace tokens | `auth_tokens` | The table and a backup | Purpose, digest, expiry and one atomic consume |
| Extend mail | `Mailer` | A transport and a from address | The message, the link and the same answer on failure |
| Extend HTTP | adapter | Routing and extractors | The route table, pages and JSON envelope |
| Leave authorization | `iron-policy` | A policy | Only the principal |

## Options rejected

- **A full rewrite.** No evidence calls for one. The iron adapter keeps its 45
  tests and the external fixture, so the route table and the pages moved once,
  not twice.
- **Devise's per-purpose token columns.** Six nullable columns on `users` would
  make single use a compare-and-set across a row that sign-in also writes.
  One table with one delete is simpler and has one test.
- **Let the host hash passwords.** Parameter drift, no dummy verify and no
  rehash policy would appear in every application that mounts auth.
- **Put sessions inside auth.** Two cookies for one application; the host's
  controllers and auth would disagree about who is signed in.

## The one spike

A SQL store for hosts that do not use iron is Phase 2, not 1.x. Before it is
promised, a spike must show two properties on the target database: `consume_token`
and `consume_totp_step` are one statement or one transaction under two
concurrent requests, and a schema parity test compares the SQL tables with
`SCHEMA`. Until then, `iron-auth-sqlx` is a design, not a product.

## Rollback in practice

Every auth migration is forward-only by design; `a_rollback_refuses_a_forward_only_auth_migration`
in `crates/iron/tests/auth_migrations.rs` proves a `down` is refused. A rollback
is therefore two steps, not a migration:

1. Stop the new binary.
2. Restore the database backup taken before the upgrade and run the matching
   binary.

A bad migration is corrected by a new forward migration. It is never corrected
by a reverse one, because a reverse could drop a table the application now
writes to. Section "Frozen surface and how to roll back" in
[AUTH_CRATES.md](AUTH_CRATES.md) records the same rule next to the frozen
schema.

## Decision

Extend storage, sessions, mail and HTTP, because the host already owns them and
a second copy would fight the first. Replace password hashing and the token
table, because the one-use and parameter rules must have one owner and one
atomic delete. Leave authorization to `iron-policy`. The cost is one adapter
per host plus one SQL spike; the benefit is that a security rule has one place
to change and one test that fails when it breaks.
