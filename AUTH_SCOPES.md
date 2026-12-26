# AUTH_SCOPES.md

**AUTH-01 · multiple auth models and separate mounts**

Status: implemented in iron and the in-repo `go/` copy; contract updated
2026-12-20. Design for review 2026-12-14, reconciled with the 2026-12-15 chat
recovery. `AUTH-01/C-01` and `AUTH-01/C-02` landed in `iron-auth-core` on
2026-12-17 (commit `6a541d2`). `AUTH-01/C-03..C-06` landed on 2026-12-17:
scoped session handling in core, the Axum bridge and iron facade, per-scope
prefixed tables and migrations, the `iron generate auth <Scope>` generator,
isolation tests, shared `auth.scopes` vectors and the reference app's `admin`
scope. Go parity in the in-repo `go/` copy landed on 2026-12-18 under
`GO-AUTH-01` (both scopes, the `auth.v2` envelope, the legacy `auth.scopes`
vector and the shared `auth.scopes` case). On 2026-12-20 the shared
`devise_for :admins` case (A2-15) landed for two scopes on `/auth` and
`/admin/auth` (register, sign in, isolated sign-out and cross-scope CSRF
refusal) and passes on iron and the in-repo Go host with the same `cases_hash`
(shared kit 100/100, 99 core, at fixture spec v11). The canonical `Bindles/ironauth` scoped port is in review on PR #1 (branch `feat/scopes` at `63afe8a`, five commits from base `main` `d58f4f5`; open, not merged, `go/v1.0.0` not tagged): scoped auth, `auth.scopes` vectors/drift sync, default `MinPasswordLength` 15, one-use TOTP replay, scoped throttle tests (Go plus Rust per-mount test `t12_scoped_throttle_budgets_are_per_mount`) and scoped benchmarks (`f06bc1b`) pass local Go checks and the PR `test` check; `da15527` records benchmark medians and SQLite/Postgres migration/rollback notes. GSC-24 and GSC-27 are done on the branch; GSC-25 is an explicit non-goal, GSC-28 has SQL notes but no SQL adapter test, and GSC-29/30 stay open. Go passkey parity (A2-20) stays blocked on A2-05 and an ADR-001 owner decision. This is the contract
AUTH-01 implements; the card is on [`KANBAN.md`](KANBAN.md). The session value format (versioned envelope, field
rules, migration and U1–U17/T1–T10 test IDs) is normative in
[`auth-v2-session-envelope.md`](auth-v2-session-envelope.md); the Go plan is
[`GO-PARITY.md`](GO-PARITY.md). The auth baseline is in
[`BATTERIES.md`](BATTERIES.md) §4.

The handoff design assumed the default tables were `auth_users`. They are not.
The checked default schema is `users`, `auth_tokens`, `auth_api_tokens` and
`auth_totp` (`crates/iron-auth-core/src/schema.rs`). This document uses the
real names and the real config types.

---

## 0. Goal

Let one iron app run more than one auth identity. A `User` and an `Admin` get
their own table set, cookie pair, routes, mail and rules. Each can be signed in
at the same time. Signing out of one does not touch the other.

Why it matters: Devise apps commonly have `User` and `Admin`. Without scopes,
those apps cannot move to iron. This is the largest remaining gap in the 1:1
claim.

Non-goals for this card: per-model module selection (AUTH-02), view overrides
(AUTH-10), new OAuth providers (AUTH-12). AUTH-01 builds the seam they plug
into.

## 1. The model: a scope

A scope is a named auth identity. It owns:

- one user table set,
- one token table set,
- one cookie pair,
- one route prefix,
- one `AuthConfig`,
- one mailer.

Default scope: `user`. It keeps today's tables, routes and cookies. Nothing
moves for an app that does not opt in.

A scope name is a slug: lowercase letters, digits and `_`, at most 32
characters. Reserved: `auth`, `__conformance`. Duplicate names and duplicate
route prefixes fail at startup, not at request time.

## 2. Schema

Decision: one table set per scope. No shared table with a `scope` column.

Why: a missing `WHERE scope = …` becomes a cross-scope login. Separate tables
make that bug impossible. Devise also uses separate model tables.

| Scope | Users | One-time tokens | API tokens | TOTP |
|---|---|---|---|---|
| `user` (existing) | `users` | `auth_tokens` | `auth_api_tokens` | `auth_totp` |
| `admin` (new) | `admin_users` | `admin_auth_tokens` | `admin_auth_api_tokens` | `admin_auth_totp` |

