# One auth layer. Every Rust host.

Status: **Phase 1 core and four full native framework adapters**. This page is
the product spec and the build map. The core service, the typed
`Principal`/`Decision` API, the Axum adapter, the full Actix, Poem and Rocket
browser-route adapters with their bearer seams, the core-backed `iron::auth`
service, the HTTP parity harnesses and the external API fixture are in the
tree. The 45 old iron tests pass unchanged. `iron-auth-sqlx` adds the SQLite,
PostgreSQL and MySQL SQLx stores and migrations. This is not a released product.

Date: December 10, 2026. Six-month window: June 10, 2027. Four-month fast path:
April 10, 2027.

Read [the current auth manual](AUTH.md) for what ships today.
[AUTH_CRATES.md](AUTH_CRATES.md) is the first design of the core, Axum and iron
split. This page widens that design to Actix-web, Poem, Rocket, more stores,
docs, site pages, blogs and demos.

## The product in one page

One authentication implementation. Five Rust hosts.

| Host | Adapter | What the host writes |
|---|---|---|
| Axum | `iron-auth-axum` | `merge(router(auth))`, one session layer |
| Actix-web | `iron-auth-actix` | `service(scope(auth))`, one `actix-session` middleware, `CurrentUser`; bearer seam for API routes |
| Poem | `iron-auth-poem` | `route(auth)`, `.data(auth)`, one `ServerSession` middleware; bearer seam for API routes |
| Rocket | `iron-auth-rocket` | `routes(auth)`, `.attach(Fairing)`, `.manage(auth)`, one `CurrentUser` guard; bearer seam for API routes |
| iron | `iron::auth` module | `install_auth(config)` |

The host supplies three things:

1. A store for users, one-time tokens and TOTP rows.
2. A per-request session.
3. A mailer, if it wants recovery, confirmation, unlock or magic links.

The product supplies the rules, routes, pages, JSON, tokens, TOTP, errors,
schema and the test contracts.

```text
                    iron-auth-core
                   /      |      \
        iron-auth-axum  iron-auth-actix  iron-auth-poem
             |               |               |
        iron-auth-rocket   iron::auth   iron-auth-stores
                                                    |
                                  sqlx / sea-orm / diesel
```

The fourth line is the point. The full HTML adapters call the same
`Auth::handle`; the bearer adapters call the same semantic `Auth::authenticate`
and share `Principal`/`Decision`. Every store implements the same `AuthStore`.
Every session implements the same `Session`. A bug fixed in the core is fixed
on every host.

## Why this product

The current `iron::auth` is a complete Devise-shaped layer. It has registration,
Argon2id passwords, server-side sessions, recovery, confirmation, lockout,
remember-me, tracking, magic links, account editing, TOTP with recovery codes
and optional Google. It has 45 tests. It works in iron, and its router mounts in
Axum, but `Auth` still needs iron's `Database` and `SessionStore`. It is not
standalone.

That is a product limit, not a bug. A team on Axum, Actix, Poem or Rocket should
not need iron's controller pipeline to get the same auth surface. A team on iron
should not lose its current API. A team on SQLx should not need iron's ORM.

The market gap is narrow and real:

- Axum has `axum-login`, but it models "logged in or not". It does not ship
  recovery, confirmation, lockout, TOTP, magic links or a one-time-token store.
- Actix has `actix-session`, `actix-web-httpauth` and examples. Not one complete
  auth product with the same rule set.
- Poem has a small middleware ecosystem. Rocket has guards and cookies, but no
  complete auth layer with recovery and TOTP.
- Auth0, Clerk and WorkOS are hosted services. They move users and sessions out
  of the application and add a network hop. Some teams want the library.
- The Go port proves that one behaviour contract can live in two runtimes. This
  product proves that one contract can live in five Rust hosts.

The promise is not "auth is easy". The promise is "the boring auth surface is
already written, tested and documented, and it fits the host you have".

## Who it is for

| User | Job | What success looks like |
|---|---|---|
| Axum product team | Add auth without adopting iron | `iron-auth-axum` and `iron-auth-sqlx` in `Cargo.toml`; one router and one migration set |
| Actix product team | Keep Actix and get the full flow | One `scope`, one session middleware, the same pages |
| Poem product team | Keep Poem's small core | One route, one session middleware, the same JSON |
| Rocket product team | Keep Rocket's guards and fairings | One `mount`, one fairing, a `CurrentUser` guard |
| iron application | Keep the current API | `install_auth` still works; 45 tests still pass |
| Library author | Build a store or adapter | Two traits, one conformance suite, one guide |
| Operator | Run it in production | Named limits, no silent migrations, a security checklist |
| Evaluator | See it work in five minutes | A runnable demo for every adapter and store |

The product is for teams that want users in their database, sessions in their
stack, and the auth surface in their code. It is not for teams that want a
hosted identity provider.

## Scope

### Committed

| Work | Why it is committed |
|---|---|
| Core extraction | One implementation, five hosts |
| iron adapter | The current API and 45 tests are the gate |
| Axum adapter | The first host, and the current router |
| Actix-web adapter | The second largest Rust web framework |
| Poem adapter | A small, modern host with a built-in session feature |
| Rocket adapter | A distinct guard and fairing model; proves the core is neutral |
| SQLx stores | SQLite, PostgreSQL and MySQL |
| SeaORM stores | SQLite, PostgreSQL and MySQL |
| Redis session store | A shared server-side session store for more than one host |
| Docs, site, blogs, build log | The product is not real if it is not readable |
| One demo per adapter | Every host has a five-minute path |
| One demo per committed store family | The store contract is visible |
| One HTTP parity suite | Every adapter answers the same 25 cases |
| One store conformance suite | Every store answers the same 12 cases |

### Staged with a go/no-go

| Work | Decision point |
|---|---|
| Diesel stores | End of Week 20; keep if the async wrapper and the contract are clean, drop if it needs a second query model |
| `iron-auth-session` for Rocket | Week 10; use a maintained Rocket session crate if it passes the session contract, otherwise ship the small store |
| PostgreSQL/MySQL in the demo stack | Week 8; Docker Compose only if CI and local runs share one file |
| A hosted demo instance | Week 23; static docs first, one live Axum demo if the deploy is boring |

### Not in this product

- Passkeys and WebAuthn in the main auth router and UI. The Rust-only
  `iron-auth-passkey` crate holds the ceremony and credential layer, but no
  auth route mounts it yet; Go has no passkey layer.
- An administrator UI.
- A provider table beyond optional Google.
- SMS, push or hardware keys.
- A hosted auth service.
- A background mail queue inside the auth crates.
- Automatic migrations.
- A cross-framework performance ranking.
- A security audit claim.

The product can add passkeys later. It must not pretend to have them now.

## Product promises

Each promise has a check. A promise without a check is marketing. These checks
are release gates: in Phase 1 the parity suite runs against Axum and iron, and
the all-host and all-store rows describe the release target.

