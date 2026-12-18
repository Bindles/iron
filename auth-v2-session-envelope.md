# AUTH-01: `auth.v2` session envelope spec

**Status:** recovered from the 2026-12-15 Freebuff chats and merged into
`Bindles/iron` on 2026-12-15. This is the normative session-envelope contract
for AUTH-01. It is reconciled with the longer scope/mount design in
[`AUTH_SCOPES.md`](AUTH_SCOPES.md), the batteries map in
[`BATTERIES.md`](BATTERIES.md) §4.5, the shared proof contract in
[`CONFORMANCE.md`](CONFORMANCE.md), and the Go parity plan in
[`GO-PARITY.md`](GO-PARITY.md). Checked against `Bindles/iron` main `579de68`
and canonical `Bindles/ironauth` main `00e0ee1`. No AUTH-01 code existed when
the chats recorded this spec. On 2026-12-17 `AUTH-01/C-01` and
`AUTH-01/C-02` landed in `iron-auth-core` at commit `6a541d2`: the envelope
core lives in `crates/iron-auth-core/src/session_envelope.rs` and its helpers
are exported from `iron_auth_core`, with U1–U17 tests. On 2026-12-17
`AUTH-01/C-03..C-06` landed: the core service wraps each request in
`ScopedSession`, the Axum bridge and iron facade handle per-scope cookies,
mounts, tables and migrations, T1–T10 pass, the fixture and reference app
expose `admin`, and the `auth.scopes` case passes in the Rust runner. Go scope
parity remains open under `GO-AUTH-01`.

## 1. Goal

Let one iron app run more than one auth identity. The default scope is `user`.
A second scope such as `admin` gets its own identity table set, cookie pair,
route prefix, config, mailer and CSRF token. A person can be signed in to both
scopes at the same time. Signing in or signing out of one scope must not touch
the other scope.

The fuller scope, table, cookie, route and config contract is in
[`AUTH_SCOPES.md`](AUTH_SCOPES.md). This file defines the session value shared
by every scope and the rules that keep scopes isolated.

## 2. Terms

| Term | Meaning |
|---|---|
| Scope | A named auth identity, for example `user` or `admin`. |
| Default scope | `user`. Keeps the existing tables, routes and cookies. |
| Envelope | The single JSON value stored under the session key `auth.v2`. |
| Legacy keys | The old flat session keys such as `auth.user_id`, `auth.session_version` and `auth.signed_in_at`. |

Scope name rule: lowercase letters, digits and `_`, at most 32 characters.
Reserved names: `auth`, `__conformance`. Duplicate scope names or duplicate
route prefixes fail at startup, not at request time.

## 3. Storage envelope

- One session key: `auth.v2`.
- Its value is **one JSON string**.
- The root is an object with version `v` and a `scopes` object.
- Scopes are keyed by name under `scopes`.
- Shape:

```json
{
  "v": 2,
  "scopes": {
    "user": {
      "user_id": "42",
      "session_version": 3,
      "csrf": "csrf-token-for-user",
      "started_at": 1765800000
    },
    "admin": {
      "user_id": "7",
      "session_version": 1,
      "csrf": "csrf-token-for-admin",
      "started_at": 1765800300
    }
  }
}
```

Field rules:

| Field | Type | Rule |
|---|---|---|
| `v` | integer | Must be exactly `2`. Any other version fails closed. |
| `scopes` | object | Required. May be empty, which means no authenticated scopes. |
| `user_id` | decimal string | Account id in that scope's own user table. Canonical non-negative decimal digits only; reject junk, signs and whitespace. |
| `session_version` | integer | Non-negative account session version; a mismatch with the account row invalidates that scope only. |
| `csrf` | string | Non-empty per-scope CSRF token. Never share one token across scopes. |
| `started_at` | integer | Unix time in seconds when this scope's session started. |

Unknown extra fields are not trusted. A reader validates the fields above
before using any scope entry. The earlier public sketch of a top-level map
(`{ "user": {...}, "admin": {...} }`) is superseded by this versioned shape.