Rules:

- The default prefix is **empty**. It keeps the four current names exactly.
- A named scope prefixes every table with `<scope>_`.
- Every table keeps the current columns. No new column on the user table.
- Index names are prefixed too: `index_admin_users_on_email`, and so on.
  Index names are schema-global in Postgres; an unprefixed copy would collide.
- Foreign keys point at that scope's user table only.
- SQLite needs foreign keys on. The migration sets it per connection.
- The table prefix comes from config, not from string building at query time.
- One idempotent migration per scope creates its four tables. The default
  scope's migration is a no-op when the tables exist.

`AuthStore` must take the prefix and use it for every table and index name.
That is the largest single change in the card. The store stays one instance per
scope; its trait does not change.

## 3. Routes

Default scope keeps `/auth`. Existing links and bookmarks keep working.

New scopes use `/<scope>/auth` by default:

| Route | Scope |
|---|---|
| `/auth/login` | `user` |
| `/auth/password/forgot` | `user` |
| `/admin/auth/login` | `admin` |
| `/admin/auth/password/forgot` | `admin` |

The prefix is `AuthConfig::path_prefix`, which already exists. The generator
writes the chosen prefix.

Route rules:

- The full route set is identical per scope: login, register, logout, reset,
  confirmation, unlock, magic, TOTP, account, session, API tokens, OAuth.
- `path_prefix` is never `/`.
- Two scopes cannot share a prefix. Startup check.
- The auth router mounts before app catch-alls. Axum's nest-conflict panic is
  the backstop.
- Link building uses `config.path_prefix`, never a hard-coded `/auth`. Audit
  every hard-coded string. The existing `after_sign_out_path` fix-up is the
  pattern to follow.

## 4. Config

One `AuthConfig` and one `CookieConfig` per scope. No inheritance layer. The app
builds each pair and registers it.

New fields:

| Type | Field | Meaning |
|---|---|---|
| `AuthConfig` | `scope` | The slug. `user` by default. |
| `AuthConfig` | `table_prefix` | Empty for the default scope, `<scope>_` otherwise. |
| `CookieConfig` | `session_name` | `_iron_auth_session` today; `_iron_auth_<scope>_session` for a new scope. |
| `AuthConfig` | `after_sign_in_path` | Already exists; per scope. Admin goes to `/admin`. |
| `AuthConfig` | `after_sign_out_path` | Already exists; per scope. |
| `AuthConfig` | `google` | Already exists; per scope. Admin Google is a separate client, or off. |

The remember cookie is derived from the session cookie name, as it is today
(`format!("{}_remember", cookies.session_name)` in `service.rs`). Distinct
names are mandatory. A duplicate fails startup.

The mailer is per scope. `install_auth_in(scope, config, cookies, mailer)`. The
default `install_auth(config)` becomes a wrapper for scope `user` with
`CookieConfig::default()`; `install_auth_with_mailer(config, mailer)` becomes
`install_auth_in("user", config, CookieConfig::default(), mailer)`.

## 5. Service and API

`AuthRegistry` holds one `Auth` per scope. The app owns it, like
`AppServices`. `app.auth("admin")` returns that scope's service. An unknown
scope is a startup error, not a `None` at request time.

`Principal` gains a `scope` field:

```rust
pub struct Principal {
    pub scope: String,
    pub subject: i64,
    pub tenant: Option<String>,
    // ... the existing fields
}
```

A token or session from one scope can never produce a principal for another.

Request guard: keep `Authenticated` for the default scope. Add
`Authenticated<Scope>` using a marker type per scope. Existing code compiles
unchanged. View helpers: `current_user()` stays default; `current_in("admin")`
for others.

The API token guard binds to the scope. A user token on an admin route is
`401`, never `403`: the token is not a valid credential for that mount.
`iron::policy` receives the principal with its scope, so a policy can refuse a
principal from the wrong scope.

## 6. Session and cookies — the hard part

Today the Axum bridge does this on sign-in:

```rust
async fn regenerate(&mut self) -> Result<(), SessionError> {
    self.inner.cycle_id().await.map_err(backend)?;
    self.inner.clear().await;
    self.csrf = new_csrf();
    // ...
}
```