| # | Promise | Check |
|---|---|---|
| P1 | The same user-visible flow on every adapter | One 25-case HTTP parity suite runs against five routers |
| P2 | The same store rules on every store | One 12-case store contract runs against every committed store |
| P3 | The host owns the session | A missing session layer is a startup error or a 500, never a silent anonymous session |
| P4 | The host owns the migration | No store or adapter runs a migration on construction |
| P5 | The current iron API stays | The 45 auth tests and the external API fixture pass |
| P6 | One security rule set | One security suite runs on every adapter and store |
| P7 | Docs match code | `bun run check:docs` and `bun run check:links` pass |
| P8 | Demos run | Each demo has a CI smoke test: start, `GET /auth/login` 200, register, sign in |
| P9 | Limits are named | Every adapter and store page has a "what it does not do" section |
| P10 | The build is visible | A green commit and push each working day, with a build-log entry |

## Architecture

### Crates

| Crate | Role | Framework | Database |
|---|---|---|---|
| `iron-auth-core` | Rules, pages, tokens, TOTP, typed `Principal`/`Decision`, `AuthStore`, `Session`, schema data, memory store | No | No |
| `iron-auth-http` | Status, headers, cookies, security headers and challenge rendering | No | No |
| `iron-auth-migrations` | Canonical SQL files per backend, migration metadata, schema checks | No | No driver |
| `iron-auth-axum` | Axum router, `tower-sessions` bridge, `current_user` helper, native `Authenticated` extractor | Axum | No |
| `iron-auth-actix` | Full browser-route `scope`, `actix-session` bridge, `CurrentUser`, `current_user`; native bearer extractor, `FromRequest` principal, `Next` middleware | Actix | No |
| `iron-auth-poem` | Full browser-route `route`, `poem::session` bridge, `CurrentUser`, `current_user`; native bearer extractor and challenge | Poem | No |
| `iron-auth-rocket` | Full browser-route `routes`, `Fairing`/`RocketSessions` bridge, `CurrentUser`, `current_user`; native bearer guard and challenge | Rocket | No |
| `iron-auth-sqlx` | SQLx stores for SQLite, PostgreSQL and MySQL | No | SQLx |
| `iron-auth-sea-orm` | SeaORM stores for SQLite, PostgreSQL and MySQL | No | SeaORM |
| `iron-auth-diesel` | Diesel stores, staged | No | Diesel |
| `iron-auth-session-sqlx` | Server-side session store over SQLx, shared by adapters | No | SQLx |
| `iron-auth-session-redis` | Server-side session store over Redis | No | Redis |
| `iron-auth-conformance` | Shared store, session and HTTP test harnesses; dev only | All | All |
| `iron::auth` | Core-backed adapter module; current paths and 45 tests | iron | iron ORM |

**Status.** `iron-auth-core`, `iron-auth-http`, `iron-auth-axum`,
`iron-auth-actix`, `iron-auth-poem`, `iron-auth-rocket`, `iron-auth-passkey`
and `iron::auth` are in the tree. The migration, SQLx, SeaORM, Diesel,
session-store and conformance crates are planned.

The first three columns are the dependency rule:

- Core depends on no framework, no SQL driver and no iron type.
- An adapter depends on core, never on another adapter.
- A store depends on core and migrations, never on an adapter.
- The iron module depends on core and iron. `iron` never depends on an adapter
  crate, because that would create a cycle.
- Conformance may depend on everything, because it is a test crate.

`cargo tree -p iron-auth-core` must show no `axum`, `actix-web`, `poem`,
`rocket`, `iron`, `sqlx`, `sea-orm`, `diesel`, `tower-sessions` or `redis`.

### The core contract

The core is one state machine, one store trait and one session trait.

```rust
pub trait AuthStore: Send + Sync {
    // Users
    async fn find_user_by_id(&self, id: i64) -> Result<Option<AuthUser>, StoreError>;
    async fn find_user_by_email(&self, email: &str) -> Result<Option<AuthUser>, StoreError>;
    async fn find_user_by_oauth_subject(&self, subject: &str)
        -> Result<Option<AuthUser>, StoreError>;
    async fn insert_user(&self, user: AuthUser) -> Result<AuthUser, StoreError>;
    async fn update_user(&self, id: i64, patch: UserPatch) -> Result<(), StoreError>;
    async fn change_email(&self, id: i64, patch: UserPatch)
        -> Result<(), StoreError>;

    // One-time tokens
    async fn find_token(&self, digest: &str, purpose: TokenPurpose)
        -> Result<Option<AuthToken>, StoreError>;
    async fn consume_token(&self, digest: &str, purpose: TokenPurpose)
        -> Result<Option<AuthToken>, StoreError>;
    async fn replace_tokens(&self, user_id: i64, purpose: TokenPurpose,
        tokens: &[AuthToken]) -> Result<(), StoreError>;
    async fn delete_tokens(&self, user_id: i64, purpose: TokenPurpose)
        -> Result<u64, StoreError>;
    async fn count_tokens(&self, user_id: i64, purpose: TokenPurpose)
        -> Result<u64, StoreError>;

    // TOTP
    async fn find_totp(&self, user_id: i64) -> Result<Option<Totp>, StoreError>;
    async fn upsert_totp(&self, totp: Totp) -> Result<(), StoreError>;

    // Compound writes; each one is a transaction
    async fn record_sign_in(&self, id: i64, patch: UserPatch,
        remember: Option<AuthToken>) -> Result<(), StoreError>;
    async fn set_password(&self, id: i64, patch: UserPatch)
        -> Result<(), StoreError>;
    async fn lock_account(&self, id: i64, patch: UserPatch)
        -> Result<(), StoreError>;
}
```

```rust
pub trait Session: Send + Sync {
    async fn get(&self, key: &str) -> Result<Option<String>, SessionError>;
    async fn set(&mut self, key: &str, value: String) -> Result<(), SessionError>;
    async fn remove(&mut self, key: &str) -> Result<Option<String>, SessionError>;
    async fn regenerate(&mut self) -> Result<(), SessionError>;
    async fn destroy(&mut self) -> Result<(), SessionError>;
    fn csrf_token(&self) -> &str;
}
```

```rust
impl Auth {
    pub fn new(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
    ) -> Self;
    pub fn with_mailer(self, mailer: Arc<dyn Mailer>) -> Self;
    pub async fn handle(&self, request: RequestData, session: &mut dyn Session)
        -> Reply;
}
```

`Auth` is cheap to clone: the clone shares one `Arc`-backed inner value. The
adapter holds one clone as state and passes another to application routes.

`handle` is the one route every adapter calls. The service methods below are the
API that adapters, demos and application routes use directly. They return
`AuthResult<T>`; the error carries a neutral status, a client message and
optional field errors.