Size limit: **16 KiB** (16,384 bytes UTF-8). An envelope larger than the limit
fails closed.

## 4. Read rules

1. Parse `auth.v2` once per request as one JSON string. Never merge partial
   results from two parses.
2. If `auth.v2` is present:
   - It must be valid JSON, an object, `v == 2`, and a valid `scopes` object.
   - **Every** scope entry must have valid required fields. One malformed entry
     invalidates the whole envelope.
   - If the value is malformed, has a wrong type, is missing a required field,
     exceeds the size limit, or has an unsupported version, **fail closed**:
     treat the request as signed out for every scope. Never keep a partial
     parse. Never fall back to legacy flat keys when `auth.v2` is present.
3. If `auth.v2` is absent:
   - Read the legacy flat keys as the `user` scope only.
   - Legacy mapping: `auth.user_id` -> `scopes.user.user_id`,
     `auth.session_version` -> `scopes.user.session_version`,
     `auth.signed_in_at` -> `scopes.user.started_at`, legacy CSRF key ->
     `scopes.user.csrf`.
   - No other scope is authenticated from legacy keys.
4. A successful read from legacy keys migrates on the next write. Writes use
   `auth.v2` only.
5. A missing `auth.v2` with absent or invalid legacy keys is simply signed out;
   it is not a hard error.
6. An empty `scopes` object is a valid envelope and means signed out.
7. A stale `session_version`, an expired timeout, or a missing/locked/unconfirmed
   account invalidates **only that scope's entry**. Other valid scopes in the
   envelope stay authenticated. Remove only the invalid entry on the next write.

## 5. Write and rotation rules

1. **Writes use `auth.v2` only.** Never write legacy flat keys after this spec
   lands.
2. **Sign-in updates one scope.** Snapshot the full envelope, regenerate the
   session credential, replace only the acting scope's entry, then write the
   full envelope back. Other scopes in the envelope stay intact.
3. **Sign-out updates one scope.** Remove only the acting scope's entry and its
   remember cookie/token. Other scopes stay intact. If no scope entries remain,
   write `{ "v": 2, "scopes": {} }` (or remove `auth.v2` and legacy signed-in
   keys together); never resurrect legacy keys.
4. **Rotation snapshots the full envelope.** Regenerating the session id must
   not drop other scopes. If the session backend (`cycle_id()` in
   tower-sessions, or a custom backend) drops data during rotation, re-insert
   the complete envelope after rotation and before commit.
5. **CSRF is per scope.** The CSRF token lives inside the acting scope's entry.
   A form on one scope's mount uses that scope's token. A token from another
   scope is rejected.
6. **Legacy migration on write.** If the request was authenticated through
   legacy keys, copy the `user` scope into the envelope on the next mutation
   and remove only the legacy signed-in keys (`auth.user_id`,
   `auth.session_version`, `auth.signed_in_at` and the legacy CSRF key). Leave
   pending TOTP challenge keys (such as `auth.totp_*`) and non-auth app keys
   untouched.
7. **Atomic envelope.** Never write a half-built envelope. If a concurrent
   request changes the same session, re-read and retry; do not drop another
   scope silently.
8. **Non-auth session data stays outside `auth.v2`.** Application session keys
   are not put inside the auth envelope and are not wiped when a scope signs
   out.

## 6. Scope isolation

The complete schema, cookie, route, config and principal contract is in
[`AUTH_SCOPES.md`](AUTH_SCOPES.md) §§1–5. The rules that bind the envelope are
repeated here so one file states the full AUTH-01 session contract.

### Tables

AUTH-01 uses **per-scope tables**, not a shared table with a `scope` column. A
missing `WHERE scope = ...` must not be able to become a cross-scope login.