`crates/iron-auth-axum/src/lib.rs` lines 288–291. The `clear()` wipes the whole
session. With two scopes, signing into admin would sign the user out. That is
the top risk.

**Design: the versioned `auth.v2` scoped session envelope.** The full field
contract, fail-closed checklist, legacy migration and test IDs are in
[`auth-v2-session-envelope.md`](auth-v2-session-envelope.md). The rules
AUTH-01 must meet are:

One session key `auth.v2` holds **one JSON string** keyed by scope:

```json
{
  "v": 2,
  "scopes": {
    "user": {
      "user_id": "42",
      "session_version": 4,
      "csrf": "...",
      "started_at": 1765800000
    },
    "admin": {
      "user_id": "7",
      "session_version": 1,
      "csrf": "...",
      "started_at": 1765800300
    }
  }
}
```

- `v` must be exactly `2`. `scopes` is an object keyed by scope name; an empty
  `scopes` object is valid and means signed out.
- Each scope entry has canonical non-negative decimal string `user_id`,
  non-negative integer `session_version`, non-empty per-scope `csrf`, and
  integer `started_at` in Unix seconds. The envelope is capped at 16 KiB UTF-8;
  unknown extra fields are not trusted.
- Read `auth.v2` once per request. If it is present and malformed, wrong type,
  missing a required field, has an invalid or reserved scope name, exceeds the
  size limit, or has an unsupported version, **fail closed for every scope**.
  Never keep a partial parse and never fall back to legacy flat keys.
- If `auth.v2` is absent, read the legacy flat keys (`auth.user_id`,
  `auth.session_version`, `auth.signed_in_at` and the legacy CSRF key) as scope
  `user` only. Writes emit `auth.v2` only and remove only the legacy signed-in
  keys; pending `auth.totp_*` and non-auth app keys stay untouched.
- A stale `session_version`, an expired timeout, or a missing/locked/unconfirmed
  account clears only that scope's entry; other scopes stay authenticated.
- Sign-in snapshots the full envelope, regenerates the session id, replaces only
  the acting scope's entry and writes the full envelope back. Other scope
  entries stay byte-for-byte intact. If `cycle_id()` or a custom backend drops
  data during rotation, re-insert the complete envelope before commit.
- Sign-out removes only that scope's entry and its remember cookie/token. If no
  scope entries remain, write `{ "v": 2, "scopes": {} }`; never resurrect legacy
  keys.
- CSRF is per scope inside the envelope. A form on one mount uses that scope's
  token; a token from another scope is rejected.
- Non-auth session data stays outside `auth.v2` and is not wiped on scope
  sign-out.
- The existing `Session` trait does not change. The bridge gains one shared
  helper in `iron-auth-core`; all adapters use it.

Cookies:

| Scope | Session | Remember |
|---|---|---|
| `user` | `_iron_auth_session` | `_iron_auth_session_remember` |
| `admin` | `_iron_auth_admin_session` | `_iron_auth_admin_session_remember` |

Both are `HttpOnly`, `SameSite=Lax`, and `Secure` when configured. A browser can
hold both. Test: sign in as user, then admin, then reload both (T1).

## 7. Migration path from one User model

Zero data movement. No forced logout. Nine steps.

1. Add `scope` and `table_prefix` to `AuthConfig`, and the scoped name to
   `CookieConfig`. Default `user` and empty. Existing behaviour is unchanged.
2. Add `AuthRegistry`. `install_auth` registers one scope. Old signatures stay
   as wrappers.
3. Add the `auth.v2` session envelope with legacy fallback.
4. Change `regenerate` and sign-out to touch one scope only.
5. Add `install_auth_in(scope, config, cookies, mailer)` and the scoped
   extractor. The core already has `Auth::new(store, config, cookies)`;
   `Application::install_auth(config)` is the facade wrapper that uses the
   default cookie settings.
6. Add `iron g auth <Scope>`: migration for four tables, mount, mailer wiring,
   view path.
7. Add isolation tests: sessions, CSRF, cookies, tokens, mail links, routes.
8. Add a second scope to the reference app and the conformance fixture.
9. Update docs and the auth manual.

Upgrade promise: an app that does nothing keeps its tables, routes, cookies and
sessions. Scopes are opt-in.

Rollback: drop the new tables and remove the mount. The default scope is
untouched.

## 8. What changes per crate