| Group | Methods |
|---|---|
| Registration | `register(email, password, confirmation)` |
| Sign-in and out | `sign_in(email, password, remember, ip, session) -> SignIn`; `sign_in_totp(code, ip, session) -> SignIn`; `current_user(session) -> Option<PublicUser>`; `sign_out(user, session)` |
| Recovery | `request_password_reset(email)`; `reset_password(token, password, confirmation, session)` |
| Confirmation | `confirm(token)`; `resend_confirmation(email)` |
| Unlock | `request_unlock(email)`; `unlock(token)` |
| Magic links | `request_magic_link(email)`; `magic_sign_in(token, remember, ip, session) -> SignIn` |
| TOTP | `begin_totp(user_id) -> (secret, otpauth_url)`; `confirm_totp(user_id, code) -> Vec<String>`; `disable_totp(user_id, code)`; `regenerate_totp_recovery_codes(user_id, code)` |
| Account | `change_email(user_id, email, password) -> PublicUser`; `change_password(user_id, current, new, confirmation)`; `disconnect_google(user_id)` |
| Google (`oauth`) | `google_authorize_url(...)`; `google_sign_in(...)`; `google_callback(...)` |

The exact parameter types are in `AUTH_CRATES.md`; the external API fixture in
Phase 1 is the signature gate. `SignIn` is:

```rust
pub struct SignIn {
    pub user: PublicUser,
    pub remember_token: Option<String>,
    pub totp_required: bool,
}
```

The pending TOTP challenge stays in the session, so `sign_in_totp` needs only
the code, the address and the session. The remember token is returned once and
is stored only as a digest.

Phase 1 implements this whole surface: registration, password and Google
sign-in/out, current-user reads, remember-me resume, reset, confirmation,
magic links, TOTP, account edits and `handle`. The iron service is a thin
wrapper over it, and the external fixture type-checks the service methods,
constructors, migrations and application install calls.

`Auth::handle` owns the route table, CSRF check, page HTML, JSON shapes,
statuses, cookies and security headers. An adapter does five things:

1. Read the request.
2. Enforce the 64 KiB body cap.
3. Load the session.
4. Call `handle`.
5. Write the reply and commit the session.

The adapter never decides who is signed in. The core does. That rule is what
keeps five hosts honest.

`RequestData`, `Reply`, `Cookie`, `Body` and `Params` are neutral values. They
use `http` types where a type is standard, and plain Rust everywhere else.
`CookieConfig { session_name }` is separate from `AuthConfig`, so adding the
session cookie name does not break an exhaustive `AuthConfig` literal.

The full first design is in [AUTH_CRATES.md](AUTH_CRATES.md). This page adds the
multi-framework rules; it does not replace that document. When the two pages
disagree on a core signature, `AUTH_CRATES.md` wins; when they disagree on
scope, adapters or the schedule, this page wins. The schema parity test and the
docs check catch the rest.

### The schema

Five tables, owned by the auth layer:

| Table | Purpose |
|---|---|
| `users` | The auth user row; the application may add columns |
| `auth_tokens` | Reset, confirmation, unlock, remember, magic and recovery tokens |
| `auth_totp` | The authenticator secret and enrollment time |
| `auth_api_tokens` | Scoped API tokens, their expiry and last use |
| `audit_events` | Durable auth security events, with indexes for user, action and time |

`SCHEMA` is data in `iron-auth-core`: tables, columns, types, nullability,
primary keys and indexes. `iron-auth-sqlx` ships one SQL file set per backend.
The iron module renders the same data into `orm::Migration` values.
`crates/iron/tests/auth_schema_parity.rs` renders both and compares every table,
column, type, nullability, key and index. `crates/iron-auth-sqlx/tests/schema_parity.rs`
compares all three SQL sets (and the live SQLite catalogue) with `SCHEMA`. A
schema change is a change in one place and a failing test everywhere else.

The refactor keeps the current schema and `migrations() -> [Migration; 5]`. The
API-token table is the third migration, the audit table is the fourth and the
TOTP replay column is the fifth; all are additive and do not block the split.

The SQLx SQL, the SeaORM entities and the Diesel schema must agree. The store
contract's schema case runs against every backend.

### Migration ownership

| Owner | Format | Who runs it |
|---|---|---|
| `iron-auth-core` | `SCHEMA` data | Nobody |
| `iron-auth-sqlx` | SQL files per backend and `sqlx::migrate::Migrator` | The application |
| `iron-auth-sea-orm` | `sea-orm-migration` over the same SQL | The application |
| `iron-auth-diesel` | `diesel_migrations` over the same SQL | The application |
| `iron` module | `orm::Migration` values | `Application::migrate()` |
| Adapters | No schema | Nobody |

Rules:

1. No library runs a migration when it is constructed.
2. One migration owner per database. Run the iron set or the SQL set, not both.
3. Moving an existing iron database to a SQL store means keeping the tables and
   recording the SQL migration as already applied.
4. An existing `users` table works if it has the auth columns and an `id` key.
   The app adds the columns with its own migration. A different table name or
   key needs a custom `AuthStore`.
5. `auth_tokens`, `auth_api_tokens`, `auth_totp` and `audit_events` are auth-owned. The app must not edit them.
6. Every new column is additive and versioned.

## The adapter contract

An adapter is a thin translation layer. It is about 200 to 350 lines, plus
tests. It must do all of these:

1. Mount the auth surface under `AuthConfig::path_prefix` (default `/auth`).
2. Accept `GET`, `HEAD`, `POST` and the other methods the core knows; return
   `404` for an unknown path and `405` for a wrong method.
3. Read a form body (`application/x-www-form-urlencoded`) or a JSON body.
4. Reject a body over 64 KiB with `413` before the core sees it.
5. Read the CSRF field or `X-CSRF-Token` header.
6. Read the remember cookie by its configured name.
7. Load the session; a missing session layer is a startup error in the demo and
   a 500 at request time, never a silent anonymous session.
8. Call `Auth::handle`.
9. Commit or destroy the session after the call; write the session cookie.
10. Map the neutral `Reply` to the framework response: status, headers,
    `Set-Cookie`, body, and no body for `HEAD`.

The adapter also exposes one convenience for application routes:

```rust
let user: Option<PublicUser> = current_user(&auth, &session).await?;
```

It is optional. A handler can call the service directly. The helper is not a
second auth model.

### Exact adapter exports

Each adapter mounts the full path from `AuthConfig::path_prefix`; the host
mounts the returned router or scope at `/`. A current-user helper is a
convenience over `Auth::current_user`, not a second session model.

| Adapter | Public entry points |
|---|---|
| Axum | `pub fn router(auth: Auth) -> axum::Router;` `pub async fn current_user(&Auth, &TowerSession) -> Result<Option<PublicUser>, AuthError>;` |
| Actix-web | `pub fn scope(auth: Auth) -> actix_web::Scope;` `pub struct CurrentUser(pub Option<PublicUser>);` |
| Poem | `pub fn route(auth: Auth) -> poem::Route;` `pub async fn current_user(&Auth, &poem::session::Session) -> Result<Option<PublicUser>, AuthError>;` `pub struct CurrentUser(pub Option<PublicUser>);` |
| Rocket | `pub fn routes(auth: Auth) -> Vec<rocket::Route>;` (alias `route`) `pub struct Fairing;` `pub struct RocketSessions;` `pub async fn current_user(&Auth, &CookieJar, Option<&RocketSessions>) -> Result<Option<PublicUser>, AuthError>;` `pub struct CurrentUser(pub Option<PublicUser>);` `pub struct Authenticated(pub Principal);` |
| iron | Existing `Auth::router()`, `install_auth`, `ctx.current_user()`; no new public entry point |