| Scope | Users | One-time tokens | API tokens | TOTP |
|---|---|---|---|---|
| `user` (default) | `users` | `auth_tokens` | `auth_api_tokens` | `auth_totp` |
| `admin` (example named scope) | `admin_users` | `admin_auth_tokens` | `admin_auth_api_tokens` | `admin_auth_totp` |

Rules: default scope keeps the existing unprefixed names and empty table
prefix; a named scope prefixes every table and index with `<scope>_`; foreign
keys point at that scope's user table; SQLite foreign keys are enabled per
connection; migrations are idempotent and created per scope. Storage may differ
between Rust and Go, but the HTTP behavior must match. Auth conformance cases
are HTTP-only.

### Cookies

| Scope | Session cookie | Remember cookie |
|---|---|---|
| `user` | `_iron_auth_session` | `_iron_auth_session_remember` |
| `admin` | `_iron_auth_admin_session` | `_iron_auth_admin_session_remember` |

Cookies are `HttpOnly`, `SameSite=Lax`, and `Secure` when configured. Distinct
cookie names are mandatory; a duplicate fails startup. A browser can hold both
cookie pairs at the same time.

### Routes

Default scope keeps `/auth`. A named scope uses `/<scope>/auth` by default,
configurable through `path_prefix`. The full route set is identical per scope:
login, register, logout, reset, confirmation, unlock, magic, TOTP, account,
session, API tokens and OAuth. `path_prefix` is never `/`. Two scopes cannot
share a prefix; validate at startup. All redirects, forms, account links and
mail links use the scope's own prefix, never a hard-coded `/auth`.

### Config and principal

- One `AuthConfig` and one `CookieConfig` per scope, no inheritance layer.
  Fields include `scope`, `table_prefix`, `session_name`, `after_sign_in_path`,
  `after_sign_out_path` and per-scope mailer/Google config.
- `AuthRegistry` holds one `Auth` per scope. An unknown scope is a startup
  error.
- A principal carries its scope. A session or token from one scope can never
  authenticate as another scope.
- An API token from the `user` scope on an `admin` route returns `401`, never
  `403`: the token is not a valid credential for that mount.
- The same email may exist in two scopes. They are separate accounts and are
  never auto-linked across scopes.

## 7. Migration from legacy flat keys

The checked implementations use flat keys named `auth.user_id`,
`auth.session_version` and `auth.signed_in_at` in both Rust and Go. Migration
maps them as follows:

| Legacy flat key | `auth.v2` field in `scopes.user` |
|---|---|
| `auth.user_id` | `user_id` |
| `auth.session_version` | `session_version` |
| `auth.signed_in_at` | `started_at` |
| legacy CSRF key for the default scope | `csrf` |

If a legacy signed-in session has no CSRF value, do not invent one on read. The
next write creates a fresh CSRF token for the scope. Only the legacy signed-in
keys (`auth.user_id`, `auth.session_version`, `auth.signed_in_at` and the legacy
CSRF key) are removed on the next auth write; non-auth app keys and pending TOTP
challenge keys (such as `auth.totp_*`) stay untouched.

## 8. Fail-closed and per-scope invalidation checklist

### Whole-envelope failures — fail closed for every scope

Treat the request as signed out for all scopes when any of these is true:

- `auth.v2` is present but is not valid JSON.
- Root is not an object, or `v` is missing, not an integer, or not `2`.
- `scopes` is missing or not an object.
- A scope name is invalid or reserved.
- A required field in any scope entry is missing or has the wrong type.
- `user_id` is not a canonical decimal string; `session_version` is negative;
  `started_at` is not an integer; `csrf` is empty.
- The envelope exceeds the 16 KiB size limit.

Never authenticate one scope from a partial parse. Never downgrade an invalid
`auth.v2` envelope to legacy flat keys.

### Per-scope invalidation — clear only that scope

When an otherwise valid envelope has an entry that is no longer valid for its
account, invalidate or remove **only that scope's entry** and leave every other
valid scope authenticated:

- The account row's `session_version` does not match the entry's
  `session_version`.