| Crate | Change | Size |
|---|---|---|
| `iron-auth-core` | scope in config, registry, session envelope, principal scope, schema naming | large |
| `iron-auth-http` | path and cookie helpers per scope | small |
| `iron-auth-axum` | registry state, scoped extractor, bridge envelope | medium |
| `iron-auth-actix` | same as Axum | medium |
| `iron` facade | `install_auth_in`, registry in `AppServices` | medium |
| `iron-cli` | `g auth <Scope>` | medium |
| `iron-admin` | optional: mount the admin scope | small |
| docs | every auth example, a new multi-scope page | medium |

## 9. Cost

Rough, not a commitment. One engineer who knows the code.

| Work | Days |
|---|---|
| Config, registry, store binding | 2 |
| Session envelope and `regenerate` fix | 2–3 |
| Scoped extractors in two adapters | 2 |
| Schema, migrations, generator | 2 |
| Isolation tests | 2 |
| Docs and reference app | 1–2 |
| **Total** | **11–14** |

Risk-adjusted: add 2 days for the tower-sessions rotation behaviour and for
SQLite/Postgres migration differences.

**Cheap version:** registry, per-scope store and mounts, but keep the
`clear()` behaviour. Signing into admin signs the user out. That is 4–5 days
and a bad experience. Not recommended.

**Cut for a later card:** scoped extractors (use service calls), `iron-admin`
wiring, Go parity. Each cut leaves the feature iron-only or awkward. State it
in the claim.

## 10. Risks