### Adapter matrix

| Adapter | Mount | Session source | Extractor | Demo |
|---|---|---|---|---|
| Axum | `router(auth)` merged into `Router` | `tower-sessions` layer | `Authenticated` extractor and `current_user` helper | `examples/auth-axum` |
| Actix-web | `service(scope(auth))` | `actix-session` middleware | `CurrentUser` extractor | `examples/auth-actix` |
| Poem | `route(auth)` plus host routes | `poem::session` `ServerSession` middleware | `CurrentUser` and `Authenticated` extractors | `examples/auth-poem` |
| Rocket | `mount("/", routes(auth))` | Rocket `Fairing` over a `SessionStore` and private cookie | `CurrentUser` and `Authenticated` request guards | `examples/auth-rocket` |
| iron | `install_auth(config)` | iron `SessionStore` | `ctx.current_user()` | `examples/auth-demo` |

Session backends are the host's choice. The adapter documents the supported
ones and refuses to start without one. A cookie-only session is a demo, not a
production auth session, because it cannot be revoked on the server.

## Framework adapters

### Axum

```rust
use axum::{routing::get, Router};
use iron_auth_axum::router;
use tower_sessions::SessionManagerLayer;

let app = Router::new()
    .merge(router(auth))
    .layer(SessionManagerLayer::new(session_store).with_name("_app_session"))
    .route("/dashboard", get(dashboard));
```

- Router state: `Auth`.
- Session: `tower-sessions`; the host owns the layer and the store.
- Extractor: `CurrentUser` from `Auth` state and the session.
- Body: `axum::body::Bytes`, with a 64 KiB cap.
- Response: `axum::response::Response`.
- Tests: `tower::ServiceExt::oneshot` against the real router.

Axum is the first adapter because the current router is already Axum. The
adapter moves the existing `http.rs` glue behind the core `handle`.

### Actix-web

The adapter ships the full browser flow and the native bearer/principal seam:

```rust
use actix_session::{storage::MemorySessionStore, SessionMiddleware};
use actix_web::cookie::Key;
use actix_web::{web, App};
use iron_auth_actix::{scope, ActixAuth, CurrentUser};

let sessions = SessionMiddleware::builder(MemorySessionStore::new(), Key::generate())
    .cookie_name("_app_session".to_string())
    .cookie_secure(false)
    .build();

let app = App::new()
    .app_data(web::Data::new(ActixAuth::new(auth.clone())))
    .wrap(sessions)
    .service(scope(auth))
    .route("/dashboard", web::get().to(|user: CurrentUser| async move {
        user.user().map(|user| user.email.clone()).unwrap_or_default()
    }));
```

- Mount: `service(scope(auth))`; the scope includes `AuthConfig::path_prefix`.
- Session: `actix-session`; the host owns the store, key and cookie flags. The
  cookie name must match `CookieConfig::session_name`.
- Extractor: `CurrentUser(pub Option<PublicUser>)` reads `web::Data<ActixAuth>`
  and the `actix-session` session; `current_user(&auth, &session)` is the helper.
- Bridge: the adapter snapshots the `actix-session` entries into a `Send + Sync`
  core `Session`, calls `Auth::handle`, and commits only changed keys; non-auth
  application session data survives. Without session middleware no cookie is
  written and state-changing POSTs fail CSRF rather than signing in.
- Body: `actix_web::web::Payload`, with the same 64 KiB cap and `413` reply.
- Response: `iron-auth-http` parts mapped to an Actix response: statuses,
  redirects, HTML, JSON, cookies, security headers and `HEAD` body suppression.
- Bearer seam: `ActixAuth`, `Authenticated` (`FromRequest`),
  `principal_middleware` (`Next`) and `AuthFailure` (`ResponseError` with
  `WWW-Authenticate`) work for API routes as before.
- Demo: `examples/auth-actix`.
- Tests: `actix_web::test::init_service` and `call_service`; the browser flow
  and Axum/Actix HTTP parity pass.

### Poem

The adapter ships the full browser flow and the native bearer/principal seam:

```rust
use iron_auth_poem::{route, CurrentUser};
use poem::session::{CookieConfig as SessionCookie, MemoryStorage, ServerSession};
use poem::web::cookie::SameSite;
use poem::{get, handler, EndpointExt};

#[handler]
async fn dashboard(user: CurrentUser) -> String {
    user.user().map(|user| user.email.clone()).unwrap_or_default()
}

let cookie = SessionCookie::new()
    .name("_app_session")
    .secure(false)
    .same_site(Some(SameSite::Lax));

let app = route(auth.clone())
    .at("/dashboard", get(dashboard))
    .data(auth)
    .with(ServerSession::new(cookie, MemoryStorage::new()));
```

- Mount: `route(auth)` returns a `poem::Route` that already carries every core
  route below `AuthConfig::path_prefix`. Add host routes directly to it; do
  not wrap it with a `/` route in `.nest("/", ...)`, because Poem's root nest
  catch-all shadows the root route.
- Session: Poem's built-in `session` feature (`ServerSession`, `CookieConfig`
  and `MemoryStorage`); there is no separate `poem-session` crate. The host
  owns the storage and cookie flags. The cookie name must match
  `CookieConfig::session_name`.
- Extractor: `CurrentUser(pub Option<PublicUser>)` implements `FromRequest`
  and reads `Auth` attached with `.data(auth)` plus the
  `poem::session::Session`; `current_user(&auth, &session)` is the helper.
- Bridge: the adapter snapshots `session.entries()` into a `BTreeMap`, lets
  the core read and write the session, and commits only changed or removed keys
  (`set`/`remove`), calling `renew()` on sign-in and `purge()` on sign-out;
  non-auth application session data survives. Without `ServerSession`
  middleware no cookie is written and state-changing POSTs fail CSRF rather
  than signing in.
- Body: `poem::Body` with `into_bytes_limit(MAX_REQUEST_BODY)`, with the same
  64 KiB cap and `413` reply.
- Response: `iron-auth-http` parts mapped to a `poem::Response`: statuses,
  redirects, HTML, JSON, cookies, security headers and `HEAD` body suppression.
- Bearer seam: `Authenticated` (`FromRequest`), `AuthFailure`
  (`ResponseError` with `WWW-Authenticate`) and the separate
  `Auth::authenticate` / `Auth::authorize` scope check. A missing or invalid
  token is a native `401`; a missing scope is the challenge's `403`; an
  unavailable store is `503`.
- Demo: `examples/auth-poem`.
- Tests: `poem::test::TestClient`; 10 browser tests and 2 Axum/Poem HTTP parity
  tests pass.

Poem is the smallest adapter. It proves the core does not need a tower stack.

### Rocket

The adapter ships the full browser flow and the native bearer/principal seam:

```rust
use iron_auth_rocket::{routes, CurrentUser, Fairing};
use rocket::{get, routes as rocket_routes, Build, Rocket};

#[get("/dashboard")]
fn dashboard(user: CurrentUser) -> String {
    user.user().map(|user| user.email.clone()).unwrap_or_default()
}

let app = rocket::build()
    .manage(auth.clone())
    .attach(Fairing)
    .mount("/", routes(auth))
    .mount("/", rocket_routes![dashboard]);
```

- Mount: `routes(auth)` (alias `route(auth)`) returns `Vec<rocket::Route>` with
  every core route below `AuthConfig::path_prefix`; mount it at `/`. `routes`
  builds the routes at runtime with `Route::new` for `GET`, `HEAD`, `POST`,
  `PUT`, `PATCH`, `DELETE` and `OPTIONS` on the exact prefix and
  `prefix/<path..>`. Host routes mount separately at `/`.
- Session: Rocket 0.5 has no official server-side session crate. The adapter
  ships `SessionStore`, `MemorySessionStore`, managed `RocketSessions` and a
  `Fairing`; the session id is stored in a Rocket private cookie named
  `CookieConfig::session_name` (Rocket's `secrets` feature) and the entries are
  held server-side. The cookie is `HttpOnly`, `SameSite=Lax`, `Path=/`, and
  `Secure` when Rocket is configured for TLS. A host can share sessions by
  implementing `SessionStore` and using `RocketSessions::new` or
  `RocketSessions::from_arc`.
- Extractor: `CurrentUser(pub Option<PublicUser>)` implements `FromRequest`
  with `Error = AuthFailure`; `current_user(&auth, &jar, sessions)` is the
  helper and `session_get`/`session_set` read and write application session
  keys.
- Bridge: the adapter snapshots entries into a `BTreeMap`, commits only changed
  or removed keys, regenerates the id and CSRF token on sign-in and destroys the
  entry on sign-out; non-auth application session data survives. Without the
  `Fairing` no cookie is written and state-changing POSTs fail CSRF rather than
  signing in.
- Body: `rocket::data::Data::open(MAX_REQUEST_BODY)` with the same 64 KiB cap
  and `413` reply.
- Response: `iron-auth-http` parts mapped to `rocket::Response`: statuses,
  redirects, HTML, JSON, cookies, security headers and `HEAD` body suppression.
- Bearer seam: `Authenticated` (`FromRequest`), `AuthFailure` (`Responder`
  with `WWW-Authenticate`) and the separate `Auth::authenticate` /
  `Auth::authorize` scope check. A missing or invalid token is a native `401`;
  a missing scope is the challenge's `403`; an unavailable store is `503`.
- Demo: `examples/auth-rocket`.
- Tests: Rocket's async local `Client`; 10 browser tests, 2 Axum/Rocket HTTP
  parity tests, 4 unit tests and 2 doc tests pass.

Rocket has no single official server-side session crate. The adapter's session
bridge is the one place where the product ships a small storage layer. It still
implements the core `Session` trait; it is not a second auth model.

### iron

The current module stays:

```rust
let mut app = Application::new("blog");
app.install_auth(AuthConfig::default())?;
app.migrate().await?;
```

- `Auth::new(db, sessions, config)` and `auth.router()` stay.
- `install_auth` adds the migrations and mounts the router.
- `ctx.current_user()` stays.
- The 45 tests stay green.
- The iron module wraps the core `AuthError` and maps the status.

The module is not a separate crate. A `iron-auth-iron` crate would depend on
iron, and iron would depend on it for `install_auth`, which is a cycle. The
adapter lives in `crates/iron/src/auth/`.

## Stores

### Auth stores

| Store | Backends | Status | SQL |
|---|---|---|---|
| `MemoryStore` | Process memory | Core | None |
| `iron-auth-sqlx` | SQLite, PostgreSQL, MySQL | In tree (`f4fc0724`) | Same three files |
| `iron-auth-sea-orm` | SQLite, PostgreSQL, MySQL | Committed | Same three files |
| `iron-auth-diesel` | SQLite, PostgreSQL, MySQL | Go/no-go | Same three files |

The store is the only place that reads or writes auth rows. The core never
opens a connection. The SQL stores bind every value; they never build a query
with string interpolation.

The compound methods are the hard part:

- `consume_token` deletes and returns one row in one operation.
- `replace_tokens` deletes the old set and inserts the new set in one
  transaction.
- `record_sign_in` updates tracking and inserts the remember token together.
- `change_email` updates the address and revokes reset, confirmation, unlock
  and magic-link tokens together; remember tokens stay.
- `set_password` updates the hash and version and deletes remember tokens.
- `lock_account` records the lock and deletes remember tokens.

A store that gets these wrong can pass CRUD tests and still lose a race. The
conformance suite runs a two-task barrier for consume and a failure injection
for the compound writes.

### Session stores

| Store | Backends | Used by |
|---|---|---|
| Framework native | `tower-sessions`, `actix-session`, Poem's `poem::session`, Rocket's `RocketSessions` over a `SessionStore` | Their adapters |
| `iron-auth-session-sqlx` | SQLite, PostgreSQL, MySQL | Shared demos, apps that want one session table, and a `SessionStore` for Rocket |
| `iron-auth-session-redis` | Redis | Multi-process deployments |
| `MemorySession` | Process memory | Core tests and demos |

The session store holds an opaque id, a CSRF token and the auth keys. It never
holds a password hash or a plaintext one-time token. The session cookie is
`HttpOnly`, `SameSite=Lax`, and `Secure` when configured. A sign-in rotates the
id and the CSRF token.

Redis is a session store, not an auth store. Users and one-time tokens stay in
the application's database. A Redis user store would make the auth data a cache
with no transaction story.

### Store contract

Run the same 12 cases against every store:

1. Insert a user, then find by id, email and OAuth subject.
2. A second user with the same email returns `DuplicateEmail`.
3. `update_user` changes only the fields in the patch.
4. `replace_tokens` removes the old token and inserts the new one.
5. `find_token` returns the row; `consume_token` returns it once, then `None`.
6. Two concurrent `consume_token` calls: exactly one gets the row.
7. `delete_tokens` returns the count; `count_tokens` matches.
8. `record_sign_in` updates tracking and inserts the remember token in one
   transaction.
9. `set_password` changes the hash and version and deletes remember tokens;
   `change_email` moves the address and revokes reset, confirmation, unlock and
   magic-link tokens in one transaction, while remember tokens stay.
10. `lock_account` records the lock and deletes remember tokens.
11. A failure in the second write of a compound method rolls back the first.
12. The schema has the expected tables, columns, types, keys and indexes.

The SQLx, SeaORM and Diesel stores use the same canonical SQL. The store
contract is the compatibility proof, not the ORM's type system.

## The HTTP contract

Every adapter passes the same cases. The full list is in
[AUTH_CRATES.md](AUTH_CRATES.md#http-parity-cases); the product adds these
framework-specific checks:

| Case | Why |
|---|---|
| A route under the prefix is not swallowed by another framework route | Mount order |
| The framework's own 404 stays a 404 | No catch-all leak |
| A `HEAD` request returns the same headers and no body | Adapter mapping |
| A body over 64 KiB is `413` before the core | Body cap |
| The session cookie is written after the handler, not before | Commit order |
| A missing session layer is a startup error or a 500 | No silent anonymous session |
| A framework JSON extractor error becomes `422`, not a panic | Error mapping |
| The response has no duplicate `Set-Cookie` headers | Cookie mapping |

The 25 core parity cases cover:

1. `/auth` redirect.
2. Login page and CSRF.
3. Registration.
4. Duplicate email.
5. Bad password.
6. Missing CSRF.
7. Logout.
8. Reset request enumeration.
9. Bad reset token.
10. Confirmation, unlock and magic links.
11. JSON session.
12. TOTP challenge.
13. Account requires a session.
14. Account edits.
15. Security headers.
16. Body cap.
17. `HEAD`.
18. `404`/`405`.
19. Session cookie flags.
20. Remember cookie.
21. Google start and callback.
22. Recovery code once.
23. JSON CSRF header.
24. Remember resume.
25. Session timeout.

The parity suite uses one case table and one assertion format. The iron case
uses `Application::call`; Axum uses `oneshot`; Actix uses `call_service`; Poem
uses `TestClient`; Rocket uses its local client. A case that cannot run because
a host lacks a feature is marked "not supported" in the adapter's page, not
silently skipped.

## Security

The security model stays the current one. The product adds coverage, not new
factors.

### Invariants

- Argon2id, 15-character minimum, no composition rules.
- Session id and CSRF token rotate on sign-in.
- Credential failures are indistinguishable from unknown accounts.
- Reset, confirmation, unlock and magic links are random, expiring, single-use
  and stored as SHA-256 digests.
- A password change bumps `session_version` and revokes remember tokens.
- TOTP gates password, magic-link and Google sign-in.
- A remember cookie never skips TOTP.
- Every state-changing POST checks CSRF.
- Every SQL value is bound.
- Every response sets `Cache-Control: no-store`, `Referrer-Policy:
  same-origin`, `X-Frame-Options: DENY` and the CSP.
- The auth cookie is `HttpOnly`, `SameSite=Lax`, and `Secure` when configured.

### Tests

- Session fixation: old id fails after sign-in.
- CSRF: missing and wrong tokens fail.
- Enumeration: known and unknown reset/confirmation answers match.
- Token replay: each one-time token works once.
- TOTP replay: the follow-up `last_used_step` suite.
- Concurrent recovery code: exactly one winner.
- Open redirect: an external `next` value is not followed.
- Header injection: a cookie value with a newline is refused.
- Body cap: 64 KiB plus one byte is `413`.
- Cookie flags: `HttpOnly`, `SameSite`, `Secure`.
- Session timeout: an expired session is anonymous.
- Password change: old sessions and remember tokens fail.
- Account lock: the lock expires and the unlock link works once.
- Google state/PKCE: a bad state is rejected.
- SQL injection: a quote in every string field is data, not SQL.

No security audit is promised. The product says what it tests and what it does
not. An external review is a later gate, not a marketing line.

## Compatibility with `iron::auth`

This is the gate. If the current API breaks, the product is not done.

| Surface | Rule |
|---|---|
| `iron::auth` paths | Every current path stays |
| `Auth::new(db, sessions, config)` | Same signature |
| `Auth::new_with_mailer` | Same signature |
| `Auth::new_with_google` | Same signature |
| `Auth::router()` | Same return type |
| `Auth::migration()` / `migrations()` | Same shape; five migrations |
| `Application::install_auth` | Same call |
| `ctx.current_user()` | Same call |
| `AuthConfig` | Same fields; `CookieConfig` is separate |
| `AuthError` | Same methods, mapped status |
| `Mailer` / `Email` | Same signature |
| 45 auth tests | Same cases and assertions |

The external API fixture is a separate crate. It uses `iron::auth` as an
external user, destructures `Auth::migrations()`, builds an exhaustive
`AuthConfig` and type-checks each method group. The in-crate 45 tests cannot
catch a public type change; the fixture can.

The new core is additive. An iron app does not have to move. A new Axum app can
start on `iron-auth-core` without iron.

## Documentation map

| Document | Status | Audience |
|---|---|---|
| `AUTH.md` | Current manual; add a multi-framework status note | Everyone |
| `AUTH_CRATES.md` | Core/Axum/iron design | Implementers |
| `AUTH_MULTI_FRAMEWORK.md` | This spec | Everyone |
| `AUTH_BUILD_LOG.md` | Running creation record | Evaluators |
| `AUTH_MULTI_FRAMEWORK_BLOG.md` | Kickoff story | Readers |
| `AUTH_ADAPTERS.md` | How to write an adapter | Contributors |
| `AUTH_STORES.md` | Store guide and SQL | Operators |
| `AUTH_SESSIONS.md` | Session matrix and cookie rules | Operators |
| `AUTH_MIGRATIONS.md` | Schema, ownership and upgrades | Operators |
| `AUTH_SECURITY.md` | Threat model and checks | Security reviewers |
| `AUTH_TESTING.md` | Conformance suites and fixtures | Contributors |
| `AUTH_UPGRADING.md` | Moving from `iron::auth` to core | Existing users |
| `AUTH_DEMO.md` | Five-minute demo index | Evaluators |
| `examples/auth-*/README.md` | One per adapter and store | Evaluators |

The first five exist now. The rest land with the phase that needs them.

## Website map

The site is the public face. It must show the product, not only the plan.

| Page | What it shows |
|---|---|
| `/` | Hero: one auth layer, five hosts; framework chips; a live status line |
| `/docs/auth` | The manual, with a framework selector |
| `/docs/auth-multi-framework` | This spec and roadmap |
| `/docs/auth-multi-framework-blog` | The kickoff story |
| `/docs/auth-build-log` | Daily record and test counts |
| `/docs/auth-axum` | Axum install, session, demo |
| `/docs/auth-actix` | Actix install, session, demo |
| `/docs/auth-poem` | Poem install, session, demo |
| `/docs/auth-rocket` | Rocket install, session, demo |
| `/docs/auth-stores` | SQLx, SeaORM, Diesel, memory |
| `/docs/auth-sessions` | Session backends and cookie rules |
| `/docs/auth-security` | Threat model and tests |
| `/docs/auth-testing` | How to run the contract suites |
| `/docs/auth-upgrading` | iron to core, version by version |

The site build is `bun run docs`; the drift check is `bun run check:docs`. A
page that is not in `site/docs-registry.mjs` is not published. The sidebar
gets groups when the adapter pages land: Start, Frameworks, Stores, Security,
Build.

## Blog series

| Post | When | Job |
|---|---|---|
| One auth layer, five hosts | Week 1 | The product and the plan |
| The store is the contract | Week 7 | Atomic tokens, three stores, one suite |
| Sessions without a framework | Week 11 | The session trait and the host boundary |
| Five routers, one test table | Week 16 | HTTP parity and adapter bugs |
| Writing an adapter in a day | Week 20 | The adapter guide, with a real adapter |
| What shipped, what did not | Week 26 | The honest launch retrospective |

Each post is a real Markdown file, rendered on the site. Each post links to a
running demo and the test command. A post without a check is not published.

## Demo matrix

| Demo | Adapter | Store | Run |
|---|---|---|---|
| `auth-demo` | iron | Memory | `cargo run -p auth-demo` |
| `auth-axum` | Axum | Memory | `cargo run -p auth-axum` |
| `auth-actix` | Actix | Memory | `cargo run -p auth-actix` |
| `auth-poem` | Poem | Memory | `cargo run -p auth-poem` |
| `auth-rocket` | Rocket | Memory | `cargo run -p auth-rocket` |
| `auth-axum-sqlx` | Axum | SQLx SQLite | `cargo run -p auth-axum-sqlx` |
| `auth-axum-postgres` | Axum | SQLx PostgreSQL | `docker compose up auth-axum-postgres` |
| `auth-axum-mysql` | Axum | SQLx MySQL | `docker compose up auth-axum-mysql` |
| `auth-axum-sea-orm` | Axum | SeaORM SQLite, PostgreSQL or MySQL | `DATABASE_URL=... cargo run -p auth-axum-sea-orm` |
| `auth-axum-redis-session` | Axum | SQLx + Redis session | `docker compose up auth-axum-redis-session` |
| `auth-actix-redis` | Actix | actix-session + Redis | `docker compose up auth-actix-redis` |

Every committed store family has a runnable demo. The SQLx and SeaORM demos
accept all three `DATABASE_URL` schemes. A Diesel row is added only if the
go/no-go keeps Diesel.

Every demo has:

- a `README.md` with a five-minute script;
- a home page that links to `/auth`;
- a dashboard that shows the signed-in user;
- a development mailbox for action links;
- a smoke test that registers and signs in;
- a screenshot in the docs page;
- a "what this does not show" section.

A demo is not a screenshot of a local run. It is a command that a reader can
run.

## Build map

The plan is 26 working weeks: six months. One full-time engineer lands the
committed scope in about six months. Two engineers can take the fast path in
about four months.
The difference is parallelism, not scope: the fast path drops Diesel and runs
the docs and demos in parallel with the adapters.

### Phase 0 — Week 0: the map and the first slice

Deliverables:

- This spec.
- The kickoff blog.
- The build log.
- The core skeleton: models, `AuthStore`, `Session`, `SCHEMA`, `RequestData`,
  `Reply`, `MemoryStore`.
- The site entries for the spec, blog and build log.
- The README status note.
- A green commit and push.

Exit check: `cargo test -p iron-auth-core` passes; `bun run check:docs` passes;
the site pages exist; the current 45 auth tests are untouched.

### Phase 1 — Weeks 1–6: core, Axum, iron

**Phase 1 complete:** the core `Auth` service, the `iron-auth-axum` adapter and
the runnable `auth-axum` demo are in the tree. The core covers registration,
password and Google sign-in/out, sessions, CSRF, remember-me, reset,
confirmation, unlock, magic links, TOTP and account editing, and the ported
suite runs over `MemoryStore` and `MemorySession`. `iron::auth` now uses that
core behind its existing constructors, methods and 45 tests. The HTTP parity
harness and the `iron-auth-api-fixture` crate are in the tree. SQLx and the
Actix adapter are Phase 2 work; Poem and Rocket are Phase 3.

Week 1: store spike over the memory store and the iron `Database`. The 45 tests
run unchanged. The core/iron schema parity test lands.

Week 2: move config, errors, models, pages and the `Auth` service. The core
service tests run without iron.

Week 3: Axum adapter, `tower-sessions`, `CurrentUser`, HTTP parity harness.

Week 4: Axum demo; API fixture; body cap and cookie tests.

Week 5: iron wrapper over `IronStore`; 45 tests; Axum demo; docs v1.

Week 6: buffer for adapter edge cases and the API fixture; release notes
draft. No SQLx yet: the preview is core, Axum and iron.

Exit check:

- `cargo test -p iron-auth-core` passes (42 unit, 17 Google, 25 password/session and 9 flow tests).
- `cargo test -p iron-auth-axum` passes.
- `cargo test -p iron-framework --features auth,oauth` passes.
- `cargo test -p iron-auth-api-fixture --features oauth` passes.
- `cargo test -p iron-framework --features auth --test auth_schema_parity` passes.
- The 45 auth tests pass unchanged.
- The Axum demo registers, signs in and signs out.
- `AUTH.md`, `AUTH_CRATES.md`, `AUTH_DEMO.md` and the site match.

### Phase 2 — Weeks 7–11: SQLx and Actix

Week 7: SQLx SQLite and PostgreSQL; store contract; schema comparison.

Week 8: SQLx MySQL; SQLx demos; `0.1.0-preview.1`; docs v1.

Week 9: Actix adapter; `actix-session`; extractor; 25-case parity.

Week 10: Actix demo; session matrix; cookie flags; Rocket session decision.

Week 11: docs v2; connector and session CI; buffer.

Exit check:

- SQLx passes the store contract on SQLite, PostgreSQL and MySQL.
- Actix passes the 25 parity cases.
- The SQLx and Actix demos start and sign in.
- The session matrix names every supported backend.
- A missing session layer is a startup error in each demo.
- The store contract still passes on every committed store.

### Phase 3 — Weeks 12–16: Poem and Rocket

Week 12: Poem adapter; `poem::session`; 25-case parity.

Week 13: Poem demo; shared session tests; docs page.

Week 14: Rocket adapter; fairing; guard; 25-case parity.

Week 15: Rocket demo; session bridge; docs page.

Week 16: security suite; fuzz targets; docs v3; blog #3;
`0.1.0-preview.2`.

Exit check:

- Poem and Rocket pass the 25 parity cases.
- Each demo starts and signs in.
- The session bridge passes the session contract.
- The security suite passes on every adapter and store.
- The demo matrix has a runnable command for every committed row.

### Phase 4 — Weeks 17–21: SeaORM, Redis, Diesel decision, beta

Week 17: SeaORM SQLite and PostgreSQL; store contract.

Week 18: SeaORM MySQL; SeaORM demo; Redis session store; session tests.

Week 19: Redis demo; Diesel spike; docs v4; blog #4.

Week 20: Diesel go/no-go; `0.1.0-preview.3`; SQL/store docs freeze.

Week 21: `0.1.0-beta.1`; migration and upgrade tooling; existing `users`
table; API fixture rerun; buffer.

Exit check:

- SeaORM passes the store contract on three backends.
- Redis passes the session contract.
- The Diesel decision is written down.
- An existing iron database upgrades without data loss.
- The API fixture passes.
- A beta user can follow one page from install to sign-in.
- `cargo test --workspace` passes.

### Phase 5 — Weeks 22–24: hardening and release candidate

Week 22: Fuzz, timing, header and cookie edge cases; external review.

Week 23: API freeze; deprecations; release notes; docs freeze; hosted demo
decision.

Week 24: `0.1.0-rc.1`; 1.0 docs; demo screenshots; site deploy.

Exit check:

- No open P1 security issue.
- Every committed store and adapter passes.
- The docs site has no broken links.
- The demos run from a clean checkout.
- The release notes name every limit.

### Phase 6 — Weeks 25–26: launch and support

Week 25: Launch blog, site, README, package metadata, examples; tag
`0.1.0`.

Week 26: Support window, issue triage, retrospective, next map.

Exit check:

- The release is tagged.
- The site is live.
- The build log has a final entry.
- The next decisions are written, not implied.

## Four-month fast path

Two engineers, starting together:

| Month | Engineer A | Engineer B |
|---|---|---|
| 1 | Core, iron adapter, Axum | SQLx, schema, store contract |
| 2 | Actix, Poem | Docs, demos, HTTP parity |
| 3 | Rocket, SeaORM | Redis sessions, security suite |
| 4 | Beta, API fixture, release | Site, blogs, launch |

The fast path drops Diesel and the four-month plan has no slack for a framework
rewrite. If a framework's session model needs a new crate, the six-month plan is
the honest estimate.

## Daily GitHub cadence

The user asked for a push at least roughly once a day. The rule is:

- One green commit and push per working day.
- A build-log entry with what changed, what passed, what is next.
- A weekly tag or release note.
- No uncommitted work at the end of a session.
- A day with no code still gets a docs, test or build-log commit.
- A red check is fixed or reverted before the next push.

Commands:

```bash
cargo fmt --all -- --check
cargo clippy -p iron-auth-core --all-targets -- -D warnings
cargo test -p iron-auth-core
cargo test -p iron-framework --features auth,oauth auth::
cargo test -p iron-framework --features auth --test auth_schema_parity
cargo test --workspace
cd site && bun run check:docs
git add <files>
git commit -m "…"
git push
```

The GitHub workflow `.github/workflows/auth-core.yml` runs the core, iron auth
and docs checks on every push. A green local run and a green workflow are the
gate. A push is not proof by itself; the build log names the command and the
result.

## Test matrix

| Suite | Runs against | What it proves |
|---|---|---|
| Core unit | No I/O | Password rules, email normalization, token digests, TOTP RFC vector, config, page HTML |
| Core service | `MemoryStore` + `MemorySession` | The 45 behaviours with no framework |
| Store contract | Memory, SQLx, SeaORM, Diesel | Atomic consume, replace, rollback, schema |
| Session contract | Every adapter and store | Load, save, rotate, destroy, cookie flags |
| HTTP parity | Five routers | Same statuses, cookies, JSON, CSRF, headers, body cap |
| Iron adapter | `Application` + iron DB + session | `install_auth`, `ctx.current_user`, 45 tests |
| Schema parity | Core `SCHEMA` + iron migrations | Table, column, type, nullability, key and index agreement |
| Framework smoke | Each demo | Start, login page, register, sign in, sign out |
| Security | Every adapter and store | Fixation, CSRF, enumeration, replay, timeout |
| Feature matrix | Every feature combination | Core has no host; iron works without SQL drivers |
| Build matrix | Rust 1.89 and stable | MSRV holds |
| Docs | Markdown and rendered HTML | No drift, no broken internal links |
| Public API fixture | A crate outside iron | Service, constructor, migration, error and app-install signatures |
| Fuzz | Form, JSON, cookie, token, TOTP parsers | No panic, no hang |
| Migration upgrade | Current iron schema to core | No data loss |

## Release plan

| Version | When | Contents |
|---|---|---|
| `0.1.0-preview.1` | Week 8 | Core, Axum, iron, SQLx; docs v1; two demos |
| `0.1.0-preview.2` | Week 16 | Actix, Poem, Rocket; session matrix; security suite |
| `0.1.0-preview.3` | Week 20 | SeaORM, Redis; store matrix |
| `0.1.0-beta.1` | Week 21 | Diesel decision, upgrade path, API fixture |
| `0.1.0-rc.1` | Week 24 | API freeze, docs freeze, release candidate |
| `0.1.0` | Week 26 | Launch |

The version stays 0.x because the adapter APIs are new. The iron API stays
0.1.0-compatible. A 1.0 is a later decision, after real users run it.

## Risks

| Risk | Likelihood | Cost | Mitigation |
|---|---|---|---|
| Framework session models differ more than expected | High | 2–3 weeks | Session contract, adapter matrix, ship a small bridge only where needed |
| Rocket has no maintained server-side session crate | Medium | 1–2 weeks | Shipped a small `SessionStore`/`Fairing` bridge in `iron-auth-rocket`; revisit if a maintained crate passes the contract |
| Diesel adds a second query model | Medium | 2 weeks | Go/no-go in Week 20; drop it |
| The core is not neutral enough | Medium | 2 weeks | `cargo tree` check; no framework types in core |
| The 45 tests hide a public API break | Medium | 1 week | External API fixture in Week 6 |
| SQL dialects diverge | High | 2 weeks | One SQL file per backend; contract in CI |
| Docs drift from code | High | Continuous | Generated docs check; every PR updates the page |
| Scope grows | High | 4+ weeks | Committed versus staged table; drop Diesel first |
| Daily push becomes noisy | Medium | Low | Green check and a build-log entry; no empty commits |
| Security review finds a gap | Medium | 2–4 weeks | Fix before launch; no "audited" claim |

## Open questions

1. Does Poem's built-in `poem::session` layer have a server-side SQLx store
   that passes the session contract, or do we ship `iron-auth-session-sqlx`
   for Poem too?
2. Should Rocket's adapter session store stay in `iron-auth-rocket`, or move to
   a shared crate once a maintained Rocket session crate passes the contract?
3. Should `iron-auth-diesel` use `diesel-async` or `spawn_blocking`?
4. Does the site need a live hosted demo, or are local demos enough for launch?
5. Should the core ship a tiny `Auth::router()` for `http`-only services, or is
   that a sixth adapter with no framework?
6. What is the minimum external review before the `0.1.0` tag?

These are decision points, not blockers. Each one has a week and a check.

## Definition of done

The product is done for this map when:

1. `iron-auth-core` passes its unit and service tests.
2. Axum, Actix, Poem, Rocket and iron pass the 25-case parity suite.
3. Memory, SQLx, SeaORM and (if kept) Diesel pass the 12-case store contract.
4. The session contract passes on every documented backend.
5. The security suite passes on every adapter and store.
6. The 45 current auth tests pass unchanged.
7. The external API fixture passes.
8. The migration upgrade test passes without data loss.
9. Every demo in the matrix starts and signs in from a clean checkout.
10. `bun run check:docs` and `bun run check:links` pass on the live site.
11. The build log has a green entry for every working day.
12. The final post names what shipped, what did not, and what is next.

A "yes" to all twelve is the launch. A "no" is a known gap, not a hidden one.