- The scope's session timeout has elapsed (using its `started_at`).
- The account is missing, locked or unconfirmed under the existing auth rules.

A server-side version bump or timeout in one scope must never sign out another
scope. Test in T4.

## 9. Go-specific risks recorded in the chat, reconciled with the tree

- **Sign-out wipes the whole session.** Canonical `Bindles/ironauth` main
  `00e0ee1` has no scopes. Its `SignOut` destroys the whole session and revokes
  the account's remember tokens. Under this spec, sign-out must remove only the
  named scope entry, its remember cookie/token, and keep other scopes intact.
  Test in both directions (T3 and T7). Track in GSC-08.
- **One flat session map and one CSRF token.** Go keeps one flat session map
  and one CSRF token per session. Under `auth.v2`, CSRF moves inside each scope
  entry; `Session` gains scope-aware accessors or the adapter stores the
  envelope directly. Track in GSC-06, GSC-07 and GSC-10.
- **Shared session store.** Canonical `Bindles/ironauth` ships only an
  in-memory `SessionStore`; its cross-process backend seam is not shipped
  (`Bindles/ironauth/PARITY.md` records this gap). The legacy in-repo
  `Bindles/iron/go/auth` v0.1 copy contains an unpublished `SessionBackend`
  seam and a Postgres reference adapter in `go/auth/postgres/`; GSC-25 can reuse
  or port that seam, and GSC-29 decides whether to sync or replace the legacy
  copy. The envelope is stored as a session value, so the storage choice does
  not change the HTTP contract.
- **TOTP replay.** Open gap in `Bindles/ironauth/PARITY.md`: a TOTP code can be
  used twice within its window. Not directly part of the envelope, but Go
  parity is not complete until it closes. Track in GSC-26. The legacy in-repo
  v0.1 copy predates TOTP.
- **Defaults.** Canonical Go `MinPasswordLength` defaults to 12 while Rust
  defaults to 15 (max 128 matches). The other checked defaults align. The
  legacy in-repo v0.1 copy already defaults to 15, but it lacks TOTP and
  API-token parity; GSC-03 covers the default change and GSC-29 covers the
  legacy copy. Full defaults table: [`GO-PARITY.md`](GO-PARITY.md).

## 10. Test IDs

### Unit tests (U1–U17)

- **U1** A valid `v:2` envelope with one scope parses.
- **U2** Absent `auth.v2` is treated as no envelope; legacy keys may still be
  read as `user`.
- **U3** Malformed JSON fails closed for every scope.
- **U4** Non-object root, missing `v`, wrong-type `v`, and unsupported version
  fail closed.
- **U5** Missing `scopes` or a non-object `scopes` value fails closed.
- **U6** Invalid scope name (bad slug, too long, reserved) is rejected.
- **U7** Missing or wrong-type required field in a scope entry fails closed for
  the whole envelope.
- **U8** An empty `scopes` object is valid and means signed out.
- **U9** `user_id` accepts only canonical non-negative decimal strings.
- **U10** `session_version` must be a non-negative integer, `started_at` an
  integer, `csrf` a non-empty string.
- **U11** Legacy flat keys read as the `user` scope only when `auth.v2` is
  absent.
- **U12** Malformed `auth.v2` never falls back to legacy flat keys.
- **U13** A write emits `auth.v2` only and removes legacy flat keys.
- **U14** Sign-in or update of one scope leaves every other scope entry
  byte-for-byte intact.
- **U15** Sign-out removes only the acting scope entry and leaves every other
  scope intact.
- **U16** Rotation snapshots and restores the full envelope; other scopes and
  their CSRF tokens stay unchanged.
- **U17** CSRF lookup is per scope; a token from one scope fails validation for
  another.

### Integration tests (T1–T10)

- **T1** User signs in, then Admin signs in; both sessions remain valid.
  **Cross-scope proof.**