| Risk | Severity | Mitigation |
|---|---|---|
| Sign-in wipes the other scope's session | high | Scoped envelope; test both sessions before and after rotation |
| Cookie name collision | high | Derive from scope; fail startup on duplicates |
| Cross-scope token login | high | Separate tables; scope on the principal; test a user token on an admin route |
| CSRF token from the wrong scope | medium | Per-scope token; test a form on each mount |
| Route prefix collision | medium | Startup validation; reserved names |
| Same email in two scopes | medium | Allow it; document it; never auto-link across scopes |
| Admin reset mail points to the user mount | medium | Per-scope config and mailer; assert the link prefix |
| Existing sessions logged out on upgrade | medium | `auth.v2` with legacy fallback |
| Extractor change breaks users | medium | Keep `Authenticated` as the default; add the scoped form |
| Migration drift between SQLite and Postgres | medium | One migration per scope, tested on both |
| Index name collision | medium | Prefix index names with the scope |
| Duplicate throttle budget per scope | low | Both ports keep a throttle map per `Auth`/mount: each scope has its own account and IP counters, with tests on canonical PR #1; a shared IP limiter across mounts is a deployment concern |
| Canonical Go port lacks scopes | high for doctrine | The in-repo Go copy passes `auth.scopes` and the admin-scope case. Canonical `Bindles/ironauth` main `d58f4f5` still has no scopes code, but PR [#1](https://github.com/Bindles/ironauth/pull/1) on branch `feat/scopes` (`da15527`) adds scopes, the shared vectors, drift sync and one-use TOTP replay; local Go checks and CI `test` pass. Pending merge/tag, canonical stays `go: absent`; remaining gaps are in [`GO-PARITY.md`](GO-PARITY.md) (GSC-24 and GSC-27 done on the branch; GSC-25 explicit non-goal; GSC-28 docs notes only, no SQL adapter test; GSC-29/30 open) |
| Devise test port ignores scopes | low | Addressed 2026-12-20: the shared `auth.devise.admin_scopes` case covers `/auth` and `/admin/auth` end to end (A2-15) |

## 11. Go parity

The Go auth port must implement the same scope model, or `auth.scopes` cannot
be a doctrine feature. The Go gate already says: same cases, 100% core, trace
parity. Add `GO-AUTH-01` for scoped tables, cookies and mounts in Go; its card
plan is GSC-00..GSC-30 in [`GO-PARITY.md`](GO-PARITY.md). The in-repo `go/`
copy passes both scopes on the legacy `auth.scopes` vector and the shared
`auth.scopes` case on 2026-12-18, and derives a named scope's prefix from
`Scope` the same way as Rust `resolve_scope_fields`. Canonical `Bindles/ironauth`
main `d58f4f5` still lacks scopes, but **PR [#1](https://github.com/Bindles/ironauth/pull/1)** (branch `feat/scopes`, head `63afe8a`, five commits from base `d58f4f5`) implements the port: scoped `auth.v2` envelope, registry collision checks, legacy migration, per-scope CSRF/cookies/sign-out/mail links/OAuth state/TOTP challenge keys, scoped API-token and remember-token isolation, `MinPasswordLength` 15, one-use TOTP replay (`Store.ConsumeTOTPStep`, `User.TOTPLastUsedStep`, atomic `MemoryStore` compare-and-set), scoped throttle-isolation tests and scoped benchmarks in `PERFORMANCE.md` (`f06bc1b`, `da15527`). Default cookies remain `_iron_session` and `_iron_session_remember` (named scope `_iron_auth_<scope>_session`), documented against Rust `_iron_auth_session` in canonical `PARITY.md`. Local Go 1.27.5 checks pass (`go vet ./...`, `go test ./...`, `go test -race ./...`, `go test ./conformance` and the drift test against this workspace's vectors), and PR check `test` is green; the PR is open and mergeable, not merged, and `go/v1.0.0` is not tagged. Canonical feature table therefore stays `iron: pass, go: absent` until merge/tag (GSC-30).

Checked 2026-12-15 against canonical `Bindles/ironauth` main `00e0ee1` and
rechecked 2026-12-20 against public main `d58f4f5` (commit `d58f4f59`): baseline
`go test ./...` and `go vet ./...` pass there (63 pass, 0 fail, 1 skip), but
main still has no scopes, `SignOut` destroys the whole session and revokes
remember tokens, `MinPasswordLength` defaults to 12 vs Rust 15, the shared
session store seam is not shipped, and the TOTP one-use replay gap in
[`Bindles/ironauth/PARITY.md`](https://github.com/Bindles/ironauth/blob/main/PARITY.md)
was open; PR #1 addresses the scopes, defaults and TOTP gaps pending merge.
GSC-25 records the shared session store as an explicit non-goal for this release
(in-memory only). Its `DECISIONS.md` ADR-001 keeps passkeys/WebAuthn out of
scope for 1.x. The legacy in-repo `go/` v0.1 copy has an unpublished
`SessionBackend` seam and Postgres adapter and already defaults to 15, but
predates TOTP and API-token parity; GSC-29 still decides its fate. Auth cases
are HTTP-only; `auth.scopes` vectors are in both copies of
`conformance/vectors.json` on PR #1 and pass the drift test there (see
[`CONFORMANCE.md`](CONFORMANCE.md) §2.3); canonical `main` still has the four
legacy cases until the PR merges.

## 12. Test plan

The canonical session-envelope unit tests are **U1–U17** and the shared HTTP
integration tests are **T1–T10**; the full definitions are in
[`auth-v2-session-envelope.md`](auth-v2-session-envelope.md) §10. T1, T3 and
T7 are the cross-scope sign-in/sign-out proofs; T4 proves a server-side version
bump or timeout clears only one scope. These tests are `core`.

In addition to those shared cases, AUTH-01 needs these schema, mount, fixture
and migration checks at `core`:

1. Route prefixes and cookie names are distinct; a duplicate fails at startup.
2. Migration on SQLite and Postgres creates four tables and prefixed indexes.
3. Rollback drops only the new scope's tables.
4. Hot reload: both scopes stay signed in across a generation swap.
5. The conformance fixture exposes both scopes.
6. Admin reset mail links to `/admin/auth`, not `/auth` (also T10).
7. Same email registers in both scopes as two separate accounts (also T8).
8. A user session cookie cannot open an admin page (also T2).
9. A user API token on an admin route returns 401, not 403 (also T5).
10. CSRF token from the user mount fails on the admin mount (also T6).

`U1–U17` and `T1–T10` are restated from the recovered chat plan; the additional
checks preserve the earlier public test plan.

## 13. Open decisions, with the recommendation

| Decision | Recommendation |
|---|---|
| Tables per scope or shared with a column | Per scope. Isolation beats table count. |
| Default table prefix | Empty. Keep `users` and `auth_*`; do not rename a shipped table. |
| Session envelope or one-time logout | Envelope. No forced logout. |
| Same email in two scopes | Allow. They are separate identities. |
| Default route prefix | Keep `/auth`; new scopes use `/<scope>/auth`. |
| Scope string | `user` and `admin`, singular. Paths are separate. |
| Ship an admin scope built in | No. Generate it. The framework stays neutral. |

## 14. Done when

A fresh app can add an admin scope with one command. Both scopes sign in, sign
out and reload independently. No existing route, cookie, table or session
changes for the default scope. Every `U1–U17` and `T1–T10` case and the
additional scope checks pass on iron. Shared `auth.scopes` vectors are added to
both copies of `conformance/vectors.json` first and failed in both ports until
Rust AUTH-01 and the in-repo Go port (`GO-AUTH-01`, 2026-12-18) passed. The
canonical `Bindles/ironauth` feature table says `iron: pass, go: absent` until
GSC-20 is merged and tagged; PR #1 (`feat/scopes` at `63afe8a`) passes the
scope port and drift test locally and in CI, but is open, not merged, and
`go/v1.0.0` is not tagged.

**Progress (2026-12-17):** `AUTH-01/C-01..C-05` landed on 2026-12-17.
`iron-auth-core` wraps every request session in `ScopedSession`, reads and
writes the `auth.v2` envelope, scopes metadata and TOTP keys, keeps CSRF per
mount, and carries `Principal.scope`. `iron-auth-axum` uses per-scope
anonymous CSRF and rotation that preserves other scopes. The iron facade adds
`install_auth_in(scope, config, mailer)`, `auth_in(scope)`, `auth_scopes()`,
`AuthConfig::for_scope`, a prefixed ORM adapter and `scoped_migrations` that
add four prefixed tables with prefixed indexes per named scope; rollback drops
only those four tables. `iron generate auth <Scope>` writes `src/auth_<scope>.rs`,
`views/auth/<scope>/.keep` and `AUTH_SETUP_<scope>.md`. T1–T10 pass in
`crates/iron-auth-core/tests/scopes.rs`; facade schema, rollback, duplicate and
isolation tests pass in `crates/iron/tests/auth_scopes.rs` (SQLite); the fixture and
reference app expose `admin` at `/admin/auth`. Both open AUTH-01 checks are now
closed. `both_scopes_stay_signed_in_across_a_generation_swap` in
`crates/iron/tests/auth_scopes.rs` signs in to both mounts, swaps the app
generation with `Application::from_services`, reinstalls both scopes and
checks that both sessions survive; named-scope session stores now live in
`HostServices` so a generation swap keeps them. `scoped_auth_migrations_work_on_postgres`
in `crates/iron/tests/auth_scopes_postgres.rs` is ignored by default and ran
against PostgreSQL 19 on 2026-12-17: nine prefixed tables and their indexes,
idempotent re-run, both scopes' register/sign-in and admin rollback all pass.
`auth.scopes` is the fifth case in both copies of `conformance/vectors.json`
and passes in the Rust runner.

| Feature | Iron | Go (in-repo) | Canonical `ironauth` |
|---|---|---|---|
| `auth.scopes` | pass | pass (GO-AUTH-01) | PR #1 open (`feat/scopes` at `63afe8a`): vectors, drift test and local/conformance Go checks pass; not merged or tagged, so still `go: absent` on main |
| `devise_for :admins` shared case | pass | pass (in-repo fixture) | not claimed |
| Passkey ceremonies | pass (browser ceremony test; live CI runs 50629977190 and 50632354672) | absent | absent; `DECISIONS.md` ADR-001 keeps passkeys out of scope for 1.x (A2-20 blocked on A2-05 and an owner decision) |

**Next:** The in-repo Go fixture includes `/admin/auth` and the shared `auth.scopes`
and `devise_for :admins` cases pass on both hosts. Canonical Go scope parity
is in review on [PR #1](https://github.com/Bindles/ironauth/pull/1) (branch
`feat/scopes` at `63afe8a`): review and merge are needed before the
`go/v1.0.0` tag and GSC-30 closeout. GSC-24 (Go and Rust scoped throttle tests)
and GSC-27 (scoped benchmarks recorded in canonical `PERFORMANCE.md`) are done on the
branch; GSC-25 is an explicit non-goal, GSC-28 has SQL notes but no SQL adapter
test, and GSC-29/30 stay open (see [`GO-PARITY.md`](GO-PARITY.md)). Go passkey
parity stays blocked (A2-20) on A2-05 and an ADR-001 owner decision. Scoped extractors and
`iron-admin` integration remain follow-up work; service calls and
`app.auth_in(scope)` cover scoped access now.
