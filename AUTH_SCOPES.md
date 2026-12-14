# AUTH_SCOPES.md

**AUTH-01 · multiple auth models and separate mounts**

Status: design for review, 2026-12-14. No code. This is the contract AUTH-01
implements; the card is on [`KANBAN.md`](KANBAN.md). The auth baseline is in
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

**Design: a scoped session envelope.**

One key holds all scopes:

```json
{
  "user":  { "session_version": 4, "csrf": "..." },
  "admin": { "session_version": 1, "csrf": "..." }
}
```

Rules:

- The key is `auth.v2`.
- Read order: `auth.v2` first. If absent, read the legacy flat keys as scope
  `user`. Write `auth.v2` on the next mutation.
- Sign-in rotates the session id but keeps the envelope. It replaces only that
  scope's entry.
- Sign-out removes only that scope's entry and its remember cookie.
- The CSRF token is per scope inside the envelope. A form uses the token for
  its mount.
- The existing `Session` trait does not change. The bridge gains one shared
  helper in `iron-auth-core`; all adapters use it.
- `cycle_id()` with tower-sessions must be tested, not assumed. If it drops
  data, re-insert the envelope after rotation.

Cookies:

| Scope | Session | Remember |
|---|---|---|
| `user` | `_iron_auth_session` | `_iron_auth_session_remember` |
| `admin` | `_iron_auth_admin_session` | `_iron_auth_admin_session_remember` |

Both are `HttpOnly`, `SameSite=Lax`, and `Secure` when configured. A browser can
hold both. Test: sign in as user, then admin, then reload both.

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
| Duplicate throttle budget per scope | low | Document it; a shared limiter is a production concern |
| Go port lacks scopes | high for doctrine | `auth.scopes` stays reference until Go passes; open GO-AUTH-01 |
| Devise test port ignores scopes | medium | AUTH-14 includes `devise_for :admins` cases |

## 11. Go parity

The Go auth port must implement the same scope model, or `auth.scopes` cannot
be a doctrine feature. The Go gate already says: same cases, 100% core, trace
parity. Add `GO-AUTH-01` for scoped tables, cookies and mounts in Go. Until it
passes, the feature table says `iron: pass, go: absent`.

## 12. Test plan

New cases, all at `core`:

1. User signs in. Admin signs in. Both sessions valid.
2. User signs out. Admin session still valid.
3. Admin signs out. User session still valid.
4. A user session cookie cannot open an admin page.
5. A user API token cannot open an admin route.
6. Admin reset mail links to `/admin/auth`, not `/auth`.
7. CSRF token from the user mount fails on the admin mount.
8. Same email registers in both scopes. Two separate accounts.
9. Route prefixes are distinct; a duplicate fails startup.
10. Upgrade: an old flat session is read as `user` and rewritten as `auth.v2`.
11. Migration on SQLite and Postgres creates four tables and prefixed indexes.
12. Rollback drops only the new scope's tables.
13. Hot reload: both scopes stay signed in across a generation swap.
14. The conformance fixture exposes both scopes.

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
changes for the default scope. Every new isolation case passes on iron. The
feature table says `iron: pass, go: absent` until GO-AUTH-01 lands.

**Next:** if this design is accepted, split it into cards: C-01 config and
registry, C-02 session envelope, C-03 adapters, C-04 schema and generator,
C-05 tests, C-06 docs. C-02 must land before any adapter work.