- **T2** A user session cookie cannot open an admin page.
- **T3** User signs out; the Admin session remains valid. **Cross-scope proof.**
- **T4** Admin signs in or rotates again, or the Admin account's
  `session_version` changes or the Admin session times out; the User session
  remains valid and only the Admin scope is cleared.
- **T5** A user API token on an admin route returns `401`, not `403`.
- **T6** A CSRF token from the user mount fails on the admin mount; the admin
  token works.
- **T7** Admin signs out; the User session remains valid. **Cross-scope proof.**
- **T8** The same email registers in both scopes; they are separate accounts
  with separate credentials.
- **T9** An old flat session is read as `user` and rewritten as `auth.v2` on the
  next write.
- **T10** Admin reset mail links to `/admin/auth`, not `/auth`; remember cookies
  on both scopes stay independent.

**T1, T3 and T7 prove that two scopes survive sign-in and sign-out of the other
scope.** T4 proves that a server-side version bump or timeout clears only that
scope.

## 11. Conformance vectors

- Auth cases are HTTP-only. Storage shape may differ between Rust and Go.
- Add `auth.scopes` vectors to **both** copies of `conformance/vectors.json`
  first: the canonical `Bindles/ironauth` copy and the vendored `Bindles/iron`
  copy. This is the same shared-vector edit as `GSC-02` and board card
  `CONFORMANCE-AUTH`; one owner updates both copies and the drift test
  (`Bindles/ironauth/conformance/sync_test.go`) compares them.
- The fifth case, `scopes-sign-in-and-logout-isolation`, is in both copies and
  passes in the Rust runner and in the in-repo Go port (2026-12-18); canonical
  `Bindles/ironauth` passes it under GSC-20.
- Do not mark `auth.scopes` as jointly supported for canonical Go until both
  ports pass the same vectors. Until then its feature table says
  `iron: pass, go: absent`.
- See [`CONFORMANCE.md`](CONFORMANCE.md) §2.3 and [`GO-PARITY.md`](GO-PARITY.md)
  for the full rule and Go card plan.

## 12. Implementation cards

| Card range | Work |
|---|---|
| **AUTH-01/C-01..C-06** | Rust AUTH-01 session envelope and scope support; see [`KANBAN.md`](KANBAN.md). These are AUTH-01 subcards, distinct from the standalone board document cards C-00..C-07. C-01..C-06 landed 2026-12-17 on iron; Go parity remains open. |
| **GSC-00..GSC-30** | Go parity work, including the Go envelope and scoped auth; see [`GO-PARITY.md`](GO-PARITY.md). |
| **AUTH-11** | Mail templates and i18n; links must be scope-aware. |
| **B-01** | i18n contract that AUTH-11 depends on. |

## 13. Relationship to later public docs and open items

- [`AUTH_SCOPES.md`](AUTH_SCOPES.md) is the fuller public scope/mount design. It
  keeps per-scope tables, empty default prefix, `/auth` default prefix,
  `/<scope>/auth` for named scopes, distinct cookie names, scope on the
  principal and the Go parity gate `GO-AUTH-01`. It now defers to this file for
  the session value; the superseded top-level map sketch from its earlier
  revision has been replaced by the versioned `{ "v": 2, "scopes": { ... } }`
  envelope with fail-closed parsing.
- Exact field naming for `started_at` vs existing `auth.signed_in_at` must be
  consistent at implementation: `auth.v2` uses `started_at`, legacy
  `auth.signed_in_at` maps to it.
- The exact original card titles behind U1–U17, T1–T10 and the AUTH-01 subcards
  were not kept in the session summary; the lists above are the restated
  implementation plan from the recorded decisions.
- The 16 KiB envelope bound and the exact legacy-key cleanup list are decisions
  written during recovery to close ambiguity; they follow the fail-closed rule
  and can be tuned before code.
- The Go plan distinguishes the canonical `Bindles/ironauth` target from the
  legacy in-repo `Bindles/iron/go/` v0.1 copy; see [`GO-PARITY.md`](GO-PARITY.md)
  and GSC-29.
